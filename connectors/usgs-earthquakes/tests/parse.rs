//! Responses here are constructed after the published GeoJSON summary format.

use atlas_connector::domain::*;
use atlas_connector::{Connector, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_usgs::{UsgsEarthquakes, parse};
use serde_json::{Value, json};
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn quake(id: &str, mag: Value, status: &str, coords: Value) -> Value {
    json!({"type":"Feature","id":id,"geometry":{"type":"Point","coordinates":coords},"properties":{
        "mag":mag,"place":"10 km S of Testville","time":1766390400000i64,"updated":1766394000000i64,"tz":null,
        "url":format!("https://earthquake.usgs.gov/earthquakes/eventpage/{id}"),"detail":"","felt":null,"cdi":null,"mmi":null,
        "alert":null,"status":status,"tsunami":0,"sig":385,"net":"us","code":"x","ids":",x,","sources":",us,","types":",origin,",
        "nst":60,"dmin":1.2,"rms":0.7,"gap":55,"magType":"mww","type":"earthquake","title":"M 5.0 - 10 km S of Testville"}})
}

fn feed(features: Vec<Value>) -> Vec<u8> {
    json!({"type":"FeatureCollection","metadata":{"generated":1766394060000i64,"url":"","title":"","status":200,"api":"1.14.1","count":features.len()},"features":features}).to_string().into_bytes()
}

#[test]
fn reads_magnitude_depth_status_and_times() {
    let b = parse(&feed(vec![quake("us1", json!(5.0), "reviewed", json!([142.1, -3.5, 35.2]))]), Utc::now()).unwrap();
    let r = &b.records[0];
    assert_eq!(r.id, "usgs-earthquakes:us1");
    assert_eq!((r.value, r.unit.as_deref(), r.quality.as_deref()), (Some(5.0), Some("mww"), Some("reviewed")));
    assert_eq!(r.attributes["depth_km"], 35.2);
    assert_eq!(r.geometry, Some(Geometry::Point([142.1, -3.5])));
    assert_eq!(r.event_time.to_rfc3339(), "2025-12-22T08:00:00+00:00");
    assert_eq!(r.published_at.unwrap() - r.event_time, Duration::hours(1));
    assert_eq!(r.attributes["tsunami_message"], false);
}

#[test]
fn negative_and_missing_magnitudes_zero_depth_and_deletions() {
    let b = parse(
        &feed(vec![
            quake("a", json!(-0.4), "automatic", json!([-116.8, 33.5, 0.0])),
            quake("b", Value::Null, "deleted", json!([179.9, -20.0, null])),
        ]),
        Utc::now(),
    )
    .unwrap();
    assert_eq!(b.records[0].value, Some(-0.4));
    assert_eq!(b.records[0].attributes["depth_km"], 0.0);
    assert_eq!(b.records[1].value, None);
    assert_eq!(b.records[1].status, RecordStatus::Withdrawn);
    assert!(!b.records[1].attributes.contains_key("depth_km"));
}

#[test]
fn one_bad_feature_is_isolated_but_a_bad_feed_is_refused() {
    let b = parse(
        &feed(vec![quake("ok", json!(4.0), "reviewed", json!([10, 20, 5])), quake("bad", json!(4.0), "reviewed", json!([10, 95, 5]))]),
        Utc::now(),
    )
    .unwrap();
    assert_eq!((b.records.len(), b.rejected.len()), (1, 1));
    assert!(parse(&feed(vec![json!({"id":"x"})]), Utc::now()).is_err());
    assert!(parse(b"{\"features\":[]}", Utc::now()).is_err());
    assert!(parse(&feed(vec![]), Utc::now()).unwrap().records.is_empty(), "a quiet hour is not an error");
}

#[tokio::test]
async fn the_month_feed_fills_gaps_once_and_never_overrides_the_day_feed() {
    let s = MockServer::start().await;
    let day = feed(vec![quake("new", json!(5.2), "reviewed", json!([1, 1, 1]))]);
    let month = feed(vec![quake("new", json!(5.0), "automatic", json!([1, 1, 1])), quake("old", json!(6.0), "reviewed", json!([2, 2, 2]))]);
    Mock::given(path("/all_day.geojson")).respond_with(ResponseTemplate::new(200).set_body_bytes(day)).expect(2).mount(&s).await;
    Mock::given(path("/2.5_month.geojson")).respond_with(ResponseTemplate::new(200).set_body_bytes(month)).expect(1).mount(&s).await;
    let c = UsgsEarthquakes::with_base_url(&s.uri(), "127.0.0.1");
    let http = Fetcher::new(NetworkPolicy::new(false), c.descriptor().hosts.clone(), FetcherConfig::default()).unwrap();
    let ctx = FetchContext { http, now: Utc::now() };
    let FetchOutcome::Updated(b) = c.fetch(&ctx).await.unwrap() else { panic!() };
    assert_eq!(b.records.len(), 2);
    assert_eq!(b.records.iter().find(|r| r.source_key == "new").unwrap().value, Some(5.2));
    let FetchOutcome::Updated(b) = c.fetch(&ctx).await.unwrap() else { panic!() };
    assert_eq!(b.records.len(), 1);
}

/// Four events of the real feed, see `fixtures/README.md`.
#[test]
fn the_real_feed_is_read() {
    let b = parse(include_bytes!("fixtures/all-day-excerpt.json"), Utc::now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len()), (4, 0));
    let strongest = b.records.iter().find(|r| r.source_key == "us7000u7qu").unwrap();
    assert_eq!(
        (strongest.value, strongest.unit.as_deref(), strongest.attributes["depth_km"].as_f64()),
        (Some(5.5), Some("mb"), Some(118.503))
    );
    // Above sea level inside a volcano, and weaker than magnitude zero.
    let weakest = b.records.iter().find(|r| r.source_key == "av94559288").unwrap();
    assert_eq!((weakest.value, weakest.attributes["depth_km"].as_f64()), (Some(-0.91), Some(-0.88)));
}
