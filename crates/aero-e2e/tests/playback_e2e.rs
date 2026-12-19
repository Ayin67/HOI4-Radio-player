//! End-to-end playback tests through the real `AeroService` + real WASAPI
//! output engine. No mocks: every "playing" assertion is backed by the audio
//! device clock inside the audio callback.
//!
//! Run with:  pwsh -NoProfile -File scripts/cargo.ps1 "test -p aero-e2e --test playback_e2e -- --test-threads=1"

use std::time::{Duration, Instant};

use aero_core::ErrorCode;
use aero_e2e::*;
use serde_json::json;

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn import(h: &mut Harness, paths: &[&std::path::Path]) -> Vec<serde_json::Value> {
    let vals: Vec<String> = paths.iter().map(|p| p.to_string_lossy().to_string()).collect();
    let r = h.ok("library.importFiles", json!({"paths": vals}));
    assert_eq!(r["failed"].as_array().unwrap().len(), 0, "import failed: {}", short(&r));
    r["tracks"].as_array().unwrap().clone()
}

#[test]
fn play_pause_resume_seek_volume_and_stop_on_real_output() {
    let _g = audio_lock();
    let tmp = TempDir::new("controls");
    let a = tmp.join("library/a.wav");
    write_wav(&a, 440.0, 4000, 44100);
    let mut h = Harness::open(&tmp.join("data"));
    let tracks = import(&mut h, &[&a]);
    let id = tracks[0]["id"].as_str().unwrap().to_string();
    assert_eq!(tracks[0]["format"], "wav");
    assert!((tracks[0]["sampleRateHz"].as_u64().unwrap() as i64 - 44100).abs() <= 1);
    assert!(tracks[0]["durationMs"].as_u64().unwrap() >= 3900);

    // Audio device must really exist for this test.
    let caps = h.ok("app.getCapabilities", json!({}));
    assert_eq!(caps["audio"]["sharedMode"], true);
    assert_eq!(caps["audio"]["exclusiveMode"], false);
    assert_eq!(caps["audio"]["backend"], "wasapi-shared", "expected WASAPI shared backend: {}", short(&caps["audio"]));
    assert!(!caps["audio"]["deviceName"].as_str().unwrap().is_empty());

    // seek before anything is loaded -> conflict
    h.err("playback.seek", json!({"positionMs": 100}), ErrorCode::Conflict);

    // Play
    let st = h.ok("playback.play", json!({"trackIds": [id]}));
    assert_eq!(st["status"], "playing", "state: {}", short(&st));
    assert_eq!(st["trackId"], id);
    sleep(450);
    let st = h.ok("playback.getState", json!({}));
    let p1 = st["positionMs"].as_u64().unwrap();
    assert!(p1 >= 220 && p1 < 1600, "position after ~450ms should be in real time, got {p1}");

    // Pause freezes the clock
    let st = h.ok("playback.pause", json!({}));
    assert_eq!(st["status"], "paused");
    let paused_at = st["positionMs"].as_u64().unwrap();
    assert!(paused_at >= p1 && paused_at < p1 + 250, "pause pos {paused_at} vs prior {p1}");
    sleep(350);
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["status"], "paused");
    assert_eq!(st["positionMs"].as_u64().unwrap(), paused_at, "position must freeze while paused");
    // pause is idempotent
    let st2 = h.ok("playback.pause", json!({}));
    assert_eq!(st2["positionMs"].as_u64().unwrap(), paused_at);

    // Resume continues from the paused position
    let t0 = Instant::now();
    let st = h.ok("playback.resume", json!({}));
    assert_eq!(st["status"], "playing");
    sleep(420);
    let st = h.ok("playback.getState", json!({}));
    let p2 = st["positionMs"].as_u64().unwrap();
    assert!(t0.elapsed().as_millis() >= 420);
    assert!(p2 >= paused_at + 200, "resume should advance from {paused_at}, got {p2}");

    // Seek while playing: lands close to target and keeps advancing
    let st = h.ok("playback.seek", json!({"positionMs": 2400}));
    assert_eq!(st["status"], "playing");
    let landed = st["positionMs"].as_u64().unwrap();
    assert!((landed as i64 - 2400).abs() <= 120, "seek landed at {landed}");
    sleep(350);
    let st = h.ok("playback.getState", json!({}));
    let p3 = st["positionMs"].as_u64().unwrap();
    assert!(p3 > landed + 120 && p3 < 3600, "position after seek+350ms: {p3}");

    // Seek while paused: position updates immediately, stays frozen, resumes from there
    let st = h.ok("playback.pause", json!({}));
    assert_eq!(st["status"], "paused");
    let st = h.ok("playback.seek", json!({"positionMs": 600}));
    let at600 = st["positionMs"].as_u64().unwrap();
    assert!((at600 as i64 - 600).abs() <= 120, "paused seek landed at {at600}");
    sleep(250);
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["positionMs"].as_u64().unwrap(), at600);
    let st = h.ok("playback.resume", json!({}));
    assert_eq!(st["status"], "playing");
    sleep(380);
    let st = h.ok("playback.getState", json!({}));
    let p4 = st["positionMs"].as_u64().unwrap();
    assert!(p4 >= at600 + 150, "resume after paused-seek: at600={at600}, now {p4}");

    // Seek clamping beyond duration
    let st = h.ok("playback.seek", json!({"positionMs": 999_999}));
    let clamped = st["positionMs"].as_u64().unwrap();
    assert!(clamped >= 3800 && clamped <= 4001, "seek clamped to end: {clamped}");
    // Seeking to the very end must not hang or crash; resume behaviour is defined: natural end will fire soon.
    let _ = h.pump();

    // Volume / mute
    let st = h.ok("playback.setVolume", json!({"volume": 0.35}));
    assert!((st["volume"].as_f64().unwrap() - 0.35).abs() < 1e-4);
    h.err("playback.setVolume", json!({"volume": 1.5}), ErrorCode::InvalidParams);
    h.err("playback.setVolume", json!({"volume": -0.1}), ErrorCode::InvalidParams);
    h.err("playback.setVolume", json!({"volume": "loud"}), ErrorCode::InvalidParams);
    let st = h.ok("playback.setMuted", json!({"muted": true}));
    assert_eq!(st["muted"], true);
    let st = h.ok("playback.setMuted", json!({"muted": false}));
    assert_eq!(st["muted"], false);

    // Stop
    let st = h.ok("playback.stop", json!({}));
    assert_eq!(st["status"], "stopped");
    assert_eq!(st["positionMs"], 0);
    assert_eq!(st["trackId"], id, "current selection is kept after stop");
    sleep(200);
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["status"], "stopped");
    assert_eq!(st["positionMs"], 0);

    // Events were pushed through pump
    assert!(h.count_events("state.changed") >= 5, "state.changed events expected");
    assert!(h.count_events("playback.progress") >= 3, "progress events expected, got {}", h.count_events("playback.progress"));
    let ev = h.last_event("playback.progress").unwrap();
    assert!(ev.data.get("positionMs").is_some() && ev.data.get("trackId").is_some());
    // Every state.changed payload is a full AppState snapshot.
    let sc = h.last_event("state.changed").unwrap();
    for k in ["revision", "playback", "queue", "view", "auth", "settings"] {
        assert!(sc.data.get(k).is_some(), "state.changed missing {k}");
    }
    h.close();
}

#[test]
fn natural_end_advances_modes_and_counts_real_listening() {
    let _g = audio_lock();
    let tmp = TempDir::new("modes");
    let a = tmp.join("lib/a.wav");
    let b = tmp.join("lib/b.wav");
    write_wav(&a, 440.0, 700, 44100);
    write_wav(&b, 660.0, 700, 44100);
    let mut h = Harness::open(&tmp.join("data"));
    let tracks = import(&mut h, &[&a, &b]);
    let ida = tracks[0]["id"].as_str().unwrap().to_string();
    let idb = tracks[1]["id"].as_str().unwrap().to_string();

    // --- sequential: a then b then stop
    let st = h.ok("playback.play", json!({"trackIds": [ida, idb]}));
    assert_eq!(st["status"], "playing");
    assert_eq!(st["trackId"], ida);
    let st = wait_state(&mut h, 4000, |s| s["status"] == "stopped");
    assert_eq!(st["trackId"], idb, "sequential ends on the last track");
    assert!(st["positionMs"].as_u64().unwrap() >= 600);
    // Both tracks were really rendered to their end: counted once each.
    let ta = h.ok("library.getTrack", json!({"trackId": ida}));
    let tb = h.ok("library.getTrack", json!({"trackId": idb}));
    assert_eq!(ta["playCount"], 1, "track a count: {}", short(&ta));
    assert_eq!(tb["playCount"], 1, "track b count: {}", short(&tb));
    assert!(ta["playedMs"].as_u64().unwrap() >= 550, "playedMs a = {}", ta["playedMs"]);
    assert!(tb["playedMs"].as_u64().unwrap() >= 550);
    let hist = h.ok("history.list", json!({}));
    assert_eq!(hist["total"], 2, "two completed history rows: {}", short(&hist));
    assert_eq!(hist["items"][0]["completed"], true);
    assert_eq!(hist["items"][0]["trackId"], idb, "latest first");
    assert_eq!(hist["items"][1]["trackId"], ida);
    assert!(h.count_events("playback.progress") > 0);
    assert!(h.count_events("playback.error") == 0);

    // --- repeatOne: same track repeats on natural end
    h.ok("playback.setMode", json!({"mode": "repeatOne"}));
    let st = h.ok("playback.play", json!({"trackIds": [ida, idb]}));
    assert_eq!(st["status"], "playing");
    assert_eq!(st["trackId"], ida);
    // wait until it has been started at least 3 times (initial + 2 repeats)
    let t0 = Instant::now();
    loop {
        let t = h.ok("library.getTrack", json!({"trackId": ida}));
        if t["playCount"].as_u64().unwrap() >= 3 {
            break;
        }
        assert!(t0.elapsed().as_millis() < 6000, "repeatOne did not repeat: {}", short(&t));
        sleep(80);
    }
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["status"], "playing");
    assert_eq!(st["trackId"], ida, "repeatOne keeps the same track");
    assert_eq!(st["mode"], "repeatOne");
    // manual next moves to another track even in repeatOne
    let st = h.ok("playback.next", json!({}));
    assert_eq!(st["trackId"], idb, "manual next leaves the repeated track");
    assert_eq!(st["status"], "playing");

    // --- repeatAll wraps around
    h.ok("playback.setMode", json!({"mode": "repeatAll"}));
    let before_a = h.ok("library.getTrack", json!({"trackId": ida}))["playCount"].as_u64().unwrap();
    let before_b = h.ok("library.getTrack", json!({"trackId": idb}))["playCount"].as_u64().unwrap();
    let t0 = Instant::now();
    loop {
        let ta = h.ok("library.getTrack", json!({"trackId": ida}))["playCount"].as_u64().unwrap();
        let tb = h.ok("library.getTrack", json!({"trackId": idb}))["playCount"].as_u64().unwrap();
        if ta > before_a && tb > before_b {
            break;
        }
        assert!(t0.elapsed().as_millis() < 7000, "repeatAll did not wrap: a {before_a}->{ta}, b {before_b}->{tb}");
        sleep(80);
    }
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["status"], "playing");

    // --- prev / next behaviour while playing and stopped
    let st = h.ok("playback.stop", json!({}));
    assert_eq!(st["status"], "stopped");
    h.ok("playback.setMode", json!({"mode": "sequential"}));
    let st = h.ok("playback.next", json!({}));
    assert_eq!(st["status"], "stopped", "next while stopped only moves selection");
    let st = h.ok("playback.prev", json!({}));
    assert_eq!(st["status"], "stopped", "prev while stopped only moves selection");
    // empty queue: next/prev are safe no-ops; resume is a conflict
    h.ok("queue.clear", json!({}));
    let st = h.ok("playback.next", json!({}));
    assert_eq!(st["status"], "stopped");
    let st = h.ok("playback.prev", json!({}));
    assert_eq!(st["status"], "stopped");
    h.err("playback.resume", json!({}), ErrorCode::Conflict);
    h.close();
}

#[test]
fn corrupt_and_missing_files_are_skipped_without_crashing() {
    let _g = audio_lock();
    let tmp = TempDir::new("faults");
    let lib = tmp.join("lib");
    let g1 = lib.join("g1.wav");
    let g2 = lib.join("g2.wav");
    let g3 = lib.join("g3.wav");
    write_wav(&g1, 440.0, 1500, 44100);
    write_wav(&g2, 550.0, 1500, 44100);
    write_wav(&g3, 660.0, 1500, 44100);
    let mut h = Harness::open(&tmp.join("data"));
    // A corrupt file cannot even be imported; the rest still succeed.
    let bad = lib.join("broken.mp3");
    std::fs::write(&bad, b"this is definitely not an mp3 stream 0123456789").unwrap();
    let r = h.ok("library.importFiles", json!({"paths": [g1.to_string_lossy(), bad.to_string_lossy(), g2.to_string_lossy(), g3.to_string_lossy()]}));
    assert_eq!(r["imported"], 3, "3 good imports: {}", short(&r));
    assert_eq!(r["failed"].as_array().unwrap().len(), 1);
    assert_eq!(r["failed"][0]["path"].as_str().unwrap(), bad.to_string_lossy());
    let tracks = r["tracks"].as_array().unwrap().clone();
    let id1 = tracks[0]["id"].as_str().unwrap().to_string();
    let id2 = tracks[1]["id"].as_str().unwrap().to_string();
    let id3 = tracks[2]["id"].as_str().unwrap().to_string();

    // g1 becomes undecodable after import (same path, garbage bytes).
    std::fs::write(&g1, vec![0xABu8; 4096]).unwrap();
    let st = h.ok("playback.play", json!({"trackIds": [id1, id2], "startIndex": 0}));
    assert_eq!(st["status"], "playing", "should have auto-skipped to g2: {}", short(&st));
    assert_eq!(st["trackId"], id2);
    let ev = h.last_event("playback.error").expect("playback.error event for g1").clone();
    assert_eq!(ev.data["trackId"], id1);
    assert_eq!(ev.data["code"], "decode_failed");
    assert!(ev.data["message"].as_str().unwrap().len() > 3);
    let st = h.state();
    assert_eq!(st["playback"]["error"]["autoSkipped"], true, "state.playback.error: {}", short(&st["playback"]["error"]));
    assert_eq!(st["playback"]["error"]["trackId"], id1);
    assert_eq!(st["playback"]["error"]["code"], "decode_failed");
    // The broken track got no play count.
    let t1 = h.ok("library.getTrack", json!({"trackId": id1}));
    assert_eq!(t1["playCount"], 0);
    assert_eq!(t1["playedMs"], 0);
    h.ok("playback.stop", json!({}));

    // All candidates bad: g1 garbage + g2 deleted after import.
    std::fs::remove_file(&g2).unwrap();
    let e = h.err("playback.play", json!({"trackIds": [id1, id2], "startIndex": 0}), ErrorCode::DecodeFailed);
    assert_eq!(e.details.as_ref().unwrap()["failures"], 2, "details: {:?}", e.details);
    let st = h.state();
    assert_eq!(st["playback"]["status"], "error");
    assert!(st["playback"]["error"]["code"].as_str().is_some());
    // The engine is still alive: a good track plays right after.
    let st = h.ok("playback.play", json!({"trackIds": [id3]}));
    assert_eq!(st["status"], "playing");
    assert_eq!(st["trackId"], id3);
    assert!(st["error"].is_null());
    let st = wait_state(&mut h, 4000, |s| s["status"] == "stopped");
    assert_eq!(st["trackId"], id3);
    let t3 = h.ok("library.getTrack", json!({"trackId": id3}));
    assert_eq!(t3["playCount"], 1);

    // Missing-at-start (deleted file, still marked available in DB) -> track_unavailable.
    std::fs::remove_file(&g3).unwrap();
    let e = h.err("playback.play", json!({"trackIds": [id3]}), ErrorCode::TrackUnavailable);
    assert!(e.message.contains("missing") || e.message.contains("unavailable") || e.message.contains("not found"), "msg: {}", e.message);
    let st = h.state();
    assert_eq!(st["playback"]["status"], "error");

    // Failure cap: with maxConsecutiveFailures=1 the first failure stops immediately.
    h.ok("settings.update", json!({"patch": {"library": {"maxConsecutiveFailures": 1}}}));
    // Make g3 playable again via a fresh file & rescan of the folder not needed: import a new file g4
    let g4 = lib.join("g4.wav");
    write_wav(&g4, 440.0, 800, 44100);
    let r = h.ok("library.importFiles", json!({"paths": [g4.to_string_lossy()]}));
    let id4 = r["tracks"][0]["id"].as_str().unwrap().to_string();
    let e = h.err("playback.play", json!({"trackIds": [id1, id4], "startIndex": 0}), ErrorCode::DecodeFailed);
    let d = e.details.as_ref().unwrap();
    assert_eq!(d["failures"], 1, "cap respected: {:?}", d);
    assert_eq!(d["maxConsecutiveFailures"], 1);
    let t4 = h.ok("library.getTrack", json!({"trackId": id4}));
    assert_eq!(t4["playCount"], 0, "g4 must not have been started after the cap");
    // lifting the cap lets it skip again
    h.ok("settings.update", json!({"patch": {"library": {"maxConsecutiveFailures": 8}}}));
    let st = h.ok("playback.play", json!({"trackIds": [id1, id4], "startIndex": 0}));
    assert_eq!(st["trackId"], id4);
    assert_eq!(st["status"], "playing");
    h.ok("playback.stop", json!({}));
    h.close();
}

#[test]
fn counter_threshold_only_counts_real_listened_time() {
    let _g = audio_lock();
    let tmp = TempDir::new("counts");
    let long = tmp.join("lib/long6s.wav");
    write_wav(&long, 440.0, 6000, 44100); // threshold = min(30s, max(1s, 3s)) = 3s
    let mut h = Harness::open(&tmp.join("data"));
    let tracks = import(&mut h, &[&long]);
    let id = tracks[0]["id"].as_str().unwrap().to_string();
    let st = h.ok("playback.play", json!({"trackIds": [id]}));
    assert_eq!(st["status"], "playing");
    sleep(600);
    let st = h.ok("playback.stop", json!({}));
    assert_eq!(st["status"], "stopped");
    let t = h.ok("library.getTrack", json!({"trackId": id}));
    assert_eq!(t["playCount"], 0, "listening ~0.6s of a 6s track must not count as a play");
    let played = t["playedMs"].as_u64().unwrap();
    assert!(played >= 350 && played < 1500, "real playedMs recorded: {played}");
    let hist = h.ok("history.list", json!({}));
    assert_eq!(hist["total"], 1);
    assert_eq!(hist["items"][0]["completed"], false);
    assert!(hist["items"][0]["listenedMs"].as_u64().unwrap() >= 350);

    // Now listen past the 3s threshold: count increments exactly once.
    let st = h.ok("playback.play", json!({}));
    assert_eq!(st["status"], "playing");
    sleep(3400);
    let t = h.ok("library.getTrack", json!({"trackId": id}));
    assert_eq!(t["playCount"], 1, "counted after >=3s real listening: {}", short(&t));
    h.ok("playback.stop", json!({}));
    let t = h.ok("library.getTrack", json!({"trackId": id}));
    assert_eq!(t["playCount"], 1, "still exactly one count for one session");
    let played2 = t["playedMs"].as_u64().unwrap();
    assert!(played2 >= 3200, "accumulated real playback: {played2}");
    // history has two sessions; latest listened time >= 3.2s
    let hist = h.ok("history.list", json!({}));
    assert_eq!(hist["total"], 2);
    assert!(hist["items"][0]["listenedMs"].as_u64().unwrap() >= 3100);
    h.close();
}

#[test]
fn rapid_switching_does_not_deadlock_or_desync() {
    let _g = audio_lock();
    let tmp = TempDir::new("rapid");
    let a = tmp.join("lib/a.wav");
    let b = tmp.join("lib/b.wav");
    write_wav(&a, 440.0, 2500, 44100);
    write_wav(&b, 660.0, 2500, 48000);
    let mut h = Harness::open(&tmp.join("data"));
    let tracks = import(&mut h, &[&a, &b]);
    let ida = tracks[0]["id"].as_str().unwrap().to_string();
    let idb = tracks[1]["id"].as_str().unwrap().to_string();
    let t0 = Instant::now();
    for i in 0..50u64 {
        let (first, second) = if i % 2 == 0 { (&ida, &idb) } else { (&idb, &ida) };
        let st = h.ok("playback.play", json!({"trackIds": [first, second], "startIndex": 0}));
        assert_eq!(st["status"], "playing", "iter {i}");
        assert_eq!(st["trackId"], first.as_str(), "iter {i}");
        h.ok("playback.getState", json!({}));
        if i % 3 == 0 {
            let st = h.ok("playback.pause", json!({}));
            assert_eq!(st["status"], "paused");
            let st = h.ok("playback.resume", json!({}));
            assert_eq!(st["status"], "playing");
        }
        h.ok("playback.seek", json!({"positionMs": (i * 41) % 2000}));
        if i % 5 == 0 {
            h.ok("playback.next", json!({}));
            h.ok("playback.prev", json!({}));
        }
        let _ = h.pump();
        if t0.elapsed().as_secs() > 25 {
            panic!("rapid switching is too slow at iteration {i}");
        }
    }
    let elapsed = t0.elapsed();
    assert!(elapsed.as_secs_f64() < 25.0, "50 rapid switch cycles took {:?}", elapsed);
    // Final state consistent: stop then play the queue again.
    let st = h.ok("playback.stop", json!({}));
    assert_eq!(st["status"], "stopped");
    let st = h.ok("playback.play", json!({}));
    assert_eq!(st["status"], "playing");
    sleep(500);
    let st = h.ok("playback.getState", json!({}));
    let pos = st["positionMs"].as_u64().unwrap();
    assert!(pos >= 250, "still renders after stress: pos {pos}");
    let state = h.state();
    assert_eq!(state["queue"]["items"].as_array().unwrap().len(), 2, "queue.set semantics kept length 2");
    assert_eq!(state["queue"]["currentIndex"], 0);
    assert_eq!(state["playback"]["trackId"], state["queue"]["items"][0]["trackId"]);
    h.close();
}

#[test]
fn truncated_mp3_is_rejected_without_hanging_at_playing_pos_zero() {
    let _g = audio_lock();
    let tmp = TempDir::new("trunc-mp3");
    let full = tmp.join("lib/full.mp3");
    let trunc_800 = tmp.join("lib/trunc_800.mp3");
    copy_fixture("sample_mp3.mp3", &full);
    let bytes = std::fs::read(&full).unwrap();
    // Keep ID3 header + <1 MP3 audio frame (~800 bytes total)
    let cut = 800usize.min(bytes.len() / 3);
    std::fs::write(&trunc_800, &bytes[..cut]).unwrap();

    let mut h = Harness::open(&tmp.join("data"));
    let r = h.ok(
        "library.importFiles",
        json!({"paths": [trunc_800.to_string_lossy()]}),
    );
    if r["imported"].as_u64().unwrap_or(0) == 1 {
        let tid = r["tracks"][0]["id"].as_str().unwrap().to_string();
        let err = h
            .call("playback.play", json!({"trackIds": [tid]}))
            .expect_err("truncated 800B MP3 must fail playback rather than hanging at playing pos=0");
        assert!(
            matches!(err.code, ErrorCode::DecodeFailed | ErrorCode::TrackUnavailable),
            "unexpected error code for truncated mp3: {:?}",
            err.code
        );
    }
    h.close();
}
