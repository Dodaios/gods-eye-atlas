//! Fine dust measured by sensors that people put up themselves (Sensor.Community).
//!
//! File: <https://data.sensor.community/static/v2/data.json>, the averages of the last five minutes,
//! described at <https://github.com/opendata-stuttgart/meta/wiki/EN-APIs>.
//!
//! The sensors hang on private homes. Whatever the source gives, a place is only kept to two
//! decimals (about 1 km), and neither the altitude, nor the identifier of a sensor, nor the mark that
//! a position is exact leaves this module.

use crate::{AIR_ID as ID, round};
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetched, async_trait};
use chrono::NaiveDateTime;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

const BASE: &str = "https://data.sensor.community";
const HOST: &str = "data.sensor.community";
const FILE: &str = "/static/v2/data.json";
/// Above this, a sensor is broken or in a cloud of smoke or fog that it cannot measure. The most
/// common one writes 999.9 when its range ends, so that is not a measurement either.
const LARGEST: f64 = 999.0;

pub struct AirQuality {
    descriptor: SourceDescriptor,
    url: String,
}

impl Default for AirQuality {
    fn default() -> Self {
        Self::with_base_url(BASE, HOST)
    }
}

impl AirQuality {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        AirQuality { descriptor: descriptor(host), url: format!("{}{FILE}", base.trim_end_matches('/')) }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "Sensor.Community Air quality".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "Sensor.Community".into(),
        provider_url: "https://sensor.community".into(),
        description: "Fine dust (PM2.5 and PM10) at about 9,000 places, measured by sensors that people put up themselves.".into(),
        documentation_url: "https://github.com/opendata-stuttgart/meta/wiki/EN-APIs".into(),
        license: License {
            name: "Database Contents License (DbCL) 1.0".into(),
            url: Some("https://opendatacommons.org/licenses/dbcl/1-0/".into()),
            attribution: "Air quality data: Sensor.Community contributors".into(),
            attribution_url: Some("https://sensor.community".into()),
        },
        coverage: Coverage { description: "Mostly Europe, single places elsewhere".into(), bbox: BBox::WORLD },
        kinds: vec![kinds::AIR_QUALITY.into()],
        update_interval_secs: 900,
        min_interval_secs: 300,
        auth: Auth::None,
        hosts: vec![host.into()],
        // The project names the licence of the contents. That of the database as a whole, which may
        // ask for publication under the same terms, was not found.
        policy: DataPolicy { public_web: false, ..DataPolicy::open(Some(3)) },
        freshness: Freshness { current_within_secs: 3600, stale_after_secs: 6 * 3600 },
        layers: vec![LayerSpec {
            id: "air-quality".into(),
            title: "Air quality".into(),
            kind: kinds::AIR_QUALITY.into(),
            group: "Environment".into(),
            style: LayerStyle {
                color: "#7fa8a0".into(),
                shape: "circle".into(),
                radius_by_value: vec![],
                // Limits of the WHO guidelines of 2021 for PM2.5: 5 for a year, 15 for a day, and the
                // interim targets 25, 50 and 75 for a day.
                color_by_value: vec![
                    (0.0, "#5fb58a".into()),
                    (5.0, "#a5c65a".into()),
                    (15.0, "#e9c84a".into()),
                    (25.0, "#f08c3a".into()),
                    (50.0, "#e2483d".into()),
                    (75.0, "#9c3fb0".into()),
                ],
            },
            visible_by_default: true,
            window_hours: None,
            zoom: ZoomRule::from(7.0),
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::Latest,
        on_demand: None,
        known_limitations: vec![
            "Cheap sensors that nobody calibrates; in fog and damp air they show too much.".into(),
            "Averages of five minutes, while the limits behind the colours are meant for a day or a year.".into(),
            "Positions are rounded to about 1 km because the sensors hang on private homes.".into(),
        ],
    }
}

/// What is needed of an entry. The rest is not even read.
#[derive(Deserialize)]
struct Entry {
    /// Written in UTC, without saying so.
    timestamp: String,
    location: Location,
    sensordatavalues: Vec<Reading>,
}

#[derive(Deserialize)]
struct Location {
    latitude: Value,
    longitude: Value,
    country: Option<String>,
    indoor: u8,
}

#[derive(Deserialize)]
struct Reading {
    value: Value,
    value_type: String,
}

/// Numbers come as text or as numbers.
fn number(v: &Value) -> Result<f64, String> {
    v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()).filter(|n| n.is_finite()).ok_or_else(|| format!("{v} is not a number"))
}

struct Measured {
    at: Timestamp,
    /// Longitude and latitude in hundredths of a degree.
    place: (i64, i64),
    country: Option<String>,
    pm25: Option<f64>,
    pm10: Option<f64>,
}

enum Refused {
    /// The entry cannot be read; its place may be as before.
    Unread(String),
    /// The sensor reports nonsense, so its place has no value any more.
    Impossible(String),
}

impl From<String> for Refused {
    fn from(e: String) -> Self {
        Refused::Unread(e)
    }
}

pub fn parse_air(body: &[u8], now: Timestamp) -> Result<Batch, ConnectorError> {
    let entries: Vec<Value> = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    let mut batch = Batch { complete: true, ..Default::default() };
    // The provider's number of a place would lead to the exact position of a home, so neither the
    // records nor the messages carry it. What is about a kilometre apart counts as one place.
    let mut places: BTreeMap<(i64, i64), Vec<Measured>> = BTreeMap::new();
    for (i, entry) in entries.into_iter().enumerate() {
        let place = position(&entry["location"]["longitude"], &entry["location"]["latitude"]).ok();
        let label = format!("entry {}", i + 1);
        match (measured(entry, now), place) {
            (Ok(None), _) => {}
            (Ok(Some(m)), _) => places.entry(m.place).or_default().push(m),
            (Err(Refused::Impossible(e)), _) => batch.rejected.push(format!("{label}: {e}")),
            (Err(Refused::Unread(e)), p) => {
                batch.rejected.push(format!("{label}: {e}"));
                batch.unread_keys.extend(p.map(key));
            }
        }
    }
    if places.is_empty() {
        let first = batch.rejected.first().map_or("the file lists none", |r| r);
        return Err(ConnectorError::schema(format!("no measurement of fine dust could be read; {first}")));
    }
    for (place, sensors) in places {
        let at = sensors.iter().map(|m| m.at).max().expect("a place has a sensor");
        batch.data_timestamp = batch.data_timestamp.max(Some(at));
        let first = &sensors[0];
        let mut r = Record::new(ID, key(place), kinds::AIR_QUALITY, "Air quality", at, now);
        r.geometry = Some(Geometry::Point([place.0 as f64 / 100.0, place.1 as f64 / 100.0]));
        r.value = median(sensors.iter().filter_map(|m| m.pm25));
        r.unit = r.value.map(|_| "µg/m³".into());
        batch.records.push(
            r.with_attr("pm10", median(sensors.iter().filter_map(|m| m.pm10)))
                .with_attr("sensors", sensors.len())
                .with_attr("country", first.country.clone()),
        );
    }
    Ok(batch)
}

fn key((lon, lat): (i64, i64)) -> String {
    format!("{:.2},{:.2}", lat as f64 / 100.0, lon as f64 / 100.0)
}

/// The text of these errors does not repeat the position.
fn position(lon: &Value, lat: &Value) -> Result<(i64, i64), String> {
    let coarse = |v: &Value| number(v).map(|x| (x * 100.0).round() as i64).map_err(|_| "its position is not a number".to_owned());
    let (lon, lat) = (coarse(lon)?, coarse(lat)?);
    Geometry::point(lon as f64 / 100.0, lat as f64 / 100.0).map_err(|_| "its position is not on Earth".to_owned())?;
    Ok((lon, lat))
}

/// `None` for sensors inside buildings and for those that measure something else.
fn measured(entry: Value, now: Timestamp) -> Result<Option<Measured>, Refused> {
    let e: Entry = serde_json::from_value(entry).map_err(|e| e.to_string())?;
    if e.location.indoor != 0 {
        return Ok(None);
    }
    let reading = |kind: &str| e.sensordatavalues.iter().find(|r| r.value_type == kind).map(|r| number(&r.value)).transpose();
    let (pm25, pm10) = (reading("P2")?, reading("P1")?);
    if pm25.is_none() && pm10.is_none() {
        return Ok(None);
    }
    let possible = |v: &f64| (0.0..=LARGEST).contains(v);
    if let Some(v) = pm25.filter(|v| !possible(v)) {
        return Err(Refused::Impossible(format!("impossible value {v} µg/m³")));
    }
    // Coarse dust can really be beyond the range while fine dust is not.
    let pm10 = pm10.filter(possible);
    if pm25.is_none() && pm10.is_none() {
        return Err(Refused::Impossible("impossible value of PM10".into()));
    }
    let at =
        NaiveDateTime::parse_from_str(&e.timestamp, "%Y-%m-%d %H:%M:%S").map_err(|x| format!("time `{}`: {x}", e.timestamp))?.and_utc();
    if at > now + Duration::hours(1) {
        return Err(Refused::Unread(format!("its time {at} is in the future")));
    }
    let place = position(&e.location.longitude, &e.location.latitude)?;
    let country = e.location.country.filter(|c| !c.is_empty());
    Ok(Some(Measured { at, place, country, pm25, pm10 }))
}

fn median(values: impl Iterator<Item = f64>) -> Option<f64> {
    let mut v: Vec<f64> = values.collect();
    v.sort_unstable_by(f64::total_cmp);
    let middle = v.len() / 2;
    match v.len() {
        0 => None,
        n if n % 2 == 1 => Some(round(v[middle], 1)),
        _ => Some(round((v[middle - 1] + v[middle]) / 2.0, 1)),
    }
}

#[async_trait]
impl Connector for AirQuality {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        match ctx.http.get_if_changed(&self.url).await? {
            Fetched::NotModified => Ok(FetchOutcome::NotModified),
            Fetched::Body(b) => parse_air(&b, ctx.now).map(FetchOutcome::Updated).inspect_err(|_| ctx.http.forget(&self.url)),
        }
    }
}
