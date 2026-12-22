//! See `fixtures/README.md` for where the excerpts come from.

use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_stations::{AirportWeather, Aurora, OceanBuoys, parse_aurora, parse_buoys, parse_metars};
use chrono::TimeZone;
use serde_json::{Value, json};
use std::io::Read;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

const METARS: &[u8] = include_bytes!("fixtures/metars-excerpt.csv.gz");
const BUOYS: &str = include_str!("fixtures/latest_obs-excerpt.txt");
const AURORA: &str = include_str!("fixtures/aurora-excerpt.json");

fn now() -> Timestamp {
    Utc.with_ymd_and_hms(2026, 12, 22, 15, 35, 0).unwrap()
}

fn get<'a>(b: &'a Batch, key: &str) -> &'a Record {
    b.records.iter().find(|r| r.source_key == key).unwrap_or_else(|| panic!("{key} is missing"))
}

fn unpacked() -> String {
    let mut out = String::new();
    flate2::read::GzDecoder::new(METARS).read_to_string(&mut out).unwrap();
    out
}

#[test]
fn a_weather_report_is_read_and_converted() {
    let b = parse_metars(METARS, now()).unwrap();
    // One report holds nothing but a broken time, another only the wind.
    assert_eq!((b.records.len(), b.rejected.len()), (14, 1), "{:?}", b.rejected);
    assert!(b.rejected[0].starts_with("KNOZ"));
    assert_eq!(b.data_timestamp.unwrap().to_rfc3339(), "2026-12-22T15:26:00+00:00");

    let r = get(&b, "EDDF");
    assert_eq!((r.id.as_str(), r.title.as_str()), ("airport-weather:EDDF", "Weather station EDDF"));
    assert_eq!((r.value, r.unit.as_deref()), (Some(7.0), Some("°C")));
    assert_eq!(r.geometry, Some(Geometry::Point([8.598, 50.045])));
    assert_eq!(r.valid_to.unwrap() - r.event_time, Duration::hours(3));
    assert_eq!(
        Value::Object(r.attributes.clone()),
        json!({"station": "EDDF", "report_time": "2026-12-22T15:20:00Z", "wind_speed": 2.1, "wind_direction": 90.0, "visibility_km": 10.0,
               "visibility_or_more": true, "pressure_hpa": 1010.0, "clouds": "no significant clouds"})
    );
    // 5 m/s and 2500 m in the report, knots and miles in the file.
    let r = get(&b, "UIII");
    assert_eq!((&r.attributes["wind_speed"], &r.attributes["visibility_km"]), (&json!(5.1), &json!(2.5)));
    assert_eq!((&r.attributes["pressure_hpa"], &r.attributes["weather"]), (&json!(1028.0), &json!(["light snow showers"])));
}

#[test]
fn the_most_of_several_cloud_layers_counts_and_recent_weather_does_not() {
    let b = parse_metars(METARS, now()).unwrap();
    let (cykp, sbfi, yppd) = (get(&b, "CYKP"), get(&b, "SBFI"), get(&b, "YPPD"));
    assert_eq!(cykp.attributes["clouds"], "overcast");
    assert_eq!(cykp.attributes["weather"], json!(["light snow"]));
    assert_eq!(sbfi.attributes["clouds"], "broken clouds");
    // The file adds the TSRA that was over to the -TSRA of now.
    assert_eq!(sbfi.attributes["weather"], json!(["thunderstorm with light rain", "mist"]));
    assert_eq!(yppd.attributes["weather"], json!(["thunderstorm nearby", "light rain showers"]));
    assert_eq!(get(&b, "KTIW").attributes["clouds"], "sky not visible");
}

#[test]
fn calm_turning_zero_and_not_measured_are_different() {
    let b = parse_metars(METARS, now()).unwrap();
    // No clouds were looked for in Port Hedland, none were found at the platform KGYF.
    assert!(!get(&b, "YPPD").attributes.contains_key("clouds"));
    assert_eq!(get(&b, "KGYF").attributes["clouds"], "no clouds detected");
    assert_eq!((get(&b, "KGYF").value, get(&b, "KGYF").unit.as_deref()), (None, None));
    assert_eq!((get(&b, "KTIW").value, get(&b, "KTIW").unit.as_deref()), (Some(0.0), Some("°C")));

    let calm = &get(&b, "KAPA").attributes;
    assert_eq!((&calm["wind_speed"], calm.contains_key("wind_direction"), calm.contains_key("wind_variable")), (&json!(0.0), false, false));
    let turning = &get(&b, "K1R7").attributes;
    assert_eq!(
        (&turning["wind_speed"], turning.contains_key("wind_direction"), &turning["wind_variable"]),
        (&json!(2.1), false, &json!(true))
    );
    // Without the usual pressure, the one at sea level is taken.
    assert_eq!(get(&b, "CWRA").attributes["pressure_hpa"], 1004.0);
}

#[test]
fn unknown_positions_are_no_places_at_the_south_pole() {
    let b = parse_metars(METARS, now()).unwrap();
    assert_eq!((&get(&b, "ENUN").geometry, get(&b, "ENUN").value), (&None, Some(6.0)));
    assert_eq!(get(&b, "NCPL").geometry, None);
}

#[test]
fn silent_stations_are_left_out_and_unknown_weather_keeps_its_code() {
    let text = unpacked().replace(",-SN,BKN,1000", ",VCHZ,BKN,1000").replace("EDDF,2026-12-22T15:20", "EDDF,2026-12-22T12:20");
    let b = parse_metars(text.as_bytes(), now()).unwrap();
    assert_eq!(get(&b, "CYKP").attributes["weather"], json!(["VCHZ"]));
    assert!(b.records.iter().all(|r| r.source_key != "EDDF"));
    assert_eq!(b.rejected.len(), 1, "falling silent is not a mistake in the file");
    let error = parse_metars(text.as_bytes(), now() + Duration::days(1)).unwrap_err().to_string();
    assert!(error.contains("the newest report is from 2026-12-22"), "{error}");
}

#[test]
fn one_bad_report_is_isolated_but_a_damaged_file_is_refused() {
    let text = unpacked();
    let b = parse_metars(text.replace("50.0450,8.5980,7,", "50.0450,8.5980,warm,").as_bytes(), now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len()), (13, 2));
    let header = text.lines().next().unwrap();
    for body in ["", "<html>", header, &text.replace("temp_c", "temperature")] {
        assert!(matches!(parse_metars(body.as_bytes(), now()), Err(ConnectorError::Schema(_))), "{:.40}", body);
    }
    assert!(parse_metars(&METARS[..METARS.len() / 2], now()).is_err(), "cut off in the middle");
}

#[test]
fn a_buoy_shows_waves_before_water_before_wind() {
    let b = parse_buoys(BUOYS.as_bytes(), now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len()), (10, 0), "{:?}", b.rejected);
    let seen = |key: &str| {
        let r = get(&b, key);
        (r.value, r.unit.as_deref(), r.attributes.get("shown").and_then(Value::as_str))
    };
    assert_eq!(seen("44042"), (Some(0.3), Some("m"), Some("wave height")));
    assert_eq!(seen("41025"), (Some(21.4), Some("°C"), Some("water temperature")));
    assert_eq!(seen("41009"), (Some(7.0), Some("m/s"), Some("wind speed")));
    assert_eq!(seen("62030"), (None, None, None));
    assert_eq!(get(&b, "62030").attributes["pressure_hpa"], 1015.3);

    let r = get(&b, "44042");
    assert_eq!((r.title.as_str(), r.event_time.to_rfc3339()), ("Buoy 44042", "2026-12-22T15:00:00+00:00".into()));
    assert_eq!(r.geometry, Some(Geometry::Point([-76.335, 38.033])));
    assert_eq!(
        Value::Object(r.attributes.clone()),
        json!({"shown": "wave height", "station": "44042", "wave_height_m": 0.3, "wave_period_s": 3.0, "water_temperature_c": 9.7,
               "air_temperature_c": 8.5, "wind_speed": 6.0, "wind_gust": 8.0, "wind_direction": 90.0})
    );
    assert_eq!(get(&b, "BHBM3").title, "Coastal station BHBM3");
}

#[test]
fn missing_is_not_zero_on_a_buoy() {
    let b = parse_buoys(BUOYS.as_bytes(), now()).unwrap();
    assert!(b.records.iter().all(|r| r.source_key != "23010"), "nothing was measured");
    // A flat sea is a measurement, a wave without duration is not.
    let flat = get(&b, "22102");
    assert_eq!((flat.value, flat.attributes.contains_key("wave_period_s")), (Some(0.0), false));
    assert!(!get(&b, "14049").attributes.contains_key("wind_speed"));
}

#[test]
fn damaged_rows_of_buoys_are_isolated_and_damaged_files_refused() {
    let b =
        parse_buoys(BUOYS.replace("0.3   3   MM  MM     MM    MM   8.5", "0.3   3   MM  MM     MM    MM   x").as_bytes(), now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len()), (9, 1), "{:?}", b.rejected);
    let b = parse_buoys(format!("{BUOYS}41010    28.860  -78").as_bytes(), now()).unwrap();
    assert_eq!((b.records.len(), b.rejected[0].as_str()), (10, "41010: 3 columns instead of 22"));
    let header = BUOYS.lines().take(2).collect::<Vec<_>>().join("\n");
    for body in ["", "<html>", &header, &BUOYS.replace("WVHT", "WAVE")] {
        assert!(matches!(parse_buoys(body.as_bytes(), now()), Err(ConnectorError::Schema(_))), "{:.40}", body);
    }
    assert!(parse_buoys(BUOYS.as_bytes(), now() + Duration::days(1)).is_err(), "a file nobody updates any more");
}

/// The longitudes the excerpt has, and zeros in between.
fn aurora(change: impl Fn(&mut Vec<Value>)) -> Vec<u8> {
    let mut doc: Value = serde_json::from_str(AURORA).unwrap();
    let list = doc["coordinates"].as_array_mut().unwrap();
    let real: std::collections::HashSet<i64> = list.iter().map(|c| c[0].as_i64().unwrap()).collect();
    list.extend((0..360).filter(|lon| !real.contains(lon)).flat_map(|lon| (-90..=90).map(move |lat| json!([lon, lat, 0]))));
    change(list);
    doc.to_string().into_bytes()
}

#[test]
fn the_aurora_is_turned_to_start_in_the_north_west() {
    let b = parse_aurora(&aurora(|_| {}), now()).unwrap();
    let g = &b.grids[0];
    assert_eq!((g.width, g.height, g.values.len(), g.bbox), (361, 181, 361 * 181, BBox::WORLD));
    assert_eq!((g.metric.as_str(), g.unit.as_str()), ("aurora_probability", "%"));
    assert_eq!((g.issued.to_rfc3339(), g.valid_at.to_rfc3339()), ("2026-12-22T15:23:00+00:00".into(), "2026-12-22T16:45:00+00:00".into()));
    assert_eq!(b.data_timestamp, Some(g.issued));
    // The strongest place of the file, then the south pole, the antimeridian and what lies west of Greenwich.
    let at = |lon, lat| g.sample(lon, lat).unwrap();
    assert_eq!([at(103.0, 72.0), at(103.0, -90.0), at(180.0, 72.0), at(-180.0, 72.0), at(-1.0, 72.0)], [13.0, 3.0, 5.0, 5.0, 4.0]);
    assert_eq!(at(-103.0, 72.0), 0.0);
    // The file has 1 % at the equator south of Greenwich, and 2 % at 103° E, where 1° S has 1 % as well.
    assert_eq!([at(0.0, 0.0), at(103.0, 0.0), at(103.0, -1.0)], [0.0; 3]);
}

#[test]
fn an_incomplete_or_impossible_aurora_is_refused() {
    let gap = aurora(|list| drop(list.pop()));
    assert!(parse_aurora(&gap, now()).unwrap_err().to_string().contains("gaps"));
    assert!(parse_aurora(&aurora(|list| list.push(json!([5, 5, 101]))), now()).is_err());
    assert!(parse_aurora(&aurora(|list| list.push(json!([360, 5, 1]))), now()).is_err());
    assert!(parse_aurora(AURORA.replace("[Longitude, Latitude", "[Latitude, Longitude").as_bytes(), now()).is_err());
    for body in ["", "[]", "{}", "<html>"] {
        assert!(parse_aurora(body.as_bytes(), now()).is_err(), "{body}");
    }
}

/// Makes a source that asks the given server.
type Source = fn(&str) -> Box<dyn Connector>;

async fn fetch_from(s: &MockServer, c: &dyn Connector) -> (FetchContext, Result<FetchOutcome, ConnectorError>) {
    let http = Fetcher::new(NetworkPolicy::new(false), c.descriptor().hosts.clone(), FetcherConfig::default()).unwrap();
    let ctx = FetchContext { http, now: now() };
    let answer = c.fetch(&ctx).await;
    assert_eq!(s.received_requests().await.unwrap().len(), 1);
    (ctx, answer)
}

#[tokio::test]
async fn every_source_asks_for_its_file_and_an_unchanged_one_costs_nothing() {
    let sources: [(&str, Vec<u8>, Source); 3] = [
        ("/data/cache/metars.cache.csv.gz", METARS.to_vec(), |b| Box::new(AirportWeather::with_base_url(b, "127.0.0.1"))),
        ("/data/latest_obs/latest_obs.txt", BUOYS.into(), |b| Box::new(OceanBuoys::with_base_url(b, "127.0.0.1"))),
        ("/json/ovation_aurora_latest.json", aurora(|_| {}), |b| Box::new(Aurora::with_base_url(b, "127.0.0.1"))),
    ];
    for (file, body, source) in sources {
        let s = MockServer::start().await;
        let fresh = ResponseTemplate::new(200).insert_header("etag", "\"1\"").set_body_bytes(body);
        let unchanged = Mock::given(path(file)).and(wiremock::matchers::header("if-none-match", "\"1\""));
        unchanged.respond_with(ResponseTemplate::new(304)).with_priority(1).mount(&s).await;
        Mock::given(path(file)).respond_with(fresh).mount(&s).await;
        let c = source(&s.uri());
        let (ctx, answer) = fetch_from(&s, &*c).await;
        let FetchOutcome::Updated(b) = answer.unwrap() else { panic!("{file}") };
        assert!(!b.complete && b.records.len() + b.grids.len() > 0);
        assert!(b.records.iter().all(|r| c.descriptor().kinds.contains(&r.kind)));
        assert!(matches!(c.fetch(&ctx).await.unwrap(), FetchOutcome::NotModified), "{file}");
    }
}

#[tokio::test]
async fn a_damaged_answer_is_asked_for_again() {
    let s = MockServer::start().await;
    let damaged = ResponseTemplate::new(200).insert_header("etag", "\"1\"").set_body_string("maintenance");
    Mock::given(path("/data/latest_obs/latest_obs.txt")).respond_with(damaged).mount(&s).await;
    let c = OceanBuoys::with_base_url(&s.uri(), "127.0.0.1");
    let (ctx, answer) = fetch_from(&s, &c).await;
    assert!(matches!(answer, Err(ConnectorError::Schema(_))));
    assert!(c.fetch(&ctx).await.is_err());
    let again = &s.received_requests().await.unwrap()[1];
    assert!(!again.headers.contains_key("if-none-match"));
}
