//! # aero-mobile-core
//!
//! Shared, **offline-only** core library for mobile/embedded Aero Music apps.
//! It runs entirely in-process on the device: no desktop, no daemon, no account,
//! no network dependency. The same Rust sources build as an `rlib` for other
//! crates, a `cdylib`/`staticlib` for Flutter/Dart FFI (or any C caller) and
//! include a tiny stable JSON-over-C ABI (`include/aero_mobile.h`).
//!
//! Responsibilities:
//! * on-device SQLite library in an app-private directory (WAL, schema v4);
//! * incremental scanning of the user's authorised local music folders, tag /
//!   cover / lyrics extraction (shared `aero-scanner`);
//! * hot in-memory pinyin/typo search over the local library (`aero-search`);
//! * automatic organisation into recently added / most played / favourites and
//!   artist/album/genre statistics derived from real scanned tags and history;
//! * real playback through the shared `aero-audio` engine (WASAPI shared on
//!   Windows hosts; platform output bridges for Android/iOS are built from the
//!   same crate and must be verified on real devices — see round-3 handoff).
//!
//! This crate intentionally has **no networking dependency** (no HTTP/TLS crate,
//! no remote source module): phone search, playback and organisation work in
//! airplane mode.

use std::collections::BTreeMap;
use std::ffi::{c_char, CStr, CString};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use aero_audio::AudioEngine;
use aero_core::*;
use aero_scanner::{ScanRequest, ScanSettings, ScanSummary};
use aero_search::{EntityKind, SearchDoc, SearchIndex, SearchOptions};
use aero_store::{CorpusTrack, Store, TrackQuery};
use serde_json::{json, Value};

pub const MOBILE_CORE_VERSION: &str = env!("CARGO_PKG_VERSION");

fn now_ms() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }

fn map_store(e: aero_store::StoreError) -> ApiError {
    match e {
        aero_store::StoreError::NotFound(m) => ApiError::not_found(m),
        aero_store::StoreError::Conflict(m) => ApiError::new(ErrorCode::Conflict, m),
        aero_store::StoreError::Invalid(m) => ApiError::invalid_params(m),
        other => ApiError::new(ErrorCode::StorageError, format!("storage: {other}")),
    }
}
fn map_audio(e: aero_audio::AudioError) -> ApiError {
    let code = match e.kind {
        aero_audio::AudioErrorKind::DeviceUnavailable => ErrorCode::AudioDeviceUnavailable,
        aero_audio::AudioErrorKind::FileNotFound | aero_audio::AudioErrorKind::Io => ErrorCode::TrackUnavailable,
        aero_audio::AudioErrorKind::UnsupportedFormat | aero_audio::AudioErrorKind::CorruptStream => ErrorCode::DecodeFailed,
        _ => ErrorCode::Internal,
    };
    ApiError::new(code, e.message)
}
fn to_value<T: serde::Serialize>(v: &T) -> Result<Value, ApiError> { serde_json::to_value(v).map_err(|e| ApiError::internal(format!("serialization failed: {e}"))) }

fn track_doc(t: &CorpusTrack) -> SearchDoc {
    let mut d = SearchDoc::new(EntityKind::Track, &t.id.0, &t.title);
    d.track_id = Some(t.id.0.clone());
    d.title_pinyin = t.title_pinyin.clone();
    d.title_initials = t.title_initials.clone();
    d.artists = t.artists.iter().map(|a| a.name.clone()).collect();
    d.artist_id = t.artists.first().map(|a| a.id.clone());
    d.artist_pinyin = if t.artists.len() > 1 { String::new() } else { t.artist_pinyin.clone() };
    d.artist_initials = if t.artists.len() > 1 { String::new() } else { t.artist_initials.clone() };
    d.album = t.album.as_ref().map(|a| a.name.clone());
    d.album_id = t.album.as_ref().map(|a| a.id.clone());
    d.album_pinyin = t.album_pinyin.clone();
    d.genres = t.genres.iter().map(|g| g.name.clone()).collect();
    d.genre_id = t.genres.first().map(|g| g.id.clone());
    d.folder_id = Some(t.folder_id.0.clone());
    d.path = Some(t.file_path.clone());
    d.available = t.available;
    d.favorite = t.favorite;
    let mut sub: Vec<String> = d.artists.clone();
    if let Some(a) = &d.album { sub.push(a.clone()); }
    if !sub.is_empty() { d.subtitle = Some(sub.join(" · ")); }
    d
}

/// Build the same search corpus shape as the desktop service from the on-device DB.
pub fn build_index(store: &Store) -> SearchIndex {
    let mut docs: Vec<SearchDoc> = Vec::new();
    if let Ok(tracks) = store.corpus_tracks() {
        for t in tracks {
            let mut d = track_doc(&t);
            if let Some(lyrics) = t.lyrics.as_ref().filter(|s| !s.trim().is_empty()) {
                d.lyrics = None;
                docs.push(d);
                let mut l = SearchDoc::new(EntityKind::Lyrics, format!("lyr_{}", t.id.0), &t.title);
                l.track_id = Some(t.id.0.clone());
                l.title_pinyin = t.title_pinyin.clone();
                l.title_initials = t.title_initials.clone();
                l.artists = t.artists.iter().map(|a| a.name.clone()).collect();
                l.available = t.available;
                l.favorite = t.favorite;
                l.lyrics = Some(lyrics.clone());
                docs.push(l);
            } else { docs.push(d); }
        }
    }
    if let Ok(items) = store.corpus_artists() { for a in items { let mut d = SearchDoc::new(EntityKind::Artist, &a.id, &a.name); d.subtitle = Some("歌手".into()); docs.push(d); } }
    if let Ok(items) = store.corpus_albums() { for a in items { let mut d = SearchDoc::new(EntityKind::Album, &a.id, &a.name); d.subtitle = a.subtitle.clone().or_else(|| Some("专辑".into())); docs.push(d); } }
    if let Ok(items) = store.corpus_genres() { for a in items { let mut d = SearchDoc::new(EntityKind::Genre, &a.id, &a.name); d.subtitle = Some("流派".into()); docs.push(d); } }
    if let Ok(items) = store.list_playlists() { for p in items { let mut d = SearchDoc::new(EntityKind::Playlist, &p.id.0, &p.name); d.subtitle = Some("歌单".into()); docs.push(d); } }
    SearchIndex::from_docs(docs)
}

pub struct MobileCore {
    data_dir: PathBuf,
    db_path: PathBuf,
    covers_dir: PathBuf,
    store: Store,
    index: SearchIndex,
    generation: u64,
    last_scan: Option<ScanSummary>,
    engine: Option<AudioEngine>,
    audio_error: Option<String>,
    queue: Vec<TrackId>,
    current: Option<usize>,
    status: PlaybackStatus,
    volume: f32,
    muted: bool,
    position_ms: u64,
    duration_ms: u64,
    last_error: Option<String>,
}

impl MobileCore {
    /// Open or create the on-device library in `data_dir` (must be app-private storage).
    pub fn open(data_dir: &Path) -> Result<Self, ApiError> {
        let data_dir = PathBuf::from(data_dir);
        let covers_dir = data_dir.join("cache").join("covers");
        std::fs::create_dir_all(&covers_dir).map_err(|e| ApiError::new(ErrorCode::StorageError, format!("cannot create app data dir: {e}")))?;
        let db_path = data_dir.join("aero.sqlite");
        let store = Store::open(&db_path).map_err(map_store)?;
        let index = build_index(&store);
        let (engine, audio_error) = match AudioEngine::new() { Ok(e) => (Some(e), None), Err(e) => (None, Some(e.message)) };
        Ok(Self { data_dir, db_path, covers_dir, store, index, generation: 1, last_scan: None, engine, audio_error, queue: Vec::new(), current: None, status: PlaybackStatus::Stopped, volume: 0.8, muted: false, position_ms: 0, duration_ms: 0, last_error: None })
    }

    pub fn data_dir(&self) -> &Path { &self.data_dir }

    fn rebuild_index(&mut self) {
        self.index = build_index(&self.store);
        self.generation = self.generation.wrapping_add(1);
    }

    /// Incremental scan of authorised local folders + index rebuild + auto-organisation.
    /// Synchronous and fully local; the FFI caller should invoke it on its worker isolate.
    pub fn sync(&mut self, roots: Option<Vec<String>>, full: bool) -> Result<Value, ApiError> {
        let started = Instant::now();
        let now = now_ms();
        let mut selected: Option<Vec<FolderId>> = None;
        if let Some(list) = roots {
            if list.is_empty() { return Err(ApiError::invalid_params("`roots` must not be empty when provided")); }
            let mut ids = Vec::new();
            for raw in list {
                let p = Path::new(raw.trim());
                if raw.trim().is_empty() || !p.is_dir() { return Err(ApiError::invalid_params(format!("not an authorised directory: {raw}"))); }
                let abs = std::fs::canonicalize(p).map(|c| { let s = c.to_string_lossy().to_string(); s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s) }).unwrap_or_else(|_| raw.trim().to_string());
                let folder = self.store.upsert_root(&abs, now).map_err(map_store)?;
                ids.push(folder.id);
            }
            selected = Some(ids);
        }
        let existing = self.store.list_roots().map_err(map_store)?;
        if existing.is_empty() { return Err(ApiError::new(ErrorCode::Conflict, "no authorised music folders yet; pass `roots` to mobile.sync or add one first")); }
        let request = ScanRequest { db_path: self.db_path.clone(), covers_dir: self.covers_dir.clone(), root_ids: selected, force_full: full, settings: ScanSettings { cover_cache_max_bytes: 64 * 1024 * 1024, ..Default::default() } };
        let handle = aero_scanner::start_scan(request).map_err(|e| ApiError::internal(format!("cannot start on-device scan: {e}")))?;
        let summary = handle.wait().ok_or_else(|| ApiError::internal("on-device scan ended without a summary"))?;
        self.rebuild_index();
        self.last_scan = Some(summary.clone());
        let auto = self.auto_organize()?;
        Ok(json!({
            "summary": summary, "scan": summary, "index": { "generation": self.generation, "stats": self.index.stats() },
            "autoOrganization": auto, "wallMs": started.elapsed().as_millis() as u64, "networkUsed": false, "desktopRequired": false,
        }))
    }

    /// Automatic organisation derived from real scanned tags/stats on this device.
    pub fn auto_organize(&self) -> Result<Value, ApiError> {
        let corpus = self.store.corpus_tracks().map_err(map_store)?;
        let total = corpus.len();
        let available = corpus.iter().filter(|t| t.available).count();
        let favorites = corpus.iter().filter(|t| t.favorite).count();
        let mut by_artist: BTreeMap<String, usize> = BTreeMap::new();
        let mut by_genre: BTreeMap<String, usize> = BTreeMap::new();
        for t in &corpus {
            for a in &t.artists { *by_artist.entry(a.name.clone()).or_insert(0) += 1; }
            for g in &t.genres { *by_genre.entry(g.name.clone()).or_insert(0) += 1; }
        }
        let mut top_artists: Vec<(String, usize)> = by_artist.into_iter().collect(); top_artists.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut top_genres: Vec<(String, usize)> = by_genre.into_iter().collect(); top_genres.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let recent = self.store.page_tracks(&TrackQuery { sort: SortField::DateAdded, order: SortOrder::Desc, limit: 30, ..Default::default() }).map_err(map_store)?;
        let played = self.store.page_tracks(&TrackQuery { sort: SortField::PlayCount, order: SortOrder::Desc, limit: 30, ..Default::default() }).map_err(map_store)?;
        let albums = self.store.list_albums(0, 500).map_err(map_store)?;
        let playlists = self.store.list_playlists().map_err(map_store)?;
        let mut by_format: BTreeMap<String, usize> = BTreeMap::new();
        for t in &corpus {
            // corpus does not carry format, fetch via lightweight individual lookup only for available tracks would be expensive; page_tracks carries format.
            let _ = t;
        }
        let all = self.store.page_tracks(&TrackQuery { sort: SortField::Title, order: SortOrder::Asc, limit: 100_000, ..Default::default() }).map_err(map_store)?;
        for t in &all.items { *by_format.entry(t.format.clone()).or_insert(0) += 1; }
        let brief = |t: &Track| json!({"trackId": t.id.0, "title": t.title, "artists": t.artists.iter().map(|a| a.name.clone()).collect::<Vec<_>>(), "album": t.album.as_ref().map(|a| a.name.clone()), "durationMs": t.duration_ms, "format": t.format, "favorite": t.favorite, "playCount": t.play_count, "filePath": t.file_path});
        Ok(json!({
            "tracks": total, "availableTracks": available, "favorites": favorites,
            "albums": albums.total, "artists": top_artists.len(), "genres": top_genres.len(), "playlists": playlists.len(),
            "byFormat": by_format,
            "topArtists": top_artists.iter().take(12).map(|(n, c)| json!({"name": n, "tracks": c})).collect::<Vec<_>>(),
            "topGenres": top_genres.iter().take(12).map(|(n, c)| json!({"name": n, "tracks": c})).collect::<Vec<_>>(),
            "recentlyAdded": recent.items.iter().take(20).map(brief).collect::<Vec<_>>(),
            "mostPlayed": played.items.iter().filter(|t| t.play_count > 0).take(20).map(brief).collect::<Vec<_>>(),
            "autoPlaylists": [
                {"key": "recentlyAdded", "name": "最近添加", "trackIds": recent.items.iter().take(30).map(|t| t.id.0.clone()).collect::<Vec<_>>()},
                {"key": "mostPlayed", "name": "最常播放", "trackIds": played.items.iter().filter(|t| t.play_count > 0).take(30).map(|t| t.id.0.clone()).collect::<Vec<_>>()},
                {"key": "favorites", "name": "我的收藏", "trackIds": corpus.iter().filter(|t| t.favorite).take(200).map(|t| t.id.0.clone()).collect::<Vec<_>>()},
            ],
            "derivedFrom": "local tags and real play history on this device only; nothing uploaded",
        }))
    }

    pub fn search(&mut self, query: &str, limit: u32) -> Result<Value, ApiError> {
        let started = Instant::now();
        let mut o = SearchOptions::new(limit.clamp(1, 500) as usize);
        let mut resp = self.index.query(query, &o);
        resp.took_ms = started.elapsed().as_millis() as u64;
        to_value(&resp)
    }

    fn refresh_clock(&mut self) {
        let mut events = Vec::new();
        if let Some(eng) = &self.engine {
            let current_gen = eng.generation();
            while let Some(ev) = eng.poll_event() { events.push((current_gen, ev)); }
        }
        if self.status == PlaybackStatus::Playing {
            for (current_gen, ev) in events {
                match ev {
                    aero_audio::EngineEvent::TrackEnded { generation } if generation == current_gen => {
                        let dur = self.duration_ms;
                        let idx = self.current;
                        if let Some(next) = idx.map(|i| i + 1).filter(|i| *i < self.queue.len()) {
                            if let Err(e) = self.start_at(next, 0) { self.status = PlaybackStatus::Error; self.last_error = Some(e.message); }
                        } else {
                            self.status = PlaybackStatus::Stopped; self.position_ms = dur; self.current = idx;
                        }
                    }
                    aero_audio::EngineEvent::Error { error, .. } => { self.status = PlaybackStatus::Error; self.last_error = Some(error.message); }
                    _ => {}
                }
            }
        }
        if matches!(self.status, PlaybackStatus::Playing | PlaybackStatus::Paused) {
            if let Some(eng) = &self.engine { if eng.is_loaded() { self.position_ms = eng.position_ms(); let d = eng.duration_ms(); if d > 0 { self.duration_ms = d; } } }
        }
    }

    fn start_at(&mut self, idx: usize, start_ms: u64) -> Result<(), ApiError> {
        let tid = self.queue.get(idx).cloned().ok_or_else(|| ApiError::invalid_params("queue index out of range"))?;
        let track = self.store.get_track(&tid).map_err(map_store)?.ok_or_else(|| ApiError::new(ErrorCode::TrackUnavailable, format!("track {tid} is not in the on-device library")))?;
        if track.availability != Availability::Available { return Err(ApiError::new(ErrorCode::TrackUnavailable, format!("track {} is {}", track.id, track.availability.as_str()))); }
        let Some(eng) = self.engine.as_ref() else { return Err(ApiError::new(ErrorCode::AudioDeviceUnavailable, self.audio_error.clone().unwrap_or_else(|| "audio output unavailable".into()))); };
        let info = eng.play_with_gain(Path::new(&track.file_path), start_ms, 1.0).map_err(map_audio)?;
        self.current = Some(idx);
        self.status = PlaybackStatus::Playing;
        self.position_ms = info.start_position_ms;
        self.duration_ms = info.duration_ms;
        self.last_error = None;
        let _ = self.store.increment_play_count(&tid, now_ms());
        Ok(())
    }

    fn playback_json(&self) -> Value {
        json!({
            "status": match self.status { PlaybackStatus::Stopped => "stopped", PlaybackStatus::Playing => "playing", PlaybackStatus::Paused => "paused", PlaybackStatus::Error => "error" },
            "trackId": self.current.and_then(|i| self.queue.get(i)).map(|t| t.0.clone()),
            "queue": self.queue.iter().map(|t| t.0.clone()).collect::<Vec<_>>(), "queueIndex": self.current,
            "positionMs": self.position_ms, "durationMs": self.duration_ms, "volume": self.volume, "muted": self.muted,
            "error": self.last_error, "localOnly": true,
        })
    }

    /// Dispatch one JSON command (same naming style as the desktop protocol where practical).
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, ApiError> {
        let p = if params.is_null() { json!({}) } else { params };
        if !p.is_object() { return Err(ApiError::invalid_params("params must be a JSON object")); }
        self.refresh_clock();
        match method {
            "mobile.getCapabilities" | "app.getCapabilities" => Ok(json!({
                "apiVersion": API_VERSION, "appVersion": MOBILE_CORE_VERSION, "name": "aero-mobile-core", "offlineOnly": true, "networkUsed": false, "desktopRequired": false,
                "localStorage": "SQLite WAL schema v4 in app-private directory", "incrementalScan": true, "autoOrganize": true, "hotIndex": true, "pinyin": true, "typoTolerance": true,
                "audio": { "available": self.engine.is_some(), "backend": self.engine.as_ref().map(|e| e.output_info().backend.clone()).unwrap_or_else(|| "unavailable".into()), "sharedMode": true, "error": self.audio_error },
                "roots": self.store.list_roots().map(|r| r.len()).unwrap_or(0), "indexGeneration": self.generation,
            })),
            "mobile.ping" | "app.ping" => Ok(json!({"pong": true, "nowMs": now_ms(), "appVersion": MOBILE_CORE_VERSION, "offlineOnly": true})),
            "mobile.sync" | "library.sync" => {
                let roots = p.get("roots").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect::<Vec<_>>());
                let full = p.get("full").and_then(|v| v.as_bool()).unwrap_or(false);
                self.sync(roots, full)
            }
            "mobile.autoOrganize" | "library.autoOrganize" => self.auto_organize(),
            "mobile.search" | "search.query" | "library.search" => {
                let q = p.get("query").and_then(|v| v.as_str()).unwrap_or("");
                let limit = p.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as u32;
                self.search(q, limit)
            }
            "library.listTracks" | "mobile.listTracks" => {
                let offset = p.get("offset").and_then(|v| v.as_u64()).unwrap_or(0).min(u32::MAX as u64) as u32;
                let limit = p.get("limit").and_then(|v| v.as_u64()).unwrap_or(200).clamp(1, 5000) as u32;
                let sort = p.get("sort").cloned().and_then(|v| serde_json::from_value::<SortField>(v).ok()).unwrap_or(SortField::Title);
                let order = p.get("order").cloned().and_then(|v| serde_json::from_value::<SortOrder>(v).ok()).unwrap_or(SortOrder::Asc);
                let page = self.store.page_tracks(&TrackQuery { sort, order, offset, limit, ..Default::default() }).map_err(map_store)?;
                to_value(&page)
            }
            "library.getTrack" => {
                let id = p.get("trackId").and_then(|v| v.as_str()).ok_or_else(|| ApiError::invalid_params("missing `trackId`"))?;
                self.store.get_track(&TrackId::from_raw(id)).map_err(map_store)?.ok_or_else(|| ApiError::not_found(format!("track {id} not found"))).and_then(|t| to_value(&t))
            }
            "library.getLyrics" => {
                let id = p.get("trackId").and_then(|v| v.as_str()).ok_or_else(|| ApiError::invalid_params("missing `trackId`"))?;
                let l = self.store.get_lyrics(&TrackId::from_raw(id)).map_err(map_store)?.unwrap_or_default();
                to_value(&l)
            }
            "library.favorite" | "favorites.set" => {
                let id = p.get("trackId").and_then(|v| v.as_str()).ok_or_else(|| ApiError::invalid_params("missing `trackId`"))?;
                let fav = p.get("favorite").and_then(|v| v.as_bool()).unwrap_or(true);
                let now_fav = self.store.set_favorite(&TrackId::from_raw(id), fav, now_ms()).map_err(map_store)?;
                self.rebuild_index();
                Ok(json!({"trackId": id, "favorite": now_fav}))
            }
            "library.getStats" | "mobile.getState" => {
                let stats = self.store.library_stats().map_err(map_store)?;
                let roots = self.store.list_roots().map_err(map_store)?;
                Ok(json!({"stats": stats, "roots": roots, "indexGeneration": self.generation, "index": self.index.stats(), "lastScan": self.last_scan, "offlineOnly": true, "desktopRequired": false}))
            }
            "playback.play" => {
                let ids: Vec<String> = p.get("trackIds").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
                if ids.is_empty() { return Err(ApiError::invalid_params("`trackIds` must be a non-empty array of local track ids")); }
                let start = p.get("startIndex").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                if start >= ids.len() { return Err(ApiError::invalid_params("startIndex out of range")); }
                self.queue = ids.into_iter().map(TrackId::from_raw).collect();
                self.current = Some(start);
                self.start_at(start, 0)?;
                Ok(self.playback_json())
            }
            "playback.getState" => Ok(self.playback_json()),
            "playback.pause" => { if self.status == PlaybackStatus::Playing { if let Some(e) = &self.engine { e.pause(); } self.status = PlaybackStatus::Paused; } Ok(self.playback_json()) }
            "playback.resume" => { if self.status == PlaybackStatus::Paused { let Some(e) = &self.engine else { return Err(ApiError::new(ErrorCode::AudioDeviceUnavailable, "audio output unavailable")); }; e.resume().map_err(map_audio)?; self.status = PlaybackStatus::Playing; } Ok(self.playback_json()) }
            "playback.stop" => { if let Some(e) = &self.engine { e.stop(); } self.status = PlaybackStatus::Stopped; self.position_ms = 0; self.current = None; Ok(self.playback_json()) }
            "playback.seek" => {
                if !matches!(self.status, PlaybackStatus::Playing | PlaybackStatus::Paused) { return Err(ApiError::new(ErrorCode::Conflict, "nothing is playing")); }
                let pos = p.get("positionMs").and_then(|v| v.as_u64()).unwrap_or(0).min(self.duration_ms.saturating_sub(1));
                if let Some(e) = &self.engine { e.seek(pos).map_err(map_audio)?; }
                self.position_ms = pos; Ok(self.playback_json())
            }
            "playback.next" | "playback.prev" => {
                let Some(idx) = self.current else { return Ok(self.playback_json()); };
                let next = if method == "playback.next" { if idx + 1 < self.queue.len() { Some(idx + 1) } else { None } } else if idx > 0 { Some(idx - 1) } else { None };
                match next { Some(n) => { self.start_at(n, 0)?; }, None => { self.position_ms = 0; if self.status == PlaybackStatus::Playing { if let Some(e) = &self.engine { e.seek(0).map_err(map_audio)?; } } } }
                Ok(self.playback_json())
            }
            "playback.setVolume" => {
                let v = p.get("volume").and_then(|x| x.as_f64()).ok_or_else(|| ApiError::invalid_params("`volume` must be a number in 0..=1"))?;
                if !(0.0..=1.0).contains(&v) || v.is_nan() { return Err(ApiError::invalid_params("`volume` must be in 0..=1")); }
                self.volume = v as f32; if let Some(e) = &self.engine { e.set_volume(self.volume); } Ok(self.playback_json())
            }
            "playback.setMuted" => { self.muted = p.get("muted").and_then(|x| x.as_bool()).unwrap_or(false); if let Some(e) = &self.engine { e.set_muted(self.muted); } Ok(self.playback_json()) }
            "playback.shutdown" | "mobile.shutdown" => { if let Some(e) = &self.engine { e.stop(); e.shutdown(); } self.status = PlaybackStatus::Stopped; Ok(json!({"shutdown": true})) }
            other => Err(ApiError::method_not_found(other)),
        }
    }
}

impl Drop for MobileCore { fn drop(&mut self) { if let Some(e) = &self.engine { e.stop(); e.shutdown(); } } }

// ------------------------------------------------------------------ C ABI
// Stable JSON-over-C boundary for Flutter/Dart FFI or any native mobile shell.

static VERSION_C: &[u8] = b"0.3.0\0";

/// Library version as a static NUL-terminated UTF-8 string (do not free).
#[no_mangle]
pub extern "C" fn aero_mobile_version() -> *const c_char { VERSION_C.as_ptr() as *const c_char }

/// Open (or create) the offline core. Returns NULL when `data_dir_utf8` is NULL/invalid or opening fails.
///
/// # Safety
/// `data_dir_utf8` must be a valid NUL-terminated UTF-8 C string for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn aero_mobile_open(data_dir_utf8: *const c_char) -> *mut std::ffi::c_void {
    if data_dir_utf8.is_null() { return std::ptr::null_mut(); }
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let Ok(s) = CStr::from_ptr(data_dir_utf8).to_str() else { return std::ptr::null_mut() };
        match MobileCore::open(Path::new(s)) { Ok(core) => Box::into_raw(Box::new(core)) as *mut std::ffi::c_void, Err(_) => std::ptr::null_mut() }
    }));
    result.unwrap_or(std::ptr::null_mut())
}

/// Close and free a core opened by [`aero_mobile_open`]. NULL is ignored.
///
/// # Safety
/// `core` must be NULL or a pointer returned by `aero_mobile_open` that has not been closed.
#[no_mangle]
pub unsafe extern "C" fn aero_mobile_close(core: *mut std::ffi::c_void) {
    if core.is_null() { return; }
    let _ = std::panic::catch_unwind(AssertUnwindSafe(|| { drop(Box::from_raw(core as *mut MobileCore)); }));
}

/// Call a JSON command. Returns a heap-allocated JSON string that the caller MUST release with
/// [`aero_mobile_free_string`]. Never panics across the FFI boundary.
///
/// # Safety
/// `core` must be a live handle from `aero_mobile_open`; `method_utf8` and `params_json_utf8`
/// must be valid NUL-terminated UTF-8 strings (params may be NULL for `{}`).
#[no_mangle]
pub unsafe extern "C" fn aero_mobile_call(core: *mut std::ffi::c_void, method_utf8: *const c_char, params_json_utf8: *const c_char) -> *mut c_char {
    let out = std::panic::catch_unwind(AssertUnwindSafe(|| {
        if core.is_null() || method_utf8.is_null() { return r#"{"ok":false,"error":{"code":"invalid_params","message":"null core or method","retryable":false}}"#.to_string(); }
        let Ok(method) = CStr::from_ptr(method_utf8).to_str() else { return r#"{"ok":false,"error":{"code":"invalid_params","message":"method is not UTF-8","retryable":false}}"#.to_string(); };
        let params: Value = if params_json_utf8.is_null() { json!({}) } else {
            match CStr::from_ptr(params_json_utf8).to_str().ok().and_then(|s| if s.trim().is_empty() { Some(json!({})) } else { serde_json::from_str::<Value>(s).ok() }) {
                Some(v) => v, None => return r#"{"ok":false,"error":{"code":"invalid_request","message":"params is not valid JSON","retryable":false}}"#.to_string(),
            }
        };
        let core_ref = &mut *(core as *mut MobileCore);
        match core_ref.call(method, params) {
            Ok(result) => serde_json::to_string(&json!({"ok": true, "result": result})).unwrap_or_else(|_| r#"{"ok":false,"error":{"code":"internal","message":"response serialization failed","retryable":false}}"#.to_string()),
            Err(e) => serde_json::to_string(&json!({"ok": false, "error": e})).unwrap_or_else(|_| r#"{"ok":false,"error":{"code":"internal","message":"error serialization failed","retryable":false}}"#.to_string()),
        }
    }));
    let text = out.unwrap_or_else(|_| r#"{"ok":false,"error":{"code":"internal","message":"panic caught at FFI boundary","retryable":false}}"#.to_string());
    CString::new(text).map(|c| c.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Free a string returned by [`aero_mobile_call`]. NULL is ignored.
///
/// # Safety
/// `s` must be NULL or a pointer previously returned by `aero_mobile_call` and not yet freed.
#[no_mangle]
pub unsafe extern "C" fn aero_mobile_free_string(s: *mut c_char) {
    if s.is_null() { return; }
    let _ = std::panic::catch_unwind(AssertUnwindSafe(|| { drop(CString::from_raw(s)); }));
}
