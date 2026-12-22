use atlas_api::{Mode, Server, openapi};
use atlas_connector::{Batch, ConnectorError, FetchContext, FetchOutcome};
use atlas_core::domain::*;
use atlas_core::*;
use reqwest::{Method, RequestBuilder, StatusCode};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

struct Quakes(SourceDescriptor);

#[async_trait::async_trait]
impl Connector for Quakes {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.0
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let r = Record {
            geometry: Some(Geometry::Point([10.0, 50.0])),
            value: Some(5.0),
            ..Record::new(&self.0.id, "a/b", kinds::EARTHQUAKE, "=M 5", ctx.now, ctx.now)
        };
        Ok(FetchOutcome::Updated(Batch {
            records: vec![r.with_attr("depth_km", 12.0)],
            data_timestamp: Some(ctx.now),
            ..Default::default()
        }))
    }
}

fn source(id: &str, policy: Value) -> Arc<dyn Connector> {
    let open = json!({"classification": "public", "retention_days": null, "redistribute": true, "ai_local": true, "ai_external": true, "export": true, "public_web": true});
    let policy = if policy.is_null() { open } else { policy };
    let d = json!({
        "id": id, "name": id, "version": "1", "provider": "P", "provider_url": "https://p.example", "description": "", "documentation_url": "",
        "license": {"name": "CC0", "attribution": format!("Data from {id}")}, "coverage": {"description": "World", "bbox": BBox::WORLD},
        "kinds": ["earthquake"], "update_interval_secs": 600, "min_interval_secs": 60, "auth": {"type": "none"}, "hosts": ["p.example"], "policy": policy,
        "freshness": {"current_within_secs": 1800, "stale_after_secs": 7200}, "lifecycle": "READY", "simulated": false, "known_limitations": [],
        "layers": [{"id": format!("{id}-layer"), "title": id, "kind": "earthquake", "group": "g", "style": {"color": "#ffffff", "shape": "circle", "radius_by_value": [], "color_by_value": []}, "visible_by_default": true, "window_hours": 168}],
    });
    Arc::new(Quakes(serde_json::from_value(d).unwrap()))
}

struct Site {
    _dir: tempfile::TempDir,
    atlas: Atlas,
    url: String,
    http: reqwest::Client,
}

impl Site {
    async fn start(mode: impl FnOnce(u16) -> Mode) -> Site {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("web")).unwrap();
        std::fs::write(dir.path().join("web/index.html"), "<title>page</title>").unwrap();
        let private = serde_json::to_value(DataPolicy::private()).unwrap();
        let options = Options {
            connectors: vec![source("open", Value::Null), source("private", private)],
            secrets: Arc::new(MemorySecrets::default()),
            ..Options::new(dir.path().join("data"))
        };
        let atlas = Atlas::open(options).unwrap();
        atlas.tick().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = Server::new(atlas.clone(), mode(port), Some(dir.path().join("web")));
        tokio::spawn(async move { axum::serve(listener, server.router(axum::Router::new())).await });
        let http = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        Site { _dir: dir, atlas, url: format!("http://127.0.0.1:{port}"), http }
    }

    async fn local() -> Site {
        Self::start(|_| Mode::Local { token: None }).await
    }

    async fn hosted() -> Site {
        let s = Self::start(|port| Mode::SelfHosted { public_url: format!("http://127.0.0.1:{port}") }).await;
        for (name, role) in [("ada", Role::Admin), ("ana", Role::Analyst), ("vera", Role::Viewer)] {
            s.atlas.create_user(NewUser { name: name.into(), password: "correct horse battery".into(), role }, "test").unwrap();
        }
        s
    }

    fn call(&self, method: Method, path: &str) -> RequestBuilder {
        self.http.request(method, format!("{}{path}", self.url))
    }

    fn get(&self, path: &str) -> RequestBuilder {
        self.call(Method::GET, path)
    }

    fn post(&self, path: &str, body: Value) -> RequestBuilder {
        self.call(Method::POST, path).json(&body)
    }

    async fn sign_in(&self, name: &str) -> String {
        let r = self.post("/api/v1/session", json!({"name": name, "password": "correct horse battery"})).send().await.unwrap();
        assert_eq!(r.status(), 200);
        let c = r.headers()["set-cookie"].to_str().unwrap().to_owned();
        assert!(c.contains("HttpOnly") && c.contains("SameSite=Strict"), "{c}");
        c.split(';').next().unwrap().to_owned()
    }
}

async fn status(r: RequestBuilder) -> StatusCode {
    r.send().await.unwrap().status()
}

async fn body(r: RequestBuilder) -> Value {
    let r = r.send().await.unwrap();
    assert!(r.status().is_success(), "{} {}", r.status(), r.url());
    r.json().await.unwrap()
}

/// Every operation of the description with its method, path (parameters filled) and permission.
fn operations() -> Vec<(Method, String, Option<String>)> {
    let d = openapi();
    let mut out = vec![];
    for (path, item) in d["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            let path = path.split('/').map(|s| if s.starts_with('{') { "x" } else { s }).collect::<Vec<_>>().join("/");
            out.push((method.to_uppercase().parse().unwrap(), path, op["x-permission"].as_str().map(str::to_owned)));
        }
    }
    out
}

#[test]
fn the_description_is_complete_and_consistent() {
    let d = openapi();
    assert_eq!(d["openapi"], "3.1.0");
    let mut ids = BTreeSet::new();
    let text = d.to_string();
    for item in d["paths"].as_object().unwrap().values() {
        for op in item.as_object().unwrap().values() {
            assert!(ids.insert(op["operationId"].as_str().unwrap().to_owned()), "{} is used twice", op["operationId"]);
        }
    }
    assert!(ids.len() > 60);
    for r in text.split("\"$ref\":\"").skip(1).map(|r| r.split('"').next().unwrap()) {
        assert!(d.pointer(r.strip_prefix('#').unwrap()).is_some(), "{r} does not exist");
    }
    assert!(!text.contains("#/$defs"));
    // Only these are open to everyone.
    let open: BTreeSet<_> = operations().into_iter().filter(|o| o.2.is_none()).map(|o| format!("{} {}", o.0, o.1)).collect();
    let expected = ["GET /api/v1/health", "GET /api/v1/meta", "GET /api/v1/openapi.json", "POST /api/v1/session", "DELETE /api/v1/session"];
    assert_eq!(open, expected.map(String::from).into());
}

#[tokio::test]
async fn every_protected_operation_is_protected() {
    let s = Site::hosted().await;
    let powerless = s
        .atlas
        .create_api_key(
            NewApiKey {
                name: "none".into(),
                scopes: vec![Scope::MissionsRead],
                source_ids: vec![],
                requests_per_minute: 10_000,
                expires_in_days: None,
            },
            "t",
        )
        .unwrap();
    let viewer = s.sign_in("vera").await;
    for (method, path, permission) in operations().into_iter().filter(|o| o.2.is_some()) {
        assert_eq!(status(s.call(method.clone(), &path)).await, 401, "{method} {path} without signing in");
        if permission.as_deref() != Some("MissionsRead") {
            assert_eq!(
                status(s.call(method.clone(), &path).bearer_auth(&powerless.secret)).await,
                403,
                "{method} {path} without the scope"
            );
        }
        if !matches!(permission.as_deref(), Some("Read" | "BoardsRead" | "MissionsRead")) {
            assert_eq!(status(s.call(method.clone(), &path).header("cookie", &viewer)).await, 403, "{method} {path} as a viewer");
        }
    }
}

#[tokio::test]
async fn other_websites_cannot_reach_a_local_installation() {
    let s = Site::local().await;
    let host = s.url.strip_prefix("http://").unwrap().to_owned();
    assert_eq!(status(s.get("/api/v1/sources")).await, 200);
    assert_eq!(status(s.get("/api/v1/sources").header("host", "attacker.example")).await, 403, "DNS rebinding");
    assert_eq!(status(s.get("/").header("host", "attacker.example")).await, 403);
    let create = || s.post("/api/v1/boards", json!({"title": "x"}));
    assert_eq!(status(create().header("origin", "https://attacker.example")).await, 403);
    assert_eq!(status(create().header("origin", "http://127.0.0.1:1")).await, 403, "another local program's page");
    assert_eq!(status(create().header("sec-fetch-site", "cross-site")).await, 403);
    assert_eq!(status(create().header("origin", format!("http://{host}"))).await, 200);
    let r = s.get("/some/view").send().await.unwrap();
    assert_eq!(r.status(), 200, "addresses inside the application show its page");
    assert!(r.headers()["content-security-policy"].to_str().unwrap().contains("default-src 'self'"));
    assert!(!r.headers().contains_key("access-control-allow-origin"));
    assert_eq!(status(s.get("/api/v1/nothing")).await, 404);
}

#[tokio::test]
async fn the_desktop_token_opens_the_door_once_it_is_known() {
    let s = Site::start(|_| Mode::Local { token: Some("secret-token".into()) }).await;
    assert_eq!(status(s.get("/api/v1/sources")).await, 401);
    assert_eq!(status(s.get("/open?token=wrong")).await, 403);
    let r = s.get("/open?token=secret-token").send().await.unwrap();
    assert_eq!((r.status().as_u16(), r.headers()["location"].to_str().unwrap()), (303, "/"));
    let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned();
    assert_eq!(status(s.get("/api/v1/sources").header("cookie", cookie)).await, 200);
}

#[tokio::test]
async fn people_see_what_their_role_allows_until_they_sign_out() {
    let s = Site::hosted().await;
    let (ada, ana) = (s.sign_in("ada").await, s.sign_in("ana").await);
    let ids = |v: Value| v.as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(ids(body(s.get("/api/v1/sources").header("cookie", &ada)).await), ["open", "private"]);
    assert_eq!(ids(body(s.get("/api/v1/sources").header("cookie", &ana)).await), ["open"]);
    let pin = |record: &str| s.post("/api/v1/boards/b/records", json!({"record_id": record, "x": 0, "y": 0})).header("cookie", &ana);
    assert_eq!(status(pin("private:a/b")).await, 403, "pinning does not reveal a private record");
    assert_eq!(status(s.call(Method::DELETE, "/api/v1/session").header("cookie", &ana)).await, 204);
    assert_eq!(status(s.get("/api/v1/sources").header("cookie", &ana)).await, 401, "the old cookie is worthless");
    let mut last = StatusCode::OK;
    for _ in 0..8 {
        last = status(s.post("/api/v1/session", json!({"name": "vera", "password": "wrong password"}))).await;
    }
    assert_eq!(last, 503, "guessing is slowed down");
}

#[tokio::test]
async fn keys_are_scoped_counted_logged_and_revoked() {
    let s = Site::hosted().await;
    let ada = s.sign_in("ada").await;
    let create = |sources: Value| {
        s.post("/api/v1/keys", json!({"name": "script", "scopes": ["data:read"], "source_ids": sources, "requests_per_minute": 5}))
            .header("cookie", &ada)
    };
    assert_eq!(status(create(json!(["open", "private"]))).await, 403, "no key can name a private source");
    let k = body(create(json!(["open"]))).await;
    let (id, secret) = (k["item"]["id"].as_str().unwrap(), k["secret"].as_str().unwrap());
    let read = |path: &str| s.get(path).bearer_auth(secret);
    let r = body(read("/api/v1/records?kinds=earthquake&min_value=4&bbox=0,40,20,60")).await;
    assert_eq!(r["items"].as_array().unwrap().len(), 1);
    assert_eq!(body(read("/api/v1/records/open%3Aa%2Fb")).await["attributes"]["depth_km"], 12.0);
    let wrong = read("/api/v1/records?min_valeu=4").send().await.unwrap();
    assert_eq!(
        (wrong.status().as_u16(), wrong.headers()["content-type"].to_str().unwrap().to_owned()),
        (400, "application/problem+json".into())
    );
    assert!(wrong.text().await.unwrap().contains("unknown parameter min_valeu"));
    assert_eq!(status(read("/api/v1/exports/records")).await, 403);
    assert_eq!(status(read("/api/v1/layers")).await, 200);
    let limited = read("/api/v1/layers").send().await.unwrap();
    assert_eq!(limited.status(), 429);
    assert!(limited.headers().contains_key("retry-after"));
    let log = body(s.get(&format!("/api/v1/keys/{id}/requests")).header("cookie", &ada)).await;
    assert_eq!((log.as_array().unwrap().len(), log[0]["status"].as_u64()), (6, Some(429)));
    let keys = body(s.get("/api/v1/keys").header("cookie", &ada)).await;
    assert!(!keys.to_string().contains(secret));
    assert_eq!(status(s.call(Method::DELETE, &format!("/api/v1/keys/{id}")).header("cookie", &ada)).await, 200);
    assert_eq!(status(read("/api/v1/layers")).await, 401);
}

/// Whoever shows a key gets the rights of that key or none, also where no sign-in is needed.
#[tokio::test]
async fn a_wrong_key_is_never_treated_as_no_key() {
    let s = Site::local().await;
    assert_eq!(status(s.get("/api/v1/boards")).await, 200);
    for wrong in ["mistyped", "atlas_0000000000000000000000000000000000000000000000000000000000000000", ""] {
        assert_eq!(status(s.get("/api/v1/boards").bearer_auth(wrong)).await, 401, "{wrong:?}");
    }
    assert_eq!(status(s.get("/api/v1/boards").header("authorization", "bearer mistyped")).await, 401);
}

#[tokio::test]
async fn exports_carry_the_licence_and_no_formulas() {
    let s = Site::local().await;
    let r = s.get("/api/v1/exports/records?format=csv").send().await.unwrap();
    assert!(r.headers()["content-disposition"].to_str().unwrap().contains("records.csv"));
    let csv = r.text().await.unwrap();
    assert_eq!(csv.lines().count(), 2, "the private source does not permit export: {csv}");
    assert!(csv.contains("\"'=M 5\"") && csv.contains("Data from open"), "{csv}");
    let g = body(s.get("/api/v1/exports/records?format=geojson")).await;
    assert_eq!(g["features"][0]["geometry"]["type"], "Point");
}

#[tokio::test]
async fn the_journal_is_streamed_as_it_is_written() {
    let s = Site::local().await;
    let newest = s.atlas.activity(&Viewer::OPERATOR, &ActivityFilter::default()).unwrap()[0].id;
    let mut r = s.get(&format!("/api/v1/activity/stream?after_id={}", newest - 1)).send().await.unwrap();
    assert_eq!(r.headers()["content-type"], "text/event-stream");
    let mut seen = String::new();
    let mut created = false;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !seen.contains("Live board") {
            seen += &String::from_utf8_lossy(&r.chunk().await.unwrap().unwrap());
            if seen.contains(&format!("id: {newest}\n")) && !created {
                created = true;
                s.atlas.create_board("Live board", "", "op").unwrap();
            }
        }
    })
    .await
    .expect("both the missed and the new entry arrive");
}

#[tokio::test]
async fn preferences_belong_to_the_caller() {
    let s = Site::hosted().await;
    let (ada, ana) = (s.sign_in("ada").await, s.sign_in("ana").await);
    let put = s.call(Method::PUT, "/api/v1/preferences").json(&json!({"language": "de"})).header("cookie", &ada);
    assert_eq!(body(put).await["language"], "de");
    assert_eq!(body(s.get("/api/v1/preferences").header("cookie", &ana)).await, json!({}));
}
