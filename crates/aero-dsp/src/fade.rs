//! Fade envelope curves.
//!
//! [`fade_gains`] maps normalised fade progress to a pair of gains
//! `(outgoing, incoming)`, suitable for crossfades and for fading a single
//! stream against or from silence.

use serde::{Deserialize, Serialize};

/// Shape of a fade envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FadeCurve {
    /// Straight-line gains: `outgoing = 1 - p`, `incoming = p`. Constant
    /// amplitude, so two correlated signals crossfade without a dip, while
    /// uncorrelated signals dip by about 3 dB at the midpoint.
    Linear,
    /// Quarter-wave cosine/sine gains: `outgoing = cos(p * pi/2)`,
    /// `incoming = sin(p * pi/2)`. Constant power for uncorrelated material;
    /// also the natural curve when fading against silence (no mid-fade bump
    /// in perceived loudness).
    EqualPower,
    /// Smoothstep (`3p^2 - 2p^3`) gain for the incoming signal and its
    /// complement for the outgoing signal. Zero slope at both ends gives a
    /// gentle, click-free start and finish.
    SCurve,
}

/// Compute `(outgoing_gain, incoming_gain)` for fade progress `progress`.
///
/// `progress` is clamped to `0.0..=1.0`; NaN is treated as `0.0`. The
/// endpoints are exact for every curve: `progress <= 0` gives `(1.0, 0.0)` and
/// `progress >= 1` gives `(0.0, 1.0)`. Both gains are continuous and monotone
/// in `progress` (non-increasing outgoing, non-decreasing incoming).
#[inline]
pub fn fade_gains(progress: f32, curve: FadeCurve) -> (f32, f32) {
    let p = if progress.is_nan() {
        0.0
    } else {
        progress.clamp(0.0, 1.0) as f64
    };
    // Exact endpoints avoid the ~6e-17 residue of cos(pi/2) and guarantee a
    // hard, glitch-free start and finish.
    if p <= 0.0 {
        return (1.0, 0.0);
    }
    if p >= 1.0 {
        return (0.0, 1.0);
    }
    match curve {
        FadeCurve::Linear => ((1.0 - p) as f32, p as f32),
        FadeCurve::EqualPower => {
            let angle = p * std::f64::consts::FRAC_PI_2;
            (angle.cos() as f32, angle.sin() as f32)
        }
        FadeCurve::SCurve => {
            let s = p * p * (3.0 - 2.0 * p);
            ((1.0 - s) as f32, s as f32)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_CURVES: [FadeCurve; 3] = [FadeCurve::Linear, FadeCurve::EqualPower, FadeCurve::SCurve];

    #[test]
    fn endpoints_are_exact_for_every_curve() {
        for curve in ALL_CURVES {
            let start = fade_gains(0.0, curve);
            assert_eq!(start, (1.0, 0.0), "{curve:?} at 0");
            assert_eq!(start.0.to_bits(), 1.0_f32.to_bits());
            assert_eq!(start.1.to_bits(), 0.0_f32.to_bits());
            let end = fade_gains(1.0, curve);
            assert_eq!(end, (0.0, 1.0), "{curve:?} at 1");
            assert_eq!(end.0.to_bits(), 0.0_f32.to_bits());
            assert_eq!(end.1.to_bits(), 1.0_f32.to_bits());
        }
    }

    #[test]
    fn progress_is_clamped_and_nan_is_safe() {
        for curve in ALL_CURVES {
            for &below in &[-0.001_f32, -1.0, -1e30, f32::NEG_INFINITY] {
                assert_eq!(fade_gains(below, curve), (1.0, 0.0), "{curve:?} at {below}");
            }
            for &above in &[1.0001_f32, 2.0, 1e30, f32::INFINITY] {
                assert_eq!(fade_gains(above, curve), (0.0, 1.0), "{curve:?} at {above}");
            }
            assert_eq!(fade_gains(f32::NAN, curve), (1.0, 0.0), "{curve:?} at NaN");
        }
    }

    #[test]
    fn midpoints_match_curve_definitions() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let cases = [
            (FadeCurve::Linear, 0.5_f32, 0.5_f32),
            (FadeCurve::EqualPower, half, half),
            (FadeCurve::SCurve, 0.5, 0.5),
        ];
        for (curve, expected_out, expected_in) in cases {
            let (out, inc) = fade_gains(0.5, curve);
            assert!((out - expected_out).abs() < 1e-6, "{curve:?} outgoing {out} vs {expected_out}");
            assert!((inc - expected_in).abs() < 1e-6, "{curve:?} incoming {inc} vs {expected_in}");
            assert!((out - inc).abs() < 1e-6, "{curve:?} midpoint should be symmetric");
        }
        // Equal-power midpoint is 1/sqrt(2), i.e. about -3.01 dB.
        let (out, inc) = fade_gains(0.5, FadeCurve::EqualPower);
        assert!((out * out + inc * inc - 1.0).abs() < 1e-6);
        assert!((20.0 * out.log10() + 3.0103).abs() < 1e-3);
    }

    #[test]
    fn quarter_points_distinguish_the_curves() {
        // Linear at p = 0.25: (0.75, 0.25).
        let (o, i) = fade_gains(0.25, FadeCurve::Linear);
        assert!((o - 0.75).abs() < 1e-6 && (i - 0.25).abs() < 1e-6);
        // Equal power at p = 0.25: cos(pi/8), sin(pi/8).
        let (o, i) = fade_gains(0.25, FadeCurve::EqualPower);
        assert!((o - 0.923_879_5).abs() < 1e-6, "out {o}");
        assert!((i - 0.382_683_43).abs() < 1e-6, "in {i}");
        // Smoothstep(0.25) = 0.0625 * 2.5 = 0.15625.
        let (o, i) = fade_gains(0.25, FadeCurve::SCurve);
        assert!((o - 0.843_75).abs() < 1e-6, "out {o}");
        assert!((i - 0.156_25).abs() < 1e-6, "in {i}");
        // S-curve is flatter than linear near both ends and steeper in the middle.
        assert!(fade_gains(0.1, FadeCurve::SCurve).1 < fade_gains(0.1, FadeCurve::Linear).1);
        assert!(fade_gains(0.9, FadeCurve::SCurve).0 < fade_gains(0.9, FadeCurve::Linear).0);
        assert!(fade_gains(0.25, FadeCurve::SCurve).1 < fade_gains(0.25, FadeCurve::Linear).1);
    }

    #[test]
    fn gains_are_monotone_continuous_and_bounded() {
        let steps = 4096;
        for curve in ALL_CURVES {
            let mut previous = fade_gains(0.0, curve);
            assert_eq!(previous, (1.0, 0.0));
            for step in 1..=steps {
                let p = step as f32 / steps as f32;
                let (out, inc) = fade_gains(p, curve);
                assert!(out.is_finite() && inc.is_finite(), "{curve:?} at {p}");
                assert!((0.0..=1.0).contains(&out) && (0.0..=1.0).contains(&inc), "{curve:?} at {p}: {out}, {inc}");
                assert!(out <= previous.0 + 1e-6, "{curve:?} outgoing rose at {p}: {out} > {}", previous.0);
                assert!(inc >= previous.1 - 1e-6, "{curve:?} incoming fell at {p}: {inc} < {}", previous.1);
                // Adjacent samples are continuous (max slope is ~pi/2 for equal power).
                assert!((out - previous.0).abs() < 0.01, "{curve:?} outgoing jump at {p}");
                assert!((inc - previous.1).abs() < 0.01, "{curve:?} incoming jump at {p}");
                previous = (out, inc);
            }
            assert_eq!(fade_gains(1.0, curve), (0.0, 1.0));
        }
    }

    #[test]
    fn curves_preserve_amplitude_power_or_smoothness_as_documented() {
        for step in 0..=1000 {
            let p = step as f32 / 1000.0;
            let (lo, li) = fade_gains(p, FadeCurve::Linear);
            assert!((lo + li - 1.0).abs() < 1e-6, "linear sum at {p}: {}", lo + li);
            let (eo, ei) = fade_gains(p, FadeCurve::EqualPower);
            assert!((eo * eo + ei * ei - 1.0).abs() < 1e-6, "equal-power squares at {p}: {}", eo * eo + ei * ei);
            let (so, si) = fade_gains(p, FadeCurve::SCurve);
            assert!((so + si - 1.0).abs() < 1e-6, "s-curve complement at {p}: {}", so + si);
            // Smoothstep is point-symmetric around the midpoint.
            let (so2, si2) = fade_gains(1.0 - p, FadeCurve::SCurve);
            assert!((so - si2).abs() < 1e-6 && (si - so2).abs() < 1e-6, "s-curve symmetry at {p}");
        }
    }

    #[test]
    fn curves_serialize_in_camel_case() {
        let names: Vec<_> = ALL_CURVES.iter().map(|c| serde_json::to_string(c).unwrap()).collect();
        assert_eq!(names, ["\"linear\"", "\"equalPower\"", "\"sCurve\""]);
        let parsed: FadeCurve = serde_json::from_str("\"equalPower\"").unwrap();
        assert_eq!(parsed, FadeCurve::EqualPower);
        let parsed: FadeCurve = serde_json::from_str("\"sCurve\"").unwrap();
        assert_eq!(parsed, FadeCurve::SCurve);
        let parsed: FadeCurve = serde_json::from_str("\"linear\"").unwrap();
        assert_eq!(parsed, FadeCurve::Linear);
    }
}
