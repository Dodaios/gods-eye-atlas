use super::{VisibleText, cut_short, parse};
use crate::transport::{Transport, error_text};
use crate::{
    AiError, ChatRequest, ChatResponse, ExternalConsent, Finish, Message, ModelInfo, OnDelta, Provider, ProviderConfig, ProviderInfo,
    ToolCall, ToolChoice, Usage,
};
use async_trait::async_trait;
use atlas_connector::NetworkPolicy;
use serde_json::{Value, json};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

/// Ollama's own API, which unlike its OpenAI-compatible one reports capabilities and accepts a
/// context size.
pub struct OllamaProvider(Transport);

impl OllamaProvider {
    pub fn new(config: ProviderConfig, network: NetworkPolicy, consent: ExternalConsent) -> Result<Self, AiError> {
        Transport::new(config, network, consent, ("authorization", "Bearer ")).map(OllamaProvider)
    }

    /// Refuses models that the local daemon would forward to ollama.com.
    async fn show(&self, model: &str) -> Result<Value, AiError> {
        // For these names even the question about the model is forwarded.
        if model.ends_with(":cloud") || model.ends_with("-cloud") {
            return Err(AiError::RemoteModel(model.to_owned()));
        }
        let show = self.0.post("api/show", &json!({ "model": model })).await?;
        if is_remote(&show) { Err(AiError::RemoteModel(model.to_owned())) } else { Ok(show) }
    }

    async fn stream(&self, request: &ChatRequest, on_delta: &mut OnDelta<'_>) -> Result<ChatResponse, AiError> {
        let started = Instant::now();
        let show = self.show(&request.model).await?;
        let mut body = json!({
            "model": request.model,
            "messages": request.messages.iter().map(wire_message).collect::<Vec<_>>(),
            "stream": true,
            "options": { "num_predict": request.max_tokens.unwrap_or(2048) },
        });
        if let Some(t) = request.temperature {
            body["options"]["temperature"] = json!(t);
        }
        if let Some(n) = request.context_window {
            body["options"]["num_ctx"] = json!(n);
        }
        if has_capability(&show, "thinking") {
            body["think"] = json!(false);
        }
        if let Some(schema) = &request.response_schema {
            body["format"] = schema.clone();
        }
        // Ollama has no `tool_choice`; leaving the tools out is the only way to rule out calls.
        if request.tool_choice == ToolChoice::Auto && !request.tools.is_empty() {
            let tools = request.tools.iter().map(|t| {
                json!({ "type": "function",
                    "function": { "name": t.name, "description": t.description, "parameters": t.input_schema } })
            });
            body["tools"] = tools.collect();
        }

        let mut text = VisibleText::default();
        let mut tool_calls = Vec::new();
        let mut last = None;
        self.0
            .stream_lines("api/chat", &body, |line| {
                let chunk = parse(line)?;
                if let Some(message) = error_text(&chunk) {
                    return Err(AiError::Model(self.0.printable(&message)));
                }
                text.push(chunk["message"]["content"].as_str().unwrap_or_default(), on_delta);
                for call in chunk["message"]["tool_calls"].as_array().into_iter().flatten() {
                    let n = tool_calls.len() + 1;
                    tool_calls.push(ToolCall {
                        id: call["id"].as_str().map_or_else(|| format!("call_{n}"), str::to_owned),
                        name: call["function"]["name"].as_str().unwrap_or_default().to_owned(),
                        arguments: call["function"]["arguments"].clone(),
                    });
                }
                if chunk["done"] == true {
                    last = Some(chunk);
                }
                Ok(())
            })
            .await?;
        let last = last.ok_or_else(cut_short)?;
        let finish = match last["done_reason"].as_str() {
            Some("length") => Finish::Length,
            _ if !tool_calls.is_empty() => Finish::ToolCalls,
            _ => Finish::Stop,
        };
        Ok(ChatResponse {
            content: text.finish(on_delta),
            tool_calls,
            finish,
            usage: Usage {
                input_tokens: last["prompt_eval_count"].as_u64().unwrap_or(0),
                output_tokens: last["eval_count"].as_u64().unwrap_or(0),
            },
            duration: started.elapsed(),
            replay: None,
        })
    }
}

fn is_remote(model: &Value) -> bool {
    ["remote_host", "remote_model"].iter().any(|k| model[k].as_str().is_some_and(|s| !s.is_empty()))
}

fn has_capability(show: &Value, name: &str) -> bool {
    show["capabilities"].as_array().is_some_and(|c| c.iter().any(|v| v == name))
}

fn wire_message(message: &Message) -> Value {
    match message {
        Message::System(text) => json!({ "role": "system", "content": text }),
        Message::User(text) => json!({ "role": "user", "content": text }),
        Message::Assistant { content, tool_calls, .. } => {
            let mut m = json!({ "role": "assistant", "content": content });
            if !tool_calls.is_empty() {
                let calls = tool_calls.iter().map(|c| {
                    let arguments = if c.arguments.is_object() { c.arguments.clone() } else { json!({}) };
                    json!({ "id": c.id, "function": { "name": c.name, "arguments": arguments } })
                });
                m["tool_calls"] = calls.collect();
            }
            m
        }
        Message::Tool { call_id, name, content, .. } => {
            json!({ "role": "tool", "tool_call_id": call_id, "tool_name": name, "content": content })
        }
    }
}

#[async_trait]
impl Provider for OllamaProvider {
    fn info(&self) -> ProviderInfo {
        self.0.info().clone()
    }

    async fn models(&self) -> Result<Vec<ModelInfo>, AiError> {
        self.0
            .guard_brief(async {
                let tags = self.0.get("api/tags").await?;
                let running = self.0.get("api/ps").await?;
                let loaded = |name: &str| running["models"].as_array().is_some_and(|m| m.iter().any(|m| m["name"] == name));
                let mut models = Vec::new();
                for tag in tags["models"].as_array().ok_or_else(|| AiError::Protocol("no list of models".into()))? {
                    let name = tag["name"].as_str().unwrap_or_default();
                    let show = match self.show(name).await {
                        Err(AiError::RemoteModel(_)) => continue,
                        other => other?,
                    };
                    let info = &show["model_info"];
                    let architecture = info["general.architecture"].as_str().unwrap_or_default();
                    models.push(ModelInfo {
                        name: name.to_owned(),
                        size_bytes: tag["size"].as_u64(),
                        parameter_size: tag["details"]["parameter_size"].as_str().map(str::to_owned),
                        quantization: tag["details"]["quantization_level"].as_str().map(str::to_owned),
                        context_window: info[format!("{architecture}.context_length")].as_u64().and_then(|n| n.try_into().ok()),
                        supports_tools: Some(has_capability(&show, "tools")),
                        supports_vision: Some(has_capability(&show, "vision")),
                        loaded: Some(loaded(name)),
                    });
                }
                Ok(models)
            })
            .await
    }

    async fn chat(&self, request: &ChatRequest, cancel: &CancellationToken, on_delta: &mut OnDelta<'_>) -> Result<ChatResponse, AiError> {
        self.0.guard(cancel, self.stream(request, on_delta)).await
    }
}
