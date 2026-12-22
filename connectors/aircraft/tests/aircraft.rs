use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_aircraft::{NearbyAircraft, WorldAircraft};
use wiremock::matchers::{path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const NEW_YORK: &str = include_str!("fixtures/new-york.json");
const WORLD: &str = include_str!("fixtures/world.json");

async fn ask(connector: impl Connector, area: Option<BBox>) -> Result<Batch, ConnectorError> {
    let config = FetcherConfig { attempts: 1, ..Default::default() };
    let http = Fetcher::new(NetworkPolicy::new(false), vec!["127.0.0.1".into()], config).unwrap();
    let ctx = FetchContext { http, now: chrono::Utc::now() };
    let answer = match area {
        Some(a) => connector.fetch_area(&ctx, a).await?,
        None => connector.fetch(&ctx).await?,
    };
    match answer {
        FetchOutcome::Updated(b) => Ok(b),
        FetchOutcome::NotModified => panic!("there is always news"),
    }
}

async fn server(at: &str, body: &str) -> MockServer {
    let s = MockServer::start().await;
    Mock::given(path(at)).respond_with(ResponseTemplate::new(200).set_body_string(body)).mount(&s).await;
    s
}

fn box_around(lon: f64, lat: f64) -> BBox {
    BBox { west: lon - 1.0, south: lat - 1.0, east: lon + 1.0, north: lat + 1.0 }
}

#[tokio::test]
async fn nobody_is_named_but_airlines() {
    let s = server("/v2/point/41.00/-73.00/250", NEW_YORK).await;
    let b = ask(NearbyAircraft::with_base_url(&s.uri(), "127.0.0.1"), Some(box_around(-73.0, 41.0))).await.unwrap();
    // Of seven, one stands on the ground, one is military, and one owner asked not to be shown.
    assert_eq!((b.moving.len(), b.rejected.len(), b.records.len()), (4, 0, 0));
    let named: Vec<_> = b.moving.iter().filter_map(|m| m.title.as_deref()).collect();
    assert_eq!(named, ["FDX416"], "neither registrations nor companies that fly private customers");
    let freighter = b.moving.iter().find(|m| m.title.is_some()).unwrap();
    assert_eq!((freighter.value, freighter.unit.as_deref(), freighter.heading), (Some(11580.0), Some("m"), Some(239.0)));
    assert_eq!(freighter.attributes["speed_kmh"], 772);
    assert_eq!((&freighter.attributes["aircraft_type"], &freighter.attributes["vertical"]), (&"MD11".into(), &"level".into()));
    for m in b.moving.iter().filter(|m| m.title.is_none()) {
        assert!(!m.attributes.contains_key("aircraft_type"), "a rare type would give somebody away: {m:?}");
    }
    // Whatever is shown further on, nothing of these is in it.
    let told = serde_json::to_string(&b.moving.iter().map(|m| (&m.title, &m.attributes)).collect::<Vec<_>>()).unwrap();
    for secret in ["XX", "EJA999", "E55P", "C172", "1200", "squawk"] {
        assert!(!told.contains(secret), "{secret} in {told}");
    }
}

#[tokio::test]
async fn the_whole_sky_is_read_without_names() {
    let s = MockServer::start().await;
    let answer = ResponseTemplate::new(200).set_body_string(WORLD);
    Mock::given(path("/api/states/all")).and(query_param("extended", "1")).respond_with(answer).mount(&s).await;
    let b = ask(WorldAircraft::with_base_url(&s.uri(), "127.0.0.1"), None).await.unwrap();
    // Out: on the ground, last seen five minutes ago, a parachutist, and one without a position.
    assert_eq!(b.moving.len(), 3);
    assert!(b.moving.iter().all(|m| m.title.is_none()));
    assert_eq!(b.data_timestamp.unwrap().timestamp(), 1797953400);
    let last = &b.moving[2];
    assert_eq!((last.heading, last.value, &last.attributes["vertical"]), (Some(360.0), Some(11000.0), &"descending".into()));
    assert_eq!(b.moving[0].attributes["speed_kmh"], 828);
}

#[tokio::test]
async fn damaged_answers_are_errors_and_single_faults_are_not() {
    for body in ["", "<html>", "{}", r#"{"time": 1, "states": null}"#, r#"{"time": 1, "states": []}"#] {
        let s = server("/api/states/all", body).await;
        assert!(matches!(ask(WorldAircraft::with_base_url(&s.uri(), "127.0.0.1"), None).await, Err(ConnectorError::Schema(_))), "{body}");
    }
    let body = r#"{"now": 1797953408501, "ac": [{"hex": 5}, {"hex": "a", "alt_baro": 900, "lat": 95.0, "lon": 1.0},
        {"hex": "b", "alt_baro": 900, "lat": 5.0, "lon": 1.0, "category": "B3"}, {"hex": "c", "alt_baro": 900, "lat": 5.0, "lon": 1.0}]}"#;
    let s = server("/v2/point/0.00/0.00/250", body).await;
    let b = ask(NearbyAircraft::with_base_url(&s.uri(), "127.0.0.1"), Some(box_around(0.0, 0.0))).await.unwrap();
    assert_eq!((b.moving.len(), b.rejected.len()), (1, 1), "an impossible place and a parachutist are left out");
    let s = server("/v2/point/0.00/0.00/250", r#"{"now": 1797953408501, "ac": []}"#).await;
    let empty = ask(NearbyAircraft::with_base_url(&s.uri(), "127.0.0.1"), Some(box_around(0.0, 0.0))).await.unwrap();
    assert!(empty.moving.is_empty(), "nothing over the ocean is a valid answer");
}

#[test]
fn nothing_of_them_is_kept_or_passed_on() {
    for d in [NearbyAircraft::default().descriptor().clone(), WorldAircraft::default().descriptor().clone()] {
        assert_eq!(d.keeps, Keeps::Nothing);
        for to in [Audience::LocalAi, Audience::ExternalAi, Audience::Export, Audience::PublicWeb] {
            assert!(d.policy.permits(to).is_err(), "{} to {to:?}", d.id);
        }
    }
}
