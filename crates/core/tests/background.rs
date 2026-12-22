//! Work in the background: it steps back when the computer is busy, asks further when something is
//! unexpected, and compares without claiming causes.

mod common;

use atlas_connector::{Batch, FetchOutcome};
use atlas_core::domain::*;
use atlas_core::*;
use common::*;
use serde_json::json;
use std::sync::Arc;
use tempfile::TempDir;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SERIES: &str = "gauge:kaub:level";

/// Calm for two days, then a jump that nobody could foresee.
fn gauge() -> Arc<dyn Connector> {
    fake(descriptor("gauge", kinds::WATER_LEVEL, DataPolicy::open(None)), |now| {
        let series = Series {
            id: SERIES.into(),
            source_id: "gauge".into(),
            kind: SeriesKind::Observation,
            place: "Kaub".into(),
            metric: "water_level".into(),
            title: None,
            unit: "cm".into(),
            lon: Some(7.76),
            lat: Some(50.09),
            record_id: None,
        };
        let value = |t: Timestamp| {
            let hours = (t - start()).num_minutes() as f64 / 60.0;
            200.0 + (hours * 7.3).sin().round() + if hours > 48.0 { 80.0 } else { 0.0 }
        };
        let quarter = now - Duration::seconds(now.timestamp() % 900);
        let points = (0..4 * 24 * 14).map(|i| quarter - Duration::minutes(15 * i)).map(|t| Point::observed(t, value(t))).collect();
        Ok(FetchOutcome::Updated(Batch { series: vec![SeriesBatch { series, points }], data_timestamp: Some(now), ..Default::default() }))
    })
}

fn draft(title: &str) -> MissionDraft {
    serde_json::from_value(
        json!({"title": title, "objective": "Follow the level", "series_id": SERIES, "duration_hours": 72, "interval_secs": 3600}),
    )
    .unwrap()
}

fn weather(wind: f32, temperature: f32) -> Arc<dyn Connector> {
    fake(descriptor("sky", "weather", DataPolicy::open(None)), move |now| {
        let grid = |metric: &str, unit: &str, v: f32| Grid {
            source_id: "sky".into(),
            metric: metric.into(),
            label: metric.into(),
            unit: unit.into(),
            issued: now,
            valid_at: now,
            width: 3,
            height: 3,
            bbox: BBox::WORLD,
            values: vec![v; 9],
        };
        let grids =
            vec![grid("wind_speed_10m", "m/s", wind), grid("temperature_2m", "°C", temperature), grid("precipitation_rate", "mm/h", 0.8)];
        Ok(FetchOutcome::Updated(Batch { grids, data_timestamp: Some(now), ..Default::default() }))
    })
}

/// One flight in ten is late, and four in ten from the third day on.
fn airport(policy: DataPolicy) -> Arc<dyn Connector> {
    fake(descriptor("airport", "airport_activity", policy), |now| {
        let late = if now - start() > Duration::hours(48) { 40 } else { 10 };
        let r = Record {
            geometry: Some(Geometry::Point([11.1, 60.2])),
            value: Some(100.0),
            unit: Some("flights".into()),
            ..Record::new("airport", "OSL", "airport_activity", "Oslo", now, now)
        };
        records(vec![r.with_attr("delayed_15_min_or_more", late).with_attr("cancelled", 2)], now)
    })
}

async fn hours(l: &Lab, n: u32) {
    for _ in 0..n * 4 {
        l.clock.advance(Duration::minutes(15));
        l.atlas.tick().await;
    }
}

#[tokio::test]
async fn missions_wait_while_little_memory_is_free_and_nothing_is_lost() {
    let computer = calm();
    let l = open_on(computer.clone(), TempDir::new().unwrap(), SimClock::new(start()), vec![gauge()]);
    l.atlas.tick().await;
    let m = l.atlas.create_mission(draft("A"), &Caller::Operator).unwrap();
    l.atlas.tick().await;
    let cycle = |l: &Lab| l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap().mission.cycle;
    assert_eq!(cycle(&l), 1);

    computer.0.lock().unwrap().free_memory_mb = 100;
    l.clock.advance(Duration::minutes(61));
    l.atlas.tick().await;
    assert_eq!(cycle(&l), 1, "it waits");
    assert_eq!(l.atlas.load().unwrap().pressure, Pressure::LowMemory);
    let told = l.atlas.activity(&Viewer::OPERATOR, &ActivityFilter::default()).unwrap();
    assert!(told.iter().any(|a| a.operation == "load" && a.message.contains("100 MB")), "and says so");

    // Sources are still asked, and nobody waits for ever.
    assert_eq!(l.atlas.sources(&Viewer::OPERATOR).unwrap()[0].status.state, SourceState::Live);
    l.clock.advance(Duration::minutes(61));
    l.atlas.tick().await;
    assert_eq!(cycle(&l), 2);

    computer.0.lock().unwrap().free_memory_mb = 8000;
    l.clock.advance(Duration::minutes(61));
    l.atlas.tick().await;
    assert_eq!(cycle(&l), 3);
}

#[tokio::test]
async fn limits_that_make_no_sense_are_refused() {
    let l = lab(vec![]);
    let set = |mb, cpu| l.atlas.set_load_limits(LoadLimits { min_free_memory_mb: mb, max_cpu_percent: cpu }, "ada");
    assert!(set(20_000, 80).is_err(), "more than the computer has");
    assert!(set(500, 0).is_err());
    assert_eq!(set(9_000, 80).unwrap().min_free_memory_mb, 9_000);
    assert_eq!(l.atlas.load().unwrap().pressure, Pressure::LowMemory);
}

#[tokio::test]
async fn an_unexpected_measurement_raises_an_open_question() {
    let l = lab(vec![gauge(), weather(3.0, 8.0)]);
    l.atlas.tick().await;
    let m = l.atlas.create_mission(draft("Kaub"), &Caller::Operator).unwrap();
    hours(&l, 47).await;
    let questions = |l: &Lab| {
        let b = l.atlas.board(&Viewer::OPERATOR, &m.board_id).unwrap();
        b.nodes.into_iter().filter(|n| n.node.node_type == NodeType::OpenQuestion).map(|n| n.node).collect::<Vec<_>>()
    };
    let before = questions(&l).len();
    hours(&l, 3).await;
    let asked = questions(&l);
    assert!(asked.len() > before, "the jump of 80 cm was not expected");
    let q = asked.iter().find(|q| q.title == "Why was Kaub higher than expected?").expect("a question about the jump");
    assert!(q.body.contains("expected between") && q.body.contains("0.8 mm/h") && q.body.contains("The reason is not known"), "{}", q.body);
    assert_eq!(q.derived_from, ["gauge", "sky"], "it repeats both sources");
    let v = l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap();
    let f = v.findings.iter().find(|f| f.class == "question" && f.title == q.title).unwrap();
    assert!(f.notable && !f.verified, "a question is never verified");
}

#[tokio::test]
async fn weather_and_delays_are_compared_and_stay_a_hypothesis() {
    let l = lab(vec![airport(DataPolicy::open(None)), weather(17.0, -3.0)]);
    hours(&l, 12).await;
    let b = l.atlas.weather_beside(&Viewer::OPERATOR, "airport:OSL").unwrap();
    assert_eq!((b.delayed_percent, b.cancelled_percent, b.usual_delayed_percent), (10.0, 2.0, None), "half a day is no history");
    assert_eq!(b.notable, ["strong_wind", "freezing_precipitation"]);

    hours(&l, 37).await;
    let b = l.atlas.weather_beside(&Viewer::OPERATOR, "airport:OSL").unwrap();
    assert_eq!((b.delayed_percent, b.usual_delayed_percent), (40.0, Some(10.0)));
    assert_eq!(b.notable, ["strong_wind", "freezing_precipitation", "more_delays"]);

    let board = l.atlas.create_board("Winter", "", "ada").unwrap();
    let n = l.atlas.note_weather_hypothesis(&Viewer::OPERATOR, &board.id, "airport:OSL", [0.0, 0.0], "ada").unwrap();
    assert_eq!((n.node_type, n.class), (NodeType::Hypothesis, EvidenceClass::HumanHypothesis));
    assert_eq!(n.derived_from, ["airport", "sky"]);
    let view = l.atlas.board(&Viewer::OPERATOR, &board.id).unwrap();
    let link = view.edges.iter().find(|e| e.from == n.id).unwrap();
    assert_eq!((link.relation, link.status), (Relation::RefersTo, EvidenceStatus::Unconfirmed));
}

#[tokio::test]
async fn nothing_is_noted_when_nothing_stands_out() {
    let l = lab(vec![airport(DataPolicy::open(None)), weather(4.0, 12.0)]);
    hours(&l, 1).await;
    let board = l.atlas.create_board("Calm", "", "ada").unwrap();
    assert!(l.atlas.note_weather_hypothesis(&Viewer::OPERATOR, &board.id, "airport:OSL", [0.0, 0.0], "ada").is_err());
    assert!(l.atlas.board(&Viewer::OPERATOR, &board.id).unwrap().nodes.is_empty());
}

#[tokio::test]
async fn a_catalogue_is_searched_and_nothing_is_connected_by_that() {
    let server = MockServer::start().await;
    let file = format!("{}/works.csv", server.uri());
    let found = json!({"success": true, "result": {"count": 1, "results": [{"id": "works", "title": "Road works", "license_title": "CC BY 4.0",
        "organization": {"title": "City"}, "resources": [{"name": "Works", "format": "CSV", "url": file}]}]}});
    Mock::given(method("GET"))
        .and(path("/api/3/action/package_search"))
        .and(query_param("q", "road works"))
        .respond_with(ResponseTemplate::new(200).set_body_json(found))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/works.csv"))
        .respond_with(ResponseTemplate::new(200).set_body_string("id;name\n1;A"))
        .mount(&server)
        .await;
    let l = lab(vec![]);
    let page = l.atlas.search_catalog(&format!("{}/", server.uri()), " road works ", "ada").await.unwrap();
    let d = &page.datasets[0];
    assert_eq!((page.total, d.publisher.as_deref(), d.license.as_deref()), (1, Some("City"), Some("CC BY 4.0")));
    assert_eq!(l.atlas.read_catalog_file(&d.files[0].url).await.unwrap(), "id;name\n1;A");
    assert!(l.atlas.integrations().unwrap().is_empty() && l.atlas.sources(&Viewer::OPERATOR).unwrap().is_empty());

    for address in ["not an address", "file:///etc", "http://data.example.org"] {
        assert!(l.atlas.search_catalog(address, "x", "ada").await.is_err(), "{address}");
    }
    assert!(l.atlas.read_catalog_file("file:///etc/passwd").await.is_err());
    l.atlas.set_offline(true, "ada").unwrap();
    assert!(l.atlas.search_catalog("https://data.example.org", "x", "ada").await.is_err(), "offline stays offline");
}
