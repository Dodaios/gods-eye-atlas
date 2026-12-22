use crate::{Geometry, Timestamp};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// Well-known record kinds. A kind is an open string: new connectors may introduce their own
/// without changing this crate, the map, or the API.
pub mod kinds {
    pub const EARTHQUAKE: &str = "earthquake";
    pub const WATER_LEVEL: &str = "water_level";
    pub const WATER_FORECAST: &str = "water_forecast";
    pub const FLIGHT: &str = "flight";
    pub const UV_INDEX: &str = "uv_index";
    pub const NATURAL_EVENT: &str = "natural_event";
    pub const WEATHER: &str = "weather";
    pub const SATELLITE_SCENE: &str = "satellite_scene";
    pub const ROAD_CLOSURE: &str = "road_closure";
    pub const CUSTOM: &str = "custom";
    pub const STATION_WEATHER: &str = "station_weather";
    pub const SEA_STATE: &str = "sea_state";
    pub const FIRE: &str = "fire";
    pub const AIR_QUALITY: &str = "air_quality";
    pub const WARNING: &str = "warning";
    pub const DISASTER: &str = "disaster";
    /// A camera that an authority publishes itself. Its picture is only fetched to be looked at.
    pub const CAMERA: &str = "camera";
    pub const AIRCRAFT: &str = "aircraft";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum RecordStatus {
    #[default]
    Active,
    /// The provider withdrew the record (for example a false earthquake detection).
    Withdrawn,
}

/// One publicly reported fact with its place, time, value, unit and origin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Record {
    /// `<source id>:<source key>`; stable across revisions.
    pub id: String,
    pub source_id: String,
    /// The identifier the provider uses.
    pub source_key: String,
    pub kind: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<Geometry>,
    /// When the described event or measurement happened (or is scheduled to happen).
    pub event_time: Timestamp,
    /// When the provider published or last changed it, if the provider says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<Timestamp>,
    /// When this installation retrieved this revision.
    pub retrieved_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_to: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// The provider's own quality statement, such as `reviewed` or `automatic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Uncertainty of `value` in the same unit, if the provider states one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncertainty: Option<f64>,
    #[serde(default)]
    pub status: RecordStatus,
    /// The provider's page for this record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Source-specific fields, named as documented by the connector.
    #[serde(default)]
    pub attributes: Map<String, Value>,
}

impl Record {
    pub fn new(
        source_id: &str,
        source_key: impl Into<String>,
        kind: &str,
        title: impl Into<String>,
        event_time: Timestamp,
        retrieved_at: Timestamp,
    ) -> Self {
        let source_key = source_key.into();
        Record {
            id: format!("{source_id}:{source_key}"),
            source_id: source_id.to_owned(),
            source_key,
            kind: kind.to_owned(),
            title: title.into(),
            summary: None,
            geometry: None,
            event_time,
            published_at: None,
            retrieved_at,
            valid_from: None,
            valid_to: None,
            value: None,
            unit: None,
            quality: None,
            uncertainty: None,
            status: RecordStatus::Active,
            url: None,
            attributes: Map::new(),
        }
    }

    pub fn with_attr(mut self, key: &str, value: impl Into<Value>) -> Self {
        let value = value.into();
        if !value.is_null() {
            self.attributes.insert(key.to_owned(), value);
        }
        self
    }

    /// Digest of everything the provider said. Retrieval bookkeeping is excluded, so fetching the
    /// same statement twice is not a revision.
    pub fn content_hash(&self) -> String {
        let mut v = serde_json::to_value(self).expect("records serialise");
        if let Some(o) = v.as_object_mut() {
            o.remove("retrieved_at");
        }
        let digest = Sha256::digest(v.to_string().as_bytes());
        digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
    }

    /// Names of the fields that differ between two revisions.
    pub fn changed_fields(&self, other: &Record) -> Vec<String> {
        let (a, b) = (serde_json::to_value(self).unwrap_or_default(), serde_json::to_value(other).unwrap_or_default());
        let mut out = Vec::new();
        let empty = Map::new();
        let (a, b) = (a.as_object().unwrap_or(&empty), b.as_object().unwrap_or(&empty));
        for key in a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))) {
            if key == "retrieved_at" || a.get(key) == b.get(key) {
                continue;
            }
            if key == "attributes" {
                let (x, y) = (&self.attributes, &other.attributes);
                for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                    if x.get(k) != y.get(k) {
                        out.push(k.clone());
                    }
                }
            } else {
                out.push(key.clone());
            }
        }
        out
    }
}

/// A record as it was known during `known_from..known_to`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Revision {
    pub revision: u32,
    /// When this installation first learned of this revision.
    pub known_from: Timestamp,
    /// When a newer revision replaced it; `null` for the current one.
    pub known_to: Option<Timestamp>,
    pub record: Record,
    /// Fields that changed against the previous revision.
    #[serde(default)]
    pub changed: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};

    #[test]
    fn retrieving_the_same_statement_twice_is_not_a_revision() {
        let now = Utc::now();
        let a = Record::new("s", "1", kinds::EARTHQUAKE, "M 5", now, now);
        let b = Record { retrieved_at: now + Duration::minutes(5), ..a.clone() };
        assert_eq!(a.content_hash(), b.content_hash());
        let c = Record { value: Some(5.1), ..b.clone() }.with_attr("depth_km", 10.0);
        assert_ne!(a.content_hash(), c.content_hash());
        assert_eq!(a.changed_fields(&c), vec!["depth_km", "value"]);
    }

    #[test]
    fn a_zero_value_is_kept_and_distinct_from_a_missing_one() {
        let now = Utc::now();
        let zero = Record { value: Some(0.0), ..Record::new("s", "1", kinds::UV_INDEX, "UV", now, now) };
        let json = serde_json::to_value(&zero).unwrap();
        assert_eq!(json["value"], 0.0);
        let missing = Record { value: None, ..zero.clone() };
        assert!(serde_json::to_value(&missing).unwrap().get("value").is_none());
        assert_ne!(zero.content_hash(), missing.content_hash());
    }
}
