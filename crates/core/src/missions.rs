//! Research missions that run for days and survive restarts.
//!
//! A mission works in cycles. Each cycle is a fixed sequence of small steps, one per specialised
//! agent. A finished step is stored under `mission/cycle/key` and never repeated; a step that was
//! interrupted runs again under the same key and overwrites the same cards and findings. Limits
//! are checked before anything is spent, and no step can raise them.

use crate::boards::edge;
use crate::forecasts::predicts;
use crate::read::EVERY_FIELD;
use crate::{Atlas, AtlasError, Caller, Permission, RecordFilter, Result, Viewer, ai, checked_text, new_id};
use atlas_ai::{Budget, CancellationToken, StopReason, Task, Verdict};
use atlas_connector_sentinel2::ID as SENTINEL;
use atlas_domain::*;
use atlas_forecast::ChangeClass;
use atlas_storage::PointQuery;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fmt::Write;

const PARALLEL_MISSIONS: usize = 2;
/// Kinds of records a mission looks for in its area.
const AREA_KINDS: [&str; 3] = [kinds::EARTHQUAKE, kinds::NATURAL_EVENT, "public_alert"];
const BILLABLE: &str = "missions use only models that are free of charge";
const MAX_DAYS: i64 = 31;
const MIN_INTERVAL_SECS: u64 = 60;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MissionDraft {
    pub title: String,
    #[serde(default)]
    pub objective: String,
    /// The measured series to follow.
    #[serde(default)]
    pub series_id: Option<String>,
    /// Events and satellite scenes in this area are taken into account.
    #[serde(default)]
    pub area: Option<BBox>,
    /// `null` starts at once.
    #[serde(default)]
    pub starts_at: Option<Timestamp>,
    #[serde(default = "three_days")]
    pub duration_hours: u32,
    #[serde(default = "hourly")]
    pub interval_secs: u64,
    #[serde(default)]
    pub source_ids: Vec<String>,
    #[serde(default)]
    pub allow_research: bool,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub budget: MissionBudget,
}

fn three_days() -> u32 {
    72
}

fn hourly() -> u64 {
    3600
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct MissionView {
    pub mission: Mission,
    /// Newest first.
    pub steps: Vec<MissionStep>,
    pub findings: Vec<Finding>,
    /// It is the reader's own mission, but its results repeat a source they may not see any more.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_shared: bool,
}

/// What a step came to.
enum Outcome {
    Done(Value),
    /// Not carried out, and why.
    Skipped(String),
}

/// Why a cycle ended early.
enum Halt {
    /// Paused, cancelled or finished by someone else.
    Stopped,
    Failed(AtlasError),
}

impl From<AtlasError> for Halt {
    fn from(e: AtlasError) -> Self {
        Halt::Failed(e)
    }
}

impl From<atlas_storage::StorageError> for Halt {
    fn from(e: atlas_storage::StorageError) -> Self {
        Halt::Failed(e.into())
    }
}

impl Atlas {
    pub fn missions(&self, viewer: &Viewer) -> Result<Vec<Mission>> {
        let own = |m: Mission| if self.may_see_mission(viewer, &m) { Some(m) } else { owns(viewer, &m).then(|| without_results(m)) };
        Ok(self.0.db.missions()?.into_iter().filter_map(own).collect())
    }

    /// The steps and findings of a mission repeat what it read, so whoever sees them has to have
    /// access to all of it.
    fn may_see_mission(&self, viewer: &Viewer, m: &Mission) -> bool {
        viewer.is_operator() || viewer.missions && m.read_from.iter().all(|s| self.may_see_field(viewer, s, EVERY_FIELD))
    }

    /// Whoever started a mission can always see how it stands, but only with the right to its
    /// sources what it found out.
    fn shown_to(&self, viewer: &Viewer, m: Mission) -> Mission {
        if self.may_see_mission(viewer, &m) { m } else { without_results(m) }
    }

    fn open_mission(&self, viewer: &Viewer, id: &str) -> Result<Mission> {
        let m = self.0.db.mission(id)?;
        if self.may_see_mission(viewer, &m) {
            Ok(m)
        } else if owns(viewer, &m) {
            // Whoever started it can always see how it stands, and stop it.
            Ok(without_results(m))
        } else {
            Err(AtlasError::Forbidden("this mission used sources you have no access to".into()))
        }
    }

    /// Sources of the followed series and of the official forecasts for it.
    fn followed_sources(&self, viewer: &Viewer, series_id: Option<&str>) -> Result<Vec<String>> {
        let Some(id) = series_id else { return Ok(vec![]) };
        let s = self.0.db.series(id)?;
        self.check(viewer, &s.source_id)?;
        let mut all = BTreeSet::from([s.source_id.clone()]);
        all.extend(self.list_series(viewer)?.into_iter().filter(|f| predicts(f, &s)).map(|f| f.source_id));
        Ok(all.into_iter().collect())
    }

    /// The rights a mission has now: those of whoever started it, limited to the chosen sources.
    fn mission_rights(&self, m: &Mission) -> Result<(Caller, Viewer)> {
        let caller = self.caller_of(&m.owner)?;
        caller.require(Permission::MissionsWrite)?;
        let mut viewer = Viewer { boards: true, ..caller.viewer() };
        if !m.source_ids.is_empty() {
            let mut chosen = m.source_ids.clone();
            chosen.extend(self.followed_sources(&viewer, m.series_id.as_deref())?);
            chosen.retain(|s| self.may_see(&viewer, s));
            viewer.source_ids = Some(chosen);
        }
        Ok((caller, viewer))
    }

    /// Everything a cycle of this mission can come across.
    fn sources_in_reach(&self, m: &Mission, viewer: &Viewer) -> Result<Vec<String>> {
        let mut all: BTreeSet<String> = self.followed_sources(viewer, m.series_id.as_deref())?.into_iter().collect();
        all.extend(self.grids(viewer)?.into_iter().map(|g| g.source_id));
        if m.area.is_some() {
            let seen = |k: &String| AREA_KINDS.contains(&k.as_str()) || k == kinds::SATELLITE_SCENE;
            all.extend(self.sources(viewer)?.into_iter().filter(|s| s.descriptor.kinds.iter().any(seen)).map(|s| s.descriptor.id));
        }
        Ok(all.into_iter().collect())
    }

    pub fn mission(&self, viewer: &Viewer, id: &str) -> Result<MissionView> {
        let mission = self.open_mission(viewer, id)?;
        if !self.may_see_mission(viewer, &mission) {
            return Ok(MissionView { mission, steps: vec![], findings: vec![], not_shared: true });
        }
        let mut steps = self.0.db.steps(id)?;
        steps.reverse();
        steps.truncate(200);
        let mut findings = self.0.db.findings(id)?;
        findings.reverse();
        Ok(MissionView { mission, steps, findings, not_shared: false })
    }

    pub fn create_mission(&self, d: MissionDraft, caller: &Caller) -> Result<Mission> {
        let (now, actor, viewer) = (self.now(), caller.name(), caller.viewer());
        let actor = actor.as_str();
        let title = checked_text("the title", &d.title, 160)?;
        if d.budget.external_cost_cents > 0 {
            return Err(AtlasError::Invalid("missions cannot spend money; the external budget must be 0".into()));
        }
        if d.interval_secs < MIN_INTERVAL_SECS {
            return Err(AtlasError::Invalid(format!("a cycle takes at least {MIN_INTERVAL_SECS} seconds")));
        }
        if d.duration_hours == 0 || i64::from(d.duration_hours) > MAX_DAYS * 24 {
            return Err(AtlasError::Invalid(format!("a mission lasts between one hour and {MAX_DAYS} days")));
        }
        if d.series_id.is_none() && d.area.is_none() {
            return Err(AtlasError::Invalid("choose a measured series or an area to observe".into()));
        }
        if let Some(s) = &d.series_id
            && self.0.db.series(s)?.kind != SeriesKind::Observation
        {
            return Err(AtlasError::Invalid("a mission follows measurements, not a forecast".into()));
        }
        self.followed_sources(&viewer, d.series_id.as_deref())?;
        for s in &d.source_ids {
            self.check(&viewer, s)?;
        }
        if let Some(m) = &d.model {
            caller.require(Permission::UseAi)?;
            if self.resolve_model(Some(m))?.0.info().billable {
                return Err(AtlasError::Invalid(BILLABLE.into()));
            }
        }
        let starts_at = d.starts_at.unwrap_or(now).max(now);
        if starts_at - now > Duration::days(366) {
            return Err(AtlasError::Invalid("a mission starts within a year".into()));
        }
        let board = self.create_board(&title, &d.objective, actor)?;
        let m = Mission {
            id: new_id("mission"),
            owner: caller.owner(),
            read_from: vec![],
            title,
            objective: d.objective.chars().take(4000).collect(),
            series_id: d.series_id,
            area: d.area,
            starts_at,
            ends_at: starts_at + Duration::hours(i64::from(d.duration_hours)),
            interval_secs: d.interval_secs,
            source_ids: d.source_ids,
            allow_research: d.allow_research,
            model: d.model,
            budget: d.budget,
            used: BudgetUsed::default(),
            state: MissionState::Queued,
            state_reason: None,
            board_id: board.id,
            cycle: 0,
            next_run_at: Some(starts_at),
            checkpoint: Value::Null,
            created_at: now,
            updated_at: now,
        };
        let read_from = self.sources_in_reach(&m, &self.mission_rights(&m)?.1)?;
        let m = Mission { read_from, ..m };
        self.0.db.create_mission(&m)?;
        self.log_mission(
            &m,
            actor,
            "create",
            format!(
                "Mission “{}” starts {} and ends {}",
                m.title,
                m.starts_at.format("%Y-%m-%d %H:%M UTC"),
                m.ends_at.format("%Y-%m-%d %H:%M UTC")
            ),
        );
        Ok(m)
    }

    fn set_mission_state(&self, id: &str, state: MissionState, reason: Option<&str>, actor: &str) -> Result<Mission> {
        let now = self.now();
        let m = self.0.db.update_mission(id, |m| {
            m.state = state;
            m.state_reason = reason.map(str::to_owned);
            m.updated_at = now;
            m.next_run_at = match state {
                MissionState::Waiting => Some(now.max(m.starts_at)),
                s if s.is_final() || s == MissionState::Paused => None,
                _ => m.next_run_at,
            };
        })?;
        let word = serde_json::to_value(state).ok().and_then(|v| v.as_str().map(str::to_lowercase)).unwrap_or_default();
        let why = reason.map(|r| format!(": {r}")).unwrap_or_default();
        self.log_mission(&m, actor, "state", format!("“{}” is {word}{why}", m.title));
        Ok(m)
    }

    fn interrupt(&self, id: &str) {
        if let Some(t) = self.0.running.lock().expect("mission lock").get(id) {
            t.cancel();
        }
    }

    pub fn pause_mission(&self, viewer: &Viewer, id: &str, actor: &str) -> Result<Mission> {
        self.open_mission(viewer, id)?;
        let m = self.set_mission_state(id, MissionState::Paused, None, actor)?;
        self.interrupt(id);
        Ok(self.shown_to(viewer, m))
    }

    pub fn resume_mission(&self, viewer: &Viewer, id: &str, actor: &str) -> Result<Mission> {
        if !matches!(self.open_mission(viewer, id)?.state, MissionState::Paused | MissionState::Blocked) {
            return Err(AtlasError::Conflict("only a paused or blocked mission can be resumed".into()));
        }
        Ok(self.shown_to(viewer, self.set_mission_state(id, MissionState::Waiting, None, actor)?))
    }

    /// Final. The database refuses every later change of a cancelled mission.
    pub fn cancel_mission(&self, viewer: &Viewer, id: &str, actor: &str) -> Result<Mission> {
        self.open_mission(viewer, id)?;
        let m = self.set_mission_state(id, MissionState::Cancelled, None, actor)?;
        self.interrupt(id);
        Ok(self.shown_to(viewer, m))
    }

    /// After a crash or shutdown: marks what was under way, and lets the same cycle run again.
    pub(crate) fn recover_missions(&self) -> Result<()> {
        for m in self.0.db.missions()?.into_iter().filter(|m| m.state == MissionState::Running) {
            let mut interrupted = 0;
            for mut s in self.0.db.steps(&m.id)?.into_iter().filter(|s| s.status == StepStatus::Running) {
                s.status = StepStatus::Interrupted;
                s.finished_at = Some(self.now());
                self.0.db.put_step(&s)?;
                interrupted += 1;
            }
            self.set_mission_state(
                &m.id,
                MissionState::Waiting,
                Some(&format!("continues after a restart, {interrupted} step(s) are repeated")),
                "orchestrator",
            )?;
        }
        Ok(())
    }

    fn log_mission(&self, m: &Mission, actor: &str, operation: &str, message: String) {
        self.log_derived(&m.id, actor, operation, message, &m.read_from);
    }

    /// Missions whose turn it is, those that wait longest first, and how many may run at once.
    async fn due_missions(&self) -> (Vec<Mission>, usize) {
        let now = self.now();
        let due = self.blocking(move |a| {
            let open = |m: &Mission| matches!(m.state, MissionState::Queued | MissionState::Waiting | MissionState::Blocked);
            let mut due: Vec<_> = a.0.db.missions()?.into_iter().filter(|m| open(m) && m.next_run_at.is_some_and(|t| t <= now)).collect();
            due.sort_by_key(|m| m.next_run_at);
            let first = due.first().and_then(|m| m.next_run_at);
            let room = first.map_or(Ok(0), |first| a.room_for_missions(PARALLEL_MISSIONS, now - first))?;
            Ok((due, room))
        });
        due.await.unwrap_or_else(|e| {
            tracing::error!("missions: {e}");
            (vec![], 0)
        })
    }

    /// Runs everything that is due and waits for it.
    pub(crate) async fn run_due_missions(&self) {
        use futures_util::StreamExt;
        let (due, room) = self.due_missions().await;
        // Whoever has to wait keeps the planned time and is asked again a moment later.
        let take = if room == 0 { 0 } else { due.len() };
        futures_util::stream::iter(due.into_iter().take(take)).for_each_concurrent(room.max(1), |m| self.run_mission(m)).await;
    }

    /// Starts as many missions as there is room for and does not wait for them, so that a slow
    /// model in one of them holds up nobody else.
    pub(crate) async fn start_due_missions(&self) {
        let (due, room) = self.due_missions().await;
        let running: BTreeSet<String> = self.0.running.lock().expect("mission lock").keys().cloned().collect();
        for m in due.into_iter().filter(|m| !running.contains(&m.id)).take(room.saturating_sub(running.len())) {
            let atlas = self.clone();
            tokio::spawn(async move { atlas.run_mission(m).await });
        }
    }

    async fn run_mission(&self, m: Mission) {
        let token = CancellationToken::new();
        if self.0.running.lock().expect("mission lock").insert(m.id.clone(), token.clone()).is_some() {
            return;
        }
        let id = m.id.clone();
        match self.cycle(m, &token).await {
            Ok(()) | Err(Halt::Stopped) => {}
            // A cycle that fails is reported and the next one tries again. Only the operator or the
            // end date ends a mission.
            Err(Halt::Failed(e)) => {
                let now = self.now();
                let blocked = self.0.db.update_mission(&id, |m| {
                    let over = now >= m.ends_at;
                    m.state = if over { MissionState::Failed } else { MissionState::Blocked };
                    m.state_reason = Some(e.to_string());
                    m.next_run_at = (!over).then(|| next_slot(m, now));
                });
                if let Ok(m) = blocked {
                    let (operation, how) = if m.state == MissionState::Failed {
                        ("failed", "ended without its last cycle")
                    } else {
                        ("blocked", "cannot continue")
                    };
                    self.log_mission(&m, "orchestrator", operation, format!("“{}” {how}: {e}", m.title));
                }
            }
        }
        self.0.running.lock().expect("mission lock").remove(&id);
    }

    /// Runs one step unless it is done already.
    async fn step<F: Future<Output = Result<Outcome>>>(
        &self,
        m: &Mission,
        key: &str,
        role: &str,
        title: &str,
        work: F,
    ) -> Result<Option<Value>, Halt> {
        if self.0.db.mission(&m.id)?.state != MissionState::Running {
            return Err(Halt::Stopped);
        }
        if let Some(s) = self.0.db.step(&m.id, m.cycle, key)?
            && matches!(s.status, StepStatus::Done | StepStatus::Skipped)
        {
            return Ok((s.status == StepStatus::Done).then_some(s.output));
        }
        let started = std::time::Instant::now();
        let mut s = MissionStep {
            mission_id: m.id.clone(),
            cycle: m.cycle,
            key: key.to_owned(),
            role: role.to_owned(),
            title: title.to_owned(),
            status: StepStatus::Running,
            output: Value::Null,
            error: None,
            started_at: self.now(),
            finished_at: None,
        };
        self.0.db.put_step(&s)?;
        let result = work.await;
        // Whatever a step found out after a cancellation is not written down any more.
        if self.0.db.mission(&m.id)?.state != MissionState::Running {
            s.status = StepStatus::Interrupted;
            s.finished_at = Some(self.now());
            self.0.db.put_step(&s)?;
            return Err(Halt::Stopped);
        }
        let mut a = Activity::new(Stream::Agent, &format!("agent:{role}"), key, title.to_owned(), self.now());
        a.project_id = Some(m.id.clone());
        a.derived_from = m.read_from.clone();
        a.duration_ms = Some(started.elapsed().as_millis() as u64);
        let output = match result {
            Ok(Outcome::Done(v)) => {
                s.status = StepStatus::Done;
                s.output = v.clone();
                Some(v)
            }
            Ok(Outcome::Skipped(why)) => {
                s.status = StepStatus::Skipped;
                a.outcome = atlas_domain::Outcome::Skipped;
                a.message = format!("{title}: skipped, {why}");
                s.error = Some(why);
                None
            }
            Err(e) => {
                s.status = StepStatus::Failed;
                a.outcome = atlas_domain::Outcome::Failed;
                a.error = Some(e.to_string());
                s.error = a.error.clone();
                None
            }
        };
        s.finished_at = Some(self.now());
        self.0.db.put_step(&s)?;
        self.log(vec![a]);
        Ok(output)
    }

    /// Reserves part of the budget before it is used. What a crashed step reserved stays spent.
    fn spend(&self, id: &str, change: impl Fn(&mut BudgetUsed)) -> Result<bool> {
        let mut within = false;
        self.0.db.update_mission(id, |m| {
            let mut next = m.used.clone();
            change(&mut next);
            let b = &m.budget;
            within = next.searches <= b.searches
                && next.documents <= b.documents
                && next.image_previews <= b.image_previews
                && next.model_calls <= b.model_calls;
            if within {
                m.used = next;
            }
        })?;
        Ok(within)
    }

    async fn cycle(&self, m: Mission, token: &CancellationToken) -> Result<(), Halt> {
        let now = self.now();
        // A cycle that was interrupted keeps its number, so its finished steps are found again.
        let repeats = self.0.db.steps(&m.id)?.iter().any(|s| s.cycle == m.cycle && s.key == "plan") && !self.is_reported(&m)?;
        let last = now >= m.ends_at;
        // Since it was put on the list, somebody may have paused it, or it may have had its turn.
        let mut started = false;
        let m = self
            .0
            .db
            .update_mission(&m.id, |m| {
                let open = matches!(m.state, MissionState::Queued | MissionState::Waiting | MissionState::Blocked);
                started = open && m.next_run_at.is_some_and(|t| t <= now);
                if !started {
                    return;
                }
                m.cycle += u32::from(!repeats);
                m.state = MissionState::Running;
                m.state_reason = None;
                m.updated_at = now;
            })
            .map_err(|_| Halt::Stopped)?;
        if !started {
            return Err(Halt::Stopped);
        }
        // Looked up again every time: an account may have lost rights, a key may have ended.
        let (owner, viewer) = self.mission_rights(&m)?;
        let m = self.remember_sources(&m, &self.sources_in_reach(&m, &viewer)?)?;

        let plan = async { Ok(Outcome::Done(self.plan(&m, last))) };
        self.step(&m, "plan", "orchestrator", "Planned the cycle", plan).await?;

        let collected = self.step(&m, "collect", "data", "Collected new observations", async { self.collect(&m, &viewer) }).await?;
        let Some(data) = collected else {
            return Err(Halt::Failed(AtlasError::Unavailable("the observations could not be read".into())));
        };
        let unchanged = m.checkpoint["fingerprint"] == data["fingerprint"];
        if unchanged && !last {
            // Nothing new means nothing to think about: no model, no download, no card.
            self.step(&m, "report", "report", "Compared with the previous cycle", async {
                Ok(Outcome::Skipped("nothing has changed".into()))
            })
            .await?;
            return self.finish_cycle(&m, m.checkpoint.clone(), last);
        }

        let series =
            self.step(&m, "time_series", "time_series", "Assessed the latest change", async { self.assess_change(&m, &viewer) }).await?;
        let places = self
            .step(&m, "geospatial", "geospatial", "Looked at events and weather nearby", async { self.assess_surroundings(&m, &viewer) })
            .await?;
        let forecast = self
            .step(&m, "forecast", "forecast", "Compared forecasts with measurements", async { self.assess_forecast(&m, &viewer) })
            .await?;
        let image = self.step(&m, "image", "image", "Compared satellite scenes", self.assess_images(&m, &viewer)).await?;
        let surprise = async { self.ask_further(&m, &viewer, &data, &forecast, &places) };
        let question = self.step(&m, "question", "question", "Asked what the difference could mean", surprise).await?;
        let look_up = self.look_up(&m, question.is_some());
        let research = self.step(&m, "web_research", "web_research", "Searched reference works", look_up).await?;
        let parts = json!({"data": data, "time_series": series, "geospatial": places, "forecast": forecast, "image": image, "question": question, "web_research": research});
        let checked = self
            .step(&m, "verification", "verification", "Recalculated every value from the stored data", async {
                self.verify(&m, &viewer, &parts)
            })
            .await?;
        let notable = is_notable(&parts) || m.cycle == 1 || last;
        let model = self
            .step(&m, "model", "analysis", "Asked the selected model for an explanation", self.explain(&m, &owner, &viewer, notable, token))
            .await?;
        let summary = json!({"parts": parts, "checked": checked, "model": model, "notable": notable});
        self.step(&m, "graph", "graph", "Updated the research board", async { self.draw(&m, &viewer, &summary) }).await?;
        self.step(&m, "report", "report", "Wrote the findings of this cycle", async { self.report(&m, &viewer, &summary, last) }).await?;

        let checkpoint = json!({"fingerprint": data["fingerprint"], "latest": data["latest"], "forecast": parts["forecast"]["next"], "events": data["events"], "scene": parts["image"]["scene_b"]});
        self.finish_cycle(&m, checkpoint, last)
    }

    fn remember_sources(&self, m: &Mission, more: &[String]) -> Result<Mission> {
        Ok(self.0.db.update_mission(&m.id, |m| {
            let all: BTreeSet<String> = m.read_from.drain(..).chain(more.iter().cloned()).collect();
            m.read_from = all.into_iter().collect();
        })?)
    }

    fn is_reported(&self, m: &Mission) -> Result<bool> {
        Ok(self
            .0
            .db
            .step(&m.id, m.cycle, "report")?
            .is_some_and(|s| matches!(s.status, StepStatus::Done | StepStatus::Skipped | StepStatus::Failed)))
    }

    fn finish_cycle(&self, m: &Mission, checkpoint: Value, last: bool) -> Result<(), Halt> {
        let now = self.now();
        let mut missed = 0;
        let m = self
            .0
            .db
            .update_mission(&m.id, |m| {
                m.checkpoint = checkpoint;
                m.updated_at = now;
                // Somebody may have paused it while the last step was being written.
                if m.state != MissionState::Running {
                } else if last {
                    m.state = MissionState::Completed;
                    m.next_run_at = None;
                } else {
                    m.state = MissionState::Waiting;
                    let next = next_slot(m, now);
                    if let Some(planned) = m.next_run_at {
                        missed = ((next - planned).num_seconds() / m.interval_secs as i64 - 1).max(0);
                    }
                    m.next_run_at = Some(next);
                }
            })
            .map_err(|_| Halt::Stopped)?;
        if missed > 0 {
            self.log_mission(&m, "orchestrator", "missed", format!("{missed} cycle(s) did not run while the application was not running"));
        }
        if m.state == MissionState::Completed {
            self.log_mission(&m, "orchestrator", "completed", format!("“{}” is completed after {} cycles", m.title, m.cycle));
        }
        Ok(())
    }

    fn plan(&self, m: &Mission, last: bool) -> Value {
        let mut agents = vec!["data"];
        if m.series_id.is_some() {
            agents.extend(["time_series", "forecast", "question"]);
        }
        agents.push("geospatial");
        if m.area.is_some() {
            agents.push("image");
        }
        if m.allow_research {
            agents.push("web_research");
        }
        agents.push("verification");
        if m.model.is_some() {
            agents.push("analysis");
        }
        agents.extend(["graph", "report"]);
        json!({"cycle": m.cycle, "final": last, "agents": agents, "network": !self.0.network.is_offline(), "budget_left": {
            "searches": m.budget.searches.saturating_sub(m.used.searches), "documents": m.budget.documents.saturating_sub(m.used.documents),
            "image_previews": m.budget.image_previews.saturating_sub(m.used.image_previews), "model_calls": m.budget.model_calls.saturating_sub(m.used.model_calls)}})
    }

    fn area_filter(m: &Mission, now: Timestamp) -> Option<RecordFilter> {
        let kinds = AREA_KINDS.map(str::to_owned).to_vec();
        m.area.map(|a| RecordFilter {
            bbox: Some(a),
            kinds,
            from: Some(m.starts_at - Duration::days(1)),
            to: Some(now),
            limit: Some(100),
            ..Default::default()
        })
    }

    fn collect(&self, m: &Mission, viewer: &Viewer) -> Result<Outcome> {
        let now = self.now();
        let mut out = json!({"at": now});
        if let Some(s) = &m.series_id {
            let v =
                self.series(viewer, s, &PointQuery { from: Some(m.starts_at - Duration::days(1)), to: Some(now), ..Default::default() })?;
            let status = self.status(&self.descriptor(&v.series.source_id)?)?;
            out["series"] = json!({"id": s, "place": v.series.place, "metric": v.series.metric, "unit": v.series.unit, "values": v.points.len(), "source_state": status.state});
            out["latest"] = json!(v.points.last());
        }
        if let Some(f) = Self::area_filter(m, now) {
            let list = self.records(viewer, &f)?;
            out["events"] = list.items.iter().map(|r| json!(format!("{}#{}", r.record.id, r.revision))).collect();
        }
        if let Some(a) = m.area {
            out["scenes"] = json!(self.scene_pair(viewer, a)?.map(|(a, b)| [a.record.id, b.record.id]));
        }
        out["fingerprint"] = json!([out["latest"], out["events"], out["scenes"]]);
        Ok(Outcome::Done(out))
    }

    fn assess_change(&self, m: &Mission, viewer: &Viewer) -> Result<Outcome> {
        let Some(s) = &m.series_id else { return Ok(Outcome::Skipped("the mission follows no series".into())) };
        let q = PointQuery { from: Some(self.now() - Duration::days(60)), to: Some(self.now()), ..Default::default() };
        let v = self.series(viewer, s, &q)?;
        match atlas_forecast::detect_change(&v.points, Duration::hours(24), &v.series.unit) {
            Ok(c) => Ok(Outcome::Done(serde_json::to_value(c).map_err(|e| AtlasError::Internal(e.to_string()))?)),
            Err(e) => Ok(Outcome::Skipped(e.to_string())),
        }
    }

    fn assess_surroundings(&self, m: &Mission, viewer: &Viewer) -> Result<Outcome> {
        let position = match (&m.series_id, m.area) {
            (Some(s), _) => {
                let s = self.0.db.series(s)?;
                s.lon.zip(s.lat).map(|(x, y)| [x, y])
            }
            (None, Some(a)) => Some(a.center()),
            _ => None,
        };
        let known: Vec<String> =
            m.checkpoint["events"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        let mut events = Vec::new();
        if let Some(f) = Self::area_filter(m, self.now()) {
            for r in self.records(viewer, &f)?.items {
                if known.contains(&format!("{}#{}", r.record.id, r.revision)) {
                    continue;
                }
                let d = position.zip(r.record.geometry.as_ref()).map(|(p, g)| (haversine_km(p, g.center()) * 10.0).round() / 10.0);
                events.push(json!({"record_id": r.record.id, "revision": r.revision, "title": r.record.title, "time": r.record.event_time, "value": r.record.value, "distance_km": d}));
            }
        }
        let weather = position.map(|p| self.weather_at(viewer, p, None)).transpose()?.unwrap_or_default();
        Ok(Outcome::Done(json!({"new_events": events, "weather": weather})))
    }

    fn assess_forecast(&self, m: &Mission, viewer: &Viewer) -> Result<Outcome> {
        let Some(s) = &m.series_id else { return Ok(Outcome::Skipped("the mission follows no series".into())) };
        let f = self.forecast(viewer, s, 24, None)?;
        let latest = f.observed.points.last().copied();
        // Was today's value inside the range that was predicted in the previous cycle?
        let previous: Option<Point> = serde_json::from_value(m.checkpoint["forecast"].clone()).ok();
        let mae = f.local.as_ref().map_or(0.0, |l| l.performance.overall.mae);
        let compared = previous.zip(latest).filter(|(p, l)| (l.at - p.at).abs() <= Duration::minutes(90));
        // One value in five lies outside an 80 % range, which is as it should be. Only what is a
        // whole range further away is a surprise.
        let outside = compared.and_then(|(p, l)| {
            let (low, high) = (p.p10?, p.p90?);
            let far = (high - low).max(3.0 * mae);
            Some((l.value < low || l.value > high, l.value < low - far || l.value > high + far))
        });
        let due = self.now() + Duration::seconds(m.interval_secs as i64);
        let next = f.local.as_ref().and_then(|l| l.points.iter().min_by_key(|p| (p.at - due).abs()).copied());
        let day = |points: &[Point]| points.iter().filter(|p| p.at <= self.now() + Duration::hours(24)).max_by_key(|p| p.at).copied();
        let official = f.official.first();
        if f.local.is_none() && official.is_none() {
            return Ok(Outcome::Skipped(f.local_unavailable.unwrap_or_else(|| "no forecast is available".into())));
        }
        Ok(Outcome::Done(json!({
            "next": next,
            "previous": previous,
            "outside_previous_range": outside.map(|o| o.0),
            "unexpected": outside.map(|o| o.1),
            "local_in_24h": f.local.as_ref().and_then(|l| day(&l.points)),
            "local_model": f.local.as_ref().map(|l| &l.model),
            "local_mae": f.local.as_ref().map(|l| l.performance.overall.mae),
            "official_in_24h": official.and_then(|o| day(&o.points)),
            "official_issued": official.and_then(|o| o.points.first()).and_then(|p| p.issued),
            "official_mae": official.and_then(|o| o.evaluation.scores.as_ref()).map(|s| s.overall.mae),
        })))
    }

    async fn assess_images(&self, m: &Mission, viewer: &Viewer) -> Result<Outcome> {
        let Some(area) = m.area else { return Ok(Outcome::Skipped("the mission has no area".into())) };
        let Some((a, b)) = self.scene_pair(viewer, area)? else {
            return Ok(Outcome::Skipped("no pair of clear scenes is stored for the area".into()));
        };
        if m.checkpoint["scene"] == json!(b.record.source_key) {
            return Ok(Outcome::Skipped("there is no newer scene".into()));
        }
        if self.0.network.is_offline() {
            return Ok(Outcome::Skipped("network use is switched off".into()));
        }
        if m.used.download_bytes >= m.budget.download_bytes {
            return Ok(Outcome::Skipped("the download budget is used up".into()));
        }
        if !self.spend(&m.id, |u| u.image_previews += 2)? {
            return Ok(Outcome::Skipped("the image budget is used up".into()));
        }
        let (c, bytes) = self.measured_water_change(viewer, &a.record.id, &b.record.id, Some(area)).await?;
        self.0.db.update_mission(&m.id, |m| m.used.download_bytes += bytes)?;
        let mut v = serde_json::to_value(&c).map_err(|e| AtlasError::Internal(e.to_string()))?;
        v.as_object_mut().map(|o| o.remove("raster"));
        v["records"] = json!([a.record.id, b.record.id]);
        Ok(Outcome::Done(v))
    }

    /// A measurement outside the predicted range raises a question of its own. What was looked at
    /// and what stays open is written down; an answer is not invented.
    fn ask_further(&self, m: &Mission, viewer: &Viewer, data: &Value, forecast: &Option<Value>, places: &Option<Value>) -> Result<Outcome> {
        let (Some(s), Some(f)) = (&m.series_id, forecast.as_ref().filter(|f| f["unexpected"] == true)) else {
            return Ok(Outcome::Skipped("the measurements are as expected".into()));
        };
        let s = self.0.db.series(s)?;
        let (latest, previous) = (&data["latest"], &f["previous"]);
        let above = latest["value"].as_f64() > previous["p90"].as_f64();
        let mut looked_at = Vec::new();
        let events = places.as_ref().and_then(|p| p["new_events"].as_array()).map_or(0, Vec::len);
        if m.area.is_some() {
            looked_at.push(if events == 0 { "No new event in the area.".into() } else { format!("{events} new event(s) in the area.") });
        }
        let weather = places.as_ref().map(|p| &p["weather"]).and_then(Value::as_array);
        let rain = weather.into_iter().flatten().find(|w| w["metric"] == "precipitation_rate");
        if let Some(mm) = rain.and_then(|w| w["value"].as_f64()) {
            looked_at.push(format!("The weather model has {mm} mm/h of precipitation at the place itself."));
        }
        let mut sources = self.followed_sources(viewer, m.series_id.as_deref())?;
        sources.extend(rain.and_then(|w| w["source_id"].as_str()).map(str::to_owned));
        Ok(Outcome::Done(json!({
            "question": format!("Why was {} {} than expected?", s.place, if above { "higher" } else { "lower" }),
            "known": format!("Measured {} {} at {}, expected between {} and {}.", short(&latest["value"]), s.unit, spoken(&latest["at"]), short(&previous["p10"]), short(&previous["p90"])),
            "looked_at": looked_at,
            "open": if s.metric == "water_level" {
                "The reason is not known. Rain, melting snow or a lock further up, or a fault of the instrument would fit; none of it was checked here."
            } else {
                "The reason is not known. It can lie in nature, or be a fault of the instrument; neither was checked here."
            },
            "sources": sources,
        })))
    }

    async fn look_up(&self, m: &Mission, surprised: bool) -> Result<Outcome> {
        if !m.allow_research {
            return Ok(Outcome::Skipped("the mission may not use external services".into()));
        }
        // Background knowledge does not change from hour to hour.
        if m.cycle != 1 && !surprised {
            return Ok(Outcome::Skipped("the background was looked up in the first cycle".into()));
        }
        if self.0.network.is_offline() {
            return Ok(Outcome::Skipped("network use is switched off".into()));
        }
        let query = match &m.series_id {
            Some(s) => {
                let s = self.0.db.series(s)?;
                // The search words repeat the name of a place of this source.
                if !Viewer::new(Audience::ExternalAi).permits(&self.descriptor(&s.source_id)?.policy).is_ok() {
                    return Ok(Outcome::Skipped("the source does not allow that anything of it is sent elsewhere".into()));
                }
                if surprised { format!("{} {}", s.place, s.metric.replace('_', " ")) } else { s.place }
            }
            None => m.title.clone(),
        };
        if m.used.download_bytes >= m.budget.download_bytes {
            return Ok(Outcome::Skipped("the download budget is used up".into()));
        }
        let limit = 3u32.min(m.budget.documents.saturating_sub(m.used.documents));
        if limit == 0 || !self.spend(&m.id, |u| u.searches += 1)? {
            return Ok(Outcome::Skipped("the research budget is used up".into()));
        }
        let (documents, bytes) = self.search_references(&query, limit).await?;
        let n = documents.len() as u32;
        self.0.db.update_mission(&m.id, |m| {
            m.used.documents += n;
            m.used.download_bytes += bytes;
        })?;
        Ok(Outcome::Done(json!({"query": query, "documents": documents})))
    }

    /// Reads the stored values again and repeats the arithmetic. A difference is reported, not
    /// repaired.
    fn verify(&self, m: &Mission, viewer: &Viewer, parts: &Value) -> Result<Outcome> {
        let mut checks = Vec::new();
        let mut check = |what: String, ok: bool| checks.push(json!({"check": what, "ok": ok}));
        if let Some(s) = &m.series_id {
            let v = self.series(
                viewer,
                s,
                &PointQuery { from: Some(m.starts_at - Duration::days(60)), to: Some(self.now()), ..Default::default() },
            )?;
            let latest: Option<Point> = serde_json::from_value(parts["data"]["latest"].clone()).ok();
            if let Some(l) = latest {
                check(
                    format!("the value of {} is stored as reported", l.at.format("%Y-%m-%d %H:%M UTC")),
                    v.points.iter().any(|p| p.at == l.at && p.value == l.value),
                );
            }
            let c = &parts["time_series"];
            if let (Some(change), Some(at), Some(w), Some(value)) = (
                c["change"].as_f64(),
                c["at"].as_str().and_then(|t| t.parse::<Timestamp>().ok()),
                c["window_secs"].as_i64(),
                c["latest"].as_f64(),
            ) {
                let start = at - Duration::seconds(w);
                // Between two measurements the assessment interpolates, and there is nothing to compare.
                if let Some(b) = v.points.iter().find(|p| p.at == start) {
                    let rounding = 1e-6 * value.abs().max(b.value.abs()).max(1e-3);
                    check(format!("{value} − {} = {change}", b.value), (value - b.value - change).abs() <= rounding);
                }
            }
        }
        for e in parts["geospatial"]["new_events"].as_array().into_iter().flatten() {
            let id = e["record_id"].as_str().unwrap_or_default();
            check(format!("{id} is stored"), self.0.db.record(id).is_ok());
        }
        let i = &parts["image"];
        if let (Some(gained), Some(lost), Some(a), Some(b), Some(area)) = (
            i["gained_km2"].as_f64(),
            i["lost_km2"].as_f64(),
            i["water_fraction_a"].as_f64(),
            i["water_fraction_b"].as_f64(),
            i["compared_km2"].as_f64(),
        ) {
            // Two separate counts of the same pixels have to agree.
            check(
                format!("{gained:.2} km² gained − {lost:.2} km² lost fits the water in both scenes"),
                (gained - lost - (b - a) * area).abs() < 0.01 + area * 1e-6,
            );
        }
        // Where nothing was checked, nothing is verified.
        let ok = !checks.is_empty() && checks.iter().all(|c| c["ok"] == true);
        Ok(Outcome::Done(json!({"verified": ok, "checks": checks})))
    }

    async fn explain(&self, m: &Mission, owner: &Caller, viewer: &Viewer, notable: bool, token: &CancellationToken) -> Result<Outcome> {
        let Some(model) = &m.model else { return Ok(Outcome::Skipped("no model is selected".into())) };
        if !owner.may(Permission::UseAi) {
            return Ok(Outcome::Skipped("whoever started the mission may not use models any more".into()));
        }
        if !notable {
            return Ok(Outcome::Skipped("nothing notable to explain".into()));
        }
        let (provider, name) = self.resolve_model(Some(model))?;
        // The provider may have been declared billable since the mission was started.
        if provider.info().billable {
            return Ok(Outcome::Skipped(BILLABLE.into()));
        }
        // A model on this computer needs most of the memory there is.
        if provider.info().processing == atlas_ai::Processing::Local && self.load()?.pressure == crate::Pressure::LowMemory {
            return Ok(Outcome::Skipped("too little memory is free for a model".into()));
        }
        // Reserved only now, when nothing else keeps the model from being asked.
        let left = m.budget.model_calls.saturating_sub(self.0.db.mission(&m.id)?.used.model_calls).min(6);
        if left < 2 || !self.spend(&m.id, |u| u.model_calls += left)? {
            return Ok(Outcome::Skipped("the model budget is used up".into()));
        }
        let subject = match &m.series_id {
            Some(s) => {
                let s = self.0.db.series(s)?;
                format!("the {} at {} (series_id `{}`)", s.metric.replace('_', " "), s.place, s.id)
            }
            None => format!("the area of the mission “{}”", m.title),
        };
        let task = Task {
            question: format!(
                "Describe in at most four sentences how {subject} developed over the last 24 hours and what the forecasts say. Name what is uncertain."
            ),
            system_context: format!(
                "Current time: {}. Objective of the research: {}",
                self.now().format("%Y-%m-%d %H:%M UTC"),
                m.objective
            ),
            model: name,
            language: "English".into(),
        };
        let budget = Budget { max_model_calls: left, max_seconds: 900, ..Budget::default() };
        let host = self.tool_host(ai::narrowed(viewer, provider.info().processing));
        let r = atlas_ai::run(provider.as_ref(), &host, &task, &budget, token, &mut |_| {}).await;
        let made = r.steps.iter().filter(|s| s.kind == atlas_ai::StepKind::Model).count() as u32;
        // Gives back what was reserved and not used.
        let _ = self.0.db.update_mission(&m.id, |m| m.used.model_calls -= left.saturating_sub(made).min(m.used.model_calls));
        self.remember_sources(m, &ai::evidence_sources(&r))?;
        match &r.stop_reason {
            StopReason::Failed(e) => Err(AtlasError::Unavailable(e.to_string())),
            StopReason::Cancelled => Ok(Outcome::Skipped("cancelled".into())),
            _ if r.answer.trim().is_empty() => Err(AtlasError::Unavailable(format!("the model gave no answer ({})", ai::stop_text(&r)))),
            _ => Ok(Outcome::Done(
                json!({"text": r.answer, "verdict": r.verification.verdict, "supported": r.verification.verdict == Verdict::Supported,
                "model": model, "sources": ai::evidence_sources(&r), "tools": r.evidence.iter().map(|e| &e.tool).collect::<Vec<_>>(), "input_tokens": r.usage.input_tokens, "output_tokens": r.usage.output_tokens}),
            )),
        }
    }

    /// Cards have fixed ids per cycle, so a repeated step replaces its own cards.
    fn draw(&self, m: &Mission, viewer: &Viewer, s: &Value) -> Result<Outcome> {
        if s["notable"] != true {
            return Ok(Outcome::Skipped("nothing notable to add".into()));
        }
        let (now, parts) = (self.now(), &s["parts"]);
        // Every round has a row of its own: the measurement on top, what follows from it below.
        let cards = self.0.db.board(&m.board_id)?.nodes;
        let rounds: BTreeSet<&str> = cards.iter().filter_map(|n| n.id.strip_prefix(&m.id)?.strip_prefix('-')?.split('-').next()).collect();
        let row = rounds.iter().filter(|c| **c != m.cycle.to_string()).count() as f64;
        let top = row * 620.0;
        let card = |key: &str, node_type, class, title: String, body: String, [x, y]: [f64; 2], data: Value, role: &str| BoardNode {
            id: format!("{}-{}-{key}", m.id, m.cycle),
            board_id: m.board_id.clone(),
            node_type,
            class,
            title,
            body,
            x,
            y: top + y,
            width: None,
            height: None,
            parent_id: None,
            record_id: None,
            record_revision: None,
            record: None,
            source_id: None,
            derived_from: vec![],
            data,
            created_by: format!("agent:{role}"),
            created_at: now,
            updated_at: now,
        };
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let link = |from: &BoardNode, to: &BoardNode, relation, status, why: &str| BoardEdge {
            id: format!("{}>{}", from.id, to.id),
            ..edge(&m.board_id, &from.id, &to.id, relation, status, why.to_owned(), "agent:graph", now)
        };
        let latest = &parts["data"]["latest"];
        if let Some(v) = latest["value"].as_f64() {
            let info = &parts["data"]["series"];
            let unit = info["unit"].as_str().unwrap_or_default();
            let mut series = card(
                "series",
                NodeType::Measurement,
                EvidenceClass::Observation,
                format!("{}: {v} {unit}", info["place"].as_str().unwrap_or_default()),
                format!("Measured {}", spoken(&latest["at"])),
                [330.0, 0.0],
                json!({"series_id": m.series_id, "point": latest}),
                "data",
            );
            series.source_id = m.series_id.as_ref().and_then(|s| self.0.db.series(s).ok()).map(|s| s.source_id);
            if let Some(text) = parts["time_series"]["sentence"].as_str() {
                let c = card(
                    "change",
                    NodeType::Calculation,
                    EvidenceClass::Calculation,
                    "Change over 24 hours".into(),
                    text.to_owned(),
                    [0.0, 190.0],
                    parts["time_series"].clone(),
                    "time_series",
                );
                edges.push(link(&c, &series, Relation::CalculatedFrom, EvidenceStatus::Computed, "Computed from the stored measurements"));
                nodes.push(c);
            }
            if parts["forecast"].is_object() {
                let f = &parts["forecast"];
                let mut body = String::new();
                for (name, p, mae) in [
                    ("Official forecast", &f["official_in_24h"], &f["official_mae"]),
                    ("Local statistical forecast", &f["local_in_24h"], &f["local_mae"]),
                ] {
                    if let Some(v) = p["value"].as_f64() {
                        let _ = write!(body, "{name} for {}: {v:.1} {unit}", spoken(&p["at"]));
                        if let Some(e) = mae.as_f64() {
                            let _ = write!(body, " (mean error so far {e:.1} {unit})");
                        }
                        body.push('\n');
                    }
                }
                let c = card(
                    "forecast",
                    NodeType::Forecast,
                    EvidenceClass::Calculation,
                    "Next 24 hours".into(),
                    body,
                    [330.0, 190.0],
                    f.clone(),
                    "forecast",
                );
                let contradicts = f["unexpected"] == true;
                edges.push(if contradicts {
                    link(
                        &series,
                        &c,
                        Relation::Contradicts,
                        EvidenceStatus::Contradictory,
                        "The measured value lies far outside the range predicted in the previous cycle",
                    )
                } else {
                    link(&c, &series, Relation::CalculatedFrom, EvidenceStatus::Computed, "Continues the stored measurements")
                });
                nodes.push(c);
            }
            if parts["question"].is_object() {
                let q = &parts["question"];
                let looked = q["looked_at"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("\n");
                let text = |k: &str| q[k].as_str().unwrap_or_default().to_owned();
                let c = card(
                    "question",
                    NodeType::OpenQuestion,
                    EvidenceClass::Annotation,
                    text("question"),
                    [text("known"), looked, text("open")].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n"),
                    [660.0, 0.0],
                    q.clone(),
                    "question",
                );
                edges.push(link(
                    &c,
                    &series,
                    Relation::Unresolved,
                    EvidenceStatus::Unconfirmed,
                    "Asked because the measurement was not expected",
                ));
                nodes.push(c);
            }
            nodes.insert(0, series);
        }
        if parts["image"].is_object() {
            let i = &parts["image"];
            let n = |k: &str| i[k].as_f64().unwrap_or(0.0);
            let body = format!(
                "Water gained: {:.1} km², lost: {:.1} km², in {:.0} km² that are clear in both scenes. {}\n{}",
                n("gained_km2"),
                n("lost_km2"),
                n("compared_km2"),
                limits(i),
                i["attribution"].as_str().unwrap_or_default()
            );
            let c = card(
                "image",
                NodeType::SatelliteImage,
                EvidenceClass::Calculation,
                "Water surface in two satellite scenes".into(),
                body,
                [990.0, 190.0],
                i.clone(),
                "image",
            );
            for (n, id) in i["records"].as_array().into_iter().flatten().filter_map(Value::as_str).enumerate() {
                let scene = self.pin_record(viewer, &m.board_id, id, [990.0 + 330.0 * n as f64, top], "agent:image")?;
                edges.push(link(&c, &scene, Relation::CalculatedFrom, EvidenceStatus::Computed, "Counts the pixels of this scene"));
            }
            nodes.push(c);
        }
        if let Some(text) = s["model"]["text"].as_str() {
            let supported = s["model"]["supported"] == true;
            let c = card(
                "model",
                NodeType::Finding,
                EvidenceClass::ModelExplanation,
                if supported { "Explanation by the model".into() } else { "Explanation by the model (not confirmed)".into() },
                text.to_owned(),
                [660.0, 190.0],
                json!({"verdict": s["model"]["verdict"], "model": s["model"]["model"]}),
                "analysis",
            );
            if let Some(series) = nodes.first() {
                edges.push(link(
                    &c,
                    series,
                    Relation::RefersTo,
                    EvidenceStatus::Unconfirmed,
                    "Written by a language model from tool results",
                ));
            }
            nodes.push(c);
        }
        for (i, d) in parts["web_research"]["documents"].as_array().into_iter().flatten().enumerate() {
            let text = |k: &str| d[k].as_str().unwrap_or_default().to_owned();
            nodes.push(card(
                &format!("doc{i}"),
                NodeType::Document,
                EvidenceClass::OriginalEvidence,
                text("title"),
                format!("{}\n{}", text("excerpt"), text("url")),
                [330.0 * i as f64, 420.0],
                d.clone(),
                "web_research",
            ));
        }
        let list = |v: &Value| v.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_owned)).collect::<Vec<_>>();
        let followed = self.followed_sources(viewer, m.series_id.as_deref())?;
        for n in &mut nodes {
            n.derived_from = match n.id.rsplit('-').next().unwrap_or_default() {
                "series" | "change" | "forecast" => followed.clone(),
                "question" => list(&parts["question"]["sources"]),
                "image" => vec![SENTINEL.to_owned()],
                "model" => list(&s["model"]["sources"]),
                _ => vec![],
            };
        }
        self.0.db.put_board_items(&nodes, &edges, now)?;
        for (i, e) in parts["geospatial"]["new_events"].as_array().into_iter().flatten().take(5).enumerate() {
            if let Some(id) = e["record_id"].as_str() {
                self.pin_record(viewer, &m.board_id, id, [-330.0 * (i + 1) as f64, top + 190.0], "agent:geospatial")?;
            }
        }
        Ok(Outcome::Done(json!({"cards": nodes.len(), "connections": edges.len()})))
    }

    fn report(&self, m: &Mission, viewer: &Viewer, s: &Value, last: bool) -> Result<Outcome> {
        let parts = &s["parts"];
        let verified = s["checked"]["verified"] == true;
        let mut written = 0;
        let traced = s["model"]["supported"] == true;
        let mut add = |key: &str, title: String, text: String, class: &str, notable: bool, verified: bool, evidence: Vec<String>| {
            written += 1;
            let f = Finding {
                id: format!("{}-{}-{key}", m.id, m.cycle),
                mission_id: m.id.clone(),
                cycle: m.cycle,
                at: self.now(),
                title,
                text,
                class: class.into(),
                notable,
                verified,
                traced: key == "model" && traced,
                evidence,
            };
            self.0.db.add_finding(&f)
        };
        let series: Vec<String> = m.series_id.iter().cloned().collect();
        if let Some(text) = parts["time_series"]["sentence"].as_str() {
            let unusual = is_unusual(&parts["time_series"]);
            add(
                "change",
                if unusual { "Unusual change" } else { "Development" }.into(),
                text.to_owned(),
                "calculation",
                unusual,
                verified,
                series.clone(),
            )?;
        }
        if parts["forecast"]["unexpected"] == true {
            let (p, l) = (&parts["forecast"]["previous"], &parts["data"]["latest"]);
            let text = format!(
                "Measured {} at {}, expected between {} and {}.",
                short(&l["value"]),
                spoken(&l["at"]),
                short(&p["p10"]),
                short(&p["p90"])
            );
            add(
                "contradiction",
                "Measurement far outside the predicted range".into(),
                text,
                "contradiction",
                true,
                verified,
                series.clone(),
            )?;
        }
        if let (Some(q), Some(open)) = (parts["question"]["question"].as_str(), parts["question"]["open"].as_str()) {
            add("question", q.into(), open.into(), "question", true, false, series.clone())?;
        }
        for (i, e) in parts["geospatial"]["new_events"].as_array().into_iter().flatten().enumerate().take(10) {
            let distance = e["distance_km"].as_f64().map(|d| format!(", {d} km away")).unwrap_or_default();
            let text = format!(
                "{} at {}{distance}. Closeness in time and place alone says nothing about a connection.",
                e["title"].as_str().unwrap_or_default(),
                spoken(&e["time"])
            );
            add(
                &format!("event{i}"),
                "New event in the area".into(),
                text,
                "observation",
                true,
                verified,
                e["record_id"].as_str().map(str::to_owned).into_iter().collect(),
            )?;
        }
        if let Some(gained) = parts["image"]["gained_km2"].as_f64() {
            let lost = parts["image"]["lost_km2"].as_f64().unwrap_or(0.0);
            let records =
                parts["image"]["records"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(str::to_owned)).collect();
            add(
                "image",
                "Water surface in satellite scenes".into(),
                format!(
                    "Between {} and {}, {gained:.1} km² of water were gained and {lost:.1} km² lost in the {:.0} % of the area that both scenes show clearly.",
                    spoken(&parts["image"]["acquired_a"]),
                    spoken(&parts["image"]["acquired_b"]),
                    100.0 * (1.0 - parts["image"]["unusable_share"].as_f64().unwrap_or(1.0)),
                ),
                "calculation",
                false,
                verified,
                records,
            )?;
        }
        if let Some(text) = s["model"]["text"].as_str() {
            add(
                "model",
                "Explanation by the model".into(),
                text.to_owned(),
                "hypothesis",
                false,
                // Words are never verified; see `traced`.
                false,
                series.clone(),
            )?;
        }
        if last {
            let text = self.final_report(m, viewer)?;
            add("final", format!("Final report: {}", m.title), text, "observation", true, verified, series)?;
        }
        Ok(Outcome::Done(json!({"findings": written})))
    }

    fn final_report(&self, m: &Mission, viewer: &Viewer) -> Result<String> {
        let mut t = format!(
            "Observed from {} to {} in {} cycles.",
            m.starts_at.format("%Y-%m-%d %H:%M UTC"),
            self.now().format("%Y-%m-%d %H:%M UTC"),
            m.cycle
        );
        if let Some(s) = &m.series_id {
            let v = self.series(viewer, s, &PointQuery { from: Some(m.starts_at), to: Some(self.now()), ..Default::default() })?;
            let by = |a: Point, b: Point, low: bool| if (b.value < a.value) == low { b } else { a };
            if let (Some(first), Some(last)) = (v.points.first(), v.points.last()) {
                let low = v.points.iter().copied().reduce(|a, b| by(a, b, true)).unwrap_or(*first);
                let high = v.points.iter().copied().reduce(|a, b| if b.value > a.value { b } else { a }).unwrap_or(*first);
                let u = &v.series.unit;
                let _ = write!(
                    t,
                    "\n{} ({}): {} {u} at the start, {} {u} at the end; lowest {} {u} on {}, highest {} {u} on {}; {} measurements.",
                    v.series.place,
                    v.series.metric.replace('_', " "),
                    first.value,
                    last.value,
                    low.value,
                    low.at.format("%Y-%m-%d %H:%M UTC"),
                    high.value,
                    high.at.format("%Y-%m-%d %H:%M UTC"),
                    v.points.len()
                );
            }
        }
        let f = self.0.db.findings(&m.id)?;
        let n = |c: &str| f.iter().filter(|f| f.class == c).count();
        let _ = write!(
            t,
            "\nFindings: {} observations, {} calculations, {} contradictions, {} unconfirmed explanations.",
            n("observation"),
            n("calculation"),
            n("contradiction"),
            f.iter().filter(|f| f.class == "hypothesis").count()
        );
        let u = self.0.db.mission(&m.id)?.used;
        let _ = write!(
            t,
            "\nUsed: {} searches, {} documents, {} image reads, {} model calls, no external costs.",
            u.searches, u.documents, u.image_previews, u.model_calls
        );
        Ok(t)
    }
}

fn owns(viewer: &Viewer, m: &Mission) -> bool {
    viewer.missions && viewer.identity.as_ref() == Some(&m.owner)
}

/// How a mission stands, without what it found out.
fn without_results(m: Mission) -> Mission {
    Mission { checkpoint: Value::Null, ..m }
}

/// The next planned time after `now`. Cycles missed while the application was off are not made up
/// for: their data has been overtaken.
fn next_slot(m: &Mission, now: Timestamp) -> Timestamp {
    let step = m.interval_secs.max(1) as i64;
    let passed = (now - m.starts_at).num_seconds().max(0) / step;
    (m.starts_at + Duration::seconds((passed + 1) * step)).min(m.ends_at.max(now + Duration::seconds(1)))
}

/// A picture is never quoted without what it cannot show.
fn limits(image: &Value) -> String {
    image["limitations"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")
}

fn is_unusual(change: &Value) -> bool {
    serde_json::from_value(change["class"].clone())
        .is_ok_and(|c: ChangeClass| matches!(c, ChangeClass::UnusualRise | ChangeClass::UnusualFall))
}

fn is_notable(parts: &Value) -> bool {
    is_unusual(&parts["time_series"])
        || parts["forecast"]["unexpected"] == true
        || parts["image"].is_object()
        || parts["geospatial"]["new_events"].as_array().is_some_and(|e| !e.is_empty())
}

/// A stored number with one decimal at most. More would only look exact.
fn short(v: &Value) -> String {
    v.as_f64().map_or_else(|| "?".into(), |v| ((v * 10.0).round() / 10.0).to_string())
}

/// A stored time as people write it.
fn spoken(at: &Value) -> String {
    let raw = at.as_str().unwrap_or_default();
    raw.parse::<Timestamp>().map_or_else(|_| raw.to_owned(), |t| t.format("%-d %b %Y, %H:%M UTC").to_string())
}
