//! See `fixtures/README.md` for where the excerpts come from.

use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_environment::{
    ActiveFires, AirQuality, Anchors, Names, UsRiverGauges, parse_air, parse_fires, parse_gauges, parse_names,
};
use chrono::TimeZone;
use serde_json::{Value, json};
use wiremock::matchers::{path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FIRES: &str = include_str!("fixtures/fires-excerpt.csv");
const AIR: &str = include_str!("fixtures/air-excerpt.json");
const GAUGES: &str = include_str!("fixtures/gauges-excerpt.json");
const NAMES: &str = include_str!("fixtures/gauge-names.json");
const NO_GAUGES: &str = include_str!("fixtures/gauges-none.json");

fn now() -> Timestamp {
    Utc.with_ymd_and_hms(2026, 12, 22, 15, 35, 0).unwrap()
}

fn get<'a>(b: &'a Batch, key: &str) -> &'a Record {
    b.records.iter().find(|r| r.source_key == key).unwrap_or_else(|| panic!("{key} is missing"))
}

fn fires(body: &str) -> Result<Batch, ConnectorError> {
    parse_fires(body.as_bytes(), now(), &mut Anchors::default())
}

/// A file with the given `[latitude, longitude, megawatts]`, all seen at the same moment.
fn detections(of: &[[f64; 3]]) -> String {
    let rows = of.iter().map(|[lat, lon, mw]| format!("{lat},{lon},340,0.4,0.4,2026-12-22,1134,N20,nominal,2.0NRT,300,{mw},D\n"));
    format!("{}\n{}", FIRES.lines().next().unwrap(), rows.collect::<String>())
}

#[test]
fn detections_become_fires_with_the_power_of_the_strongest_pass() {
    let b = fires(FIRES).unwrap();
    // Eleven rows: two of low confidence, one older than 30 hours, five of the same fire.
    assert_eq!((b.records.len(), b.rejected.len(), b.complete), (4, 0, true));
    assert_eq!(b.data_timestamp.unwrap().to_rfc3339(), "2026-12-22T11:34:00+00:00");
    let r = get(&b, "10.10,31.35");
    assert_eq!((r.title.as_str(), r.kind.as_str(), r.quality.as_deref()), ("Fire, 5 detections", "fire", Some("high")));
    // 3 × 40.27 MW on Tuesday; the 18.7 MW of Monday are the same fire and are not added.
    assert_eq!((r.value, r.unit.as_deref()), (Some(120.8), Some("MW")));
    assert_eq!(r.event_time.to_rfc3339(), "2026-12-22T11:34:00+00:00");
    assert_eq!(
        Value::Object(r.attributes.clone()),
        json!({"detections": 5, "first_seen": "2026-12-21T11:51:00Z", "last_seen": "2026-12-22T11:34:00Z"})
    );
    let Some(Geometry::Point([lon, lat])) = r.geometry else { panic!() };
    assert!((31.36..31.38).contains(&lon) && (10.1..10.11).contains(&lat), "near the stronger detections: {lon} {lat}");
}

#[test]
fn a_burning_plain_is_not_one_endless_fire() {
    // One detection in each of 40 cells in a row, 200 km.
    let line: Vec<[f64; 3]> = (0..40).map(|i| [6.02, 17.02 + f64::from(i) * 0.05, 10.0]).collect();
    let b = fires(&detections(&line)).unwrap();
    assert!((14..=20).contains(&b.records.len()), "{}", b.records.len());
    assert!(b.records.iter().all(|r| r.attributes["detections"].as_u64().unwrap() <= 3));
    let total: u64 = b.records.iter().map(|r| r.attributes["detections"].as_u64().unwrap()).sum();
    assert_eq!(total, 40, "every detection belongs to one fire");
}

#[test]
fn a_fire_keeps_its_name_while_it_moves_about() {
    let mut anchors = Anchors::default();
    let mut names = |of: &[[f64; 3]]| {
        let b = parse_fires(detections(of).as_bytes(), now(), &mut anchors).unwrap();
        b.records.iter().map(|r| r.source_key.clone()).collect::<Vec<_>>()
    };
    assert_eq!(names(&[[-8.52, 30.02, 50.0], [-8.52, 30.07, 20.0]]), ["-8.55,30.00"]);
    assert_eq!(names(&[[-8.52, 30.02, 50.0], [-8.52, 30.07, 90.0]]), ["-8.55,30.00"]);
    // Where nothing burns any more, no fire can have its middle.
    assert_eq!(names(&[[-8.52, 30.07, 90.0]]), ["-8.55,30.05"]);
}

#[test]
fn a_fire_at_the_antimeridian_is_one_fire() {
    let b = fires(&detections(&[[-17.01, 179.99, 10.0], [-17.01, -179.99, 30.0]])).unwrap();
    assert_eq!(b.records.len(), 1);
    assert_eq!((b.records[0].value, &b.records[0].geometry), (Some(40.0), &Some(Geometry::Point([-179.995, -17.01]))));
}

#[test]
fn damaged_detections_do_not_put_out_a_fire() {
    let b = fires(&FIRES.replace("345.18,417.5", "345.18,n/a")).unwrap();
    assert_eq!((b.records.len(), b.rejected.len()), (3, 1));
    assert!(b.rejected[0].starts_with("line 3: radiative power"), "{:?}", b.rejected);
    assert!(b.unread_keys.contains(&"6.45,28.70".to_owned()));
    let b = fires(&format!("{FIRES}10.1,31")).unwrap();
    assert_eq!((b.records.len(), b.rejected.len()), (4, 1));
}

#[test]
fn a_damaged_or_empty_list_of_fires_is_refused() {
    let header = FIRES.lines().next().unwrap();
    let other_words = FIRES.replace("nominal", "n").replace("high", "h");
    for body in ["", "<html>", header, &FIRES.replace(",frp,", ",power,"), &other_words] {
        assert!(matches!(fires(body), Err(ConnectorError::Schema(_))), "{body:.40}");
    }
    let error = parse_fires(FIRES.as_bytes(), now() + Duration::days(2), &mut Anchors::default()).unwrap_err();
    assert!(error.to_string().contains("the newest detection is from"), "{error}");
}

#[test]
fn air_quality_is_the_median_of_the_sensors_at_a_place() {
    let b = parse_air(AIR.as_bytes(), now()).unwrap();
    // The sensor in a building is no mistake and not mentioned.
    assert_eq!((b.records.len(), b.rejected.len(), b.complete), (4, 2, true), "{:?}", b.rejected);
    let r = get(&b, "48.53,9.20");
    assert_eq!((r.value, r.unit.as_deref()), (Some(14.4), Some("µg/m³")));
    // The other sensor claimed 1191.72 µg/m³ of coarse dust.
    assert_eq!(Value::Object(r.attributes.clone()), json!({"pm10": 73.5, "sensors": 2, "country": "DE"}));
    assert_eq!(r.event_time.to_rfc3339(), "2026-12-22T15:27:10+00:00");
    assert_eq!(get(&b, "51.91,5.84").value, Some(0.0), "clean air is a value");
    assert_eq!(get(&b, "-36.55,-64.30").geometry, Some(Geometry::Point([-64.3, -36.55])));
}

#[test]
fn nothing_leads_back_to_the_home_a_sensor_hangs_on() {
    let mut doc: Vec<Value> = serde_json::from_str(AIR).unwrap();
    doc[2]["location"]["indoor"] = json!("unknown");
    let b = parse_air(json!(doc).to_string().as_bytes(), now()).unwrap();
    let kept = format!("{} {:?} {:?}", serde_json::to_string(&b.records).unwrap(), b.rejected, b.unread_keys);
    for detail in
        ["exact", "altitude", "100.0", "sensor_type", "SDS011", "500", "\"id\":1", "place 1", "48.531", "9.201", "42.291", "22.691"]
    {
        assert!(!kept.contains(detail), "{detail} in {kept}");
    }
    assert_eq!(get(&b, "42.29,22.69").geometry, Some(Geometry::Point([22.69, 42.29])), "also where the source is exact");
}

#[test]
fn broken_sensors_lose_their_value_and_unreadable_entries_keep_it() {
    let b = parse_air(AIR.as_bytes(), now()).unwrap();
    assert_eq!(b.rejected, ["entry 7: impossible value 999.9 µg/m³", "entry 8: impossible value -1 µg/m³"]);
    assert!(b.unread_keys.is_empty());
    let mut doc: Vec<Value> = serde_json::from_str(AIR).unwrap();
    doc.last_mut().unwrap()["timestamp"] = json!("");
    let b = parse_air(json!(doc).to_string().as_bytes(), now()).unwrap();
    assert_eq!((b.records.len(), b.unread_keys), (3, vec!["-36.55,-64.30".to_owned()]));
}

#[test]
fn a_place_without_fine_dust_only_has_coarse_dust() {
    let mut doc: Vec<Value> = serde_json::from_str(AIR).unwrap();
    doc.last_mut().unwrap()["sensordatavalues"] = json!([{"value_type": "P1", "value": 12.34}]);
    let b = parse_air(json!(doc).to_string().as_bytes(), now()).unwrap();
    let r = get(&b, "-36.55,-64.30");
    assert_eq!((r.value, r.unit.as_deref(), &r.attributes["pm10"]), (None, None, &json!(12.3)));
}

#[test]
fn a_damaged_or_empty_list_of_sensors_is_refused() {
    let without_dust = AIR.replace("\"P1\"", "\"x\"").replace("\"P2\"", "\"y\"");
    for body in ["", "[]", "{}", "[{}]", "<html>", &without_dust, &AIR[..AIR.len() / 2]] {
        assert!(matches!(parse_air(body.as_bytes(), now()), Err(ConnectorError::Schema(_))), "{body:.40}");
    }
}

/// The gauges were recorded a day after everything else.
fn next_morning() -> Timestamp {
    Utc.with_ymd_and_hms(2026, 12, 23, 9, 0, 0).unwrap()
}

fn gauges(body: &str) -> Result<Batch, ConnectorError> {
    parse_gauges(body.as_bytes(), &parse_names(NAMES.as_bytes()).unwrap(), next_morning())
}

#[test]
fn a_gauge_is_converted_from_feet() {
    let b = gauges(GAUGES).unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.complete), (3, 0, false));
    let r = get(&b, "01398500");
    assert_eq!((r.title.as_str(), r.kind.as_str()), ("North Branch Raritan River near Far Hills NJ", "water_level"));
    // 2.29 ft and 45.7 ft³/s.
    assert_eq!((r.value, r.unit.as_deref(), &r.attributes["discharge_m3s"]), (Some(0.7), Some("m"), &json!(1.294)));
    assert_eq!((r.event_time.to_rfc3339(), r.quality.as_deref()), ("2026-12-23T07:45:00+00:00".into(), Some("provisional")));
    assert_eq!(r.url.as_deref(), Some("https://waterdata.usgs.gov/monitoring-location/USGS-01398500/"));
    assert_eq!(b.data_timestamp.unwrap().to_rfc3339(), "2026-12-23T08:40:00+00:00");
    assert_eq!(get(&b, "01389534").value, Some(-0.14), "below the zero of the gauge");
    // Two instruments of the same moment: the first one counts, not a mixture.
    assert_eq!(get(&b, "01379530").value, Some(3.26));
}

#[test]
fn what_is_silent_or_long_closed_is_not_shown_as_current() {
    let b = gauges(GAUGES).unwrap();
    assert!(b.records.iter().all(|r| r.source_key != "01396190"), "last measured in 2012");
    assert!(b.records.iter().all(|r| r.source_key != "01460378"), "it rests in winter and says `null`");
}

#[test]
fn missing_values_are_not_zero_and_not_minus_a_million() {
    let level = r#""value": "2.29""#;
    assert_eq!(GAUGES.matches(level).count(), 1);
    let b = gauges(&GAUGES.replace(level, r#""value": "-999999""#)).unwrap();
    let r = get(&b, "01398500");
    assert_eq!((r.value, r.unit.as_deref(), &r.attributes["discharge_m3s"]), (None, None, &json!(1.294)));
    let b = gauges(&GAUGES.replace(level, r#""value": "0.00""#)).unwrap();
    assert_eq!(get(&b, "01398500").value, Some(0.0));
}

#[test]
fn names_in_capitals_become_readable_and_a_missing_one_is_no_reason_to_hide_a_gauge() {
    let loud = NAMES.replace("Canoe Brook near Summit NJ", "CANOE BROOK AT SUMMIT, NJ");
    let names = parse_names(loud.as_bytes()).unwrap();
    assert_eq!(names["USGS-01379530"], "Canoe Brook at Summit, NJ");
    let b = parse_gauges(GAUGES.as_bytes(), &Names::new(), next_morning()).unwrap();
    assert_eq!((b.records.len(), get(&b, "01379530").title.as_str()), (3, "Gauge 01379530"));
}

#[test]
fn an_area_without_gauges_is_an_answer_but_a_damaged_one_is_not() {
    let b = gauges(NO_GAUGES).unwrap();
    assert!(b.records.is_empty() && b.rejected.is_empty());
    let b = gauges(&GAUGES.replace(r#""value": "2.29""#, r#""value": "Ice""#)).unwrap();
    assert_eq!((b.records.len(), b.rejected.as_slice()), (3, &["USGS-01398500: `Ice` is not a number".to_owned()][..]));
    for body in ["", "{}", "<html>", r#"{"features":{}}"#, &GAUGES.replace("\"time\"", "\"at\""), &GAUGES.replace("\"ft", "\"m")] {
        assert!(matches!(gauges(body), Err(ConnectorError::Schema(_))), "{body:.40}");
    }
}

/// Makes a source that asks the given server.
type Source = fn(&str) -> Box<dyn Connector>;

fn context(c: &dyn Connector) -> FetchContext {
    let config = FetcherConfig { attempts: 1, ..Default::default() };
    FetchContext { http: Fetcher::new(NetworkPolicy::new(false), c.descriptor().hosts.clone(), config).unwrap(), now: now() }
}

#[tokio::test]
async fn gauges_are_asked_for_one_area() {
    let s = MockServer::start().await;
    Mock::given(path("/latest-continuous/items"))
        .and(query_param("f", "json"))
        .and(query_param("bbox", "-74.1234568,40,-73,41"))
        .and(query_param("parameter_code", "00060,00065"))
        .and(query_param("time", "P1D"))
        .respond_with(ResponseTemplate::new(200).set_body_string(GAUGES))
        .expect(2)
        .mount(&s)
        .await;
    Mock::given(path("/monitoring-locations/items"))
        .and(query_param("id", "USGS-01379530,USGS-01389534,USGS-01396190,USGS-01398500,USGS-01460378"))
        .respond_with(ResponseTemplate::new(200).set_body_string(NAMES))
        .expect(1)
        .mount(&s)
        .await;
    let c = UsRiverGauges::with_base_url(&s.uri(), "127.0.0.1");
    let ctx = FetchContext { now: next_morning(), ..context(&c) };
    let area = BBox { west: -74.123_456_789, south: 40.0, east: -73.0, north: 41.0 };
    let FetchOutcome::Updated(b) = c.fetch_area(&ctx, area).await.unwrap() else { panic!() };
    assert_eq!((b.records.len(), get(&b, "01379530").title.as_str()), (3, "Canoe Brook near Summit NJ"));
    c.fetch_area(&ctx, area).await.unwrap(); // The names are known by now.
    assert!(matches!(c.fetch(&ctx).await, Err(ConnectorError::Config(_))), "never the whole country");
    let error = c.fetch_area(&ctx, BBox { east: -72.0, ..area }).await.unwrap_err();
    assert!(matches!(error, ConnectorError::Http { status: 404, .. }), "a failure is not an empty area: {error}");
}

#[tokio::test]
async fn files_are_fetched_and_an_unchanged_one_costs_nothing() {
    let sources: [(&str, &str, Source); 2] = [
        ("/data/active_fire/noaa-20-viirs-c2/csv/J1_VIIRS_C2_Global_24h.csv", FIRES, |b| {
            Box::new(ActiveFires::with_base_url(b, "127.0.0.1"))
        }),
        ("/static/v2/data.json", AIR, |b| Box::new(AirQuality::with_base_url(b, "127.0.0.1"))),
    ];
    for (file, body, source) in sources {
        let s = MockServer::start().await;
        let unchanged = Mock::given(path(file)).and(wiremock::matchers::header("if-none-match", "\"1\""));
        unchanged.respond_with(ResponseTemplate::new(304)).with_priority(1).mount(&s).await;
        let fresh = ResponseTemplate::new(200).insert_header("etag", "\"1\"").set_body_string(body);
        Mock::given(path(file)).respond_with(fresh).mount(&s).await;
        let c = source(&s.uri());
        let ctx = context(&*c);
        let FetchOutcome::Updated(b) = c.fetch(&ctx).await.unwrap() else { panic!("{file}") };
        assert!(b.complete && b.records.iter().all(|r| c.descriptor().kinds.contains(&r.kind)));
        assert!(matches!(c.fetch(&ctx).await.unwrap(), FetchOutcome::NotModified), "{file}");
    }
}
