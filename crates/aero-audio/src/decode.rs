//! Symphonia-backed probing, decoding and format conversion.
//!
//! Pipeline implemented here: demux/decode → interleaved `f32` → channel map to
//! the output layout → linear-interpolation resample to the output rate →
//! interleaved `f32` ready for the lock-free ring. The final gain (volume /
//! mute with smoothing) is applied in the real-time callback (`output.rs`).

use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::path::Path;

use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::common::Tier;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, Timestamp};
use symphonia_opus::OpusDecoder;

use crate::types::{AudioError, AudioErrorKind, AudioResult, ProbeInfo};

fn registry() -> CodecRegistry {
    let mut codecs = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut codecs);
    codecs.register_audio_decoder_at_tier::<OpusDecoder>(Tier::Fallback);
    codecs
}

/// Map a symphonia error to our error taxonomy. `during_decode=false` is the
/// probing/opening phase where an unreadable container means "corrupt/unsupported".
pub(crate) fn map_sym_error(e: SymError, path: &Path, during_decode: bool) -> AudioError {
    match e {
        SymError::IoError(io) => {
            if io.kind() == std::io::ErrorKind::NotFound {
                AudioError::not_found(format!("file not found: {}", path.display()))
            } else if during_decode {
                // Mid-stream EOF / I/O failure means the compressed stream ended prematurely.
                AudioError::corrupt(format!("truncated or unreadable stream ({}): {}", path.display(), io))
            } else {
                AudioError::io(format!("cannot read {}: {}", path.display(), io))
            }
        }
        SymError::DecodeError(msg) => AudioError::corrupt(format!("decode error in {}: {}", path.display(), msg)),
        SymError::Unsupported(msg) => AudioError::corrupt(format!("unsupported stream in {}: {}", path.display(), msg)),
        SymError::LimitError(msg) => AudioError::corrupt(format!("stream limit exceeded in {}: {}", path.display(), msg)),
        SymError::ResetRequired => AudioError::corrupt(format!("unexpected stream parameter change in {}", path.display())),
        other => {
            if during_decode {
                AudioError::corrupt(format!("decode failed in {}: {}", path.display(), other))
            } else {
                AudioError::unsupported(format!("unsupported format {}: {}", path.display(), other))
            }
        }
    }
}

fn open_file(path: &Path) -> AudioResult<File> {
    match std::fs::metadata(path) {
        Ok(m) => {
            if m.is_dir() {
                return Err(AudioError::not_found(format!("path is a directory, not an audio file: {}", path.display())));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(AudioError::not_found(format!("file not found: {}", path.display())));
        }
        Err(e) => return Err(AudioError::io(format!("cannot access {}: {}", path.display(), e))),
    }
    File::open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            AudioError::not_found(format!("file not found: {}", path.display()))
        } else {
            AudioError::io(format!("cannot open {}: {}", path.display(), e))
        }
    })
}

fn build_hint(path: &Path) -> Hint {
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        // Only pass plausible extensions; the probe also sniffs content.
        let low = ext.to_ascii_lowercase();
        if matches!(low.as_str(), "mp3" | "flac" | "m4a" | "mp4" | "aac" | "ogg" | "oga" | "opus" | "wav" | "alac") {
            hint.with_extension(&low);
        }
    }
    hint
}

fn open_probe(path: &Path) -> AudioResult<(Box<dyn FormatReader>, u32, AudioCodecParameters, TimeBaseInfo)> {
    let file = open_file(path)?;
    let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let mut format = symphonia::default::get_probe()
        .probe(&build_hint(path), mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| map_sym_error(e, path, false))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| AudioError::unsupported(format!("no audio track found in {}", path.display())))?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .cloned()
        .ok_or_else(|| AudioError::unsupported(format!("audio track has no codec parameters in {}", path.display())))?;
    // Prefer the track's own duration/time-base; fall back to the container-level info.
    let tb = track.time_base.or_else(|| format.media_info().time_base);
    let dur_ticks: Option<u64> = track.duration.map(|d| d.get()).or_else(|| format.media_info().duration.map(|d| d.get()));
    let duration_ms = match (dur_ticks, tb) {
        (Some(ticks), Some(tb)) => {
            let ts = Timestamp::from(ticks.min(i64::MAX as u64) as i64);
            let t: Option<Time> = tb.calc_time(ts);
            t.map(|t| t.as_millis().max(0) as u64)
        }
        _ => None,
    }
    .or_else(|| {
        // Last resort: num_frames / sample rate.
        let sr = params.sample_rate.filter(|v| *v > 0)?;
        let frames = track.num_frames?;
        Some(frames.saturating_mul(1000) / sr as u64)
    });
    let _ = &mut format;
    Ok((format, track_id, params, TimeBaseInfo { tb, duration_ms }))
}

struct TimeBaseInfo {
    tb: Option<symphonia::core::units::TimeBase>,
    duration_ms: Option<u64>,
}

/// Probe a file without touching the output device.
pub fn probe_file(path: &Path) -> AudioResult<ProbeInfo> {
    let (mut format, _track_id, params, info) = open_probe(path)?;
    let codec = registry()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map(|d| d.codec_info().short_name.to_string())
        .unwrap_or_else(|_| format!("{:?}", params.codec).to_lowercase());
    let container = format.format_info().short_name.to_string();
    let sample_rate_hz = params.sample_rate.unwrap_or(0);
    let channels = params.channels.as_ref().map(|c| c.count() as u16).unwrap_or(0);

    // If the container does not expose a duration, estimate it by decoding a clone of the file.
    let mut duration_ms = info.duration_ms.unwrap_or(0);
    if duration_ms == 0 {
        if let Ok(frames_info) = decode_duration_fallback(path, &params) {
            duration_ms = frames_info;
        }
    }
    let _ = &mut format;
    let file_size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let bitrate_kbps = if duration_ms > 0 {
        Some((file_size as f64 * 8.0 / duration_ms as f64).round() as u32)
    } else if codec.starts_with("pcm") && sample_rate_hz > 0 && channels > 0 {
        let bits = params.bits_per_sample.unwrap_or(16) as u64;
        Some((sample_rate_hz as u64 * channels as u64 * bits / 1000) as u32)
    } else {
        None
    };
    Ok(ProbeInfo { codec, container, duration_ms, sample_rate_hz, channels: channels.max(channels.min(1)), bitrate_kbps })
}

fn decode_duration_fallback(path: &Path, _params: &AudioCodecParameters) -> AudioResult<u64> {
    // Decode to the end counting frames using a fresh reader (only used when the container lacks duration).
    let (mut format, track_id, params, _info) = open_probe(path)?;
    let mut decoder = registry().make_audio_decoder(&params, &AudioDecoderOptions::default()).map_err(|e| map_sym_error(e, path, false))?;
    let mut frames: u64 = 0;
    let mut rate: u32 = params.sample_rate.unwrap_or(44100).max(1);
    loop {
        match format.next_packet() {
            Ok(Some(packet)) => {
                if packet.track_id != track_id {
                    continue;
                }
                match decoder.decode(&packet) {
                    Ok(buf) => {
                        rate = buf.spec().rate().max(1);
                        frames += buf.frames() as u64;
                    }
                    Err(SymError::IoError(_)) => break,
                    Err(e) => return Err(map_sym_error(e, path, true)),
                }
            }
            Ok(None) => break,
            Err(SymError::IoError(_)) => break,
            Err(e) => return Err(map_sym_error(e, path, true)),
        }
    }
    Ok(frames.saturating_mul(1000) / rate as u64)
}

/// Prepared playback session handed to the worker thread.
pub struct Prepared {
    pub path: std::path::PathBuf,
    pub format: Box<dyn FormatReader>,
    pub decoder: Box<dyn AudioDecoder>,
    pub track_id: u32,
    pub time_base: Option<symphonia::core::units::TimeBase>,
    pub duration_ms: u64,
    pub codec: String,
    pub container: String,
    pub source_rate: u32,
    pub source_channels: u16,
    pub start_ms: u64,
    /// Source frames to drop after the (optional) container seek to hit `start_ms`.
    pub skip_source_frames: u64,
    pub skip_source_rate: u32,
}

/// Reposition a prepared session at `target_ms` using an accurate container
/// seek (falling back to decode-and-drop). Updates `start_ms` and
/// `skip_source_frames`.
pub fn seek_prepared(p: &mut Prepared, target_ms: u64) -> AudioResult<()> {
    let target = if p.duration_ms > 0 { target_ms.min(p.duration_ms.saturating_sub(1)) } else { target_ms };
    let time = Time::try_from_secs_f64(target as f64 / 1000.0).unwrap_or_else(|| Time::try_from_secs_f64(0.0).unwrap());
    let seek = p.format.seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(p.track_id) });
    match seek {
        Ok(seeked) => {
            let actual_ms = p
                .time_base
                .and_then(|tb| tb.calc_time(seeked.actual_ts))
                .map(|t| t.as_millis().max(0) as u64)
                .unwrap_or(target);
            let skip_ms = target.saturating_sub(actual_ms);
            p.skip_source_frames = (skip_ms as u128 * p.source_rate as u128 / 1000) as u64;
            p.skip_source_rate = p.source_rate;
            p.start_ms = target;
            // A seek invalidates decoder state: reset the decoder.
            p.decoder.reset();
            Ok(())
        }
        Err(_) => {
            // Unseekable stream: rewind (best effort) and drop samples from the beginning.
            let zero = Time::try_from_secs_f64(0.0).unwrap();
            let _ = p.format.seek(SeekMode::Accurate, SeekTo::Time { time: zero, track_id: Some(p.track_id) });
            p.decoder.reset();
            p.skip_source_frames = (target as u128 * p.source_rate as u128 / 1000) as u64;
            p.skip_source_rate = p.source_rate;
            p.start_ms = target;
            Ok(())
        }
    }
}

/// Open a decoder and position it at `start_ms` (via an accurate container seek
/// when possible, otherwise by decoding & dropping from the beginning).
pub fn prepare(path: &Path, start_ms: u64) -> AudioResult<Prepared> {
    let (mut format, track_id, params, info) = open_probe(path)?;
    let mut decoder = registry()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|e| map_sym_error(e, path, false))?;
    let codec = decoder.codec_info().short_name.to_string();
    let container = format.format_info().short_name.to_string();
    let source_rate = params.sample_rate.unwrap_or(44100).max(1);
    let source_channels = params.channels.as_ref().map(|c| c.count() as u16).unwrap_or(2).max(1);
    let mut duration_ms = info.duration_ms.unwrap_or(0);
    if duration_ms == 0 {
        duration_ms = decode_duration_fallback(path, &params).unwrap_or(0);
    }
    let mut prepared = Prepared {
        path: path.to_path_buf(),
        format,
        decoder,
        track_id,
        time_base: info.tb,
        duration_ms,
        codec,
        container,
        source_rate,
        source_channels,
        start_ms: 0,
        skip_source_frames: 0,
        skip_source_rate: source_rate,
    };
    if start_ms > 0 && duration_ms > 0 {
        seek_prepared(&mut prepared, start_ms)?;
    } else if duration_ms > 0 {
        prepared.start_ms = start_ms.min(duration_ms.saturating_sub(1));
    } else {
        prepared.start_ms = start_ms;
    }
    Ok(prepared)
}

/// Verify that an audio file yields at least one decodable audio frame
/// without touching any output device. Used both by `prepare()` (for very
/// small / suspect files) and by callers checking truncated streams.
pub fn verify_first_decodable_frame(prepared: &mut Prepared) -> AudioResult<()> {
    let mut frames_decoded = 0u64;
    loop {
        match prepared.format.next_packet() {
            Ok(Some(packet)) => {
                if packet.track_id != prepared.track_id {
                    continue;
                }
                match prepared.decoder.decode(&packet) {
                    Ok(buf) => {
                        if buf.frames() > 0 {
                            frames_decoded += buf.frames() as u64;
                            break;
                        }
                    }
                    Err(SymError::IoError(ref io)) if io.kind() == std::io::ErrorKind::UnexpectedEof => {
                        return Err(AudioError::corrupt(format!(
                            "truncated audio stream with no decodable frames ({})",
                            prepared.path.display()
                        )));
                    }
                    Err(e) => return Err(map_sym_error(e, &prepared.path, true)),
                }
            }
            Ok(None) => break,
            Err(SymError::IoError(ref io)) if io.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Err(AudioError::corrupt(format!(
                    "truncated audio stream with no decodable frames ({})",
                    prepared.path.display()
                )));
            }
            Err(e) => return Err(map_sym_error(e, &prepared.path, true)),
        }
    }
    if frames_decoded == 0 {
        return Err(AudioError::corrupt(format!(
            "audio stream contains zero decodable frames ({})",
            prepared.path.display()
        )));
    }
    // Rewind back to start_ms so playback still begins cleanly at the intended point.
    seek_prepared(prepared, prepared.start_ms)?;
    Ok(())
}

/// Streaming linear-interpolation resampler with channel mapping to the device layout.
///
/// Input is first mapped to a canonical stereo pair; output positions are
/// `k * (in_rate / out_rate)` source frames and are emitted as soon as the
/// surrounding input frames are known (exact identity when rates are equal).
pub struct Converter {
    out_rate: u32,
    out_channels: usize,
    step: f64,
    /// Absolute position (in source frames) of the next output frame to emit.
    next_out_pos: f64,
    /// Number of source frames fed so far.
    frames_fed: u64,
    prev: [f32; CANON_CHANNELS],
    in_rate: u32,
    in_channels: usize,
}

/// The canonical intermediate layout is stereo (`[L, R]`); mono is duplicated.
const CANON_CHANNELS: usize = 2;

impl Converter {
    pub fn new(out_rate: u32, out_channels: u16) -> Self {
        Self {
            out_rate: out_rate.max(1),
            out_channels: out_channels.max(1) as usize,
            step: 1.0,
            next_out_pos: 0.0,
            frames_fed: 0,
            prev: [0.0; CANON_CHANNELS],
            in_rate: 0,
            in_channels: 0,
        }
    }

    /// Feed one decoded packet (`interleaved`, `in_channels`, `in_rate`), appending
    /// output samples (interleaved, `out_channels`) to `out`.
    pub fn convert(&mut self, interleaved: &[f32], in_channels: usize, in_rate: u32, out: &mut Vec<f32>) {
        if in_channels == 0 || in_rate == 0 || interleaved.is_empty() {
            return;
        }
        if in_rate != self.in_rate || in_channels != self.in_channels {
            // Format change (or first packet): reset resampler continuity.
            self.in_rate = in_rate;
            self.in_channels = in_channels;
            self.step = in_rate as f64 / self.out_rate as f64;
            self.next_out_pos = 0.0;
            self.frames_fed = 0;
        }
        let frames = interleaved.len() / in_channels;
        for f in 0..frames {
            let base = f * in_channels;
            let (l, r) = match in_channels {
                1 => (interleaved[base], interleaved[base]),
                _ => (interleaved[base], interleaved[base + 1]),
            };
            let i = self.frames_fed;
            if i == 0 {
                // First frame: position 0.0 maps exactly to it.
                self.push_out(l, r, out);
                self.next_out_pos += self.step;
            } else {
                // Emit every output position that falls in (i-1, i].
                let hi = i as f64 + 1e-9;
                while self.next_out_pos <= hi {
                    let frac = (self.next_out_pos - (i - 1) as f64).clamp(0.0, 1.0) as f32;
                    let ol = self.prev[0] * (1.0 - frac) + l * frac;
                    let or = self.prev[1] * (1.0 - frac) + r * frac;
                    self.push_out(ol, or, out);
                    self.next_out_pos += self.step;
                }
            }
            self.prev = [l, r];
            self.frames_fed += 1;
        }
    }

    #[inline]
    fn push_out(&self, l: f32, r: f32, out: &mut Vec<f32>) {
        match self.out_channels {
            1 => out.push(0.5 * (l + r)),
            2 => {
                out.push(l);
                out.push(r);
            }
            n => {
                // Wide device: L/R then silence for the remaining channels.
                out.push(l);
                out.push(r);
                for _ in 2..n {
                    out.push(0.0);
                }
            }
        }
    }
}

/// Number of source frames encoded in a decoded packet (helper for tests).
pub fn _never(_: &dyn Fn(&Path) -> AudioResult<ProbeInfo>) {}

#[allow(dead_code)]
fn _io_traits_used(mut f: File) {
    let _ = f.seek(SeekFrom::Start(0));
}

#[allow(dead_code)]
fn _kind_eq(k: AudioErrorKind) -> AudioErrorKind {
    k
}
