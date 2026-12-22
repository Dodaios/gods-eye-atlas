//! One connector, imported on its own: no database, no server, no interface.
//!
//! Lists the newest Sentinel-2 scenes of the areas the connector watches:
//! `cargo run -p standalone-connector`

use atlas_connector::{Connector, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_sentinel2::SentinelScenes;
use std::error::Error;
use std::time::SystemTime;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let source = SentinelScenes::default();
    let d = source.descriptor();
    println!("{} by {}\nLicence: {}\n", d.name, d.provider, d.license.name);

    // The fetcher reaches only the hosts the connector declares.
    let http = Fetcher::new(NetworkPolicy::new(false), d.hosts.clone(), FetcherConfig::default())?;
    let ctx = FetchContext { http, now: SystemTime::now().into() };
    if let FetchOutcome::Updated(batch) = source.fetch(&ctx).await? {
        let mut scenes = batch.records;
        scenes.sort_by_key(|r| std::cmp::Reverse(r.event_time));
        for r in scenes.iter().take(10) {
            println!("{}  {}", r.event_time.format("%Y-%m-%d %H:%M UTC"), r.title);
        }
        println!("\n{} scenes, {}", scenes.len(), d.license.attribution);
    }
    Ok(())
}
