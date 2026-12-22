//! The providers against recorded protocol shapes. No external service was contacted for these.

use atlas_ai::*;
use atlas_connector::NetworkPolicy;
use serde_json::{Value, json};
use std::time::Duration;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "sk-test-0123456789";

fn config(url: &str) -> ProviderConfig {
    ProviderConfig::new("p", "Provider", url).with_key(SecretString::new(KEY))
}

fn openai(url: &str) -> OpenAiCompatible {
    OpenAiCompatible::new(config(url), NetworkPolicy::new(false), ExternalConsent::default()).unwrap()
}

fn anthropic(url: &str) -> AnthropicProvider {
    AnthropicProvider::new(config(url), NetworkPolicy::new(false), ExternalConsent::default()).unwrap()
}

fn ollama(url: &str) -> OllamaProvider {
    OllamaProvider::new(config(url), NetworkPolicy::new(false), ExternalConsent::default()).unwrap()
}

/// A conversation that contains every kind of message.
fn request(replay: Option<Replay>) -> ChatRequest {
    let arguments = json!({ "station": "Köln" });
    let tool_calls = vec![ToolCall { id: "c1".into(), name: "level".into(), arguments }];
    ChatRequest {
        model: "m".into(),
        messages: vec![
            Message::System("rules".into()),
            Message::User("question".into()),
            Message::Assistant { content: String::new(), tool_calls, replay },
            Message::Tool { call_id: "c1".into(), name: "level".into(), content: "512".into(), is_error: false },
            Message::User("answer now".into()),
        ],
        tools: vec![ToolSpec {
            name: "level".into(),
            description: "Water level".into(),
            input_schema: json!({ "type": "object" }),
            output_schema: None,
        }],
        tool_choice: ToolChoice::None,
        temperature: Some(0.0),
        ..ChatRequest::default()
    }
}

async fn chat(provider: &dyn Provider, request: &ChatRequest) -> (Result<ChatResponse, AiError>, String) {
    let mut streamed = String::new();
    let result = provider.chat(request, &CancellationToken::new(), &mut |d| streamed.push_str(d)).await;
    (result, streamed)
}

async fn answer(server: &MockServer, at: &str, body: impl Into<String>) {
    server.reset().await;
    Mock::given(path("/api/show"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "capabilities": ["tools", "thinking"] })))
        .mount(server)
        .await;
    Mock::given(method("POST")).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_string(body)).mount(server).await;
}

async fn sent(server: &MockServer) -> Value {
    server.received_requests().await.unwrap().last().unwrap().body_json().unwrap()
}

fn sse(events: &[Value]) -> String {
    events.iter().map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap_or("message"))).collect()
}

#[tokio::test]
async fn ollama_streams_text_without_reasoning_and_reads_tool_calls() {
    let server = MockServer::start().await;
    let lines = [
        json!({ "message": { "content": "<think>hidden</think>Look", "thinking": "hidden too" } }),
        json!({ "message": { "content": "ing", "tool_calls": [{ "function": { "name": "level", "arguments": { "station": "Köln" } } }] } }),
        json!({ "message": { "content": "" }, "done": true, "done_reason": "stop", "prompt_eval_count": 20, "eval_count": 5 }),
    ];
    answer(&server, "/api/chat", lines.map(|l| format!("{l}\n")).concat()).await;
    let request = ChatRequest { tool_choice: ToolChoice::Auto, context_window: Some(4096), ..request(None) };
    let (result, streamed) = chat(&ollama(&server.uri()), &request).await;
    let r = result.unwrap();
    assert_eq!((r.content.as_str(), streamed.as_str()), ("Looking", "Looking"));
    assert_eq!((r.finish, r.usage), (Finish::ToolCalls, Usage { input_tokens: 20, output_tokens: 5 }));
    assert_eq!(r.tool_calls[0].arguments, json!({ "station": "Köln" }));
    let body = sent(&server).await;
    assert_eq!((&body["think"], &body["options"]["num_ctx"]), (&json!(false), &json!(4096)));
    assert_eq!(body["messages"][2]["tool_calls"][0]["function"]["arguments"]["station"], "Köln");
    assert_eq!(body["messages"][3]["tool_name"], "level");
    assert_eq!(body["tools"][0]["function"]["name"], "level");
}

#[tokio::test]
async fn models_that_a_local_daemon_would_forward_are_refused() {
    let server = MockServer::start().await;
    let (result, _) = chat(&ollama(&server.uri()), &ChatRequest { model: "big:120b-cloud".into(), ..request(None) }).await;
    assert_eq!(result.unwrap_err(), AiError::RemoteModel("big:120b-cloud".into()));
    assert!(server.received_requests().await.unwrap().is_empty());

    let show = ResponseTemplate::new(200).set_body_json(json!({ "remote_host": "https://ollama.com", "remote_model": "big" }));
    Mock::given(path("/api/show")).respond_with(show).mount(&server).await;
    let (result, _) = chat(&ollama(&server.uri()), &ChatRequest { model: "alias".into(), ..request(None) }).await;
    assert_eq!(result.unwrap_err(), AiError::RemoteModel("alias".into()));
}

#[tokio::test]
async fn openai_compatible_tool_calls_are_assembled_and_sent_back_unchanged() {
    let server = MockServer::start().await;
    let part = |call: Value| json!({ "choices": [{ "delta": { "tool_calls": [call] } }] });
    let signature = json!({ "google": { "thought_signature": "abc" } });
    let events = [
        json!({ "choices": [{ "delta": { "role": "assistant", "content": null } }] }),
        part(json!({ "index": 0, "id": "x1", "function": { "name": "level", "arguments": "{\"sta" }, "extra_content": signature })),
        part(json!({ "index": 0, "function": { "arguments": "tion\":\"Köln\"}" } })),
        part(json!({ "index": 1, "id": "x2", "function": { "name": "level", "arguments": "{broken" } })),
        json!({ "choices": [{ "delta": {}, "finish_reason": "tool_calls" }] }),
        json!({ "choices": [], "usage": { "prompt_tokens": 7, "completion_tokens": 3 } }),
    ];
    answer(&server, "/v1/chat/completions", sse(&events) + "data: [DONE]\n\n").await;
    let provider = openai(&format!("{}/v1", server.uri()));
    let r = chat(&provider, &request(None)).await.0.unwrap();
    assert_eq!((r.finish, r.usage), (Finish::ToolCalls, Usage { input_tokens: 7, output_tokens: 3 }));
    assert_eq!(r.tool_calls[0].arguments, json!({ "station": "Köln" }));
    assert_eq!(r.tool_calls[1].arguments, json!("{broken"));
    let body = sent(&server).await;
    assert_eq!((&body["tool_choice"], &body["messages"][3]["tool_call_id"]), (&json!("none"), &json!("c1")));

    chat(&provider, &request(r.replay)).await.0.unwrap();
    let returned = &sent(&server).await["messages"][2]["tool_calls"][0];
    assert_eq!((&returned["extra_content"], &returned["function"]["arguments"]), (&signature, &json!("{\"station\":\"Köln\"}")));
}

#[tokio::test]
async fn anthropic_requests_follow_the_messages_api_and_turns_are_replayed_unchanged() {
    let server = MockServer::start().await;
    let delta = |index: u32, delta: Value| json!({ "type": "content_block_delta", "index": index, "delta": delta });
    let start = |index: u32, block: Value| json!({ "type": "content_block_start", "index": index, "content_block": block });
    let stop = |index: u32| json!({ "type": "content_block_stop", "index": index });
    let events = [
        json!({ "type": "message_start", "message": { "usage": { "input_tokens": 10, "cache_read_input_tokens": 5, "output_tokens": 1 } } }),
        start(0, json!({ "type": "thinking", "thinking": "", "signature": "" })),
        delta(0, json!({ "type": "thinking_delta", "thinking": "hidden" })),
        delta(0, json!({ "type": "signature_delta", "signature": "sig" })),
        stop(0),
        json!({ "type": "ping" }),
        start(1, json!({ "type": "text", "text": "" })),
        delta(1, json!({ "type": "text_delta", "text": "Looking" })),
        stop(1),
        start(2, json!({ "type": "tool_use", "id": "t1", "name": "level", "input": {} })),
        delta(2, json!({ "type": "input_json_delta", "partial_json": "{\"station\":" })),
        delta(2, json!({ "type": "input_json_delta", "partial_json": "\"Köln\"}" })),
        stop(2),
        json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" }, "usage": { "output_tokens": 12 } }),
        json!({ "type": "message_stop" }),
    ];
    answer(&server, "/v1/messages", sse(&events)).await;
    let provider = anthropic(&server.uri());
    let (result, streamed) = chat(&provider, &request(None)).await;
    let r = result.unwrap();
    assert_eq!((r.content.as_str(), streamed.as_str()), ("Looking", "Looking"));
    assert_eq!((r.finish, r.usage), (Finish::ToolCalls, Usage { input_tokens: 15, output_tokens: 12 }));
    assert_eq!(r.tool_calls, [ToolCall { id: "t1".into(), name: "level".into(), arguments: json!({ "station": "Köln" }) }]);
    assert!(!format!("{r:?}").contains("hidden"));

    let received = &server.received_requests().await.unwrap()[0];
    assert_eq!(
        (&received.headers["x-api-key"], &received.headers["anthropic-version"]),
        (&KEY.parse().unwrap(), &"2026-10-21".parse().unwrap())
    );
    let body = sent(&server).await;
    assert_eq!((&body["system"], &body["tool_choice"]), (&json!("rules"), &json!({ "type": "none" })));
    assert!(body.get("temperature").is_none() && body["max_tokens"].is_u64());
    let results = &body["messages"][2];
    assert_eq!(
        (&results["role"], &results["content"][0]["type"], &results["content"][1]["type"]),
        (&json!("user"), &json!("tool_result"), &json!("text"))
    );

    chat(&provider, &request(r.replay)).await.0.unwrap();
    let returned = &sent(&server).await["messages"][1]["content"];
    assert_eq!(returned[0], json!({ "type": "thinking", "thinking": "hidden", "signature": "sig" }));
    assert_eq!(returned[2]["input"], json!({ "station": "Köln" }));
}

#[tokio::test]
async fn refusals_limits_and_failures_are_told_apart() {
    let server = MockServer::start().await;
    let provider = anthropic(&server.uri());
    let ending = |reason: &str| {
        let block = json!({ "type": "tool_use", "id": "t", "name": "level", "input": {} });
        sse(&[
            json!({ "type": "content_block_start", "index": 0, "content_block": block }),
            json!({ "type": "message_delta", "delta": { "stop_reason": reason } }),
            json!({ "type": "message_stop" }),
        ])
    };
    for (reason, expected) in [("refusal", Finish::Refusal), ("max_tokens", Finish::Length), ("end_turn", Finish::Stop)] {
        answer(&server, "/v1/messages", ending(reason)).await;
        assert_eq!(chat(&provider, &request(None)).await.0.unwrap().finish, expected);
    }
    answer(&server, "/v1/messages", ending("schema_enforcement_failed")).await;
    assert!(matches!(chat(&provider, &request(None)).await.0, Err(AiError::Model(_))));
    let overloaded = json!({ "type": "error", "error": { "type": "overloaded_error", "message": "Overloaded" } });
    answer(&server, "/v1/messages", sse(&[overloaded])).await;
    assert_eq!(chat(&provider, &request(None)).await.0.unwrap_err(), AiError::Model("Overloaded".into()));
}

#[tokio::test]
async fn an_answer_that_breaks_off_is_an_error() {
    let server = MockServer::start().await;
    let text = json!({ "choices": [{ "delta": { "content": "The level is" } }] });
    answer(&server, "/chat/completions", sse(&[text])).await;
    assert!(matches!(chat(&openai(&server.uri()), &request(None)).await.0, Err(AiError::Protocol(_))));
    answer(&server, "/api/chat", "{\"message\":{\"content\":\"The level is\"}}\n").await;
    assert!(matches!(chat(&ollama(&server.uri()), &request(None)).await.0, Err(AiError::Protocol(_))));
    answer(&server, "/v1/messages", sse(&[json!({ "type": "message_start", "message": {} })])).await;
    assert!(matches!(chat(&anthropic(&server.uri()), &request(None)).await.0, Err(AiError::Protocol(_))));
}

#[tokio::test]
async fn the_key_is_sent_but_removed_from_error_messages() {
    let server = MockServer::start().await;
    let body = json!({ "error": { "message": format!("Incorrect API key provided: {KEY}") } });
    Mock::given(header("authorization", format!("Bearer {KEY}")))
        .respond_with(ResponseTemplate::new(401).set_body_json(body))
        .mount(&server)
        .await;
    let error = chat(&openai(&server.uri()), &request(None)).await.0.unwrap_err();
    assert_eq!(error, AiError::Http { status: 401, message: "Incorrect API key provided: ***".into() });
    assert!(!format!("{error:?} {error} {}", serde_json::to_string(&error).unwrap()).contains(KEY));
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let (server, elsewhere) = (MockServer::start().await, MockServer::start().await);
    let redirect = ResponseTemplate::new(307).insert_header("location", elsewhere.uri());
    Mock::given(method("POST")).respond_with(redirect).mount(&server).await;
    assert!(matches!(chat(&openai(&server.uri()), &request(None)).await.0, Err(AiError::Http { status: 307, .. })));
    assert!(elsewhere.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn external_endpoints_are_refused_without_consent_or_network() {
    let provider = |consent| AnthropicProvider::new(config("https://api.example.invalid"), NetworkPolicy::new(true), consent).unwrap();
    let none = provider(ExternalConsent::default());
    assert_eq!((none.info().processing, none.info().billable), (Processing::External, true));
    assert_eq!(chat(&none, &request(None)).await.0.unwrap_err(), AiError::ExternalNotAllowed("Provider".into()));
    assert_eq!(none.models().await.unwrap_err(), AiError::ExternalNotAllowed("Provider".into()));
    let free_only = provider(ExternalConsent { allow_external: true, allow_billable: false });
    assert_eq!(chat(&free_only, &request(None)).await.0.unwrap_err(), AiError::BillableNotAllowed("Provider".into()));
    let allowed = provider(ExternalConsent { allow_external: true, allow_billable: true });
    assert_eq!(chat(&allowed, &request(None)).await.0.unwrap_err(), AiError::Offline);
}

#[tokio::test]
async fn cancelling_ends_a_request_that_is_waiting() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(60))).mount(&server).await;
    let cancel = CancellationToken::new();
    let (provider, request) = (openai(&server.uri()), request(None));
    let mut ignore = |_: &str| {};
    let (result, ()) = tokio::join!(provider.chat(&request, &cancel, &mut ignore), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        cancel.cancel();
    });
    assert_eq!(result.unwrap_err(), AiError::Cancelled);
}

#[tokio::test]
async fn model_lists_report_only_what_the_endpoint_says() {
    let server = MockServer::start().await;
    let get = |at: &'static str, body: Value| {
        Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_json(body)).mount(&server)
    };
    get("/models", json!({ "data": [{ "id": "a" }, { "id": "b", "max_model_len": 4096 }] })).await;
    let vision = json!({ "image_input": { "supported": true } });
    get("/v1/models", json!({ "data": [{ "id": "c", "max_input_tokens": 1_000_000, "capabilities": vision }] })).await;
    let models = openai(&server.uri()).models().await.unwrap();
    assert_eq!((models[0].supports_tools, models[1].context_window), (None, Some(4096)));
    let models = anthropic(&server.uri()).models().await.unwrap();
    assert_eq!((models[0].context_window, models[0].supports_vision), (Some(1_000_000), Some(true)));
}
