//! Real-device engine tests: a real WASAPI shared-mode stream on the default
//! output device. Nothing is mocked; positions come from the audio callback.
//!
//! Run:  pwsh -NoProfile -File scripts/cargo.ps1 "test -p aero-audio -- --test-threads=1"

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use aero_audio::{AudioEngine, AudioErrorKind, EngineEvent};

/// One engine test at a time so timers are not disturbed by parallel streams.
static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ENGINE_LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/audio")
}

fn fixture(name: &str) -> PathBuf {
    fixtures().join(name)
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn write_wav(path: &Path, freq: f32, ms: u32, rate: u32, channels: u16) {
    let frames = (rate as u64 * ms as u64 / 1000) as usize;
    let mut samples: Vec<i16> = Vec::with_capacity(frames * channels as usize);
    for i in 0..frames {
        let t = i as f32 / rate as f32;
        let v = (2.0 * std::f32::consts::PI * freq * t).sin() * 0.4;
        let s = (v * i16::MAX as f32) as i16;
        for _ in 0..channels {
            samples.push(s);
        }
    }
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in &samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, out).unwrap();
}

#[test]
fn output_device_is_shared_mode_and_probe_formats_work() {
    let info = {
        let _g = lock();
        let engine = AudioEngine::new().expect("audio device must be available for engine tests");
        let info = engine.output_info();
        engine.shutdown();
        info
    };
    assert_eq!(info.backend, "wasapi-shared", "must be WASAPI shared mode");
    assert!(info.shared_mode);
    assert!(!info.device_name.is_empty());
    assert!(info.sample_rate_hz >= 8000);
    assert!(info.channels >= 1);
    eprintln!("output device: {} {}Hz {}ch {} shared={}", info.device_name, info.sample_rate_hz, info.channels, info.sample_format, info.shared_mode);

    // Static probing needs no device.
    let wav = AudioEngine::probe(&fixture("tone_440_1s.wav")).expect("wav probe");
    assert_eq!(wav.codec, "pcm_s16le");
    assert_eq!(wav.sample_rate_hz, 44100);
    assert_eq!(wav.channels, 2);
    assert!((wav.duration_ms as i64 - 1000).abs() <= 5, "wav duration {}", wav.duration_ms);

    let wav2 = AudioEngine::probe(&fixture("tone_660_2s.wav")).expect("wav mono probe");
    assert_eq!(wav2.sample_rate_hz, 48000);
    assert_eq!(wav2.channels, 1);
    assert!((wav2.duration_ms as i64 - 2000).abs() <= 5);

    let cases: [(&str, &str, u32, u64); 5] = [
        ("sample_mp3.mp3", "mp3", 44100, 2000),
        ("sample_flac.flac", "flac", 48000, 2000),
        ("sample_m4a.m4a", "aac", 44100, 2000),
        ("sample_ogg.ogg", "vorbis", 44100, 2000),
        ("sample_opus.opus", "opus", 48000, 2000),
    ];
    for (name, codec, rate, nominal) in cases {
        let p = AudioEngine::probe(&fixture(name)).unwrap_or_else(|e| panic!("probe {name}: {e}"));
        assert_eq!(p.codec, codec, "{name}");
        assert_eq!(p.sample_rate_hz, rate, "{name}");
        assert_eq!(p.channels, 2, "{name}");
        assert!((p.duration_ms as i64 - nominal as i64).abs() <= 90, "{name} duration {} (nominal {nominal})", p.duration_ms);
        assert!(p.bitrate_kbps.is_some(), "{name} bitrate");
        eprintln!("probe {name}: codec={} container={} dur={}ms sr={} ch={} br={:?}", p.codec, p.container, p.duration_ms, p.sample_rate_hz, p.channels, p.bitrate_kbps);
    }
}

#[test]
fn missing_and_corrupt_files_fail_with_typed_errors() {
    let _g = lock();
    let eng = AudioEngine::new().expect("device");
    let e = eng.play(&fixture("does_not_exist.mp3"), 0).unwrap_err();
    assert_eq!(e.kind, AudioErrorKind::FileNotFound, "missing → FileNotFound: {e}");
    let e = AudioEngine::probe(&fixture("does_not_exist.mp3")).unwrap_err();
    assert_eq!(e.kind, AudioErrorKind::FileNotFound);
    let e = eng.play(&fixture("corrupt.mp3"), 0).unwrap_err();
    assert!(matches!(e.kind, AudioErrorKind::CorruptStream | AudioErrorKind::UnsupportedFormat), "corrupt → CorruptStream/Unsupported: {e}");
    let e = AudioEngine::probe(&fixture("corrupt.mp3")).unwrap_err();
    assert!(matches!(e.kind, AudioErrorKind::CorruptStream | AudioErrorKind::UnsupportedFormat), "probe corrupt: {e}");
    // A zero-byte file and a directory are also handled cleanly.
    let tmp = std::env::temp_dir().join(format!("aero-audio-test-empty-{}.mp3", std::process::id()));
    std::fs::write(&tmp, b"").unwrap();
    let e = eng.play(&tmp, 0).unwrap_err();
    assert!(matches!(e.kind, AudioErrorKind::CorruptStream | AudioErrorKind::UnsupportedFormat), "empty file: {e}");
    let _ = std::fs::remove_file(&tmp);
    let e = eng.play(&std::env::temp_dir(), 0).unwrap_err();
    assert!(matches!(e.kind, AudioErrorKind::FileNotFound | AudioErrorKind::Io | AudioErrorKind::UnsupportedFormat), "directory: {e}");
    // Engine is still usable after failures: play a real track.
    let info = eng.play(&fixture("tone_440_1s.wav"), 0).expect("play after failures");
    assert!(info.duration_ms >= 990);
    assert!(eng.is_playing());
    sleep(200);
    assert!(eng.position_ms() >= 60, "still plays after errors: {}", eng.position_ms());
    eng.shutdown();
}

#[test]
fn real_playback_lifecycle_pause_resume_seek_end() {
    let _g = lock();
    let eng = AudioEngine::new().expect("device");
    let info = eng.play(&fixture("tone_660_2s.wav"), 0).expect("play tone");
    assert_eq!(info.start_position_ms, 0);
    assert!(info.duration_ms >= 1950 && info.duration_ms <= 2050, "duration {}", info.duration_ms);
    assert!(eng.is_loaded());
    assert!(eng.is_playing());

    // 1. Position advances in real time (audio clock).
    sleep(450);
    let p1 = eng.position_ms();
    assert!(p1 >= 250 && p1 <= 750, "after 450ms position should be ~450ms, got {p1}");
    eprintln!("playing: position after ~450ms = {p1}ms");

    // 2. Pause freezes.
    eng.pause();
    assert!(!eng.is_playing());
    let frozen = eng.position_ms();
    sleep(300);
    assert_eq!(eng.position_ms(), frozen, "position must freeze while paused");
    assert!(frozen >= 250, "paused at {frozen}");

    // 3. Resume advances from the frozen position.
    eng.resume().expect("resume");
    assert!(eng.is_playing());
    sleep(420);
    let p2 = eng.position_ms();
    assert!(p2 >= frozen + 220 && p2 < frozen + 900, "resumed from {frozen} → {p2}");

    // 4. Seek while playing.
    eng.seek(1200).expect("seek playing");
    let landed = eng.position_ms();
    assert!((landed as i64 - 1200).abs() <= 120, "seek landing {landed}");
    sleep(350);
    let p3 = eng.position_ms();
    assert!(p3 > landed + 150 && p3 < 1900, "advancing after seek: landed {landed}, now {p3}");
    eprintln!("seek: landed={landed}ms after 350ms={p3}ms");

    // 5. Seek while paused: immediate position, stays frozen, resumes from there.
    eng.pause();
    eng.seek(500).expect("seek paused");
    let at500 = eng.position_ms();
    assert!((at500 as i64 - 500).abs() <= 120, "paused seek landed {at500}");
    sleep(220);
    assert_eq!(eng.position_ms(), at500, "frozen after paused seek");
    eng.resume().expect("resume after paused seek");
    sleep(380);
    let p4 = eng.position_ms();
    assert!(p4 >= at500 + 180, "resume after paused-seek: at500={at500}, now {p4}");

    // 6. Seek to the end region and let it finish naturally.
    eng.seek(1750).expect("seek near end");
    let t0 = Instant::now();
    let mut ended_events = Vec::new();
    loop {
        while let Some(ev) = eng.poll_event() {
            ended_events.push(ev);
        }
        if !eng.is_playing() && ended_events.iter().any(|e| matches!(e, EngineEvent::TrackEnded { .. })) {
            break;
        }
        if t0.elapsed() > Duration::from_secs(4) {
            panic!("natural end not observed within 4s; pos={} playing={}", eng.position_ms(), eng.is_playing());
        }
        sleep(15);
    }
    // Give a little extra time to ensure no duplicate event arrives.
    sleep(150);
    while let Some(ev) = eng.poll_event() {
        ended_events.push(ev);
    }
    let ended_count = ended_events.iter().filter(|e| matches!(e, EngineEvent::TrackEnded { generation } if *generation == info.generation)).count();
    assert_eq!(ended_count, 1, "TrackEnded must fire exactly once: {:?}", ended_events);
    assert!(!eng.is_playing(), "not playing after natural end");
    let pos_end = eng.position_ms();
    assert!(pos_end >= 1900 && pos_end <= 2060, "final position near duration: {pos_end}");
    assert!(t0.elapsed() < Duration::from_secs(2), "end fired promptly: {:?}", t0.elapsed());

    // 7. The engine can start again after natural end.
    let info2 = eng.play(&fixture("tone_440_1s.wav"), 0).expect("replay after end");
    assert!(info2.generation > info.generation);
    assert!(eng.is_playing());
    sleep(250);
    assert!(eng.position_ms() >= 80, "replay advances: {}", eng.position_ms());
    eng.stop();
    assert!(!eng.is_playing());
    assert!(!eng.is_loaded());
    assert_eq!(eng.position_ms(), 0);
    eng.shutdown();
}

#[test]
fn natural_end_of_short_generated_wav_fires_once() {
    let _g = lock();
    let tmp = std::env::temp_dir().join(format!("aero-audio-test-short-{}.wav", std::process::id()));
    write_wav(&tmp, 880.0, 500, 44100, 2);
    let eng = AudioEngine::new().expect("device");
    let t0 = Instant::now();
    let info = eng.play(&tmp, 0).expect("play short");
    assert_eq!(eng.duration_ms(), info.duration_ms);
    assert!((info.duration_ms as i64 - 500).abs() <= 5, "duration {}", info.duration_ms);
    let mut ended = 0;
    while t0.elapsed() < Duration::from_secs(3) {
        while let Some(ev) = eng.poll_event() {
            if let EngineEvent::TrackEnded { generation } = ev {
                if generation == info.generation {
                    ended += 1;
                }
            }
        }
        if ended > 0 {
            break;
        }
        sleep(10);
    }
    assert_eq!(ended, 1);
    let elapsed = t0.elapsed();
    assert!(elapsed >= Duration::from_millis(430) && elapsed < Duration::from_millis(1500), "short track end timing: {elapsed:?}");
    sleep(150);
    let mut extra = 0;
    while let Some(ev) = eng.poll_event() {
        if matches!(ev, EngineEvent::TrackEnded { .. }) {
            extra += 1;
        }
    }
    assert_eq!(extra, 0, "no duplicate TrackEnded");
    assert!(!eng.is_playing());
    eng.stop();
    eng.shutdown();
    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn load_paused_does_not_render_or_advance() {
    let _g = lock();
    let eng = AudioEngine::new().expect("device");
    let info = eng.load_paused(&fixture("tone_660_2s.wav"), 0).expect("load paused");
    assert!(eng.is_loaded());
    assert!(!eng.is_playing(), "loaded paused must not render");
    sleep(350);
    assert_eq!(eng.position_ms(), 0, "paused load must not advance");
    assert!(!eng.is_playing());
    // resume starts rendering from the beginning
    eng.resume().expect("resume");
    assert!(eng.is_playing());
    sleep(380);
    let p = eng.position_ms();
    assert!(p >= 200, "resumed load advances: {p}");
    // stop clears
    eng.stop();
    assert!(!eng.is_loaded());
    assert!(!eng.is_playing());
    // resume without a track → InvalidState
    let e = eng.resume().unwrap_err();
    assert_eq!(e.kind, AudioErrorKind::InvalidState, "{e}");
    // seek without a track → InvalidState
    let e = eng.seek(100).unwrap_err();
    assert_eq!(e.kind, AudioErrorKind::InvalidState);
    let _ = info;
    eng.shutdown();
}

#[test]
fn all_decodable_formats_play_for_real() {
    let _g = lock();
    let eng = AudioEngine::new().expect("device");
    for name in ["tone_440_1s.wav", "sample_mp3.mp3", "sample_flac.flac", "sample_m4a.m4a", "sample_ogg.ogg", "sample_opus.opus"] {
        let info = eng.play(&fixture(name), 0).unwrap_or_else(|e| panic!("play {name}: {e}"));
        assert!(eng.is_playing(), "{name} playing");
        sleep(450);
        let p = eng.position_ms();
        assert!(p >= 180 && p <= info.duration_ms.max(2000), "{name}: position after ~450ms = {p} (duration {})", info.duration_ms);
        eprintln!("play {name}: codec={} dur={}ms pos@450ms={}ms", info.codec, info.duration_ms, p);
        eng.stop();
    }
    eng.shutdown();
}

#[test]
fn rapid_switching_is_responsive_and_never_reports_stale_ends() {
    let _g = lock();
    let tmp = std::env::temp_dir().join(format!("aero-audio-test-rapid-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let a = tmp.join("a.wav");
    let b = tmp.join("b.wav");
    write_wav(&a, 440.0, 2500, 44100, 2);
    write_wav(&b, 660.0, 2500, 48000, 2);
    let eng = AudioEngine::new().expect("device");
    let t0 = Instant::now();
    let mut last_gen = 0;
    for i in 0..50u32 {
        let (first, second) = if i % 2 == 0 { (&a, &b) } else { (&b, &a) };
        let info = eng.play(first, 0).unwrap_or_else(|e| panic!("iter {i}: {e}"));
        assert_eq!(info.generation, last_gen + 1, "generation increments");
        last_gen = info.generation;
        assert!(eng.is_playing());
        if i % 3 == 0 {
            eng.pause();
            assert!(!eng.is_playing());
            eng.resume().unwrap_or_else(|e| panic!("resume iter {i}: {e}"));
            assert!(eng.is_playing());
        }
        if i % 4 == 0 {
            eng.seek((i as u64 * 37) % 1800).unwrap_or_else(|e| panic!("seek iter {i}: {e}"));
        }
        // Pause briefly every few iterations so a stale stream would have time to end if it were leaking.
        if i % 7 == 0 {
            eng.pause();
            sleep(30);
            eng.resume().unwrap_or_else(|e| panic!("resume2 iter {i}: {e}"));
        }
    }
    let elapsed = t0.elapsed();
    assert!(elapsed < Duration::from_secs(25), "50 play cycles took {elapsed:?}");
    // Only events belonging to the current (last) generation may be relevant; no stale ends for older generations.
    sleep(120);
    let mut stale = 0;
    let cur = eng.generation();
    while let Some(ev) = eng.poll_event() {
        if let EngineEvent::TrackEnded { generation } = ev {
            if generation != cur {
                stale += 1;
            }
        }
    }
    assert_eq!(stale, 0, "stale TrackEnded events from superseded generations: {stale}");
    // Final state: still responsive on the current track.
    let info = eng.play(&second_track(&a, &b), 0).expect("final play");
    assert_eq!(info.generation, last_gen + 1);
    sleep(300);
    let p = eng.position_ms();
    assert!(p >= 120 && p < 2500, "final track advancing: {p}");
    eprintln!("50 rapid switches took {elapsed:?}; final position {p}ms");
    eng.stop();
    eng.shutdown();
    let _ = std::fs::remove_dir_all(&tmp);
}

fn second_track(a: &Path, b: &Path) -> PathBuf {
    if a.exists() {
        a.to_path_buf()
    } else {
        b.to_path_buf()
    }
}
