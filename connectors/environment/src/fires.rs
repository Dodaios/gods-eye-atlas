//! Fires seen by the NOAA-20 satellite, worldwide.
//!
//! File: <https://firms.modaps.eosdis.nasa.gov/active_fire/>, one row per detection (a pixel of
//! about 375 m that is hotter than its surroundings), some 80,000 of them.
//!
//! Detections become fires on a grid of 0.05° (about 5 km). Joining every occupied cell with its
//! neighbours would chain the burning savannas of Africa into "fires" of several hundred kilometres.
//! So the strongest cell takes the eight around it that are still free, then the next one, and so
//! on: a fire is never larger than three cells, about 17 km. It is named after its middle cell, and
//! the middle cells of the last file go first, so that a fire keeps its name while its strength
//! moves about.

use crate::{FIRE_ID as ID, round};
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetched, async_trait};
use chrono::NaiveDate;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

const BASE: &str = "https://firms.modaps.eosdis.nasa.gov";
const HOST: &str = "firms.modaps.eosdis.nasa.gov";
const FILE: &str = "/data/active_fire/noaa-20-viirs-c2/csv/J1_VIIRS_C2_Global_24h.csv";

const CELLS_PER_DEGREE: f64 = 20.0;
const CELLS_AROUND: i32 = 360 * 20;
/// The file reaches back to the start of the day before, up to two days. The satellite passes a
/// place about every twelve hours and its data arrives three hours later, so this much always holds
/// one pass by day and one by night.
const HOURS: i64 = 30;
/// Detections further apart in time are from different passes; one orbit takes 101 minutes.
const SAME_PASS_MINUTES: i64 = 30;

pub struct ActiveFires {
    descriptor: SourceDescriptor,
    url: String,
    anchors: Mutex<Anchors>,
}

impl Default for ActiveFires {
    fn default() -> Self {
        Self::with_base_url(BASE, HOST)
    }
}

impl ActiveFires {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        ActiveFires { descriptor: descriptor(host), url: format!("{}{FILE}", base.trim_end_matches('/')), anchors: Mutex::default() }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "NASA FIRMS Active fires".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "NASA FIRMS".into(),
        provider_url: "https://firms.modaps.eosdis.nasa.gov".into(),
        description: "Fires of the last 30 hours, seen by the VIIRS instrument of the NOAA-20 satellite, with their radiated power.".into(),
        documentation_url: "https://www.earthdata.nasa.gov/data/tools/firms/active-fire-data-attributes-modis-viirs".into(),
        license: License {
            name: "NASA open data".into(),
            url: Some("https://www.earthdata.nasa.gov/data/tools/firms/faq".into()),
            attribution: "We acknowledge the use of data from NASA's Fire Information for Resource Management System (FIRMS)".into(),
            attribution_url: Some("https://firms.modaps.eosdis.nasa.gov".into()),
        },
        coverage: Coverage { description: "Worldwide, about two passes a day".into(), bbox: BBox::WORLD },
        kinds: vec![kinds::FIRE.into()],
        update_interval_secs: 3600,
        min_interval_secs: 1800,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy::open(Some(7)),
        freshness: Freshness { current_within_secs: 6 * 3600, stale_after_secs: 24 * 3600 },
        layers: vec![LayerSpec {
            id: "active-fires".into(),
            title: "Active fires".into(),
            kind: kinds::FIRE.into(),
            group: "Natural events".into(),
            style: LayerStyle {
                color: "#ff7a3d".into(),
                shape: "flame".into(),
                radius_by_value: vec![[0.0, 3.0], [30.0, 5.0], [150.0, 8.0], [500.0, 12.0], [2000.0, 18.0]],
                color_by_value: vec![
                    (0.0, "#e8a75a".into()),
                    (30.0, "#ff8f45".into()),
                    (150.0, "#ff5a36".into()),
                    (500.0, "#e02b2b".into()),
                ],
            },
            visible_by_default: true,
            window_hours: None,
            // Of the 13,873 fires in the file of 22 December 2026, 487 reach 150 MW and 3,042 reach
            // 30 MW. Other seasons will differ.
            zoom: ZoomRule { min_value: vec![[0.0, 150.0], [3.0, 30.0], [6.0, 0.0]], ..Default::default() },
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::Latest,
        on_demand: None,
        known_limitations: vec![
            "Any strong source of heat is listed, also volcanoes, gas flares and steelworks.".into(),
            "Clouds and thick smoke hide fires, and fires between two passes are missed.".into(),
            "One marker stands for all detections within about 17 km; its power is that of the strongest pass.".into(),
        ],
    }
}

/// Row and column of a grid cell, counted from the equator northwards and from Greenwich eastwards.
type Cell = (i32, i32);

/// The middle cells of the fires in the last file.
#[derive(Default)]
pub struct Anchors(HashSet<Cell>);

fn cell(lon: f64, lat: f64) -> Cell {
    ((lat * CELLS_PER_DEGREE).floor() as i32, wrapped((lon * CELLS_PER_DEGREE).floor() as i32))
}

/// Columns continue across the antimeridian.
fn wrapped(column: i32) -> i32 {
    (column + CELLS_AROUND / 2).rem_euclid(CELLS_AROUND) - CELLS_AROUND / 2
}

fn around((row, column): Cell) -> impl Iterator<Item = Cell> {
    (-1..=1).flat_map(move |dy| (-1..=1).map(move |dx| (row + dy, wrapped(column + dx))))
}

/// The south-west corner of the cell.
fn key((row, column): Cell) -> String {
    format!("{:.2},{:.2}", f64::from(row) / CELLS_PER_DEGREE, f64::from(column) / CELLS_PER_DEGREE)
}

struct Detection {
    lon: f64,
    lat: f64,
    megawatts: f64,
    at: Timestamp,
    high_confidence: bool,
}

struct Columns {
    latitude: usize,
    longitude: usize,
    date: usize,
    time: usize,
    confidence: usize,
    power: usize,
}

impl Columns {
    fn find(header: &csv::StringRecord) -> Result<Self, ConnectorError> {
        let at = |name: &str| {
            header.iter().position(|h| h == name).ok_or_else(|| ConnectorError::schema(format!("the column `{name}` is missing")))
        };
        Ok(Columns {
            latitude: at("latitude")?,
            longitude: at("longitude")?,
            date: at("acq_date")?,
            time: at("acq_time")?,
            confidence: at("confidence")?,
            power: at("frp")?,
        })
    }
}

/// Parses the file and joins its detections. `anchors` are those of the last file and become those
/// of this one.
pub fn parse_fires(body: &[u8], now: Timestamp, anchors: &mut Anchors) -> Result<Batch, ConnectorError> {
    let mut reader = csv::Reader::from_reader(body);
    let columns = Columns::find(reader.headers().map_err(ConnectorError::schema)?)?;
    let mut batch = Batch { complete: true, ..Default::default() };
    let mut cells: HashMap<Cell, Vec<Detection>> = HashMap::new();
    let mut row = csv::StringRecord::new();
    loop {
        match reader.read_record(&mut row) {
            Ok(false) => break,
            Ok(true) => {}
            Err(e) => {
                batch.rejected.push(e.to_string());
                continue;
            }
        }
        match detection(&row, &columns, now) {
            Ok(Some(d)) => {
                batch.data_timestamp = batch.data_timestamp.max(Some(d.at));
                if d.at > now - Duration::hours(HOURS) {
                    cells.entry(cell(d.lon, d.lat)).or_default().push(d);
                }
            }
            Ok(None) => {}
            Err(e) => {
                batch.rejected.push(format!("line {}: {e}", row.position().map_or(0, |p| p.line())));
                // Whatever fire this belongs to is not over just because the row is damaged.
                if let Ok((lon, lat)) = position(&row, &columns) {
                    batch.unread_keys.extend(around(cell(lon, lat)).map(key));
                }
            }
        }
    }
    if cells.is_empty() {
        return Err(ConnectorError::schema(match (batch.data_timestamp, batch.rejected.first()) {
            (Some(t), _) => format!("the newest detection is from {t}"),
            (None, Some(reason)) => format!("no detection could be read; first: {reason}"),
            (None, None) => "the file lists no detection".to_owned(),
        }));
    }

    let mut strongest: Vec<(bool, f64, Cell)> =
        cells.iter().map(|(c, seen)| (!anchors.0.contains(c), -seen.iter().map(|d| d.megawatts).sum::<f64>(), *c)).collect();
    strongest.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    anchors.0.clear();
    for (_, _, middle) in strongest {
        if !cells.contains_key(&middle) {
            continue; // Another fire took it already.
        }
        let seen: Vec<Detection> = around(middle).filter_map(|c| cells.remove(&c)).flatten().collect();
        batch.records.push(fire(middle, seen, now).map_err(ConnectorError::schema)?);
        anchors.0.insert(middle);
    }
    Ok(batch)
}

fn position(row: &csv::StringRecord, c: &Columns) -> Result<(f64, f64), String> {
    let number = |i: usize| row.get(i).unwrap_or_default().trim().parse::<f64>().map_err(|e| format!("position: {e}"));
    let (lon, lat) = (number(c.longitude)?, number(c.latitude)?);
    Geometry::point(lon, lat).map_err(|e| e.to_string())?;
    Ok((lon, lat))
}

/// `None` for low confidence, which mostly means sunlight glittering on water or bare ground.
fn detection(row: &csv::StringRecord, c: &Columns, now: Timestamp) -> Result<Option<Detection>, String> {
    let text = |i: usize| row.get(i).unwrap_or_default().trim();
    let high_confidence = match text(c.confidence) {
        "low" => return Ok(None),
        "nominal" => false,
        "high" => true,
        other => return Err(format!("unknown confidence `{other}`")),
    };
    let (lon, lat) = position(row, c)?;
    let megawatts: f64 = text(c.power).parse().map_err(|e| format!("radiative power: {e}"))?;
    if !megawatts.is_finite() || megawatts < 0.0 {
        return Err(format!("impossible radiative power {megawatts}"));
    }
    let time: u32 = text(c.time).parse().map_err(|e| format!("time: {e}"))?;
    let at = text(c.date)
        .parse::<NaiveDate>()
        .ok()
        .and_then(|d| d.and_hms_opt(time / 100, time % 100, 0))
        .ok_or_else(|| format!("the time {} {} does not exist", text(c.date), text(c.time)))?
        .and_utc();
    if at > now + Duration::hours(1) {
        return Err(format!("its time {at} is in the future"));
    }
    Ok(Some(Detection { lon, lat, megawatts, at, high_confidence }))
}

fn fire(middle: Cell, mut seen: Vec<Detection>, now: Timestamp) -> Result<Record, String> {
    seen.sort_unstable_by_key(|d| d.at);
    let (first, last) = (seen[0].at, seen[seen.len() - 1].at);
    // Power is a momentary value: the same fire seen twice does not burn twice as strongly. So it is
    // added up within one pass of the satellite, and the strongest pass counts.
    let (mut strongest, mut pass, mut before) = (0.0f64, 0.0, first);
    let (mut weight, mut east, mut north) = (0.0, 0.0, 0.0);
    let west = f64::from(middle.1) / CELLS_PER_DEGREE;
    for d in &seen {
        if d.at - before > Duration::minutes(SAME_PASS_MINUTES) {
            pass = 0.0;
        }
        pass += d.megawatts;
        before = d.at;
        strongest = strongest.max(pass);
        // Measured from the middle cell, so that 179.9° and -179.9° are neighbours. The small extra
        // weight gives a centre to a fire without any power, too.
        let w = d.megawatts + 0.001;
        weight += w;
        east += w * ((d.lon - west + 540.0).rem_euclid(360.0) - 180.0);
        north += w * d.lat;
    }
    let count = seen.len();
    let title = if count == 1 { "Fire, 1 detection".to_owned() } else { format!("Fire, {count} detections") };
    let mut r = Record::new(ID, key(middle), kinds::FIRE, title, last, now);
    let lon = normalize_longitude(round(west + east / weight, 3));
    r.geometry = Some(Geometry::point(lon, round(north / weight, 3)).map_err(|e| e.to_string())?);
    r.value = Some(round(strongest, 1));
    r.unit = Some("MW".into());
    r.quality = Some(if seen.iter().any(|d| d.high_confidence) { "high" } else { "nominal" }.into());
    let text = |t: Timestamp| t.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    Ok(r.with_attr("detections", count).with_attr("first_seen", text(first)).with_attr("last_seen", text(last)))
}

#[async_trait]
impl Connector for ActiveFires {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        match ctx.http.get_if_changed(&self.url).await? {
            Fetched::NotModified => Ok(FetchOutcome::NotModified),
            Fetched::Body(b) => {
                let mut anchors = self.anchors.lock().expect("anchor lock");
                parse_fires(&b, ctx.now, &mut anchors).map(FetchOutcome::Updated).inspect_err(|_| ctx.http.forget(&self.url))
            }
        }
    }
}
