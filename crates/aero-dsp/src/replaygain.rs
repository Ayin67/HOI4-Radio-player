//! Pure ReplayGain tag evaluation.
//!
//! This module contains no audio processing: it turns ReplayGain tags plus
//! user configuration into a concrete, finite linear gain that the render
//! pipeline can multiply into its samples.

use serde::{Deserialize, Serialize};

/// Smallest linear gain produced from an extreme negative tag + preamp sum
/// (-120 dB). Keeps the applied gain finite instead of muting or returning
/// `-inf` dB.
const MIN_LINEAR_GAIN: f64 = 1e-6;
/// Largest linear gain produced by the tag + preamp stage (+18.06 dB).
const MAX_LINEAR_GAIN: f64 = 8.0;

/// ReplayGain 2.0 / 1.0 style metadata attached to a track or album.
///
/// All fields are optional: untagged files (and tags with only some fields)
/// are supported. Serialized with camelCase field names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReplayGainTags {
    /// Track gain in dB (e.g. `-7.25`).
    pub track_gain_db: Option<f32>,
    /// Linear track peak sample value (typically `0.0..=1.0`).
    pub track_peak: Option<f32>,
    /// Album gain in dB.
    pub album_gain_db: Option<f32>,
    /// Linear album peak sample value.
    pub album_peak: Option<f32>,
}

/// Which set of tags the user prefers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReplayGainMode {
    /// Prefer the per-track gain (default).
    #[default]
    Track,
    /// Prefer the album gain so tracks keep their relative loudness.
    Album,
}

/// User configuration for ReplayGain application.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReplayGainConfig {
    /// Master switch; when false no gain is applied.
    pub enabled: bool,
    /// Preferred tag set.
    pub mode: ReplayGainMode,
    /// Extra gain in dB added on top of the chosen tag (invalid values are
    /// ignored).
    pub preamp_db: f32,
    /// Reduce gain so `linear_gain * peak <= 1.0` whenever a positive peak is
    /// available.
    pub prevent_clipping: bool,
    /// If the preferred gain is missing or invalid, may the other tag set be
    /// used? (Track mode falls back to album; album mode falls back to track.)
    pub fallback_to_album: bool,
}

impl Default for ReplayGainConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: ReplayGainMode::Track,
            preamp_db: 0.0,
            prevent_clipping: true,
            fallback_to_album: true,
        }
    }
}

/// Origin of the gain that was actually selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReplayGainSource {
    /// No gain applied (disabled or no usable tags).
    None,
    /// Track gain tag was used.
    Track,
    /// Album gain tag was used.
    Album,
}

/// Result of evaluating ReplayGain for one track.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayGainDecision {
    /// Which tag set supplied the gain, or [`ReplayGainSource::None`].
    pub source: ReplayGainSource,
    /// Raw chosen tag gain in dB, without preamp or clipping reduction.
    pub tag_gain_db: Option<f32>,
    /// Effective applied gain in dB, exactly `20 * log10(linear_gain)`.
    pub applied_gain_db: f32,
    /// Effective finite linear multiplier. The tag + preamp stage is clamped
    /// to `[1e-6, 8.0]`; clipping prevention may then reduce it to `1 / peak`.
    pub linear_gain: f32,
    /// Usable (finite, positive) peak belonging to the chosen tag set.
    pub peak: Option<f32>,
    /// True when clipping prevention reduced the gain.
    pub limited: bool,
}

/// Unity decision used for disabled or untagged playback.
#[inline]
fn unity_decision() -> ReplayGainDecision {
    ReplayGainDecision {
        source: ReplayGainSource::None,
        tag_gain_db: None,
        applied_gain_db: 0.0,
        linear_gain: 1.0,
        peak: None,
        limited: false,
    }
}

#[inline]
fn usable_gain(gain: Option<f32>) -> Option<f32> {
    gain.filter(|g| g.is_finite())
}

#[inline]
fn usable_peak(peak: Option<f32>) -> Option<f32> {
    peak.filter(|p| p.is_finite() && *p > 0.0)
}

/// Compute the effective ReplayGain for a track from its tags and config.
///
/// Selection rules:
/// * `enabled == false` or no usable finite gain tag -> unity (`1.0`, 0 dB,
///   source `None`, `limited == false`), leaving untagged audio untouched.
/// * [`ReplayGainMode::Track`] prefers `track_gain_db`; when missing/invalid
///   and `fallback_to_album` is set it falls back to `album_gain_db`.
/// * [`ReplayGainMode::Album`] prefers `album_gain_db`; when missing/invalid
///   and `fallback_to_album` is set it falls back to `track_gain_db`.
/// * The selected tag gain plus `preamp_db` is converted to linear gain and
///   clamped to `[1e-6, 8.0]` (`[-120 dB, +18.06 dB]`).
/// * With `prevent_clipping` and a usable peak from the chosen tag set, a
///   gain whose product with the peak exceeds `1.0` is reduced to
///   `1.0 / peak` and flagged `limited`.
///
/// NaN or infinite gains are ignored for selection; NaN, infinite, zero and
/// negative peaks are treated as unknown.
pub fn compute_replay_gain(config: &ReplayGainConfig, tags: &ReplayGainTags) -> ReplayGainDecision {
    if !config.enabled {
        return unity_decision();
    }

    let track_gain = usable_gain(tags.track_gain_db);
    let album_gain = usable_gain(tags.album_gain_db);

    let (source, gain_db, raw_peak) = match config.mode {
        ReplayGainMode::Track => {
            if let Some(gain) = track_gain {
                (ReplayGainSource::Track, gain, tags.track_peak)
            } else if config.fallback_to_album {
                match album_gain {
                    Some(gain) => (ReplayGainSource::Album, gain, tags.album_peak),
                    None => return unity_decision(),
                }
            } else {
                return unity_decision();
            }
        }
        ReplayGainMode::Album => {
            if let Some(gain) = album_gain {
                (ReplayGainSource::Album, gain, tags.album_peak)
            } else if config.fallback_to_album {
                match track_gain {
                    Some(gain) => (ReplayGainSource::Track, gain, tags.track_peak),
                    None => return unity_decision(),
                }
            } else {
                return unity_decision();
            }
        }
    };

    let preamp_db = if config.preamp_db.is_finite() {
        config.preamp_db as f64
    } else {
        0.0
    };
    let desired_db = gain_db as f64 + preamp_db;
    // powf saturates to 0 or infinity for extreme exponents; clamp handles
    // both, keeping the effective gain finite and strictly positive.
    let desired_linear = 10f64.powf(desired_db / 20.0);
    let mut linear = if desired_linear.is_finite() {
        desired_linear.clamp(MIN_LINEAR_GAIN, MAX_LINEAR_GAIN) as f32
    } else if desired_linear > 0.0 {
        MAX_LINEAR_GAIN as f32
    } else {
        MIN_LINEAR_GAIN as f32
    };
    if !(linear.is_finite() && linear > 0.0) {
        linear = MIN_LINEAR_GAIN as f32;
    }

    let peak = usable_peak(raw_peak);
    let mut limited = false;
    if config.prevent_clipping {
        if let Some(p) = peak {
            if linear as f64 * p as f64 > 1.0 {
                // 1 / p is positive and at most 8 here (the cap only engages
                // when p > 1 / linear >= 0.125).
                let mut capped = 1.0_f32 / p;
                // Guarantee the invariant in f32 arithmetic even when the
                // reciprocal rounds up by one ulp.
                if capped * p > 1.0 {
                    capped = f32::from_bits(capped.to_bits() - 1);
                }
                linear = capped;
                limited = true;
            }
        }
    }

    let applied_gain_db = (20.0 * (linear as f64).log10()) as f32;
    ReplayGainDecision {
        source,
        tag_gain_db: Some(gain_db),
        applied_gain_db,
        linear_gain: linear,
        peak,
        limited,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_to_linear(db: f32) -> f32 {
        10f64.powf(db as f64 / 20.0) as f32
    }

    fn assert_close(actual: f32, expected: f32, tolerance: f32) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "expected {expected} +/- {tolerance}, got {actual}"
        );
    }

    fn assert_unity(decision: &ReplayGainDecision) {
        assert_eq!(decision.source, ReplayGainSource::None);
        assert_eq!(decision.tag_gain_db, None);
        assert_eq!(decision.applied_gain_db, 0.0);
        assert_eq!(decision.linear_gain, 1.0);
        assert_eq!(decision.peak, None);
        assert!(!decision.limited);
    }

    fn full_tags(track_gain_db: f32, album_gain_db: f32) -> ReplayGainTags {
        ReplayGainTags {
            track_gain_db: Some(track_gain_db),
            track_peak: Some(0.75),
            album_gain_db: Some(album_gain_db),
            album_peak: Some(0.9375),
        }
    }

    #[test]
    fn config_defaults_match_contract() {
        let config = ReplayGainConfig::default();
        assert!(config.enabled);
        assert_eq!(config.mode, ReplayGainMode::Track);
        assert_eq!(config.preamp_db, 0.0);
        assert!(config.prevent_clipping);
        assert!(config.fallback_to_album);
        assert_eq!(ReplayGainMode::default(), ReplayGainMode::Track);
        let tags = ReplayGainTags::default();
        assert_eq!(tags.track_gain_db, None);
        assert_eq!(tags.track_peak, None);
        assert_eq!(tags.album_gain_db, None);
        assert_eq!(tags.album_peak, None);
    }

    #[test]
    fn untagged_files_are_never_changed() {
        let config = ReplayGainConfig::default();
        for mode in [ReplayGainMode::Track, ReplayGainMode::Album] {
            for fallback_to_album in [false, true] {
                for prevent_clipping in [false, true] {
                    let cfg = ReplayGainConfig {
                        mode,
                        fallback_to_album,
                        prevent_clipping,
                        preamp_db: 6.0,
                        ..config
                    };
                    let decision = compute_replay_gain(&cfg, &ReplayGainTags::default());
                    assert_unity(&decision);
                }
            }
        }
        // Peaks without gains are still unusable.
        let decision = compute_replay_gain(
            &config,
            &ReplayGainTags {
                track_peak: Some(0.9),
                album_peak: Some(0.8),
                ..Default::default()
            },
        );
        assert_unity(&decision);
    }

    #[test]
    fn disabled_config_is_unity_even_with_tags_and_preamp() {
        let config = ReplayGainConfig {
            enabled: false,
            preamp_db: 12.0,
            ..Default::default()
        };
        let decision = compute_replay_gain(&config, &full_tags(-8.0, -10.0));
        assert_unity(&decision);
    }

    #[test]
    fn track_mode_prefers_track_and_album_mode_prefers_album() {
        let tags = full_tags(-6.0, -9.0);

        let track = compute_replay_gain(&ReplayGainConfig::default(), &tags);
        assert_eq!(track.source, ReplayGainSource::Track);
        assert_eq!(track.tag_gain_db, Some(-6.0));
        assert_eq!(track.peak, Some(0.75));
        assert_close(track.linear_gain, db_to_linear(-6.0), 1e-6);
        assert_close(track.applied_gain_db, -6.0, 1e-4);
        assert!(!track.limited);

        let album = compute_replay_gain(
            &ReplayGainConfig {
                mode: ReplayGainMode::Album,
                ..Default::default()
            },
            &tags,
        );
        assert_eq!(album.source, ReplayGainSource::Album);
        assert_eq!(album.tag_gain_db, Some(-9.0));
        assert_eq!(album.peak, Some(0.9375));
        assert_close(album.linear_gain, db_to_linear(-9.0), 1e-6);
        assert_close(album.applied_gain_db, -9.0, 1e-4);
        assert!(!album.limited);
    }

    #[test]
    fn missing_gain_falls_back_only_when_enabled() {
        let track_only = ReplayGainTags {
            track_gain_db: Some(-5.0),
            track_peak: Some(0.5),
            ..Default::default()
        };
        let album_only = ReplayGainTags {
            album_gain_db: Some(-8.0),
            album_peak: Some(0.6),
            ..Default::default()
        };

        // Track mode: missing track gain -> album gain when allowed.
        let track_cfg = ReplayGainConfig::default();
        let d = compute_replay_gain(&track_cfg, &album_only);
        assert_eq!(d.source, ReplayGainSource::Album);
        assert_eq!(d.tag_gain_db, Some(-8.0));
        assert_eq!(d.peak, Some(0.6));
        assert_close(d.linear_gain, db_to_linear(-8.0), 1e-6);
        assert_unity(&compute_replay_gain(
            &ReplayGainConfig {
                fallback_to_album: false,
                ..track_cfg
            },
            &album_only,
        ));

        // Album mode: missing album gain -> track gain when allowed.
        let album_cfg = ReplayGainConfig {
            mode: ReplayGainMode::Album,
            ..track_cfg
        };
        let d = compute_replay_gain(&album_cfg, &track_only);
        assert_eq!(d.source, ReplayGainSource::Track);
        assert_eq!(d.tag_gain_db, Some(-5.0));
        assert_eq!(d.peak, Some(0.5));
        assert_close(d.linear_gain, db_to_linear(-5.0), 1e-6);
        assert_unity(&compute_replay_gain(
            &ReplayGainConfig {
                fallback_to_album: false,
                ..album_cfg
            },
            &track_only,
        ));
        // Preferred tag present: fallback is not consulted.
        let d = compute_replay_gain(&album_cfg, &ReplayGainTags { album_gain_db: Some(-4.0), ..track_only });
        assert_eq!(d.source, ReplayGainSource::Album);
        assert_eq!(d.peak, None, "fallback tracks' peak must not leak into the chosen album gain");
    }

    #[test]
    fn non_finite_gains_are_ignored_and_trigger_fallback() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let both_bad = ReplayGainTags {
                track_gain_db: Some(bad),
                track_peak: Some(0.5),
                album_gain_db: Some(bad),
                album_peak: Some(0.5),
            };
            assert_unity(&compute_replay_gain(&ReplayGainConfig::default(), &both_bad));
            assert_unity(&compute_replay_gain(
                &ReplayGainConfig { mode: ReplayGainMode::Album, ..Default::default() },
                &both_bad,
            ));

            // Track gain invalid -> usable album gain is used as fallback.
            let track_bad = ReplayGainTags { track_gain_db: Some(bad), ..full_tags(0.0, -7.0) };
            let d = compute_replay_gain(&ReplayGainConfig::default(), &track_bad);
            assert_eq!(d.source, ReplayGainSource::Album);
            assert_eq!(d.tag_gain_db, Some(-7.0));
            assert_close(d.applied_gain_db, -7.0, 1e-4);

            // Album gain invalid -> usable track gain is used as fallback.
            let album_bad = ReplayGainTags { album_gain_db: Some(bad), ..full_tags(-3.0, 0.0) };
            let d = compute_replay_gain(
                &ReplayGainConfig { mode: ReplayGainMode::Album, ..Default::default() },
                &album_bad,
            );
            assert_eq!(d.source, ReplayGainSource::Track);
            assert_eq!(d.tag_gain_db, Some(-3.0));
            assert_close(d.applied_gain_db, -3.0, 1e-4);
        }
    }

    #[test]
    fn preamp_is_added_to_the_chosen_tag_and_reported_separately() {
        let tags = full_tags(-6.0, -9.0);
        let track_cfg = ReplayGainConfig { preamp_db: 3.0, ..Default::default() };
        let d = compute_replay_gain(&track_cfg, &tags);
        assert_eq!(d.source, ReplayGainSource::Track);
        assert_eq!(d.tag_gain_db, Some(-6.0), "tag gain stays raw");
        assert_close(d.linear_gain, db_to_linear(-3.0), 1e-6);
        assert_close(d.applied_gain_db, -3.0, 1e-4);
        assert!(!d.limited);

        let album_cfg = ReplayGainConfig { mode: ReplayGainMode::Album, preamp_db: -2.5, ..Default::default() };
        let d = compute_replay_gain(&album_cfg, &tags);
        assert_eq!(d.source, ReplayGainSource::Album);
        assert_eq!(d.tag_gain_db, Some(-9.0));
        assert_close(d.linear_gain, db_to_linear(-11.5), 1e-6);
        assert_close(d.applied_gain_db, -11.5, 1e-4);

        // Invalid preamp is ignored (0 dB) rather than poisoning the gain.
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let d = compute_replay_gain(&ReplayGainConfig { preamp_db: bad, ..Default::default() }, &tags);
            assert_eq!(d.tag_gain_db, Some(-6.0));
            assert_close(d.linear_gain, db_to_linear(-6.0), 1e-6);
            assert_close(d.applied_gain_db, -6.0, 1e-4);
        }
        // Zero tag with zero preamp yields exact unity coefficients.
        let d = compute_replay_gain(&ReplayGainConfig::default(), &ReplayGainTags { track_gain_db: Some(0.0), ..Default::default() });
        assert_eq!(d.source, ReplayGainSource::Track);
        assert_eq!(d.tag_gain_db, Some(0.0));
        assert_eq!(d.linear_gain, 1.0);
        assert_eq!(d.applied_gain_db, 0.0);
        assert!(!d.limited);
    }

    #[test]
    fn clipping_prevention_caps_gain_at_reciprocal_peak() {
        // +12 dB on a peak of 0.9 would reach 3.58; cap at 1 / 0.9.
        let tags = ReplayGainTags {
            track_gain_db: Some(12.0),
            track_peak: Some(0.9),
            album_gain_db: None,
            album_peak: None,
        };
        let d = compute_replay_gain(&ReplayGainConfig::default(), &tags);
        assert_eq!(d.source, ReplayGainSource::Track);
        assert_eq!(d.tag_gain_db, Some(12.0));
        assert_eq!(d.peak, Some(0.9));
        assert!(d.limited);
        assert_close(d.linear_gain, 1.0 / 0.9, 1e-6);
        assert!(d.linear_gain * 0.9 <= 1.0, "f32 product must not exceed full scale");
        assert_close(d.applied_gain_db, 20.0 * (1.0_f32 / 0.9).log10(), 1e-3);
        assert_close(d.applied_gain_db, 20.0 * d.linear_gain.log10(), 1e-4);

        // Same tags with prevention off: full boost is applied and not limited.
        let off = compute_replay_gain(
            &ReplayGainConfig { prevent_clipping: false, ..Default::default() },
            &tags,
        );
        assert!(!off.limited);
        assert_close(off.linear_gain, db_to_linear(12.0), 1e-5);
        assert_close(off.applied_gain_db, 12.0, 1e-4);
        assert_eq!(off.peak, Some(0.9));
        assert_eq!(off.tag_gain_db, Some(12.0));
    }

    #[test]
    fn limiting_applies_to_boosted_preamp_and_peaks_above_one() {
        // Tag itself is a cut, but preamp pushes it above full scale: the cap
        // uses tag + preamp (+5 dB) against the peak, not the raw tag.
        let tags = ReplayGainTags { track_gain_db: Some(-3.0), track_peak: Some(0.8), ..Default::default() };
        let cfg = ReplayGainConfig { preamp_db: 8.0, ..Default::default() };
        let d = compute_replay_gain(&cfg, &tags);
        assert!(d.limited);
        assert_eq!(d.tag_gain_db, Some(-3.0));
        assert_close(d.linear_gain, 1.0 / 0.8, 1e-6);
        assert_close(d.applied_gain_db, 20.0 * d.linear_gain.log10(), 1e-4);

        // A peak above 1.0 requires attenuation even at unity preamp gain.
        let hot = ReplayGainTags { track_gain_db: Some(0.0), track_peak: Some(1.5), ..Default::default() };
        let d = compute_replay_gain(&ReplayGainConfig::default(), &hot);
        assert!(d.limited);
        assert_close(d.linear_gain, 1.0 / 1.5, 1e-6);
        assert_close(d.applied_gain_db, 20.0 * d.linear_gain.log10(), 1e-4);

        // A negative gain whose product with the peak already fits is untouched.
        let loud_peak = ReplayGainTags { track_gain_db: Some(-6.0), track_peak: Some(1.9), ..Default::default() };
        let d = compute_replay_gain(&ReplayGainConfig::default(), &loud_peak);
        assert!(!d.limited);
        assert_close(d.linear_gain, db_to_linear(-6.0), 1e-6);
        assert!(d.linear_gain * 1.9 <= 1.0);

        // Exact full scale is not "above" 1.0, so no limiting is recorded.
        let exact = ReplayGainTags { track_gain_db: Some(0.0), track_peak: Some(1.0), ..Default::default() };
        let d = compute_replay_gain(&ReplayGainConfig::default(), &exact);
        assert!(!d.limited);
        assert_eq!(d.linear_gain, 1.0);
        assert_eq!(d.applied_gain_db, 0.0);
    }

    #[test]
    fn invalid_peaks_are_ignored_and_peak_belongs_to_the_chosen_source() {
        for bad_peak in [0.0_f32, -0.0, -0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let tags = ReplayGainTags {
                track_gain_db: Some(12.0),
                track_peak: Some(bad_peak),
                album_gain_db: Some(12.0),
                album_peak: Some(bad_peak),
            };
            let d = compute_replay_gain(&ReplayGainConfig::default(), &tags);
            assert_eq!(d.peak, None, "peak {bad_peak} must be ignored");
            assert!(!d.limited);
            assert_close(d.linear_gain, db_to_linear(12.0), 1e-5);
            assert_close(d.applied_gain_db, 12.0, 1e-4);
        }

        // Chosen track gain pairs only with the track peak.
        let tags = ReplayGainTags {
            track_gain_db: Some(12.0),
            track_peak: None,
            album_gain_db: Some(-10.0),
            album_peak: Some(0.2),
        };
        let d = compute_replay_gain(&ReplayGainConfig::default(), &tags);
        assert_eq!(d.source, ReplayGainSource::Track);
        assert_eq!(d.peak, None);
        assert!(!d.limited);
        assert_close(d.linear_gain, db_to_linear(12.0), 1e-5);

        // Album mode pairs the album gain with the album peak.
        let d = compute_replay_gain(&ReplayGainConfig { mode: ReplayGainMode::Album, ..Default::default() }, &tags);
        assert_eq!(d.source, ReplayGainSource::Album);
        assert_eq!(d.peak, Some(0.2));
        assert!(!d.limited);
        assert_close(d.linear_gain, db_to_linear(-10.0), 1e-6);
    }

    #[test]
    fn huge_gains_are_clamped_to_finite_linear_range() {
        let no_peak = |gain: f32| ReplayGainTags { track_gain_db: Some(gain), ..Default::default() };
        let cfg = ReplayGainConfig::default();

        let d = compute_replay_gain(&cfg, &no_peak(30.0));
        assert_eq!(d.tag_gain_db, Some(30.0), "raw tag is preserved");
        assert_eq!(d.linear_gain, 8.0);
        assert!(!d.limited);
        assert_close(d.applied_gain_db, 20.0 * 8.0_f32.log10(), 1e-4);
        assert_close(d.applied_gain_db, 18.0618, 1e-3);

        for huge in [1e30_f32, f32::MAX, 1e10, 1000.0, 18.07] {
            let d = compute_replay_gain(&cfg, &no_peak(huge));
            assert!(d.linear_gain.is_finite() && d.linear_gain <= 8.0 && d.linear_gain > 0.0);
            assert_eq!(d.linear_gain, 8.0);
            assert!(d.applied_gain_db.is_finite());
            assert_close(d.applied_gain_db, 20.0 * d.linear_gain.log10(), 1e-4);
        }

        for tiny in [-1e30_f32, -f32::MAX, -10000.0, -1000.0, -500.0] {
            let d = compute_replay_gain(&cfg, &no_peak(tiny));
            assert_eq!(d.tag_gain_db, Some(tiny));
            assert!(d.linear_gain.is_finite() && d.linear_gain > 0.0 && d.linear_gain <= 8.0);
            assert!(d.applied_gain_db.is_finite());
            assert_close(d.linear_gain, 1e-6, 1e-12);
            assert_close(d.applied_gain_db, 20.0 * d.linear_gain.log10(), 1e-3);
            assert!(!d.limited);
        }

        // The clipping cap still protects when the clamped 8x would clip.
        let hot = ReplayGainTags { track_gain_db: Some(60.0), track_peak: Some(0.5), ..Default::default() };
        let d = compute_replay_gain(&cfg, &hot);
        assert!(d.limited);
        assert_close(d.linear_gain, 2.0, 1e-6);
        assert_eq!(d.tag_gain_db, Some(60.0));
        assert_close(d.applied_gain_db, 20.0 * 2.0_f32.log10(), 1e-3);

        // An extreme preamp cannot escape the clamp either.
        let d = compute_replay_gain(&ReplayGainConfig { preamp_db: f32::MAX, ..Default::default() }, &no_peak(3.0));
        assert_eq!(d.linear_gain, 8.0);
        assert!(d.applied_gain_db.is_finite());
        assert_eq!(d.tag_gain_db, Some(3.0));
    }

    #[test]
    fn applied_gain_always_matches_effective_linear_gain() {
        let configs = [
            ReplayGainConfig::default(),
            ReplayGainConfig { mode: ReplayGainMode::Album, preamp_db: 4.5, ..Default::default() },
            ReplayGainConfig { preamp_db: -8.25, prevent_clipping: false, ..Default::default() },
            ReplayGainConfig { prevent_clipping: false, ..Default::default() },
            ReplayGainConfig { fallback_to_album: false, preamp_db: 2.0, ..Default::default() },
        ];
        let tag_matrix = [
            ReplayGainTags { track_gain_db: Some(-7.5), track_peak: Some(0.98), album_gain_db: Some(-9.2), album_peak: Some(0.72) },
            ReplayGainTags { track_gain_db: Some(5.5), track_peak: Some(0.85), album_gain_db: None, album_peak: None },
            ReplayGainTags { track_gain_db: None, track_peak: None, album_gain_db: Some(11.0), album_peak: Some(0.6) },
            ReplayGainTags::default(),
        ];
        for cfg in &configs {
            for tags in &tag_matrix {
                let d = compute_replay_gain(cfg, tags);
                assert!(d.linear_gain.is_finite() && d.linear_gain > 0.0 && d.linear_gain <= 8.0);
                assert!(d.applied_gain_db.is_finite());
                let expected_db = 20.0 * (d.linear_gain as f64).log10() as f32;
                assert_close(d.applied_gain_db, expected_db, 1e-4);
                if let Some(peak) = d.peak {
                    if cfg.enabled && cfg.prevent_clipping && d.source != ReplayGainSource::None {
                        assert!(d.linear_gain * peak <= 1.0, "would clip: {} * {}", d.linear_gain, peak);
                    }
                }
                if d.source == ReplayGainSource::None {
                    assert_eq!(d.linear_gain, 1.0);
                    assert_eq!(d.applied_gain_db, 0.0);
                } else {
                    assert!(d.tag_gain_db.is_some_and(f32::is_finite));
                }
            }
        }
    }

    #[test]
    fn serde_uses_camel_case_names() {
        let tags = ReplayGainTags {
            track_gain_db: Some(-7.25),
            track_peak: Some(0.875),
            album_gain_db: Some(-6.5),
            album_peak: None,
        };
        let value = serde_json::to_value(tags).unwrap();
        assert_eq!(value["trackGainDb"], serde_json::json!(-7.25));
        assert_eq!(value["trackPeak"], serde_json::json!(0.875));
        assert_eq!(value["albumGainDb"], serde_json::json!(-6.5));
        assert!(value["albumPeak"].is_null());
        assert_eq!(value.as_object().unwrap().len(), 4);
        let round: ReplayGainTags = serde_json::from_value(serde_json::json!({ "trackGainDb": -3.0, "albumPeak": 0.625 })).unwrap();
        assert_eq!(round, ReplayGainTags { track_gain_db: Some(-3.0), track_peak: None, album_gain_db: None, album_peak: Some(0.625) });
        // Missing fields default to None.
        let empty: ReplayGainTags = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, ReplayGainTags::default());

        let cfg = serde_json::to_value(ReplayGainConfig::default()).unwrap();
        assert_eq!(cfg["enabled"], serde_json::json!(true));
        assert_eq!(cfg["mode"], serde_json::json!("track"));
        assert_eq!(cfg["preampDb"], serde_json::json!(0.0));
        assert_eq!(cfg["preventClipping"], serde_json::json!(true));
        assert_eq!(cfg["fallbackToAlbum"], serde_json::json!(true));
        assert_eq!(cfg.as_object().unwrap().len(), 5);
        let partial: ReplayGainConfig = serde_json::from_str(r#"{"mode":"album","preampDb":2.5,"enabled":false}"#).unwrap();
        assert_eq!(partial, ReplayGainConfig { mode: ReplayGainMode::Album, preamp_db: 2.5, enabled: false, ..Default::default() });
        let modes = [ReplayGainMode::Track, ReplayGainMode::Album];
        let names: Vec<_> = modes.iter().map(|m| serde_json::to_string(m).unwrap()).collect();
        assert_eq!(names, ["\"track\"", "\"album\""]);

        let sources = [ReplayGainSource::None, ReplayGainSource::Track, ReplayGainSource::Album];
        let names: Vec<_> = sources.iter().map(|s| serde_json::to_string(s).unwrap()).collect();
        assert_eq!(names, ["\"none\"", "\"track\"", "\"album\""]);

        let decision = compute_replay_gain(&ReplayGainConfig::default(), &full_tags(-6.0, -9.0));
        let value = serde_json::to_value(decision).unwrap();
        assert_eq!(value["source"], serde_json::json!("track"));
        assert_eq!(value["tagGainDb"], serde_json::json!(-6.0));
        assert!(value["appliedGainDb"].is_number());
        assert!(value["linearGain"].is_number());
        assert_eq!(value["peak"], serde_json::json!(0.75));
        assert_eq!(value["limited"], serde_json::json!(false));
        assert_eq!(value.as_object().unwrap().len(), 6);
    }
}
