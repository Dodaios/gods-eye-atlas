use crate::{Record, Timestamp};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeType {
    Location,
    PublicEvent,
    Measurement,
    DataSource,
    Document,
    Announcement,
    WeatherEvent,
    SatelliteImage,
    EnvironmentalImage,
    TransportationEvent,
    Forecast,
    Calculation,
    Question,
    Hypothesis,
    Counterevidence,
    Finding,
    OpenQuestion,
    Note,
    Group,
}

/// How a card came to be known. The distinction is shown on every card and never inferred from
/// its position or its links.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceClass {
    OriginalEvidence,
    Observation,
    Calculation,
    ModelExplanation,
    HumanHypothesis,
    VerifiedConclusion,
    Annotation,
}

/// There is deliberately no "causes": the board records evidence, and correlation is never
/// presented as causation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    OriginatesFrom,
    RefersTo,
    ObservedIn,
    CalculatedFrom,
    Supports,
    Contradicts,
    Updates,
    Replaces,
    TemporallyRelated,
    GeographicallyRelated,
    AlternativeExplanation,
    Unresolved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStatus {
    Verified,
    Computed,
    Unconfirmed,
    Contradictory,
    Outdated,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Board {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoardNode {
    pub id: String,
    pub board_id: String,
    pub node_type: NodeType,
    pub class: EvidenceClass,
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Position on the board. It has no geographic meaning; coordinates live in `record`.
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// The enclosing group; groups may be nested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_id: Option<String>,
    /// The revision that was pinned. A newer one marks the card as outdated instead of changing it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_revision: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<Record>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    /// Sources whose contents this card repeats in its own words or numbers, given by the
    /// application. Only who may see all of them may see the card.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_from: Vec<String>,
    /// Inputs and result of a calculation, or other structured content.
    #[serde(default)]
    pub data: Value,
    /// `operator`, `tool:<name>` or `agent:<role>`.
    pub created_by: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoardEdge {
    pub id: String,
    pub board_id: String,
    pub from: String,
    pub to: String,
    pub relation: Relation,
    pub status: EvidenceStatus,
    /// Why this relationship is claimed, in words.
    pub justification: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_revision: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncertainty: Option<String>,
    pub created_by: String,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoardContent {
    pub board: Board,
    pub nodes: Vec<BoardNode>,
    pub edges: Vec<BoardEdge>,
}
