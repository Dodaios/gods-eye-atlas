//! The daily UV index forecast of the German Weather Service for 38 places.
//!
//! File: <https://opendata.dwd.de/climate_environment/health/alerts/uvi.json>, described in
//! `Beschreibung_uvi.pdf` next to it. It holds whole numbers for `today`, `tomorrow` and
//! `dayafter_to`, counted from `forecast_day`. Zero is a normal winter value, not a gap.

mod places;

use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetched, async_trait};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use chrono_tz::Europe::Berlin;
pub use places::PLACES;
use serde_json::Value;

pub const ID: &str = "dwd-uv-index";
const URL: &str = "https://opendata.dwd.de/climate_environment/health/alerts/uvi.json";
const DAYS: [(&str, i64); 3] = [("today", 0), ("tomorrow", 1), ("dayafter_to", 2)];

pub struct DwdUvIndex {
    descriptor: SourceDescriptor,
    url: String,
}

impl Default for DwdUvIndex {
    fn default() -> Self {
        Self::with_url(URL, "opendata.dwd.de")
    }
}

impl DwdUvIndex {
    pub fn with_url(url: &str, host: &str) -> Self {
        DwdUvIndex { descriptor: descriptor(host), url: url.to_owned() }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "DWD UV Index".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "Deutscher Wetterdienst".into(),
        provider_url: "https://www.dwd.de".into(),
        description: "Highest expected UV index per day for 38 places in Germany, three days ahead.".into(),
        documentation_url: "https://opendata.dwd.de/climate_environment/health/alerts/Beschreibung_uvi.pdf".into(),
        license: License {
            name: "CC BY 4.0".into(),
            url: Some("https://creativecommons.org/licenses/by/4.0/".into()),
            attribution: "Source: Deutscher Wetterdienst".into(),
            attribution_url: Some("https://www.dwd.de".into()),
        },
        coverage: Coverage { description: "38 places in Germany".into(), bbox: BBox { west: 5.8, south: 47.2, east: 15.1, north: 55.1 } },
        kinds: vec![kinds::UV_INDEX.into()],
        update_interval_secs: 3600,
        min_interval_secs: 600,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy::open(None),
        freshness: Freshness { current_within_secs: 26 * 3600, stale_after_secs: 72 * 3600 },
        layers: vec![LayerSpec {
            id: "uv-index".into(),
            title: "UV index".into(),
            kind: kinds::UV_INDEX.into(),
            group: "Weather".into(),
            style: LayerStyle {
                color: "#b794f6".into(),
                shape: "diamond".into(),
                radius_by_value: vec![],
                color_by_value: vec![
                    (0.0, "#7d8fa8".into()),
                    (1.0, "#69b578".into()),
                    (3.0, "#e9c84a".into()),
                    (6.0, "#f08c3a".into()),
                    (8.0, "#e2483d".into()),
                    (11.0, "#b05ad6".into()),
                ],
            },
            visible_by_default: true,
            window_hours: None,
            zoom: ZoomRule::from(4.0),
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::default(),
        on_demand: None,
        known_limitations: vec![
            "The file names places without coordinates; positions are those of a DWD station in the same place.".into(),
            "Values are whole numbers for the daily maximum, not hourly values.".into(),
        ],
    }
}

/// File times carry no offset; DWD writes German local time.
fn berlin(s: &str) -> Result<Timestamp, ConnectorError> {
    let naive: NaiveDateTime = s.parse().map_err(|e| ConnectorError::schema(format!("time `{s}`: {e}")))?;
    Berlin
        .from_local_datetime(&naive)
        .earliest()
        .map(|t| t.to_utc())
        .ok_or_else(|| ConnectorError::schema(format!("time `{s}` does not exist in Berlin")))
}

fn day_start(day: NaiveDate) -> Timestamp {
    let midnight = day.and_time(NaiveTime::MIN);
    Berlin.from_local_datetime(&midnight).earliest().expect("Berlin has no midnight transition").to_utc()
}

pub fn parse(body: &[u8], retrieved_at: Timestamp) -> Result<Batch, ConnectorError> {
    let doc: Value = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    let text = |k: &str| doc[k].as_str().ok_or_else(|| ConnectorError::schema(format!("`{k}` is missing")));
    let updated = berlin(text("last_update")?)?;
    // Without the reference day, "today" could silently mean yesterday.
    let first_day: NaiveDate =
        text("forecast_day")?.get(..10).unwrap_or_default().parse().map_err(|_| ConnectorError::schema("`forecast_day` is not a date"))?;
    let content = doc["content"].as_array().filter(|a| !a.is_empty()).ok_or_else(|| ConnectorError::schema("`content` holds no places"))?;

    let mut batch = Batch { data_timestamp: Some(updated), ..Default::default() };
    for entry in content {
        let Some(city) = entry["city"].as_str() else {
            batch.rejected.push("entry without a city".into());
            continue;
        };
        let Some(&(_, lon, lat)) = PLACES.iter().find(|p| p.0 == city) else {
            batch.rejected.push(format!("{city}: no known position"));
            continue;
        };
        for (key, offset) in DAYS {
            let Some(value) = entry["forecast"][key].as_f64() else {
                batch.rejected.push(format!("{city}: no numeric value for `{key}`"));
                continue;
            };
            let day = first_day + Duration::days(offset);
            let mut r = Record::new(
                ID,
                format!("{city}:{day}"),
                kinds::UV_INDEX,
                format!("UV index {value} – {city}"),
                day_start(day),
                retrieved_at,
            );
            r.geometry = Some(Geometry::Point([lon, lat]));
            r.published_at = Some(updated);
            r.valid_from = Some(day_start(day));
            r.valid_to = Some(day_start(day + Duration::days(1)));
            r.value = Some(value);
            r.unit = Some("UV index".into());
            batch.records.push(
                r.with_attr("place", city)
                    .with_attr("date", day.to_string())
                    .with_attr("day_offset", offset)
                    .with_attr("exposure", exposure(value)),
            );
        }
    }
    if batch.records.is_empty() {
        return Err(ConnectorError::schema("no place could be read"));
    }
    Ok(batch)
}

/// WHO exposure categories.
fn exposure(value: f64) -> &'static str {
    match value {
        v if v < 3.0 => "low",
        v if v < 6.0 => "moderate",
        v if v < 8.0 => "high",
        v if v < 11.0 => "very high",
        _ => "extreme",
    }
}

#[async_trait]
impl Connector for DwdUvIndex {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        match ctx.http.get_if_changed(&self.url).await? {
            Fetched::NotModified => Ok(FetchOutcome::NotModified),
            Fetched::Body(b) => parse(&b, ctx.now).map(FetchOutcome::Updated).inspect_err(|_| ctx.http.forget(&self.url)),
        }
    }
}
