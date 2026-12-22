//! The `.idx` file next to each GRIB file: one line per message with its byte offset.
//!
//! `581:34689268:d=2026122200:TMP:2 m above ground:9 hour fcst:`

use atlas_connector::ConnectorError;
use atlas_connector::domain::Timestamp;

/// Larger than any 1° message by an order of magnitude; a corrupt offset must not cause a large download.
const MAX_MESSAGE_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub offset: u64,
    pub parameter: String,
    pub level: String,
    /// `anl`, `9 hour fcst`, or a period such as `6-9 hour ave fcst`.
    pub time: String,
}

/// Parses an index and checks that it belongs to `run`.
pub fn parse(body: &[u8], run: Timestamp) -> Result<Vec<Entry>, ConnectorError> {
    let text = std::str::from_utf8(body).map_err(|_| ConnectorError::schema("index is not text"))?;
    let stamp = format!("d={}", run.format("%Y%m%d%H"));
    let mut out: Vec<Entry> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let bad = |what: &str| ConnectorError::schema(format!("index line {}: {what}", i + 1));
        let mut f = line.split(':');
        let (Some(_), Some(offset), Some(date), Some(parameter), Some(level), Some(time)) =
            (f.next(), f.next(), f.next(), f.next(), f.next(), f.next())
        else {
            return Err(bad("too few columns"));
        };
        let offset = offset.parse().map_err(|_| bad("offset is not a number"))?;
        if date != stamp {
            return Err(bad(&format!("expected {stamp}, found {date}")));
        }
        if out.last().is_some_and(|e| e.offset > offset) {
            return Err(bad("offsets are not ascending"));
        }
        out.push(Entry { offset, parameter: parameter.into(), level: level.into(), time: time.into() });
    }
    if out.is_empty() { Err(ConnectorError::schema("index is empty")) } else { Ok(out) }
}

/// The first and last byte of the instantaneous field `parameter` at `level`, `step` hours into the run.
pub fn byte_range(index: &[Entry], parameter: &str, level: &str, step: i64) -> Result<(u64, u64), ConnectorError> {
    // Averages over a period share the parameter and level, so the time column must match exactly.
    let time = if step == 0 { "anl".to_owned() } else { format!("{step} hour fcst") };
    let at = index
        .iter()
        .position(|e| e.parameter == parameter && e.level == level && e.time == time)
        .ok_or_else(|| ConnectorError::schema(format!("index has no `{parameter}` at `{level}` for `{time}`")))?;
    let start = index[at].offset;
    // The last message has no successor; the server cuts an over-long range at the end of the file.
    let end = index[at..].iter().map(|e| e.offset).find(|&o| o > start).unwrap_or(start + MAX_MESSAGE_BYTES);
    if end - start > MAX_MESSAGE_BYTES {
        return Err(ConnectorError::schema(format!("`{parameter}` at `{level}` claims {} bytes", end - start)));
    }
    Ok((start, end - 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    const REAL: &[u8] = include_bytes!("../tests/fixtures/gfs-2026122200-f009.idx");

    fn run() -> Timestamp {
        Utc.with_ymd_and_hms(2026, 12, 22, 0, 0, 0).unwrap()
    }

    #[test]
    fn finds_the_byte_range_of_a_field_in_a_real_index() {
        let index = parse(REAL, run()).unwrap();
        assert_eq!(byte_range(&index, "TMP", "2 m above ground", 9).unwrap(), (34_689_268, 34_736_080));
        assert_eq!(byte_range(&index, "PRMSL", "mean sea level", 9).unwrap().0, 0);
    }

    #[test]
    fn the_instantaneous_rate_is_not_confused_with_the_average() {
        let index = parse(REAL, run()).unwrap();
        assert_eq!(byte_range(&index, "PRATE", "surface", 9).unwrap().0, 35_387_708);
        assert!(byte_range(&index, "PRATE", "surface", 6).is_err());
    }

    #[test]
    fn a_missing_field_is_named() {
        let index = parse(REAL, run()).unwrap();
        let e = byte_range(&index, "TMP", "80 m above ground", 9).unwrap_err().to_string();
        assert!(e.contains("80 m above ground"), "{e}");
    }

    #[test]
    fn corrupt_indexes_are_refused() {
        for (body, why) in [
            (&b""[..], "empty"),
            (b"<html>not found</html>", "columns"),
            (b"1:x:d=2026122200:TMP:2 m above ground:anl:", "number"),
            (b"1:0:d=2026122118:TMP:2 m above ground:anl:", "expected d=2026122200"),
            (b"1:50:d=2026122200:A:b:anl:\n2:10:d=2026122200:C:d:anl:", "ascending"),
            (b"\xff\xfe", "not text"),
        ] {
            let e = parse(body, run()).unwrap_err().to_string();
            assert!(e.contains(why), "{e}");
        }
        let huge = parse(b"1:0:d=2026122200:TMP:2 m above ground:anl:\n2:900000000:d=2026122200:C:d:anl:", run()).unwrap();
        assert!(byte_range(&huge, "TMP", "2 m above ground", 0).is_err());
    }

    #[test]
    fn the_last_message_gets_a_bounded_range() {
        let index = parse(b"1:100:d=2026122200:TMP:2 m above ground:anl:", run()).unwrap();
        assert_eq!(byte_range(&index, "TMP", "2 m above ground", 0).unwrap(), (100, 100 + MAX_MESSAGE_BYTES - 1));
    }
}
