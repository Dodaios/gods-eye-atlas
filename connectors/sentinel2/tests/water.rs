//! Comparison of real scenes of Lake Mead. The fixtures are the first bytes of two SCL.tif files,
//! which hold all directories and the 320 m and 160 m overviews but no finer pixels.

use atlas_connector::domain::*;
use atlas_connector::{ConnectorError, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_sentinel2::{Scene, WaterChange, class, water_change};
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const JULY_2020: &[u8] = include_bytes!("fixtures/S2A_11SQA_20200724_0_L2A-SCL-overviews.tif");
const DECEMBER_2026: &[u8] = include_bytes!("fixtures/S2B_11SQA_20261215_0_L2A-SCL-overviews.tif");

fn scene(server: &MockServer, id: &str, acquired: &str) -> Scene {
    Scene {
        id: id.into(),
        tile: id.split('_').nth(1).unwrap().into(),
        acquired: acquired.parse().unwrap(),
        scl_url: format!("{}/{id}", server.uri()),
    }
}

async fn serve(server: &MockServer, id: &str, file: Vec<u8>) {
    let answer = move |r: &Request| {
        let range = r.headers["range"].to_str().unwrap().strip_prefix("bytes=").unwrap().split_once('-').unwrap();
        let (a, b): (usize, usize) = (range.0.parse().unwrap(), range.1.parse().unwrap());
        match file.get(a..(b + 1).min(file.len())) {
            Some(part) if !part.is_empty() => ResponseTemplate::new(206).set_body_bytes(part),
            _ => ResponseTemplate::new(416),
        }
    };
    Mock::given(path(format!("/{id}"))).respond_with(answer).mount(server).await;
}

fn http() -> Fetcher {
    Fetcher::new(NetworkPolicy::new(false), vec!["127.0.0.1".into()], FetcherConfig::default()).unwrap()
}

async fn compare(first: Vec<u8>, second: Vec<u8>, bbox: Option<BBox>) -> Result<WaterChange, ConnectorError> {
    let s = MockServer::start().await;
    let a = scene(&s, "S2A_11SQA_20200724_0_L2A", "2020-07-24T18:34:15Z");
    let b = scene(&s, "S2B_11SQA_20261215_0_L2A", "2026-12-15T18:34:11Z");
    serve(&s, &a.id, first).await;
    serve(&s, &b.id, second).await;
    water_change(&http(), &a, &b, bbox).await
}

#[tokio::test]
async fn the_change_between_two_real_scenes_matches_an_independent_calculation() {
    let w = compare(JULY_2020.to_vec(), DECEMBER_2026.to_vec(), None).await.unwrap();
    // Calculated with tifffile, numpy and PROJ, snow and ice left out.
    for (what, value, expected) in [
        ("water in A", w.water_fraction_a, 0.028935),
        ("water in B", w.water_fraction_b, 0.029413),
        ("gained", w.gained_km2, 34.918833),
        ("lost", w.lost_km2, 30.244256),
        ("compared", w.compared_km2, 9_767.464285),
        ("unusable", w.unusable_share, 0.189828),
        ("pixel", w.pixel_size_m, 159.825328),
    ] {
        assert!((value - expected).abs() < 1e-6, "{what}: {value} instead of {expected}");
    }
    let r = &w.raster;
    assert_eq!((r.width, r.height, r.classes.len()), (687, 687, 687 * 687));
    assert!((r.corners[0][0] + 114.752069).abs() < 1e-6 && (r.corners[0][1] - 37.025284).abs() < 1e-6, "{:?}", r.corners);
    assert!((r.corners[2][0] + 113.563414).abs() < 1e-6 && (r.corners[2][1] - 36.007451).abs() < 1e-6, "{:?}", r.corners);
    let gained = r.classes.iter().filter(|c| **c == class::WATER_GAINED).count() as f64;
    assert!((gained * w.pixel_size_m.powi(2) / 1e6 - w.gained_km2).abs() < 1e-6);
    assert_eq!(w.attribution, "Contains modified Copernicus Sentinel data [2020, 2026]");
    assert!(w.limitations[0].starts_with("19 % of the area could not be compared"), "{:?}", w.limitations);
}

#[tokio::test]
async fn swapping_the_scenes_swaps_gain_and_loss() {
    let ab = compare(JULY_2020.to_vec(), DECEMBER_2026.to_vec(), None).await.unwrap();
    let ba = compare(DECEMBER_2026.to_vec(), JULY_2020.to_vec(), None).await.unwrap();
    assert_eq!((ab.gained_km2, ab.lost_km2, ab.compared_km2), (ba.lost_km2, ba.gained_km2, ba.compared_km2));
    let same = compare(JULY_2020.to_vec(), JULY_2020.to_vec(), None).await.unwrap();
    assert_eq!((same.gained_km2, same.lost_km2), (0.0, 0.0));
}

#[tokio::test]
async fn scenes_of_different_tiles_are_refused_without_any_request() {
    let s = MockServer::start().await;
    let (a, b) =
        (scene(&s, "S2A_11SQA_20200724_0_L2A", "2020-07-24T18:34:15Z"), scene(&s, "S2A_32UMA_20261221_1_L2A", "2026-12-21T10:37:01Z"));
    let http = http();
    let e = water_change(&http, &a, &b, None).await.unwrap_err();
    assert!(matches!(&e, ConnectorError::Config(m) if m.contains("different tiles")), "{e}");
    assert_eq!(http.usage().snapshot().requests, 0);
}

#[tokio::test]
async fn an_area_hidden_by_clouds_is_refused() {
    // Tiles of size zero are how a GeoTIFF leaves out empty parts, as at the edge of a pass.
    let mut empty = DECEMBER_2026.to_vec();
    let sizes = [3114u32, 3928, 5457, 2947, 5516, 5057, 3900, 4943, 3535].map(u32::to_le_bytes).concat();
    let at = empty.windows(sizes.len()).position(|w| w == sizes).expect("the tile sizes of the 160 m overview");
    empty[at..at + sizes.len()].fill(0);
    let e = compare(JULY_2020.to_vec(), empty, None).await.unwrap_err();
    assert!(matches!(&e, ConnectorError::Config(m) if m.contains("at least 20 % is needed")), "{e}");
}

#[tokio::test]
async fn pixels_that_cannot_be_read_are_an_error_not_land() {
    // This area is small enough for the 20 m level, whose pixels the fixture does not contain.
    let bbox = BBox { west: -114.45, south: 36.3, east: -114.3, north: 36.5 };
    assert!(compare(JULY_2020.to_vec(), DECEMBER_2026.to_vec(), Some(bbox)).await.is_err());
    let mut damaged = JULY_2020.to_vec();
    damaged[40_000..40_400].fill(0xff);
    assert!(matches!(compare(damaged, DECEMBER_2026.to_vec(), None).await, Err(ConnectorError::Schema(_))));
}

#[tokio::test]
async fn a_damaged_header_is_an_error_never_a_panic() {
    for length in [0, 4, 8, 200, 3000] {
        assert!(compare(JULY_2020[..length].to_vec(), DECEMBER_2026.to_vec(), None).await.is_err(), "{length}");
    }
    for at in (0..3558).step_by(61) {
        let mut damaged = JULY_2020.to_vec();
        damaged[at..at + 4].fill(0xff);
        let _ = compare(damaged, DECEMBER_2026.to_vec(), None).await;
    }
}
