//! Responses here are constructed after the published REST API documentation.

use atlas_connector::domain::*;
use atlas_connector::{Connector, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_pegelonline::*;
use serde_json::{Value, json};
use wiremock::matchers::{path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn kaub(value: Value) -> Value {
    json!({"uuid":"1d26e504-7f9e-480a-b52c-5932be6549ab","number":"25900700","shortname":"KAUB","longname":"KAUB","km":546.3,
        "agency":"STANDORT BINGEN","longitude":7.7649,"latitude":50.0854,"water":{"shortname":"RHEIN","longname":"RHEIN"},
        "timeseries":[{"shortname":"W","longname":"WASSERSTAND ROHDATEN","unit":"cm","equidistance":15,
            "currentMeasurement":{"timestamp":"2026-12-22T09:00:00+01:00","value":value,"trend":-1,"stateMnwMhw":"normal","stateNswHsw":"unknown"}}]})
}

#[test]
fn reads_level_unit_place_and_time() {
    let b = parse_stations(json!([kaub(json!(182.0))]).to_string().as_bytes(), Utc::now()).unwrap();
    let r = &b.records[0];
    assert_eq!((r.title.as_str(), r.value, r.unit.as_deref()), ("Kaub (Rhein)", Some(182.0), Some("cm")));
    assert_eq!(r.event_time.to_rfc3339(), "2026-12-22T08:00:00+00:00");
    assert_eq!(r.attributes["state_vs_mean_low_high"], "normal");
    assert!(!r.attributes.contains_key("state_vs_highest_navigable"), "`unknown` is not a state");
    assert_eq!(b.series[0].series.record_id.as_deref(), Some(r.id.as_str()));
}

#[test]
fn a_zero_level_is_kept_and_a_silent_gauge_is_left_out() {
    let mut silent = kaub(json!(1));
    silent["timeseries"][0].as_object_mut().unwrap().remove("currentMeasurement");
    let b = parse_stations(json!([kaub(json!(0.0)), silent]).to_string().as_bytes(), Utc::now()).unwrap();
    assert_eq!(b.records.len(), 1);
    assert_eq!(b.records[0].value, Some(0.0));
    assert!(b.rejected.is_empty());
}

#[test]
fn measurements_across_the_autumn_clock_change_stay_distinct() {
    let body = json!([
        {"timestamp":"2026-10-25T02:30:00+02:00","value":100.0},
        {"timestamp":"2026-10-25T02:30:00+01:00","value":101.0},
        {"timestamp":"2026-10-25T02:45:00+01:00","value":null}]);
    let p = parse_measurements(body.to_string().as_bytes()).unwrap();
    assert_eq!(p.len(), 2);
    assert_eq!(p[1].at - p[0].at, Duration::hours(1));
}

#[test]
fn forecasts_keep_their_initialisation_time_or_are_refused() {
    let row = |t: &str, v: f64, kind: &str| json!({"initialized":"2026-12-22T06:00:00+01:00","timestamp":t,"value":v,"type":kind});
    let body = json!([row("2026-12-22T08:00:00+01:00", 180.0, "forecast"), row("2026-12-24T08:00:00+01:00", 171.0, "estimate")]);
    let f = parse_forecast(body.to_string().as_bytes()).unwrap();
    assert_eq!(f.points[0].issued.unwrap().to_rfc3339(), "2026-12-22T05:00:00+00:00");
    assert_eq!(f.estimate_from.unwrap().to_rfc3339(), "2026-12-24T07:00:00+00:00");
    assert!(parse_forecast(br#"[{"timestamp":"2026-12-22T08:00:00+01:00","value":1}]"#).is_err());
}

#[tokio::test]
async fn one_station_without_a_forecast_does_not_affect_the_others() {
    let s = MockServer::start().await;
    let rows = json!([{"initialized":"2026-12-22T06:00:00+01:00","timestamp":"2026-12-22T08:00:00+01:00","value":180.0,"type":"forecast"}]);
    Mock::given(path("/stations/KAUB/WV/measurements.json")).respond_with(ResponseTemplate::new(200).set_body_json(rows)).mount(&s).await;
    Mock::given(path("/stations/KAUB.json")).respond_with(ResponseTemplate::new(200).set_body_json(kaub(json!(182.0)))).mount(&s).await;
    Mock::given(path_regex("K%C3%96LN")).respond_with(ResponseTemplate::new(404)).mount(&s).await;
    let c = WaterForecasts::with_base_url(&s.uri(), "127.0.0.1", &["KAUB", "KÖLN"]);
    let http = Fetcher::new(NetworkPolicy::new(false), c.descriptor().hosts.clone(), FetcherConfig::default()).unwrap();
    let FetchOutcome::Updated(b) = c.fetch(&FetchContext { http, now: Utc::now() }).await.unwrap() else { panic!() };
    assert_eq!(b.records.len(), 1);
    assert_eq!(b.records[0].attributes["observed_series_id"], "pegelonline:1d26e504-7f9e-480a-b52c-5932be6549ab:level");
    assert_eq!(b.rejected, ["KÖLN: no forecast published"]);
}
