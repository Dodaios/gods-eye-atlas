mod common;

use atlas_connector::ConnectorError;
use atlas_core::domain::*;
use atlas_core::*;
use common::*;
use serde_json::json;
use std::sync::Arc;

fn h(n: i64) -> Duration {
    Duration::hours(n)
}

#[tokio::test]
async fn failures_keep_the_data_slow_down_and_recover() {
    let mut calls = 0;
    let l = lab(vec![fake(descriptor("s", kinds::EARTHQUAKE, DataPolicy::open(None)), move |now| {
        calls += 1;
        match calls {
            1 => records(vec![quake("s", "a", 5.0, 10.0, now)], now),
            2..=6 => Err(ConnectorError::schema("changed format")),
            _ => records(vec![quake("s", "a", 5.0, 10.0, start())], now),
        }
    })]);
    let status = || l.atlas.sources(&Viewer::OPERATOR).unwrap()[0].status.clone();
    assert_eq!(status().state, SourceState::Pending);
    l.atlas.tick().await;
    assert_eq!((status().state, status().record_count), (SourceState::Live, 1));
    for _ in 0..3 {
        l.clock.advance(Duration::seconds(700));
        l.atlas.tick().await;
    }
    let s = status();
    assert_eq!((s.consecutive_failures, s.record_count), (3, 1), "stored data survives a broken response");
    assert!(s.suspended_until.is_some() && s.last_error.unwrap().contains("changed format"));
    l.clock.advance(Duration::seconds(60));
    l.atlas.tick().await;
    assert_eq!(status().consecutive_failures, 3, "no request while suspended");
    l.clock.advance(h(3));
    assert_eq!(status().state, SourceState::Stale);
    for _ in 0..3 {
        l.clock.advance(h(1));
        l.atlas.tick().await;
    }
    assert_eq!((status().consecutive_failures, status().state), (0, SourceState::Live));
}

#[tokio::test]
async fn people_cannot_refresh_faster_than_the_provider_permits_and_offline_means_offline() {
    let l = lab(vec![fake(descriptor("s", kinds::EARTHQUAKE, DataPolicy::open(None)), |now| {
        records(vec![quake("s", "a", 5.0, 1.0, now)], now)
    })]);
    l.atlas.refresh("s").await.unwrap();
    assert!(matches!(l.atlas.refresh("s").await, Err(AtlasError::Conflict(_))));
    l.clock.advance(Duration::seconds(61));
    l.atlas.set_offline(true, "operator").unwrap();
    assert!(matches!(l.atlas.refresh("s").await, Err(AtlasError::Unavailable(_))));
    l.clock.advance(h(5));
    l.atlas.tick().await;
    let s = &l.atlas.sources(&Viewer::OPERATOR).unwrap()[0].status;
    assert_eq!((s.state, s.consecutive_failures, s.record_count, s.next_refresh), (SourceState::Offline, 0, 1, None));
}

/// The desktop app and an MCP server share an installation: one of them asks the providers, and
/// when it ends, the other one goes on.
#[tokio::test]
async fn one_program_looks_after_an_installation_and_another_takes_over() {
    let source =
        || fake(descriptor("s", kinds::EARTHQUAKE, DataPolicy::open(None)), |now| records(vec![quake("s", "a", 5.0, 1.0, now)], now));
    let first = lab(vec![source()]);
    let options = Options { connectors: vec![source()], secrets: Arc::new(MemorySecrets::default()), ..Options::new(first.dir.path()) };
    let second = Atlas::open(options).unwrap();
    assert!(first.atlas.is_keeper() && !second.is_keeper());
    let count = |a: &Atlas| a.sources(&Viewer::OPERATOR).unwrap()[0].status.record_count;

    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let running = tokio::spawn({
        let second = second.clone();
        async move { second.run(async { drop(stopped.await) }).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert_eq!((second.is_keeper(), count(&second)), (false, 0), "it does not ask while the first one runs");
    // What the first one stores is seen by the second.
    first.atlas.tick().await;
    assert_eq!(count(&second), 1);

    let Lab { dir, atlas, clock: _ } = first;
    drop(atlas);
    tokio::time::timeout(std::time::Duration::from_secs(8), async {
        while !second.is_keeper() {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the second one takes over");
    stop.send(()).unwrap();
    running.await.unwrap();
    drop(dir);
}

#[tokio::test]
async fn the_journal_can_be_filtered_by_source() {
    let source = |id: &str| {
        let (d, id) = (descriptor(id, kinds::EARTHQUAKE, DataPolicy::open(None)), id.to_owned());
        fake(d, move |now| records(vec![quake(&id, "a", 5.0, 1.0, now)], now))
    };
    let l = lab(vec![source("one"), source("two")]);
    l.atlas.tick().await;
    let of = |id: &str| {
        let f = ActivityFilter { source_id: Some(id.into()), ..Default::default() };
        l.atlas.activity(&Viewer::OPERATOR, &f).unwrap()
    };
    assert!(!of("one").is_empty() && of("one").iter().all(|a| a.source_id.as_deref() == Some("one")));
    assert!(of("three").is_empty());
}

#[tokio::test]
async fn the_first_delivery_is_not_news_and_later_changes_are() {
    let mut n = 0;
    let l = lab(vec![fake(descriptor("s", kinds::EARTHQUAKE, DataPolicy::open(None)), move |now| {
        n += 1;
        records(vec![quake("s", "a", if n > 1 { 5.4 } else { 5.0 }, 1.0, start()), quake("s", &format!("k{n}"), 4.0, 1.0, now)], now)
    })]);
    let events = |stream| l.atlas.activity(&Viewer::OPERATOR, &ActivityFilter { stream: Some(stream), ..Default::default() }).unwrap();
    l.atlas.tick().await;
    assert!(events(Stream::Event).is_empty());
    assert_eq!(events(Stream::System)[0].message, "Source s: 2 new");
    l.clock.advance(h(1));
    l.atlas.tick().await;
    let e = events(Stream::Event);
    assert_eq!(e.iter().map(|e| e.operation.as_str()).collect::<Vec<_>>(), ["new", "revised"]);
    assert!(e[1].message.contains("value"), "{}", e[1].message);
}

fn restricted() -> DataPolicy {
    DataPolicy {
        classification: Classification::Shared,
        approved_fields: Some(vec!["depth_km".into()]),
        ai_local: true,
        ..DataPolicy::private()
    }
}

#[tokio::test]
async fn every_way_out_obeys_the_source_policy() {
    let source =
        |id: &'static str, p| fake(descriptor(id, kinds::EARTHQUAKE, p), move |now| records(vec![quake(id, "a", 5.0, 10.0, now)], now));
    let l = lab(vec![source("open", DataPolicy::open(None)), source("restricted", restricted()), source("private", DataPolicy::private())]);
    l.atlas.tick().await;
    let a = &l.atlas;
    let seen = |audience| {
        a.records(&Viewer::new(audience), &RecordFilter::default())
            .unwrap()
            .items
            .into_iter()
            .map(|r| r.record.source_id)
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(seen(Audience::Operator).len(), 3);
    assert_eq!(seen(Audience::Member), ["open", "restricted"].map(String::from).into());
    assert_eq!(seen(Audience::LocalAi), ["open", "restricted"].map(String::from).into());
    for outside in [Audience::ExternalAi, Audience::PublicWeb] {
        assert_eq!(seen(outside), ["open"].map(String::from).into());
    }
    // Withheld fields are neither returned nor can they be found out by filtering.
    let api = Viewer::new(Audience::ApiClient);
    let r = a.record(&api, "restricted:a").unwrap().record;
    assert_eq!((r.value, r.attributes.contains_key("secret_note"), r.attributes.contains_key("depth_km")), (None, false, true));
    let probe = RecordFilter { min_value: Some(4.0), source_ids: vec!["restricted".into()], ..Default::default() };
    assert_eq!(a.count(&api, &probe).unwrap(), 0);
    assert_eq!(a.count(&Viewer::OPERATOR, &probe).unwrap(), 1);
    assert!(matches!(a.record(&api, "private:a"), Err(AtlasError::Forbidden(_))));
    // Tools follow the same rules.
    let found = |v: &Viewer| a.call_tool(v, "get_earthquakes", json!({})).unwrap().data["earthquakes"].as_array().unwrap().len();
    assert_eq!((found(&Viewer::OPERATOR), found(&Viewer::new(Audience::ExternalAi))), (3, 1));
    assert!(a.call_tool(&Viewer::new(Audience::ExternalAi), "get_research_board", json!({})).is_err());

    let out = l.dir.path().join("public");
    let report = a.publish(&out).unwrap();
    assert_eq!((report.sources.as_slice(), report.left_out.len()), (["open".to_owned()].as_slice(), 2));
    for f in walk(&out) {
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(!text.contains("restricted") && !text.contains("private:"), "{}", f.display());
    }
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let entries = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
    entries.flat_map(|p| if p.is_dir() { walk(&p) } else { vec![p] }).collect()
}

#[tokio::test]
async fn keys_are_limited_shown_once_and_end_at_once() {
    let l = lab(vec![fake(descriptor("s", kinds::EARTHQUAKE, DataPolicy::open(None)), |now| {
        records(vec![quake("s", "a", 5.0, 1.0, now)], now)
    })]);
    l.atlas.tick().await;
    let a = &l.atlas;
    let new = |sources: Vec<String>| NewApiKey {
        name: "test".into(),
        scopes: vec![Scope::DataRead],
        source_ids: sources,
        requests_per_minute: 60,
        expires_in_days: Some(1),
    };
    let none = a.create_api_key(new(vec![]), "op").unwrap();
    let some = a.create_api_key(new(vec!["s".into()]), "op").unwrap();
    let count = |k: &ApiKey| a.count(&Caller::Key(k.clone()).viewer(), &RecordFilter::default()).unwrap();
    assert_eq!((count(&none.item), count(&some.item)), (0, 1), "a key without sources reads nothing");
    let caller = Caller::Key(a.authenticate_key(&some.secret).unwrap());
    assert!(caller.may(Permission::Read) && !caller.may(Permission::BoardsRead) && !caller.may(Permission::Administer));
    let rotated = a.rotate_api_key(&some.item.id, "op").unwrap();
    assert!(a.authenticate_key(&some.secret).is_err(), "the old secret ends with the rotation");
    assert!(a.authenticate_key(&rotated.secret).is_ok());
    l.clock.advance(h(25));
    assert!(a.authenticate_key(&rotated.secret).is_err(), "expired");
    let file = std::fs::read(l.dir.path().join("atlas.db")).unwrap();
    let wal = std::fs::read(l.dir.path().join("atlas.db-wal")).unwrap_or_default();
    let secret = &some.secret.as_bytes()[6..];
    assert!(!file.windows(64).chain(wal.windows(64)).any(|w| w == secret), "secrets are never stored");
}

#[test]
fn accounts_have_roles_and_the_last_administrator_stays() {
    let l = lab(vec![]);
    let a = &l.atlas;
    let user = |name: &str, role| a.create_user(NewUser { name: name.into(), password: "correct horse battery".into(), role }, "op");
    let admin = user("ada", Role::Admin).unwrap();
    user("vera", Role::Viewer).unwrap();
    assert!(a.create_user(NewUser { name: "x".into(), password: "short".into(), role: Role::Viewer }, "op").is_err());
    assert!(a.sign_in("vera", "wrong password!").is_err() && a.sign_in("nobody", "correct horse battery").is_err());
    let s = a.sign_in("vera", "correct horse battery").unwrap();
    let vera = Caller::User(a.session_user(&s.secret).unwrap().unwrap());
    assert!(vera.may(Permission::Read) && !vera.may(Permission::BoardsWrite) && !vera.may(Permission::Administer));
    a.set_password("vera", "another long password", "op").unwrap();
    assert!(a.session_user(&s.secret).unwrap().is_none(), "a new password ends every session");
    assert!(matches!(a.delete_user(&admin.id, "op"), Err(AtlasError::Conflict(_))));
}

#[tokio::test]
async fn two_earthquakes_are_compared_with_a_traceable_calculation() {
    let mut n = 0;
    let l = lab(vec![fake(descriptor("s", kinds::EARTHQUAKE, DataPolicy::open(None)), move |now| {
        n += 1;
        records(vec![quake("s", "a", 5.0, if n > 1 { 35.0 } else { 33.5 }, start()), quake("s", "b", 6.0, 10.0, start() + h(1))], now)
    })]);
    l.atlas.tick().await;
    let a = &l.atlas;
    let b = a.create_board("Depths", "", "op").unwrap();
    let (x, y) = (
        a.pin_record(&Viewer::OPERATOR, &b.id, "s:a", [0.0, 0.0], "op").unwrap(),
        a.pin_record(&Viewer::OPERATOR, &b.id, "s:b", [300.0, 0.0], "op").unwrap(),
    );
    let c = a.compare_cards(&Viewer::OPERATOR, &b.id, &x.id, &y.id, "depth_km", "op").unwrap();
    assert_eq!(c.title, "Difference in depth: +23.5 km");
    assert_eq!(c.data["formula"], "33.5 km − 10 km = 23.5 km");
    let v = a.board(&Viewer::OPERATOR, &b.id).unwrap();
    let inputs: Vec<_> = v.edges.iter().filter(|e| e.from == c.id).map(|e| (e.to.clone(), e.relation, e.status)).collect();
    assert_eq!(
        inputs,
        [
            (x.id.clone(), Relation::CalculatedFrom, EvidenceStatus::Computed),
            (y.id.clone(), Relation::CalculatedFrom, EvidenceStatus::Computed)
        ]
    );
    assert_eq!(v.nodes.iter().filter(|n| n.node.node_type == NodeType::DataSource).count(), 1, "one source card for both");

    // The provider corrects the depth: the card is marked, its content stays as it was pinned.
    l.clock.advance(h(1));
    a.tick().await;
    let v = a.board(&Viewer::OPERATOR, &b.id).unwrap();
    let card = v.nodes.iter().find(|n| n.node.id == x.id).unwrap();
    assert!(card.outdated && card.node.record.as_ref().unwrap().attributes["depth_km"] == 33.5);

    // Undo: deleting and restoring the calculation gives the same result again.
    let old = v.nodes.iter().find(|n| n.node.id == c.id).unwrap().node.clone();
    let edges: Vec<_> = v.edges.iter().filter(|e| e.from == c.id).cloned().collect();
    a.change_board(&Viewer::OPERATOR, &b.id, BoardPatch { delete_nodes: vec![c.id.clone()], ..Default::default() }, "op").unwrap();
    let mut forged = old.clone();
    forged.data["difference"] = json!(9999.0);
    a.change_board(&Viewer::OPERATOR, &b.id, BoardPatch { nodes: vec![forged], edges, ..Default::default() }, "op").unwrap();
    let back = a.board(&Viewer::OPERATOR, &b.id).unwrap();
    assert_eq!(
        back.nodes.iter().find(|n| n.node.id == c.id).unwrap().node.data["difference"],
        23.5,
        "calculations are repeated, not believed"
    );

    let md = a.export_board(&Viewer::OPERATOR, &b.id, ExportFormat::Markdown).unwrap();
    assert!(md.contains("33.5 km − 10 km = 23.5 km") && md.contains("Data from s") && md.contains("does not state a cause"));
}

#[tokio::test]
async fn cards_cannot_pretend_to_be_evidence() {
    let l = lab(vec![fake(descriptor("s", kinds::EARTHQUAKE, DataPolicy::open(None)), |now| {
        records(vec![quake("s", "a", 5.0, 1.0, now)], now)
    })]);
    l.atlas.tick().await;
    let a = &l.atlas;
    let b = a.create_board("B", "", "op").unwrap();
    let card = |id: &str, t: &str, c: &str| -> BoardNode {
        serde_json::from_value(json!({"id": id, "board_id": b.id, "node_type": t, "class": c, "title": "x", "x": 0, "y": 0, "created_by": "s", "created_at": start(), "updated_at": start()})).unwrap()
    };
    let put = |n: Vec<BoardNode>, e: Vec<BoardEdge>| {
        a.change_board(&Viewer::OPERATOR, &b.id, BoardPatch { nodes: n, edges: e, ..Default::default() }, "op")
    };
    assert!(put(vec![card("1", "measurement", "observation")], vec![]).is_err());
    assert!(put(vec![card("1", "note", "observation")], vec![]).is_err());
    assert!(put(vec![card("1", "calculation", "calculation")], vec![]).is_err());
    put(vec![card("n1", "hypothesis", "human_hypothesis"), card("n2", "note", "annotation")], vec![]).unwrap();
    // The contents of a pinned record come from the database, whatever the client sends.
    let mut pinned = card("p", "note", "annotation");
    pinned.record_id = Some("s:a".into());
    pinned.record = Some(quake("s", "a", 9.9, 1.0, start()));
    put(vec![pinned], vec![]).unwrap();
    let v = a.board(&Viewer::OPERATOR, &b.id).unwrap();
    let p = v.nodes.iter().find(|n| n.node.id == "p").unwrap();
    assert_eq!((p.node.record.as_ref().unwrap().value, p.node.class), (Some(5.0), EvidenceClass::Observation));
    let edge = |status: &str, from: &str, why: &str| -> BoardEdge {
        serde_json::from_value(json!({"id": "e", "board_id": b.id, "from": from, "to": "n2", "relation": "supports", "status": status, "justification": why, "created_by": "", "created_at": start()})).unwrap()
    };
    assert!(put(vec![], vec![edge("verified", "n1", "because")]).is_err(), "nobody can declare a link verified");
    assert!(put(vec![], vec![edge("unconfirmed", "n1", " ")]).is_err(), "a link needs a reason");
    assert!(put(vec![], vec![edge("unconfirmed", "n2", "self")]).is_err());
    put(vec![], vec![edge("unconfirmed", "n1", "because")]).unwrap();
    let mut g1 = card("g1", "group", "annotation");
    let mut g2 = card("g2", "group", "annotation");
    g1.parent_id = Some("g2".into());
    g2.parent_id = Some("g1".into());
    assert!(put(vec![g1, g2], vec![]).is_err(), "groups cannot contain each other");
}

#[tokio::test]
async fn an_empty_layer_says_why() {
    let l = lab(vec![fake(descriptor("s", kinds::EARTHQUAKE, DataPolicy::open(None)), |now| {
        records(vec![quake("s", "a", 5.0, 1.0, now)], now)
    })]);
    let a = &l.atlas;
    let note = |q: LayerQuery| a.layer_data(&Viewer::OPERATOR, "s-layer", &q).unwrap();
    assert_eq!(note(LayerQuery::default()).note, LayerNote::AwaitingFirstRefresh);
    a.tick().await;
    assert_eq!((note(LayerQuery::default()).note, note(LayerQuery::default()).total), (LayerNote::Data, 1));
    let bbox = |s| Some(BBox::parse(s).unwrap());
    assert_eq!(note(LayerQuery { bbox: bbox("0,40,5,45"), ..Default::default() }).note, LayerNote::NoEvents);
    assert_eq!(note(LayerQuery { bbox: bbox("-120,30,-110,40"), ..Default::default() }).note, LayerNote::NoCoverage);
    let past = note(LayerQuery { at: Some(start() - h(24)), ..Default::default() });
    assert_eq!((past.note, past.time_basis), (LayerNote::NoHistory, TimeBasis::EventChronology));
    a.set_source_enabled("s", false, "op").unwrap();
    assert_eq!(note(LayerQuery { bbox: bbox("0,40,5,45"), ..Default::default() }).note, LayerNote::SourceDisabled);
}

#[tokio::test]
async fn an_integration_works_only_while_its_exact_manifest_is_approved() {
    let l = lab(vec![]);
    let a = &l.atlas;
    a.set_offline(true, "op").unwrap();
    let read = |f: &str| std::fs::read(format!("{}/../../data/examples/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let manifest: serde_json::Value = serde_json::from_slice(&read("places.manifest.json")).unwrap();
    let preview = a.preview_integration(manifest.clone(), Some(read("places.geojson"))).await.unwrap();
    assert_eq!((preview.total, preview.problem), (3, None));
    let i = a.save_integration(manifest.clone(), "op").unwrap();
    assert_eq!(i.integration.state, IntegrationState::Draft);
    assert!(a.import_file("demo-study-area", &read("places.geojson"), "op").is_err(), "not approved yet");
    assert!(a.approve_integration("demo-study-area", "something else", "op").is_err());
    a.approve_integration("demo-study-area", &i.digest, "op").unwrap();
    assert_eq!(a.import_file("demo-study-area", &read("places.geojson"), "op").unwrap().new, 3, "works offline");
    let visible = |v: &Viewer| a.count(v, &RecordFilter::default()).unwrap();
    assert_eq!((visible(&Viewer::OPERATOR), visible(&Viewer::new(Audience::ApiClient))), (3, 0));

    // A changed manifest stops the integration until someone looks at it.
    let mut changed = manifest;
    changed["policy"] = json!({"classification": "public", "retention_days": null, "redistribute": true, "ai_local": true, "ai_external": true, "export": true, "public_web": true});
    let i = a.save_integration(changed, "op").unwrap();
    assert_eq!((i.integration.state, visible(&Viewer::OPERATOR)), (IntegrationState::NeedsReview, 0));
    a.approve_integration("demo-study-area", &i.digest, "op").unwrap();
    assert_eq!(visible(&Viewer::OPERATOR), 3);
    a.disable_integration("demo-study-area", "op").unwrap();
    assert_eq!(visible(&Viewer::OPERATOR), 0, "revocation takes effect at once");
    assert_eq!(a.delete_integration("demo-study-area", "op").unwrap(), 3);
}
