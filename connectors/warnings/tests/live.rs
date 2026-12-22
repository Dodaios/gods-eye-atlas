//! Asks all three providers once. Run with `cargo test -p atlas-connector-warnings --test live -- --ignored --nocapture`.

use atlas_connector::domain::*;
use atlas_connector::{Connector, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_warnings::{DwdWarnings, GdacsAlerts, UsWeatherAlerts};
use std::collections::BTreeMap;
use std::time::Instant;

#[tokio::test]
#[ignore = "needs network"]
async fn all_three_providers_deliver() {
    let sources: [Box<dyn Connector>; 3] =
        [Box::new(GdacsAlerts::default()), Box::new(UsWeatherAlerts::default()), Box::new(DwdWarnings::default())];
    for c in sources {
        let d = c.descriptor();
        let http = Fetcher::new(NetworkPolicy::new(false), d.hosts.clone(), FetcherConfig::default()).unwrap();
        let (ctx, started) = (FetchContext { http, now: Utc::now() }, Instant::now());
        let FetchOutcome::Updated(b) = c.fetch(&ctx).await.unwrap() else { panic!("the first refresh always delivers") };
        println!("\n{}: {:?} in {:?}, data of {}", d.id, ctx.http.usage().snapshot(), started.elapsed(), b.data_timestamp.unwrap());
        println!("  {} records, {} waiting, complete: {}", b.records.len(), b.unread_keys.len(), b.complete);
        println!("  rejected: {:?}", b.rejected);
        let mut kinds = BTreeMap::new();
        for r in &b.records {
            *kinds.entry((r.value.map(|v| -v as i64), r.title.split(" in ").next().unwrap().to_owned())).or_insert(0) += 1;
        }
        println!("  {kinds:?}");
        let points: Vec<_> = b.records.iter().map(|r| r.geometry.as_ref().unwrap().positions().len()).collect();
        let bytes: usize = b.records.iter().map(|r| serde_json::to_vec(r).unwrap().len()).sum();
        println!("  {bytes} bytes as JSON, {:?} points at most, {} in all", points.iter().max(), points.iter().sum::<usize>());
        if let Some(r) = b.records.first() {
            println!("  {}", serde_json::to_string(&Record { geometry: None, ..r.clone() }).unwrap());
        }

        assert!(b.complete && b.records.iter().all(|r| r.source_id == d.id && d.kinds.contains(&r.kind)));
        assert!(b.records.iter().all(|r| r.geometry.as_ref().is_some_and(|g| g.validate().is_ok())));
        assert!(b.records.iter().all(|r| r.valid_to.is_none_or(|t| t > ctx.now)));
        assert!(ctx.now - b.data_timestamp.unwrap() < Duration::hours(24));
        // Only Germany can be without any warning.
        assert!(!b.records.is_empty() || d.id == "dwd-warnings");
    }
}
