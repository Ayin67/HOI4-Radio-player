//! Playback orchestration, queue handlers and statistics accounting.
//!
//! Invariants
//! ----------
//! * `playback.status == Playing` implies the engine is rendering the track
//!   `engine_track == playback.track_id`; a [`PlaySession`] exists once audio
//!   actually started for that track.
//! * `Paused` means a track is loaded at `position_ms` and output is silent.
//!   A restored-from-disk paused session has no engine load yet; the first
//!   resume loads the file at the saved position.
//! * After every queue mutation the queue's `current` is authoritative; the
//!   helper [`Inner::reconcile_after_queue_change`] moves the audio engine to
//!   match it.

use std::path::Path;

use aero_audio::{AudioError, EngineEvent};
use aero_core::*;
use serde_json::{json, Value};

use crate::{map_audio_err, map_store, now_ms, Inner, OutgoingEvent, Params, PlaySession};

/// Minimum real listened time before a playback counts as a "play".
/// `min(30 s, max(1 s, duration / 2))` — see contract §9.
pub(crate) fn play_threshold_ms(duration_ms: u64) -> u64 {
    (duration_ms / 2).max(1_000).min(30_000)
}

impl Inner {
    // ================================================================ pump

    pub(crate) fn pump(&mut self, now: i64) -> Vec<OutgoingEvent> {
        // 0. Drain OS System Media Transport Controls button presses.
        while let Some(cmd) = self.smtc.poll_command() {
            use crate::smtc::SmtcCommand;
            let res = match cmd {
                SmtcCommand::Play => self.h_playback_resume(&Params::empty(), now),
                SmtcCommand::Pause => self.h_playback_pause(&Params::empty(), now),
                SmtcCommand::Stop => self.h_playback_stop(&Params::empty(), now),
                SmtcCommand::Next => self.h_playback_next(&Params::empty(), now),
                SmtcCommand::Previous => self.h_playback_prev(&Params::empty(), now),
            };
            let _ = res;
            self.sync_smtc();
        }

        // 1. Drain engine events.
        let mut engine_events: Vec<EngineEvent> = Vec::new();
        if let Some(eng) = &self.engine {
            while let Some(ev) = eng.poll_event() {
                engine_events.push(ev);
            }
        }
        let mut state_changed = false;
        for ev in engine_events {
            match ev {
                EngineEvent::TrackEnded { generation } => {
                    if generation == self.engine_generation && self.playback.status == PlaybackStatus::Playing {
                        if self.remote_playing.is_some() { self.finish_remote_playback(false, None, now); }
                        else { self.handle_track_ended(now); }
                        state_changed = true;
                    }
                }
                EngineEvent::Error { generation, error } => {
                    if generation == self.engine_generation && self.playback.status == PlaybackStatus::Playing {
                        if self.remote_playing.is_some() { self.finish_remote_playback(true, Some(error), now); }
                        else { self.handle_engine_error(error, now); }
                        state_changed = true;
                    }
                }
            }
        }

        // Sleep timer / wind-down follows the real output clock and wall clock.
        self.tick_sleep(now);

        // 2. Drain scanner events (updates scan state, emits scan.* / library.changed).
        self.drain_scan_events(now);

        // 3. Sample the real audio clock & emit throttled progress.
        if self.playback.status == PlaybackStatus::Playing {
            self.sample_stats(now);
            self.pump_lyric();
            if now - self.last_progress_emit_ms >= 180 {
                self.last_progress_emit_ms = now;
                let data = json!({
                    "trackId": self.playback.track_id,
                    "positionMs": self.playback.position_ms,
                    "durationMs": self.playback.duration_ms,
                });
                self.pending.push(OutgoingEvent { name: events::PLAYBACK_PROGRESS.to_string(), data });
            }
            if now - self.last_persist_ms >= 5_000 {
                self.flush_progress(now, false);
                self.persist_now(now);
            }
        } else if self.scan_running && now - self.last_persist_ms >= 5_000 {
            self.persist_now(now);
        }

        if state_changed {
            self.commit_state(now);
            self.sync_smtc();
        }
        std::mem::take(&mut self.pending)
    }

    // ====================================================== engine events

    fn handle_track_ended(&mut self, now: i64) {
        // Did the engine already transition into a prequeued successor?
        let queued = self.engine_next.clone().filter(|q| self.engine.as_ref().map(|e| e.generation() == q.generation).unwrap_or(false));
        if let Some(q) = queued {
            self.engine_next = None;
            // The live clock already belongs to the new track: do not sample it into the old session.
            self.close_session(now, true);
            let from = self.playback.track_id.clone();
            let outcome = self.queue.advance_on_end(&mut self.rng);
            let advanced = self.queue.current_track().cloned();
            if matches!(outcome, AdvanceOutcome::Play(_) | AdvanceOutcome::Repeat) && advanced.as_ref() == Some(&q.track_id) {
                self.playback.error = None;
                self.start_following_session(&q, now);
                let cfg = self.transition.clone();
                let mut data = json!({
                    "fromTrackId": from, "toTrackId": q.track_id, "mode": if cfg.mode == aero_audio::TransitionMode::Crossfade { "crossfade" } else if cfg.mode == aero_audio::TransitionMode::Gapless { "gapless" } else { "off" },
                });
                if cfg.mode == aero_audio::TransitionMode::Crossfade {
                    data["curve"] = json!(match cfg.curve { aero_audio::FadeCurve::Linear => "linear", aero_audio::FadeCurve::EqualPower => "equalPower", aero_audio::FadeCurve::SCurve => "sCurve" });
                    data["durationMs"] = json!(cfg.crossfade_ms);
                }
                self.push_event(events::PLAYBACK_TRANSITION, data);
                self.refresh_engine_next(now);
                return;
            }
            // Queue no longer agrees with the prequeued track: stop and follow the queue authoritatively.
            self.engine_stop();
            match outcome {
                AdvanceOutcome::Play(_) | AdvanceOutcome::Repeat => {
                    self.playback.error = None;
                    let _ = self.play_current_with_autoskip(0, now);
                }
                AdvanceOutcome::Stop => {
                    self.playback.status = PlaybackStatus::Stopped;
                    self.playback.track_id = self.queue.current_track().cloned();
                    self.playback.position_ms = self.current_track_duration();
                    self.playback.duration_ms = self.playback.position_ms;
                    self.playback.position_ms = self.playback.duration_ms;
                }
            }
            return;
        }
        self.engine_next = None;
        // All decoded samples were rendered: this session is complete.
        self.sample_stats(now);
        self.close_session(now, true);
        if self.sleep_end_of_track_active() {
            self.sleep_on_track_ended(now);
            return;
        }
        let outcome = self.queue.advance_on_end(&mut self.rng);
        match outcome {
            AdvanceOutcome::Repeat | AdvanceOutcome::Play(_) => {
                self.playback.error = None;
                let _ = self.play_current_with_autoskip(0, now);
            }
            AdvanceOutcome::Stop => {
                self.engine_stop();
                let dur = self.playback.duration_ms;
                self.playback.status = PlaybackStatus::Stopped;
                self.playback.track_id = self.queue.current_track().cloned();
                self.playback.position_ms = dur;
                self.playback.error = None;
            }
        }
    }

    fn handle_engine_error(&mut self, error: AudioError, now: i64) {
        self.sample_stats(now);
        self.close_session(now, false);
        self.engine_stop();
        let api = map_audio_err(error);
        let tid = self.playback.track_id.clone();
        let info = PlaybackErrorInfo {
            code: api.code,
            message: api.message.clone(),
            track_id: tid.clone(),
            auto_skipped: false,
        };
        self.push_event(
            events::PLAYBACK_ERROR,
            json!({
                "code": api.code,
                "message": api.message,
                "trackId": tid,
                "autoSkipped": false,
                "consecutiveFailures": 1,
            }),
        );
        self.playback.error = Some(info.clone());
        let max_fail = self.settings.library.max_consecutive_failures.max(1);
        if max_fail > 1 {
            let outcome = self.queue.advance_manual(&mut self.rng);
            match outcome {
                AdvanceOutcome::Play(_) => {
                    if self.play_current_with_autoskip(0, now).is_ok() {
                        return;
                    }
                    return;
                }
                _ => {}
            }
        }
        self.playback.status = PlaybackStatus::Error;
        self.playback.position_ms = 0;
        self.playback.track_id = self.queue.current_track().cloned();
        self.playback.duration_ms = self.current_track_duration();
        self.playback.error = Some(info);
    }

    // ========================================================== accounting

    /// Sample the real audio clock into the active play session.
    pub(crate) fn sample_stats(&mut self, _now: i64) {
        if self.playback.status != PlaybackStatus::Playing {
            return;
        }
        if self.remote_playing.is_some() {
            // Remote playback is rendered by the shared engine but never written to the
            // local library's play counts/history (privacy: no local library upload or
            // implicit history pollution from online tracks).
            if let Some(eng) = &self.engine {
                if eng.is_loaded() {
                    self.playback.position_ms = eng.position_ms();
                    let d = eng.duration_ms();
                    if d > 0 { self.playback.duration_ms = d; }
                }
            }
            return;
        }
        let (cur, dur) = match &self.engine {
            Some(eng)
                if self.engine_track.is_some()
                    && self.engine_track == self.playback.track_id
                    && eng.is_loaded() =>
            {
                (eng.position_ms(), eng.duration_ms())
            }
            _ => return,
        };
        self.playback.position_ms = cur;
        if dur > 0 {
            self.playback.duration_ms = dur;
        }
        let now = now_ms();
        if let Some(s) = self.session.as_mut() {
            if Some(&s.track_id) != self.playback.track_id.as_ref() {
                return;
            }
            let delta = if cur >= s.last_clock_ms { cur - s.last_clock_ms } else { cur };
            s.last_clock_ms = cur;
            s.accumulated_ms = s.accumulated_ms.saturating_add(delta);
            s.unpersisted_ms = s.unpersisted_ms.saturating_add(delta);
            if !s.counted && s.accumulated_ms >= play_threshold_ms(s.duration_ms) {
                let _ = self.store.increment_play_count(&s.track_id, now);
                s.counted = true;
            }
        }
    }

    /// Persist pending listened time and update the current history row.
    pub(crate) fn flush_progress(&mut self, now: i64, completed: bool) {
        let Some(s) = self.session.as_mut() else { return };
        if s.unpersisted_ms > 0 {
            let _ = self.store.add_played_ms(&s.track_id, s.unpersisted_ms);
            s.unpersisted_ms = 0;
        }
        let threshold = play_threshold_ms(s.duration_ms);
        if (completed || s.accumulated_ms >= threshold) && !s.counted {
            let _ = self.store.increment_play_count(&s.track_id, now);
            s.counted = true;
        }
        if completed {
            s.completed = true;
        }
        if let Some(hid) = s.history_id {
            let _ = self.store.update_play_session(hid, s.accumulated_ms, s.completed, now);
        }
    }

    /// Flush and close the current play session (track change / stop / end).
    pub(crate) fn close_session(&mut self, now: i64, completed: bool) {
        self.flush_progress(now, completed);
        self.session = None;
    }

    // ============================================================ low level

    pub(crate) fn playback_json(&self) -> Result<Value, ApiError> {
        serde_json::to_value(&self.playback).map_err(crate::json_err)
    }

    pub(crate) fn engine_stop(&mut self) {
        self.engine_next = None;
        self.remote_playing = None;
        self.playback.remote = None;
        if let Some(eng) = &self.engine {
            eng.stop();
        }
        self.engine_track = None;
        self.engine_generation = 0;
    }

    pub(crate) fn current_track_duration(&mut self) -> u64 {
        match self.queue.current_track().cloned() {
            Some(tid) => self.store.get_track(&tid).ok().flatten().map(|t| t.duration_ms).unwrap_or(0),
            None => 0,
        }
    }

    /// Session hand-off after the engine moved to a prequeued successor within the same stream.
    fn start_following_session(&mut self, q: &crate::QueuedNext, now: i64) {
        let (pos, dur) = match &self.engine {
            Some(eng) if eng.is_loaded() => (eng.position_ms(), eng.duration_ms()),
            _ => (0, 0),
        };
        self.engine_generation = q.generation;
        self.engine_track = Some(q.track_id.clone());
        self.playback.status = PlaybackStatus::Playing;
        self.playback.track_id = Some(q.track_id.clone());
        self.playback.position_ms = pos;
        self.playback.duration_ms = dur;
        self.playback.error = None;
        self.last_progress_emit_ms = now;
        self.last_lyric_track = None;
        let history_id = self.store.start_play_session(&q.track_id, now).ok();
        self.session = Some(PlaySession {
            track_id: q.track_id.clone(), history_id, duration_ms: dur, started_at_ms: now,
            last_clock_ms: pos, accumulated_ms: pos, unpersisted_ms: pos, counted: false, completed: false,
        });
    }

    /// Candidate for automatic gapless/crossfade playback. Only natural sequential
    /// and repeat-all playback is prequeued; shuffle/repeat-one/manual navigation keep
    /// the authoritative queue state machine unchanged.
    fn next_transition_track(&mut self) -> Option<Track> {
        if self.playback.status != PlaybackStatus::Playing { return None; }
        if self.remote_playing.is_some() { return None; }
        let mode = self.effective_transition().mode;
        if mode == aero_audio::TransitionMode::Off { return None; }
        if mode == aero_audio::TransitionMode::Crossfade && self.transition.crossfade_ms == 0 { return None; }
        let qmode = self.queue.mode();
        if !matches!(qmode, PlayMode::Sequential | PlayMode::RepeatAll) { return None; }
        let len = self.queue.len();
        if len == 0 { return None; }
        let idx = self.queue.current_index()?;
        let ni = if idx + 1 < len { idx + 1 } else if qmode == PlayMode::RepeatAll && len > 1 { 0 } else { return None; };
        let tid = self.queue.track_at(ni)?.clone();
        if Some(&tid) == self.playback.track_id.as_ref() { return None; }
        let track = self.store.get_track(&tid).ok().flatten()?;
        if track.availability != Availability::Available { return None; }
        Some(track)
    }

    /// Keep the worker's single prequeued successor in sync with config and queue edits.
    pub(crate) fn refresh_engine_next(&mut self, _now: i64) {
        let cfg = self.effective_transition();
        if let Some(eng) = &self.engine { eng.set_transition(cfg.clone()); }
        let desired = self.next_transition_track();
        if let Some(q) = self.engine_next.clone() {
            if desired.as_ref().map(|t| t.id == q.track_id).unwrap_or(false) {
                return;
            }
            if self.engine_next.is_some() && !self.cancel_engine_next() { return; }
        }
        if cfg.mode == aero_audio::TransitionMode::Off || (cfg.mode == aero_audio::TransitionMode::Crossfade && cfg.crossfade_ms == 0) { return; }
        let Some(next) = desired else { return; };
        let decision = self.rg_decision(&next.id);
        let Some(eng) = self.engine.as_ref() else { return; };
        if let Ok(info) = eng.queue_next(Path::new(&next.file_path), decision.linear_gain) {
            self.engine_next = Some(crate::QueuedNext { track_id: next.id.clone(), generation: info.generation });
        }
    }

    /// Update playback selection fields from the queue current (no audio).
    pub(crate) fn sync_selected_fields(&mut self) {
        self.playback.track_id = self.queue.current_track().cloned();
        self.playback.duration_ms = self.current_track_duration();
        if self.playback.status == PlaybackStatus::Stopped {
            self.playback.position_ms = 0;
        }
        if self.playback.track_id.is_none() {
            self.playback.duration_ms = 0;
            self.playback.position_ms = 0;
        }
    }

    /// Stop audio and select the queue's current item in the Stopped state.
    pub(crate) fn select_only(&mut self, _now: i64) {
        self.engine_stop();
        self.session = None;
        self.playback.status = PlaybackStatus::Stopped;
        self.playback.error = None;
        self.playback.position_ms = 0;
        self.sync_selected_fields();
    }

    fn error_for_unavailable(track: &Track) -> ApiError {
        let reason = track.availability_reason.clone().unwrap_or_default();
        let msg = match track.availability {
            Availability::Offline => format!("track is offline (medium or folder unreachable){}", if reason.is_empty() { String::new() } else { format!(": {reason}") }),
            Availability::Missing => format!("track file is missing{}", if reason.is_empty() { String::new() } else { format!(": {reason}") }),
            Availability::Unreadable => format!("track file is unreadable{}", if reason.is_empty() { String::new() } else { format!(": {reason}") }),
            Availability::Available => "track file is unavailable".to_string(),
        };
        ApiError::new(ErrorCode::TrackUnavailable, msg).with_details(json!({"trackId": track.id, "availability": track.availability}))
    }

    /// Load the given track and start rendering it. On success: Playing + new
    /// play session. On failure returns the mapped API error (engine stays
    /// unloaded; old session must already have been closed by the caller).
    fn try_start(&mut self, track: &Track, start_ms: u64, now: i64) -> Result<(), ApiError> {
        if track.availability != Availability::Available {
            return Err(Self::error_for_unavailable(track));
        }
        self.remote_playing = None;
        self.playback.remote = None;
        let rg = self.rg_decision(&track.id).linear_gain;
        let (info, generation) = {
            let Some(eng) = self.engine.as_ref() else {
                let msg = self.audio_error.clone().unwrap_or_else(|| "audio output device is unavailable".to_string());
                return Err(ApiError::new(ErrorCode::AudioDeviceUnavailable, msg));
            };
            let start = crate::clamp_position(start_ms, track.duration_ms);
            let info = eng.play_with_gain(Path::new(&track.file_path), start, rg).map_err(map_audio_err)?;
            (info.clone(), info.generation)
        };
        self.engine_generation = generation;
        self.engine_track = Some(track.id.clone());
        self.engine_next = None;
        let history_id = self.store.start_play_session(&track.id, now).ok();
        self.session = Some(PlaySession {
            track_id: track.id.clone(),
            history_id,
            duration_ms: info.duration_ms,
            started_at_ms: now,
            last_clock_ms: info.start_position_ms,
            accumulated_ms: 0,
            unpersisted_ms: 0,
            counted: false,
            completed: false,
        });
        self.playback.status = PlaybackStatus::Playing;
        self.playback.track_id = Some(track.id.clone());
        self.playback.position_ms = info.start_position_ms;
        self.playback.duration_ms = info.duration_ms;
        self.last_progress_emit_ms = now;
        self.last_lyric_track = None;
        self.refresh_engine_next(now);
        Ok(())
    }

    /// Start from the queue's current item, auto-skipping unplayable tracks
    /// (up to `maxConsecutiveFailures`) in play order. Any prior session is
    /// flushed first. On total failure the state becomes `Error`, `playback.error`
    /// events are queued, and the first failure is returned.
    pub(crate) fn play_current_with_autoskip(&mut self, start_ms: u64, now: i64) -> Result<(), ApiError> {
        self.sample_stats(now);
        self.close_session(now, false);
        let max_fail = self.settings.library.max_consecutive_failures.clamp(1, 100);
        let mut failures: u32 = 0;
        let mut first_err: Option<ApiError> = None;
        let mut last_info: Option<PlaybackErrorInfo> = None;
        let mut attempt_start = start_ms;
        loop {
            let Some(tid) = self.queue.current_track().cloned() else {
                let e = ApiError::new(ErrorCode::Conflict, "queue is empty");
                self.engine_stop();
                self.session = None;
                self.playback.status = PlaybackStatus::Error;
                self.playback.track_id = None;
                self.playback.position_ms = 0;
                self.playback.duration_ms = 0;
                self.playback.error = None;
                return Err(e);
            };
            let track = match self.store.get_track(&tid) {
                Ok(Some(t)) => t,
                Ok(None) => {
                    failures += 1;
                    let e = ApiError::new(ErrorCode::TrackUnavailable, format!("track {tid} is not in the library"));
                    self.on_attempt_failure(&tid, &e, failures);
                    if first_err.is_none() {
                        first_err = Some(e.clone());
                    }
                    last_info = Some(PlaybackErrorInfo {
                        code: e.code,
                        message: e.message.clone(),
                        track_id: Some(tid.clone()),
                        auto_skipped: true,
                    });
                    if failures >= max_fail || !self.skip_to_next_candidate() {
                        break;
                    }
                    attempt_start = 0;
                    continue;
                }
                Err(e) => return Err(map_store(e, "load track")),
            };
            match self.try_start(&track, attempt_start, now) {
                Ok(()) => {
                    self.playback.error = last_info; // keep last failure (autoSkipped=true) for the UI
                    return Ok(());
                }
                Err(e) => {
                    failures += 1;
                    self.on_attempt_failure(&tid, &e, failures);
                    if first_err.is_none() {
                        first_err = Some(e.clone());
                    }
                    last_info = Some(PlaybackErrorInfo {
                        code: e.code,
                        message: e.message.clone(),
                        track_id: Some(tid.clone()),
                        auto_skipped: true,
                    });
                    if failures >= max_fail || !self.skip_to_next_candidate() {
                        break;
                    }
                    attempt_start = 0;
                }
            }
        }
        // Every candidate failed (or the failure cap was reached).
        self.engine_stop();
        self.session = None;
        self.playback.status = PlaybackStatus::Error;
        self.playback.track_id = self.queue.current_track().cloned();
        self.playback.position_ms = 0;
        self.playback.duration_ms = self.current_track_duration();
        self.playback.error = last_info.or_else(|| {
            first_err.as_ref().map(|e| PlaybackErrorInfo {
                code: e.code,
                message: e.message.clone(),
                track_id: self.playback.track_id.clone(),
                auto_skipped: false,
            })
        });
        let base = first_err.unwrap_or_else(|| ApiError::new(ErrorCode::TrackUnavailable, "no playable track in queue"));
        Err(ApiError {
            code: base.code,
            message: base.message,
            details: Some(json!({
                "failures": failures,
                "maxConsecutiveFailures": max_fail,
                "trackId": self.playback.track_id,
            })),
            retryable: base.retryable,
        })
    }

    fn on_attempt_failure(&mut self, tid: &TrackId, e: &ApiError, failures: u32) {
        self.push_event(
            events::PLAYBACK_ERROR,
            json!({
                "code": e.code,
                "message": e.message,
                "trackId": tid,
                "autoSkipped": false,
                "consecutiveFailures": failures,
            }),
        );
        self.playback.error = Some(PlaybackErrorInfo {
            code: e.code,
            message: e.message.clone(),
            track_id: Some(tid.clone()),
            auto_skipped: false,
        });
    }

    /// Advance the queue to the next candidate in play order. Returns false if
    /// there is no further track (end of sequential queue).
    fn skip_to_next_candidate(&mut self) -> bool {
        let outcome = self.queue.advance_manual(&mut self.rng);
        matches!(outcome, AdvanceOutcome::Play(_))
    }

    /// Load the queue's current track into a paused state at 0 ms (no play session).
    pub(crate) fn load_current_paused(&mut self, now: i64) {
        self.engine_stop();
        self.session = None;
        self.playback.position_ms = 0;
        let Some(tid) = self.queue.current_track().cloned() else {
            self.playback.status = PlaybackStatus::Stopped;
            self.playback.track_id = None;
            self.playback.duration_ms = 0;
            self.playback.error = None;
            return;
        };
        self.playback.track_id = Some(tid.clone());
        let track = match self.store.get_track(&tid) {
            Ok(Some(t)) => t,
            _ => {
                let e = ApiError::not_found(format!("track {tid} is not in the library"));
                self.set_paused_error(&tid, 0, &e, now);
                return;
            }
        };
        self.playback.duration_ms = track.duration_ms;
        if track.availability != Availability::Available {
            let e = Self::error_for_unavailable(&track);
            self.set_paused_error(&tid, track.duration_ms, &e, now);
            return;
        }
        let res = match self.engine.as_ref() {
            Some(eng) => eng.load_paused(Path::new(&track.file_path), 0),
            None => {
                let msg = self.audio_error.clone().unwrap_or_else(|| "audio output device is unavailable".to_string());
                let e = ApiError::new(ErrorCode::AudioDeviceUnavailable, msg);
                self.set_paused_error(&tid, track.duration_ms, &e, now);
                return;
            }
        };
        match res {
            Ok(info) => {
                self.engine_generation = info.generation;
                self.engine_track = Some(track.id.clone());
                self.playback.status = PlaybackStatus::Paused;
                self.playback.position_ms = info.start_position_ms;
                self.playback.duration_ms = info.duration_ms;
                self.playback.error = None;
                self.refresh_engine_next(now);
            }
            Err(e) => {
                let e = map_audio_err(e);
                self.set_paused_error(&tid, track.duration_ms, &e, now);
            }
        }
    }

    fn set_paused_error(&mut self, tid: &TrackId, duration_ms: u64, err: &ApiError, _now: i64) {
        self.engine_stop();
        self.session = None;
        self.playback.status = PlaybackStatus::Error;
        self.playback.track_id = Some(tid.clone());
        self.playback.position_ms = 0;
        self.playback.duration_ms = duration_ms;
        self.playback.error = Some(PlaybackErrorInfo {
            code: err.code,
            message: err.message.clone(),
            track_id: Some(tid.clone()),
            auto_skipped: false,
        });
        self.push_event(
            events::PLAYBACK_ERROR,
            json!({
                "code": err.code,
                "message": err.message,
                "trackId": tid,
                "autoSkipped": false,
                "consecutiveFailures": 1,
            }),
        );
    }

    /// Reconcile audio playback with the queue after a structural edit, undo or
    /// jump. `prev_status` / `prev_track` describe playback before the change.
    pub(crate) fn reconcile_after_queue_change(
        &mut self,
        prev_status: PlaybackStatus,
        prev_track: Option<TrackId>,
        now: i64,
    ) {
        let new_track = self.queue.current_track().cloned();
        match prev_status {
            PlaybackStatus::Playing => match &new_track {
                None => {
                    self.sample_stats(now);
                    self.close_session(now, false);
                    self.engine_stop();
                    self.playback.status = PlaybackStatus::Stopped;
                    self.playback.track_id = None;
                    self.playback.position_ms = 0;
                    self.playback.duration_ms = 0;
                    self.playback.error = None;
                }
                Some(tid) => {
                    let same_and_loaded = prev_track.as_ref() == Some(tid)
                        && self.engine_track.as_ref() == Some(tid)
                        && self.engine.as_ref().map(|e| e.is_playing()).unwrap_or(false);
                    if same_and_loaded {
                        self.playback.track_id = Some(tid.clone());
                        self.playback.mode = self.queue.mode();
                    } else {
                        self.playback.error = None;
                        let _ = self.play_current_with_autoskip(0, now);
                    }
                }
            },
            PlaybackStatus::Paused => match &new_track {
                None => {
                    self.close_session(now, false);
                    self.engine_stop();
                    self.playback.status = PlaybackStatus::Stopped;
                    self.playback.track_id = None;
                    self.playback.position_ms = 0;
                    self.playback.duration_ms = 0;
                    self.playback.error = None;
                }
                Some(tid) => {
                    let same_and_loaded = prev_track.as_ref() == Some(tid) && self.engine_track.as_ref() == Some(tid);
                    if same_and_loaded {
                        self.playback.track_id = Some(tid.clone());
                    } else {
                        self.close_session(now, false);
                        self.load_current_paused(now);
                    }
                }
            },
            _ => {
                self.select_only(now);
            }
        }
    }

    // =============================================================== resume

    fn resume_impl(&mut self, now: i64) -> Result<(), ApiError> {
        if self.remote_playing.is_some() && self.playback.status == PlaybackStatus::Paused {
            let (res, pos, dur) = {
                let Some(eng) = self.engine.as_ref() else {
                    let msg = self.audio_error.clone().unwrap_or_else(|| "audio output device is unavailable".to_string());
                    return Err(ApiError::new(ErrorCode::AudioDeviceUnavailable, msg));
                };
                let r = eng.resume().map_err(map_audio_err);
                (r, eng.position_ms(), eng.duration_ms())
            };
            res?;
            self.playback.status = PlaybackStatus::Playing;
            self.playback.position_ms = pos;
            self.playback.duration_ms = dur;
            self.playback.error = None;
            self.last_progress_emit_ms = now;
            self.last_lyric_track = None;
            return Ok(());
        }
        match self.playback.status {
            PlaybackStatus::Playing => Ok(()),
            PlaybackStatus::Paused => {
                let Some(tid) = self.queue.current_track().cloned() else {
                    return Err(ApiError::new(ErrorCode::Conflict, "queue is empty"));
                };
                let engine_loaded = self
                    .engine
                    .as_ref()
                    .map(|e| e.is_loaded())
                    .unwrap_or(false)
                    && self.engine_track.as_ref() == Some(&tid);
                if !engine_loaded {
                    // Restored-to-paused (not loaded yet) or engine had no file: start at saved position.
                    self.playback.track_id = Some(tid);
                    self.playback.error = None;
                    return self.play_current_with_autoskip(self.playback.position_ms, now);
                }
                let (res, pos, dur) = {
                    let eng = self.engine.as_ref().expect("engine_loaded implies engine");
                    let r = eng.resume().map_err(map_audio_err);
                    (r, eng.position_ms(), eng.duration_ms())
                };
                res?;
                self.playback.status = PlaybackStatus::Playing;
                self.playback.position_ms = pos;
                self.playback.duration_ms = dur;
                self.playback.error = None;
                if self.session.is_none() {
                    let history_id = self.store.start_play_session(&tid, now).ok();
                    self.session = Some(PlaySession {
                        track_id: tid,
                        history_id,
                        duration_ms: dur,
                        started_at_ms: now,
                        last_clock_ms: pos,
                        accumulated_ms: 0,
                        unpersisted_ms: 0,
                        counted: false,
                        completed: false,
                    });
                }
                self.last_progress_emit_ms = now;
                self.last_lyric_track = None;
                self.refresh_engine_next(now);
                Ok(())
            }
            PlaybackStatus::Stopped | PlaybackStatus::Error => {
                if self.sleep.state.phase == "fired" {
                    return Err(ApiError::new(
                        ErrorCode::Conflict,
                        "sleep timer fired; start playback explicitly or cancel/reset sleep",
                    ));
                }
                if self.queue.is_empty() {
                    return Err(ApiError::new(ErrorCode::Conflict, "queue is empty"));
                }
                self.playback.error = None;
                self.play_current_with_autoskip(0, now)
            }
        }
    }

    // ===================================================== remote playback

    /// Start rendering a downloaded online track through the same shared-mode engine
    /// (volume/mute/EQ/spectrum all still apply). Local queue position, play counts
    /// and history are untouched; the local queue stays selected but stopped while
    /// the remote track plays. `audio_path` is the app-cache copy owned by the hub.
    pub(crate) fn start_remote_playback(&mut self, track: &aero_sources::RemoteTrack, audio_path: &Path, stream_kind: &str, now: i64) -> Result<(), ApiError> {
        self.sample_stats(now);
        self.close_session(now, false);
        self.cancel_sleep_for_stop();
        self.engine_stop();
        let info = {
            let Some(eng) = self.engine.as_ref() else {
                let msg = self.audio_error.clone().unwrap_or_else(|| "audio output device is unavailable".to_string());
                return Err(ApiError::new(ErrorCode::AudioDeviceUnavailable, msg));
            };
            eng.play_with_gain(audio_path, 0, 1.0).map_err(map_audio_err)?
        };
        let unified = TrackId::from_raw(track.id.clone());
        self.engine_generation = info.generation;
        self.engine_track = Some(unified.clone());
        self.engine_next = None;
        self.session = None;
        let effective_kind = if stream_kind.is_empty() { track.stream_kind.clone() } else { stream_kind.to_string() };
        self.playback.status = PlaybackStatus::Playing;
        self.playback.track_id = Some(unified);
        self.playback.position_ms = info.start_position_ms;
        self.playback.duration_ms = info.duration_ms;
        self.playback.error = None;
        self.playback.remote = Some(RemoteNowPlaying {
            source_id: track.source_id.clone(), track_id: track.id.clone(), title: track.title.clone(), artists: track.artists.clone(), album: track.album.clone(),
            preview: effective_kind == "preview" || track.stream_kind == "preview", stream_kind: effective_kind.clone(),
            cover_url: track.cover_url.clone(), web_url: track.web_url.clone(),
        });
        self.remote_playing = Some(crate::sources::RemotePlaying { track: track.clone() });
        self.last_progress_emit_ms = now;
        self.last_lyric_track = None;
        self.push_event("remote.playbackStarted", json!({
            "sourceId": track.source_id, "trackId": track.id, "title": track.title, "artists": track.artists,
            "streamKind": effective_kind, "preview": effective_kind == "preview" || track.stream_kind == "preview",
            "durationMs": info.duration_ms, "codec": info.codec,
        }));
        Ok(())
    }

    fn finish_remote_playback(&mut self, failed: bool, error: Option<AudioError>, _now: i64) {
        let Some(rp) = self.remote_playing.take() else { return };
        let source_id = rp.track.source_id.clone();
        let track_id = rp.track.id.clone();
        let dur = self.playback.duration_ms;
        if let Some(eng) = &self.engine { eng.stop(); }
        self.engine_track = None;
        self.engine_generation = 0;
        self.engine_next = None;
        self.playback.remote = None;
        if failed {
            let api = map_audio_err(error.unwrap_or_else(|| AudioError::io("remote playback failed")));
            let message = api.message.clone();
            self.playback.status = PlaybackStatus::Error;
            self.playback.track_id = None;
            self.playback.position_ms = 0;
            self.playback.duration_ms = 0;
            self.playback.error = Some(PlaybackErrorInfo { code: api.code, message: message.clone(), track_id: Some(TrackId::from_raw(track_id.clone())), auto_skipped: false });
            self.push_event(events::PLAYBACK_ERROR, json!({"code": api.code, "message": message, "trackId": track_id, "autoSkipped": false, "consecutiveFailures": 1}));
            self.push_event("remote.playbackError", json!({"sourceId": source_id, "trackId": track_id, "code": api.code, "message": message}));
        } else {
            self.playback.status = PlaybackStatus::Stopped;
            self.playback.track_id = self.queue.current_track().cloned();
            self.playback.duration_ms = self.current_track_duration();
            self.playback.position_ms = 0;
            self.playback.error = None;
            self.push_event("remote.playbackEnded", json!({"sourceId": source_id, "trackId": track_id, "completed": true, "durationMs": dur}));
        }
    }

    // ===================================================== playback handlers

    pub(crate) fn h_playback_play(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let paths = p.opt_str_vec("paths")?;
        let track_ids = p.opt_str_vec("trackIds")?;
        let track_id = p.opt_str("trackId")?;
        let start_index = p.opt_u32("startIndex")?;

        if let Some(paths) = paths {
            if paths.is_empty() {
                return Err(ApiError::invalid_params("`paths` must not be empty"));
            }
            self.clear_sleep_fired_on_explicit_action();
            let imported = self.import_files(&paths, now);
            let ids: Vec<TrackId> = imported.tracks.iter().map(|t| t.id.clone()).collect();
            if ids.is_empty() {
                self.commit_state(now);
                let detail = imported.failed.first().map(|f| format!("{}: {}", f.path, f.error)).unwrap_or_else(|| "no importable audio files".into());
                return Err(ApiError::new(ErrorCode::TrackUnavailable, format!("no playable files were imported ({detail})")));
            }
            let idx = start_index.unwrap_or(0) as usize;
            if idx >= ids.len() {
                return Err(ApiError::invalid_params(format!("`startIndex` {idx} out of range (got {} tracks)", ids.len())));
            }
            self.playback.error = None;
            self.queue.replace(ids, Some(idx), &mut self.rng);
            let res = self.play_current_with_autoskip(0, now);
            self.commit_state(now);
            return match res {
                Ok(()) => self.playback_json(),
                Err(e) => Err(e),
            };
        }

        if let Some(ids) = track_ids {
            if ids.is_empty() {
                return Err(ApiError::invalid_params("`trackIds` must not be empty"));
            }
            self.clear_sleep_fired_on_explicit_action();
            let idx = start_index.unwrap_or(0) as usize;
            if idx >= ids.len() {
                return Err(ApiError::invalid_params(format!("`startIndex` {idx} out of range (got {} tracks)", ids.len())));
            }
            let ids: Vec<TrackId> = ids.into_iter().map(TrackId::from_raw).collect();
            self.playback.error = None;
            self.queue.replace(ids, Some(idx), &mut self.rng);
            let res = self.play_current_with_autoskip(0, now);
            self.commit_state(now);
            return match res {
                Ok(()) => self.playback_json(),
                Err(e) => Err(e),
            };
        }

        if let Some(tid) = track_id {
            self.clear_sleep_fired_on_explicit_action();
            let tid = TrackId::from_raw(tid);
            if let Some(pos) = self.queue.entries().iter().position(|e| e.track_id == tid) {
                self.queue.jump(pos).map_err(queue_err)?;
            } else {
                self.queue.insert_next(std::slice::from_ref(&tid), &mut self.rng);
            }
            self.playback.error = None;
            let res = self.play_current_with_autoskip(0, now);
            self.commit_state(now);
            return match res {
                Ok(()) => self.playback_json(),
                Err(e) => Err(e),
            };
        }

        // No arguments: resume paused / start stopped / no-op when playing.
        match self.playback.status {
            PlaybackStatus::Playing => {
                self.refresh_live_position(now);
                self.playback_json()
            }
            PlaybackStatus::Paused => {
                let r = self.resume_impl(now);
                self.commit_state(now);
                r.and_then(|_| self.playback_json())
            }
            PlaybackStatus::Stopped | PlaybackStatus::Error => {
                if self.queue.is_empty() {
                    return Err(ApiError::new(ErrorCode::Conflict, "queue is empty"));
                }
                self.clear_sleep_fired_on_explicit_action();
                self.playback.error = None;
                let r = self.play_current_with_autoskip(0, now);
                self.commit_state(now);
                r.and_then(|_| self.playback_json())
            }
        }
    }

    pub(crate) fn h_playback_pause(&mut self, _p: &Params, now: i64) -> Result<Value, ApiError> {
        if self.playback.status != PlaybackStatus::Playing {
            self.refresh_live_position(now);
            return self.playback_json();
        }
        self.sample_stats(now);
        if let Some(eng) = &self.engine {
            eng.pause();
        }
        self.playback.status = PlaybackStatus::Paused;
        self.flush_progress(now, false);
        self.commit_state(now);
        self.playback_json()
    }

    pub(crate) fn h_playback_resume(&mut self, _p: &Params, now: i64) -> Result<Value, ApiError> {
        let r = self.resume_impl(now);
        self.commit_state(now);
        r.and_then(|_| self.playback_json())
    }

    pub(crate) fn h_playback_toggle(&mut self, _p: &Params, now: i64) -> Result<Value, ApiError> {
        match self.playback.status {
            PlaybackStatus::Playing => self.h_playback_pause(&Params::empty(), now),
            _ => self.h_playback_resume(&Params::empty(), now),
        }
    }

    pub(crate) fn h_playback_stop(&mut self, _p: &Params, now: i64) -> Result<Value, ApiError> {
        self.sample_stats(now);
        self.close_session(now, false);
        self.cancel_sleep_for_stop();
        self.engine_stop();
        self.playback.status = PlaybackStatus::Stopped;
        self.playback.error = None;
        self.playback.position_ms = 0;
        self.playback.track_id = self.queue.current_track().cloned();
        self.playback.duration_ms = self.current_track_duration();
        self.commit_state(now);
        self.playback_json()
    }

    pub(crate) fn h_playback_seek(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let position = p.u64("positionMs")?;
        if !matches!(self.playback.status, PlaybackStatus::Playing | PlaybackStatus::Paused) {
            return Err(ApiError::new(ErrorCode::Conflict, "nothing is loaded; start or resume playback before seeking"));
        }
        let dur = self.playback.duration_ms;
        let target = crate::clamp_position(position, dur);
        let loaded = self
            .engine
            .as_ref()
            .map(|e| e.is_loaded())
            .unwrap_or(false)
            && self.engine_track.is_some()
            && self.engine_track == self.playback.track_id;
        let actual = if loaded {
            let eng = self.engine.as_ref().expect("loaded implies engine");
            eng.seek(target).map_err(map_audio_err)?;
            self.engine_next = None;
            eng.position_ms()
        } else {
            target
        };
        self.playback.position_ms = actual;
        if let Some(s) = self.session.as_mut() {
            s.last_clock_ms = actual;
        }
        self.last_progress_emit_ms = 0;
        self.last_lyric_track = None;
        self.refresh_engine_next(now);
        self.commit_state(now);
        self.playback_json()
    }

    pub(crate) fn h_playback_next(&mut self, _p: &Params, now: i64) -> Result<Value, ApiError> {
        let prev_status = self.playback.status;
        if self.queue.is_empty() {
            self.refresh_live_position(now);
            return self.playback_json();
        }
        if matches!(prev_status, PlaybackStatus::Stopped | PlaybackStatus::Error) {
            let outcome = self.queue.advance_manual(&mut self.rng);
            if matches!(outcome, AdvanceOutcome::Play(_)) {
                self.select_only(now);
            }
            self.commit_state(now);
            return self.playback_json();
        }
        let outcome = self.queue.advance_manual(&mut self.rng);
        match outcome {
            AdvanceOutcome::Play(_) => {
                self.playback.error = None;
                let r = self.play_current_with_autoskip(0, now);
                self.commit_state(now);
                r.and_then(|_| self.playback_json())
            }
            AdvanceOutcome::Stop => {
                self.sample_stats(now);
                self.close_session(now, false);
                self.engine_stop();
                self.playback.status = PlaybackStatus::Stopped;
                self.playback.position_ms = 0;
                self.playback.track_id = self.queue.current_track().cloned();
                self.playback.duration_ms = self.current_track_duration();
                self.playback.error = None;
                self.commit_state(now);
                self.playback_json()
            }
            AdvanceOutcome::Repeat => {
                let r = self.play_current_with_autoskip(0, now);
                self.commit_state(now);
                r.and_then(|_| self.playback_json())
            }
        }
    }

    pub(crate) fn h_playback_prev(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let restart_if_late = p.opt_bool("restartIfLate")?.unwrap_or(true);
        let prev_status = self.playback.status;
        if self.queue.is_empty() {
            self.refresh_live_position(now);
            return self.playback_json();
        }
        let pos = if matches!(prev_status, PlaybackStatus::Playing | PlaybackStatus::Paused) {
            self.live_position_ms()
        } else {
            0
        };
        let outcome = self.queue.previous(pos, 3_000, restart_if_late, &mut self.rng);
        match outcome {
            PrevOutcome::Restart => {
                if matches!(prev_status, PlaybackStatus::Playing | PlaybackStatus::Paused) {
                    let loaded = self
                        .engine
                        .as_ref()
                        .map(|e| e.is_loaded())
                        .unwrap_or(false)
                        && self.engine_track.is_some()
                        && self.engine_track == self.playback.track_id;
                    if loaded {
                        let actual = {
                            let eng = self.engine.as_ref().expect("loaded implies engine");
                            eng.seek(0).map_err(map_audio_err)?;
                            eng.position_ms()
                        };
                        self.playback.position_ms = actual;
                    } else {
                        self.playback.position_ms = 0;
                    }
                    if let Some(s) = self.session.as_mut() {
                        s.last_clock_ms = 0;
                    }
                    self.last_progress_emit_ms = 0;
                } else {
                    self.playback.position_ms = 0;
                    self.select_only(now);
                    self.playback.position_ms = 0;
                }
                self.commit_state(now);
                self.playback_json()
            }
            PrevOutcome::Play(_) => {
                if matches!(prev_status, PlaybackStatus::Playing | PlaybackStatus::Paused) {
                    self.playback.error = None;
                    let r = self.play_current_with_autoskip(0, now);
                    self.commit_state(now);
                    r.and_then(|_| self.playback_json())
                } else {
                    self.select_only(now);
                    self.commit_state(now);
                    self.playback_json()
                }
            }
        }
    }

    pub(crate) fn h_playback_set_volume(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let v = p.f64("volume")?;
        if !v.is_finite() || !(0.0..=1.0).contains(&v) {
            return Err(ApiError::invalid_params("`volume` must be a number in 0.0..=1.0"));
        }
        self.playback.volume = v as f32;
        if let Some(eng) = &self.engine {
            eng.set_volume(self.playback.volume);
        }
        self.commit_state(now);
        self.playback_json()
    }

    pub(crate) fn h_playback_set_muted(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let muted = p.bool("muted")?;
        self.playback.muted = muted;
        if let Some(eng) = &self.engine {
            eng.set_muted(muted);
        }
        self.commit_state(now);
        self.playback_json()
    }

    pub(crate) fn h_playback_set_mode(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let raw = p.str("mode")?;
        let mode = PlayMode::parse(&raw)
            .ok_or_else(|| ApiError::invalid_params(format!("unknown mode `{raw}`; expected sequential|repeatAll|repeatOne|shuffle")))?;
        self.queue.set_mode(mode, &mut self.rng);
        self.playback.mode = mode;
        self.refresh_engine_next(now);
        self.commit_state(now);
        self.playback_json()
    }

    // ======================================================== queue handlers

    pub(crate) fn h_queue_set(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let ids_raw = p.str_vec("trackIds")?;
        let start_index = p.opt_u32("startIndex")?;
        if !ids_raw.is_empty() {
            let idx = start_index.unwrap_or(0) as usize;
            if idx >= ids_raw.len() {
                return Err(ApiError::invalid_params(format!("`startIndex` {idx} out of range (got {} tracks)", ids_raw.len())));
            }
        }
        let ids: Vec<TrackId> = ids_raw.into_iter().map(TrackId::from_raw).collect();
        self.sample_stats(now);
        self.close_session(now, false);
        self.engine_stop();
        self.queue.replace(ids, start_index.map(|i| i as usize), &mut self.rng);
        self.playback.status = PlaybackStatus::Stopped;
        self.playback.error = None;
        self.playback.position_ms = 0;
        self.sync_selected_fields();
        self.commit_state(now);
        Ok(serde_json::to_value(self.queue_view()).map_err(crate::json_err)?)
    }

    pub(crate) fn h_queue_add(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let ids: Vec<TrackId> = p.str_vec("trackIds")?.into_iter().map(TrackId::from_raw).collect();
        if ids.is_empty() {
            return Err(ApiError::invalid_params("`trackIds` must not be empty"));
        }
        let before = self.queue.current_uid();
        self.queue.append(&ids, &mut self.rng);
        if before.is_none() && !matches!(self.playback.status, PlaybackStatus::Playing | PlaybackStatus::Paused) {
            self.sync_selected_fields();
        }
        self.commit_state(now);
        Ok(serde_json::to_value(self.queue_view()).map_err(crate::json_err)?)
    }

    pub(crate) fn h_queue_play_next(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let ids: Vec<TrackId> = p.str_vec("trackIds")?.into_iter().map(TrackId::from_raw).collect();
        if ids.is_empty() {
            return Err(ApiError::invalid_params("`trackIds` must not be empty"));
        }
        let before = self.queue.current_uid();
        self.queue.insert_next(&ids, &mut self.rng);
        if before.is_none() && !matches!(self.playback.status, PlaybackStatus::Playing | PlaybackStatus::Paused) {
            self.sync_selected_fields();
        }
        self.commit_state(now);
        Ok(serde_json::to_value(self.queue_view()).map_err(crate::json_err)?)
    }

    pub(crate) fn h_queue_remove(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let index = p.u32("index")? as usize;
        let prev_status = self.playback.status;
        let prev_track = self.playback.track_id.clone();
        let prev_uid = self.queue.current_uid();
        self.queue.remove(index).map_err(queue_err)?;
        let same_current = prev_uid.is_some() && self.queue.current_uid() == prev_uid;
        if !same_current {
            self.reconcile_after_queue_change(prev_status, prev_track, now);
        }
        self.commit_state(now);
        Ok(serde_json::to_value(self.queue_view()).map_err(crate::json_err)?)
    }

    pub(crate) fn h_queue_move(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let from = p.u32("from")? as usize;
        let to = p.u32("to")? as usize;
        self.queue.move_item(from, to).map_err(queue_err)?;
        self.commit_state(now);
        Ok(serde_json::to_value(self.queue_view()).map_err(crate::json_err)?)
    }

    pub(crate) fn h_queue_clear(&mut self, _p: &Params, now: i64) -> Result<Value, ApiError> {
        self.sample_stats(now);
        self.close_session(now, false);
        self.engine_stop();
        self.queue.clear();
        self.playback.status = PlaybackStatus::Stopped;
        self.playback.track_id = None;
        self.playback.position_ms = 0;
        self.playback.duration_ms = 0;
        self.playback.error = None;
        self.commit_state(now);
        Ok(serde_json::to_value(self.queue_view()).map_err(crate::json_err)?)
    }

    pub(crate) fn h_queue_undo(&mut self, _p: &Params, now: i64) -> Result<Value, ApiError> {
        let prev_status = self.playback.status;
        let prev_track = self.playback.track_id.clone();
        self.queue.undo(&mut self.rng).map_err(|e| match e {
            QueueError::NothingToUndo => ApiError::new(ErrorCode::Conflict, "nothing to undo"),
            other => ApiError::invalid_params(other.to_string()),
        })?;
        self.reconcile_after_queue_change(prev_status, prev_track, now);
        self.commit_state(now);
        Ok(serde_json::to_value(self.queue_view()).map_err(crate::json_err)?)
    }

    pub(crate) fn h_queue_jump(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let index = p.u32("index")? as usize;
        if self.queue.is_empty() {
            return Err(ApiError::invalid_params("queue is empty (cannot jump)"));
        }
        let prev_status = self.playback.status;
        let prev_track = self.playback.track_id.clone();
        let target = self.queue.track_at(index).cloned().ok_or_else(|| {
            ApiError::invalid_params(format!("`index` {index} out of range (queue length {})", self.queue.len()))
        })?;
        self.clear_sleep_fired_on_explicit_action();
        self.queue.jump(index).map_err(queue_err)?;
        let same = prev_track.as_ref() == Some(&target);
        if !(same && matches!(prev_status, PlaybackStatus::Playing | PlaybackStatus::Paused)) {
            self.reconcile_after_queue_change(prev_status, prev_track, now);
        } else {
            self.playback.track_id = Some(target);
        }
        self.commit_state(now);
        Ok(serde_json::to_value(self.queue_view()).map_err(crate::json_err)?)
    }
}

pub(crate) fn queue_err(e: QueueError) -> ApiError {
    match e {
        QueueError::IndexOutOfRange { index, len } => {
            ApiError::invalid_params(format!("index {index} out of range (length {len})")).with_details(json!({"index": index, "len": len}))
        }
        QueueError::NothingToUndo => ApiError::new(ErrorCode::Conflict, "nothing to undo"),
    }
}
