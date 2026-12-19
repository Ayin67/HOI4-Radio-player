//! Deezer public API adapter (official https://api.deezer.com, no key required
//! for public catalogue search). Anonymous users can only receive official
//! ~30 s previews; full-track playback and user library require OAuth with a
//! registered application, which is NOT enabled this round. Capabilities say so.

use serde_json::Value;

use super::{fetch_public_cover, validate_query, CallCtx, MusicSource, SessionInfo};
use crate::error::{SourceError, SourceResult};
use crate::http::encode_query;
use crate::model::*;
use crate::vault::SecretMaterial;

const BASE: &str = "https://api.deezer.com";
const COVER_HOSTS: &[&str] = &["dzcdn.net", "deezer.com"];
pub struct DeezerSource;

fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).map(str::to_string) }

fn check_api_error(v: &Value) -> SourceResult<()> {
    if let Some(err) = v.get("error") {
        let code = err.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
        let msg = err.get("message").and_then(|m| m.as_str()).unwrap_or("Deezer API error");
        return Err(match code {
            4 => SourceError::rate_limited(None),
            800 => SourceError::new("rate_limited", "Deezer quota exceeded for this request", true),
            _ => SourceError::new("upstream_error", format!("Deezer API error {code}: {msg}"), code == 4 || code == 800),
        });
    }
    Ok(())
}

fn parse_track(v: &Value, rank: u32) -> Option<RemoteTrack> {
    let native = v.get("id")?.as_i64()?.to_string();
    let preview = s(v, "preview").filter(|u| u.starts_with("https://"));
    let album = v.get("album");
    let cover = album.and_then(|a| s(a, "cover_xl").or_else(|| s(a, "cover_big")).or_else(|| s(a, "cover_medium"))).filter(|u| u.starts_with("https://"));
    let readable = v.get("readable").and_then(|x| x.as_bool()).unwrap_or(true);
    Some(RemoteTrack {
        id: format!("dz_{native}"),
        source_id: "deezer".into(),
        source_track_id: native,
        title: s(v, "title").or_else(|| s(v, "title_short")).unwrap_or_else(|| "Unknown title".into()),
        artists: vec![v.get("artist").and_then(|a| s(a, "name")).unwrap_or_else(|| "Unknown artist".into())],
        album: album.and_then(|a| s(a, "title")),
        duration_ms: v.get("duration").and_then(|d| d.as_u64()).map(|x| x.saturating_mul(1000)),
        cover_ref: cover.clone(),
        cover_url: cover,
        stream_kind: "preview".into(),
        playable: readable && preview.is_some(),
        format_hint: Some("mp3".into()),
        bitrate_kbps: None,
        year: None,
        genres: Vec::new(),
        web_url: s(v, "link"),
        license: None,
        explicit: s(v, "explicit_lyrics").map(|x| x == "true").or_else(|| v.get("explicit_lyrics").and_then(|x| x.as_bool())),
        source_rank: rank,
    })
}

impl MusicSource for DeezerSource {
    fn id(&self) -> &'static str { "deezer" }
    fn auth_mode(&self) -> AuthMode { AuthMode::None }
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: "deezer".into(), name: "Deezer".into(), kind: "publicApi".into(),
            description: "Search the public Deezer catalogue and play the official ~30 second previews returned by Deezer's public API.".into(),
            hosts: vec!["api.deezer.com".into(), "cdnt-preview.dzcdn.net".into(), "e-cdns-images.dzcdn.net".into()],
            api_docs: "https://developers.deezer.com/api".into(), homepage: "https://www.deezer.com".into(),
            requires_account: false, available: false, signed_in: false,
            capabilities: SourceCapabilities {
                auth: "none".into(), auth_kind: "none".into(), session_refresh: false,
                search: true, library_read: false, playlists_read: false, stream: true, stream_kind: "previewOnly".into(), max_stream_duration_ms: 30_000,
                cover: true, lyrics: false, formats: vec!["mp3".into()], max_results_per_request: 25,
                limitations: vec![
                    "Anonymous public API: only official ~30 s previews are playable, never the full track.".into(),
                    "Full-length streaming and a user's own playlists require Deezer OAuth with a registered app id; not enabled (no app credentials available).".into(),
                    "Previews depend on Deezer catalogue availability/region and may be absent for some results (shown as non-playable).".into(),
                ],
            },
            privacy: PrivacyInfo { outbound: vec!["search keywords typed by the user".into(), "track id for preview lookup".into(), "artwork URL fetch".into()], uploads_local_data: false },
        }
    }
    fn validate(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>) -> SourceResult<SessionInfo> {
        let v = ctx.get_json(&format!("{BASE}/search?{}", encode_query(&[("q", "music"), ("limit", "1")])), 2 * 1024 * 1024)?;
        check_api_error(&v)?;
        if v.get("data").and_then(|d| d.as_array()).is_none() { return Err(SourceError::new("upstream_error", "unexpected Deezer API response", true)); }
        Ok(SessionInfo { username: None, server_type: Some("deezer-public-api".into()), server_version: None, expires_at_ms: None, session_model: "anonymousPublicApi".into() })
    }
    fn search(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>, query: &str, limit: u32) -> SourceResult<Vec<RemoteTrack>> {
        let q = validate_query(query)?;
        let n = limit.clamp(1, 25);
        let v = ctx.get_json(&format!("{BASE}/search?{}", encode_query(&[("q", q), ("limit", &n.to_string())])), 4 * 1024 * 1024)?;
        check_api_error(&v)?;
        let arr = v.get("data").and_then(|d| d.as_array()).ok_or_else(|| SourceError::new("upstream_error", "unexpected Deezer search response", true))?;
        Ok(arr.iter().take(n as usize).enumerate().filter_map(|(i, x)| parse_track(x, i as u32)).collect())
    }
    fn resolve_stream(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>, source_track_id: &str, _format_hint: Option<&str>) -> SourceResult<ResolvedStream> {
        if source_track_id.is_empty() || source_track_id.len() > 20 || !source_track_id.chars().all(|c| c.is_ascii_digit()) { return Err(SourceError::invalid("invalid Deezer track id")); }
        // Always ask the API for the current preview URL: these URLs are signed and can expire.
        let v = ctx.get_json(&format!("{BASE}/track/{source_track_id}"), 2 * 1024 * 1024)?;
        check_api_error(&v)?;
        if v.get("readable").and_then(|x| x.as_bool()) == Some(false) { return Err(SourceError::new("no_stream", "Deezer marks this track as not readable in your region", false)); }
        let url = s(&v, "preview").filter(|u| u.starts_with("https://")).ok_or_else(|| SourceError::new("no_stream", "Deezer did not return a preview URL for this track", false))?;
        Ok(ResolvedStream { url, kind: "preview".into(), expires_at_ms: Some(ctx.now_ms + 4 * 60 * 1000), format_hint: Some("mp3".into()), headers: Vec::new() })
    }
    fn fetch_cover(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>, cover_ref: &str) -> SourceResult<ResolvedCover> {
        fetch_public_cover(ctx, cover_ref, COVER_HOSTS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_preview_track_honestly() {
        let v: Value = serde_json::from_str(r#"{"id":67238732,"readable":true,"title":"Instant Crush","duration":337,"preview":"https://cdnt-preview.dzcdn.net/api/1/x.mp3","artist":{"name":"Daft Punk"},"album":{"title":"Random Access Memories","cover_xl":"https://e-cdns-images.dzcdn.net/x.jpg"},"explicit_lyrics":false}"#).unwrap();
        let t = parse_track(&v, 0).unwrap();
        assert_eq!(t.id, "dz_67238732"); assert_eq!(t.stream_kind, "preview"); assert!(t.playable); assert_eq!(t.duration_ms, Some(337000));
        let mut no = v.clone(); no["readable"] = Value::Bool(false); assert!(!parse_track(&no, 0).unwrap().playable);
        let e = parse_track(&serde_json::json!({"id":1,"title":"x","duration":1,"preview":""}), 0).unwrap(); assert!(!e.playable);
    }
    #[test]
    fn quota_error_is_rate_limited() {
        let e = check_api_error(&serde_json::json!({"error":{"code":4,"message":"Quota limit exceeded"}})).unwrap_err();
        assert_eq!(e.code, "rate_limited");
    }
}
