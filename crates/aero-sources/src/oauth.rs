//! Generic OAuth 2.0 Authorization Code + PKCE (RFC 7636) helper with refresh.
//!
//! Status this round: the engine is implemented and fault-injected against a
//! scripted token endpoint, but **no live OAuth provider is enabled** because
//! registering an application (client id) on any commercial platform requires a
//! developer account and is not something this project can fabricate. Sources
//! that would use it advertise `auth: "none"`/preview-only capabilities instead.

use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{SourceError, SourceResult};
use crate::http::{encode_query, HttpRequest, HttpTransport};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
    pub method: &'static str,
}

fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    base64url(&buf)
}

fn base64url(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let n = ((chunk[0] as u32) << 16) | ((chunk.get(1).copied().unwrap_or(0) as u32) << 8) | chunk.get(2).copied().unwrap_or(0) as u32;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 { out.push(TABLE[((n >> 6) & 63) as usize] as char); }
        if chunk.len() > 2 { out.push(TABLE[(n & 63) as usize] as char); }
    }
    out
}

pub fn challenge_for(verifier: &str) -> String {
    let hash = Sha256::digest(verifier.as_bytes());
    base64url(&hash[..])
}

pub fn generate_pkce() -> PkcePair {
    let verifier = random_token(48);
    let challenge = challenge_for(&verifier);
    PkcePair { verifier, challenge, method: "S256" }
}

pub fn generate_state() -> String { random_token(24) }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthClientConfig {
    pub client_id: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub redirect_uri: String,
    #[serde(default)]
    pub scope: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TokenSet {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    #[serde(default)]
    pub token_type: String,
}

impl TokenSet {
    /// Consider a token stale 30 s before its nominal expiry.
    pub fn needs_refresh(&self, now_ms: i64) -> bool {
        self.refresh_token.is_some() && self.expires_at_ms.map(|e| now_ms + 30_000 >= e).unwrap_or(false)
    }
}

pub fn authorization_url(client: &OAuthClientConfig, state: &str, pkce: &PkcePair) -> String {
    let sep = if client.authorization_endpoint.contains('?') { "&" } else { "?" };
    let q = encode_query(&[
        ("response_type", "code"),
        ("client_id", &client.client_id),
        ("redirect_uri", &client.redirect_uri),
        ("scope", &client.scope),
        ("state", state),
        ("code_challenge", &pkce.challenge),
        ("code_challenge_method", pkce.method),
    ]);
    format!("{}{}{}", client.authorization_endpoint, sep, q)
}

fn parse_tokens(resp: &crate::http::HttpResponse, now_ms: i64) -> SourceResult<TokenSet> {
    if resp.status == 429 { return Err(SourceError::rate_limited(None)); }
    if resp.status == 400 || resp.status == 401 {
        return Err(SourceError::auth_failed("the authorization server rejected the grant; sign in again"));
    }
    if !(200..300).contains(&resp.status) { return Err(SourceError::upstream(resp.status, format!("token endpoint returned HTTP {}", resp.status))); }
    let v = resp.json()?;
    let access = v.get("access_token").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).ok_or_else(|| SourceError::upstream(502, "token endpoint response has no access_token"))?;
    let expires_in = v.get("expires_in").and_then(|x| x.as_i64().or_else(|| x.as_str().and_then(|s| s.parse().ok())));
    Ok(TokenSet {
        access_token: access.to_string(),
        refresh_token: v.get("refresh_token").and_then(|x| x.as_str()).map(str::to_string),
        expires_at_ms: expires_in.map(|s| now_ms.saturating_add(s.saturating_mul(1000))),
        token_type: v.get("token_type").and_then(|x| x.as_str()).unwrap_or("Bearer").to_string(),
    })
}

pub fn exchange_code(client: &OAuthClientConfig, code: &str, pkce: &PkcePair, transport: &dyn HttpTransport, timeout_ms: u64, now_ms: i64) -> SourceResult<TokenSet> {
    let body = encode_query(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", &client.redirect_uri),
        ("client_id", &client.client_id),
        ("code_verifier", &pkce.verifier),
    ]);
    let resp = transport.execute(&HttpRequest::post_form(&client.token_endpoint, body, timeout_ms, 512 * 1024)).map_err(oauth_transport_error)?;
    let mut tokens = parse_tokens(&resp, now_ms)?;
    if tokens.refresh_token.is_none() { tokens.refresh_token = None; }
    Ok(tokens)
}

pub fn refresh_tokens(client: &OAuthClientConfig, current: &TokenSet, transport: &dyn HttpTransport, timeout_ms: u64, now_ms: i64) -> SourceResult<TokenSet> {
    let Some(refresh) = current.refresh_token.as_deref().filter(|s| !s.is_empty()) else {
        return Err(SourceError::new("session_expired", "access token expired and no refresh token is available; sign in again", false));
    };
    let body = encode_query(&[("grant_type", "refresh_token"), ("refresh_token", refresh), ("client_id", &client.client_id)]);
    let resp = transport.execute(&HttpRequest::post_form(&client.token_endpoint, body, timeout_ms, 512 * 1024)).map_err(oauth_transport_error)?;
    let fresh = parse_tokens(&resp, now_ms)?;
    Ok(TokenSet {
        access_token: fresh.access_token,
        // Keep the previous refresh token if the server does not rotate it.
        refresh_token: fresh.refresh_token.or_else(|| current.refresh_token.clone()),
        expires_at_ms: fresh.expires_at_ms,
        token_type: fresh.token_type,
    })
}

/// Token endpoints signal rejected grants with HTTP 400/401/403; surface that as
/// an authentication failure rather than a generic upstream error.
fn oauth_transport_error(e: crate::http::HttpError) -> SourceError {
    if matches!(e.status, Some(400 | 401 | 403)) {
        SourceError::auth_failed("the authorization server rejected the grant; sign in again")
    } else {
        e.to_source_error()
    }
}

/// Ensure the token set is usable: refresh proactively when expired/stale.
/// Returns `true` when a refresh round-trip happened. Callers MUST persist the
/// possibly rotated token set back into the OS vault themselves.
pub fn ensure_fresh(tokens: &mut TokenSet, client: &OAuthClientConfig, transport: &dyn HttpTransport, timeout_ms: u64, now_ms: i64) -> SourceResult<bool> {
    let expiring = tokens.expires_at_ms.map(|e| now_ms.saturating_add(30_000) >= e).unwrap_or(false);
    if !expiring { return Ok(false); }
    if tokens.refresh_token.is_none() {
        return Err(SourceError::new("session_expired", "access token expired and no refresh token is available; sign in again", false));
    }
    if !tokens.needs_refresh(now_ms) { return Ok(false); }
    let fresh = refresh_tokens(client, tokens, transport, timeout_ms, now_ms)?;
    *tokens = fresh;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{HttpError, HttpResponse};
    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;

    struct Scripted { responses: Mutex<VecDeque<Result<HttpResponse, HttpError>>>, seen: Mutex<Vec<HttpRequest>> }
    impl Scripted { fn new(r: Vec<Result<HttpResponse, HttpError>>) -> Self { Self { responses: Mutex::new(r.into()), seen: Mutex::new(Vec::new()) } } }
    impl HttpTransport for Scripted {
        fn execute(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError> {
            self.seen.lock().unwrap().push(req.clone());
            self.responses.lock().unwrap().pop_front().expect("script exhausted")
        }
    }
    fn ok(json: &str) -> Result<HttpResponse, HttpError> { Ok(HttpResponse { status: 200, headers: HashMap::new(), body: json.as_bytes().to_vec(), final_url: "https://auth.example/token".into() }) }
    fn cfg() -> OAuthClientConfig { OAuthClientConfig { client_id: "cid".into(), authorization_endpoint: "https://auth.example/authorize".into(), token_endpoint: "https://auth.example/token".into(), redirect_uri: "http://127.0.0.1:9/cb".into(), scope: "basic".into() } }

    #[test]
    fn pkce_s256_matches_rfc7636_vector() {
        assert_eq!(challenge_for("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let p = generate_pkce();
        assert!(p.verifier.len() >= 43 && p.verifier.len() <= 128);
        assert_eq!(p.challenge, challenge_for(&p.verifier));
        assert!(!p.verifier.contains('=') && !p.challenge.contains('='));
        let u = authorization_url(&cfg(), "st", &p);
        assert!(u.contains("code_challenge_method=S256") && u.contains("state=st") && !u.contains(&p.verifier));
    }

    #[test]
    fn exchange_then_proactive_refresh_and_rotation() {
        let t = Scripted::new(vec![
            ok(r#"{"access_token":"AT1","refresh_token":"RT1","expires_in":3600,"token_type":"Bearer"}"#),
            ok(r#"{"access_token":"AT2","expires_in":3600}"#),
        ]);
        let c = cfg(); let p = generate_pkce();
        let mut tokens = exchange_code(&c, "code1", &p, &t, 5000, 1_000_000).unwrap();
        assert_eq!(tokens.expires_at_ms, Some(4_600_000));
        assert!(!ensure_fresh(&mut tokens, &c, &t, 5000, 2_000_000).unwrap());
        // Near expiry → refresh happens once and keeps old refresh token when not rotated.
        assert!(ensure_fresh(&mut tokens, &c, &t, 5000, 4_580_000).unwrap());
        assert_eq!(tokens.access_token, "AT2");
        assert_eq!(tokens.refresh_token.as_deref(), Some("RT1"));
        let seen = t.seen.lock().unwrap();
        let body = String::from_utf8(seen[1].body.clone().unwrap()).unwrap();
        assert!(body.contains("grant_type=refresh_token") && body.contains("refresh_token=RT1"));
    }

    #[test]
    fn refresh_failures_are_structured_and_not_retried_blindly() {
        let c = cfg();
        let mut exp = TokenSet { access_token: "old".into(), refresh_token: Some("rt".into()), expires_at_ms: Some(0), token_type: "Bearer".into() };
        let invalid = Scripted::new(vec![ok(r#"{"error":"invalid_grant"}"#)]);
        // 200 with no access_token is an upstream protocol anomaly, not a fake token.
        let e = ensure_fresh(&mut exp, &c, &invalid, 1000, 10).unwrap_err();
        assert_eq!(e.code, "upstream_error");
        let badauth = Scripted::new(vec![Err(HttpError::status(400, None, "bad"))]);
        let e = ensure_fresh(&mut exp, &c, &badauth, 1000, 10).unwrap_err();
        assert_eq!(e.code, "auth_failed");
        let limited = Scripted::new(vec![Err(HttpError::status(429, Some(3000), "slow"))]);
        let e = ensure_fresh(&mut exp, &c, &limited, 1000, 10).unwrap_err();
        assert_eq!(e.code, "rate_limited");
        assert_eq!(e.retry_after_ms, Some(3000));
        // No refresh token: honest session_expired, no network call.
        let mut none = TokenSet { access_token: "old".into(), refresh_token: None, expires_at_ms: Some(0), token_type: "Bearer".into() };
        let never = Scripted::new(vec![]);
        assert_eq!(ensure_fresh(&mut none, &c, &never, 1000, 10).unwrap_err().code, "session_expired");
    }
}
