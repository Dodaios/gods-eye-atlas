//! All aircraft in the air at one moment, from the OpenSky Network.

use crate::{LIMITS, MAX_AGE_SECS, Report, layer, only_to_look_at};
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use serde::Deserialize;
use serde_json::Value;

pub const ID: &str = "aircraft-world";

pub struct WorldAircraft {
    descriptor: SourceDescriptor,
    base: String,
}

impl Default for WorldAircraft {
    fn default() -> Self {
        Self::with_base_url("https://opensky-network.org", "opensky-network.org")
    }
}

impl WorldAircraft {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        WorldAircraft { base: base.trim_end_matches('/').to_owned(), descriptor: descriptor(host) }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    let mut known_limitations: Vec<_> = LIMITS.map(str::to_owned).into();
    known_limitations.extend([
        "The service allows one picture of the whole Earth every quarter of an hour without an account.".to_owned(),
        "It does not say which aircraft are military or private, so none has a name here.".to_owned(),
        "OpenSky allows private and non-profit use. Commercial use needs its consent, and so does every live product or automated service, also a non-profit one.".to_owned(),
        "It refuses requests from many data centres.".to_owned(),
    ]);
    SourceDescriptor {
        id: ID.into(),
        name: "Aircraft worldwide".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "The OpenSky Network".into(),
        provider_url: "https://opensky-network.org".into(),
        description: "Every aircraft in the air that volunteers received within the last minute.".into(),
        documentation_url: "https://openskynetwork.github.io/opensky-api/rest.html".into(),
        license: License {
            name: "OpenSky terms of use, for non-commercial use".into(),
            url: Some("https://opensky-network.org/about/terms-of-use".into()),
            attribution: "Aircraft: The OpenSky Network".into(),
            attribution_url: Some("https://opensky-network.org".into()),
        },
        coverage: Coverage { description: "Worldwide where volunteers run receivers".into(), bbox: BBox::WORLD },
        kinds: vec![kinds::AIRCRAFT.into()],
        // 400 credits a day, four for the whole Earth.
        update_interval_secs: 900,
        min_interval_secs: 900,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: only_to_look_at(),
        freshness: Freshness { current_within_secs: 1200, stale_after_secs: 3600 },
        layers: vec![layer(
            "aircraft",
            "Aircraft in the air",
            ZoomRule { replaced_by: Some("aircraft-nearby".into()), ..Default::default() },
        )],
        // The terms ask for a licence where the FAQ allows private use, so a person has to decide.
        lifecycle: Lifecycle::RequiresReview,
        simulated: false,
        keeps: Keeps::Nothing,
        on_demand: None,
        known_limitations,
    }
}

#[async_trait]
impl Connector for WorldAircraft {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        parse(&ctx.http.get(&format!("{}/api/states/all?extended=1", self.base)).await?).map(FetchOutcome::Updated)
    }
}

#[derive(Deserialize)]
struct Answer {
    time: i64,
    /// `null` if there is nothing.
    states: Option<Vec<Vec<Value>>>,
}

pub fn parse(body: &[u8]) -> Result<Batch, ConnectorError> {
    let a: Answer = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    let time = Timestamp::from_timestamp(a.time, 0).ok_or_else(|| ConnectorError::schema("the time is out of range"))?;
    // An empty sky over the whole Earth is a fault of the answer, not news.
    let states = a.states.filter(|s| !s.is_empty()).ok_or_else(|| ConnectorError::schema("no aircraft at all"))?;
    let mut batch = Batch { data_timestamp: Some(time), ..Default::default() };
    for (i, s) in states.iter().enumerate() {
        if s.len() < 12 {
            batch.rejected.push(format!("aircraft {}: {} columns", i + 1, s.len()));
            continue;
        }
        batch.moving.extend(report(s, a.time).and_then(Report::into_moving));
    }
    if batch.moving.is_empty() {
        return Err(ConnectorError::schema("no aircraft with a position"));
    }
    Ok(batch)
}

/// The columns are described at <https://openskynetwork.github.io/opensky-api/rest.html#response>.
fn report(s: &[Value], time: i64) -> Option<Report> {
    let n = |i: usize| s.get(i).and_then(Value::as_f64);
    let on_ground = s[8].as_bool().unwrap_or(false);
    // 9 to 12 and 14 are gliders, balloons, parachutists, ultralights and drones; above that are
    // vehicles and masts.
    let flies = s.get(17).and_then(Value::as_i64).is_none_or(|c| (0..=8).contains(&c) || c == 13);
    let seen = s[3].as_i64()?;
    if on_ground || !flies || time - seen > MAX_AGE_SECS {
        return None;
    }
    Some(Report {
        key: s[0].as_str()?.to_owned(),
        lon: n(5)?,
        lat: n(6)?,
        seen_at: Timestamp::from_timestamp(seen, 0)?,
        flight: None,
        aircraft_type: None,
        heading: n(10),
        altitude_m: n(7).or(n(13)),
        speed_kmh: n(9).map(|v| v * 3.6),
        climb_m_s: n(11),
    })
}
