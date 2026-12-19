//! DSP configuration endpoints: real 10-band equalizer, ReplayGain, playback
//! transitions, on-demand FFT and the sleep/wind-down state machine.

use aero_audio::{FadeCurve, TransitionConfig, TransitionMode};
use aero_core::*;
use aero_dsp::{compute_replay_gain, ReplayGainConfig, ReplayGainDecision, ReplayGainMode, ReplayGainSource, ReplayGainTags, EQ_FREQUENCIES_HZ};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{map_store, Inner, Params};

fn to_value<T: Serialize>(v: &T) -> Result<Value, ApiError> { serde_json::to_value(v).map_err(crate::json_err) }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EqPreset { pub id: String, pub name: String, pub builtin: bool, pub gains_db: [f32; 10], pub preamp_db: f32 }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct EqStored {
    pub enabled: bool,
    pub bypassed: bool,
    pub active_preset_id: String,
    pub preamp_db: f32,
    pub gains_db: [f32; 10],
    pub custom_presets: Vec<EqPreset>,
}
impl Default for EqStored {
    fn default() -> Self { Self { enabled: false, bypassed: false, active_preset_id: "flat".into(), preamp_db: 0.0, gains_db: [0.0; 10], custom_presets: Vec::new() } }
}

pub(crate) fn builtin_presets() -> Vec<EqPreset> {
    let p = |id: &str, name: &str, gains: [f32; 10], preamp: f32| EqPreset { id: id.into(), name: name.into(), builtin: true, gains_db: gains, preamp_db: preamp };
    vec![
        p("flat", "平直", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0),
        p("pop", "流行", [1.5, 1.0, -0.5, -1.0, 0.5, 1.5, 2.0, 1.5, 1.0, 0.5], -1.0),
        p("rock", "摇滚", [3.0, 2.5, 1.5, 0.0, -1.0, -0.5, 1.0, 2.0, 3.0, 3.5], -2.0),
        p("jazz", "爵士", [2.0, 1.0, 0.5, 1.0, 1.5, 1.5, 1.0, 1.5, 2.0, 2.5], -1.5),
        p("classical", "古典", [1.5, 1.0, 0.0, -0.5, -0.5, 0.0, 0.5, 1.0, 1.5, 2.0], -1.0),
        p("electronic", "电子", [4.0, 3.0, 1.5, 0.0, -1.0, -0.5, 1.0, 2.0, 3.0, 4.0], -2.5),
        p("vocal", "人声", [-2.0, -1.0, 0.0, 1.0, 1.5, 2.0, 1.5, 1.0, 0.0, -1.0], -1.0),
        p("bassBoost", "低频增强", [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], -3.0),
        p("trebleBoost", "高频增强", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.5, 3.0, 4.5, 6.0], -3.0),
        p("night", "夜间", [-1.5, -1.0, 0.0, 0.5, 1.0, 0.5, 0.0, -0.5, -1.5, -2.5], 0.0),
    ]
}

fn validate_gains(gains: &[f32]) -> Result<[f32; 10], ApiError> {
    if gains.len() != 10 || gains.iter().any(|g| !g.is_finite() || !(-24.0..=24.0).contains(g)) {
        return Err(ApiError::invalid_params("`gainsDb` must contain exactly 10 finite numbers within -24..=24 dB"));
    }
    let mut out = [0.0; 10];
    out.copy_from_slice(gains);
    Ok(out)
}
fn validate_preamp(v: f32) -> Result<f32, ApiError> {
    if v.is_finite() && (-24.0..=24.0).contains(&v) { Ok(v) } else { Err(ApiError::invalid_params("`preampDb` must be within -24..=24 dB")) }
}
fn validate_preset_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    let n = name.chars().count();
    if !(1..=40).contains(&n) { return Err(ApiError::invalid_params("preset name must be 1..=40 characters")); }
    if matches!(name.to_lowercase().as_str(), "flat" | "custom") { return Err(ApiError::invalid_params("preset name is reserved")); }
    Ok(name.to_string())
}

pub(crate) fn parse_eq(raw: Option<&str>) -> EqStored {
    raw.and_then(|s| serde_json::from_str::<EqStored>(s).ok()).map(|mut e| {
        e.gains_db = e.gains_db.map(|g| if g.is_finite() { g.clamp(-24.0, 24.0) } else { 0.0 });
        e.preamp_db = if e.preamp_db.is_finite() { e.preamp_db.clamp(-24.0, 24.0) } else { 0.0 };
        e.custom_presets.retain(|p| !p.builtin);
        e
    }).unwrap_or_default()
}

impl Inner {
    fn eq_api_state(&self) -> Value {
        let e = &self.eq_state;
        let mut presets = builtin_presets();
        presets.extend(e.custom_presets.iter().cloned());
        json!({
            "enabled": e.enabled, "bypassed": e.bypassed, "activePresetId": e.active_preset_id,
            "preampDb": e.preamp_db, "gainsDb": e.gains_db, "bandFrequenciesHz": EQ_FREQUENCIES_HZ,
            "presets": presets,
        })
    }
    fn eq_changed(&mut self) {
        self.dirty = true;
        if let Some(eng) = &self.engine {
            eng.set_equalizer(self.eq_state.gains_db, self.eq_state.preamp_db, self.eq_state.enabled, self.eq_state.bypassed);
        }
    }
    pub(crate) fn h_eq_get(&mut self) -> Result<Value, ApiError> { Ok(self.eq_api_state()) }
    pub(crate) fn h_eq_set_enabled(&mut self, p: &Params) -> Result<Value, ApiError> {
        self.eq_state.enabled = p.bool("enabled")?;
        self.eq_changed(); Ok(self.eq_api_state())
    }
    pub(crate) fn h_eq_set_bypass(&mut self, p: &Params) -> Result<Value, ApiError> {
        self.eq_state.bypassed = p.bool("bypassed")?;
        self.eq_changed(); Ok(self.eq_api_state())
    }
    pub(crate) fn h_eq_set_bands(&mut self, p: &Params) -> Result<Value, ApiError> {
        let raw: Vec<f32> = p.parse("gainsDb")?;
        let gains = validate_gains(&raw)?;
        let preamp = match p.raw("preampDb") { Some(v) => v.as_f64().ok_or_else(|| ApiError::invalid_params("`preampDb` must be a number"))? as f32, None => self.eq_state.preamp_db };
        let preamp = validate_preamp(preamp)?;
        let preset_id = if let Some(id) = p.opt_str("presetId")? {
            if !builtin_presets().iter().chain(self.eq_state.custom_presets.iter()).any(|x| x.id == id) {
                return Err(ApiError::not_found(format!("equalizer preset {id} not found")));
            }
            id
        } else { "custom".to_string() };
        let bypass = p.opt_bool("bypass")?;
        self.eq_state.gains_db = gains; self.eq_state.preamp_db = preamp; self.eq_state.active_preset_id = preset_id;
        if let Some(b) = bypass { self.eq_state.bypassed = b; }
        self.eq_changed(); Ok(self.eq_api_state())
    }
    pub(crate) fn h_eq_apply_preset(&mut self, p: &Params) -> Result<Value, ApiError> {
        let id = p.str("presetId")?;
        let preset = builtin_presets().into_iter().chain(self.eq_state.custom_presets.iter().cloned()).find(|x| x.id == id)
            .ok_or_else(|| ApiError::not_found(format!("equalizer preset {id} not found")))?;
        self.eq_state.active_preset_id = preset.id; self.eq_state.gains_db = preset.gains_db; self.eq_state.preamp_db = preset.preamp_db;
        self.eq_changed(); Ok(self.eq_api_state())
    }
    pub(crate) fn h_eq_save_preset(&mut self, p: &Params) -> Result<Value, ApiError> {
        let name = validate_preset_name(&p.str("name")?)?;
        let raw: Vec<f32> = p.parse("gainsDb")?;
        let gains = validate_gains(&raw)?;
        let preamp = match p.opt_f64("preampDb")? { Some(v) => validate_preamp(v as f32)?, None => self.eq_state.preamp_db };
        let overwrite = p.opt_bool("overwrite")?.unwrap_or(false);
        let existing_id = p.opt_str("presetId")?;
        if let Some(id) = &existing_id {
            if builtin_presets().iter().any(|x| &x.id == id) { return Err(ApiError::new(ErrorCode::Conflict, "built-in presets are read-only")); }
            let Some(i) = self.eq_state.custom_presets.iter().position(|x| &x.id == id) else { return Err(ApiError::not_found(format!("equalizer preset {id} not found"))); };
            if !overwrite { return Err(ApiError::new(ErrorCode::Conflict, "preset already exists; set overwrite=true to replace it")); }
            if self.eq_state.custom_presets.iter().enumerate().any(|(j,x)| j != i && x.name.to_lowercase() == name.to_lowercase()) { return Err(ApiError::new(ErrorCode::Conflict, format!("preset name already exists: {name}"))); }
            self.eq_state.custom_presets[i].name = name.clone(); self.eq_state.custom_presets[i].gains_db = gains; self.eq_state.custom_presets[i].preamp_db = preamp;
        } else {
            if self.eq_state.custom_presets.iter().any(|x| x.name.to_lowercase() == name.to_lowercase()) { return Err(ApiError::new(ErrorCode::Conflict, format!("preset name already exists: {name}"))); }
            let id = format!("eqp_{}", uuid::Uuid::new_v4().simple());
            self.eq_state.custom_presets.push(EqPreset { id, name, builtin: false, gains_db: gains, preamp_db: preamp });
        }
        // Saving a preset records it; the caller chooses when to apply it.
        self.dirty = true;
        Ok(self.eq_api_state())
    }
    pub(crate) fn h_eq_rename_preset(&mut self, p: &Params) -> Result<Value, ApiError> {
        let id = p.str("presetId")?;
        let name = validate_preset_name(&p.str("name")?)?;
        if builtin_presets().iter().any(|x| x.id == id) { return Err(ApiError::new(ErrorCode::Conflict, "built-in presets are read-only")); }
        let Some(i) = self.eq_state.custom_presets.iter().position(|x| x.id == id) else { return Err(ApiError::not_found(format!("equalizer preset {id} not found"))); };
        if self.eq_state.custom_presets.iter().enumerate().any(|(j,x)| j != i && x.name.to_lowercase() == name.to_lowercase()) { return Err(ApiError::new(ErrorCode::Conflict, format!("preset name already exists: {name}"))); }
        self.eq_state.custom_presets[i].name = name;
        self.dirty = true;
        Ok(self.eq_api_state())
    }
    pub(crate) fn h_eq_delete_preset(&mut self, p: &Params) -> Result<Value, ApiError> {
        let id = p.str("presetId")?;
        if builtin_presets().iter().any(|x| x.id == id) { return Err(ApiError::new(ErrorCode::Conflict, "built-in presets are read-only")); }
        let Some(i) = self.eq_state.custom_presets.iter().position(|x| x.id == id) else { return Err(ApiError::not_found(format!("equalizer preset {id} not found"))); };
        self.eq_state.custom_presets.remove(i);
        if self.eq_state.active_preset_id == id {
            self.eq_state.active_preset_id = "flat".into(); self.eq_state.gains_db = [0.0; 10]; self.eq_state.preamp_db = 0.0;
            self.eq_changed();
        } else { self.dirty = true; }
        Ok(self.eq_api_state())
    }
    pub(crate) fn h_eq_reset(&mut self) -> Result<Value, ApiError> {
        let customs = std::mem::take(&mut self.eq_state.custom_presets);
        self.eq_state = EqStored { custom_presets: customs, ..Default::default() };
        self.eq_changed(); Ok(self.eq_api_state())
    }

    // ------------------------------------------------------------ ReplayGain
    pub(crate) fn rg_tags(&self, tid: &TrackId) -> ReplayGainTags {
        match self.store.get_track_replay_gain(tid) {
            Ok(Some((tg, tp, ag, ap))) => ReplayGainTags { track_gain_db: tg, track_peak: tp, album_gain_db: ag, album_peak: ap },
            _ => ReplayGainTags::default(),
        }
    }
    pub(crate) fn rg_decision(&self, tid: &TrackId) -> ReplayGainDecision { compute_replay_gain(&self.replay_gain, &self.rg_tags(tid)) }
    pub(crate) fn h_rg_get_config(&self) -> Result<Value, ApiError> { to_value(&self.replay_gain) }
    pub(crate) fn h_rg_set_config(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let mut base = serde_json::to_value(self.replay_gain).map_err(crate::json_err)?;
        let obj = base.as_object_mut().ok_or_else(|| ApiError::internal("config serialization"))?;
        let allowed = ["enabled", "mode", "preampDb", "preventClipping", "fallbackToAlbum"];
        let mut provided = false;
        if let Some(Value::Object(patch)) = p.raw("patch") {
            for (k, v) in patch {
                if !allowed.contains(&k.as_str()) { return Err(ApiError::invalid_params(format!("unknown ReplayGain option `{k}`"))); }
                obj.insert(k.clone(), v.clone()); provided = true;
            }
        }
        for k in allowed {
            if let Some(v) = p.raw(k) { obj.insert(k.into(), v.clone()); provided = true; }
        }
        if !provided { return Err(ApiError::invalid_params("no ReplayGain options supplied")); }
        let cfg: ReplayGainConfig = serde_json::from_value(base).map_err(|e| ApiError::invalid_params(format!("invalid ReplayGain config: {e}")))?;
        if !cfg.preamp_db.is_finite() || !(-15.0..=15.0).contains(&cfg.preamp_db) { return Err(ApiError::invalid_params("`preampDb` must be within -15..=15")); }
        self.replay_gain = cfg;
        self.dirty = true;
        // Apply immediately to audible output and re-evaluate the prequeued next track.
        if let Some(tid) = self.playback.track_id.clone() { let d = self.rg_decision(&tid); if let Some(eng)=&self.engine { eng.set_replay_gain(d.linear_gain); } }
        self.refresh_engine_next(now);
        to_value(&self.replay_gain)
    }
    pub(crate) fn h_rg_track_info(&mut self, p: &Params) -> Result<Value, ApiError> {
        let tid = TrackId::from_raw(p.str("trackId")?);
        if self.store.get_track(&tid).map_err(|e| map_store(e, "get track"))?.is_none() { return Err(ApiError::not_found(format!("track {tid} not found"))); }
        let tags = self.rg_tags(&tid);
        let decision = compute_replay_gain(&self.replay_gain, &tags);
        Ok(json!({
            "trackId": tid, "trackGainDb": tags.track_gain_db, "trackPeak": tags.track_peak,
            "albumGainDb": tags.album_gain_db, "albumPeak": tags.album_peak, "decision": decision,
        }))
    }

    // ------------------------------------------------------------ transitions
    pub(crate) fn h_transition_get(&self) -> Result<Value, ApiError> { to_value(&self.transition) }
    pub(crate) fn h_transition_set(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let mut cfg = self.transition.clone();
        if let Some(mode) = p.opt_str("mode")? {
            cfg.mode = match mode.as_str() { "off" => TransitionMode::Off, "gapless" => TransitionMode::Gapless, "crossfade" => TransitionMode::Crossfade, _ => return Err(ApiError::invalid_params("`mode` must be off|gapless|crossfade")) };
        }
        if let Some(ms) = p.opt_u32("crossfadeMs")? {
            if ms > 30_000 { return Err(ApiError::invalid_params("`crossfadeMs` must be within 0..=30000")); }
            cfg.crossfade_ms = ms;
        }
        if let Some(curve) = p.opt_str("curve")? {
            cfg.curve = match curve.as_str() { "linear" => FadeCurve::Linear, "equalPower" => FadeCurve::EqualPower, "sCurve" => FadeCurve::SCurve, _ => return Err(ApiError::invalid_params("`curve` must be linear|equalPower|sCurve")) };
        }
        self.transition = cfg.clone();
        self.dirty = true;
        if let Some(eng) = &self.engine { eng.set_transition(cfg); }
        self.refresh_engine_next(now);
        self.h_transition_get()
    }

    // -------------------------------------------------------------- spectrum
    pub(crate) fn h_spectrum_set_enabled(&mut self, p: &Params) -> Result<Value, ApiError> {
        self.spectrum_enabled = p.bool("enabled")?;
        if let Some(eng) = &self.engine { eng.set_spectrum_enabled(self.spectrum_enabled); }
        Ok(json!({"enabled": self.spectrum_enabled}))
    }
    pub(crate) fn h_spectrum_get(&mut self) -> Result<Value, ApiError> {
        let active = self.spectrum_enabled && self.playback.status == PlaybackStatus::Playing;
        let snap = if active { self.engine.as_ref().and_then(|e| e.latest_spectrum()) } else { None };
        match snap {
            Some(s) => Ok(json!({
                "enabled": self.spectrum_enabled, "active": true, "sampleRateHz": s.sample_rate_hz,
                "fftSize": s.fft_size, "bins": s.bins, "sequence": s.sequence, "updatedAtMs": crate::now_ms(),
                "frequenciesHz": s.frequencies_hz, "magnitudesDb": s.magnitudes_db,
            })),
            None => Ok(json!({
                "enabled": self.spectrum_enabled, "active": false, "sampleRateHz": self.engine.as_ref().map(|e| e.output_info().sample_rate_hz).unwrap_or(0),
                "fftSize": 2048, "bins": 1024, "sequence": 0, "updatedAtMs": 0, "frequenciesHz": [], "magnitudesDb": [],
            })),
        }
    }

    // ----------------------------------------------------------- sleep timer
    pub(crate) fn h_sleep_get(&mut self, now: i64) -> Result<Value, ApiError> {
        self.tick_sleep(now);
        to_value(&self.sleep.state)
    }
    pub(crate) fn h_sleep_set(&mut self, p: &Params, now: i64) -> Result<Value, ApiError> {
        let action = p.str("action")?;
        let fade = p.opt_u32("fadeOutMs")?.unwrap_or(0);
        if fade > 300_000 { return Err(ApiError::invalid_params("`fadeOutMs` must be within 0..=300000")); }
        let mut st = SleepState::default();
        st.armed = true; st.phase = "armed".into(); st.fade_out_ms = fade;
        match action.as_str() {
            "duration" => {
                let dur = p.u64("durationMs")?;
                if !(1_000..=86_400_000).contains(&dur) { return Err(ApiError::invalid_params("`durationMs` must be within 1000..=86400000")); }
                st.action = Some("duration".into()); st.duration_ms = Some(dur); st.fires_at_ms = Some(now.saturating_add(dur as i64)); st.remaining_ms = Some(dur);
                self.sleep.action = Some(SleepAction::Duration); self.sleep.fires_at_ms = Some(now.saturating_add(dur as i64));
            }
            "endOfTrack" => {
                if self.playback.status != PlaybackStatus::Playing { return Err(ApiError::new(ErrorCode::Conflict, "end-of-track sleep requires active playback")); }
                st.action = Some("endOfTrack".into());
                self.sleep.action = Some(SleepAction::EndOfTrack); self.sleep.fires_at_ms = None;
                // Do not prequeue a gapless/crossfade successor while waiting for end-of-track.
                self.cancel_engine_next();
                if let Some(eng) = &self.engine { eng.set_transition(self.effective_transition()); }
            }
            _ => return Err(ApiError::invalid_params("`action` must be duration|endOfTrack")),
        }
        st.progress = 0.0; st.remaining_ms = st.fires_at_ms.map(|f| (f - now).max(0) as u64);
        self.sleep.state = st; self.sleep.last_emit_ms = 0;
        self.emit_sleep_state();
        Ok(serde_json::to_value(&self.sleep.state).map_err(crate::json_err)?)
    }
    pub(crate) fn h_sleep_cancel(&mut self, _now: i64) -> Result<Value, ApiError> {
        self.cancel_sleep_internal("cancelled");
        Ok(serde_json::to_value(&self.sleep.state).map_err(crate::json_err)?)
    }

    fn emit_sleep_state(&mut self) {
        if let Ok(v) = serde_json::to_value(&self.sleep.state) { self.push_event(events::PLAYBACK_SLEEP, v); }
    }
    pub(crate) fn cancel_engine_next(&mut self) -> bool {
        let Some(q) = self.engine_next.take() else { return true; };
        let Some(eng) = self.engine.as_ref() else { return true; };
        if eng.clear_next() { return true; }
        // A fade is already in progress: rebuilding the stream at the current
        // position is the only way to cancel it. This is rare (manual queue edit
        // during the final seconds of a crossfade) and keeps queue/audio consistent.
        let pos = eng.position_ms().min(eng.duration_ms().saturating_sub(1));
        let _ = eng.seek(pos);
        let _ = q;
        true
    }
    /// Clear the prequeued next track and rebuild if needed (no-op when none queued).
    pub(crate) fn cancel_engine_next_for_rg(&mut self) {
        if self.engine_next.is_none() { return; }
        self.cancel_engine_next();
    }
    pub(crate) fn cancel_sleep_for_stop(&mut self) {
        if self.sleep.action.is_some() {
            self.cancel_sleep_internal("cancelled");
        } else {
            if self.sleep.state.phase == "fired" {
                self.sleep.state.phase = "idle".into();
                self.sleep.state.remaining_ms = None;
                self.sleep.state.progress = 0.0;
                self.emit_sleep_state();
            }
            if let Some(eng) = &self.engine { eng.set_winddown_gain(1.0); }
        }
    }
    pub(crate) fn clear_sleep_fired_on_explicit_action(&mut self) {
        if self.sleep.state.phase == "fired" {
            self.sleep.state.phase = "idle".into();
            self.sleep.state.remaining_ms = None;
            self.sleep.state.progress = 0.0;
            self.emit_sleep_state();
        }
    }
    fn cancel_sleep_internal(&mut self, phase: &str) {
        if let Some(eng) = &self.engine { eng.set_winddown_gain(1.0); }
        self.sleep.action = None; self.sleep.fires_at_ms = None;
        self.sleep.state.armed = false; self.sleep.state.phase = phase.into(); self.sleep.state.remaining_ms = None; self.sleep.state.progress = 0.0;
        self.sleep.last_emit_ms = 0;
        if let Some(eng) = &self.engine { eng.set_transition(self.effective_transition()); }
        self.emit_sleep_state();
    }
    pub(crate) fn sleep_end_of_track_active(&self) -> bool {
        self.sleep.action == Some(SleepAction::EndOfTrack)
    }
    pub(crate) fn sleep_on_track_ended(&mut self, now: i64) {
        // Called by playback after the final natural end was observed while an
        // end-of-track sleep was armed. The current session was already closed as completed.
        if let Some(eng) = &self.engine { eng.set_winddown_gain(1.0); }
        self.engine_next = None;
        self.sleep.action = None; self.sleep.fires_at_ms = None;
        self.sleep.state.armed = false; self.sleep.state.phase = "fired".into(); self.sleep.state.remaining_ms = Some(0); self.sleep.state.progress = 1.0;
        self.sleep.last_emit_ms = now;
        self.emit_sleep_state();
        self.engine_stop();
        self.sample_stats(now);
        self.close_session(now, true);
        let dur = self.playback.duration_ms;
        self.playback.status = PlaybackStatus::Stopped;
        self.playback.position_ms = dur;
        self.playback.error = None;
        self.commit_state(now);
    }
    /// Drive sleep/wind-down from real playback position and wall clock. Returns true if state changed.
    pub(crate) fn tick_sleep(&mut self, now: i64) {
        let Some(action) = self.sleep.action else { return; };
        match action {
            SleepAction::Duration => {
                if self.sleep.state.phase == "fired" || self.sleep.state.phase == "cancelled" { return; }
                let fires = self.sleep.fires_at_ms.unwrap_or(now);
                let remaining = (fires - now).max(0);
                let fade_ms = self.sleep.state.fade_out_ms as i64;
                let fading = fade_ms > 0 && remaining <= fade_ms;
                if remaining <= 0 {
                    if self.playback.status == PlaybackStatus::Playing { self.sample_stats(now); }
                    self.close_session(now, false);
                    self.engine_stop();
                    if let Some(eng) = &self.engine { eng.set_winddown_gain(1.0); }
                    self.playback.status = PlaybackStatus::Stopped;
                    self.playback.position_ms = 0;
                    self.playback.error = None;
                    self.sleep.action = None; self.sleep.fires_at_ms = None;
                    self.sleep.state.armed = false; self.sleep.state.phase = "fired".into();
                    self.sleep.state.remaining_ms = Some(0); self.sleep.state.progress = 1.0;
                    self.emit_sleep_state();
                    self.commit_state(now);
                    return;
                }
                let mut changed = false;
                if fading {
                    let gain = (remaining as f64 / fade_ms as f64).clamp(0.0, 1.0);
                    if let Some(eng) = &self.engine { eng.set_winddown_gain(gain as f32); }
                    let progress = (1.0 - gain * gain).clamp(0.0, 1.0);
                    let desired = if remaining > fade_ms / 2 { "fading" } else { "fading" };
                    if self.sleep.state.phase != desired { self.sleep.state.phase = desired.into(); changed = true; }
                    self.sleep.state.progress = progress;
                }
                self.sleep.state.remaining_ms = Some(remaining as u64);
                if changed || now - self.sleep.last_emit_ms >= 180 {
                    self.sleep.last_emit_ms = now;
                    self.emit_sleep_state();
                }
            }
            SleepAction::EndOfTrack => {
                if self.sleep.state.phase == "fired" || self.sleep.state.phase == "cancelled" { return; }
                let fade_ms = self.sleep.state.fade_out_ms as i64;
                if self.playback.status == PlaybackStatus::Playing && fade_ms > 0 {
                    self.refresh_live_position(now);
                    let remaining = self.playback.duration_ms.saturating_sub(self.playback.position_ms) as i64;
                    if remaining <= fade_ms {
                        let gain = (remaining.max(0) as f64 / fade_ms as f64).clamp(0.0, 1.0);
                        if let Some(eng) = &self.engine { eng.set_winddown_gain(gain as f32); }
                        let desired = "fading";
                        let progress = (1.0 - gain * gain).clamp(0.0, 1.0);
                        let phase_changed = self.sleep.state.phase != desired;
                        self.sleep.state.phase = desired.into(); self.sleep.state.progress = progress;
                        if phase_changed || now - self.sleep.last_emit_ms >= 180 {
                            self.sleep.last_emit_ms = now; self.emit_sleep_state();
                        }
                    }
                }
            }
        }
    }
    /// Set whether the engine's gapless/crossfade cfg should be active (off while sleeping endOfTrack).
    pub(crate) fn effective_transition(&self) -> TransitionConfig {
        if self.sleep_end_of_track_active() { TransitionConfig { mode: TransitionMode::Off, ..self.transition.clone() } } else { self.transition.clone() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SleepAction { Duration, EndOfTrack }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SleepState {
    pub armed: bool,
    pub phase: String,
    pub action: Option<String>,
    pub duration_ms: Option<u64>,
    pub fires_at_ms: Option<i64>,
    pub remaining_ms: Option<u64>,
    pub fade_out_ms: u32,
    pub progress: f64,
}
impl Default for SleepState {
    fn default() -> Self { Self { armed: false, phase: "idle".into(), action: None, duration_ms: None, fires_at_ms: None, remaining_ms: None, fade_out_ms: 0, progress: 0.0 } }
}
pub(crate) struct SleepRuntime { pub state: SleepState, pub action: Option<SleepAction>, pub fires_at_ms: Option<i64>, pub last_emit_ms: i64 }
impl Default for SleepRuntime {
    fn default() -> Self { Self { state: SleepState::default(), action: None, fires_at_ms: None, last_emit_ms: 0 } }
}
