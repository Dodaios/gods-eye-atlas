use crate::{Atlas, AtlasError, Result, Viewer, checked_text, new_id};
use atlas_ai::*;
use atlas_domain::{Activity, Audience, Outcome, Stream};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Ollama,
    /// llama.cpp, LM Studio, vLLM and other servers with the same interface.
    OpenaiCompatible,
    Anthropic,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderSettings {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    pub base_url: String,
    /// Name of the stored credential; never the credential itself.
    #[serde(default)]
    pub secret: Option<String>,
    /// The operator runs this server; data sent there does not leave their control.
    #[serde(default)]
    pub operator_controlled: bool,
    /// The operator states that using this external service costs nothing.
    #[serde(default)]
    pub free_of_charge: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AiSettings {
    pub providers: Vec<ProviderSettings>,
    /// `<provider>/<model>`
    pub default_model: Option<String>,
    /// Allows sending data to third parties at all. Source policies still apply.
    pub allow_external: bool,
    /// Allows services that may cost money. Off unless the operator switches it on.
    pub allow_billable: bool,
}

impl Default for AiSettings {
    fn default() -> Self {
        let local = |id: &str, name: &str, kind, url: &str| ProviderSettings {
            id: id.into(),
            name: name.into(),
            kind,
            base_url: url.into(),
            secret: None,
            operator_controlled: false,
            free_of_charge: false,
        };
        AiSettings {
            providers: vec![
                local("ollama", "Ollama", ProviderKind::Ollama, "http://127.0.0.1:11434"),
                local("llama-cpp", "llama.cpp", ProviderKind::OpenaiCompatible, "http://127.0.0.1:8080/v1"),
            ],
            default_model: None,
            allow_external: false,
            allow_billable: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ProviderStatus {
    #[serde(flatten)]
    pub settings: ProviderSettings,
    pub processing: Option<Processing>,
    pub billable: bool,
    pub available: bool,
    pub models: Vec<ModelInfo>,
    /// Why it cannot be used right now.
    pub problem: Option<String>,
    pub credential_present: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    pub question: String,
    /// `<provider>/<model>`; the default model if left out.
    #[serde(default)]
    pub model: Option<String>,
    /// Language of the answer, such as `English` or `Deutsch`.
    #[serde(default)]
    pub language: Option<String>,
    /// What the person is looking at, such as the selected record.
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub board_id: Option<String>,
}

/// An answer together with the id under which it can be pinned.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Answer {
    pub id: String,
    pub question: String,
    pub model: String,
    pub processing: Processing,
    #[serde(flatten)]
    pub report: RunReport,
}

/// Answers kept in memory for pinning.
const KEPT_ANSWERS: usize = 50;

impl Atlas {
    pub fn ai_settings(&self) -> Result<AiSettings> {
        Ok(self.0.db.setting("ai")?.unwrap_or_default())
    }

    pub fn set_ai_settings(&self, s: AiSettings, actor: &str) -> Result<AiSettings> {
        if s.allow_billable && !s.allow_external {
            return Err(AtlasError::Invalid("services that cost money are external; allow external services first".into()));
        }
        let mut seen = std::collections::BTreeSet::new();
        for p in &s.providers {
            if !p.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') || p.id.is_empty() || !seen.insert(p.id.clone()) {
                return Err(AtlasError::Invalid(format!("“{}” is not a usable or unique provider id", p.id)));
            }
            self.build_provider(p, &s)?;
        }
        self.0.db.set_setting("ai", &s)?;
        self.log_system(
            actor,
            "ai_settings",
            &format!("AI settings saved (external services {})", if s.allow_external { "allowed" } else { "not allowed" }),
        );
        Ok(s)
    }

    pub fn set_ai_credential(&self, provider: &str, value: Option<&str>, actor: &str) -> Result<()> {
        let s = self.ai_settings()?;
        let p = s.providers.iter().find(|p| p.id == provider).ok_or_else(|| AtlasError::NotFound(format!("provider {provider}")))?;
        let name = p.secret.as_deref().ok_or_else(|| AtlasError::Invalid("this provider uses no credential".into()))?;
        self.0.secrets.set(name, value).map_err(AtlasError::Invalid)?;
        self.log_system(actor, "credential", &format!("Credential for {provider} {}", if value.is_some() { "stored" } else { "removed" }));
        Ok(())
    }

    fn build_provider(&self, p: &ProviderSettings, s: &AiSettings) -> Result<Arc<dyn Provider>> {
        let mut c = ProviderConfig::new(&p.id, &p.name, &p.base_url);
        c.operator_controlled = p.operator_controlled;
        c.free_of_charge = p.free_of_charge;
        if let Some(key) = p.secret.as_deref().and_then(|n| self.0.secrets.get(n)) {
            c = c.with_key(SecretString::new(key));
        }
        let consent = ExternalConsent { allow_external: s.allow_external, allow_billable: s.allow_billable };
        let net = self.0.network.clone();
        let built: Result<Arc<dyn Provider>, AiError> = match p.kind {
            ProviderKind::Ollama => OllamaProvider::new(c, net, consent).map(|p| Arc::new(p) as _),
            ProviderKind::OpenaiCompatible => OpenAiCompatible::new(c, net, consent).map(|p| Arc::new(p) as _),
            ProviderKind::Anthropic => AnthropicProvider::new(c, net, consent).map(|p| Arc::new(p) as _),
        };
        built.map_err(|e| AtlasError::Invalid(e.to_string()))
    }

    pub async fn ai_status(&self) -> Result<Vec<ProviderStatus>> {
        let s = self.ai_settings()?;
        let check = |p: ProviderSettings| {
            let provider = self.build_provider(&p, &s);
            let credential_present = p.secret.as_deref().map(|n| self.0.secrets.get(n).is_some());
            async move {
                let provider = match provider {
                    Ok(p) => p,
                    Err(e) => {
                        return ProviderStatus {
                            settings: p,
                            processing: None,
                            billable: false,
                            available: false,
                            models: vec![],
                            problem: Some(e.to_string()),
                            credential_present,
                        };
                    }
                };
                let info = provider.info();
                let (models, problem) = match provider.models().await {
                    Ok(m) if m.is_empty() => (m, Some("no model is installed".to_owned())),
                    Ok(m) => (m, None),
                    Err(e) => (vec![], Some(e.to_string())),
                };
                ProviderStatus {
                    settings: p,
                    processing: Some(info.processing),
                    billable: info.billable,
                    available: problem.is_none(),
                    models,
                    problem,
                    credential_present,
                }
            }
        };
        Ok(futures_util::future::join_all(s.providers.iter().cloned().map(check)).await)
    }

    /// The provider and model behind `<provider>/<model>`. There is no fallback to another one.
    pub(crate) fn resolve_model(&self, model: Option<&str>) -> Result<(Arc<dyn Provider>, String)> {
        let s = self.ai_settings()?;
        let wanted = model.or(s.default_model.as_deref()).ok_or_else(|| AtlasError::Unavailable("no model is selected".into()))?;
        let (provider, name) = wanted.split_once('/').ok_or_else(|| AtlasError::Invalid("a model is named <provider>/<model>".into()))?;
        let p = s.providers.iter().find(|p| p.id == provider).ok_or_else(|| AtlasError::NotFound(format!("provider {provider}")))?;
        Ok((self.build_provider(p, &s)?, name.to_owned()))
    }

    /// Answers a question with the read-only tools. `caller` limits what can be read; the place of
    /// processing limits it further.
    pub async fn ask(
        &self,
        caller: &Viewer,
        ask: Ask,
        cancel: &CancellationToken,
        on_event: &mut (dyn FnMut(Event) + Send),
    ) -> Result<Answer> {
        let question = checked_text("the question", &ask.question, 4000)?;
        let (provider, model) = self.resolve_model(ask.model.as_deref())?;
        let info = provider.info();
        let viewer = narrowed(caller, info.processing);
        let context = format!(
            "Current time: {}. {}",
            self.now().format("%Y-%m-%d %H:%M UTC"),
            ask.context.as_deref().map(|c| c.chars().take(2000).collect::<String>()).unwrap_or_default()
        );
        let task = Task {
            question: question.clone(),
            system_context: context,
            model: model.clone(),
            language: ask.language.unwrap_or_else(|| "English".into()),
        };
        let run_id = new_id("run");
        let entry = |operation: &str, message: String| {
            let mut a = Activity::new(Stream::Agent, &format!("{}/{model}", info.id), operation, message, self.now());
            a.project_id = Some(ask.board_id.clone().unwrap_or_else(|| run_id.clone()));
            a
        };
        let place = if info.processing == Processing::Local { "on this machine" } else { "at an external service" };
        let mut started = entry("ask", format!("Working on a question {place}"));
        started.outcome = Outcome::Started;
        self.log(vec![started]);
        let host = self.tool_host(viewer);
        let mut observe = |e: Event| {
            if let Event::ToolCallFinished { tool, evidence_id, duration_ms, error } = &e {
                let mut a = entry("tool", format!("Called {tool}{}", evidence_id.as_ref().map(|i| format!(" → {i}")).unwrap_or_default()));
                a.duration_ms = Some(*duration_ms);
                a.error = error.clone();
                if error.is_some() {
                    a.outcome = Outcome::Failed;
                }
                self.log(vec![a]);
            }
            on_event(e);
        };
        let report = atlas_ai::run(provider.as_ref(), &host, &task, &Budget::default(), cancel, &mut observe).await;
        let mut done = entry("answer", format!("Finished: {}", stop_text(&report)));
        done.duration_ms = Some(report.steps.iter().map(|s| s.duration_ms).sum());
        done.count = Some(report.evidence.len() as u64);
        if let StopReason::Failed(e) = &report.stop_reason {
            done.outcome = Outcome::Failed;
            done.error = Some(e.to_string());
        }
        self.log(vec![done]);
        let answer = Answer { id: run_id.clone(), question, model: format!("{}/{model}", info.id), processing: info.processing, report };
        let mut kept = self.0.answers.lock().expect("answer lock");
        kept.push_back((caller.identity.clone(), answer.clone()));
        if kept.len() > KEPT_ANSWERS {
            kept.pop_front();
        }
        Ok(answer)
    }

    /// Keeps an answer as a card, marked as a model's explanation, with the evidence it used. Only
    /// answers this installation gave to the same person can be pinned.
    pub fn pin_answer(&self, viewer: &Viewer, board: &str, answer_id: &str, at: [f64; 2], actor: &str) -> Result<atlas_domain::BoardNode> {
        use atlas_domain::*;
        self.0.db.board(board)?;
        let found =
            self.0.answers.lock().expect("answer lock").iter().find(|(owner, a)| a.id == answer_id && *owner == viewer.identity).cloned();
        let (_, a) = found.ok_or_else(|| AtlasError::NotFound("this answer (answers are kept until the next restart)".into()))?;
        let report = &a.report;
        let now = self.now();
        let node = BoardNode {
            id: new_id("card"),
            board_id: board.to_owned(),
            node_type: NodeType::Finding,
            class: EvidenceClass::ModelExplanation,
            title: a.question.chars().take(200).collect(),
            body: report.answer.clone(),
            x: at[0],
            y: at[1],
            width: None,
            height: None,
            parent_id: None,
            record_id: None,
            record_revision: None,
            record: None,
            source_id: None,
            derived_from: evidence_sources(report),
            data: json!({"model": a.model, "verdict": report.verification.verdict, "evidence": report.evidence.iter().map(|e| json!({"id": e.id, "tool": e.tool, "args": e.args, "sources": e.sources})).collect::<Vec<_>>()}),
            created_by: format!("agent:{}", a.model),
            created_at: now,
            updated_at: now,
        };
        if self.card_for(viewer, &node).is_none() {
            return Err(AtlasError::Forbidden("this answer repeats a source you have no access to any more".into()));
        }
        self.0.db.put_board_items(std::slice::from_ref(&node), &[], now)?;
        self.log_derived(board, actor, "pin_answer", format!("Answer to “{}” added", node.title), &node.derived_from);
        Ok(node)
    }
}

/// A model never sees more than the person asking, and less if it runs elsewhere.
pub(crate) fn narrowed(caller: &Viewer, processing: Processing) -> Viewer {
    let local = processing == Processing::Local;
    let v = caller.passing_to(if local { Audience::LocalAi } else { Audience::ExternalAi });
    Viewer { boards: caller.boards && local, missions: false, ..v }
}

/// The sources a model was shown something of, and may repeat in its answer.
pub(crate) fn evidence_sources(r: &RunReport) -> Vec<String> {
    let ids: std::collections::BTreeSet<_> = r.evidence.iter().flat_map(|e| &e.sources).map(|s| s.source_id.clone()).collect();
    ids.into_iter().collect()
}

pub(crate) fn stop_text(r: &RunReport) -> String {
    let verdict = serde_json::to_value(r.verification.verdict).unwrap_or(Value::Null);
    let reason = serde_json::to_value(&r.stop_reason).ok().and_then(|v| v["reason"].as_str().map(str::to_owned)).unwrap_or_default();
    format!("{}, check: {}", reason.replace('_', " "), verdict.as_str().unwrap_or_default().replace('_', " "))
}
