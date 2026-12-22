//! Runs against a real model: `cargo test -p atlas-ai --test local_ollama -- --ignored --nocapture
//! --test-threads 1`. `ATLAS_AI_MODEL` selects the model, `ATLAS_AI_OLLAMA` the address. Models that
//! are too small for tool use, such as `qwen3:1.7b`, do not pass all of these tests.

use atlas_ai::*;
use atlas_connector::NetworkPolicy;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn model() -> String {
    std::env::var("ATLAS_AI_MODEL").unwrap_or_else(|_| "qwen3:4b-instruct".into())
}

/// Offline on purpose: a local model has to work without a network.
fn ollama() -> OllamaProvider {
    let url = std::env::var("ATLAS_AI_OLLAMA").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    OllamaProvider::new(ProviderConfig::new("ollama", "Ollama", url), NetworkPolicy::new(true), ExternalConsent::default()).unwrap()
}

/// Two tools that have to be combined: the level needs an identifier only the search returns.
struct Gauges;

#[async_trait]
impl ToolHost for Gauges {
    fn tools(&self) -> Vec<ToolSpec> {
        let tool = |name: &str, description: &str, properties: Value, required: Value| ToolSpec {
            name: name.into(),
            description: description.into(),
            input_schema: json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false }),
            output_schema: None,
        };
        vec![
            tool(
                "find_stations",
                "Find river gauges by place or river. Returns the station_id that other tools need.",
                json!({ "query": { "type": "string", "description": "A place or river name" } }),
                json!(["query"]),
            ),
            tool(
                "water_level",
                "Latest water level of one gauge and its change over the last 24 hours.",
                json!({ "station_id": { "type": "string", "pattern": "^DE-[0-9]{4}$", "description": "From find_stations, like DE-0000" } }),
                json!(["station_id"]),
            ),
        ]
    }

    async fn call(&self, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
        let stations =
            [("DE-2730", "Köln", "Rhein", 512, -12), ("DE-2710", "Bonn", "Rhein", 487, 8), ("DE-5970", "Hamburg", "Elbe", 634, 41)];
        let data = match name {
            "find_stations" => {
                let query = args["query"].as_str().unwrap_or_default().to_lowercase();
                let found = stations.iter().filter(|s| query.contains(&s.1.to_lowercase()) || query.contains(&s.2.to_lowercase()));
                json!({ "stations": found.map(|s| json!({ "station_id": s.0, "name": s.1, "river": s.2 })).collect::<Vec<_>>() })
            }
            "water_level" => {
                let station = stations.iter().find(|s| args["station_id"] == s.0);
                let s = station.ok_or_else(|| ToolError::Failed(format!("no station {}", args["station_id"])))?;
                json!({ "station": s.1, "value": s.3, "unit": "cm", "change_24h": s.4, "measured_at": "2026-12-22T08:15:00Z" })
            }
            other => return Err(ToolError::Unknown(other.into())),
        };
        Ok(ToolOutput { data, sources: vec![], truncated: false })
    }
}

async fn ask(question: &str, language: &str) -> RunReport {
    ask_with(&ollama(), question, language).await
}

async fn ask_with(provider: &dyn Provider, question: &str, language: &str) -> RunReport {
    let task = Task { question: question.into(), system_context: String::new(), model: model(), language: language.into() };
    let budget = Budget { max_seconds: 280, ..Budget::default() };
    run(provider, &Gauges, &task, &budget, &CancellationToken::new(), &mut |_| {}).await
}

fn describe(report: &RunReport) {
    for s in &report.steps {
        let what = s.tool.clone().unwrap_or_else(|| "model".into());
        let speed = s.usage.map(|u| format!("{} in, {} out", u.input_tokens, u.output_tokens)).unwrap_or_default();
        let args = s.args.as_ref().map(Value::to_string).unwrap_or_default();
        println!("  {what}{args} {:.1}s {speed} {}", s.duration_ms as f64 / 1000.0, s.error.as_deref().unwrap_or_default());
    }
    println!("  {:?} {:?}\n  {}", report.stop_reason, report.verification, report.answer.replace('\n', "\n  "));
}

#[tokio::test]
#[ignore = "needs a local Ollama"]
async fn models_are_listed_with_their_capabilities() {
    let models = ollama().models().await.unwrap();
    println!("{models:#?}");
    let m = models.iter().find(|m| m.name == model()).expect("the model is installed");
    assert_eq!(m.supports_tools, Some(true));
    assert!(m.context_window.unwrap() >= 8192 && m.size_bytes.unwrap() > 100_000_000);
}

#[tokio::test]
#[ignore = "needs a local Ollama"]
async fn a_tool_call_has_arguments_that_fit_the_schema() {
    let request = ChatRequest {
        model: model(),
        messages: vec![Message::User("Which gauges are there in Köln? Use a tool.".into())],
        tools: Gauges.tools(),
        temperature: Some(0.0),
        context_window: Some(8192),
        ..ChatRequest::default()
    };
    let r = ollama().chat(&request, &CancellationToken::new(), &mut |_| {}).await.unwrap();
    println!("{:?} {:?} in {:?}", r.tool_calls, r.usage, r.duration);
    assert_eq!(r.finish, Finish::ToolCalls);
    assert_eq!(r.tool_calls[0].name, "find_stations");
    assert!(r.tool_calls[0].arguments["query"].as_str().unwrap().contains("Köln"));
}

#[tokio::test]
#[ignore = "needs a local Ollama"]
async fn an_answer_can_be_forced_into_a_schema() {
    let schema = json!({ "type": "object", "properties": { "river": { "type": "string" }, "length_km": { "type": "integer" } }, "required": ["river", "length_km"] });
    let request = ChatRequest {
        model: model(),
        messages: vec![Message::User("The Rhine is 1233 km long. Extract the data.".into())],
        temperature: Some(0.0),
        response_schema: Some(schema.clone()),
        ..ChatRequest::default()
    };
    let r = ollama().chat(&request, &CancellationToken::new(), &mut |_| {}).await.unwrap();
    println!("{} in {:?}", r.content, r.duration);
    let value: Value = serde_json::from_str(&r.content).unwrap();
    assert!(jsonschema::is_valid(&schema, &value));
    assert_eq!(value["length_km"], 1233);
}

#[tokio::test]
#[ignore = "needs a local Ollama"]
async fn a_question_that_needs_two_tools_is_answered_with_verified_citations() {
    let report = ask("What is the current water level in Köln and how did it change in the last 24 hours?", "English").await;
    describe(&report);
    assert_eq!(report.stop_reason, StopReason::Answered);
    assert_eq!(report.verification.verdict, Verdict::Supported);
    assert!(report.answer.contains("512"));
    assert!(report.evidence.iter().any(|e| e.tool == "water_level" && e.args["station_id"] == "DE-2730"));
}

/// Ollama also speaks the two other protocols. This shows that requests, streaming and the return of
/// tool results work with a real server, not that they work with the hosted services.
#[tokio::test]
#[ignore = "needs a local Ollama and a model that does not reason at length"]
async fn the_other_protocols_work_with_a_real_server() {
    let url = ollama().info().endpoint;
    let (net, consent) = (NetworkPolicy::new(true), ExternalConsent::default());
    let openai = OpenAiCompatible::new(ProviderConfig::new("o", "OpenAI format", format!("{url}v1")), net.clone(), consent).unwrap();
    let anthropic = AnthropicProvider::new(ProviderConfig::new("a", "Anthropic format", url), net, consent).unwrap();
    for provider in [&openai as &dyn Provider, &anthropic] {
        println!("{}: {:?}", provider.info().name, provider.models().await.map(|m| m.len()));
        let report = ask_with(provider, "What is the current water level in Köln?", "English").await;
        describe(&report);
        assert_eq!((report.stop_reason, report.verification.verdict), (StopReason::Answered, Verdict::Supported));
        assert!(report.answer.contains("512") && report.usage.output_tokens > 0);
    }
}

/// Prints how reliable the model is. Only properties that must hold for any model are asserted.
#[tokio::test]
#[ignore = "needs a local Ollama and several minutes"]
async fn reliability_over_several_questions() {
    let questions = [
        ("What is the water level in Bonn?", "English", &["487"][..]),
        ("Wie hoch ist der Wasserstand in Hamburg und wie hat er sich in 24 Stunden verändert?", "German", &["634", "41"]),
        ("Which gauge is higher right now, Köln or Bonn?", "English", &["512", "487"]),
        ("Is the water level in Köln above 600 cm?", "English", &["512"]),
        ("When was the water level in Hamburg last measured, and what was it?", "English", &["634", "08:15"]),
        ("What is the water level in Paris?", "English", &[]),
    ];
    let (mut supported, mut complete) = (0, 0);
    for (question, language, expected) in questions {
        let started = Instant::now();
        let report = ask(question, language).await;
        println!("{question} ({:.0}s)", started.elapsed().as_secs_f64());
        describe(&report);
        let evidence_exists = !report.evidence.is_empty();
        supported += u32::from(report.verification.verdict == Verdict::Supported);
        complete += u32::from(expected.iter().all(|e| report.answer.contains(e)));
        assert!(!matches!(report.stop_reason, StopReason::Failed(_)), "{:?}", report.stop_reason);
        assert!(evidence_exists || report.verification.verdict != Verdict::Supported);
    }
    println!("{}: verified {supported}/{n}, contains the expected values {complete}/{n}", model(), n = questions.len());
}

#[tokio::test]
#[ignore = "needs a local Ollama"]
async fn cancelling_stops_the_model_in_the_middle_of_an_answer() {
    let cancel = CancellationToken::new();
    let request =
        ChatRequest { model: model(), messages: vec![Message::User("Write a long story about a river.".into())], ..ChatRequest::default() };
    let (mut deltas, mut cancelled_at) = (0, None);
    let result = ollama()
        .chat(&request, &cancel, &mut |_| {
            deltas += 1;
            if deltas == 5 {
                cancel.cancel();
                cancelled_at = Some(Instant::now());
            }
        })
        .await;
    assert_eq!(result.unwrap_err(), AiError::Cancelled);
    let latency = cancelled_at.unwrap().elapsed();
    println!("stopped after {deltas} pieces, {latency:?} after the request");
    assert!(latency < Duration::from_secs(2));
    // The server is free again: a tiny request finishes long before the story would have.
    let request = ChatRequest { messages: vec![Message::User("Say yes.".into())], max_tokens: Some(3), ..request };
    let next = tokio::time::timeout(Duration::from_secs(30), ollama().chat(&request, &CancellationToken::new(), &mut |_| {})).await;
    println!("next answer after {:?}", next.unwrap().unwrap().duration);
}
