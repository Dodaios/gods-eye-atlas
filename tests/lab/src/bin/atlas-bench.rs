//! Measures an installation filled with invented events, through the same interface the page uses:
//!
//!   cargo run --release -p atlas-lab --bin atlas-bench -- --atlas target/release/atlas
//!
//! Every number is one of this machine. Compare runs only with each other.

use atlas_connector::{Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use atlas_connector_usgs::UsgsEarthquakes;
use atlas_core::domain::*;
use atlas_core::{Atlas, MemorySecrets, Options};
use chrono::{Duration, Utc};
use clap::Parser;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

#[derive(Parser)]
struct Args {
    #[arg(long, value_delimiter = ',', default_value = "1000,10000,100000,1000000")]
    sizes: Vec<usize>,
    /// Requests per kind of question.
    #[arg(long, default_value_t = 200)]
    requests: usize,
    /// The release build of the server.
    #[arg(long, default_value = "target/release/atlas")]
    atlas: PathBuf,
    /// Only fills this new folder with the first size, for looking at it in a browser.
    #[arg(long)]
    fill: Option<PathBuf>,
}

/// Reproducible numbers between 0 and 1.
struct Dice(u64);
impl Dice {
    fn roll(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
}

const REGIONS: &[&str] = &[
    "Honshu",
    "Kuril Islands",
    "Aleutian Islands",
    "Alaska",
    "California",
    "Guerrero",
    "Atacama",
    "Reykjanes",
    "Peloponnese",
    "Marmara",
    "Hindu Kush",
    "Sumatra",
    "Mindanao",
    "Vanuatu",
    "Fiji",
    "Kermadec Islands",
];

/// Up to 100 000 events lie within the last 30 days, as on the map; more reach back five years.
fn events(n: usize) -> impl Iterator<Item = Record> {
    let mut dice = Dice(7);
    let now = Utc::now();
    let days = if n > 100_000 { 5.0 * 365.0 } else { 30.0 };
    (0..n).map(move |i| {
        let at = now - Duration::milliseconds((dice.roll() * days * 86_400_000.0) as i64);
        let magnitude = (-(1.0 - dice.roll()).ln() * 0.9 + 1.0).min(8.9);
        let region = REGIONS[(dice.roll() * REGIONS.len() as f64) as usize];
        let title = format!("M {magnitude:.1} - {:.0} km from Station {} {region}", dice.roll() * 200.0, i % 5000);
        let mut r = Record::new("usgs-earthquakes", format!("bench{i}"), kinds::EARTHQUAKE, title, at, now);
        r.geometry = Some(Geometry::Point([dice.roll() * 360.0 - 180.0, (dice.roll() * 2.0 - 1.0).asin().to_degrees()]));
        r.value = Some((magnitude * 10.0).round() / 10.0);
        r.unit = Some("mb".into());
        r.with_attr("depth_km", (dice.roll() * 6000.0).round() / 10.0).with_attr("status", "reviewed").with_attr("network", "us")
    })
}

struct Silent(SourceDescriptor);
#[async_trait]
impl Connector for Silent {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.0
    }
    async fn fetch(&self, _: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        Ok(FetchOutcome::NotModified)
    }
}

fn fill(dir: &Path, n: usize) -> anyhow::Result<f64> {
    let source = Arc::new(Silent(UsgsEarthquakes::default().descriptor().clone())) as Arc<dyn Connector>;
    let atlas = Atlas::open(Options { connectors: vec![source], secrets: Arc::new(MemorySecrets::default()), ..Options::new(dir) })?;
    let started = Instant::now();
    let mut all = events(n);
    loop {
        let batch: Vec<_> = all.by_ref().take(5000).collect();
        if batch.is_empty() {
            break;
        }
        atlas.db().ingest_records(&batch, Utc::now())?;
    }
    Ok(n as f64 / started.elapsed().as_secs_f64())
}

/// 50th and 95th percentile in milliseconds, and the size of an answer.
async fn measure(client: &reqwest::Client, n: usize, mut url: impl FnMut(&mut Dice) -> String) -> anyhow::Result<(f64, f64, usize)> {
    let mut dice = Dice(11);
    let (mut times, mut bytes) = (Vec::with_capacity(n), 0);
    for _ in 0..n {
        let u = url(&mut dice);
        let started = Instant::now();
        let r = client.get(&u).send().await?;
        anyhow::ensure!(r.status().is_success(), "{u}: {}", r.status());
        bytes += r.bytes().await?.len();
        times.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    Ok((times[n / 2], times[(n * 95).div_ceil(100) - 1], bytes / n))
}

fn memory(pid: u32) -> Option<f64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kb = s.lines().find_map(|l| l.strip_prefix("VmRSS:"))?.trim().split(' ').next()?.parse::<f64>().ok()?;
    Some(kb / 1024.0)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    if let (Some(dir), Some(n)) = (&args.fill, args.sizes.first()) {
        fill(dir, *n)?;
        return Ok(());
    }
    let client = reqwest::Client::builder().no_proxy().build()?;
    println!(
        "| Events | Stored per s | Database MB | Start ms | Text p50/p95 ms | Place and time p50/p95 | Next page p50/p95 | World layer p50/p95 (kB) | Zoomed layer p50/p95 (kB) | Memory MB |"
    );
    println!("|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    for n in args.sizes {
        let dir = tempfile::tempdir()?;
        let rate = fill(dir.path(), n)?;
        let size: u64 = std::fs::read_dir(dir.path())?.filter_map(|f| Some(f.ok()?.metadata().ok()?.len())).sum();

        let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let base = format!("http://127.0.0.1:{port}");
        let started = Instant::now();
        let mut server = std::process::Command::new(&args.atlas)
            .args(["serve", "--offline", "--addr", &format!("127.0.0.1:{port}")])
            .env("ATLAS_DATA_DIR", dir.path())
            .env("ATLAS_LOG", "error")
            .spawn()?;
        // Ready means that the list of layers can be answered.
        while !client.get(format!("{base}/api/v1/layers")).send().await.is_ok_and(|r| r.status().is_success()) {
            anyhow::ensure!(server.try_wait()?.is_none() && started.elapsed().as_secs() < 60, "the server did not start");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let start = started.elapsed().as_secs_f64() * 1000.0;

        let layers: serde_json::Value = serde_json::from_slice(&client.get(format!("{base}/api/v1/layers")).send().await?.bytes().await?)?;
        let layer = layers.as_array().and_then(|l| l.iter().find(|l| l["source_id"] == "usgs-earthquakes")).expect("the layer")["id"]
            .as_str()
            .expect("an id")
            .to_owned();
        let k = args.requests;
        let text = measure(&client, k, |d| {
            let region = REGIONS[(d.roll() * REGIONS.len() as f64) as usize].replace(' ', "%20");
            format!("{base}/api/v1/records?limit=50&text={region}%20{}", (d.roll() * 5000.0) as u32)
        })
        .await?;
        let area = |d: &mut Dice, w: f64| {
            let (x, y) = (d.roll() * (360.0 - w) - 180.0, d.roll() * (140.0 - w / 2.0) - 70.0);
            format!("{x:.2},{y:.2},{:.2},{:.2}", x + w, y + w / 2.0)
        };
        let from = (Utc::now() - Duration::days(7)).format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let place = measure(&client, k, |d| {
            format!("{base}/api/v1/records?kinds=earthquake&min_value=2.5&limit=100&from={from}&bbox={}", area(d, 30.0))
        })
        .await?;
        let first: serde_json::Value =
            serde_json::from_slice(&client.get(format!("{base}/api/v1/records?limit=100")).send().await?.bytes().await?)?;
        let next = first["next"].as_str().unwrap_or_default().to_owned();
        let page = measure(&client, k, |_| format!("{base}/api/v1/records?limit=100&cursor={next}")).await?;
        let world = measure(&client, k.min(50), |_| format!("{base}/api/v1/layers/{layer}?window_hours=720&bbox=-180,-90,180,90")).await?;
        let zoomed = measure(&client, k, |d| format!("{base}/api/v1/layers/{layer}?window_hours=720&bbox={}", area(d, 20.0))).await?;
        let memory = memory(server.id()).map_or("–".into(), |m| format!("{m:.0}"));
        server.kill()?;
        server.wait()?;
        println!(
            "| {n} | {rate:.0} | {:.0} | {start:.0} | {:.1} / {:.1} | {:.1} / {:.1} | {:.1} / {:.1} | {:.1} / {:.1} ({}) | {:.1} / {:.1} ({}) | {memory} |",
            size as f64 / 1e6,
            text.0,
            text.1,
            place.0,
            place.1,
            page.0,
            page.1,
            world.0,
            world.1,
            world.2 / 1000,
            zoomed.0,
            zoomed.1,
            zoomed.2 / 1000,
        );
    }
    Ok(())
}
