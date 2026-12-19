//! Pure DSP building blocks used by `aero-audio`.
//!
//! * [`TenBandEq`] — 10-band RBJ peaking equalizer with preamp and bypass.
//! * [`compute_replay_gain`] — pure ReplayGain tag evaluation, including
//!   mode selection, fallback, preamp and clipping prevention.
//! * [`SpectrumAnalyzer`] — streaming mono-mixed Hann-windowed FFT spectrum
//!   with 50% overlap.
//! * [`fade_gains`] — linear, equal-power and smoothstep fade envelopes.
//!
//! The crate is `#![forbid(unsafe_code)]`, has no I/O or global state, and its
//! real-time paths ([`TenBandEq::process_interleaved`],
//! [`TenBandEq::process_stereo`] and [`SpectrumAnalyzer::push_interleaved`]) do
//! not allocate.

#![forbid(unsafe_code)]

mod eq;
mod fade;
mod replaygain;
mod spectrum;

pub use eq::{TenBandEq, EQ_FREQUENCIES_HZ};
pub use fade::{fade_gains, FadeCurve};
pub use replaygain::{
    compute_replay_gain, ReplayGainConfig, ReplayGainDecision, ReplayGainMode, ReplayGainSource,
    ReplayGainTags,
};
pub use spectrum::{SpectrumAnalyzer, SpectrumSnapshot};

