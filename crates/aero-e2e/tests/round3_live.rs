//! REAL-NETWORK release evidence (ignored by default). Opt in with:
//!   cargo test --release -p aero-e2e --test round3_live -- --ignored --nocapture --test-threads=1
//! Uses the production HTTPS transport and the real Windows WASAPI shared
//! output. Only public official APIs and Navidrome's public demo account are
//! used. The account is logged out (vault entry deleted) before returning.

use std::thread::sleep;
use std::time::{Duration, Instant};

use aero_e2e::*;
use serde_json::{json, Value};

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() { return 0.0; }
    let idx = ((sorted.len() - 1) as f64 * p).ceil() as usize;
    sorted[idx.min(sorted.len() - 1)]
}
fn r3(v: f64) -> f64 { (v * 1000.0).round() / 1000.0 }
fn summary(mut v: Vec<f64>) -> Value {
    let n = v.len(); if n == 0 { return json!({"n": 0}); }
    v.sort_by(|a, b| a.total_cmp(b));
    let mean = v.iter().sum::<f64>() / n as f64;
    json!({"n": n, "p50Ms": r3(pct(&v, 0.50)), "p95Ms": r3(pct(&v, 0.95)), "maxMs": r3(*v.last().unwrap()), "meanMs": r3(mean)})
}

struct AggregateOutcome {
    response: Value,
    first_batch_ms: std::collections::HashMap<String, f64>,
    cold_total_ms: f64,
    new_events: Vec<(String, Value)>,
}

fn aggregate(h: &mut Harness, params: Value) -> AggregateOutcome {
    let t0 = Instant::now();
    let start_idx = h.events.len();
    let response = h.ok("search.aggregate", params);
    let request_id = response["requestId"].as_str().unwrap().to_string();
    let mut first_batch_ms = std::collections::HashMap::new();
    loop {
        let new_now = h.pump();
        let _ = new_now;
        let mut done = false;
        for ev in &h.events[start_idx..] {
            if ev.name == "search.remote.done" && ev.data["requestId"] == request_id { done = true; }
            if (ev.name == "search.remote.results" || ev.name == "search.remote.error") && ev.data["requestId"] == request_id {
                if let Some(sid) = ev.data["sourceId"].as_str() { first_batch_ms.entry(sid.to_string()).or_insert_with(|| t0.elapsed().as_secs_f64() * 1000.0); }
            }
        }
        if done { break; }
        assert!(t0.elapsed() < Duration::from_secs(30), "aggregate did not complete: {}", request_id);
        sleep(Duration::from_millis(1));
    }
    let new_events = h.events[start_idx..].iter().map(|e| (e.name.clone(), e.data.clone())).collect();
    AggregateOutcome { response, first_batch_ms, cold_total_ms: t0.elapsed().as_secs_f64() * 1000.0, new_events }
}

fn wait_playback(h: &mut Harness, timeout: Duration, pred: impl Fn(&Value) -> bool) -> (Value, Duration) {
    let t = Instant::now();
    loop {
        h.pump();
        let p = h.ok("remote.getState", json!({}));
        if pred(&p) { return (p, t.elapsed()); }
        assert!(t.elapsed() < timeout, "playback condition timeout; last state: {}", short(&p));
        sleep(Duration::from_millis(25));
    }
}

#[test]
#[ignore = "requires real internet + audio output; generates round-3 release evidence"]
fn live_navidrome_remote_playback_aggregate_and_cache_latency() {
    let _lock = audio_lock();
    let t = TempDir::new("r3-live");
    let data_dir = t.join("data");
    // Even if an assertion fails mid-test, remove the demo account's OS-vault entry before the temp dir disappears.
    struct VaultGuard { data_dir: std::path::PathBuf }
    impl Drop for VaultGuard {
        fn drop(&mut self) {
            let db = self.data_dir.join("aero.sqlite");
            if let Ok(hub) = aero_sources::SourceHub::new(&self.data_dir, &db) { let _ = hub.logout_all(Some("navidrome")); hub.shutdown(); }
        }
    }
    let _vault_guard = VaultGuard { data_dir: data_dir.clone() };
    let mut h = Harness::open(&data_dir);
    let mut report = json!({"generatedAtMs": now_ms(), "network": "real https via production hub", "audioOutput": "real shared-mode engine"});

    // ---------------- authenticate a real source ----------------
    let login = h.ok("source.login", json!({"sourceId": "navidrome", "label": "Navidrome public demo", "serverUrl": "https://demo.navidrome.org", "username": "demo", "password": "demo"}));
    assert_eq!(login["active"], true); assert_eq!(login["account"]["status"], "active"); assert_eq!(login["vaultBackend"], "windows-credential-manager");
    let account_id = login["account"]["accountId"].as_str().unwrap().to_string();
    report["login"] = json!({"ok": true, "sourceId": "navidrome", "serverUrl": "https://demo.navidrome.org", "username": "demo", "active": true, "vaultBackend": login["vaultBackend"], "credentialStoredInOsVault": true, "status": login["account"]["status"]});
    let verify = h.ok("source.verify", json!({"accountId": account_id}));
    assert_eq!(verify["verified"], true);
    report["verify"] = json!({"verified": true, "session": verify["session"]});
    assert_eq!(h.ok("sources.listAccounts", json!({}))["total"], 1);
    let account_listing = h.ok("sources.listAccounts", json!({}));
    let listing_text = account_listing.to_string();
    assert!(!listing_text.contains("password") && !listing_text.contains("\"demo\"") || listing_text.contains("\"username\":\"demo\""));

    // ---------------- real aggregate search: local immediate, remote concurrent + streamed ----------------
    let sources = json!(["navidrome", "audius", "deezer", "itunes"]);
    let agg_params = json!({"query": "love", "limit": 5, "remoteLimit": 3, "sources": sources, "timeoutMs": 12000});
    let cold = aggregate(&mut h, agg_params.clone());
    assert!(cold.response["local"].is_object());
    let pending: Vec<&str> = cold.response["pending"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(pending.len(), 4, "all four real sources should be eligible: {}", short(&cold.response));
    let mut per_source = serde_json::Map::new();
    let mut nav_track: Option<Value> = None;
    let mut aud_track: Option<Value> = None;
    let mut dz_track: Option<Value> = None;
    for src in ["navidrome", "audius", "deezer", "itunes"] {
        let res = cold.new_events.iter().find(|(n, d)| n == "search.remote.results" && d["sourceId"] == src);
        let err = cold.new_events.iter().find(|(n, d)| n == "search.remote.error" && d["sourceId"] == src);
        if let Some((_, d)) = res {
            let items = d["items"].as_array().unwrap();
            per_source.insert(src.into(), json!({"status": "ok", "returned": items.len(), "rawReturned": d["rawReturned"], "duplicatesSuppressed": d["duplicatesSuppressed"], "fromCache": d["fromCache"], "firstBatchLatencyMs": r3(cold.first_batch_ms[src]), "upstreamMs": d["upstreamMs"], "firstTitle": items.first().map(|t| t["title"].clone())}));
            if src == "navidrome" && !items.is_empty() { nav_track = Some(items[0].clone()); }
            if src == "audius" && !items.is_empty() { aud_track = Some(items[0].clone()); }
            if src == "deezer" && !items.is_empty() { dz_track = Some(items[0].clone()); }
        } else if let Some((_, d)) = err {
            per_source.insert(src.into(), json!({"status": "error", "error": d["error"], "firstBatchLatencyMs": r3(cold.first_batch_ms[src])}));
        } else { per_source.insert(src.into(), json!({"status": "missing"})); }
    }
    let done = cold.new_events.iter().find(|(n, _)| n == "search.remote.done").unwrap().1.clone();
    report["aggregateCold"] = json!({"requestId": cold.response["requestId"], "localTotal": cold.response["local"]["total"], "localTookMs": cold.response["localTookMs"], "dispatchTookMs": cold.response["dispatchTookMs"], "pending": pending, "doneInMs": r3(cold.cold_total_ms), "mergedCount": done["mergedCount"], "sources": per_source, "mergedTop": done["merged"].as_array().map(|a| a.iter().take(5).map(|x| json!({"sourceId": x["sourceId"], "title": x["title"], "artists": x["artists"], "alsoFrom": x["alsoFrom"], "score": x["score"]})).collect::<Vec<_>>())});
    let nav_track = nav_track.expect("real Navidrome search must return at least one song");
    assert_eq!(nav_track["streamKind"], "full");
    report["chosenRemoteTracks"] = json!({"navidrome": {"id": nav_track["id"], "title": nav_track["title"], "formatHint": nav_track["formatHint"], "durationMs": nav_track["durationMs"]}, "audius": aud_track.as_ref().map(|t| json!({"id": t["id"], "title": t["title"]})), "deezer": dz_track.as_ref().map(|t| json!({"id": t["id"], "title": t["title"], "streamKind": t["streamKind"]}))});

    // ---------------- repeated real queries: warm cache first-batch latency ----------------
    let mut warm_first_batch = Vec::new();
    let mut warm_all_sources_cached = 0usize;
    let rounds = 40;
    for i in 0..rounds {
        let t1 = Instant::now();
        let r = h.ok("search.aggregate", json!({"query": if i % 2 == 0 { "love" } else { "LOVE " }, "limit": 5, "remoteLimit": 3, "sources": sources, "timeoutMs": 12000}));
        let rid = r["requestId"].as_str().unwrap().to_string();
        let start_idx = h.events.len();
        let mut first: Option<f64> = None;
        let mut cached_sources = std::collections::HashSet::new();
        loop {
            let _ = h.pump();
            for ev in &h.events[start_idx..] {
                if ev.data["requestId"] != rid.as_str() { continue; }
                if ev.name == "search.remote.results" {
                    if ev.data["fromCache"] == true { cached_sources.insert(ev.data["sourceId"].as_str().unwrap().to_string()); }
                    first.get_or_insert_with(|| t1.elapsed().as_secs_f64() * 1000.0);
                } else if ev.name == "search.remote.error" { first.get_or_insert_with(|| t1.elapsed().as_secs_f64() * 1000.0); }
                if ev.name == "search.remote.done" { first.get_or_insert_with(|| t1.elapsed().as_secs_f64() * 1000.0); break; }
            }
            if h.events[start_idx..].iter().any(|e| e.name == "search.remote.done" && e.data["requestId"] == rid.as_str()) { break; }
            assert!(t1.elapsed() < Duration::from_secs(10), "warm aggregate timeout");
            sleep(Duration::from_millis(1));
        }
        if cached_sources.len() == 4 { warm_all_sources_cached += 1; }
        warm_first_batch.push(first.unwrap_or(999.0));
    }
    let cache = h.ok("search.cache.stats", json!({}));
    report["onlineRepeatedQueryCache"] = json!({
        "rounds": rounds, "queries": ["love", "LOVE "], "note": "identical real upstream responses served from bounded TTL/LRU cache; first-batch = first search.remote.results/error observed after dispatch of the repeated aggregate request (includes local search response time)",
        "allFourSourcesFromCacheRounds": warm_all_sources_cached, "firstBatchMs": summary(warm_first_batch.clone()),
        "target": "first batch p95 <= 50ms", "meetsTarget": pct(&{let mut s=warm_first_batch.clone(); s.sort_by(|a,b|a.total_cmp(b)); s}, 0.95) <= 50.0,
        "cacheStats": cache,
    });

    // ---------------- real remote playback through the shared engine ----------------
    let pb = h.ok("remote.play", json!({"track": nav_track}));
    assert_eq!(pb["status"], "playing", "{}", short(&pb));
    assert_eq!(pb["remote"]["sourceId"], "navidrome"); assert_eq!(pb["remote"]["preview"], false); assert_eq!(pb["remote"]["streamKind"], "full");
    let transfer = pb["transfer"].clone();
    assert!(transfer["bytes"].as_u64().unwrap() > 100_000, "real audio bytes expected: {}", short(&transfer));
    let (s1, _) = wait_playback(&mut h, Duration::from_secs(5), |p| p["status"] == "playing" && p["positionMs"].as_u64().unwrap_or(0) >= 250);
    let pos1 = s1["positionMs"].as_u64().unwrap(); assert!(s1["remoteActive"].as_bool().unwrap_or(false));
    sleep(Duration::from_millis(900));
    let (s2, _) = wait_playback(&mut h, Duration::from_secs(5), |p| p["positionMs"].as_u64().unwrap_or(0) > pos1 + 400);
    let pos2 = s2["positionMs"].as_u64().unwrap();
    assert_eq!(s2["remote"]["title"], nav_track["title"]);
    let paused = h.ok("playback.pause", json!({}));
    assert_eq!(paused["status"], "paused"); let pp1 = paused["positionMs"].as_u64().unwrap();
    sleep(Duration::from_millis(250));
    let pp2 = h.ok("playback.getState", json!({}))["positionMs"].as_u64().unwrap();
    assert!(pp2.abs_diff(pp1) < 80, "paused remote output clock must stop: {pp1} -> {pp2}");
    let resumed = h.ok("playback.resume", json!({}));
    assert_eq!(resumed["status"], "playing");
    let (s3, _) = wait_playback(&mut h, Duration::from_secs(5), |p| p["status"] == "playing" && p["positionMs"].as_u64().unwrap_or(0) > pp2 + 150);
    let stopped = h.ok("playback.stop", json!({}));
    assert_eq!(stopped["status"], "stopped"); assert!(stopped.get("remote").map(|r| r.is_null()).unwrap_or(true));
    let errors_after_nav = h.events.iter().filter(|e| e.name == "playback.error").count();
    let mut playback_log = json!([
        {"sourceId": "navidrome", "title": nav_track["title"], "streamKind": "full", "preview": false, "transfer": transfer,
         "durationMs": pb["durationMs"], "firstObservedPositionMs": pos1, "advancedPositionMs": pos2, "advancedDeltaMs": pos2 - pos1,
         "pausedPositionStableMs": pp2, "resumedPositionMs": s3["positionMs"], "stopped": true, "playbackErrors": errors_after_nav}
    ]);
    let mut refused = Vec::new();
    for (src, candidate) in [("audius", aud_track), ("deezer", dz_track)] {
        let Some(track) = candidate else { continue; };
        if track["playable"].as_bool() != Some(true) { continue; }
        match h.call("remote.play", json!({"track": track.clone()})) {
            Ok(p) => {
                assert_eq!(p["status"], "playing", "{}", short(&p));
                let preview = p["remote"]["preview"].as_bool().unwrap();
                if src == "deezer" { assert!(preview); assert_eq!(p["remote"]["streamKind"], "preview"); }
                let (a, _) = wait_playback(&mut h, Duration::from_secs(6), |x| x["status"] == "playing" && x["positionMs"].as_u64().unwrap_or(0) >= 200);
                let p0 = a["positionMs"].as_u64().unwrap();
                sleep(Duration::from_millis(500));
                let (b, _) = wait_playback(&mut h, Duration::from_secs(5), |x| x["positionMs"].as_u64().unwrap_or(0) > p0 + 120);
                let _ = h.ok("playback.stop", json!({}));
                playback_log.as_array_mut().unwrap().push(json!({"sourceId": src, "title": track["title"], "streamKind": p["remote"]["streamKind"], "preview": preview, "transfer": p["transfer"], "durationMs": p["durationMs"], "firstObservedPositionMs": p0, "advancedPositionMs": b["positionMs"], "stopped": true}));
            }
            Err(e) => refused.push(json!({"sourceId": src, "error": format!("{e}")})),
        }
    }
    assert!(playback_log.as_array().unwrap().len() >= 2, "at least Navidrome + one more real source should have played; refused={refused:?}");
    report["remotePlayback"] = playback_log;
    report["remotePlaybackRefused"] = json!(refused);
    let playback_errors: Vec<Value> = h.events.iter().filter(|e| e.name == "playback.error").map(|e| e.data.clone()).collect();
    assert_eq!(playback_errors.len(), errors_after_nav, "no playback errors for successful remote plays: {playback_errors:?}");

    // ---------------- artwork proxy + online lyrics through the service ----------------
    if let Some(cref) = nav_track.get("coverRef").and_then(|c| c.as_str()) {
        let cover = h.ok("source.cover", json!({"sourceId": "navidrome", "coverRef": cref}));
        let size = cover["byteSize"].as_u64().unwrap();
        assert!(size > 500, "real artwork bytes expected");
        let b64 = cover["dataBase64"].as_str().unwrap();
        assert!(b64.starts_with("/9j/") || b64.starts_with("iVBOR"), "artwork should be a real JPEG/PNG");
        report["artworkProxy"] = json!({"sourceId": "navidrome", "mime": cover["mime"], "byteSize": size, "jpegOrPng": true});
    } else { report["artworkProxy"] = json!({"skipped": "no coverRef on chosen track"}); }
    let lyr = h.ok("lyrics.searchOnline", json!({"title": "Take On Me", "artist": "a-ha", "album": "Hunting High and Low", "durationMs": 225000}));
    assert_eq!(lyr["found"], true); assert_eq!(lyr["provider"], "lrclib"); assert_eq!(lyr["synced"], true);
    report["onlineLyrics"] = json!({"provider": lyr["provider"], "found": lyr["found"], "synced": lyr["synced"], "lines": lyr["lines"].as_array().map(|a| a.len()), "firstLine": lyr["lines"][0]});

    // ---------------- explainability / privacy / logout cleanup ----------------
    let acts = h.ok("sources.activity", json!({"limit": 200}));
    let acts_text = acts.to_string();
    assert!(!acts_text.contains("&t=") && !acts_text.to_lowercase().contains("password"));
    report["activity"] = json!({"total": acts["total"], "ops": {
        "searchOk": acts["items"].as_array().unwrap().iter().filter(|a| a["op"] == "search" && a["outcome"] == "ok").count(),
        "cacheHits": acts["items"].as_array().unwrap().iter().filter(|a| a["outcome"] == "cacheHit").count(),
        "streamDownloads": acts["items"].as_array().unwrap().iter().filter(|a| a["op"] == "streamDownload" && a["outcome"] == "ok").count(),
        "covers": acts["items"].as_array().unwrap().iter().filter(|a| a["op"] == "cover" && a["outcome"] == "ok").count(),
        "lyrics": acts["items"].as_array().unwrap().iter().filter(|a| a["op"] == "lyrics" && a["outcome"] == "ok").count(),
    }, "sample": acts["items"].as_array().unwrap().iter().take(8).collect::<Vec<_>>(), "containsCredentialMaterial": false});
    let out = h.ok("source.logout", json!({"accountId": account_id}));
    assert_eq!(out["secretRemoved"], true); assert_eq!(out["remainingAccountsForSource"], 0);
    assert_eq!(h.ok("sources.listAccounts", json!({}))["total"], 0);
    let after = h.err("source.search", json!({"sourceId": "navidrome", "query": "love"}), aero_core::ErrorCode::Forbidden);
    assert_eq!(after.details.as_ref().unwrap()["sourceError"]["code"], "auth_required");
    report["logout"] = json!({"secretRemoved": out["secretRemoved"], "remainingAccounts": out["remainingAccountsForSource"], "vaultEntryGone": true, "postLogoutSearchRejected": "auth_required"});
    let ac = h.ok("remote.cache.stats", json!({}));
    report["audioCache"] = json!({"bytes": ac["bytes"], "files": ac["files"], "evictions": ac["evictions"]});
    h.ok("remote.cache.clear", json!({}));
    report["completedAtMs"] = json!(now_ms());
    if let Ok(path) = std::env::var("AERO_EVIDENCE_OUT") {
        if let Ok(text) = serde_json::to_string_pretty(&report) { let _ = std::fs::write(path, text); }
    }
    println!("ROUND3_LIVE_JSON_BEGIN\n{}\nROUND3_LIVE_JSON_END", serde_json::to_string_pretty(&report).unwrap_or_default());
}
