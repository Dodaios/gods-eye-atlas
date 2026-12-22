//! Weather reports (METAR) of airports worldwide, all in one file.
//!
//! File: <https://aviationweather.gov/data/cache/metars.cache.csv.gz>, described at
//! <https://aviationweather.gov/data/api/>. It holds the newest report of every station and is
//! rewritten every minute.

use crate::{AIRPORT_ID as ID, fetch_file, not_from_the_future, public_domain, round, some_records, words};
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use flate2::read::MultiGzDecoder;
use std::borrow::Cow;
use std::io::Read;

const BASE: &str = "https://aviationweather.gov";
const HOST: &str = "aviationweather.gov";
const FILE: &str = "/data/cache/metars.cache.csv.gz";
/// Reports are due every hour; after three, a station has fallen silent.
const VALID_HOURS: i64 = 3;
/// The file has 1.1 MB unpacked.
const MAX_UNPACKED: u64 = 32 * 1024 * 1024;

const METRES_PER_SECOND: f64 = 0.514_444;
const KM_PER_MILE: f64 = 1.609_344;
const HPA_PER_INCH: f64 = 33.863_9;

pub struct AirportWeather {
    descriptor: SourceDescriptor,
    url: String,
}

impl Default for AirportWeather {
    fn default() -> Self {
        Self::with_base_url(BASE, HOST)
    }
}

impl AirportWeather {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        AirportWeather { descriptor: descriptor(host), url: format!("{}{FILE}", base.trim_end_matches('/')) }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "Airport weather".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "NOAA/NWS Aviation Weather Center".into(),
        provider_url: "https://aviationweather.gov".into(),
        description: "Temperature, wind, visibility, clouds and air pressure measured at about 5,300 airports worldwide.".into(),
        documentation_url: "https://aviationweather.gov/data/api/".into(),
        license: public_domain("Weather reports: NOAA/NWS Aviation Weather Center", "https://aviationweather.gov"),
        coverage: Coverage { description: "Airports worldwide that share their reports; few over the oceans".into(), bbox: BBox::WORLD },
        kinds: vec![kinds::STATION_WEATHER.into()],
        update_interval_secs: 600,
        min_interval_secs: 300,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy::open(Some(3)),
        freshness: Freshness { current_within_secs: 1800, stale_after_secs: 3 * 3600 },
        layers: vec![LayerSpec {
            id: "airport-weather".into(),
            title: "Airport weather".into(),
            kind: kinds::STATION_WEATHER.into(),
            group: "Weather".into(),
            style: LayerStyle {
                color: "#8fb8de".into(),
                shape: "circle".into(),
                radius_by_value: vec![],
                color_by_value: vec![
                    (-90.0, "#9a86d6".into()),
                    (-20.0, "#6a8ee0".into()),
                    (-10.0, "#63a9e6".into()),
                    (0.0, "#6cc4cf".into()),
                    (10.0, "#7fc68a".into()),
                    (20.0, "#e3c65b".into()),
                    (30.0, "#ec8c45".into()),
                    (38.0, "#e2483d".into()),
                ],
            },
            visible_by_default: true,
            window_hours: None,
            zoom: ZoomRule::from(5.0),
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::Latest,
        on_demand: None,
        known_limitations: vec![
            "Stations are named by their code only; some, mostly military, do not state their position.".into(),
            "Many stations report whole degrees, and visibility only up to 10 km or 10 miles.".into(),
        ],
    }
}

/// Positions of the columns. The clouds take up to four pairs of columns with the same two names.
struct Columns {
    raw: usize,
    station: usize,
    time: usize,
    latitude: usize,
    longitude: usize,
    temperature: usize,
    wind_direction: usize,
    wind_speed: usize,
    wind_gust: usize,
    visibility: usize,
    altimeter: usize,
    sea_level_pressure: usize,
    weather: usize,
    sky: Vec<usize>,
}

impl Columns {
    fn find(header: &csv::StringRecord) -> Result<Self, ConnectorError> {
        let at = |name: &str| {
            header.iter().position(|h| h == name).ok_or_else(|| ConnectorError::schema(format!("the column `{name}` is missing")))
        };
        at("sky_cover")?;
        Ok(Columns {
            raw: at("raw_text")?,
            station: at("station_id")?,
            time: at("observation_time")?,
            latitude: at("latitude")?,
            longitude: at("longitude")?,
            temperature: at("temp_c")?,
            wind_direction: at("wind_dir_degrees")?,
            wind_speed: at("wind_speed_kt")?,
            wind_gust: at("wind_gust_kt")?,
            visibility: at("visibility_statute_mi")?,
            altimeter: at("altim_in_hg")?,
            sea_level_pressure: at("sea_level_pressure_mb")?,
            weather: at("wx_string")?,
            sky: header.iter().enumerate().filter(|(_, h)| *h == "sky_cover").map(|(i, _)| i).collect(),
        })
    }
}

fn unpack(body: &[u8]) -> Result<Cow<'_, [u8]>, ConnectorError> {
    // A server that declares the compression has it undone on the way.
    if !body.starts_with(&[0x1f, 0x8b]) {
        return Ok(body.into());
    }
    let mut out = Vec::with_capacity(body.len() * 5);
    MultiGzDecoder::new(body).take(MAX_UNPACKED + 1).read_to_end(&mut out).map_err(|e| ConnectorError::schema(format!("gzip: {e}")))?;
    if out.len() as u64 > MAX_UNPACKED {
        return Err(ConnectorError::TooLarge(MAX_UNPACKED as usize));
    }
    Ok(out.into())
}

/// Parses the file, packed or not. Stations that fell silent are left out.
pub fn parse_metars(body: &[u8], now: Timestamp) -> Result<Batch, ConnectorError> {
    let text = unpack(body)?;
    let mut reader = csv::Reader::from_reader(&*text);
    let columns = Columns::find(reader.headers().map_err(ConnectorError::schema)?)?;
    let mut batch = Batch::default();
    let mut newest = None;
    for row in reader.records() {
        let row = match row {
            Ok(row) => row,
            Err(e) => {
                batch.rejected.push(e.to_string());
                continue;
            }
        };
        match station(&row, &columns, now) {
            Ok(r) => {
                newest = newest.max(Some(r.event_time));
                if r.event_time > now - Duration::hours(VALID_HOURS) {
                    batch.records.push(r);
                }
            }
            Err(e) => batch.rejected.push(format!("{}: {e}", row.get(columns.station).unwrap_or("station without a code"))),
        }
    }
    some_records(batch, newest)
}

fn station(row: &csv::StringRecord, c: &Columns, now: Timestamp) -> Result<Record, String> {
    let text = |i: usize| row.get(i).map(str::trim).filter(|s| !s.is_empty());
    let number = |i: usize| text(i).map(|s| s.parse::<f64>().map_err(|_| format!("`{s}` is not a number"))).transpose();
    let code = text(c.station).ok_or("no code")?;
    let time = text(c.time).ok_or("no time")?;
    let at = DateTime::parse_from_rfc3339(time).map_err(|e| format!("time `{time}`: {e}"))?.to_utc();
    let at = not_from_the_future(at, now)?;
    // What follows the word RMK repeats parts of the report in other units.
    let report = text(c.raw).unwrap_or_default().split(" RMK").next().unwrap_or_default();
    let says = |word: &str| report.split_whitespace().any(|w| w == word);

    let mut r = Record::new(ID, code, kinds::STATION_WEATHER, format!("Weather station {code}"), at, now);
    r.geometry = match (number(c.latitude)?, number(c.longitude)?) {
        // -99.99 stands for a position the provider does not know.
        (Some(lat), Some(lon)) if lat > -99.0 => Some(Geometry::point(lon, lat).map_err(|e| e.to_string())?),
        _ => None,
    };
    r.valid_from = Some(at);
    r.valid_to = Some(at + Duration::hours(VALID_HOURS));
    r.value = number(c.temperature)?;
    r.unit = r.value.map(|_| "°C".into());

    let speed = number(c.wind_speed)?;
    let blows = speed.is_some_and(|s| s > 0.0);
    // Zero is written for calm air and for a wind that keeps turning; north is 360.
    let direction = number(c.wind_direction)?.filter(|d| blows && *d > 0.0);
    let turns = blows && direction.is_none() && report.split_whitespace().any(|w| w.starts_with("VRB"));
    let (visibility, or_more) = match text(c.visibility) {
        // Both are the largest value a station can write: 9999 metres, or 10 miles.
        Some("6+") => (Some(10.0), true),
        Some("10+") => (Some(16.0), true),
        Some(s) => {
            let km = s.trim_end_matches('+').parse::<f64>().map_err(|_| format!("visibility `{s}` is not a number"))? * KM_PER_MILE;
            (Some(round(km, if km < 1.0 { 2 } else { 1 })), s.ends_with('+'))
        }
        None => (None, false),
    };
    // Whole hectopascals, because that is what the reports themselves hold in most countries.
    let pressure = number(c.altimeter)?.map(|inches| inches * HPA_PER_INCH).or(number(c.sea_level_pressure)?).map(|p| round(p, 0));
    let clouds = c.sky.iter().filter_map(|i| words::sky(text(*i)?)).max().map(|(_, word)| word);
    // An empty column means "none" only if the report says so. Otherwise nobody looked.
    let clouds = clouds.or_else(|| report.split_whitespace().find_map(words::no_clouds));
    let mut weather: Vec<&str> = Vec::new();
    for w in text(c.weather).unwrap_or_default().split_whitespace() {
        // The column also repeats what was over already, written with RE for "recent".
        if (says(w) || !says(&format!("RE{w}"))) && !weather.contains(&words::weather(w)) {
            weather.push(words::weather(w));
        }
    }
    if r.value.is_none() && speed.is_none() && visibility.is_none() && pressure.is_none() && clouds.is_none() && weather.is_empty() {
        return Err("the report holds no measurement".into());
    }
    let weather = (!weather.is_empty()).then_some(weather);
    Ok(r.with_attr("station", code)
        .with_attr("report_time", at.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .with_attr("wind_speed", speed.map(|s| round(s * METRES_PER_SECOND, 1)))
        .with_attr("wind_gust", number(c.wind_gust)?.map(|s| round(s * METRES_PER_SECOND, 1)))
        .with_attr("wind_direction", direction)
        .with_attr("wind_variable", turns.then_some(true))
        .with_attr("visibility_km", visibility)
        .with_attr("visibility_or_more", or_more.then_some(true))
        .with_attr("pressure_hpa", pressure)
        .with_attr("clouds", clouds)
        .with_attr("weather", weather))
}

#[async_trait]
impl Connector for AirportWeather {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        fetch_file(ctx, &self.url, parse_metars).await
    }
}
