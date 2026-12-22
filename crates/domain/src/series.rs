use crate::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SeriesKind {
    /// Values that were measured.
    Observation,
    /// Values a provider predicted; every point carries the time the forecast was issued.
    OfficialForecast,
}

/// A named sequence of values for one place and one metric.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Series {
    /// `<source id>:<place>:<metric>`
    pub id: String,
    pub source_id: String,
    pub kind: SeriesKind,
    pub place: String,
    pub metric: String,
    /// Tells several series of the same kind at one place apart, such as two official forecasts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub unit: String,
    pub lon: Option<f64>,
    pub lat: Option<f64>,
    /// The record this series belongs to, if any.
    pub record_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Point {
    /// The time the value is for.
    pub at: Timestamp,
    /// For forecasts: when the forecast was initialised.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issued: Option<Timestamp>,
    pub value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p10: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p90: Option<f64>,
}

impl Point {
    pub fn observed(at: Timestamp, value: f64) -> Self {
        Point { at, issued: None, value, p10: None, p90: None }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SeriesBatch {
    pub series: Series,
    pub points: Vec<Point>,
}
