//! REAL-NETWORK verification (ignored by default; run explicitly with
//! `cargo test -p aero-sources --test live_sources -- --ignored --nocapture`).
//! Uses the production HTTPS transport + the Windows Credential Manager vault.
//! Only public endpoints and Navidrome's publicly documented demo account
//! (`demo`/`demo` on demo.navidrome.org, offered by the project for trying the
//! API) are used. The account is logged out (vault entry deleted) at the end.
//! No secret is ever written to the evidence report.

use std::time::Instant;

use aero_sources::hub::*;
use aero_sources::SourceHub;
use serde_json::{json, Value};

fn evidence(mut report: Value) {
    if let Ok(path) = std::env::var("AERO_EVIDENCE_OUT") {
        if let Ok(text) = serde_json::to_string_pretty(&report) { let _ = std::fs::write(path, text); }
    }
    println!("LIVE_REPORT_JSON_BEGIN");
    println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    println!("LIVE_REPORT_JSON_END");
    let _ = &mut report;
}

fn probe(path: &std::path::Path) -> Value {
    match aero_audio::AudioEngine::probe(path) {
        Ok(p) => serde_json::to_value(p).unwrap_or(Value::Null),
        Err(e) => json!({"probeError": format!("{e}")}),
    }
}

#[test]
#[ignore = "requires real internet access; run explicitly for evidence"]
fn live_real_sources_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("aero.sqlite");
    let hub = SourceHub::new(dir.path(), &db).expect("production hub");
    let mut report = json!({
        "generatedAtMs": now_ms(), "transport": hub.transport_label(), "vaultBackend": hub.vault_kind(),
        "note": "Real HTTPS requests to official public APIs. No mock/scripted transport. Secrets are never included.",
    });
    let catalog: Vec<Value> = hub.catalog().into_iter().map(|s| json!({"id": s.id, "name": s.name, "auth": s.capabilities.auth, "streamKind": s.capabilities.stream_kind, "signedIn": s.signed_in, "available": s.available, "hosts": s.hosts})).collect();
    report["catalog"] = json!(catalog);

    // ---------------- Navidrome / OpenSubsonic (authenticated real session) ----------------
    let mut nav = json!({});
    match hub.login("navidrome", None, Some("Navidrome public demo".into()), Some("https://demo.navidrome.org".into()), Some("demo".into()), Some("demo".into())) {
        Ok(v) => {
            let account_id = v["account"]["accountId"].as_str().unwrap().to_string();
            nav["login"] = json!({"ok": true, "active": v["active"], "vaultBackend": v["vaultBackend"], "serverUrl": "https://demo.navidrome.org", "username": "demo"});
            nav["vaultEntryPresentAfterLogin"] = json!(hub.vault_contains("navidrome", &account_id));
            let meta = hub.raw_account_metadata().unwrap_or_default();
            nav["metadataContainsPassword"] = json!(meta.contains("demo\"") && meta.contains("password"));
            match hub.verify_account(&account_id) { Ok(vv) => nav["verify"] = vv, Err(e) => nav["verifyError"] = json!(e) }
            let mut chosen: Option<aero_sources::RemoteTrack> = None;
            let mut chosen_query: Option<String> = None;
            let mut search_log = Vec::new();
            for q in ["love", "night", "blue", "the", "a"] {
                match hub.search_source("navidrome", None, q, Some(5), false, None) {
                    Ok(r) => {
                        search_log.push(json!({"query": q, "returned": r.items.len(), "tookMs": r.took_ms, "fromCache": r.from_cache, "first": r.items.first().map(|t| json!({"id": t.id, "title": t.title, "artist": t.artists, "album": t.album, "durationMs": t.duration_ms, "format": t.format_hint, "streamKind": t.stream_kind}))}));
                        if chosen.is_none() && !r.items.is_empty() { chosen = Some(r.items[0].clone()); chosen_query = Some(q.to_string()); }
                        if !r.items.is_empty() { break; }
                    }
                    Err(e) => search_log.push(json!({"query": q, "error": e})),
                }
            }
            nav["search"] = json!(search_log);
            if let Some(t) = chosen {
                // Warm repeat (real cache hit).
                let r2 = hub.search_source("navidrome", None, chosen_query.as_deref().unwrap_or("love"), Some(5), false, None);
                if let Ok(rr) = r2 { nav["warmRepeat"] = json!({"fromCache": rr.from_cache, "tookMs": rr.took_ms, "cachedAtMs": rr.cached_at_ms, "items": rr.items.len()}); }
                match hub.fetch_audio("navidrome", None, &t.source_track_id, t.format_hint.as_deref()) {
                    Ok(a) => {
                        let p = probe(&a.path);
                        nav["playbackDownload"] = json!({"bytes": a.bytes, "cached": a.cached, "refreshed": a.refreshed, "streamKind": a.stream_kind, "probe": p, "decodedDurationMs": p["durationMs"]});
                        nav["downloadAgainFromDiskCache"] = json!(hub.fetch_audio("navidrome", None, &t.source_track_id, t.format_hint.as_deref()).map(|a| json!({"cached": a.cached, "bytes": a.bytes})).unwrap_or(json!(null)));
                    }
                    Err(e) => nav["playbackDownloadError"] = json!(e),
                }
                if let Some(cref) = &t.cover_ref {
                    match hub.fetch_cover("navidrome", None, cref) { Ok(c) => nav["cover"] = json!({"mime": c.mime, "bytes": c.bytes.len(), "firstBytes": c.bytes.iter().take(4).map(|b| format!("{b:02x}")).collect::<Vec<_>>()}), Err(e) => nav["coverError"] = json!(e) }
                }
            }
            match hub.library_collections("navidrome", None, "playlists", 10) {
                Ok(pls) => {
                    nav["playlists"] = json!({"count": pls.len(), "first": pls.first().map(|p| json!({"id": p.id, "name": p.name, "trackCount": p.track_count, "owner": p.owner}))});
                    if let Some(p) = pls.first() {
                        match hub.library_collection_tracks("navidrome", None, "playlists", &p.id) { Ok(d) => nav["firstPlaylistTracks"] = json!({"name": d.name, "count": d.tracks.len(), "firstTitle": d.tracks.first().map(|t| t.title.clone())}), Err(e) => nav["playlistTracksError"] = json!(e) }
                    }
                }
                Err(e) => nav["playlistsError"] = json!(e),
            }
            match hub.library_collections("navidrome", None, "albums", 5) {
                Ok(als) => nav["albums"] = json!({"count": als.len(), "first": als.first().map(|p| json!({"id": p.id, "name": p.name, "artist": p.owner, "trackCount": p.track_count}))}),
                Err(e) => nav["albumsError"] = json!(e),
            }
            let out = hub.logout(&account_id).unwrap_or(json!(null));
            nav["logout"] = json!({"secretRemoved": out["secretRemoved"], "vaultEntryPresentAfterLogout": hub.vault_contains("navidrome", &account_id), "remaining": out["remainingAccountsForSource"]});
        }
        Err(e) => { nav["loginError"] = json!(e); }
    }
    report["navidrome"] = nav;

    // ---------------- Anonymous public sources (real search → real stream → decode probe) ----------------
    for (sid, query) in [("audius", "electronic"), ("deezer", "daft punk"), ("itunes", "daft punk"), ("archive", "title:(jazz) AND format:(MP3)")] {
        let started = Instant::now();
        let mut entry = json!({"query": query});
        match hub.search_source(sid, None, query, Some(3), false, None) {
            Ok(r) => {
                entry["searchTookMs"] = json!((started.elapsed().as_secs_f64() * 1000.0 * 1000.0).round() / 1000.0);
                entry["returned"] = json!(r.items.len());
                entry["itemsPreview"] = json!(r.items.iter().map(|t| json!({"id": t.id, "title": t.title, "artists": t.artists, "album": t.album, "durationMs": t.duration_ms, "streamKind": t.stream_kind, "playable": t.playable, "formatHint": t.format_hint, "hasCover": t.cover_ref.is_some()})).collect::<Vec<_>>());
                let w = Instant::now();
                match hub.search_source(sid, None, query, Some(3), false, None) {
                    Ok(r2) => entry["warmRepeat"] = json!({"fromCache": r2.from_cache, "tookMs": r2.took_ms, "wallMs": (w.elapsed().as_secs_f64() * 1_000_000.0).round() / 1000.0, "items": r2.items.len()}),
                    Err(e) => entry["warmRepeatError"] = json!(e),
                }
                if let Some(t) = r.items.iter().find(|t| t.playable) {
                    entry["chosen"] = json!({"id": t.id, "title": t.title});
                    match hub.fetch_audio(sid, None, &t.source_track_id, t.format_hint.as_deref()) {
                        Ok(a) => {
                            let p = probe(&a.path);
                            entry["playbackDownload"] = json!({"bytes": a.bytes, "cached": a.cached, "refreshed": a.refreshed, "streamKind": a.stream_kind, "formatHint": a.format_hint, "probe": p});
                        }
                        Err(e) => entry["playbackDownloadError"] = json!(e),
                    }
                    if let Some(cref) = &t.cover_ref {
                        if sid == "archive" || sid == "audius" || sid == "deezer" || sid == "itunes" {
                            match hub.fetch_cover(sid, None, cref) { Ok(c) => entry["cover"] = json!({"mime": c.mime, "bytes": c.bytes.len()}), Err(e) => entry["coverError"] = json!(e) }
                        }
                    }
                }
            }
            Err(e) => entry["searchError"] = json!(e),
        }
        report[sid] = entry;
    }

    // ---------------- LRCLIB online lyrics ----------------
    match hub.fetch_lyrics("Take On Me", "a-ha", Some("Hunting High and Low"), Some(225_000)) {
        Ok(l) => report["lyrics"] = json!({"provider": l.provider, "found": l.found, "synced": l.synced, "lines": l.lines.len(), "firstLines": l.lines.iter().take(3).collect::<Vec<_>>(), "trackName": l.track_name, "artistName": l.artist_name}),
        Err(e) => report["lyricsError"] = json!(e),
    }

    // ---------------- Explainable outbound activity (sanitized) ----------------
    let acts: Vec<Value> = hub.activity(200).iter().map(|a| json!({"op": a.op, "sourceId": a.source_id, "host": a.host, "outcome": a.outcome, "bytes": a.bytes, "tookMs": a.took_ms, "detail": a.detail})).collect();
    let acts_text = serde_json::to_string(&acts).unwrap_or_default();
    report["activityCount"] = json!(acts.len());
    report["activitySample"] = json!(acts.iter().take(14).collect::<Vec<_>>());
    report["activityContainsDemoPassword"] = json!(acts_text.to_lowercase().contains("password=demo") || acts_text.contains("demo\"") || acts_text.contains("&t="));
    let cache = hub.cache_stats();
    report["cacheStats"] = serde_json::to_value(cache).unwrap();
    let mut ac = serde_json::to_value(hub.audio_cache_stats()).unwrap();
    if let Some(o) = ac.as_object_mut() { o.insert("dir".into(), json!("<sandbox-temp>/cache/remote")); }
    report["audioCache"] = ac;
    report["completedAtMs"] = json!(now_ms());
    hub.shutdown();
    evidence(report);
}
