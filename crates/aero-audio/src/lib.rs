//! # aero-audio
//!
//! Real-time audio engine for Aero Music.
//!
//! Pipeline: Symphonia decode → channel map / resample → per-track ReplayGain →
//! gapless/crossfade timeline mixer → 10-band EQ → optional on-demand FFT →
//! lock-free ring → smoothed user volume / mute / sleep wind-down → WASAPI shared.
//!
//! The callback never locks, allocates or prints. DSP and FFT run on the decode
//! worker thread; FFT only executes while explicitly enabled and audio plays.

mod decode;
mod output;
mod types;

pub use aero_dsp::{EQ_FREQUENCIES_HZ, FadeCurve, SpectrumSnapshot};
pub use types::*;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use aero_dsp::{fade_gains, SpectrumAnalyzer, TenBandEq};
use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{SampleFormat, StreamConfig};
use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};
use output::{build_stream, AnyStream, EngineState, StreamShared};

const ACK_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq)]
struct DspControl {
    eq_enabled: bool,
    eq_bypassed: bool,
    eq_gains_db: [f32; 10],
    eq_preamp_db: f32,
    spectrum_enabled: bool,
}

impl Default for DspControl {
    fn default() -> Self {
        Self {
            eq_enabled: false,
            eq_bypassed: false,
            eq_gains_db: [0.0; 10],
            eq_preamp_db: 0.0,
            spectrum_enabled: false,
        }
    }
}

enum Command {
    Start {
        prepared: decode::Prepared,
        generation: u64,
        playing: bool,
        replay_gain: f32,
        reply: Sender<AudioResult<LoadedInfo>>,
    },
    QueueNext {
        prepared: decode::Prepared,
        generation: u64,
        replay_gain: f32,
        reply: Sender<AudioResult<()>>,
    },
    ClearNext {
        reply: Sender<bool>,
    },
    SetReplayGain {
        linear: f32,
        reply: Sender<()>,
    },
    Pause { reply: Sender<()> },
    Resume { reply: Sender<AudioResult<()>> },
    Seek { position_ms: u64, reply: Sender<AudioResult<()>> },
    Stop { reply: Sender<()> },
    Shutdown { reply: Sender<()> },
}

fn clamp_rg(gain: f32) -> f32 {
    if gain.is_finite() { gain.clamp(0.0, 8.0) } else { 1.0 }
}

/// Handle to the audio engine. `Send + Sync`; cheap to call from any thread.
pub struct AudioEngine {
    tx: Sender<Command>,
    events_rx: Receiver<EngineEvent>,
    state: Arc<EngineState>,
    next_generation: AtomicU64,
    output: OutputInfo,
    join: Mutex<Option<JoinHandle<()>>>,
    closed: AtomicBool,
    dsp: Arc<Mutex<DspControl>>,
    transition: Arc<Mutex<TransitionConfig>>,
    spectrum_latest: Arc<Mutex<Option<SpectrumSnapshot>>>,
}

impl AudioEngine {
    pub fn new() -> AudioResult<Self> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or_else(|| AudioError::device("no default audio output device is available"))?;
        let default_cfg = device.default_output_config().map_err(|e| AudioError::device(format!("cannot query the default output format: {e}")))?;
        let sample_format = default_cfg.sample_format();
        let config: StreamConfig = default_cfg.config();
        let device_name = device.name().unwrap_or_else(|_| "default output".to_string());
        let rate = config.sample_rate.0;
        let channels = config.channels;
        let buffer_ms = match config.buffer_size {
            cpal::BufferSize::Fixed(frames) => Some((frames as u64 * 1000 / rate.max(1) as u64) as u32),
            _ => None,
        };
        let output = OutputInfo {
            backend: if cfg!(windows) { "wasapi-shared".to_string() } else { "cpal-shared".to_string() },
            device_name, sample_rate_hz: rate, channels, buffer_ms,
            sample_format: format!("{sample_format:?}").to_lowercase(), shared_mode: true,
        };
        let (tx, rx) = unbounded();
        let (events_tx, events_rx) = unbounded();
        let state = Arc::new(EngineState::new());
        let dsp = Arc::new(Mutex::new(DspControl::default()));
        let transition = Arc::new(Mutex::new(TransitionConfig::default()));
        let spectrum_latest = Arc::new(Mutex::new(None));
        let worker_state = state.clone();
        let worker_tx = events_tx.clone();
        let worker_dsp = dsp.clone();
        let worker_transition = transition.clone();
        let worker_spec = spectrum_latest.clone();
        let join = thread::Builder::new().name("aero-audio-worker".to_string()).spawn(move || {
            let host = cpal::default_host();
            let Some(worker_device) = host.default_output_device() else { return; };
            let analyzer = SpectrumAnalyzer::new(rate, 2048);
            let worker = Worker {
                device: worker_device, config, sample_format, state: worker_state, events_tx: worker_tx, rx,
                active: None, shutdown: false, dsp: worker_dsp, transition: worker_transition, spectrum_latest: worker_spec,
                analyzer, eq: TenBandEq::new(rate),
            };
            worker.run();
        }).map_err(|e| AudioError::internal(format!("cannot spawn audio worker: {e}")))?;
        Ok(Self { tx, events_rx, state, next_generation: AtomicU64::new(0), output, join: Mutex::new(Some(join)), closed: AtomicBool::new(false), dsp, transition, spectrum_latest })
    }

    pub fn output_info(&self) -> OutputInfo { self.output.clone() }

    pub fn probe(path: &Path) -> AudioResult<ProbeInfo> { decode::probe_file(path) }

    fn send_start(&self, path: &Path, start_ms: u64, playing: bool, replay_gain: f32) -> AudioResult<LoadedInfo> {
        if self.closed.load(Ordering::Acquire) { return Err(AudioError::stopped("audio engine is shut down")); }
        let generation = self.next_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let mut prepared = decode::prepare(path, start_ms)?;
        decode::verify_first_decodable_frame(&mut prepared)?;
        let (rtx, rrx) = bounded(1);
        self.tx.send(Command::Start { prepared, generation, playing, replay_gain: clamp_rg(replay_gain), reply: rtx })
            .map_err(|_| AudioError::stopped("audio worker is not running"))?;
        match rrx.recv_timeout(ACK_TIMEOUT) {
            Ok(res) => res,
            Err(_) => Err(AudioError::internal("audio worker did not acknowledge start")),
        }
    }

    /// Load `path` and start rendering from `start_ms` with unit ReplayGain.
    pub fn play(&self, path: &Path, start_ms: u64) -> AudioResult<LoadedInfo> { self.send_start(path, start_ms, true, 1.0) }
    /// Start rendering with a precomputed linear ReplayGain factor (1.0 = unchanged).
    pub fn play_with_gain(&self, path: &Path, start_ms: u64, replay_gain: f32) -> AudioResult<LoadedInfo> { self.send_start(path, start_ms, true, replay_gain) }
    pub fn load_paused(&self, path: &Path, start_ms: u64) -> AudioResult<LoadedInfo> { self.send_start(path, start_ms, false, 1.0) }
    pub fn load_paused_with_gain(&self, path: &Path, start_ms: u64, replay_gain: f32) -> AudioResult<LoadedInfo> { self.send_start(path, start_ms, false, replay_gain) }

    /// Hand a prepared next track to the worker for sample-continuous gapless or
    /// crossfade playback. Returns synchronously so decode/open errors stay typed.
    pub fn queue_next(&self, path: &Path, replay_gain: f32) -> AudioResult<NextInfo> {
        if self.closed.load(Ordering::Acquire) { return Err(AudioError::stopped("audio engine is shut down")); }
        let generation = self.next_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let mut prepared = decode::prepare(path, 0)?;
        decode::verify_first_decodable_frame(&mut prepared)?;
        let info = NextInfo { generation, duration_ms: prepared.duration_ms, codec: prepared.codec.clone(), sample_rate_hz: prepared.source_rate, channels: prepared.source_channels };
        let (rtx, rrx) = bounded(1);
        self.tx.send(Command::QueueNext { prepared, generation, replay_gain: clamp_rg(replay_gain), reply: rtx })
            .map_err(|_| AudioError::stopped("audio worker is not running"))?;
        match rrx.recv_timeout(ACK_TIMEOUT) {
            Ok(Ok(())) => Ok(info),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(AudioError::internal("audio worker did not acknowledge queue_next")),
        }
    }

    /// Remove a next track that has not started mixing. Returns false once a fade is underway.
    pub fn clear_next(&self) -> bool {
        let (rtx, rrx) = bounded(1);
        if self.tx.send(Command::ClearNext { reply: rtx }).is_ok() {
            if let Ok(v) = rrx.recv_timeout(ACK_TIMEOUT) { return v; }
        }
        false
    }

    /// Apply the current track's linear ReplayGain immediately (does not modify user volume).
    pub fn set_replay_gain(&self, linear: f32) {
        let (rtx, rrx) = bounded(1);
        if self.tx.send(Command::SetReplayGain { linear: clamp_rg(linear), reply: rtx }).is_ok() {
            let _ = rrx.recv_timeout(ACK_TIMEOUT);
        }
    }

    /// Configure the real 10-band output EQ. `enabled=false` or `bypassed=true` is an exact bypass.
    pub fn set_equalizer(&self, gains_db: [f32; 10], preamp_db: f32, enabled: bool, bypassed: bool) {
        if let Ok(mut d) = self.dsp.lock() {
            *d = DspControl {
                eq_enabled: enabled,
                eq_bypassed: bypassed,
                eq_gains_db: gains_db.map(|g| if g.is_finite() { g.clamp(-24.0, 24.0) } else { 0.0 }),
                eq_preamp_db: if preamp_db.is_finite() { preamp_db.clamp(-24.0, 24.0) } else { 0.0 },
                spectrum_enabled: d.spectrum_enabled,
            };
        }
    }

    /// Enable/disable background FFT computation. Disabled => zero FFT work in the worker.
    pub fn set_spectrum_enabled(&self, enabled: bool) {
        if let Ok(mut d) = self.dsp.lock() {
            d.spectrum_enabled = enabled;
            if !enabled {
                if let Ok(mut latest) = self.spectrum_latest.lock() { *latest = None; }
            }
        }
    }

    pub fn latest_spectrum(&self) -> Option<SpectrumSnapshot> { self.spectrum_latest.lock().ok().and_then(|g| g.clone()) }

    pub fn set_transition(&self, cfg: TransitionConfig) {
        if let Ok(mut t) = self.transition.lock() { *t = cfg; }
    }
    pub fn transition_config(&self) -> TransitionConfig {
        self.transition.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn pause(&self) {
        let (rtx, rrx) = bounded(1);
        if self.tx.send(Command::Pause { reply: rtx }).is_ok() { let _ = rrx.recv_timeout(ACK_TIMEOUT); }
    }
    pub fn resume(&self) -> AudioResult<()> {
        if self.closed.load(Ordering::Acquire) { return Err(AudioError::stopped("audio engine is shut down")); }
        let (rtx, rrx) = bounded(1);
        self.tx.send(Command::Resume { reply: rtx }).map_err(|_| AudioError::stopped("audio worker is not running"))?;
        match rrx.recv_timeout(ACK_TIMEOUT) {
            Ok(res) => res,
            Err(_) => Err(AudioError::internal("audio worker did not acknowledge resume")),
        }
    }
    pub fn stop(&self) {
        let (rtx, rrx) = bounded(1);
        if self.tx.send(Command::Stop { reply: rtx }).is_ok() { let _ = rrx.recv_timeout(ACK_TIMEOUT); }
    }
    pub fn seek(&self, position_ms: u64) -> AudioResult<()> {
        if self.closed.load(Ordering::Acquire) { return Err(AudioError::stopped("audio engine is shut down")); }
        let (rtx, rrx) = bounded(1);
        self.tx.send(Command::Seek { position_ms, reply: rtx }).map_err(|_| AudioError::stopped("audio worker is not running"))?;
        match rrx.recv_timeout(ACK_TIMEOUT) {
            Ok(res) => res,
            Err(_) => Err(AudioError::internal("audio worker did not acknowledge seek")),
        }
    }
    pub fn set_volume(&self, volume: f32) {
        let v = if volume.is_nan() { 0.0 } else { volume.clamp(0.0, 1.0) };
        self.state.volume_bits.store(v.to_bits(), Ordering::Relaxed);
    }
    pub fn set_muted(&self, muted: bool) { self.state.muted.store(muted, Ordering::Relaxed); }
    /// Sleep-timer wind-down multiplier (1.0 normal, 0.0 silent). Independent of stored volume.
    pub fn set_winddown_gain(&self, gain: f32) {
        let v = if gain.is_finite() { gain.clamp(0.0, 1.0) } else { 1.0 };
        self.state.winddown_bits.store(v.to_bits(), Ordering::Relaxed);
    }
    pub fn position_ms(&self) -> u64 {
        let live = self.state.live.lock().map(|g| g.clone()).unwrap_or(None);
        match live { Some(s) => s.position_ms(), None => self.state.position_ms.load(Ordering::Acquire) }
    }
    pub fn duration_ms(&self) -> u64 { self.state.duration_ms.load(Ordering::Acquire) }
    pub fn is_playing(&self) -> bool { self.state.playing.load(Ordering::Acquire) }
    pub fn is_loaded(&self) -> bool { self.state.loaded.load(Ordering::Acquire) }
    pub fn generation(&self) -> u64 { self.state.generation.load(Ordering::Acquire) }
    pub fn poll_event(&self) -> Option<EngineEvent> { self.events_rx.try_recv().ok() }
    pub fn shutdown(&self) {
        if self.closed.swap(true, Ordering::AcqRel) { return; }
        let (rtx, rrx) = bounded(1);
        if self.tx.send(Command::Shutdown { reply: rtx }).is_ok() { let _ = rrx.recv_timeout(ACK_TIMEOUT); }
        if let Ok(mut g) = self.join.lock() { if let Some(h) = g.take() { let _ = h.join(); } }
    }
}
impl Drop for AudioEngine { fn drop(&mut self) { self.shutdown(); } }

// ------------------------------------------------------------------- worker

struct TrackStream {
    prepared: decode::Prepared,
    converter: decode::Converter,
    pending: Vec<f32>,
    pending_pos: usize,
    interleaved: Vec<f32>,
    drop_frames_remaining: u64,
    eof: bool,
    generation: u64,
    duration_ms: u64,
    replay_gain: f32,
    produced_frames: u64,
    decoded_packets: u64,
}

impl TrackStream {
    fn new(prepared: decode::Prepared, generation: u64, out_rate: u32, out_channels: u16, replay_gain: f32) -> Self {
        let drop_frames_remaining = prepared.skip_source_frames;
        let duration_ms = prepared.duration_ms;
        Self {
            prepared, converter: decode::Converter::new(out_rate, out_channels), pending: Vec::with_capacity(8192), pending_pos: 0,
            interleaved: Vec::with_capacity(8192), drop_frames_remaining, eof: false, generation, duration_ms,
            replay_gain: clamp_rg(replay_gain), produced_frames: 0, decoded_packets: 0,
        }
    }

    /// Decode one packet into `pending`; `Ok(false)` means EOF.
    fn decode_next(&mut self) -> Result<bool, AudioError> {
        use symphonia::core::errors::Error as SymError;
        loop {
            let packet = match self.prepared.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.eof = true;
                    if self.decoded_packets == 0 {
                        return Err(AudioError::corrupt(format!(
                            "truncated or empty audio stream ({})",
                            self.prepared.path.display()
                        )));
                    }
                    return Ok(false);
                }
                Err(SymError::IoError(ref io)) if io.kind() == std::io::ErrorKind::UnexpectedEof => {
                    self.eof = true;
                    return Err(AudioError::corrupt(format!(
                        "truncated audio stream (unexpected EOF in {})",
                        self.prepared.path.display()
                    )));
                }
                Err(e) => return Err(decode::map_sym_error(e, &self.prepared.path, true)),
            };
            if packet.track_id != self.prepared.track_id { continue; }
            let (frames, ch, rate) = {
                let buf = match self.prepared.decoder.decode(&packet) {
                    Ok(b) => b,
                    Err(SymError::IoError(ref io)) if io.kind() == std::io::ErrorKind::UnexpectedEof => {
                        self.eof = true;
                        return Err(AudioError::corrupt(format!(
                            "truncated audio packet (unexpected EOF in {})",
                            self.prepared.path.display()
                        )));
                    }
                    Err(e) => return Err(decode::map_sym_error(e, &self.prepared.path, true)),
                };
                let spec = buf.spec();
                let rate = spec.rate().max(1);
                let ch = spec.channels().count().max(1);
                self.interleaved.clear();
                buf.copy_to_vec_interleaved::<f32>(&mut self.interleaved);
                (self.interleaved.len() / ch, ch, rate)
            };
            if frames == 0 { continue; }
            self.decoded_packets += 1;
            let mut start_frame = 0usize;
            if self.drop_frames_remaining > 0 {
                let take = self.drop_frames_remaining.min(frames as u64) as usize;
                self.drop_frames_remaining -= take as u64;
                start_frame = take;
            }
            if start_frame < frames {
                self.pending.clear();
                self.pending_pos = 0;
                self.converter.convert(&self.interleaved[start_frame * ch..], ch, rate, &mut self.pending);
                if !self.pending.is_empty() { return Ok(true); }
            }
        }
    }

    /// Pop the next interleaved output frame, decoding/resampling on demand.
    fn next_frame(&mut self, out: &mut [f32]) -> Result<bool, AudioError> {
        if self.pending_pos >= self.pending.len() {
            self.pending.clear();
            self.pending_pos = 0;
            if self.eof { return Ok(false); }
            if !self.decode_next()? { return Ok(false); }
        }
        let ch = out.len();
        if self.pending_pos + ch > self.pending.len() {
            // Converter always emits whole frames; this guards odd device layouts.
            self.eof = true;
            return Ok(false);
        }
        out.copy_from_slice(&self.pending[self.pending_pos..self.pending_pos + ch]);
        self.pending_pos += ch;
        Ok(true)
    }
}

struct FadeState {
    total_frames: u64,
    done_frames: u64,
    curve: FadeCurve,
    next_eof: bool,
}

struct Active {
    current: TrackStream,
    next: Option<TrackStream>,
    fade: Option<FadeState>,
    stream: AnyStream,
    producer: rtrb::Producer<f32>,
    shared: Arc<StreamShared>,
    playing: bool,
    end_paused: bool,
    emitted_frames: u64,
    final_source_done: bool,
    source_eof_published: bool,
    out_buf: Vec<f32>,
    out_pos: usize,
    block: Vec<f32>,
    cur_frame: Vec<f32>,
    next_frame: Vec<f32>,
    eq: TenBandEq,
    eq_applied: DspControl,
    eq_dirty: bool,
}

impl Active {
    fn channels(&self) -> usize { self.cur_frame.len() }
}

struct Worker {
    device: cpal::Device,
    config: StreamConfig,
    sample_format: SampleFormat,
    state: Arc<EngineState>,
    events_tx: Sender<EngineEvent>,
    rx: Receiver<Command>,
    active: Option<Active>,
    shutdown: bool,
    dsp: Arc<Mutex<DspControl>>,
    transition: Arc<Mutex<TransitionConfig>>,
    spectrum_latest: Arc<Mutex<Option<SpectrumSnapshot>>>,
    analyzer: SpectrumAnalyzer,
    eq: TenBandEq,
}

enum GenError { Failed(AudioError, u64), Blocked }
enum Step { Generated, Waiting, Done }

impl Worker {
    fn live_slot(&self) -> std::sync::MutexGuard<'_, Option<Arc<StreamShared>>> {
        self.state.live.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn clear_flags(&self) {
        self.state.loaded.store(false, Ordering::Release);
        self.state.playing.store(false, Ordering::Release);
        self.state.ended.store(false, Ordering::Release);
        *self.live_slot() = None;
    }

    fn teardown(&mut self, store_position: Option<u64>) {
        let old = self.active.take();
        drop(old);
        self.clear_flags();
        if let Some(p) = store_position { self.state.position_ms.store(p, Ordering::Release); }
        if let Ok(mut latest) = self.spectrum_latest.lock() { *latest = None; }
        self.analyzer.reset();
    }

    fn spawn_active(&mut self, prepared: decode::Prepared, generation: u64, playing: bool, replay_gain: f32) -> AudioResult<LoadedInfo> {
        let rate = self.config.sample_rate.0;
        let channels = self.config.channels;
        let shared = Arc::new(StreamShared::new(prepared.start_ms, rate, prepared.duration_ms, generation));
        let (stream, producer) = build_stream(&self.device, &self.config, self.sample_format, shared.clone(), self.state.clone(), self.events_tx.clone())?;
        let _ = stream.pause();
        if playing { stream.play().map_err(|e| AudioError::device(format!("cannot start output stream: {e}")))?; }
        let info = LoadedInfo {
            generation, duration_ms: prepared.duration_ms, codec: prepared.codec.clone(), sample_rate_hz: prepared.source_rate,
            channels: prepared.source_channels, start_position_ms: prepared.start_ms,
        };
        self.state.generation.store(generation, Ordering::Release);
        self.state.duration_ms.store(prepared.duration_ms, Ordering::Release);
        self.state.position_ms.store(prepared.start_ms, Ordering::Release);
        self.state.loaded.store(true, Ordering::Release);
        self.state.ended.store(false, Ordering::Release);
        self.state.playing.store(playing, Ordering::Release);
        *self.live_slot() = Some(shared.clone());
        let current = TrackStream::new(prepared, generation, rate, channels, replay_gain);
        let ch = channels as usize;
        // Fresh analyzer/EQ state per stream; coefficients are applied lazily on first block.
        self.analyzer.reset();
        self.eq = TenBandEq::new(rate);
        self.active = Some(Active {
            current, next: None, fade: None, stream, producer, shared, playing, end_paused: false, emitted_frames: 0,
            final_source_done: false, source_eof_published: false, out_buf: Vec::with_capacity(8192), out_pos: 0,
            block: Vec::with_capacity(512 * ch.max(1)), cur_frame: vec![0.0; ch.max(1)], next_frame: vec![0.0; ch.max(1)],
            eq: TenBandEq::new(rate), eq_applied: DspControl { eq_enabled: true, eq_bypassed: false, eq_gains_db: [0.0; 10], eq_preamp_db: 0.0, spectrum_enabled: false }, eq_dirty: true,
        });
        Ok(info)
    }

    /// Generate the next ~512 output frames (including gapless/crossfade mixing,
    /// ReplayGain and EQ) into `active.out_buf`.
    fn generate_block(&mut self, active: &mut Active) -> Result<Step, GenError> {
        let rate = self.config.sample_rate.0.max(1);
        let ch = active.channels();
        let cfg = self.transition.lock().map(|g| g.clone()).unwrap_or_default();
        let dsp = self.dsp.lock().map(|g| g.clone()).unwrap_or_default();
        let mode = if cfg.mode == TransitionMode::Crossfade && cfg.crossfade_ms == 0 { TransitionMode::Off } else { cfg.mode };
        active.out_buf.clear();
        active.out_pos = 0;
        active.block.clear();
        let target_frames: usize = 512;
        while active.block.len() / ch < target_frames {
            // -------- active crossfade --------
            if active.fade.is_some() {
                let Some(next_stream) = active.next.take() else {
                    active.fade = None;
                    continue;
                };
                let mut next_opt = Some(next_stream);
                let mut fade = active.fade.take().expect("checked");
                let limit = target_frames - active.block.len() / ch;
                let mut generated = 0usize;
                let mut completed = false;
                while generated < limit && !completed {
                    let Some(next) = next_opt.as_mut() else { break; };
                    let cur_ok = match active.current.next_frame(&mut active.cur_frame) {
                        Ok(v) => v,
                        Err(e) => { let gen = active.current.generation; active.next = next_opt; active.fade = Some(fade); return Err(GenError::Failed(e, gen)); }
                    };
                    if !cur_ok {
                        // Outgoing ended a little earlier than its nominal duration: bind the new track now.
                        let next_prod = next.produced_frames;
                        let origin_ms = next_prod.saturating_mul(1000) / rate as u64;
                        let boundary = active.emitted_frames;
                        if !active.shared.try_publish_boundary(boundary, next.generation, next.duration_ms, origin_ms) {
                            // Should be impossible (checked at entry); fall back to keeping old state safely.
                            active.next = next_opt; active.fade = Some(fade); return Err(GenError::Blocked);
                        }
                        active.current = next_opt.take().expect("next present");
                        completed = true;
                        break;
                    }
                    let mut nxt_ok = false;
                    if !fade.next_eof {
                        match next.next_frame(&mut active.next_frame) {
                            Ok(v) => { nxt_ok = v; if !v { fade.next_eof = true; } }
                            Err(e) => { let gen = next.generation; active.next = next_opt; active.fade = Some(fade); return Err(GenError::Failed(e, gen)); }
                        }
                    }
                    let p = if fade.total_frames <= 1 { 1.0 } else { (fade.done_frames as f32) / (fade.total_frames as f32) };
                    let (g_out, g_in) = fade_gains(p, fade.curve);
                    let rg_cur = active.current.replay_gain;
                    let rg_next = next.replay_gain;
                    for i in 0..ch {
                        let mut v = active.cur_frame[i] * rg_cur * g_out;
                        if nxt_ok { v += active.next_frame[i] * rg_next * g_in; }
                        active.block.push(v);
                    }
                    active.current.produced_frames += 1;
                    if nxt_ok { next.produced_frames += 1; }
                    fade.done_frames += 1;
                    active.emitted_frames += 1;
                    generated += 1;
                    if fade.done_frames >= fade.total_frames {
                        let next_prod = next.produced_frames;
                        let origin_ms = next_prod.saturating_mul(1000) / rate as u64;
                        let boundary = active.emitted_frames;
                        if !active.shared.try_publish_boundary(boundary, next.generation, next.duration_ms, origin_ms) {
                            active.next = next_opt; active.fade = Some(fade); return Err(GenError::Blocked);
                        }
                        let mut promoted = next_opt.take().expect("next present");
                        if fade.next_eof { promoted.eof = true; }
                        active.current = promoted;
                        completed = true;
                        break;
                    }
                }
                if !completed {
                    active.next = next_opt;
                    active.fade = Some(fade);
                }
                if active.final_source_done { break; }
                continue;
            }

            // -------- normal streaming / transition entry --------
            if active.final_source_done { break; }
            let mut normal_limit = target_frames - active.block.len() / ch;
            if mode == TransitionMode::Crossfade && active.next.is_some() && !active.shared.has_boundary.load(Ordering::Acquire) {
                let next_dur = active.next.as_ref().map(|n| n.duration_ms).unwrap_or(0);
                let cur_dur = active.current.duration_ms;
                if cur_dur > 0 && next_dur > 0 {
                    let want = (cfg.crossfade_ms as u64).saturating_mul(rate as u64) / 1000;
                    let dur_frames = cur_dur.saturating_mul(rate as u64) / 1000;
                    let start_at = dur_frames.saturating_sub(want);
                    if want > 0 && active.current.produced_frames >= start_at {
                        // Never fade longer than the incoming track (keep a small codec-boundary margin).
                        let next_frames = next_dur.saturating_mul(rate as u64) / 1000;
                        let cap = next_frames.saturating_sub((rate as u64) / 100);
                        let total = want.min(cap).min(dur_frames.saturating_sub(start_at)).max(1);
                        // If already late, ensure at least one frame can be mixed.
                        active.fade = Some(FadeState { total_frames: total, done_frames: 0, curve: cfg.curve, next_eof: false });
                        continue;
                    }
                    // Limit this pass so the fade starts at the sample-accurate boundary.
                    let until = start_at.saturating_sub(active.current.produced_frames) as usize;
                    if until > 0 { normal_limit = normal_limit.min(until); }
                }
            }
            if normal_limit == 0 { continue; }
            // Generate at most `normal_limit` frames for the current track in this pass.
            // (The outer loop re-checks transition entry afterwards.)
            let mut produced_this_pass = 0usize;
            while produced_this_pass < normal_limit {
            let cur_ok = match active.current.next_frame(&mut active.cur_frame) {
                Ok(v) => v,
                Err(e) => return Err(GenError::Failed(e, active.current.generation)),
            };
            if !cur_ok {
                let next_exists = active.next.is_some();
                let can_auto = matches!(mode, TransitionMode::Gapless | TransitionMode::Crossfade) && next_exists;
                if can_auto {
                    if active.shared.has_boundary.load(Ordering::Acquire) {
                        // Previous boundary not consumed yet: wait without declaring final EOF.
                        if active.block.is_empty() { return Ok(Step::Waiting); }
                        break;
                    }
                    let mut next = active.next.take().expect("checked");
                    next.produced_frames = 0;
                    let boundary = active.emitted_frames;
                    if !active.shared.try_publish_boundary(boundary, next.generation, next.duration_ms, 0) {
                        active.next = Some(next);
                        if active.block.is_empty() { return Ok(Step::Waiting); }
                        break;
                    }
                    active.current = next;
                    continue;
                }
                active.final_source_done = true;
                break;
            }
            let rg = active.current.replay_gain;
            for i in 0..ch { active.block.push(active.cur_frame[i] * rg); }
            active.current.produced_frames += 1;
            active.emitted_frames += 1;
            produced_this_pass += 1;
            }
        }

        let produced_frames = active.block.len() / ch;
        if produced_frames == 0 { return Ok(if active.final_source_done { Step::Done } else { Step::Waiting }); }

        // 10-band EQ on the final mixed output. Disabled/bypassed => bit-exact passthrough.
        if active.eq_dirty || active.eq_applied != dsp {
            active.eq.set_gains_db(dsp.eq_gains_db, dsp.eq_preamp_db);
            active.eq.set_bypassed(!dsp.eq_enabled || dsp.eq_bypassed);
            active.eq_applied = dsp.clone();
            active.eq_dirty = false;
        }
        if dsp.eq_enabled && !dsp.eq_bypassed {
            active.eq.process_interleaved(&mut active.block, ch);
        }
        if dsp.spectrum_enabled && active.playing && !active.end_paused {
            self.analyzer.push_interleaved(&active.block, ch);
            if let Some(snap) = self.analyzer.latest() {
                if let Ok(mut g) = self.spectrum_latest.lock() { *g = Some(snap); }
            }
        }
        active.out_buf.extend_from_slice(&active.block);
        Ok(Step::Generated)
    }

    /// Move generated samples into the lock-free ring and generate more when empty.
    fn pump_active(&mut self) -> Result<bool, (AudioError, u64)> {
        let Some(mut active) = self.active.take() else { return Ok(false); };
        let mut did_work = false;
        loop {
            // 1. push already generated samples
            while active.out_pos < active.out_buf.len() {
                match active.producer.push(active.out_buf[active.out_pos]) {
                    Ok(()) => { active.out_pos += 1; did_work = true; }
                    Err(_) => break,
                }
            }
            if active.out_pos >= active.out_buf.len() && !active.out_buf.is_empty() {
                active.out_buf.clear();
                active.out_pos = 0;
            }
            // 2. publish final EOF only after every generated sample is in the ring
            if active.final_source_done && active.out_buf.is_empty() {
                if !active.source_eof_published {
                    active.shared.source_eof.store(true, Ordering::Release);
                    active.source_eof_published = true;
                }
                break;
            }
            if active.out_pos < active.out_buf.len() {
                // Ring full with generated samples still pending.
                break;
            }
            if active.final_source_done { break; }
            match self.generate_block(&mut active) {
                Ok(Step::Generated) => { did_work = true; continue; }
                Ok(Step::Waiting) | Ok(Step::Done) => break,
                Err(GenError::Blocked) => break,
                Err(GenError::Failed(e, gen)) => {
                    self.active = Some(active);
                    return Err((e, gen));
                }
            }
        }
        self.active = Some(active);
        Ok(did_work)
    }

    fn handle(&mut self, cmd: Command) {
        match cmd {
            Command::Start { prepared, generation, playing, replay_gain, reply } => {
                self.teardown(None);
                let res = self.spawn_active(prepared, generation, playing, replay_gain);
                if res.is_err() { self.clear_flags(); }
                let _ = reply.send(res);
            }
            Command::QueueNext { prepared, generation, replay_gain, reply } => {
                let res = match self.active.as_mut() {
                    None => Err(AudioError::invalid_state("no track is loaded")),
                    Some(a) if a.fade.is_some() => Err(AudioError::invalid_state("a transition is already in progress")),
                    Some(a) if a.final_source_done => Err(AudioError::invalid_state("no more audio can be queued for this stream")),
                    Some(a) => {
                        let rate = self.config.sample_rate.0;
                        let ch = self.config.channels;
                        let duration_ms = prepared.duration_ms;
                        a.next = Some(TrackStream::new(prepared, generation, rate, ch, replay_gain));
                        let _ = (duration_ms, generation);
                        Ok(())
                    }
                };
                let _ = reply.send(res);
            }
            Command::ClearNext { reply } => {
                let cleared = match self.active.as_mut() {
                    Some(a) if a.fade.is_none() => a.next.take().is_some(),
                    _ => false,
                };
                let _ = reply.send(cleared);
            }
            Command::SetReplayGain { linear, reply } => {
                if let Some(a) = self.active.as_mut() { a.current.replay_gain = clamp_rg(linear); }
                let _ = reply.send(());
            }
            Command::Pause { reply } => {
                if let Some(a) = self.active.as_mut() {
                    if a.playing && !a.end_paused {
                        let _ = a.stream.pause();
                        a.playing = false;
                        let pos = a.shared.position_ms();
                        self.state.position_ms.store(pos, Ordering::Release);
                        self.state.playing.store(false, Ordering::Release);
                    }
                }
                let _ = reply.send(());
            }
            Command::Resume { reply } => {
                let res = match self.active.as_mut() {
                    None => Err(AudioError::invalid_state("no track is loaded")),
                    Some(a) => {
                        if a.end_paused || a.shared.ended.load(Ordering::Acquire) {
                            Err(AudioError::invalid_state("the track has already reached its end; use play to start it again"))
                        } else if a.playing { Ok(()) }
                        else {
                            match a.stream.play() {
                                Ok(()) => { a.playing = true; self.state.playing.store(true, Ordering::Release); Ok(()) }
                                Err(e) => Err(AudioError::device(format!("cannot resume output stream: {e}"))),
                            }
                        }
                    }
                };
                let _ = reply.send(res);
            }
            Command::Seek { position_ms, reply } => {
                let Some(old) = self.active.take() else { let _ = reply.send(Err(AudioError::invalid_state("no track is loaded"))); return; };
                let was_playing = old.playing && !old.end_paused && !old.shared.ended.load(Ordering::Acquire);
                let generation = old.current.generation;
                let replay_gain = old.current.replay_gain;
                let Active { current, stream, shared, producer, .. } = old;
                let mut prepared = current.prepared;
                drop(stream); drop(producer); drop(shared);
                *self.live_slot() = None;
                let target = if prepared.duration_ms > 0 { position_ms.min(prepared.duration_ms.saturating_sub(1)) } else { position_ms };
                let res = match decode::seek_prepared(&mut prepared, target) {
                    Ok(()) => match self.spawn_active(prepared, generation, was_playing, replay_gain) {
                        Ok(_) => Ok(()),
                        Err(e) => { self.clear_flags(); Err(e) }
                    },
                    Err(e) => { self.clear_flags(); Err(e) }
                };
                let _ = reply.send(res);
            }
            Command::Stop { reply } => { self.teardown(Some(0)); let _ = reply.send(()); }
            Command::Shutdown { reply } => { self.teardown(Some(0)); self.shutdown = true; let _ = reply.send(()); }
        }
    }

    fn run(mut self) {
        loop {
            while let Ok(cmd) = self.rx.try_recv() {
                self.handle(cmd);
                if self.shutdown { return; }
            }
            let mut did_work = false;
            let mut deferred_err: Option<(AudioError, u64)> = None;
            if let Some(a) = self.active.as_mut() {
                if !a.end_paused && a.shared.ended.load(Ordering::Acquire) {
                    let _ = a.stream.pause();
                    a.playing = false;
                    a.end_paused = true;
                }
                if a.playing && !a.end_paused {
                    match self.pump_active() {
                        Ok(w) => did_work = w,
                        Err(e) => deferred_err = Some(e),
                    }
                }
            }
            if let Some((e, gen)) = deferred_err {
                if let Some(a) = self.active.take() {
                    let pos = a.shared.position_ms();
                    drop(a);
                    self.clear_flags();
                    self.state.position_ms.store(pos, Ordering::Release);
                    self.state.ended.store(true, Ordering::Release);
                    let _ = self.events_tx.send(EngineEvent::Error { generation: gen, error: e });
                }
                continue;
            }
            if did_work { continue; }
            let poll = match &self.active { Some(a) => a.playing && !a.end_paused, None => false };
            if poll {
                match self.rx.recv_timeout(Duration::from_millis(4)) {
                    Ok(cmd) => { self.handle(cmd); if self.shutdown { return; } }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => { self.teardown(Some(0)); return; }
                }
            } else {
                match self.rx.recv() {
                    Ok(cmd) => { self.handle(cmd); if self.shutdown { return; } }
                    Err(_) => { self.teardown(Some(0)); return; }
                }
            }
        }
    }
}
