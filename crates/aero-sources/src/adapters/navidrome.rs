//! Navidrome / OpenSubsonic adapter (official Subsonic REST API 1.16.1).
//!
//! Compliance: the user authorises this client against their own server (or a
//! server whose public demo account was published for trying the API). We only
//! call documented read endpoints (`ping`, `search3`, `getPlaylists`,
//! `getPlaylist`, `getAlbumList2`, `getAlbum`, `stream`, `getCoverArt`) and
//! derive the documented salted MD5 token per request. The plaintext password
//! never leaves the OS credential vault and is never embedded in URLs; the
//! derived `t`/`s` values stay in memory for the single request and are never
//! logged or emitted.

use md5::{Digest, Md5};
use rand::RngCore;
use serde_json::Value;

use super::{require_secret, validate_query, CallCtx, MusicSource, SessionInfo};
use crate::error::{SourceError, SourceResult};
use crate::http::{encode_query, join_url};
use crate::model::*;
use crate::vault::SecretMaterial;

const API_VERSION: &str = "1.16.1";
const CLIENT: &str = "AeroMusic";

pub struct NavidromeSource;

pub fn normalize_server_url(raw: &str) -> SourceResult<String> {
    let mut u = url::Url::parse(raw.trim()).map_err(|_| SourceError::invalid("serverUrl must be a valid URL such as https://music.example.com"))?;
    if !u.username().is_empty() || u.password().is_some() { return Err(SourceError::invalid("serverUrl must not contain credentials")); }
    if u.query().is_some() || u.fragment().is_some() { return Err(SourceError::invalid("serverUrl must not contain a query string or fragment")); }
    let host = u.host_str().ok_or_else(|| SourceError::invalid("serverUrl has no host"))?.to_ascii_lowercase();
    let loopback = host == "localhost" || host == "127.0.0.1" || host == "::1";
    match u.scheme() {
        "https" => {}
        "http" if loopback => {}
        "http" => return Err(SourceError::invalid("serverUrl must use https (plain http is allowed only for loopback self-hosted servers)")),
        _ => return Err(SourceError::invalid("serverUrl must use https")),
    }
    let path = u.path().trim_end_matches('/').trim_end_matches("/rest").trim_end_matches('/').to_string();
    u.set_path(if path.is_empty() { "/" } else { &path });
    u.set_query(None);
    u.set_fragment(None);
    Ok(u.to_string().trim_end_matches('/').to_string())
}

fn random_salt() -> String {
    let mut b = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

/// Documented Subsonic token derivation: `t = md5(password + salt)`, lowercase hex.
fn auth_pairs(user: &str, password: &str, salt: &str) -> Vec<(String, String)> {
    let mut h = Md5::new();
    h.update(password.as_bytes());
    h.update(salt.as_bytes());
    let token = hex::encode(h.finalize());
    vec![
        ("u".into(), user.to_string()),
        ("t".into(), token),
        ("s".into(), salt.to_string()),
        ("v".into(), API_VERSION.to_string()),
        ("c".into(), CLIENT.to_string()),
        ("f".into(), "json".into()),
    ]
}

fn build_url(base: &str, endpoint: &str, extra: &[(String, String)], auth: &[(String, String)]) -> String {
    let mut all: Vec<(&str, &str)> = Vec::new();
    for (k, v) in extra { all.push((k.as_str(), v.as_str())); }
    for (k, v) in auth { all.push((k.as_str(), v.as_str())); }
    format!("{}?{}", join_url(base, &format!("rest/{endpoint}")), encode_query(&all))
}

fn creds<'a>(secret: Option<&'a SecretMaterial>) -> SourceResult<(&'a str, &'a str, &'a str)> {
    match require_secret(secret, "navidrome")? {
        SecretMaterial::ServerPassword { username, server_url, password, .. } => Ok((username, server_url, password)),
        _ => Err(SourceError::auth_failed("stored credential type is not valid for a Navidrome server account")),
    }
}

fn subsonic_error(v: &Value, during_login: bool) -> Option<SourceError> {
    let resp = v.get("subsonic-response")?;
    if resp.get("status").and_then(|s| s.as_str()) == Some("ok") { return None; }
    let err = resp.get("error");
    let code = err.and_then(|e| e.get("code")).and_then(|c| c.as_i64()).unwrap_or(0);
    let msg = err.and_then(|e| e.get("message")).and_then(|m| m.as_str()).unwrap_or("the server rejected the request");
    Some(match code {
        40 | 41 => {
            if during_login { SourceError::auth_failed("the server rejected the username or password") }
            else { SourceError::new("session_expired", "the server no longer accepts this account session; sign in again", false) }
        }
        50 => SourceError::new("forbidden", "this account is not authorised for the requested operation", false),
        60 => SourceError::new("forbidden", "the server's trial period has ended", false),
        70 => SourceError::not_found("the requested item was not found on the server"),
        20 | 30 => SourceError::new("upstream_error", format!("server reported protocol incompatibility (code {code}: {msg})"), false),
        _ => SourceError::new("upstream_error", format!("server returned Subsonic error {code}: {msg}"), false),
    })
}

fn call_json(ctx: &CallCtx, base: &str, endpoint: &str, extra: &[(String, String)], user: &str, password: &str) -> SourceResult<Value> {
    let salt = random_salt();
    let auth = auth_pairs(user, password, &salt);
    let url = build_url(base, endpoint, extra, &auth);
    let v = ctx.get_json(&url, 8 * 1024 * 1024)?;
    if let Some(e) = subsonic_error(&v, false) { return Err(e); }
    Ok(v)
}

fn duration_ms(v: &Value) -> Option<u64> {
    v.get("duration").and_then(|d| d.as_u64().or_else(|| d.as_f64().map(|f| f as u64))).map(|s| s.saturating_mul(1000))
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn parse_song(v: &Value, rank: u32) -> Option<RemoteTrack> {
    let native = str_field(v, "id")?;
    let title = str_field(v, "title").unwrap_or_else(|| "Unknown title".into());
    let artist = str_field(v, "artist").or_else(|| str_field(v, "albumArtist")).unwrap_or_else(|| "Unknown artist".into());
    let cover = str_field(v, "coverArt");
    Some(RemoteTrack {
        id: format!("nv_{native}"),
        source_id: "navidrome".into(),
        source_track_id: native,
        title,
        artists: vec![artist],
        album: str_field(v, "album"),
        duration_ms: duration_ms(v),
        cover_url: None, // authenticated artwork is proxied through `source.cover`
        cover_ref: cover,
        stream_kind: "full".into(),
        playable: true,
        format_hint: str_field(v, "suffix").or_else(|| v.get("contentType").and_then(|c| c.as_str()).map(|s| s.split('/').last().unwrap_or("").to_string())),
        bitrate_kbps: v.get("bitRate").and_then(|b| b.as_u64()).map(|b| b as u32),
        year: v.get("year").and_then(|y| y.as_i64()).map(|y| y as i32),
        genres: str_field(v, "genre").into_iter().collect(),
        web_url: None,
        license: None,
        explicit: None,
        source_rank: rank,
    })
}

fn parse_songs(v: &Value, key: &str, rank_start: u32) -> Vec<RemoteTrack> {
    let Some(arr) = v.get(key).and_then(|s| s.as_array().or_else(|| s.get("song").and_then(|x| x.as_array()))) else { return Vec::new(); };
    arr.iter().enumerate().filter_map(|(i, x)| parse_song(x, rank_start + i as u32)).collect()
}

impl MusicSource for NavidromeSource {
    fn id(&self) -> &'static str { "navidrome" }
    fn auth_mode(&self) -> AuthMode { AuthMode::SaltedPassword }
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: "navidrome".into(),
            name: "Navidrome / OpenSubsonic".into(),
            kind: "selfHosted".into(),
            description: "Sign in to your own Navidrome (or OpenSubsonic-compatible) server with the official Subsonic API to search and play your authorised library.".into(),
            hosts: vec!["your Navidrome server".into()],
            api_docs: "https://www.subsonic.org/pages/api.jsp".into(),
            homepage: "https://www.navidrome.org".into(),
            requires_account: true,
            available: false,
            signed_in: false,
            capabilities: SourceCapabilities {
                auth: "account".into(),
                auth_kind: "subsonicSaltedToken".into(),
                session_refresh: true, // a fresh salted token is derived for every request
                search: true,
                library_read: true,
                playlists_read: true,
                stream: true,
                stream_kind: "full".into(),
                max_stream_duration_ms: 0,
                cover: true,
                lyrics: false,
                formats: vec!["mp3".into(), "flac".into(), "ogg".into(), "opus".into(), "m4a".into(), "aac".into(), "wav".into()],
                max_results_per_request: 50,
                limitations: vec![
                    "Requires a user-authorised Navidrome/OpenSubsonic server; Aero ships no server or credentials.".into(),
                    "Artwork is proxied through the backend so authenticated URLs never reach the frontend or logs.".into(),
                    "Audio format/codec depends on the user's server and is decoded by the local engine.".into(),
                ],
            },
            privacy: PrivacyInfo { outbound: vec!["search keywords typed by the user".into(), "track / cover ids requested from your own server".into()], uploads_local_data: false },
        }
    }

    fn validate(&self, ctx: &CallCtx, secret: Option<&SecretMaterial>) -> SourceResult<SessionInfo> {
        let (user, base, password) = creds(secret)?;
        let salt = random_salt();
        let auth = auth_pairs(user, password, &salt);
        let url = build_url(base, "ping.view", &[], &auth);
        let v = ctx.get_json(&url, 512 * 1024)?;
        if let Some(e) = subsonic_error(&v, true) { return Err(e); }
        let resp = v.get("subsonic-response").cloned().unwrap_or(Value::Null);
        Ok(SessionInfo {
            username: Some(user.to_string()),
            server_type: resp.get("type").and_then(|x| x.as_str()).map(str::to_string),
            server_version: resp.get("serverVersion").and_then(|x| x.as_str()).map(str::to_string),
            expires_at_ms: None,
            session_model: "perRequestSaltedToken".into(),
        })
    }

    fn search(&self, ctx: &CallCtx, secret: Option<&SecretMaterial>, query: &str, limit: u32) -> SourceResult<Vec<RemoteTrack>> {
        let q = validate_query(query)?;
        let (user, base, password) = creds(secret)?;
        let n = limit.clamp(1, 50);
        let extra = vec![
            ("query".to_string(), q.to_string()),
            ("songCount".to_string(), n.to_string()),
            ("songOffset".to_string(), "0".to_string()),
            ("albumCount".to_string(), "0".to_string()),
            ("artistCount".to_string(), "0".to_string()),
            ("albumOffset".to_string(), "0".to_string()),
            ("artistOffset".to_string(), "0".to_string()),
        ];
        let v = call_json(ctx, base, "search3.view", &extra, user, password)?;
        let songs = v.pointer("/subsonic-response/searchResult3/song").cloned().unwrap_or(Value::Null);
        let n = songs.as_array().map(|a| a.len()).unwrap_or(0).min(n as usize);
        Ok(songs.as_array().into_iter().flatten().take(n).enumerate().filter_map(|(i, x)| parse_song(x, i as u32)).collect())
    }

    fn resolve_stream(&self, ctx: &CallCtx, secret: Option<&SecretMaterial>, source_track_id: &str, _format_hint: Option<&str>) -> SourceResult<ResolvedStream> {
        if source_track_id.is_empty() || source_track_id.len() > 128 || !source_track_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.') {
            return Err(SourceError::invalid("invalid track id"));
        }
        let (user, base, password) = creds(secret)?;
        // The URL contains the derived request token: it stays in this process for
        // the single download and is never logged or serialized.
        let salt = random_salt();
        let auth = auth_pairs(user, password, &salt);
        let extra = vec![("id".to_string(), source_track_id.to_string()), ("maxBitRate".to_string(), "0".to_string())];
        let url = build_url(base, "stream.view", &extra, &auth);
        Ok(ResolvedStream { url, kind: "full".into(), expires_at_ms: Some(ctx.now_ms + 10 * 60 * 1000), format_hint: None, headers: Vec::new() })
    }

    fn fetch_cover(&self, ctx: &CallCtx, secret: Option<&SecretMaterial>, cover_ref: &str) -> SourceResult<ResolvedCover> {
        if cover_ref.is_empty() || cover_ref.len() > 128 || !cover_ref.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.') {
            return Err(SourceError::invalid("invalid cover reference"));
        }
        let (user, base, password) = creds(secret)?;
        let salt = random_salt();
        let auth = auth_pairs(user, password, &salt);
        let extra = vec![("id".to_string(), cover_ref.to_string()), ("size".to_string(), "600".to_string())];
        let url = build_url(base, "getCoverArt.view", &extra, &auth);
        let r = ctx.get(&url, 8 * 1024 * 1024)?;
        let ct = r.header("content-type").unwrap_or("image/jpeg").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        if ct.starts_with("application/json") || ct.starts_with("text/") {
            // Subsonic often reports errors as JSON/XML with HTTP 200.
            if let Ok(v) = serde_json::from_slice::<Value>(&r.body) {
                if let Some(e) = subsonic_error(&v, false) { return Err(e); }
            }
            return Err(SourceError::not_found("artwork not available on the server"));
        }
        if r.body.is_empty() { return Err(SourceError::not_found("artwork not available on the server")); }
        Ok(ResolvedCover { bytes: r.body, mime: if ct.starts_with("image/") { ct } else { "image/jpeg".into() } })
    }

    fn library_collections(&self, ctx: &CallCtx, secret: Option<&SecretMaterial>, kind: &str, limit: u32) -> SourceResult<Vec<SourceCollection>> {
        let (user, base, password) = creds(secret)?;
        let n = limit.clamp(1, 100);
        match kind {
            "playlists" => {
                let v = call_json(ctx, base, "getPlaylists.view", &[], user, password)?;
                let arr = v.pointer("/subsonic-response/playlists/playlist").and_then(|x| x.as_array()).cloned().unwrap_or_default();
                Ok(arr.iter().take(n as usize).filter_map(|p| {
                    let id = str_field(p, "id")?;
                    Some(SourceCollection {
                        id,
                        source_id: "navidrome".into(),
                        name: str_field(p, "name").unwrap_or_else(|| "Playlist".into()),
                        description: str_field(p, "comment"),
                        cover_url: None,
                        track_count: p.get("songCount").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                        owner: str_field(p, "owner"),
                        tracks: Vec::new(),
                    })
                }).collect())
            }
            "albums" => {
                let extra = vec![("type".to_string(), "alphabeticalByName".to_string()), ("size".to_string(), n.to_string()), ("offset".to_string(), "0".to_string())];
                let v = call_json(ctx, base, "getAlbumList2.view", &extra, user, password)?;
                let arr = v.pointer("/subsonic-response/albumList2/album").and_then(|x| x.as_array()).cloned().unwrap_or_default();
                Ok(arr.iter().take(n as usize).filter_map(|a| {
                    let id = str_field(a, "id")?;
                    Some(SourceCollection {
                        id,
                        source_id: "navidrome".into(),
                        name: str_field(a, "name").unwrap_or_else(|| "Album".into()),
                        description: str_field(a, "artist"),
                        cover_url: None,
                        track_count: a.get("songCount").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                        owner: str_field(a, "artist"),
                        tracks: Vec::new(),
                    })
                }).collect())
            }
            other => Err(SourceError::invalid(format!("unknown collection kind `{other}` (expected playlists or albums)"))),
        }
    }

    fn library_collection_tracks(&self, ctx: &CallCtx, secret: Option<&SecretMaterial>, kind: &str, collection_id: &str) -> SourceResult<SourceCollection> {
        if collection_id.is_empty() || collection_id.len() > 128 || !collection_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.') {
            return Err(SourceError::invalid("invalid collection id"));
        }
        let (user, base, password) = creds(secret)?;
        let extra = vec![("id".to_string(), collection_id.to_string())];
        match kind {
            "playlists" => {
                let v = call_json(ctx, base, "getPlaylist.view", &extra, user, password)?;
                let p = v.pointer("/subsonic-response/playlist").cloned().ok_or_else(|| SourceError::not_found("playlist not found"))?;
                let tracks = parse_songs(&p, "entry", 0);
                Ok(SourceCollection { id: collection_id.to_string(), source_id: "navidrome".into(), name: str_field(&p, "name").unwrap_or_else(|| "Playlist".into()), description: str_field(&p, "comment"), cover_url: None, track_count: tracks.len() as u32, owner: str_field(&p, "owner"), tracks })
            }
            "albums" => {
                let v = call_json(ctx, base, "getAlbum.view", &extra, user, password)?;
                let a = v.pointer("/subsonic-response/album").cloned().ok_or_else(|| SourceError::not_found("album not found"))?;
                let tracks = parse_songs(&a, "song", 0);
                Ok(SourceCollection { id: collection_id.to_string(), source_id: "navidrome".into(), name: str_field(&a, "name").unwrap_or_else(|| "Album".into()), description: str_field(&a, "artist"), cover_url: None, track_count: tracks.len() as u32, owner: str_field(&a, "artist"), tracks })
            }
            other => Err(SourceError::invalid(format!("unknown collection kind `{other}`"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn server_url_validation() {
        assert_eq!(normalize_server_url("https://demo.navidrome.org/").unwrap(), "https://demo.navidrome.org");
        assert_eq!(normalize_server_url("https://music.example/base/rest/").unwrap(), "https://music.example/base");
        assert!(normalize_server_url("http://music.example").is_err());
        assert!(normalize_server_url("http://127.0.0.1:4533").is_ok());
        assert!(normalize_server_url("https://user:pw@music.example").is_err());
        assert!(normalize_server_url("file:///etc/passwd").is_err());
    }
    #[test]
    fn subsonic_token_matches_reference_md5() {
        // md5("sesame" + "c19b2d") per Subsonic documentation example (token is computed over password+salt).
        let auth = auth_pairs("alice", "sesame", "c19b2d");
        let t = auth.iter().find(|(k, _)| k == "t").unwrap().1.clone();
        assert_eq!(t, "26719a1196d2a940705a59634eb18eab");
        assert!(!auth.iter().any(|(_, v)| v == "sesame"));
    }
    #[test]
    fn maps_native_song_to_unified_track() {
        let v: Value = serde_json::from_str(r#"{"id":"123","title":"Song","artist":"Artist","album":"Album","duration":245,"coverArt":"cov-1","suffix":"flac","bitRate":900,"year":2024,"genre":"Rock"}"#).unwrap();
        let t = parse_song(&v, 0).unwrap();
        assert_eq!(t.id, "nv_123"); assert_eq!(t.duration_ms, Some(245000)); assert_eq!(t.cover_ref.as_deref(), Some("cov-1")); assert_eq!(t.cover_url, None); assert_eq!(t.stream_kind, "full");
    }
    #[test]
    fn error_mapping() {
        let e = subsonic_error(&serde_json::json!({"subsonic-response":{"status":"failed","error":{"code":40,"message":"Wrong username or password"}}}), true).unwrap();
        assert_eq!(e.code, "auth_failed");
        let e = subsonic_error(&serde_json::json!({"subsonic-response":{"status":"failed","error":{"code":40}}}), false).unwrap();
        assert_eq!(e.code, "session_expired");
        assert!(subsonic_error(&serde_json::json!({"subsonic-response":{"status":"ok"}}), true).is_none());
    }
}
