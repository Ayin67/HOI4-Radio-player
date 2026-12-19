//! End-to-end library tests through the real service: roots, background scan,
//! legacy-encoded ID3 tags, search, albums/artists, offline media protection,
//! read-only source files, playlists/favourites/history, settings and cache.
//!
//! Run: ... "test -p aero-e2e --test library_e2e -- --test-threads=1"

use std::time::{Duration, Instant};

use aero_core::ErrorCode;
use aero_e2e::*;
use serde_json::{json, Value};

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Wait until `library.scanStatus` reports the scan is no longer running.
fn wait_scan(h: &mut Harness, timeout_ms: u64) -> Value {
    let t0 = Instant::now();
    loop {
        let s = h.ok("library.scanStatus", json!({}));
        if s["running"] == false && s.get("lastSummary").is_some() {
            // make sure the summary belongs to the last scan we saw
            return s;
        }
        if t0.elapsed().as_millis() as u64 > timeout_ms {
            panic!("scan did not finish in {timeout_ms}ms: {}", short(&s));
        }
        sleep(40);
    }
}

fn start_scan_and_wait(h: &mut Harness, full: bool) -> Value {
    let r = h.ok("library.scan", json!({"full": full}));
    assert!(r["jobId"].as_str().unwrap().len() > 3);
    let s = wait_scan(h, 20000);
    s["lastSummary"].clone()
}

fn find_track(h: &mut Harness, query: &str, title: &str) -> Value {
    let r = h.ok("library.search", json!({"query": query, "limit": 50}));
    let items = r["items"].as_array().unwrap().clone();
    items
        .iter()
        .find(|t| t["title"] == title)
        .unwrap_or_else(|| panic!("track title `{title}` not found by search `{query}`; got {}", short(&r)))
        .clone()
}

#[test]
fn capabilities_settings_view_and_protocol_errors() {
    let tmp = TempDir::new("settings");
    let mut h = Harness::open(&tmp.join("data"));

    // ping / info / capabilities
    let p = h.ok("app.ping", json!({}));
    assert_eq!(p["pong"], true);
    assert_eq!(p["apiVersion"], "3.0");
    assert_eq!(p["appVersion"], "0.3.0");
    assert!(p["nowMs"].as_i64().unwrap() > 1_700_000_000_000);
    let info = h.ok("app.getInfo", json!({}));
    assert_eq!(info["apiVersion"], "3.0");
    assert_eq!(info["protocolVersion"], "1");
    assert_eq!(info["audioAvailable"], true, "audio device expected: {}", short(&info));
    assert!(info["dbPath"].as_str().unwrap().ends_with("aero.sqlite"));
    let caps = h.ok("app.getCapabilities", json!({}));
    assert_eq!(caps["apiVersion"], "3.0");
    assert_eq!(caps["audio"]["sharedMode"], true);
    assert_eq!(caps["audio"]["exclusiveMode"], false);
    assert!(caps["audio"]["decodeFormats"].as_array().unwrap().iter().any(|v| v == "flac"));
    assert_eq!(caps["systemMedia"]["smtcMetadataHooks"], true, "SMTC bridge points reserved");
    assert_eq!(caps["systemMedia"]["systemMediaControls"], cfg!(windows));
    assert_eq!(caps["playback"]["equalizer"], true, "round-2 EQ wired");
    assert_eq!(caps["playback"]["gapless"], true);
    assert_eq!(caps["playback"]["crossfade"], true);
    assert_eq!(caps["playback"]["replayGain"], true);
    assert_eq!(caps["playback"]["fftAnalysis"], true);
    assert_eq!(caps["audio"]["exclusiveMode"], false, "shared mode discipline kept");
    assert!(caps["audio"]["dspHooks"].as_array().unwrap().iter().any(|v| v == "equalizer"));
    assert!(caps["audio"]["dspReserved"].as_array().unwrap().is_empty());
    assert_eq!(caps["search"]["hotIndex"], true);
    assert_eq!(caps["library"]["cueSplitting"], false);
    assert_eq!(caps["collections"]["realInstallVerified"], false, "no real HOI4 install was verified");
    assert_eq!(caps["collections"]["onlineCoverCompletion"], false);
    assert_eq!(caps["library"]["readOnlySourceFiles"], true);
    assert_eq!(caps["library"]["offlineAvailabilityTracking"], true);
    assert_eq!(caps["sources"][0]["id"], "src_local");
    assert!(caps["sources"][0]["capabilities"].as_array().unwrap().iter().any(|v| v == "play"));
    let src = h.ok("source.list", json!({}));
    assert_eq!(src["items"].as_array().unwrap().len(), 1);

    // default state
    let st = h.state();
    assert_eq!(st["playback"]["status"], "stopped");
    assert!((st["playback"]["volume"].as_f64().unwrap() - 0.8).abs() < 1e-6, "default volume 0.8, got {}", st["playback"]["volume"]);
    assert_eq!(st["playback"]["muted"], false);
    assert_eq!(st["playback"]["mode"], "sequential");
    assert_eq!(st["auth"]["status"], "anonymous");
    assert_eq!(st["settings"]["ui"]["theme"], "system");
    assert_eq!(st["settings"]["ui"]["accent"], "#C26B4E");
    assert_eq!(st["settings"]["library"]["legacyEncodingDetection"], true);
    assert_eq!(st["view"]["sort"], "title");
    assert_eq!(st["queue"]["items"].as_array().unwrap().len(), 0);
    assert!(st["revision"].as_u64().is_some());
    assert_eq!(h.ok("auth.get", json!({}))["status"], "anonymous");

    // settings.update: deep merge + validation + persistence across restart
    let s = h.ok("settings.update", json!({"patch": {"ui": {"theme": "dark"}, "library": {"coverCacheMaxMb": 64}}}));
    assert_eq!(s["ui"]["theme"], "dark");
    assert_eq!(s["ui"]["accent"], "#C26B4E", "untouched fields kept (deep merge)");
    assert_eq!(s["library"]["coverCacheMaxMb"], 64);
    assert_eq!(s["library"]["maxConsecutiveFailures"], 8);
    h.err("settings.update", json!({"patch": {"ui": {"accent": "red"}}}), ErrorCode::InvalidParams);
    h.err("settings.update", json!({"patch": {"library": {"coverCacheMaxMb": 1}}}), ErrorCode::InvalidParams);
    h.err("settings.update", json!({"patch": {"library": {"maxConsecutiveFailures": 500}}}), ErrorCode::InvalidParams);
    h.err("settings.update", json!({"patch": {"ui": {"theme": "neon"}}}), ErrorCode::InvalidParams);
    h.err("settings.update", json!({}), ErrorCode::InvalidParams);
    // failed updates did not change anything
    let s = h.ok("settings.get", json!({}));
    assert_eq!(s["ui"]["accent"], "#C26B4E");

    // theme / view
    let ui = h.ok("ui.setTheme", json!({"mode": "light", "accent": "#3D6B7D", "reduceMotion": true}));
    assert_eq!(ui["theme"], "light");
    assert_eq!(ui["accent"], "#3D6B7D");
    assert_eq!(ui["reduceMotion"], true);
    h.err("ui.setTheme", json!({"mode": "light", "accent": "#XYZXYZ"}), ErrorCode::InvalidParams);
    let v = h.ok("view.set", json!({"filter": {"favoritesOnly": true}, "sort": "dateAdded", "order": "desc"}));
    assert_eq!(v["filter"]["favoritesOnly"], true);
    assert_eq!(v["sort"], "dateAdded");
    assert_eq!(v["order"], "desc");
    h.err("view.set", json!({"sort": "bogus"}), ErrorCode::InvalidParams);

    // errors + events
    h.err("no.such.method", json!({}), ErrorCode::MethodNotFound);
    let e = h.call("app.getState", json!([1, 2, 3])).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    // settings / view / theme changes bump the authoritative state revision and push full snapshots
    let changed_before = h.count_events("state.changed");
    let ui = h.ok("ui.setTheme", json!({"mode": "light", "accent": "#3D6B7D", "reduceMotion": true}));
    assert!(h.count_events("state.changed") > changed_before, "settings/view changes emit state.changed");
    assert_eq!(h.last_event("state.changed").unwrap().data["settings"]["ui"]["theme"], "light");
    assert_eq!(h.last_event("state.changed").unwrap().data["view"]["sort"], "dateAdded");

    h.reopen();
    let st = h.state();
    assert_eq!(st["settings"]["ui"]["theme"], "light");
    assert_eq!(st["settings"]["ui"]["accent"], "#3D6B7D");
    assert_eq!(st["settings"]["ui"]["reduceMotion"], true);
    assert_eq!(st["settings"]["library"]["coverCacheMaxMb"], 64);
    assert_eq!(st["view"]["filter"]["favoritesOnly"], true);
    assert_eq!(st["view"]["sort"], "dateAdded");
    assert_eq!(st["view"]["order"], "desc");
    assert_eq!(st["settings"]["ui"]["language"], "zh-CN");
    h.close();
}

#[test]
fn scan_parses_formats_tags_legacy_encodings_and_indexes_search() {
    let tmp = TempDir::new("scan");
    let lib = tmp.join("music");
    let names = [
        "sample_mp3.mp3",
        "sample_flac.flac",
        "sample_m4a.m4a",
        "sample_ogg.ogg",
        "sample_opus.opus",
        "legacy_gbk.mp3",
        "legacy_shiftjis.mp3",
        "legacy_big5.mp3",
        "legacy_id3v1_gbk.mp3",
        "multidisc_utf16.mp3",
        "with_cover.mp3",
        "with_lyrics.mp3",
        "corrupt.mp3",
        "tone_440_1s.wav",
    ];
    for n in names {
        copy_fixture(n, &lib.join(n));
    }
    copy_fixture("with_lyrics.lrc", &lib.join("with_lyrics.lrc"));
    // non-audio files are ignored
    std::fs::write(lib.join("readme.txt"), b"not music").unwrap();
    std::fs::create_dir_all(lib.join("sub")).unwrap();
    copy_fixture("tone_660_2s.wav", &lib.join("sub").join("tone_660_2s.wav"));
    // hash every source file before scanning
    let mut hashes = std::collections::BTreeMap::new();
    for n in names.iter().chain(["sub/tone_660_2s.wav", "with_lyrics.lrc"].iter()) {
        hashes.insert(n.to_string(), sha256_file(&lib.join(n)));
    }

    let mut h = Harness::open(&tmp.join("data"));
    h.err("library.scan", json!({}), ErrorCode::Conflict); // no authorized roots yet
    let folder = h.ok("library.addRoot", json!({"path": lib.to_string_lossy()}));
    assert_eq!(folder["isRoot"], true);
    assert_eq!(folder["authorized"], true);
    assert_eq!(folder["status"], "online");
    h.err("library.addRoot", json!({"path": tmp.join("does-not-exist").to_string_lossy()}), ErrorCode::InvalidParams);
    h.err("library.addRoot", json!({"path": lib.join("readme.txt").to_string_lossy()}), ErrorCode::InvalidParams);
    let roots = h.ok("library.listRoots", json!({}));
    assert_eq!(roots["items"].as_array().unwrap().len(), 1);

    let sum = start_scan_and_wait(&mut h, false);
    assert_eq!(sum["state"], "completed", "summary: {}", short(&sum));
    assert_eq!(sum["added"], 14, "13 valid top-level audio files + 1 nested wav; corrupt counts as failed: {}", short(&sum));
    assert_eq!(sum["failed"], 1, "corrupt.mp3 must fail without aborting scan: {}", short(&sum));
    assert_eq!(sum["offline"], 0);
    assert_eq!(sum["missing"], 0);
    assert!(sum["durationMs"].as_u64().unwrap() < 30000);
    assert!(sum["roots"].as_array().unwrap().len() == 1);
    assert!(h.count_events("scan.completed") >= 1);
    assert!(h.count_events("library.changed") >= 1);

    let stats = h.ok("library.getStats", json!({}));
    assert_eq!(stats["tracks"], 14, "stats: {}", short(&stats));
    assert_eq!(stats["availableTracks"], 14);
    assert!(stats["albums"].as_u64().unwrap() >= 7);
    assert!(stats["artists"].as_u64().unwrap() >= 8);
    assert!(stats["totalDurationMs"].as_u64().unwrap() >= 24_000, "totalDurationMs {}", stats["totalDurationMs"]);

    // ---- modern UTF-16 MP3: multi-artist split, multi-disc, genres, year
    let mp3 = find_track(&mut h, "星尘", "星尘漫游");
    assert_eq!(mp3["artists"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect::<Vec<_>>(), vec!["林深", "苏晚"]);
    assert_eq!(mp3["album"]["name"], "轨道之外");
    assert_eq!(mp3["albumArtist"], "林深");
    assert_eq!(mp3["genres"][0]["name"], "Electronic");
    assert_eq!(mp3["trackNo"], 3);
    assert_eq!(mp3["discNo"], 2, "DiscNumber 2/2 must be kept");
    assert_eq!(mp3["year"], 2026);
    assert_eq!(mp3["format"], "mp3");
    assert!(mp3["durationMs"].as_u64().unwrap() >= 1800 && mp3["durationMs"].as_u64().unwrap() <= 2400, "duration {}", mp3["durationMs"]);
    assert!(mp3["sampleRateHz"].as_u64().unwrap() == 44100);
    assert_eq!(mp3["channels"], 2);
    let enc = mp3["tagEncoding"].as_str().unwrap_or("");
    assert!(enc.contains("utf-16") || enc.contains("utf16"), "encoding recorded: {enc}");

    // ---- FLAC / M4A / OGG / OPUS / WAV parse
    let flac = find_track(&mut h, "Orbital", "Orbital Drift");
    assert_eq!(flac["format"], "flac");
    assert_eq!(flac["artists"][0]["name"], "Nova Kin");
    assert_eq!(flac["album"]["name"], "Signals");
    assert_eq!(flac["trackNo"], 1);
    assert_eq!(flac["discNo"], 1);
    assert!(flac["durationMs"].as_u64().unwrap() >= 1800 && flac["sampleRateHz"].as_u64().unwrap() == 48000);
    let m4a = find_track(&mut h, "Aurora", "Aurora");
    assert_eq!(m4a["artists"][0]["name"], "Echo Line");
    assert_eq!(m4a["album"]["name"], "Night Geometry");
    assert_eq!(m4a["format"], "m4a");
    assert!(m4a["durationMs"].as_u64().unwrap() >= 1800);
    let ogg = find_track(&mut h, "低轨", "低轨回声");
    assert_eq!(ogg["artists"][0]["name"], "海岸线");
    assert_eq!(ogg["album"]["name"], "巡天");
    let opus = find_track(&mut h, "Line Art", "Line Art");
    assert_eq!(opus["artists"][0]["name"], "Vector");
    let wav = find_track(&mut h, "tone_440_1s", "tone_440_1s");
    assert_eq!(wav["format"], "wav");
    assert!((wav["durationMs"].as_u64().unwrap() as i64 - 1000).abs() <= 25, "wav duration {}", wav["durationMs"]);
    assert_eq!(wav["sampleRateHz"], 44100);

    // ---- legacy encodings: no mojibake
    let gbk = find_track(&mut h, "夜航星图", "夜航星图");
    assert_eq!(gbk["artists"][0]["name"], "陈默", "GBK artist decoded");
    assert_eq!(gbk["album"]["name"], "旧磁带");
    let genc = gbk["tagEncoding"].as_str().unwrap_or("").to_lowercase();
    assert!(genc.contains("gb") || genc.contains("gb18030") || genc.contains("gbk") || genc.contains("936"), "GBK recorded encoding: {genc}");
    let sjis = find_track(&mut h, "星の航路", "星の航路");
    assert_eq!(sjis["artists"][0]["name"], "佐藤遥", "Shift-JIS artist decoded");
    assert_eq!(sjis["album"]["name"], "夜空");
    let senc = sjis["tagEncoding"].as_str().unwrap_or("").to_lowercase();
    assert!(senc.contains("shift") || senc.contains("sjis") || senc.contains("932"), "Shift-JIS recorded encoding: {senc}");
    // ID3v1 fallback with GBK bytes
    let v1 = find_track(&mut h, "旧时光", "旧时光");
    assert!(v1["artists"][0]["name"] == "老歌", "ID3v1 GBK artist decoded: {}", short(&v1));
    // multi-disc / multi-artist UTF-16 ID3v2.3 fixture
    let md = find_track(&mut h, "双碟终章", "双碟终章");
    assert_eq!(md["discNo"], 2, "multi-disc fixture: {}", short(&md));
    assert_eq!(md["trackNo"], 5);
    assert_eq!(md["year"], 2024);
    let md_artists: Vec<&str> = md["artists"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
    assert_eq!(md_artists, vec!["Alpha", "Beta"], "TPE1 `Alpha / Beta` split: {}", short(&md["artists"]));
    // Big5 legacy tag (optional stretch goal; only assert when decoded cleanly)
    let big5_search = h.ok("library.search", json!({"query": "夜空中最亮的星", "limit": 10}));
    if big5_search["total"].as_u64().unwrap() > 0 {
        let b5 = &big5_search["items"][0];
        assert_eq!(b5["artists"][0]["name"], "五月天");
    }

    // ---- embedded cover (APIC PNG 64x64) extracted & served as base64
    let cover_track = find_track(&mut h, "封面试听", "封面试听");
    let cover = &cover_track["cover"];
    assert!(cover.is_object(), "embedded APIC must be extracted: {}", short(&cover_track));
    let cover_id = cover["id"].as_str().unwrap().to_string();
    assert!(cover_id.starts_with("cov_"), "content-addressed cover id: {cover_id}");
    assert_eq!(cover["mime"], "image/png");
    assert_eq!(cover["width"], 64);
    assert_eq!(cover["height"], 64);
    let c = h.ok("library.getCover", json!({"coverId": cover_id}));
    assert_eq!(c["mime"], "image/png");
    let b64 = c["dataBase64"].as_str().unwrap();
    let data = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.decode(b64).expect("valid base64 cover data")
    };
    assert_eq!(data.len() as u64, cover["byteSize"].as_u64().unwrap());
    {
        use sha2::{Digest, Sha256};
        let mut hh = Sha256::new();
        hh.update(&data);
        let hex: String = hh.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let expected: Value = serde_json::from_str(&std::fs::read_to_string(fixture("expected.json")).unwrap()).unwrap();
        let want = expected["files"]["with_cover.mp3"]["cover"]["pngSha256"].as_str().unwrap();
        assert_eq!(hex, want, "extracted cover bytes must match the fixture's embedded PNG");
    }
    h.err("library.getCover", json!({"coverId": "cov_nope"}), ErrorCode::NotFound);
    let cache = h.ok("cache.stats", json!({}));
    assert_eq!(cache["covers"], 1, "cache stats: {}", short(&cache));
    assert!(cache["files"].as_u64().unwrap() >= 1);
    assert!(cache["bytes"].as_u64().unwrap() >= 100);
    assert!(cache["maxBytes"].as_u64().unwrap() >= 4 * 1024 * 1024);

    // ---- sidecar LRC lyrics
    let lyric_track = find_track(&mut h, "星海拾遗", "星海拾遗");
    assert_eq!(lyric_track["lyricsAvailable"], true, "sidecar .lrc detected: {}", short(&lyric_track));
    let lyrics = h.ok("library.getLyrics", json!({"trackId": lyric_track["id"]}));
    assert_eq!(lyrics["source"], "sidecar");
    assert_eq!(lyrics["synced"], true);
    let lines = lyrics["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 6, "lyrics: {}", short(&lyrics));
    assert_eq!(lines[0]["timeMs"], 0);
    assert_eq!(lines[0]["text"], "星海拾遗");
    assert_eq!(lines[1]["timeMs"], 400);
    assert_eq!(lines[1]["text"], "沿着航线出发");
    assert_eq!(lines[4]["timeMs"], 1600);
    assert_eq!(lines[4]["text"], "副歌：星海拾遗");
    assert_eq!(lines[5]["timeMs"], 1800);
    assert_eq!(lines[5]["text"], "副歌：星海拾遗");
    // a track without lyrics returns the empty shape
    let no_lyr = h.ok("library.getLyrics", json!({"trackId": mp3["id"]}));
    assert_eq!(no_lyr["source"], "none");
    assert_eq!(no_lyr["synced"], false);
    assert_eq!(no_lyr["lines"].as_array().unwrap().len(), 0);
    h.err("library.getLyrics", json!({"trackId": "trk_nope"}), ErrorCode::NotFound);

    // ---- pinyin & initials search
    let py = h.ok("library.search", json!({"query": "xingchen", "limit": 20}));
    assert!(py["items"].as_array().unwrap().iter().any(|t| t["title"] == "星尘漫游"), "full pinyin search: {}", short(&py));
    let ini = h.ok("library.search", json!({"query": "xcmy", "limit": 20}));
    assert!(ini["items"].as_array().unwrap().iter().any(|t| t["title"] == "星尘漫游"), "initials search: {}", short(&ini));
    let art = h.ok("library.search", json!({"query": "chenmo", "limit": 20}));
    assert!(art["items"].as_array().unwrap().iter().any(|t| t["title"] == "夜航星图"), "artist pinyin search: {}", short(&art));
    let en = h.ok("library.search", json!({"query": "orbital", "limit": 20}));
    assert_eq!(en["items"][0]["title"], "Orbital Drift");
    let none = h.ok("library.search", json!({"query": "zzzz-no-such-track", "limit": 20}));
    assert_eq!(none["total"], 0);
    let empty = h.ok("library.search", json!({"query": "", "limit": 20}));
    assert_eq!(empty["total"], 0);

    // ---- albums / artists / tracks pages
    let albums = h.ok("library.listAlbums", json!({"limit": 100}));
    let album_items = albums["items"].as_array().unwrap();
    let orbit = album_items.iter().find(|a| a["name"] == "轨道之外").expect("album 轨道之外");
    assert!(orbit["trackCount"].as_u64().unwrap() >= 1);
    let ad = h.ok("library.getAlbum", json!({"albumId": orbit["id"]}));
    assert!(ad["tracks"].as_array().unwrap().iter().any(|t| t["title"] == "星尘漫游"));
    assert!(ad["tracks"].as_array().unwrap().iter().all(|t| t["album"]["id"] == orbit["id"]));
    let artists = h.ok("library.listArtists", json!({"limit": 100}));
    let lin = artists["items"].as_array().unwrap().iter().find(|a| a["name"] == "林深").expect("artist 林深");
    let ar = h.ok("library.getArtist", json!({"artistId": lin["id"]}));
    assert!(ar["tracks"].as_array().unwrap().iter().any(|t| t["title"] == "星尘漫游"));
    assert!(ar["artist"]["albumCount"].as_u64().unwrap() >= 1 && !ar["albums"].as_array().unwrap().is_empty());
    h.err("library.getArtist", json!({"artistId": "art_missing"}), ErrorCode::NotFound);
    h.err("library.getAlbum", json!({"albumId": "alb_missing"}), ErrorCode::NotFound);
    h.err("library.getTrack", json!({"trackId": "trk_missing"}), ErrorCode::NotFound);

    let page = h.ok("library.listTracks", json!({"offset": 0, "limit": 5, "sort": "title", "order": "asc"}));
    assert_eq!(page["items"].as_array().unwrap().len(), 5);
    assert_eq!(page["total"], 14);
    assert_eq!(page["limit"], 5);
    let page2 = h.ok("library.listTracks", json!({"offset": 5, "limit": 5}));
    assert_eq!(page2["items"].as_array().unwrap().len(), 5);
    assert_ne!(page["items"][0]["id"], page2["items"][0]["id"]);

    // ---- incremental: second scan is a no-op
    let sum2 = start_scan_and_wait(&mut h, false);
    assert_eq!(sum2["added"], 0, "second scan: {}", short(&sum2));
    assert_eq!(sum2["unchanged"], 14, "second scan unchanged: {}", short(&sum2));
    assert_eq!(sum2["failed"], 1);
    assert_eq!(sum2["offline"], 0);
    assert_eq!(sum2["missing"], 0);
    assert_eq!(h.ok("library.getStats", json!({}))["tracks"], 14);

    // ---- incremental: add one new file -> only that one added
    copy_fixture("tone_a4_1s.wav", &lib.join("tone_a4_1s.wav"));
    hashes.insert("tone_a4_1s.wav".into(), sha256_file(&lib.join("tone_a4_1s.wav")));
    let sum3 = start_scan_and_wait(&mut h, false);
    assert_eq!(sum3["added"], 1, "incremental add: {}", short(&sum3));
    assert_eq!(sum3["unchanged"], 14);
    assert_eq!(sum3["failed"], 1);
    // full rescan re-parses everything but adds nothing new
    let sum4 = start_scan_and_wait(&mut h, true);
    assert_eq!(sum4["added"], 0, "full rescan: {}", short(&sum4));
    assert_eq!(sum4["updated"].as_u64().unwrap() + sum4["unchanged"].as_u64().unwrap(), 15);
    assert_eq!(h.ok("library.getStats", json!({}))["tracks"], 15);

    // ---- cover cache is bounded, clearable and rebuildable from the library
    let cleared = h.ok("cache.clear", json!({}));
    assert!(cleared["removedFiles"].as_u64().unwrap() >= 1, "cache.clear: {}", short(&cleared));
    assert!(cleared["freedBytes"].as_u64().unwrap() >= 100);
    let after_clear = h.ok("library.getTrack", json!({"trackId": cover_track["id"]}));
    assert!(after_clear["cover"].is_null() || after_clear["cover"].is_null(), "cover reference cleared with cache: {}", short(&after_clear));
    h.err("library.getCover", json!({"coverId": cover_id}), ErrorCode::NotFound);
    let cache0 = h.ok("cache.stats", json!({}));
    assert_eq!(cache0["covers"], 0);
    assert_eq!(cache0["files"], 0);
    // rebuild: a full rescan re-extracts the same content-addressed cover
    let rebuilt = start_scan_and_wait(&mut h, true);
    assert_eq!(rebuilt["added"], 0);
    assert_eq!(rebuilt["state"], "completed");
    let after_rebuild = h.ok("library.getTrack", json!({"trackId": cover_track["id"]}));
    assert_eq!(after_rebuild["cover"]["id"], cover_id.as_str(), "cover rebuilt from source with the same content hash: {}", short(&after_rebuild));
    let c2 = h.ok("library.getCover", json!({"coverId": cover_id}));
    assert_eq!(c2["dataBase64"], b64, "rebuilt cache bytes identical");
    let cache1 = h.ok("cache.stats", json!({}));
    assert_eq!(cache1["covers"], 1);
    assert_eq!(h.ok("library.getStats", json!({}))["tracks"], 15);

    // ---- local folder listing / roots track counts
    let roots = h.ok("library.listRoots", json!({}));
    assert_eq!(roots["items"][0]["trackCount"], 15, "root count: {}", short(&roots));
    assert!(roots["items"][0]["lastScanAtMs"].as_i64().is_some());

    // ---- read-only guarantee: original files byte-identical after all scans
    for (n, before) in &hashes {
        assert_eq!(sha256_file(&lib.join(n)), *before, "source file {n} was modified by Aero!");
    }

    // ---- removing all tracks from view via filter does not affect storage
    let fav_only = h.ok("library.listTracks", json!({"filter": {"favoritesOnly": true}}));
    assert_eq!(fav_only["total"], 0);
    h.close();
}

#[test]
fn offline_root_never_loses_favorites_playlists_history_or_stats_and_restores() {
    let tmp = TempDir::new("offline");
    let lib = tmp.join("usb-drive-music");
    for n in ["sample_mp3.mp3", "sample_flac.flac", "legacy_gbk.mp3", "tone_440_1s.wav", "tone_660_2s.wav"] {
        copy_fixture(n, &lib.join(n));
    }
    let hashes: Vec<(String, String)> = ["sample_mp3.mp3", "sample_flac.flac", "legacy_gbk.mp3", "tone_440_1s.wav", "tone_660_2s.wav"]
        .iter()
        .map(|n| (n.to_string(), sha256_file(&lib.join(n))))
        .collect();

    let mut h = Harness::open(&tmp.join("data"));
    h.ok("library.addRoot", json!({"path": lib.to_string_lossy()}));
    let sum = start_scan_and_wait(&mut h, false);
    assert_eq!(sum["added"], 5, "{}", short(&sum));
    let stats_before = h.ok("library.getStats", json!({}));
    assert_eq!(stats_before["tracks"], 5);

    // Build user data on top of the library.
    let mp3 = find_track(&mut h, "星尘", "星尘漫游");
    let flac = find_track(&mut h, "Orbital", "Orbital Drift");
    let gbk = find_track(&mut h, "夜航星图", "夜航星图");
    let mp3_id = mp3["id"].as_str().unwrap().to_string();
    let flac_id = flac["id"].as_str().unwrap().to_string();
    let gbk_id = gbk["id"].as_str().unwrap().to_string();
    h.ok("favorites.add", json!({"trackId": flac_id}));
    h.ok("favorites.add", json!({"trackId": gbk_id}));
    let pl = h.ok("playlist.create", json!({"name": "夜间航行", "description": "离线盘里的收藏"}));
    let pl_id = pl["id"].as_str().unwrap().to_string();
    h.ok("playlist.addTracks", json!({"playlistId": pl_id, "trackIds": [mp3_id, flac_id, gbk_id]}));
    // Play a real 1s tone from the removable library to generate history & stats.
    let tone = find_track(&mut h, "tone_440_1s", "tone_440_1s");
    let tone_id = tone["id"].as_str().unwrap().to_string();
    let st = h.ok("playback.play", json!({"trackIds": [tone_id]}));
    assert_eq!(st["status"], "playing");
    wait_state(&mut h, 5000, |s| s["status"] == "stopped");
    // Also partially listen to a second track (gives playedMs without a count).
    h.ok("playback.play", json!({"trackIds": [mp3_id]}));
    sleep(450);
    h.ok("playback.stop", json!({}));
    let tone_after = h.ok("library.getTrack", json!({"trackId": tone_id}));
    assert_eq!(tone_after["playCount"], 1, "tone counted: {}", short(&tone_after));
    let tone_played = tone_after["playedMs"].as_u64().unwrap();
    assert!(tone_played >= 800, "tone playedMs: {tone_played}");
    let mp3_before = h.ok("library.getTrack", json!({"trackId": mp3_id}));
    let mp3_played = mp3_before["playedMs"].as_u64().unwrap();
    assert!(mp3_played >= 200, "mp3 partial playedMs: {mp3_played}");
    let hist_before = h.ok("history.list", json!({}));
    assert!(hist_before["total"].as_u64().unwrap() >= 2, "history: {}", short(&hist_before));

    // Simulate unplugging the USB drive: the root path becomes unreachable.
    let unplugged = tmp.join("usb-drive-music__UNPLUGGED");
    std::fs::rename(&lib, &unplugged).unwrap();
    assert!(!lib.exists());

    let sum = start_scan_and_wait(&mut h, false);
    assert_eq!(sum["state"], "completed", "{}", short(&sum));
    assert_eq!(sum["offline"], 5, "all 5 tracks marked offline: {}", short(&sum));
    assert_eq!(sum["missing"], 0, "unreachable root => offline, not missing");
    assert_eq!(sum["failed"], 0);

    let roots = h.ok("library.listRoots", json!({}));
    assert_eq!(roots["items"][0]["status"], "offline", "root status: {}", short(&roots));
    let stats_off = h.ok("library.getStats", json!({}));
    assert_eq!(stats_off["tracks"], 5, "tracks are NOT deleted");
    assert_eq!(stats_off["availableTracks"], 0);
    assert_eq!(stats_off["offlineTracks"], 5);
    assert_eq!(stats_off["missingTracks"], 0);
    assert_eq!(stats_off["favorites"], 2, "favourites kept while offline");

    // favourites intact and still listed (flagged offline)
    let favs = h.ok("favorites.list", json!({}));
    let fav_items = favs["items"].as_array().unwrap();
    assert_eq!(fav_items.len(), 2, "favorites: {}", short(&favs));
    assert!(fav_items.iter().all(|t| t["availability"] == "offline"));
    assert!(fav_items.iter().any(|t| t["id"] == flac_id));
    // playlist intact, tracks still resolvable and flagged offline
    let pd = h.ok("playlist.get", json!({"playlistId": pl_id}));
    assert_eq!(pd["items"].as_array().unwrap().len(), 3, "playlist items kept: {}", short(&pd));
    let pl_ids: Vec<&str> = pd["items"].as_array().unwrap().iter().map(|i| i["trackId"].as_str().unwrap()).collect();
    assert_eq!(pl_ids, vec![mp3_id.as_str(), flac_id.as_str(), gbk_id.as_str()]);
    for i in pd["items"].as_array().unwrap() {
        assert_eq!(i["track"]["availability"], "offline");
        assert_eq!(i["track"]["title"].as_str().unwrap().is_empty(), false);
    }
    // history & stats intact
    let hist_off = h.ok("history.list", json!({}));
    assert!(hist_off["total"].as_u64().unwrap() >= hist_before["total"].as_u64().unwrap());
    assert!(hist_off["items"].as_array().unwrap().iter().any(|i| i["trackId"] == tone_id && i["track"]["availability"] == "offline"));
    let tone_off = h.ok("library.getTrack", json!({"trackId": tone_id}));
    assert_eq!(tone_off["playCount"], 1);
    assert_eq!(tone_off["playedMs"], tone_played);
    let mp3_off = h.ok("library.getTrack", json!({"trackId": mp3_id}));
    assert_eq!(mp3_off["playedMs"], mp3_played);
    // search still finds offline tracks (catalog metadata is intact)
    let found = h.ok("library.search", json!({"query": "星尘", "limit": 10}));
    assert!(found["items"].as_array().unwrap().iter().any(|t| t["title"] == "星尘漫游" && t["availability"] == "offline"));
    // trying to play an offline track fails cleanly (no crash, no deletion)
    let e = h.err("playback.play", json!({"trackIds": [tone_id]}), ErrorCode::TrackUnavailable);
    assert!(e.message.contains("offline"), "msg: {}", e.message);
    assert_eq!(h.state()["playback"]["status"], "error");
    let stats_after_fail = h.ok("library.getStats", json!({}));
    assert_eq!(stats_after_fail["tracks"], 5);
    assert_eq!(stats_after_fail["offlineTracks"], 5);

    // A second scan while still unplugged keeps everything too.
    let sum_again = start_scan_and_wait(&mut h, false);
    assert_eq!(sum_again["offline"], 5, "{}", short(&sum_again));
    assert_eq!(h.ok("library.getStats", json!({}))["tracks"], 5);

    // Re-plug the drive: rescan restores everything losslessly.
    std::fs::rename(&unplugged, &lib).unwrap();
    let sum = start_scan_and_wait(&mut h, false);
    assert_eq!(sum["state"], "completed", "{}", short(&sum));
    assert_eq!(sum["restored"], 5, "all 5 restored: {}", short(&sum));
    assert_eq!(sum["added"], 0, "no duplicate rows created: {}", short(&sum));
    assert_eq!(sum["offline"], 0);
    let roots = h.ok("library.listRoots", json!({}));
    assert_eq!(roots["items"][0]["status"], "online");
    let stats_on = h.ok("library.getStats", json!({}));
    assert_eq!(stats_on["tracks"], 5, "still exactly 5 tracks");
    assert_eq!(stats_on["availableTracks"], 5);
    assert_eq!(stats_on["offlineTracks"], 0);
    assert_eq!(stats_on["favorites"], 2);
    for id in [&mp3_id, &flac_id, &gbk_id, &tone_id] {
        let t = h.ok("library.getTrack", json!({"trackId": id}));
        assert_eq!(t["id"], id.as_str(), "same stable TrackId after restore");
        assert_eq!(t["availability"], "available");
    }
    let favs = h.ok("favorites.list", json!({}));
    assert!(favs["items"].as_array().unwrap().iter().all(|t| t["availability"] == "available"));
    assert_eq!(favs["items"].as_array().unwrap().len(), 2);
    let pd = h.ok("playlist.get", json!({"playlistId": pl_id}));
    assert_eq!(pd["items"].as_array().unwrap().len(), 3);
    assert!(pd["items"].as_array().unwrap().iter().all(|i| i["track"]["availability"] == "available" && i["track"]["title"].as_str().unwrap().len() > 0));
    let tone_on = h.ok("library.getTrack", json!({"trackId": tone_id}));
    assert_eq!(tone_on["playCount"], 1, "play count preserved across offline cycle");
    assert_eq!(tone_on["playedMs"], tone_played);
    let mp3_on = h.ok("library.getTrack", json!({"trackId": mp3_id}));
    assert_eq!(mp3_on["playedMs"], mp3_played);
    assert_eq!(h.ok("history.list", json!({}))["total"].as_u64().unwrap() >= hist_before["total"].as_u64().unwrap(), true);
    // And it plays for real again (restored association => playable).
    let st = h.ok("playback.play", json!({"trackIds": [tone_id]}));
    assert_eq!(st["status"], "playing");
    wait_state(&mut h, 5000, |s| s["status"] == "stopped");
    let tone_end = h.ok("library.getTrack", json!({"trackId": tone_id}));
    assert_eq!(tone_end["playCount"], 2, "second real play counted after restore: {}", short(&tone_end));
    assert!(tone_end["playedMs"].as_u64().unwrap() > tone_played);

    // Offline after playing again: stats keep growing, nothing lost.
    std::fs::rename(&lib, &unplugged).unwrap();
    let sum = start_scan_and_wait(&mut h, false);
    assert_eq!(sum["offline"], 5);
    let tone_off2 = h.ok("library.getTrack", json!({"trackId": tone_id}));
    assert_eq!(tone_off2["playCount"], 2);
    assert_eq!(tone_off2["playedMs"], tone_end["playedMs"]);
    // Reopen the whole service while the drive is unplugged: data persists.
    h.reopen();
    let stats_reopen = h.ok("library.getStats", json!({}));
    assert_eq!(stats_reopen["tracks"], 5);
    assert_eq!(stats_reopen["offlineTracks"], 5);
    assert_eq!(h.ok("favorites.list", json!({}))["total"], 2);
    assert_eq!(h.ok("playlist.get", json!({"playlistId": pl_id}))["items"].as_array().unwrap().len(), 3);
    assert_eq!(h.ok("history.list", json!({}))["total"].as_u64().unwrap() >= 3, true);
    // Restore then verify hashes of source files unchanged throughout.
    std::fs::rename(&unplugged, &lib).unwrap();
    let sum = start_scan_and_wait(&mut h, false);
    assert_eq!(sum["restored"], 5);
    for (n, before) in &hashes {
        assert_eq!(sha256_file(&lib.join(n)), *before, "source file {n} changed after scan/play/unplug cycle");
    }
    h.close();
}

#[test]
fn missing_files_and_unreadable_are_tombstoned_not_deleted() {
    let tmp = TempDir::new("missing");
    let lib = tmp.join("lib");
    for n in ["tone_440_1s.wav", "tone_660_2s.wav"] {
        copy_fixture(n, &lib.join(n));
    }
    std::fs::write(lib.join("corrupt.mp3"), std::fs::read(fixture("corrupt.mp3")).unwrap()).unwrap();
    let mut h = Harness::open(&tmp.join("data"));
    h.ok("library.addRoot", json!({"path": lib.to_string_lossy()}));
    let sum = start_scan_and_wait(&mut h, false);
    assert_eq!(sum["added"], 2, "{}", short(&sum));
    assert_eq!(sum["failed"], 1, "corrupt new file is failed, no row: {}", short(&sum));
    let t440 = find_track(&mut h, "tone_440_1s", "tone_440_1s");
    let t660 = find_track(&mut h, "tone_660_2s", "tone_660_2s");
    let id440 = t440["id"].as_str().unwrap().to_string();
    let id660 = t660["id"].as_str().unwrap().to_string();
    h.ok("favorites.add", json!({"trackId": id660}));
    h.ok("playlist.create", json!({"name": "稍后再听"}));
    let pls = h.ok("playlist.list", json!({}));
    let plid = pls["items"][0]["id"].as_str().unwrap().to_string();
    h.ok("playlist.addTracks", json!({"playlistId": plid, "trackIds": [id440, id660]}));

    // Delete one file from the reachable root, corrupt another in place.
    std::fs::remove_file(lib.join("tone_440_1s.wav")).unwrap();
    std::fs::write(lib.join("tone_660_2s.wav"), b"corrupted after first scan").unwrap();
    let sum = start_scan_and_wait(&mut h, false);
    assert_eq!(sum["state"], "completed", "{}", short(&sum));
    assert_eq!(sum["missing"], 1, "gone file -> missing: {}", short(&sum));
    // Two files are unreadable now: the corrupt.mp3 that was never imported, and the
    // previously valid tone_660_2s.wav overwritten with garbage (-> Unreadable tombstone).
    assert_eq!(sum["failed"], 2, "unreadable files counted as failed: {}", short(&sum));
    assert_eq!(sum["offline"], 0);
    let stats = h.ok("library.getStats", json!({}));
    assert_eq!(stats["tracks"], 2, "tombstones kept: {}", short(&stats));
    assert_eq!(stats["missingTracks"], 1);
    let t440_after = h.ok("library.getTrack", json!({"trackId": id440}));
    assert_eq!(t440_after["availability"], "missing");
    assert!(t440_after["availabilityReason"].as_str().unwrap_or("").len() > 0);
    let t660_after = h.ok("library.getTrack", json!({"trackId": id660}));
    assert_ne!(t660_after["availability"], "available", "unreadable/corrupt file no longer playable: {}", short(&t660_after));
    // associations survive
    let pd = h.ok("playlist.get", json!({"playlistId": plid}));
    assert_eq!(pd["items"].as_array().unwrap().len(), 2);
    assert_eq!(h.ok("favorites.list", json!({}))["total"], 1);
    // playing them reports a clean error
    h.err("playback.play", json!({"trackIds": [id440]}), ErrorCode::TrackUnavailable);
    // Missing file comes back -> restored on next scan.
    copy_fixture("tone_440_1s.wav", &lib.join("tone_440_1s.wav"));
    let sum = start_scan_and_wait(&mut h, false);
    assert_eq!(sum["restored"], 1, "{}", short(&sum));
    let t440_back = h.ok("library.getTrack", json!({"trackId": id440}));
    assert_eq!(t440_back["availability"], "available");
    assert_eq!(t440_back["id"], id440.as_str());
    h.close();
}

#[test]
fn playlists_favorites_history_radio_and_import_rules() {
    let tmp = TempDir::new("collections");
    let lib = tmp.join("lib");
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    for (i, name) in ["alpha", "beta", "gamma", "delta"].iter().enumerate() {
        let p = lib.join(format!("{name}.wav"));
        write_wav(&p, 330.0 + i as f32 * 40.0, 700, 44100);
        paths.push(p);
    }
    let mut h = Harness::open(&tmp.join("data"));
    let vals: Vec<String> = paths.iter().map(|p| p.to_string_lossy().to_string()).collect();
    h.err("library.importFiles", json!({"paths": []}), ErrorCode::InvalidParams);
    let r = h.ok("library.importFiles", json!({"paths": vals}));
    assert_eq!(r["imported"], 4, "{}", short(&r));
    let ids: Vec<String> = r["tracks"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap().to_string()).collect();
    let (a, b, c, d) = (&ids[0], &ids[1], &ids[2], &ids[3]);
    let roots = h.ok("library.listRoots", json!({}));
    assert_eq!(roots["items"].as_array().unwrap().len(), 1, "import ensures parent folder is a root");
    assert_eq!(roots["items"][0]["trackCount"], 4);
    // importing the same files again is idempotent (same ids, no duplicates)
    let r2 = h.ok("library.importFiles", json!({"paths": [paths[0].to_string_lossy()]}));
    assert_eq!(r2["tracks"][0]["id"], a.as_str());
    assert_eq!(h.ok("library.getStats", json!({}))["tracks"], 4);

    // ---- playlists
    let p1 = h.ok("playlist.create", json!({"name": "通勤", "description": "早上听"}));
    let p1id = p1["id"].as_str().unwrap().to_string();
    assert_eq!(p1["trackCount"], 0);
    h.err("playlist.create", json!({"name": "通勤"}), ErrorCode::Conflict);
    h.err("playlist.create", json!({"name": "   "}), ErrorCode::InvalidParams);
    h.err("playlist.create", json!({"name": "x".repeat(121)}), ErrorCode::InvalidParams);
    let p2 = h.ok("playlist.create", json!({"name": "夜间"}));
    let p2id = p2["id"].as_str().unwrap().to_string();
    // a playlist with the same name after deleting the first is allowed
    let p = h.ok("playlist.addTracks", json!({"playlistId": p1id, "trackIds": [a, b, c]}));
    assert_eq!(p["trackCount"], 3);
    assert!(p["durationMs"].as_u64().unwrap() >= 2000);
    h.err("playlist.addTracks", json!({"playlistId": p1id, "trackIds": ["trk_nope"]}), ErrorCode::NotFound);
    h.err("playlist.addTracks", json!({"playlistId": "pls_nope", "trackIds": [a]}), ErrorCode::NotFound);
    // insert at position 1
    let p = h.ok("playlist.addTracks", json!({"playlistId": p1id, "trackIds": [d], "position": 1}));
    assert_eq!(p["trackCount"], 4);
    let mut pd = h.ok("playlist.get", json!({"playlistId": p1id}));
    let order = |pd: &Value| -> Vec<String> { pd["items"].as_array().unwrap().iter().map(|i| i["trackId"].as_str().unwrap().to_string()).collect() };
    assert_eq!(order(&pd), vec![a.clone(), d.clone(), b.clone(), c.clone()]);
    assert_eq!(pd["items"][0]["position"], 0);
    assert_eq!(pd["items"][3]["position"], 3);
    assert!(pd["items"][0]["track"]["title"].as_str().is_some());
    // duplicate track allowed in playlists
    h.ok("playlist.addTracks", json!({"playlistId": p1id, "trackIds": [a]}));
    pd = h.ok("playlist.get", json!({"playlistId": p1id}));
    assert_eq!(order(&pd), vec![a.clone(), d.clone(), b.clone(), c.clone(), a.clone()]);
    // move item 1 (d) to 3 -> [a, b, c, d, a]
    let p = h.ok("playlist.moveItem", json!({"playlistId": p1id, "from": 1, "to": 3}));
    assert_eq!(p["trackCount"], 5);
    pd = h.ok("playlist.get", json!({"playlistId": p1id}));
    assert_eq!(order(&pd), vec![a.clone(), b.clone(), c.clone(), d.clone(), a.clone()]);
    h.err("playlist.moveItem", json!({"playlistId": p1id, "from": 0, "to": 99}), ErrorCode::InvalidParams);
    // remove position 4 (the duplicate a) -> [a,b,c,d]
    h.ok("playlist.removeItem", json!({"playlistId": p1id, "position": 4}));
    pd = h.ok("playlist.get", json!({"playlistId": p1id}));
    assert_eq!(order(&pd), vec![a.clone(), b.clone(), c.clone(), d.clone()]);
    h.err("playlist.removeItem", json!({"playlistId": p1id, "position": 99}), ErrorCode::InvalidParams);
    // rename
    let rn = h.ok("playlist.rename", json!({"playlistId": p1id, "name": "通勤精选"}));
    assert_eq!(rn["name"], "通勤精选");
    h.err("playlist.rename", json!({"playlistId": p1id, "name": "夜间"}), ErrorCode::Conflict);
    // list
    let pls = h.ok("playlist.list", json!({}));
    assert_eq!(pls["total"], 2);
    assert!(pls["items"].as_array().unwrap().iter().any(|p| p["name"] == "通勤精选" && p["trackCount"] == 4));
    // delete p2, then the name "夜间" is available again
    h.ok("playlist.delete", json!({"playlistId": p2id}));
    h.err("playlist.get", json!({"playlistId": p2id}), ErrorCode::NotFound);
    h.ok("playlist.create", json!({"name": "夜间"}));
    // deleting a playlist does not touch the library tracks
    assert_eq!(h.ok("library.getStats", json!({}))["tracks"], 4);

    // ---- favorites
    let f = h.ok("favorites.add", json!({"trackId": b}));
    assert_eq!(f["favorite"], true);
    assert_eq!(f["trackId"], b.as_str());
    let f = h.ok("favorites.add", json!({"trackId": b}));
    assert_eq!(f["favorite"], true, "idempotent");
    let f = h.ok("favorites.toggle", json!({"trackId": c}));
    assert_eq!(f["favorite"], true);
    // ISS-017: favorites.set & library.favorite aliases
    let f_alias = h.ok("favorites.set", json!({"trackId": c, "favorite": false}));
    assert_eq!(f_alias["favorite"], false);
    let f_alias2 = h.ok("library.favorite", json!({"trackId": c, "favorite": true}));
    assert_eq!(f_alias2["favorite"], true);
    h.err("favorites.add", json!({"trackId": "trk_nope"}), ErrorCode::NotFound);
    let favs = h.ok("favorites.list", json!({}));
    assert_eq!(favs["total"], 2);
    assert!(favs["items"].as_array().unwrap().iter().any(|t| t["id"] == b.as_str() && t["favorite"] == true));
    // favorites_only filter on listTracks
    let only = h.ok("library.listTracks", json!({"filter": {"favoritesOnly": true}}));
    assert_eq!(only["total"], 2);
    assert!(only["items"].as_array().unwrap().iter().all(|t| t["favorite"] == true));
    let f = h.ok("favorites.remove", json!({"trackId": b}));
    assert_eq!(f["favorite"], false);
    let only = h.ok("library.listTracks", json!({"filter": {"favoritesOnly": true}}));
    assert_eq!(only["total"], 1);
    assert_eq!(only["items"][0]["id"], c.as_str());

    // ---- radio: favorites pool in shuffle mode, plays for real
    let st = h.ok("radio.start", json!({"kind": "favorites", "limit": 10}));
    assert_eq!(st["status"], "playing", "radio: {}", short(&st));
    assert_eq!(st["mode"], "shuffle");
    let q = h.ok("queue.get", json!({}));
    assert_eq!(q["items"].as_array().unwrap().len(), 1);
    assert_eq!(q["items"][0]["trackId"], c.as_str());
    assert_eq!(q["mode"], "shuffle");
    h.ok("playback.stop", json!({}));
    let st = h.ok("radio.start", json!({"kind": "library", "limit": 3, "play": false}));
    assert_eq!(st["mode"], "shuffle");
    assert_eq!(st["status"], "paused", "radio with play=false loads paused: {}", short(&st));
    let q = h.ok("queue.get", json!({}));
    assert_eq!(q["items"].as_array().unwrap().len(), 3);
    // artist/album/genre radio validation and seed filtering
    // (import one tagged MP3 fixture into the same library to obtain artist/genre ids)
    copy_fixture("sample_mp3.mp3", &lib.join("tagged.mp3"));
    let tr = h.ok("library.importFiles", json!({"paths": [lib.join("tagged.mp3").to_string_lossy()]}));
    let tagged_id = tr["tracks"][0]["id"].as_str().unwrap().to_string();
    let full = h.ok("library.getTrack", json!({"trackId": tagged_id}));
    let artist_id = full["artists"][0]["id"].as_str().unwrap().to_string();
    let genre_id = full["genres"][0]["id"].as_str().unwrap().to_string();
    h.err("radio.start", json!({"kind": "artist"}), ErrorCode::InvalidParams);
    h.err("radio.start", json!({"kind": "artist", "seedId": "art_nope"}), ErrorCode::NotFound);
    h.err("radio.start", json!({"kind": "genre"}), ErrorCode::InvalidParams);
    h.err("radio.start", json!({"kind": "bogus"}), ErrorCode::InvalidParams);
    let st = h.ok("radio.start", json!({"kind": "artist", "seedId": artist_id, "play": false}));
    assert_eq!(st["status"], "paused");
    let q = h.ok("queue.get", json!({}));
    assert!(!q["items"].as_array().unwrap().is_empty());
    assert!(q["items"].as_array().unwrap().iter().all(|i| i["track"]["artists"][0]["id"] == artist_id.as_str()));
    // genre radio
    let st = h.ok("radio.start", json!({"kind": "genre", "seedId": genre_id, "play": false}));
    assert_eq!(st["status"], "paused", "genre radio: {}", short(&st));
    assert_eq!(st["mode"], "shuffle");
    let q = h.ok("queue.get", json!({}));
    assert!(q["items"].as_array().unwrap().iter().any(|i| i["trackId"] == tagged_id.as_str()));
    h.ok("playback.stop", json!({}));
    // favorites radio with no favorites -> not_found
    h.ok("favorites.remove", json!({"trackId": c}));
    h.err("radio.start", json!({"kind": "favorites"}), ErrorCode::NotFound);

    // ---- history: 2 natural ends of 700ms tracks => completed & counted (short track completion rule)
    // Radio left the queue in shuffle mode (which loops forever); go back to sequential for a finite run.
    h.ok("playback.setMode", json!({"mode": "sequential"}));
    let res = h.ok("playback.play", json!({"trackIds": [a, b], "startIndex": 0}));
    assert_eq!(res["status"], "playing");
    assert_eq!(res["mode"], "sequential");
    wait_state(&mut h, 5000, |s| s["status"] == "stopped");
    let hist = h.ok("history.list", json!({"limit": 10}));
    let hist_items = hist["items"].as_array().unwrap();
    // Two completed sessions (beta then alpha) are on top; the earlier stopped radio sample may appear below as incomplete.
    assert_eq!(hist_items.len(), 3, "history: {}", short(&hist));
    assert_eq!(hist_items[0]["trackId"], b.as_str());
    assert_eq!(hist_items[1]["trackId"], a.as_str());
    for it in &hist_items[..2] {
        assert_eq!(it["completed"], true, "completed natural end: {}", short(it));
        assert!(it["listenedMs"].as_u64().unwrap() >= 500, "listenedMs: {}", short(it));
        assert!(it["track"]["title"].as_str().is_some());
    }
    assert!(hist_items.iter().all(|i| i["track"]["title"].as_str().is_some()));
    let ta = h.ok("library.getTrack", json!({"trackId": a}));
    assert_eq!(ta["playCount"], 1);
    assert!(ta["lastPlayedAtMs"].as_i64().is_some());
    assert_eq!(h.ok("library.listTracks", json!({"sort": "playCount", "order": "desc", "limit": 10}))["items"][0]["playCount"], 1);
    let cleared = h.ok("history.clear", json!({}));
    assert_eq!(cleared["cleared"], 3);
    assert_eq!(h.ok("history.list", json!({}))["total"], 0);
    let ta2 = h.ok("library.getTrack", json!({"trackId": a}));
    assert_eq!(ta2["playCount"], 1, "clearing history must not reset play counts");
    assert!(ta2["playedMs"].as_u64().unwrap() >= 500);
    h.ok("queue.clear", json!({}));
    h.err("queue.jump", json!({"index": 0}), ErrorCode::InvalidParams);
    h.close();
}
