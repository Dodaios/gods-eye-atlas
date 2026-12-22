//! Who is calling, from where, and how often.

use crate::{Mode, Problem, Server, problem, secure};
use atlas_core::domain::{ApiAccess, ApiKey};
use atlas_core::{AtlasError, Caller, Permission, Result};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const COOKIE: &str = "atlas_session";
const MINUTE: Duration = Duration::from_secs(60);
const CATCH_UP: Duration = Duration::from_millis(500);
const SIGN_INS_PER_MINUTE: u32 = 6;
/// For one name from all addresses together. Far above what a person needs, far below what guessing
/// needs.
const SIGN_INS_PER_NAME: u32 = 60;

/// How many different callers are counted at once; more than that is an attack.
const MOST_COUNTED: usize = 50_000;
const MOST_KNOWN: usize = 5_000;

/// Counts per minute. Lives in memory: a restart forgives. Every entry has the same small size,
/// however long the name it stands for.
#[derive(Default)]
pub(crate) struct Limits {
    counts: Mutex<HashMap<[u8; 16], (Instant, u32)>>,
    /// Where somebody signed in successfully, the oldest first.
    known: Mutex<VecDeque<[u8; 16]>>,
}

fn short(who: &str) -> [u8; 16] {
    Sha256::digest(who)[..16].try_into().expect("a digest has 32 bytes")
}

impl Limits {
    /// Returns the seconds to wait if `limit` is reached.
    pub fn take(&self, who: &str, limit: u32) -> Result<(), u64> {
        let mut m = self.counts.lock().expect("limit lock");
        let now = Instant::now();
        if m.len() >= MOST_COUNTED {
            m.retain(|_, (start, _)| now - *start < MINUTE);
            if m.len() >= MOST_COUNTED {
                return Err(MINUTE.as_secs());
            }
        }
        let e = m.entry(short(who)).or_insert((now, 0));
        if now - e.0 >= MINUTE {
            *e = (now, 0);
        }
        if e.1 >= limit {
            return Err((MINUTE - (now - e.0)).as_secs() + 1);
        }
        e.1 += 1;
        Ok(())
    }

    fn knows(&self, name: &str, address: &str) -> bool {
        self.known.lock().expect("limit lock").contains(&short(&format!("{address}:{name}")))
    }

    /// Remembers that the right password was given there.
    pub fn remember(&self, name: &str, address: &str) {
        let who = short(&format!("{address}:{}", name.trim().to_lowercase()));
        let mut known = self.known.lock().expect("limit lock");
        known.retain(|k| *k != who);
        known.push_back(who);
        if known.len() > MOST_KNOWN {
            known.pop_front();
        }
    }
}

/// Slows guessing down for each address, for each name at an address, and for each name overall. The
/// last one would let anybody lock out a person whose name they know, so it does not count where
/// that person has signed in before.
pub(crate) fn allow_sign_in(server: &Server, name: &str, address: &str) -> Result<()> {
    let wait = |s| AtlasError::Unavailable(format!("too many attempts; try again in {s} seconds"));
    server.0.limits.take(&format!("address:{address}"), SIGN_INS_PER_MINUTE * 5).map_err(wait)?;
    let name = name.trim().to_lowercase();
    server.0.limits.take(&format!("name:{address}:{name}"), SIGN_INS_PER_MINUTE).map_err(wait)?;
    if server.0.limits.knows(&name, address) {
        return Ok(());
    }
    server.0.limits.take(&format!("everywhere:{name}"), SIGN_INS_PER_NAME).map_err(wait)
}

/// Where a request comes from. A proxy in front names the visitor in `X-Forwarded-For`. That is
/// believed only where there has to be one, because the server itself speaks no HTTPS, only from
/// this machine or a private network, and only the entry the proxy added itself.
pub(crate) fn address(mode: &Mode, h: &HeaderMap, peer: Option<IpAddr>) -> String {
    let proxied = matches!(mode, Mode::SelfHosted { public_url } if public_url.starts_with("https://"));
    let near = proxied
        && peer.is_none_or(|p| match p {
            IpAddr::V4(p) => p.is_loopback() || p.is_private(),
            IpAddr::V6(p) => {
                p.is_loopback() || p.is_unique_local() || p.to_ipv4_mapped().is_some_and(|p| p.is_loopback() || p.is_private())
            }
        });
    let named =
        h.get_all("x-forwarded-for").iter().next_back().and_then(|v| v.to_str().ok()?.rsplit(',').next()?.trim().parse::<IpAddr>().ok());
    named.filter(|_| near).or(peer).map_or_else(|| "unknown".into(), one_customer)
}

/// The smallest group of addresses that belongs to one connection: with IPv6 everybody gets 2^64.
fn one_customer(a: IpAddr) -> String {
    match a.to_canonical() {
        IpAddr::V4(a) => a.to_string(),
        IpAddr::V6(a) => {
            let s = a.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
    }
}

/// A caller without any right.
pub(crate) fn nobody() -> Caller {
    let now = Default::default();
    Caller::Key(ApiKey {
        id: String::new(),
        name: "anonymous".into(),
        prefix: String::new(),
        scopes: vec![],
        source_ids: vec![],
        requests_per_minute: 0,
        created_at: now,
        expires_at: None,
        revoked_at: None,
        last_used_at: None,
        rotated_from: None,
    })
}

pub(crate) fn cookie(h: &HeaderMap) -> Option<&str> {
    let all = h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';'));
    all.filter_map(|c| c.trim().split_once('=')).find(|(k, _)| *k == COOKIE).map(|(_, v)| v)
}

fn text(h: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    h.get(name)?.to_str().ok()
}

/// Comparing digests takes the same time wherever the first difference is.
fn same(a: &str, b: &str) -> bool {
    Sha256::digest(a) == Sha256::digest(b)
}

fn host_name(authority: &str) -> &str {
    let without_port = authority.rsplit_once(':').filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit())).map_or(authority, |(h, _)| h);
    without_port.trim_matches(['[', ']'])
}

pub(crate) fn is_loopback(authority: &str) -> bool {
    matches!(host_name(authority), "127.0.0.1" | "localhost" | "::1")
}

/// The address the browser believes it talks to must be ours. A page elsewhere that points its own
/// name at this computer (DNS rebinding) is refused here, as is one that merely sends requests.
fn check_origin(server: &Server, r: &Request) -> Result<(), &'static str> {
    let h = r.headers();
    let host = r.uri().authority().map(|a| a.as_str()).or_else(|| text(h, header::HOST)).unwrap_or_default();
    let (known, public) = match &server.0.mode {
        Mode::Local { .. } => (is_loopback(host), format!("http://{host}")),
        // A container's health check asks by address, so only the origin is held against the URL.
        Mode::SelfHosted { public_url } => (true, public_url.trim_end_matches('/').to_owned()),
    };
    if !known {
        return Err("this installation answers only at its own local address");
    }
    if r.method() == Method::GET || r.method() == Method::HEAD {
        return Ok(());
    }
    match text(h, header::ORIGIN) {
        Some(o) if o != public => Err("requests from other websites are refused"),
        None if text(h, header::HeaderName::from_static("sec-fetch-site")).is_some_and(|s| s != "same-origin" && s != "none") => {
            Err("requests from other websites are refused")
        }
        _ => Ok(()),
    }
}

/// Who sends these headers, looked up now. A session or key that ended is nobody.
pub(crate) async fn identify(server: &Server, h: &HeaderMap) -> Result<Option<Caller>> {
    let bearer = text(h, header::AUTHORIZATION)
        .map(|v| v.split_once(' ').unwrap_or((v, "")))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, s)| s.trim().to_owned());
    if let Some(secret) = bearer.clone().filter(|b| b.starts_with("atlas_")) {
        return server.0.atlas.blocking(move |a| a.authenticate_key(&secret)).await.map(|k| Some(Caller::Key(k)));
    }
    let bearer_given = bearer.is_some();
    let presented = bearer.or_else(|| cookie(h).map(str::to_owned));
    Ok(match &server.0.mode {
        // Somebody who shows a key wants the rights of that key. A mistyped one must not get more.
        Mode::Local { token: None } if bearer_given => {
            return Err(AtlasError::Forbidden("this is not a key of this installation".into()));
        }
        Mode::Local { token: None } => Some(Caller::Operator),
        Mode::Local { token: Some(t) } => presented.filter(|p| same(p, t)).map(|_| Caller::Operator),
        Mode::SelfHosted { .. } => match presented {
            Some(s) => server.0.atlas.blocking(move |a| a.session_user(&s)).await?.map(Caller::User),
            None => None,
        },
    })
}

/// `/open?token=…` turns the token into a cookie that scripts cannot read, then leaves the address.
fn open_with_token(server: &Server, r: &Request) -> Option<Response> {
    let Mode::Local { token: Some(t) } = &server.0.mode else { return None };
    if r.uri().path() != "/open" {
        return None;
    }
    let given = r.uri().query().and_then(|q| q.strip_prefix("token=")).unwrap_or_default();
    if !same(given, t) {
        return Some(problem(StatusCode::FORBIDDEN, "Not permitted", "This address is no longer valid. Start the application again."));
    }
    Some((StatusCode::SEE_OTHER, [(header::SET_COOKIE, session_cookie(t, None, false)), (header::LOCATION, "/".into())]).into_response())
}

pub(crate) fn session_cookie(value: &str, days: Option<u32>, secure: bool) -> String {
    let age = days.map(|d| format!("; Max-Age={}", d * 86_400)).unwrap_or_default();
    format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Strict{age}{}", if secure { "; Secure" } else { "" })
}

pub(crate) async fn guard(State(server): State<Server>, mut r: Request, next: Next) -> Response {
    let request_id = uuid::Uuid::now_v7().simple().to_string();
    let mut response = answer(&server, &mut r, next, &request_id).await;
    if let Ok(v) = HeaderValue::from_str(&request_id) {
        response.headers_mut().insert("x-request-id", v);
    }
    secure(response)
}

/// Another program on the same installation may have switched off the network or an integration.
async fn catch_up(server: &Server) -> Result<()> {
    {
        let mut last = server.0.caught_up.lock().expect("time lock");
        if last.is_some_and(|t| t.elapsed() < CATCH_UP) {
            return Ok(());
        }
        *last = Some(Instant::now());
    }
    server.0.atlas.blocking(|a| a.catch_up()).await
}

async fn answer(server: &Server, r: &mut Request, next: Next, request_id: &str) -> Response {
    if let Err(why) = check_origin(server, r) {
        return problem(StatusCode::FORBIDDEN, "Not permitted", why);
    }
    if let Some(done) = open_with_token(server, r) {
        return done;
    }
    // The page itself holds no data and is public; what it asks for is not.
    let mcp = r.uri().path() == "/mcp";
    if !mcp && !r.uri().path().starts_with("/api/") {
        return next.run(std::mem::take(r)).await;
    }
    if let Err(e) = catch_up(server).await {
        return Problem(e).into_response();
    }
    let caller = match identify(server, r.headers()).await {
        Ok(c) => c,
        Err(AtlasError::Forbidden(m)) => return problem(StatusCode::UNAUTHORIZED, "Key not accepted", &m),
        Err(e) => return Problem(e).into_response(),
    };
    if mcp {
        match caller.as_ref().map(|c| c.require(Permission::CallTools)) {
            Some(Ok(())) => {}
            Some(Err(e)) => return Problem(e).into_response(),
            None => {
                let mut p = problem(StatusCode::UNAUTHORIZED, "Sign in first", "This needs an API key with the scope tools:call.");
                p.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
                return p;
            }
        }
    }
    let key = match &caller {
        Some(Caller::Key(k)) => Some(k.clone()),
        _ => None,
    };
    if let Some(c) = caller {
        r.extensions_mut().insert(c);
    }
    let Some(key) = key else { return next.run(std::mem::take(r)).await };

    let (method, path) = (r.method().to_string(), r.uri().path().to_owned());
    let response = match server.0.limits.take(&key.id, key.requests_per_minute) {
        Ok(()) => next.run(std::mem::take(r)).await,
        Err(wait) => {
            let mut p = problem(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many requests",
                &format!("This key allows {} requests per minute.", key.requests_per_minute),
            );
            p.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(wait));
            p
        }
    };
    let entry = ApiAccess {
        at: server.0.atlas.now(),
        key_id: key.id,
        method,
        path,
        status: response.status().as_u16(),
        request_id: request_id.to_owned(),
    };
    let logged = server.0.atlas.blocking(move |a| Ok(a.db().log_api_access(&entry)?)).await;
    if let Err(e) = logged {
        tracing::error!("access log: {e}");
    }
    response
}
