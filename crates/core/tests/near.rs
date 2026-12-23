//! What appears from closer by: things that move and are never stored, networks of which only the
//! newest state is kept, places that are asked for only when somebody looks, pictures of cameras
//! and detailed maps.

mod common;

use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use atlas_core::domain::*;
use atlas_core::*;
use common::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use tempfile::TempDir;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

const NEW_YORK: BBox = BBox { west: -74.3, south: 40.5, east: -73.7, north: 41.0 };

fn keeping(id: &str, kind: &str, keeps: Keeps, on_demand: Option<OnDemand>) -> SourceDescriptor {
    SourceDescriptor { keeps, on_demand, ..descriptor(id, kind, DataPolicy::open(None)) }
}

fn plane(key: &str, lon: f64, at: Timestamp) -> Moving {
    Moving {
        key: key.into(),
        lon,
        lat: 40.7,
        seen_at: at,
        title: None,
        heading: Some(90.0),
        value: Some(9000.0),
        unit: Some("m".into()),
        attributes: Default::default(),
    }
}

/// Answers for one place and counts how often it was asked.
struct Local {
    descriptor: SourceDescriptor,
    asked: Arc<AtomicU32>,
    fails: bool,
    takes: std::time::Duration,
}

#[async_trait]
impl Connector for Local {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch_area(&self, ctx: &FetchContext, area: BBox) -> Result<FetchOutcome, ConnectorError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(self.takes).await;
        if self.fails {
            return Err(ConnectorError::Timeout);
        }
        let [lon, lat] = area.center();
        let mut b = Batch { data_timestamp: Some(ctx.now), ..Default::default() };
        if self.descriptor.keeps == Keeps::Nothing {
            b.moving = vec![plane("abc123", lon, ctx.now)];
        } else {
            let r = Record::new(&self.descriptor.id, format!("{lon}/{lat}"), &self.descriptor.kinds[0], "Gauge", ctx.now, ctx.now);
            b.records = vec![Record { geometry: Some(Geometry::Point([lon, lat])), value: Some(1.0), ..r }];
        }
        Ok(FetchOutcome::Updated(b))
    }
}

fn local(id: &str, keeps: Keeps, rule: OnDemand, fails: bool) -> (Arc<dyn Connector>, Arc<AtomicU32>) {
    let asked = Arc::new(AtomicU32::new(0));
    (
        Arc::new(Local { descriptor: keeping(id, "aircraft", keeps, Some(rule)), asked: asked.clone(), fails, takes: Default::default() }),
        asked,
    )
}

fn features(l: &Lab, layer: &str, q: LayerQuery) -> LayerData {
    l.atlas.layer_data(&Viewer::OPERATOR, layer, &q).unwrap()
}

#[tokio::test]
async fn what_moves_is_shown_and_leaves_no_trace() {
    let sky = fake(keeping("sky", "aircraft", Keeps::Nothing, None), |now| {
        let lon = (now - start()).num_minutes() as f64 / 60.0;
        Ok(FetchOutcome::Updated(Batch { moving: vec![plane("abc123", lon, now)], data_timestamp: Some(now), ..Default::default() }))
    });
    let l = lab(vec![sky]);
    l.atlas.tick().await;
    let first = features(&l, "sky-layer", LayerQuery::default());
    assert_eq!((first.total, first.note, first.features[0]["properties"]["heading"].as_f64()), (1, LayerNote::Data, Some(90.0)));
    let id = first.features[0]["properties"]["id"].as_str().unwrap().to_owned();
    assert!(!id.contains("abc123"), "the address of an aircraft is not told");
    let r = l.atlas.moving_record(&Viewer::OPERATOR, &id).unwrap().unwrap();
    assert_eq!((r.record.kind.as_str(), r.record.value), ("aircraft", Some(9000.0)));
    assert!(l.atlas.record(&Viewer::OPERATOR, &id).is_err(), "what tools and boards read does not know it");

    l.clock.advance(Duration::minutes(12));
    l.atlas.tick().await;
    let next = features(&l, "sky-layer", LayerQuery::default());
    assert_eq!((next.total, next.features[0]["properties"]["id"].as_str()), (1, Some(id.as_str())), "the same one, somewhere else");
    assert_ne!(first.features[0]["geometry"], next.features[0]["geometry"]);

    // Nowhere else is anything of it: no past, no list, no search, no board, no tool.
    let past = features(&l, "sky-layer", LayerQuery { at: Some(start()), ..Default::default() });
    assert_eq!((past.total, past.note), (0, LayerNote::NotKept));
    assert!(l.atlas.records(&Viewer::OPERATOR, &RecordFilter::default()).unwrap().items.is_empty());
    let board = l.atlas.create_board("B", "", "ada").unwrap();
    assert!(l.atlas.pin_record(&Viewer::OPERATOR, &board.id, &id, [0.0, 0.0], "ada").is_err());
    let told = l.atlas.activity(&Viewer::OPERATOR, &ActivityFilter::default()).unwrap();
    assert!(told.iter().all(|a| a.record_id.is_none() && a.position.is_none()), "{told:?}");
    drop(l.atlas.backup(None, "ada").unwrap());
    for f in std::fs::read_dir(l.dir.path()).unwrap().flatten().filter(|f| f.path().is_file()) {
        let bytes = std::fs::read(f.path()).unwrap();
        for secret in [b"abc123".as_slice(), id.split(':').nth(1).unwrap().as_bytes()] {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret), "{:?} holds a trace", f.file_name());
        }
    }
    // Another start of the program uses other numbers.
    let Lab { dir, clock, atlas } = l;
    drop(atlas);
    let sky = fake(keeping("sky", "aircraft", Keeps::Nothing, None), |now| {
        Ok(FetchOutcome::Updated(Batch { moving: vec![plane("abc123", 1.0, now)], ..Default::default() }))
    });
    clock.advance(Duration::minutes(12));
    let l = open(dir, clock, vec![sky]);
    assert_eq!(features(&l, "sky-layer", LayerQuery::default()).total, 0, "nothing was kept");
    l.atlas.tick().await;
    assert_ne!(features(&l, "sky-layer", LayerQuery::default()).features[0]["properties"]["id"], id.as_str());
    // Old reports go away by themselves when no newer one comes.
    l.clock.advance(Duration::hours(3));
    assert_eq!(features(&l, "sky-layer", LayerQuery::default()).total, 0);
}

#[tokio::test]
async fn a_place_is_asked_about_once_for_everybody_and_not_too_often() {
    let rule = OnDemand { cell_deg: 2.0, keep_secs: 60, per_day: 5 };
    let (planes, asked) = local("near", Keeps::Nothing, rule, false);
    let l = lab(vec![planes]);
    l.atlas.tick().await;
    assert_eq!(asked.load(Ordering::SeqCst), 0, "nobody looks, nobody is asked");
    assert!(l.atlas.refresh("near").await.is_err());
    let look = async |b: BBox| l.atlas.look_at(&Viewer::OPERATOR, "near-layer", b).await.unwrap().state;
    let (a, b) = tokio::join!(look(NEW_YORK), look(NEW_YORK));
    assert_eq!(
        ([a, b].iter().filter(|s| **s == LookState::Updated).count(), asked.load(Ordering::SeqCst)),
        (1, 1),
        "two people, one question"
    );
    assert_eq!(
        features(
            &l,
            "near-layer",
            LayerQuery { bbox: Some(BBox { west: -76.0, south: 40.0, east: -72.0, north: 42.0 }), ..Default::default() }
        )
        .total,
        1
    );
    assert_eq!(
        features(
            &l,
            "near-layer",
            LayerQuery { bbox: Some(BBox { west: 5.0, south: 40.0, east: 9.0, north: 42.0 }), ..Default::default() }
        )
        .total,
        0
    );
    l.clock.advance(Duration::seconds(61));
    assert_eq!(look(NEW_YORK).await, LookState::Updated);
    for _ in 0..3 {
        l.clock.advance(Duration::seconds(61));
        look(NEW_YORK).await;
    }
    l.clock.advance(Duration::seconds(61));
    assert_eq!((look(NEW_YORK).await, asked.load(Ordering::SeqCst)), (LookState::LimitReached, 5), "as agreed for one day");
    l.clock.advance(Duration::days(1));
    assert_eq!(look(NEW_YORK).await, LookState::Updated);

    l.atlas.set_offline(true, "ada").unwrap();
    l.clock.advance(Duration::seconds(61));
    assert_eq!(look(NEW_YORK).await, LookState::Offline);
    l.atlas.set_offline(false, "ada").unwrap();
    l.atlas.set_source_enabled("near", false, "ada").unwrap();
    assert_eq!(features(&l, "near-layer", LayerQuery::default()).total, 0, "switched off means gone");
    assert_eq!((look(NEW_YORK).await, asked.load(Ordering::SeqCst)), (LookState::Paused, 6));
}

#[tokio::test]
async fn several_cells_fill_a_view_and_a_failing_provider_gets_a_rest() {
    let rule = OnDemand { cell_deg: 1.0, keep_secs: 900, per_day: 100 };
    let (gauges, asked) = local("gauges", Keeps::Latest, rule, false);
    let (broken, broken_asked) = local("broken", Keeps::Latest, rule, true);
    let l = lab(vec![gauges, broken]);
    let view = BBox { west: -74.6, south: 40.2, east: -73.4, north: 41.3 };
    l.atlas.look_at(&Viewer::OPERATOR, "gauges-layer", view).await.unwrap();
    assert_eq!((asked.load(Ordering::SeqCst), features(&l, "gauges-layer", LayerQuery::default()).total), (4, 4));
    for _ in 0..10 {
        let r = l.atlas.look_at(&Viewer::OPERATOR, "broken-layer", view).await.unwrap();
        assert!(matches!(r.state, LookState::Failed | LookState::Paused), "{r:?}");
        l.clock.advance(Duration::seconds(5));
    }
    let n = broken_asked.load(Ordering::SeqCst);
    assert!(n < 10, "asked {n} times although it never answered");
    let status = l.atlas.sources(&Viewer::OPERATOR).unwrap().into_iter().find(|s| s.descriptor.id == "broken").unwrap().status;
    assert!(status.last_error.is_some() && status.next_refresh.is_none());
}

#[tokio::test]
async fn of_large_networks_only_the_newest_state_is_kept() {
    let station = |key: &str, value: f64, now: Timestamp| Record {
        geometry: Some(Geometry::Point([10.0, 50.0])),
        value: Some(value),
        ..Record::new("net", key, "air_quality", format!("Station {key}"), now, now)
    };
    let net = fake(keeping("net", "air_quality", Keeps::Latest, None), move |now| {
        let hours = (now - start()).num_hours() as f64;
        let mut records = vec![station("a", hours, now)];
        if hours < 2.0 {
            records.push(station("gone", 1.0, now));
        }
        Ok(FetchOutcome::Updated(Batch { records, complete: true, data_timestamp: Some(now), ..Default::default() }))
    });
    let l = lab(vec![net]);
    l.atlas.tick().await;
    for _ in 0..5 {
        l.clock.advance(Duration::hours(1));
        l.atlas.tick().await;
    }
    let r = l.atlas.record(&Viewer::OPERATOR, "net:a").unwrap();
    assert_eq!((r.record.value, r.revision, l.atlas.revisions(&Viewer::OPERATOR, "net:a").unwrap().len()), (Some(5.0), 1, 1));
    assert!(l.atlas.record(&Viewer::OPERATOR, "net:gone").is_err(), "nothing stays of a station that is not there any more");
    let q = RecordFilter { text: Some("station".into()), ..Default::default() };
    assert_eq!(l.atlas.records(&Viewer::OPERATOR, &q).unwrap().items.len(), 1, "it can still be found");
    let past = features(&l, "net-layer", LayerQuery { at: Some(start() + Duration::hours(1)), ..Default::default() });
    assert_eq!((past.total, past.note), (0, LayerNote::NotKept));
    let told = l.atlas.activity(&Viewer::OPERATOR, &ActivityFilter::default()).unwrap();
    assert!(told.iter().all(|a| a.operation == "refresh" || a.record_id.is_none()), "no news about every value: {told:?}");
}

/// The smallest picture there is.
fn jpeg(n: u8) -> Vec<u8> {
    vec![0xff, 0xd8, 0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F', 0, n, 0xff, 0xd9]
}

#[tokio::test]
async fn a_camera_is_looked_at_and_nothing_of_it_stays() {
    let server = MockServer::start().await;
    for (at, answer) in [
        ("/a.jpg", ResponseTemplate::new(200).set_body_bytes(jpeg(1))),
        ("/b.jpg", ResponseTemplate::new(200).set_body_bytes(jpeg(2))),
        ("/c.jpg", ResponseTemplate::new(200).set_body_string("<html>")),
    ] {
        Mock::given(path(at)).respond_with(answer).mount(&server).await;
    }
    let mut d = keeping("cams", kinds::CAMERA, Keeps::Latest, None);
    d.hosts = vec!["127.0.0.1".into()];
    let uri = server.uri();
    let cams = fake(d, move |now| {
        let camera =
            |key: &str| Record { geometry: Some(Geometry::Point([10.0, 50.0])), ..Record::new("cams", key, kinds::CAMERA, key, now, now) };
        let at = |p: &str| format!("{uri}/{p}.jpg");
        let two = camera("two").with_attr("picture_url", at("a")).with_attr("views", serde_json::json!([at("a"), at("b")]));
        let foreign = camera("foreign").with_attr("picture_url", "https://elsewhere.example/x.jpg");
        records(vec![two, camera("broken").with_attr("picture_url", at("c")), foreign], now)
    });
    let l = lab(vec![cams]);
    l.atlas.tick().await;
    let picture = async |id: &str, view: usize| l.atlas.preview_image(&Viewer::OPERATOR, id, view).await;
    let p = picture("cams:two", 0).await.unwrap();
    assert_eq!((p.body, p.media_type, p.keep), (jpeg(1), "image/jpeg", false));
    assert_eq!(picture("cams:two", 1).await.unwrap().body, jpeg(2));
    picture("cams:two", 0).await.unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), 2, "a second look in the same moment costs nothing");
    assert!(picture("cams:two", 2).await.is_err());
    assert!(picture("cams:broken", 0).await.is_err(), "a page is not a picture");
    assert!(picture("cams:foreign", 0).await.is_err(), "only addresses of the authority");
    assert!(!l.dir.path().join("previews").exists(), "no file is written");
    l.atlas.set_offline(true, "ada").unwrap();
    l.atlas.set_source_enabled("cams", false, "ada").unwrap();
    assert!(picture("cams:broken", 0).await.is_err());
}

#[tokio::test]
async fn detailed_maps_are_fetched_once_and_stay_for_later() {
    let server = MockServer::start().await;
    Mock::given(path("/streets/14/4824/6157.pbf"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![26, 0]))
        .mount(&server)
        .await;
    Mock::given(path("/streets/9/0/0.pbf")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
    let dir = TempDir::new().unwrap();
    let servers = MapServers { streets: format!("{}/streets", server.uri()), satellite: format!("{}/satellite", server.uri()) };
    let options = Options {
        clock: SimClock::new(chrono_now()),
        connectors: vec![],
        secrets: Arc::new(MemorySecrets::default()),
        load: calm(),
        map_servers: servers,
        ..Options::new(dir.path())
    };
    let atlas = Atlas::open(options).unwrap();
    let streets = async |z, x, y| atlas.tile(Background::Streets, z, x, y).await;
    assert_eq!(streets(14, 4824, 6157).await.unwrap(), Some(vec![26, 0]));
    assert_eq!(streets(9, 0, 0).await.unwrap(), None, "open sea");
    assert!(streets(15, 0, 0).await.is_err() && streets(3, 8, 0).await.is_err(), "there is no such piece");
    let asked = server.received_requests().await.unwrap().len();
    atlas.set_offline(true, "ada").unwrap();
    assert_eq!(streets(14, 4824, 6157).await.unwrap(), Some(vec![26, 0]), "seen once, it is there offline");
    assert_eq!(streets(9, 0, 0).await.unwrap(), None);
    atlas.set_offline(false, "ada").unwrap();
    atlas.set_map_settings(MapSettings { details: false }, "ada").unwrap();
    assert!(streets(14, 1, 1).await.is_err());
    assert_eq!(server.received_requests().await.unwrap().len(), asked, "and nobody was asked again");
}

/// Files carry the time of the real clock, so this test uses it too.
fn chrono_now() -> Timestamp {
    std::time::SystemTime::now().into()
}

#[tokio::test]
async fn a_source_connected_by_hand_can_become_part_of_the_program() {
    let l = lab(vec![]);
    let manifest: serde_json::Value = serde_json::from_str(include_str!("../../../data/examples/nasa-eonet.manifest.json")).unwrap();
    let i = l.atlas.save_integration(manifest, "ada").unwrap();
    l.atlas.approve_integration("nasa-eonet", &i.digest, "ada").unwrap();
    let r = quake("nasa-eonet", "EONET_1", 1.0, 1.0, start());
    l.atlas.db().ingest_records(&[Record { kind: kinds::NATURAL_EVENT.into(), ..r }], start()).unwrap();
    let Lab { dir, clock, atlas } = l;
    drop(atlas);
    let l = open(dir, clock, builtin_connectors());
    assert!(l.atlas.integrations().unwrap().is_empty());
    let s = l.atlas.sources(&Viewer::OPERATOR).unwrap().into_iter().find(|s| s.descriptor.id == "nasa-eonet").unwrap();
    assert_eq!((s.status.enabled, s.status.record_count), (true, 1), "with everything it had stored");
}

#[test]
fn the_list_of_what_is_visible_from_where_is_complete() {
    let list = include_str!("../../../docs/ZOOM.md");
    let layers: Vec<_> = builtin_connectors().iter().flat_map(|c| c.descriptor().layers.clone()).collect();
    for l in &layers {
        assert!(list.contains(&format!("| {} | {} |", l.title, l.zoom.from)), "{} begins at {}", l.title, l.zoom.from);
        assert!(l.visible_by_default, "{} is off", l.title);
    }
    let rows = list.split("| Layer | From |").nth(1).unwrap().lines().filter(|r| r.starts_with("| ") && !r.starts_with("|---")).count();
    assert_eq!(rows, layers.len(), "one row for every layer and none too many");
}

// What an independent review found on 23 December 2026.

fn entry(id: &str, key: &str, kind: &str, now: Timestamp) -> Record {
    Record { geometry: Some(Geometry::Point([10.0, 50.0])), value: Some(1.0), ..Record::new(id, key, kind, key, now, now) }
}

fn how_many(l: &Lab) -> u64 {
    l.atlas.count(&Viewer::OPERATOR, &RecordFilter::default()).unwrap()
}

#[tokio::test]
async fn what_the_provider_calls_unchanged_is_not_forgotten() {
    let mut first = true;
    let list = fake(keeping("cams", kinds::CAMERA, Keeps::Latest, None), move |now| {
        if !std::mem::take(&mut first) {
            return Ok(FetchOutcome::NotModified);
        }
        let records = vec![entry("cams", "a", kinds::CAMERA, now)];
        Ok(FetchOutcome::Updated(Batch { records, complete: true, data_timestamp: Some(now), ..Default::default() }))
    });
    let l = lab(vec![list]);
    l.atlas.tick().await;
    for _ in 0..30 {
        l.clock.advance(Duration::minutes(61));
        l.atlas.tick().await;
    }
    assert_eq!(how_many(&l), 1);
}

#[tokio::test]
async fn nothing_is_forgotten_while_nobody_can_be_asked() {
    let net = fake(keeping("net", "air_quality", Keeps::Latest, None), |now| {
        let records = if now == start() {
            vec![entry("net", "a", "air_quality", now), entry("net", "b", "air_quality", now)]
        } else {
            vec![entry("net", "a", "air_quality", now)]
        };
        Ok(FetchOutcome::Updated(Batch { records, data_timestamp: Some(now), ..Default::default() }))
    });
    let l = lab(vec![net]);
    l.atlas.tick().await;
    l.atlas.set_offline(true, "ada").unwrap();
    l.clock.advance(Duration::days(3));
    l.atlas.tick().await;
    assert_eq!(how_many(&l), 2, "stored data keep working without the internet");
    l.atlas.set_offline(false, "ada").unwrap();
    for _ in 0..3 {
        l.clock.advance(Duration::minutes(61));
        l.atlas.tick().await;
    }
    assert_eq!(how_many(&l), 1, "the station that has been silent since is gone");
}

#[tokio::test]
async fn a_number_does_not_lead_from_one_source_or_hour_to_another() {
    let sky = |id: &str| {
        fake(keeping(id, "aircraft", Keeps::Nothing, None), |now| {
            Ok(FetchOutcome::Updated(Batch { moving: vec![plane("abc123", 1.0, now)], ..Default::default() }))
        })
    };
    let l = lab(vec![sky("near"), sky("world")]);
    let number = |l: &Lab, layer: &str| {
        let id = features(l, layer, LayerQuery::default()).features[0]["properties"]["id"].as_str().unwrap().to_owned();
        id.split_once(':').unwrap().1.to_owned()
    };
    l.atlas.tick().await;
    let (near, world) = (number(&l, "near-layer"), number(&l, "world-layer"));
    assert_ne!(near, world);
    l.clock.advance(Duration::minutes(61));
    l.atlas.tick().await;
    assert_ne!(near, number(&l, "near-layer"));
    let robot = Viewer::new(Audience::ApiClient);
    assert!(l.atlas.layer_data(&robot, "near-layer", &LayerQuery::default()).is_err(), "a program could write down what it sees");
    assert!(l.atlas.moving_record(&robot, &format!("near:{}", number(&l, "near-layer"))).unwrap().is_err());
}

const RIVER: OnDemand = OnDemand { cell_deg: 1.0, keep_secs: 1800, per_day: 100 };
const HARBOUR: BBox = BBox { west: -74.3, south: 40.5, east: -74.1, north: 40.9 };

#[tokio::test]
async fn an_answer_arrives_although_the_page_is_closed() {
    let asked = Arc::new(AtomicU32::new(0));
    let slow = Local {
        descriptor: keeping("g", "water_level", Keeps::Latest, Some(RIVER)),
        asked: asked.clone(),
        fails: false,
        takes: std::time::Duration::from_millis(200),
    };
    let l = lab(vec![Arc::new(slow)]);
    let look = async || l.atlas.look_at(&Viewer::OPERATOR, "g-layer", HARBOUR).await.unwrap().state;
    assert!(tokio::time::timeout(std::time::Duration::from_millis(30), look()).await.is_err());
    assert_eq!((look().await, how_many(&l), asked.load(Ordering::SeqCst)), (LookState::Fresh, 1, 1));
}

#[tokio::test]
async fn a_failed_question_is_asked_again_and_every_request_counts() {
    let server = MockServer::start().await;
    let near = atlas_connector_aircraft::NearbyAircraft::with_base_url(&server.uri(), "127.0.0.1");
    let l = lab(vec![Arc::new(near)]);
    let sky = serde_json::json!({"now": start().timestamp_millis(), "ac": [{"hex": "3c6444", "flight": "DLH4AB  ", "t": "A320",
        "alt_baro": 30000, "lat": 40.7, "lon": -74.0, "seen_pos": 0.1, "category": "A3"}]});
    Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(400)).up_to_n_times(1).mount(&server).await;
    Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(503)).up_to_n_times(2).mount(&server).await;
    Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(200).set_body_json(sky)).mount(&server).await;
    let look = async || l.atlas.look_at(&Viewer::OPERATOR, "aircraft-nearby", HARBOUR).await.unwrap().state;
    assert_eq!((look().await, look().await), (LookState::Failed, LookState::Updated), "a failure is no answer");
    let counted: serde_json::Value = l.atlas.db().setting("asked/aircraft-nearby").unwrap().unwrap();
    assert_eq!((server.received_requests().await.unwrap().len(), counted["n"].as_u64()), (4, Some(4)));
}

#[tokio::test]
async fn many_people_at_a_camera_cost_one_request_and_a_refusal_is_respected() {
    let server = MockServer::start().await;
    let slow = ResponseTemplate::new(200).set_body_bytes(jpeg(1)).set_delay(std::time::Duration::from_millis(100));
    Mock::given(path("/ok.jpg")).respond_with(slow).mount(&server).await;
    Mock::given(wiremock::matchers::any()).respond_with(ResponseTemplate::new(429).insert_header("retry-after", "60")).mount(&server).await;
    let mut d = keeping("cams", kinds::CAMERA, Keeps::Latest, None);
    d.hosts = vec!["127.0.0.1".into()];
    let uri = server.uri();
    let cams = fake(d, move |now| {
        let camera = |k: &str| entry("cams", k, kinds::CAMERA, now).with_attr("picture_url", format!("{uri}/{k}.jpg"));
        records(vec![camera("ok"), camera("busy"), camera("other")], now)
    });
    let l = lab(vec![cams]);
    l.atlas.tick().await;
    let see = async |key: &str| l.atlas.preview_image(&Viewer::OPERATOR, &format!("cams:{key}"), 0).await.is_ok();
    let sent = async || server.received_requests().await.unwrap().len();
    assert_eq!((tokio::join!(see("ok"), see("ok"), see("ok")), sent().await), ((true, true, true), 1));
    assert_eq!(
        (see("busy").await, see("busy").await, see("other").await, sent().await),
        (false, false, false, 2),
        "a pause is meant for all of them"
    );
}

#[tokio::test]
async fn empty_pieces_of_the_map_do_not_pile_up() {
    let dir = TempDir::new().unwrap();
    let at = dir.path().join("tiles/satellite/2025-01-01/9/1");
    std::fs::create_dir_all(&at).unwrap();
    for i in 0..50 {
        let f = std::fs::File::create(at.join(format!("{i}.jpg"))).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(400 * 86_400)).unwrap();
    }
    let options = Options {
        clock: SimClock::new(chrono_now()),
        connectors: vec![],
        secrets: Arc::new(MemorySecrets::default()),
        load: calm(),
        ..Options::new(dir.path())
    };
    let atlas = Atlas::open(options).unwrap();
    atlas.apply_retention(atlas.now()).unwrap();
    assert!(!at.exists() || std::fs::read_dir(&at).unwrap().next().is_none());
}

#[tokio::test]
async fn a_source_that_was_switched_off_by_hand_stays_off() {
    let l = lab(vec![]);
    let manifest: serde_json::Value = serde_json::from_str(include_str!("../../../data/examples/nasa-eonet.manifest.json")).unwrap();
    let i = l.atlas.save_integration(manifest, "ada").unwrap();
    l.atlas.approve_integration("nasa-eonet", &i.digest, "ada").unwrap();
    l.atlas.disable_integration("nasa-eonet", "ada").unwrap();
    let Lab { dir, clock, atlas } = l;
    drop(atlas);
    let l = open(dir, clock, builtin_connectors());
    let s = l.atlas.sources(&Viewer::OPERATOR).unwrap().into_iter().find(|s| s.descriptor.id == "nasa-eonet").unwrap();
    assert!(!s.status.enabled && s.status.next_refresh.is_none());
}
