//! Settings / view / theme, library queries, roots, import, background scan
//! orchestration and cache management.

use std::path::Path;

use aero_core::*;
use aero_scanner::{ScanEvent, ScanProgress, ScanRequest, ScanSettings, ScanSummary, TagOptions};
use aero_store::{LibraryStats, Page, TrackQuery};
use base64::Engine as _;
use serde_json::{json, Value};

use crate::{abs_string, is_hex_color, json_merge, map_store, now_ms, Inner, Params};

fn to_value<T: serde::Serialize>(v: &T) -> Result<Value, ApiError> {
    serde_json::to_value(v).map_err(crate::json_err)
}

/// Result of importing files (also used by `playback.play {paths}`).
pub(crate) struct ImportResult {
    pub tracks: Vec<Track>,
    pub failed: Vec<ImportFailure>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportFailure {
    pub path: String,
    pub error: String,
}

impl Inner {
    // ==================================================== settings / view

    pub(crate) fn h_settings_update(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let patch = p.obj("patch")?;
        let patch_val = Value::Object(patch);
        let mut merged = serde_json::to_value(&self.settings).map_err(crate::json_err)?;
        json_merge(&mut merged, &patch_val);
        let updated: AppSettings = serde_json::from_value(merged)
            .map_err(|e| ApiError::invalid_params(format!("invalid settings patch: {e}")))?;

        // --- validation
        if !is_hex_color(&updated.ui.accent) {
            return Err(ApiError::invalid_params("`ui.accent` must be a #RRGGBB colour"));
        }
        if updated.ui.language.trim().is_empty() {
            return Err(ApiError::invalid_params("`ui.language` must not be empty"));
        }
        if !(4..=4096).contains(&updated.library.cover_cache_max_mb) {
            return Err(ApiError::invalid_params("`library.coverCacheMaxMb` must be within 4..=4096"));
        }
        if updated.library.max_consecutive_failures > 100 {
            return Err(ApiError::invalid_params("`library.maxConsecutiveFailures` must be within 0..=100"));
        }
        if !(8..=16384).contains(&updated.storage.cache_max_mb) {
            return Err(ApiError::invalid_params("`storage.cacheMaxMb` must be within 8..=16384"));
        }
        self.settings = updated;
        self.commit_state(now);
        Ok(to_value(&self.settings)?)
    }

    pub(crate) fn h_view_set(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        if !p.has("filter") && !p.has("sort") && !p.has("order") {
            return Ok(to_value(&self.view)?);
        }
        let mut view = self.view.clone();
        if let Some(filter) = p.parse_opt::<LibraryFilter>("filter")? {
            view.filter = filter;
        }
        if let Some(sort) = p.parse_opt::<SortField>("sort")? {
            view.sort = sort;
        }
        if let Some(order) = p.parse_opt::<SortOrder>("order")? {
            view.order = order;
        }
        self.view = view;
        self.commit_state(now);
        Ok(to_value(&self.view)?)
    }

    pub(crate) fn h_ui_set_theme(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let mode: ThemeMode = p.parse("mode")?;
        let accent = p.opt_str("accent")?;
        if let Some(a) = &accent {
            if !is_hex_color(a) {
                return Err(ApiError::invalid_params("`accent` must be a #RRGGBB colour"));
            }
        }
        let reduce_motion = p.opt_bool("reduceMotion")?;
        self.settings.ui.theme = mode;
        if let Some(a) = accent {
            self.settings.ui.accent = a;
        }
        if let Some(r) = reduce_motion {
            self.settings.ui.reduce_motion = r;
        }
        self.commit_state(now);
        Ok(to_value(&self.settings.ui)?)
    }

    // ============================================================ roots

    pub(crate) fn h_library_add_root(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let path = p.str("path")?;
        if path.trim().is_empty() {
            return Err(ApiError::invalid_params("`path` must not be empty"));
        }
        let abs = abs_string(path.trim());
        let pb = Path::new(&abs);
        if !pb.exists() {
            return Err(ApiError::invalid_params(format!("path does not exist: {abs}")));
        }
        if !pb.is_dir() {
            return Err(ApiError::invalid_params(format!("path is not a directory: {abs}")));
        }
        let folder = self.store.upsert_root(&abs, now).map_err(|e| map_store(e, "add root"))?;
        self.commit_library(now);
        Ok(to_value(&folder)?)
    }

    pub(crate) fn h_library_remove_root(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let id = FolderId::from_raw(p.str("folderId")?);
        let folder = self.store.get_folder(&id).map_err(|e| map_store(e, "get root"))?;
        let Some(folder) = folder else {
            return Err(ApiError::not_found(format!("folder {id} not found")));
        };
        if !folder.is_root {
            return Err(ApiError::invalid_params("only authorized roots can be removed"));
        }
        let offline = self.store.remove_root(&id, now).map_err(|e| map_store(e, "remove root"))?;
        self.commit_library(now);
        Ok(json!({"removed": true, "offlineTracks": offline}))
    }

    pub(crate) fn h_library_list_roots(&mut self, _p: &Params, _now: i64) -> Result<Value, ApiError> {
        let items = self.store.list_roots().map_err(|e| map_store(e, "list roots"))?;
        Ok(json!({"items": items}))
    }

    // ============================================================ scan

    pub(crate) fn h_library_scan(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let full = p.opt_bool("full")?.unwrap_or(false);
        let roots = p.opt_str_vec("roots")?;
        if self.scan_running {
            return Err(ApiError::new(ErrorCode::ScanInProgress, "a scan is already running")
                .with_details(json!({"jobId": self.scan_job_id})));
        }
        let all_roots = self.store.list_roots().map_err(|e| map_store(e, "list roots"))?;
        if all_roots.is_empty() {
            return Err(ApiError::new(ErrorCode::Conflict, "no authorized library root; add one with library.addRoot first"));
        }
        let root_ids: Vec<FolderId> = match roots {
            None => all_roots.iter().map(|r| r.id.clone()).collect(),
            Some(list) => {
                if list.is_empty() {
                    return Err(ApiError::invalid_params("`roots` must not be empty when provided"));
                }
                let mut out = Vec::new();
                for raw in list {
                    let fid = FolderId::from_raw(raw.clone());
                    match all_roots.iter().find(|r| r.id == fid) {
                        Some(_) => out.push(fid),
                        None => {
                            return Err(ApiError::new(ErrorCode::RootNotAuthorized, format!("root {raw} is not an authorized library root"))
                                .with_details(json!({"folderId": raw})))
                        }
                    }
                }
                out
            }
        };
        let settings = ScanSettings {
            legacy_encoding_detection: self.settings.library.legacy_encoding_detection,
            follow_symlinks: self.settings.library.follow_symlinks,
            cover_cache_max_bytes: self.settings.library.cover_cache_max_mb as u64 * 1024 * 1024,
            max_cover_bytes: 8 * 1024 * 1024,
        };
        let request = ScanRequest {
            db_path: self.db_path.clone(),
            covers_dir: self.covers_dir.clone(),
            root_ids: Some(root_ids),
            force_full: full,
            settings,
        };
        let handle = aero_scanner::start_scan(request).map_err(|e| ApiError::internal(format!("failed to start scan: {e}")))?;
        let job_id = handle.job_id.clone();
        self.scan_rx = Some(handle.events);
        self.scan_join = handle.join;
        self.scan_cancel = Some(handle.cancel);
        self.scan_running = true;
        self.scan_job_id = Some(job_id.clone());
        self.scan_progress = some_progress(&job_id);
        self.last_progress_ms = now;
        Ok(json!({"jobId": job_id, "state": "running"}))
    }

    pub(crate) fn h_library_scan_status(&mut self, _p: &Params, _now: i64) -> Result<Value, ApiError> {
        let mut v = json!({"running": self.scan_running});
        if let Some(id) = &self.scan_job_id {
            v["jobId"] = json!(id);
        }
        if let Some(pr) = &self.scan_progress {
            v["progress"] = to_value(pr)?;
        }
        if let Some(sm) = &self.last_summary {
            v["lastSummary"] = to_value(sm)?;
        }
        Ok(v)
    }

    pub(crate) fn h_library_cancel_scan(&mut self, _p: &Params, _now: i64) -> Result<Value, ApiError> {
        if let Some(c) = &self.scan_cancel {
            if self.scan_running {
                c.store(true, std::sync::atomic::Ordering::SeqCst);
                return Ok(json!({"cancelling": true}));
            }
        }
        Ok(json!({"cancelling": false}))
    }

    /// Drain scanner events, update scan state, re-open the DB connection when
    /// the scan finished (to see WAL commits deterministically) and emit events.
    pub(crate) fn drain_scan_events(&mut self, now: i64) {
        let Some(rx) = self.scan_rx.as_ref() else { return };
        let mut completed: Option<ScanSummary> = None;
        let mut progress: Option<ScanProgress> = None;
        loop {
            match rx.try_recv() {
                Ok(ScanEvent::Progress(p)) => {
                    progress = Some(p);
                }
                Ok(ScanEvent::Completed(s)) => {
                    completed = Some(s);
                }
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    if completed.is_none() && self.scan_running {
                        let job = self.scan_job_id.clone().unwrap_or_default();
                        completed = Some(ScanSummary {
                            job_id: job,
                            state: "failed".into(),
                            started_at_ms: 0,
                            finished_at_ms: now,
                            duration_ms: 0,
                            total_files: 0,
                            added: 0,
                            updated: 0,
                            restored: 0,
                            unchanged: 0,
                            offline: 0,
                            missing: 0,
                            failed: 0,
                            skipped: 0,
                            covers_extracted: 0,
                            roots: vec![],
                            error: Some("scanner terminated unexpectedly".into()),
                        });
                    }
                    break;
                }
            }
        }
        if let Some(p) = progress {
            let emit = self.last_progress_ms == 0 || now - self.last_progress_ms >= 150;
            self.scan_progress = Some(p.clone());
            if emit {
                self.last_progress_ms = now;
                if let Ok(v) = to_value(&p) {
                    self.push_event(events::SCAN_PROGRESS, v);
                }
            }
        }
        if let Some(s) = completed {
            if let Ok(v) = to_value(&s) {
                self.push_event(events::SCAN_COMPLETED, v.clone());
                self.scan_progress = Some(ScanProgress {
                    job_id: s.job_id.clone(),
                    phase: s.state.clone(),
                    scanned: s.total_files,
                    total: Some(s.total_files),
                    added: s.added,
                    updated: s.updated,
                    restored: s.restored,
                    unchanged: s.unchanged,
                    offline: s.offline,
                    missing: s.missing,
                    failed: s.failed,
                    current_path: None,
                });
                self.last_summary = Some(s);
            }
            // Join the scanner thread (it has already sent its final event).
            if let Some(j) = self.scan_join.take() {
                let _ = j.join();
            }
            self.scan_rx = None;
            self.scan_cancel = None;
            self.scan_running = false;
            // Refresh our SQLite connection so new WAL pages are definitely visible.
            if let Ok(fresh) = aero_store::Store::open(&self.db_path) {
                self.store = fresh;
            }
            self.rebuild_search_index();
            self.commit_library(now);
        }
    }

    // ===================================================== import files

    /// Import explicit audio files (single-file library import). Each file's
    /// parent directory is ensured to be an authorized root.
    pub(crate) fn import_files(&mut self, paths: &[String], now: i64) -> ImportResult {
        let mut tracks = Vec::new();
        let mut failed = Vec::new();
        let mut any = false;
        let opts = TagOptions { legacy_encoding_detection: self.settings.library.legacy_encoding_detection };
        for raw in paths {
            let abs = abs_string(raw.trim());
            let pb = Path::new(&abs);
            if raw.trim().is_empty() || !pb.is_file() {
                failed.push(ImportFailure { path: raw.clone(), error: "file does not exist or is not a regular file".into() });
                continue;
            }
            let Some(parent) = pb.parent() else {
                failed.push(ImportFailure { path: raw.clone(), error: "file has no parent directory".into() });
                continue;
            };
            let parent_str = parent.to_string_lossy().to_string();
            let folder = match self.store.upsert_root(&parent_str, now) {
                Ok(f) => f,
                Err(e) => {
                    failed.push(ImportFailure { path: raw.clone(), error: format!("cannot add root: {e}") });
                    continue;
                }
            };
            match aero_scanner::parse_and_store_file(
                &mut self.store,
                &self.covers_dir,
                pb,
                &folder.id,
                &opts,
                now,
            ) {
                Ok((_parsed, outcome)) => {
                    match self.store.get_track(&outcome.track_id) {
                        Ok(Some(t)) => tracks.push(t),
                        _ => failed.push(ImportFailure { path: raw.clone(), error: "track was stored but could not be read back".into() }),
                    }
                    any = true;
                }
                Err(e) => {
                    failed.push(ImportFailure { path: raw.clone(), error: e.to_string() });
                }
            }
        }
        if any {
            self.rebuild_search_index();
            self.commit_library(now);
        }
        ImportResult { tracks, failed }
    }

    pub(crate) fn h_library_import_files(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let paths = p.str_vec("paths")?;
        if paths.is_empty() {
            return Err(ApiError::invalid_params("`paths` must not be empty"));
        }
        let res = self.import_files(&paths, now);
        let imported = res.tracks.len() as u32;
        Ok(json!({"tracks": res.tracks, "failed": res.failed, "imported": imported}))
    }

    // ===================================================== library reads

    fn track_query_from(&self, p: &Params) -> Result<TrackQuery, ApiError> {
        let filter = p.parse_opt::<LibraryFilter>("filter")?.unwrap_or_else(|| self.view.filter.clone());
        let sort = p.parse_opt::<SortField>("sort")?.unwrap_or(self.view.sort);
        let order = p.parse_opt::<SortOrder>("order")?.unwrap_or(self.view.order);
        let offset = p.u32_or("offset", 0)?;
        let limit = p.u32_or("limit", 200)?.min(5000);
        Ok(TrackQuery { filter, sort, order, offset, limit })
    }

    pub(crate) fn h_library_list_tracks(&mut self, p: &Params) -> Result<Value, ApiError> {
        let q = self.track_query_from(p)?;
        let page: Page<Track> = self.store.page_tracks(&q).map_err(|e| map_store(e, "list tracks"))?;
        to_value(&page)
    }

    pub(crate) fn h_library_get_track(&mut self, p: &Params) -> Result<Value, ApiError> {
        let id = TrackId::from_raw(p.str("trackId")?);
        match self.store.get_track(&id).map_err(|e| map_store(e, "get track"))? {
            Some(t) => to_value(&t),
            None => Err(ApiError::not_found(format!("track {id} not found"))),
        }
    }

    pub(crate) fn h_library_search(&mut self, p: &Params) -> Result<Value, ApiError> {
        let query = p.str("query")?;
        let limit = p.u32_or("limit", 50)?.min(500);
        let offset = p.u32_or("offset", 0)?;
        let _ = Page::<Track>::empty(offset, limit);
        self.library_search_v2(&query, limit, offset)
    }

    pub(crate) fn h_library_list_albums(&mut self, p: &Params) -> Result<Value, ApiError> {
        let offset = p.u32_or("offset", 0)?;
        let limit = p.u32_or("limit", 200)?.min(5000);
        let page = self.store.list_albums(offset, limit).map_err(|e| map_store(e, "list albums"))?;
        to_value(&page)
    }

    pub(crate) fn h_library_get_album(&mut self, p: &Params) -> Result<Value, ApiError> {
        let id = AlbumId::from_raw(p.str("albumId")?);
        let album = self.store.get_album(&id).map_err(|e| map_store(e, "get album"))?;
        let Some(album) = album else {
            return Err(ApiError::not_found(format!("album {id} not found")));
        };
        let tracks = self.store.list_album_tracks(&id).map_err(|e| map_store(e, "album tracks"))?;
        Ok(json!({"album": album, "tracks": tracks}))
    }

    pub(crate) fn h_library_list_artists(&mut self, p: &Params) -> Result<Value, ApiError> {
        let offset = p.u32_or("offset", 0)?;
        let limit = p.u32_or("limit", 200)?.min(5000);
        let page = self.store.list_artists(offset, limit).map_err(|e| map_store(e, "list artists"))?;
        to_value(&page)
    }

    pub(crate) fn h_library_get_artist(&mut self, p: &Params) -> Result<Value, ApiError> {
        let id = ArtistId::from_raw(p.str("artistId")?);
        let artist = self.store.get_artist(&id).map_err(|e| map_store(e, "get artist"))?;
        let Some(artist) = artist else {
            return Err(ApiError::not_found(format!("artist {id} not found")));
        };
        let albums = self.store.list_artist_albums(&id).map_err(|e| map_store(e, "artist albums"))?;
        let tracks = self.store.list_artist_tracks(&id).map_err(|e| map_store(e, "artist tracks"))?;
        Ok(json!({"artist": artist, "albums": albums, "tracks": tracks}))
    }

    pub(crate) fn h_library_get_lyrics(&mut self, p: &Params) -> Result<Value, ApiError> {
        let id = TrackId::from_raw(p.str("trackId")?);
        let track = self.store.get_track(&id).map_err(|e| map_store(e, "get track"))?;
        let Some(track) = track else {
            return Err(ApiError::not_found(format!("track {id} not found")));
        };
        let lyrics = if track.lyrics_available {
            self.store.get_lyrics(&id).map_err(|e| map_store(e, "get lyrics"))?.unwrap_or_default()
        } else {
            Lyrics::default()
        };
        to_value(&lyrics)
    }

    pub(crate) fn h_library_get_cover(&mut self, p: &Params) -> Result<Value, ApiError> {
        let id = CoverId::from_raw(p.str("coverId")?);
        let Some(rec) = self.store.cover_record(&id).map_err(|e| map_store(e, "cover record"))? else {
            return Err(ApiError::not_found(format!("cover {id} not found")));
        };
        let rel = rec.cache_rel_path.clone();
        let path = if Path::new(&rel).is_absolute() { std::path::PathBuf::from(&rel) } else { self.covers_dir.join(&rel) };
        let bytes = self.read_cover_cached(&id.0, &path).map_err(|e| {
            ApiError::not_found(format!("cover file for {id} is not in the cache: {e}")).with_details(json!({"coverId": id, "path": path.to_string_lossy()}))
        })?;
        let _ = self.store.touch_cover(&id, now_ms());
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(json!({"id": id, "mime": rec.mime, "byteSize": rec.byte_size, "dataBase64": data}))
    }

    pub(crate) fn h_library_get_stats(&mut self, _p: &Params) -> Result<Value, ApiError> {
        let stats: LibraryStats = self.store.library_stats().map_err(|e| map_store(e, "stats"))?;
        let mut value = to_value(&stats)?;
        let counts = self.store.media_kind_counts().map_err(|e| map_store(e, "media kind stats"))?;
        value["mediaKinds"] = serde_json::to_value(counts).map_err(crate::json_err)?;
        Ok(value)
    }

    pub(crate) fn h_source_list(&mut self, _p: &Params) -> Result<Value, ApiError> {
        let items = self.store.list_sources().map_err(|e| map_store(e, "sources"))?;
        Ok(json!({"items": items}))
    }

    // ============================================================= cache

    pub(crate) fn h_cache_stats(&mut self, _p: &Params) -> Result<Value, ApiError> {
        let covers = self.store.cover_stats().map_err(|e| map_store(e, "cover stats"))?;
        let (files, bytes) = dir_stats(&self.covers_dir);
        let (mem, hits, misses, evictions) = self.artwork_memory_stats();
        Ok(json!({
            "coversDir": self.covers_dir.to_string_lossy(),
            "files": files,
            "bytes": bytes,
            "maxBytes": self.settings.library.cover_cache_max_mb as u64 * 1024 * 1024,
            "covers": covers.count,
            "coversBytes": covers.total_bytes,
            "memoryBytes": mem, "memoryHits": hits, "memoryMisses": misses, "evictions": evictions,
            "memoryMaxBytes": 32 * 1024 * 1024,
        }))
    }

    pub(crate) fn h_cache_clear(&mut self, _p: &Params, now: i64) -> Result<Value, ApiError> {
        let recs = self.store.list_lru_covers(u32::MAX).map_err(|e| map_store(e, "list covers"))?;
        let mut removed = 0u32;
        let mut freed = 0u64;
        for rec in recs {
            let rel = rec.cache_rel_path.clone();
            let path = if Path::new(&rel).is_absolute() { std::path::PathBuf::from(&rel) } else { self.covers_dir.join(&rel) };
            if let Ok(meta) = std::fs::metadata(&path) {
                if std::fs::remove_file(&path).is_ok() {
                    removed += 1;
                    freed += meta.len();
                }
            }
            let _ = self.store.delete_cover(&rec.id);
        }
        // Sweep stray files not tracked in the DB.
        self.clear_artwork_memory();
        if let Ok(rd) = std::fs::read_dir(&self.covers_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_file() && std::fs::remove_file(&p).is_ok() {
                    removed += 1;
                }
            }
        }
        self.commit_library(now);
        Ok(json!({"removedFiles": removed, "freedBytes": freed}))
    }
}

fn some_progress(job_id: &str) -> Option<ScanProgress> {
    Some(ScanProgress {
        job_id: job_id.to_string(),
        phase: "discovering".into(),
        scanned: 0,
        total: None,
        added: 0,
        updated: 0,
        restored: 0,
        unchanged: 0,
        offline: 0,
        missing: 0,
        failed: 0,
        current_path: None,
    })
}

fn dir_stats(dir: &Path) -> (u32, u64) {
    let mut files = 0u32;
    let mut bytes = 0u64;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for ent in rd.flatten() {
            if let Ok(meta) = ent.metadata() {
                if meta.is_file() {
                    files += 1;
                    bytes += meta.len();
                }
            }
        }
    }
    (files, bytes)
}
