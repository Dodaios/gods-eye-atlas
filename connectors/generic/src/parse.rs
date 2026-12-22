use crate::manifest::*;
use atlas_connector::domain::*;
use atlas_connector::{Batch, ConnectorError};
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

const MAX_ITEMS: usize = 200_000;
/// Long texts stay with the provider; the map links to them.
const MAX_TEXT: usize = 2_000;

/// Turns a file or response into records exactly as the manifest describes. An entry that does not
/// fit is reported in `rejected`; if none fits, the whole document is refused.
pub fn parse(m: &Manifest, body: &[u8], now: Timestamp) -> Result<Batch, ConnectorError> {
    let items = items(m, body)?;
    if items.len() > MAX_ITEMS {
        return Err(ConnectorError::schema(format!("{} entries; the limit is {MAX_ITEMS}", items.len())));
    }
    let total = items.len();
    let mut batch = Batch::default();
    let mut nameless = false;
    let mut series: BTreeMap<String, SeriesBatch> = BTreeMap::new();
    let mut groups: BTreeMap<String, Vec<Record>> = BTreeMap::new();
    let mut records: BTreeMap<String, Record> = BTreeMap::new();
    for (i, item) in items.iter().enumerate() {
        match entry(m, item, now) {
            Ok((record, point)) => {
                batch.data_timestamp = batch.data_timestamp.max(Some(record.published_at.unwrap_or(record.event_time).min(now)));
                if let Some(a) = &m.aggregate {
                    groups.entry(text(&a.group_by, item).unwrap_or_else(|| "Other".into())).or_default().push(record);
                    continue;
                }
                if let Some((s, p)) = point {
                    series.entry(s.id.clone()).or_insert_with(|| SeriesBatch { series: s, points: vec![] }).points.push(p);
                }
                // Several rows about one thing are its history or its forecast. The map shows the row
                // that is closest to now; the series keeps them all.
                let distance = |r: &Record| (r.event_time - now).abs();
                match records.entry(record.id.clone()) {
                    Entry::Vacant(e) => drop(e.insert(record)),
                    Entry::Occupied(mut e) if distance(&record) < distance(e.get()) => drop(e.insert(record)),
                    Entry::Occupied(_) => {}
                }
            }
            Err(e) => {
                match text(&m.mapping.key, item).filter(|_| m.aggregate.is_none()) {
                    Some(key) => batch.unread_keys.push(key),
                    // It could be anything, or be missing in a total.
                    None => nameless = true,
                }
                if batch.rejected.len() < 100 {
                    batch.rejected.push(format!("entry {}: {e}", i + 1));
                }
            }
        }
    }
    if total > 0 && records.is_empty() && groups.is_empty() {
        return Err(ConnectorError::schema(format!("none of {total} entries fits the mapping; {}", batch.rejected[0])));
    }
    batch.records = records.into_values().collect();
    if let Some(a) = &m.aggregate {
        batch.records =
            groups.into_iter().filter(|(_, g)| g.len() >= a.min_group_size as usize).map(|(k, g)| total_of(m, a, &k, &g, now)).collect();
    }
    batch.series = series.into_values().collect();
    batch.complete = (m.complete || m.aggregate.is_some()) && !nameless;
    Ok(batch)
}

fn items(m: &Manifest, body: &[u8]) -> Result<Vec<Value>, ConnectorError> {
    if m.format == Format::Csv {
        let body = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
        let first = body.split(|b| *b == b'\n').next().unwrap_or_default();
        let count = |d: u8| first.iter().filter(|b| **b == d).count();
        let delimiter = b",;\t".iter().copied().max_by_key(|d| count(*d)).unwrap_or(b',');
        let mut reader = csv::ReaderBuilder::new().delimiter(delimiter).trim(csv::Trim::All).from_reader(body);
        let header = reader.headers().map_err(ConnectorError::schema)?.clone();
        return reader
            .records()
            .map(|r| {
                let r = r.map_err(ConnectorError::schema)?;
                Ok(Value::Object(header.iter().zip(r.iter()).map(|(k, v)| (k.to_owned(), Value::from(v))).collect()))
            })
            .collect();
    }
    let mut doc: Value = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    let default = if m.format == Format::Geojson { "/features" } else { "" };
    let pointer = m.mapping.items.as_deref().unwrap_or(default);
    match doc.pointer_mut(pointer).map(Value::take) {
        Some(Value::Array(a)) => Ok(a),
        // A list that is keyed by name is as common as a plain one.
        Some(Value::Object(o)) if pointer.is_empty() && m.format == Format::Json && o.values().all(Value::is_object) => {
            Ok(o.into_iter().map(|(_, v)| v).collect())
        }
        Some(_) => Err(ConnectorError::schema(format!("`{pointer}` is not a list"))),
        None => Err(ConnectorError::schema(format!("there is no `{pointer}` in the document"))),
    }
}

fn entry(m: &Manifest, item: &Value, now: Timestamp) -> Result<(Record, Option<(Series, Point)>), String> {
    let map = &m.mapping;
    let key = text(&map.key, item).ok_or("no key")?;
    let title = text(&map.title, item).ok_or("no title")?;
    let at = time(&map.time, item)?.ok_or("no time")?;
    let optional = |t: &Option<TimeField>| t.as_ref().map_or(Ok(None), |t| time(t, item));
    let mut r = Record::new(&m.id, key, &m.kind, title, at, now);
    r.geometry = geometry(m, item)?;
    r.summary = map.summary.as_ref().and_then(|f| text(f, item));
    r.quality = map.quality.as_ref().and_then(|f| text(f, item));
    // Only web addresses are kept: the interface turns this into a link.
    r.url = map.url.as_ref().and_then(|f| text(f, item)).filter(|u| u.starts_with("https://") || u.starts_with("http://"));
    r.published_at = optional(&map.published_at)?;
    r.valid_from = optional(&map.valid_from)?;
    r.valid_to = optional(&map.valid_to)?;
    if let Some(n) = &map.value {
        r.value = number(m, n, item)?;
        r.unit = r.value.map(|_| n.unit.clone());
    }
    r.uncertainty = map.uncertainty.as_ref().map_or(Ok(None), |n| number(m, n, item))?;
    for (name, pointer) in &map.attributes {
        match item.pointer(pointer) {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) => r = r.with_attr(name, short(s)),
            Some(v) => r = r.with_attr(name, v.clone()),
        }
    }
    let point = match (&map.series, r.value) {
        (Some(s), Some(value)) => {
            let place = s.place.as_ref().map_or_else(|| Some(r.source_key.clone()), |f| text(f, item)).ok_or("no place for the series")?;
            let issued = optional(&s.issued)?;
            let position = r.geometry.as_ref().map(Geometry::center);
            let band = |n: &Option<Number>| n.as_ref().map_or(Ok(None), |n| number(m, n, item));
            let series = Series {
                id: format!("{}:{place}:{}", m.id, s.metric),
                source_id: m.id.clone(),
                kind: if s.issued.is_some() { SeriesKind::OfficialForecast } else { SeriesKind::Observation },
                place,
                metric: s.metric.clone(),
                title: None,
                unit: map.value.as_ref().map(|n| n.unit.clone()).unwrap_or_default(),
                lon: position.map(|p| p[0]),
                lat: position.map(|p| p[1]),
                record_id: Some(r.id.clone()),
            };
            Some((series, Point { at, issued, value, p10: band(&s.p10)?, p90: band(&s.p90)? }))
        }
        _ => None,
    };
    Ok((r, point))
}

fn total_of(m: &Manifest, a: &Aggregate, group: &str, entries: &[Record], now: Timestamp) -> Record {
    let latest = entries.iter().map(|r| r.event_time).max().unwrap_or(now);
    let mut r = Record::new(&m.id, group, &m.kind, format!("{group}: {} {}", entries.len(), a.unit), latest, now);
    r.value = Some(entries.len() as f64);
    r.unit = Some(a.unit.clone());
    let centers: Vec<_> = entries.iter().filter_map(|r| r.geometry.as_ref().map(Geometry::center)).collect();
    if !centers.is_empty() {
        let mean = |i: usize| centers.iter().map(|c| c[i]).sum::<f64>() / centers.len() as f64;
        // Rounded to about a kilometre, so the mean of a small group does not reveal a member.
        r.geometry = Some(Geometry::Point([(mean(0) * 100.0).round() / 100.0, (mean(1) * 100.0).round() / 100.0]));
    }
    r.with_attr("group", group)
}

fn geometry(m: &Manifest, item: &Value) -> Result<Option<Geometry>, String> {
    let map = &m.mapping;
    if let (Some(x), Some(y)) = (&map.longitude, &map.latitude) {
        return match (as_number(item.pointer(x), m.decimal)?, as_number(item.pointer(y), m.decimal)?) {
            (Some(x), Some(y)) => Geometry::point(x, y).map(Some).map_err(|e| e.to_string()),
            _ => Ok(None),
        };
    }
    match item.get("geometry") {
        Some(g) if m.format == Format::Geojson && !g.is_null() => Geometry::from_geojson(g).map(Some),
        _ => Ok(None),
    }
}

fn short(s: &str) -> String {
    s.trim().chars().take(MAX_TEXT).collect()
}

fn text(f: &Field, item: &Value) -> Option<String> {
    let s = match f {
        Field::Constant { value } => value.clone(),
        Field::Pointer(p) => match item.pointer(p)? {
            Value::String(s) => short(s),
            v @ (Value::Number(_) | Value::Bool(_)) => v.to_string(),
            _ => return None,
        },
    };
    (!s.is_empty()).then_some(s)
}

fn as_number(v: Option<&Value>, decimal: Option<Decimal>) -> Result<Option<f64>, String> {
    let s = match v {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Number(n)) => return Ok(n.as_f64()),
        Some(Value::String(s)) if s.trim().is_empty() => return Ok(None),
        Some(Value::String(s)) => s.trim(),
        Some(other) => return Err(format!("`{other}` is not a number")),
    };
    let plain = match decimal {
        Some(Decimal::Point) => s.replace(',', ""),
        Some(Decimal::Comma) => s.replace('.', "").replace(',', "."),
        None => match s.split_once(',') {
            None => s.to_owned(),
            // Three digits after a single comma: thousands or decimals, unless a zero comes first.
            Some((whole, rest)) if rest.len() == 3 && !matches!(whole.trim_start_matches(['+', '-']), "" | "0") => {
                return Err(format!("`{}` can be read in two ways; say in the manifest what `decimal` is", short(s)));
            }
            Some((whole, rest)) => format!("{whole}.{rest}"),
        },
    };
    plain.parse().map(Some).map_err(|_| format!("`{}` is not a number", short(s)))
}

fn number(m: &Manifest, n: &Number, item: &Value) -> Result<Option<f64>, String> {
    let v = as_number(item.pointer(&n.from), m.decimal)?.map(|v| v * n.scale + n.offset);
    match v {
        Some(v) if !v.is_finite() => Err("the value is not finite".into()),
        // Hides the noise of the conversion, not digits of the measurement.
        v => Ok(v.map(|v| (v * 1e6).round() / 1e6)),
    }
}

fn time(t: &TimeField, item: &Value) -> Result<Option<Timestamp>, String> {
    let found = match &t.from {
        Field::Pointer(p) => item.pointer(p),
        Field::Constant { value } => Some(&Value::String(value.clone())),
    };
    let raw = match found {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => return Ok(None),
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(v) => v.to_string(),
    };
    let bad = || format!("`{}` is not a time in the stated format", short(&raw));
    let zone: chrono_tz::Tz = t.timezone.as_deref().and_then(|z| z.parse().ok()).unwrap_or(chrono_tz::UTC);
    let local = |n: NaiveDateTime| match zone.from_local_datetime(&n) {
        chrono::LocalResult::Single(d) => Ok(d.to_utc()),
        // The repeated hour in autumn: the first of both is meant unless the source says otherwise.
        chrono::LocalResult::Ambiguous(d, _) => Ok(d.to_utc()),
        chrono::LocalResult::None => Err(format!("{n} does not exist in {zone}")),
    };
    let out = match &t.format {
        TimeFormat::Unix => raw.parse::<f64>().ok().and_then(|s| DateTime::from_timestamp_millis((s * 1000.0) as i64)).ok_or_else(bad)?,
        TimeFormat::UnixMs => raw.parse::<f64>().ok().and_then(|ms| DateTime::from_timestamp_millis(ms as i64)).ok_or_else(bad)?,
        TimeFormat::Iso => {
            if let Ok(d) = DateTime::parse_from_rfc3339(&raw) {
                d.to_utc()
            } else if let Some(n) = ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"]
                .iter()
                .find_map(|f| NaiveDateTime::parse_from_str(&raw, f).ok())
            {
                local(n)?
            } else {
                local(NaiveDate::parse_from_str(&raw, "%Y-%m-%d").map_err(|_| bad())?.and_time(NaiveTime::MIN))?
            }
        }
        TimeFormat::Pattern(p) => {
            if let Ok(d) = DateTime::parse_from_str(&raw, p) {
                d.to_utc()
            } else if let Ok(n) = NaiveDateTime::parse_from_str(&raw, p) {
                local(n)?
            } else {
                local(NaiveDate::parse_from_str(&raw, p).map_err(|_| bad())?.and_time(NaiveTime::MIN))?
            }
        }
    };
    Ok(Some(out))
}

/// The document's shape without its contents, to help write a mapping.
pub fn outline(format: Format, body: &[u8]) -> Result<Map<String, Value>, ConnectorError> {
    fn walk(v: &Value, at: &str, depth: usize, out: &mut Map<String, Value>) {
        match v {
            _ if out.len() >= 200 || depth > 8 => {}
            Value::Object(o) => {
                o.iter().for_each(|(k, v)| walk(v, &format!("{at}/{}", k.replace('~', "~0").replace('/', "~1")), depth + 1, out))
            }
            Value::Array(a) => {
                out.insert(at.to_owned(), format!("list of {}", a.len()).into());
                if let Some(first) = a.first() {
                    walk(first, &format!("{at}/0"), depth + 1, out);
                }
            }
            Value::String(_) => drop(out.insert(at.to_owned(), "text".into())),
            Value::Number(_) => drop(out.insert(at.to_owned(), "number".into())),
            Value::Bool(_) => drop(out.insert(at.to_owned(), "yes/no".into())),
            Value::Null => drop(out.insert(at.to_owned(), "empty".into())),
        }
    }
    let mut out = Map::new();
    if format == Format::Csv {
        let body = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
        let line = String::from_utf8_lossy(body.split(|b| *b == b'\n').next().unwrap_or_default()).into_owned();
        for column in line.split([',', ';', '\t']) {
            out.insert(format!("/{}", column.trim().trim_matches('"')), "column".into());
        }
        return Ok(out);
    }
    walk(&serde_json::from_slice(body).map_err(ConnectorError::schema)?, "", 0, &mut out);
    Ok(out)
}
