use crate::{BBox, Timestamp};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MissionState {
    Queued,
    Running,
    /// Between two cycles.
    Waiting,
    Paused,
    /// Something outside the mission prevents progress; `state_reason` says what.
    Blocked,
    Cancelled,
    Completed,
    Failed,
}

impl MissionState {
    pub fn is_final(self) -> bool {
        matches!(self, MissionState::Cancelled | MissionState::Completed | MissionState::Failed)
    }
}

/// Upper limits set by the operator. Agents can spend a budget but have no way to raise it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct MissionBudget {
    pub searches: u32,
    pub documents: u32,
    pub image_previews: u32,
    pub download_bytes: u64,
    pub model_calls: u32,
    /// External billable spending in euro cents. Nothing in the application can spend money, so
    /// any value above zero is refused.
    pub external_cost_cents: u32,
}

impl Default for MissionBudget {
    fn default() -> Self {
        MissionBudget {
            searches: 24,
            documents: 48,
            image_previews: 6,
            download_bytes: 50 * 1024 * 1024,
            model_calls: 60,
            external_cost_cents: 0,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct BudgetUsed {
    pub searches: u32,
    pub documents: u32,
    pub image_previews: u32,
    pub download_bytes: u64,
    pub model_calls: u32,
}

/// The person or key behind something that goes on by itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", content = "id", rename_all = "snake_case")]
pub enum Owner {
    #[default]
    Operator,
    User(String),
    Key(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Mission {
    pub id: String,
    /// Whose rights the mission has. They are looked up again in every cycle.
    #[serde(default)]
    pub owner: Owner,
    /// Every source it may have read so far. Only who may see all of them may see the mission.
    #[serde(default)]
    pub read_from: Vec<String>,
    pub title: String,
    pub objective: String,
    /// The monitored series, if the mission follows a measurement.
    #[serde(default)]
    pub series_id: Option<String>,
    #[serde(default)]
    pub area: Option<BBox>,
    pub starts_at: Timestamp,
    pub ends_at: Timestamp,
    pub interval_secs: u64,
    pub source_ids: Vec<String>,
    /// May the mission use external research services when the network is on?
    pub allow_research: bool,
    /// `<provider>/<model>`; without one the mission works with its deterministic agents only.
    #[serde(default)]
    pub model: Option<String>,
    pub budget: MissionBudget,
    #[serde(default)]
    pub used: BudgetUsed,
    pub state: MissionState,
    #[serde(default)]
    pub state_reason: Option<String>,
    pub board_id: String,
    pub cycle: u32,
    #[serde(default)]
    pub next_run_at: Option<Timestamp>,
    /// What the previous cycle saw; unchanged inputs skip the analysis.
    #[serde(default)]
    pub checkpoint: Value,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Running,
    Done,
    Skipped,
    Failed,
    /// The process stopped while the step was running; it is repeated under the same key.
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MissionStep {
    pub mission_id: String,
    pub cycle: u32,
    /// Unique within a cycle; a finished step is never executed twice.
    pub key: String,
    pub role: String,
    pub title: String,
    pub status: StepStatus,
    #[serde(default)]
    pub output: Value,
    #[serde(default)]
    pub error: Option<String>,
    pub started_at: Timestamp,
    #[serde(default)]
    pub finished_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Finding {
    pub id: String,
    pub mission_id: String,
    pub cycle: u32,
    pub at: Timestamp,
    pub title: String,
    pub text: String,
    /// `observation`, `calculation`, `hypothesis`, `contradiction` or `open_question`.
    pub class: String,
    /// Worth a notification.
    pub notable: bool,
    /// True when at least one number was recomputed from stored evidence and none differed.
    pub verified: bool,
    /// For the words of a model: every number in them occurs in what its tools returned. That says
    /// nothing about whether the words are true.
    #[serde(default)]
    pub traced: bool,
    /// Record, series and document references.
    pub evidence: Vec<String>,
}
