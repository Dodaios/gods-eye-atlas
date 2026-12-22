//! Reads the real archive. Run with `cargo test -- --ignored --nocapture`.

use atlas_connector::domain::*;
use atlas_connector::{Connector, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_sentinel2::{Area, Scene, SentinelScenes, water_change};

fn setup() -> (SentinelScenes, Fetcher) {
    let c = SentinelScenes::default();
    let http = Fetcher::new(NetworkPolicy::new(false), c.descriptor().hosts.clone(), FetcherConfig::default()).unwrap();
    (c, http)
}

#[tokio::test]
#[ignore = "needs network"]
async fn every_area_has_recent_scenes() {
    let (c, http) = setup();
    let ctx = FetchContext { http, now: Utc::now() };
    let FetchOutcome::Updated(b) = c.fetch(&ctx).await.unwrap() else { panic!("the first refresh always delivers") };
    println!("{} scenes, newest {}, {:?}", b.records.len(), b.data_timestamp.unwrap(), ctx.http.usage().snapshot());
    assert_eq!(b.rejected, Vec::<String>::new());
    assert!(ctx.now - b.data_timestamp.unwrap() < Duration::days(10));
    for area in Area::defaults() {
        let scenes: Vec<_> = b.records.iter().filter(|r| r.attributes["area"] == area.name.as_str()).collect();
        let water = scenes.iter().filter_map(|r| r.attributes["water_percentage"].as_f64()).fold(0.0, f64::max);
        println!("{}: {} scenes, up to {water:.2} % water", area.name, scenes.len());
        assert!(scenes.len() >= 8 && water > 0.1, "{}", area.name);
        let middle = [(area.bbox.west + area.bbox.east) / 2.0, (area.bbox.south + area.bbox.north) / 2.0];
        assert!(scenes.iter().any(|r| r.geometry.as_ref().unwrap().bbox().contains(middle)), "{} is not on its tile", area.name);
    }
    let r = b.records.last().unwrap();
    for url in [r.url.as_deref().unwrap(), r.attributes["thumbnail_url"].as_str().unwrap()] {
        assert!(!ctx.http.get(url).await.unwrap().is_empty());
    }
    assert!(matches!(c.fetch(&ctx).await.unwrap(), FetchOutcome::NotModified));
}

#[tokio::test]
#[ignore = "needs network"]
async fn part_of_lake_mead_lost_water_between_2020_and_2026() {
    let (c, http) = setup();
    let describe = async |id| Scene::try_from(&c.scene(&http, id, Utc::now()).await.unwrap()).unwrap();
    let (a, b) = (describe("S2A_11SQA_20200724_0_L2A").await, describe("S2B_11SQA_20261215_0_L2A").await);
    let before = http.usage().snapshot().bytes;
    let overton_arm = BBox { west: -114.45, south: 36.3, east: -114.3, north: 36.5 };
    let w = water_change(&http, &a, &b, Some(overton_arm)).await.unwrap();
    println!("{} bytes, {}", http.usage().snapshot().bytes - before, serde_json::to_string_pretty(&w).unwrap());
    // Calculated with tifffile, numpy and PROJ from the complete files, which never change.
    assert_eq!((w.pixel_size_m, w.raster.width, w.raster.height), (20.0, 704, 1128));
    assert!((w.gained_km2 - 5.8976).abs() < 1e-6 && (w.lost_km2 - 13.4028).abs() < 1e-6 && (w.compared_km2 - 314.7736).abs() < 1e-6);
}
