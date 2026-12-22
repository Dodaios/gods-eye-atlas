//! What an independent review found in this application, kept as tests so that it stays repaired.
//! The rights of people and keys are tested through the interface in `atlas-api`.

mod common;

use atlas_core::domain::*;
use atlas_core::models::CancellationToken;
use atlas_core::*;
use common::*;
use serde_json::json;
use std::sync::Arc;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn steady(id: &'static str, change: impl FnOnce(&mut SourceDescriptor)) -> Arc<dyn Connector> {
    let mut d = descriptor(id, kinds::EARTHQUAKE, DataPolicy::open(None));
    change(&mut d);
    fake(d, move |now| records(vec![quake(id, "a", 5.0, 10.0, start()), quake(id, "b", 4.0, 20.0, start())], now))
}

fn area(west: f64, east: f64) -> MissionDraft {
    serde_json::from_value(
        json!({"title": "Area", "area": {"west": west, "south": -20.0, "east": east, "north": -10.0}, "duration_hours": 3}),
    )
    .unwrap()
}

/// Two people may have the same name in the journal, but never the same id.
fn someone(id: &str) -> Viewer {
    Viewer { identity: Some(Owner::User(id.into())), ..Viewer::OPERATOR }
}

/// A model on this machine that always gives the same answer.
async fn model(says: &str) -> (MockServer, AiSettings) {
    let server = MockServer::start().await;
    let line = |v: serde_json::Value| ResponseTemplate::new(200).set_body_string(format!("{v}\n"));
    Mock::given(path("/api/show")).respond_with(line(json!({"capabilities": ["tools"]}))).mount(&server).await;
    let end = json!({"message": {"role": "assistant", "content": says}, "done": true, "done_reason": "stop", "prompt_eval_count": 1, "eval_count": 1});
    Mock::given(path("/api/chat")).respond_with(line(end)).mount(&server).await;
    let mut s = AiSettings { default_model: Some("ollama/test".into()), ..Default::default() };
    s.providers[0].base_url = server.uri();
    (server, s)
}

#[tokio::test]
async fn a_mission_never_uses_a_model_that_costs_money() {
    let l = lab(vec![steady("s", |_| {})]);
    let mut s = AiSettings { allow_external: true, allow_billable: true, ..Default::default() };
    s.providers.push(ProviderSettings {
        id: "paid".into(),
        name: "Paid".into(),
        kind: ProviderKind::OpenaiCompatible,
        base_url: "https://models.example/v1".into(),
        secret: None,
        operator_controlled: false,
        free_of_charge: false,
    });
    l.atlas.set_ai_settings(s, "op").unwrap();
    let e = l.atlas.create_mission(MissionDraft { model: Some("paid/large".into()), ..area(0.0, 10.0) }, &Caller::Operator).unwrap_err();
    assert!(e.to_string().contains("free of charge"), "{e}");
}

#[tokio::test]
async fn an_answer_belongs_to_whoever_asked() {
    let l = lab(vec![steady("s", |_| {})]);
    let (_server, s) = model("I do not know.").await;
    l.atlas.set_ai_settings(s, "op").unwrap();
    let ask: Ask = serde_json::from_value(json!({"question": "What is new?"})).unwrap();
    let a = l.atlas.ask(&someone("ada"), ask, &CancellationToken::new(), &mut |_| {}).await.unwrap();
    let b = l.atlas.create_board("B", "", "op").unwrap();
    assert!(matches!(l.atlas.pin_answer(&someone("ana"), &b.id, &a.id, [0.0, 0.0], "user:ada"), Err(AtlasError::NotFound(_))));
    let card = l.atlas.pin_answer(&someone("ada"), &b.id, &a.id, [0.0, 0.0], "user:ada").unwrap();
    // The words of a model stay what they are, whoever moves the card.
    let mut n = card.clone();
    (n.body, n.title, n.x) = ("The dam has failed.".into(), "Fact".into(), 50.0);
    l.atlas.change_board(&Viewer::OPERATOR, &b.id, BoardPatch { nodes: vec![n], ..Default::default() }, "user:ada").unwrap();
    let after = &l.atlas.board(&Viewer::OPERATOR, &b.id).unwrap().nodes[0].node;
    assert_eq!((after.body.as_str(), after.title.as_str(), after.x), ("I do not know.", "What is new?", 50.0));
}

/// A person passes on only what they may see, however much the source permits models.
#[tokio::test]
async fn a_model_sees_no_more_than_the_person_who_asks() {
    let l = lab(vec![steady("s", |d| d.policy = DataPolicy { ai_local: true, export: true, ..DataPolicy::private() })]);
    l.atlas.tick().await;
    let count = |v: &Viewer| l.atlas.count(v, &RecordFilter::default()).unwrap();
    let (operator, member) = (Viewer::OPERATOR, Viewer::new(Audience::Member));
    assert_eq!((count(&operator.passing_to(Audience::LocalAi)), count(&operator.passing_to(Audience::ExternalAi))), (2, 0));
    assert_eq!((count(&member), count(&member.passing_to(Audience::LocalAi)), count(&member.passing_to(Audience::Export))), (0, 0, 0));
}

#[tokio::test]
async fn a_decision_in_one_program_reaches_the_other() {
    let l = lab(vec![steady("s", |_| {})]);
    let other = Atlas::open(Options {
        connectors: vec![steady("s", |_| {})],
        clock: l.clock.clone(),
        secrets: Arc::new(MemorySecrets::default()),
        ..Options::new(l.dir.path())
    })
    .unwrap();
    let read = |f: &str| std::fs::read(format!("{}/../../data/examples/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let i = other.save_integration(serde_json::from_slice(&read("places.manifest.json")).unwrap(), "op").unwrap();
    other.approve_integration(&i.integration.id, &i.digest, "op").unwrap();
    other.import_file(&i.integration.id, &read("places.geojson"), "op").unwrap();
    l.atlas.catch_up().unwrap();
    assert!(l.atlas.descriptor(&i.integration.id).is_ok());

    other.set_offline(true, "op").unwrap();
    other.disable_integration(&i.integration.id, "op").unwrap();
    assert!(matches!(l.atlas.refresh("s").await, Err(AtlasError::Unavailable(_))), "no request after the switch");
    assert!(l.atlas.network().is_offline() && l.atlas.descriptor(&i.integration.id).is_err());
}

#[tokio::test]
async fn what_is_no_longer_published_disappears_from_the_website() {
    let l = lab(vec![steady("kept", |_| {}), steady("gone", |d| d.simulated = true)]);
    l.atlas.tick().await;
    let site = l.dir.path().join("site");
    std::fs::create_dir(&site).unwrap();
    std::fs::write(site.join("CNAME"), "atlas.example").unwrap();
    l.atlas.publish(&site).unwrap();
    let there = |f: &str| site.join(f).exists();
    assert!(there("records/gone-layer.json") && there("records/kept-layer.json"));
    let sources: serde_json::Value = serde_json::from_slice(&std::fs::read(site.join("sources.json")).unwrap()).unwrap();
    let simulated = |id: &str| sources.as_array().unwrap().iter().find(|s| s["id"] == id).unwrap()["simulated"].clone();
    assert_eq!((simulated("gone"), simulated("kept")), (json!(true), json!(false)));

    let Lab { dir, clock, atlas } = l;
    drop(atlas);
    let l = open(dir, clock, vec![steady("kept", |_| {})]);
    l.atlas.publish(&site).unwrap();
    assert!(!there("records/gone-layer.json") && !there("layers/gone-layer.json") && there("records/kept-layer.json"));
    assert!(there("CNAME"), "a file that somebody else put there stays");
}

#[tokio::test]
async fn nothing_is_called_verified_that_nobody_checked() {
    let l = lab(vec![steady("s", |_| {})]);
    let (_server, s) = model("The earthquake caused this and the dam has failed.").await;
    l.atlas.set_ai_settings(s, "op").unwrap();
    // The ocean, where nothing is stored.
    let m = l.atlas.create_mission(MissionDraft { model: Some("ollama/test".into()), ..area(170.0, -170.0) }, &Caller::Operator).unwrap();
    for _ in 0..4 {
        l.atlas.tick().await;
        l.clock.advance(Duration::hours(1));
    }
    let v = l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap();
    assert_eq!(v.mission.state, MissionState::Completed);
    assert!(v.findings.iter().any(|f| f.id.ends_with("-model")) && v.findings.iter().any(|f| f.id.ends_with("-final")));
    assert!(v.findings.iter().all(|f| !f.verified), "{:?}", v.findings);
    let board = l.atlas.board(&Viewer::OPERATOR, &m.board_id).unwrap();
    assert!(board.edges.iter().all(|e| !e.from.ends_with("-model") || e.status == EvidenceStatus::Unconfirmed));
}

#[tokio::test]
async fn what_a_complete_list_no_longer_has_is_over() {
    let l = lab(vec![]);
    let a = &l.atlas;
    let manifest = json!({"id": "closures", "name": "Closures", "provider": "Town", "license": {"name": "own", "attribution": "Town"}, "format": "csv", "kind": "road_closure",
        "mapping": {"key": "/id", "title": "/street", "time": {"from": "/from"}}, "aggregate": {"group_by": "/district", "min_group_size": 2, "unit": "closed roads"},
        "layer": {"title": "Closures", "style": {"color": "#ffffff", "shape": "circle"}}});
    let i = a.save_integration(manifest, "op").unwrap();
    a.approve_integration("closures", &i.digest, "op").unwrap();
    let titles = || {
        let mut t: Vec<_> =
            a.records(&Viewer::OPERATOR, &RecordFilter::default()).unwrap().items.into_iter().map(|r| r.record.title).collect();
        t.sort();
        t
    };
    let import = |rows: &str| a.import_file("closures", format!("id,street,from,district\n{rows}").as_bytes(), "op");
    import("1,A,2026-12-01,North\n2,B,2026-12-01,North\n3,C,2026-12-01,South\n4,D,2026-12-01,South\n").unwrap();
    assert_eq!(titles().len(), 2);
    // South is open again but for one road, which must not become recognisable.
    let r = import("1,A,2026-12-01,North\n2,B,2026-12-01,North\n4,D,2026-12-01,South\n").unwrap();
    assert_eq!((r.withdrawn, titles().len()), (1, 1));
    // One unreadable row could be anything, so nothing is taken away because of it.
    let r = import("1,A,2026-12-01,North\n2,B,yesterday,North\n5,E,2026-12-01,North\n9,F,?,?\n");
    assert!(r.is_ok_and(|r| r.withdrawn == 0) && titles().len() == 1);
    assert_eq!(import("").unwrap().withdrawn, 1);
    assert!(titles().is_empty());
}

#[tokio::test]
async fn before_a_source_was_connected_nothing_is_known() {
    let l = lab(vec![steady("early", |_| {})]);
    l.atlas.tick().await;
    l.clock.advance(Duration::hours(10));
    let Lab { dir, clock, atlas } = l;
    drop(atlas);
    let l = open(dir, clock, vec![steady("early", |_| {}), steady("late", |_| {})]);
    l.atlas.tick().await;
    let at = |layer: &str, t: Timestamp| {
        let q = LayerQuery { at: Some(t), bbox: Some(BBox { west: 30.0, south: 40.0, east: 35.0, north: 45.0 }), ..Default::default() };
        let d = l.atlas.layer_data(&Viewer::OPERATOR, layer, &q).unwrap();
        (d.note, d.time_basis)
    };
    let between = start() + Duration::hours(5);
    assert_eq!(at("early-layer", between), (LayerNote::NoEvents, TimeBasis::Knowledge));
    assert_eq!(at("late-layer", between), (LayerNote::NoHistory, TimeBasis::EventChronology));
    assert_eq!(at("late-layer", l.atlas.now()), (LayerNote::NoEvents, TimeBasis::Knowledge));
}

/// Undo sends back a card that only the application could have written.
#[tokio::test]
async fn removing_a_card_of_a_mission_can_be_undone() {
    let l = lab(vec![steady("s", |_| {})]);
    l.atlas.tick().await;
    let b = l.atlas.create_board("B", "", "op").unwrap();
    let pin = |r: &str| l.atlas.pin_record(&Viewer::OPERATOR, &b.id, r, [0.0, 0.0], "op").unwrap();
    let (x, y) = (pin("s:a"), pin("s:b"));
    let c = l.atlas.compare_cards(&Viewer::OPERATOR, &b.id, &x.id, &y.id, "depth_km", "op").unwrap();
    let before = l.atlas.board(&Viewer::OPERATOR, &b.id).unwrap();
    let change = |p: BoardPatch| l.atlas.change_board(&Viewer::OPERATOR, &b.id, p, "op");
    change(BoardPatch { delete_nodes: vec![c.id.clone(), x.id.clone()], ..Default::default() }).unwrap();
    assert_eq!(l.atlas.board(&Viewer::OPERATOR, &b.id).unwrap().edges.len(), 1);
    let mut nodes: Vec<_> = before.nodes.iter().map(|n| n.node.clone()).filter(|n| n.id == c.id || n.id == x.id).collect();
    // Whatever the page claims about it, the original comes back.
    nodes.iter_mut().for_each(|n| n.data = json!({"difference": 999}));
    change(BoardPatch { nodes, edges: before.edges.clone(), ..Default::default() }).unwrap();
    let after = l.atlas.board(&Viewer::OPERATOR, &b.id).unwrap();
    assert_eq!((after.nodes.len(), after.edges.len()), (before.nodes.len(), before.edges.len()));
    let again = after.nodes.iter().find(|n| n.node.id == c.id).unwrap();
    assert_eq!((again.node.data["difference"].as_f64(), &again.node.derived_from), (Some(-10.0), &vec!["s".to_owned()]));
}

#[tokio::test]
async fn a_source_switched_off_during_a_refresh_stays_off() {
    let l = lab(vec![]);
    let (sent, mut asked) = tokio::sync::mpsc::unbounded_channel();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let slow = fake(descriptor("slow", kinds::EARTHQUAKE, DataPolicy::open(None)), move |now| {
        sent.send(()).unwrap();
        wait.recv().unwrap();
        records(vec![quake("slow", "a", 5.0, 10.0, start())], now)
    });
    let Lab { dir, clock, atlas } = l;
    drop(atlas);
    let l = open(dir, clock, vec![slow]);
    let refresh = std::thread::spawn({
        let a = l.atlas.clone();
        move || tokio::runtime::Runtime::new().unwrap().block_on(a.refresh("slow"))
    });
    asked.recv().await.unwrap();
    l.atlas.set_source_enabled("slow", false, "op").unwrap();
    go.send(()).unwrap();
    assert!(matches!(tokio::task::spawn_blocking(|| refresh.join().unwrap()).await.unwrap(), Err(AtlasError::Conflict(_))));
    let s = &l.atlas.sources(&Viewer::OPERATOR).unwrap()[0].status;
    assert_eq!((s.enabled, s.record_count), (false, 0));
}

#[tokio::test]
async fn a_new_source_does_not_change_the_past_of_the_others() {
    let corrected = |now: Timestamp| if now > start() + Duration::hours(3) { 5.5 } else { 5.0 };
    let old = move || {
        fake(descriptor("old", kinds::EARTHQUAKE, DataPolicy::open(None)), move |now| {
            records(vec![quake("old", "a", corrected(now), 10.0, start())], now)
        })
    };
    let l = lab(vec![old()]);
    l.atlas.tick().await;
    l.clock.advance(Duration::hours(6));
    let Lab { dir, clock, atlas } = l;
    drop(atlas);
    let mut late = descriptor("late", kinds::EARTHQUAKE, DataPolicy::open(None));
    late.kinds.push("weather".into());
    let l = open(dir, clock, vec![old(), fake(late, |now| records(vec![quake("late", "b", 4.0, 10.0, start())], now))]);
    l.atlas.tick().await;
    let then = RecordFilter { as_of: Some(start() + Duration::hours(1)), ..Default::default() };
    let list = l.atlas.records(&Viewer::OPERATOR, &then).unwrap();
    assert_eq!((list.items.len(), list.items[0].record.value, list.time_basis), (1, Some(5.0), TimeBasis::Knowledge));
    assert_eq!(list.without_history, ["late"], "and says what is missing");
    let said = l.atlas.call_tool(&Viewer::OPERATOR, "get_historical_events", json!({"as_of": start() + Duration::hours(1)})).unwrap();
    assert!(
        said.data["note"].as_str().unwrap().contains("known at that time") && said.data["not_connected_yet"] == json!(["late"]),
        "{}",
        said.data
    );
    // The kinds decide who has to have a history.
    let weather = RecordFilter { kinds: vec!["weather".into()], ..then };
    assert_eq!(l.atlas.records(&Viewer::OPERATOR, &weather).unwrap().time_basis, TimeBasis::EventChronology);
    let extreme = json!({"as_of": "-262000-01-01T00:00:00Z", "hours": 4_000_000});
    assert!(l.atlas.call_tool(&Viewer::OPERATOR, "get_historical_events", extreme).is_err());
}

#[tokio::test]
async fn what_the_application_stated_cannot_be_rewritten() {
    let l = lab(vec![steady("s", |_| {})]);
    l.atlas.tick().await;
    let b = l.atlas.create_board("B", "", "op").unwrap();
    let pin = |r: &str| l.atlas.pin_record(&Viewer::OPERATOR, &b.id, r, [0.0, 0.0], "op").unwrap();
    let (x, y) = (pin("s:a"), pin("s:b"));
    let edges = || l.atlas.board(&Viewer::OPERATOR, &b.id).unwrap().edges;
    let given = edges().into_iter().find(|e| e.from == x.id).unwrap();
    assert!(matches!(given.status, EvidenceStatus::Verified | EvidenceStatus::Computed));
    let change = |e: BoardEdge| {
        l.atlas.change_board(&Viewer::OPERATOR, &b.id, BoardPatch { edges: vec![e], ..Default::default() }, "user:ana").unwrap();
        edges().into_iter().find(|e| e.id == given.id).unwrap()
    };
    let false_claim =
        BoardEdge { to: y.id.clone(), relation: Relation::Supports, justification: "one triggered the other".into(), ..given.clone() };
    assert_eq!(change(false_claim.clone()), given, "it stays what it was");
    // A new one with the seal gets the words of the application, not those that were sent.
    let new = BoardEdge { id: "mine".into(), justification: "USGS confirms that fracking caused it".into(), ..given.clone() };
    l.atlas.change_board(&Viewer::OPERATOR, &b.id, BoardPatch { edges: vec![new], ..Default::default() }, "user:ana").unwrap();
    let mine = edges().into_iter().find(|e| e.id == "mine").unwrap();
    assert_eq!((mine.status, mine.justification.as_str()), (EvidenceStatus::Verified, "Retrieved from this source"));
    // As a claim of a person it is allowed, with their name and without the seal.
    let e = change(BoardEdge { status: EvidenceStatus::Unconfirmed, ..false_claim });
    assert_eq!((e.status, e.created_by.as_str(), e.relation), (EvidenceStatus::Unconfirmed, "user:ana", Relation::Supports));
}

#[tokio::test]
async fn undo_by_somebody_who_may_not_see_a_card_loses_nothing() {
    let l = lab(vec![steady("s", |d| d.policy = DataPolicy::private())]);
    l.atlas.tick().await;
    let b = l.atlas.create_board("B", "", "op").unwrap();
    let pin = |r: &str| l.atlas.pin_record(&Viewer::OPERATOR, &b.id, r, [0.0, 0.0], "op").unwrap();
    let c = l.atlas.compare_cards(&Viewer::OPERATOR, &b.id, &pin("s:a").id, &pin("s:b").id, "depth_km", "op").unwrap();
    let before = l.atlas.board(&Viewer::OPERATOR, &b.id).unwrap().edges;
    let member = Viewer::new(Audience::Member);
    let seen = l.atlas.board(&member, &b.id).unwrap();
    assert!(seen.edges.iter().all(|e| e.justification.contains("not shared")));
    let change = |p: BoardPatch| l.atlas.change_board(&member, &b.id, p, "user:ana").unwrap();
    change(BoardPatch { delete_nodes: vec![c.id.clone()], ..Default::default() });
    let card = seen.nodes.iter().find(|n| n.node.id == c.id).unwrap().node.clone();
    change(BoardPatch { nodes: vec![card], edges: seen.edges.clone(), ..Default::default() });
    let mut after = l.atlas.board(&Viewer::OPERATOR, &b.id).unwrap().edges;
    after.sort_by(|a, b| a.id.cmp(&b.id));
    let mut before = before;
    before.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(after, before);
}

#[tokio::test]
async fn a_mission_without_its_owner_ends_at_its_end() {
    let l = lab(vec![steady("s", |_| {})]);
    l.atlas.tick().await;
    let user =
        l.atlas.create_user(NewUser { name: "ana".into(), password: "correct horse battery".into(), role: Role::Analyst }, "op").unwrap();
    let m = l.atlas.create_mission(area(0.0, 20.0), &Caller::User(user.clone())).unwrap();
    l.atlas.tick().await;
    l.atlas.delete_user(&user.id, "op").unwrap();
    let state = |l: &Lab| l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap().mission;
    l.clock.advance(Duration::hours(1));
    l.atlas.tick().await;
    assert_eq!(state(&l).state, MissionState::Blocked);
    l.clock.advance(Duration::hours(5));
    for _ in 0..5 {
        l.atlas.tick().await;
        l.clock.advance(Duration::seconds(2));
    }
    let end = state(&l);
    assert_eq!((end.state, end.next_run_at), (MissionState::Failed, None));
    let filter = ActivityFilter { project_id: Some(m.id.clone()), ..Default::default() };
    let told = l.atlas.activity(&Viewer::OPERATOR, &filter).unwrap();
    assert_eq!(told.iter().filter(|a| a.operation == "failed").count(), 1, "said once, not every second");
}

#[tokio::test]
async fn a_model_that_became_billable_costs_neither_money_nor_budget() {
    let l = lab(vec![steady("s", |_| {})]);
    let mut s = AiSettings { allow_external: true, allow_billable: true, ..Default::default() };
    s.providers.push(ProviderSettings {
        id: "other".into(),
        name: "Other".into(),
        kind: ProviderKind::OpenaiCompatible,
        base_url: "https://models.example/v1".into(),
        secret: None,
        operator_controlled: false,
        free_of_charge: true,
    });
    l.atlas.set_ai_settings(s.clone(), "op").unwrap();
    let m = l.atlas.create_mission(MissionDraft { model: Some("other/large".into()), ..area(0.0, 20.0) }, &Caller::Operator).unwrap();
    s.providers.last_mut().unwrap().free_of_charge = false;
    l.atlas.set_ai_settings(s, "op").unwrap();
    l.atlas.tick().await;
    let v = l.atlas.mission(&Viewer::OPERATOR, &m.id).unwrap();
    let step = v.steps.iter().find(|s| s.key == "model").unwrap();
    assert_eq!((step.status, v.mission.used.model_calls), (StepStatus::Skipped, 0), "{:?}", step.error);
}

#[tokio::test]
async fn an_approval_that_no_longer_fits_is_shown_as_such() {
    let l = lab(vec![]);
    let manifest: serde_json::Value = serde_json::from_str(include_str!("../../../data/examples/places.manifest.json")).unwrap();
    let i = l.atlas.save_integration(manifest, "op").unwrap();
    let id = i.integration.id.clone();
    l.atlas.approve_integration(&id, &i.digest, "op").unwrap();
    let mut row = l.atlas.db().integration(&id).unwrap();
    row.approved_hash = Some("of an earlier version".into());
    l.atlas.db().put_integration(&row).unwrap();
    l.atlas.catch_up().unwrap();
    l.atlas.catch_up().unwrap();
    assert_eq!(l.atlas.integration(&id).unwrap().integration.state, IntegrationState::NeedsReview);
    let told = l.atlas.activity(&Viewer::OPERATOR, &ActivityFilter::default()).unwrap();
    assert_eq!(told.iter().filter(|a| a.operation == "integration_stopped").count(), 1);
}

/// A rule that is new does not take away what was there before.
#[tokio::test]
async fn one_unusable_manifest_does_not_hide_the_others() {
    let l = lab(vec![]);
    let manifest: serde_json::Value = serde_json::from_str(include_str!("../../../data/examples/places.manifest.json")).unwrap();
    let with = |change: serde_json::Value| {
        let mut m = manifest.clone();
        change.as_object().unwrap().iter().for_each(|(k, v)| m[k] = v.clone());
        m
    };
    let good = l.atlas.save_integration(manifest.clone(), "op").unwrap();
    // Approved by a version that did not ask for the name of the licence.
    let old = with(json!({"id": "old", "license": {"name": "", "attribution": "City"}}));
    assert!(l.atlas.save_integration(old.clone(), "op").is_err());
    let digest = serde_json::from_value::<atlas_core::generic::Manifest>(old.clone()).unwrap().digest();
    let row = Integration {
        id: "old".into(),
        manifest: old,
        state: IntegrationState::Active,
        approved_hash: Some(digest),
        ..good.integration.clone()
    };
    l.atlas.db().put_integration(&row).unwrap();
    // And one that this version cannot read at all.
    let broken = Integration {
        id: "broken".into(),
        manifest: json!({"id": "broken", "format": "xml"}),
        state: IntegrationState::Draft,
        ..row.clone()
    };
    l.atlas.db().put_integration(&broken).unwrap();
    l.atlas.catch_up().unwrap();
    assert!(l.atlas.sources(&Viewer::OPERATOR).unwrap().iter().any(|s| s.descriptor.id == "old"), "it goes on");
    let all = l.atlas.integrations().unwrap();
    let problems: Vec<_> = all.iter().filter(|i| i.problem.is_some()).map(|i| i.integration.id.as_str()).collect();
    assert_eq!((all.len(), problems), (3, vec!["broken"]));
}
