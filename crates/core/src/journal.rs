use crate::read::EVERY_FIELD;
use crate::{Atlas, Result, Viewer};
use atlas_domain::{Activity, BBox, Stream, Timestamp};
use schemars::JsonSchema;
use serde::Deserialize;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ActivityFilter {
    pub stream: Option<Stream>,
    pub source_id: Option<String>,
    pub kind: Option<String>,
    pub project_id: Option<String>,
    pub bbox: Option<BBox>,
    /// Only what had happened by this time.
    pub until: Option<Timestamp>,
    /// Continue below this entry.
    pub before_id: Option<i64>,
    pub limit: Option<usize>,
}

impl Atlas {
    /// Writes to the journal and tells everyone who is listening. The journal is a record of real
    /// operations; a failure to write it is reported but does not undo the operation.
    pub(crate) fn log(&self, mut entries: Vec<Activity>) {
        if entries.is_empty() {
            return;
        }
        if let Err(e) = self.0.db.add_activity(&mut entries) {
            tracing::error!("journal: {e}");
            return;
        }
        for e in entries {
            let _ = self.0.journal.send(e);
        }
    }

    pub(crate) fn log_system(&self, actor: &str, operation: &str, message: &str) {
        self.log(vec![Activity::new(Stream::System, actor, operation, message, self.now())]);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Activity> {
        self.0.journal.subscribe()
    }

    /// Entries, newest first, without those about sources the viewer may not see.
    pub fn activity(&self, viewer: &Viewer, f: &ActivityFilter) -> Result<Vec<Activity>> {
        let limit = f.limit.unwrap_or(100).clamp(1, 500);
        let mut out = Vec::new();
        let mut before = f.before_id;
        // Filters that the index does not know are applied here; ten rounds bound the work.
        for _ in 0..10 {
            let batch = self.0.db.activity(f.stream, f.project_id.as_deref(), f.until, before, 500)?;
            let full = batch.len() == 500;
            before = batch.last().map(|a| a.id);
            out.extend(batch.into_iter().filter(|a| self.may_see_activity(viewer, a) && matches(f, a)));
            if out.len() >= limit || !full {
                break;
            }
        }
        out.truncate(limit);
        Ok(out)
    }

    pub fn may_see_activity(&self, viewer: &Viewer, a: &Activity) -> bool {
        let person = viewer.boards && viewer.missions;
        let of_mission = a.project_id.as_ref().is_some_and(|p| p.starts_with("mission_"));
        let subject = match a.stream {
            Stream::Event => true,
            Stream::Research if of_mission => viewer.missions,
            Stream::Research => viewer.boards,
            Stream::Agent if of_mission => viewer.missions,
            // What somebody asked a model is not for every program with a key.
            Stream::Agent => person,
            Stream::System => a.source_id.is_some() || viewer.administration,
        };
        // Which fields a provider corrected would name the withheld ones.
        let quiet = |s: &String| a.operation != "revised" || self.may_see_field(viewer, s, EVERY_FIELD);
        subject
            && a.source_id.iter().all(|s| self.may_see(viewer, s) && quiet(s))
            // An entry does not say which field it repeats, so none may be withheld.
            && (viewer.is_operator() || a.derived_from.iter().all(|s| self.may_see_field(viewer, s, EVERY_FIELD)))
    }
}

pub(crate) fn matches(f: &ActivityFilter, a: &Activity) -> bool {
    f.kind.as_ref().is_none_or(|k| a.kind.as_ref() == Some(k))
        && f.source_id.as_ref().is_none_or(|s| a.source_id.as_ref() == Some(s))
        && f.project_id.as_ref().is_none_or(|p| a.project_id.as_ref() == Some(p))
        && f.bbox.is_none_or(|b| a.position.is_some_and(|p| b.contains(p)))
}
