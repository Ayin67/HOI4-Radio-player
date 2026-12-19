//! Round-3 acceptance against the real AeroService, SQLite v4 vault APIs,
//! real snapshot file, shared audio engine and the source hub (no network used
//! in these always-on tests; real-network evidence lives in round3_live.rs).

use std::thread::sleep;
use std::time::{Duration, Instant};

use aero_core::ErrorCode;
use aero_e2e::*;
use serde_json::{json, Value};

#[test]
fn capabilities_truthful_catalog_and_pure_offline_mode() {
    let t = TempDir::new("r3-caps");
    let mut h = Harness::open(&t.join("data"));
    let caps = h.ok("app.getCapabilities", json!({}));
    assert_eq!(caps["apiVersion"], "3.0");
    assert_eq!(caps["appVersion"], "0.3.0");
    assert_eq!(caps["online"]["pluggableSources"], true);
    assert_eq!(caps["online"]["remoteAdapters"], 5);
    assert_eq!(caps["online"]["aggregateSearch"], true);
    assert_eq!(caps["online"]["boundedQueryCache"], true);
    assert_eq!(caps["online"]["remotePlayback"], true);
    assert_eq!(caps["online"]["osCredentialVault"], true);
    assert_eq!(caps["online"]["oauthLiveProvider"], false, "no live OAuth provider is claimed");
    assert_eq!(caps["online"]["credentialVaultBackend"], "windows-credential-manager");
    assert_eq!(caps["online"]["transport"], "ureq-rustls");
    assert_eq!(caps["online"]["localPlaybackIndependentOfNetwork"], true);
    assert_eq!(caps["data"]["schemaVersion"], 4);
    assert_eq!(caps["data"]["autoBackupBeforeMigration"], true);
    assert_eq!(caps["data"]["exportImportBundle"], true);
    assert_eq!(caps["search"]["snapshot"], true);
    let sources = caps["sources"].as_array().unwrap();
    let ids: Vec<&str> = sources.iter().filter_map(|s| s["id"].as_str()).collect();
    for want in ["src_local", "src_navidrome", "src_audius", "src_deezer", "src_itunes", "src_archive"] { assert!(ids.contains(&want), "missing source capability {want}: {ids:?}"); }
    let cap = h.ok("sources.catalog", json!({}));
    assert_eq!(cap["total"], 5);
    let by_id = |id: &str| cap["items"].as_array().unwrap().iter().find(|s| s["id"] == id).unwrap().clone();
    let nav = by_id("navidrome");
    assert_eq!(nav["requiresAccount"], true); assert_eq!(nav["capabilities"]["authKind"], "subsonicSaltedToken"); assert_eq!(nav["capabilities"]["streamKind"], "full"); assert_eq!(nav["signedIn"], false);
    let aud = by_id("audius");
    assert_eq!(aud["requiresAccount"], false); assert_eq!(aud["capabilities"]["streamKind"], "full"); assert_eq!(aud["available"], true); assert_eq!(aud["signedIn"], false);
    let dz = by_id("deezer"); assert_eq!(dz["capabilities"]["streamKind"], "previewOnly"); assert_eq!(dz["capabilities"]["maxStreamDurationMs"], 30000);
    let it = by_id("itunes"); assert_eq!(it["capabilities"]["streamKind"], "previewOnly"); assert!(it["capabilities"]["limitations"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains("30 s")));
    let ia = by_id("archive"); assert_eq!(ia["capabilities"]["streamKind"], "full");
    assert_eq!(h.ok("sources.listAccounts", json!({}))["total"], 0);
    let cfg = h.ok("sources.config.get", json!({}));
    assert_eq!(cfg["onlineEnabled"], true); assert_eq!(cfg["effectiveOnline"], true); assert_eq!(cfg["cacheMaxEntries"], 512);
    h.err("sources.config.set", json!({"unknownKey": 1}), ErrorCode::InvalidParams);
    h.err("sources.config.set", json!({"cacheTtlMs": -5}), ErrorCode::InvalidParams);
    h.err("source.search", json!({"sourceId": "no_such_source", "query": "x"}), ErrorCode::NotFound);
    h.err("source.login", json!({"sourceId": "audius"}), ErrorCode::Unsupported);

    // Import a local file so local search is demonstrably alive.
    let music = t.join("music"); std::fs::create_dir_all(&music).unwrap();
    copy_fixture("sample_mp3.mp3", &music.join("sample_mp3.mp3"));
    assert_eq!(h.ok("library.importFiles", json!({"paths": [music.join("sample_mp3.mp3").to_string_lossy()]}))["imported"], 1);
    assert!(h.ok("search.query", json!({"query": "星尘", "limit": 5}))["total"].as_u64().unwrap() >= 1);

    // ONE switch turns off every outbound path; local search keeps working.
    let off = h.ok("sources.config.set", json!({"onlineEnabled": false}));
    assert_eq!(off["effectiveOnline"], false); assert_eq!(off["onlineEnabled"], false);
    let e = h.err("source.search", json!({"sourceId": "audius", "query": "love"}), ErrorCode::Conflict);
    assert_eq!(e.details.as_ref().unwrap()["sourceError"]["code"], "offline_mode");
    let e = h.err("remote.play", json!({"track": {"id": "aud_x", "sourceId": "audius", "sourceTrackId": "x", "title": "x", "artists": [], "streamKind": "full", "playable": true, "genres": [], "sourceRank": 0}}), ErrorCode::Conflict);
    assert_eq!(e.details.as_ref().unwrap()["sourceError"]["code"], "offline_mode");
    let e = h.err("lyrics.searchOnline", json!({"title": "Take On Me", "artist": "a-ha"}), ErrorCode::Conflict);
    assert_eq!(e.details.as_ref().unwrap()["sourceError"]["code"], "offline_mode");
    let ag = h.ok("search.aggregate", json!({"query": "星尘", "limit": 5}));
    assert!(ag["local"]["total"].as_u64().unwrap() >= 1, "local results must be immediate even in offline mode");
    assert!(ag["pending"].as_array().unwrap().is_empty());
    assert_eq!(ag["skipped"].as_array().unwrap().len(), 5);
    assert!(ag["skipped"].as_array().unwrap().iter().all(|s| s["reason"] == "offline_mode"));
    assert_eq!(ag["remoteEnabled"], false);
    sleep(Duration::from_millis(30));
    let _ = h.pump();
    assert!(h.events.iter().all(|ev| !matches!(ev.name.as_str(), "search.remote.results" | "search.remote.error")), "offline aggregate must not emit any remote result/error batch");
    let done = h.events.iter().rev().find(|ev| ev.name == "search.remote.done").expect("offline aggregate completes locally with a done event");
    assert!(done.data["merged"].as_array().unwrap().is_empty());
    let acts = h.ok("sources.activity", json!({"limit": 20}));
    let items = acts["items"].as_array().unwrap();
    assert!(items.iter().any(|a| a["op"] == "search" && a["outcome"] == "blocked" && a["detail"] == "offline_mode"));
    // Re-enable; config persists in SQLite.
    assert_eq!(h.ok("sources.config.set", json!({"onlineEnabled": true}))["effectiveOnline"], true);
    assert!(h.ok("search.query", json!({"query": "星尘", "limit": 5}))["total"].as_u64().unwrap() >= 1);
    drop(h);
    let mut h2 = Harness::open(&t.join("data"));
    assert_eq!(h2.ok("sources.config.get", json!({}))["onlineEnabled"], true);
    assert_eq!(h2.ok("search.stats", json!({}))["snapshot"]["open"]["loadedFromSnapshot"], true);
}

#[test]
fn search_snapshot_is_written_validated_corruption_tolerant_and_invalidated_on_change() {
    let t = TempDir::new("r3-snapshot");
    let data = t.join("data");
    let music = t.join("music"); std::fs::create_dir_all(&music).unwrap();
    copy_fixture("sample_mp3.mp3", &music.join("sample_mp3.mp3"));
    copy_fixture("sample_flac.flac", &music.join("sample_flac.flac"));
    let mut h = Harness::open(&data);
    let snap = data.join("search.snapshot");
    // A fresh empty library still writes a snapshot on graceful persist.
    h.ok("sources.config.set", json!({"cacheMaxEntries": 128}));
    assert!(snap.exists(), "snapshot should be persisted");
    let r = h.ok("library.importFiles", json!({"paths": [music.join("sample_mp3.mp3").to_string_lossy(), music.join("sample_flac.flac").to_string_lossy()]}));
    assert_eq!(r["imported"], 2);
    // Explicit rebuild persists immediately and reports snapshot state.
    let rebuilt = h.ok("library.rebuildIndex", json!({}));
    assert_eq!(rebuilt["rebuilt"], true); assert!(rebuilt["docs"].as_u64().unwrap() >= 2);
    let stats = h.ok("search.stats", json!({}));
    assert_eq!(stats["snapshot"]["dirty"], false);
    let meta = &stats["snapshot"]["meta"];
    assert!(meta["fileBytes"].as_u64().unwrap() > 1024);
    let fp1 = meta["fingerprint"].as_str().unwrap().to_string();
    assert!(fp1.starts_with("v1:"));
    let meta_file_len = std::fs::metadata(&snap).unwrap().len();
    assert_eq!(meta["fileBytes"].as_u64().unwrap(), meta_file_len);
    assert!(h.ok("search.query", json!({"query": "星尘", "limit": 5}))["total"].as_u64().unwrap() >= 1);
    drop(h);

    // Valid snapshot is loaded on the next cold open (no rebuild).
    let mut h2 = Harness::open(&data);
    let s2 = h2.ok("search.stats", json!({}));
    assert_eq!(s2["snapshot"]["open"]["loadedFromSnapshot"], true, "{s2}");
    assert!(s2["snapshot"]["open"]["rebuiltReason"].is_null());
    assert_eq!(s2["snapshot"]["meta"]["fingerprint"], fp1.as_str());
    assert!(h2.ok("search.query", json!({"query": "星尘", "limit": 5}))["total"].as_u64().unwrap() >= 1);
    drop(h2);

    // Corrupt the snapshot (bit rot / truncation): next open rebuilds from SQLite and rewrites a healthy file.
    let mut bytes = std::fs::read(&snap).unwrap();
    let mid = bytes.len() / 2; for b in &mut bytes[mid..mid + 64] { *b ^= 0x5A; }
    std::fs::write(&snap, &bytes).unwrap();
    let mut h3 = Harness::open(&data);
    let s3 = h3.ok("search.stats", json!({}));
    assert_eq!(s3["snapshot"]["open"]["loadedFromSnapshot"], false);
    assert!(s3["snapshot"]["open"]["rebuiltReason"].is_string(), "{s3}");
    assert!(h3.ok("search.query", json!({"query": "星尘", "limit": 5}))["total"].as_u64().unwrap() >= 1);
    drop(h3);
    // Truncated file is rejected too.
    let valid = std::fs::read(&snap).unwrap();
    std::fs::write(&snap, &valid[..valid.len() / 3]).unwrap();
    let mut h4 = Harness::open(&data);
    assert_eq!(h4.ok("search.stats", json!({}))["snapshot"]["open"]["loadedFromSnapshot"], false);
    // Library mutation invalidates and re-saves under a new fingerprint.
    let pl = h4.ok("playlist.create", json!({"name": "夜间飞行", "description": "round3 snapshot"}));
    assert_eq!(pl["name"], "夜间飞行");
    // Explicit rebuild refreshes the index (and the snapshot) after the library revision changed.
    assert_eq!(h4.ok("library.rebuildIndex", json!({}))["rebuilt"], true);
    let s4 = h4.ok("search.stats", json!({}));
    let fp2 = s4["snapshot"]["meta"]["fingerprint"].as_str().unwrap().to_string();
    assert_ne!(fp2, fp1, "revision changed → fingerprint must change");
    assert_eq!(h4.ok("search.query", json!({"query": "夜间飞行", "types": ["playlist"]}))["total"], 1);
    drop(h4);
    let mut h5 = Harness::open(&data);
    let s5 = h5.ok("search.stats", json!({}));
    assert_eq!(s5["snapshot"]["open"]["loadedFromSnapshot"], true);
    assert_eq!(s5["snapshot"]["meta"]["fingerprint"], fp2.as_str());
    assert_eq!(h5.ok("search.query", json!({"query": "夜间飞行", "types": ["playlist"]}))["total"], 1);
}

#[test]
fn data_backup_export_import_and_live_restore_real_roundtrip() {
    let t = TempDir::new("r3-vault");
    let data = t.join("data");
    let music = t.join("music"); std::fs::create_dir_all(&music).unwrap();
    for n in ["sample_mp3.mp3", "sample_flac.flac", "tone_660_2s.wav", "with_lyrics.mp3", "with_lyrics.lrc"] { copy_fixture(n, &music.join(n)); }
    let mut h = Harness::open(&data);
    let imp = h.ok("library.importFiles", json!({"paths": [music.join("sample_mp3.mp3").to_string_lossy(), music.join("sample_flac.flac").to_string_lossy(), music.join("tone_660_2s.wav").to_string_lossy(), music.join("with_lyrics.mp3").to_string_lossy()]}));
    assert_eq!(imp["imported"], 4, "{}", short(&imp));
    let ids: Vec<String> = imp["tracks"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap().to_string()).collect();
    let pl = h.ok("playlist.create", json!({"name": "通勤", "description": "备份测试"}));
    let pl_id = pl["id"].as_str().unwrap().to_string();
    let detail = h.ok("playlist.addTracks", json!({"playlistId": pl_id, "trackIds": [ids[0], ids[1]]}));
    assert_eq!(detail["trackCount"], 2);
    assert_eq!(h.ok("favorites.add", json!({"trackId": ids[0]}))["favorite"], true);
    assert!((h.ok("playback.setVolume", json!({"volume": 0.42}))["volume"].as_f64().unwrap() - 0.42).abs() < 1e-5);
    let ui = h.ok("ui.setTheme", json!({"mode": "dark", "accent": "#112233", "reduceMotion": true}));
    assert_eq!(ui["accent"], "#112233");
    let sett = h.ok("settings.update", json!({"patch": {"library": {"coverCacheMaxMb": 200}}}));
    assert_eq!(sett["library"]["coverCacheMaxMb"], 200);
    // Real playback creates a real history row.
    let _lock = audio_lock();
    let pb = h.ok("playback.play", json!({"trackIds": [ids[0]]}));
    assert_eq!(pb["status"], "playing", "{}", short(&pb));
    sleep(Duration::from_millis(220)); h.pump();
    let _ = h.ok("playback.stop", json!({}));
    drop(_lock);
    let hist_before = h.ok("history.list", json!({"limit": 20}));
    assert!(hist_before["total"].as_u64().unwrap() >= 1, "{}", short(&hist_before));
    let integ = h.ok("data.integrityCheck", json!({}));
    assert_eq!(integ["ok"], true); assert_eq!(integ["schemaVersion"], 4); assert_eq!(integ["foreignKeyViolations"].as_array().unwrap().len(), 0);
    let ck = h.ok("data.checkpoint", json!({})); assert!(ck.get("busy").is_some());

    // Backup.
    let bk = h.ok("data.backup", json!({"label": "before-changes"}));
    let backup_id = bk["backup"]["id"].as_str().unwrap().to_string();
    assert_eq!(bk["backup"]["kind"], "manual");
    let backup_file = bk["backup"]["fileName"].as_str().unwrap();
    assert!(data.join("backups").join(backup_file).exists(), "backup file {} should exist", backup_file);
    let listed = h.ok("data.listBackups", json!({}));
    assert!(listed["items"].as_array().unwrap().iter().any(|b| b["id"] == backup_id.as_str()));

    // Export: direct object and file variant are identical and file is valid JSON.
    let bundle = h.ok("data.export", json!({}));
    assert_eq!(bundle["schema"], "aero-backup"); assert_eq!(bundle["formatVersion"], 1);
    let dir = &bundle["data"];
    assert_eq!(dir["playlists"].as_array().unwrap().len(), 1);
    assert_eq!(dir["favorites"].as_array().unwrap().len(), 1);
    assert!(dir["history"].as_array().unwrap().len() >= 1);
    assert!(dir["settings"].is_array() && !dir["settings"].as_array().unwrap().is_empty(), "settings must be exported: keys={:?}", dir.as_object().map(|o| o.keys().collect::<Vec<_>>()));
    let export_file = t.join("exported-bundle.json");
    let bundle_file = h.ok("data.export", json!({"path": export_file.to_string_lossy()}));
    assert_eq!(bundle_file["schema"], "aero-backup");
    assert!(export_file.exists());
    // Refuses to overwrite an existing file unless `overwrite: true` is passed.
    let sentinel = t.join("victim.txt");
    std::fs::write(&sentinel, b"do-not-overwrite-important-user-data").unwrap();
    h.err("data.export", json!({"path": sentinel.to_string_lossy()}), ErrorCode::Conflict);
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"do-not-overwrite-important-user-data");
    h.ok("data.export", json!({"path": sentinel.to_string_lossy(), "overwrite": true}));
    assert_ne!(std::fs::read(&sentinel).unwrap(), b"do-not-overwrite-important-user-data");
    let from_file: Value = serde_json::from_slice(&std::fs::read(&export_file).unwrap()).unwrap();
    assert_eq!(from_file["schema"], "aero-backup");
    assert_eq!(from_file["data"]["playlists"].as_array().unwrap().len(), 1);
    let text = std::fs::read_to_string(&export_file).unwrap();
    assert!(!text.contains("AeroMusic.source."), "bundle must never contain credential material");

    // Destructive-ish mutations on the isolated temp library.
    let pid = aero_core::PlaylistId::from_raw(pl_id.clone());
    let _ = pid;
    h.ok("playlist.delete", json!({"playlistId": pl_id}));
    h.ok("favorites.remove", json!({"trackId": ids[0]}));
    h.ok("history.clear", json!({}));
    h.ok("ui.setTheme", json!({"mode": "light", "accent": "#000000"}));
    h.ok("settings.update", json!({"patch": {"library": {"coverCacheMaxMb": 99}}}));
    h.ok("playback.setVolume", json!({"volume": 0.1}));
    assert_eq!(h.ok("playlist.list", json!({}))["items"].as_array().unwrap().len(), 0);
    assert_eq!(h.ok("history.list", json!({}))["total"], 0);

    // Invalid bundles are rejected atomically; dry-run reports without applying.
    h.err("data.import", json!({"bundle": {"schema": "wrong", "formatVersion": 1}}), ErrorCode::InvalidParams);
    h.err("data.import", json!({"bundle": {"schema": "aero-backup", "formatVersion": 999, "data": {}}}), ErrorCode::InvalidParams);
    h.err("data.import", json!({}), ErrorCode::InvalidParams);
    let dry = h.ok("data.import", json!({"bundle": bundle, "mode": "merge", "dryRun": true}));
    assert_eq!(dry["applied"], false); assert_eq!(dry["dryRun"], true);
    assert_eq!(h.ok("playlist.list", json!({}))["items"].as_array().unwrap().len(), 0, "dry-run must not change state");

    // Real merge import (from the exported file path, exactly what a user would carry to another device).
    let imported = h.ok("data.import", json!({"path": export_file.to_string_lossy(), "mode": "merge"}));
    assert_eq!(imported["applied"], true);
    let rep = &imported["report"];
    assert_eq!(rep["playlistsImported"], 1, "{rep}");
    assert_eq!(rep["playlistItemsImported"], 2, "{rep}");
    assert_eq!(rep["favoritesImported"], 1, "{rep}");
    assert!(rep["historyImported"].as_u64().unwrap() >= 1, "{rep}");
    assert_eq!(rep["tracksUnmatched"], 0, "{rep}");
    let pls = h.ok("playlist.list", json!({}));
    assert_eq!(pls["items"].as_array().unwrap().len(), 1);
    let got = h.ok("playlist.get", json!({"playlistId": pl_id}));
    assert_eq!(got["items"].as_array().unwrap().len(), 2, "{}", short(&got));
    assert_eq!(got["items"][0]["trackId"], ids[0].as_str());
    assert_eq!(h.ok("favorites.list", json!({}))["total"], 1);
    assert!(h.ok("history.list", json!({"limit": 20}))["total"].as_u64().unwrap() >= 1);
    let st = h.state();
    assert_eq!(st["settings"]["ui"]["theme"], "dark"); assert_eq!(st["settings"]["ui"]["accent"], "#112233");
    assert_eq!(st["settings"]["library"]["coverCacheMaxMb"], 200);
    assert!((st["playback"]["volume"].as_f64().unwrap() - 0.42).abs() < 1e-5, "{}", short(&st["playback"]));
    let exported_again = h.ok("data.export", json!({}));
    let norm = |v: &Value| {
        let mut d = v["data"].clone();
        if let Some(o) = d.as_object_mut() { o.remove("tracks"); o.remove("sources"); }
        if let Some(settings) = d.get_mut("settings").and_then(|s| s.as_array_mut()) {
            // Internal revision counter and kv write timestamps are service bookkeeping, not user settings.
            settings.retain(|e| e["key"] != "state.libraryRevision");
            for e in settings.iter_mut() { if let Some(o) = e.as_object_mut() { o.remove("updatedAtMs"); } }
        }
        d
    };
    assert_eq!(norm(&exported_again), norm(&bundle), "export→import→export must preserve user data");
    // Merge is idempotent for playlist/favorites/history counters.
    let again = h.ok("data.import", json!({"bundle": bundle, "mode": "merge"}));
    assert_eq!(again["report"]["playlistsImported"], 0); assert_eq!(again["report"]["favoritesImported"], 0); assert_eq!(again["report"]["historyImported"], 0);
    assert_eq!(h.ok("playlist.list", json!({}))["items"].as_array().unwrap().len(), 1);
    assert_eq!(h.ok("favorites.list", json!({}))["total"], 1);
    assert_eq!(h.ok("history.list", json!({}))["total"], hist_before["total"]);

    // Mutate after the backup snapshot, then restore online (no process restart).
    h.ok("playlist.create", json!({"name": "备份之后", "description": "should vanish"}));
    h.ok("ui.setTheme", json!({"mode": "light", "accent": "#FAFAFA"}));
    let restored = h.ok("data.restore", json!({"backupId": backup_id}));
    assert_eq!(restored["restored"], true); assert_eq!(restored["restartRequired"], false); assert_eq!(restored["integrity"]["ok"], true);
    assert!(restored["safetyBackup"]["id"].is_string() || restored["safetyBackup"].is_object(), "pre-restore safety copy expected: {}", short(&restored));
    let after_pls = h.ok("playlist.list", json!({}));
    let names: Vec<&str> = after_pls["items"].as_array().unwrap().iter().filter_map(|p| p["name"].as_str()).collect();
    assert_eq!(names, vec!["通勤"], "restored state must contain exactly the backup-time playlists");
    assert_eq!(h.ok("favorites.list", json!({}))["total"], 1);
    assert_eq!(h.ok("history.list", json!({"limit": 20}))["total"], hist_before["total"]);
    let st2 = h.state();
    assert_eq!(st2["settings"]["ui"]["theme"], "dark"); assert_eq!(st2["settings"]["ui"]["accent"], "#112233");
    assert_eq!(st2["settings"]["library"]["coverCacheMaxMb"], 200);
    assert!((st2["playback"]["volume"].as_f64().unwrap() - 0.42).abs() < 1e-5);
    assert!(h.ok("search.query", json!({"query": "通勤", "types": ["playlist"]}))["total"].as_u64().unwrap() >= 1, "index rebuilt after restore");
    let listed2 = h.ok("data.listBackups", json!({}));
    assert!(listed2["total"].as_u64().unwrap() >= 2, "manual backup + pre-restore safety copy: {}", short(&listed2));
    h.err("data.restore", json!({"backupId": "manual-does-not-exist"}), ErrorCode::NotFound);
    drop(h);

    // Reopen from disk: restored state survives a restart and snapshot loads cleanly.
    let mut h2 = Harness::open(&data);
    let names2: Vec<String> = h2.ok("playlist.list", json!({}))["items"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names2, vec!["通勤"]);
    assert_eq!(h2.state()["settings"]["ui"]["theme"], "dark");
    assert_eq!(h2.ok("search.stats", json!({}))["snapshot"]["open"]["loadedFromSnapshot"], true);
}
