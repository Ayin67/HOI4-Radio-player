//! Streaming FFT spectrum analyser with 50% overlap.
//!
//! The analyser is fed the post-processing interleaved output of the player.
//! Channels are mixed to mono, windowed with a periodic Hann window, and
//! transformed with a pre-planned `rustfft` forward FFT. Each completed
//! window yields a single-sided amplitude spectrum in dBFS.

use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use serde::{Deserialize, Serialize};

/// FFT size used when an invalid size is requested.
const DEFAULT_FFT_SIZE: usize = 2048;
const MIN_FFT_SIZE: usize = 256;
const MAX_FFT_SIZE: usize = 8192;
/// Sample rate substituted for an invalid zero rate.
const DEFAULT_SAMPLE_RATE_HZ: u32 = 48_000;
/// Lower bound for normalised magnitude before dB conversion (-240 dBFS).
const MAGNITUDE_FLOOR: f64 = 1e-12;
/// Upper bound for reported dB values, keeping output finite even for
/// extreme inputs that overflow the f32 FFT.
const DB_CEILING: f64 = 240.0;

/// Immutable-by-convention copy of one completed spectrum window.
///
/// `bins == fft_size / 2`; `frequencies_hz[k] == k * sample_rate_hz / fft_size`
/// and `magnitudes_db[k]` is the single-sided amplitude of bin `k` in dBFS
/// (a full-scale sine at the bin centre reads approximately 0 dBFS).
/// `sequence` starts at 1 for the first completed window and increases by one
/// per window; it resets to zero (with `latest()` returning `None`) on
/// [`SpectrumAnalyzer::reset`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpectrumSnapshot {
    /// Sample rate of the analysed stream in Hz.
    pub sample_rate_hz: u32,
    /// Number of samples per FFT window.
    pub fft_size: usize,
    /// Number of reported bins (`fft_size / 2`).
    pub bins: usize,
    /// Centre frequency of each bin in Hz.
    pub frequencies_hz: Vec<f32>,
    /// Normalised bin magnitudes in dBFS (`>= -240.0`).
    pub magnitudes_db: Vec<f32>,
    /// Monotonic window counter, starting at 1.
    pub sequence: u64,
}

/// Real-time streaming spectrum analyser.
///
/// All buffers (window, FFT input, scratch space and the latest snapshot) are
/// allocated in [`SpectrumAnalyzer::new`]. `push_interleaved` performs no
/// heap allocation; only `latest` clones the snapshot for the caller.
pub struct SpectrumAnalyzer {
    fft_size: usize,
    hop: usize,
    window: Vec<f32>,
    /// Sum of the f32 window coefficients, used for coherent-gain
    /// normalisation.
    window_sum: f64,
    fft: Arc<dyn Fft<f32>>,
    fft_buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// Sliding time-domain window of the most recent mono samples.
    buffer: Vec<f32>,
    /// Number of valid samples currently in `buffer` (`<= fft_size`).
    fill: usize,
    latest: SpectrumSnapshot,
}

impl SpectrumAnalyzer {
    /// Create an analyser for mono-mixed audio at `sample_rate_hz`.
    ///
    /// `fft_size` must be a power of two in `256..=8192`; any other value
    /// falls back to 2048. A sample rate of zero falls back to 48000 Hz.
    pub fn new(sample_rate_hz: u32, fft_size: usize) -> Self {
        let fft_size = if fft_size.is_power_of_two() && (MIN_FFT_SIZE..=MAX_FFT_SIZE).contains(&fft_size) {
            fft_size
        } else {
            DEFAULT_FFT_SIZE
        };
        let sample_rate_hz = if sample_rate_hz == 0 {
            DEFAULT_SAMPLE_RATE_HZ
        } else {
            sample_rate_hz
        };
        let bins = fft_size / 2;

        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(fft_size);
        let scratch_len = fft.get_inplace_scratch_len();

        // Periodic Hann window: exactly zero at n = 0, maximally flat
        // overlap-add at 50% hop, coherent gain 0.5.
        let mut window = Vec::with_capacity(fft_size);
        let mut window_sum = 0.0_f64;
        for n in 0..fft_size {
            let phase = std::f64::consts::TAU * n as f64 / fft_size as f64;
            let w = (0.5 - 0.5 * phase.cos()) as f32;
            window.push(w);
            window_sum += w as f64;
        }

        let bin_hz = sample_rate_hz as f64 / fft_size as f64;
        let frequencies_hz: Vec<f32> = (0..bins).map(|k| (k as f64 * bin_hz) as f32).collect();
        let magnitudes_db = vec![-240.0_f32; bins];

        Self {
            fft_size,
            hop: bins,
            window,
            window_sum,
            fft,
            fft_buf: vec![Complex::new(0.0, 0.0); fft_size],
            scratch: vec![Complex::new(0.0, 0.0); scratch_len],
            buffer: vec![0.0; fft_size],
            fill: 0,
            latest: SpectrumSnapshot {
                sample_rate_hz,
                fft_size,
                bins,
                frequencies_hz,
                magnitudes_db,
                sequence: 0,
            },
        }
    }

    /// Feed interleaved processed output.
    ///
    /// Every complete frame of `channels` samples is averaged to mono in
    /// `f64`; non-finite mono values are treated as silence. A trailing
    /// partial frame is ignored. Each time `fft_size` mono samples are
    /// available a Hann-windowed FFT is evaluated and the newest snapshot is
    /// replaced; the next window then starts `fft_size / 2` samples after the
    /// previous one (50% overlap). Allocation-free.
    pub fn push_interleaved(&mut self, samples: &[f32], channels: usize) {
        if channels == 0 || samples.len() < channels {
            return;
        }
        let inv_channels = 1.0 / channels as f64;
        for frame in samples.chunks_exact(channels) {
            let mut sum = 0.0_f64;
            for &sample in frame {
                let value = sample as f64;
                if value.is_finite() {
                    sum += value;
                }
            }
            let mono = (sum * inv_channels) as f32;
            let mono = if mono.is_finite() { mono } else { 0.0 };

            self.buffer[self.fill] = mono;
            self.fill += 1;
            if self.fill == self.fft_size {
                self.analyze_window();
                self.buffer.copy_within(self.hop..self.fft_size, 0);
                self.fill = self.hop;
            }
        }
    }

    /// Return a copy of the most recent completed snapshot, or `None` until
    /// the first full window has been processed (or after `reset`).
    pub fn latest(&self) -> Option<SpectrumSnapshot> {
        if self.latest.sequence == 0 {
            None
        } else {
            Some(self.latest.clone())
        }
    }

    /// Discard all buffered audio and the current snapshot, and restart the
    /// sequence counter. Configuration and preallocated buffers are kept.
    pub fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.fft_buf.fill(Complex::new(0.0, 0.0));
        self.fill = 0;
        self.latest.sequence = 0;
        self.latest.magnitudes_db.fill(-240.0);
    }

    /// Transform the full buffer and update `latest` in place.
    fn analyze_window(&mut self) {
        let Self {
            fft,
            fft_buf,
            scratch,
            window,
            buffer,
            window_sum,
            latest,
            ..
        } = self;

        for ((slot, &sample), &w) in fft_buf.iter_mut().zip(buffer.iter()).zip(window.iter()) {
            *slot = Complex::new(sample * w, 0.0);
        }
        fft.process_with_scratch(fft_buf, scratch);

        latest.sequence = latest.sequence.saturating_add(1);
        let inv_window_sum = 1.0 / *window_sum;
        for k in 0..latest.bins {
            let bin = fft_buf[k];
            let re = bin.re as f64;
            let im = bin.im as f64;
            let magnitude = (re * re + im * im).sqrt();
            // Single-sided amplitude normalisation: divide by coherent gain
            // (window sum); double every bin except DC to account for the
            // mirrored negative frequency. A sine of peak amplitude 1.0 at a
            // bin centre therefore reads 1.0 (0 dBFS).
            let amplitude = magnitude * inv_window_sum * if k == 0 { 1.0 } else { 2.0 };
            let db = 20.0 * amplitude.max(MAGNITUDE_FLOOR).log10();
            latest.magnitudes_db[k] = db.min(DB_CEILING) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_mono(freq: f32, amplitude: f32, sample_rate: u32, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| {
                let phase = 2.0 * std::f32::consts::PI * freq * i as f32 / sample_rate as f32;
                amplitude * phase.sin()
            })
            .collect()
    }

    fn peak_bin(snapshot: &SpectrumSnapshot) -> (usize, f32, f32) {
        let (index, &db) = snapshot
            .magnitudes_db
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .expect("snapshot must have bins");
        (index, snapshot.frequencies_hz[index], db)
    }

    #[test]
    fn one_khz_sine_peaks_at_one_khz_with_high_energy() {
        let sample_rate = 48_000;
        let size = 4096;
        let mut analyzer = SpectrumAnalyzer::new(sample_rate, size);
        assert!(analyzer.latest().is_none());
        let samples = sine_mono(1000.0, 0.5, sample_rate, size * 2);
        analyzer.push_interleaved(&samples, 1);
        let snapshot = analyzer.latest().expect("windows completed");
        assert_eq!(snapshot.sample_rate_hz, sample_rate);
        assert_eq!(snapshot.fft_size, size);
        assert_eq!(snapshot.bins, size / 2);
        assert_eq!(snapshot.magnitudes_db.len(), size / 2);
        assert_eq!(snapshot.frequencies_hz.len(), size / 2);
        // 8192 frames with a 2048-sample hop give windows starting at
        // 0, 2048 and 4096.
        assert_eq!(snapshot.sequence, 3);

        let (index, freq, peak_db) = peak_bin(&snapshot);
        let bin_width = sample_rate as f32 / size as f32;
        assert_eq!(index, 85, "1 kHz should land on bin 85 at 48 kHz / 4096");
        assert!((freq - 1000.0).abs() <= bin_width, "peak frequency {freq} Hz");
        assert!((freq - 996.09375).abs() < 1e-2);
        // 0.5 amplitude => about -6 dBFS; bin 85 is the closer bin to 1000 Hz.
        assert!(peak_db > -8.0, "1 kHz peak energy too low: {peak_db} dBFS");
        assert!(peak_db < 0.5, "peak unexpectedly above full scale: {peak_db} dBFS");
        assert!(peak_db < 0.0, "half-scale sine must read below 0 dBFS: {peak_db}");

        // Energy is concentrated near 1 kHz; distant bins are far down.
        let strongest_far = snapshot
            .magnitudes_db
            .iter()
            .enumerate()
            .filter(|&(k, _)| {
                let f = snapshot.frequencies_hz[k];
                !(800.0..=1200.0).contains(&f)
            })
            .map(|(_, &db)| db)
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(strongest_far < peak_db - 40.0, "far-bin energy {strongest_far} dBFS vs peak {peak_db} dBFS");
        let strongest_far = strongest_far;
        assert!(snapshot.magnitudes_db.iter().all(|db| db.is_finite()));
        assert!(strongest_far > -240.0);
    }

    #[test]
    fn full_scale_sine_reads_near_zero_dbfs_and_scales_with_amplitude() {
        let sample_rate = 48_000;
        let size = 4096;
        // Bin 86 is exactly 1007.8125 Hz: an integer number of cycles per
        // window, so Hann scalloping does not attenuate the peak.
        let bin_hz = sample_rate as f32 / size as f32;
        for &(amplitude, expected_db) in &[(1.0_f32, 0.0_f32), (0.5, -6.0206), (0.25, -12.0412), (0.001, -60.0)] {
            let mut analyzer = SpectrumAnalyzer::new(sample_rate, size);
            let samples = sine_mono(86.0 * bin_hz, amplitude, sample_rate, size);
            analyzer.push_interleaved(&samples, 1);
            let snapshot = analyzer.latest().unwrap();
            let (index, _, db) = peak_bin(&snapshot);
            assert_eq!(index, 86);
            assert!((db - expected_db).abs() < 0.05, "amplitude {amplitude}: expected about {expected_db} dBFS, got {db}");
            // A periodic Hann window has a three-bin main lobe: for an exactly
            // bin-centred tone the two adjacent bins sit 6.02 dB below the peak.
            assert!((snapshot.magnitudes_db[85] - (db - 6.0206)).abs() < 0.03, "lower Hann neighbour: {}", snapshot.magnitudes_db[85]);
            assert!((snapshot.magnitudes_db[87] - (db - 6.0206)).abs() < 0.03, "upper Hann neighbour: {}", snapshot.magnitudes_db[87]);
            // Outside the main lobe the Hann response drops away steeply.
            for k in (0..=84).chain(88..size / 2) {
                assert!(snapshot.magnitudes_db[k] < db - 55.0, "amplitude {amplitude}: far bin {k} = {} dBFS vs peak {db}", snapshot.magnitudes_db[k]);
            }
        }
    }

    #[test]
    fn four_forty_hz_tone_at_44k1_peaks_near_440_hz() {
        let sample_rate = 44_100;
        let size = 4096;
        let mut analyzer = SpectrumAnalyzer::new(sample_rate, size);
        let samples = sine_mono(440.0, 0.8, sample_rate, size * 3);
        analyzer.push_interleaved(&samples, 1);
        let snapshot = analyzer.latest().expect("windows completed");
        assert_eq!(snapshot.sample_rate_hz, sample_rate);
        assert_eq!(snapshot.sequence, 5, "3 * 4096 frames with hop 2048 gives 5 windows");
        let bin_width = sample_rate as f64 / size as f64;
        let (index, freq, peak_db) = peak_bin(&snapshot);
        assert_eq!(index, 41, "440 Hz nearest bin at 44.1 kHz / 4096");
        assert!((freq - 440.0).abs() <= bin_width as f32, "peak frequency {freq} Hz");
        assert!((freq - 441.430_66).abs() < 1e-2, "peak frequency {freq} Hz");
        assert!(peak_db > -4.0, "440 Hz peak energy too low: {peak_db} dBFS");
        assert!(peak_db < 0.5);
        // 0.8 amplitude is -1.94 dBFS; off-centre scalloping loses a little.
        assert!((peak_db - (-1.9382)).abs() < 0.3, "unexpected 440 Hz level {peak_db}");
        // Frequencies increase linearly with bin index.
        for (k, &f) in snapshot.frequencies_hz.iter().enumerate() {
            let expected = k as f64 * bin_width;
            assert!((f as f64 - expected).abs() < 1e-2, "bin {k}: {f} vs {expected}");
        }
    }

    #[test]
    fn silence_reads_the_dbfs_floor_and_is_finite() {
        for &channels in &[1_usize, 2, 6] {
            let mut analyzer = SpectrumAnalyzer::new(48_000, 1024);
            let silence = vec![0.0_f32; 1024 * channels];
            analyzer.push_interleaved(&silence, channels);
            let snapshot = analyzer.latest().unwrap();
            assert_eq!(snapshot.sequence, 1);
            for &db in &snapshot.magnitudes_db {
                assert!(db.is_finite(), "non-finite silence bin {db}");
                assert!(db <= -239.0, "silence bin too loud: {db} dBFS");
                assert_eq!(db, -240.0);
            }
            // Negative zeros are silence too.
            let negative_zero = vec![-0.0_f32; 512 * channels];
            analyzer.push_interleaved(&negative_zero, channels);
            let snapshot = analyzer.latest().unwrap();
            assert!(snapshot.magnitudes_db.iter().all(|&db| db == -240.0));
        }
    }

    #[test]
    fn invalid_sizes_fall_back_to_2048_and_valid_sizes_are_kept() {
        for &(requested, expected) in &[
            (256_usize, 256_usize),
            (512, 512),
            (1024, 1024),
            (2048, 2048),
            (4096, 4096),
            (8192, 8192),
            (0, 2048),
            (1, 2048),
            (128, 2048),
            (1000, 2048),
            (2047, 2048),
            (3000, 2048),
            (16384, 2048),
            (usize::MAX, 2048),
        ] {
            let mut analyzer = SpectrumAnalyzer::new(48_000, requested);
            let size = expected;
            let samples = sine_mono(1000.0, 0.5, 48_000, size);
            analyzer.push_interleaved(&samples, 1);
            let snapshot = analyzer.latest().unwrap_or_else(|| panic!("size {requested} produced no snapshot"));
            assert_eq!(snapshot.fft_size, expected, "requested {requested}");
            assert_eq!(snapshot.bins, expected / 2);
            assert_eq!(snapshot.frequencies_hz.len(), expected / 2);
            assert_eq!(snapshot.magnitudes_db.len(), expected / 2);
            assert_eq!(snapshot.frequencies_hz[1], (48_000.0 / expected as f32), "bin 1 spacing for size {requested}");
            let (_, freq, peak_db) = peak_bin(&snapshot);
            let bin_width = 48_000.0 / expected as f32;
            assert!((freq - 1000.0).abs() <= bin_width + 1e-3, "size {expected}: peak at {freq} Hz");
            assert!(peak_db > -12.0 && peak_db < 1.0, "size {expected}: peak {peak_db} dBFS");
        }
    }

    #[test]
    fn zero_sample_rate_falls_back_and_frequencies_stay_finite() {
        let mut analyzer = SpectrumAnalyzer::new(0, 256);
        analyzer.push_interleaved(&sine_mono(1000.0, 0.5, 48_000, 256), 1);
        let snapshot = analyzer.latest().unwrap();
        assert_eq!(snapshot.sample_rate_hz, 48_000);
        assert!(snapshot.frequencies_hz.iter().all(|f| f.is_finite()));
        assert_eq!(snapshot.frequencies_hz[1], 48_000.0 / 256.0);
        assert!(snapshot.magnitudes_db.iter().all(|db| db.is_finite()));
        let (_, freq, _) = peak_bin(&snapshot);
        assert!((freq - 1000.0).abs() < 48_000.0 / 256.0);
    }

    #[test]
    fn hop_is_half_the_window_and_sequence_counts_windows() {
        let size = 1024;
        let hop = size / 2;
        let mut analyzer = SpectrumAnalyzer::new(48_000, size);
        let samples = sine_mono(3000.0, 0.5, 48_000, size * 4);

        // Incremental pushing across arbitrary chunk boundaries.
        analyzer.push_interleaved(&samples[..hop - 1], 1);
        assert!(analyzer.latest().is_none());
        analyzer.push_interleaved(&samples[hop - 1..hop], 1);
        assert!(analyzer.latest().is_none(), "a full window needs 1024 samples");
        analyzer.push_interleaved(&samples[hop..size], 1);
        let first = analyzer.latest().unwrap();
        assert_eq!(first.sequence, 1);
        let (_, freq, db) = peak_bin(&first);
        assert!((freq - 3000.0).abs() <= 48_000.0 / size as f32);
        assert!(db > -10.0);

        // One more hop completes the second, overlapping window.
        analyzer.push_interleaved(&samples[size..size + hop - 1], 1);
        assert_eq!(analyzer.latest().unwrap().sequence, 1);
        analyzer.push_interleaved(&samples[size + hop - 1..size + hop], 1);
        assert_eq!(analyzer.latest().unwrap().sequence, 2);

        // Compare against a second analyser fed in large stereo-free chunks.
        let mut reference = SpectrumAnalyzer::new(48_000, size);
        reference.push_interleaved(&samples[..size + hop], 1);
        let mut expected = reference.latest().unwrap();
        expected.sequence = 2;
        assert_eq!(analyzer.latest().unwrap(), expected, "chunking must not change snapshots");

        // 4 windows worth of samples: windows start at 0, 512, ..., 3072.
        analyzer.push_interleaved(&samples[size + hop..size * 4], 1);
        assert_eq!(analyzer.latest().unwrap().sequence, 7);
    }

    #[test]
    fn latest_returns_a_copy_and_reset_discards_state() {
        let size = 512;
        let mut analyzer = SpectrumAnalyzer::new(48_000, size);
        let tone = sine_mono(1500.0, 0.5, 48_000, size);
        analyzer.push_interleaved(&tone, 1);
        let mut snapshot = analyzer.latest().unwrap();
        assert_eq!(snapshot.sequence, 1);
        snapshot.magnitudes_db.fill(123.0);
        snapshot.sequence = 999;
        let fresh = analyzer.latest().unwrap();
        assert_eq!(fresh.sequence, 1);
        assert!(fresh.magnitudes_db.iter().all(|&db| db < 0.0));

        // Half a window is pending, then reset.
        analyzer.push_interleaved(&tone[..size / 2], 1);
        analyzer.reset();
        assert!(analyzer.latest().is_none());
        analyzer.push_interleaved(&tone[..size / 2], 1);
        assert!(analyzer.latest().is_none(), "reset must discard the pending half window");
        analyzer.push_interleaved(&tone[size / 2..], 1);
        let after_reset = analyzer.latest().unwrap();
        assert_eq!(after_reset.sequence, 1, "sequence restarts after reset");
        let (_, freq, db) = peak_bin(&after_reset);
        assert!((freq - 1500.0).abs() <= 48_000.0 / size as f32);
        assert!(db > -10.0);
    }

    #[test]
    fn stereo_is_averaged_to_mono_and_extra_channels_work() {
        let size = 1024;
        let mono = sine_mono(1000.0, 0.5, 48_000, size * 2);

        let mut mono_analyzer = SpectrumAnalyzer::new(48_000, size);
        mono_analyzer.push_interleaved(&mono, 1);
        let expected = mono_analyzer.latest().unwrap();

        // Identical left/right signal: mean equals the original mono signal.
        let stereo: Vec<f32> = mono.iter().flat_map(|&s| [s, s]).collect();
        let mut stereo_analyzer = SpectrumAnalyzer::new(48_000, size);
        stereo_analyzer.push_interleaved(&stereo, 2);
        let snapshot = stereo_analyzer.latest().unwrap();
        assert_eq!(snapshot.sequence, expected.sequence);
        for (a, b) in snapshot.magnitudes_db.iter().zip(expected.magnitudes_db.iter()) {
            assert!((a - b).abs() < 1e-3, "stereo {a} vs mono {b}");
        }

        // A tone only on the right of stereo is 6 dB below the mono tone.
        let right_only: Vec<f32> = mono.iter().flat_map(|&s| [0.0, s]).collect();
        let mut right_analyzer = SpectrumAnalyzer::new(48_000, size);
        right_analyzer.push_interleaved(&right_only, 2);
        let (index_right, _, db_right) = peak_bin(&right_analyzer.latest().unwrap());
        let (index_mono, _, db_mono) = peak_bin(&expected);
        assert_eq!(index_right, index_mono);
        assert!((db_mono - db_right - 6.0206).abs() < 1e-3, "mono {db_mono} dBFS, right-only {db_right} dBFS");

        // Four channels: mean of [s, 0, s, 0] is s/2 => -6 dB vs mono.
        let quad: Vec<f32> = mono.iter().flat_map(|&s| [s, 0.0, s, 0.0]).collect();
        let mut quad_analyzer = SpectrumAnalyzer::new(48_000, size);
        quad_analyzer.push_interleaved(&quad, 4);
        let (index_quad, _, db_quad) = peak_bin(&quad_analyzer.latest().unwrap());
        assert_eq!(index_quad, index_mono);
        assert!((db_mono - db_quad - 6.0206).abs() < 1e-3);

        // DC is not doubled: a constant 0.25 mono reads -12.04 dBFS at bin 0.
        let dc = vec![0.25_f32; size];
        let mut dc_analyzer = SpectrumAnalyzer::new(48_000, size);
        dc_analyzer.push_interleaved(&dc, 1);
        let snapshot = dc_analyzer.latest().unwrap();
        assert!((snapshot.magnitudes_db[0] - (-12.0412)).abs() < 0.01, "DC bin: {}", snapshot.magnitudes_db[0]);
        // Hann windows spread a DC input over bin 0 and the first side lobe
        // bin (bin 1 carries the same single-sided amplitude); all higher
        // bins are numerical noise near the floor.
        assert!((snapshot.magnitudes_db[1] - snapshot.magnitudes_db[0]).abs() < 0.01);
        assert!(snapshot.magnitudes_db[2..].iter().all(|&db| db < -100.0), "far DC leakage bin too high");
    }

    #[test]
    fn edge_inputs_are_handled_without_panic_or_nan() {
        let size = 256;
        let mut analyzer = SpectrumAnalyzer::new(48_000, size);

        // No channels or empty input: nothing happens.
        analyzer.push_interleaved(&[0.5_f32; 32], 0);
        analyzer.push_interleaved(&[], 2);
        assert!(analyzer.latest().is_none());

        // A trailing partial frame is ignored.
        let mut partial: Vec<f32> = sine_mono(2000.0, 0.5, 48_000, size - 1).iter().flat_map(|&s| [s, s]).collect();
        partial.extend_from_slice(&[0.9, 0.9, 0.9]); // one complete extra frame + one stray sample
        analyzer.push_interleaved(&partial, 2);
        assert_eq!(analyzer.latest().unwrap().sequence, 1);

        // NaN / infinity samples are treated as silence, other channel kept.
        let mut analyzer = SpectrumAnalyzer::new(48_000, size);
        let mut dirty = vec![0.0_f32; size * 2];
        for (i, frame) in dirty.chunks_exact_mut(2).enumerate() {
            frame[0] = f32::NAN;
            frame[1] = if i == 10 { f32::INFINITY } else { 0.25 * (i as f32 * 0.05).sin() };
        }
        analyzer.push_interleaved(&dirty, 2);
        let snapshot = analyzer.latest().unwrap();
        assert!(snapshot.magnitudes_db.iter().all(|db| db.is_finite()), "non-finite dB in snapshot");
        assert!(snapshot.magnitudes_db.iter().all(|&db| db >= -240.0 && db <= 240.0));
        assert!(snapshot.magnitudes_db.iter().any(|&db| db > -60.0), "finite samples should still contribute");

        // Extremely large finite inputs saturate the f32 FFT; output stays finite.
        let huge = vec![3.0e38_f32; size * 2];
        analyzer.push_interleaved(&huge, 2);
        let snapshot = analyzer.latest().unwrap();
        assert!(snapshot.magnitudes_db.iter().all(|db| db.is_finite()), "overflow produced non-finite dB");
        // 256 stereo frames complete one window, then bounce at the 128-sample
        // hop boundary to complete two more inside the same push.
        assert_eq!(snapshot.sequence, 3);
    }

    #[test]
    fn snapshot_serializes_in_camel_case() {
        let mut analyzer = SpectrumAnalyzer::new(48_000, 256);
        analyzer.push_interleaved(&sine_mono(1000.0, 0.5, 48_000, 256), 1);
        let snapshot = analyzer.latest().unwrap();
        let value = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(value["sampleRateHz"], serde_json::json!(48_000));
        assert_eq!(value["fftSize"], serde_json::json!(256));
        assert_eq!(value["bins"], serde_json::json!(128));
        assert_eq!(value["sequence"], serde_json::json!(1));
        assert_eq!(value["frequenciesHz"].as_array().unwrap().len(), 128);
        assert_eq!(value["magnitudesDb"].as_array().unwrap().len(), 128);
        assert_eq!(value.as_object().unwrap().len(), 6);
        let round: SpectrumSnapshot = serde_json::from_value(value).unwrap();
        assert_eq!(round, snapshot);
    }
}
