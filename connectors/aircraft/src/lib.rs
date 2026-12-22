//! Aircraft in the air, as they report themselves by radio.
//!
//! The map shows what flies, not who. Neither the registration nor the radio address of an aircraft
//! leaves this crate in readable form, military aircraft and those whose owners asked not to be
//! shown are left out, and only flights of airlines carry their flight number. Nothing is stored,
//! so nobody's way can be followed afterwards.

mod nearby;
mod world;

pub use nearby::{ID as NEARBY_ID, NearbyAircraft};
pub use world::{ID as WORLD_ID, WorldAircraft};

use atlas_connector::domain::*;
use serde_json::{Map, Value};

pub(crate) const FEET: f64 = 0.3048;
/// A position older than this says little about where a fast aircraft is.
pub(crate) const MAX_AGE_SECS: i64 = 60;

/// One report, whatever service passed it on.
pub(crate) struct Report {
    pub key: String,
    pub lon: f64,
    pub lat: f64,
    pub seen_at: Timestamp,
    pub flight: Option<String>,
    pub aircraft_type: Option<String>,
    pub heading: Option<f64>,
    pub altitude_m: Option<f64>,
    pub speed_kmh: Option<f64>,
    pub climb_m_s: Option<f64>,
}

impl Report {
    pub fn into_moving(self) -> Option<Moving> {
        if !(-90.0..=90.0).contains(&self.lat) || !(-180.0..=180.0).contains(&self.lon) {
            return None;
        }
        let mut a = Map::new();
        let mut put = |k: &str, v: Option<Value>| v.map(|v| a.insert(k.into(), v));
        let whole = |v: f64| Value::from(v.round() as i64);
        put("speed_kmh", self.speed_kmh.filter(|v| (0.0..4000.0).contains(v)).map(whole));
        put("aircraft_type", self.aircraft_type.map(Value::from));
        put(
            "vertical",
            self.climb_m_s.map(|v| {
                if v > 1.5 {
                    "climbing"
                } else if v < -1.5 {
                    "descending"
                } else {
                    "level"
                }
                .into()
            }),
        );
        Some(Moving {
            key: self.key,
            // Three decimals are about 100 m: enough for a map, and no more exact than needed.
            lon: thousandth(self.lon),
            lat: thousandth(self.lat),
            seen_at: self.seen_at,
            title: self.flight,
            heading: self.heading.filter(|h| (0.0..=360.0).contains(h)).map(f64::round),
            value: self.altitude_m.filter(|v| (-500.0..30_000.0).contains(v)).map(|v| (v / 10.0).round() * 10.0),
            unit: Some("m".into()),
            attributes: a,
        })
    }
}

fn thousandth(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Types that airlines fly. A flight number is shown for these only: companies that fly private
/// customers use numbers of the same form, but smaller aircraft.
const AIRLINERS: &[&str] = &[
    "A19N", "A20N", "A21N", "A306", "A30B", "A310", "A318", "A319", "A320", "A321", "A332", "A333", "A337", "A338", "A339", "A342", "A343",
    "A345", "A346", "A359", "A35K", "A388", "A3ST", "AT43", "AT45", "AT46", "AT72", "AT75", "AT76", "B37M", "B38M", "B39M", "B3XM", "B462",
    "B463", "B712", "B722", "B732", "B733", "B734", "B735", "B736", "B737", "B738", "B739", "B741", "B742", "B743", "B744", "B748", "B752",
    "B753", "B762", "B763", "B764", "B772", "B773", "B778", "B779", "B77L", "B77W", "B788", "B789", "B78X", "BCS1", "BCS3", "C919", "CRJ1",
    "CRJ2", "CRJ7", "CRJ9", "CRJX", "DC10", "DH8A", "DH8B", "DH8C", "DH8D", "E135", "E145", "E170", "E190", "E195", "E290", "E295", "E75L",
    "E75S", "F100", "F70", "MD11", "MD82", "MD83", "MD88", "MD90", "RJ1H", "RJ85", "SB20", "SF34", "SU95",
];

pub(crate) fn is_airliner(designator: &str) -> bool {
    AIRLINERS.binary_search(&designator).is_ok()
}

/// `DLH4AB`: three letters of the airline and a number, never a registration.
pub(crate) fn flight_number(callsign: &str) -> Option<String> {
    let c = callsign.trim();
    let (airline, rest) = c.split_at_checked(3)?;
    let ok = airline.bytes().all(|b| b.is_ascii_uppercase())
        && (1..=5).contains(&rest.len())
        && rest.starts_with(|c: char| c.is_ascii_digit())
        && rest.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_uppercase());
    ok.then(|| c.to_owned())
}

pub(crate) fn layer(id: &str, title: &str, zoom: ZoomRule) -> LayerSpec {
    // Low aircraft are warm, high ones cool, as on most maps of this kind.
    let colours = [(-1000.0, "#e9b872"), (3000.0, "#e6d37a"), (6000.0, "#b9d7a0"), (9000.0, "#9ecfe0")];
    LayerSpec {
        id: id.into(),
        title: title.into(),
        kind: kinds::AIRCRAFT.into(),
        group: "Transportation".into(),
        style: LayerStyle {
            color: "#9ecfe0".into(),
            shape: "plane".into(),
            radius_by_value: vec![],
            color_by_value: colours.map(|(v, c)| (v, c.to_owned())).into(),
        },
        visible_by_default: true,
        window_hours: None,
        zoom,
    }
}

/// For everybody to look at, and for nothing else: no exports, no models, no public website.
pub(crate) fn only_to_look_at() -> DataPolicy {
    DataPolicy {
        retention_days: Some(1),
        redistribute: false,
        ai_local: false,
        ai_external: false,
        export: false,
        public_web: false,
        ..DataPolicy::open(None)
    }
}

pub(crate) const LIMITS: [&str; 3] = [
    "Aircraft without a transmitter and regions without receivers are missing, above all over oceans.",
    "Military aircraft and those whose owners asked for it are left out as far as the service marks them.",
    "Nothing is stored: there is no history, no search and no way to follow a single aircraft.",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_types_can_be_searched() {
        assert!(AIRLINERS.is_sorted());
        assert!(is_airliner("A320") && is_airliner("B77W") && is_airliner("AT76"));
        for private in ["GLEX", "C172", "E55P", "CL35", "B407", "C208", ""] {
            assert!(!is_airliner(private), "{private}");
        }
    }

    #[test]
    fn only_numbers_of_flights_are_recognised() {
        for (callsign, expected) in [
            ("DLH4AB  ", Some("DLH4AB")),
            ("FFT2742", Some("FFT2742")),
            ("N769FG", None),
            ("DEABC", None),
            ("GLEXY", None),
            ("00000000", None),
            ("", None),
            ("ÄÖÜ1", None),
        ] {
            assert_eq!(flight_number(callsign).as_deref(), expected, "{callsign}");
        }
    }
}
