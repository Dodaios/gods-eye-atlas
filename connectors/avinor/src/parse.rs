use crate::{AIRPORTS, ID};
use atlas_connector::domain::*;
use atlas_connector::{Batch, ConnectorError};
use chrono::NaiveDateTime;
use chrono_tz::Europe::Oslo;
use quick_xml::Reader;
use quick_xml::encoding::DecodingReader;
use quick_xml::events::{BytesStart, Event};
use std::collections::BTreeMap;

#[derive(Default)]
struct Flight {
    fields: BTreeMap<String, String>,
}

/// Reads one airport document.
///
/// Element and attribute names are matched without regard to case: the published documentation
/// and the live service have not always agreed on `uniqueID` / `uniqueId`.
pub fn parse(body: &[u8], retrieved_at: Timestamp) -> Result<Batch, ConnectorError> {
    // The feed declares ISO-8859-1; the decoder follows whatever the document declares.
    let mut reader = Reader::from_reader(DecodingReader::new(body));
    let (mut buf, mut airport, mut updated) = (Vec::new(), None::<String>, None::<Timestamp>);
    let (mut flight, mut field) = (None::<Flight>, None::<String>);
    let mut batch = Batch::default();
    let mut seen_root = false;
    let mut closed_root = false;
    loop {
        let event = reader.read_event_into(&mut buf).map_err(|e| ConnectorError::schema(format!("not well-formed XML: {e}")))?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Decl(d) => {
                if let Some(encoding) = d.encoder() {
                    reader.get_mut().set_encoding(encoding);
                }
            }
            Event::Start(e) | Event::Empty(e) => {
                let name = e.local_name().as_ref().to_lowercase();
                let attrs = attributes(&e)?;
                // `<airport>` is both the document root and a field inside a flight.
                match (name.as_str(), &mut flight) {
                    ("airport", None) => {
                        seen_root = true;
                        airport = attrs.get("name").cloned();
                    }
                    ("flights", None) => updated = attrs.get("lastupdate").map(|t| time(t)).transpose()?,
                    ("flight", None) => {
                        let mut f = Flight::default();
                        if let Some(id) = attrs.get("uniqueid") {
                            f.fields.insert("uniqueid".into(), id.clone());
                        }
                        flight = Some(f);
                    }
                    (_, Some(f)) => {
                        for (k, v) in attrs {
                            f.fields.insert(format!("{name}@{k}"), v);
                        }
                        field = (!empty).then_some(name);
                    }
                    _ => {}
                }
            }
            Event::Text(t) => {
                if let (Some(f), Some(name)) = (&mut flight, &field) {
                    f.fields.entry(name.clone()).or_default().push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                if let (Some(f), Some(name)) = (&mut flight, &field) {
                    let text = quick_xml::escape::resolve_predefined_entity(&r).unwrap_or("");
                    f.fields.entry(name.clone()).or_default().push_str(text);
                }
            }
            Event::End(e) => match (e.local_name().as_ref().to_lowercase().as_str(), flight.is_some()) {
                ("flight", true) => {
                    let f = flight.take().expect("checked");
                    field = None;
                    let label =
                        f.fields.get("flight_id").or(f.fields.get("uniqueid")).cloned().unwrap_or_else(|| "flight without id".into());
                    match record(f, airport.as_deref(), updated, retrieved_at) {
                        Ok(r) => batch.records.push(r),
                        Err(e) => batch.rejected.push(format!("{label}: {e}")),
                    }
                }
                ("airport", false) => closed_root = true,
                _ => field = None,
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    if !seen_root || !closed_root {
        return Err(ConnectorError::schema(if seen_root { "the document is cut off" } else { "no <airport> element" }));
    }
    let airport = airport.ok_or_else(|| ConnectorError::schema("<airport> has no name"))?;
    batch.data_timestamp = updated;
    if let Some(r) = activity(&airport, &batch.records, updated.unwrap_or(retrieved_at), retrieved_at) {
        batch.records.push(r);
    }
    Ok(batch)
}

fn attributes(e: &BytesStart) -> Result<BTreeMap<String, String>, ConnectorError> {
    e.attributes()
        .map(|a| {
            let a = a.map_err(ConnectorError::schema)?;
            let key = a.key.local_name().as_ref().to_lowercase();
            let value = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map_err(ConnectorError::schema)?;
            Ok((key, value.into_owned()))
        })
        .collect()
}

/// Times are UTC. Some fields have been seen without the trailing `Z`.
fn time(s: &str) -> Result<Timestamp, ConnectorError> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.to_utc())
        .or_else(|_| s.parse::<NaiveDateTime>().map(|t| t.and_utc()))
        .map_err(|e| ConnectorError::schema(format!("time `{s}`: {e}")))
}

fn record(f: Flight, airport: Option<&str>, updated: Option<Timestamp>, retrieved_at: Timestamp) -> Result<Record, String> {
    let get = |k: &str| f.fields.get(k).map(|s| s.trim()).filter(|s| !s.is_empty());
    let need = |k: &str| get(k).ok_or_else(|| format!("missing <{k}>"));
    let number = need("flight_id")?.replace(' ', "").to_uppercase();
    let scheduled = time(need("schedule_time")?).map_err(|e| e.to_string())?;
    let direction = match need("arr_dep")?.to_uppercase().as_str() {
        "A" => "arrival",
        "D" => "departure",
        other => return Err(format!("unknown direction `{other}`")),
    };
    let key = get("uniqueid").map_or_else(|| format!("{number}-{}-{direction}", scheduled.format("%Y%m%dT%H%M")), str::to_owned);
    let (code, status_time) =
        (get("status@code").map(str::to_uppercase), get("status@time").map(time).transpose().map_err(|e| e.to_string())?);
    let other = get("airport").map(str::to_uppercase);
    let arrow = if direction == "arrival" { "from" } else { "to" };
    let title = format!("{number} {arrow} {}", other.as_deref().unwrap_or("unknown airport"));

    let mut r = Record::new(ID, key, kinds::FLIGHT, title, scheduled, retrieved_at);
    r.published_at = updated;
    // No status is common and is reported as exactly that.
    let status = match code.as_deref() {
        Some("A") => "arrived",
        Some("D") => "departed",
        Some("C") => "cancelled",
        Some("E") => "new time",
        Some("N") => "new information",
        Some(_) => "other",
        None => "not published",
    };
    let actual = matches!(code.as_deref(), Some("A" | "D")).then_some(status_time).flatten();
    let estimated = matches!(code.as_deref(), Some("E")).then_some(status_time).flatten();
    r.summary = Some(match (status, actual.or(estimated)) {
        ("cancelled", _) => "Cancelled".to_owned(),
        (s, Some(t)) => format!("{}{} {} UTC", s[..1].to_uppercase(), &s[1..], t.format("%H:%M")),
        (s, None) => format!("Status {s}"),
    });
    let delay = actual.or(estimated).map(|t| (t - scheduled).num_minutes());
    // The operating date is the calendar day at the airport, not in UTC.
    let date = scheduled.with_timezone(&Oslo).date_naive();
    let mut r = r
        .with_attr("flight_number", number)
        .with_attr("airline", get("airline"))
        .with_attr("airport", airport)
        .with_attr("direction", direction)
        .with_attr("other_airport", other)
        .with_attr("via_airports", get("via_airport"))
        .with_attr("operating_date", date.to_string())
        .with_attr("scheduled_time", scheduled.to_rfc3339())
        .with_attr("estimated_time", estimated.map(|t| t.to_rfc3339()))
        .with_attr("actual_time", actual.map(|t| t.to_rfc3339()))
        .with_attr("delay_minutes", delay)
        .with_attr("status", status)
        .with_attr("status_code", code)
        .with_attr(
            "traffic_type",
            match get("dom_int") {
                Some("D") => Some("domestic"),
                Some("I") => Some("international"),
                Some("S") => Some("schengen"),
                _ => None,
            },
        )
        .with_attr("gate", get("gate"))
        .with_attr("check_in", get("check_in"))
        .with_attr("belt", get("belt").or(get("belt_number")));
    // Anything about shared flight numbers is kept as published.
    for (k, v) in f.fields.iter().filter(|(k, v)| k.contains("codeshare") && !v.trim().is_empty()) {
        r = r.with_attr(&k.replace('@', "_"), v.trim());
    }
    Ok(r)
}

/// One aggregate marker per airport; single flights are listed, not plotted.
fn activity(airport: &str, flights: &[Record], at: Timestamp, retrieved_at: Timestamp) -> Option<Record> {
    let &(code, name, lon, lat) = AIRPORTS.iter().find(|a| a.0.eq_ignore_ascii_case(airport))?;
    let count = |f: &dyn Fn(&Record) -> bool| flights.iter().filter(|r| f(r)).count() as u64;
    let is = |k: &'static str, v: &'static str| move |r: &Record| r.attributes.get(k).is_some_and(|x| x == v);
    let mut r = Record::new(ID, format!("airport:{code}"), "airport_activity", format!("{name} ({code})"), at, retrieved_at);
    r.geometry = Some(Geometry::Point([lon, lat]));
    r.published_at = Some(at);
    r.value = Some(flights.len() as f64);
    r.unit = Some("flights".into());
    Some(
        r.with_attr("airport", code)
            .with_attr("arrivals", count(&is("direction", "arrival")))
            .with_attr("departures", count(&is("direction", "departure")))
            .with_attr("cancelled", count(&is("status", "cancelled")))
            .with_attr(
                "delayed_15_min_or_more",
                count(&|r| r.attributes.get("delay_minutes").and_then(|v| v.as_i64()).is_some_and(|d| d >= 15)),
            )
            .with_attr("without_status", count(&is("status", "not published"))),
    )
}
