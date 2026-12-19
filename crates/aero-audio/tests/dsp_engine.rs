//! Real-output verification for round-2 engine features (gapless, crossfade,
//! on-demand FFT). Uses the same WASAPI shared default device as production.

use aero_audio::{AudioEngine, EngineEvent, FadeCurve, TransitionConfig, TransitionMode};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn fixture(name: &str) -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/audio").join(name) }

#[test]
fn gapless_continues_same_stream_across_boundary() {
    let eng = AudioEngine::new().expect("audio device");
    let first = eng.play(&fixture("tone_a4_1s.wav"), 0).expect("play first");
    let next = eng.queue_next(&fixture("tone_660_2s.wav"), 1.0).expect("queue next");
    assert_ne!(first.generation, next.generation);
    let start = Instant::now();
    let mut old_ended_at = None;
    let mut next_ended = false;
    while start.elapsed() < Duration::from_secs(5) {
        while let Some(ev) = eng.poll_event() {
            match ev {
                EngineEvent::TrackEnded { generation } if generation == first.generation => {
                    old_ended_at.get_or_insert(start.elapsed());
                    assert!(eng.is_playing(), "new track must already be streaming at gapless boundary");
                }
                EngineEvent::TrackEnded { generation } if generation == next.generation => { next_ended = true; }
                _ => {}
            }
        }
        if next_ended { break; }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(old_ended_at.is_some(), "old track end event missing");
    assert!(next_ended, "next track never ended; pos={} playing={}", eng.position_ms(), eng.is_playing());
    assert!(!eng.is_playing());
    eng.shutdown();
}

#[test]
fn crossfade_overlaps_and_reports_curve_boundary() {
    let eng = AudioEngine::new().expect("audio device");
    eng.set_transition(TransitionConfig { mode: TransitionMode::Crossfade, crossfade_ms: 300, curve: FadeCurve::Linear });
    let first = eng.play(&fixture("tone_a4_1s.wav"), 0).expect("play first");
    let next = eng.queue_next(&fixture("tone_660_2s.wav"), 1.0).expect("queue next");
    let mut boundary_pos = None;
    let mut next_ended = false;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(6) {
        while let Some(ev) = eng.poll_event() {
            match ev {
                EngineEvent::TrackEnded { generation } if generation == first.generation => {
                    boundary_pos = Some(eng.position_ms());
                }
                EngineEvent::TrackEnded { generation } if generation == next.generation => next_ended = true,
                _ => {}
            }
        }
        if next_ended { break; }
        std::thread::sleep(Duration::from_millis(10));
    }
    let pos = boundary_pos.expect("crossfade boundary event missing");
    assert!(pos >= 250, "incoming track should have progressed during fade, got {pos} ms");
    assert!(next_ended, "incoming track never ended");
    assert!(start.elapsed() >= Duration::from_millis(2300), "crossfade appears to have truncated audio: {:?}", start.elapsed());
    eng.shutdown();
}

#[test]
fn spectrum_is_real_and_only_active_when_enabled() {
    let eng = AudioEngine::new().expect("audio device");
    let info = eng.play(&fixture("tone_660_2s.wav"), 0).expect("play");
    assert!(eng.latest_spectrum().is_none(), "disabled FFT must produce no data");
    eng.set_spectrum_enabled(true);
    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut snap = None;
    while Instant::now() < deadline {
        if let Some(s) = eng.latest_spectrum() { snap = Some(s); break; }
        std::thread::sleep(Duration::from_millis(10));
    }
    let snap = snap.expect("FFT snapshot missing while enabled and playing");
    assert_eq!(snap.sample_rate_hz, eng.output_info().sample_rate_hz);
    assert_eq!(snap.bins, snap.magnitudes_db.len());
    let (peak_idx, _) = snap.magnitudes_db.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).unwrap();
    let peak_hz = snap.frequencies_hz[peak_idx];
    // Device output is 48 kHz; a 660 Hz tone mapped through mono device stays at 660 Hz.
    assert!((peak_hz - 660.0).abs() < 40.0, "unexpected FFT peak {peak_hz} Hz");
    eng.set_spectrum_enabled(false);
    assert!(eng.latest_spectrum().is_none());
    // EQ bypass/enable must not break active output; smoke-check state remains live.
    eng.set_equalizer([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0, true, false);
    std::thread::sleep(Duration::from_millis(60));
    assert!(eng.is_playing(), "still playing with EQ enabled: gen {}", info.generation);
    eng.stop();
    eng.shutdown();
}
