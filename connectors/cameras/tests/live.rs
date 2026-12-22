//! Asks the five operators once: `cargo test -p atlas-connector-cameras --test live -- --ignored --nocapture`

use atlas_connector::domain::Utc;
use atlas_connector::{Connector, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_cameras::*;

/// The list and one picture of each. Of the picture only format and size are looked at.
#[tokio::test]
#[ignore = "needs the network"]
async fn all_five_lists_and_one_picture_each() {
    let sources: [Box<dyn Connector>; 5] = [
        Box::new(NycCameras::default()),
        Box::new(LondonCameras::default()),
        Box::new(FinlandRoadCameras::default()),
        Box::new(CaliforniaCameras::default()),
        Box::new(SingaporeCameras::default()),
    ];
    let mut problems = vec![];
    for c in sources {
        let d = c.descriptor();
        let http = Fetcher::new(NetworkPolicy::new(false), d.hosts.clone(), FetcherConfig::default()).unwrap();
        let ctx = FetchContext { http, now: Utc::now() };
        let batch = match c.fetch(&ctx).await {
            Ok(FetchOutcome::Updated(b)) if !b.records.is_empty() => b,
            other => {
                problems.push(format!("{}: {:?}", d.id, other.map(|_| "no cameras")));
                continue;
            }
        };
        println!("{}: {} cameras, complete {}, rejected {:?}", d.id, batch.records.len(), batch.complete, batch.rejected);
        let address = batch.records[0].attributes["picture_url"].as_str().unwrap();
        match ctx.http.get(address).await {
            Ok(b) if b.starts_with(&[0xff, 0xd8, 0xff]) || b.starts_with(b"\x89PNG") || b.starts_with(b"GIF8") => {
                println!("  picture: {} bytes", b.len())
            }
            Ok(b) => problems.push(format!("{address}: {} bytes that are no picture", b.len())),
            Err(e) => problems.push(format!("{address}: {e}")),
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}
