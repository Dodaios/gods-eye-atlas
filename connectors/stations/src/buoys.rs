//! The newest measurements of buoys and coastal stations, all in one file.
//!
//! File: <https://www.ndbc.noaa.gov/data/latest_obs/latest_obs.txt>, columns described at
//! <https://www.ndbc.noaa.gov/faq/measdes.shtml>. `MM` stands for a missing value.

use crate::{BUOY_ID as ID, fetch_file, not_from_the_future, public_domain, some_records};
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use chrono::NaiveDate;

const BASE: &str = "https://www.ndbc.noaa.gov";
const HOST: &str = "www.ndbc.noaa.gov";
const FILE: &str = "/data/latest_obs/latest_obs.txt";
/// Some buoys only report every few hours by satellite.
const VALID_HOURS: i64 = 6;

pub struct OceanBuoys {
    descriptor: SourceDescriptor,
    url: String,
}

impl Default for OceanBuoys {
    fn default() -> Self {
        Self::with_base_url(BASE, HOST)
    }
}

impl OceanBuoys {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        OceanBuoys { descriptor: descriptor(host), url: format!("{}{FILE}", base.trim_end_matches('/')) }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "NDBC Ocean buoys".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "NOAA National Data Buoy Center".into(),
        provider_url: "https://www.ndbc.noaa.gov".into(),
        description: "Waves, water temperature and wind measured by about 800 buoys and coastal stations.".into(),
        documentation_url: "https://www.ndbc.noaa.gov/faq/measdes.shtml".into(),
        license: public_domain("Buoy data: NOAA National Data Buoy Center", "https://www.ndbc.noaa.gov"),
        coverage: Coverage { description: "Oceans and large lakes, densest around North America".into(), bbox: BBox::WORLD },
        kinds: vec![kinds::SEA_STATE.into()],
        update_interval_secs: 900,
        min_interval_secs: 300,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy::open(Some(3)),
        freshness: Freshness { current_within_secs: 2 * 3600, stale_after_secs: 6 * 3600 },
        layers: vec![LayerSpec {
            id: "ocean-buoys".into(),
            title: "Ocean buoys".into(),
            kind: kinds::SEA_STATE.into(),
            group: "Hydrology".into(),
            // Metres, degrees and metres per second share this layer, so the value sets no colour.
            style: LayerStyle { color: "#4fb3bf".into(), shape: "drop".into(), radius_by_value: vec![], color_by_value: vec![] },
            visible_by_default: true,
            window_hours: None,
            zoom: ZoomRule::from(3.0),
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::Latest,
        on_demand: None,
        known_limitations: vec![
            "Most stations do not measure waves; the value shown is then the water temperature or the wind.".into(),
            "Values are checked automatically only, and stations are named by their number.".into(),
        ],
    }
}

struct Columns<'a>(Vec<&'a str>);

impl Columns<'_> {
    fn find(&self, name: &str) -> Result<usize, String> {
        self.0.iter().position(|c| *c == name).ok_or_else(|| format!("the column `{name}` is missing"))
    }
}

pub fn parse_buoys(body: &[u8], now: Timestamp) -> Result<Batch, ConnectorError> {
    let text = std::str::from_utf8(body).map_err(ConnectorError::schema)?;
    let mut lines = text.lines();
    let header = lines.next().and_then(|l| l.strip_prefix('#')).ok_or_else(|| ConnectorError::schema("the file has no header"))?;
    // `MM` is the month and `mm` the minute, so case matters.
    let columns = Columns(header.split_whitespace().collect());
    for name in ["STN", "LAT", "LON", "YYYY", "MM", "DD", "hh", "mm", "WDIR", "WSPD", "GST", "WVHT", "DPD", "PRES", "ATMP", "WTMP"] {
        columns.find(name).map_err(ConnectorError::schema)?;
    }
    let mut batch = Batch::default();
    let mut newest = None;
    for line in lines.filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        let row: Vec<&str> = line.split_whitespace().collect();
        match station(&row, &columns, now) {
            Ok((at, r)) => {
                newest = newest.max(Some(at));
                batch.records.extend(r.filter(|_| at > now - Duration::hours(VALID_HOURS)));
            }
            Err(e) => batch.rejected.push(format!("{}: {e}", row[0])),
        }
    }
    some_records(batch, newest)
}

/// The time of a row, and its record unless every measurement is missing.
fn station(row: &[&str], columns: &Columns, now: Timestamp) -> Result<(Timestamp, Option<Record>), String> {
    if row.len() != columns.0.len() {
        return Err(format!("{} columns instead of {}", row.len(), columns.0.len()));
    }
    let number = |name: &str| match row[columns.find(name)?] {
        "MM" => Ok(None),
        s => s.parse::<f64>().ok().filter(|v| v.is_finite()).map(Some).ok_or_else(|| format!("{name} `{s}` is not a number")),
    };
    let part = |name: &str| row[columns.find(name)?].parse::<u32>().map_err(|e| format!("{name}: {e}"));
    let at = NaiveDate::from_ymd_opt(part("YYYY")? as i32, part("MM")?, part("DD")?)
        .and_then(|d| d.and_hms_opt(part("hh").ok()?, part("mm").ok()?, 0))
        .ok_or("the time does not exist")?
        .and_utc();
    let at = not_from_the_future(at, now)?;

    let waves = number("WVHT")?;
    let water = number("WTMP")?;
    let wind = number("WSPD")?;
    let air = number("ATMP")?;
    let pressure = number("PRES")?;
    if [waves, water, wind, air, pressure].iter().all(Option::is_none) {
        return Ok((at, None));
    }
    let id = row[columns.find("STN")?];
    // Numbers belong to buoys, a few of them platforms; names in letters to stations on the coast.
    let what = if id.starts_with(|c: char| c.is_ascii_digit()) { "Buoy" } else { "Coastal station" };
    let mut r = Record::new(ID, id, kinds::SEA_STATE, format!("{what} {id}"), at, now);
    let (lon, lat) = (number("LON")?.ok_or("no longitude")?, number("LAT")?.ok_or("no latitude")?);
    r.geometry = Some(Geometry::point(lon, lat).map_err(|e| e.to_string())?);
    r.valid_from = Some(at);
    r.valid_to = Some(at + Duration::hours(VALID_HOURS));
    r.url = Some(format!("https://www.ndbc.noaa.gov/station_page.php?station={id}"));
    let shown = [(waves, "m", "wave height"), (water, "°C", "water temperature"), (wind, "m/s", "wind speed")];
    let shown = shown.into_iter().find(|s| s.0.is_some());
    r.value = shown.and_then(|s| s.0);
    r.unit = shown.map(|s| s.1.into());
    let r = r
        .with_attr("shown", shown.map(|s| s.2))
        .with_attr("station", id)
        .with_attr("wave_height_m", waves)
        // Buoys around Korea write a period of zero for "not measured"; no wave has one.
        .with_attr("wave_period_s", number("DPD")?.filter(|p| *p > 0.0))
        .with_attr("water_temperature_c", water)
        .with_attr("air_temperature_c", air)
        .with_attr("wind_speed", wind)
        .with_attr("wind_gust", number("GST")?)
        // Calm air comes from nowhere.
        .with_attr("wind_direction", number("WDIR")?.filter(|_| wind != Some(0.0)))
        .with_attr("pressure_hpa", pressure);
    Ok((at, Some(r)))
}

#[async_trait]
impl Connector for OceanBuoys {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        fetch_file(ctx, &self.url, parse_buoys).await
    }
}
