use crate::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum Scope {
    #[serde(rename = "data:read")]
    DataRead,
    #[serde(rename = "boards:read")]
    BoardsRead,
    #[serde(rename = "boards:write")]
    BoardsWrite,
    #[serde(rename = "missions:read")]
    MissionsRead,
    #[serde(rename = "missions:write")]
    MissionsWrite,
    #[serde(rename = "tools:call")]
    ToolsCall,
    #[serde(rename = "ai:use")]
    AiUse,
    #[serde(rename = "export")]
    Export,
    #[serde(rename = "admin")]
    Admin,
}

/// An Atlas API key without its secret. It is unrelated to any provider's credential.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ApiKey {
    pub id: String,
    pub name: String,
    /// The first characters, so a key can be recognised in a list.
    pub prefix: String,
    pub scopes: Vec<Scope>,
    /// Sources this key may read. An empty list means none.
    pub source_ids: Vec<String>,
    pub requests_per_minute: u32,
    pub created_at: Timestamp,
    pub expires_at: Option<Timestamp>,
    pub revoked_at: Option<Timestamp>,
    pub last_used_at: Option<Timestamp>,
    /// The key this one replaced.
    pub rotated_from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ApiAccess {
    pub at: Timestamp,
    pub key_id: String,
    pub method: String,
    pub path: String,
    pub status: u16,
    pub request_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// May look at everything the installation shows.
    Viewer,
    /// May also research: boards, missions, tools, models.
    Analyst,
    /// May also change sources, keys, integrations and users.
    Admin,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct User {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationState {
    /// Saved, never fetched automatically.
    Draft,
    Active,
    Disabled,
    /// The manifest changed after approval; an administrator must review it.
    NeedsReview,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Integration {
    pub id: String,
    pub manifest: Value,
    pub state: IntegrationState,
    /// Digest of the manifest an administrator approved.
    pub approved_hash: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
