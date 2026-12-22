//! The application behind every interface.
//!
//! REST, MCP, the desktop app and the public export all call the same [`Atlas`]. It decides what an
//! audience may see, refreshes sources, keeps the journal, and runs research. Interfaces translate;
//! they hold no rules of their own.

mod access;
mod ai;
mod boards;
mod catalog;
mod export;
mod forecasts;
mod imagery;
mod integrations;
mod journal;
mod load;
mod look;
mod maintenance;
mod missions;
pub mod places;
mod publish;
mod read;
mod research;
mod secrets;
mod sky;
mod sources;
mod tiles;
mod tools;
mod transport;

pub use access::{Caller, Issued, NewApiKey, NewUser, Permission};
pub use ai::{AiSettings, Answer, Ask, ProviderKind, ProviderSettings, ProviderStatus};
pub use boards::{BoardPatch, BoardView, Comparison, ExportFormat, NodeView};
pub use catalog::{CatalogDataset, CatalogFile, CatalogPage};
pub use export::RecordFormat;
pub use forecasts::{ForecastView, OfficialForecastView};
pub use integrations::{ImportReport, IntegrationPreview, IntegrationView};
pub use journal::ActivityFilter;
pub use load::{Load, LoadLimits, LoadProbe, LoadView, Pressure, SystemLoad};
pub use look::{LookReport, LookState};
pub use missions::{MissionDraft, MissionView};
pub use publish::PublishReport;
pub use read::*;
pub use research::ResearchSettings;
pub use secrets::{EnvSecrets, MemorySecrets, SecretStore};
pub use sources::{RefreshReport, SourceView, builtin_connectors};
pub use tiles::{Background, MapServers, MapSettings};
pub use tools::{ToolInfo, ToolResult};
pub use transport::WeatherBeside;

pub use atlas_ai as models;
pub use atlas_connector::{Connector, NetworkPolicy};
pub use atlas_connector_generic as generic;
pub use atlas_connector_sentinel2::{WaterChange, class as water_class};
pub use atlas_domain as domain;
pub use atlas_storage as storage;

use atlas_domain::{Activity, Duration, Timestamp};
use atlas_storage::{Db, StorageError};
use sources::SourceEntry;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use tokio::sync::broadcast;

#[derive(Debug, Clone, thiserror::Error)]
pub enum AtlasError {
    #[error("{0} was not found")]
    NotFound(String),
    #[error("{0}")]
    Invalid(String),
    #[error("not permitted: {0}")]
    Forbidden(String),
    #[error("{0}")]
    Conflict(String),
    /// Something outside this installation is needed and not there.
    #[error("{0}")]
    Unavailable(String),
    #[error("internal error: {0}")]
    Internal(String),
}

pub type Result<T, E = AtlasError> = std::result::Result<T, E>;

impl From<StorageError> for AtlasError {
    fn from(e: StorageError) -> Self {
        match e {
            StorageError::NotFound(m) => AtlasError::NotFound(m),
            StorageError::Conflict(m) => AtlasError::Conflict(m),
            other => AtlasError::Internal(other.to_string()),
        }
    }
}

impl From<atlas_domain::Denied> for AtlasError {
    fn from(e: atlas_domain::Denied) -> Self {
        AtlasError::Forbidden(e.to_string())
    }
}

/// The only source of the current time, so that days of operation can be tested in seconds.
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        chrono_now()
    }
}

fn chrono_now() -> Timestamp {
    // Microseconds, matching what the database can store.
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    Timestamp::from_timestamp_micros(i64::try_from(t.as_micros()).unwrap_or(0)).unwrap_or_default()
}

/// A clock that only moves when told to.
pub struct SimClock(Mutex<Timestamp>);

impl SimClock {
    pub fn new(start: Timestamp) -> Arc<Self> {
        Arc::new(SimClock(Mutex::new(start)))
    }

    pub fn advance(&self, by: Duration) {
        *self.0.lock().expect("clock lock") += by;
    }
}

impl Clock for SimClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().expect("clock lock")
    }
}

pub struct Options {
    pub data_dir: PathBuf,
    /// Starts without network use and refuses to switch it on.
    pub force_offline: bool,
    pub clock: Arc<dyn Clock>,
    pub secrets: Arc<dyn SecretStore>,
    pub connectors: Vec<Arc<dyn Connector>>,
    pub load: Arc<dyn LoadProbe>,
    /// Where detailed maps come from.
    pub map_servers: MapServers,
}

impl Options {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Options {
            data_dir: data_dir.into(),
            force_offline: false,
            clock: Arc::new(SystemClock),
            secrets: Arc::new(EnvSecrets),
            connectors: builtin_connectors(),
            load: Arc::new(SystemLoad::default()),
            map_servers: MapServers::default(),
        }
    }
}

struct Inner {
    db: Db,
    data_dir: PathBuf,
    force_offline: bool,
    network: NetworkPolicy,
    clock: Arc<dyn Clock>,
    secrets: Arc<dyn SecretStore>,
    load: Arc<dyn LoadProbe>,
    /// The latest state of the computer that was written to the journal.
    pressure: Mutex<Pressure>,
    /// Held while the network switch is read or written, so that no older state is taken over.
    switching: Mutex<()>,
    sources: RwLock<BTreeMap<String, Arc<SourceEntry>>>,
    journal: broadcast::Sender<Activity>,
    tools: tools::Registry,
    sky: sky::Sky,
    looks: look::Looks,
    pictures: imagery::Pictures,
    tiles: tiles::Tiles,
    /// Cancels the model or download a mission is waiting for.
    running: Mutex<BTreeMap<String, atlas_ai::CancellationToken>>,
    /// The latest answers of models, each with who asked.
    answers: Mutex<std::collections::VecDeque<(Option<atlas_domain::Owner>, Answer)>>,
    /// Held while this process looks after the installation; see [`Atlas::is_keeper`].
    lock: OnceLock<std::fs::File>,
    last_maintenance: Mutex<Option<Timestamp>>,
}

/// A handle to one installation; cloning it is cheap.
#[derive(Clone)]
pub struct Atlas(Arc<Inner>);

impl Atlas {
    pub fn open(options: Options) -> Result<Self> {
        let io = |e: std::io::Error| AtlasError::Internal(format!("{}: {e}", options.data_dir.display()));
        atlas_storage::private_dir(&options.data_dir).map_err(io)?;
        let lock = try_lock(&options.data_dir).map_err(io)?.map_or_else(OnceLock::new, OnceLock::from);
        let db = Db::open(&options.data_dir.join("atlas.db"))?;
        let offline = options.force_offline || db.setting::<bool>("offline")?.unwrap_or(false);
        let atlas = Atlas(Arc::new(Inner {
            db,
            data_dir: options.data_dir,
            force_offline: options.force_offline,
            network: NetworkPolicy::new(offline),
            clock: options.clock,
            secrets: options.secrets,
            load: options.load,
            pressure: Mutex::new(Pressure::None),
            switching: Mutex::default(),
            sources: RwLock::default(),
            journal: broadcast::channel(1024).0,
            tools: tools::Registry::new(),
            sky: sky::Sky::new()?,
            looks: Default::default(),
            pictures: Default::default(),
            tiles: tiles::Tiles::new(options.map_servers),
            running: Mutex::default(),
            answers: Mutex::default(),
            lock,
            last_maintenance: Mutex::default(),
        }));
        for c in options.connectors {
            atlas.register(c, None)?;
        }
        atlas.sync_integrations()?;
        if atlas.is_keeper() {
            atlas.recover_missions()?;
        }
        Ok(atlas)
    }

    /// Several processes may open one installation, for example the desktop app and an MCP server
    /// started by some client. The first one is its keeper: only the keeper asks providers on a
    /// schedule and runs missions, so nothing happens twice.
    pub fn is_keeper(&self) -> bool {
        self.0.lock.get().is_some()
    }

    /// Becomes the keeper if there is none any more.
    fn take_over(&self) -> Result<bool> {
        let lock = try_lock(&self.0.data_dir).map_err(|e| AtlasError::Internal(e.to_string()))?;
        let Some(lock) = lock else { return Ok(false) };
        if self.0.lock.set(lock).is_ok() {
            self.sync_integrations()?;
            self.recover_missions()?;
        }
        Ok(true)
    }

    /// `<user data>/gods-eye-atlas`, or `ATLAS_DATA_DIR`. All programs of one person share it.
    pub fn default_data_dir() -> PathBuf {
        let named = std::env::var_os("ATLAS_DATA_DIR").map(PathBuf::from);
        named.or_else(|| Some(dirs::data_dir()?.join("gods-eye-atlas"))).unwrap_or_else(|| "atlas-data".into())
    }

    pub fn now(&self) -> Timestamp {
        self.0.clock.now()
    }

    pub fn db(&self) -> &Db {
        &self.0.db
    }

    pub fn data_dir(&self) -> &Path {
        &self.0.data_dir
    }

    pub fn network(&self) -> &NetworkPolicy {
        &self.0.network
    }

    /// Whether the network was switched off at start and cannot be switched on from inside.
    pub fn offline_is_forced(&self) -> bool {
        self.0.force_offline
    }

    pub fn set_offline(&self, offline: bool, actor: &str) -> Result<()> {
        if !offline && self.0.force_offline {
            return Err(AtlasError::Forbidden("this installation was started without network use".into()));
        }
        let turn = self.0.switching.lock().expect("network lock");
        self.0.db.set_setting("offline", &offline)?;
        self.0.network.set_offline(offline);
        drop(turn);
        let text = if offline { "Network use switched off" } else { "Network use switched on" };
        self.log_system(actor, "network", text);
        Ok(())
    }

    /// Takes over what was decided in another program on the same installation: whether the network
    /// may be used, and which integrations are approved.
    pub fn catch_up(&self) -> Result<()> {
        let turn = self.0.switching.lock().expect("network lock");
        let offline = self.0.force_offline || self.0.db.setting::<bool>("offline")?.unwrap_or(false);
        if offline != self.0.network.is_offline() {
            self.0.network.set_offline(offline);
        }
        drop(turn);
        self.sync_integrations()
    }

    /// Runs `f` where blocking database work is welcome.
    pub async fn blocking<T: Send + 'static>(&self, f: impl FnOnce(&Atlas) -> Result<T> + Send + 'static) -> Result<T> {
        let atlas = self.clone();
        tokio::task::spawn_blocking(move || f(&atlas)).await.map_err(|e| AtlasError::Internal(e.to_string()))?
    }

    /// Does everything that is due. Called every second in operation, and once per step of the
    /// simulated clock in tests.
    pub async fn tick(&self) {
        self.refresh_due().await;
        self.run_due_missions().await;
        self.maintain_if_due().await;
    }

    /// Keeps the installation up to date until `stop` resolves.
    pub async fn run(&self, stop: impl Future<Output = ()>) {
        tokio::pin!(stop);
        if !self.is_keeper() {
            tracing::warn!("another program looks after this installation; this one only reads and answers until that one ends");
            let free = async {
                while !self.take_over().unwrap_or(false) {
                    tokio::time::sleep(TAKE_OVER_CHECK).await;
                }
            };
            tokio::select! {
                () = &mut stop => return,
                () = free => tracing::info!("this program looks after the installation now"),
            }
        }
        let every_second = |atlas: Atlas, job: Job| async move {
            let mut timer = tokio::time::interval(std::time::Duration::from_secs(1));
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                timer.tick().await;
                match job {
                    // Not awaited: one slow provider must not hold up the others.
                    Job::Sources => drop(tokio::spawn({
                        let atlas = atlas.clone();
                        async move { atlas.refresh_due().await }
                    })),
                    Job::Missions => atlas.start_due_missions().await,
                    Job::Maintenance => atlas.maintain_if_due().await,
                }
            }
        };
        // Separate loops: a slow model must not delay the next earthquake.
        tokio::select! {
            () = &mut stop => {}
            () = every_second(self.clone(), Job::Sources) => {}
            () = every_second(self.clone(), Job::Missions) => {}
            () = every_second(self.clone(), Job::Maintenance) => {}
        }
    }
}

const TAKE_OVER_CHECK: std::time::Duration = std::time::Duration::from_secs(2);

/// The lock of an installation, unless another program holds it. It ends with the file handle, so
/// also when a program crashes.
fn try_lock(data_dir: &Path) -> std::io::Result<Option<std::fs::File>> {
    let path = data_dir.join("atlas.lock");
    atlas_storage::private_file(&path)?;
    let file = std::fs::File::options().write(true).open(path)?;
    Ok(file.try_lock().is_ok().then_some(file))
}

#[derive(Clone, Copy)]
enum Job {
    Sources,
    Missions,
    Maintenance,
}

pub(crate) fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", uuid::Uuid::now_v7().simple())
}

/// Trims, and refuses what is empty or longer than `max` characters.
pub(crate) fn checked_text(what: &str, s: &str, max: usize) -> Result<String> {
    let s = s.trim();
    if s.is_empty() {
        return Err(AtlasError::Invalid(format!("{what} must not be empty")));
    }
    if s.chars().count() > max {
        return Err(AtlasError::Invalid(format!("{what} is longer than {max} characters")));
    }
    Ok(s.to_owned())
}
