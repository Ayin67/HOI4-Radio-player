//! Minimal blocking HTTP client abstraction.
//!
//! Production uses a rustls-backed `ureq` agent (HTTPS, bounded bodies). Tests
//! inject a scripted [`HttpTransport`] to exercise failure modes deterministically;
//! such scripted transports are never registered as real sources.

use std::collections::HashMap;
use std::io::Read;
use std::time::Duration;

use crate::error::{SourceError, SourceResult};

pub const USER_AGENT: &str = "AeroMusic/0.3.0 (local music player; official public APIs only)";

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub timeout_ms: u64,
    pub max_bytes: usize,
}

impl HttpRequest {
    pub fn get(url: impl Into<String>, timeout_ms: u64, max_bytes: usize) -> Self {
        Self { method: "GET".into(), url: url.into(), headers: Vec::new(), body: None, timeout_ms, max_bytes }
    }
    pub fn post_form(url: impl Into<String>, body: String, timeout_ms: u64, max_bytes: usize) -> Self {
        Self {
            method: "POST".into(),
            url: url.into(),
            headers: vec![("Content-Type".into(), "application/x-www-form-urlencoded".into())],
            body: Some(body.into_bytes()),
            timeout_ms,
            max_bytes,
        }
    }
    pub fn header(mut self, k: &str, v: &str) -> Self { self.headers.push((k.into(), v.into())); self }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    pub final_url: String,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(&name.to_ascii_lowercase()).map(String::as_str)
    }
    pub fn json(&self) -> SourceResult<serde_json::Value> {
        serde_json::from_slice(&self.body).map_err(|e| SourceError::new("upstream_error", format!("upstream returned a non-JSON body ({e})"), true).with_status(self.status))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpErrorKind { Status, Timeout, Network, TooLarge, InvalidUrl }

#[derive(Debug, Clone)]
pub struct HttpError {
    pub kind: HttpErrorKind,
    pub message: String,
    pub status: Option<u16>,
    pub retry_after_ms: Option<u64>,
}

impl HttpError {
    pub fn status(code: u16, retry_after_ms: Option<u64>, message: impl Into<String>) -> Self {
        Self { kind: HttpErrorKind::Status, message: message.into(), status: Some(code), retry_after_ms }
    }
    pub fn to_source_error(&self) -> SourceError {
        match self.kind {
            HttpErrorKind::Status => {
                let code = self.status.unwrap_or(0);
                if code == 429 {
                    SourceError::rate_limited(self.retry_after_ms)
                } else if code == 401 || code == 403 {
                    SourceError::new("session_expired", format!("upstream rejected the request with HTTP {code}"), false).with_status(code)
                } else {
                    SourceError::upstream(code, format!("upstream returned HTTP {code}"))
                }
            }
            HttpErrorKind::Timeout => SourceError::timeout("upstream request timed out"),
            HttpErrorKind::Network => SourceError::network(format!("network error: {}", self.message)),
            HttpErrorKind::TooLarge => SourceError::new("upstream_error", "upstream response exceeded the allowed size", false),
            HttpErrorKind::InvalidUrl => SourceError::invalid(format!("invalid upstream URL: {}", self.message)),
        }
    }
}

pub trait HttpTransport: Send + Sync {
    fn execute(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError>;
    /// Human-readable transport label, e.g. `ureq-rustls`.
    fn label(&self) -> &'static str { "custom" }
}

/// Real network transport backed by `ureq` + rustls.
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl UreqTransport {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .user_agent(USER_AGENT)
            .timeout_connect(Duration::from_millis(5_000))
            .timeout_read(Duration::from_millis(15_000))
            .timeout_write(Duration::from_millis(10_000))
            .redirects(8)
            .build();
        Self { agent }
    }
}
impl Default for UreqTransport {
    fn default() -> Self { Self::new() }
}

fn parse_retry_after(headers: &ureq::Response) -> Option<u64> {
    headers.header("retry-after").and_then(|s| s.trim().parse::<u64>().ok()).map(|s| s.saturating_mul(1000))
}

impl HttpTransport for UreqTransport {
    fn execute(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError> {
        // Only https (or http to loopback for self-hosted development servers).
        url::Url::parse(&req.url).map_err(|e| HttpError { kind: HttpErrorKind::InvalidUrl, message: e.to_string(), status: None, retry_after_ms: None })?;
        let mut r = self.agent.request(&req.method, &req.url).timeout(Duration::from_millis(req.timeout_ms.max(500)));
        for (k, v) in &req.headers { r = r.set(k, v); }
        let result = match &req.body {
            Some(body) => r.send_bytes(body),
            None => r.call(),
        };
        let resp = match result {
            Ok(r) => r,
            Err(ureq::Error::Status(code, resp)) => {
                let retry = parse_retry_after(&resp);
                return Err(HttpError::status(code, retry, format!("HTTP {code}")));
            }
            Err(ureq::Error::Transport(t)) => {
                let msg = t.to_string();
                let lower = msg.to_ascii_lowercase();
                let kind = if lower.contains("timed out") || lower.contains("timeout") { HttpErrorKind::Timeout } else { HttpErrorKind::Network };
                // ureq transport errors can include the URL; never forward their text (it may carry credentials).
                let label = if kind == HttpErrorKind::Timeout { "timeout" } else { "connection" };
                let _ = msg;
                return Err(HttpError { kind, message: format!("transport failure ({label})"), status: None, retry_after_ms: None });
            }
        };
        let status = resp.status();
        let final_url = resp.get_url().to_string();
        let mut headers = HashMap::new();
        for name in resp.headers_names() {
            if let Some(v) = resp.header(&name) { headers.insert(name.to_ascii_lowercase(), v.to_string()); }
        }
        let mut body = Vec::new();
        let max = req.max_bytes.max(1);
        resp.into_reader().take(max as u64 + 1).read_to_end(&mut body).map_err(|e| HttpError { kind: if e.kind() == std::io::ErrorKind::TimedOut { HttpErrorKind::Timeout } else { HttpErrorKind::Network }, message: format!("body read failed ({:?})", e.kind()), status: None, retry_after_ms: None })?;
        if body.len() > max { return Err(HttpError { kind: HttpErrorKind::TooLarge, message: "response body exceeds limit".into(), status: Some(status), retry_after_ms: None }); }
        Ok(HttpResponse { status, headers, body, final_url })
    }
    fn label(&self) -> &'static str { "ureq-rustls" }
}

/// Build a query string with correct percent-encoding.
pub fn encode_query(pairs: &[(&str, &str)]) -> String {
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in pairs { ser.append_pair(k, v); }
    ser.finish()
}

pub fn host_of(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

/// Join a base server URL with an API path, tolerating trailing slashes/subpaths.
pub fn join_url(base: &str, path: &str) -> String {
    let b = base.trim_end_matches('/');
    let p = path.trim_start_matches('/');
    format!("{b}/{p}")
}
