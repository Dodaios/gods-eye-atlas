use super::{VisibleText, cut_short, parse_arguments, sse_data};
use crate::transport::{Transport, error_text};
use crate::{
    AiError, ChatRequest, ChatResponse, ExternalConsent, Finish, Message, ModelInfo, OnDelta, Provider, ProviderConfig, ProviderInfo,
    Replay, ToolCall, ToolChoice, Usage,
};
use async_trait::async_trait;
use atlas_connector::NetworkPolicy;
use serde_json::{Value, json};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

const API_VERSION: &str = "2026-10-21";
/// The API requires a limit, and reasoning counts towards it.
const DEFAULT_MAX_TOKENS: u32 = 16_000;

/// Anthropic's Messages API. The base URL has no version path: `https://api.anthropic.com`.
pub struct AnthropicProvider(Transport);

impl AnthropicProvider {
    pub fn new(config: ProviderConfig, network: NetworkPolicy, consent: ExternalConsent) -> Result<Self, AiError> {
        let transport = Transport::new(config, network, consent, ("x-api-key", ""))?;
        Ok(AnthropicProvider(transport.with_header("anthropic-version", API_VERSION)))
    }

    async fn stream(&self, request: &ChatRequest, on_delta: &mut OnDelta<'_>) -> Result<ChatResponse, AiError> {
        let started = Instant::now();
        let mut text = VisibleText::default();
        let mut blocks: Vec<Value> = Vec::new();
        let mut arguments = String::new();
        let mut usage = Usage::default();
        let mut reason = None;
        let mut complete = false;
        self.0
            .stream_lines("v1/messages", &wire_request(request), |line| {
                let Some(event) = sse_data(line) else { return Ok(()) };
                let mut event = event?;
                match event["type"].as_str().unwrap_or_default() {
                    "error" => {
                        let message = error_text(&event).unwrap_or_default();
                        return Err(AiError::Model(self.0.printable(&message)));
                    }
                    "message_start" => read_usage(&event["message"]["usage"], &mut usage),
                    "content_block_start" if event["content_block"].is_object() => {
                        text.push(event["content_block"]["text"].as_str().unwrap_or_default(), on_delta);
                        blocks.push(event["content_block"].take());
                    }
                    "content_block_delta" => {
                        let block = blocks.last_mut().ok_or_else(|| AiError::Protocol("a delta without a block".into()))?;
                        let delta = &event["delta"];
                        for field in ["text", "thinking", "signature"] {
                            if let Some(more) = delta[field].as_str() {
                                block[field] = json!(format!("{}{more}", block[field].as_str().unwrap_or_default()));
                            }
                        }
                        text.push(delta["text"].as_str().unwrap_or_default(), on_delta);
                        arguments.push_str(delta["partial_json"].as_str().unwrap_or_default());
                    }
                    "content_block_stop" => {
                        if let Some(block) = blocks.last_mut().filter(|b| b["type"] == "tool_use") {
                            block["input"] = parse_arguments(&std::mem::take(&mut arguments));
                        }
                    }
                    "message_delta" => {
                        read_usage(&event["usage"], &mut usage);
                        reason = event["delta"]["stop_reason"].as_str().map(str::to_owned);
                    }
                    "message_stop" => complete = true,
                    _ => {}
                }
                Ok(())
            })
            .await?;
        if !complete {
            return Err(cut_short());
        }
        let finish = match reason.as_deref() {
            Some("tool_use") => Finish::ToolCalls,
            Some("max_tokens" | "model_context_window_exceeded") => Finish::Length,
            Some("refusal") => Finish::Refusal,
            Some("schema_enforcement_failed") => return Err(AiError::Model("the answer did not match the required schema".into())),
            _ => Finish::Stop,
        };
        let mut tool_calls = Vec::new();
        for block in blocks.iter_mut().filter(|b| b["type"] == "tool_use") {
            tool_calls.push(ToolCall {
                id: block["id"].as_str().unwrap_or_default().to_owned(),
                name: block["name"].as_str().unwrap_or_default().to_owned(),
                arguments: block["input"].clone(),
            });
            if !block["input"].is_object() {
                // The API accepts only objects when the turn is sent back.
                block["input"] = json!({ "INVALID_JSON": block["input"] });
            }
        }
        Ok(ChatResponse {
            content: text.finish(on_delta),
            tool_calls,
            finish,
            usage,
            duration: started.elapsed(),
            replay: Some(Replay(Value::Array(blocks))),
        })
    }
}

fn read_usage(from: &Value, usage: &mut Usage) {
    let count = |name: &str| from[name].as_u64();
    if let Some(n) = count("input_tokens") {
        usage.input_tokens = n + count("cache_read_input_tokens").unwrap_or(0) + count("cache_creation_input_tokens").unwrap_or(0);
    }
    if let Some(n) = count("output_tokens") {
        usage.output_tokens = n;
    }
}

/// The temperature is left out because this API version rejects it for every model.
fn wire_request(request: &ChatRequest) -> Value {
    let mut system = Vec::new();
    let mut messages: Vec<Value> = Vec::new();
    // All results of one assistant turn belong into a single user message.
    let mut add = |role: &str, content: Vec<Value>| match messages.last_mut().filter(|m| m["role"] == role) {
        Some(last) => last["content"].as_array_mut().expect("content is an array").extend(content),
        None => messages.push(json!({ "role": role, "content": content })),
    };
    for message in &request.messages {
        match message {
            Message::System(text) => system.push(text.as_str()),
            Message::User(text) => add("user", vec![json!({ "type": "text", "text": text })]),
            Message::Assistant { replay: Some(Replay(Value::Array(blocks))), .. } => add("assistant", blocks.clone()),
            Message::Assistant { content, tool_calls, .. } => {
                let text = (!content.is_empty()).then(|| json!({ "type": "text", "text": content }));
                let calls = tool_calls.iter().map(|c| json!({ "type": "tool_use", "id": c.id, "name": c.name, "input": c.arguments }));
                add("assistant", text.into_iter().chain(calls).collect());
            }
            Message::Tool { call_id, content, is_error, .. } => {
                add("user", vec![json!({ "type": "tool_result", "tool_use_id": call_id, "content": content, "is_error": is_error })]);
            }
        }
    }
    let mut body = json!({
        "model": request.model,
        "max_tokens": request.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS),
        "stream": true,
        "messages": messages,
    });
    if !system.is_empty() {
        body["system"] = json!(system.join("\n\n"));
    }
    if !request.tools.is_empty() {
        let tools = request.tools.iter().map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.input_schema }));
        body["tools"] = tools.collect();
        if request.tool_choice == ToolChoice::None {
            body["tool_choice"] = json!({ "type": "none" });
        }
    }
    if let Some(schema) = &request.response_schema {
        body["output_config"] = json!({ "format": { "type": "json_schema", "schema": schema } });
    }
    body
}

#[async_trait]
impl Provider for AnthropicProvider {
    fn info(&self) -> ProviderInfo {
        self.0.info().clone()
    }

    async fn models(&self) -> Result<Vec<ModelInfo>, AiError> {
        self.0
            .guard_brief(async {
                let list = self.0.get("v1/models?limit=1000").await?;
                let models = list["data"].as_array().ok_or_else(|| AiError::Protocol("no list of models".into()))?;
                Ok(models
                    .iter()
                    .filter_map(|m| {
                        Some(ModelInfo {
                            name: m["id"].as_str()?.to_owned(),
                            context_window: m["max_input_tokens"].as_u64().and_then(|n| n.try_into().ok()),
                            supports_tools: Some(true),
                            supports_vision: m["capabilities"]["image_input"]["supported"].as_bool(),
                            ..ModelInfo::default()
                        })
                    })
                    .collect())
            })
            .await
    }

    async fn chat(&self, request: &ChatRequest, cancel: &CancellationToken, on_delta: &mut OnDelta<'_>) -> Result<ChatResponse, AiError> {
        self.0.guard(cancel, self.stream(request, on_delta)).await
    }
}
