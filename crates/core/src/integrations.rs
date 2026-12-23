use crate::{Atlas, AtlasError, RefreshReport, Result};
use atlas_connector_generic::{GenericConnector, Manifest, outline, parse};
use atlas_domain::*;
use atlas_storage::HealthRow;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value};
use std::sync::Arc;

pub type ImportReport = RefreshReport;

const MAX_IMPORT_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct IntegrationView {
    #[serde(flatten)]
    pub integration: Integration,
    /// Digest of the manifest as it is now; differs from `approved_hash` after a change.
    pub digest: String,
    pub accepts_files: bool,
    /// Why this version of the program cannot use the manifest. It stays in the list so that
    /// somebody can repair or remove it.
    pub problem: Option<String>,
}

/// What a manifest would produce, without storing anything.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct IntegrationPreview {
    pub total: usize,
    pub sample: Vec<Record>,
    pub series: usize,
    pub rejected: Vec<String>,
    /// The structure of the document, to help with the mapping.
    pub outline: Map<String, Value>,
    /// Why the mapping does not fit, if it does not.
    pub problem: Option<String>,
}

fn manifest(v: &Value) -> Result<Manifest> {
    let m: Manifest = serde_json::from_value(v.clone()).map_err(|e| AtlasError::Invalid(format!("the manifest is not valid: {e}")))?;
    m.validate().map_err(|e| AtlasError::Invalid(e.to_string()))?;
    Ok(m)
}

impl Atlas {
    /// Brings the running sources in line with the stored decisions: only approved and unchanged
    /// manifests take part. A process that is not the keeper calls this before it answers, because
    /// the decision may have been withdrawn elsewhere.
    pub fn sync_integrations(&self) -> Result<()> {
        let stored = self.0.db.integrations()?;
        let approved = |id: &str| stored.iter().find(|i| i.id == id && i.state == IntegrationState::Active);
        for e in self.entries().iter().filter(|e| e.manifest.is_some()) {
            let d = e.connector.descriptor();
            if approved(&d.id).and_then(|i| i.approved_hash.as_ref()) != e.manifest.as_ref() {
                self.unregister(&d.id);
            }
        }
        // A source that somebody connected by hand may have become part of the program since.
        for i in stored.iter().filter(|i| self.entry(&i.id).is_ok_and(|e| e.manifest.is_none())) {
            if i.state == IntegrationState::Disabled {
                self.set_source_enabled(&i.id, false, "scheduler")?;
            }
            self.0.db.delete_integration(&i.id)?;
            self.log_system("scheduler", "integration_built_in", &format!("{} is part of the program now", i.id));
        }
        for i in stored.iter().filter(|i| i.state == IntegrationState::Active && self.entry(&i.id).is_err()) {
            if let Err(e) = self.activate(i) {
                // It does not run, so the list must not call it active.
                let review = Integration { state: IntegrationState::NeedsReview, updated_at: self.now(), ..i.clone() };
                self.0.db.put_integration(&review)?;
                self.log_system("scheduler", "integration_stopped", &format!("Integration {} has to be reviewed again: {e}", i.id));
            }
        }
        Ok(())
    }

    fn activate(&self, i: &Integration) -> Result<()> {
        let m = manifest(&i.manifest)?;
        if i.approved_hash.as_deref() != Some(&m.digest()) {
            return Err(AtlasError::Conflict("the manifest is not the one that was approved".into()));
        }
        let c = GenericConnector::new(m).map_err(|e| AtlasError::Invalid(e.to_string()))?;
        self.register(Arc::new(c), i.approved_hash.clone())
    }

    pub fn integrations(&self) -> Result<Vec<IntegrationView>> {
        self.0.db.integrations()?.into_iter().map(integration_view).collect()
    }

    pub fn integration(&self, id: &str) -> Result<IntegrationView> {
        integration_view(self.0.db.integration(id)?)
    }

    /// Saves a manifest. A new one is a draft; a changed one stops working until it is reviewed.
    pub fn save_integration(&self, value: Value, actor: &str) -> Result<IntegrationView> {
        let m = manifest(&value)?;
        m.validate_new().map_err(|e| AtlasError::Invalid(e.to_string()))?;
        let now = self.now();
        let existing = self.0.db.integrations()?.into_iter().find(|i| i.id == m.id);
        if existing.is_none() && self.entry(&m.id).is_ok() {
            return Err(AtlasError::Conflict(format!("the id {} is taken", m.id)));
        }
        let mut i = existing.unwrap_or(Integration {
            id: m.id.clone(),
            manifest: Value::Null,
            state: IntegrationState::Draft,
            approved_hash: None,
            created_at: now,
            updated_at: now,
        });
        if i.approved_hash.as_deref().is_some_and(|h| h != m.digest()) {
            i.state = IntegrationState::NeedsReview;
            self.unregister(&i.id);
        }
        i.manifest = serde_json::to_value(&m).map_err(|e| AtlasError::Internal(e.to_string()))?;
        i.updated_at = now;
        self.0.db.put_integration(&i)?;
        self.log_system(actor, "save_integration", &format!("Integration {} saved ({:?})", i.id, i.state));
        integration_view(i)
    }

    /// Approves exactly the manifest with this digest. If it changed since the administrator looked
    /// at it, the approval is refused.
    pub fn approve_integration(&self, id: &str, digest: &str, actor: &str) -> Result<IntegrationView> {
        let mut i = self.0.db.integration(id)?;
        let m = manifest(&i.manifest)?;
        m.validate_new().map_err(|e| AtlasError::Invalid(e.to_string()))?;
        if m.digest() != digest {
            return Err(AtlasError::Conflict("the manifest changed since you looked at it; review it again".into()));
        }
        i.approved_hash = Some(digest.to_owned());
        i.state = IntegrationState::Active;
        i.updated_at = self.now();
        self.activate(&i)?;
        self.0.db.put_integration(&i)?;
        self.log_system(actor, "approve_integration", &format!("Integration {id} approved ({})", &digest[..12]));
        integration_view(i)
    }

    /// Takes effect at once: the source disappears from every interface and its schedule stops.
    pub fn disable_integration(&self, id: &str, actor: &str) -> Result<IntegrationView> {
        let mut i = self.0.db.integration(id)?;
        i.state = IntegrationState::Disabled;
        i.approved_hash = None;
        i.updated_at = self.now();
        self.unregister(id);
        self.0.db.put_integration(&i)?;
        self.log_system(actor, "disable_integration", &format!("Integration {id} disabled; its data is no longer accessible"));
        integration_view(i)
    }

    pub fn delete_integration(&self, id: &str, actor: &str) -> Result<usize> {
        self.0.db.integration(id)?;
        self.unregister(id);
        let removed = self.0.db.delete_source_data(id)?;
        self.0.db.delete_integration(id)?;
        self.log_system(actor, "delete_integration", &format!("Integration {id} and {removed} records deleted"));
        Ok(removed)
    }

    /// Shows what the manifest makes of `body`, or of the live response if no file is given.
    pub async fn preview_integration(&self, value: Value, body: Option<Vec<u8>>) -> Result<IntegrationPreview> {
        let m = manifest(&value)?;
        let body = match body {
            Some(b) => b,
            None => {
                let c = GenericConnector::new(m.clone()).map_err(|e| AtlasError::Invalid(e.to_string()))?;
                let url =
                    m.request.as_ref().map(|r| r.url.clone()).ok_or_else(|| AtlasError::Invalid("choose a file to preview".into()))?;
                let http = self.fetcher_for(&c).map_err(|e| AtlasError::Unavailable(e.to_string()))?;
                http.get(&url).await.map_err(|e| AtlasError::Unavailable(e.to_string()))?
            }
        };
        let outline = outline(m.format, &body).map_err(|e| AtlasError::Invalid(e.to_string()))?;
        Ok(match parse(&m, &body, self.now()) {
            Ok(b) => IntegrationPreview {
                total: b.records.len(),
                series: b.series.len(),
                rejected: b.rejected,
                sample: b.records.into_iter().take(20).collect(),
                outline,
                problem: None,
            },
            Err(e) => IntegrationPreview { total: 0, sample: vec![], series: 0, rejected: vec![], outline, problem: Some(e.to_string()) },
        })
    }

    /// Imports a file through an approved integration. Works without any network.
    pub fn import_file(&self, id: &str, body: &[u8], actor: &str) -> Result<ImportReport> {
        if body.len() > MAX_IMPORT_BYTES {
            return Err(AtlasError::Invalid(format!("the file is larger than {} MB", MAX_IMPORT_BYTES / 1024 / 1024)));
        }
        let i = self.0.db.integration(id)?;
        if i.state != IntegrationState::Active {
            return Err(AtlasError::Conflict("approve the integration first".into()));
        }
        let (m, now, started) = (manifest(&i.manifest)?, self.now(), std::time::Instant::now());
        let batch = parse(&m, body, now).map_err(|e| AtlasError::Invalid(e.to_string()))?;
        let d = self.descriptor(id)?;
        let mut report = RefreshReport { source_id: id.to_owned(), bytes: body.len() as u64, ..Default::default() };
        let data_timestamp = batch.data_timestamp;
        self.store(&d, batch, now, &mut report)?;
        report.duration_ms = started.elapsed().as_millis() as u64;
        self.0.db.note_refresh(&HealthRow {
            source_id: id.to_owned(),
            enabled: true,
            last_attempt: Some(now),
            last_success: Some(now),
            data_timestamp,
            ..Default::default()
        })?;
        let mut a = Activity::new(
            Stream::System,
            actor,
            "import",
            format!("{}: {} new, {} revised from a file", d.name, report.new, report.revised),
            now,
        );
        a.source_id = Some(id.to_owned());
        a.count = Some((report.new + report.revised) as u64);
        self.log(vec![a]);
        Ok(report)
    }
}

fn integration_view(i: Integration) -> Result<IntegrationView> {
    Ok(match manifest(&i.manifest) {
        Ok(m) => IntegrationView { digest: m.digest(), accepts_files: m.request.is_none(), integration: i, problem: None },
        Err(e) => IntegrationView { digest: String::new(), accepts_files: false, integration: i, problem: Some(e.to_string()) },
    })
}
