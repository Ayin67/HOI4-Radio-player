//! Round-2 end-to-end acceptance against the real AeroService, SQLite store,
//! hot index, scanner and WASAPI-shared audio engine.

use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use aero_core::ErrorCode;
use aero_e2e::*;
use serde_json::{json, Value};

fn scan(h: &mut Harness, root: &Path) -> Value {
    h.ok("library.addRoot", json!({"path": root.to_string_lossy()}));
    h.ok("library.scan", json!({"full": false}));
    let start = Instant::now();
    loop {
        let s = h.ok("library.scanStatus", json!({}));
        if s["running"] == false && s.get("lastSummary").is_some() { return s["lastSummary"].clone(); }
        assert!(start.elapsed() < Duration::from_secs(20), "scan timeout: {s}");
        h.pump(); sleep(Duration::from_millis(30));
    }
}
fn all_tracks(h: &mut Harness) -> Vec<Value> { h.ok("library.listTracks", json!({"limit": 500}))["items"].as_array().unwrap().clone() }
fn event<'a>(h: &'a Harness, name: &str) -> Option<&'a Value> { h.events.iter().rev().find(|e| e.name == name).map(|e| &e.data) }

#[test]
fn search_multientity_history_saved_and_auto_rebuild() {
    let t = TempDir::new("r2-search"); let mut h = Harness::open(&t.join("data"));
    let scan_dir = t.join("music"); std::fs::create_dir_all(&scan_dir).unwrap();
    for n in ["sample_mp3.mp3","sample_flac.flac","with_lyrics.mp3","with_lyrics.lrc","legacy_gbk.mp3"] { copy_fixture(n, &scan_dir.join(n)); }
    assert_eq!(scan(&mut h, &scan_dir)["added"], 4);
    let r = h.ok("search.query", json!({"query":"xingchen","limit":5}));
    assert!(r["total"].as_u64().unwrap() >= 1); assert!(r["items"].as_array().unwrap().iter().any(|x| x["kind"]=="track")); assert!(r["tookMs"].is_u64());
    let r = h.ok("search.query", json!({"query":"夜航星图","types":["track"],"limit":1}));
    assert_eq!(r["total"],1); assert_eq!(r["items"][0]["kind"],"track"); let title = r["items"][0]["title"].as_str().unwrap().to_string(); assert!(title.contains("夜航")); assert!(r["items"][0]["highlights"].as_array().unwrap().len()>=1);
    let mut corrected = h.ok("search.query", json!({"query":"yihangxingtu","fuzzy":true,"limit":5})); assert!(corrected["items"].as_array().unwrap().iter().any(|x| x["title"].as_str().unwrap_or("").contains("夜航")), "typo/pinyin suggestion: {}", short(&corrected));
    corrected = h.ok("search.query", json!({"query":"回声","limit":10})); assert!(corrected["counts"]["lyrics"].as_u64().unwrap() >= 1, "lyrics entity must be searchable: {}", short(&corrected));
    let _ = h.ok("search.query", json!({"query":"林深","limit":10})); let _ = h.ok("search.query", json!({"query":"xingchen","limit":10}));
    let hist = h.ok("search.history", json!({"limit":10})); assert_eq!(hist["items"][0]["query"],"xingchen"); assert!(hist["items"].as_array().unwrap().len()>=2);
    let saved = h.ok("search.saved.save", json!({"name":"我的星尘","query":"星尘","filters":{"favoritesOnly":false}})); let sid = saved["id"].as_str().unwrap().to_string();
    assert_eq!(saved["query"],"星尘"); h.err("search.saved.save", json!({"name":"我的星尘","query":"other"}), ErrorCode::Conflict);
    let updated = h.ok("search.saved.save", json!({"id":sid,"name":"我的星尘","query":"星尘 漫游"})); assert_eq!(updated["query"],"星尘 漫游");
    assert_eq!(h.ok("search.saved.list", json!({}))["items"].as_array().unwrap().len(),1);
    h.ok("search.saved.delete", json!({"id":sid})); assert_eq!(h.ok("search.saved.list", json!({}))["items"].as_array().unwrap().len(),0);
    assert!(h.ok("search.history.clear", json!({}))["cleared"].as_u64().unwrap()>=2); assert_eq!(h.ok("search.history", json!({}))["items"].as_array().unwrap().len(),0);
    // Import triggers hot-index rebuild: new file searchable immediately without manual rebuild.
    let newwav = scan_dir.join("brand_new_signal.wav"); write_wav(&newwav, 440.0, 300, 48000); let imp = h.ok("library.importFiles", json!({"paths":[newwav.to_string_lossy()]})); assert_eq!(imp["imported"],1);
    let found = h.ok("search.query", json!({"query":"brandnew","types":["track"]})); assert_eq!(found["total"],1, "import must refresh index: {}", short(&found));
    assert!(h.ok("search.stats", json!({}))["docs"].as_u64().unwrap() >= 6);
    drop(h); drop(t);
}

#[test]
fn dsp_config_persists_and_real_stream_transitions_spectrum() {
    let _lock = audio_lock(); let t = TempDir::new("r2-dsp"); let mut h = Harness::open(&t.join("data"));
    let dir = t.join("music"); std::fs::create_dir_all(&dir).unwrap(); for n in ["tone_a4_1s.wav","tone_660_2s.wav"] { copy_fixture(n, &dir.join(n)); }
    assert_eq!(scan(&mut h, &dir)["added"], 2); let tracks = all_tracks(&mut h); let a = tracks.iter().find(|t| t["title"].as_str().unwrap_or("").contains("a4") || t["filePath"].as_str().unwrap().ends_with("tone_a4_1s.wav")).unwrap()["id"].as_str().unwrap().to_string(); let b = tracks.iter().find(|t| t["id"].as_str().unwrap()!=a).unwrap()["id"].as_str().unwrap().to_string();
    let eq = h.ok("equalizer.getState", json!({})); assert_eq!(eq["bandFrequenciesHz"].as_array().unwrap().len(),10); assert_eq!(eq["presets"].as_array().unwrap().len(),10); assert_eq!(eq["enabled"],false);
    let eq = h.ok("equalizer.applyPreset", json!({"presetId":"rock"})); assert_eq!(eq["activePresetId"],"rock"); assert_eq!(eq["gainsDb"][0],3.0);
    let mut obs = h.ok("equalizer.setEnabled", json!({"enabled":true})); assert_eq!(obs["enabled"],true);
    obs = h.ok("equalizer.savePreset", json!({"name":"我的曲线","gainsDb":[1,2,3,4,0,-1,-2,-3,-4,-5],"preampDb":-1.5})); let custom = obs["presets"].as_array().unwrap().iter().find(|p| p["name"]=="我的曲线").unwrap()["id"].as_str().unwrap().to_string(); assert!(custom.starts_with("eqp_"));
    let renamed = h.ok("equalizer.renamePreset", json!({"presetId":custom,"name":"我的曲线 2"})); assert!(renamed["presets"].as_array().unwrap().iter().any(|p| p["name"]=="我的曲线 2")); h.err("equalizer.deletePreset", json!({"presetId":"rock"}), ErrorCode::Conflict); h.err("equalizer.setBands", json!({"gainsDb":[99,0,0,0,0,0,0,0,0,0]}), ErrorCode::InvalidParams);
    h.ok("equalizer.applyPreset", json!({"presetId":custom})); h.ok("equalizer.setBypass", json!({"bypassed":true})); let bypassed = h.ok("equalizer.getState", json!({})); assert_eq!(bypassed["bypassed"],true); assert_eq!(bypassed["activePresetId"],custom);
    let rg0 = h.ok("replayGain.getConfig", json!({})); assert_eq!(rg0["enabled"],true); assert_eq!(rg0["mode"],"track");
    let rg = h.ok("replayGain.setConfig", json!({"patch":{"mode":"album","preampDb":-2.0,"preventClipping":true}})); assert_eq!(rg["mode"],"album"); h.err("replayGain.setConfig", json!({"patch":{"preampDb":99}}), ErrorCode::InvalidParams); h.err("replayGain.setConfig", json!({"patch":{"bogus":1}}), ErrorCode::InvalidParams);
    let info = h.ok("replayGain.getTrackInfo", json!({"trackId":a})); assert_eq!(info["decision"]["source"],"none"); assert_eq!(info["decision"]["linearGain"],1.0); assert_eq!(info["decision"]["appliedGainDb"],0.0);
    // Restart: EQ curve/bypass/custom preset and ReplayGain config restore.
    h.reopen(); let restored = h.ok("equalizer.getState", json!({})); assert_eq!(restored["enabled"],true); assert_eq!(restored["bypassed"],true); assert_eq!(restored["activePresetId"],custom); assert!(restored["presets"].as_array().unwrap().iter().any(|p| p["name"]=="我的曲线 2")); assert_eq!(h.ok("replayGain.getConfig", json!({}))["mode"],"album");
    // Re-real playback through service with gapless automatic hand-off in one stream.
    let tr = h.ok("playback.setTransition", json!({"mode":"gapless"})); assert_eq!(tr["mode"],"gapless"); h.ok("spectrum.setEnabled", json!({"enabled":true}));
    let p = h.ok("playback.play", json!({"trackIds":[a,b],"startIndex":0})); assert_eq!(p["status"],"playing");
    let start = Instant::now(); let mut saw_spec=false; let mut saw_transition=false; let mut second_playing=false;
    while start.elapsed() < Duration::from_secs(4) {
        let evs = h.pump();
        if let Some(s)=h.ok("spectrum.get", json!({})).get("magnitudesDb") { if s.as_array().map(|a|!a.is_empty()).unwrap_or(false) { saw_spec=true; } }
        if evs.iter().any(|e| e.name=="playback.transition" && e.data["mode"]=="gapless") { saw_transition=true; }
        let pb = h.ok("playback.getState", json!({})); if pb["trackId"]==b && pb["status"]=="playing" { second_playing=true; }
        if saw_transition && second_playing && saw_spec { break; } sleep(Duration::from_millis(30));
    }
    assert!(saw_spec, "spectrum.get returned no real FFT frames while playing"); assert!(saw_transition,"gapless service did not emit playback.transition"); assert!(second_playing,"gapless did not hand off to next track"); assert_eq!(h.count_events("playback.error"),0);
    // Disable spectrum: get must not expose stale active frames.
    h.ok("spectrum.setEnabled", json!({"enabled":false})); let off = h.ok("spectrum.get", json!({})); assert_eq!(off["active"],false); assert_eq!(off["magnitudesDb"].as_array().unwrap().len(),0);
    // Crossfade mode is explicitly exclusive and produces its own transition event.
    h.ok("playback.stop", json!({})); let tr = h.ok("playback.setTransition", json!({"mode":"crossfade","crossfadeMs":250,"curve":"linear"})); assert_eq!(tr["mode"],"crossfade"); assert_eq!(tr["crossfadeMs"],250);
    h.ok("playback.play", json!({"trackIds":[a,b],"startIndex":0})); let start=Instant::now(); let mut saw_cf=false; while start.elapsed()<Duration::from_secs(3){ h.pump(); if let Some(e)=event(&h,"playback.transition"){if e["mode"]=="crossfade"&&e["curve"]=="linear"&&e["durationMs"]==250{saw_cf=true;break;}} sleep(Duration::from_millis(25)); } assert!(saw_cf,"crossfade transition event missing");
    h.ok("playback.stop", json!({})); drop(h); drop(t);
}

#[test]
fn lyrics_offsets_timeline_events_and_source_readonly() {
    let _lock = audio_lock(); let t = TempDir::new("r2-lyrics"); let mut h=Harness::open(&t.join("data")); let dir=t.join("music"); std::fs::create_dir_all(&dir).unwrap(); copy_fixture("with_lyrics.mp3",&dir.join("with_lyrics.mp3")); copy_fixture("with_lyrics.lrc",&dir.join("with_lyrics.lrc"));
    assert_eq!(scan(&mut h,&dir)["added"],1); let tr=&all_tracks(&mut h)[0]; let id=tr["id"].as_str().unwrap().to_string(); let lrc_path=dir.join("with_lyrics.lrc"); let src_before=std::fs::read(&lrc_path).unwrap();
    let orig=h.ok("library.getLyrics",json!({"trackId":id})); let lines=orig["lines"].as_array().unwrap(); assert!(lines.len()>=6); assert_eq!(orig["source"],"sidecar"); assert!(orig["offsetMs"].is_i64()); assert!(orig.get("translations").is_some());
    let shifted=h.ok("library.setLyricsOffset",json!({"trackId":id,"offsetMs":-400})); assert_eq!(shifted["offsetMs"],-400); assert_eq!(shifted["lines"][0]["timeMs"],0); assert!(shifted["lines"][2]["timeMs"].as_u64().unwrap() < lines[2]["timeMs"].as_u64().unwrap());
    let tl=h.ok("lyrics.getTimeline",json!({"trackId":id,"positionMs":500})); assert_eq!(tl["offsetMs"],-400); assert_eq!(tl["synced"],true); let cur=tl["current"]["text"].as_str().unwrap(); assert!(!cur.is_empty()); assert!(tl["next"].is_object());
    h.err("library.setLyricsOffset",json!({"trackId":id,"offsetMs":9999999}),ErrorCode::InvalidParams); let back=h.ok("library.setLyricsOffset",json!({"trackId":id,"offsetMs":0})); assert_eq!(back["offsetMs"],0); assert_eq!(&std::fs::read(&lrc_path).unwrap(),&src_before);
    h.ok("playback.play",json!({"trackIds":[id],"startIndex":0})); let start=Instant::now(); let mut line_ev=None; while start.elapsed()<Duration::from_secs(3){ h.pump(); if let Some(e)=h.last_event("playback.lyricLine"){if e.data["trackId"]==id.as_str(){line_ev=Some(e.data.clone());break;}} sleep(Duration::from_millis(25)); }
    assert!(line_ev.is_some(),"no real playback.lyricLine event emitted"); h.ok("playback.stop",json!({})); drop(h); drop(t);
}

#[test]
fn smart_playlists_tag_preview_apply_undo_and_readonly() {
    let t=TempDir::new("r2-smart"); let mut h=Harness::open(&t.join("data")); let dir=t.join("music"); std::fs::create_dir_all(&dir).unwrap(); for n in ["sample_mp3.mp3","sample_flac.flac"]{copy_fixture(n,&dir.join(n));} assert_eq!(scan(&mut h,&dir)["added"],2);
    let tracks=all_tracks(&mut h); let chosen=tracks.iter().find(|t|t["format"]=="mp3").unwrap(); let id=chosen["id"].as_str().unwrap().to_string(); let orig_title=chosen["title"].as_str().unwrap().to_string(); let orig_artists=chosen["artists"].as_array().unwrap().len(); let path=std::path::PathBuf::from(chosen["filePath"].as_str().unwrap()); let hash_before=sha256_file(&path);
    let rules=json!({"match":"all","conditions":[{"field":"genre","op":"contains","value":"electronic"}],"sort":"title","order":"asc","limit":10}); let created=h.ok("smartPlaylist.create",json!({"name":"电子精选","description":"规则歌单","rules":rules})); let sid=created["id"].as_str().unwrap().to_string(); assert!(sid.starts_with("spl_"));
    h.err("smartPlaylist.create",json!({"name":"电子精选","rules":rules}),ErrorCode::Conflict); let ev=h.ok("smartPlaylist.evaluate",json!({"smartPlaylistId":sid})); assert!(ev["total"].as_u64().unwrap()>=1, "rules should match fixture genre: {}",short(&ev)); assert_eq!(ev["limited"],false);
    let upd=h.ok("smartPlaylist.update",json!({"smartPlaylistId":sid,"name":"电子精选 2","rules":{"match":"any","conditions":[{"field":"durationMs","op":"gt","value":1000},{"field":"favorite","op":"isTrue"}]}})); assert_eq!(upd["name"],"电子精选 2");
    h.err("smartPlaylist.evaluate",json!({"rules":{"match":"all","conditions":[{"field":"bogus","op":"contains","value":"x"}]}}),ErrorCode::InvalidParams); assert_eq!(h.ok("smartPlaylist.list",json!({}))["items"].as_array().unwrap().len(),1);
    let direct=h.ok("smartPlaylist.evaluate",json!({"rules":{"match":"all","conditions":[]},"limit":1})); assert_eq!(direct["limited"],true); assert_eq!(direct["items"].as_array().unwrap().len(),1);
    h.ok("favorites.add",json!({"trackId":id}));
    let preview=h.ok("tags.editPreview",json!({"trackIds":[id],"changes":{"title":"星尘重制 (Aero)","artists":["林深","苏晚"],"genres":["Electronic","Ambient"],"year":2026}})); assert_eq!(preview["count"],1); let edit=preview["editId"].as_str().unwrap().to_string(); assert_eq!(h.ok("library.getTrack",json!({"trackId":id}))["title"],orig_title,"preview must not mutate");
    let applied=h.ok("tags.editApply",json!({"editId":edit})); assert_eq!(applied["updated"],1); let undo=applied["undoId"].as_str().unwrap().to_string(); let after=h.ok("library.getTrack",json!({"trackId":id})); assert_eq!(after["title"],"星尘重制 (Aero)"); assert_eq!(after["artists"].as_array().unwrap().len(),2); assert_eq!(after["favorite"],true); assert_eq!(&sha256_file(&path),&hash_before,"audio source must stay byte-identical"); assert!(h.ok("search.query",json!({"query":"重制","types":["track"]}))["items"].as_array().unwrap().iter().any(|x|x["id"]==id.as_str()),"tag edit must refresh hot index");
    h.err("tags.editApply",json!({"editId":edit}),ErrorCode::NotFound); let undone=h.ok("tags.editUndo",json!({"undoId":undo})); assert_eq!(undone["restored"],1); let restored=h.ok("library.getTrack",json!({"trackId":id})); assert_eq!(restored["title"],orig_title); assert_eq!(restored["artists"].as_array().unwrap().len(),orig_artists); assert_eq!(restored["favorite"],true); assert_eq!(&sha256_file(&path),&hash_before); h.err("tags.editUndo",json!({"undoId":undo}),ErrorCode::Conflict);
    let hist=h.ok("tags.editHistory",json!({})); assert_eq!(hist["items"][0]["undoneAtMs"].is_number(),true); h.ok("smartPlaylist.delete",json!({"smartPlaylistId":sid})); assert_eq!(h.ok("smartPlaylist.list",json!({}))["items"].as_array().unwrap().len(),0);
    // Restart keeps edit history persisted while original source remains untouched.
    h.reopen(); assert!(h.ok("tags.editHistory",json!({}))["items"].as_array().unwrap().len()>=1); assert_eq!(&sha256_file(&path),&hash_before); drop(h); drop(t);
}

#[test]
fn duplicates_relocation_playlist_exchange_and_artwork() {
    let t=TempDir::new("r2-lib"); let mut h=Harness::open(&t.join("data")); let dir=t.join("music"); std::fs::create_dir_all(&dir).unwrap();
    copy_fixture("sample_mp3.mp3",&dir.join("copy_a.mp3")); copy_fixture("sample_mp3.mp3",&dir.join("copy_b.mp3")); copy_fixture("tone_a4_1s.wav",&dir.join("lost_tone.wav"));
    assert_eq!(scan(&mut h,&dir)["added"],3); let tracks=all_tracks(&mut h); let a=tracks.iter().find(|t|t["filePath"].as_str().unwrap().ends_with("copy_a.mp3")).unwrap(); let b=tracks.iter().find(|t|t["filePath"].as_str().unwrap().ends_with("copy_b.mp3")).unwrap(); let aid=a["id"].as_str().unwrap().to_string(); let bid=b["id"].as_str().unwrap().to_string();
    let dups=h.ok("library.findDuplicates",json!({"refresh":true})); let exact=dups["groups"].as_array().unwrap().iter().find(|g|g["reason"]=="exact_content").expect("exact duplicate group"); assert_eq!(exact["items"].as_array().unwrap().len(),2); assert!(exact["recommendedTrackId"].as_str().unwrap()==aid||exact["recommendedTrackId"].as_str().unwrap()==bid); assert!(exact["items"][0]["reasons"].as_array().unwrap().iter().any(|r|r.as_str().unwrap().contains("SHA-256")));
    let pl=h.ok("playlist.create",json!({"name":"分享/测试","description":"export"})); let pid=pl["id"].as_str().unwrap().to_string(); h.ok("playlist.addTracks",json!({"playlistId":pid,"trackIds":[aid,bid]})); let m3u=h.ok("playlist.export",json!({"playlistId":pid,"format":"m3u8"})); assert!(m3u["content"].as_str().unwrap().starts_with("#EXTM3U")); assert!(m3u["content"].as_str().unwrap().contains("copy_a.mp3")); assert!(m3u["filename"].as_str().unwrap().ends_with(".m3u8"));
    let imp=h.ok("playlist.import",json!({"name":"导入 M3U","content":m3u["content"],"format":"auto"})); assert_eq!(imp["imported"],2); assert_eq!(imp["skipped"].as_array().unwrap().len(),0); let json_exp=h.ok("playlist.export",json!({"playlistId":pid,"format":"json"})); let parsed:Value=serde_json::from_str(json_exp["content"].as_str().unwrap()).unwrap(); assert_eq!(parsed["format"],"aero-playlist"); let imp2=h.ok("playlist.import",json!({"name":"导入 JSON","content":json_exp["content"]})); assert_eq!(imp2["imported"],2); let bad=h.ok("playlist.import",json!({"name":"混合","content":"#EXTM3U\nhttp://example.invalid/a.mp3\nmissing.mp3\n"})); assert_eq!(bad["imported"],0); assert_eq!(bad["skipped"].as_array().unwrap().len(),2); assert!(bad["skipped"].as_array().unwrap().iter().any(|s|s["reason"]=="remote_urls_not_allowed")); h.err("playlist.import",json!({"name":"分享/测试","content":m3u["content"]}),ErrorCode::Conflict);
    // Artwork priority + original fallback + bounded memory cache.
    h.ok("favorites.add",json!({"trackId":aid})); h.ok("playback.setMode",json!({"mode":"sequential"}));
    let fb=h.ok("cover.resolve",json!({"trackId":aid,"allowOnline":true})); assert_eq!(fb["kind"],"fallback"); assert_eq!(fb["artwork"]["type"],"originalFallback"); assert_eq!(fb["artwork"]["mime"],"image/svg+xml"); assert!(fb["artwork"]["svg"].as_str().unwrap().starts_with("<svg")); assert!(fb["artwork"]["variant"].is_string()); assert_eq!(fb["sourceDetail"],"online_disabled");
    let png: Vec<u8> = vec![0x89,b'P',b'N',b'G',0x0D,0x0A,0x1A,0x0A,0,0,0,13,b'I',b'H',b'D',b'R',0,0,0,2,0,0,0,2,8,6,0,0,0]; let cover_path=dir.join("cover.png"); std::fs::write(&cover_path,&png).unwrap(); let original_cover=std::fs::read(&cover_path).unwrap();
    let folder=h.ok("cover.resolve",json!({"trackId":aid})); assert_eq!(folder["kind"],"folder"); let cid=folder["coverId"].as_str().unwrap().to_string(); assert_eq!(folder["cover"]["mime"],"image/png"); let _=h.ok("library.getCover",json!({"coverId":cid})); let _=h.ok("library.getCover",json!({"coverId":cid})); let stats=h.ok("cache.stats",json!({})); assert!(stats["memoryHits"].as_u64().unwrap()>=1); assert!(stats["memoryBytes"].as_u64().unwrap()>0); assert_eq!(std::fs::read(&cover_path).unwrap(),original_cover,"folder cover must never be modified");
    let with_cover=h.ok("library.importFiles",json!({"paths":[fixture("with_cover.mp3").to_string_lossy()]})); let wid=with_cover["tracks"][0]["id"].as_str().unwrap().to_string(); let emb=h.ok("cover.resolve",json!({"trackId":wid})); assert_eq!(emb["kind"],"embedded"); assert!(h.ok("cache.clear",json!({}))["removedFiles"].as_u64().unwrap()>=1); let after_clear=h.ok("cache.stats",json!({})); assert_eq!(after_clear["memoryBytes"],0);
    // Relocation: user/test moves a missed file; service only updates its database, preserving identity and associations.
    let lost=tracks.iter().find(|t|t["filePath"].as_str().unwrap().ends_with("lost_tone.wav")).unwrap(); let lost_id=lost["id"].as_str().unwrap().to_string(); let lost_orig=std::path::PathBuf::from(lost["filePath"].as_str().unwrap()); let lost_hash=sha256_file(&lost_orig); h.ok("favorites.add",json!({"trackId":lost_id})); let newdir=t.join("moved_drive"); std::fs::create_dir_all(&newdir).unwrap(); let new_path=newdir.join("lost_tone.wav"); std::fs::rename(&lost_orig,&new_path).unwrap(); let summary=scan(&mut h,&dir); assert!(summary["missing"].as_u64().unwrap()>=1); let missing=h.ok("library.getTrack",json!({"trackId":lost_id})); assert_eq!(missing["availability"],"missing"); assert_eq!(missing["favorite"],true);
    let found=h.ok("library.findMovedFiles",json!({"searchRoots":[newdir.to_string_lossy()]})); let cand=match found["candidates"].as_array().unwrap().iter().find(|c|c["trackId"]==lost_id.as_str()){Some(c)=>c.clone(),None=>panic!("moved file candidate absent: {}",short(&found))}; assert!(cand["newPath"].as_str().unwrap().ends_with("lost_tone.wav"),"unexpected candidate {}",short(&cand)); assert!(cand["confidence"].as_f64().unwrap()>=0.5,"low confidence {}",short(&cand));
    let applied=h.ok("library.applyRelocations",json!({"items":[{"trackId":lost_id,"toPath":cand["newPath"]}]})); assert_eq!(applied["relocated"],1); let restored=h.ok("library.getTrack",json!({"trackId":lost_id})); assert_eq!(restored["id"],lost_id); assert_eq!(restored["availability"],"available"); assert_eq!(restored["favorite"],true); assert_eq!(sha256_file(&new_path),lost_hash); assert_eq!(h.ok("library.getStats",json!({}))["favorites"],2); assert!(h.ok("library.listRoots",json!({}))["items"].as_array().unwrap().iter().any(|r|r["path"].as_str().unwrap().to_lowercase().contains("moved_drive")));
    drop(h); drop(t);
}

#[test]
fn hoi4_synthetic_scan_and_station_queue_are_readonly() {
    let _lock=audio_lock(); let t=TempDir::new("r2-hoi4"); let mut h=Harness::open(&t.join("data")); let base=workspace_root().join("crates/aero-collections/tests/fixtures/hoi4/base");
    let hash_tree=|root:&Path|->Vec<(String,String)>{let mut v=Vec::new();for e in walkdir::WalkDir::new(root).into_iter().filter_map(|e|e.ok()){if e.file_type().is_file(){v.push((e.path().to_string_lossy().to_string(),sha256_file(e.path())));}}v.sort();v};
    let before=hash_tree(&base); let scan=h.ok("collection.scan",json!({"adapter":"hoi4","roots":[base.to_string_lossy()],"language":"english"})); assert_eq!(scan["adapter"],"hoi4"); assert_eq!(scan["collections"].as_array().unwrap().len(),1); let st=&scan["collections"][0]["stations"][0]; assert_eq!(st["name"],"Aurora Wave Radio"); assert_eq!(st["tracks"].as_array().unwrap().len(),2); assert_eq!(hash_tree(&base),before,"scan must be read-only"); h.err("collection.scan",json!({"roots":[t.join("missing").to_string_lossy()]}),ErrorCode::InvalidParams);
    // Temp authorized synthetic root with real OGG content to exercise queueStation through real audio.
    let game=t.join("game"); std::fs::create_dir_all(game.join("music")).unwrap(); std::fs::create_dir_all(game.join("localisation/english")).unwrap(); copy_fixture("sample_ogg.ogg",&game.join("music/aurora_one.ogg")); std::fs::write(game.join("music/radio.txt"),"music_station = \"aurora\"\nmusic = {\n song = \"aurora_one\"\n song = \"ghost_song\"\n}\n").unwrap(); std::fs::write(game.join("music/music.asset"),"music = { name = \"aurora_one\" file = \"aurora_one.ogg\" volume = 0.7 }\nmusic = { name = \"ghost_song\" file = \"ghost.ogg\" volume = 0.5 }\n").unwrap(); std::fs::write(game.join("localisation/english/l_english.yml"),"\u{FEFF}l_english:\n aurora_TITLE:0 \"Synthetic Radio\"\n aurora_one:0 \"Synthetic Track\"\n").unwrap(); let game_before=hash_tree(&game);
    let q=h.ok("collection.queueStation",json!({"roots":[game.to_string_lossy()],"stationId":"hoi4:aurora","language":"english","play":true})); assert_eq!(q["imported"],1); assert_eq!(q["missing"],1); assert_eq!(q["playback"]["status"],"playing"); assert_eq!(q["station"]["tracks"][0]["title"],"Synthetic Track"); assert_eq!(hash_tree(&game),game_before,"queueStation must not touch source files"); h.ok("playback.stop",json!({})); drop(h); drop(t);
}

#[test]
fn local_personalization_real_stats_disable_reset_and_sleep_winddown() {
    let _lock=audio_lock(); let t=TempDir::new("r2-person"); let mut h=Harness::open(&t.join("data")); let dir=t.join("music"); std::fs::create_dir_all(&dir).unwrap(); copy_fixture("tone_a4_1s.wav",&dir.join("tone_a4_1s.wav")); copy_fixture("tone_660_2s.wav",&dir.join("tone_660_2s.wav")); assert_eq!(scan(&mut h,&dir)["added"],2); let tracks=all_tracks(&mut h); let a=tracks.iter().find(|t|t["filePath"].as_str().unwrap().ends_with("tone_a4_1s.wav")).unwrap()["id"].as_str().unwrap().to_string(); let b=tracks.iter().find(|t|t["id"].as_str().unwrap()!=a).unwrap()["id"].as_str().unwrap().to_string();
    h.ok("favorites.add",json!({"trackId":a})); let themes=h.ok("personalize.themes",json!({})); assert_eq!(themes["items"].as_array().unwrap().len(),4); let tt=h.ok("personalize.themeTracks",json!({"themeId":"nightVoyage","play":false})); assert_eq!(tt["theme"]["id"],"nightVoyage"); assert!(tt["items"].is_array());
    let roam=h.ok("personalize.radioRoam",json!({"limit":2,"play":false,"seed":"deterministic"})); assert_eq!(roam["strategy"],"radioRoam"); let items=roam["items"].as_array().unwrap(); assert_eq!(items.len(),2); assert!(items.iter().all(|i|!i["reasons"].as_array().unwrap().is_empty())); assert!(items.iter().any(|i|i["trackId"]==a.as_str()),"favorite should score highly"); let mix=h.ok("personalize.autoMix",json!({"limit":2,"play":false,"seed":"deterministic"})); assert_eq!(mix["items"].as_array().unwrap().len(),2); assert!(mix["items"][1]["reasons"].as_array().unwrap().len()>=1);
    let cfg=h.ok("personalize.setConfig",json!({"patch":{"enabled":false,"repeatWindow":5}})); assert_eq!(cfg["enabled"],false); assert_eq!(cfg["repeatWindow"],5); h.err("personalize.radioRoam",json!({"play":false}),ErrorCode::Conflict); h.err("personalize.setConfig",json!({"patch":{"repeatWindow":101}}),ErrorCode::InvalidParams); h.err("personalize.setConfig",json!({"patch":{"nope":true}}),ErrorCode::InvalidParams);
    // True playback history from real output: play 1s tone to natural completion.
    h.ok("playback.setTransition",json!({"mode":"off"})); h.ok("playback.play",json!({"trackIds":[a],"startIndex":0})); let start=Instant::now(); loop { h.pump(); let st=h.ok("playback.getState",json!({})); if st["status"]=="stopped" { break; } assert!(start.elapsed()<Duration::from_secs(4),"tone did not finish: {}",short(&st)); sleep(Duration::from_millis(25)); }
    let stats=h.ok("stats.getListening",json!({})); assert!(stats["totalSessions"].as_u64().unwrap()>=1); assert!(stats["totalListenedMs"].as_u64().unwrap()>=900,"real listened ms too low: {}",short(&stats)); assert!(stats["completedSessions"].as_u64().unwrap()>=1); assert!(stats["byHourUtc"].as_array().unwrap().len()==24); assert!(stats["topTracks"].as_array().unwrap().iter().any(|x|x["trackId"]==a.as_str()));
    let reset=h.ok("personalize.reset",json!({})); assert_eq!(reset["historyPreserved"],true); assert!(h.ok("stats.getListening",json!({}))["totalSessions"].as_u64().unwrap()>=1); h.ok("personalize.setConfig",json!({"patch":{"enabled":true,"radioRoam":true,"autoMix":true,"themePlaylists":true,"repeatWindow":12}}));
    // End-of-track sleep: stops after the first track, never auto-advancing into the second.
    let _=h.ok("playback.setTransition",json!({"mode":"gapless"})); h.ok("playback.play",json!({"trackIds":[a,b],"startIndex":0})); let ss=h.ok("sleep.set",json!({"action":"endOfTrack","fadeOutMs":200})); assert_eq!(ss["armed"],true); assert_eq!(ss["phase"],"armed");
    let start=Instant::now(); let mut fired=false; let mut fading=false; while start.elapsed()<Duration::from_secs(4){ h.pump(); let s=h.ok("sleep.getState",json!({})); if s["phase"]=="fading"{fading=true;} if s["phase"]=="fired"{fired=true;break;} sleep(Duration::from_millis(25)); } assert!(fired,"end-of-track sleep did not fire: {}",short(&h.ok("sleep.getState",json!({})))); assert!(fading,"end-of-track wind-down never entered fading phase"); let st=h.ok("playback.getState",json!({})); assert_eq!(st["status"],"stopped"); assert_eq!(st["trackId"],a.as_str(),"must not advance to second track"); assert!(h.events.iter().any(|e|e.name=="playback.sleep"));
    // Timed sleep: wall-clock deadline + real fading progress + cancellation path.
    h.ok("playback.setTransition",json!({"mode":"off"})); h.ok("playback.play",json!({"trackIds":[b],"startIndex":0})); let ss=h.ok("sleep.set",json!({"action":"duration","durationMs":1400,"fadeOutMs":500})); assert_eq!(ss["durationMs"],1400); let start=Instant::now(); let mut prog:f64=0.0; let mut fired=false; while start.elapsed()<Duration::from_secs(4){ h.pump(); let s=h.ok("sleep.getState",json!({})); if s["phase"]=="fading"{prog=prog.max(s["progress"].as_f64().unwrap());} if s["phase"]=="fired"{fired=true;break;} sleep(Duration::from_millis(25)); } assert!(prog>0.05,"timed wind-down progress never advanced: {prog}"); assert!(fired,"duration sleep did not fire"); let st=h.ok("playback.getState",json!({})); assert_eq!(st["status"],"stopped"); assert!((st["volume"].as_f64().unwrap()-0.8).abs()<1e-6,"wind-down must not alter user volume");
    // ISS-008: after sleep timer fires, pure playback.resume must NOT bypass sleep timer.
    h.err("playback.resume",json!({}),ErrorCode::Conflict);
    h.err("playback.toggle",json!({}),ErrorCode::Conflict);
    h.ok("playback.play",json!({"trackIds":[b],"startIndex":0})); h.ok("sleep.set",json!({"action":"duration","durationMs":5000,"fadeOutMs":1000})); let c=h.ok("sleep.cancel",json!({})); assert_eq!(c["phase"],"cancelled"); assert_eq!(c["armed"],false); h.ok("playback.stop",json!({})); drop(h); drop(t);
}
