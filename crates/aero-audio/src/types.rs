//! Public value types of the audio engine (stable API consumed by `aero-service`).

use serde::{Deserialize, Serialize};
use std::fmt;
pub use aero_dsp::{FadeCurve, SpectrumSnapshot};

/// Information about the opened output device (WASAPI shared mode on Windows).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputInfo {
    /// `wasapi-shared` on Windows; `cpal-shared` elsewhere.
    pub backend: String,
    pub device_name: String,
    pub sample_rate_hz: u32,
    pub channels: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buffer_ms: Option<u32>,
    pub sample_format: String,
    /// Always true: the engine only ever opens shared-mode default-config streams.
    pub shared_mode: bool,
}

/// Static probe result for an audio file (does not touch the output device).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeInfo {
    /// Decoder short name: `mp3`, `flac`, `aac`, `vorbis`, `opus`, `pcm_s16le`, `alac`, …
    pub codec: String,
    /// Container short name: `mp3`, `flac`, `mp4`, `ogg`, `wav`, …
    pub container: String,
    pub duration_ms: u64,
    pub sample_rate_hz: u32,
    pub channels: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioErrorKind {
    DeviceUnavailable,
    FileNotFound,
    UnsupportedFormat,
    CorruptStream,
    Io,
    InvalidState,
    EngineStopped,
    Internal,
}

#[derive(Debug, Clone)]
pub struct AudioError {
    pub kind: AudioErrorKind,
    pub message: String,
}

impl AudioError {
    pub fn new(kind: AudioErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }
    pub fn device(message: impl Into<String>) -> Self {
        Self::new(AudioErrorKind::DeviceUnavailable, message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(AudioErrorKind::FileNotFound, message)
    }
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(AudioErrorKind::UnsupportedFormat, message)
    }
    pub fn corrupt(message: impl Into<String>) -> Self {
        Self::new(AudioErrorKind::CorruptStream, message)
    }
    pub fn io(message: impl Into<String>) -> Self {
        Self::new(AudioErrorKind::Io, message)
    }
    pub fn invalid_state(message: impl Into<String>) -> Self {
        Self::new(AudioErrorKind::InvalidState, message)
    }
    pub fn stopped(message: impl Into<String>) -> Self {
        Self::new(AudioErrorKind::EngineStopped, message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(AudioErrorKind::Internal, message)
    }
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}
impl std::error::Error for AudioError {}

pub type AudioResult<T> = Result<T, AudioError>;

/// Asynchronous events reported by the engine, polled with `poll_event`.
#[derive(Debug, Clone)]
pub enum EngineEvent {
    /// All samples of the track identified by `generation` were rendered.
    TrackEnded { generation: u64 },
    /// The decoder failed mid-stream for `generation`; output has stopped.
    Error { generation: u64, error: AudioError },
}

/// Automatic track-to-track transition policy. `Gapless` and `Crossfade` are
/// mutually exclusive by construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransitionConfig {
    pub mode: TransitionMode,
    pub crossfade_ms: u32,
    pub curve: FadeCurve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TransitionMode {
    Off,
    #[default]
    Gapless,
    Crossfade,
}

impl Default for TransitionConfig {
    fn default() -> Self {
        Self { mode: TransitionMode::Gapless, crossfade_ms: 3000, curve: FadeCurve::EqualPower }
    }
}

/// Information returned when the next track has been handed to the engine.
#[derive(Debug, Clone)]
pub struct NextInfo {
    pub generation: u64,
    pub duration_ms: u64,
    pub codec: String,
    pub sample_rate_hz: u32,
    pub channels: u16,
}

/// Info returned after a track was loaded/started.
#[derive(Debug, Clone)]
pub struct LoadedInfo {
    pub generation: u64,
    pub duration_ms: u64,
    pub codec: String,
    pub sample_rate_hz: u32,
    pub channels: u16,
    /// The position (ms) playback starts from.
    pub start_position_ms: u64,
}
