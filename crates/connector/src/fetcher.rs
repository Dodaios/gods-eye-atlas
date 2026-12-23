use crate::{ConnectorError, NetworkPolicy, Usage};
use futures_util::StreamExt;
use reqwest::header::{
    ETAG, HeaderMap, HeaderName, HeaderValue, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, LOCATION, RANGE, RETRY_AFTER,
};
use reqwest::{StatusCode, Url};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct FetcherConfig {
    pub user_agent: String,
    pub timeout: Duration,
    pub max_bytes: usize,
    /// Attempts per request, including the first.
    pub attempts: u32,
    pub first_backoff: Duration,
}

impl Default for FetcherConfig {
    fn default() -> Self {
        FetcherConfig {
            user_agent: concat!("atlas-geodata-client/", env!("CARGO_PKG_VERSION")).to_owned(),
            timeout: Duration::from_secs(30),
            max_bytes: 32 * 1024 * 1024,
            attempts: 3,
            first_backoff: Duration::from_millis(500),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Fetched {
    NotModified,
    Body(Vec<u8>),
}

#[derive(Default, Clone)]
struct Validators {
    etag: Option<HeaderValue>,
    last_modified: Option<HeaderValue>,
}

/// The only way out of the process for connectors and research tools.
#[derive(Clone)]
pub struct Fetcher {
    client: reqwest::Client,
    config: Arc<FetcherConfig>,
    network: NetworkPolicy,
    hosts: Arc<Vec<String>>,
    headers: Arc<HeaderMap>,
    usage: Arc<Usage>,
    validators: Arc<Mutex<HashMap<String, Validators>>>,
}

impl Fetcher {
    /// `hosts` are exact names; `*.example.org` allows subdomains.
    pub fn new(network: NetworkPolicy, hosts: Vec<String>, config: FetcherConfig) -> Result<Self, ConnectorError> {
        let client = reqwest::Client::builder()
            .user_agent(&config.user_agent)
            .timeout(config.timeout)
            .connect_timeout(Duration::from_secs(10))
            // Redirects are followed by hand so that each hop is checked against the allow-list.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| ConnectorError::Config(e.to_string()))?;
        Ok(Fetcher {
            client,
            config: Arc::new(config),
            network,
            hosts: Arc::new(hosts),
            headers: Arc::default(),
            usage: Arc::default(),
            validators: Arc::default(),
        })
    }

    /// Adds a header to every request, for sources that need a key. The value is never logged.
    pub fn with_header(mut self, name: &str, value: &str) -> Result<Self, ConnectorError> {
        let bad = |_| ConnectorError::Config(format!("invalid header {name}"));
        let name_ = HeaderName::try_from(name).map_err(|_| ConnectorError::Config(format!("invalid header {name}")))?;
        let mut value = HeaderValue::from_str(value).map_err(bad)?;
        value.set_sensitive(true);
        Arc::make_mut(&mut self.headers).insert(name_, value);
        Ok(self)
    }

    pub fn usage(&self) -> &Arc<Usage> {
        &self.usage
    }

    pub fn network(&self) -> &NetworkPolicy {
        &self.network
    }

    fn check(&self, url: &Url) -> Result<(), ConnectorError> {
        let host = url.host_str().unwrap_or_default();
        let loopback = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
        let listed = self.hosts.iter().any(|h| match h.strip_prefix("*.") {
            Some(suffix) => host.strip_suffix(suffix).is_some_and(|rest| rest.ends_with('.')),
            None => h == host,
        });
        if !listed {
            return Err(ConnectorError::HostNotAllowed(host.to_owned()));
        }
        if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
            return Err(ConnectorError::Config(format!("{} must use https", redact_url(url))));
        }
        if self.network.is_offline() && !loopback {
            return Err(ConnectorError::Offline);
        }
        Ok(())
    }

    pub async fn get(&self, url: &str) -> Result<Vec<u8>, ConnectorError> {
        match self.request(url, None, false).await? {
            Fetched::Body(b) => Ok(b),
            Fetched::NotModified => Err(ConnectorError::schema("unexpected 304 to an unconditional request")),
        }
    }

    pub async fn get_json(&self, url: &str) -> Result<serde_json::Value, ConnectorError> {
        serde_json::from_slice(&self.get(url).await?).map_err(ConnectorError::schema)
    }

    /// Sends the validators of the previous successful answer, so an unchanged resource costs a
    /// few hundred bytes. Call [`Fetcher::forget`] if the body turned out to be unusable.
    pub async fn get_if_changed(&self, url: &str) -> Result<Fetched, ConnectorError> {
        self.request(url, None, true).await
    }

    pub async fn get_range(&self, url: &str, start: u64, end_inclusive: u64) -> Result<Vec<u8>, ConnectorError> {
        match self.request(url, Some((start, end_inclusive)), false).await? {
            Fetched::Body(b) => Ok(b),
            Fetched::NotModified => Err(ConnectorError::schema("unexpected 304 to a range request")),
        }
    }

    pub fn forget(&self, url: &str) {
        self.validators.lock().expect("validator lock").remove(url);
    }

    async fn request(&self, url: &str, range: Option<(u64, u64)>, conditional: bool) -> Result<Fetched, ConnectorError> {
        let mut attempt = 1;
        loop {
            let result = tokio::select! {
                r = self.attempt(url, range, conditional) => r,
                () = self.went_offline_for(url) => Err(ConnectorError::Offline),
            };
            match result {
                Err(e) if e.is_transient() && attempt < self.config.attempts => {
                    let mut wait = self.config.first_backoff * 2u32.pow(attempt - 1);
                    if let ConnectorError::RateLimited { retry_after: Some(d) } = &e {
                        if *d > Duration::from_secs(20) {
                            return Err(e); // Longer waits belong to the scheduler.
                        }
                        wait = wait.max(*d);
                    }
                    tracing::debug!(attempt, error = %e, "retrying");
                    tokio::select! {
                        () = tokio::time::sleep(wait) => {}
                        () = self.went_offline_for(url) => return Err(ConnectorError::Offline),
                    }
                    attempt += 1;
                }
                other => return other,
            }
        }
    }

    /// Loopback services stay reachable offline; everything else is cut off.
    async fn went_offline_for(&self, url: &str) {
        let loopback = Url::parse(url).is_ok_and(|u| matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")));
        if loopback { std::future::pending().await } else { self.network.went_offline().await }
    }

    async fn attempt(&self, url: &str, range: Option<(u64, u64)>, conditional: bool) -> Result<Fetched, ConnectorError> {
        let mut target = Url::parse(url).map_err(|e| ConnectorError::Config(format!("invalid URL: {e}")))?;
        let original_host = target.host_str().map(str::to_owned);
        for _hop in 0..4 {
            self.check(&target)?;
            let mut req = self.client.get(target.clone());
            // A key must not follow a redirect to a different host.
            if target.host_str() == original_host.as_deref() {
                req = req.headers((*self.headers).clone());
            }
            if let Some((a, b)) = range {
                req = req.header(RANGE, format!("bytes={a}-{b}"));
            }
            if conditional {
                let v = self.validators.lock().expect("validator lock").get(url).cloned().unwrap_or_default();
                if let Some(etag) = v.etag {
                    req = req.header(IF_NONE_MATCH, etag);
                } else if let Some(lm) = v.last_modified {
                    req = req.header(IF_MODIFIED_SINCE, lm);
                }
            }
            self.usage.add_request();
            let res = req.send().await.map_err(map_reqwest)?;
            let status = res.status();
            if status == StatusCode::NOT_MODIFIED && conditional {
                return Ok(Fetched::NotModified);
            }
            if status.is_redirection() {
                let next = res.headers().get(LOCATION).and_then(|l| l.to_str().ok()).and_then(|l| target.join(l).ok());
                target = next.ok_or_else(|| ConnectorError::schema("redirect without a usable location"))?;
                continue;
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                return Err(ConnectorError::RateLimited { retry_after: pause(res.headers()) });
            }
            if !status.is_success() {
                return Err(ConnectorError::Http { status: status.as_u16(), url: redact_url(&target) });
            }
            if range.is_some() && status != StatusCode::PARTIAL_CONTENT {
                return Err(ConnectorError::schema("server ignored the byte range"));
            }
            let validators =
                Validators { etag: res.headers().get(ETAG).cloned(), last_modified: res.headers().get(LAST_MODIFIED).cloned() };
            let body = self.read_limited(res).await?;
            if conditional && (validators.etag.is_some() || validators.last_modified.is_some()) {
                self.validators.lock().expect("validator lock").insert(url.to_owned(), validators);
            }
            return Ok(Fetched::Body(body));
        }
        Err(ConnectorError::schema("too many redirects"))
    }

    async fn read_limited(&self, res: reqwest::Response) -> Result<Vec<u8>, ConnectorError> {
        let limit = self.config.max_bytes;
        let mut out = Vec::with_capacity(res.content_length().unwrap_or(0).min(limit as u64) as usize);
        let mut stream = res.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(map_reqwest)?;
            self.usage.add_bytes(chunk.len());
            if out.len() + chunk.len() > limit {
                return Err(ConnectorError::TooLarge(limit));
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
}

fn map_reqwest(e: reqwest::Error) -> ConnectorError {
    if e.is_timeout() {
        return ConnectorError::Timeout;
    }
    // The innermost cause names the actual problem; the outer text repeats the URL.
    let mut cause: &dyn std::error::Error = &e;
    while let Some(inner) = cause.source() {
        cause = inner;
    }
    ConnectorError::Network(cause.to_string())
}

/// Removes credentials and the query, which may hold keys, before a URL is shown or logged.
pub fn redact_url(url: &Url) -> String {
    let mut u = url.clone();
    u.set_query(None);
    let _ = u.set_password(None);
    let _ = u.set_username("");
    u.to_string()
}

/// How long a provider wants to be left alone. Not every one says it in the usual way.
fn pause(headers: &HeaderMap) -> Option<Duration> {
    let number = |name: &str| headers.get(name)?.to_str().ok()?.trim().parse::<u64>().ok();
    let day = 86_400;
    let until_reset = || number("x-ratelimit-reset").filter(|s| *s <= day); // Larger numbers are a date.
    number(RETRY_AFTER.as_str()).or_else(until_reset).map(Duration::from_secs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn fetcher(network: &NetworkPolicy, hosts: &[&str]) -> Fetcher {
        let config = FetcherConfig {
            first_backoff: Duration::from_millis(5),
            timeout: Duration::from_millis(400),
            max_bytes: 1000,
            ..Default::default()
        };
        Fetcher::new(network.clone(), hosts.iter().map(|s| (*s).to_owned()).collect(), config).unwrap()
    }

    #[tokio::test]
    async fn unlisted_hosts_and_plain_http_are_refused() {
        let f = fetcher(&NetworkPolicy::new(false), &["example.org", "*.wsv.de"]);
        assert!(matches!(f.get("https://evil.test/").await, Err(ConnectorError::HostNotAllowed(_))));
        assert!(matches!(f.get("https://notwsv.de/").await, Err(ConnectorError::HostNotAllowed(_))));
        assert!(matches!(f.get("http://example.org/").await, Err(ConnectorError::Config(_))));
    }

    #[tokio::test]
    async fn a_redirect_cannot_leave_the_allow_list() {
        let s = MockServer::start().await;
        Mock::given(path("/a")).respond_with(ResponseTemplate::new(302).insert_header("location", "https://evil.test/x")).mount(&s).await;
        let r = fetcher(&NetworkPolicy::new(false), &["127.0.0.1"]).get(&format!("{}/a", s.uri())).await;
        assert!(matches!(r, Err(ConnectorError::HostNotAllowed(h)) if h == "evil.test"));
    }

    #[tokio::test]
    async fn retries_transient_failures_but_not_client_errors() {
        let s = MockServer::start().await;
        Mock::given(path("/flaky")).respond_with(ResponseTemplate::new(503)).up_to_n_times(2).mount(&s).await;
        Mock::given(path("/flaky")).respond_with(ResponseTemplate::new(200).set_body_string("ok")).mount(&s).await;
        Mock::given(path("/gone")).respond_with(ResponseTemplate::new(404)).expect(1).mount(&s).await;
        let f = fetcher(&NetworkPolicy::new(false), &["127.0.0.1"]);
        assert_eq!(f.get(&format!("{}/flaky", s.uri())).await.unwrap(), b"ok");
        assert!(matches!(f.get(&format!("{}/gone", s.uri())).await, Err(ConnectorError::Http { status: 404, .. })));
        assert_eq!(f.usage().snapshot().requests, 4);
    }

    #[tokio::test]
    async fn conditional_requests_send_validators_until_forgotten() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(header("if-none-match", "\"v1\""))
            .respond_with(ResponseTemplate::new(304))
            .with_priority(1)
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).insert_header("etag", "\"v1\"").set_body_string("x"))
            .mount(&s)
            .await;
        let f = fetcher(&NetworkPolicy::new(false), &["127.0.0.1"]);
        assert!(matches!(f.get_if_changed(&s.uri()).await.unwrap(), Fetched::Body(_)));
        assert!(matches!(f.get_if_changed(&s.uri()).await.unwrap(), Fetched::NotModified));
        f.forget(&s.uri());
        assert!(matches!(f.get_if_changed(&s.uri()).await.unwrap(), Fetched::Body(_)));
    }

    #[tokio::test]
    async fn slow_and_oversized_answers_are_cut_off() {
        let s = MockServer::start().await;
        Mock::given(path("/slow")).respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5))).mount(&s).await;
        Mock::given(path("/big")).respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0; 2000])).mount(&s).await;
        let f = fetcher(&NetworkPolicy::new(false), &["127.0.0.1"]);
        assert!(matches!(f.get(&format!("{}/slow", s.uri())).await, Err(ConnectorError::Timeout)));
        assert!(matches!(f.get(&format!("{}/big", s.uri())).await, Err(ConnectorError::TooLarge(1000))));
    }

    #[tokio::test]
    async fn offline_refuses_before_any_connection_is_made() {
        let net = NetworkPolicy::new(true);
        let f = fetcher(&net, &["example.org"]);
        assert!(matches!(f.get("https://example.org/").await, Err(ConnectorError::Offline)));
        assert_eq!(f.usage().snapshot().requests, 0);
    }

    #[test]
    fn urls_are_shown_without_secrets() {
        let u = Url::parse("https://user:pw@example.org/a?token=abc").unwrap();
        assert_eq!(redact_url(&u), "https://example.org/a");
    }

    #[test]
    fn a_pause_is_understood_in_both_ways() {
        let with = |name: &'static str, value: &'static str| {
            let mut h = HeaderMap::new();
            h.insert(name, HeaderValue::from_static(value));
            pause(&h).map(|d| d.as_secs())
        };
        assert_eq!([with("retry-after", "30"), with("x-ratelimit-reset", "53910")], [Some(30), Some(53_910)]);
        assert_eq!([with("x-ratelimit-reset", "1798000000"), with("retry-after", "soon"), with("server", "x")], [None; 3]);
    }
}
