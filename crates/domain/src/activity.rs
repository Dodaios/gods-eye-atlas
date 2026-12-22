use crate::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    /// New, revised, withdrawn or expired public information.
    Event,
    Research,
    Agent,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Started,
    Ok,
    Skipped,
    Failed,
}

/// One operation the application really performed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Activity {
    pub id: i64,
    pub at: Timestamp,
    pub stream: Stream,
    /// The responsible module or agent.
    pub actor: String,
    pub operation: String,
    pub message: String,
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    /// Sources whose contents the message repeats. Only who may see all of them may read it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_from: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_id: Option<String>,
    /// Kind of the affected record, for filtering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Longitude and latitude of the affected record, for region filters and "show on map".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    /// Mission or board this belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Activity {
    pub fn new(stream: Stream, actor: &str, operation: &str, message: impl Into<String>, at: Timestamp) -> Self {
        Activity {
            id: 0,
            at,
            stream,
            actor: actor.into(),
            operation: operation.into(),
            message: message.into(),
            outcome: Outcome::Ok,
            source_id: None,
            derived_from: vec![],
            record_id: None,
            kind: None,
            position: None,
            project_id: None,
            duration_ms: None,
            count: None,
            error: None,
        }
    }
}
