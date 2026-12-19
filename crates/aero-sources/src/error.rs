//! Structured, honest error taxonomy for online sources.
//!
//! These codes live inside `aero-sources` results/events. The frozen 15-code
//! protocol error table stays untouched; service-layer RPCs map these onto the
//! closest protocol code and also return the structured `sourceError` details.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SourceError {
    /// stable snake_case code, e.g. `auth_failed`, `rate_limited`, `timeout`
    pub code: String,
    pub message: String,
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_status: Option<u16>,
}

impl SourceError {
    pub fn new(code: &str, message: impl Into<String>, retryable: bool) -> Self {
        Self { code: code.to_string(), message: message.into(), retryable, retry_after_ms: None, upstream_status: None }
    }
    pub fn invalid(message: impl Into<String>) -> Self { Self::new("invalid_params", message, false) }
    pub fn auth_required(source: &str) -> Self { Self::new("auth_required", format!("source `{source}` requires an account sign-in before this operation"), false) }
    pub fn auth_failed(message: impl Into<String>) -> Self { Self::new("auth_failed", message, false) }
    pub fn not_found(message: impl Into<String>) -> Self { Self::new("not_found", message, false) }
    pub fn unsupported(message: impl Into<String>) -> Self { Self::new("unsupported", message, false) }
    pub fn offline_mode() -> Self { Self::new("offline_mode", "online access is disabled (pure offline mode); no network request was made", false) }
    pub fn cancelled() -> Self { Self::new("cancelled", "the operation was cancelled", false) }
    pub fn storage(message: impl Into<String>) -> Self { Self::new("storage_error", message, false) }
    pub fn upstream(status: u16, message: impl Into<String>) -> Self {
        let mut e = Self::new("upstream_error", message, status >= 500 || status == 429);
        e.upstream_status = Some(status);
        e
    }
    pub fn rate_limited(retry_after_ms: Option<u64>) -> Self {
        let mut e = Self::new("rate_limited", "the upstream service is rate limiting this client; retry later", true);
        e.retry_after_ms = retry_after_ms;
        e.upstream_status = Some(429);
        e
    }
    pub fn timeout(message: impl Into<String>) -> Self { Self::new("timeout", message, true) }
    pub fn network(message: impl Into<String>) -> Self { Self::new("network_error", message, true) }
    pub fn url_expired(message: impl Into<String>) -> Self { Self::new("stream_url_expired", message, true) }
    pub fn with_status(mut self, status: u16) -> Self { self.upstream_status = Some(status); self }
}

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}: {}", self.code, self.message) }
}
impl std::error::Error for SourceError {}

pub type SourceResult<T> = Result<T, SourceError>;

/// Redact credential-like values from text that may be logged. Never pass raw
/// upstream bodies or authenticated URLs through logs in the first place; this
/// is a second line of defence for error strings.
pub fn redact(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let lower = input.to_ascii_lowercase();
    let mut i = 0usize;
    while i < bytes.len() {
        let rest = &lower[i..];
        let hit = ["password", "passwd", "token", "secret", "authorization", "cookie", "refresh_token", "access_token", "t=", "s="]
            .iter()
            .find(|k| {
                rest.starts_with(**k)
                    && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
            });
        if let Some(key) = hit {
            out.push_str(&input[i..i + key.len()]);
            i += key.len();
            // Skip separators then replace the value up to a delimiter.
            let mut sep = String::new();
            while i < bytes.len() && matches!(bytes[i], b' ' | b':' | b'=' | b'"' | b'\'') {
                sep.push(bytes[i] as char);
                i += 1;
            }
            out.push_str(&sep);
            let mut value_quote: Option<u8> = None;
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                // quoted: the char was already consumed as separator; keep simple
                value_quote = Some(bytes[i]);
                i += 1;
            }
            while i < bytes.len() {
                let c = bytes[i];
                if let Some(q) = value_quote { if c == q { break; } }
                else if matches!(c, b'&' | b' ' | b',' | b';' | b'\r' | b'\n' | b'}' | b']') { break; }
                i += 1;
            }
            out.push_str("***");
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redacts_common_shapes() {
        let s = redact("GET https://x/rest/stream?id=1&u=demo&t=abc123&s=salt99&f=json password=hunter2");
        assert!(!s.contains("abc123") && !s.contains("salt99") && !s.contains("hunter2"), "{s}");
        assert!(s.contains("id=1"));
        assert_eq!(redact("plain text"), "plain text");
    }
}
