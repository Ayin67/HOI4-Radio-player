//! Source adapter trait and shared call context.

pub mod archive;
pub mod audius;
pub mod deezer;
pub mod itunes;
pub mod navidrome;

use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::{SourceError, SourceResult};
use crate::http::{HttpRequest, HttpResponse, HttpTransport};
use crate::model::*;

/// Per-call context: transport, overall request timeout budget, cancel flag, clock.
pub struct CallCtx<'a> {
    pub transport: &'a dyn HttpTransport,
    pub timeout_ms: u64,
    pub cancel: &'a AtomicBool,
    pub now_ms: i64,
}

impl<'a> CallCtx<'a> {
    pub fn check_cancel(&self) -> SourceResult<()> {
        if self.cancel.load(Ordering::Relaxed) { Err(SourceError::cancelled()) } else { Ok(()) }
    }
    pub fn get(&self, url: &str, max_bytes: usize) -> SourceResult<HttpResponse> {
        self.check_cancel()?;
        let r = self.transport.execute(&HttpRequest::get(url, self.timeout_ms, max_bytes)).map_err(|e| e.to_source_error());
        self.check_cancel()?;
        let r = r?;
        if !(200..300).contains(&r.status) {
            let retry = r.header("retry-after").and_then(|s| s.trim().parse::<u64>().ok()).map(|s| s.saturating_mul(1000));
            return Err(if r.status == 429 { SourceError::rate_limited(retry) } else { SourceError::upstream(r.status, format!("upstream returned HTTP {}", r.status)) });
        }
        Ok(r)
    }
    pub fn get_json(&self, url: &str, max_bytes: usize) -> SourceResult<serde_json::Value> {
        let r = self.get(url, max_bytes)?;
        r.json()
    }
}

/// A source adapter. Implementations must be pure with respect to process state:
/// all credentials are passed in per call from the vault.
pub trait MusicSource: Send + Sync {
    fn id(&self) -> &'static str;
    /// Static truthful catalog entry (availability/signed-in fields are filled by the hub).
    fn info(&self) -> SourceInfo;
    fn auth_mode(&self) -> AuthMode;
    /// Validate the current credential/session against the real upstream. Returns display info.
    fn validate(&self, ctx: &CallCtx, secret: Option<&crate::vault::SecretMaterial>) -> SourceResult<SessionInfo>;
    /// Real online search mapped into the unified model.
    fn search(&self, ctx: &CallCtx, secret: Option<&crate::vault::SecretMaterial>, query: &str, limit: u32) -> SourceResult<Vec<RemoteTrack>>;
    /// Resolve a directly fetchable audio URL for a native track id.
    fn resolve_stream(&self, ctx: &CallCtx, secret: Option<&crate::vault::SecretMaterial>, source_track_id: &str, format_hint: Option<&str>) -> SourceResult<ResolvedStream>;
    /// Fetch artwork bytes. `cover_ref` is an opaque reference previously emitted in `RemoteTrack.coverRef`.
    fn fetch_cover(&self, ctx: &CallCtx, secret: Option<&crate::vault::SecretMaterial>, cover_ref: &str) -> SourceResult<ResolvedCover> {
        let _ = (ctx, secret, cover_ref);
        Err(SourceError::unsupported(format!("source `{}` does not provide cover art", self.id())))
    }
    /// Read the signed-in user's own playlists (`kind = "playlists"`) or albums (`kind = "albums"`).
    fn library_collections(&self, ctx: &CallCtx, secret: Option<&crate::vault::SecretMaterial>, kind: &str, limit: u32) -> SourceResult<Vec<SourceCollection>> {
        let _ = (ctx, secret, kind, limit);
        Err(SourceError::unsupported(format!("source `{}` does not expose a user library without OAuth registration", self.id())))
    }
    /// Read tracks inside one collection previously returned by `library_collections`.
    fn library_collection_tracks(&self, ctx: &CallCtx, secret: Option<&crate::vault::SecretMaterial>, kind: &str, collection_id: &str) -> SourceResult<SourceCollection> {
        let _ = (ctx, secret, kind, collection_id);
        Err(SourceError::unsupported(format!("source `{}` does not expose collection tracks", self.id())))
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    /// `perRequestSaltedToken` etc.
    pub session_model: String,
}

pub fn require_secret<'a>(secret: Option<&'a crate::vault::SecretMaterial>, source: &str) -> SourceResult<&'a crate::vault::SecretMaterial> {
    secret.ok_or_else(|| SourceError::auth_required(source))
}

/// Fetch a public artwork URL with basic SSRF hygiene (https only, allowed host suffixes).
pub fn fetch_public_cover(ctx: &CallCtx, url: &str, allowed_suffixes: &[&str]) -> SourceResult<ResolvedCover> {
    let parsed = url::Url::parse(url).map_err(|_| SourceError::invalid("invalid artwork URL"))?;
    if parsed.scheme() != "https" { return Err(SourceError::invalid("artwork URL must be https")); }
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if host.is_empty() || host == "localhost" || host.ends_with(".local") || host.parse::<std::net::IpAddr>().is_ok() { return Err(SourceError::invalid("artwork host is not allowed")); }
    if !allowed_suffixes.iter().any(|s| host == *s || host.ends_with(&format!(".{s}"))) { return Err(SourceError::invalid("artwork host is not an official CDN for this source")); }
    let r = ctx.get(url, 8 * 1024 * 1024)?;
    let mime = r.header("content-type").unwrap_or("image/jpeg").split(';').next().unwrap_or("image/jpeg").trim().to_string();
    if r.body.is_empty() || !(mime.starts_with("image/") || mime == "application/octet-stream") { return Err(SourceError::new("upstream_error", "artwork response is not an image", false)); }
    Ok(ResolvedCover { bytes: r.body, mime: if mime == "application/octet-stream" { "image/jpeg".into() } else { mime } })
}

pub fn validate_query(query: &str) -> SourceResult<&str> {
    let q = query.trim();
    if q.is_empty() { return Err(SourceError::invalid("search query must not be empty")); }
    if q.chars().count() > 200 { return Err(SourceError::invalid("search query is too long (max 200 characters)")); }
    Ok(q)
}

pub fn prefix_id(prefix: &str, native: &str) -> String { format!("{prefix}_{native}") }
