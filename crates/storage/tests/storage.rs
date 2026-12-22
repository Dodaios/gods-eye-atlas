use atlas_domain::*;
use atlas_storage::*;
use serde_json::json;
use tempfile::TempDir;

fn open() -> (TempDir, Db) {
    let dir = TempDir::new().unwrap();
    let db = Db::open(&dir.path().join("atlas.db")).unwrap();
    (dir, db)
}

fn t(hour: i64) -> Timestamp {
    "2026-12-01T00:00:00Z".parse::<Timestamp>().unwrap() + Duration::hours(hour)
}

fn quake(key: &str, lon: f64, lat: f64, mag: f64, at: Timestamp) -> Record {
    Record {
        geometry: Some(Geometry::Point([lon, lat])),
        value: Some(mag),
        published_at: Some(at),
        ..Record::new("usgs", key, kinds::EARTHQUAKE, format!("M {mag} near Köln"), at, at)
    }
}

fn ids(p: &Page) -> Vec<&str> {
    p.items.iter().map(|h| h.record.source_key.as_str()).collect()
}

#[test]
fn a_correction_creates_a_revision_and_the_past_stays_readable() {
    let (_d, db) = open();
    let first = quake("a", 10.0, 10.0, 5.0, t(0));
    let corrected = Record { value: Some(5.4), published_at: Some(t(2)), retrieved_at: t(3), ..first.clone() };
    assert_eq!(db.ingest_records(std::slice::from_ref(&first), t(1)).unwrap().changes[0].kind, ChangeKind::New);
    assert_eq!(db.ingest_records(std::slice::from_ref(&first), t(2)).unwrap().unchanged, 1);
    let r = db.ingest_records(&[corrected], t(3)).unwrap();
    assert_eq!((r.changes[0].kind, r.changes[0].revision), (ChangeKind::Revised, 2));
    assert!(r.changes[0].changed.contains(&"value".to_owned()));

    let value_at = |h| {
        db.query_records(&RecordQuery { as_of: Some(t(h)), ..Default::default() }).unwrap().items.first().map(|i| i.record.value.unwrap())
    };
    assert_eq!(value_at(0), None, "not known yet");
    assert_eq!(value_at(1), Some(5.0));
    assert_eq!(value_at(2), Some(5.0));
    assert_eq!(value_at(3), Some(5.4));
    let revs = db.revisions("usgs:a").unwrap();
    assert_eq!((revs[0].known_from, revs[0].known_to), (t(1), Some(t(3))));
    assert_eq!((revs[1].known_from, revs[1].known_to), (t(3), None));
    assert_eq!(db.knowledge_since().unwrap(), Some(t(1)));
}

#[test]
fn a_late_older_statement_never_replaces_a_newer_one() {
    let (_d, db) = open();
    let newer = Record { published_at: Some(t(5)), ..quake("a", 0.0, 0.0, 6.0, t(0)) };
    let older = Record { published_at: Some(t(1)), value: Some(4.0), ..newer.clone() };
    db.ingest_records(&[newer], t(6)).unwrap();
    assert_eq!(db.ingest_records(&[older], t(7)).unwrap().out_of_order, 1);
    assert_eq!(db.record("usgs:a").unwrap().record.value, Some(6.0));
}

#[test]
fn withdrawn_records_leave_the_map_but_not_the_history() {
    let (_d, db) = open();
    let r = quake("a", 0.0, 0.0, 6.0, t(0));
    db.ingest_records(std::slice::from_ref(&r), t(1)).unwrap();
    let rep = db.ingest_records(&[Record { status: RecordStatus::Withdrawn, published_at: Some(t(2)), ..r }], t(2)).unwrap();
    assert_eq!(rep.changes[0].kind, ChangeKind::Withdrawn);
    assert!(db.query_records(&RecordQuery::default()).unwrap().items.is_empty());
    assert_eq!(db.query_records(&RecordQuery { as_of: Some(t(1)), ..Default::default() }).unwrap().items.len(), 1);
    assert_eq!(db.query_records(&RecordQuery { include_withdrawn: true, ..Default::default() }).unwrap().items.len(), 1);
}

#[test]
fn spatial_search_crosses_the_antimeridian() {
    let (_d, db) = open();
    db.ingest_records(
        &[quake("fiji", 178.0, -18.0, 5.0, t(1)), quake("samoa", -172.0, -14.0, 5.0, t(2)), quake("peru", -75.0, -12.0, 5.0, t(3))],
        t(4),
    )
    .unwrap();
    let q = RecordQuery { bbox: Some(BBox::parse("170,-30,-165,0").unwrap()), ..Default::default() };
    assert_eq!(ids(&db.query_records(&q).unwrap()), ["samoa", "fiji"]);
}

#[test]
fn filters_combine_and_an_empty_permission_list_matches_nothing() {
    let (_d, db) = open();
    let uv = Record {
        valid_from: Some(t(0)),
        valid_to: Some(t(24)),
        value: Some(0.0),
        ..Record::new("dwd", "x", kinds::UV_INDEX, "UV", t(0), t(0))
    };
    db.ingest_records(&[quake("a", 0.0, 0.0, 4.0, t(1)), quake("b", 0.0, 0.0, 6.0, t(2)), uv], t(3)).unwrap();
    let count = |q: RecordQuery| db.count_records(&q).unwrap();
    assert_eq!(count(RecordQuery { min_value: Some(5.0), ..Default::default() }), 1);
    assert_eq!(count(RecordQuery { kinds: vec![kinds::UV_INDEX.into()], valid_at: Some(t(12)), ..Default::default() }), 1);
    assert_eq!(count(RecordQuery { kinds: vec![kinds::UV_INDEX.into()], valid_at: Some(t(24)), ..Default::default() }), 0);
    assert_eq!(count(RecordQuery { valid_at: Some(t(30)), ..Default::default() }), 2, "records without validity always match");
    assert_eq!(count(RecordQuery { source_ids: Some(vec![]), ..Default::default() }), 0);
    assert_eq!(count(RecordQuery { from: Some(t(2)), to: Some(t(2)), ..Default::default() }), 1);
}

#[test]
fn text_search_ignores_accents_and_cannot_be_broken_by_syntax() {
    let (_d, db) = open();
    db.ingest_records(&[quake("a", 0.0, 0.0, 4.0, t(1))], t(1)).unwrap();
    let hits = |s: &str| db.count_records(&RecordQuery { text: Some(s.into()), ..Default::default() }).unwrap();
    assert_eq!(hits("koln"), 1);
    assert_eq!(hits("KÖL"), 1);
    assert_eq!(hits("nowhere"), 0);
    for odd in ["\"", "a OR *", "NEAR(", "title:", "'; DROP TABLE records;--", "", "()"] {
        db.count_records(&RecordQuery { text: Some(odd.into()), ..Default::default() }).unwrap();
    }
}

#[test]
fn pages_are_complete_and_free_of_duplicates_even_with_equal_times() {
    let (_d, db) = open();
    let all: Vec<_> = (0..25).map(|i| quake(&i.to_string(), 0.0, 0.0, 4.0, t(i / 10))).collect();
    db.ingest_records(&all, t(5)).unwrap();
    let (mut seen, mut cursor) = (std::collections::BTreeSet::new(), None);
    loop {
        let p = db.query_records(&RecordQuery { limit: Some(7), cursor, ..Default::default() }).unwrap();
        assert!(p.items.iter().all(|h| seen.insert(h.record.id.clone())));
        cursor = p.next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(seen.len(), 25);
}

/// A list of kinds or sources is answered from several ordered parts. That must look like one list.
#[test]
fn lists_from_several_sources_are_merged_in_order_and_counted() {
    let (_d, db) = open();
    let make = |source: &str, kind: &str, i: i64| Record::new(source, format!("{i}"), kind, format!("{source} {i}"), t(i % 7), t(0));
    let mut all: Vec<_> = (0..40).map(|i| make(["a", "b", "c"][i as usize % 3], ["x", "y"][i as usize % 2], i)).collect();
    db.ingest_records(&all, t(10)).unwrap();
    all[0].status = RecordStatus::Withdrawn;
    all[0].title = "gone".into();
    db.ingest_records(&all[..1], t(11)).unwrap();
    let query = |kinds: &[&str], sources: Option<&[&str]>| RecordQuery {
        kinds: kinds.iter().map(|s| s.to_string()).collect(),
        source_ids: sources.map(|l| l.iter().map(|s| s.to_string()).collect()),
        limit: Some(6),
        ..Default::default()
    };
    for (kinds, sources) in
        [(&[][..], None), (&[][..], Some(&["a", "b"][..])), (&["y", "x"][..], Some(&["c", "a"][..])), (&["x"][..], None)]
    {
        let mut q = query(kinds, sources);
        let mut seen = Vec::new();
        loop {
            let page = db.query_records(&q).unwrap();
            seen.extend(page.items.into_iter().map(|h| h.record));
            q.cursor = page.next;
            if q.cursor.is_none() {
                break;
            }
        }
        let fits = |r: &&Record| {
            r.title != "gone"
                && (kinds.is_empty() || kinds.contains(&r.kind.as_str()))
                && sources.is_none_or(|s| s.contains(&r.source_id.as_str()))
        };
        assert_eq!(seen.len(), all.iter().filter(fits).count(), "{kinds:?} {sources:?}");
        assert!(seen.windows(2).all(|w| w[0].event_time >= w[1].event_time));
        q.cursor = None;
        assert_eq!(db.count_records(&q).unwrap() as usize, seen.len());
    }
    let count = |s: &[&str]| db.count_records(&RecordQuery { limit: None, ..query(&[], Some(s)) }).unwrap();
    assert_eq!((count(&["a"]), count(&["a", "b", "c"]), count(&["d"]), count(&[])), (13, 39, 0, 0));
    db.delete_source_data("a").unwrap();
    db.delete_records_before("b", t(3)).unwrap();
    assert_eq!((count(&["a"]), count(&["b"])), (0, all.iter().filter(|r| r.source_id == "b" && r.event_time >= t(3)).count() as u64));
}

/// A database of the first version keeps everything and gains what the second version needs.
#[test]
fn an_older_database_is_brought_up_to_date() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("atlas.db");
    {
        let old = rusqlite::Connection::open(&path).unwrap();
        old.execute_batch(atlas_storage::MIGRATIONS[0]).unwrap();
        old.pragma_update(None, "user_version", 1).unwrap();
        let r = Record { geometry: Some(Geometry::Point([10.0, 50.0])), ..quake("a", 10.0, 50.0, 4.0, t(1)) };
        old.execute(
            "INSERT INTO records (rid, id, source_id, kind, event_time, value, withdrawn, revision, known_from, verified_at, hash, payload)
             VALUES (1, ?1, ?2, ?3, ?4, 4.0, 0, 1, 1, 1, '', ?5)",
            rusqlite::params![r.id, r.source_id, r.kind, r.event_time.timestamp_millis(), serde_json::to_string(&r).unwrap()],
        )
        .unwrap();
        old.execute("INSERT INTO record_box VALUES (1, 10, 10, 50, 50)", []).unwrap();
    }
    let db = Db::open(&path).unwrap();
    let q = RecordQuery { source_ids: Some(vec![quake("a", 0.0, 0.0, 4.0, t(1)).source_id]), ..Default::default() };
    assert_eq!((db.count_records(&q).unwrap(), db.query_records(&q).unwrap().items.len()), (1, 1));
    let bins = db.bin_records(&q, 2.0).unwrap();
    assert_eq!((bins.len(), bins[0].lon, bins[0].lat, bins[0].count), (1, 10.0, 50.0, 1));
}

#[test]
fn bins_add_up_and_carry_the_maximum() {
    let (_d, db) = open();
    db.ingest_records(&[quake("a", 1.0, 1.0, 4.0, t(1)), quake("b", 2.0, 2.0, 6.0, t(1)), quake("c", -100.0, 1.0, 5.0, t(1))], t(1))
        .unwrap();
    let mut bins = db.bin_records(&RecordQuery::default(), 10.0).unwrap();
    bins.sort_by_key(|b| b.count);
    assert_eq!(bins.iter().map(|b| b.count).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(bins[1].max_value, Some(6.0));
}

#[test]
fn series_keep_replaced_values_and_separate_forecast_issues() {
    let (_d, db) = open();
    let series = |id: &str, kind| Series {
        id: id.into(),
        source_id: "p".into(),
        kind,
        place: "Kaub".into(),
        metric: "water_level".into(),
        title: None,
        unit: "cm".into(),
        lon: None,
        lat: None,
        record_id: None,
    };
    let obs = |v| SeriesBatch { series: series("o", SeriesKind::Observation), points: vec![Point::observed(t(0), v)] };
    assert_eq!(db.ingest_series(&[obs(100.0)], t(1)).unwrap(), 1);
    assert_eq!(db.ingest_series(&[obs(100.0)], t(2)).unwrap(), 0);
    assert_eq!(db.ingest_series(&[obs(103.0)], t(3)).unwrap(), 1);
    let v = |as_of| db.points("o", &PointQuery { as_of, ..Default::default() }).unwrap().first().map(|p| p.value);
    assert_eq!((v(Some(t(0))), v(Some(t(2))), v(None)), (None, Some(100.0), Some(103.0)));

    let fc = |issued, value| SeriesBatch {
        series: series("f", SeriesKind::OfficialForecast),
        points: vec![Point { at: t(48), issued: Some(issued), value, p10: Some(value - 5.0), p90: Some(value + 5.0) }],
    };
    db.ingest_series(&[fc(t(0), 90.0)], t(1)).unwrap();
    db.ingest_series(&[fc(t(24), 95.0)], t(25)).unwrap();
    assert_eq!(db.points("f", &PointQuery::default()).unwrap().len(), 2);
    let latest = |as_of| db.points("f", &PointQuery { latest_issue: true, as_of, ..Default::default() }).unwrap()[0];
    assert_eq!(latest(None).value, 95.0);
    // Yesterday's forecast for tomorrow belongs to yesterday's knowledge.
    assert_eq!(latest(Some(t(2))).value, 90.0);
}

#[test]
fn grids_round_trip_and_the_nearest_time_is_found() {
    let (_d, db) = open();
    let g = |h| Grid {
        source_id: "gfs".into(),
        metric: "t".into(),
        label: "T".into(),
        unit: "°C".into(),
        issued: t(0),
        valid_at: t(h),
        width: 2,
        height: 2,
        bbox: BBox::WORLD,
        values: vec![h as f32, f32::NAN, 1.5, -2.0],
    };
    db.put_grids(&[g(0), g(6)]).unwrap();
    let got = db.grid("t", t(5)).unwrap();
    assert_eq!((got.values[0], got.values[3]), (6.0, -2.0));
    assert!(got.values[1].is_nan());
    // A refresh brings only new times; the others stay. An older run never replaces a newer one.
    db.put_grids(&[g(12), Grid { issued: t(-6), values: vec![9.0; 4], ..g(6) }]).unwrap();
    assert_eq!(db.list_grids().unwrap().len(), 3);
    assert_eq!(db.grid("t", t(6)).unwrap().values[0], 6.0);
    assert_eq!(db.delete_grids_before("gfs", t(6)).unwrap(), 1);
}

#[test]
fn deleting_a_source_removes_every_trace_of_it() {
    let (_d, db) = open();
    db.ingest_records(&[quake("a", 0.0, 0.0, 4.0, t(1)), Record::new("other", "b", "custom", "keep", t(1), t(1))], t(1)).unwrap();
    db.ingest_records(&[quake("a", 0.0, 0.0, 4.5, t(1))], t(2)).unwrap();
    assert_eq!(db.delete_source_data("usgs").unwrap(), 1);
    assert!(matches!(db.record("usgs:a"), Err(StorageError::NotFound(_))));
    assert_eq!(db.count_records(&RecordQuery { text: Some("koln".into()), ..Default::default() }).unwrap(), 0);
    assert_eq!(db.count_records(&RecordQuery::default()).unwrap(), 1);
}

fn mission(id: &str) -> Mission {
    serde_json::from_value(json!({"id":id,"title":"m","objective":"","starts_at":t(0),"ends_at":t(72),"interval_secs":900,"source_ids":[],"allow_research":false,
        "budget":{},"state":"RUNNING","board_id":"b","cycle":0,"created_at":t(0),"updated_at":t(0)})).unwrap()
}

#[test]
fn a_cancelled_mission_cannot_be_revived() {
    let (_d, db) = open();
    db.create_mission(&mission("m1")).unwrap();
    db.update_mission("m1", |m| m.state = MissionState::Cancelled).unwrap();
    let late = db.update_mission("m1", |m| m.state = MissionState::Running);
    assert!(matches!(late, Err(StorageError::Conflict(_))));
    assert_eq!(db.mission("m1").unwrap().state, MissionState::Cancelled);
}

#[test]
fn removing_a_card_removes_its_threads_and_dangling_threads_are_refused() {
    let (_d, db) = open();
    db.put_board(&Board { id: "b".into(), title: "B".into(), description: String::new(), created_at: t(0), updated_at: t(0) }).unwrap();
    let node = |id: &str| BoardNode {
        derived_from: vec![],
        id: id.into(),
        board_id: "b".into(),
        node_type: NodeType::Note,
        class: EvidenceClass::Annotation,
        title: id.into(),
        body: String::new(),
        x: 0.0,
        y: 0.0,
        width: None,
        height: None,
        parent_id: None,
        record_id: None,
        record_revision: None,
        record: None,
        source_id: None,
        data: json!(null),
        created_by: "operator".into(),
        created_at: t(0),
        updated_at: t(0),
    };
    let edge = |id: &str, to: &str| BoardEdge {
        id: id.into(),
        board_id: "b".into(),
        from: "n1".into(),
        to: to.into(),
        relation: Relation::Supports,
        status: EvidenceStatus::Unconfirmed,
        justification: "because".into(),
        source: None,
        record_revision: None,
        uncertainty: None,
        created_by: "operator".into(),
        created_at: t(0),
    };
    db.put_board_items(&[node("n1"), node("n2")], &[edge("e", "n2")], t(1)).unwrap();
    assert!(matches!(db.put_board_items(&[], &[edge("x", "ghost")], t(1)), Err(StorageError::NotFound(_))));
    db.change_board(&BoardChange { board_id: "b", delete_nodes: &["n2".to_owned()], ..Default::default() }, t(1)).unwrap();
    let c = db.board("b").unwrap();
    assert_eq!((c.nodes.len(), c.edges.len()), (1, 0));
    assert_eq!(c.board.updated_at, t(1));
}

#[test]
fn backup_and_restore_keep_the_data_and_the_replaced_file() {
    let (d, db) = open();
    db.ingest_records(&[quake("a", 0.0, 0.0, 4.0, t(1))], t(1)).unwrap();
    let copy = d.path().join("backup.db");
    db.backup_to(&copy).unwrap();
    assert!(matches!(db.backup_to(&copy), Err(StorageError::Conflict(_))), "an existing file is never overwritten");
    db.ingest_records(&[quake("later", 0.0, 0.0, 4.0, t(2))], t(2)).unwrap();
    let path = db.path().to_owned();
    drop(db);
    let kept = restore(&copy, &path).unwrap().kept.expect("there was a database before");
    let db = Db::open(&path).unwrap();
    assert_eq!(ids(&db.query_records(&RecordQuery::default()).unwrap()), ["a"]);
    let kept = Db::open(&kept).unwrap();
    assert_eq!(kept.count_records(&RecordQuery::default()).unwrap(), 2);

    let junk = d.path().join("junk.db");
    std::fs::write(&junk, b"not a database at all, just text that is long enough").unwrap();
    assert!(restore(&junk, &path).is_err());
    assert_eq!(db.count_records(&RecordQuery::default()).unwrap(), 1, "a damaged backup changes nothing");
}

/// Another account on the same computer must not read boards, keys or recent data.
#[cfg(unix)]
#[test]
fn only_the_owner_can_read_what_is_stored() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("new/atlas");
    let db = Db::open(&dir.join("atlas.db")).unwrap();
    db.ingest_records(&[quake("a", 0.0, 0.0, 4.0, t(1))], t(1)).unwrap();
    db.backup_to(&dir.join("copy.db")).unwrap();
    assert_eq!(mode(&dir), 0o700);
    for file in ["atlas.db", "atlas.db-wal", "atlas.db-shm", "copy.db"] {
        assert_eq!(mode(&dir.join(file)), 0o600, "{file}");
    }
    drop(db);
    // Files of an earlier version, and a backup that was copied carelessly.
    std::fs::set_permissions(dir.join("atlas.db"), PermissionsExt::from_mode(0o644)).unwrap();
    std::fs::set_permissions(dir.join("copy.db"), PermissionsExt::from_mode(0o644)).unwrap();
    assert_eq!(restore(&dir.join("copy.db"), &dir.join("other.db")).unwrap().kept, None);
    assert_eq!(mode(&dir.join("other.db")), 0o600);
    let _db = Db::open(&dir.join("atlas.db")).unwrap();
    assert_eq!(mode(&dir.join("atlas.db")), 0o600);
}

#[test]
fn activity_is_ordered_filtered_and_paged() {
    let (_d, db) = open();
    let mut a: Vec<_> = (0..5)
        .map(|i| Activity::new(if i % 2 == 0 { Stream::System } else { Stream::Event }, "x", "refresh", format!("{i}"), t(i)))
        .collect();
    db.add_activity(&mut a).unwrap();
    assert!(a.windows(2).all(|w| w[0].id < w[1].id));
    let sys = db.activity(Some(Stream::System), None, None, None, 2).unwrap();
    assert_eq!(sys.iter().map(|a| a.message.as_str()).collect::<Vec<_>>(), ["4", "2"]);
    assert_eq!(db.activity(Some(Stream::System), None, None, Some(sys[1].id), 9).unwrap().len(), 1);
    assert_eq!(db.activity(None, None, Some(t(1)), None, 9).unwrap().len(), 2, "replay up to a moment");
}

#[test]
fn readers_work_while_a_large_import_is_running() {
    let (_d, db) = open();
    std::thread::scope(|s| {
        s.spawn(|| {
            let all: Vec<_> =
                (0..4000).map(|i| quake(&i.to_string(), f64::from(i % 360) - 180.0, f64::from(i % 180) - 90.0, 4.0, t(1))).collect();
            db.ingest_records(&all, t(1)).unwrap();
        });
        for _ in 0..8 {
            s.spawn(|| {
                for _ in 0..50 {
                    let n = db.count_records(&RecordQuery::default()).unwrap();
                    assert!(n == 0 || n == 4000, "a half-finished import is never visible: {n}");
                }
            });
        }
    });
}

#[test]
fn using_a_key_cannot_undo_its_revocation() {
    let (_d, db) = open();
    let k: ApiKey = serde_json::from_value(json!({"id": "k", "name": "n", "prefix": "atlas_", "scopes": ["data:read"], "source_ids": [],
        "requests_per_minute": 1, "created_at": t(0)}))
    .unwrap();
    db.create_api_key(&k, "hash").unwrap();
    assert!(db.revoke_api_key("k", t(1)).unwrap());
    // The request had read the key before it was revoked and reports its use afterwards.
    db.touch_api_key("k", t(2)).unwrap();
    let now = db.api_key("k").unwrap();
    assert_eq!((now.revoked_at, now.last_used_at), (Some(t(1)), Some(t(2))));
    assert!(!db.revoke_api_key("k", t(3)).unwrap());
    assert_eq!(db.api_key("k").unwrap().revoked_at, Some(t(1)));
}

#[test]
fn a_board_changes_completely_or_not_at_all_and_never_another_one() {
    let (_d, db) = open();
    let board = |id: &str| Board { id: id.into(), title: id.into(), description: String::new(), created_at: t(0), updated_at: t(0) };
    let card = |id: &str, board: &str, title: &str| -> BoardNode {
        serde_json::from_value(
            json!({"id": id, "board_id": board, "node_type": "note", "class": "annotation", "title": title, "x": 0.0, "y": 0.0,
            "created_by": "x", "created_at": t(0), "updated_at": t(0)}),
        )
        .unwrap()
    };
    let thread = |id: &str, board: &str, from: &str, to: &str| -> BoardEdge {
        serde_json::from_value(json!({"id": id, "board_id": board, "from": from, "to": to, "relation": "supports", "status": "unconfirmed",
            "justification": "", "created_by": "x", "created_at": t(0)}))
        .unwrap()
    };
    db.put_board(&board("one")).unwrap();
    db.put_board(&board("two")).unwrap();
    db.put_board_items(&[card("a", "one", "A"), card("b", "one", "B")], &[thread("ab", "one", "a", "b")], t(1)).unwrap();
    db.put_board_items(&[card("z", "two", "Z")], &[], t(1)).unwrap();
    assert!(db.put_board_items(&[card("a", "two", "forged")], &[], t(2)).is_err());
    assert!(db.put_board_items(&[], &[thread("az", "two", "a", "z")], t(2)).is_err(), "no connection between boards");

    let gone = ["a".to_owned()];
    let change =
        |edges: &[BoardEdge]| db.change_board(&BoardChange { board_id: "one", delete_nodes: &gone, edges, ..Default::default() }, t(3));
    assert!(change(&[thread("bx", "one", "b", "nowhere")]).is_err());
    assert_eq!(db.board("one").unwrap().nodes.len(), 2, "the failed change took nothing away");
    change(&[]).unwrap();
    let left = db.board("one").unwrap();
    assert_eq!((left.nodes.len(), left.edges.len()), (1, 0));
    let (cards, threads) = db.removed_from_board("one").unwrap();
    assert_eq!((cards[0].title.as_str(), threads[0].id.as_str()), ("A", "ab"));
}

#[test]
fn a_complete_list_withdraws_what_it_no_longer_has() {
    let (_d, db) = open();
    db.ingest_records(&[quake("a", 0.0, 0.0, 4.0, t(1)), quake("b", 0.0, 0.0, 4.0, t(1))], t(1)).unwrap();
    let kept = db.query_records(&RecordQuery::default()).unwrap().items.into_iter().find(|h| h.record.source_key == "b").unwrap().record.id;
    let source = quake("a", 0.0, 0.0, 4.0, t(1)).source_id;
    let r = db.withdraw_missing(&source, &[kept.as_str()].into(), t(2)).unwrap();
    assert_eq!((r.changes.len(), r.changes[0].kind), (1, ChangeKind::Withdrawn));
    assert_eq!(ids(&db.query_records(&RecordQuery::default()).unwrap()), ["b"]);
    assert_eq!(ids(&db.query_records(&RecordQuery { as_of: Some(t(1)), ..Default::default() }).unwrap()).len(), 2);
    // It comes back when the provider lists it again.
    db.ingest_records(&[quake("a", 0.0, 0.0, 4.0, t(1))], t(3)).unwrap();
    assert_eq!(db.query_records(&RecordQuery::default()).unwrap().items.len(), 2);
}

#[test]
fn knowledge_begins_with_each_source() {
    let (_d, db) = open();
    assert_eq!(db.knowledge_since().unwrap(), None);
    db.ingest_records(&[quake("a", 0.0, 0.0, 4.0, t(1))], t(5)).unwrap();
    db.ingest_records(&[Record::new("late", "1", "x", "x", t(0), t(0))], t(9)).unwrap();
    let since = |s: &[&str]| db.since(&s.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap().into_iter().map(|(_, t)| t).max();
    assert_eq!(
        (since(&["usgs"]), since(&["late"]), since(&["usgs", "late"]), since(&["none"])),
        (Some(t(5)), Some(t(9)), Some(t(9)), None)
    );
    assert_eq!(db.knowledge_since().unwrap(), Some(t(5)));
}

/// A backup from before must not give back what was taken away since.
#[test]
fn restoring_revives_neither_access_nor_missions() {
    let (d, db) = open();
    let key = |id: &str| -> ApiKey {
        serde_json::from_value(json!({"id": id, "name": id, "prefix": "atlas_", "scopes": ["data:read"], "source_ids": [], "requests_per_minute": 1, "created_at": t(0)})).unwrap()
    };
    let user =
        |id: &str, role: &str| -> User { serde_json::from_value(json!({"id": id, "name": id, "role": role, "created_at": t(0)})).unwrap() };
    let mission = |id: &str| -> Mission {
        serde_json::from_value(json!({"id": id, "title": id, "objective": "", "starts_at": t(0), "ends_at": t(99), "interval_secs": 60, "source_ids": [], "allow_research": false,
            "budget": MissionBudget::default(), "state": "WAITING", "board_id": "b", "cycle": 1, "next_run_at": t(1), "created_at": t(0), "updated_at": t(0)}))
        .unwrap()
    };
    let approved = |id: &str| -> Integration {
        serde_json::from_value(
            json!({"id": id, "manifest": {}, "state": "active", "approved_hash": "h", "created_at": t(0), "updated_at": t(0)}),
        )
        .unwrap()
    };
    for id in ["ended", "valid"] {
        db.create_api_key(&key(id), id).unwrap();
        db.create_mission(&mission(id)).unwrap();
        db.put_user(&user(id, "admin"), "old password").unwrap();
        db.put_integration(&approved(id)).unwrap();
    }
    db.create_session("cookie", "valid", t(1_000_000), t(0)).unwrap();
    db.set_setting("ai", &json!({"allow_billable": true})).unwrap();
    let copy = d.path().join("backup.db");
    db.backup_to(&copy).unwrap();

    db.revoke_api_key("ended", t(1)).unwrap();
    db.update_mission("ended", |m| m.state = MissionState::Cancelled).unwrap();
    db.delete_user("ended").unwrap();
    db.put_user(&user("valid", "viewer"), "new password").unwrap();
    db.put_integration(&Integration { state: IntegrationState::Disabled, approved_hash: None, ..approved("ended") }).unwrap();
    db.set_setting("ai", &json!({"allow_billable": false})).unwrap();
    let path = db.path().to_owned();
    drop(db);

    let r = restore(&copy, &path).unwrap();
    assert_eq!((r.same_installation, r.keys_ended, r.missions_paused), (true, 1, 1));
    let db = Db::open(&path).unwrap();
    assert!(db.api_key("ended").unwrap().revoked_at.is_some() && db.api_key("valid").unwrap().revoked_at.is_none());
    assert_eq!((db.mission("ended").unwrap().state, db.mission("valid").unwrap().state), (MissionState::Cancelled, MissionState::Paused));
    let (left, hash) = db.user_with_hash("valid").unwrap().unwrap();
    assert_eq!((db.users().unwrap().len(), left.role, hash.as_str()), (1, Role::Viewer, "new password"));
    assert_eq!(
        (db.integration("ended").unwrap().state, db.integration("valid").unwrap().state),
        (IntegrationState::Disabled, IntegrationState::Active)
    );
    assert_eq!(db.setting::<serde_json::Value>("ai").unwrap().unwrap()["allow_billable"], false);
    assert!(db.session_user("cookie", t(1)).unwrap().is_none());
    drop(db);

    // On another computer nothing says which keys are still meant to work.
    let elsewhere = d.path().join("new/atlas.db");
    let r = {
        std::fs::create_dir(d.path().join("new")).unwrap();
        restore(&copy, &elsewhere).unwrap()
    };
    assert_eq!((r.same_installation, r.keys_ended, r.missions_paused, r.kept), (false, 2, 2, None));
    assert_eq!(Db::open(&elsewhere).unwrap().users().unwrap().len(), 2);
}

/// A row as the third version stored it, before copies carried their sources.
fn old_row(c: &rusqlite::Connection, table: &str, id: &str, extra: &[(&str, &dyn rusqlite::ToSql)], payload: serde_json::Value) {
    let names: Vec<_> = ["id", "payload"].into_iter().chain(extra.iter().map(|(n, _)| *n)).collect();
    let marks = vec!["?"; names.len()].join(", ");
    let text = payload.to_string();
    let mut values: Vec<&dyn rusqlite::ToSql> = vec![&id, &text];
    values.extend(extra.iter().map(|(_, v)| *v));
    c.execute(&format!("INSERT INTO {table} ({}) VALUES ({marks})", names.join(", ")), values.as_slice()).unwrap();
}

#[test]
fn data_from_before_the_rights_followed_copies_is_covered_afterwards() {
    let d = TempDir::new().unwrap();
    let path = d.path().join("atlas.db");
    {
        let old = rusqlite::Connection::open(&path).unwrap();
        for sql in &atlas_storage::MIGRATIONS[..3] {
            old.execute_batch(sql).unwrap();
        }
        old.pragma_update(None, "user_version", 3).unwrap();
        for (n, source) in [(1, "usgs"), (2, "other")] {
            let r = Record { source_id: source.into(), id: format!("{source}:a"), ..quake("a", 1.0, 1.0, 4.0, t(1)) };
            let (id, text) = (r.id.clone(), serde_json::to_string(&r).unwrap());
            old.execute("INSERT INTO records (rid, id, source_id, kind, event_time, value, withdrawn, revision, known_from, verified_at, hash, payload) VALUES (?1, ?2, ?3, 'earthquake', 1, 4.0, 0, 1, 1, 1, '', ?4)", rusqlite::params![n, id, source, text]).unwrap();
        }
        old_row(&old, "boards", "b", &[("updated_at", &1)], json!({"id": "b", "title": "B", "created_at": t(0), "updated_at": t(0)}));
        let node = |kind: &str, by: &str, data: serde_json::Value| json!({"id": kind, "board_id": "b", "node_type": kind, "class": "annotation", "title": "", "body": "", "x": 0.0, "y": 0.0, "data": data, "created_by": by, "created_at": t(0), "updated_at": t(0)});
        let pair = json!({"left": {"record_id": "usgs:a"}, "right": {"record_id": "other:a"}});
        for n in [
            node("calculation", "user:ada", pair),
            node("finding", "agent:ollama/x", json!({})),
            node("note", "user:ada", json!({})),
            node("document", "agent:web_research", json!({})),
        ] {
            old_row(&old, "board_nodes", n["node_type"].as_str().unwrap(), &[("board_id", &"b")], n.clone());
        }
        let m = |state: &str| json!({"id": state, "title": "M", "objective": "", "starts_at": t(0), "ends_at": t(99), "interval_secs": 60, "source_ids": [], "allow_research": false, "budget": MissionBudget::default(), "state": state, "board_id": "b", "cycle": 1, "next_run_at": t(1), "created_at": t(0), "updated_at": t(0)});
        for state in ["WAITING", "COMPLETED"] {
            old_row(&old, "missions", state, &[("state", &state), ("next_run_at", &1)], m(state));
        }
        old_row(
            &old,
            "users",
            "user_1",
            &[("name", &"ana"), ("password_hash", &"h")],
            json!({"id": "user_1", "name": "ana", "role": "analyst", "created_at": t(0)}),
        );
        old.execute("INSERT INTO settings VALUES ('preferences/user:ana', '{\"view\": 7}')", []).unwrap();
        let a = json!({"id": 1, "at": t(1), "stream": "agent", "actor": "agent:report", "operation": "report", "message": "1007 cm", "outcome": "ok", "project_id": "WAITING"});
        old_row(&old, "activity", "1", &[("at", &1), ("stream", &"agent"), ("project_id", &"WAITING")], a);
    }
    let db = Db::open(&path).unwrap();
    let nodes = db.board("b").unwrap().nodes;
    let of = |id: &str| nodes.iter().find(|n| n.id == id).unwrap().derived_from.clone();
    let mut both = of("calculation");
    both.sort();
    assert_eq!(both, ["other", "usgs"], "a calculation still knows its records");
    assert_eq!((of("finding"), of("note"), of("document")), (vec!["?".to_owned()], vec![], vec![]));
    let m = db.mission("WAITING").unwrap();
    assert_eq!(
        (m.state, m.next_run_at, m.read_from),
        (MissionState::Paused, None, vec!["?".to_owned()]),
        "nobody knows whose rights it had"
    );
    assert_eq!(db.mission("COMPLETED").unwrap().state, MissionState::Completed);
    assert_eq!(db.activity(None, None, None, None, 10).unwrap()[0].derived_from, ["?"]);
    assert_eq!(db.setting::<serde_json::Value>("preferences/user_1").unwrap().unwrap()["view"], 7, "saved views move along");
}

#[test]
fn a_damaged_database_can_be_replaced_and_is_kept() {
    let (d, db) = open();
    db.ingest_records(&[quake("a", 1.0, 1.0, 4.0, t(1))], t(1)).unwrap();
    let (copy, path) = (d.path().join("backup.db"), db.path().to_owned());
    db.backup_to(&copy).unwrap();
    drop(db);
    rusqlite::Connection::open(&path).unwrap().pragma_update(None, "journal_mode", "DELETE").unwrap();
    let whole = std::fs::read(&path).unwrap();
    let mut torn = whole.clone();
    torn[4096..whole.len() - 4096].fill(7);
    for (what, content) in
        [("noise", vec![9; 5000]), ("cut off", whole[..whole.len() / 3].to_vec()), ("overwritten", torn), ("empty", vec![])]
    {
        std::fs::write(&path, &content).unwrap();
        let r = restore(&copy, &path).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(r.replaced_was_damaged.is_some() && !r.same_installation, "{what}");
        assert_eq!(std::fs::read(r.kept.unwrap()).unwrap(), content, "{what}: whatever can still be saved is there");
        assert_eq!(Db::open(&path).unwrap().count_records(&RecordQuery::default()).unwrap(), 1, "{what}");
    }
}

/// Backups of the first versions have no number of their installation, but its random ids.
#[test]
fn an_old_backup_of_this_installation_is_recognised() {
    let (d, db) = open();
    let user = |id: &str| -> User { serde_json::from_value(json!({"id": id, "name": id, "role": "admin", "created_at": t(0)})).unwrap() };
    db.put_user(&user("stays"), "h").unwrap();
    db.put_user(&user("goes"), "h").unwrap();
    let copy = d.path().join("backup.db");
    db.backup_to(&copy).unwrap();
    rusqlite::Connection::open(&copy).unwrap().execute("UPDATE settings SET value = '\"before\"' WHERE key = 'installation'", []).unwrap();
    db.delete_user("goes").unwrap();
    let path = db.path().to_owned();
    drop(db);
    assert!(restore(&copy, &path).unwrap().same_installation);
    assert_eq!(Db::open(&path).unwrap().users().unwrap().len(), 1, "who was removed stays removed");
}

/// Nothing a person stored may keep the program from starting after an update.
#[test]
fn saved_views_that_exist_twice_do_not_stop_an_update() {
    let user = |id: &str, name: &str| json!({"id": id, "name": name, "role": "analyst", "created_at": t(0)});
    for (version, stored, kept) in [
        (1, vec![("preferences/user:Analyst", 1), ("preferences/user:analyst", 2)], 1),
        (4, vec![("preferences/user:Analyst", 1), ("preferences/user_1", 3)], 3),
        (4, vec![("preferences/user:ANALYST", 1), ("preferences/user:somebody gone", 5)], 1),
    ] {
        let d = TempDir::new().unwrap();
        let path = d.path().join("atlas.db");
        {
            let old = rusqlite::Connection::open(&path).unwrap();
            for sql in &atlas_storage::MIGRATIONS[..version] {
                old.execute_batch(sql).unwrap();
            }
            old.pragma_update(None, "user_version", version as i64).unwrap();
            old_row(&old, "users", "user_1", &[("name", &"Analyst"), ("password_hash", &"h")], user("user_1", "Analyst"));
            for (key, value) in &stored {
                old.execute("INSERT INTO settings VALUES (?, ?)", rusqlite::params![key, format!("{{\"view\": {value}}}")]).unwrap();
            }
        }
        let db = Db::open(&path).unwrap();
        assert_eq!(db.setting::<serde_json::Value>("preferences/user_1").unwrap().unwrap()["view"], kept, "{stored:?}");
        db.delete_user("user_1").unwrap();
        drop(db);
        let c = rusqlite::Connection::open(&path).unwrap();
        let left: i64 = c.query_row("SELECT count(*) FROM settings WHERE key LIKE 'preferences/%'", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "and nothing stays of who is gone");
    }
}
