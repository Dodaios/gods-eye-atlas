//! Water levels and discharge of rivers in the United States, asked for one part of the map at a time.
//!
//! Service: <https://api.waterdata.usgs.gov/docs/ogcapi/>, the successor of `waterservices.usgs.gov`.

use crate::{RIVER_ID as ID, round};
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;

const BASE: &str = "https://api.waterdata.usgs.gov/ogcapi/v1/collections";
const HOST: &str = "api.waterdata.usgs.gov";
const FIELDS: &str = "monitoring_location_id,parameter_code,time,value,unit_of_measure,approval_status,qualifier";
/// More than any cell of one degree has.
const MOST: usize = 5000;
/// Keeps the address short enough.
const NAMES_AT_ONCE: usize = 100;
const DISCHARGE: &str = "00060";
const GAUGE_HEIGHT: &str = "00065";
const MISSING: f64 = -999_999.0;
/// Older values say nothing about the river of today.
const VALID_HOURS: i64 = 24;

const M_PER_FOOT: f64 = 0.3048;
const M3_PER_CUBIC_FOOT: f64 = 0.028_316_846_592;

pub struct UsRiverGauges {
    descriptor: SourceDescriptor,
    base: String,
    /// Names hardly ever change, so each is asked for once.
    names: Mutex<Names>,
}

impl Default for UsRiverGauges {
    fn default() -> Self {
        Self::with_base_url(BASE, HOST)
    }
}

impl UsRiverGauges {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        UsRiverGauges { descriptor: descriptor(host), base: base.trim_end_matches('/').to_owned(), names: Mutex::default() }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "USGS River gauges".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "U.S. Geological Survey".into(),
        provider_url: "https://waterdata.usgs.gov".into(),
        description: "Water level and discharge of rivers in the United States, usually measured every 15 minutes.".into(),
        documentation_url: "https://api.waterdata.usgs.gov/docs/ogcapi/".into(),
        license: License {
            name: "U.S. public domain".into(),
            url: Some("https://www.usgs.gov/information-policies-and-instructions/copyrights-and-credits".into()),
            attribution: "Water data courtesy of the U.S. Geological Survey".into(),
            attribution_url: Some("https://waterdata.usgs.gov".into()),
        },
        coverage: Coverage {
            description: "United States with Alaska, Hawaii and Puerto Rico".into(),
            bbox: BBox { west: -179.5, south: 17.5, east: -64.5, north: 71.5 },
        },
        kinds: vec![kinds::WATER_LEVEL.into()],
        update_interval_secs: 900,
        min_interval_secs: 900,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy::open(Some(7)),
        freshness: Freshness { current_within_secs: 3 * 3600, stale_after_secs: 24 * 3600 },
        layers: vec![LayerSpec {
            id: "us-river-gauges".into(),
            title: "River gauges (USA)".into(),
            kind: kinds::WATER_LEVEL.into(),
            group: "Hydrology".into(),
            // Every gauge counts from its own zero, so equal values are not equally high water.
            style: LayerStyle { color: "#4a9fe0".into(), shape: "drop".into(), radius_by_value: vec![], color_by_value: vec![] },
            visible_by_default: true,
            window_hours: None,
            zoom: ZoomRule::from(8.0),
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::Latest,
        on_demand: Some(OnDemand { cell_deg: 1.0, keep_secs: 1800, per_day: 100 }),
        known_limitations: vec![
            "Values are provisional; ice, plants and debris in the river disturb them.".into(),
            "Every gauge counts from its own zero, so levels of different places cannot be compared.".into(),
            "Without a key the USGS answers a few questions an hour only, so the newest value can be half an hour old.".into(),
        ],
    }
}

#[derive(Deserialize)]
struct Answer {
    features: Vec<Value>,
}

/// The newest value of one instrument.
#[derive(Deserialize)]
struct Reading {
    monitoring_location_id: String,
    parameter_code: String,
    time: DateTime<chrono::FixedOffset>,
    /// `null` while a station rests, such as in winter.
    value: Option<String>,
    unit_of_measure: String,
    approval_status: Option<String>,
    qualifier: Option<Vec<String>>,
}

struct Measured {
    value: f64,
    at: Timestamp,
    quality: Option<&'static str>,
}

struct Gauge {
    position: Geometry,
    height: Option<Measured>,
    discharge: Option<Measured>,
}

/// Names of stations by their full number, `USGS-01398500`. They come from a second question.
pub type Names = HashMap<String, String>;

pub fn parse_names(body: &[u8]) -> Result<Names, ConnectorError> {
    let a: Answer = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    let name = |f: &Value| Some((f["id"].as_str()?.to_owned(), readable(f["properties"]["monitoring_location_name"].as_str()?)));
    Ok(a.features.iter().filter_map(name).filter(|(_, n)| !n.is_empty()).collect())
}

/// The numbers of all stations in an answer.
fn stations(body: &[u8]) -> Result<BTreeSet<String>, ConnectorError> {
    let a: Answer = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    Ok(a.features.iter().filter_map(|f| f["properties"]["monitoring_location_id"].as_str().map(str::to_owned)).collect())
}

/// Parses the answer for one area. No gauge in an area is a normal answer.
pub fn parse_gauges(body: &[u8], names: &Names, now: Timestamp) -> Result<Batch, ConnectorError> {
    let a: Answer = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    let mut batch = Batch::default();
    let mut gauges: BTreeMap<String, Gauge> = BTreeMap::new();
    let (total, mut read) = (a.features.len(), 0);
    for raw in a.features {
        let label = raw["properties"]["monitoring_location_id"].as_str().unwrap_or("value without a station").to_owned();
        match add(&raw, &mut gauges, now) {
            Ok(()) => read += 1,
            Err(e) => batch.rejected.push(format!("{label}: {e}")),
        }
    }
    if total > 0 && read == 0 {
        return Err(ConnectorError::schema(format!("none of {total} values could be read; first: {}", batch.rejected[0])));
    }
    batch.records.extend(gauges.into_iter().filter_map(|(id, gauge)| record(&id, names.get(&id), gauge, now)));
    batch.data_timestamp = batch.records.iter().map(|r| r.event_time).max();
    Ok(batch)
}

fn add(raw: &Value, gauges: &mut BTreeMap<String, Gauge>, now: Timestamp) -> Result<(), String> {
    let r = Reading::deserialize(&raw["properties"]).map_err(|e| e.to_string())?;
    let (what, unit) = (r.parameter_code.as_str(), r.unit_of_measure.as_str());
    let factor = match (what, unit) {
        (GAUGE_HEIGHT, "ft") => M_PER_FOOT,
        (DISCHARGE, "ft^3/s") => M3_PER_CUBIC_FOOT,
        _ => return Err(format!("unexpected variable {what} in {unit}")),
    };
    let at = r.time.to_utc();
    let Some(value) = r.value.as_deref().filter(|_| at > now - Duration::hours(VALID_HOURS)) else { return Ok(()) };
    let value: f64 = value.parse().ok().filter(|v: &f64| v.is_finite()).ok_or_else(|| format!("`{value}` is not a number"))?;
    if value == MISSING {
        return Ok(());
    }
    if at > now + Duration::hours(1) {
        return Err(format!("its time {at} is in the future"));
    }
    let position = Geometry::from_geojson(&raw["geometry"])?;
    let gauge = gauges.entry(r.monitoring_location_id).or_insert_with(|| Gauge { position, height: None, discharge: None });
    let slot = if what == GAUGE_HEIGHT { &mut gauge.height } else { &mut gauge.discharge };
    // Some stations have two instruments for the same thing. The newer value counts, or else the first.
    if slot.as_ref().is_none_or(|known| known.at < at) {
        *slot = Some(Measured { value: value * factor, at, quality: quality(r.qualifier.as_deref(), r.approval_status.as_deref()) });
    }
    Ok(())
}

fn quality(qualifiers: Option<&[String]>, approval: Option<&str>) -> Option<&'static str> {
    if qualifiers.is_some_and(|q| q.iter().any(|x| x.eq_ignore_ascii_case("estimated"))) {
        return Some("estimated");
    }
    match approval? {
        "Approved" => Some("approved"),
        "Provisional" => Some("provisional"),
        _ => None,
    }
}

/// `None` if nothing recent was measured.
fn record(id: &str, name: Option<&String>, g: Gauge, now: Timestamp) -> Option<Record> {
    let leading = g.height.as_ref().or(g.discharge.as_ref())?;
    let code = id.strip_prefix("USGS-").unwrap_or(id);
    let title = name.cloned().unwrap_or_else(|| format!("Gauge {code}"));
    let mut r = Record::new(ID, code, kinds::WATER_LEVEL, title, leading.at, now);
    r.geometry = Some(g.position);
    r.valid_from = Some(leading.at);
    r.valid_to = Some(leading.at + Duration::hours(VALID_HOURS));
    r.quality = leading.quality.map(Into::into);
    r.value = g.height.map(|h| round(h.value, 2));
    r.unit = r.value.map(|_| "m".into());
    r.url = Some(format!("https://waterdata.usgs.gov/monitoring-location/{id}/"));
    Some(r.with_attr("station_number", code).with_attr("discharge_m3s", g.discharge.map(|d| round(d.value, 3))))
}

/// `BYRAM RIVER AT PEMBERWICK, CT` → `Byram River at Pemberwick, CT`. Names in ordinary writing stay.
fn readable(name: &str) -> String {
    let name = name.trim().trim_end_matches('.');
    if name.chars().any(char::is_lowercase) {
        return name.to_owned();
    }
    let state = name.rsplit([' ', ',']).next().filter(|s| s.len() == 2);
    let word = |w: &str| match w {
        "AT" | "NEAR" | "ABOVE" | "BELOW" | "OF" | "THE" | "AND" | "ON" | "IN" | "TO" => w.to_lowercase(),
        "NR" => "near".into(),
        "ABV" => "above".into(),
        "BLW" => "below".into(),
        "US" | "NE" | "NW" | "SE" | "SW" => w.into(),
        _ if Some(w) == state => w.into(),
        _ => {
            let mut start = true;
            w.chars()
                .map(|c| {
                    let c = if start { c } else { c.to_ascii_lowercase() };
                    start = !c.is_alphanumeric() && c != '\'';
                    c
                })
                .collect()
        }
    };
    let mut text = name.split_whitespace().map(word).collect::<Vec<_>>().join(" ");
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

#[async_trait]
impl Connector for UsRiverGauges {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch_area(&self, ctx: &FetchContext, area: BBox) -> Result<FetchOutcome, ConnectorError> {
        if area.crosses_antimeridian() {
            return Err(ConnectorError::Config("the service cannot be asked across the antimeridian".into()));
        }
        let [west, south, east, north] = [area.west, area.south, area.east, area.north].map(|x| round(x, 7));
        // Without a period the newest value of every station comes, which for closed ones is decades old.
        let url = format!(
            "{}/latest-continuous/items?f=json&bbox={west},{south},{east},{north}&parameter_code={DISCHARGE},{GAUGE_HEIGHT}&time=P1D&limit={MOST}&properties={FIELDS}",
            self.base
        );
        let body = ctx.http.get(&url).await?;
        let known: Names = self.names.lock().expect("name lock").clone();
        let unknown: Vec<_> = stations(&body)?.into_iter().filter(|id| !known.contains_key(id)).collect();
        for some in unknown.chunks(NAMES_AT_ONCE) {
            let url = format!(
                "{}/monitoring-locations/items?f=json&id={}&limit={NAMES_AT_ONCE}&properties=monitoring_location_name&skipGeometry=true",
                self.base,
                some.join(",")
            );
            // A gauge without its name is still worth showing. The next look asks again.
            match ctx.http.get(&url).await.and_then(|b| parse_names(&b)) {
                Ok(new) => self.names.lock().expect("name lock").extend(new),
                Err(_) => break,
            }
        }
        let names = self.names.lock().expect("name lock").clone();
        // Complete for this area only, so the batch must not claim to be: the rest of the country
        // would count as gone.
        parse_gauges(&body, &names, ctx.now).map(FetchOutcome::Updated)
    }
}
