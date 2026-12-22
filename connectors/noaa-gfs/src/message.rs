//! Decoding of one GRIB2 message into a global 1° raster.

use crate::packing::{int, uint, unpack};
use atlas_connector::ConnectorError;
use atlas_connector::domain::Timestamp;
use chrono::{TimeZone, Utc};

const COLUMNS: usize = 360;
pub const HEIGHT: usize = 181;
/// One more than the model's columns: 180° is stored at both edges, so the raster has no seam.
pub const WIDTH: usize = COLUMNS + 1;

/// A field as the index names it and as the message must identify itself.
pub struct Field {
    pub parameter: &'static str,
    pub level: &'static str,
    /// Discipline, category and number (WMO code tables 0.0, 4.1 and 4.2).
    code: (u32, u32, u32),
    /// Surface type (code table 4.5) and height in metres, if it has one.
    surface: (u32, Option<u32>),
    /// Limits in the unit of the message. Anything outside means that the decoding went wrong.
    plausible: std::ops::RangeInclusive<f32>,
}

pub const TEMPERATURE: Field =
    Field { parameter: "TMP", level: "2 m above ground", code: (0, 0, 0), surface: (103, Some(2)), plausible: 170.0..=340.0 };
pub const WIND_U: Field =
    Field { parameter: "UGRD", level: "10 m above ground", code: (0, 2, 2), surface: (103, Some(10)), plausible: -150.0..=150.0 };
pub const WIND_V: Field =
    Field { parameter: "VGRD", level: "10 m above ground", code: (0, 2, 3), surface: (103, Some(10)), plausible: -150.0..=150.0 };
pub const PRESSURE: Field =
    Field { parameter: "PRMSL", level: "mean sea level", code: (0, 3, 1), surface: (101, None), plausible: 85_000.0..=110_000.0 };
pub const PRECIPITATION: Field = Field { parameter: "PRATE", level: "surface", code: (0, 1, 7), surface: (1, None), plausible: 0.0..=0.2 };

/// Splits a message with exactly one field into sections 1 and 3 to 7.
fn sections(message: &[u8]) -> Result<[&[u8]; 6], String> {
    let stated = message.get(8..16).map(|b| u64::from_be_bytes(b.try_into().expect("eight bytes")));
    if !message.starts_with(b"GRIB") || message.get(7) != Some(&2) || stated != Some(message.len() as u64) {
        return Err(format!("not a complete GRIB2 message ({} bytes)", message.len()));
    }
    let mut found = Vec::new();
    let mut rest = &message[16..];
    while rest != b"7777" {
        let len = uint(rest, 1, 4)? as usize;
        if len < 5 || len > rest.len() {
            return Err(format!("a section states {len} bytes, {} are left", rest.len()));
        }
        let (section, after) = rest.split_at(len);
        found.push(section);
        rest = after;
    }
    // Section 2 is for local use and optional.
    found.retain(|s| s[4] != 2);
    if !found.iter().map(|s| s[4]).eq([1, 3, 4, 5, 6, 7]) {
        return Err("does not hold exactly one field".into());
    }
    Ok(found.try_into().expect("six sections"))
}

/// Decodes `message` in its own unit, row-major from 90° N, 180° W. Missing cells are NaN.
pub fn decode(message: &[u8], field: &Field, run: Timestamp, step: i64) -> Result<Vec<f32>, ConnectorError> {
    read(message, field, run, step).map_err(|e| ConnectorError::schema(format!("{} at {}: {e}", field.parameter, field.level)))
}

fn read(message: &[u8], field: &Field, run: Timestamp, step: i64) -> Result<Vec<f32>, String> {
    let [s1, s3, s4, s5, s6, s7] = sections(message)?;

    let t = [uint(s1, 13, 2)?, uint(s1, 15, 1)?, uint(s1, 16, 1)?, uint(s1, 17, 1)?, uint(s1, 18, 1)?, uint(s1, 19, 1)?];
    if Utc.with_ymd_and_hms(t[0] as i32, t[1], t[2], t[3], t[4], t[5]).single() != Some(run) {
        return Err(format!("belongs to the model run of {t:?}"));
    }

    if uint(s4, 8, 2)? != 0 {
        return Err("is not an instantaneous field".into());
    }
    let code = (u32::from(message[6]), uint(s4, 10, 1)?, uint(s4, 11, 1)?);
    let surface = (uint(s4, 23, 1)?, uint(s4, 25, 4)?);
    // The ground and mean sea level have no height; the message leaves it zero or "missing".
    let surface_matches = surface.0 == field.surface.0 && field.surface.1.is_none_or(|m| m == surface.1 && s4[23] == 0);
    if code != field.code || !surface_matches {
        return Err(format!("message holds parameter {code:?} at surface {surface:?}"));
    }
    // Code table 4.4: 1 is hours.
    let (unit, time) = (uint(s4, 18, 1)?, int(s4, 19, 4)?);
    if unit != 1 || i64::from(time) != step {
        return Err(format!("expected hour {step}, found {time} (unit {unit})"));
    }

    let points = COLUMNS * HEIGHT;
    let layout = (
        uint(s3, 13, 2)?,
        uint(s3, 31, 4)? as usize,
        uint(s3, 35, 4)? as usize,
        int(s3, 47, 4)?,
        uint(s3, 51, 4)?,
        int(s3, 56, 4)?,
        uint(s3, 72, 1)?,
    );
    if layout != (0, COLUMNS, HEIGHT, 90_000_000, 0, -90_000_000, 0) || uint(s3, 7, 4)? as usize != points {
        return Err(format!("unexpected grid {layout:?}"));
    }

    let values = unpack(s5, s6, s7, points)?;
    if let Some(v) = values.iter().find(|v| !v.is_nan() && !field.plausible.contains(v)) {
        return Err(format!("implausible value {v}"));
    }
    Ok(from_west(&values))
}

/// Rows run from 0° eastwards in GFS; the platform starts at 180° W.
fn from_west(values: &[f32]) -> Vec<f32> {
    values.chunks_exact(COLUMNS).flat_map(|row| (0..WIDTH).map(|c| row[(c + COLUMNS / 2) % COLUMNS])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &[u8] = include_bytes!("../tests/fixtures/gfs-2026122200-f009-t2m.grib2");

    /// `(longitude, latitude, kelvin)` as printed by ecCodes for the same file.
    const EXPECTED: [(i32, i32, f32); 10] = [
        (-180, 90, 251.1104),
        (0, -90, 256.7104),
        (180, 0, 301.6104),
        (-180, 0, 301.6104),
        (0, 0, 300.5104),
        (8, 50, 277.5104),
        (-114, 36, 275.8104),
        (151, -34, 296.9104),
        (-1, 51, 277.7104),
        (100, 60, 231.6104),
    ];

    fn run() -> Timestamp {
        Utc.with_ymd_and_hms(2026, 12, 22, 0, 0, 0).unwrap()
    }

    fn at(v: &[f32], lon: i32, lat: i32) -> f32 {
        v[(90 - lat) as usize * WIDTH + (lon + 180) as usize]
    }

    #[test]
    fn rows_are_turned_to_start_in_the_west_and_closed_at_180_degrees() {
        let source: Vec<f32> = (0..COLUMNS * HEIGHT).map(|i| (i % COLUMNS) as f32).collect();
        let v = from_west(&source);
        assert_eq!(v.len(), WIDTH * HEIGHT);
        assert_eq!((at(&v, -180, 90), at(&v, 180, 90), at(&v, 0, 0), at(&v, -1, -90)), (180.0, 180.0, 0.0, 359.0));
    }

    #[test]
    fn a_real_message_matches_eccodes() {
        let v = decode(REAL, &TEMPERATURE, run(), 9).unwrap();
        for (lon, lat, expected) in EXPECTED {
            assert!((at(&v, lon, lat) - expected).abs() < 0.001, "{lon},{lat}: {} instead of {expected}", at(&v, lon, lat));
        }
    }

    #[test]
    fn a_message_for_another_field_time_or_run_is_refused() {
        assert!(decode(REAL, &WIND_U, run(), 9).unwrap_err().to_string().contains("message holds parameter (0, 0, 0)"));
        assert!(decode(REAL, &TEMPERATURE, run(), 12).unwrap_err().to_string().contains("expected hour 12"));
        assert!(
            decode(REAL, &TEMPERATURE, run() + chrono::Duration::hours(6), 9).unwrap_err().to_string().contains("belongs to the model run")
        );
    }

    #[test]
    fn truncated_and_damaged_messages_are_errors_never_panics() {
        for cut in [0, 3, 15, 16, 100, 1000, REAL.len() - 1] {
            assert!(decode(&REAL[..cut], &TEMPERATURE, run(), 9).is_err(), "{cut}");
            // The same cut with a consistent total length gets past the first check.
            if cut >= 16 {
                let mut m = REAL[..cut].to_vec();
                m[8..16].copy_from_slice(&(cut as u64).to_be_bytes());
                assert!(decode(&m, &TEMPERATURE, run(), 9).is_err(), "{cut}");
            }
        }
        // Every header byte, and a sample of the packed data, set to extreme values.
        for i in (16..200).chain((200..REAL.len()).step_by(997)) {
            for value in [0x00, 0x7f, 0xff] {
                let mut m = REAL.to_vec();
                m[i] = value;
                let _ = decode(&m, &TEMPERATURE, run(), 9);
            }
        }
    }
}
