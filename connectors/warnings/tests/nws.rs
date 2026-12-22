use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_warnings::UsWeatherAlerts;
use serde_json::{Value, json};
use std::time::Duration as Wait;
use wiremock::matchers::{path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ACTIVE: &str = include_str!("fixtures/nws-active.json");
const NMZ415: &str = include_str!("fixtures/nws-zone-NMZ415.json");
const PKZ036: &str = include_str!("fixtures/nws-zone-PKZ036.json");
/// The keys of the fixture, in its order.
const SNOW: usize = 0;
const ARCTIC: usize = 1;
const SEA: usize = 2;
const FLOOD: usize = 3;
const RAIN: usize = 4;

fn alerts() -> Vec<Value> {
    let v: Value = serde_json::from_str(ACTIVE).unwrap();
    v["features"].as_array().unwrap().clone()
}

fn key(i: usize) -> String {
    alerts()[i]["properties"]["id"].as_str().unwrap().to_owned()
}

fn feed(features: &[Value]) -> String {
    json!({"type": "FeatureCollection", "features": features, "title": "x", "updated": "2026-12-22T15:28:01+00:00"}).to_string()
}

fn ok(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(body)
}

async fn zone(s: &MockServer, id: &str, answer: ResponseTemplate, times: u64) {
    Mock::given(path(format!("/zones/forecast/{id}"))).respond_with(answer).expect(times).mount(s).await;
}

struct Run {
    server: MockServer,
    connector: UsWeatherAlerts,
    http: Fetcher,
}

impl Run {
    async fn new() -> Self {
        let server = MockServer::start().await;
        let connector = UsWeatherAlerts::with_base_url(&server.uri(), "127.0.0.1");
        let config = FetcherConfig { first_backoff: Wait::from_millis(1), ..Default::default() };
        let http = Fetcher::new(NetworkPolicy::new(false), connector.descriptor().hosts.clone(), config).unwrap();
        Run { server, connector, http }
    }

    async fn fetch(&self, list: &str, now: &str) -> Result<Batch, ConnectorError> {
        let list = Mock::given(path("/alerts/active")).and(query_param("status", "actual")).respond_with(ok(list)).expect(1);
        let _only_now = list.mount_as_scoped(&self.server).await;
        let ctx = FetchContext { http: self.http.clone(), now: now.parse().unwrap() };
        self.connector.fetch(&ctx).await.map(|o| match o {
            FetchOutcome::Updated(b) => b,
            FetchOutcome::NotModified => panic!("the list is always asked for in full"),
        })
    }
}

const NOW: &str = "2026-12-22T15:30:00Z";

fn keys(b: &Batch) -> Vec<&str> {
    b.records.iter().map(|r| r.source_key.as_str()).collect()
}

fn find(b: &Batch, i: usize) -> &Record {
    b.records.iter().find(|r| r.source_key == key(i)).unwrap_or_else(|| panic!("alert {i} is missing"))
}

#[tokio::test]
async fn real_alerts_get_their_own_outline_or_that_of_their_zones() {
    let run = Run::new().await;
    zone(&run.server, "NMZ415", ok(NMZ415), 1).await;
    zone(&run.server, "PKZ036", ok(PKZ036), 1).await;
    // Two zones, one of which the service does not have; the other has the shape of a neighbour here.
    zone(&run.server, "AKZ820", ok(NMZ415), 1).await;
    zone(&run.server, "AKZ821", ResponseTemplate::new(404), 2).await;
    let b = run.fetch(ACTIVE, NOW).await.unwrap();
    assert_eq!(keys(&b), [SNOW, ARCTIC, SEA, FLOOD, RAIN].map(key), "not the replaced one and not the weak one without an outline");
    assert!(b.complete && b.unread_keys.is_empty());
    assert_eq!(b.rejected.len(), 1);
    assert!(b.rejected[0].contains("zone forecast/AKZ821") && b.rejected[0].contains("404"), "{:?}", b.rejected);
    assert_eq!(b.data_timestamp.unwrap().to_rfc3339(), "2026-12-22T15:28:01+00:00");

    let snow = find(&b, SNOW);
    assert_eq!((snow.title.as_str(), snow.value, snow.unit.as_deref()), ("Blizzard Warning", Some(4.0), None));
    assert!(snow.summary.as_ref().unwrap().starts_with("Blizzard Warning issued December 22 at 6:56AM MST until"));
    assert_eq!(snow.attributes["area"], "Sacramento Mountains Above 7500 Feet");
    assert_eq!((snow.attributes["severity"].as_str(), snow.attributes["urgency"].as_str()), (Some("Extreme"), Some("Expected")));
    assert_eq!(snow.attributes["sender"], "NWS El Paso Tx/Santa Teresa NM");
    let Some(Geometry::Polygon(rings)) = &snow.geometry else { panic!("one zone, one outline") };
    assert!(rings[0].len() > 10 && rings[0].len() < 213, "{} points", rings[0].len());

    let sea = find(&b, SEA);
    assert_eq!((sea.title.as_str(), sea.value), ("Storm Warning", Some(3.0)));
    let Some(Geometry::Polygon(rings)) = &sea.geometry else { panic!() };
    assert!(rings.len() > 1, "the islands in the strait stay holes");

    let flood = find(&b, FLOOD);
    assert_eq!(serde_json::to_value(&flood.geometry).unwrap()["coordinates"], alerts()[FLOOD]["geometry"]["coordinates"]);
    assert_eq!((find(&b, RAIN).value, find(&b, RAIN).title.as_str()), (Some(1.0), "Flood Advisory"));

    // Known zones are not asked for again, and the one that failed only after a day.
    let again = run.fetch(ACTIVE, NOW).await.unwrap();
    assert_eq!((again.records, again.rejected.len()), (b.records, 0));
    assert_eq!(run.fetch(ACTIVE, "2026-12-23T15:30:00Z").await.unwrap().rejected.len(), 1);
}

#[tokio::test]
async fn times_are_utc_and_the_end_is_that_of_the_danger() {
    let run = Run::new().await;
    zone(&run.server, "NMZ415", ok(NMZ415), 1).await;
    let list = feed(&[alerts()[SNOW].clone(), alerts()[FLOOD].clone()]);
    let b = run.fetch(&list, NOW).await.unwrap();
    let snow = find(&b, SNOW);
    // The text lapses at 16:00 in New Mexico, the storm at 17:00.
    assert_eq!(snow.attributes["expires"], "2026-12-22T23:00:00+00:00");
    assert_eq!(snow.valid_to.unwrap().to_rfc3339(), "2026-12-23T00:00:00+00:00");
    assert_eq!(snow.valid_from.unwrap().to_rfc3339(), "2026-12-22T13:56:00+00:00");
    // Until further notice: then only the text has an end.
    let flood = find(&b, FLOOD);
    assert!(!flood.attributes.contains_key("ends"));
    assert_eq!(flood.valid_to.unwrap().to_rfc3339(), "2026-12-23T15:30:00+00:00");

    let b = run.fetch(&list, "2026-12-22T23:30:00Z").await.unwrap();
    assert_eq!(b.records.len(), 2, "still a storm, although the text has lapsed");
    let b = run.fetch(&list, "2026-12-23T00:00:00Z").await.unwrap();
    assert_eq!(keys(&b), [key(FLOOD)]);
    assert!(b.complete && b.unread_keys.is_empty());
}

#[tokio::test]
async fn cancelled_alerts_and_tests_are_out() {
    let run = Run::new().await;
    let mut list = vec![alerts()[FLOOD].clone(), alerts()[FLOOD].clone(), alerts()[RAIN].clone()];
    list[0]["properties"]["messageType"] = json!("Cancel");
    list[1]["properties"]["status"] = json!("Test");
    let b = run.fetch(&feed(&list), NOW).await.unwrap();
    assert_eq!((keys(&b), b.rejected.len()), (vec![key(RAIN).as_str()], 0));
}

/// `count` alerts of one severity, each with zones of its own.
fn many(prefix: &str, severity: &str, zones: &[usize]) -> Vec<Value> {
    let alert = |(i, n): (usize, &usize)| {
        let mut a = alerts()[SNOW].clone();
        a["properties"]["id"] = json!(format!("{prefix}{i}"));
        a["properties"]["severity"] = json!(severity);
        a["properties"]["affectedZones"] =
            (0..*n).map(|z| json!(format!("https://api.weather.gov/zones/forecast/{prefix}{i}Z{z}"))).collect();
        a
    };
    zones.iter().enumerate().map(alert).collect()
}

#[tokio::test]
async fn zones_are_loaded_slowly_and_the_most_severe_warnings_come_first() {
    let run = Run::new().await;
    Mock::given(path_regex("^/zones/forecast/[A-Z0-9]+$")).respond_with(ok(NMZ415)).expect(38).mount(&run.server).await;
    let mut list = many("S", "Severe", &[20, 5, 1]);
    list.extend(many("X", "Extreme", &[2, 10]));
    let list = feed(&list);
    // 30 of 38 zones: both extreme ones, then the small severe ones, then a part of the large one.
    let b = run.fetch(&list, NOW).await.unwrap();
    assert_eq!(run.server.received_requests().await.unwrap().len(), 31);
    assert_eq!(b.records.len(), 5);
    let parts = |b: &Batch, key: &str| match &b.records.iter().find(|r| r.source_key == key).unwrap().geometry {
        Some(Geometry::MultiPolygon(m)) => m.len(),
        Some(Geometry::Polygon(_)) => 1,
        _ => 0,
    };
    assert_eq!(["X0", "X1", "S0", "S1", "S2"].map(|k| parts(&b, k)), [2, 10, 12, 5, 1]);
    let b = run.fetch(&list, NOW).await.unwrap();
    assert_eq!(parts(&b, "S0"), 20);
}

#[tokio::test]
async fn an_alert_without_a_known_zone_waits_and_is_not_over() {
    let run = Run::new().await;
    Mock::given(path_regex("^/zones/")).respond_with(ok(NMZ415)).expect(30).mount(&run.server).await;
    let b = run.fetch(&feed(&many("S", "Severe", &[30, 40])), NOW).await.unwrap();
    assert_eq!((keys(&b), &b.unread_keys[..], b.complete), (vec!["S0"], &["S1".to_owned()][..], true));
    assert_eq!(b.rejected, Vec::<String>::new());
}

#[tokio::test]
async fn a_busy_service_is_left_alone_until_the_next_refresh() {
    let run = Run::new().await;
    // Three attempts for the first zone, none for the other 29.
    let busy = Mock::given(path_regex("^/zones/")).respond_with(ResponseTemplate::new(503)).expect(3);
    let guard = busy.mount_as_scoped(&run.server).await;
    let list = feed(&many("S", "Severe", &[1; 30]));
    let b = run.fetch(&list, NOW).await.unwrap();
    assert_eq!((b.records.len(), b.unread_keys.len(), b.rejected.len()), (0, 30, 1));
    drop(guard);
    Mock::given(path_regex("^/zones/")).respond_with(ok(NMZ415)).expect(30).mount(&run.server).await;
    assert_eq!(run.fetch(&list, NOW).await.unwrap().records.len(), 30);
}

#[tokio::test]
async fn one_bad_alert_is_isolated_but_a_damaged_list_is_refused() {
    let run = Run::new().await;
    let mut list = vec![alerts()[FLOOD].clone(), alerts()[RAIN].clone(), alerts()[SNOW].clone()];
    list[0]["properties"]["sent"] = json!("yesterday");
    // An address that leads somewhere else is not followed.
    list[2]["properties"]["affectedZones"] = json!(["https://api.weather.gov/zones/forecast/../../points/1,2"]);
    let b = run.fetch(&feed(&list), NOW).await.unwrap();
    assert_eq!((keys(&b), b.rejected.len(), b.complete), (vec![key(RAIN).as_str()], 2, true));
    assert_eq!(b.unread_keys, [key(FLOOD), key(SNOW)]);

    list[0]["properties"].as_object_mut().unwrap().remove("id");
    assert!(!run.fetch(&feed(&list), NOW).await.unwrap().complete);
    for bad in [&ACTIVE[..5000], "", "{}", r#"{"title":"Unexpected Problem","status":500}"#, &feed(&list[..1])] {
        assert!(matches!(run.fetch(bad, NOW).await, Err(ConnectorError::Schema(_))), "{bad:.40}");
    }
    assert!(run.fetch(&feed(&[]), NOW).await.unwrap().complete, "a quiet day is not an error");
}
