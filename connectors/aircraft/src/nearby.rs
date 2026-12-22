//! Aircraft around the middle of the view, from adsb.lol.

use crate::{FEET, LIMITS, MAX_AGE_SECS, Report, flight_number, is_airliner, layer, only_to_look_at};
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use serde::Deserialize;
use serde_json::Value;

pub const ID: &str = "aircraft-nearby";
/// The largest circle the service answers for, in nautical miles.
const RADIUS_NM: u32 = 250;
const KNOTS: f64 = 1.852;

const MILITARY: u64 = 1;
/// The owner uses a changing address, or asked the authority not to be shown.
const PRIVATE: u64 = 4 | 8;

pub struct NearbyAircraft {
    descriptor: SourceDescriptor,
    base: String,
}

impl Default for NearbyAircraft {
    fn default() -> Self {
        Self::with_base_url("https://api.adsb.lol", "api.adsb.lol")
    }
}

impl NearbyAircraft {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        NearbyAircraft { base: base.trim_end_matches('/').to_owned(), descriptor: descriptor(host) }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "Aircraft nearby".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "adsb.lol".into(),
        provider_url: "https://www.adsb.lol".into(),
        description: "Aircraft within 460 km of the middle of the map, received by volunteers.".into(),
        documentation_url: "https://api.adsb.lol/docs".into(),
        license: License {
            name: "ODbL 1.0".into(),
            url: Some("https://opendatacommons.org/licenses/odbl/1-0/".into()),
            attribution: "Aircraft: adsb.lol (ODbL)".into(),
            attribution_url: Some("https://www.adsb.lol".into()),
        },
        coverage: Coverage { description: "Worldwide where volunteers run receivers".into(), bbox: BBox::WORLD },
        kinds: vec![kinds::AIRCRAFT.into()],
        update_interval_secs: 60,
        min_interval_secs: 10,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: only_to_look_at(),
        freshness: Freshness { current_within_secs: 180, stale_after_secs: 900 },
        layers: vec![layer("aircraft-nearby", "Aircraft with flight numbers", ZoomRule::from(6.0))],
        lifecycle: Lifecycle::Ready,
        simulated: false,
        keeps: Keeps::Nothing,
        // The service allows 500 requests a day for each address; something is left for others there.
        on_demand: Some(OnDemand { cell_deg: 2.0, keep_secs: 45, per_day: 450 }),
        known_limitations: LIMITS.map(str::to_owned).into(),
    }
}

#[async_trait]
impl Connector for NearbyAircraft {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch_area(&self, ctx: &FetchContext, area: BBox) -> Result<FetchOutcome, ConnectorError> {
        let [lon, lat] = area.center();
        let body = ctx.http.get(&format!("{}/v2/point/{lat:.2}/{lon:.2}/{RADIUS_NM}", self.base)).await?;
        parse(&body).map(FetchOutcome::Updated)
    }
}

#[derive(Deserialize)]
struct Answer {
    ac: Vec<Value>,
    /// Milliseconds since 1970.
    now: i64,
}

/// Only what is needed is read, so that nothing else can slip through.
#[derive(Deserialize)]
struct Aircraft {
    hex: String,
    flight: Option<String>,
    r: Option<String>,
    t: Option<String>,
    #[serde(rename = "dbFlags", default)]
    flags: u64,
    /// A number of feet or `ground`.
    alt_baro: Option<Value>,
    gs: Option<f64>,
    track: Option<f64>,
    baro_rate: Option<f64>,
    category: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
    seen_pos: Option<f64>,
}

pub fn parse(body: &[u8]) -> Result<Batch, ConnectorError> {
    let a: Answer = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    let now = Timestamp::from_timestamp_millis(a.now).ok_or_else(|| ConnectorError::schema("the time is out of range"))?;
    let mut batch = Batch { data_timestamp: Some(now), ..Default::default() };
    for (i, v) in a.ac.into_iter().enumerate() {
        match serde_json::from_value::<Aircraft>(v) {
            Ok(a) => batch.moving.extend(report(a, now).and_then(Report::into_moving)),
            Err(e) => batch.rejected.push(format!("aircraft {}: {e}", i + 1)),
        }
    }
    Ok(batch)
}

fn report(a: Aircraft, now: Timestamp) -> Option<Report> {
    // B are gliders, balloons, parachutists and drones, C vehicles on the ground.
    let flies = a.category.as_deref().is_none_or(|c| c.starts_with('A'));
    if a.flags & (MILITARY | PRIVATE) != 0 || !flies {
        return None;
    }
    let altitude = match a.alt_baro? {
        Value::Number(n) => n.as_f64()?,
        _ => return None, // On the ground.
    };
    let age = a.seen_pos.unwrap_or(0.0);
    if age > MAX_AGE_SECS as f64 {
        return None;
    }
    let kind = a.t.filter(|t| is_airliner(t));
    let registration = a.r.unwrap_or_default().replace('-', "");
    let flight = a.flight.as_deref().and_then(flight_number).filter(|f| kind.is_some() && *f != registration);
    Some(Report {
        key: a.hex,
        lon: a.lon?,
        lat: a.lat?,
        seen_at: now - Duration::milliseconds((age * 1000.0) as i64),
        flight,
        aircraft_type: kind,
        heading: a.track,
        altitude_m: Some(altitude * FEET),
        speed_kmh: a.gs.map(|v| v * KNOTS),
        climb_m_s: a.baro_rate.map(|v| v * FEET / 60.0),
    })
}
