//! Whoever may not read a source directly gets nothing of it in any other way either: not through a
//! calculation, a mission, an export, the journal, a summary or a search.

mod common;

use atlas_connector::{Batch, ConnectorError, FetchContext, FetchOutcome};
use atlas_core::domain::*;
use atlas_core::*;
use common::*;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

/// Two measurements that nobody could mistake for anything else.
struct Two(SourceDescriptor);

#[async_trait::async_trait]
impl Connector for Two {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.0
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let id = &self.0.id;
        let record = |key: &str, value: f64| {
            let r = Record::new(id, key, kinds::EARTHQUAKE, format!("{id} secret {key}"), ctx.now, ctx.now);
            Record { geometry: Some(Geometry::Point([10.0, 50.0])), value: Some(value), unit: Some("cm".into()), ..r }
                .with_attr("depth_km", value / 10.0)
                .with_attr("phone", "555-1231")
        };
        let series = Series {
            id: format!("{id}:kaub:level"),
            source_id: id.clone(),
            kind: SeriesKind::Observation,
            place: "Kaub".into(),
            metric: "water_level".into(),
            title: None,
            unit: "cm".into(),
            lon: Some(10.0),
            lat: Some(50.0),
            record_id: None,
        };
        let points = (0..200).map(|i| Point::observed(ctx.now - atlas_core::domain::Duration::minutes(15 * i), 1007.0)).collect();
        Ok(FetchOutcome::Updated(Batch {
            records: vec![record("r1", 1007.0), record("r2", 1014.0)],
            series: vec![SeriesBatch { series, points }],
            data_timestamp: Some(ctx.now),
            ..Default::default()
        }))
    }
}

fn two(id: &str, change: impl FnOnce(&mut SourceDescriptor)) -> Arc<dyn Connector> {
    let mut d = source(id, Value::Null).descriptor().clone();
    change(&mut d);
    Arc::new(Two(d))
}

/// `open`; `private`, for the administrator alone; `file`, private but its export and local models
/// are permitted; `team`, for the organisation; `hide`, shared without its values; `play`, invented.
async fn site() -> Site {
    let private = |d: &mut SourceDescriptor| d.policy = DataPolicy::private();
    let sources = vec![
        two("open", |_| {}),
        two("private", private),
        two("file", |d| d.policy = DataPolicy { export: true, ai_local: true, ..DataPolicy::private() }),
        two("team", |d| d.policy.classification = Classification::Organization),
        two("hide", |d| {
            d.policy = DataPolicy {
                classification: Classification::Shared,
                approved_fields: Some(vec!["depth_km".into()]),
                ..DataPolicy::open(None)
            }
        }),
        two("play", |d| d.simulated = true),
    ];
    Site::with(sources, hosted_at).await.with_people()
}

impl Site {
    async fn key(&self, scopes: &[&str], sources: &[&str]) -> (String, String) {
        let ada = self.sign_in("ada").await;
        let k = json!({"name": "k", "scopes": scopes, "source_ids": sources, "requests_per_minute": 1000});
        let k = body(self.post("/api/v1/keys", k).header("cookie", ada)).await;
        (k["item"]["id"].as_str().unwrap().into(), k["secret"].as_str().unwrap().into())
    }

    /// A board of the administrator on which two records of a source are compared.
    async fn compared(&self, source: &str) -> String {
        let ada = self.sign_in("ada").await;
        let b = body(self.post("/api/v1/boards", json!({"title": "B"})).header("cookie", &ada)).await["id"].as_str().unwrap().to_owned();
        let mut cards = vec![];
        for r in ["r1", "r2"] {
            let pin = json!({"record_id": format!("{source}:{r}"), "x": 0.0, "y": 0.0});
            cards.push(body(self.post(&format!("/api/v1/boards/{b}/records"), pin).header("cookie", &ada)).await["id"].clone());
        }
        let compare = json!({"left": cards[0], "right": cards[1], "field": "value"});
        body(self.post(&format!("/api/v1/boards/{b}/comparisons"), compare).header("cookie", &ada)).await;
        b
    }
}

/// Nothing that only this source could have told.
fn tells_nothing(what: &str, text: &str) {
    for secret in ["secret r1", "secret r2", "1007", "1014", "-7 cm"] {
        assert!(!text.contains(secret), "{what} contains {secret}: {text}");
    }
}

#[tokio::test]
async fn a_calculation_card_shows_nobody_what_they_may_not_read() {
    let s = site().await;
    let (ana, vera) = (s.sign_in("ana").await, s.sign_in("vera").await);
    assert_eq!(status(s.get("/api/v1/records/private:r1").header("cookie", &ana)).await, 403);
    let own = body(s.post("/api/v1/boards", json!({"title": "Mine"})).header("cookie", &ana)).await["id"].as_str().unwrap().to_owned();
    let operand = |r: &str| json!({"record_id": format!("private:{r}"), "revision": 1, "title": "", "value": 0.0, "event_time": "2026-01-01T00:00:00Z", "source_id": ""});
    let data = json!({"field": "value", "unit": null, "left": operand("r1"), "right": operand("r2"), "difference": 0.0, "ratio": null, "distance_km": null, "time_apart_secs": 0, "formula": ""});
    let node = json!({"id": "c1", "board_id": own, "node_type": "calculation", "class": "calculation", "title": "t", "x": 0.0, "y": 0.0, "data": data,
        "created_by": "", "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"});
    let asked = s.post(&format!("/api/v1/boards/{own}/changes"), json!({"nodes": [node]})).header("cookie", &ana);
    assert_eq!(status(asked).await, 403);

    let b = s.compared("private").await;
    for (who, cookie) in [("analyst", &ana), ("viewer", &vera)] {
        let seen = s.get(&format!("/api/v1/boards/{b}")).header("cookie", cookie).send().await.unwrap().text().await.unwrap();
        tells_nothing(who, &seen);
        assert!(seen.contains("Content not shared"));
        let journal = s.get("/api/v1/activity?limit=500").header("cookie", cookie).send().await.unwrap().text().await.unwrap();
        tells_nothing(who, &journal);
    }
    let ada = s.sign_in("ada").await;
    let full = s.get(&format!("/api/v1/boards/{b}")).header("cookie", &ada).send().await.unwrap().text().await.unwrap();
    assert!(full.contains("1007 cm − 1014 cm = -7 cm"));
    // Exports leave the installation, and this source does not agree to that.
    for format in ["markdown", "json", "geojson"] {
        let file = s.get(&format!("/api/v1/boards/{b}/export?format={format}")).header("cookie", &ada).send().await.unwrap();
        tells_nothing(format, &file.text().await.unwrap());
    }
    let (_, key) = s.key(&["boards:read", "tools:call", "data:read"], &["open"]).await;
    let tool = s.post("/api/v1/tools/get_research_board", json!({"board_id": b})).bearer_auth(&key).send().await.unwrap();
    tells_nothing("the tool", &tool.text().await.unwrap());

    // A value that is withheld is not told by a difference either, but one that is approved is.
    let b = s.compared("hide").await;
    let (_, key) = s.key(&["boards:read", "data:read"], &["hide"]).await;
    let seen = s.get(&format!("/api/v1/boards/{b}")).bearer_auth(&key).send().await.unwrap().text().await.unwrap();
    assert!(!seen.contains("1007") && !seen.contains("-7 cm") && seen.contains("100.7"), "{seen}");
}

#[tokio::test]
async fn exports_need_the_right_to_read_as_well() {
    let s = site().await;
    let (ada, ana) = (s.sign_in("ada").await, s.sign_in("ana").await);
    let all =
        |c: String| async { s.get("/api/v1/exports/records?format=csv").header("cookie", c).send().await.unwrap().text().await.unwrap() };
    let (hers, his) = (all(ada.clone()).await, all(ana.clone()).await);
    assert!(hers.contains("file secret r1") && !hers.contains("private secret"));
    assert!(his.contains("team secret r1") && !his.contains("file secret"), "{his}");
    let b = s.compared("file").await;
    let (_, key) = s.key(&["boards:read", "export"], &["team"]).await;
    let file = s.get(&format!("/api/v1/boards/{b}/export?format=markdown")).bearer_auth(&key).send().await.unwrap();
    tells_nothing("the export", &file.text().await.unwrap());
}

#[tokio::test]
async fn invented_data_is_labelled_wherever_it_goes() {
    let s = site().await;
    let ada = s.sign_in("ada").await;
    let get = |path: String| {
        let r = s.get(&path).header("cookie", &ada);
        async { r.send().await.unwrap().text().await.unwrap() }
    };
    let csv = get("/api/v1/exports/records?format=csv&source_ids=play".into()).await;
    assert!(
        csv.lines().nth(1).unwrap().contains("Simulated data. Data from play") && csv.lines().nth(1).unwrap().ends_with(",true"),
        "{csv}"
    );
    assert!(get("/api/v1/exports/records?format=json&source_ids=play".into()).await.contains("\"simulated\": true"));
    assert!(get("/api/v1/exports/records?format=geojson&source_ids=play".into()).await.contains("Simulated data."));
    assert!(!get("/api/v1/exports/records?format=json&source_ids=open".into()).await.contains("imulated"));
    let b = s.compared("play").await;
    assert!(get(format!("/api/v1/boards/{b}/export?format=markdown")).await.contains("Simulated data."));
    let found =
        s.post("/api/v1/tools/search_records", json!({"text": "play"})).header("cookie", &ada).send().await.unwrap().text().await.unwrap();
    assert!(found.contains("\"simulated\":true"), "{found}");
}

#[tokio::test]
async fn a_mission_has_the_rights_of_whoever_started_it() {
    let s = site().await;
    let (ada, ana) = (s.sign_in("ada").await, s.sign_in("ana").await);
    let mission = |id: &str| json!({"title": "M", "series_id": format!("{id}:kaub:level"), "duration_hours": 2});
    assert_eq!(status(s.post("/api/v1/missions", mission("private")).header("cookie", &ana)).await, 403);
    let m = body(s.post("/api/v1/missions", mission("private")).header("cookie", &ada)).await["id"].as_str().unwrap().to_owned();
    s.atlas.tick().await;
    let full = s.get(&format!("/api/v1/missions/{m}")).header("cookie", &ada).send().await.unwrap().text().await.unwrap();
    assert!(full.contains("1007"));
    let (_, key) = s.key(&["missions:read", "missions:write"], &[]).await;
    assert_eq!(status(s.get(&format!("/api/v1/missions/{m}")).header("cookie", &ana)).await, 403);
    assert_eq!(status(s.get(&format!("/api/v1/missions/{m}")).bearer_auth(&key)).await, 403);
    assert_eq!(status(s.post(&format!("/api/v1/missions/{m}/cancel"), json!({})).bearer_auth(&key)).await, 403);
    assert_eq!(body(s.get("/api/v1/missions").header("cookie", &ana)).await, json!([]));

    // With a model it needs the right to use models.
    let (id, key) = s.key(&["missions:write", "data:read", "missions:read"], &["open"]).await;
    let with_model = json!({"title": "M", "series_id": "open:kaub:level", "model": "ollama/x"});
    assert_eq!(status(s.post("/api/v1/missions", with_model).bearer_auth(&key)).await, 403);
    // And it ends with the key that started it.
    let m = body(s.post("/api/v1/missions", mission("open")).bearer_auth(&key)).await["id"].as_str().unwrap().to_owned();
    assert_eq!(status(s.call(reqwest::Method::DELETE, &format!("/api/v1/keys/{id}")).header("cookie", &ada)).await, 200);
    s.atlas.tick().await;
    let after = body(s.get(&format!("/api/v1/missions/{m}")).header("cookie", &ada)).await;
    assert_eq!((after["mission"]["state"].as_str(), after["steps"].as_array().unwrap().len()), (Some("BLOCKED"), 0), "{after}");
    assert!(after["mission"]["state_reason"].as_str().unwrap().contains("revoked"));
}

#[tokio::test]
async fn withheld_fields_cannot_be_found_out() {
    let s = site().await;
    let (_, key) = s.key(&["data:read"], &["hide"]).await;
    let get = |path: &str| body(s.get(path).bearer_auth(&key));
    let cells = get("/api/v1/layers/hide-layer?limit=1&cell=0.05").await;
    assert_eq!((cells["binned"].as_bool(), cells["features"][0]["properties"]["value"].clone()), (Some(true), Value::Null));
    for text in ["5551231", "555", "secret"] {
        assert_eq!(get(&format!("/api/v1/records?text={text}")).await["items"], json!([]), "a search would tell digit by digit");
    }
    assert_eq!(get("/api/v1/records").await["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn the_journal_is_as_discreet_as_everything_else() {
    let s = site().await;
    s.compared("open").await;
    let (_, key) = s.key(&["data:read"], &["open"]).await;
    let journal = body(s.get("/api/v1/activity?limit=500").bearer_auth(&key)).await;
    assert!(!journal.as_array().unwrap().is_empty());
    for a in journal.as_array().unwrap() {
        assert_eq!(a["source_id"], "open", "neither boards nor keys nor other sources: {a}");
    }
}

#[tokio::test]
async fn an_open_stream_ends_with_the_key() {
    let s = site().await;
    let (id, key) = s.key(&["data:read"], &["open"]).await;
    let mut r = s.get("/api/v1/activity/stream").bearer_auth(&key).send().await.unwrap();
    assert!(r.chunk().await.unwrap().is_some());
    s.atlas.revoke_api_key(&id, "test").unwrap();
    let end = tokio::time::timeout(Duration::from_secs(10), async {
        let mut heard = String::new();
        while let Some(c) = r.chunk().await.unwrap() {
            heard += &String::from_utf8_lossy(&c);
        }
        heard
    });
    let heard = end.await.expect("the server closes the stream");
    assert!(!heard.contains("event: activity"), "{heard}");
}

#[tokio::test]
async fn strangers_cannot_fill_the_memory_or_lock_people_out() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let s = site().await;
    // Refused before the body is read: the answer comes although nothing of it was sent.
    let mut c = tokio::net::TcpStream::connect(s.url.trim_start_matches("http://")).await.unwrap();
    let head = "POST /api/v1/integrations/x/file HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 60000000\r\n\r\n";
    c.write_all(head.as_bytes()).await.unwrap();
    let mut answer = [0; 64];
    let n = tokio::time::timeout(Duration::from_secs(5), c.read(&mut answer)).await.expect("an answer without a body").unwrap();
    assert!(String::from_utf8_lossy(&answer[..n]).starts_with("HTTP/1.1 401"));

    // Without a proxy nobody may say where they come from.
    for i in 0..6 {
        let guess =
            s.post("/api/v1/session", json!({"name": "vera", "password": "wrong"})).header("x-forwarded-for", format!("203.0.113.{i}"));
        assert_eq!(status(guess).await, 403);
    }
    let guess = s.post("/api/v1/session", json!({"name": "vera", "password": "wrong"})).header("x-forwarded-for", "203.0.113.99");
    assert_eq!(status(guess).await, 503);

    // Behind a proxy with HTTPS its last entry counts.
    let s = Site::start(|_| atlas_api::Mode::SelfHosted { public_url: "https://atlas.example.org".into() }).await.with_people();
    let attempt = |name: &str, password: &str, from: &str| {
        let r = s.post("/api/v1/session", json!({"name": name, "password": password}));
        r.header("host", "atlas.example.org").header("x-forwarded-for", from)
    };
    assert_eq!(status(attempt(&"n".repeat(1_000_000), "x", "198.51.100.1")).await, 403);
    let mut last = reqwest::StatusCode::OK;
    for _ in 0..7 {
        last = status(attempt("ada", "a wrong password", "198.51.100.1")).await;
    }
    assert_eq!(last, 503, "guessing is slowed down");
    assert_eq!(status(attempt("ada", "correct horse battery", "203.0.113.9")).await, 200, "but not for the person elsewhere");
    // The visitor cannot choose what is counted: the proxy adds the last entry.
    assert_eq!(status(attempt("ada", "correct horse battery", "203.0.113.77, 198.51.100.1")).await, 503);

    // One connection has 2^64 addresses, and many connections together are still slowed down.
    let mut slowed = 0;
    for i in 0..12 {
        slowed += u32::from(status(attempt("ana", "wrong", &format!("2001:db8:1:1::{i:x}"))).await == 503);
    }
    assert_eq!(slowed, 6);
    for i in 0..70 {
        last = status(attempt("ada", "wrong", &format!("2001:db8:2:{i:x}::1"))).await;
    }
    assert_eq!(last, 503);
    assert_eq!(status(attempt("ada", "correct horse battery", "203.0.113.9")).await, 200, "where ada signed in before, ada still can");
}

#[tokio::test]
async fn a_mission_stays_in_the_hands_of_whoever_started_it() {
    let s = site().await;
    let (ada, ana) = (s.sign_in("ada").await, s.sign_in("ana").await);
    let draft = json!({"title": "M", "series_id": "team:kaub:level", "duration_hours": 2});
    let m = body(s.post("/api/v1/missions", draft).header("cookie", &ana)).await["id"].as_str().unwrap().to_owned();
    s.atlas.tick().await;
    // Its source is taken away, as if an integration was switched off.
    s.atlas.db().update_mission(&m, |m| m.read_from.push("gone".into())).unwrap();
    let own = body(s.get(&format!("/api/v1/missions/{m}")).header("cookie", &ana)).await;
    assert_eq!((own["not_shared"].as_bool(), own["findings"].clone(), own["steps"].clone()), (Some(true), json!([]), json!([])));
    assert!(!own.to_string().contains("1007") && own["mission"]["title"] == "M");
    assert_eq!(body(s.get("/api/v1/missions").header("cookie", &ana)).await.as_array().unwrap().len(), 1);
    let (_, key) = s.key(&["missions:read", "missions:write"], &["team"]).await;
    assert_eq!(status(s.post(&format!("/api/v1/missions/{m}/cancel"), json!({})).bearer_auth(&key)).await, 403, "nobody else's");
    let paused = body(s.post(&format!("/api/v1/missions/{m}/pause"), json!({})).header("cookie", &ana)).await;
    assert_eq!((paused["state"].as_str(), &paused["checkpoint"]), (Some("PAUSED"), &Value::Null), "without what it found out");
    assert_eq!(status(s.post(&format!("/api/v1/missions/{m}/cancel"), json!({})).header("cookie", &ana)).await, 200);

    // The successor of a key goes on with what the key began.
    let (id, key) = s.key(&["missions:write", "data:read", "missions:read"], &["open"]).await;
    let draft = json!({"title": "K", "series_id": "open:kaub:level", "duration_hours": 2});
    let m = body(s.post("/api/v1/missions", draft).bearer_auth(&key)).await["id"].as_str().unwrap().to_owned();
    let next = body(s.post(&format!("/api/v1/keys/{id}/rotate"), json!({})).header("cookie", &ada)).await;
    assert_eq!(status(s.get("/api/v1/missions").bearer_auth(&key)).await, 401);
    s.atlas.tick().await;
    let after = body(s.get(&format!("/api/v1/missions/{m}")).bearer_auth(next["secret"].as_str().unwrap())).await;
    assert_eq!((after["mission"]["state"].as_str(), after["mission"]["cycle"].as_u64()), (Some("WAITING"), Some(1)), "{after}");
    assert_eq!(status(s.post(&format!("/api/v1/keys/{id}/rotate"), json!({})).header("cookie", &ada)).await, 409, "only once");
    // A misspelled field would start something else than was meant.
    let typo = json!({"title": "K", "series_id": "open:kaub:level", "duration_hour": 2});
    assert_eq!(status(s.post("/api/v1/missions", typo).header("cookie", &ana)).await, 400);
    let typo = json!({"title": "K", "series_id": "open:kaub:level", "budget": {"model_call": 5}});
    assert_eq!(status(s.post("/api/v1/missions", typo).header("cookie", &ana)).await, 400, "a limit that is not one");
}

#[tokio::test]
async fn a_withheld_field_does_not_leave_through_the_journal() {
    // Outside the house only what was approved is known; inside everybody may know the depth.
    let shares_values = |d: &mut SourceDescriptor| {
        let approved = Some(vec!["value".into(), "title".into()]);
        d.policy = DataPolicy { classification: Classification::Shared, approved_fields: approved, ..DataPolicy::open(None) };
    };
    let s2 = Site::with(vec![two("depth", shares_values)], hosted_at).await.with_people();
    let ada = s2.sign_in("ada").await;
    let b = body(s2.post("/api/v1/boards", json!({"title": "B"})).header("cookie", &ada)).await["id"].as_str().unwrap().to_owned();
    let mut cards = vec![];
    for r in ["r1", "r2"] {
        let pin = json!({"record_id": format!("depth:{r}"), "x": 0.0, "y": 0.0});
        cards.push(body(s2.post(&format!("/api/v1/boards/{b}/records"), pin).header("cookie", &ada)).await["id"].clone());
    }
    let compare = json!({"left": cards[0], "right": cards[1], "field": "depth_km"});
    body(s2.post(&format!("/api/v1/boards/{b}/comparisons"), compare).header("cookie", &ada)).await;
    let ana = s2.sign_in("ana").await;
    let (_, key) = s2.key(&["data:read", "boards:read"], &["depth"]).await;
    for (who, r) in [
        ("ada", s2.get("/api/v1/activity?limit=500").header("cookie", &ada)),
        ("key", s2.get("/api/v1/activity?limit=500").bearer_auth(&key)),
        ("ana", s2.get("/api/v1/activity?limit=500").header("cookie", &ana)),
    ] {
        let text = r.send().await.unwrap().text().await.unwrap();
        assert_eq!(text.contains("100.7") || text.contains("101.4"), who != "key", "{who}: {text}");
    }
}

#[tokio::test]
async fn times_beyond_the_calendar_break_nothing() {
    let s = site().await;
    let ada = s.sign_in("ada").await;
    for path in [
        "/api/v1/layers/open-layer?window_hours=4294967295",
        "/api/v1/layers/open-layer?at=-262000-01-01T00:00:00Z",
        "/api/v1/series/open:kaub:level/forecast?as_of=-262143-01-01T00:00:00Z",
    ] {
        let answer = status(s.get(path).header("cookie", &ada)).await;
        assert!(answer == 400 || answer == 200, "{path}: {answer}");
    }
}
