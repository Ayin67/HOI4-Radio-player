//! End-to-end queue operations with real audio: add / playNext / move /
//! remove-current / clear / undo / jump across playing, paused and stopped states.
//! Run:  ... "test -p aero-e2e --test queue_e2e -- --test-threads=1"

use std::time::Duration;

use aero_core::ErrorCode;
use aero_e2e::*;
use serde_json::{json, Value};

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn names(h: &mut Harness) -> Vec<String> {
    let items = h.ok("queue.get", json!({}))["items"].as_array().unwrap().clone();
    items
        .iter()
        .map(|i| {
            let p = i["track"]["filePath"].as_str().unwrap_or("");
            let f = p.rsplit(['/', '\\']).next().unwrap_or(p);
            f.trim_end_matches(".wav").to_string()
        })
        .collect()
}

fn cur_index(h: &mut Harness) -> Option<u64> {
    h.ok("queue.get", json!({}))["currentIndex"].as_u64()
}

fn import_all(h: &mut Harness, paths: &[&std::path::Path]) -> Vec<String> {
    let vals: Vec<String> = paths.iter().map(|p| p.to_string_lossy().to_string()).collect();
    let r = h.ok("library.importFiles", json!({"paths": vals}));
    assert_eq!(r["failed"].as_array().unwrap().len(), 0, "{}", short(&r));
    r["tracks"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap().to_string()).collect()
}

fn playing_track(h: &mut Harness) -> (String, String) {
    let st = h.ok("playback.getState", json!({}));
    (st["status"].as_str().unwrap().to_string(), st["trackId"].as_str().unwrap_or("").to_string())
}

#[test]
fn queue_atomic_operations_follow_playback_state() {
    let _g = audio_lock();
    let tmp = TempDir::new("queueops");
    let lib = tmp.join("lib");
    let mut ids: Vec<String> = Vec::new();
    for (i, name) in ["a", "b", "c", "d", "e", "f"].iter().enumerate() {
        let p = lib.join(format!("{name}.wav"));
        write_wav(&p, 330.0 + i as f32 * 55.0, 4000, 44100);
        ids.push(p.to_string_lossy().to_string());
    }
    let refs: Vec<&std::path::Path> = ids.iter().map(|s| std::path::Path::new(s)).collect();
    let mut h = Harness::open(&tmp.join("data"));
    let ids = import_all(&mut h, &refs);
    let (a, b, c, d, e, f) = (&ids[0], &ids[1], &ids[2], &ids[3], &ids[4], &ids[5]);

    // empty-state errors
    h.err("queue.undo", json!({}), ErrorCode::Conflict);
    h.err("queue.remove", json!({"index": 0}), ErrorCode::InvalidParams);
    h.err("queue.move", json!({"from": 0, "to": 1}), ErrorCode::InvalidParams);
    h.err("queue.jump", json!({"index": 0}), ErrorCode::InvalidParams);
    h.err("queue.set", json!({"trackIds": [a], "startIndex": 5}), ErrorCode::InvalidParams);
    h.err("queue.set", json!({"trackIds": "nope"}), ErrorCode::InvalidParams);

    // queue.set replaces the queue and stops any playback
    let q = h.ok("queue.set", json!({"trackIds": [a, b, c, d]}));
    assert_eq!(q["items"].as_array().unwrap().len(), 4);
    assert_eq!(q["currentIndex"], 0);
    assert_eq!(q["canUndo"], true);
    assert_eq!(h.playback()["status"], "stopped");
    assert_eq!(names(&mut h), vec!["a", "b", "c", "d"]);

    // play (resumes from current, stopped -> from 0)
    let st = h.ok("playback.play", json!({}));
    assert_eq!(st["status"], "playing");
    assert_eq!(st["trackId"], *a);
    sleep(350);
    let pos_a = h.ok("playback.getState", json!({}))["positionMs"].as_u64().unwrap();
    assert!(pos_a >= 150, "a is really playing: {pos_a}");

    // playNext (插播下一首) inserts right after current without interrupting playback
    let q = h.ok("queue.playNext", json!({"trackIds": [e]}));
    assert_eq!(names(&mut h), vec!["a", "e", "b", "c", "d"]);
    assert_eq!(q["currentIndex"], 0);
    let (status, tid) = playing_track(&mut h);
    assert_eq!(status, "playing");
    assert_eq!(tid, *a, "inserting must not interrupt the current track");
    sleep(250);
    let pos_a2 = h.ok("playback.getState", json!({}))["positionMs"].as_u64().unwrap();
    assert!(pos_a2 > pos_a + 100, "a kept playing: {pos_a} -> {pos_a2}");

    // next -> plays the inserted track
    let st = h.ok("playback.next", json!({}));
    assert_eq!(st["status"], "playing");
    assert_eq!(st["trackId"], *e);
    sleep(300);

    // add (稍后播放) appends to the end, does not disturb playback
    h.ok("queue.add", json!({"trackIds": [f]}));
    assert_eq!(names(&mut h), vec!["a", "e", "b", "c", "d", "f"]);
    assert_eq!(cur_index(&mut h), Some(1));
    let (status, tid) = playing_track(&mut h);
    assert_eq!((status.as_str(), tid.as_str()), ("playing", e.as_str()));

    // move a from index 0 to index 3: current (e) follows its uid
    let q = h.ok("queue.move", json!({"from": 0, "to": 3}));
    assert_eq!(names(&mut h), vec!["e", "b", "c", "a", "d", "f"]);
    assert_eq!(q["currentIndex"], 0);
    let (status, tid) = playing_track(&mut h);
    assert_eq!((status.as_str(), tid.as_str()), ("playing", e.as_str()));
    let pos_before = h.ok("playback.getState", json!({}))["positionMs"].as_u64().unwrap();
    assert!(pos_before >= 250, "e is mid-play: {pos_before}");
    // invalid moves leave the queue untouched
    h.err("queue.move", json!({"from": 0, "to": 99}), ErrorCode::InvalidParams);
    h.err("queue.move", json!({"from": 99, "to": 0}), ErrorCode::InvalidParams);
    assert_eq!(names(&mut h), vec!["e", "b", "c", "a", "d", "f"]);

    // removing a non-current item keeps playback untouched
    h.ok("queue.remove", json!({"index": 5})); // f
    assert_eq!(names(&mut h), vec!["e", "b", "c", "a", "d"]);
    assert_eq!(playing_track(&mut h), ("playing".into(), e.clone()));

    // removing the current (playing) item automatically plays its successor (b)
    let q = h.ok("queue.remove", json!({"index": 0}));
    assert_eq!(names(&mut h), vec!["b", "c", "a", "d"]);
    assert_eq!(q["currentIndex"], 0);
    let (status, tid) = playing_track(&mut h);
    assert_eq!((status.as_str(), tid.as_str()), ("playing", b.as_str()), "removing current advances playback");
    let t_e = h.ok("library.getTrack", json!({"trackId": e}));
    assert!(t_e["playedMs"].as_u64().unwrap() >= 300, "e's real listening time was flushed on removal: {}", short(&t_e));

    // undo restores the removed item and the previous current (e) -> plays e again
    let q = h.ok("queue.undo", json!({}));
    assert_eq!(names(&mut h), vec!["e", "b", "c", "a", "d"]);
    assert_eq!(q["currentIndex"], 0);
    let (status, tid) = playing_track(&mut h);
    assert_eq!((status.as_str(), tid.as_str()), ("playing", e.as_str()), "undo while playing syncs playback to restored current");
    sleep(200);

    // pause, then remove the current item -> successor loaded PAUSED at 0
    let st = h.ok("playback.pause", json!({}));
    assert_eq!(st["status"], "paused");
    let q = h.ok("queue.remove", json!({"index": 0}));
    assert_eq!(names(&mut h), vec!["b", "c", "a", "d"]);
    assert_eq!(q["currentIndex"], 0);
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["status"], "paused", "removing current while paused loads successor paused: {}", short(&st));
    assert_eq!(st["trackId"], *b);
    assert!(st["positionMs"].as_u64().unwrap() <= 120, "paused at start: {}", st["positionMs"]);
    sleep(200);
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["positionMs"].as_u64().unwrap(), 0, "paused successor does not advance");

    // resume plays successor from 0
    let st = h.ok("playback.resume", json!({}));
    assert_eq!(st["status"], "playing");
    assert_eq!(st["trackId"], *b);
    sleep(250);

    // clear stops everything, undo from Stopped restores queue content only (no audio)
    let q = h.ok("queue.clear", json!({}));
    assert_eq!(q["items"].as_array().unwrap().len(), 0);
    assert_eq!(q["currentIndex"], Value::Null);
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["status"], "stopped");
    assert_eq!(st["positionMs"], 0);
    assert_eq!(st["trackId"], Value::Null);
    let q = h.ok("queue.undo", json!({}));
    assert_eq!(names(&mut h), vec!["b", "c", "a", "d"]);
    assert_eq!(q["currentIndex"], 0);
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["status"], "stopped", "undo while stopped must not start audio: {}", short(&st));
    assert_eq!(st["trackId"], *b);
    assert_eq!(st["positionMs"], 0);
    sleep(200);
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["status"], "stopped");

    // jump while stopped selects only
    let q = h.ok("queue.jump", json!({"index": 2})); // a
    assert_eq!(q["currentIndex"], 2);
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["status"], "stopped");
    assert_eq!(st["trackId"], *a);
    h.err("queue.jump", json!({"index": 99}), ErrorCode::InvalidParams);

    // jump while playing switches playback immediately
    let st = h.ok("playback.play", json!({}));
    assert_eq!(st["status"], "playing");
    assert_eq!(st["trackId"], *a);
    sleep(250);
    let q = h.ok("queue.jump", json!({"index": 3})); // d
    assert_eq!(q["currentIndex"], 3);
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["status"], "playing");
    assert_eq!(st["trackId"], *d);
    sleep(300);
    let st = h.ok("playback.getState", json!({}));
    assert!(st["positionMs"].as_u64().unwrap() >= 180, "d plays after jump");
    let t_a = h.ok("library.getTrack", json!({"trackId": a}));
    assert!(t_a["playedMs"].as_u64().unwrap() >= 500, "a's stats accumulated across sessions: {}", short(&t_a));

    // move while playing keeps the audio stream on the same track
    let before = h.ok("playback.getState", json!({}))["positionMs"].as_u64().unwrap();
    h.ok("queue.move", json!({"from": 3, "to": 0}));
    assert_eq!(names(&mut h), vec!["d", "b", "c", "a"]);
    let (status, tid) = playing_track(&mut h);
    assert_eq!((status.as_str(), tid.as_str()), ("playing", d.as_str()));
    sleep(250);
    let after = h.ok("playback.getState", json!({}))["positionMs"].as_u64().unwrap();
    assert!(after > before + 100, "audio uninterrupted by move: {before} -> {after}");

    // queue.set while playing stops the audio and resets
    let q = h.ok("queue.set", json!({"trackIds": [c], "startIndex": 0}));
    assert_eq!(q["items"].as_array().unwrap().len(), 1);
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["status"], "stopped");
    assert_eq!(st["trackId"], *c);
    sleep(200);
    let st = h.ok("playback.getState", json!({}));
    assert_eq!(st["positionMs"], 0, "stopped after queue.set: no audio");

    // prev with restartIfLate: while playing past 3s restarts same track; early goes to previous
    let st = h.ok("playback.play", json!({"trackIds": [a, b], "startIndex": 1}));
    assert_eq!(st["trackId"], *b);
    let st = h.ok("playback.prev", json!({"restartIfLate": false}));
    assert_eq!(st["trackId"], *a, "early prev goes to previous track");
    assert_eq!(st["status"], "playing");
    h.ok("playback.seek", json!({"positionMs": 3400}));
    let st = h.ok("playback.prev", json!({}));
    assert_eq!(st["trackId"], *a, "late prev restarts the current track");
    let pos = st["positionMs"].as_u64().unwrap();
    assert!(pos <= 150, "restarted near 0: {pos}");
    assert_eq!(st["status"], "playing");
    h.close();
}
