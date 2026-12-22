use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_sentinel2::{Area, Scene, SentinelScenes};
use serde_json::{Value, json};
use wiremock::matchers::{path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The STAC item of `S2B_11SQA_20261215_0_L2A`, with links and most assets removed.
const ITEM: &str = include_str!("fixtures/S2B_11SQA_20261215_0_L2A.json");
const TILE: &str = "sentinel-s2-l2a-cogs/11/S/QA";

struct Setup {
    server: MockServer,
    connector: SentinelScenes,
    http: Fetcher,
}

impl Setup {
    async fn new() -> Self {
        let server = MockServer::start().await;
        let area =
            Area { name: "Lake Mead".into(), tile: "11SQA".into(), bbox: BBox { west: -114.75, south: 36.0, east: -114.0, north: 36.5 } };
        let connector = SentinelScenes::with_base_url(&server.uri(), "127.0.0.1", vec![area]);
        let http = Fetcher::new(NetworkPolicy::new(false), connector.descriptor().hosts.clone(), FetcherConfig::default()).unwrap();
        Setup { server, connector, http }
    }

    async fn list(&self, month: &str, ids: &[&str]) {
        let prefixes: String =
            ids.iter().map(|id| format!("<CommonPrefixes><Prefix>{TILE}/{month}/{id}/</Prefix></CommonPrefixes>")).collect();
        let body = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>sentinel-cogs</Name><KeyCount>{}</KeyCount><Delimiter>/</Delimiter><IsTruncated>false</IsTruncated>{prefixes}</ListBucketResult>"#,
            ids.len()
        );
        Mock::given(path("/"))
            .and(query_param("prefix", format!("{TILE}/{month}/")))
            .respond_with(ResponseTemplate::new(200).set_body_string(body))
            .with_priority(1)
            .mount(&self.server)
            .await;
    }

    async fn item(&self, month: &str, id: &str, change: impl Fn(&mut Value)) {
        let mut item: Value = serde_json::from_str(ITEM).unwrap();
        item["id"] = id.into();
        change(&mut item);
        let p = format!("/{TILE}/{month}/{id}/{id}.json");
        Mock::given(path(p)).respond_with(ResponseTemplate::new(200).set_body_json(item)).mount(&self.server).await;
    }

    async fn fetch(&self, now: &str) -> Result<Option<Batch>, ConnectorError> {
        match self.connector.fetch(&FetchContext { http: self.http.clone(), now: now.parse().unwrap() }).await? {
            FetchOutcome::Updated(b) => Ok(Some(b)),
            FetchOutcome::NotModified => Ok(None),
        }
    }
}

#[tokio::test]
async fn a_scene_becomes_a_record_with_footprint_clouds_and_links() {
    let s = Setup::new().await;
    s.list("2026/12", &["S2B_11SQA_20261215_0_L2A"]).await;
    s.list("2026/11", &[]).await;
    s.item("2026/12", "S2B_11SQA_20261215_0_L2A", |_| ()).await;
    let b = s.fetch("2026-12-22T08:00:00Z").await.unwrap().unwrap();
    let r = &b.records[0];
    assert_eq!(r.id, "sentinel2-scenes:S2B_11SQA_20261215_0_L2A");
    assert_eq!(r.title, "Sentinel-2B scene – Lake Mead");
    assert_eq!(r.event_time.to_rfc3339(), "2026-12-15T18:34:11.233+00:00");
    assert_eq!((r.value, r.unit.as_deref()), (Some(0.0), Some("% cloud")));
    assert_eq!(r.attributes["cloud_cover"], 0.031616);
    assert_eq!(r.attributes["tile"], "11SQA");
    let Some(Geometry::Polygon(rings)) = &r.geometry else { panic!("{:?}", r.geometry) };
    assert_eq!(rings[0].len(), 5);
    let folder = "https://sentinel-cogs.s3.us-west-2.amazonaws.com/sentinel-s2-l2a-cogs/11/S/QA/2026/12/S2B_11SQA_20261215_0_L2A";
    for (key, file) in [("thumbnail_url", "preview.jpg"), ("scl_url", "SCL.tif"), ("visual_url", "TCI.tif")] {
        assert_eq!(r.attributes[key], format!("{folder}/{file}"));
    }
    // The satellite saw the whole tile this time, so the outline of the provider, which starts in the
    // north-west and runs the other way round, has the corners of the picture. Five metres are half
    // a pixel.
    let corners: Vec<[f64; 2]> = serde_json::from_value(r.attributes["image_corners"].clone()).unwrap();
    for (corner, seen) in corners.iter().zip([rings[0][0], rings[0][3], rings[0][2], rings[0][1]]) {
        assert!((corner[0] - seen[0]).abs() < 5e-5 && (corner[1] - seen[1]).abs() < 5e-5, "{corner:?} {seen:?}");
    }
    assert_eq!(b.data_timestamp, Some(r.event_time));
    let scene = Scene::try_from(r).unwrap();
    assert_eq!((scene.tile.as_str(), scene.acquired), ("11SQA", r.event_time));
}

#[tokio::test]
async fn early_in_a_month_the_previous_one_is_listed_too_and_only_new_scenes_are_read() {
    let s = Setup::new().await;
    s.list("2027/1", &["S2A_11SQA_20270101_0_L2A"]).await;
    s.list("2026/12", &["S2C_11SQA_20261220_0_L2A", "S2B_11SQA_20261225_0_L2A"]).await;
    s.item("2027/1", "S2A_11SQA_20270101_0_L2A", |i| i["properties"]["datetime"] = "2027-01-01T18:34:00Z".into()).await;
    s.item("2026/12", "S2C_11SQA_20261220_0_L2A", |_| ()).await;
    s.item("2026/12", "S2B_11SQA_20261225_0_L2A", |_| ()).await;
    let b = s.fetch("2027-01-02T00:00:00Z").await.unwrap().unwrap();
    let keys: Vec<_> = b.records.iter().map(|r| r.source_key.as_str()).collect();
    assert_eq!(keys, ["S2C_11SQA_20261220_0_L2A", "S2B_11SQA_20261225_0_L2A", "S2A_11SQA_20270101_0_L2A"]);
    let before = s.http.usage().snapshot().requests;
    assert!(s.fetch("2027-01-02T06:00:00Z").await.unwrap().is_none());
    assert_eq!(s.http.usage().snapshot().requests - before, 2, "two listings and no item");
}

#[tokio::test]
async fn an_unreadable_scene_is_reported_and_tried_again() {
    let s = Setup::new().await;
    s.list("2026/12", &["S2B_11SQA_20261215_0_L2A", "S2C_11SQA_20261220_0_L2A", "S2A_11SQA_20261221_0_L2A"]).await;
    s.list("2026/11", &[]).await;
    s.item("2026/12", "S2B_11SQA_20261215_0_L2A", |_| ()).await;
    s.item("2026/12", "S2C_11SQA_20261220_0_L2A", |i| i["properties"]["eo:cloud_cover"] = Value::Null).await;
    // The third folder exists, but its description has not been uploaded yet.
    let b = s.fetch("2026-12-22T08:00:00Z").await.unwrap().unwrap();
    assert_eq!((b.records.len(), b.rejected.len()), (1, 2));
    assert!(b.rejected[0].contains("cloud_cover"), "{:?}", b.rejected);
    s.item("2026/12", "S2A_11SQA_20261221_0_L2A", |_| ()).await;
    let b = s.fetch("2026-12-22T14:00:00Z").await.unwrap().unwrap();
    assert_eq!(b.records.iter().map(|r| r.source_key.as_str()).collect::<Vec<_>>(), ["S2A_11SQA_20261221_0_L2A"]);
}

#[tokio::test]
async fn damaged_items_never_become_records() {
    for (what, change) in [
        ("another scene", (|i| i["id"] = "S2A_11SQA_20200101_0_L2A".into()) as fn(&mut Value)),
        ("no acquisition time", |i| i["properties"]["datetime"] = Value::Null),
        ("a point as footprint", |i| i["geometry"] = json!({"type": "Point", "coordinates": [1.0, 2.0]})),
        ("an open ring", |i| i["geometry"]["coordinates"][0].as_array_mut().unwrap().truncate(4)),
        ("a cloud cover of 900 %", |i| i["properties"]["eo:cloud_cover"] = 900.into()),
    ] {
        let s = Setup::new().await;
        s.list("2026/12", &["S2B_11SQA_20261215_0_L2A"]).await;
        s.list("2026/11", &[]).await;
        s.item("2026/12", "S2B_11SQA_20261215_0_L2A", change).await;
        assert!(matches!(s.fetch("2026-12-22T08:00:00Z").await, Err(ConnectorError::Schema(_))), "{what}");
    }
}

#[tokio::test]
async fn an_answer_that_is_no_listing_is_not_an_empty_archive() {
    let s = Setup::new().await;
    Mock::given(path("/")).respond_with(ResponseTemplate::new(200).set_body_string("<html/>")).mount(&s.server).await;
    assert!(matches!(s.fetch("2026-12-22T08:00:00Z").await, Err(ConnectorError::Schema(_))));
    assert!(matches!(s.connector.scene_ids(&s.http, "../11", 2026, 12).await, Err(ConnectorError::Config(_))));
}

#[test]
fn coverage_is_limited_to_the_selected_areas() {
    let d = SentinelScenes::default().descriptor().clone();
    assert!(d.coverage.bbox.contains([7.85, 50.0]) && !d.coverage.bbox.contains([151.0, -34.0]));
    assert!(d.coverage.description.contains("Lake Mead"));
}
