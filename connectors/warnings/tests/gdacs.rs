use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_warnings::GdacsAlerts;
use serde_json::{Value, json};
use wiremock::matchers::{path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const CURRENT: &str = include_str!("fixtures/gdacs-current.json");
const SERIOUS: &str = include_str!("fixtures/gdacs-serious.json");

async fn fetch(current: &str, serious: &str) -> Result<Batch, ConnectorError> {
    let s = MockServer::start().await;
    let answer = |body: &str| ResponseTemplate::new(200).set_body_string(body);
    Mock::given(path("/EVENTS4APP")).respond_with(answer(current)).expect(1).mount(&s).await;
    Mock::given(path("/latest")).and(query_param("alertlevel", "Orange;Red")).respond_with(answer(serious)).mount(&s).await;
    let c = GdacsAlerts::with_base_url(&s.uri(), "127.0.0.1");
    let http = Fetcher::new(NetworkPolicy::new(false), c.descriptor().hosts.clone(), FetcherConfig::default()).unwrap();
    let ctx = FetchContext { http, now: "2026-12-22T15:40:00Z".parse().unwrap() };
    c.fetch(&ctx).await.map(|o| match o {
        FetchOutcome::Updated(b) => b,
        FetchOutcome::NotModified => panic!("the provider sends no validators"),
    })
}

fn find<'a>(b: &'a Batch, key: &str) -> &'a Record {
    b.records.iter().find(|r| r.source_key == key).unwrap_or_else(|| panic!("{key} is missing"))
}

fn edited(list: &str, edit: impl Fn(&mut Vec<Value>)) -> String {
    let mut v: Value = serde_json::from_str(list).unwrap();
    edit(v["features"].as_array_mut().unwrap());
    v.to_string()
}

#[tokio::test]
async fn real_events_are_read_and_serious_ones_come_from_both_lists() {
    let b = fetch(CURRENT, SERIOUS).await.unwrap();
    let mut keys: Vec<_> = b.records.iter().map(|r| r.source_key.as_str()).collect();
    keys.sort_unstable();
    // Without the green earthquake; the orange one of three days ago is only in the second list, whose
    // earthquake of October and volcano of September are over. The drought is in both.
    assert_eq!(keys, ["DR1023877", "DR1027491", "EQ1583419", "FL1104328", "TC1001357", "WF1034692"]);
    assert!(b.complete && b.rejected.is_empty() && b.unread_keys.is_empty());
    assert_eq!(b.data_timestamp.unwrap().to_rfc3339(), "2026-12-22T13:20:00+00:00");

    let storm = find(&b, "TC1001357");
    assert_eq!((storm.title.as_str(), storm.value, storm.unit.as_deref()), ("Tropical Cyclone EIGHT-26", Some(1.0), None));
    assert_eq!(storm.attributes["hazard"], "tropical cyclone");
    assert_eq!(storm.attributes["severity_text"], "Tropical Storm (maximum wind speed of 120 km/h)");
    assert_eq!(storm.attributes["source"], "JTWC");
    assert_eq!(storm.url.as_deref(), Some("https://www.gdacs.org/report.aspx?eventid=1001357&episodeid=1&eventtype=TC"));

    let quake = find(&b, "EQ1583419");
    assert_eq!((quake.value, quake.attributes["alert_level"].as_str()), (Some(2.0), Some("Orange")));
    assert_eq!(quake.event_time.to_rfc3339(), "2026-12-19T21:36:22+00:00");
}

#[tokio::test]
async fn ongoing_events_have_no_end_and_gaps_in_lists_of_countries_are_closed() {
    let b = fetch(CURRENT, SERIOUS).await.unwrap();
    let drought = find(&b, "DR1023877");
    assert_eq!(drought.title, "Drought in Aruba, Bolivia, Brazil, Colombia, Guyana, Panama, Peru, Suriname, Venezuela");
    assert_eq!((drought.valid_from.unwrap().to_rfc3339().as_str(), drought.valid_to), ("2022-09-21T00:00:00+00:00", None));
    assert_eq!(drought.attributes["to"], "2026-12-22T08:37:55+00:00");
    // The service writes "Magnitude 0" for every flood.
    assert!(!find(&b, "FL1104328").attributes.contains_key("severity_text"));
}

#[tokio::test]
async fn an_unusable_event_is_reported_and_not_taken_for_over() {
    let one_bad = edited(CURRENT, |f| f[1]["properties"]["alertlevel"] = json!("Purple"));
    let key = edited(CURRENT, |f| *f = vec![f[1].clone()]);
    let b = fetch(&one_bad, SERIOUS).await.unwrap();
    assert_eq!((b.rejected.len(), b.unread_keys.len(), b.complete), (1, 1, true));
    assert!(b.rejected[0].contains("Purple") && key.contains(&b.unread_keys[0][2..]));
    let nameless = edited(CURRENT, |f| {
        f[2]["properties"].as_object_mut().unwrap().remove("eventid");
    });
    assert!(!fetch(&nameless, SERIOUS).await.unwrap().complete, "it may be any of the stored events");
}

#[tokio::test]
async fn a_damaged_or_empty_list_is_an_error() {
    let empty = r#"{"type":"FeatureCollection","features":[]}"#;
    for (a, b) in [(&CURRENT[..3000], SERIOUS), (CURRENT, &SERIOUS[..900]), (empty, SERIOUS), (CURRENT, ""), ("<html>", SERIOUS)] {
        assert!(matches!(fetch(a, b).await, Err(ConnectorError::Schema(_))));
    }
    let unknown = edited(CURRENT, |f| f.iter_mut().for_each(|f| f["properties"]["eventtype"] = json!("XX")));
    assert!(fetch(&unknown, SERIOUS).await.unwrap_err().to_string().contains("XX"));
}
