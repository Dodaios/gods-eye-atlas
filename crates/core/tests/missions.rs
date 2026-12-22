mod common;

use atlas_connector::{Batch, FetchOutcome};
use atlas_core::domain::*;
use atlas_core::storage::PointQuery;
use atlas_core::*;
use common::*;
use serde_json::json;
use std::sync::Arc;

const SERIES: &str = "gauge:kaub:level";

/// A gauge with a daily rhythm that rises quickly on the third day.
fn level(at: Timestamp) -> f64 {
    let hours = (at - start()).num_minutes() as f64 / 60.0;
    let flood = ((hours - 50.0).max(0.0) * 6.0).min(120.0);
    (200.0 + 4.0 * (hours * std::f64::consts::TAU / 24.0).sin() + flood).round()
}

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
        let quarter = |t: Timestamp| t - Duration::seconds(t.timestamp() % 900);
        let points = (0..4 * 24 * 14).map(|i| quarter(now) - Duration::minutes(15 * i)).map(|t| Point::observed(t, level(t))).collect();
        Ok(FetchOutcome::Updated(Batch {
            series: vec![atlas_connector::domain::SeriesBatch { series, points }],
            data_timestamp: Some(now),
            ..Default::default()
        }))
    })
}

fn draft(hours: u32) -> MissionDraft {
    serde_json::from_value(json!({"title": "Rhine at Kaub", "objective": "Follow the level", "series_id": SERIES, "duration_hours": hours, "interval_secs": 3600})).unwrap()
}

async fn hours(l: &Lab, n: u32) {
    for _ in 0..n * 4 {
        l.clock.advance(Duration::minutes(15));
        l.atlas.tick().await;
    }
}

#[tokio::test]
async fn a_mission_of_three_days_survives_a_restart_and_ends_with_a_report() {
    let l = lab(vec![gauge()]);
    l.atlas.tick().await;
    let m = l.atlas.create_mission(draft(72), &Caller::Operator).unwrap();
    hours(&l, 30).await;
    let before = l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap().mission;
    assert_eq!(before.state, MissionState::Waiting);

    // The program stops in the middle of a cycle.
    l.atlas.db().update_mission(&m.id, |m| m.state = MissionState::Running).unwrap();
    let step = MissionStep {
        mission_id: m.id.clone(),
        cycle: before.cycle,
        key: "extra".into(),
        role: "data".into(),
        title: "t".into(),
        status: StepStatus::Running,
        output: json!(null),
        error: None,
        started_at: l.atlas.now(),
        finished_at: None,
    };
    l.atlas.db().put_step(&step).unwrap();
    let Lab { dir, clock, atlas } = l;
    drop(atlas);
    clock.advance(Duration::hours(5));
    let l = open(dir, clock, vec![gauge()]);
    let after = l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap();
    assert_eq!(after.mission.state, MissionState::Waiting);
    assert_eq!(after.steps.iter().find(|s| s.key == "extra").unwrap().status, StepStatus::Interrupted);

    hours(&l, 40).await;
    let v = l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap();
    assert_eq!(v.mission.state, MissionState::Completed);
    assert!((60..=70).contains(&v.mission.cycle), "72 hourly cycles minus the outage: {}", v.mission.cycle);
    assert!(v.findings.iter().any(|f| f.title == "Unusual change" && f.verified), "the flood is noticed");
    let last = &v.findings[0];
    assert!(last.title.starts_with("Final report") && last.text.contains("no external costs"), "{}", last.text);
    let series = l
        .atlas
        .series(&Viewer::OPERATOR, SERIES, &PointQuery { from: Some(m.starts_at), to: Some(m.ends_at), ..Default::default() })
        .unwrap();
    let highest = series.points.iter().map(|p| p.value).fold(f64::MIN, f64::max);
    assert!(last.text.contains(&format!("highest {highest} cm")), "the report agrees with the stored values: {}", last.text);

    // No step ran twice under one key, and nothing continues after the end.
    let steps = l.atlas.db().steps(&m.id).unwrap();
    let keys: std::collections::BTreeSet<_> = steps.iter().map(|s| (s.cycle, s.key.clone())).collect();
    assert_eq!(keys.len(), steps.len());
    hours(&l, 3).await;
    assert_eq!(l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap().mission.cycle, v.mission.cycle);
    let b = l.atlas.board(&Viewer::OPERATOR, &m.board_id).unwrap();
    assert!(b.nodes.len() < 200, "the board stays readable: {} cards", b.nodes.len());
    assert!(b.edges.iter().all(|e| !e.justification.is_empty()));
}

#[tokio::test]
async fn unchanged_data_costs_no_thought() {
    let l = lab(vec![gauge()]);
    l.atlas.tick().await;
    let m = l.atlas.create_mission(draft(24), &Caller::Operator).unwrap();
    l.atlas.tick().await;
    l.atlas.set_offline(true, "op").unwrap();
    hours(&l, 5).await;
    let v = l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap();
    assert_eq!(v.mission.cycle, 6);
    let of = |c: u32| v.steps.iter().filter(|s| s.cycle == c).map(|s| s.key.as_str()).collect::<Vec<_>>();
    assert_eq!(of(6), ["report", "collect", "plan"]);
    assert_eq!(of(1).len(), 12);
}

#[tokio::test]
async fn pausing_and_cancelling_hold() {
    let l = lab(vec![gauge()]);
    l.atlas.tick().await;
    let m = l.atlas.create_mission(draft(48), &Caller::Operator).unwrap();
    hours(&l, 2).await;
    l.atlas.pause_mission(&Viewer::OPERATOR, &m.id, "op").unwrap();
    let cycle = l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap().mission.cycle;
    hours(&l, 5).await;
    assert_eq!(l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap().mission.cycle, cycle);
    l.atlas.resume_mission(&Viewer::OPERATOR, &m.id, "op").unwrap();
    hours(&l, 1).await;
    assert!(l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap().mission.cycle > cycle);
    l.atlas.cancel_mission(&Viewer::OPERATOR, &m.id, "op").unwrap();
    assert!(l.atlas.resume_mission(&Viewer::OPERATOR, &m.id, "op").is_err());
    let Lab { dir, clock, atlas } = l;
    drop(atlas);
    let l = open(dir, clock, vec![gauge()]);
    hours(&l, 3).await;
    assert_eq!(l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap().mission.state, MissionState::Cancelled, "a restart does not revive it");
}

#[tokio::test]
async fn limits_cannot_be_exceeded_or_bought() {
    let l = lab(vec![gauge()]);
    l.atlas.tick().await;
    let mut d = draft(24);
    d.budget.external_cost_cents = 1;
    assert!(matches!(l.atlas.create_mission(d, &Caller::Operator), Err(AtlasError::Invalid(_))));
    let mut d = draft(24);
    d.interval_secs = 1;
    assert!(l.atlas.create_mission(d, &Caller::Operator).is_err());
    assert!(l.atlas.create_mission(draft(24 * 60), &Caller::Operator).is_err());
    let mut d = draft(24);
    d.allow_research = true;
    d.budget.searches = 0;
    let m = l.atlas.create_mission(d, &Caller::Operator).unwrap();
    l.atlas.tick().await;
    let v = l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap();
    let s = v.steps.iter().find(|s| s.key == "web_research").unwrap();
    assert_eq!((s.status, s.error.as_deref()), (StepStatus::Skipped, Some("the research budget is used up")));
    assert_eq!(v.mission.used, BudgetUsed::default());
}
