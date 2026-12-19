//! Internet Archive adapter (official public APIs: advancedsearch, metadata,
//! download, services/img). Anonymous. Items are uploaded by the public and may
//! be public-domain, Creative Commons, owned by the uploader or restricted;
//! Aero only streams what archive.org publicly serves and surfaces the item's
//! stated license URL when present. Metadata lookup fans out to a few items per
//! query so results are real playable audio files rather than opaque items.

use std::collections::HashSet;

use serde_json::Value;

use super::{fetch_public_cover, validate_query, CallCtx, MusicSource, SessionInfo};
use crate::error::{SourceError, SourceResult};
use crate::http::encode_query;
use crate::model::*;
use crate::vault::SecretMaterial;

const BASE: &str = "https://archive.org";
pub struct ArchiveSource;

fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).map(str::to_string) }

fn creator(v: &Value) -> Option<String> {
    match v.get("creator") {
        Some(Value::String(x)) if !x.trim().is_empty() => Some(x.trim().to_string()),
        Some(Value::Array(a)) => a.first().and_then(|x| x.as_str()).map(str::to_string),
        _ => None,
    }
}

fn parse_length(raw: &str) -> Option<u64> {
    let r = raw.trim();
    if r.is_empty() { return None; }
    if let Ok(secs) = r.parse::<f64>() { return Some((secs.max(0.0) * 1000.0) as u64); }
    let parts: Vec<&str> = r.split(':').collect();
    if parts.len() == 2 || parts.len() == 3 {
        let mut total = 0f64;
        for p in parts { total = total * 60.0 + p.parse::<f64>().ok()?; }
        return Some((total.max(0.0) * 1000.0) as u64);
    }
    None
}

fn format_rank(fmt: &str) -> Option<(u8, u32)> {
    // Higher preference first. MP3 is last-resort compatible; FLAC/Ogg are decoded too.
    let f = fmt.to_ascii_lowercase();
    if f.contains("vbr mp3") { Some((8, 0)) }
    else if f.contains("flac") { Some((7, 0)) }
    else if f.contains("mp3") { Some((6, f.chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse::<u32>().unwrap_or(128))) }
    else if f.contains("ogg vorbis") { Some((5, 0)) }
    else if f.contains("aac") || f.contains("m4a") { Some((4, 0)) }
    else { None }
}

fn is_audio_file(f: &Value) -> bool {
    let name = f.get("name").and_then(|x| x.as_str()).unwrap_or("");
    let lower = name.to_ascii_lowercase();
    let ext_ok = lower.ends_with(".mp3") || lower.ends_with(".ogg") || lower.ends_with(".flac") || lower.ends_with(".m4a") || lower.ends_with(".aac");
    if !ext_ok { return false; }
    let fmt = f.get("format").and_then(|x| x.as_str()).unwrap_or("");
    format_rank(fmt).is_some()
}

/// Convert archive metadata for one item into unified tracks (one per audio file).
pub fn tracks_from_metadata(identifier: &str, item_title: Option<&str>, metadata: &Value, max_tracks: usize) -> Vec<RemoteTrack> {
    let item_title = s(metadata, "title").or_else(|| item_title.map(str::to_string));
    let item_creator = creator(metadata);
    let license = s(metadata, "licenseurl");
    let year = s(metadata, "year").or_else(|| s(metadata, "date")).and_then(|y| y.get(..4).and_then(|x| x.parse::<i32>().ok()));
    let mut files: Vec<&Value> = metadata.get("files").and_then(|f| f.as_array()).map(|a| a.iter().filter(|f| is_audio_file(f)).collect()).unwrap_or_default();
    files.sort_by_key(|f| {
        let fmt = f.get("format").and_then(|x| x.as_str()).unwrap_or("");
        let (class, bitrate) = format_rank(fmt).unwrap_or((0, 0));
        // Higher class first; within mp3 family higher bitrate first.
        (std::cmp::Reverse(class), std::cmp::Reverse(bitrate))
    });
    let mut seen_names = HashSet::new();
    let mut out = Vec::new();
    for f in files {
        if out.len() >= max_tracks { break; }
        let Some(name) = s(f, "name") else { continue };
        if name.starts_with('.') || name.contains('/') || name.contains('\\') || name.contains("..") { continue; }
        if !seen_names.insert(name.clone()) { continue; }
        let fmt = s(f, "format").unwrap_or_default();
        let native = format!("{identifier}::{name}");
        let title = s(f, "title").or_else(|| s(f, "original").map(|o| o.trim_end_matches(".mp3").to_string())).or_else(|| item_title.clone()).unwrap_or_else(|| name.clone());
        let artist = s(f, "artist").or_else(|| s(f, "creator")).or_else(|| item_creator.clone()).unwrap_or_else(|| "Internet Archive contributor".into());
        let ext = name.rsplit('.').next().unwrap_or("mp3").to_ascii_lowercase();
        let bitrate = f.get("bitrate").and_then(|x| x.as_str().and_then(|s| s.trim().parse::<u32>().ok()).or_else(|| x.as_u64().map(|n| n as u32))).or_else(|| {
            let d: String = fmt.chars().filter(|c| c.is_ascii_digit()).collect();
            d.parse::<u32>().ok()
        });
        out.push(RemoteTrack {
            id: format!("ia_{native}"),
            source_id: "archive".into(),
            source_track_id: native,
            title,
            artists: vec![artist],
            album: item_title.clone(),
            duration_ms: s(f, "length").and_then(|l| parse_length(&l)),
            cover_url: Some(format!("{BASE}/services/img/{identifier}")),
            cover_ref: Some(format!("{BASE}/services/img/{identifier}")),
            stream_kind: "full".into(),
            playable: true,
            format_hint: Some(ext),
            bitrate_kbps: bitrate,
            year,
            genres: Vec::new(),
            web_url: Some(format!("{BASE}/details/{identifier}")),
            license: license.clone(),
            explicit: None,
            source_rank: out.len() as u32,
        });
    }
    out
}

impl MusicSource for ArchiveSource {
    fn id(&self) -> &'static str { "archive" }
    fn auth_mode(&self) -> AuthMode { AuthMode::None }
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: "archive".into(), name: "Internet Archive 音频".into(), kind: "publicApi".into(),
            description: "Search public audio items on the Internet Archive (music, live recordings, public-domain and Creative Commons audio) and stream their original audio files.".into(),
            hosts: vec!["archive.org".into(), "ia*.us.archive.org download nodes".into()],
            api_docs: "https://archive.org/developers/".into(), homepage: "https://archive.org/details/audio".into(),
            requires_account: false, available: false, signed_in: false,
            capabilities: SourceCapabilities {
                auth: "none".into(), auth_kind: "none".into(), session_refresh: false,
                search: true, library_read: false, playlists_read: false, stream: true, stream_kind: "full".into(), max_stream_duration_ms: 0,
                cover: true, lyrics: false, formats: vec!["mp3".into(), "ogg".into(), "flac".into(), "m4a".into(), "aac".into()], max_results_per_request: 10,
                limitations: vec![
                    "Content is community-uploaded: rights vary per item; Aero streams only items archive.org publicly serves and shows the stated license when present.".into(),
                    "Restricted/lending items may appear in search but fail to stream; the player reports the upstream error honestly.".into(),
                    "Returns actual audio files from the top matching items (metadata lookup per item), not every file in large collections.".into(),
                ],
            },
            privacy: PrivacyInfo { outbound: vec!["search keywords typed by the user".into(), "item identifier for metadata/file listing".into(), "selected audio file download".into()], uploads_local_data: false },
        }
    }
    fn validate(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>) -> SourceResult<SessionInfo> {
        let url = format!("{BASE}/advancedsearch.php?{}", encode_query(&[("q", "mediatype:audio"), ("rows", "1"), ("output", "json"), ("fl[]", "identifier")]));
        let v = ctx.get_json(&url, 2 * 1024 * 1024)?;
        if v.pointer("/response/docs").and_then(|d| d.as_array()).is_none() { return Err(SourceError::new("upstream_error", "unexpected Internet Archive search response", true)); }
        Ok(SessionInfo { username: None, server_type: Some("internet-archive".into()), server_version: None, expires_at_ms: None, session_model: "anonymousPublicApi".into() })
    }
    fn search(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>, query: &str, limit: u32) -> SourceResult<Vec<RemoteTrack>> {
        let q = validate_query(query)?;
        let want = limit.clamp(1, 10) as usize;
        // Fetch a few extra items because some may have no public audio files.
        let rows = (want * 2).clamp(4, 20).min(20);
        let lucene = format!("({q}) AND mediatype:audio");
        let url = format!("{BASE}/advancedsearch.php?{}", encode_query(&[
            ("q", &lucene), ("fl[]", "identifier"), ("fl[]", "title"), ("fl[]", "creator"), ("fl[]", "year"), ("fl[]", "licenseurl"),
            ("sort[]", "downloads desc"), ("rows", &rows.to_string()), ("page", "1"), ("output", "json"),
        ]));
        let v = ctx.get_json(&url, 4 * 1024 * 1024)?;
        let docs = v.pointer("/response/docs").and_then(|d| d.as_array()).cloned().ok_or_else(|| SourceError::new("upstream_error", "unexpected Internet Archive search response", true))?;
        let mut out: Vec<RemoteTrack> = Vec::new();
        let mut last_err: Option<SourceError> = None;
        for d in docs {
            if out.len() >= want { break; }
            ctx.check_cancel()?;
            let Some(identifier) = s(&d, "identifier") else { continue };
            if !identifier.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) { continue; }
            let meta_url = format!("{BASE}/metadata/{identifier}");
            match ctx.get_json(&meta_url, 6 * 1024 * 1024) {
                Ok(meta) => {
                    let title = s(&d, "title");
                    let remaining = want - out.len();
                    let before = out.len();
                    let mut tracks = tracks_from_metadata(&identifier, title.as_deref(), &meta, remaining.min(2));
                    out.append(&mut tracks);
                    let _ = before;
                }
                Err(e) => { last_err = Some(e); }
            }
        }
        if out.is_empty() {
            if let Some(e) = last_err { return Err(e); }
            return Err(SourceError::not_found("no publicly streamable audio files matched this Internet Archive query"));
        }
        for (i, t) in out.iter_mut().enumerate() { t.source_rank = i as u32; }
        Ok(out)
    }
    fn resolve_stream(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>, source_track_id: &str, _format_hint: Option<&str>) -> SourceResult<ResolvedStream> {
        let (identifier, file) = source_track_id.split_once("::").ok_or_else(|| SourceError::invalid("invalid Internet Archive track id"))?;
        if identifier.is_empty() || identifier.len() > 160 || !identifier.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) { return Err(SourceError::invalid("invalid Internet Archive item identifier")); }
        if file.is_empty() || file.contains('/') || file.contains('\\') || file.contains("..") { return Err(SourceError::invalid("invalid Internet Archive file name")); }
        let mut encoded = String::new();
        for b in file.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { encoded.push(b as char); } else { encoded.push_str(&format!("%{b:02X}")); }
        }
        Ok(ResolvedStream { url: format!("{BASE}/download/{identifier}/{encoded}"), kind: "full".into(), expires_at_ms: Some(ctx.now_ms + 10 * 60 * 1000), format_hint: None, headers: Vec::new() })
    }
    fn fetch_cover(&self, ctx: &CallCtx, _secret: Option<&SecretMaterial>, cover_ref: &str) -> SourceResult<ResolvedCover> {
        fetch_public_cover(ctx, cover_ref, &["archive.org"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn length_parser_handles_seconds_and_clock_forms() {
        assert_eq!(parse_length("593.86"), Some(593860));
        assert_eq!(parse_length("3:45"), Some(225000));
        assert_eq!(parse_length("1:02:03"), Some(3723000));
        assert_eq!(parse_length(""), None);
    }
    #[test]
    fn selects_real_audio_files_not_metadata_sidecars() {
        let meta = serde_json::json!({"title":"Live Show","creator":["Someone"],"licenseurl":"https://creativecommons.org/licenses/by/4.0/","files":[
            {"name":"track.flac","format":"Flac","length":"240.5","title":"Opener"},
            {"name":"track_vbr.mp3","format":"VBR MP3","length":"241.02","title":"Opener","bitrate":"192"},
            {"name":"track_64kb.mp3","format":"64Kbps MP3","length":"241.0"},
            {"name":"__ia_thumb.jpg","format":"JPEG"},
            {"name":"track_spectrogram.png","format":"PNG"}
        ]});
        let tracks = tracks_from_metadata("show-1", None, &meta, 2);
        assert_eq!(tracks.len(), 2);
        // Preference: VBR MP3 first (smaller, universally decodable), then lossless FLAC;
        // low-bitrate MP3 derivatives and non-audio sidecars are excluded within the limit.
        assert_eq!(tracks[0].id, "ia_show-1::track_vbr.mp3");
        assert_eq!(tracks[0].duration_ms, Some(241020));
        assert_eq!(tracks[0].bitrate_kbps, Some(192));
        assert_eq!(tracks[1].id, "ia_show-1::track.flac");
        assert_eq!(tracks[1].duration_ms, Some(240500));
        assert!(tracks[0].license.as_deref().unwrap().contains("creativecommons"));
        assert!(tracks.iter().all(|t| t.playable));
    }
}
