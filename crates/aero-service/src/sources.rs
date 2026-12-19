//! Round-3 online source dispatch, kept outside the authoritative state mutex
//! while network I/O happens so local search/playback are never blocked.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use aero_core::*;
use aero_sources::{OnlineLyrics, RemoteTrack, SourceError};
use serde_json::{json, Value};

use crate::{now_ms, AeroService, Inner, Params};
static REQUEST_SEQ: AtomicU64 = AtomicU64::new(1);

/// Metadata kept by the authoritative service while the shared engine renders a remote track.
#[derive(Debug, Clone)]
pub(crate) struct RemotePlaying {
    pub track: RemoteTrack,
}

pub(crate) fn map_source_err(e: &SourceError) -> ApiError {
    let code = match e.code.as_str() {
        "invalid_params" => ErrorCode::InvalidParams,
        "not_found" => ErrorCode::NotFound,
        "auth_required" | "auth_failed" | "session_expired" | "forbidden" => ErrorCode::Forbidden,
        "unsupported" => ErrorCode::Unsupported,
        "offline_mode" | "cancelled" => ErrorCode::Conflict,
        "storage_error" => ErrorCode::StorageError,
        _ => ErrorCode::TrackUnavailable,
    };
    ApiError::new(code, format!("source `{}`: {}", e.code, e.message)).with_details(json!({"sourceError": e}))
}

fn req_str(p: &Params<'_>, key: &str) -> Result<String, ApiError> { p.str(key) }
fn opt_owned(p: &Params<'_>, key: &str) -> Result<Option<String>, ApiError> { p.opt_str(key) }

/// Strip the unified id prefix for a source and return the native track id.
pub(crate) fn native_id_from_unified(source_id: &str, unified: &str) -> Option<String> {
    let prefix = match source_id { "navidrome" => "nv_", "audius" => "aud_", "deezer" => "dz_", "itunes" => "it_", "archive" => "ia_", _ => return None };
    unified.strip_prefix(prefix).filter(|s| !s.is_empty()).map(str::to_string)
}

fn parse_track_for_play(params: &Value) -> Result<RemoteTrack, ApiError> {
    if let Some(t) = params.get("track") {
        if t.is_object() { return serde_json::from_value::<RemoteTrack>(t.clone()).map_err(|e| ApiError::invalid_params(format!("invalid `track` object: {e}"))); }
    }
    let source_id = params.get("sourceId").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).ok_or_else(|| ApiError::invalid_params("`sourceId` (or a full `track` object) is required"))?;
    let unified = params.get("trackId").and_then(|v| v.as_str());
    let native = params.get("sourceTrackId").and_then(|v| v.as_str()).map(str::to_string).or_else(|| unified.and_then(|u| native_id_from_unified(source_id, u))).ok_or_else(|| ApiError::invalid_params("`sourceTrackId` or a unified `trackId` for this source is required"))?;
    let id = unified.map(str::to_string).unwrap_or_else(|| {
        let prefix = match source_id { "navidrome" => "nv_", "audius" => "aud_", "deezer" => "dz_", "itunes" => "it_", "archive" => "ia_", _ => "rm_" };
        format!("{prefix}{native}")
    });
    let title = params.get("title").and_then(|v| v.as_str()).unwrap_or("Online track").to_string();
    let artists: Vec<String> = params.get("artists").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let stream_kind_default = match source_id { "deezer" | "itunes" => "preview", _ => "full" };
    Ok(RemoteTrack {
        id, source_id: source_id.to_string(), source_track_id: native, title, artists,
        album: params.get("album").and_then(|v| v.as_str()).map(str::to_string),
        duration_ms: params.get("durationMs").and_then(|v| v.as_u64()),
        cover_url: params.get("coverUrl").and_then(|v| v.as_str()).map(str::to_string),
        cover_ref: params.get("coverRef").and_then(|v| v.as_str()).map(str::to_string),
        stream_kind: params.get("streamKind").and_then(|v| v.as_str()).unwrap_or(stream_kind_default).to_string(),
        playable: params.get("playable").and_then(|v| v.as_bool()).unwrap_or(true),
        format_hint: params.get("formatHint").and_then(|v| v.as_str()).map(str::to_string),
        bitrate_kbps: params.get("bitrateKbps").and_then(|v| v.as_u64()).map(|x| x as u32),
        year: params.get("year").and_then(|v| v.as_i64()).map(|x| x as i32),
        genres: params.get("genres").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        web_url: params.get("webUrl").and_then(|v| v.as_str()).map(str::to_string),
        license: params.get("license").and_then(|v| v.as_str()).map(str::to_string),
        explicit: params.get("explicit").and_then(|v| v.as_bool()),
        source_rank: params.get("sourceRank").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
    })
}

impl AeroService {
    /// True if `method` is a blocking online/network source call that can run
    /// concurrently on a worker thread without holding the control loop.
    pub fn is_concurrent_network_method(method: &str) -> bool {
        matches!(
            method,
            "source.cover"
                | "source.search"
                | "source.login"
                | "source.verify"
                | "lyrics.searchOnline"
                | "lyrics.fetchOnline"
                | "source.library"
                | "source.libraryTracks"
                | "remote.play"
        )
    }

    /// Execute a concurrent network method outside the daemon control loop.
    /// Most methods only touch `self.remote` (which is `Send + Sync`);
    /// `lyrics.searchOnline` with `trackId` briefly locks `self.inner` only to
    /// read metadata, and `remote.play` downloads audio via `self.remote` first
    /// (without locking `self.inner`) and then locks `self.inner` briefly only
    /// to start playback.
    pub fn dispatch_concurrent_network(&self, method: &str, params: Value) -> Result<Value, ApiError> {
        let p_val = if params.is_null() { json!({}) } else { params };
        if !p_val.is_object() {
            return Err(ApiError::invalid_params("params must be a JSON object"));
        }
        let p = Params::new(&p_val);
        self.dispatch_sources_inner(method, &p)
    }

    /// Fill runtime-specific capability fields after the authoritative inner dispatch.
    pub(crate) fn augment_capabilities(&self, v: &mut Value, schema_version: u32) {
        if let Some(o) = v.get_mut("online").and_then(|x| x.as_object_mut()) {
            o.insert("credentialVaultBackend".into(), json!(self.remote.vault_kind()));
            o.insert("transport".into(), json!(self.remote.transport_label()));
        }
        if let Some(o) = v.get_mut("data").and_then(|x| x.as_object_mut()) {
            o.insert("schemaVersion".into(), json!(schema_version));
        }
        let descriptors = source_descriptors(&self.remote.catalog());
        if let Some(arr) = v.get_mut("sources").and_then(|x| x.as_array_mut()) {
            let existing: std::collections::HashSet<String> = arr.iter().filter_map(|s| s.get("id").and_then(|i| i.as_str()).map(str::to_string)).collect();
            for d in descriptors { if let Ok(dv) = serde_json::to_value(&d) { if !existing.contains(&d.id.0) { arr.push(dv); } } }
        }
    }

    pub(crate) fn dispatch_sources(&self, method: &str, params: &Value) -> Option<Result<Value, ApiError>> {
        let is_remote = matches!(method,
            "sources.catalog" | "sources.config.get" | "sources.config.set" | "sources.listAccounts" | "source.accounts" | "source.login" | "source.logout" | "source.logoutAll"
            | "source.setActiveAccount" | "source.switchAccount" | "source.verify" | "source.search" | "search.aggregate" | "search.aggregate.cancel" | "search.cache.stats"
            | "search.cache.clear" | "sources.activity" | "sources.activity.clear" | "source.cover" | "lyrics.searchOnline" | "lyrics.fetchOnline" | "remote.play" | "remote.cache.stats"
            | "remote.cache.clear" | "remote.getState" | "source.library" | "source.libraryTracks");
        if !is_remote { return None; }
        let p = if params.is_null() { json!({}) } else { params.clone() };
        if !p.is_object() { return Some(Err(ApiError::invalid_params("params must be a JSON object"))); }
        let p = Params::new(&p);
        Some(self.dispatch_sources_inner(method, &p))
    }

    fn dispatch_sources_inner(&self, method: &str, p: &Params<'_>) -> Result<Value, ApiError> {
        let hub = &self.remote;
        match method {
            "sources.catalog" => { let items = hub.catalog(); Ok(json!({"items": items, "total": items.len()})) }
            "sources.config.get" => Ok(hub.config_json()),
            "sources.config.set" => {
                // Accept either `{patch:{...}}` or flat fields; unknown fields are rejected loudly.
                let patch = match p.raw("patch") { Some(v) => v.clone(), None => p.to_value() };
                hub.set_config(patch).map_err(|e| map_source_err(&e))
            }
            "sources.listAccounts" | "source.accounts" => Ok(hub.accounts_json()),
            "source.login" => {
                let source_id = p.str("sourceId")?;
                hub.login(&source_id, opt_owned(p, "accountId")?, opt_owned(p, "label")?, opt_owned(p, "serverUrl")?, opt_owned(p, "username")?, opt_owned(p, "password")?).map_err(|e| map_source_err(&e))
            }
            "source.logout" => { let id = p.str("accountId")?; hub.logout(&id).map_err(|e| map_source_err(&e)) }
            "source.logoutAll" => { let s = opt_owned(p, "sourceId")?; hub.logout_all(s.as_deref()).map_err(|e| map_source_err(&e)) }
            "source.setActiveAccount" | "source.switchAccount" => {
                let source_id = p.str("sourceId")?;
                let account_id = opt_owned(p, "accountId")?;
                hub.set_active_account(&source_id, account_id.as_deref()).map_err(|e| map_source_err(&e))
            }
            "source.verify" => { let id = p.str("accountId")?; hub.verify_account(&id).map_err(|e| map_source_err(&e)) }
            "source.library" => {
                let source_id = p.str("sourceId")?;
                let kind = p.opt_str("kind")?.unwrap_or_else(|| "playlists".to_string());
                let limit = p.opt_u32("limit")?.unwrap_or(50);
                let account = opt_owned(p, "accountId")?;
                let items = hub.library_collections(&source_id, account.as_deref(), &kind, limit).map_err(|e| map_source_err(&e))?;
                Ok(json!({"sourceId": source_id, "kind": kind, "items": items, "total": items.len()}))
            }
            "source.libraryTracks" => {
                let source_id = p.str("sourceId")?;
                let kind = p.opt_str("kind")?.unwrap_or_else(|| "playlists".to_string());
                let id = p.str("collectionId")?;
                let account = opt_owned(p, "accountId")?;
                hub.library_collection_tracks(&source_id, account.as_deref(), &kind, &id).map_err(|e| map_source_err(&e)).and_then(|c| serde_json::to_value(c).map_err(crate::json_err))
            }
            "source.search" => {
                let source_id = p.str("sourceId")?;
                let query = p.str("query")?;
                let limit = p.opt_u32("limit")?;
                let refresh = p.opt_bool("refresh")?.unwrap_or(false);
                let timeout = p.opt_u32("timeoutMs")?.map(|t| t as u64);
                let account = opt_owned(p, "accountId")?;
                hub.search_source(&source_id, account.as_deref(), &query, limit, refresh, timeout).map_err(|e| map_source_err(&e)).and_then(|r| serde_json::to_value(r).map_err(crate::json_err))
            }
            "search.aggregate" => {
                let query = p.str("query")?;
                if query.trim().is_empty() { return Err(ApiError::invalid_params("`query` must not be empty")); }
                let limit = p.opt_u32("limit")?.unwrap_or(10);
                let remote_limit = p.opt_u32("remoteLimit")?.unwrap_or(limit).clamp(1, 25);
                let sources = p.opt_str_vec("sources")?;
                let refresh = p.opt_bool("refresh")?.unwrap_or(false);
                let timeout = p.opt_u32("timeoutMs")?.map(|t| t as u64);
                let started = std::time::Instant::now();
                let request_id = format!("agg_{}_{}", now_ms(), REQUEST_SEQ.fetch_add(1, Ordering::Relaxed));
                let remote_plan = hub.begin_aggregate(&request_id, &query, remote_limit, sources, timeout, refresh);
                // Local hot-index query: synchronous, never waits on the network.
                let local_limit = limit.clamp(1, 500) as usize;
                let mut o = aero_search::SearchOptions::new(local_limit);
                if let Some(types) = p.opt_str_vec("localTypes")? {
                    let mut k = Vec::new();
                    for t in types { k.push(match t.as_str() { "track" | "tracks" => aero_search::EntityKind::Track, "artist" | "artists" => aero_search::EntityKind::Artist, "album" | "albums" => aero_search::EntityKind::Album, "genre" | "genres" => aero_search::EntityKind::Genre, "playlist" | "playlists" => aero_search::EntityKind::Playlist, "radio" | "radios" => aero_search::EntityKind::Radio, "folder" | "folders" => aero_search::EntityKind::Folder, "lyrics" => aero_search::EntityKind::Lyrics, other => return Err(ApiError::invalid_params(format!("unknown local search type `{other}`"))) }); }
                    o.types = Some(k);
                }
                let local = { let inner = self.inner.lock().map_err(|_| ApiError::internal("service state lock poisoned"))?; inner.search_index.query(&query, &o) };
                let local_took = started.elapsed().as_micros() as f64 / 1000.0;
                let mut out = remote_plan;
                out["local"] = serde_json::to_value(&local).map_err(crate::json_err)?;
                out["localTookMs"] = json!((local_took * 1000.0).round() / 1000.0);
                out["dispatchTookMs"] = json!(((started.elapsed().as_micros() as f64 / 1000.0) * 1000.0).round() / 1000.0);
                out["remoteEnabled"] = json!(hub.config_json()["effectiveOnline"].as_bool().unwrap_or(false));
                Ok(out)
            }
            "search.aggregate.cancel" => { let id = p.str("requestId")?; Ok(json!({"requestId": id, "cancelled": hub.cancel_aggregate(&id)})) }
            "search.cache.stats" => serde_json::to_value(hub.cache_stats()).map_err(crate::json_err),
            "search.cache.clear" => Ok(hub.clear_search_cache()),
            "sources.activity" => { let limit = p.opt_u32("limit")?.unwrap_or(50) as usize; let items = hub.activity(limit); Ok(json!({"items": items, "total": hub.activity(200).len()})) }
            "sources.activity.clear" => Ok(json!({"cleared": hub.clear_activity()})),
            "source.cover" => {
                let source_id = p.str("sourceId")?;
                let cover_ref = p.str("coverRef")?;
                let account = opt_owned(p, "accountId")?;
                let cover = hub.fetch_cover(&source_id, account.as_deref(), &cover_ref).map_err(|e| map_source_err(&e))?;
                if cover.bytes.len() > 5 * 1024 * 1024 { return Err(ApiError::new(ErrorCode::TrackUnavailable, "artwork is too large to return inline (max 5 MiB)")); }
                use base64::Engine;
                Ok(json!({"sourceId": source_id, "mime": cover.mime, "byteSize": cover.bytes.len(), "dataBase64": base64::engine::general_purpose::STANDARD.encode(&cover.bytes)}))
            }
            "lyrics.searchOnline" | "lyrics.fetchOnline" => {
                let explicit_title = opt_owned(p, "title")?;
                let explicit_artist = opt_owned(p, "artist")?;
                let (title, artist, album, duration) = if let (Some(t), Some(a)) = (explicit_title.clone(), explicit_artist.clone()) {
                    (t, a, opt_owned(p, "album")?, p.opt_u64("durationMs")?)
                } else if let Some(tid) = opt_owned(p, "trackId")? {
                    let inner = self.inner.lock().map_err(|_| ApiError::internal("service state lock poisoned"))?;
                    let track = inner.store.get_track(&TrackId::from_raw(tid.clone())).map_err(|e| crate::map_store(e, "get track"))?.ok_or_else(|| ApiError::not_found(format!("track {tid} not found")))?;
                    let artist = track.artists.first().map(|a| a.name.clone()).unwrap_or_default();
                    let album = track.album.as_ref().map(|a| a.name.clone());
                    (track.title.clone(), artist, album, Some(track.duration_ms))
                } else { return Err(ApiError::invalid_params("provide `trackId`, or both `title` and `artist`")); };
                let lyrics: OnlineLyrics = hub.fetch_lyrics(&title, &artist, album.as_deref(), duration).map_err(|e| map_source_err(&e))?;
                let mut v = serde_json::to_value(lyrics).map_err(crate::json_err)?;
                v["query"] = json!({"title": title, "artist": artist, "album": album, "durationMs": duration});
                Ok(v)
            }
            "remote.play" => {
                let track = parse_track_for_play(&p.to_value())?;
                let account = opt_owned(p, "accountId")?;
                if !track.playable { return Err(ApiError::new(ErrorCode::TrackUnavailable, format!("source `{}` marks this item as not playable", track.source_id)).with_details(json!({"sourceId": track.source_id, "trackId": track.id}))); }
                let started = std::time::Instant::now();
                // Network resolve + download happen WITHOUT holding the authoritative state lock.
                let audio = hub.fetch_audio(&track.source_id, account.as_deref(), &track.source_track_id, track.format_hint.as_deref()).map_err(|e| map_source_err(&e))?;
                let download_ms = started.elapsed().as_micros() as f64 / 1000.0;
                let mut inner = self.inner.lock().map_err(|_| ApiError::internal("service state lock poisoned"))?;
                let now = now_ms();
                inner.start_remote_playback(&track, &audio.path, &audio.stream_kind, now)?;
                inner.commit_state(now);
                inner.sync_smtc();
                let mut v = inner.playback_json()?;
                v["transfer"] = json!({"cached": audio.cached, "bytes": audio.bytes, "refreshed": audio.refreshed, "downloadMs": (download_ms * 1000.0).round() / 1000.0, "streamKind": audio.stream_kind});
                Ok(v)
            }
            "remote.getState" => {
                let mut inner = self.inner.lock().map_err(|_| ApiError::internal("service state lock poisoned"))?;
                inner.refresh_live_position(now_ms());
                let mut v = inner.playback_json()?;
                v["remoteActive"] = json!(inner.remote_playing.is_some());
                Ok(v)
            }
            "remote.cache.stats" => serde_json::to_value(hub.audio_cache_stats()).map_err(crate::json_err),
            "remote.cache.clear" => Ok(hub.clear_audio_cache()),
            _ => unreachable!(),
        }
    }
}

/// Convert source catalog entries to the frozen v1 `SourceDescriptor` list appended
/// to `app.getCapabilities().sources`.
pub(crate) fn source_descriptors(catalog: &[aero_sources::SourceInfo]) -> Vec<SourceDescriptor> {
    catalog.iter().map(|s| {
        let mut caps = vec!["search".to_string()];
        if s.capabilities.stream { caps.push(format!("stream:{}", s.capabilities.stream_kind)); }
        if s.capabilities.cover { caps.push("cover".into()); }
        if s.capabilities.library_read { caps.push("library".into()); }
        if s.requires_account { caps.push("account".into()); }
        SourceDescriptor { id: SourceId::from_raw(format!("src_{}", s.id)), kind: "online".into(), name: s.name.clone(), description: s.description.clone(), enabled: s.available, builtin: true, capabilities: caps }
    }).collect()
}
