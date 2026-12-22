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

/// The chat completions format spoken by llama.cpp, vLLM, OpenAI, and Gemini's compatible endpoint.
pub struct OpenAiCompatible(Transport);

impl OpenAiCompatible {
    pub fn new(config: ProviderConfig, network: NetworkPolicy, consent: ExternalConsent) -> Result<Self, AiError> {
        Transport::new(config, network, consent, ("authorization", "Bearer ")).map(OpenAiCompatible)
    }

    async fn stream(&self, request: &ChatRequest, on_delta: &mut OnDelta<'_>) -> Result<ChatResponse, AiError> {
        let started = Instant::now();
        let mut body = json!({
            "model": request.model,
            "messages": request.messages.iter().map(wire_message).collect::<Vec<_>>(),
            "stream": true,
            "stream_options": { "include_usage": true },
        });
        if let Some(t) = request.temperature {
            body["temperature"] = json!(t);
        }
        if let Some(n) = request.max_tokens {
            // OpenAI's current models reject the older name, which is the one other servers know.
            let name = if self.0.host() == "api.openai.com" { "max_completion_tokens" } else { "max_tokens" };
            body[name] = json!(n);
        }
        if let Some(schema) = &request.response_schema {
            body["response_format"] = json!({ "type": "json_schema", "json_schema": { "name": "answer", "schema": schema } });
        }
        if !request.tools.is_empty() {
            let tools = request.tools.iter().map(|t| {
                json!({ "type": "function",
                    "function": { "name": t.name, "description": t.description, "parameters": t.input_schema } })
            });
            body["tools"] = tools.collect();
            if request.tool_choice == ToolChoice::None {
                body["tool_choice"] = json!("none");
            }
        }

        let mut text = VisibleText::default();
        let mut calls: Vec<Value> = Vec::new();
        let mut reason = None;
        let mut usage = Usage::default();
        self.0
            .stream_lines("chat/completions", &body, |line| {
                let Some(chunk) = sse_data(line) else { return Ok(()) };
                let chunk = chunk?;
                if let Some(message) = error_text(&chunk) {
                    return Err(AiError::Model(self.0.printable(&message)));
                }
                if let Some(n) = chunk["usage"]["prompt_tokens"].as_u64() {
                    usage = Usage { input_tokens: n, output_tokens: chunk["usage"]["completion_tokens"].as_u64().unwrap_or(0) };
                }
                let choice = &chunk["choices"][0];
                if let Some(r) = choice["finish_reason"].as_str() {
                    reason = Some(r.to_owned());
                }
                text.push(choice["delta"]["content"].as_str().unwrap_or_default(), on_delta);
                choice["delta"]["tool_calls"].as_array().into_iter().flatten().try_for_each(|part| merge_call(&mut calls, part))
            })
            .await?;
        let tool_calls: Vec<_> = calls
            .iter()
            .map(|c| ToolCall {
                id: c["id"].as_str().unwrap_or_default().to_owned(),
                name: c["function"]["name"].as_str().unwrap_or_default().to_owned(),
                arguments: parse_arguments(c["function"]["arguments"].as_str().unwrap_or_default()),
            })
            .collect();
        let finish = match reason.ok_or_else(cut_short)?.as_str() {
            "length" => Finish::Length,
            "content_filter" => Finish::Refusal,
            // Some servers report `stop` together with tool calls.
            _ if !tool_calls.is_empty() => Finish::ToolCalls,
            _ => Finish::Stop,
        };
        let replay = (!calls.is_empty()).then_some(Replay(Value::Array(calls)));
        Ok(ChatResponse { content: text.finish(on_delta), tool_calls, finish, usage, duration: started.elapsed(), replay })
    }
}

/// A tool call arrives as a first part with its name and further parts with pieces of arguments.
/// Unknown fields are kept: Gemini requires its signature to be sent back.
fn merge_call(calls: &mut Vec<Value>, part: &Value) -> Result<(), AiError> {
    let index = part["index"].as_u64().map_or(calls.len(), |i| i as usize);
    if let Some(call) = calls.get_mut(index) {
        let more = part["function"]["arguments"].as_str().unwrap_or_default();
        let so_far = call["function"]["arguments"].as_str().unwrap_or_default();
        call["function"]["arguments"] = json!(format!("{so_far}{more}"));
        return Ok(());
    }
    let complete = part.as_object().filter(|_| part["function"].is_object());
    let mut fields = complete.cloned().ok_or_else(|| AiError::Protocol("a tool call without a function".into()))?;
    fields.remove("index");
    fields.entry("type").or_insert_with(|| json!("function"));
    fields.entry("id").or_insert_with(|| json!(format!("call_{}", calls.len() + 1)));
    calls.push(Value::Object(fields));
    Ok(())
}

fn wire_message(message: &Message) -> Value {
    match message {
        Message::System(text) => json!({ "role": "system", "content": text }),
        Message::User(text) => json!({ "role": "user", "content": text }),
        Message::Assistant { content, tool_calls, replay } => {
            let mut m = json!({ "role": "assistant", "content": content });
            if let Some(Replay(calls)) = replay {
                m["tool_calls"] = calls.clone();
            } else if !tool_calls.is_empty() {
                let calls = tool_calls.iter().map(
                    |c| json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": c.arguments.to_string() } }),
                );
                m["tool_calls"] = calls.collect();
            }
            m
        }
        Message::Tool { call_id, content, .. } => json!({ "role": "tool", "tool_call_id": call_id, "content": content }),
    }
}

#[async_trait]
impl Provider for OpenAiCompatible {
    fn info(&self) -> ProviderInfo {
        self.0.info().clone()
    }

    async fn models(&self) -> Result<Vec<ModelInfo>, AiError> {
        self.0
            .guard_brief(async {
                let list = self.0.get("models").await?;
                let models = list["data"].as_array().ok_or_else(|| AiError::Protocol("no list of models".into()))?;
                Ok(models
                    .iter()
                    .filter_map(|m| {
                        Some(ModelInfo {
                            name: m["id"].as_str()?.to_owned(),
                            // Reported by vLLM only.
                            context_window: m["max_model_len"].as_u64().and_then(|n| n.try_into().ok()),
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
