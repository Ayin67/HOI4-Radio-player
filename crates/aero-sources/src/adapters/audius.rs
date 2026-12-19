//! Audius public API adapter (https://api.audius.co/v1, official public API).
//! Anonymous: no login is required for public track search/stream. Full tracks
//! are streamed from Audius' own content nodes; availability depends on the
//! creator's upload and the network. No OAuth-protected private library access.

use serde_json::Value;

use super::{validate_query, CallCtx, MusicSource, SessionInfo};
use crate::error::{SourceError, SourceResult};
use crate::http::encode_query;
use crate::model::*;
use crate::vault::SecretMaterial;

const BASE: &str = "https://api.audius.co/v1";
pub struct AudiusSource;

fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).map(str::to_string) }

fn artwork(v: &Value) -> Option<String> {
    let a = v.get("artwork")?;
    for key in ["1000x1000", "480x480", "640x480", "150x150"] {
        if let Some(u) = a.get(key).and_then(|x| x.as_str()).filter(|u| u.starts_with("https://")) { return Some(u.to_string()); }
    }
    None
}

fn parse_track(v: &Value, rank: u32) -> Option<RemoteTrack> {
    let native = s(v, "id")?;
    let title = s(v, "title").unwrap_or_else(|| "Unknown title".into());
    let artist = v.get("user").and_then(|u| s(u, "name").or_else(|| s(u, "handle"))).unwrap_or_else(|| "Unknown artist".into());
    let duration_ms = v.get("duration").and_then(|d| d.as_u64().or_else(|| d.as_f64().map(|f| f as u64))).map(|x| x.saturating_mul(1000));
    let permalink = s(v, "permalink").map(|p| if p.starts_with("http") { p } else if p.starts_with('/') { format!("https://audius.co{p}") } else { format!("https://audius.co/{p}") });
    let cover = artwork(v);
    let streamable = v.get("is_streamable").and_then(|x| x.as_bool()).unwrap_or(true)
        && v.get("is_delete").and_then(|x| x.as_bool()).map(|d| !d).unwrap_or(true)
        && !v.get("is_unlisted").and_then(|x| x.as_bool()).unwrap_or(false);
    let fmt = v.get("orig_filename").and_then(|x| x.as_str()).and_then(|f| f.rsplit('.').next()).filter(|e| e.len() <= 4).map(|e| e.to_ascii_lowercase());
    Some(RemoteTrack {
        id: format!("aud_{native}"),
        source_id: "audius".into(),
        source_track_id: native,
        title,
        artists: vec![artist],
        album: None,
        duration_ms,
        cover_ref: cover.clone(),
        cover_url: cover,
        stream_kind: "full".into(),
        playable: streamable,
        format_hint: fmt,
        bitrate_kbps: None,
        year: None,
        genres: s(v, "genre").into_iter().collect(),
        web_url: permalink,
        license: None,
        explicit: v.get("is_explicit").and_then(|x| x.as_bool()).or_else(|| v.get("is_scheduled_release").map(|_| false)),
        source_rank: rank,
    })
}

impl MusicSource for AudiusSource {
    fn id(&self) -> &'static str { "audius" }
    fn auth_mode(&self) -> AuthMode { AuthMode::None }
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: "audius".into(), name: "Audius".into(), kind: "publicApi".into(),
            description: "Search and stream public tracks from Audius' official public API. Anonymous access only; no account sign-in.".into(),
            hosts: vec!["api.audius.co".into(), "creator content nodes (redirected by Audius)".into()],
            api_docs: "https://docs.audius.org/api".into(), homepage: "https://audius.co".into(),
            requires_account: false, available: false, signed_in: false,
            capabilities: SourceCapabilities {
                auth: "none".into(), auth_kind: "none".into(), session_refresh: false,
                search: true, library_read: false, playlists_read: false, stream: true, stream_kind: "full".into(), max_stream_duration_ms: 0,
                cover: true, lyrics: false, formats: vec!["mp3".into(), "wav".into(), "flac".into(), "ogg".into()], max_results_per_request: 20,
                limitations: vec![
                    "Anonymous public API only: no OAuth app is registered, so private account library/playlists are not available.".into(),
                    "Audius is creator-uploaded content; catalogue and stream availability are controlled by Audius and artists.".into(),
                    "Streams redirect to Audius content nodes; if a node fails the player reports an upstream error and can retry.".into(),
                ],
            },
            privacy: PrivacyInfo { outbound: vec!["search keywords typed by the user".into(), "track id requested for playback".into()], uploads_local_data: false },
        }
    }
    fn validate(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>) -> SourceResult<SessionInfo> {
        let url = format!("{BASE}/tracks/search?{}", encode_query(&[("query", "music"), ("limit", "1"), ("app_name", "AeroMusic")]));
        let v = ctx.get_json(&url, 2 * 1024 * 1024)?;
        if v.get("data").and_then(|d| d.as_array()).is_none() { return Err(SourceError::new("upstream_error", "unexpected Audius API response", true)); }
        Ok(SessionInfo { username: None, server_type: Some("audius-public-api".into()), server_version: None, expires_at_ms: None, session_model: "anonymousPublicApi".into() })
    }
    fn search(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>, query: &str, limit: u32) -> SourceResult<Vec<RemoteTrack>> {
        let q = validate_query(query)?;
        let n = limit.clamp(1, 20);
        let url = format!("{BASE}/tracks/search?{}", encode_query(&[("query", q), ("limit", &n.to_string()), ("app_name", "AeroMusic")]));
        let v = ctx.get_json(&url, 4 * 1024 * 1024)?;
        let arr = v.get("data").and_then(|d| d.as_array()).ok_or_else(|| SourceError::new("upstream_error", "unexpected Audius search response", true))?;
        Ok(arr.iter().take(n as usize).enumerate().filter_map(|(i, x)| parse_track(x, i as u32)).collect())
    }
    fn resolve_stream(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>, source_track_id: &str, _format_hint: Option<&str>) -> SourceResult<ResolvedStream> {
        if source_track_id.is_empty() || source_track_id.len() > 32 || !source_track_id.chars().all(|c| c.is_ascii_alphanumeric()) { return Err(SourceError::invalid("invalid Audius track id")); }
        let url = format!("{BASE}/tracks/{source_track_id}/stream?app_name=AeroMusic");
        Ok(ResolvedStream { url, kind: "full".into(), expires_at_ms: Some(ctx.now_ms + 5 * 60 * 1000), format_hint: None, headers: Vec::new() })
    }
    fn fetch_cover(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>, cover_ref: &str) -> SourceResult<ResolvedCover> {
        // Audius artwork is served from several official/creator CDN hosts; the
        // reference must be an https URL that appeared in an Audius search response.
        let parsed = url::Url::parse(cover_ref).map_err(|_| SourceError::invalid("invalid artwork reference"))?;
        if parsed.scheme() != "https" || parsed.host_str().is_none() { return Err(SourceError::invalid("artwork reference must be an https URL")); }
        let r = ctx.get(cover_ref, 8 * 1024 * 1024)?;
        let mime = r.header("content-type").unwrap_or("image/jpeg").split(';').next().unwrap_or("image/jpeg").trim().to_string();
        if !mime.starts_with("image/") || r.body.is_empty() { return Err(SourceError::new("upstream_error", "artwork response is not an image", false)); }
        Ok(ResolvedCover { bytes: r.body, mime })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_public_track() {
        let v: Value = serde_json::from_str(r#"{"id":"80mlZM9","title":"Track","duration":243,"genre":"Electronic","permalink":"/artist/track","artwork":{"150x150":"https://cdn.example/a.jpg","480x480":"https://cdn.example/b.jpg"},"user":{"name":"Artist"},"is_streamable":true}"#).unwrap();
        let t = parse_track(&v, 3).unwrap();
        assert_eq!(t.id, "aud_80mlZM9"); assert_eq!(t.artists, vec!["Artist"]); assert_eq!(t.duration_ms, Some(243000)); assert_eq!(t.source_rank, 3); assert!(t.playable);
        assert_eq!(t.cover_url.as_deref(), Some("https://cdn.example/b.jpg")); assert_eq!(t.web_url.as_deref(), Some("https://audius.co/artist/track"));
    }
}
