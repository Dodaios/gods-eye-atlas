use crate::{Atlas, AtlasError, Result, Viewer};
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig};
use atlas_domain::*;
use atlas_storage::{ChangeKind, HealthRow, IngestReport, RecordQuery};
use schemars::JsonSchema;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const PARALLEL_REFRESHES: usize = 4;
const TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(180);
/// Individual changes are listed up to this number per refresh; the summary always counts them all.
const MAX_LISTED_CHANGES: usize = 25;
const FAILURES_BEFORE_PAUSE: u32 = 3;

pub(crate) struct SourceEntry {
    pub connector: Arc<dyn Connector>,
    /// Connected by the operator from a manifest, not shipped with the application.
    /// Digest of the approved manifest, if the source comes from one.
    pub manifest: Option<String>,
    fetcher: Mutex<Option<Fetcher>>,
    pub(crate) busy: tokio::sync::Mutex<()>,
    /// Already waiting for its turn.
    queued: AtomicBool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SourceView {
    #[serde(flatten)]
    pub descriptor: SourceDescriptor,
    pub status: SourceStatus,
    pub from_manifest: bool,
    /// Whether the credential this source needs is stored; `null` if it needs none.
    pub credential_present: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
pub struct RefreshReport {
    pub source_id: String,
    /// The provider confirmed that nothing changed.
    pub not_modified: bool,
    pub new: usize,
    pub revised: usize,
    pub withdrawn: usize,
    pub unchanged: usize,
    pub series_points: usize,
    pub grids: usize,
    pub rejected: Vec<String>,
    pub duration_ms: u64,
    pub bytes: u64,
}

/// NASA's natural events need no code of their own: the description that serves as an example for
/// everybody is also what the program uses itself.
fn described(manifest: &str) -> Option<Arc<dyn Connector>> {
    let m = serde_json::from_str(manifest).ok()?;
    Some(Arc::new(atlas_connector_generic::GenericConnector::new(m).ok()?))
}

pub fn builtin_connectors() -> Vec<Arc<dyn Connector>> {
    let mut all: Vec<Arc<dyn Connector>> = vec![
        Arc::new(atlas_connector_usgs::UsgsEarthquakes::default()),
        Arc::new(atlas_connector_pegelonline::WaterLevels::default()),
        Arc::new(atlas_connector_pegelonline::WaterForecasts::default()),
        Arc::new(atlas_connector_avinor::AvinorFlights::default()),
        Arc::new(atlas_connector_dwd_uvi::DwdUvIndex::default()),
        Arc::new(atlas_connector_noaa_gfs::NoaaGfs::default()),
        Arc::new(atlas_connector_sentinel2::SentinelScenes::default()),
        Arc::new(atlas_connector_aircraft::WorldAircraft::default()),
        Arc::new(atlas_connector_aircraft::NearbyAircraft::default()),
        Arc::new(atlas_connector_stations::AirportWeather::default()),
        Arc::new(atlas_connector_stations::OceanBuoys::default()),
        Arc::new(atlas_connector_stations::Aurora::default()),
        Arc::new(atlas_connector_environment::ActiveFires::default()),
        Arc::new(atlas_connector_environment::AirQuality::default()),
        Arc::new(atlas_connector_environment::UsRiverGauges::default()),
        Arc::new(atlas_connector_warnings::GdacsAlerts::default()),
        Arc::new(atlas_connector_warnings::UsWeatherAlerts::default()),
        Arc::new(atlas_connector_warnings::DwdWarnings::default()),
        Arc::new(atlas_connector_cameras::NycCameras::default()),
        Arc::new(atlas_connector_cameras::LondonCameras::default()),
        Arc::new(atlas_connector_cameras::FinlandRoadCameras::default()),
        Arc::new(atlas_connector_cameras::CaliforniaCameras::default()),
        Arc::new(atlas_connector_cameras::SingaporeCameras::default()),
    ];
    all.extend(described(include_str!("../../../data/examples/nasa-eonet.manifest.json")));
    all
}

/// A repeatable offset per source, so that sources with the same interval do not all start at once.
fn jitter_secs(id: &str, interval: u64) -> i64 {
    let hash = id.bytes().fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b)));
    (hash % (interval / 10).clamp(1, 30)) as i64
}

impl Atlas {
    pub(crate) fn register(&self, connector: Arc<dyn Connector>, manifest: Option<String>) -> Result<()> {
        let d = connector.descriptor();
        let id = d.id.clone();
        if d.update_interval_secs < d.min_interval_secs {
            return Err(AtlasError::Invalid(format!("{id}: the interval is shorter than the provider permits")));
        }
        let mut sources = self.0.sources.write().expect("source lock");
        if sources.get(&id).is_some_and(|s| s.manifest.is_some() != manifest.is_some()) {
            return Err(AtlasError::Conflict(format!("the id {id} is taken")));
        }
        if self.0.db.health(&id)?.is_none() {
            let ready = matches!(d.lifecycle, Lifecycle::Foundation | Lifecycle::Pilot | Lifecycle::Ready);
            self.0.db.set_health(&HealthRow { source_id: id.clone(), enabled: ready, ..Default::default() })?;
        }
        sources.insert(
            id,
            Arc::new(SourceEntry {
                connector,
                manifest,
                fetcher: Mutex::default(),
                busy: Default::default(),
                queued: AtomicBool::new(false),
            }),
        );
        Ok(())
    }

    pub(crate) fn unregister(&self, id: &str) {
        self.0.sources.write().expect("source lock").remove(id);
    }

    pub(crate) fn entry(&self, id: &str) -> Result<Arc<SourceEntry>> {
        self.0.sources.read().expect("source lock").get(id).cloned().ok_or_else(|| AtlasError::NotFound(format!("source {id}")))
    }

    pub(crate) fn entries(&self) -> Vec<Arc<SourceEntry>> {
        self.0.sources.read().expect("source lock").values().cloned().collect()
    }

    pub fn descriptor(&self, id: &str) -> Result<SourceDescriptor> {
        Ok(self.entry(id)?.connector.descriptor().clone())
    }

    pub(crate) fn health(&self, id: &str) -> Result<HealthRow> {
        Ok(self.0.db.health(id)?.unwrap_or(HealthRow { source_id: id.to_owned(), ..Default::default() }))
    }

    pub fn status(&self, d: &SourceDescriptor) -> Result<SourceStatus> {
        let (h, now) = (self.health(&d.id)?, self.now());
        let count = self.0.db.count_records(&RecordQuery { source_ids: Some(vec![d.id.clone()]), ..Default::default() })?;
        let offline = self.0.network.is_offline() && !d.hosts.is_empty();
        let state = if d.hosts.is_empty() && h.enabled && !d.simulated {
            // Imported files have no schedule to be late for.
            if h.last_success.is_some() { SourceState::Current } else { SourceState::Pending }
        } else {
            derive_state(StateInput {
                enabled: h.enabled,
                simulated: d.simulated,
                offline,
                now,
                last_attempt: h.last_attempt,
                last_success: h.last_success,
                data_timestamp: h.data_timestamp,
                interval_secs: d.update_interval_secs,
                freshness: d.freshness,
            })
        };
        Ok(SourceStatus {
            source_id: d.id.clone(),
            state,
            enabled: h.enabled,
            last_attempt: h.last_attempt,
            last_success: h.last_success,
            data_timestamp: h.data_timestamp,
            data_age_secs: h.data_timestamp.or(h.last_success).map(|t| (now - t).num_seconds().max(0)),
            next_refresh: (h.enabled && !offline && !d.hosts.is_empty() && d.on_demand.is_none()).then(|| next_refresh(d, &h, now)),
            consecutive_failures: h.consecutive_failures,
            last_error: h.last_error,
            record_count: count,
            suspended_until: h.suspended_until.filter(|t| *t > now),
        })
    }

    pub fn sources(&self, viewer: &Viewer) -> Result<Vec<SourceView>> {
        self.entries()
            .iter()
            .filter(|e| self.may_see(viewer, &e.connector.descriptor().id))
            .map(|e| {
                let descriptor = e.connector.descriptor().clone();
                let credential_present = match &descriptor.auth {
                    Auth::None => None,
                    Auth::ApiKey { secret, .. } => Some(self.0.secrets.get(secret).is_some()),
                };
                Ok(SourceView { status: self.status(&descriptor)?, from_manifest: e.manifest.is_some(), credential_present, descriptor })
            })
            .collect()
    }

    pub fn set_source_enabled(&self, id: &str, enabled: bool, actor: &str) -> Result<()> {
        let entry = self.entry(id)?;
        let mut h = self.health(id)?;
        h.enabled = enabled;
        h.suspended_until = None;
        h.consecutive_failures = 0;
        self.0.db.set_health(&h)?;
        if !enabled {
            self.0.sky.clear(id);
        }
        let name = &entry.connector.descriptor().name;
        let mut a = Activity::new(
            Stream::System,
            actor,
            if enabled { "enable_source" } else { "disable_source" },
            format!("{name} {}", if enabled { "enabled" } else { "disabled" }),
            self.now(),
        );
        a.source_id = Some(id.to_owned());
        self.log(vec![a]);
        Ok(())
    }

    /// Stores or removes a provider credential. It can be replaced but not read back.
    pub fn set_credential(&self, source_id: &str, value: Option<&str>, actor: &str) -> Result<()> {
        let entry = self.entry(source_id)?;
        let Auth::ApiKey { secret, .. } = &entry.connector.descriptor().auth else {
            return Err(AtlasError::Invalid("this source needs no credential".into()));
        };
        self.0.secrets.set(secret, value).map_err(AtlasError::Invalid)?;
        *entry.fetcher.lock().expect("fetcher lock") = None;
        self.log_system(actor, "credential", &format!("Credential for {source_id} {}", if value.is_some() { "stored" } else { "removed" }));
        Ok(())
    }

    pub(crate) fn fetcher(&self, entry: &SourceEntry) -> Result<Fetcher, ConnectorError> {
        let mut slot = entry.fetcher.lock().expect("fetcher lock");
        if let Some(f) = &*slot {
            return Ok(f.clone());
        }
        let f = self.fetcher_for(entry.connector.as_ref())?;
        *slot = Some(f.clone());
        Ok(f)
    }

    pub(crate) fn fetcher_for(&self, connector: &dyn Connector) -> Result<Fetcher, ConnectorError> {
        let d = connector.descriptor();
        let mut f = Fetcher::new(self.0.network.clone(), d.hosts.clone(), FetcherConfig::default())?;
        if let Auth::ApiKey { header, secret } = &d.auth {
            let value =
                self.0.secrets.get(secret).ok_or_else(|| ConnectorError::Config(format!("the credential {secret} is not stored")))?;
            f = f.with_header(header, &value)?;
        }
        Ok(f)
    }

    /// Refreshes one source now. The provider's minimum interval applies to people as well.
    pub async fn refresh(&self, id: &str) -> Result<RefreshReport> {
        self.catch_up()?;
        let (entry, now) = (self.entry(id)?, self.now());
        let d = entry.connector.descriptor();
        let h = self.health(id)?;
        if d.hosts.is_empty() {
            return Err(AtlasError::Conflict(format!("{} has no address; import a file instead", d.name)));
        }
        if d.on_demand.is_some() {
            return Err(AtlasError::Conflict(format!("{} is asked when somebody looks closely at a place on the map", d.name)));
        }
        if !h.enabled {
            return Err(AtlasError::Conflict(format!("{} is disabled", d.name)));
        }
        if self.0.network.is_offline() {
            return Err(AtlasError::Unavailable("network use is switched off".into()));
        }
        if let Some(wait) =
            h.last_attempt.map(|t| t + Duration::seconds(d.min_interval_secs as i64) - now).filter(|w| *w > Duration::zero())
        {
            return Err(AtlasError::Conflict(format!("the provider asks for a pause; try again in {} seconds", wait.num_seconds() + 1)));
        }
        let _only_one = entry.busy.try_lock().map_err(|_| AtlasError::Conflict(format!("{} is being refreshed already", d.name)))?;
        let started = Instant::now();
        self.0.db.note_refresh(&HealthRow { last_attempt: Some(now), ..h.clone() })?;

        let result = match self.fetcher(&entry) {
            Err(e) => Err(e),
            Ok(http) => {
                let before = http.usage().snapshot();
                let ctx = FetchContext { http: http.clone(), now };
                let r = tokio::time::timeout(TIME_LIMIT, entry.connector.fetch(&ctx)).await.unwrap_or(Err(ConnectorError::Timeout));
                r.map(|o| (o, http.usage().snapshot().bytes - before.bytes))
            }
        };
        let ms = started.elapsed().as_millis() as u64;
        let (id, d) = (id.to_owned(), d.clone());
        self.blocking(move |atlas| match result {
            Ok((outcome, bytes)) => atlas.accept(&d, outcome, now, ms, bytes),
            Err(e) => Err(atlas.record_failure(&id, &d, &e, now, ms)),
        })
        .await
    }

    fn accept(&self, d: &SourceDescriptor, outcome: FetchOutcome, now: Timestamp, ms: u64, bytes: u64) -> Result<RefreshReport> {
        // The switch may have been flipped while the response was on its way; the data is valid, but
        // a source that was disabled meanwhile must not write.
        let h = self.health(&d.id)?;
        if !h.enabled {
            return Err(AtlasError::Conflict(format!("{} was disabled during the refresh", d.name)));
        }
        let mut report = RefreshReport { source_id: d.id.clone(), duration_ms: ms, bytes, ..Default::default() };
        let first = h.last_success.is_none();
        let mut data_timestamp = h.data_timestamp;
        let changes = match outcome {
            FetchOutcome::NotModified => {
                report.not_modified = true;
                if d.keeps == Keeps::Latest {
                    self.0.db.confirm(&d.id, now)?;
                }
                vec![]
            }
            FetchOutcome::Updated(batch) => {
                data_timestamp = batch.data_timestamp.or(data_timestamp);
                self.store(d, batch, now, &mut report)?.changes
            }
        };
        self.0.db.note_refresh(&HealthRow {
            last_success: Some(now),
            data_timestamp,
            consecutive_failures: 0,
            last_error: None,
            suspended_until: None,
            ..h
        })?;
        self.log_refresh(d, &report, changes, first, now);
        Ok(report)
    }

    /// Checks a batch against what the source declared, then stores it.
    pub(crate) fn store(&self, d: &SourceDescriptor, batch: Batch, now: Timestamp, report: &mut RefreshReport) -> Result<IngestReport> {
        self.store_part(d, "all", batch, now, report)
    }

    /// The same for one part of the Earth. `part` names it for sources that keep nothing.
    pub(crate) fn store_part(
        &self,
        d: &SourceDescriptor,
        part: &str,
        mut batch: Batch,
        now: Timestamp,
        report: &mut RefreshReport,
    ) -> Result<IngestReport> {
        let foreign = |s: &str| s != d.id;
        if batch.records.iter().any(|r| foreign(&r.source_id) || !d.kinds.contains(&r.kind))
            || batch.series.iter().any(|s| foreign(&s.series.source_id))
            || batch.grids.iter().any(|g| foreign(&g.source_id))
            || if d.keeps == Keeps::Nothing { !batch.records.is_empty() } else { !batch.moving.is_empty() }
        {
            return Err(AtlasError::Internal(format!("{} delivered data it did not declare", d.id)));
        }
        batch.records.retain(|r| match r.geometry.as_ref().map_or(Ok(()), Geometry::validate) {
            Ok(()) => true,
            Err(e) => {
                batch.rejected.push(format!("{}: {e}", r.source_key));
                batch.unread_keys.push(r.source_key.clone());
                false
            }
        });
        let unread: Vec<_> = batch.unread_keys.iter().map(|k| format!("{}:{k}", d.id)).collect();
        let listed = batch.records.iter().map(|r| &r.id).chain(&unread).map(String::as_str).collect();
        let ingest = match d.keeps {
            Keeps::Versions => {
                let mut ingest = self.0.db.ingest_records(&batch.records, now)?;
                if batch.complete {
                    ingest.changes.extend(self.0.db.withdraw_missing(&d.id, &listed, now)?.changes);
                }
                ingest
            }
            Keeps::Latest => {
                let ingest = self.0.db.ingest_latest(&batch.records, now)?;
                if batch.complete {
                    self.0.db.forget(&d.id, Some(&listed), None)?;
                }
                ingest
            }
            Keeps::Nothing => Default::default(),
        };
        let moving = if d.keeps == Keeps::Nothing { self.0.sky.put(d, part, batch.moving, now)? } else { 0 };
        report.series_points = self.0.db.ingest_series(&batch.series, now)?;
        self.0.db.put_grids(&batch.grids)?;
        let count = |k: ChangeKind| ingest.changes.iter().filter(|c| c.kind == k).count();
        report.new = count(ChangeKind::New) + moving;
        report.revised = count(ChangeKind::Revised);
        report.withdrawn = count(ChangeKind::Withdrawn);
        report.unchanged = ingest.unchanged;
        report.grids = batch.grids.len();
        report.rejected = batch.rejected;
        Ok(ingest)
    }

    pub(crate) fn log_refresh(
        &self,
        d: &SourceDescriptor,
        r: &RefreshReport,
        changes: Vec<atlas_storage::Change>,
        first: bool,
        now: Timestamp,
    ) {
        let mut entries = Vec::new();
        // The first delivery is an inventory, not news, and so is every one of a network of stations.
        if !first && d.keeps == Keeps::Versions {
            let mut changes: Vec<_> =
                changes.into_iter().filter(|c| c.kind != ChangeKind::Revised || c.changed.iter().any(|f| f != "published_at")).collect();
            changes.sort_by_key(|c| c.record.event_time);
            let skip = changes.len().saturating_sub(MAX_LISTED_CHANGES);
            for c in changes.into_iter().skip(skip) {
                let (operation, message) = match c.kind {
                    ChangeKind::New => ("new", c.record.title.clone()),
                    ChangeKind::Revised => ("revised", format!("{} (changed: {})", c.record.title, c.changed.join(", "))),
                    ChangeKind::Withdrawn => ("withdrawn", format!("{} was withdrawn by the provider", c.record.title)),
                };
                let mut a = Activity::new(Stream::Event, &d.name, operation, message, now);
                a.source_id = Some(d.id.clone());
                a.position = c.record.geometry.as_ref().map(Geometry::center);
                a.record_id = Some(c.record.id);
                a.kind = Some(c.record.kind);
                entries.push(a);
            }
        }
        let mut parts = Vec::new();
        for (n, what) in
            [(r.new, "new"), (r.revised, "revised"), (r.withdrawn, "withdrawn"), (r.series_points, "values"), (r.grids, "fields")]
        {
            if n > 0 {
                parts.push(format!("{n} {what}"));
            }
        }
        let summary = if parts.is_empty() { "nothing new".to_owned() } else { parts.join(", ") };
        let mut a = Activity::new(Stream::System, "scheduler", "refresh", format!("{}: {summary}", d.name), now);
        a.source_id = Some(d.id.clone());
        a.duration_ms = Some(r.duration_ms);
        a.count = Some((r.new + r.revised + r.withdrawn + r.series_points + r.grids) as u64);
        if !r.rejected.is_empty() {
            a.error = Some(format!("{} entries were not usable; first: {}", r.rejected.len(), r.rejected[0]));
        }
        entries.push(a);
        self.log(entries);
    }

    /// Keeps everything already stored and slows down.
    pub(crate) fn record_failure(&self, id: &str, d: &SourceDescriptor, e: &ConnectorError, now: Timestamp, ms: u64) -> AtlasError {
        let error = AtlasError::Unavailable(e.to_string());
        if matches!(e, ConnectorError::Offline) {
            return error; // The operator's choice, not a fault of the source.
        }
        let Ok(mut h) = self.health(id) else { return error };
        h.consecutive_failures += 1;
        h.last_error = Some(e.to_string());
        h.suspended_until = match e {
            ConnectorError::RateLimited { retry_after: Some(t) } => Some(now + Duration::seconds(t.as_secs().min(86_400) as i64)),
            // Without a schedule of its own such a source would be asked again by the next look.
            ConnectorError::RateLimited { .. } if d.on_demand.is_some() => {
                Some(now + Duration::minutes(2i64 << h.consecutive_failures.min(4)))
            }
            _ if h.consecutive_failures >= FAILURES_BEFORE_PAUSE => {
                let factor = 1i64 << (h.consecutive_failures - FAILURES_BEFORE_PAUSE).min(8);
                let pause = (d.update_interval_secs.max(60) as i64).saturating_mul(factor).min(3600).max(d.min_interval_secs as i64);
                Some(now + Duration::seconds(pause))
            }
            _ => None,
        };
        let paused = h.suspended_until.map(|t| format!("; next attempt after {}", t.format("%H:%M UTC"))).unwrap_or_default();
        if let Err(e) = self.0.db.note_refresh(&h) {
            tracing::error!("health of {id}: {e}");
        }
        let mut a = Activity::new(Stream::System, "scheduler", "refresh", format!("{} could not be refreshed{paused}", d.name), now);
        a.outcome = Outcome::Failed;
        a.source_id = Some(id.to_owned());
        a.duration_ms = Some(ms);
        a.error = Some(e.to_string());
        self.log(vec![a]);
        error
    }

    pub(crate) async fn refresh_due(&self) {
        if let Err(e) = self.catch_up() {
            tracing::error!("stored decisions: {e}");
        }
        if self.0.network.is_offline() {
            return;
        }
        let now = self.now();
        let due = self.blocking(move |atlas| {
            let mut due = Vec::new();
            for e in atlas.entries() {
                let d = e.connector.descriptor();
                let h = atlas.health(&d.id)?;
                let scheduled = !d.hosts.is_empty() && d.on_demand.is_none();
                if h.enabled && scheduled && next_refresh(d, &h, now) <= now && !e.queued.swap(true, Ordering::Relaxed) {
                    due.push(e);
                }
            }
            Ok(due)
        });
        let due = match due.await {
            Ok(d) => d,
            Err(e) => return tracing::error!("scheduler: {e}"),
        };
        use futures_util::StreamExt;
        // Failures are already in the journal and in the source's status.
        futures_util::stream::iter(due)
            .for_each_concurrent(PARALLEL_REFRESHES, |e| async move {
                drop(self.refresh(&e.connector.descriptor().id).await);
                e.queued.store(false, Ordering::Relaxed);
            })
            .await;
    }
}

fn next_refresh(d: &SourceDescriptor, h: &HealthRow, now: Timestamp) -> Timestamp {
    let regular =
        h.last_attempt.map_or(now, |t| t + Duration::seconds(d.update_interval_secs as i64 + jitter_secs(&d.id, d.update_interval_secs)));
    h.suspended_until.map_or(regular, |s| s.max(regular))
}
