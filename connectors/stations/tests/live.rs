//! Fetches the real files. Run with `cargo test -- --ignored --nocapture`.

use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_stations::{AirportWeather, Aurora, OceanBuoys};

async fn fetch(c: &dyn Connector) -> Batch {
    let http = Fetcher::new(NetworkPolicy::new(false), c.descriptor().hosts.clone(), FetcherConfig::default()).unwrap();
    let ctx = FetchContext { http, now: Utc::now() };
    let FetchOutcome::Updated(b) = c.fetch(&ctx).await.unwrap() else { panic!("the first refresh always delivers") };
    println!(
        "{}: {} records, {} grids, {} rejected (first: {:?}), data of {}, {:?}",
        c.descriptor().id,
        b.records.len(),
        b.grids.len(),
        b.rejected.len(),
        b.rejected.first(),
        b.data_timestamp.unwrap(),
        ctx.http.usage().snapshot()
    );
    assert!(ctx.now - b.data_timestamp.unwrap() < Duration::seconds(c.descriptor().freshness.current_within_secs as i64));
    assert!(b.rejected.len() * 50 <= b.records.len().max(50));
    b
}

fn range(b: &Batch, attribute: &str) -> (f64, f64, usize) {
    let v: Vec<f64> = b.records.iter().filter_map(|r| r.attributes.get(attribute)?.as_f64()).collect();
    let out = (v.iter().copied().fold(f64::MAX, f64::min), v.iter().copied().fold(f64::MIN, f64::max), v.len());
    println!("  {attribute}: {out:?}");
    out
}

#[tokio::test]
#[ignore = "needs network"]
async fn the_current_measurements_are_plausible() {
    let b = fetch(&AirportWeather::default()).await;
    assert!(b.records.len() > 3000);
    let (coldest, warmest) = b.records.iter().filter_map(|r| r.value).fold((f64::MAX, f64::MIN), |(a, z), v| (a.min(v), z.max(v)));
    println!("  temperature: {coldest} to {warmest}");
    assert!(coldest > -75.0 && warmest < 57.0 && warmest - coldest > 40.0);
    let (low, high, _) = range(&b, "pressure_hpa");
    assert!(low > 900.0 && high < 1085.0);
    let (_, fastest, _) = range(&b, "wind_speed");
    assert!(fastest < 80.0);
    range(&b, "visibility_km");

    let b = fetch(&OceanBuoys::default()).await;
    assert!(b.records.len() > 400);
    let (_, highest, _) = range(&b, "wave_height_m");
    assert!(highest < 20.0);
    let (coldest, warmest, _) = range(&b, "water_temperature_c");
    assert!(coldest > -3.0 && warmest < 38.0);
    range(&b, "wave_period_s");

    let b = fetch(&Aurora::default()).await;
    let g = &b.grids[0];
    let row = |lat: f64| (0..360).map(|x| g.sample(f64::from(x) - 180.0, lat).unwrap()).fold(0.0, f64::max);
    println!("  issued {}, valid at {}, most at 70° N {} %, 70° S {} %", g.issued, g.valid_at, row(70.0), row(-70.0));
    assert!(row(70.0) > 0.0 && row(-70.0) > 0.0 && row(0.0) == 0.0 && row(20.0) == 0.0);
}
