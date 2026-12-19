//! # aero-service
//!
//! The authoritative state service (single source of truth) for Aero Music.
//!
//! * Owns the [`Queue`], [`PlaybackState`], [`AppSettings`], view filter, auth
//!   state and library revision.
//! * Orchestrates the real audio engine ([`aero_audio::AudioEngine`]), the
//!   SQLite store ([`aero_store::Store`]) and the background scanner.
//! * Exposes a transport-neutral JSON API: [`AeroService::dispatch`] handles a
//!   request method + params and returns a JSON result or [`ApiError`];
//!   [`AeroService::pump`] drains asynchronous engine/scan events for broadcast.
//!
//! Transports (`aero-daemon`: stdio JSONL and TCP loopback) are thin shells
//! around this type. Tests may drive [`AeroService`] in-process.

mod collections;
mod dsp;
mod library;
mod params;
mod playback;
mod search;
mod lyrics;
mod smart;
mod artwork;
mod collections_extra;
mod personalize;
mod sources;
mod data;
mod smtc;

use std::path::{Path, PathBuf};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use aero_audio::{AudioEngine, AudioError, AudioErrorKind};
use aero_audio::TransitionConfig;
use aero_dsp::ReplayGainConfig;
use aero_core::*;
use aero_scanner::{ScanEvent, ScanProgress, ScanSummary};
use aero_store::{Store, StoreError};
use aero_sources::SourceHub;
use crossbeam_channel::Receiver;
use rand::rngs::StdRng;
use rand::SeedableRng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

pub(crate) use params::Params;

/// Current wall clock in Unix milliseconds.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Default application data directory:
/// 1. `AERO_DATA_DIR` environment variable if set and non-empty;
/// 2. `%LOCALAPPDATA%\AeroMusic\data` on Windows;
/// 3. `~/.local/share/aero-music` on other platforms.
pub fn default_data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("AERO_DATA_DIR") {
        if !v.trim().is_empty() {
            return PathBuf::from(v);
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            if !local.trim().is_empty() {
                return PathBuf::from(local).join("AeroMusic").join("data");
            }
        }
        PathBuf::from("AeroMusic").join("data")
    }
    #[cfg(not(windows))]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".local").join("share").join("aero-music");
        }
        PathBuf::from("aero-music-data")
    }
}

/// Path of the runtime discovery file written by a TCP daemon.
pub fn runtime_file(data_dir: &Path) -> PathBuf {
    data_dir.join("runtime.json")
}

/// An event produced by the service, ready for a transport to stamp with
/// `seq` / `tsMs` and broadcast.
#[derive(Debug, Clone)]
pub struct OutgoingEvent {
    pub name: String,
    pub data: Value,
}

/// Persisted playback bits (volume, mute, position, whether a track was active).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct PersistedPlayback {
    pub volume: f32,
    pub muted: bool,
    pub position_ms: u64,
    pub track_id: Option<TrackId>,
    /// True if the last session was Playing or Paused (so we restore Paused at
    /// the saved position instead of Stopped).
    pub active: bool,
}

impl Default for PersistedPlayback {
    fn default() -> Self {
        Self { volume: 0.8, muted: false, position_ms: 0, track_id: None, active: false }
    }
}

/// State of the single real playback session for statistics accounting.
#[derive(Debug, Clone)]
pub(crate) struct PlaySession {
    pub track_id: TrackId,
    pub history_id: Option<i64>,
    pub duration_ms: u64,
    pub started_at_ms: i64,
    /// Audio-clock position at the last sample.
    pub last_clock_ms: u64,
    /// Total real listened time in this session.
    pub accumulated_ms: u64,
    /// Part of `accumulated_ms` not yet added to `tracks.played_ms`.
    pub unpersisted_ms: u64,
    pub counted: bool,
    pub completed: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct QueuedNext {
    pub track_id: TrackId,
    pub generation: u64,
}

/// Authoritative state container. Guarded by a mutex inside [`AeroService`].
pub(crate) struct Inner {
    pub(crate) store: Store,
    pub(crate) engine: Option<AudioEngine>,
    pub(crate) audio_error: Option<String>,
    pub(crate) rng: StdRng,
    pub(crate) queue: Queue,
    pub(crate) playback: PlaybackState,
    pub(crate) settings: AppSettings,
    pub(crate) view: ViewState,
    pub(crate) auth: AuthState,
    pub(crate) revision: u64,
    pub(crate) library_revision: u64,
    pub(crate) pending: Vec<OutgoingEvent>,
    pub(crate) dirty: bool,
    pub(crate) last_persist_ms: i64,
    pub(crate) last_progress_emit_ms: i64,
    pub(crate) last_progress_ms: i64,
    pub(crate) engine_generation: u64,
    pub(crate) engine_track: Option<TrackId>,
    pub(crate) session: Option<PlaySession>,
    pub(crate) scan_rx: Option<Receiver<ScanEvent>>,
    pub(crate) scan_join: Option<std::thread::JoinHandle<()>>,
    pub(crate) scan_cancel: Option<Arc<AtomicBool>>,
    pub(crate) scan_running: bool,
    pub(crate) started_at_ms: i64,
    pub(crate) scan_job_id: Option<String>,
    pub(crate) scan_progress: Option<ScanProgress>,
    pub(crate) last_summary: Option<ScanSummary>,
    pub(crate) shutdown_done: bool,
    pub(crate) shutting_down: bool,
    pub(crate) data_dir: PathBuf,
    pub(crate) db_path: PathBuf,
    pub(crate) covers_dir: PathBuf,
    pub(crate) eq_state: dsp::EqStored,
    pub(crate) replay_gain: ReplayGainConfig,
    pub(crate) transition: TransitionConfig,
    pub(crate) engine_next: Option<QueuedNext>,
    pub(crate) spectrum_enabled: bool,
    pub(crate) sleep: dsp::SleepRuntime,
    pub(crate) last_lyric_track: Option<(TrackId, usize)>,
    pub(crate) search_index: aero_search::SearchIndex,
    pub(crate) search_snapshot_dirty: bool,
    pub(crate) search_snapshot_meta: Option<aero_search::SnapshotMeta>,
    pub(crate) search_open_outcome: Option<aero_search::LoadOutcome>,
    pub(crate) search_built_at_ms: i64,
    pub(crate) search_last_rebuild_ms: u64,
    pub(crate) search_generation: u64,
    pub(crate) pending_edits: HashMap<String, smart::PendingTagEdit>,
    pub(crate) dup_cache: Option<(u64, Value)>,
    pub(crate) artwork_cache: HashMap<String, (Vec<u8>, u64)>,
    pub(crate) artwork_tick: u64,
    pub(crate) artwork_hits: u64,
    pub(crate) artwork_misses: u64,
    pub(crate) artwork_evictions: u64,
    pub(crate) personalization: personalize::PersonalizationConfig,
    pub(crate) personalize_sessions: Vec<Vec<TrackId>>,
    pub(crate) remote_playing: Option<sources::RemotePlaying>,
    pub(crate) smtc: smtc::SmtcController,
}

/// The single authoritative backend service.
pub struct AeroService {
    pub(crate) data_dir: PathBuf,
    pub(crate) db_path: PathBuf,
    pub(crate) covers_dir: PathBuf,
    pub(crate) started_at_ms: i64,
    pub(crate) pid: u32,
    pub(crate) inner: Mutex<Inner>,
    pub(crate) remote: Arc<SourceHub>,
}

impl AeroService {
    /// Open (or create) the data directory, database and audio engine and
    /// restore the persisted state. If no audio device is available the
    /// service still opens and reports `audio_device_unavailable` on playback.
    pub fn open(data_dir: &Path) -> Result<Self, ApiError> {
        let data_dir = path_absolutize(data_dir);
        std::fs::create_dir_all(&data_dir.join("cache").join("covers"))
            .map_err(|e| ApiError::new(ErrorCode::StorageError, format!("cannot create data dir {}: {e}", data_dir.display())))?;
        let hub = SourceHub::new(&data_dir, &data_dir.join("aero.sqlite"))
            .map_err(|e| ApiError::new(ErrorCode::StorageError, format!("cannot open online source hub: {}", e.message)))?;
        Self::open_internal(data_dir, hub)
    }

    /// Open with an injected source hub (used by fault-injection tests with scripted transports).
    #[doc(hidden)]
    pub fn open_with_hub(data_dir: &Path, hub: Arc<SourceHub>) -> Result<Self, ApiError> {
        Self::open_internal(path_absolutize(data_dir), hub)
    }

    fn open_internal(data_dir: PathBuf, hub: Arc<SourceHub>) -> Result<Self, ApiError> {
        let now = now_ms();
        let covers_dir = data_dir.join("cache").join("covers");
        let _ = std::fs::create_dir_all(&covers_dir);
        let db_path = data_dir.join("aero.sqlite");
        let store = Store::open(&db_path).map_err(|e| map_store(e, "open database"))?;

        let settings: AppSettings = kv_json(&store, "state.settings").unwrap_or_default();
        let view: ViewState = kv_json(&store, "state.view").unwrap_or_default();
        let library_revision: u64 = kv_json(&store, "state.libraryRevision").unwrap_or(0);
        let queue_snapshot: QueueSnapshot = kv_json(&store, "state.queue").unwrap_or_default();
        let persisted: Option<PersistedPlayback> = kv_json(&store, "state.playback");
        let eq_state = dsp::parse_eq(store.get_kv("state.equalizer").ok().flatten().as_deref());
        let replay_gain: ReplayGainConfig = kv_json(&store, "state.replayGain").unwrap_or_default();
        let transition: TransitionConfig = kv_json(&store, "state.transition").unwrap_or_default();
        let mut queue = Queue::from_snapshot(queue_snapshot);

        let mut playback = PlaybackState::default();
        playback.volume = clamp01(persisted.as_ref().map(|p| p.volume).unwrap_or(0.8));
        playback.muted = persisted.as_ref().map(|p| p.muted).unwrap_or(false);
        playback.mode = queue.mode();
        if let Some(tid) = queue.current_track().cloned() {
            let track = store.get_track(&tid).ok().flatten();
            playback.track_id = Some(tid.clone());
            playback.duration_ms = track.as_ref().map(|t| t.duration_ms).unwrap_or(0);
            let active = persisted
                .as_ref()
                .map(|p| p.active && p.track_id.as_ref() == Some(&tid))
                .unwrap_or(false);
            if active {
                playback.status = PlaybackStatus::Paused;
                let saved = persisted.as_ref().map(|p| p.position_ms).unwrap_or(0);
                playback.position_ms = clamp_position(saved, playback.duration_ms);
            } else {
                playback.status = PlaybackStatus::Stopped;
                playback.position_ms = 0;
            }
        } else {
            playback.status = PlaybackStatus::Stopped;
            playback.track_id = None;
            playback.duration_ms = 0;
            playback.position_ms = 0;
        }

        let (engine, audio_error) = match AudioEngine::new() {
            Ok(eng) => {
                eng.set_volume(playback.volume);
                eng.set_muted(playback.muted);
                eng.set_equalizer(eq_state.gains_db, eq_state.preamp_db, eq_state.enabled, eq_state.bypassed);
                eng.set_transition(transition.clone());
                (Some(eng), None)
            }
            Err(e) => {
                eprintln!("[aero-service] audio engine unavailable: {}", e.message);
                (None, Some(e.message))
            }
        };

        let snapshot_path = data_dir.join("search.snapshot");
        let snapshot_fingerprint = search_fingerprint(library_revision, store.schema_version().unwrap_or(0));
        let (search_index, search_outcome) = aero_search::SearchIndex::load_or_build(&snapshot_path, &snapshot_fingerprint, || search::build_search_index(&store));
        let search_snapshot_meta = Some(search_outcome.meta.clone());
        let inner = Inner {
            search_index,
            search_snapshot_dirty: false,
            search_snapshot_meta,
            search_open_outcome: Some(search_outcome),
            search_built_at_ms: now,
            search_last_rebuild_ms: 0,
            search_generation: 1,
            pending_edits: HashMap::new(),
            dup_cache: None,
            artwork_cache: HashMap::new(),
            artwork_tick: 0,
            artwork_hits: 0,
            artwork_misses: 0,
            artwork_evictions: 0,
            personalization: kv_json(&store, "state.personalization").unwrap_or_default(),
            personalize_sessions: Vec::new(),
            store,
            engine,
            audio_error,
            rng: StdRng::from_entropy(),
            queue: std::mem::take(&mut queue),
            playback,
            settings,
            view,
            auth: AuthState::default(),
            revision: 0,
            library_revision,
            pending: Vec::new(),
            dirty: false,
            last_persist_ms: now,
            last_progress_emit_ms: 0,
            last_progress_ms: 0,
            engine_generation: 0,
            engine_track: None,
            session: None,
            scan_rx: None,
            scan_join: None,
            scan_cancel: None,
            scan_running: false,
            started_at_ms: now,
            scan_job_id: None,
            scan_progress: None,
            last_summary: None,
            shutdown_done: false,
            shutting_down: false,
            data_dir: data_dir.clone(),
            db_path: db_path.clone(),
            covers_dir: covers_dir.clone(),
            eq_state,
            replay_gain,
            transition,
            engine_next: None,
            spectrum_enabled: false,
            sleep: dsp::SleepRuntime::default(),
            last_lyric_track: None,
            remote_playing: None,
            smtc: smtc::SmtcController::new(),
        };

        Ok(Self {
            data_dir,
            db_path,
            covers_dir,
            started_at_ms: now,
            pid: std::process::id(),
            inner: Mutex::new(inner),
            remote: hub,
        })
    }

    /// Handle one protocol request. Never blocks on playback or scanning.
    pub fn dispatch(&self, method: &str, params: Value) -> Result<Value, ApiError> {
        if method == "data.restore" {
            return self.h_data_restore(&params);
        }
        if method == "data.recoverLatest" {
            return self.h_data_recover_latest(&params);
        }
        if let Some(r) = self.dispatch_sources(method, &params) {
            return r;
        }
        let mut inner = self.inner.lock().map_err(|_| ApiError::internal("service state lock poisoned"))?;
        let now = now_ms();
        let mut result = inner.dispatch_inner(method, params, now);
        if let Ok(v) = result.as_mut() {
            if method == "app.getCapabilities" {
                let schema = inner.store.schema_version().unwrap_or(0);
                self.augment_capabilities(v, schema);
            } else if method == "app.getInfo" {
                if let Some(o) = v.as_object_mut() {
                    o.insert("onlineEnabled".into(), json!(self.remote.config_json()["effectiveOnline"].as_bool().unwrap_or(false)));
                    o.insert("credentialVaultBackend".into(), json!(self.remote.vault_kind()));
                }
            }
            if method == "data.import" && v.get("applied").and_then(|x| x.as_bool()).unwrap_or(false) {
                let _ = self.remote.reload_from_store();
            }
        }
        inner.flush_persist_if_dirty(now);
        result
    }

    /// Drain asynchronous events (engine end/error, scan progress, progress
    /// ticks, periodic stats flush). Transports call this on every tick and
    /// after every command.
    pub fn pump(&self, now_ms: i64) -> Vec<OutgoingEvent> {
        let mut out: Vec<OutgoingEvent> = self
            .remote
            .drain_events()
            .into_iter()
            .map(|e| OutgoingEvent { name: e.name, data: e.data })
            .collect();
        if let Ok(mut inner) = self.inner.lock() {
            out.extend(inner.pump(now_ms));
        }
        out
    }

    /// True while remote search workers are active or events are queued; transports
    /// poll faster only then (idle stays at the low-power tick).
    pub fn wants_fast_tick(&self) -> bool {
        self.remote.has_pending_work()
    }

    /// True while audio is actively rendered; transports use this to pick the
    /// tick interval (250 ms playing, 1000 ms idle).
    pub fn is_playing(&self) -> bool {
        match self.inner.lock() {
            Ok(inner) => inner.playback.status == PlaybackStatus::Playing,
            Err(_) => false,
        }
    }

    /// Flush statistics/state, stop audio, cancel scanning. Idempotent.
    pub fn shutdown(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.shutdown(now_ms());
        }
        self.remote.shutdown();
    }
}

impl Drop for AeroService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Inner {
    // ------------------------------------------------------------ dispatch

    pub(crate) fn dispatch_inner(&mut self, method: &str, params: Value, now: i64) -> Result<Value, ApiError> {
        let p = if params.is_null() { json!({}) } else { params };
        if !p.is_object() {
            return Err(ApiError::invalid_params("params must be a JSON object"));
        }
        let p = Params::new(&p);
        // Keep statistics and the live audio clock fresh even when a client only
        // polls state without waiting for a background tick.
        if self.playback.status == PlaybackStatus::Playing {
            self.sample_stats(now);
        }
        let result = match method {
            // ------------------------------------------------------ system
            "app.ping" => Ok(json!({
                "pong": true,
                "nowMs": now,
                "appVersion": APP_VERSION,
                "apiVersion": API_VERSION,
            })),
            "app.getState" => {
                let state = self.build_state();
                Ok(serde_json::to_value(state).map_err(json_err)?)
            }
            "app.getCapabilities" => {
                let caps = self.build_capabilities();
                Ok(serde_json::to_value(caps).map_err(json_err)?)
            }
            "app.getInfo" => Ok(self.h_get_info()),
            "app.shutdown" => {
                self.shutting_down = true;
                Ok(json!({"shuttingDown": true}))
            }
            // ------------------------------------------------- settings/UI
            "settings.get" => Ok(serde_json::to_value(&self.settings).map_err(json_err)?),
            "settings.update" => self.h_settings_update(&p, now),
            "view.set" => self.h_view_set(&p, now),
            "ui.setTheme" => self.h_ui_set_theme(&p, now),
            "auth.get" => Ok(serde_json::to_value(&self.auth).map_err(json_err)?),
            // ------------------------------------------------ DSP (round 2)
            "equalizer.getState" => self.h_eq_get(),
            "equalizer.setEnabled" => self.h_eq_set_enabled(&p),
            "equalizer.setBypass" => self.h_eq_set_bypass(&p),
            "equalizer.setBands" => self.h_eq_set_bands(&p),
            "equalizer.applyPreset" => self.h_eq_apply_preset(&p),
            "equalizer.savePreset" => self.h_eq_save_preset(&p),
            "equalizer.renamePreset" => self.h_eq_rename_preset(&p),
            "equalizer.deletePreset" => self.h_eq_delete_preset(&p),
            "equalizer.reset" => self.h_eq_reset(),
            "replayGain.getConfig" => self.h_rg_get_config(),
            "replayGain.setConfig" => self.h_rg_set_config(&p, now),
            "replayGain.getTrackInfo" => self.h_rg_track_info(&p),
            "playback.getTransition" => self.h_transition_get(),
            "playback.setTransition" => self.h_transition_set(&p, now),
            "spectrum.setEnabled" => self.h_spectrum_set_enabled(&p),
            "spectrum.get" => self.h_spectrum_get(),
            "sleep.getState" => self.h_sleep_get(now),
            "sleep.set" => self.h_sleep_set(&p, now),
            "sleep.cancel" => self.h_sleep_cancel(now),
            // ------------------------------------------------------- queue
            "queue.get" => Ok(serde_json::to_value(self.queue_view()).map_err(json_err)?),
            "queue.set" => self.h_queue_set(&p, now),
            "queue.add" => self.h_queue_add(&p, now),
            "queue.playNext" => self.h_queue_play_next(&p, now),
            "queue.remove" => self.h_queue_remove(&p, now),
            "queue.move" => self.h_queue_move(&p, now),
            "queue.clear" => self.h_queue_clear(&p, now),
            "queue.undo" => self.h_queue_undo(&p, now),
            "queue.jump" => self.h_queue_jump(&p, now),
            // ---------------------------------------------------- playback
            "playback.play" => self.h_playback_play(&p, now),
            "playback.pause" => self.h_playback_pause(&p, now),
            "playback.resume" => self.h_playback_resume(&p, now),
            "playback.toggle" => self.h_playback_toggle(&p, now),
            "playback.stop" => self.h_playback_stop(&p, now),
            "playback.seek" => self.h_playback_seek(&p, now),
            "playback.next" => self.h_playback_next(&p, now),
            "playback.prev" => self.h_playback_prev(&p, now),
            "playback.setVolume" => self.h_playback_set_volume(&p, now),
            "playback.setMuted" => self.h_playback_set_muted(&p, now),
            "playback.setMode" => self.h_playback_set_mode(&p, now),
            "playback.getState" => {
                self.refresh_live_position(now);
                Ok(serde_json::to_value(&self.playback).map_err(json_err)?)
            }
            // ----------------------------------------------------- library
            "library.addRoot" => self.h_library_add_root(&p, now),
            "library.removeRoot" => self.h_library_remove_root(&p, now),
            "library.listRoots" => self.h_library_list_roots(&p, now),
            "library.scan" => self.h_library_scan(&p, now),
            "library.scanStatus" => self.h_library_scan_status(&p, now),
            "library.cancelScan" => self.h_library_cancel_scan(&p, now),
            "library.importFiles" => self.h_library_import_files(&p, now),
            "library.getTrack" => self.h_library_get_track(&p),
            "library.listTracks" => self.h_library_list_tracks(&p),
            "library.search" => self.h_library_search(&p),
            "library.rebuildIndex" => self.h_library_rebuild_index(),
            "library.listAlbums" => self.h_library_list_albums(&p),
            "library.getAlbum" => self.h_library_get_album(&p),
            "library.listArtists" => self.h_library_list_artists(&p),
            "library.getArtist" => self.h_library_get_artist(&p),
            "library.getLyrics" => self.h_library_get_lyrics(&p),
            "library.getCover" => self.h_library_get_cover(&p),
            "library.getStats" => self.h_library_get_stats(&p),
            "source.list" => self.h_source_list(&p),
            "cache.stats" => self.h_cache_stats(&p),
            "cache.clear" => self.h_cache_clear(&p, now),
            // ------------------------------------------- search (round 2)
            "search.query" => self.h_search_query(&p),
            "search.suggest" => self.h_search_suggest(&p),
            "search.stats" => self.h_search_stats(),
            "search.history" => self.h_search_history(&p),
            "search.history.remove" => self.h_search_history_remove(&p),
            "search.history.clear" => self.h_search_history_clear(),
            "search.saved.list" => self.h_search_saved_list(),
            "search.saved.save" => self.h_search_saved_save(&p, now),
            "search.saved.delete" => self.h_search_saved_delete(&p),
            // ------------------------------------------- data resilience (round 3)
            "data.integrityCheck" | "data.checkIntegrity" => self.h_data_integrity(),
            "data.checkpoint" => self.h_data_checkpoint(),
            "data.backup" => self.h_data_backup(&p, now),
            "data.listBackups" => self.h_data_list_backups(),
            "data.export" => self.h_data_export(&p, now),
            "data.import" => self.h_data_import(&p, now),
            // ------------------------------------ smart library (round 2)
            "library.getDiscs" => self.h_library_get_discs(&p),
            "library.findDuplicates" => self.h_find_duplicates(&p),
            "library.findMovedFiles" => self.h_find_moved_files(&p),
            "library.applyRelocations" => self.h_apply_relocations(&p, now),
            "smartPlaylist.list" => self.h_smart_list(),
            "smartPlaylist.create" => self.h_smart_create(&p, now),
            "smartPlaylist.update" => self.h_smart_update(&p, now),
            "smartPlaylist.delete" => self.h_smart_delete(&p),
            "smartPlaylist.evaluate" => self.h_smart_evaluate(&p, now),
            "tags.editPreview" => self.h_tags_preview(&p, now),
            "tags.editApply" => self.h_tags_apply(&p, now),
            "tags.editUndo" => self.h_tags_undo(&p, now),
            "tags.editHistory" => self.h_tags_history(&p),
            "playlist.export" => self.h_playlist_export(&p),
            "playlist.import" => self.h_playlist_import(&p, now),
            // -------------------------------------- lyrics (round 2)
            "library.setLyricsOffset" => self.h_set_lyrics_offset(&p),
            "lyrics.getTimeline" => self.h_lyrics_timeline(&p),
            // ----------------------------------------- cover (round 2)
            "cover.resolve" => self.h_cover_resolve(&p),
            // ------------------------------------ collections (round 2)
            "collection.scan" => self.h_collection_scan(&p, now),
            "collection.queueStation" => self.h_collection_queue_station(&p, now),
            // ------------------------------ personalization/stats (round 2)
            "personalize.getConfig" => self.h_personalize_get_config(),
            "personalize.setConfig" => self.h_personalize_set_config(&p),
            "personalize.reset" => self.h_personalize_reset(),
            "stats.getListening" => self.h_stats_listening(),
            "personalize.radioRoam" => self.h_radio_roam(&p, now),
            "personalize.autoMix" => self.h_auto_mix(&p, now),
            "personalize.themes" => self.h_themes(),
            "personalize.themeTracks" => self.h_theme_tracks(&p, now),
            // --------------------------------------------------- playlists
            "playlist.list" => self.h_playlist_list(&p),
            "playlist.get" => self.h_playlist_get(&p),
            "playlist.create" => self.h_playlist_create(&p, now),
            "playlist.rename" => self.h_playlist_rename(&p, now),
            "playlist.delete" => self.h_playlist_delete(&p, now),
            "playlist.addTracks" => self.h_playlist_add_tracks(&p, now),
            "playlist.removeItem" => self.h_playlist_remove_item(&p, now),
            "playlist.moveItem" => self.h_playlist_move_item(&p, now),
            // ------------------------------------------ favorites/history/radio
            "favorites.list" => self.h_favorites_list(&p),
            "favorites.add" => self.h_favorites_set(&p, Some(true), now),
            "favorites.remove" => self.h_favorites_set(&p, Some(false), now),
            "favorites.toggle" => self.h_favorites_set(&p, None, now),
            "favorites.set" | "library.favorite" => {
                let fav = p.opt_bool("favorite")?.unwrap_or(true);
                self.h_favorites_set(&p, Some(fav), now)
            }
            "history.list" => self.h_history_list(&p),
            "history.clear" => self.h_history_clear(&p, now),
            "radio.start" => self.h_radio_start(&p, now),
            _ => Err(ApiError::method_not_found(method)),
        };
        if result.is_ok() && (method.starts_with("queue.") || method == "queue.undo") {
            self.refresh_engine_next(now);
        }
        if result.is_ok() && (method.starts_with("playback.") || method.starts_with("queue.") || method == "radio.start") {
            self.sync_smtc();
        }
        result
    }

    // ---------------------------------------------------- state & snapshot

    pub(crate) fn queue_view(&mut self) -> QueueView {
        let ids: Vec<TrackId> = self.queue.entries().iter().map(|e| e.track_id.clone()).collect();
        let tracks = self.store.get_tracks(&ids).unwrap_or_else(|_| vec![None; ids.len()]);
        let items: Vec<QueueItemView> = self
            .queue
            .entries()
            .iter()
            .cloned()
            .zip(tracks.into_iter())
            .map(|(e, t)| QueueItemView { uid: e.uid, track_id: e.track_id, track: t })
            .collect();
        QueueView {
            items,
            current_index: self.queue.current_index(),
            current_uid: self.queue.current_uid(),
            mode: self.queue.mode(),
            can_undo: self.queue.can_undo(),
            undo_depth: self.queue.undo_depth() as u32,
            revision: self.queue.revision(),
        }
    }

    pub(crate) fn build_state(&mut self) -> AppState {
        self.playback.mode = self.queue.mode();
        let queue = self.queue_view();
        AppState {
            revision: self.revision,
            playback: self.playback.clone(),
            queue,
            view: self.view.clone(),
            auth: self.auth.clone(),
            settings: self.settings.clone(),
        }
    }

    /// Bump the app revision, queue a full `state.changed` snapshot and mark dirty.
    pub(crate) fn commit_state(&mut self, _now: i64) {
        self.revision = self.revision.wrapping_add(1);
        let state = self.build_state();
        if let Ok(v) = serde_json::to_value(&state) {
            self.pending.push(OutgoingEvent { name: events::STATE_CHANGED.to_string(), data: v });
        }
        self.dirty = true;
    }

    /// Bump the library revision and queue a `library.changed` event.
    pub(crate) fn commit_library(&mut self, _now: i64) {
        self.library_revision = self.library_revision.wrapping_add(1);
        self.pending.push(OutgoingEvent {
            name: events::LIBRARY_CHANGED.to_string(),
            data: json!({"revision": self.library_revision}),
        });
        self.dirty = true;
    }

    pub(crate) fn push_event(&mut self, name: &str, data: Value) {
        self.pending.push(OutgoingEvent { name: name.to_string(), data });
    }

    pub(crate) fn live_position_ms(&mut self) -> u64 {
        if matches!(self.playback.status, PlaybackStatus::Playing | PlaybackStatus::Paused) {
            if let Some(eng) = &self.engine {
                if self.engine_track.is_some() && self.engine_track == self.playback.track_id && eng.is_loaded() {
                    return eng.position_ms();
                }
            }
        }
        self.playback.position_ms
    }

    /// Refresh `playback.positionMs/durationMs` from the live audio clock.
    pub(crate) fn refresh_live_position(&mut self, _now: i64) {
        if self.playback.status == PlaybackStatus::Playing {
            if let Some(eng) = &self.engine {
                if self.engine_track.is_some() && self.engine_track == self.playback.track_id && eng.is_loaded() {
                    self.playback.position_ms = eng.position_ms();
                    let d = eng.duration_ms();
                    if d > 0 {
                        self.playback.duration_ms = d;
                    }
                }
            }
        }
    }

    // --------------------------------------------------------- persistence

    pub(crate) fn persist_now(&mut self, now: i64) {
        let now = if now <= 0 { now_ms() } else { now };
        if let Ok(s) = serde_json::to_string(&self.queue.snapshot()) {
            let _ = self.store.set_kv("state.queue", &s, now);
        }
        let live_pos = self.live_position_ms();
        let pp = PersistedPlayback {
            volume: self.playback.volume,
            muted: self.playback.muted,
            position_ms: live_pos,
            track_id: self.playback.track_id.clone(),
            active: matches!(self.playback.status, PlaybackStatus::Playing | PlaybackStatus::Paused),
        };
        if let Ok(s) = serde_json::to_string(&pp) {
            let _ = self.store.set_kv("state.playback", &s, now);
        }
        if let Ok(s) = serde_json::to_string(&self.settings) {
            let _ = self.store.set_kv("state.settings", &s, now);
        }
        if let Ok(s) = serde_json::to_string(&self.view) {
            let _ = self.store.set_kv("state.view", &s, now);
        }
        if let Ok(s) = serde_json::to_string(&self.eq_state) { let _ = self.store.set_kv("state.equalizer", &s, now); }
        if let Ok(s) = serde_json::to_string(&self.replay_gain) { let _ = self.store.set_kv("state.replayGain", &s, now); }
        if let Ok(s) = serde_json::to_string(&self.transition) { let _ = self.store.set_kv("state.transition", &s, now); }
        if let Ok(s) = serde_json::to_string(&self.personalization) { let _ = self.store.set_kv("state.personalization", &s, now); }
        let _ = self.store.set_kv("state.libraryRevision", &self.library_revision.to_string(), now);
        if self.search_snapshot_dirty {
            let path = self.data_dir.join("search.snapshot");
            let fp = search_fingerprint(self.library_revision, self.store.schema_version().unwrap_or(0));
            match self.search_index.save_snapshot(&path, &fp) {
                Ok(meta) => { self.search_snapshot_meta = Some(meta); }
                Err(e) => { eprintln!("[aero-service] search snapshot save failed: {e}"); }
            }
            self.search_snapshot_dirty = false;
        }
        self.dirty = false;
        self.last_persist_ms = now;
    }

    pub(crate) fn flush_persist_if_dirty(&mut self, now: i64) {
        if self.dirty {
            self.persist_now(now);
        }
    }

    // ------------------------------------------------------------ shutdown

    pub(crate) fn shutdown(&mut self, now: i64) {
        if self.shutdown_done {
            return;
        }
        self.shutdown_done = true;
        // Sample the final audio clock & flush statistics before stopping.
        self.sample_stats(now);
        self.close_session(now, false);
        self.refresh_live_position(now);
        self.persist_now(now);
        if let Some(cancel) = &self.scan_cancel {
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        if let Some(eng) = &self.engine {
            eng.stop();
            eng.shutdown();
        }
        self.smtc.shutdown();
        self.engine_track = None;
        self.session = None;
    }

    pub(crate) fn sync_smtc(&mut self) {
        if !self.smtc.is_active() {
            return;
        }
        use smtc::{SmtcSnapshot, SmtcStatus};
        let status = match self.playback.status {
            PlaybackStatus::Playing => SmtcStatus::Playing,
            PlaybackStatus::Paused => SmtcStatus::Paused,
            PlaybackStatus::Stopped | PlaybackStatus::Error => {
                if self.playback.track_id.is_some() {
                    SmtcStatus::Stopped
                } else {
                    SmtcStatus::Closed
                }
            }
        };
        let mut title = String::new();
        let mut artist = String::new();
        let mut album = String::new();
        let mut cover_path = None;
        if let Some(r) = &self.playback.remote {
            title = r.title.clone();
            artist = r.artists.join(" / ");
            album = r.album.clone().unwrap_or_default();
        } else if let Some(tid) = &self.playback.track_id {
            if let Ok(Some(t)) = self.store.get_track(tid) {
                title = t.title.clone();
                artist = t.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(" / ");
                album = t.album.as_ref().map(|a| a.name.clone()).unwrap_or_default();
                if let Some(cov) = &t.cover {
                    if let Ok(Some(rec)) = self.store.cover_record(&cov.id) {
                        let p = self.covers_dir.join(&rec.cache_rel_path);
                        if p.is_file() {
                            cover_path = Some(p);
                        }
                    }
                }
            }
        }
        let qlen = self.queue.len();
        let qidx = self.queue.current_index().unwrap_or(0);
        let qmode = self.queue.mode();
        let can_next = qlen > 0 && (qidx + 1 < qlen || matches!(qmode, PlayMode::RepeatAll | PlayMode::Shuffle | PlayMode::RepeatOne));
        let can_prev = qlen > 0 && (qidx > 0 || self.playback.position_ms > 3000 || matches!(qmode, PlayMode::RepeatAll | PlayMode::Shuffle | PlayMode::RepeatOne));
        self.smtc.update(SmtcSnapshot {
            status,
            title,
            artist,
            album,
            can_next,
            can_prev,
            cover_path,
        });
    }

    // ------------------------------------------------------- capabilities

    pub(crate) fn build_capabilities(&mut self) -> Capabilities {
        let mut caps = Capabilities::baseline(std::env::consts::OS);
        caps.system_media.system_media_controls = self.smtc.is_active();
        if let Some(eng) = &self.engine {
            let info = eng.output_info();
            caps.audio.backend = info.backend.clone();
            caps.audio.shared_mode = info.shared_mode;
            caps.audio.exclusive_mode = false;
            caps.audio.device_name = info.device_name.clone();
            caps.audio.sample_rate_hz = info.sample_rate_hz;
            caps.audio.channels = info.channels;
            caps.audio.buffer_ms = info.buffer_ms;
        } else {
            caps.audio.backend = "unavailable".to_string();
            caps.audio.shared_mode = true;
            caps.audio.exclusive_mode = false;
        }
        caps.sources = self.store.list_sources().unwrap_or_default();
        caps.collections.real_install_verified = false;
        caps
    }

    pub(crate) fn h_get_info(&mut self) -> Value {
        let audio_device = self.engine.as_ref().map(|e| e.output_info().device_name).unwrap_or_default();
        json!({
            "dataDir": self.data_dir.to_string_lossy(),
            "dbPath": self.db_path.to_string_lossy(),
            "coversDir": self.covers_dir.to_string_lossy(),
            "pid": std::process::id(),
            "uptimeMs": (now_ms() - self.started_at_ms).max(0),
            "appVersion": APP_VERSION,
            "apiVersion": API_VERSION,
            "protocolVersion": PROTOCOL_VERSION,
            "audioDevice": audio_device,
            "audioAvailable": self.engine.is_some(),
            "audioError": self.audio_error,
        })
    }
}

// ---------------------------------------------------------------- helpers

pub(crate) fn json_err(e: serde_json::Error) -> ApiError {
    ApiError::internal(format!("serialization failed: {e}"))
}

/// Fingerprint binding a hot-index snapshot to the persisted library revision and schema.
pub(crate) fn search_fingerprint(library_revision: u64, schema_version: u32) -> String {
    format!("v1:{library_revision}:{schema_version}")
}

pub(crate) fn clamp01(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, 1.0)
    }
}

pub(crate) fn clamp_position(position_ms: u64, duration_ms: u64) -> u64 {
    if duration_ms == 0 {
        0
    } else {
        position_ms.min(duration_ms.saturating_sub(1))
    }
}

pub(crate) fn map_store(e: StoreError, ctx: &str) -> ApiError {
    match e {
        StoreError::NotFound(m) => ApiError::not_found(m),
        StoreError::Conflict(m) => ApiError::new(ErrorCode::Conflict, m),
        StoreError::Invalid(m) => ApiError::invalid_params(m),
        StoreError::Sqlite(m) | StoreError::Migration(m) | StoreError::Io(m) => {
            ApiError::new(ErrorCode::StorageError, format!("{ctx}: {m}"))
        }
    }
}

pub(crate) fn map_audio_err(e: AudioError) -> ApiError {
    let code = match e.kind {
        AudioErrorKind::DeviceUnavailable => ErrorCode::AudioDeviceUnavailable,
        AudioErrorKind::FileNotFound | AudioErrorKind::Io => ErrorCode::TrackUnavailable,
        AudioErrorKind::UnsupportedFormat | AudioErrorKind::CorruptStream => ErrorCode::DecodeFailed,
        _ => ErrorCode::Internal,
    };
    ApiError::new(code, e.message)
}

pub(crate) fn kv_json<T: for<'de> Deserialize<'de>>(store: &Store, key: &str) -> Option<T> {
    let raw = store.get_kv(key).ok().flatten()?;
    serde_json::from_str(&raw).ok()
}

/// Lexically absolutize a path (join with cwd if relative, collapse `.`/`..`,
/// strip Windows `\\?\` prefix). Does not require the path to exist.
pub(crate) fn path_absolutize(path: &Path) -> PathBuf {
    let mut joined = if path.is_absolute() { path.to_path_buf() } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(path)
    };
    if let Some(s) = joined.to_str() {
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            joined = PathBuf::from(stripped);
        }
    }
    let mut out = PathBuf::new();
    for comp in joined.components() {
        use std::path::Component;
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Absolutize a path string to a clean, native-separator path string.
pub(crate) fn abs_string(path: &str) -> String {
    path_absolutize(Path::new(path)).to_string_lossy().to_string()
}

/// Deep-merge a JSON patch into a base object (objects merge recursively, other
/// values replace). Used by `settings.update`.
pub(crate) fn json_merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                match b.get_mut(k) {
                    Some(slot) if slot.is_object() && v.is_object() => json_merge(slot, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

pub(crate) fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}
