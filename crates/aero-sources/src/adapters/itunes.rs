//! Apple iTunes Search API adapter (official public https://itunes.apple.com/search).
//! Anonymous search returns metadata, official artwork and official ~30 s AAC
//! previews (`previewUrl`). Full Apple Music tracks need MusicKit/OAuth and are
//! not available through this public API; capabilities state preview-only.

use serde_json::Value;

use super::{fetch_public_cover, validate_query, CallCtx, MusicSource, SessionInfo};
use crate::error::{SourceError, SourceResult};
use crate::http::encode_query;
use crate::model::*;
use crate::vault::SecretMaterial;

const BASE: &str = "https://itunes.apple.com";
const COVER_HOSTS: &[&str] = &["mzstatic.com"];
// Public Apple Search API storefront. US has the broadest preview availability.
const COUNTRY: &str = "US";
pub struct ITunesSource;

fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).map(str::to_string) }

fn parse_result(v: &Value, rank: u32) -> Option<RemoteTrack> {
    let native = match v.get("trackId") { Some(Value::Number(n)) => n.as_i64()?.to_string(), Some(Value::String(x)) if !x.is_empty() => x.clone(), _ => return None };
    if v.get("kind").and_then(|k| k.as_str()).map(|k| k != "song").unwrap_or(false) { return None; }
    let preview = s(v, "previewUrl").filter(|u| u.starts_with("https://"));
    let cover = s(v, "artworkUrl100").filter(|u| u.starts_with("https://")).map(|u| u.replace("100x100bb", "600x600bb"));
    let year = s(v, "releaseDate").and_then(|d| d.get(..4).and_then(|y| y.parse::<i32>().ok()));
    let explicit = v.get("trackExplicitness").and_then(|x| x.as_str()).map(|x| x == "explicit").or_else(|| v.get("collectionExplicitness").and_then(|x| x.as_str()).map(|x| x == "explicit"));
    Some(RemoteTrack {
        id: format!("it_{native}"),
        source_id: "itunes".into(),
        source_track_id: native,
        title: s(v, "trackName").unwrap_or_else(|| "Unknown title".into()),
        artists: vec![s(v, "artistName").unwrap_or_else(|| "Unknown artist".into())],
        album: s(v, "collectionName"),
        duration_ms: v.get("trackTimeMillis").and_then(|d| d.as_u64()),
        cover_ref: cover.clone(),
        cover_url: cover,
        stream_kind: "preview".into(),
        playable: preview.is_some(),
        format_hint: Some("m4a".into()),
        bitrate_kbps: None,
        year,
        genres: s(v, "primaryGenreName").into_iter().collect(),
        web_url: s(v, "trackViewUrl"),
        license: None,
        explicit,
        source_rank: rank,
    })
}

fn results(v: &Value) -> SourceResult<&Vec<Value>> {
    v.get("results").and_then(|r| r.as_array()).ok_or_else(|| SourceError::new("upstream_error", "unexpected iTunes Search API response", true))
}

impl MusicSource for ITunesSource {
    fn id(&self) -> &'static str { "itunes" }
    fn auth_mode(&self) -> AuthMode { AuthMode::None }
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: "itunes".into(), name: "iTunes Search / Apple 预览".into(), kind: "publicApi".into(),
            description: "Search the iTunes catalogue metadata and play Apple's official ~30 second AAC previews with official artwork.".into(),
            hosts: vec!["itunes.apple.com".into(), "audio-ssl.itunes.apple.com / mzstatic.com CDNs".into()],
            api_docs: "https://performance-partners.apple.com/search-api".into(), homepage: "https://music.apple.com".into(),
            requires_account: false, available: false, signed_in: false,
            capabilities: SourceCapabilities {
                auth: "none".into(), auth_kind: "none".into(), session_refresh: false,
                search: true, library_read: false, playlists_read: false, stream: true, stream_kind: "previewOnly".into(), max_stream_duration_ms: 30_000,
                cover: true, lyrics: false, formats: vec!["m4a".into()], max_results_per_request: 25,
                limitations: vec![
                    "Only Apple's official ~30 s AAC previews are playable; full Apple Music tracks require MusicKit entitlement and are not available.".into(),
                    "Storefront fixed to US for broad preview availability; catalogue differs by region.".into(),
                    "Previews are decodable AAC in MP4 (verified with the project's real decode probe), not DRM-protected full songs.".into(),
                ],
            },
            privacy: PrivacyInfo { outbound: vec!["search keywords typed by the user".into(), "track id for preview lookup".into(), "artwork URL fetch".into()], uploads_local_data: false },
        }
    }
    fn validate(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>) -> SourceResult<SessionInfo> {
        let v = ctx.get_json(&format!("{BASE}/search?{}", encode_query(&[("term", "music"), ("media", "music"), ("entity", "song"), ("limit", "1"), ("country", COUNTRY)])), 2 * 1024 * 1024)?;
        results(&v)?;
        Ok(SessionInfo { username: None, server_type: Some("itunes-search-api".into()), server_version: None, expires_at_ms: None, session_model: "anonymousPublicApi".into() })
    }
    fn search(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>, query: &str, limit: u32) -> SourceResult<Vec<RemoteTrack>> {
        let q = validate_query(query)?;
        let n = limit.clamp(1, 25);
        let url = format!("{BASE}/search?{}", encode_query(&[("term", q), ("media", "music"), ("entity", "song"), ("limit", &n.to_string()), ("country", COUNTRY)]));
        let v = ctx.get_json(&url, 4 * 1024 * 1024)?;
        let arr = results(&v)?;
        Ok(arr.iter().take(n as usize).filter_map(|x| parse_result(x, 0)).enumerate().map(|(i, mut t)| { t.source_rank = i as u32; t }).collect())
    }
    fn resolve_stream(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>, source_track_id: &str, _format_hint: Option<&str>) -> SourceResult<ResolvedStream> {
        if source_track_id.is_empty() || source_track_id.len() > 20 || !source_track_id.chars().all(|c| c.is_ascii_digit()) { return Err(SourceError::invalid("invalid iTunes track id")); }
        let url = format!("{BASE}/lookup?{}", encode_query(&[("id", source_track_id), ("entity", "song"), ("country", COUNTRY)]));
        let v = ctx.get_json(&url, 2 * 1024 * 1024)?;
        let arr = results(&v)?;
        let preview = arr.iter().find_map(|x| s(x, "previewUrl").filter(|u| u.starts_with("https://"))).ok_or_else(|| SourceError::new("no_stream", "iTunes returned no preview URL for this track", false))?;
        Ok(ResolvedStream { url: preview, kind: "preview".into(), expires_at_ms: Some(ctx.now_ms + 4 * 60 * 1000), format_hint: Some("m4a".into()), headers: Vec::new() })
    }
    fn fetch_cover(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>, cover_ref: &str) -> SourceResult<ResolvedCover> {
        fetch_public_cover(ctx, cover_ref, COVER_HOSTS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_preview_and_cover() {
        let v: Value = serde_json::from_str(r#"{"wrapperType":"track","kind":"song","trackId":697195462,"trackName":"One More Time","artistName":"Daft Punk","collectionName":"Discovery","artworkUrl100":"https://is1-ssl.mzstatic.com/image/thumb/x/100x100bb.jpg","previewUrl":"https://audio-ssl.itunes.apple.com/x.m4a","trackTimeMillis":320357,"primaryGenreName":"Electronic","releaseDate":"2001-03-07T08:00:00Z","trackExplicitness":"notExplicit"}"#).unwrap();
        let t = parse_result(&v, 0).unwrap();
        assert_eq!(t.id, "it_697195462"); assert_eq!(t.stream_kind, "preview"); assert!(t.playable); assert_eq!(t.year, Some(2001)); assert!(t.cover_url.unwrap().ends_with("600x600bb.jpg"));
        assert!(parse_result(&serde_json::json!({"wrapperType":"collection","collectionId":1,"artistName":"x"}), 0).is_none());
    }
}
