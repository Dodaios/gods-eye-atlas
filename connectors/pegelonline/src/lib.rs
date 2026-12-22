//! Water levels and official water-level forecasts of the German federal waterways.
//!
//! REST API: <https://www.pegelonline.wsv.de/webservice/dokuRestapi>. Two independent sources share
//! this crate because they share the station model: [`WaterLevels`] and [`WaterForecasts`].

mod forecast;
mod levels;

pub use forecast::{WaterForecasts, parse_forecast};
pub use levels::{WaterLevels, parse_measurements, parse_stations};

use atlas_connector::ConnectorError;
use atlas_connector::domain::*;
use serde::Deserialize;

pub const LEVELS_ID: &str = "pegelonline";
pub const FORECAST_ID: &str = "pegelonline-forecast";
pub const HOST: &str = "www.pegelonline.wsv.de";
pub const BASE: &str = "https://www.pegelonline.wsv.de/webservices/rest-api/v2";

/// Stations whose full recent history and forecast are kept, by official short name.
pub const DEFAULT_WATCH: &[&str] = &["KAUB", "KÖLN", "MAXAU", "EMMERICH", "DRESDEN"];

fn germany() -> Coverage {
    Coverage { description: "German federal waterways and coast".into(), bbox: BBox { west: 5.5, south: 47.2, east: 15.2, north: 55.2 } }
}

fn license() -> License {
    License {
        name: "Data licence Germany – Zero – 2.0".into(),
        url: Some("https://www.govdata.de/dl-de/zero-2-0".into()),
        attribution: "Data: WSV / PEGELONLINE (pegelonline.wsv.de), raw values".into(),
        attribution_url: Some("https://www.pegelonline.wsv.de".into()),
    }
}

#[derive(Deserialize)]
pub(crate) struct Station {
    pub uuid: String,
    pub number: Option<String>,
    pub shortname: String,
    pub longname: String,
    pub km: Option<f64>,
    pub agency: Option<String>,
    pub longitude: Option<f64>,
    pub latitude: Option<f64>,
    pub water: Option<Water>,
    #[serde(default)]
    pub timeseries: Vec<TimeSeries>,
}

#[derive(Deserialize)]
pub(crate) struct Water {
    pub longname: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TimeSeries {
    pub shortname: String,
    pub unit: String,
    pub current_measurement: Option<Current>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Current {
    pub timestamp: String,
    pub value: Option<f64>,
    pub state_mnw_mhw: Option<String>,
    pub state_nsw_hsw: Option<String>,
}

/// The service writes ISO 8601 with a German offset; it is converted to UTC here.
pub(crate) fn time(s: &str) -> Result<Timestamp, ConnectorError> {
    DateTime::parse_from_rfc3339(s).map(|t| t.to_utc()).map_err(|e| ConnectorError::schema(format!("timestamp `{s}`: {e}")))
}

/// `KÖLN` → `Köln`, `FRANKFURT OSTHAFEN` → `Frankfurt Osthafen`.
pub(crate) fn display_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut start = true;
    for c in s.chars() {
        if start {
            out.extend(c.to_uppercase())
        } else {
            out.extend(c.to_lowercase())
        }
        start = !c.is_alphanumeric();
    }
    out
}

pub(crate) fn encode_segment(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}
