//! cpal output stream + real-time callback.
//!
//! The callback is allocation-free and lock-free: it only pops `f32` samples
//! from a wait-free SPSC ring (`rtrb`), applies a smoothed gain, converts to
//! the device sample type and writes to the output buffer. All state shared
//! with the worker is atomic.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, StreamConfig};
use crossbeam_channel::Sender;

use crate::types::{AudioError, AudioResult, EngineEvent};

/// State shared with one output stream (one track load / seek).
pub(crate) struct StreamShared {
    /// Output frames actually consumed from the ring (audio clock).
    pub rendered_frames: AtomicU64,
    /// Track position (ms) that corresponds to `rendered_frames == 0`.
    pub origin_ms: AtomicU64,
    /// Output device sample rate.
    pub rate_hz: AtomicU32,
    /// Track duration (ms), for clamping.
    pub duration_ms: AtomicU64,
    /// Set by the worker once every final decoded sample has been pushed into the ring.
    pub source_eof: AtomicBool,
    /// Set by the callback exactly once when it emitted `TrackEnded`.
    pub ended: AtomicBool,
    /// Generation currently being reported to the outside (switches at a gapless/crossfade boundary).
    pub generation: AtomicU64,
    /// Global rendered frame count at which the current reported track started.
    pub segment_start_frame: AtomicU64,
    /// One pending automatic transition (published by the worker, consumed by the callback).
    pub has_boundary: AtomicBool,
    pub boundary_frame: AtomicU64,
    pub next_generation: AtomicU64,
    pub next_duration_ms: AtomicU64,
    pub next_origin_ms: AtomicU64,
}

impl StreamShared {
    pub fn new(origin_ms: u64, rate_hz: u32, duration_ms: u64, generation: u64) -> Self {
        Self {
            rendered_frames: AtomicU64::new(0),
            origin_ms: AtomicU64::new(origin_ms),
            rate_hz: AtomicU32::new(rate_hz),
            duration_ms: AtomicU64::new(duration_ms),
            source_eof: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            generation: AtomicU64::new(generation),
            segment_start_frame: AtomicU64::new(0),
            has_boundary: AtomicBool::new(false),
            boundary_frame: AtomicU64::new(0),
            next_generation: AtomicU64::new(0),
            next_duration_ms: AtomicU64::new(0),
            next_origin_ms: AtomicU64::new(0),
        }
    }

    /// Current track position derived from the real output clock.
    pub fn position_ms(&self) -> u64 {
        let origin = self.origin_ms.load(Ordering::Acquire);
        let frames = self.rendered_frames.load(Ordering::Acquire);
        let seg_start = self.segment_start_frame.load(Ordering::Acquire);
        let rate = self.rate_hz.load(Ordering::Acquire).max(1) as u64;
        let pos = origin.saturating_add(frames.saturating_sub(seg_start).saturating_mul(1000) / rate);
        let dur = self.duration_ms.load(Ordering::Acquire);
        if dur > 0 {
            pos.min(dur.max(origin))
        } else {
            pos
        }
    }

    /// Publish a pending gapless/crossfade boundary. Returns false when a previous boundary
    /// has not yet been consumed by the callback (the caller must wait and retry).
    #[allow(clippy::too_many_arguments)]
    pub fn try_publish_boundary(&self, boundary_frame: u64, next_generation: u64, next_duration_ms: u64, next_origin_ms: u64) -> bool {
        if self.has_boundary.load(Ordering::Acquire) {
            return false;
        }
        self.boundary_frame.store(boundary_frame, Ordering::Relaxed);
        self.next_generation.store(next_generation, Ordering::Relaxed);
        self.next_duration_ms.store(next_duration_ms, Ordering::Relaxed);
        self.next_origin_ms.store(next_origin_ms, Ordering::Relaxed);
        self.has_boundary.store(true, Ordering::Release);
        true
    }
}

/// Engine-global state shared by the handle (caller threads), the worker and
/// the real-time callbacks.
pub(crate) struct EngineState {
    pub generation: AtomicU64,
    pub loaded: AtomicBool,
    pub playing: AtomicBool,
    pub ended: AtomicBool,
    /// Last known position when no live stream is attached (stopped / idle).
    pub position_ms: AtomicU64,
    pub duration_ms: AtomicU64,
    /// f32 bits.
    pub volume_bits: AtomicU32,
    pub muted: AtomicBool,
    /// Sleep-timer wind-down gain (f32 bits), multiplied with user volume/mute.
    pub winddown_bits: AtomicU32,
    /// The stream currently attached (if any). Used to read the live clock.
    pub live: Mutex<Option<Arc<StreamShared>>>,
}

impl EngineState {
    pub fn new() -> Self {
        Self {
            generation: AtomicU64::new(0),
            loaded: AtomicBool::new(false),
            playing: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            position_ms: AtomicU64::new(0),
            duration_ms: AtomicU64::new(0),
            volume_bits: AtomicU32::new(0.8f32.to_bits()),
            muted: AtomicBool::new(false),
            winddown_bits: AtomicU32::new(1.0f32.to_bits()),
            live: Mutex::new(None),
        }
    }

    pub fn target_gain(&self) -> f32 {
        if self.muted.load(Ordering::Relaxed) {
            0.0
        } else {
            f32::from_bits(self.volume_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
                * f32::from_bits(self.winddown_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
        }
    }
}

impl Default for EngineState {
    fn default() -> Self {
        Self::new()
    }
}

/// Type-erased cpal stream (cpal streams are generic over the sample type).
pub(crate) enum AnyStream {
    F32(cpal::Stream),
    I16(cpal::Stream),
    U16(cpal::Stream),
    I32(cpal::Stream),
    I64(cpal::Stream),
    U8(cpal::Stream),
    U32(cpal::Stream),
    U64(cpal::Stream),
    F64(cpal::Stream),
}

impl AnyStream {
    pub fn play(&self) -> Result<(), cpal::PlayStreamError> {
        match self {
            AnyStream::F32(s) => s.play(),
            AnyStream::I16(s) => s.play(),
            AnyStream::U16(s) => s.play(),
            AnyStream::I32(s) => s.play(),
            AnyStream::I64(s) => s.play(),
            AnyStream::U8(s) => s.play(),
            AnyStream::U32(s) => s.play(),
            AnyStream::U64(s) => s.play(),
            AnyStream::F64(s) => s.play(),
        }
    }
    pub fn pause(&self) -> Result<(), cpal::PauseStreamError> {
        match self {
            AnyStream::F32(s) => s.pause(),
            AnyStream::I16(s) => s.pause(),
            AnyStream::U16(s) => s.pause(),
            AnyStream::I32(s) => s.pause(),
            AnyStream::I64(s) => s.pause(),
            AnyStream::U8(s) => s.pause(),
            AnyStream::U32(s) => s.pause(),
            AnyStream::U64(s) => s.pause(),
            AnyStream::F64(s) => s.pause(),
        }
    }
}

/// Build a shared-mode output stream of the device's default format and a
/// matching ring producer. `rate`/`channels` must equal the stream config.
pub(crate) fn build_stream(
    device: &cpal::Device,
    config: &StreamConfig,
    sample_format: SampleFormat,
    shared: Arc<StreamShared>,
    state: Arc<EngineState>,
    events: Sender<EngineEvent>,
) -> AudioResult<(AnyStream, rtrb::Producer<f32>)> {
    let rate = config.sample_rate.0;
    let channels = config.channels as usize;
    // ~0.5 s of audio buffered between decoder and callback (bounded, lock-free).
    let cap_samples = ((rate as usize / 2).max(2048)) * channels.max(1);
    let timeout = Duration::from_millis(800);
    let device_label = device.name().unwrap_or_else(|_| "default output".into());
    let map_err = |e: cpal::BuildStreamError| AudioError::device(format!("cannot open output stream on {device_label}: {e}"));
    let (stream, producer) = match sample_format {
        SampleFormat::F32 => build_typed::<f32>(device, config, cap_samples, shared, state, events, timeout).map_err(map_err)?,
        SampleFormat::I16 => build_typed::<i16>(device, config, cap_samples, shared, state, events, timeout).map_err(map_err)?,
        SampleFormat::U16 => build_typed::<u16>(device, config, cap_samples, shared, state, events, timeout).map_err(map_err)?,
        SampleFormat::I32 => build_typed::<i32>(device, config, cap_samples, shared, state, events, timeout).map_err(map_err)?,
        SampleFormat::I64 => build_typed::<i64>(device, config, cap_samples, shared, state, events, timeout).map_err(map_err)?,
        SampleFormat::U8 => build_typed::<u8>(device, config, cap_samples, shared, state, events, timeout).map_err(map_err)?,
        SampleFormat::U32 => build_typed::<u32>(device, config, cap_samples, shared, state, events, timeout).map_err(map_err)?,
        SampleFormat::U64 => build_typed::<u64>(device, config, cap_samples, shared, state, events, timeout).map_err(map_err)?,
        SampleFormat::F64 => build_typed::<f64>(device, config, cap_samples, shared, state, events, timeout).map_err(map_err)?,
        other => {
            return Err(AudioError::device(format!("unsupported output sample format {other:?}")));
        }
    };
    let _ = Instant::now;
    Ok((stream, producer))
}

#[allow(clippy::too_many_arguments)]
fn build_typed<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    cap_samples: usize,
    shared: Arc<StreamShared>,
    state: Arc<EngineState>,
    events: Sender<EngineEvent>,
    timeout: Duration,
) -> Result<(AnyStream, rtrb::Producer<f32>), cpal::BuildStreamError>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let (producer, mut consumer) = rtrb::RingBuffer::new(cap_samples);
    let channels = config.channels as usize;
    let rate = config.sample_rate.0.max(1);
    let mut last_gain: f32 = state.target_gain();
    // One-pole smoothing coefficient: ~20 ms time constant for volume/mute ramps.
    let coeff: f32 = 1.0 - (-1.0_f32 / (0.020 * rate as f32)).exp();
    let cb_shared = shared.clone();
    let cb_state = state.clone();
    let err_fn = move |e| {
        eprintln!("[aero-audio] output stream error: {e}");
    };
    let data_fn = move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
        let target = cb_state.target_gain();
        let mut consumed: u64 = 0;
        // Reusable per-frame scratch (no allocation): stack buffer for up to 32 channels.
        let mut frame_vals = [0.0f32; 32];
        let n_ch = channels.min(32);
        let wide = channels > 32;
        for frame in data.chunks_mut(channels) {
            if wide {
                // Extremely uncommon >32-channel device: output silence in the tail channels.
                for (i, s) in frame.iter_mut().enumerate() {
                    let v = if i < 2 { 0.0 } else { 0.0 };
                    *s = T::from_sample(v);
                }
                continue;
            }
            // The ring holds whole frames only, so the first pop decides the frame.
            match consumer.pop() {
                Ok(first) => {
                    frame_vals[0] = first;
                    for slot in frame_vals.iter_mut().take(n_ch).skip(1) {
                        *slot = consumer.pop().unwrap_or(0.0);
                    }
                    consumed += 1;
                    // Smooth gain per frame.
                    last_gain += (target - last_gain) * coeff;
                    if (target - last_gain).abs() < 1e-5 {
                        last_gain = target;
                    }
                    let g = last_gain;
                    for (i, s) in frame.iter_mut().enumerate().take(n_ch) {
                        let v = (frame_vals[i] * g).clamp(-1.0, 1.0);
                        *s = T::from_sample(v);
                    }
                }
                Err(_) => {
                    // Underrun: keep the ramp moving toward the target and emit silence.
                    last_gain += (target - last_gain) * coeff;
                    for s in frame.iter_mut() {
                        *s = T::from_sample(0.0f32);
                    }
                }
            }
        }
        if consumed > 0 {
            cb_shared.rendered_frames.fetch_add(consumed, Ordering::Relaxed);
        }
        // Automatic gapless/crossfade boundary: all samples before `boundary_frame`
        // have been rendered. Switch the reported track without touching the output
        // stream, and emit TrackEnded exactly once for the outgoing generation.
        let rendered_total = cb_shared.rendered_frames.load(Ordering::Acquire);
        if cb_shared.has_boundary.load(Ordering::Acquire) {
            let boundary = cb_shared.boundary_frame.load(Ordering::Acquire);
            if rendered_total >= boundary && cb_shared.has_boundary.compare_exchange(true, false, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                let old_gen = cb_shared.generation.load(Ordering::Acquire);
                let next_gen = cb_shared.next_generation.load(Ordering::Acquire);
                let next_dur = cb_shared.next_duration_ms.load(Ordering::Acquire);
                let next_origin = cb_shared.next_origin_ms.load(Ordering::Acquire);
                cb_shared.generation.store(next_gen, Ordering::Release);
                cb_shared.origin_ms.store(next_origin, Ordering::Release);
                cb_shared.duration_ms.store(next_dur, Ordering::Release);
                cb_shared.segment_start_frame.store(boundary, Ordering::Release);
                cb_state.generation.store(next_gen, Ordering::Release);
                cb_state.duration_ms.store(next_dur, Ordering::Release);
                cb_state.ended.store(false, Ordering::Release);
                let _ = events.send(EngineEvent::TrackEnded { generation: old_gen });
            }
        }
        // Natural end: every decoded sample has been handed to the device and the
        // ring is drained. Emit exactly once for this stream.
        if cb_shared.source_eof.load(Ordering::Acquire)
            && consumer.slots() == 0
            && !cb_shared.ended.swap(true, Ordering::AcqRel)
        {
            let total = cb_shared.rendered_frames.load(Ordering::Acquire);
            let origin = cb_shared.origin_ms.load(Ordering::Acquire);
            let dur = cb_shared.duration_ms.load(Ordering::Acquire);
            let mut pos = origin.saturating_add(total.saturating_mul(1000) / rate as u64);
            if dur > 0 {
                pos = pos.min(dur);
            }
            cb_state.position_ms.store(pos, Ordering::Release);
            cb_state.playing.store(false, Ordering::Release);
            cb_state.ended.store(true, Ordering::Release);
            let cur_gen = cb_shared.generation.load(Ordering::Acquire);
            let _ = events.send(EngineEvent::TrackEnded { generation: cur_gen });
        }
    };
    let stream = device.build_output_stream(config, data_fn, err_fn, Some(timeout))?;
    let any = match sample_format_of::<T>() {
        SampleFormat::F32 => AnyStream::F32(stream),
        SampleFormat::I16 => AnyStream::I16(stream),
        SampleFormat::U16 => AnyStream::U16(stream),
        SampleFormat::I32 => AnyStream::I32(stream),
        SampleFormat::I64 => AnyStream::I64(stream),
        SampleFormat::U8 => AnyStream::U8(stream),
        SampleFormat::U32 => AnyStream::U32(stream),
        SampleFormat::U64 => AnyStream::U64(stream),
        SampleFormat::F64 => AnyStream::F64(stream),
        _ => unreachable!("sample format handled above"),
    };
    Ok((any, producer))
}

fn sample_format_of<T: SizedSample>() -> SampleFormat {
    T::FORMAT
}
