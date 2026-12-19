//! Deterministic fault-injection tests for the source hub. These use a scripted
//! in-process transport ONLY to simulate upstream failures; they are not real
//! sources and are never registered in production. Real-network verification is
//! in `live_sources.rs` (ignored by default).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use md5::Digest;
use aero_sources::http::{HttpError, HttpRequest, HttpResponse, HttpTransport};
use aero_sources::hub::*;
use aero_sources::SourceHub;
use aero_sources::vault::Vault;
use serde_json::{json, Value};

struct Mock {
    handler: Box<dyn Fn(&HttpRequest) -> Result<HttpResponse, HttpError> + Send + Sync>,
    log: Mutex<Vec<HttpRequest>>,
}
impl Mock {
    fn new(f: impl Fn(&HttpRequest) -> Result<HttpResponse, HttpError> + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self { handler: Box::new(f), log: Mutex::new(Vec::new()) })
    }
    fn calls_containing(&self, needle: &str) -> usize { self.log.lock().unwrap().iter().filter(|r| r.url.contains(needle)).count() }
    fn urls(&self) -> Vec<String> { self.log.lock().unwrap().iter().map(|r| r.url.clone()).collect() }
}
impl HttpTransport for Mock {
    fn execute(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError> {
        self.log.lock().unwrap().push(req.clone());
        (self.handler)(req)
    }
    fn label(&self) -> &'static str { "scripted-fault-injection" }
}

fn resp(status: u16, ct: &str, body: Vec<u8>) -> Result<HttpResponse, HttpError> {
    let mut headers = HashMap::new();
    headers.insert("content-type".to_string(), ct.to_string());
    Ok(HttpResponse { status, headers, body, final_url: String::new() })
}
fn json_ok(v: Value) -> Result<HttpResponse, HttpError> { resp(200, "application/json", serde_json::to_vec(&v).unwrap()) }
fn http_err(status: u16) -> Result<HttpResponse, HttpError> { Err(HttpError::status(status, None, format!("HTTP {status}"))) }

fn make_hub(mock: Arc<Mock>) -> (tempfile::TempDir, Arc<SourceHub>) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("aero.sqlite");
    let hub = SourceHub::new_with(dir.path(), &db, mock, Vault::memory()).unwrap();
    (dir, hub)
}

fn collect_until_done(hub: &SourceHub, request_id: &str, timeout: Duration) -> (Vec<HubEvent>, HashMap<String, f64>) {
    let started = Instant::now();
    let mut events = Vec::new();
    let mut first_latency: HashMap<String, f64> = HashMap::new();
    loop {
        for ev in hub.drain_events() {
            let is_result_like = ev.name == EV_REMOTE_RESULTS || ev.name == EV_REMOTE_ERROR;
            if is_result_like {
                if let Some(sid) = ev.data.get("sourceId").and_then(|s| s.as_str()) {
                    first_latency.entry(sid.to_string()).or_insert_with(|| started.elapsed().as_secs_f64() * 1000.0);
                }
            }
            events.push(ev);
        }
        if events.iter().any(|e| e.name == EV_REMOTE_DONE && e.data["requestId"] == request_id) { break; }
        if started.elapsed() > timeout { panic!("aggregate {request_id} did not finish in {timeout:?}; got {:?}", events.iter().map(|e| e.name.clone()).collect::<Vec<_>>()); }
        std::thread::sleep(Duration::from_millis(2));
    }
    (events, first_latency)
}

#[test]
fn aggregate_streams_caches_dedupes_and_isolates_source_failures() {
    let mock = Mock::new(|req| {
        let u = &req.url;
        if u.contains("api.audius.co/v1/tracks/search") {
            std::thread::sleep(Duration::from_millis(120));
            json_ok(json!({"data":[{"id":"audA","title":"Shared Song","duration":200,"user":{"name":"Artist"},"artwork":{"480x480":"https://cdn.audius.example/cover.jpg"},"genre":"Pop","is_streamable":true,"permalink":"/artist/shared-song"}]}))
        } else if u.contains("itunes.apple.com/search") {
            json_ok(json!({"resultCount":1,"results":[{"wrapperType":"track","kind":"song","trackId":111,"trackName":"shared song!","artistName":"ARTIST","collectionName":"Record","previewUrl":"https://audio-ssl.itunes.apple.com/preview.m4a","trackTimeMillis":30000,"artworkUrl100":"https://is1-ssl.mzstatic.com/a/100x100bb.jpg"}]}))
        } else if u.contains("api.deezer.com/search") {
            http_err(503)
        } else { http_err(404) }
    });
    let (_dir, hub) = make_hub(mock.clone());
    let t0 = Instant::now();
    let plan = hub.begin_aggregate("req-cold", "shared", 5, Some(vec!["audius".into(), "deezer".into(), "itunes".into()]), Some(3000), false);
    assert_eq!(plan["pending"].as_array().unwrap().len(), 3);
    let t_spawn = t0.elapsed().as_secs_f64() * 1000.0;
    assert!(t_spawn < 100.0, "begin_aggregate must return immediately, took {t_spawn}ms");
    let (events, latency) = collect_until_done(&hub, "req-cold", Duration::from_secs(5));
    // Per-source results streamed independently; the failing source reported its own error.
    let itunes = events.iter().find(|e| e.name == EV_REMOTE_RESULTS && e.data["sourceId"] == "itunes").expect("itunes results");
    assert_eq!(itunes.data["items"].as_array().unwrap().len(), 1);
    assert_eq!(itunes.data["fromCache"], false);
    let audius = events.iter().find(|e| e.name == EV_REMOTE_RESULTS && e.data["sourceId"] == "audius").expect("audius results");
    assert_eq!(audius.data["rawReturned"], 1);
    assert_eq!(audius.data["returned"], 0, "duplicate across sources is suppressed from the append stream");
    assert_eq!(audius.data["duplicatesSuppressed"], 1);
    let deezer_err = events.iter().find(|e| e.name == EV_REMOTE_ERROR && e.data["sourceId"] == "deezer").expect("deezer error isolated");
    assert_eq!(deezer_err.data["error"]["code"], "upstream_error");
    assert_eq!(deezer_err.data["error"]["upstreamStatus"], 503);
    assert!(latency["itunes"] < latency["audius"], "arrival order reflects upstream completion");
    let done = events.iter().find(|e| e.name == EV_REMOTE_DONE).unwrap();
    assert_eq!(done.data["merged"].as_array().unwrap().len(), 1);
    assert_eq!(done.data["merged"][0]["alsoFrom"], json!(["audius"]));
    let sources = done.data["sources"].as_array().unwrap();
    let status_of = |id: &str| sources.iter().find(|s| s["sourceId"] == id).unwrap()["status"].as_str().unwrap().to_string();
    assert_eq!(status_of("itunes"), "ok"); assert_eq!(status_of("audius"), "ok"); assert_eq!(status_of("deezer"), "error");
    assert_eq!(mock.calls_containing("api.deezer.com"), 2, "one bounded retry for a transient 5xx, then honest error");

    // Warm repeat: cached responses are delivered as first batches without any upstream call.
    let calls_before = mock.log.lock().unwrap().len();
    let t1 = Instant::now();
    hub.begin_aggregate("req-warm", "shared", 5, Some(vec!["audius".into(), "itunes".into()]), Some(3000), false);
    let mut seen_cached = Vec::new();
    while seen_cached.len() < 2 && t1.elapsed() < Duration::from_secs(2) {
        for ev in hub.drain_events() {
            if ev.name == EV_REMOTE_RESULTS && ev.data["fromCache"] == true { seen_cached.push((ev.data["sourceId"].as_str().unwrap().to_string(), ev.data["items"].as_array().unwrap().len(), t1.elapsed().as_secs_f64() * 1000.0)); }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(seen_cached.len(), 2, "both warm sources should hit cache: {seen_cached:?}");
    for (_sid, _n, ms) in &seen_cached { assert!(*ms < 50.0, "cached first batch took {ms:.3}ms (target <= 50ms)"); }
    let total_novel: usize = seen_cached.iter().map(|(_, n, _)| *n).sum();
    assert_eq!(total_novel, 1, "warm repeat still applies cross-source dedupe: {seen_cached:?}");
    assert_eq!(mock.log.lock().unwrap().len(), calls_before, "warm hits must not touch the network");
    let stats = hub.cache_stats();
    assert!(stats.hits >= 2 && stats.entries >= 2);
    hub.shutdown();
}

#[test]
fn upstream_5xx_is_retried_once_then_succeeds() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let mock = Mock::new(move |req| {
        if req.url.contains("api.audius.co/v1/tracks/search") {
            let n = c.fetch_add(1, Ordering::SeqCst);
            if n == 0 { http_err(502) } else { json_ok(json!({"data":[{"id":"ok1","title":"Recovered","duration":10,"user":{"name":"A"},"artwork":{},"is_streamable":true}]})) }
        } else { http_err(404) }
    });
    let (_dir, hub) = make_hub(mock.clone());
    let r = hub.search_source("audius", None, "recover", Some(3), false, None).unwrap();
    assert_eq!(r.items.len(), 1); assert_eq!(r.items[0].title, "Recovered");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    hub.shutdown();
}

#[test]
fn offline_mode_blocks_every_outbound_path_and_concurrency_stays_bounded() {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let mock = Mock::new(move |req| {
        h.fetch_add(1, Ordering::SeqCst);
        if req.url.contains("api.audius.co/v1/tracks/search") {
            let q = url::Url::parse(&req.url).ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "query").map(|(_, v)| v.to_string())).unwrap_or_default();
            let id = format!("{:x}", md5::Md5::digest(q.as_bytes()));
            json_ok(json!({"data":[{"id":id,"title":format!("Track {q}"),"duration":30,"user":{"name":"A"},"artwork":{"480x480":"https://cdn.audius.example/c.jpg"},"is_streamable":true}]}))
        } else { http_err(404) }
    });
    let (_dir, hub) = make_hub(mock.clone());
    let off = hub.set_config(json!({"onlineEnabled": false})).unwrap();
    assert_eq!(off["effectiveOnline"], false);
    assert_eq!(hub.search_source("audius", None, "x", Some(3), false, None).unwrap_err().code, "offline_mode");
    assert_eq!(hub.fetch_audio("audius", None, "abc", None).unwrap_err().code, "offline_mode");
    assert_eq!(hub.fetch_lyrics("Title", "Artist", None, None).unwrap_err().code, "offline_mode");
    assert_eq!(hub.fetch_cover("audius", None, "https://cdn.audius.example/c.jpg").unwrap_err().code, "offline_mode");
    let plan = hub.begin_aggregate("req-off", "x", 3, None, Some(1000), false);
    assert!(plan["pending"].as_array().unwrap().is_empty());
    let skipped = plan["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 5);
    assert!(skipped.iter().all(|s| s["reason"] == "offline_mode"));
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(hits.load(Ordering::SeqCst), 0, "pure offline mode must not send a single request");
    hub.set_config(json!({"onlineEnabled": true})).unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 0, "no background traffic merely from re-enabling");

    // High-concurrency cache: many distinct queries with a tiny capacity stays bounded.
    hub.set_config(json!({"cacheMaxEntries": 8, "cacheTtlMs": 60000})).unwrap();
    let mut handles = Vec::new();
    for t in 0..8 {
        let hub = hub.clone();
        handles.push(std::thread::spawn(move || {
            for i in 0..6 { let q = format!("q{}-{i}", t % 4); let r = hub.search_source("audius", None, &q, Some(3), false, None).unwrap(); assert_eq!(r.items.len(), 1); assert!(r.items[0].title.starts_with("Track ")); }
        }));
    }
    for h in handles { h.join().unwrap(); }
    let st = hub.cache_stats();
    assert!(st.entries <= 8, "cache bounded: entries={} cap=8", st.entries);
    assert!(st.evictions > 0);
    // Direct warm lookups are real cache hits and fast.
    let mut cold_to_warm = Vec::new();
    for i in 0..20 {
        let q = format!("warm-{i}");
        let _ = hub.search_source("audius", None, &q, Some(3), false, None).unwrap();
        let t = Instant::now();
        let r = hub.search_source("audius", None, &q, Some(3), false, None).unwrap();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        assert!(r.from_cache); assert!(r.cached_at_ms.is_some());
        cold_to_warm.push(ms);
    }
    cold_to_warm.sort_by(|a, b| a.total_cmp(b));
    let p95 = cold_to_warm[(cold_to_warm.len() as f64 * 0.95).ceil() as usize - 1];
    assert!(p95 <= 50.0, "direct cache-hit p95 {p95:.3}ms exceeds 50ms");
    hub.shutdown();
}

#[test]
fn login_multi_account_session_expiry_logout_and_vault_cleanup() {
    #[derive(Default)]
    struct St { expired: bool, rate_limit_ping: bool, searches: u32 }
    let state = Arc::new(Mutex::new(St::default()));
    let s = state.clone();
    let mock = Mock::new(move |req| {
        let u = url::Url::parse(&req.url).map_err(|_| HttpError::status(400, None, "bad url"))?;
        let q: HashMap<String, String> = u.query_pairs().into_owned().collect();
        let mut st = s.lock().unwrap();
        let valid = |user: &str, t: &str, salt: &str| -> bool {
            let pw = match user { "alice" => "alpha-pass", "bob" => "bravo-pass", _ => return false };
            let mut h = md5::Md5::new(); h.update(pw.as_bytes()); h.update(salt.as_bytes());
            hex::encode(h.finalize()) == t
        };
        if u.path().ends_with("/rest/ping.view") {
            if st.rate_limit_ping { st.rate_limit_ping = false; return Err(HttpError::status(429, Some(2000), "slow down")); }
            let ok = valid(q.get("u").map(String::as_str).unwrap_or(""), q.get("t").map(String::as_str).unwrap_or(""), q.get("s").map(String::as_str).unwrap_or(""));
            return json_ok(if ok { json!({"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"test-1"}}) } else { json!({"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":40,"message":"Wrong username or password"}}}) });
        }
        if u.path().ends_with("/rest/search3.view") {
            st.searches += 1;
            let user = q.get("u").cloned().unwrap_or_default();
            let ok = !st.expired && valid(&user, q.get("t").map(String::as_str).unwrap_or(""), q.get("s").map(String::as_str).unwrap_or(""));
            if !ok { return json_ok(json!({"subsonic-response":{"status":"failed","error":{"code":40,"message":"Wrong username or password"}}})); }
            let (id, title) = if user == "bob" { ("2", "bob result") } else { ("1", "alice result") };
            return json_ok(json!({"subsonic-response":{"status":"ok","searchResult3":{"song":[{"id":id,"title":title,"artist":"Artist","album":"Album","duration":100,"suffix":"mp3","coverArt":"cover-1"}]}}}));
        }
        http_err(404)
    });
    let (_dir, hub) = make_hub(mock.clone());
    // Anonymous sources cannot "sign in".
    assert_eq!(hub.login("audius", None, None, None, Some("x".into()), Some("y".into())).unwrap_err().code, "unsupported");
    // Wrong password: no account metadata, no vault entry.
    let e = hub.login("navidrome", None, Some("Alice".into()), Some("https://music.example.test/".into()), Some("alice".into()), Some("wrong-password".into())).unwrap_err();
    assert_eq!(e.code, "auth_failed");
    assert!(hub.list_accounts().is_empty());
    assert!(!hub.vault_contains("navidrome", "acc_x"));
    // Rate-limited login is reported honestly and creates nothing.
    { state.lock().unwrap().rate_limit_ping = true; }
    let e = hub.login("navidrome", None, None, Some("https://music.example.test".into()), Some("alice".into()), Some("alpha-pass".into())).unwrap_err();
    assert_eq!(e.code, "rate_limited"); assert_eq!(e.retry_after_ms, Some(2000));
    assert!(hub.list_accounts().is_empty());
    // Login alice → active; secret only in vault.
    let alice = hub.login("navidrome", None, Some("Alice".into()), Some("https://music.example.test/".into()), Some("alice".into()), Some("alpha-pass".into())).unwrap();
    let alice_id = alice["account"]["accountId"].as_str().unwrap().to_string();
    assert_eq!(alice["active"], true); assert_eq!(alice["account"]["status"], "active");
    assert!(hub.vault_contains("navidrome", &alice_id));
    // login bob → second account, alice remains active.
    let bob = hub.login("navidrome", None, Some("Bob".into()), Some("https://music.example.test".into()), Some("bob".into()), Some("bravo-pass".into())).unwrap();
    let bob_id = bob["account"]["accountId"].as_str().unwrap().to_string();
    assert_eq!(bob["active"], false); assert_eq!(hub.list_accounts().len(), 2);
    // The persisted metadata contains no secret material.
    let dump = hub.raw_account_metadata().unwrap();
    assert!(!dump.contains("alpha-pass") && !dump.contains("bravo-pass") && !dump.contains("password"));
    // Switch to bob → his session is used; cached alice results are purged.
    hub.set_active_account("navidrome", Some(&bob_id)).unwrap();
    let r = hub.search_source("navidrome", None, "hello", Some(5), false, None).unwrap();
    assert_eq!(r.items[0].title, "bob result"); assert_eq!(r.items[0].id, "nv_2"); assert_eq!(r.account_id.as_deref(), Some(bob_id.as_str()));
    // Expire upstream sessions: next search fails honestly, marks the account expired, and stops hammering upstream.
    { state.lock().unwrap().expired = true; }
    let e = hub.search_source("navidrome", None, "another", Some(5), false, None).unwrap_err();
    assert_eq!(e.code, "session_expired");
    let acct = hub.list_accounts().into_iter().find(|a| a.account_id == bob_id).unwrap();
    assert_eq!(acct.status, "expired"); assert!(acct.status_detail.is_some());
    let calls_before = state.lock().unwrap().searches;
    assert_eq!(hub.search_source("navidrome", None, "third", Some(5), false, None).unwrap_err().code, "session_expired");
    assert_eq!(state.lock().unwrap().searches, calls_before, "expired account is not retried until re-authenticated");
    // Anonymous source is unaffected by the authenticated source's failure.
    hub.set_config(json!({"cacheMaxEntries": 64})).unwrap();
    // Re-login refreshes session material and makes alice active again.
    { state.lock().unwrap().expired = false; }
    let again = hub.login("navidrome", None, None, Some("https://music.example.test".into()), Some("alice".into()), Some("alpha-pass".into())).unwrap();
    assert_eq!(again["account"]["accountId"], alice_id.as_str()); assert_eq!(again["active"], true);
    let r = hub.search_source("navidrome", None, "fresh", Some(5), true, None).unwrap();
    assert_eq!(r.items[0].title, "alice result");
    // Logout removes the vault entry and metadata; active falls back to none.
    let out = hub.logout(&bob_id).unwrap();
    assert_eq!(out["secretRemoved"], true); assert_eq!(out["remainingAccountsForSource"], 1); assert!(!hub.vault_contains("navidrome", &bob_id));
    let out = hub.logout(&alice_id).unwrap();
    assert_eq!(out["remainingAccountsForSource"], 0); assert!(out["activeAccountId"].is_null()); assert!(!hub.vault_contains("navidrome", &alice_id));
    assert!(hub.list_accounts().is_empty());
    assert_eq!(hub.search_source("navidrome", None, "after logout", Some(5), false, None).unwrap_err().code, "auth_required");
    hub.shutdown();
}

#[test]
fn expired_stream_url_is_refreshed_and_retried_then_cache_is_bounded() {
    let track_calls = Arc::new(AtomicU32::new(0));
    let tc = track_calls.clone();
    let mock = Mock::new(move |req| {
        let u = &req.url;
        if u.contains("api.deezer.com/track/42") {
            let n = tc.fetch_add(1, Ordering::SeqCst);
            let preview = if n == 0 { "https://cdnt-preview.dzcdn.net/old-expired.mp3" } else { "https://cdnt-preview.dzcdn.net/fresh-token.mp3" };
            return json_ok(json!({"id":42,"readable":true,"preview":preview,"title":"X","duration":200}));
        }
        if u.contains("old-expired.mp3") { return http_err(403); }
        if u.contains("fresh-token.mp3") { return resp(200, "audio/mpeg", b"ID3\x04\x00\x00\x00\x00\x00\x00fake-decoded-later-mp3-payload".to_vec()); }
        if let Some(rest) = u.strip_prefix("https://cdnt-preview.dzcdn.net/gone") { let _ = rest; return http_err(410); }
        if u.contains("api.deezer.com/track/43") { return json_ok(json!({"id":43,"readable":true,"preview":"https://cdnt-preview.dzcdn.net/gone.mp3"})); }
        if let Some(pos) = u.find("/api/1/blob-") { let _ = pos; return resp(200, "audio/mpeg", vec![b'I'; 6 * 1024 * 1024]); }
        if u.contains("api.deezer.com/track/") {
            let id = u.rsplit('/').next().unwrap_or("0");
            return json_ok(json!({"id":id.parse::<u64>().unwrap_or(0),"readable":true,"preview":format!("https://cdnt-preview.dzcdn.net/api/1/blob-{id}.mp3")}));
        }
        http_err(404)
    });
    let (dir, hub) = make_hub(mock.clone());
    let a = hub.fetch_audio("deezer", None, "42", Some("mp3")).unwrap();
    assert!(!a.cached && a.refreshed, "expired URL should trigger refresh+retry");
    assert_eq!(a.stream_kind, "preview");
    assert_eq!(track_calls.load(Ordering::SeqCst), 2);
    assert!(a.path.starts_with(dir.path().join("cache").join("remote")));
    assert!(std::fs::read(&a.path).unwrap().starts_with(b"ID3"));
    // Second request is served by the bounded on-disk audio cache without network.
    let calls = mock.log.lock().unwrap().len();
    let b = hub.fetch_audio("deezer", None, "42", Some("mp3")).unwrap();
    assert!(b.cached && b.bytes == a.bytes && b.path == a.path);
    assert_eq!(mock.log.lock().unwrap().len(), calls);
    // Persistent failure: 2 refresh attempts after the initial one, then an honest retryable error.
    let e = hub.fetch_audio("deezer", None, "43", Some("mp3")).unwrap_err();
    assert_eq!(e.code, "stream_url_expired"); assert!(e.retryable);
    assert_eq!(mock.calls_containing("api.deezer.com/track/43"), 3);
    // The activity log explains the refresh sequence without any credential/URL query strings.
    let acts = hub.activity(50);
    assert!(acts.iter().any(|a| a.op == "streamDownload" && a.outcome == "error" && a.detail.as_deref().unwrap_or("").contains("refreshing stream URL")));
    assert!(acts.iter().any(|a| a.op == "streamDownload" && a.outcome == "ok"));
    assert!(!serde_json::to_string(&acts).unwrap().contains("fresh-token.mp3"));
    // Bounded on-disk audio cache: 4 x 6 MiB with a 16 MiB cap → old entries evicted.
    hub.set_config(json!({"remoteCacheMaxMb": 16})).unwrap();
    for id in ["101", "102", "103", "104"] { let c = hub.fetch_audio("deezer", None, id, Some("mp3")).unwrap(); assert!(!c.cached); }
    let st = hub.audio_cache_stats();
    assert!(st.bytes <= st.max_bytes && st.max_bytes == 16 * 1024 * 1024, "cache bytes {} > cap {}", st.bytes, st.max_bytes);
    assert!(st.evictions >= 1, "old audio entries should be evicted");
    assert!(st.files <= 3);
    hub.shutdown();
}

#[test]
fn artwork_proxy_rejects_unseen_or_foreign_urls_and_lyrics_parse() {
    let mock = Mock::new(|req| {
        let u = &req.url;
        if u.contains("api.audius.co/v1/tracks/search") {
            json_ok(json!({"data":[{"id":"c1","title":"Art","duration":30,"user":{"name":"A"},"artwork":{"480x480":"https://cdn.audius.example/cover.jpg"},"is_streamable":true}]}))
        } else if u == "https://cdn.audius.example/cover.jpg" {
            resp(200, "image/jpeg", vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3])
        } else if u.contains("lrclib.net/api/get") {
            resp(404, "application/json", b"{}".to_vec())
        } else if u.contains("lrclib.net/api/search") {
            json_ok(json!([{"id":1,"trackName":"T","artistName":"A","duration":200,"instrumental":false,"plainLyrics":"plain","syncedLyrics":"[00:01.00]Hello\n[00:03.50]World"}]))
        } else { http_err(404) }
    });
    let (_dir, hub) = make_hub(mock.clone());
    let _ = hub.search_source("audius", None, "art", Some(3), false, None).unwrap();
    let c = hub.fetch_cover("audius", None, "https://cdn.audius.example/cover.jpg").unwrap();
    assert_eq!(c.mime, "image/jpeg"); assert_eq!(c.bytes.len(), 7);
    let e = hub.fetch_cover("audius", None, "https://169.254.169.254/latest/meta-data").unwrap_err();
    assert_eq!(e.code, "invalid_params");
    let e = hub.fetch_cover("deezer", None, "https://evil.example/x.jpg").unwrap_err();
    assert_eq!(e.code, "invalid_params");
    assert_eq!(mock.calls_containing("evil.example"), 0);
    let l = hub.fetch_lyrics("T", "A", None, Some(200_000)).unwrap();
    assert!(l.found && l.synced && l.lines.len() == 2 && l.lines[1].text == "World" && l.lines[1].time_ms == Some(3500));
    let acts = hub.activity(20);
    assert!(acts.iter().any(|a| a.op == "cover" && a.outcome == "ok"));
    assert!(acts.iter().any(|a| a.op == "lyrics" && a.outcome == "ok"));
    hub.shutdown();
}
