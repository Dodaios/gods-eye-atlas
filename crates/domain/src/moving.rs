use crate::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Something that moves, as reported at one moment. It is never stored, and nothing in it may tell
/// who owns, steers or uses it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Moving {
    /// Tells two reports about the same thing from each other while the program runs. The core
    /// replaces it with a random number before anybody sees it.
    pub key: String,
    pub lon: f64,
    pub lat: f64,
    pub seen_at: Timestamp,
    /// What the public knows it by, such as the flight number of an airline. Nothing for anything
    /// that could belong to a person.
    pub title: Option<String>,
    /// Degrees clockwise from north.
    pub heading: Option<f64>,
    pub value: Option<f64>,
    pub unit: Option<String>,
    pub attributes: Map<String, Value>,
}
