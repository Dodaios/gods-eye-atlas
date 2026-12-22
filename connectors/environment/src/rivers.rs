//! Water levels and discharge of rivers in the United States, asked for one part of the map at a time.
//!
//! Service: <https://waterservices.usgs.gov/docs/instantaneous-values/>. Without a period it answers
//! with the newest value of every station, which for closed ones can be decades old.

use crate::{RIVER_ID as ID, round};
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

const BASE: &str = "https://waterservices.usgs.gov";
const HOST: &str = "waterservices.usgs.gov";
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
}

impl Default for UsRiverGauges {
    fn default() -> Self {
        Self::with_base_url(BASE, HOST)
    }
}

impl UsRiverGauges {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        UsRiverGauges { descriptor: descriptor(host), base: base.trim_end_matches('/').to_owned() }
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
        documentation_url: "https://waterservices.usgs.gov/docs/instantaneous-values/".into(),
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
        on_demand: Some(OnDemand { cell_deg: 1.0, keep_secs: 900, per_day: 300 }),
        known_limitations: vec![
            "Values are provisional; ice, plants and debris in the river disturb them.".into(),
            "Every gauge counts from its own zero, so levels of different places cannot be compared.".into(),
            "The USGS has announced that it will switch this service off in early 2027.".into(),
        ],
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Series {
    source_info: Site,
    variable: Variable,
    /// One list per instrument.
    values: Vec<Instrument>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Site {
    site_name: String,
    site_code: Vec<Code>,
    geo_location: Location,
}

#[derive(Deserialize)]
struct Code {
    value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Location {
    geog_location: Position,
}

#[derive(Deserialize)]
struct Position {
    latitude: f64,
    longitude: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Variable {
    variable_code: Vec<Code>,
    unit: Unit,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Unit {
    unit_code: String,
}

#[derive(Deserialize)]
struct Instrument {
    value: Vec<Reading>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reading {
    value: String,
    qualifiers: Vec<String>,
    date_time: DateTime<chrono::FixedOffset>,
}

struct Measured {
    value: f64,
    at: Timestamp,
    quality: Option<&'static str>,
}

struct Gauge {
    name: String,
    position: Geometry,
    height: Option<Measured>,
    discharge: Option<Measured>,
}

/// Parses the answer for one area. No gauge in an area is a normal answer.
pub fn parse_gauges(body: &[u8], now: Timestamp) -> Result<Batch, ConnectorError> {
    let mut doc: Value = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    let Value::Array(all) = doc["value"]["timeSeries"].take() else {
        return Err(ConnectorError::schema("the answer has no `timeSeries`"));
    };
    let mut batch = Batch::default();
    let mut gauges: BTreeMap<String, Gauge> = BTreeMap::new();
    let (total, mut read) = (all.len(), 0);
    for raw in all {
        let label = raw["name"].as_str().unwrap_or("series without a name").to_owned();
        match add(raw, &mut gauges, now) {
            Ok(()) => read += 1,
            Err(e) => batch.rejected.push(format!("{label}: {e}")),
        }
    }
    if total > 0 && read == 0 {
        return Err(ConnectorError::schema(format!("none of {total} series could be read; first: {}", batch.rejected[0])));
    }
    batch.records.extend(gauges.into_iter().filter_map(|(code, gauge)| record(&code, gauge, now)));
    batch.data_timestamp = batch.records.iter().map(|r| r.event_time).max();
    Ok(batch)
}

fn add(raw: Value, gauges: &mut BTreeMap<String, Gauge>, now: Timestamp) -> Result<(), String> {
    let s: Series = serde_json::from_value(raw).map_err(|e| e.to_string())?;
    let code = s.source_info.site_code.into_iter().next().ok_or("no station number")?.value;
    let what = s.variable.variable_code.into_iter().next().ok_or("no variable")?.value;
    let unit = s.variable.unit.unit_code;
    let factor = match (what.as_str(), unit.as_str()) {
        (GAUGE_HEIGHT, "ft") => M_PER_FOOT,
        (DISCHARGE, "ft3/s") => M3_PER_CUBIC_FOOT,
        _ => return Err(format!("unexpected variable {what} in {unit}")),
    };
    let mut newest: Option<Measured> = None;
    for r in s.values.into_iter().flat_map(|v| v.value) {
        let at = r.date_time.to_utc();
        let value: f64 = r.value.parse().map_err(|_| format!("`{}` is not a number", r.value))?;
        if value == MISSING || at <= now - Duration::hours(VALID_HOURS) || newest.as_ref().is_some_and(|n| n.at >= at) {
            continue;
        }
        if at > now + Duration::hours(1) {
            return Err(format!("its time {at} is in the future"));
        }
        newest = Some(Measured { value: value * factor, at, quality: quality(&r.qualifiers) });
    }
    let p = s.source_info.geo_location.geog_location;
    let position = Geometry::point(p.longitude, p.latitude).map_err(|e| e.to_string())?;
    let gauge =
        gauges.entry(code).or_insert_with(|| Gauge { name: readable(&s.source_info.site_name), position, height: None, discharge: None });
    *(if what == GAUGE_HEIGHT { &mut gauge.height } else { &mut gauge.discharge }) = newest;
    Ok(())
}

fn quality(qualifiers: &[String]) -> Option<&'static str> {
    let has = |q: &str| qualifiers.iter().any(|x| x == q);
    [("e", "estimated"), ("P", "provisional"), ("A", "approved")].into_iter().find(|(q, _)| has(q)).map(|(_, word)| word)
}

/// `None` if nothing recent was measured.
fn record(code: &str, g: Gauge, now: Timestamp) -> Option<Record> {
    let leading = g.height.as_ref().or(g.discharge.as_ref())?;
    let mut r = Record::new(ID, code, kinds::WATER_LEVEL, g.name, leading.at, now);
    r.geometry = Some(g.position);
    r.valid_from = Some(leading.at);
    r.valid_to = Some(leading.at + Duration::hours(VALID_HOURS));
    r.quality = leading.quality.map(Into::into);
    r.value = g.height.map(|h| round(h.value, 2));
    r.unit = r.value.map(|_| "m".into());
    r.url = Some(format!("https://waterdata.usgs.gov/monitoring-location/{code}/"));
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
        // More than seven decimals are refused.
        let [west, south, east, north] = [area.west, area.south, area.east, area.north].map(|x| round(x, 7));
        let url = format!(
            "{}/nwis/iv/?format=json&bBox={west},{south},{east},{north}&parameterCd={GAUGE_HEIGHT},{DISCHARGE}&siteStatus=active",
            self.base
        );
        // Complete for this area only, so the batch must not claim to be: the rest of the country
        // would count as gone.
        parse_gauges(&ctx.http.get(&url).await?, ctx.now).map(FetchOutcome::Updated)
    }
}
