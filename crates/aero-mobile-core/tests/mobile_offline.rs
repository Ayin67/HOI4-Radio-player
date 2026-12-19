//! Real on-device-style verification on the host: independent offline library,
//! incremental scan, pinyin search, auto-organisation, real shared-engine audio
//! output, original-file read-only hash check, and the C FFI boundary.

use std::ffi::{CStr, CString};
use std::path::Path;
use std::time::Duration;

use aero_mobile_core::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn sha_file(p: &Path) -> String { hex::encode(Sha256::digest(std::fs::read(p).unwrap())) }

#[test]
fn offline_mobile_core_scans_searches_organises_and_plays_real_audio() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/audio");
    let tmp = tempfile::tempdir().unwrap();
    let music = tmp.path().join("phone-music");
    std::fs::create_dir_all(&music).unwrap();
    let names = ["sample_mp3.mp3", "sample_flac.flac", "tone_440_1s.wav", "tone_660_2s.wav", "with_lyrics.mp3", "with_cover.mp3", "legacy_gbk.mp3"];
    let mut original_hashes = Vec::new();
    for n in names {
        let src = fixtures.join(n);
        let dst = music.join(n);
        std::fs::copy(&src, &dst).unwrap();
        original_hashes.push((src.clone(), sha_file(&src)));
    }
    // Sidecar synced lyrics travel with the copied music (still only 7 audio tracks).
    std::fs::copy(fixtures.join("with_lyrics.lrc"), music.join("with_lyrics.lrc")).unwrap();

    // App-private mobile data directory; no desktop daemon, no server, no network.
    let data_dir = tmp.path().join("app-private").join("aero");
    let mut core = MobileCore::open(&data_dir).unwrap();
    let caps = core.call("mobile.getCapabilities", json!({})).unwrap();
    assert_eq!(caps["offlineOnly"], true);
    assert_eq!(caps["networkUsed"], false);
    assert_eq!(caps["desktopRequired"], false);
    assert_eq!(caps["audio"]["available"], true, "real host output device expected: {}", caps["audio"]);

    // First sync: incremental scan + hot index + automatic organisation.
    let first = core.call("mobile.sync", json!({"roots": [music.to_string_lossy()]})).unwrap();
    assert_eq!(first["summary"]["state"], "completed", "{first}");
    assert_eq!(first["summary"]["added"], 7, "{first}");
    assert_eq!(first["summary"]["failed"], 0, "{first}");
    assert_eq!(first["networkUsed"], false);
    let auto = &first["autoOrganization"];
    assert_eq!(auto["tracks"].as_u64().unwrap() >= 7, true);
    assert_eq!(auto["availableTracks"], auto["tracks"]);
    assert!(auto["recentlyAdded"].as_array().unwrap().len() >= 7);
    let rp = auto["autoPlaylists"].as_array().unwrap();
    assert_eq!(rp.len(), 3);
    assert!(rp[0]["trackIds"].as_array().unwrap().len() >= 7);
    // Tags were organised into real relational entities by the shared scanner/store.
    assert!(auto["albums"].as_u64().unwrap() >= 1, "{auto}");
    assert!(auto["byFormat"]["mp3"].as_u64().unwrap() >= 3, "{auto}");

    // Hot search: Chinese characters, pinyin and typo tolerance all local.
    let r = core.call("mobile.search", json!({"query": "星尘", "limit": 10})).unwrap();
    assert!(r["total"].as_u64().unwrap() >= 1, "{r}");
    assert!(r["items"].as_array().unwrap().iter().any(|h| h["kind"] == "track"));
    let py = core.call("mobile.search", json!({"query": "xingchen", "limit": 10})).unwrap();
    assert!(py["total"].as_u64().unwrap() >= 1, "pinyin search: {py}");
    let typo = core.call("mobile.search", json!({"query": "xingchn", "limit": 10})).unwrap();
    assert!(typo["total"].as_u64().unwrap() >= 1 || typo["suggestions"].as_array().map(|a| !a.is_empty()).unwrap_or(false), "typo/suggestion: {typo}");
    let lyric_hit = core.call("mobile.search", json!({"query": "沿着航线", "limit": 10})).unwrap();
    assert!(lyric_hit["total"].as_u64().unwrap() >= 1, "lyrics indexed locally: {lyric_hit}");

    // Second sync is incremental: no re-adds; real unchanged count.
    let second = core.call("mobile.sync", json!({"roots": [music.to_string_lossy()]})).unwrap();
    assert_eq!(second["summary"]["state"], "completed");
    assert_eq!(second["summary"]["added"], 0, "{second}");
    assert_eq!(second["summary"]["updated"], 0, "{second}");
    assert!(second["summary"]["unchanged"].as_u64().unwrap() >= 7, "{second}");
    assert_eq!(second["index"]["generation"], 3);

    // Real playback with the shared audio engine (WASAPI shared on this host).
    let track_id = r["items"].as_array().unwrap().iter().find(|h| h["kind"] == "track").unwrap()["id"].as_str().unwrap().to_string();
    let list = core.call("library.listTracks", json!({"limit": 50})).unwrap();
    assert_eq!(list["total"].as_u64().unwrap(), 7);
    let vol = core.call("playback.setVolume", json!({"volume": 0.25})).unwrap();
    assert!((vol["volume"].as_f64().unwrap() - 0.25).abs() < 1e-6);
    let playing = core.call("playback.play", json!({"trackIds": [track_id]})).unwrap();
    assert_eq!(playing["status"], "playing", "{playing}");
    assert!(playing["durationMs"].as_u64().unwrap() > 500);
    std::thread::sleep(Duration::from_millis(350));
    let s1 = core.call("playback.getState", json!({})).unwrap();
    assert_eq!(s1["status"], "playing", "{s1}");
    let pos1 = s1["positionMs"].as_u64().unwrap();
    assert!(pos1 > 50, "the real output clock must advance while playing: {s1}");
    let paused = core.call("playback.pause", json!({})).unwrap();
    assert_eq!(paused["status"], "paused");
    std::thread::sleep(Duration::from_millis(120));
    let s2 = core.call("playback.getState", json!({})).unwrap();
    assert_eq!(s2["status"], "paused");
    assert!(s2["positionMs"].as_u64().unwrap().abs_diff(pos1) < 60, "paused clock must hold: {} vs {pos1}", s2["positionMs"]);
    let resumed = core.call("playback.resume", json!({})).unwrap();
    assert_eq!(resumed["status"], "playing");
    let seeked = core.call("playback.seek", json!({"positionMs": 300})).unwrap();
    assert!(seeked["positionMs"].as_u64().unwrap() >= 250);
    std::thread::sleep(Duration::from_millis(120));
    let s3 = core.call("playback.getState", json!({})).unwrap();
    assert!(s3["positionMs"].as_u64().unwrap() > seeked["positionMs"].as_u64().unwrap(), "{s3}");
    let stopped = core.call("playback.stop", json!({})).unwrap();
    assert_eq!(stopped["status"], "stopped");
    assert_eq!(stopped["positionMs"], 0);
    // Local files are strictly read-only for the core.
    for (p, h) in &original_hashes { assert_eq!(&sha_file(p), h, "original fixture changed: {}", p.display()); }
    for n in names { assert_eq!(sha_file(&music.join(n)), sha_file(&fixtures.join(n)), "scanned copy changed: {n}"); }
    // Favouriting updates persisted state and the rebuilt index.
    let fav = core.call("library.favorite", json!({"trackId": track_id, "favorite": true})).unwrap();
    assert_eq!(fav["favorite"], true);
    let stats = core.call("mobile.getState", json!({})).unwrap();
    assert_eq!(stats["stats"]["favorites"], 1);
    assert_eq!(stats["offlineOnly"], true);
    drop(core);

    // Reopen from disk: works independently, no computer/session retained needed.
    let mut reopened = MobileCore::open(&data_dir).unwrap();
    let st = reopened.call("mobile.getState", json!({})).unwrap();
    assert_eq!(st["stats"]["tracks"], 7);
    assert_eq!(st["stats"]["favorites"], 1);
    let r2 = reopened.call("mobile.search", json!({"query": "星尘"})).unwrap();
    assert!(r2["total"].as_u64().unwrap() >= 1);
    let _ = reopened.call("playback.shutdown", json!({}));
}

#[test]
fn c_ffi_boundary_is_safe_and_json_roundtrips() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = CString::new(tmp.path().join("abi").to_string_lossy().to_string()).unwrap();
    let ver = unsafe { CStr::from_ptr(aero_mobile_version()) }.to_str().unwrap();
    assert_eq!(ver, "0.3.0");
    let core = unsafe { aero_mobile_open(dir.as_ptr()) };
    assert!(!core.is_null());
    let call = |m: &str, p: &str| -> Value {
        let m = CString::new(m).unwrap(); let p = CString::new(p).unwrap();
        let raw = unsafe { aero_mobile_call(core, m.as_ptr(), p.as_ptr()) };
        assert!(!raw.is_null());
        let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { aero_mobile_free_string(raw) };
        serde_json::from_str(&text).unwrap()
    };
    let r = call("mobile.ping", "{}");
    assert_eq!(r["ok"], true); assert_eq!(r["result"]["pong"], true); assert_eq!(r["result"]["offlineOnly"], true);
    let r = call("mobile.getCapabilities", "");
    assert_eq!(r["ok"], true); assert_eq!(r["result"]["networkUsed"], false);
    let r = call("mobile.search", "{not valid json");
    assert_eq!(r["ok"], false); assert_eq!(r["error"]["code"], "invalid_request");
    let r = call("no.such.method", "{}");
    assert_eq!(r["ok"], false); assert_eq!(r["error"]["code"], "method_not_found");
    // NULL params means {}; NULL core is handled without panics.
    let m = CString::new("mobile.ping").unwrap();
    let raw = unsafe { aero_mobile_call(core, m.as_ptr(), std::ptr::null()) };
    let text = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
    unsafe { aero_mobile_free_string(raw) };
    assert!(text.contains("\"ok\":true"));
    assert!(unsafe { aero_mobile_open(std::ptr::null()) }.is_null());
    let bad = call("library.getTrack", "{}");
    assert_eq!(bad["ok"], false); assert_eq!(bad["error"]["code"], "invalid_params");
    unsafe { aero_mobile_close(core); aero_mobile_close(std::ptr::null_mut()); aero_mobile_free_string(std::ptr::null_mut()); }
}
