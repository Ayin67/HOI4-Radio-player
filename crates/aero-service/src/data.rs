//! Round-3 data resilience: integrity, backup/restore, export/import and state reload.

use std::path::Path;

use aero_core::*;
use aero_store::{ImportMode, ImportOptions, Store};
use serde_json::{json, Value};

use crate::{kv_json, map_store, now_ms, Params};

/// Must stay in sync with `aero_store::transfer::MAX_BUNDLE_BYTES`. The previous
/// 64 MiB cap was below the size of Aero's own 200k-track export (~109 MiB).
pub(crate) const MAX_BUNDLE_BYTES: u64 = 256 * 1024 * 1024;

impl super::Inner {
    /// Rehydrate every piece of authoritative in-memory state from SQLite after an
    /// import or live restore. Stops any active audio first; rebuilds the hot index.
    pub(crate) fn reload_from_store(&mut self, now: i64) {
        if let Some(eng) = &self.engine { eng.stop(); }
        self.engine_next = None;
        self.engine_track = None;
        self.engine_generation = 0;
        self.session = None;
        self.remote_playing = None;
        self.cancel_sleep_for_stop();
        self.settings = kv_json(&self.store, "state.settings").unwrap_or_default();
        self.view = kv_json(&self.store, "state.view").unwrap_or_default();
        self.library_revision = kv_json(&self.store, "state.libraryRevision").unwrap_or(0);
        let queue_snapshot: QueueSnapshot = kv_json(&self.store, "state.queue").unwrap_or_default();
        self.queue = Queue::from_snapshot(queue_snapshot);
        self.eq_state = crate::dsp::parse_eq(self.store.get_kv("state.equalizer").ok().flatten().as_deref());
        self.replay_gain = kv_json(&self.store, "state.replayGain").unwrap_or_default();
        self.transition = kv_json(&self.store, "state.transition").unwrap_or_default();
        self.personalization = kv_json(&self.store, "state.personalization").unwrap_or_default();
        if let Some(eng) = &self.engine {
            eng.set_equalizer(self.eq_state.gains_db, self.eq_state.preamp_db, self.eq_state.enabled, self.eq_state.bypassed);
            eng.set_transition(self.transition.clone());
        }
        let persisted: Option<crate::PersistedPlayback> = kv_json(&self.store, "state.playback");
        let mut playback = PlaybackState::default();
        playback.volume = crate::clamp01(persisted.as_ref().map(|p| p.volume).unwrap_or(0.8));
        playback.muted = persisted.as_ref().map(|p| p.muted).unwrap_or(false);
        playback.mode = self.queue.mode();
        if let Some(tid) = self.queue.current_track().cloned() {
            let track = self.store.get_track(&tid).ok().flatten();
            playback.duration_ms = track.as_ref().map(|t| t.duration_ms).unwrap_or(0);
            let active = persisted.as_ref().map(|p| p.active && p.track_id.as_ref() == Some(&tid)).unwrap_or(false);
            playback.track_id = Some(tid);
            playback.status = if active { PlaybackStatus::Paused } else { PlaybackStatus::Stopped };
            if active { playback.position_ms = crate::clamp_position(persisted.as_ref().map(|p| p.position_ms).unwrap_or(0), playback.duration_ms); }
        }
        self.playback = playback;
        if let Some(eng) = &self.engine { eng.set_volume(self.playback.volume); eng.set_muted(self.playback.muted); }
        self.auth = AuthState::default();
        self.search_index = crate::search::build_search_index(&self.store);
        self.search_generation = self.search_generation.wrapping_add(1);
        self.search_built_at_ms = now;
        self.search_last_rebuild_ms = 0;
        self.search_snapshot_dirty = true;
        self.search_snapshot_meta = None;
        self.search_open_outcome = None;
        self.dup_cache = None;
        self.pending_edits.clear();
        self.artwork_cache.clear();
        self.artwork_tick = 0;
        self.personalize_sessions.clear();
        self.scan_progress = None;
        self.last_summary = None;
        self.last_lyric_track = None;
        self.dirty = true;
    }

    pub(crate) fn h_data_integrity(&mut self) -> Result<Value, ApiError> {
        let r = self.store.integrity_check().map_err(|e| map_store(e, "integrity check"))?;
        serde_json::to_value(r).map_err(crate::json_err)
    }

    pub(crate) fn h_data_checkpoint(&mut self) -> Result<Value, ApiError> {
        let r = self.store.checkpoint().map_err(|e| map_store(e, "checkpoint"))?;
        serde_json::to_value(r).map_err(crate::json_err)
    }

    pub(crate) fn backups_dir(&self) -> std::path::PathBuf { self.data_dir.join("backups") }

    pub(crate) fn h_data_backup(&mut self, p: &Params<'_>, now: i64) -> Result<Value, ApiError> {
        let label = p.opt_str("label")?.unwrap_or_else(|| "manual".to_string());
        if label.chars().count() > 80 { return Err(ApiError::invalid_params("backup label must be at most 80 characters")); }
        let dir = self.backups_dir();
        std::fs::create_dir_all(&dir).map_err(|e| ApiError::new(ErrorCode::StorageError, format!("cannot create backups dir: {e}")))?;
        let info = self.store.create_backup(&dir, &label, now).map_err(|e| map_store(e, "create backup"))?;
        Ok(json!({"backup": info, "backupsDir": dir.to_string_lossy()}))
    }

    pub(crate) fn h_data_list_backups(&mut self) -> Result<Value, ApiError> {
        let dir = self.backups_dir();
        let items = Store::list_backups(&dir).map_err(|e| map_store(e, "list backups"))?;
        Ok(json!({"items": items, "total": items.len(), "backupsDir": dir.to_string_lossy()}))
    }

    pub(crate) fn h_data_export(&mut self, p: &Params<'_>, now: i64) -> Result<Value, ApiError> {
        let overwrite = p.opt_bool("overwrite")?.unwrap_or(false);
        let abs = p.opt_str("path")?.map(|path| crate::path_absolutize(Path::new(&path)));
        if let Some(ref abs) = abs {
            if abs.exists() && !overwrite {
                return Err(ApiError::new(
                    ErrorCode::Conflict,
                    format!("export destination already exists: {}", abs.display()),
                ));
            }
        }
        let bundle = self.store.export_bundle(now).map_err(|e| map_store(e, "export bundle"))?;
        if let Some(abs) = abs {
            if let Some(parent) = abs.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        ApiError::new(ErrorCode::StorageError, format!("cannot create export dir: {e}"))
                    })?;
                }
            }
            let data = serde_json::to_vec_pretty(&bundle).map_err(crate::json_err)?;
            let tmp = abs.with_extension(format!("json.{}.tmp", std::process::id()));
            std::fs::write(&tmp, &data).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                ApiError::new(ErrorCode::StorageError, format!("cannot write export file: {e}"))
            })?;
            if abs.exists() && !overwrite {
                let _ = std::fs::remove_file(&tmp);
                return Err(ApiError::new(
                    ErrorCode::Conflict,
                    format!("export destination already exists: {}", abs.display()),
                ));
            }
            std::fs::rename(&tmp, &abs).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                ApiError::new(ErrorCode::StorageError, format!("cannot finalize export file: {e}"))
            })?;
        }
        Ok(bundle)
    }

    pub(crate) fn h_data_import(&mut self, p: &Params<'_>, now: i64) -> Result<Value, ApiError> {
        if self.scan_running { return Err(ApiError::new(ErrorCode::Conflict, "cannot import while a library scan is running")); }
        let bundle: Value = if let Some(b) = p.raw("bundle") {
            if !b.is_object() { return Err(ApiError::invalid_params("`bundle` must be an object")); }
            b.clone()
        } else if let Some(path) = p.opt_str("path")? {
            let abs = crate::path_absolutize(Path::new(&path));
            let meta = std::fs::metadata(&abs).map_err(|e| ApiError::invalid_params(format!("cannot read bundle file: {e}")))?;
            if meta.len() > MAX_BUNDLE_BYTES { return Err(ApiError::invalid_params(format!("bundle file exceeds {} MiB limit", MAX_BUNDLE_BYTES / (1024 * 1024)))); }
            let bytes = std::fs::read(&abs).map_err(|e| ApiError::invalid_params(format!("cannot read bundle file: {e}")))?;
            serde_json::from_slice(&bytes).map_err(|e| ApiError::invalid_params(format!("bundle file is not valid JSON: {e}")))?
        } else { return Err(ApiError::invalid_params("provide `bundle` (object) or `path` (JSON file)")); };
        let mode = match p.opt_str("mode")?.unwrap_or_else(|| "merge".to_string()).as_str() {
            "merge" => ImportMode::Merge,
            "replace" => ImportMode::Replace,
            other => return Err(ApiError::invalid_params(format!("unknown import mode `{other}` (expected merge or replace)"))),
        };
        let dry_run = p.opt_bool("dryRun")?.unwrap_or(false);
        let report = self.store.import_bundle(&bundle, now, ImportOptions { mode, dry_run }).map_err(|e| map_store(e, "import bundle"))?;
        if !dry_run {
            self.reload_from_store(now);
            self.commit_library(now);
            self.commit_state(now);
        }
        Ok(json!({"dryRun": dry_run, "applied": !dry_run, "report": report, "libraryRevision": self.library_revision}))
    }
}

impl super::AeroService {
    /// Live restore from a verified backup without requiring a process restart.
    /// Serialized with all other state mutations through the inner lock; network
    /// workers are idle for this operation (data restore is not concurrent with searches).
    pub(crate) fn h_data_restore(&self, params: &Value) -> Result<Value, ApiError> {
        let p_value = if params.is_null() { json!({}) } else { params.clone() };
        if !p_value.is_object() { return Err(ApiError::invalid_params("params must be a JSON object")); }
        let p = Params::new(&p_value);
        let backup_id = p.str("backupId")?;
        let mut inner = self.inner.lock().map_err(|_| ApiError::internal("service state lock poisoned"))?;
        if inner.scan_running { return Err(ApiError::new(ErrorCode::Conflict, "cannot restore while a library scan is running")); }
        let now = now_ms();
        let dir = inner.backups_dir();
        let report = inner.store.restore_backup_online(&dir, &backup_id, now).map_err(|e| map_store(e, "restore backup"))?;
        inner.reload_from_store(now);
        inner.commit_library(now);
        inner.commit_state(now);
        drop(inner);
        let hub = self.remote.reload_from_store();
        let mut v = serde_json::to_value(&report).map_err(crate::json_err)?;
        v["restored"] = json!(true);
        v["restartRequired"] = json!(false);
        v["sourceHubReloaded"] = json!(hub.is_ok());
        Ok(v)
    }

    /// Restore the newest backup that passes verification (online variant: the
    /// running service's database is still open, so damaged candidates are skipped).
    pub(crate) fn h_data_recover_latest(&self, params: &Value) -> Result<Value, ApiError> {
        let p_value = if params.is_null() { json!({}) } else { params.clone() };
        let p = Params::new(&p_value);
        let mut inner = self.inner.lock().map_err(|_| ApiError::internal("service state lock poisoned"))?;
        if inner.scan_running { return Err(ApiError::new(ErrorCode::Conflict, "cannot restore while a library scan is running")); }
        let dir = inner.backups_dir();
        let mut backups = Store::list_backups(&dir).map_err(|e| map_store(e, "list backups"))?;
        backups.sort_by(|a, b| b.created_at_ms.cmp(&a.created_at_ms).then_with(|| b.id.cmp(&a.id)));
        if backups.is_empty() { return Err(ApiError::not_found("no backups available for recovery")); }
        let now = now_ms();
        let mut rejected = Vec::new();
        for info in &backups {
            match inner.store.restore_backup_online(&dir, &info.id, now) {
                Ok(report) => {
                    inner.reload_from_store(now);
                    inner.commit_library(now);
                    inner.commit_state(now);
                    drop(inner);
                    let hub = self.remote.reload_from_store();
                    let mut v = serde_json::to_value(&report).map_err(crate::json_err)?;
                    v["restored"] = json!(true); v["restartRequired"] = json!(false); v["sourceHubReloaded"] = json!(hub.is_ok());
                    v["rejectedCandidates"] = json!(rejected);
                    return Ok(v);
                }
                Err(e) => rejected.push(json!({"backupId": info.id, "error": format!("{e}")})),
            }
        }
        Err(ApiError::new(ErrorCode::StorageError, format!("no valid backup could be restored ({} rejected)", rejected.len())).with_details(json!({"rejected": rejected})))
    }
}
