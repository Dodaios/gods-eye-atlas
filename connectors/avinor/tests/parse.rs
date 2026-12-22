use atlas_connector::domain::{Record, Utc};
use atlas_connector_avinor::parse;

const FEED: &[u8] = include_bytes!("fixtures/osl-constructed.xml");

fn flight(number: &str) -> Record {
    parse(FEED, Utc::now()).unwrap().records.into_iter().find(|r| r.attributes.get("flight_number").is_some_and(|n| n == number)).unwrap()
}

#[test]
fn actual_and_estimated_times_are_kept_apart() {
    let departed = flight("SK4035");
    assert_eq!(departed.attributes["status"], "departed");
    assert_eq!(departed.attributes["actual_time"], "2026-12-22T08:01:00+00:00");
    assert_eq!(departed.attributes["delay_minutes"], 6);
    assert!(!departed.attributes.contains_key("estimated_time"));
    let late = flight("LH864");
    assert_eq!(late.attributes["estimated_time"], "2026-12-22T23:25:00+00:00");
    assert_eq!(late.attributes["delay_minutes"], 45);
    assert!(!late.attributes.contains_key("actual_time"));
}

#[test]
fn the_operating_date_is_the_local_day_across_midnight() {
    // 22:40 UTC is still the 22nd in Oslo; 23:30 UTC is already the 23rd.
    assert_eq!(flight("LH864").attributes["operating_date"], "2026-12-22");
    assert_eq!(flight("WF149").attributes["operating_date"], "2026-12-23");
}

#[test]
fn a_missing_status_is_stated_and_never_read_as_on_time() {
    let r = flight("WF149");
    assert_eq!(r.attributes["status"], "not published");
    assert!(!r.attributes.contains_key("delay_minutes"));
}

#[test]
fn cancellations_codeshares_and_latin1_text_survive() {
    assert_eq!(flight("DY620").attributes["status"], "cancelled");
    assert_eq!(flight("KL1197").attributes["codeshareflightnumbers"], "DL9392");
    assert_eq!(flight("WF149").attributes["via_airports"], "ØRS & HOV");
}

#[test]
fn unusable_entries_are_reported_and_the_airport_is_summarised() {
    let b = parse(FEED, Utc::now()).unwrap();
    assert_eq!(b.rejected, ["XX1: missing <schedule_time>"]);
    let airport = b.records.iter().find(|r| r.kind == "airport_activity").unwrap();
    assert_eq!(airport.value, Some(5.0));
    assert_eq!(airport.attributes["cancelled"], 1);
    assert_eq!(airport.attributes["delayed_15_min_or_more"], 1);
    assert_eq!(airport.attributes["without_status"], 1);
}

#[test]
fn truncated_or_foreign_documents_are_errors() {
    for body in [&FEED[..900], b"<html><body>maintenance</body></html>", b"", b"{}"] {
        assert!(parse(body, Utc::now()).is_err());
    }
}

#[test]
fn an_airport_without_flights_is_valid() {
    let b = parse(br#"<airport name="OSL"><flights lastUpdate="2026-12-22T08:03:41"/></airport>"#, Utc::now()).unwrap();
    assert_eq!(b.records.len(), 1);
    assert_eq!(b.records[0].value, Some(0.0));
}

/// Five flights of a real response, see `fixtures/README.md`.
#[test]
fn the_real_feed_is_read() {
    let b = parse(include_bytes!("fixtures/osl-excerpt.xml"), Utc::now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len()), (6, 0), "five flights and the airport");
    assert_eq!(b.data_timestamp.unwrap().to_rfc3339(), "2026-12-22T11:13:28.933103+00:00");
    let flight = |n: &str| b.records.iter().find(|r| r.attributes.get("flight_number").is_some_and(|f| f == n)).unwrap();
    assert_eq!(
        (flight("DY1784").attributes["status"].as_str(), flight("DY1784").attributes["delay_minutes"].as_i64()),
        (Some("departed"), Some(17))
    );
    assert_eq!(flight("SK1465").attributes["status"], "not published");
    assert_eq!(flight("WF162").attributes["via_airports"], "FDE");
    // Early by eight minutes, which is not a delay.
    assert_eq!(flight("BA768").attributes["delay_minutes"], -8);
}
