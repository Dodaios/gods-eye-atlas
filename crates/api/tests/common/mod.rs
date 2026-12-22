//! An installation behind a real socket.
#![allow(dead_code)]

use atlas_api::{Mode, Server};
use atlas_connector::{Batch, ConnectorError, FetchContext, FetchOutcome};
use atlas_core::domain::*;
use atlas_core::*;
use reqwest::{Method, RequestBuilder, StatusCode};
use serde_json::{Value, json};
use std::sync::Arc;

/// A source that always reports the same earthquake.
pub struct Quakes(SourceDescriptor);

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

pub fn source(id: &str, policy: Value) -> Arc<dyn Connector> {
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

pub fn hosted_at(port: u16) -> Mode {
    Mode::SelfHosted { public_url: format!("http://127.0.0.1:{port}") }
}

pub struct Site {
    _dir: tempfile::TempDir,
    pub atlas: Atlas,
    pub url: String,
    pub http: reqwest::Client,
}

impl Site {
    pub async fn start(mode: impl FnOnce(u16) -> Mode) -> Site {
        let private = serde_json::to_value(DataPolicy::private()).unwrap();
        Self::with(vec![source("open", Value::Null), source("private", private)], mode).await
    }

    pub async fn with(connectors: Vec<Arc<dyn Connector>>, mode: impl FnOnce(u16) -> Mode) -> Site {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("web")).unwrap();
        std::fs::write(dir.path().join("web/index.html"), "<title>page</title>").unwrap();
        let options = Options { connectors, secrets: Arc::new(MemorySecrets::default()), ..Options::new(dir.path().join("data")) };
        let atlas = Atlas::open(options).unwrap();
        atlas.tick().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = Server::new(atlas.clone(), mode(port), Some(dir.path().join("web")));
        tokio::spawn(async move { axum::serve(listener, server.service(axum::Router::new())).await });
        let http = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        Site { _dir: dir, atlas, url: format!("http://127.0.0.1:{port}"), http }
    }

    pub async fn local() -> Site {
        Self::start(|_| Mode::Local { token: None }).await
    }

    pub async fn hosted() -> Site {
        Self::start(hosted_at).await.with_people()
    }

    pub fn with_people(self) -> Site {
        let s = self;
        for (name, role) in [("ada", Role::Admin), ("ana", Role::Analyst), ("vera", Role::Viewer)] {
            s.atlas.create_user(NewUser { name: name.into(), password: "correct horse battery".into(), role }, "test").unwrap();
        }
        s
    }

    pub fn call(&self, method: Method, path: &str) -> RequestBuilder {
        self.http.request(method, format!("{}{path}", self.url))
    }

    pub fn get(&self, path: &str) -> RequestBuilder {
        self.call(Method::GET, path)
    }

    pub fn post(&self, path: &str, body: Value) -> RequestBuilder {
        self.call(Method::POST, path).json(&body)
    }

    pub async fn sign_in(&self, name: &str) -> String {
        let r = self.post("/api/v1/session", json!({"name": name, "password": "correct horse battery"})).send().await.unwrap();
        assert_eq!(r.status(), 200);
        let c = r.headers()["set-cookie"].to_str().unwrap().to_owned();
        assert!(c.contains("HttpOnly") && c.contains("SameSite=Strict"), "{c}");
        c.split(';').next().unwrap().to_owned()
    }
}

pub async fn status(r: RequestBuilder) -> StatusCode {
    r.send().await.unwrap().status()
}

pub async fn body(r: RequestBuilder) -> Value {
    let r = r.send().await.unwrap();
    assert!(r.status().is_success(), "{} {}", r.status(), r.url());
    r.json().await.unwrap()
}
