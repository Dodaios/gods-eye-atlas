//! See `fixtures/README.md` for where the excerpts come from.

use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_environment::{ActiveFires, AirQuality, Anchors, UsRiverGauges, parse_air, parse_fires, parse_gauges};
use chrono::TimeZone;
use serde_json::{Value, json};
use wiremock::matchers::{path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FIRES: &str = include_str!("fixtures/fires-excerpt.csv");
const AIR: &str = include_str!("fixtures/air-excerpt.json");
const GAUGES: &str = include_str!("fixtures/gauges-excerpt.json");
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

#[test]
fn a_gauge_is_converted_from_feet() {
    let b = parse_gauges(GAUGES.as_bytes(), now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.complete), (5, 0, false));
    let r = get(&b, "01209761");
    assert_eq!((r.title.as_str(), r.kind.as_str()), ("Fivemile River near New Canaan, CT", "water_level"));
    // 2.42 ft and 2.98 ft³/s at nine in the morning in Connecticut.
    assert_eq!((r.value, r.unit.as_deref(), &r.attributes["discharge_m3s"]), (Some(0.74), Some("m"), &json!(0.084)));
    assert_eq!((r.event_time.to_rfc3339(), r.quality.as_deref()), ("2026-12-22T14:00:00+00:00".into(), Some("provisional")));
    assert_eq!(b.data_timestamp.unwrap().to_rfc3339(), "2026-12-22T14:35:00+00:00");
    assert_eq!(get(&b, "01389534").value, Some(-0.12), "below the zero of the gauge");
    assert_eq!(get(&b, "01302050").title, "Alley Creek near Oakland Gardens NY");
    assert_eq!(get(&b, "01379530").title, "Canoe Brook near Summit NJ");
}

#[test]
fn values_of_closed_stations_are_not_shown_as_current() {
    let b = parse_gauges(GAUGES.as_bytes(), now()).unwrap();
    assert!(b.records.iter().all(|r| r.source_key != "01311875"), "last measured in 2019");
    // The Hutchinson River has two instruments, one of them silent since 2013, as is its discharge.
    let r = get(&b, "01301500");
    assert_eq!((r.value, r.attributes.contains_key("discharge_m3s")), (Some(0.28), false));
}

#[test]
fn missing_values_are_not_zero_and_not_minus_a_million() {
    let level = r#""value":"2.42""#;
    assert_eq!(GAUGES.matches(level).count(), 1);
    let b = parse_gauges(GAUGES.replace(level, r#""value":"-999999""#).as_bytes(), now()).unwrap();
    let r = get(&b, "01209761");
    assert_eq!((r.value, r.unit.as_deref(), &r.attributes["discharge_m3s"]), (None, None, &json!(0.084)));
    let b = parse_gauges(GAUGES.replace(level, r#""value":"0.00""#).as_bytes(), now()).unwrap();
    assert_eq!(get(&b, "01209761").value, Some(0.0));
}

#[test]
fn an_area_without_gauges_is_an_answer_but_a_damaged_one_is_not() {
    let b = parse_gauges(NO_GAUGES.as_bytes(), now()).unwrap();
    assert!(b.records.is_empty() && b.rejected.is_empty());
    let b = parse_gauges(GAUGES.replace(r#""value":"2.42""#, r#""value":"Ice""#).as_bytes(), now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.as_slice()), (5, &["USGS:01209761:00065:00000: `Ice` is not a number".to_owned()][..]));
    for body in ["", "{}", "<html>", r#"{"value":{}}"#, &GAUGES.replace("dateTime", "time"), &GAUGES.replace("ft", "m")] {
        assert!(matches!(parse_gauges(body.as_bytes(), now()), Err(ConnectorError::Schema(_))), "{body:.40}");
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
    Mock::given(path("/nwis/iv/"))
        .and(query_param("format", "json"))
        .and(query_param("bBox", "-74.1234568,40,-73,41"))
        .and(query_param("parameterCd", "00065,00060"))
        .and(query_param("siteStatus", "active"))
        .respond_with(ResponseTemplate::new(200).set_body_string(GAUGES))
        .mount(&s)
        .await;
    let c = UsRiverGauges::with_base_url(&s.uri(), "127.0.0.1");
    let ctx = context(&c);
    let area = BBox { west: -74.123_456_789, south: 40.0, east: -73.0, north: 41.0 };
    let FetchOutcome::Updated(b) = c.fetch_area(&ctx, area).await.unwrap() else { panic!() };
    assert_eq!(b.records.len(), 5);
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
