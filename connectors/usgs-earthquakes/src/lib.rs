//! Global earthquakes from the USGS real-time GeoJSON summary feeds.
//!
//! Format: <https://earthquake.usgs.gov/earthquakes/feed/v1.0/geojson.php>

use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetched, async_trait};
use serde::Deserialize;
use std::sync::Mutex;

pub const ID: &str = "usgs-earthquakes";
const BASE: &str = "https://earthquake.usgs.gov/earthquakes/feed/v1.0/summary";
/// The month feed only changes the past, so it is read rarely; it also fills gaps after downtime.
const BACKFILL_EVERY_HOURS: i64 = 6;

pub struct UsgsEarthquakes {
    descriptor: SourceDescriptor,
    base: String,
    last_backfill: Mutex<Option<Timestamp>>,
}

impl Default for UsgsEarthquakes {
    fn default() -> Self {
        Self::with_base_url(BASE, "earthquake.usgs.gov")
    }
}

impl UsgsEarthquakes {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        UsgsEarthquakes { descriptor: descriptor(host), base: base.trim_end_matches('/').to_owned(), last_backfill: Mutex::new(None) }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "USGS Earthquakes".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "U.S. Geological Survey".into(),
        provider_url: "https://www.usgs.gov/programs/earthquake-hazards".into(),
        description: "Earthquakes worldwide with magnitude, depth, review status and later corrections.".into(),
        documentation_url: "https://earthquake.usgs.gov/earthquakes/feed/v1.0/geojson.php".into(),
        license: License {
            name: "U.S. public domain".into(),
            url: Some("https://www.usgs.gov/information-policies-and-instructions/copyrights-and-credits".into()),
            attribution: "Earthquake data courtesy of the U.S. Geological Survey".into(),
            attribution_url: Some("https://earthquake.usgs.gov".into()),
        },
        coverage: Coverage { description: "Worldwide; small events are only complete near dense networks".into(), bbox: BBox::WORLD },
        kinds: vec![kinds::EARTHQUAKE.into()],
        update_interval_secs: 60,
        min_interval_secs: 60,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy::open(None),
        freshness: Freshness { current_within_secs: 3 * 3600, stale_after_secs: 24 * 3600 },
        layers: vec![LayerSpec {
            id: "earthquakes".into(),
            title: "Earthquakes".into(),
            kind: kinds::EARTHQUAKE.into(),
            group: "Natural events".into(),
            style: LayerStyle {
                color: "#ff8a5c".into(),
                shape: "ring".into(),
                radius_by_value: vec![[0.0, 2.5], [3.0, 4.5], [5.0, 9.0], [6.0, 14.0], [7.0, 21.0], [9.0, 34.0]],
                color_by_value: vec![(0.0, "#c9a27a".into()), (4.5, "#ff9d5c".into()), (6.0, "#ff5d4a".into())],
            },
            visible_by_default: true,
            window_hours: Some(168),
            zoom: ZoomRule { min_value: vec![[0.0, 4.5], [3.0, 2.5], [5.0, -10.0]], ..Default::default() },
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::default(),
        on_demand: None,
        known_limitations: vec![
            "Automatic solutions are revised, and sometimes withdrawn, in the minutes to days after an event.".into(),
            "Events below about M 4.5 are not reported completely outside North America.".into(),
        ],
    }
}

#[derive(Deserialize)]
struct Feed {
    metadata: Metadata,
    features: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct Metadata {
    generated: i64,
}

#[derive(Deserialize)]
struct Feature {
    id: String,
    properties: Props,
    geometry: Option<Geo>,
}

#[derive(Deserialize)]
struct Geo {
    coordinates: Vec<Option<f64>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Props {
    mag: Option<f64>,
    place: Option<String>,
    time: i64,
    updated: Option<i64>,
    url: Option<String>,
    felt: Option<i64>,
    cdi: Option<f64>,
    mmi: Option<f64>,
    alert: Option<String>,
    status: Option<String>,
    tsunami: Option<i64>,
    sig: Option<i64>,
    net: Option<String>,
    nst: Option<i64>,
    gap: Option<f64>,
    rms: Option<f64>,
    mag_type: Option<String>,
    r#type: Option<String>,
    title: Option<String>,
}

fn ms(t: i64) -> Result<Timestamp, String> {
    DateTime::from_timestamp_millis(t).ok_or_else(|| format!("time {t} is out of range"))
}

/// Parses a summary feed. Single unusable features are reported in `rejected`; a document that is
/// not a feed is an error, so the caller keeps its last valid data.
pub fn parse(body: &[u8], retrieved_at: Timestamp) -> Result<Batch, ConnectorError> {
    let feed: Feed = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    let mut batch = Batch { data_timestamp: Some(ms(feed.metadata.generated).map_err(ConnectorError::schema)?), ..Default::default() };
    let total = feed.features.len();
    for raw in feed.features {
        let label = raw["id"].as_str().unwrap_or("feature without id").to_owned();
        match feature(raw, retrieved_at) {
            Ok(r) => batch.records.push(r),
            Err(e) => batch.rejected.push(format!("{label}: {e}")),
        }
    }
    if total > 0 && batch.records.is_empty() {
        return Err(ConnectorError::schema(format!("none of {total} features could be read: {}", batch.rejected[0])));
    }
    Ok(batch)
}

fn feature(raw: serde_json::Value, retrieved_at: Timestamp) -> Result<Record, String> {
    let f: Feature = serde_json::from_value(raw).map_err(|e| e.to_string())?;
    let p = f.properties;
    let title = p.title.clone().unwrap_or_else(|| p.place.clone().unwrap_or_else(|| f.id.clone()));
    let mut r = Record::new(ID, f.id, kinds::EARTHQUAKE, title, ms(p.time)?, retrieved_at);
    if let Some(g) = f.geometry {
        let [Some(lon), Some(lat), ..] = g.coordinates[..] else { return Err("incomplete coordinates".into()) };
        r.geometry = Some(Geometry::point(normalize_longitude(lon), lat).map_err(|e| e.to_string())?);
        if let Some(Some(depth)) = g.coordinates.get(2) {
            r = r.with_attr("depth_km", *depth);
        }
    }
    r.published_at = p.updated.map(ms).transpose()?;
    r.value = p.mag;
    r.unit = p.mag_type.clone();
    r.quality = p.status.clone();
    r.status = if p.status.as_deref() == Some("deleted") { RecordStatus::Withdrawn } else { RecordStatus::Active };
    r.url = p.url;
    Ok(r.with_attr("place", p.place)
        .with_attr("magnitude_type", p.mag_type)
        .with_attr("event_type", p.r#type)
        .with_attr("network", p.net)
        .with_attr("felt_reports", p.felt)
        .with_attr("community_intensity", p.cdi)
        .with_attr("instrumental_intensity", p.mmi)
        .with_attr("pager_alert", p.alert)
        .with_attr("tsunami_message", p.tsunami.map(|t| t != 0))
        .with_attr("significance", p.sig)
        .with_attr("stations_used", p.nst)
        .with_attr("azimuthal_gap_deg", p.gap)
        .with_attr("rms_s", p.rms))
}

#[async_trait]
impl Connector for UsgsEarthquakes {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let day = format!("{}/all_day.geojson", self.base);
        let mut out = match ctx.http.get_if_changed(&day).await? {
            Fetched::NotModified => None,
            Fetched::Body(b) => Some(parse(&b, ctx.now).inspect_err(|_| ctx.http.forget(&day))?),
        };
        let due = self.last_backfill.lock().expect("backfill lock").is_none_or(|t| ctx.now - t >= Duration::hours(BACKFILL_EVERY_HOURS));
        if due {
            // The day feed already succeeded; a failing backfill must not discard it.
            match ctx.http.get(&format!("{}/2.5_month.geojson", self.base)).await.and_then(|b| parse(&b, ctx.now)) {
                Ok(month) => {
                    *self.last_backfill.lock().expect("backfill lock") = Some(ctx.now);
                    let day = out.get_or_insert_default();
                    let seen: std::collections::HashSet<String> = day.records.iter().map(|r| r.id.clone()).collect();
                    day.records.extend(month.records.into_iter().filter(|r| !seen.contains(&r.id)));
                    day.rejected.extend(month.rejected);
                    day.data_timestamp = day.data_timestamp.max(month.data_timestamp);
                }
                Err(e) if out.is_none() => return Err(e),
                Err(e) => out.get_or_insert_default().rejected.push(format!("month feed: {e}")),
            }
        }
        Ok(out.map_or(FetchOutcome::NotModified, FetchOutcome::Updated))
    }
}
