//! Restart / state restore end-to-end tests: queue, current track, paused
//! position, volume, mute, repeat/shuffle mode survive a full service restart,
//! and resuming after restart really continues rendering from the saved point.
//!
//! Run: ... "test -p aero-e2e --test restore_e2e -- --test-threads=1"

use std::time::Duration;

use aero_e2e::*;
use serde_json::json;

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[test]
fn queue_position_volume_mute_and_mode_survive_restart_and_resume_really_continues() {
    let _g = audio_lock();
    let tmp = TempDir::new("restore");
    let lib = tmp.join("lib");
    let mut paths = Vec::new();
    for (i, n) in ["a", "b", "c"].iter().enumerate() {
        let p = lib.join(format!("{n}.wav"));
        write_wav(&p, 330.0 + i as f32 * 110.0, 6000, 44100);
        paths.push(p);
    }
    let data = tmp.join("data");
    let mut h = Harness::open(&data);
    let vals: Vec<String> = paths.iter().map(|p| p.to_string_lossy().to_string()).collect();
    let r = h.ok("library.importFiles", json!({"paths": vals}));
    let ids: Vec<String> = r["tracks"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap().to_string()).collect();
    let (a, b, c) = (&ids[0], &ids[1], &ids[2]);

    // Build a rich playback state: playing -> paused -> seek -> volume/mute/mode -> queue.add
    let st = h.ok("playback.play", json!({"trackIds": [a, b], "startIndex": 0}));
    assert_eq!(st["status"], "playing");
    sleep(500);
    let st = h.ok("playback.pause", json!({}));
    assert_eq!(st["status"], "paused");
    let st = h.ok("playback.seek", json!({"positionMs": 1500}));
    let paused_at = st["positionMs"].as_u64().unwrap();
    assert!((paused_at as i64 - 1500).abs() <= 120, "paused seek landed {paused_at}");
    h.ok("playback.setVolume", json!({"volume": 0.42}));
    h.ok("playback.setMuted", json!({"muted": true}));
    h.ok("playback.setMode", json!({"mode": "repeatAll"}));
    h.ok("queue.add", json!({"trackIds": [c]}));
    let before = h.state();
    assert_eq!(before["playback"]["status"], "paused");
    assert_eq!(before["playback"]["mode"], "repeatAll");
    assert_eq!(before["queue"]["mode"], "repeatAll");
    assert_eq!(before["queue"]["items"].as_array().unwrap().len(), 3);
    assert_eq!(before["playback"]["trackId"], a.as_str());
    // Shutdown does not lose anything: drop the harness (service shutdown).
    h.close();

    // ---- Simulated app restart #1: previous session was PAUSED at ~1500ms
    let mut h = Harness::open(&data);
    let st = h.state();
    assert_eq!(st["playback"]["status"], "paused", "restored as paused: {}", short(&st["playback"]));
    assert_eq!(st["playback"]["trackId"], a.as_str());
    let restored_pos = st["playback"]["positionMs"].as_u64().unwrap();
    assert!((restored_pos as i64 - paused_at as i64).abs() <= 80, "position restored: saved {paused_at}, got {restored_pos}");
    assert!((st["playback"]["volume"].as_f64().unwrap() - 0.42).abs() < 1e-4, "volume restored: {}", st["playback"]["volume"]);
    assert_eq!(st["playback"]["muted"], true, "mute restored");
    assert_eq!(st["playback"]["mode"], "repeatAll");
    assert_eq!(st["queue"]["mode"], "repeatAll");
    assert_eq!(st["queue"]["currentIndex"], 0);
    assert_eq!(st["queue"]["canUndo"], false, "undo stack is intentionally in-memory only");
    let qids: Vec<&str> = st["queue"]["items"].as_array().unwrap().iter().map(|i| i["trackId"].as_str().unwrap()).collect();
    assert_eq!(qids, vec![a.as_str(), b.as_str(), c.as_str()]);
    assert!(st["queue"]["items"][0]["track"].is_object(), "queue view resolves tracks");
    // Reopen must not start audio by itself.
    sleep(300);
    let p0 = h.ok("playback.getState", json!({}))["positionMs"].as_u64().unwrap();
    assert_eq!(p0, restored_pos, "restored paused state is silent and frozen");

    // Resume after restart: engine loads the file at the saved position and renders on.
    let st = h.ok("playback.resume", json!({}));
    assert_eq!(st["status"], "playing", "resume after restart: {}", short(&st));
    sleep(500);
    let st = h.ok("playback.getState", json!({}));
    let pos = st["positionMs"].as_u64().unwrap();
    assert!(pos >= restored_pos + 250 && pos < restored_pos + 1300, "resumed from restored position {restored_pos}, now {pos}");
    assert_eq!(st["trackId"], a.as_str());

    // While playing: close abruptly (no pause). persisted active=true with live position.
    let saved_live = st["positionMs"].as_u64().unwrap();
    h.close();

    // ---- Simulated app restart #2: previous session was PLAYING -> restored as paused at last position
    let mut h = Harness::open(&data);
    let st = h.state();
    assert_eq!(st["playback"]["status"], "paused", "previously-playing session restores paused (does not auto-blast audio)");
    assert_eq!(st["playback"]["trackId"], a.as_str());
    let pos2 = st["playback"]["positionMs"].as_u64().unwrap();
    assert!(pos2 >= saved_live.saturating_sub(120) && pos2 <= saved_live + 400, "saved live {saved_live}, restored {pos2}");
    assert_eq!(st["queue"]["items"].as_array().unwrap().len(), 3);
    sleep(250);
    let pos3 = h.ok("playback.getState", json!({}))["positionMs"].as_u64().unwrap();
    assert_eq!(pos3, pos2, "no hidden progress while restored-paused");

    // Switch to shuffle, verify it persists too.
    let st = h.ok("playback.setMode", json!({"mode": "shuffle"}));
    assert_eq!(st["mode"], "shuffle");
    let q = h.ok("queue.get", json!({}));
    assert_eq!(q["mode"], "shuffle");
    let shuffle_order = h.ok("playback.next", json!({}));
    assert!(shuffle_order["status"].is_string());
    h.close();

    // ---- Restart #3: shuffle mode survives; a new shuffle cycle is usable.
    let mut h = Harness::open(&data);
    let st = h.state();
    assert_eq!(st["playback"]["mode"], "shuffle");
    assert_eq!(st["queue"]["mode"], "shuffle");
    assert_eq!(st["playback"]["status"], "paused");
    assert_eq!(st["queue"]["items"].as_array().unwrap().len(), 3);
    assert_eq!(st["settings"]["ui"]["theme"], "system", "defaults untouched");
    // volume/mute still persisted
    assert!((st["playback"]["volume"].as_f64().unwrap() - 0.42).abs() < 1e-4);
    assert_eq!(st["playback"]["muted"], true);
    let cur = st["playback"]["trackId"].as_str().unwrap().to_string();
    let st = h.ok("playback.resume", json!({}));
    assert_eq!(st["status"], "playing");
    let st = h.ok("playback.next", json!({}));
    assert_eq!(st["status"], "playing");
    let next_track = st["trackId"].as_str().unwrap().to_string();
    assert_ne!(next_track, cur, "manual next in shuffle moves to another track");
    sleep(350);
    let st = h.ok("playback.getState", json!({}));
    assert!(st["positionMs"].as_u64().unwrap() >= 150, "audio really playing after shuffle restore: {}", st["positionMs"]);
    h.close();

    // ---- Restart #4: stopped state persists as stopped (stop clears playback position).
    let mut h = Harness::open(&data);
    h.ok("playback.stop", json!({}));
    let st = h.state();
    assert_eq!(st["playback"]["status"], "stopped");
    h.close();
    let mut h = Harness::open(&data);
    let st = h.state();
    assert_eq!(st["playback"]["status"], "stopped", "stopped session restores stopped: {}", short(&st["playback"]));
    assert_eq!(st["playback"]["positionMs"], 0);
    assert_eq!(st["queue"]["items"].as_array().unwrap().len(), 3, "queue survives even when stopped");
    assert_eq!(st["playback"]["trackId"], st["queue"]["items"][st["queue"]["currentIndex"].as_u64().unwrap() as usize]["trackId"]);
    // And pressing play starts the current track.
    let st = h.ok("playback.play", json!({}));
    assert_eq!(st["status"], "playing");
    h.ok("playback.stop", json!({}));
    h.close();
}

#[test]
fn restored_paused_track_with_deleted_file_fails_cleanly_on_resume() {
    let _g = audio_lock();
    let tmp = TempDir::new("restore-missing");
    let p = tmp.join("lib/gone.wav");
    write_wav(&p, 440.0, 3000, 44100);
    let data = tmp.join("data");
    let mut h = Harness::open(&data);
    let r = h.ok("library.importFiles", json!({"paths": [p.to_string_lossy()]}));
    let id = r["tracks"][0]["id"].as_str().unwrap().to_string();
    h.ok("playback.play", json!({"trackIds": [id]}));
    sleep(300);
    h.ok("playback.pause", json!({}));
    h.close();
    // File disappears while the app is closed.
    std::fs::remove_file(&p).unwrap();
    let mut h = Harness::open(&data);
    let st = h.state();
    assert_eq!(st["playback"]["status"], "paused");
    assert_eq!(st["playback"]["trackId"], id.as_str());
    // Resume fails cleanly (no panic / no hang); state reflects an error, not fake Playing.
    let e = h.call("playback.resume", json!({})).unwrap_err();
    assert_eq!(e.code, aero_core::ErrorCode::TrackUnavailable, "err: {e}");
    let st = h.state();
    assert_eq!(st["playback"]["status"], "error");
    assert_eq!(st["playback"]["error"]["code"], "track_unavailable");
    assert_eq!(st["playback"]["error"]["trackId"], id.as_str());
    assert!(h.count_events("playback.error") >= 1);
    // A restart after the failed resume still restores the queue (not bricked).
    h.close();
    let mut h = Harness::open(&data);
    let st = h.state();
    assert_eq!(st["queue"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(st["playback"]["status"], "stopped", "failed session doesn't restore as active");
    h.close();
}
