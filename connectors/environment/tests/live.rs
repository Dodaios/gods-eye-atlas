//! Fetches the real data. Run with `cargo test -- --ignored --nocapture`.

use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_environment::{ActiveFires, AirQuality, UsRiverGauges};

fn context(c: &dyn Connector) -> FetchContext {
    // One request each: this test must not become a burden for the providers.
    let config = FetcherConfig { attempts: 1, ..Default::default() };
    FetchContext { http: Fetcher::new(NetworkPolicy::new(false), c.descriptor().hosts.clone(), config).unwrap(), now: Utc::now() }
}

fn delivered(c: &dyn Connector, ctx: &FetchContext, answer: Result<FetchOutcome, ConnectorError>) -> Batch {
    let FetchOutcome::Updated(b) = answer.unwrap() else { panic!("the first refresh always delivers") };
    println!(
        "{}: {} records, {} rejected (first: {:?}), data of {}, {:?}",
        c.descriptor().id,
        b.records.len(),
        b.rejected.len(),
        b.rejected.first(),
        b.data_timestamp.unwrap(),
        ctx.http.usage().snapshot()
    );
    assert!(ctx.now - b.data_timestamp.unwrap() < Duration::seconds(c.descriptor().freshness.current_within_secs as i64));
    b
}

fn at_least(b: &Batch, value: f64) -> usize {
    b.records.iter().filter(|r| r.value.is_some_and(|v| v >= value)).count()
}

#[tokio::test]
#[ignore = "needs network"]
async fn the_current_data_is_plausible() {
    let c = ActiveFires::default();
    let ctx = context(&c);
    let b = delivered(&c, &ctx, c.fetch(&ctx).await);
    for [zoom, limit] in &c.descriptor().layers[0].zoom.min_value {
        println!("  from zoom {zoom}: {} fires", at_least(&b, *limit));
    }
    assert!(b.rejected.is_empty() && (3_000..40_000).contains(&b.records.len()));
    assert!((50..2_000).contains(&at_least(&b, 150.0)));

    let c = AirQuality::default();
    let ctx = context(&c);
    let b = delivered(&c, &ctx, c.fetch(&ctx).await);
    let mut values: Vec<f64> = b.records.iter().filter_map(|r| r.value).collect();
    values.sort_by(f64::total_cmp);
    println!("  median {}, a tenth above {}", values[values.len() / 2], values[values.len() * 9 / 10]);
    assert!(b.records.len() > 4_000 && b.rejected.len() * 10 < b.records.len());
    assert!((0.5..60.0).contains(&values[values.len() / 2]));

    let c = UsRiverGauges::default();
    let ctx = context(&c);
    let area = BBox { west: -78.0, south: 38.0, east: -77.0, north: 39.0 };
    let b = delivered(&c, &ctx, c.fetch_area(&ctx, area).await);
    let r = &b.records[0];
    println!("  {}: {:?} {:?} at {}, {:?}", r.title, r.value, r.unit, r.event_time, r.attributes);
    assert!(b.records.len() > 10 && b.records.iter().all(|r| area.contains(r.geometry.as_ref().unwrap().center())));
}
