//! Public arrivals and departures at Norwegian airports from Avinor.
//!
//! Feed: <https://asrv.avinor.no/XmlFeed/v1.0>. The feed describes scheduled services, never
//! passengers. Avinor asks clients to poll at most every three minutes, to cache, and to label the
//! data "Flight data from Avinor" with a link.

mod parse;

pub use parse::parse;

use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};

pub const ID: &str = "avinor-flights";
const BASE: &str = "https://asrv.avinor.no/XmlFeed/v1.0";

/// `(IATA code, name, longitude, latitude)` of the airports this connector can be set up for.
pub const AIRPORTS: &[(&str, &str, f64, f64)] = &[
    ("OSL", "Oslo Gardermoen", 11.1004, 60.1939),
    ("BGO", "Bergen Flesland", 5.2181, 60.2934),
    ("TRD", "Trondheim Værnes", 10.924, 63.4578),
    ("SVG", "Stavanger Sola", 5.6378, 58.8768),
    ("TOS", "Tromsø Langnes", 18.9189, 69.6833),
];

pub struct AvinorFlights {
    descriptor: SourceDescriptor,
    base: String,
    airports: Vec<String>,
}

impl Default for AvinorFlights {
    fn default() -> Self {
        Self::with_base_url(BASE, "asrv.avinor.no", &["OSL"])
    }
}

impl AvinorFlights {
    pub fn with_base_url(base: &str, host: &str, airports: &[&str]) -> Self {
        AvinorFlights { descriptor: descriptor(host), base: base.to_owned(), airports: airports.iter().map(|s| (*s).to_owned()).collect() }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "Avinor Flight Information".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "Avinor".into(),
        provider_url: "https://www.avinor.no".into(),
        description: "Scheduled arrivals and departures at Oslo Airport with published status.".into(),
        documentation_url: "https://partner.avinor.no/en/services/flight-data/".into(),
        license: License {
            name: "Avinor terms of use".into(),
            url: Some("https://partner.avinor.no/en/services/flight-data/".into()),
            attribution: "Flight data from Avinor".into(),
            attribution_url: Some("https://www.avinor.no".into()),
        },
        coverage: Coverage { description: "Oslo Airport (OSL)".into(), bbox: BBox { west: 4.0, south: 57.5, east: 31.5, north: 78.5 } },
        kinds: vec![kinds::FLIGHT.into(), "airport_activity".into()],
        update_interval_secs: 180,
        min_interval_secs: 180,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy { retention_days: Some(30), ..DataPolicy::open(None) },
        freshness: Freshness { current_within_secs: 900, stale_after_secs: 3 * 3600 },
        layers: vec![LayerSpec {
            id: "airports".into(),
            title: "Airport activity".into(),
            kind: "airport_activity".into(),
            group: "Transportation".into(),
            style: LayerStyle { color: "#e6d37a".into(), shape: "plane".into(), radius_by_value: vec![], color_by_value: vec![] },
            visible_by_default: true,
            window_hours: None,
            zoom: ZoomRule::from(3.0),
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::default(),
        on_demand: None,
        known_limitations: vec![
            "Avinor does not guarantee completeness or timeliness.".into(),
            "A missing status means that none was published, not that a flight is on time.".into(),
        ],
    }
}

#[async_trait]
impl Connector for AvinorFlights {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let mut batch = Batch::default();
        for code in &self.airports {
            let body = ctx.http.get(&format!("{}?airport={code}&TimeFrom=6&TimeTo=24", self.base)).await?;
            let part = parse(&body, ctx.now)?;
            batch.data_timestamp = batch.data_timestamp.max(part.data_timestamp);
            batch.records.extend(part.records);
            batch.rejected.extend(part.rejected);
        }
        Ok(FetchOutcome::Updated(batch))
    }
}
