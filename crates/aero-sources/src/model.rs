//! Unified, frontend-facing online music domain model.

use serde::{Deserialize, Serialize};

/// Static + truthful capability declaration for one source adapter.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SourceCapabilities {
    /// `none` (anonymous public API) or `account` (user-authorized session).
    pub auth: String,
    /// `none` | `subsonicSaltedToken` | `oauth2Pkce`
    pub auth_kind: String,
    /// Whether credentials/session material can be refreshed automatically.
    pub session_refresh: bool,
    pub search: bool,
    /// User's own library (albums/tracks) on the source.
    pub library_read: bool,
    pub playlists_read: bool,
    /// Real audio bytes can be resolved for playback.
    pub stream: bool,
    /// `full` | `previewOnly` | `mixed`
    pub stream_kind: String,
    /// 0 means no fixed limit known.
    pub max_stream_duration_ms: u64,
    pub cover: bool,
    pub lyrics: bool,
    pub formats: Vec<String>,
    pub max_results_per_request: u32,
    /// Human-readable, honest limitations (shown in UI help / docs).
    pub limitations: Vec<String>,
}

/// Catalog entry returned by `sources.catalog`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceInfo {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub description: String,
    /// Base endpoint host(s) contacted for this source.
    pub hosts: Vec<String>,
    pub api_docs: String,
    pub homepage: String,
    pub requires_account: bool,
    /// Whether the source is usable right now (online enabled; account signed in if required).
    pub available: bool,
    /// True if an account is signed in and validated.
    pub signed_in: bool,
    pub capabilities: SourceCapabilities,
    pub privacy: PrivacyInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyInfo {
    /// What leaves the device when using this source (explainability).
    pub outbound: Vec<String>,
    /// Aero never uploads the local library or listening history.
    pub uploads_local_data: bool,
}

/// Non-secret account metadata persisted in SQLite. Secrets live only in the OS vault.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    pub account_id: String,
    pub source_id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_url: Option<String>,
    pub created_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_verified_at_ms: Option<i64>,
    /// `active` | `unverified` | `expired` | `error`
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_detail: Option<String>,
    #[serde(default)]
    pub active: bool,
}

/// Unified online track model. Every adapter maps its native payload into this.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTrack {
    /// Unified id `<prefix>_<opaque>`; stable for the same source item.
    pub id: String,
    pub source_id: String,
    /// Opaque native identifier used by the adapter to resolve the stream.
    pub source_track_id: String,
    pub title: String,
    pub artists: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Public official artwork URL (never contains credentials).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    /// Opaque reference passed back to `source.cover`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_ref: Option<String>,
    /// `full` | `preview`
    pub stream_kind: String,
    pub playable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit: Option<bool>,
    /// 0-based rank inside the source's own search response (for merged ordering).
    pub source_rank: u32,
}

impl RemoteTrack {
    /// Cross-source dedupe key: normalized title + primary artist.
    pub fn dedupe_key(&self) -> String {
        let norm = |s: &str| -> String {
            s.chars().flat_map(|c| c.to_lowercase()).filter(|c| c.is_alphanumeric()).collect()
        };
        let t = norm(&self.title);
        let a = self.artists.first().map(|s| norm(s)).unwrap_or_default();
        format!("{t}|{a}")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSearchResult {
    pub source_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    pub query: String,
    pub items: Vec<RemoteTrack>,
    pub total_returned: u32,
    pub took_ms: f64,
    pub from_cache: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_at_ms: Option<i64>,
}

/// How a source chooses to authenticate.
#[derive(Debug, Clone, PartialEq)]
pub enum AuthMode {
    /// Anonymous public official API. No user account needed.
    None,
    /// User's own account on a self-hosted/authorized server (Subsonic family).
    /// The adapter derives a short-lived salted token for every request.
    SaltedPassword,
}

/// A resolved, directly fetchable audio URL. Never serialized to clients/logs.
#[derive(Debug, Clone)]
pub struct ResolvedStream {
    pub url: String,
    /// `full` | `preview`
    pub kind: String,
    pub expires_at_ms: Option<i64>,
    pub format_hint: Option<String>,
    pub headers: Vec<(String, String)>,
}

/// Cover bytes fetched through an adapter (so authenticated URLs stay inside it).
#[derive(Debug, Clone)]
pub struct ResolvedCover {
    pub bytes: Vec<u8>,
    pub mime: String,
}

/// A normalised playlist / collection from a user's own source library.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceCollection {
    pub id: String,
    pub source_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    pub track_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tracks: Vec<RemoteTrack>,
}

/// Unified online lyrics model (LRCLIB).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlineLyrics {
    pub provider: String,
    pub found: bool,
    pub synced: bool,
    #[serde(default)]
    pub lines: Vec<OnlineLyricLine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain_lyrics: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_name: Option<String>,
    #[serde(default)]
    pub instrumental: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlineLyricLine {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<u64>,
    pub text: String,
}
