use crate::ToolSpec;
use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Why a model could not be used. Messages never contain an API key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "code", content = "detail", rename_all = "snake_case")]
pub enum AiError {
    #[error("network use is switched off and this endpoint is not on this machine")]
    Offline,
    #[error("{0} would send data to a third party, which has not been allowed")]
    ExternalNotAllowed(String),
    #[error("{0} may charge for use, which has not been allowed")]
    BillableNotAllowed(String),
    /// A local daemon can forward some models to its vendor's servers.
    #[error("the model {0} does not run on this machine")]
    RemoteModel(String),
    #[error("cancelled")]
    Cancelled,
    #[error("the endpoint did not answer in time")]
    Timeout,
    #[error("connection failed: {0}")]
    Network(String),
    #[error("the endpoint asked us to slow down")]
    RateLimited { retry_after_seconds: Option<u64> },
    #[error("the endpoint answered HTTP {status}: {message}")]
    Http { status: u16, message: String },
    #[error("the model reported a problem: {0}")]
    Model(String),
    #[error("unexpected response format: {0}")]
    Protocol(String),
    #[error("configuration problem: {0}")]
    Config(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Processing {
    /// On this machine, or on a host the operator declared to be under their control.
    Local,
    /// At a third party.
    External,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub processing: Processing,
    pub billable: bool,
    /// The address without credentials.
    pub endpoint: String,
}

/// What an endpoint says about a model. `None` means it does not say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelInfo {
    pub name: String,
    pub size_bytes: Option<u64>,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
    pub context_window: Option<u32>,
    pub supports_tools: Option<bool>,
    pub supports_vision: Option<bool>,
    pub loaded: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// An object if the model produced valid JSON, otherwise a string with what it wrote.
    pub arguments: Value,
}

/// A provider's own form of an assistant turn. Some providers sign their turns and refuse a
/// conversation in which one was altered. It may hold the model's reasoning, so it is never shown.
#[derive(Clone)]
pub struct Replay(pub(crate) Value);

impl std::fmt::Debug for Replay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Replay(..)")
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    System(String),
    User(String),
    Assistant { content: String, tool_calls: Vec<ToolCall>, replay: Option<Replay> },
    Tool { call_id: String, name: String, content: String, is_error: bool },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToolChoice {
    #[default]
    Auto,
    /// The tools stay visible to the model but may not be called.
    None,
}

#[derive(Debug, Clone, Default)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub tool_choice: ToolChoice,
    /// Not sent to providers that no longer accept it.
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    /// Context to allocate, for servers that load models on demand.
    pub context_window: Option<u32>,
    /// JSON schema the answer has to follow.
    pub response_schema: Option<Value>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, other: Usage) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    Stop,
    /// The only case in which the tool calls are complete and may be executed.
    ToolCalls,
    /// The output or context limit was reached; the content is cut off.
    Length,
    /// The provider's safety system declined.
    Refusal,
}

#[derive(Debug, Clone)]
pub struct ChatResponse {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub finish: Finish,
    pub usage: Usage,
    pub duration: Duration,
    pub replay: Option<Replay>,
}

/// Receives visible text as it is generated.
pub type OnDelta<'a> = dyn FnMut(&str) + Send + 'a;

/// One model endpoint. There is no fallback from one provider to another: the operator chose where
/// the data goes.
#[async_trait]
pub trait Provider: Send + Sync {
    fn info(&self) -> ProviderInfo;

    async fn models(&self) -> Result<Vec<ModelInfo>, AiError>;

    /// Streams visible text to `on_delta`. There is no built-in time limit, because a small machine
    /// may need minutes before the first token; cancel, or drop the future, to stop the model.
    async fn chat(&self, request: &ChatRequest, cancel: &CancellationToken, on_delta: &mut OnDelta<'_>) -> Result<ChatResponse, AiError>;
}
