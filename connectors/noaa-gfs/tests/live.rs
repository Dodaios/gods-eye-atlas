//! Checks the current forecast against physics. Run with `cargo test -- --ignored --nocapture`.

use atlas_connector::domain::*;
use atlas_connector::{Connector, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_noaa_gfs::{HOURS_AHEAD, NoaaGfs};

/// Smallest, area-weighted mean, and largest value between two latitudes.
fn stats(g: &Grid, south: f64, north: f64) -> (f64, f64, f64) {
    let (mut min, mut max, mut sum, mut weight) = (f64::MAX, f64::MIN, 0.0, 0.0);
    for (row, values) in g.values.chunks_exact(g.width as usize).enumerate() {
        let lat = 90.0 - row as f64;
        if lat < south || lat > north {
            continue;
        }
        for v in &values[..360] {
            let v = f64::from(*v);
            assert!(v.is_finite(), "{} has a gap at row {row}", g.metric);
            (min, max) = (min.min(v), max.max(v));
            sum += v * lat.to_radians().cos();
            weight += lat.to_radians().cos();
        }
    }
    (min, sum / weight, max)
}

#[tokio::test]
#[ignore = "needs network"]
async fn the_current_forecast_is_physically_plausible() {
    let c = NoaaGfs::default();
    let http = Fetcher::new(NetworkPolicy::new(false), c.descriptor().hosts.clone(), FetcherConfig::default()).unwrap();
    let ctx = FetchContext { http, now: Utc::now() };
    let FetchOutcome::Updated(b) = c.fetch(&ctx).await.unwrap() else { panic!("the first refresh always delivers") };
    println!("run {} at {}, {:?}", b.data_timestamp.unwrap(), ctx.now, ctx.http.usage().snapshot());
    assert_eq!(b.rejected, Vec::<String>::new());
    assert_eq!(b.grids.len(), 6 * HOURS_AHEAD.len());
    assert!(ctx.now - b.data_timestamp.unwrap() < Duration::hours(12));

    for g in &b.grids {
        let (min, mean, max) = stats(g, -90.0, 90.0);
        println!("{:<19} {} min {min:9.3} mean {mean:9.3} max {max:9.3} {}", g.metric, g.valid_at.format("%d %Hz"), g.unit);
        assert!(g.values.chunks_exact(361).all(|row| row[0] == row[360]), "the seam is closed");
        match g.metric.as_str() {
            "temperature_2m" => {
                assert!((5.0..20.0).contains(&mean) && min > -90.0 && max < 57.0);
                let tropics = stats(g, -10.0, 10.0).1;
                assert!(tropics > 20.0 && stats(g, 80.0, 90.0).1 < tropics - 15.0 && stats(g, -90.0, -80.0).1 < tropics - 15.0);
            }
            "pressure_msl" => assert!(min > 900.0 && max < 1085.0 && (1005.0..1020.0).contains(&mean)),
            "wind_speed_10m" => assert!(min >= 0.0 && max < 75.0 && (4.0..10.0).contains(&mean)),
            // The global mean is about 1 m per year, which is 0.11 mm/h.
            "precipitation_rate" => assert!(min >= 0.0 && max < 200.0 && (0.05..0.25).contains(&mean)),
            _ => assert!(min < 0.0 && max > 0.0 && mean.abs() < 3.0),
        }
    }
    assert!(matches!(c.fetch(&ctx).await.unwrap(), FetchOutcome::NotModified));
    println!("after a second refresh {:?}", ctx.http.usage().snapshot());
}
