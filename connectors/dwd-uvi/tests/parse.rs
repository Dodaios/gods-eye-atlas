use atlas_connector::domain::Utc;
use atlas_connector_dwd_uvi::{PLACES, parse};
use serde_json::{Value, json};

const REAL: &[u8] = include_bytes!("fixtures/uvi-2026-11-17.json");

#[test]
fn reads_the_real_file_completely() {
    let b = parse(REAL, Utc::now()).unwrap();
    assert_eq!(b.records.len(), PLACES.len() * 3);
    assert!(b.rejected.is_empty(), "{:?}", b.rejected);
    // 07:30 in Berlin during winter time.
    assert_eq!(b.data_timestamp.unwrap().to_rfc3339(), "2026-11-17T06:30:00+00:00");
}

#[test]
fn zero_is_a_value_and_days_are_counted_from_forecast_day() {
    let b = parse(REAL, Utc::now()).unwrap();
    let r = b.records.iter().find(|r| r.source_key == "Norderney:2026-11-17").unwrap();
    assert_eq!(r.value, Some(0.0));
    assert_eq!(r.valid_from.unwrap().to_rfc3339(), "2026-11-16T23:00:00+00:00");
    assert!(b.records.iter().any(|r| r.source_key == "Leipzig:2026-11-18" && r.value == Some(1.0)));
}

#[test]
fn a_day_spanning_the_clock_change_is_25_hours_long() {
    let mut doc: Value = serde_json::from_slice(REAL).unwrap();
    doc["forecast_day"] = json!("2026-10-25");
    doc["last_update"] = json!("2026-10-25T07:30:00");
    let b = parse(doc.to_string().as_bytes(), Utc::now()).unwrap();
    let r = b.records.iter().find(|r| r.source_key == "Berlin:2026-10-25").unwrap();
    assert_eq!((r.valid_to.unwrap() - r.valid_from.unwrap()).num_hours(), 25);
}

#[test]
fn unknown_places_and_missing_days_are_reported_not_guessed() {
    let doc = json!({"last_update":"2026-06-01T07:30:00","forecast_day":"2026-06-01","content":[
        {"city":"Atlantis","forecast":{"today":5,"tomorrow":5,"dayafter_to":5}},
        {"city":"Berlin","forecast":{"today":6,"tomorrow":null}}]});
    let b = parse(doc.to_string().as_bytes(), Utc::now()).unwrap();
    assert_eq!(b.records.len(), 1);
    assert_eq!(b.records[0].attributes["exposure"], "high");
    assert_eq!(b.rejected.len(), 3);
}

#[test]
fn a_changed_schema_is_an_error() {
    for body in ["", "[]", "{}", r#"{"last_update":"2026-06-01T07:30:00","content":[]}"#, "<html>"] {
        assert!(parse(body.as_bytes(), Utc::now()).is_err(), "{body}");
    }
}

#[test]
fn a_winter_day_has_mostly_zeros_and_none_of_them_is_lost() {
    let b = parse(include_bytes!("fixtures/uvi-2026-12-22.json"), Utc::now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len()), (PLACES.len() * 3, 0));
    assert!(b.records.iter().filter(|r| r.value == Some(0.0)).count() > 60);
    let today = b.records.iter().find(|r| r.source_key == "Frankfurt/Main:2026-12-22").unwrap();
    assert_eq!(today.value, Some(1.0));
}
