//! 10-band peaking equalizer.
//!
//! Each band is a Robert Bristow-Johnson ("Audio EQ Cookbook") peaking-EQ
//! biquad with `Q = 1.4`, implemented in transposed direct-form II with `f64`
//! coefficients and state for numerical stability. Bands are processed as a
//! cascade and every channel owns an independent set of filter states.

/// Nominal centre frequencies (Hz) of the ten equalizer bands.
pub const EQ_FREQUENCIES_HZ: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

const BAND_COUNT: usize = EQ_FREQUENCIES_HZ.len();
/// Bands are one octave apart; Q = 1.4 gives a gentle, approximately
/// one-octave-wide bell with little ripple when neighbouring bands interact.
const EQ_Q: f64 = 1.4;
/// Maximum magnitude of any band gain or of the preamp, in dB.
const MAX_GAIN_DB: f64 = 24.0;
/// Highest usable band frequency as a fraction of the sample rate. The
/// Nyquist frequency is `0.5 * sample_rate`; staying at `0.49` keeps `w0`
/// safely below pi so the RBJ design remains well-conditioned.
const NYQUIST_GUARD_RATIO: f64 = 0.49;
/// Number of channels with independent filter state. Extra channels in a
/// multichannel buffer are passed through untouched.
const MAX_EQ_CHANNELS: usize = 32;

/// Normalised biquad coefficients (already divided by `a0`).
#[derive(Clone, Copy, Debug, Default)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

/// Direct-form II transposed state for one biquad.
#[derive(Clone, Copy, Debug, Default)]
struct BiquadState {
    s1: f64,
    s2: f64,
}

impl BiquadCoeffs {
    /// RBJ peaking-EQ coefficients. `freq_hz` must already be clamped below
    /// Nyquist; `gain_db` is the gain at `freq_hz`.
    fn peaking(sample_rate_hz: f64, freq_hz: f64, q: f64, gain_db: f64) -> Self {
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * freq_hz / sample_rate_hz;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        let inv_a0 = 1.0 / a0;
        Self {
            b0: (1.0 + alpha * a) * inv_a0,
            b1: (-2.0 * cos_w0) * inv_a0,
            b2: (1.0 - alpha * a) * inv_a0,
            a1: (-2.0 * cos_w0) * inv_a0,
            a2: (1.0 - alpha / a) * inv_a0,
        }
    }

    /// Transposed direct-form II difference equation.
    #[inline]
    fn process(&self, state: &mut BiquadState, x: f64) -> f64 {
        let y = self.b0 * x + state.s1;
        state.s1 = self.b1 * x - self.a1 * y + state.s2;
        state.s2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Clamp a dB value to the supported range; non-finite values are ignored
/// (treated as 0 dB). Negative zero is normalised to zero.
#[inline]
fn sanitize_db(db: f32) -> f64 {
    if db.is_finite() {
        (db as f64).clamp(-MAX_GAIN_DB, MAX_GAIN_DB)
    } else {
        0.0
    }
}

/// Real-time 10-band graphic equalizer with a preamp and hard bypass.
///
/// `new` performs every allocation; thereafter both `set_gains_db` and the
/// processing methods are allocation-free and lock-free. The filter is stable
/// for all gains in `[-24, +24]` dB.
pub struct TenBandEq {
    sample_rate_hz: u32,
    coeffs: [BiquadCoeffs; BAND_COUNT],
    active: [bool; BAND_COUNT],
    states: [[BiquadState; BAND_COUNT]; MAX_EQ_CHANNELS],
    preamp_linear: f64,
    bypassed: bool,
}

impl TenBandEq {
    /// Create a flat (all gains 0 dB, preamp 0 dB, not bypassed) equalizer.
    ///
    /// A `sample_rate_hz` of zero is treated as 1 Hz so coefficient design
    /// can never divide by zero.
    pub fn new(sample_rate_hz: u32) -> Self {
        Self {
            sample_rate_hz: sample_rate_hz.max(1),
            coeffs: [BiquadCoeffs::default(); BAND_COUNT],
            active: [false; BAND_COUNT],
            states: [[BiquadState::default(); BAND_COUNT]; MAX_EQ_CHANNELS],
            preamp_linear: 1.0,
            bypassed: false,
        }
    }

    /// Update all ten band gains (dB, aligned with [`EQ_FREQUENCIES_HZ`]) and
    /// the preamp gain (dB).
    ///
    /// Gains are clamped to `[-24, +24]` dB; NaN or infinite values are
    /// ignored (treated as 0 dB). Bands whose gain is 0 dB are skipped
    /// entirely and have their state cleared, so an all-zero, zero-preamp EQ
    /// is an exact identity. Band frequencies above `0.49 * sample_rate` are
    /// clamped to that limit, keeping every bell below Nyquist even at low
    /// sample rates.
    pub fn set_gains_db(&mut self, gains_db: [f32; 10], preamp_db: f32) {
        let fs = self.sample_rate_hz as f64;
        let max_hz = fs * NYQUIST_GUARD_RATIO;
        for (band, &gain_db) in gains_db.iter().enumerate() {
            let gain = sanitize_db(gain_db);
            if gain == 0.0 {
                self.active[band] = false;
                self.coeffs[band] = BiquadCoeffs::default();
                for channel_states in &mut self.states {
                    channel_states[band] = BiquadState::default();
                }
            } else {
                let f0 = (EQ_FREQUENCIES_HZ[band] as f64).min(max_hz);
                self.coeffs[band] = BiquadCoeffs::peaking(fs, f0, EQ_Q, gain);
                self.active[band] = true;
            }
        }
        self.preamp_linear = 10f64.powf(sanitize_db(preamp_db) / 20.0);
    }

    /// Enable or disable hard bypass. While bypassed the input is returned
    /// bit-for-bit unchanged and the filter state is not advanced.
    pub fn set_bypassed(&mut self, bypassed: bool) {
        self.bypassed = bypassed;
    }

    /// Clear every channel's filter state without altering gains, preamp or
    /// bypass.
    pub fn reset(&mut self) {
        for channel_states in &mut self.states {
            for state in channel_states {
                *state = BiquadState::default();
            }
        }
    }

    #[inline]
    fn has_active_processing(&self) -> bool {
        self.preamp_linear != 1.0 || self.active.iter().any(|&active| active)
    }

    /// Process one sample of one channel through the full cascade.
    #[inline]
    fn process_channel(&mut self, channel: usize, sample: f32) -> f32 {
        let Self {
            coeffs,
            active,
            states,
            preamp_linear,
            ..
        } = self;
        let state = &mut states[channel];
        let mut y = sample as f64;
        for band in 0..BAND_COUNT {
            if active[band] {
                y = coeffs[band].process(&mut state[band], y);
            }
        }
        (y * *preamp_linear) as f32
    }

    /// Process interleaved frames in place (`channels` samples per frame).
    ///
    /// Each of the first [`MAX_EQ_CHANNELS`] channels is filtered
    /// independently. Any remaining trailing samples (a partial frame) and
    /// channels beyond that limit are left untouched. Bypassed or flat
    /// (all gains and preamp at 0 dB) configurations return the input
    /// bit-for-bit unchanged. No allocation occurs.
    pub fn process_interleaved(&mut self, samples: &mut [f32], channels: usize) {
        if self.bypassed || channels == 0 || !self.has_active_processing() {
            return;
        }
        let usable_channels = channels.min(MAX_EQ_CHANNELS);
        for frame in samples.chunks_exact_mut(channels) {
            for (channel, sample) in frame.iter_mut().take(usable_channels).enumerate() {
                *sample = self.process_channel(channel, *sample);
            }
        }
    }

    /// Process one stereo frame (left on channel 0, right on channel 1).
    ///
    /// Bypassed or flat configurations return the inputs bit-for-bit.
    #[inline]
    pub fn process_stereo(&mut self, left: f32, right: f32) -> (f32, f32) {
        if self.bypassed || !self.has_active_processing() {
            return (left, right);
        }
        let out_left = self.process_channel(0, left);
        let out_right = self.process_channel(1, right);
        (out_left, out_right)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;

    fn sine(freq: f32, amplitude: f32, sample_rate: u32, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| {
                let phase =
                    2.0 * std::f32::consts::PI * freq * i as f32 / sample_rate as f32;
                amplitude * phase.sin()
            })
            .collect()
    }

    fn rms(samples: &[f32]) -> f64 {
        let sum: f64 = samples.iter().map(|&x| (x as f64) * (x as f64)).sum();
        (sum / samples.len().max(1) as f64).sqrt()
    }

    /// Measure steady-state gain in dB for a tone after a 1 s settling skip.
    fn measured_gain_db(freq: f32, gains_db: [f32; 10], preamp_db: f32, sample_rate: u32) -> f64 {
        let frames = sample_rate as usize * 2;
        let input = sine(freq, 0.1, sample_rate, frames);
        let mut eq = TenBandEq::new(sample_rate);
        eq.set_gains_db(gains_db, preamp_db);
        let mut output = input.clone();
        eq.process_interleaved(&mut output, 1);
        let skip = frames / 2;
        20.0 * (rms(&output[skip..]) / rms(&input[skip..])).log10()
    }

    fn bits(samples: &[f32]) -> Vec<u32> {
        samples.iter().map(|x| x.to_bits()).collect()
    }

    fn pseudo_random(len: usize) -> Vec<f32> {
        let mut state = 0x1234_5678u32;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((state >> 8) as f32 / 8_388_608.0) - 1.0
            })
            .collect()
    }

    #[test]
    fn frequencies_and_q_match_contract() {
        assert_eq!(
            EQ_FREQUENCIES_HZ,
            [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0]
        );
        assert_eq!(EQ_Q, 1.4);
        assert_eq!(BAND_COUNT, 10);
    }

    #[test]
    fn zero_gain_zero_preamp_is_bit_exact_identity() {
        let mut eq = TenBandEq::new(SR);
        eq.set_gains_db([0.0; 10], 0.0);
        let mut samples = pseudo_random(514);
        samples.extend_from_slice(&[-0.0, 0.0, f32::MIN_POSITIVE, 1e-40, 1.0, -1.0, 0.5, -0.25]);
        let original = bits(&samples);
        eq.process_interleaved(&mut samples, 2);
        assert_eq!(bits(&samples), original);

        // The scalar stereo path takes the same exact fast path.
        for &(l, r) in &[(0.123_f32, -0.987_f32), (-0.0, 0.0), (1.0, -1.0)] {
            let (ol, or) = eq.process_stereo(l, r);
            assert_eq!(ol.to_bits(), l.to_bits());
            assert_eq!(or.to_bits(), r.to_bits());
        }
    }

    #[test]
    fn bypass_is_bit_exact_and_does_not_advance_state() {
        let gains = [9.0, -9.0, 6.0, -6.0, 3.0, 12.0, -12.0, 8.0, -8.0, 10.0];
        let mut eq = TenBandEq::new(SR);
        eq.set_gains_db(gains, 4.0);

        // Let the filter state become non-trivial, then bypass.
        let pre = pseudo_random(400);
        let mut warmup = pre.clone();
        eq.process_interleaved(&mut warmup, 2);
        eq.set_bypassed(true);

        let mut samples = pseudo_random(2048);
        samples.extend_from_slice(&[-0.0, 0.0, 0.0, -0.0]);
        let original = bits(&samples);
        eq.process_interleaved(&mut samples, 2);
        assert_eq!(bits(&samples), original, "bypassed stereo buffer changed");
        let (ol, or) = eq.process_stereo(0.75, -0.5);
        assert_eq!(ol.to_bits(), 0.75_f32.to_bits());
        assert_eq!(or.to_bits(), (-0.5_f32).to_bits());

        // State was frozen during bypass: a reference EQ that processed the
        // same warmup but no bypassed audio must continue identically.
        let mut reference = TenBandEq::new(SR);
        reference.set_gains_db(gains, 4.0);
        let mut ref_warmup = pre;
        reference.process_interleaved(&mut ref_warmup, 2);

        eq.set_bypassed(false);
        let mut a = pseudo_random(600);
        let mut b = a.clone();
        eq.process_interleaved(&mut a, 2);
        reference.process_interleaved(&mut b, 2);
        assert_eq!(bits(&a), bits(&b));
        assert_ne!(bits(&a), bits(&pseudo_random(600)), "filter should be active");
    }

    #[test]
    fn boosting_1000_hz_raises_1k_far_more_than_100_hz() {
        let mut gains = [0.0; 10];
        gains[5] = 12.0;
        let at_1k = measured_gain_db(1000.0, gains, 0.0, SR);
        let at_100 = measured_gain_db(100.0, gains, 0.0, SR);
        assert!((at_1k - 12.0).abs() < 0.5, "1 kHz boost measured {at_1k} dB");
        assert!(at_100.abs() < 0.2, "100 Hz should stay near unity, got {at_100} dB");
        assert!(at_1k - at_100 > 10.0);

        // Neighbouring 500 Hz and 2000 Hz tones are raised less than 1 kHz.
        let at_500 = measured_gain_db(500.0, gains, 0.0, SR);
        let at_2k = measured_gain_db(2000.0, gains, 0.0, SR);
        assert!(at_500 > 2.0 && at_500 < at_1k - 3.0, "500 Hz boost {at_500} dB");
        assert!(at_2k > 2.0 && at_2k < at_1k - 3.0, "2 kHz boost {at_2k} dB");
    }

    #[test]
    fn cutting_1000_hz_lowers_the_1k_tone() {
        let mut gains = [0.0; 10];
        gains[5] = -12.0;
        let at_1k = measured_gain_db(1000.0, gains, 0.0, SR);
        let at_100 = measured_gain_db(100.0, gains, 0.0, SR);
        assert!((at_1k + 12.0).abs() < 0.5, "1 kHz cut measured {at_1k} dB");
        assert!(at_1k < -10.0);
        assert!(at_100.abs() < 0.2, "100 Hz should stay near unity, got {at_100} dB");
    }

    #[test]
    fn low_and_high_bands_affect_their_tones() {
        // 31 Hz band boosts the 31 Hz tone and leaves 16 kHz essentially alone.
        let mut low_gain = [0.0; 10];
        low_gain[0] = 12.0;
        let low_tone = measured_gain_db(31.0, low_gain, 0.0, SR);
        let high_tone_under_low_boost = measured_gain_db(16000.0, low_gain, 0.0, SR);
        assert!((low_tone - 12.0).abs() < 0.6, "31 Hz band at 31 Hz: {low_tone} dB");
        assert!(high_tone_under_low_boost.abs() < 0.2, "16 kHz leaked: {high_tone_under_low_boost} dB");

        // 16 kHz band boosts the 16 kHz tone and leaves 31 Hz essentially alone.
        let mut high_gain = [0.0; 10];
        high_gain[9] = 12.0;
        let high_tone = measured_gain_db(16000.0, high_gain, 0.0, SR);
        let low_tone_under_high_boost = measured_gain_db(31.0, high_gain, 0.0, SR);
        assert!((high_tone - 12.0).abs() < 0.6, "16 kHz band at 16 kHz: {high_tone} dB");
        assert!(low_tone_under_high_boost.abs() < 0.2, "31 Hz leaked: {low_tone_under_high_boost} dB");
    }

    #[test]
    fn preamp_scales_output_and_is_clamped() {
        let input = sine(1000.0, 0.25, SR, 512);

        for &preamp_db in &[-6.0_f32, 6.0, -12.0, 3.5, 0.0] {
            let mut eq = TenBandEq::new(SR);
            eq.set_gains_db([0.0; 10], preamp_db);
            let mut output = input.clone();
            eq.process_interleaved(&mut output, 1);
            let expected = 10f64.powf(preamp_db as f64 / 20.0) as f32;
            for (i, (&x, &y)) in input.iter().zip(output.iter()).enumerate() {
                let diff = (y - x * expected).abs();
                assert!(diff <= 2e-7, "preamp {preamp_db} dB sample {i}: got {y}, expected {}", x * expected);
            }
        }

        // Preamp also scales when bands are active (before/after placement is
        // linear so the result equals scaling a zero-preamp render).
        let gains = [0.0, 0.0, 0.0, 0.0, 0.0, 6.0, 0.0, 0.0, 0.0, 0.0];
        let mut flat_preamp = TenBandEq::new(SR);
        flat_preamp.set_gains_db(gains, 0.0);
        let mut a = input.clone();
        flat_preamp.process_interleaved(&mut a, 1);
        let mut boosted = TenBandEq::new(SR);
        boosted.set_gains_db(gains, -6.0);
        let mut b = input.clone();
        boosted.process_interleaved(&mut b, 1);
        let factor = 10f64.powf(-6.0 / 20.0);
        for (&x, &y) in a.iter().zip(b.iter()) {
            assert!((y as f64 - x as f64 * factor).abs() <= 1e-5);
        }

        // +100 dB is clamped to +24 dB; NaN / infinity are ignored.
        for &(preamp_db, expected_db) in &[(100.0_f32, 24.0), (-100.0, -24.0), (f32::NAN, 0.0), (f32::INFINITY, 0.0)] {
            let mut eq = TenBandEq::new(SR);
            eq.set_gains_db([0.0; 10], preamp_db);
            let mut output = vec![1.0_f32; 4];
            eq.process_interleaved(&mut output, 1);
            let expected = 10f64.powf(expected_db / 20.0) as f32;
            for &y in &output {
                assert!((y - expected).abs() < expected * 1e-5, "preamp {preamp_db}: {y} vs {expected}");
            }
        }
    }

    #[test]
    fn gains_are_clamped_and_non_finite_gains_ignored() {
        let input = sine(1000.0, 0.1, SR, 4096);
        let mut reference = TenBandEq::new(SR);
        reference.set_gains_db([24.0; 10], 0.0);
        let mut a = input.clone();
        reference.process_interleaved(&mut a, 1);

        let mut clamped = TenBandEq::new(SR);
        clamped.set_gains_db([100.0; 10], 0.0);
        let mut b = input.clone();
        clamped.process_interleaved(&mut b, 1);
        assert_eq!(bits(&a), bits(&b));

        let mut ignored = TenBandEq::new(SR);
        ignored.set_gains_db([f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.0, f32::NAN, f32::NAN, f32::INFINITY, f32::NAN, -0.0, f32::NAN], 0.0);
        let mut c = input.clone();
        ignored.process_interleaved(&mut c, 1);
        assert_eq!(bits(&c), bits(&input));
    }

    #[test]
    fn extreme_gains_and_impulses_stay_stable_and_finite() {
        for &(gain, preamp) in &[
            (24.0_f32, 24.0_f32),
            (24.0, 0.0),
            (24.0, -24.0),
            (-24.0, 24.0),
            (-24.0, -24.0),
            (12.0, 6.0),
            (0.0001, 0.0),
            (-0.0001, 0.0),
        ] {
            let mut eq = TenBandEq::new(SR);
            eq.set_gains_db([gain; 10], preamp);
            let mut impulse = vec![0.0_f32; 48_000 * 2];
            impulse[0] = 1.0;
            eq.process_interleaved(&mut impulse, 1);
            assert!(impulse.iter().all(|x| x.is_finite()), "non-finite impulse response for gain {gain}, preamp {preamp}");
            // Peaking filters have finite decay: the tail after 1 s must be tiny.
            let tail_peak = impulse[48_000..].iter().fold(0.0_f32, |m, &x| m.max(x.abs()));
            assert!(tail_peak < 1e-6, "tail did not decay: {tail_peak} for gain {gain}, preamp {preamp}");

            // Full-scale square wave + impulses drive every band at once.
            let mut stress: Vec<f32> = (0..24_000)
                .map(|i| if (i / 7) % 2 == 0 { 1.0 } else { -1.0 })
                .collect();
            for slot in stress.iter_mut().step_by(997) {
                *slot = 1.0;
            }
            eq.reset();
            eq.process_interleaved(&mut stress, 1);
            assert!(stress.iter().all(|x| x.is_finite()), "non-finite stress output for gain {gain}, preamp {preamp}");
        }
    }

    #[test]
    fn low_sample_rates_clamp_bands_below_nyquist() {
        for &sample_rate in &[1_u32, 8_000, 16_000, 22_050, 32_000, 44_100, 96_000] {
            let mut eq = TenBandEq::new(sample_rate);
            eq.set_gains_db([12.0; 10], 3.0);
            let sample_count = (sample_rate as usize).clamp(64, 8192);
            let mut impulse = vec![0.0_f32; sample_count];
            impulse[0] = 1.0;
            eq.process_interleaved(&mut impulse, 1);
            assert!(impulse.iter().all(|x| x.is_finite()), "sample rate {sample_rate} produced non-finite output");
            // Every coefficient set itself must also be finite.
            for band in 0..BAND_COUNT {
                let c = eq.coeffs[band];
                assert!([c.b0, c.b1, c.b2, c.a1, c.a2].iter().all(|v| v.is_finite()), "non-finite coefficients at {sample_rate} Hz band {band}");
                assert!(eq.active[band]);
            }
        }

        // At 32 kHz the 16 kHz band would sit exactly at Nyquist; it is moved
        // below it and still boosts a tone at the clamped frequency.
        let gains = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 12.0];
        let clamped_hz = (32_000.0_f64 * NYQUIST_GUARD_RATIO) as f32;
        let gain = measured_gain_db(clamped_hz, gains, 0.0, 32_000);
        assert!((gain - 12.0).abs() < 1.0, "clamped 16 kHz band measured {gain} dB at {clamped_hz} Hz");
        // Zero sample rate is accepted and never yields NaN.
        let mut eq = TenBandEq::new(0);
        eq.set_gains_db([6.0; 10], 3.0);
        let mut zeros = vec![0.0_f32; 32];
        eq.process_interleaved(&mut zeros, 1);
        assert!(zeros.iter().all(|x| x.is_finite() && *x == 0.0));
    }

    #[test]
    fn channels_are_processed_independently_and_consistent_with_mono() {
        let gains = [3.0, -3.0, 6.0, -6.0, 9.0, -9.0, 12.0, -12.0, 4.0, -4.0];
        let left_src = pseudo_random(1024);
        let right_src = pseudo_random(1536);
        let stereo: Vec<f32> = left_src.iter().zip(right_src.iter()).flat_map(|(&l, &r)| [l, r]).collect();

        let mut interleaved = TenBandEq::new(SR);
        interleaved.set_gains_db(gains, 2.0);
        let mut stereo_buf = stereo.clone();
        interleaved.process_interleaved(&mut stereo_buf, 2);

        let mut mono_left_eq = TenBandEq::new(SR);
        mono_left_eq.set_gains_db(gains, 2.0);
        let mut left_out = left_src.clone();
        mono_left_eq.process_interleaved(&mut left_out, 1);

        let mut mono_right_eq = TenBandEq::new(SR);
        mono_right_eq.set_gains_db(gains, 2.0);
        let mut right_out = right_src.clone();
        mono_right_eq.process_interleaved(&mut right_out, 1);

        let mut scalar_eq = TenBandEq::new(SR);
        scalar_eq.set_gains_db(gains, 2.0);
        let mut scalar_out = Vec::with_capacity(stereo.len());
        for (&l, &r) in left_src.iter().zip(right_src.iter()) {
            let (ol, or) = scalar_eq.process_stereo(l, r);
            scalar_out.push(ol);
            scalar_out.push(or);
        }
        assert_eq!(bits(&stereo_buf), bits(&scalar_out), "process_stereo disagrees with interleaved");
        for i in 0..left_src.len() {
            assert_eq!(stereo_buf[2 * i].to_bits(), left_out[i].to_bits(), "left channel leaked at {i}");
            let r = right_out[i];
            assert_eq!(stereo_buf[2 * i + 1].to_bits(), r.to_bits(), "right channel leaked at {i}");
        }

        // A trailing partial frame is left untouched.
        let mut partial_eq = TenBandEq::new(SR);
        partial_eq.set_gains_db(gains, 2.0);
        let mut partial = stereo.clone();
        let tail_len = partial.len();
        partial.extend_from_slice(&[0.77, -0.33, 0.11]);
        partial_eq.process_interleaved(&mut partial, 2);
        // The first two appended samples form one complete frame and are
        // processed like any other; only the final 0.11 is a trailing sample.
        let mut complete_eq = TenBandEq::new(SR);
        complete_eq.set_gains_db(gains, 2.0);
        let mut complete = stereo.clone();
        complete.extend_from_slice(&[0.77, -0.33]);
        complete_eq.process_interleaved(&mut complete, 2);
        assert_eq!(bits(&partial[..tail_len + 2]), bits(&complete));
        assert_eq!(bits(&partial[..tail_len]), bits(&stereo_buf));
        assert_ne!(partial[tail_len].to_bits(), 0.77_f32.to_bits(), "complete appended frame should be filtered");
        assert_eq!(partial[tail_len + 2].to_bits(), 0.11_f32.to_bits());
    }

    #[test]
    fn reset_restores_initial_state_and_keeps_configuration() {
        let gains = [0.0, 0.0, 0.0, 4.0, 0.0, 8.0, 0.0, 0.0, 0.0, 0.0];
        let mut eq_a = TenBandEq::new(SR);
        eq_a.set_gains_db(gains, 1.5);
        let mut eq_b = TenBandEq::new(SR);
        eq_b.set_gains_db(gains, 1.5);

        let mut warmup = pseudo_random(1000);
        eq_a.process_interleaved(&mut warmup, 2);
        eq_a.reset();

        let mut a = pseudo_random(800);
        let mut b = a.clone();
        eq_a.process_interleaved(&mut a, 2);
        eq_b.process_interleaved(&mut b, 2);
        assert_eq!(bits(&a), bits(&b));
        // Configuration survived the reset.
        assert_ne!(bits(&a), bits(&pseudo_random(800)));
    }

    #[test]
    fn silence_stays_exact_zero_even_with_extreme_boost() {
        let mut eq = TenBandEq::new(SR);
        eq.set_gains_db([24.0; 10], 24.0);
        let mut zeros = vec![0.0_f32; 2048];
        eq.process_interleaved(&mut zeros, 2);
        assert!(zeros.iter().all(|&x| x == 0.0));
        let (l, r) = eq.process_stereo(0.0, -0.0);
        assert_eq!(l, 0.0);
        assert_eq!(r, 0.0);
    }
}
