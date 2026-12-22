//! HTTP interface of an installation.
//!
//! [`Server::router`] serves `/api/v1`, its OpenAPI description and the web application. Every
//! request is resolved to a [`Caller`] first; what the caller may do is decided by `atlas-core`.

mod endpoint;
mod guard;
mod live;
mod routes;

use atlas_core::{Atlas, AtlasError, Caller};
use axum::Router;
use axum::extract::connect_info::IntoMakeServiceWithConnectInfo;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::compression::CompressionLayer;
use tower_http::services::{ServeDir, ServeFile};

#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    /// One person on this device. Only loopback addresses are answered. With a token, only those
    /// who know it, so other accounts of the same computer stay out.
    Local { token: Option<String> },
    /// Several people sign in. `public_url` is the address they use, for example
    /// `https://atlas.example.org`.
    SelfHosted { public_url: String },
}

/// The OpenAPI 3.1 description of the interface.
pub fn openapi() -> serde_json::Value {
    routes::api().openapi()
}

#[derive(Clone)]
pub struct Server(Arc<Shared>);

struct Shared {
    atlas: Atlas,
    mode: Mode,
    web_dir: Option<PathBuf>,
    openapi: String,
    limits: guard::Limits,
    /// Checking a password takes much time and memory on purpose, so only a few at once.
    sign_ins: tokio::sync::Semaphore,
    caught_up: Mutex<Option<Instant>>,
}

impl Server {
    pub fn new(atlas: Atlas, mode: Mode, web_dir: Option<PathBuf>) -> Self {
        Server(Arc::new(Shared {
            atlas,
            mode,
            web_dir,
            openapi: openapi().to_string(),
            limits: guard::Limits::default(),
            sign_ins: tokio::sync::Semaphore::new(2),
            caught_up: Mutex::default(),
        }))
    }

    /// The router as `axum::serve` takes it, so that requests know where they come from.
    pub fn service(&self, extra: Router) -> IntoMakeServiceWithConnectInfo<Router, SocketAddr> {
        self.router(extra).into_make_service_with_connect_info()
    }

    /// `extra` holds further routes that are guarded in the same way, such as `/mcp`.
    pub fn router(&self, extra: Router) -> Router {
        let mut r = routes::api().router(self).merge(extra);
        if let Some(dir) = &self.0.web_dir {
            // Addresses inside the application are answered with its page.
            let page = ServeFile::new(dir.join("index.html"));
            r = r.fallback_service(ServeDir::new(dir).precompressed_gzip().fallback(page));
        }
        r.layer(axum::middleware::from_fn_with_state(self.clone(), guard::guard)).layer(CompressionLayer::new()).layer(
            CatchPanicLayer::custom(|_: Box<dyn std::any::Any + Send>| {
                Problem(AtlasError::Internal("the request failed".into())).into_response()
            }),
        )
    }
}

/// An error as `application/problem+json` (RFC 9457).
pub struct Problem(pub AtlasError);

impl From<AtlasError> for Problem {
    fn from(e: AtlasError) -> Self {
        Problem(e)
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let (status, title) = match &self.0 {
            AtlasError::NotFound(_) => (StatusCode::NOT_FOUND, "Not found"),
            AtlasError::Invalid(_) => (StatusCode::BAD_REQUEST, "Invalid request"),
            AtlasError::Forbidden(_) => (StatusCode::FORBIDDEN, "Not permitted"),
            AtlasError::Conflict(_) => (StatusCode::CONFLICT, "Conflict"),
            AtlasError::Unavailable(_) => (StatusCode::SERVICE_UNAVAILABLE, "Unavailable"),
            AtlasError::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Internal error"),
        };
        let detail = match &self.0 {
            // Details of a failure inside belong in the log, not in an answer.
            AtlasError::Internal(e) => {
                tracing::error!("{e}");
                "The request failed. The log of the installation has the details.".to_owned()
            }
            e => e.to_string(),
        };
        problem(status, title, &detail)
    }
}

pub(crate) fn problem(status: StatusCode, title: &str, detail: &str) -> Response {
    let body = json!({"type": "about:blank", "title": title, "status": status.as_u16(), "detail": detail}).to_string();
    (status, [(header::CONTENT_TYPE, "application/problem+json")], body).into_response()
}

const HEADERS: [(HeaderName, &str); 6] = [
    // Everything the page needs comes from this address; map tiles, fonts and previews included.
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; worker-src 'self' blob:; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
    ),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::REFERRER_POLICY, "no-referrer"),
    (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
    (HeaderName::from_static("cross-origin-resource-policy"), "same-origin"),
    (HeaderName::from_static("permissions-policy"), "camera=(), microphone=(), geolocation=()"),
];

fn secure(mut r: Response) -> Response {
    for (name, value) in HEADERS {
        r.headers_mut().insert(name, HeaderValue::from_static(value));
    }
    r
}

/// What a handler gets to see of a request.
pub(crate) struct Ctx {
    pub atlas: Atlas,
    pub server: Server,
    pub caller: Caller,
    pub path: Vec<(String, String)>,
    /// The secret of the browser session, if there is one.
    pub session: Option<String>,
    /// Where the request comes from, for counting attempts.
    pub address: String,
    pub headers: HeaderMap,
}

impl Ctx {
    pub fn arg(&self, name: &str) -> &str {
        self.path.iter().find(|(k, _)| k == name).map_or("", |(_, v)| v)
    }

    pub fn id(&self) -> &str {
        self.arg("id")
    }

    pub fn viewer(&self) -> atlas_core::Viewer {
        self.caller.viewer()
    }

    pub fn actor(&self) -> String {
        self.caller.name()
    }
}
