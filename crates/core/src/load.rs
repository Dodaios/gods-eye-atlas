//! How busy the computer is. Work that can wait steps back before the interface gets slow.

use crate::{Atlas, AtlasError, Result};
use atlas_domain::{Activity, Duration, Stream};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

/// Nothing waits longer than this for a quiet moment.
const LONGEST_WAIT: Duration = Duration::hours(1);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
pub struct Load {
    pub free_memory_mb: u64,
    pub total_memory_mb: u64,
    pub cpu_percent: f32,
}

pub trait LoadProbe: Send + Sync {
    /// Nothing if the system does not tell.
    fn load(&self) -> Option<Load>;
}

/// Asks the operating system. In a container its own limit counts.
pub struct SystemLoad(Option<Mutex<System>>);

impl Default for SystemLoad {
    fn default() -> Self {
        let what =
            RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram()).with_cpu(CpuRefreshKind::nothing().with_usage());
        SystemLoad(System::new_with_specifics(what).ok().map(Mutex::new))
    }
}

impl LoadProbe for SystemLoad {
    fn load(&self) -> Option<Load> {
        let mut s = self.0.as_ref()?.lock().expect("load lock");
        s.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        s.refresh_cpu_usage();
        let (mut free, mut total) = (s.available_memory(), s.total_memory());
        if let Some(c) = s.cgroup_limits().filter(|c| c.total_memory > 0 && c.total_memory < total) {
            // Its free memory leaves out what only caches files and is given back when needed.
            (free, total) = (c.total_memory.saturating_sub(c.rss).min(free), c.total_memory);
        }
        Some(Load { free_memory_mb: free / 1_000_000, total_memory_mb: total / 1_000_000, cpu_percent: s.global_cpu_usage() })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LoadLimits {
    /// Missions and their models wait while less memory than this is free.
    pub min_free_memory_mb: u64,
    /// Missions run one after another while the processor is busier than this.
    pub max_cpu_percent: u8,
}

impl Default for LoadLimits {
    fn default() -> Self {
        LoadLimits { min_free_memory_mb: 500, max_cpu_percent: 85 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Pressure {
    None,
    /// The processor is busy: one mission at a time.
    Busy,
    /// Little memory is free: missions wait, and no model is started for them.
    LowMemory,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct LoadView {
    pub limits: LoadLimits,
    pub now: Option<Load>,
    pub pressure: Pressure,
}

impl Atlas {
    pub fn load_limits(&self) -> Result<LoadLimits> {
        Ok(self.0.db.setting("load_limits")?.unwrap_or_default())
    }

    pub fn set_load_limits(&self, l: LoadLimits, actor: &str) -> Result<LoadLimits> {
        if !(10..=100).contains(&l.max_cpu_percent) {
            return Err(AtlasError::Invalid("the limit for the processor has to be between 10 and 100 percent".into()));
        }
        if let Some(total) = self.0.load.load().map(|l| l.total_memory_mb).filter(|total| l.min_free_memory_mb >= *total) {
            return Err(AtlasError::Invalid(format!("this computer has only {total} MB of memory")));
        }
        self.0.db.set_setting("load_limits", &l)?;
        self.log_system(actor, "load_limits", "Limits for background work changed");
        Ok(l)
    }

    pub fn load(&self) -> Result<LoadView> {
        let (limits, now) = (self.load_limits()?, self.0.load.load());
        let pressure = match now {
            Some(n) if n.free_memory_mb < limits.min_free_memory_mb => Pressure::LowMemory,
            Some(n) if n.cpu_percent > f32::from(limits.max_cpu_percent) => Pressure::Busy,
            _ => Pressure::None,
        };
        Ok(LoadView { limits, now, pressure })
    }

    /// How many of the missions that are due may run now, given how long the first one waits already.
    pub(crate) fn room_for_missions(&self, usual: usize, waiting: Duration) -> Result<usize> {
        let l = self.load()?;
        let mut before = self.0.pressure.lock().expect("pressure lock");
        if *before != l.pressure {
            *before = l.pressure;
            let message = match (l.pressure, l.now) {
                (Pressure::Busy, Some(n)) => format!("The processor is {:.0} % busy: missions run one after another", n.cpu_percent),
                (Pressure::LowMemory, Some(n)) => format!("Only {} MB of memory are free: missions wait", n.free_memory_mb),
                _ => "Background work runs as usual again".to_owned(),
            };
            self.log(vec![Activity::new(Stream::System, "scheduler", "load", message, self.now())]);
        }
        Ok(match l.pressure {
            Pressure::None => usual,
            Pressure::Busy => 1,
            Pressure::LowMemory => usize::from(waiting >= LONGEST_WAIT),
        })
    }
}
