//! A source under the test's control, and an installation around it.
#![allow(dead_code)]

use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use atlas_core::domain::*;
use atlas_core::*;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

/// The load of the computer that runs the tests must not decide about their outcome.
pub struct Computer(pub Mutex<Load>);

impl LoadProbe for Computer {
    fn load(&self) -> Option<Load> {
        Some(*self.0.lock().unwrap())
    }
}

pub fn calm() -> Arc<Computer> {
    Arc::new(Computer(Mutex::new(Load { free_memory_mb: 8000, total_memory_mb: 16000, cpu_percent: 5.0 })))
}

pub type Answer = Box<dyn FnMut(Timestamp) -> Result<FetchOutcome, ConnectorError> + Send>;

pub struct Fake {
    pub descriptor: SourceDescriptor,
    pub answer: Mutex<Answer>,
}

#[async_trait]
impl Connector for Fake {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        (self.answer.lock().unwrap())(ctx.now)
    }
}

pub fn descriptor(id: &str, kind: &str, policy: DataPolicy) -> SourceDescriptor {
    SourceDescriptor {
        id: id.into(),
        name: format!("Source {id}"),
        version: "1".into(),
        provider: "P".into(),
        provider_url: "https://p.example".into(),
        description: String::new(),
        documentation_url: String::new(),
        license: License { name: "CC0".into(), url: None, attribution: format!("Data from {id}"), attribution_url: None },
        coverage: Coverage { description: "Europe".into(), bbox: BBox { west: -10.0, south: 35.0, east: 40.0, north: 70.0 } },
        kinds: vec![kind.into()],
        update_interval_secs: 600,
        min_interval_secs: 60,
        auth: Auth::None,
        hosts: vec!["p.example".into()],
        policy,
        freshness: Freshness { current_within_secs: 1800, stale_after_secs: 7200 },
        layers: vec![LayerSpec {
            id: format!("{id}-layer"),
            title: id.into(),
            kind: kind.into(),
            group: "g".into(),
            style: LayerStyle { color: "#ffffff".into(), shape: "circle".into(), radius_by_value: vec![], color_by_value: vec![] },
            visible_by_default: true,
            window_hours: Some(168),
            zoom: ZoomRule::default(),
        }],
        lifecycle: Lifecycle::Ready,
        simulated: false,
        keeps: Keeps::default(),
        on_demand: None,
        known_limitations: vec![],
    }
}

pub fn fake(
    d: SourceDescriptor,
    answer: impl FnMut(Timestamp) -> Result<FetchOutcome, ConnectorError> + Send + 'static,
) -> Arc<dyn Connector> {
    Arc::new(Fake { descriptor: d, answer: Mutex::new(Box::new(answer)) })
}

pub fn start() -> Timestamp {
    "2026-12-01T00:00:00Z".parse().unwrap()
}

pub struct Lab {
    pub dir: TempDir,
    pub clock: Arc<SimClock>,
    pub atlas: Atlas,
}

pub fn open(dir: TempDir, clock: Arc<SimClock>, connectors: Vec<Arc<dyn Connector>>) -> Lab {
    open_on(calm(), dir, clock, connectors)
}

pub fn open_on(load: Arc<Computer>, dir: TempDir, clock: Arc<SimClock>, connectors: Vec<Arc<dyn Connector>>) -> Lab {
    let options =
        Options { clock: clock.clone(), connectors, secrets: Arc::new(MemorySecrets::default()), load, ..Options::new(dir.path()) };
    Lab { atlas: Atlas::open(options).unwrap(), dir, clock }
}

pub fn lab(connectors: Vec<Arc<dyn Connector>>) -> Lab {
    open(TempDir::new().unwrap(), SimClock::new(start()), connectors)
}

pub fn quake(source: &str, key: &str, magnitude: f64, depth: f64, at: Timestamp) -> Record {
    Record {
        geometry: Some(Geometry::Point([10.0, 50.0])),
        value: Some(magnitude),
        ..Record::new(source, key, kinds::EARTHQUAKE, format!("M {magnitude} test"), at, at)
    }
    .with_attr("depth_km", depth)
    .with_attr("secret_note", "internal")
}

pub fn records(r: Vec<Record>, now: Timestamp) -> Result<FetchOutcome, ConnectorError> {
    Ok(FetchOutcome::Updated(Batch { records: r, data_timestamp: Some(now), ..Default::default() }))
}
