//! Model-independent AI harness: providers, tool calling, budgets and evidence checks.
//!
//! A [`Provider`] talks to one model endpoint and says where the processing happens. [`run`] lets
//! a model answer a question with the tools of a [`ToolHost`], under a [`Budget`], and checks the
//! answer against what the tools returned. The model proposes; the host decides what it may see,
//! and nothing the model writes is ever treated as data.

mod chat;
mod harness;
mod providers;
mod tools;
mod transport;
mod verify;

pub use chat::{
    AiError, ChatRequest, ChatResponse, Finish, Message, ModelInfo, OnDelta, Processing, Provider, ProviderInfo, Replay, ToolCall,
    ToolChoice, Usage,
};
pub use harness::{Budget, Event, RunReport, Step, StepKind, StopReason, Task, run};
pub use providers::{AnthropicProvider, OllamaProvider, OpenAiCompatible};
pub use tools::{Evidence, SourceRef, ToolError, ToolHost, ToolOutput, ToolSpec};
pub use transport::{ExternalConsent, ProviderConfig, SecretString};
pub use verify::{Verdict, Verification, verify_answer};

pub use async_trait::async_trait;
pub use tokio_util::sync::CancellationToken;
