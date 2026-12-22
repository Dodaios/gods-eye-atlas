use crate::{AiError, Processing, ProviderInfo};
use atlas_connector::{NetworkPolicy, redact_url};
use futures_util::StreamExt;
use reqwest::header::{HeaderName, HeaderValue, RETRY_AFTER};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode, Url};
use serde_json::Value;
use std::net::IpAddr;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Far more than any answer; protects against an endpoint that never stops sending.
const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;

/// A credential. It cannot be printed or serialised.
#[derive(Clone)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        SecretString(value.into())
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretString(***)")
    }
}

/// What the operator has allowed. The default allows nothing outside their own machines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExternalConsent {
    pub allow_external: bool,
    pub allow_billable: bool,
}

#[derive(Debug, Clone)]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    /// Includes the version path where the API has one, for example `https://api.openai.com/v1`.
    pub base_url: String,
    pub api_key: Option<SecretString>,
    /// The operator vouches for this host, for example a model server in their own network.
    pub operator_controlled: bool,
    /// The operator states that this external endpoint costs nothing. Without this, every external
    /// endpoint counts as billable.
    pub free_of_charge: bool,
}

impl ProviderConfig {
    pub fn new(id: impl Into<String>, name: impl Into<String>, base_url: impl Into<String>) -> Self {
        ProviderConfig {
            id: id.into(),
            name: name.into(),
            base_url: base_url.into(),
            api_key: None,
            operator_controlled: false,
            free_of_charge: false,
        }
    }

    pub fn with_key(mut self, key: SecretString) -> Self {
        self.api_key = Some(key);
        self
    }
}

/// The guarded way to a model endpoint, shared by all providers.
pub(crate) struct Transport {
    client: Client,
    base: Url,
    info: ProviderInfo,
    loopback: bool,
    network: NetworkPolicy,
    consent: ExternalConsent,
    key: Option<SecretString>,
    headers: Vec<(HeaderName, HeaderValue)>,
}

impl Transport {
    /// `auth` names the header that carries the key and the text in front of it.
    pub fn new(
        config: ProviderConfig,
        network: NetworkPolicy,
        consent: ExternalConsent,
        auth: (&'static str, &str),
    ) -> Result<Self, AiError> {
        let base = Url::parse(&config.base_url).map_err(|e| AiError::Config(format!("invalid URL: {e}")))?;
        let loopback = is_loopback(&base);
        let processing = if loopback || config.operator_controlled { Processing::Local } else { Processing::External };
        let external = processing == Processing::External;
        if !matches!(base.scheme(), "http" | "https") || (external && base.scheme() != "https") {
            return Err(AiError::Config(format!("{} must use https", redact_url(&base))));
        }
        // Redirects could lead data or the key to a different host.
        let mut client = Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(10));
        if !external {
            // A system proxy would carry local traffic off the machine.
            client = client.no_proxy();
        }
        let mut headers = Vec::new();
        if let Some(key) = &config.api_key {
            let mut value = HeaderValue::from_str(&format!("{}{}", auth.1, key.0))
                .map_err(|_| AiError::Config("the API key contains characters that cannot be sent".into()))?;
            value.set_sensitive(true);
            headers.push((HeaderName::from_static(auth.0), value));
        }
        Ok(Transport {
            client: client.build().map_err(|e| AiError::Config(e.to_string()))?,
            info: ProviderInfo {
                id: config.id,
                name: config.name,
                processing,
                billable: external && !config.free_of_charge,
                endpoint: redact_url(&base),
            },
            base,
            loopback,
            network,
            consent,
            key: config.api_key,
            headers,
        })
    }

    pub fn with_header(mut self, name: &'static str, value: &'static str) -> Self {
        self.headers.push((HeaderName::from_static(name), HeaderValue::from_static(value)));
        self
    }

    pub fn info(&self) -> &ProviderInfo {
        &self.info
    }

    pub fn host(&self) -> &str {
        self.base.host_str().unwrap_or_default()
    }

    fn check(&self) -> Result<(), AiError> {
        if self.info.processing == Processing::External && !self.consent.allow_external {
            return Err(AiError::ExternalNotAllowed(self.info.name.clone()));
        }
        if self.info.billable && !self.consent.allow_billable {
            return Err(AiError::BillableNotAllowed(self.info.name.clone()));
        }
        if self.network.is_offline() && !self.loopback {
            return Err(AiError::Offline);
        }
        Ok(())
    }

    /// Runs `work` only if the endpoint may be used, and stops it on cancellation or when the
    /// network is switched off. Dropping the request closes the connection, which makes the common
    /// model servers stop generating.
    pub async fn guard<T>(&self, cancel: &CancellationToken, work: impl Future<Output = Result<T, AiError>>) -> Result<T, AiError> {
        self.check()?;
        let went_offline = async { if self.loopback { std::future::pending().await } else { self.network.went_offline().await } };
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(AiError::Cancelled),
            () = went_offline => Err(AiError::Offline),
            result = work => result,
        }
    }

    /// For short administrative requests, which do not need a cancellation token.
    pub async fn guard_brief<T>(&self, work: impl Future<Output = Result<T, AiError>>) -> Result<T, AiError> {
        let limited = async { tokio::time::timeout(Duration::from_secs(15), work).await.unwrap_or(Err(AiError::Timeout)) };
        self.guard(&CancellationToken::new(), limited).await
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let url = format!("{}/{path}", self.base.as_str().trim_end_matches('/'));
        self.headers.iter().fold(self.client.request(method, url), |r, (name, value)| r.header(name, value))
    }

    /// Only for use inside [`Transport::guard`].
    pub async fn get(&self, path: &str) -> Result<Value, AiError> {
        self.read_json(self.request(Method::GET, path)).await
    }

    /// Only for use inside [`Transport::guard`].
    pub async fn post(&self, path: &str, body: &Value) -> Result<Value, AiError> {
        self.read_json(self.request(Method::POST, path).json(body)).await
    }

    async fn read_json(&self, request: RequestBuilder) -> Result<Value, AiError> {
        let mut body = Vec::new();
        read(self.send(request).await?, |chunk| {
            body.extend_from_slice(chunk);
            Ok(())
        })
        .await?;
        serde_json::from_slice(&body).map_err(|e| AiError::Protocol(e.to_string()))
    }

    /// Posts `body` and hands over every line of the answer as it arrives. Only for use inside
    /// [`Transport::guard`].
    pub async fn stream_lines(
        &self,
        path: &str,
        body: &Value,
        mut on_line: impl FnMut(&str) -> Result<(), AiError>,
    ) -> Result<(), AiError> {
        let mut pending = Vec::new();
        let mut take_line = |line: &[u8]| {
            let line = std::str::from_utf8(line).map_err(|_| AiError::Protocol("the answer is not UTF-8".into()))?.trim_end();
            if line.is_empty() { Ok(()) } else { on_line(line) }
        };
        read(self.send(self.request(Method::POST, path).json(body)).await?, |chunk| {
            for part in chunk.split_inclusive(|b| *b == b'\n') {
                pending.extend_from_slice(part);
                if part.ends_with(b"\n") {
                    take_line(&pending)?;
                    pending.clear();
                }
            }
            Ok(())
        })
        .await?;
        take_line(&pending)
    }

    async fn send(&self, request: RequestBuilder) -> Result<Response, AiError> {
        let response = request.send().await.map_err(map_reqwest)?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            let retry_after_seconds = response.headers().get(RETRY_AFTER).and_then(|v| v.to_str().ok()?.parse().ok());
            return Err(AiError::RateLimited { retry_after_seconds });
        }
        let body = response.text().await.unwrap_or_default();
        let message = serde_json::from_str(&body).ok().and_then(|v| error_text(&v)).unwrap_or(body);
        Err(AiError::Http { status: status.as_u16(), message: self.printable(&message) })
    }

    /// Endpoints like to quote the rejected key in their error messages.
    pub fn printable(&self, message: &str) -> String {
        let clean = match &self.key {
            Some(key) if !key.0.is_empty() => message.replace(&key.0, "***"),
            _ => message.to_owned(),
        };
        clean.chars().take(300).collect()
    }
}

async fn read(response: Response, mut on_chunk: impl FnMut(&[u8]) -> Result<(), AiError>) -> Result<(), AiError> {
    let mut total = 0;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(map_reqwest)?;
        total += chunk.len();
        if total > MAX_RESPONSE_BYTES {
            return Err(AiError::Protocol(format!("the answer exceeds {MAX_RESPONSE_BYTES} bytes")));
        }
        on_chunk(&chunk)?;
    }
    Ok(())
}

/// Finds the message in the error formats of the supported APIs.
pub(crate) fn error_text(body: &Value) -> Option<String> {
    let error = body.get("error")?;
    error.get("message").unwrap_or(error).as_str().map(str::to_owned)
}

fn map_reqwest(e: reqwest::Error) -> AiError {
    if e.is_timeout() {
        return AiError::Timeout;
    }
    // The innermost cause names the actual problem; the outer text repeats the URL.
    let mut cause: &dyn std::error::Error = &e;
    while let Some(inner) = cause.source() {
        cause = inner;
    }
    AiError::Network(cause.to_string())
}

fn is_loopback(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default().trim_start_matches('[').trim_end_matches(']');
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transport(url: &str, change: impl FnOnce(&mut ProviderConfig), consent: ExternalConsent) -> Result<Transport, AiError> {
        let mut config = ProviderConfig::new("p", "Provider", url).with_key(SecretString::new("sk-very-secret"));
        change(&mut config);
        Transport::new(config, NetworkPolicy::new(false), consent, ("authorization", "Bearer "))
    }

    #[test]
    fn the_endpoint_decides_where_processing_happens() {
        let local = |url| transport(url, |_| {}, ExternalConsent::default()).unwrap().info().processing == Processing::Local;
        assert!(local("http://127.0.0.1:11434"));
        assert!(local("http://localhost:8080/v1"));
        assert!(local("http://[::1]:8080"));
        assert!(!local("https://localhost.evil.test"));
        assert!(!local("https://127.0.0.1.evil.test"));
        assert!(!local("https://192.168.1.20"));
        let lan = transport("http://192.168.1.20:11434", |c| c.operator_controlled = true, ExternalConsent::default()).unwrap();
        assert_eq!((lan.info().processing, lan.info().billable), (Processing::Local, false));
    }

    #[test]
    fn external_endpoints_need_https_and_consent_to_both_transfer_and_cost() {
        assert!(matches!(transport("http://api.example.org", |_| {}, ExternalConsent::default()), Err(AiError::Config(_))));
        let check = |allow_external, allow_billable, free| {
            let consent = ExternalConsent { allow_external, allow_billable };
            transport("https://api.example.org", |c| c.free_of_charge = free, consent).unwrap().check()
        };
        assert!(matches!(check(false, true, true), Err(AiError::ExternalNotAllowed(_))));
        assert!(matches!(check(true, false, false), Err(AiError::BillableNotAllowed(_))));
        assert_eq!(check(true, false, true), Ok(()));
        assert_eq!(check(true, true, false), Ok(()));
    }

    #[test]
    fn offline_only_loopback_endpoints_remain_usable() {
        let consent = ExternalConsent { allow_external: true, allow_billable: true };
        for (url, expected) in [("http://127.0.0.1:1", Ok(())), ("http://192.168.1.20", Err(AiError::Offline))] {
            let t = transport(url, |c| c.operator_controlled = true, consent).unwrap();
            t.network.set_offline(true);
            assert_eq!(t.check(), expected, "{url}");
        }
    }

    #[tokio::test]
    async fn going_offline_ends_an_external_request_but_not_a_local_one() {
        let consent = ExternalConsent { allow_external: true, allow_billable: true };
        let interrupted = async |url| {
            let t = transport(url, |_| {}, consent).unwrap();
            let cancel = CancellationToken::new();
            t.guard(&cancel, async {
                t.network.set_offline(true);
                tokio::time::sleep(Duration::from_millis(20)).await;
                Ok(())
            })
            .await
        };
        assert_eq!(interrupted("https://api.example.org").await, Err(AiError::Offline));
        assert_eq!(interrupted("http://127.0.0.1:1").await, Ok(()));
    }

    #[test]
    fn a_key_never_appears_in_debug_output_or_messages() {
        let config = ProviderConfig::new("p", "Provider", "https://x.test").with_key(SecretString::new("sk-very-secret"));
        assert!(!format!("{config:?}").contains("very-secret"));
        let t = transport("https://user:pw@x.test/v1", |_| {}, ExternalConsent::default()).unwrap();
        assert_eq!(t.info().endpoint, "https://x.test/v1");
        assert_eq!(t.printable("bad key sk-very-secret"), "bad key ***");
        let bad = transport("https://x.test", |c| c.api_key = Some(SecretString::new("line\nbreak")), ExternalConsent::default());
        assert!(!format!("{:?}", bad.err().unwrap()).contains("break"));
    }
}
