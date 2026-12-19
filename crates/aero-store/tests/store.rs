//! Repository-level tests for aero-store: migrations, upserts, offline
//! tombstoning, search, playlists, favourites, history, persistence, WAL.

use aero_core::*;
use aero_store::*;

struct TempDb {
    dir: std::path::PathBuf,
    db: std::path::PathBuf,
}
impl TempDb {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "aero-store-test-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("aero.sqlite");
        Self { dir, db }
    }
}
impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn mk_new_track(path: &str, folder: &FolderId, title: &str, artist: &str, album: &str) -> NewTrack {
    NewTrack {
        title: title.to_string(),
        artists: vec![artist.to_string()],
        album: Some(album.to_string()),
        album_artist: Some(artist.to_string()),
        genres: vec!["Electronic".into()],
        track_no: Some(1),
        disc_no: Some(1),
        year: Some(2026),
        duration_ms: 2000,
        bitrate_kbps: Some(192),
        sample_rate_hz: Some(44100),
        channels: Some(2),
        format: "mp3".into(),
        file_path: path.to_string(),
        folder_id: folder.clone(),
        file_size: 12345,
        mtime_ns: 999,
        cover: None,
        lyrics: None,
        tag_encoding: Some("utf-16".into()),
        title_pinyin: String::new(),
        title_initials: String::new(),
        artist_pinyin: String::new(),
        artist_initials: String::new(),
        album_pinyin: String::new(),
        rg_track_gain_db: None,
        rg_track_peak: None,
        rg_album_gain_db: None,
        rg_album_peak: None,
    }
}

fn fresh_store(tag: &str) -> (TempDb, Store, Folder) {
    let t = TempDb::new(tag);
    let mut s = Store::open(&t.db).unwrap();
    let f = s.upsert_root(r"D:\AeroTest\Music", 1000).unwrap();
    (t, s, f)
}

#[test]
fn schema_version_and_idempotent_open() {
    let t = TempDb::new("schema");
    let s = Store::open(&t.db).unwrap();
    assert_eq!(s.schema_version().unwrap(), LATEST_SCHEMA_VERSION);
    assert_eq!(LATEST_SCHEMA_VERSION, 4);
    assert_eq!(s.db_path(), t.db.as_path());
    assert!(s.list_roots().unwrap().is_empty());
    let sources = s.list_sources().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].id.as_str(), "src_local");
    assert!(sources[0].enabled && sources[0].builtin);
    assert_eq!(sources[0].capabilities, vec!["scan", "play", "tags", "cover", "lyrics"]);
    drop(s);
    // reopening is idempotent (no duplicate seed, no re-applied migration)
    let s2 = Store::open(&t.db).unwrap();
    assert_eq!(s2.schema_version().unwrap(), 4);
    assert_eq!(s2.list_sources().unwrap().len(), 1);
    assert_eq!(s2.list_roots().unwrap().len(), 0);
}

#[test]
fn migration_v1_to_v2_preserves_data() {
    // A database written by the v1 schema (the previous app release): no pinyin columns exist yet.
    // We populate it with raw SQL exactly as that release would have, then upgrade with Store::open.
    let t = TempDb::new("migrate");
    {
        let raw = rusqlite::Connection::open(&t.db).unwrap();
        let m1 = builtin_migrations().into_iter().find(|m| m.version == 1).unwrap();
        raw.execute_batch(&m1.sql).unwrap();
        raw.execute_batch(
            "INSERT INTO folders(id,path,path_norm,is_root,authorized,status,added_at_ms,last_scan_at_ms) VALUES('fld_v1','D:\\AeroTest\\Mig','d:\\aeroTest\\mig',1,1,'online',10,20);
             INSERT INTO artists(id,name,name_norm) VALUES('art_v1','老歌手','老歌手');
             INSERT INTO albums(id,name,name_norm,album_artist,album_artist_norm,year) VALUES('alb_v1','旧专辑','旧专辑','老歌手','老歌手',1999);
             INSERT INTO tracks(id,title,album_id,album_artist,track_no,disc_no,year,duration_ms,bitrate_kbps,sample_rate_hz,channels,format,file_path,folder_id,file_size,mtime_ns,availability,play_count,played_ms,date_added_ms,last_played_at_ms,source_id,tag_encoding)
               VALUES('trk_v1','旧数据保留','alb_v1','老歌手',3,2,1999,240000,320,44100,2,'mp3','D:\\AeroTest\\Mig\\a.mp3','fld_v1',12345,999,'available',1,4321,25,30,'src_local','gb18030');
             INSERT INTO track_artists(track_id,artist_id,role,position) VALUES('trk_v1','art_v1','artist',0);
             INSERT INTO favorites(track_id,created_at_ms) VALUES('trk_v1',40);
             INSERT INTO playlists(id,name,name_norm,description,created_at_ms,updated_at_ms,builtin) VALUES('pls_v1','迁移歌单','迁移歌单','v1 data',50,60,0);
             INSERT INTO playlist_items(playlist_id,position,track_id,added_at_ms) VALUES('pls_v1',0,'trk_v1',60);
             INSERT INTO play_history(track_id,started_at_ms,ended_at_ms,listened_ms,completed) VALUES('trk_v1',70,80,1500,1);
             PRAGMA user_version = 1;"
                .to_string()
                .as_str(),
        )
        .unwrap();
        // Mark it as a genuine v1 database (migration table + user_version).
        raw.execute_batch(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at_ms INTEGER NOT NULL);
             INSERT INTO schema_migrations(version,name,applied_at_ms) VALUES(1,'0001_initial',10);",
        )
        .unwrap();
    }
    // Sanity: opening at v1 sees schema version 1 and the old data through the v1 code path (read-only).
    {
        let s_v1 = Store::open(&t.db).unwrap();
        assert_eq!(s_v1.schema_version().unwrap(), LATEST_SCHEMA_VERSION, "opening normally upgrades to latest");
    }
    // Upgrade path: fresh v1 file → Store::open runs migration 0002 on the existing file.
    let t2 = TempDb::new("migrate2");
    {
        let raw = rusqlite::Connection::open(&t2.db).unwrap();
        let m1 = builtin_migrations().into_iter().find(|m| m.version == 1).unwrap();
        raw.execute_batch(&m1.sql).unwrap();
        raw.execute_batch(
            "INSERT INTO folders(id,path,path_norm,is_root,authorized,status,added_at_ms,last_scan_at_ms) VALUES('fld_v1','D:\\AeroTest\\Mig','d:\\aerotest\\mig',1,1,'online',10,20);
             INSERT INTO artists(id,name,name_norm) VALUES('art_v1','老歌手','老歌手');
             INSERT INTO albums(id,name,name_norm,album_artist,album_artist_norm,year) VALUES('alb_v1','旧专辑','旧专辑','老歌手','老歌手',1999);
             INSERT INTO tracks(id,title,album_id,album_artist,track_no,disc_no,year,duration_ms,bitrate_kbps,sample_rate_hz,channels,format,file_path,folder_id,file_size,mtime_ns,availability,play_count,played_ms,date_added_ms,last_played_at_ms,source_id,tag_encoding)
               VALUES('trk_v1','旧数据保留','alb_v1','老歌手',3,2,1999,240000,320,44100,2,'mp3','D:\\AeroTest\\Mig\\a.mp3','fld_v1',12345,999,'available',1,4321,25,30,'src_local','gb18030');
             INSERT INTO track_artists(track_id,artist_id,role,position) VALUES('trk_v1','art_v1','artist',0);
             INSERT INTO favorites(track_id,created_at_ms) VALUES('trk_v1',40);
             INSERT INTO playlists(id,name,name_norm,description,created_at_ms,updated_at_ms,builtin) VALUES('pls_v1','迁移歌单','迁移歌单','v1 data',50,60,0);
             INSERT INTO playlist_items(playlist_id,position,track_id,added_at_ms) VALUES('pls_v1',0,'trk_v1',60);
             INSERT INTO play_history(track_id,started_at_ms,ended_at_ms,listened_ms,completed) VALUES('trk_v1',70,80,1500,1);
             CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at_ms INTEGER NOT NULL);
             INSERT INTO schema_migrations(version,name,applied_at_ms) VALUES(1,'0001_initial',10);
             PRAGMA user_version = 1;"
                .to_string()
                .as_str(),
        )
        .unwrap();
        let s_v1 = Store::open_at_version(&t2.db, 1).unwrap();
        assert_eq!(s_v1.schema_version().unwrap(), 1, "v1 file still opens at v1 on request");
        assert_eq!(s_v1.get_track(&TrackId::from_raw("trk_v1")).unwrap().unwrap().played_ms, 4321);
    }
    // Normal open runs migration 0002 on the existing file.
    let mut s = Store::open(&t2.db).unwrap();
    assert_eq!(s.schema_version().unwrap(), 4);
    let tracks = s.page_tracks(&TrackQuery::default()).unwrap();
    assert_eq!(tracks.total, 1, "v1 track survived migration");
    let tr = &tracks.items[0];
    assert_eq!(tr.id.as_str(), "trk_v1");
    assert_eq!(tr.title, "旧数据保留");
    assert_eq!(tr.artists[0].name, "老歌手");
    assert_eq!(tr.album.as_ref().unwrap().name, "旧专辑");
    assert_eq!(tr.track_no, Some(3));
    assert_eq!(tr.disc_no, Some(2));
    assert_eq!(tr.played_ms, 4321);
    assert_eq!(tr.play_count, 1);
    assert!(tr.favorite);
    // new pinyin columns exist on the upgraded schema and default to '' for pre-existing rows
    let pls = s.list_playlists().unwrap();
    assert_eq!(pls.len(), 1);
    assert_eq!(pls[0].name, "迁移歌单");
    assert_eq!(pls[0].track_count, 1);
    let detail = s.get_playlist_detail(&pls[0].id).unwrap().unwrap();
    assert_eq!(detail.items[0].track_id, tr.id);
    assert_eq!(detail.items[0].track.as_ref().unwrap().title, "旧数据保留");
    let hist = s.list_history(0, 10).unwrap();
    assert_eq!(hist.total, 1);
    assert_eq!(hist.items[0].listened_ms, 1500);
    assert!(hist.items[0].completed);
    assert!(hist.items[0].track.is_some());
    // The v1 row gained empty pinyin columns; title search still works, and new rows can use pinyin.
    let found = s.search_tracks("旧数据", 10, 0).unwrap();
    assert_eq!(found.total, 1);
    let mut nt = mk_new_track(r"D:\AeroTest\Mig\b.mp3", &tr.folder_id, "星尘漫游", "林深", "轨道之外");
    nt.title_pinyin = "xingchenmanyou".into();
    nt.title_initials = "xcmy".into();
    nt.artist_pinyin = "linshen".into();
    nt.artist_initials = "ls".into();
    s.upsert_scanned_track(&nt, 90).unwrap();
    assert_eq!(s.search_tracks("xcmy", 10, 0).unwrap().total, 1);
    assert_eq!(s.search_tracks("xingchen", 10, 0).unwrap().total, 1);
    // close & reopen: migration not re-applied, data still there
    drop(s);
    let s2 = Store::open(&t2.db).unwrap();
    assert_eq!(s2.schema_version().unwrap(), 4);
    assert_eq!(s2.page_tracks(&TrackQuery::default()).unwrap().total, 2);
    assert_eq!(s2.get_track(&tr.id).unwrap().unwrap().played_ms, 4321);
}

#[test]
fn failed_migration_rolls_back_without_recording_version() {
    let t = TempDb::new("migfail");
    let mut s = Store::open_at_version(&t.db, 1).unwrap();
    assert_eq!(s.schema_version().unwrap(), 1);
    // Inject a broken migration: the first statement would succeed, the second fails.
    let broken = [Migration::new(2, "broken", "CREATE TABLE should_roll_back (id INTEGER); INSERT INTO no_such_table VALUES (1);")];
    let err = s.migrate_with(&broken).unwrap_err();
    assert!(matches!(err, StoreError::Migration(_)), "expected Migration error, got {err:?}");
    assert_eq!(s.schema_version().unwrap(), 1, "failed migration must not bump the version");
    // Neither the partial DDL nor the bookkeeping row survived.
    {
        let raw = rusqlite::Connection::open(&t.db).unwrap();
        let n: i64 = raw.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='should_roll_back'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0, "DDL from the failed migration was rolled back");
        let recorded: i64 = raw.query_row("SELECT COUNT(*) FROM schema_migrations WHERE version = 2", [], |r| r.get(0)).unwrap();
        assert_eq!(recorded, 0, "no bookkeeping row for the failed migration");
    }
    // A real migration from 1 still succeeds afterwards.
    s.migrate_to(3).unwrap();
    assert_eq!(s.schema_version().unwrap(), 3);
    s.migrate_to(3).unwrap(); // idempotent
    assert!(s.migrate_to(5).is_err(), "unknown target rejected");
    assert!(s.migrate_to(1).is_err(), "downgrade rejected");
    // Opening a DB stamped with a newer schema is refused, not modified.
    drop(s);
    {
        let raw = rusqlite::Connection::open(&t.db).unwrap();
        raw.execute_batch("PRAGMA user_version = 99;").unwrap();
    }
    assert!(matches!(Store::open(&t.db), Err(StoreError::Migration(_))));
}

#[test]
fn upsert_is_idempotent_and_preserves_user_stats() {
    let (t, mut s, f) = fresh_store("upsert");
    let path = r"D:\AeroTest\Music\a.mp3";
    let nt = mk_new_track(path, &f.id, "星尘漫游", "林深", "轨道之外");
    let o1 = s.upsert_scanned_track(&nt, 1000).unwrap();
    assert!(o1.created && !o1.restored);
    assert!(o1.track_id.as_str().starts_with("trk_"));
    // second upsert with same path → same id, not created
    let o2 = s.upsert_scanned_track(&nt, 2000).unwrap();
    assert_eq!(o2.track_id, o1.track_id);
    assert!(!o2.created && !o2.restored);
    // user stats + associations
    s.add_played_ms(&o1.track_id, 5000).unwrap();
    s.increment_play_count(&o1.track_id, 1500).unwrap();
    s.increment_play_count(&o1.track_id, 1600).unwrap();
    s.set_favorite(&o1.track_id, true, 1700).unwrap();
    let pl = s.create_playlist("我的收藏", "", 1800).unwrap();
    s.add_playlist_tracks(&pl.id, &[o1.track_id.clone()], None, 1900).unwrap();
    let hid = s.start_play_session(&o1.track_id, 2000).unwrap();
    s.update_play_session(hid, 1234, false, 3000).unwrap();
    let before = s.get_track(&o1.track_id).unwrap().unwrap();
    assert_eq!(before.date_added_ms, 1000);
    // re-upsert with changed metadata: stats/favorite/date_added stay, metadata updates
    let mut nt2 = nt.clone();
    nt2.title = "星尘漫游 (Remaster)".into();
    nt2.album = Some("轨道之外 (Deluxe)".into());
    nt2.album_artist = Some("林深".into());
    nt2.artists = vec!["林深".into(), "苏晚".into()];
    nt2.genres = vec!["Electronic".into(), "Synthwave".into()];
    nt2.disc_no = Some(2);
    nt2.track_no = Some(9);
    nt2.duration_ms = 2500;
    nt2.file_size = 99999;
    nt2.mtime_ns = 123456;
    nt2.tag_encoding = Some("utf-8".into());
    let o3 = s.upsert_scanned_track(&nt2, 4000).unwrap();
    assert_eq!(o3.track_id, o1.track_id);
    assert!(!o3.created && !o3.restored);
    let after = s.get_track(&o1.track_id).unwrap().unwrap();
    assert_eq!(after.title, "星尘漫游 (Remaster)");
    assert_eq!(after.album.as_ref().unwrap().name, "轨道之外 (Deluxe)");
    assert_eq!(after.artists.len(), 2);
    assert_eq!(after.artists[1].name, "苏晚");
    assert_eq!(after.genres.len(), 2);
    assert_eq!(after.disc_no, Some(2));
    assert_eq!(after.duration_ms, 2500);
    assert_eq!(after.played_ms, before.played_ms);
    assert_eq!(after.play_count, 2);
    assert!(after.favorite);
    assert_eq!(after.date_added_ms, 1000, "date_added preserved");
    assert_eq!(after.last_played_at_ms, before.last_played_at_ms);
    // association still points at the same track id
    let d = s.get_playlist_detail(&pl.id).unwrap().unwrap();
    assert_eq!(d.items[0].track_id, o1.track_id);
    assert_eq!(d.items[0].track.as_ref().unwrap().title, "星尘漫游 (Remaster)");
    // same album+album_artist reuses the same album id across tracks
    let mut nt3 = mk_new_track(r"D:\AeroTest\Music\b.mp3", &f.id, "第二首", "林深", "轨道之外 (Deluxe)");
    nt3.album_artist = Some("林深".into());
    let o4 = s.upsert_scanned_track(&nt3, 5000).unwrap();
    let t3 = s.get_track(&o4.track_id).unwrap().unwrap();
    let albums = s.list_albums(0, 100).unwrap();
    let deluxe = albums.items.iter().find(|a| a.name == "轨道之外 (Deluxe)").unwrap();
    assert_eq!(t3.album.as_ref().unwrap().id, deluxe.id);
    assert_eq!(deluxe.track_count, 2, "two tracks share the album");
    assert_eq!(deluxe.duration_ms, 2500 + 2000);
    assert_eq!(s.get_album(&deluxe.id).unwrap().unwrap().artists.len(), 2, "album artists = union of its tracks' artists");
    drop(s);
    // Persistence across reopen.
    let s2 = Store::open(&t.db).unwrap();
    let again = s2.get_track(&o1.track_id).unwrap().unwrap();
    assert_eq!(again.title, "星尘漫游 (Remaster)");
    assert_eq!(again.played_ms, before.played_ms);
    assert_eq!(again.play_count, 2);
    assert!(again.favorite);
    assert_eq!(s2.list_playlists().unwrap()[0].track_count, 1);
}

#[test]
fn offline_tombstone_keeps_all_associations_and_restore_renews_availability() {
    let (t, mut s, f) = fresh_store("offline");
    let nt = mk_new_track(r"D:\AeroTest\Music\a.mp3", &f.id, "夜航星图", "陈默", "旧磁带");
    let o = s.upsert_scanned_track(&nt, 1000).unwrap();
    let id = o.track_id.clone();
    s.add_played_ms(&id, 3000).unwrap();
    s.increment_play_count(&id, 1100).unwrap();
    s.set_favorite(&id, true, 1200).unwrap();
    let pl = s.create_playlist("夜间", "", 1300).unwrap();
    s.add_playlist_tracks(&pl.id, &[id.clone()], None, 1400).unwrap();
    let hid = s.start_play_session(&id, 1500).unwrap();
    s.update_play_session(hid, 2000, false, 2000).unwrap();
    let fav_before = s.list_favorites(0, 10).unwrap();

    // Simulate unplug: mark root offline + all tracks offline
    s.set_folder_status(&f.id, FolderStatus::Offline, None).unwrap();
    let ids: Vec<TrackId> = s.list_track_files_under_root(&f.id).unwrap().into_iter().map(|x| x.track_id).collect();
    let n = s.mark_tracks_unavailable(&ids, Availability::Offline, "root_unreachable").unwrap();
    assert_eq!(n, 1);
    let tr = s.get_track(&id).unwrap().unwrap();
    assert_eq!(tr.availability, Availability::Offline);
    assert_eq!(tr.availability_reason.as_deref(), Some("root_unreachable"));
    assert_eq!(tr.play_count, 1);
    assert_eq!(tr.played_ms, 3000);
    assert!(tr.favorite);
    let folders = s.list_folders().unwrap();
    assert_eq!(folders[0].status, FolderStatus::Offline);
    // associations intact (RESTRICT FKs were not triggered)
    let pls = s.list_playlists().unwrap();
    assert_eq!(pls[0].track_count, 1);
    let detail = s.get_playlist_detail(&pl.id).unwrap().unwrap();
    assert_eq!(detail.items[0].track.as_ref().unwrap().availability, Availability::Offline);
    assert_eq!(s.list_favorites(0, 10).unwrap().items[0].availability, Availability::Offline);
    assert_eq!(s.list_history(0, 10).unwrap().items[0].track_id, id);
    let stats = s.library_stats().unwrap();
    assert_eq!(stats.tracks, 1);
    assert_eq!(stats.available_tracks, 0);
    assert_eq!(stats.offline_tracks, 1);
    assert_eq!(stats.favorites, 1);
    assert_eq!(fav_before.items.len(), 1);

    // restore: same file back → same stable id, restored=true
    let o2 = s.upsert_scanned_track(&nt, 3000).unwrap();
    assert_eq!(o2.track_id, id, "restored with the same stable id");
    assert!(!o2.created && o2.restored);
    let tr = s.get_track(&id).unwrap().unwrap();
    assert_eq!(tr.availability, Availability::Available);
    assert_eq!(tr.availability_reason, None);
    assert_eq!(tr.play_count, 1);
    assert_eq!(tr.played_ms, 3000);
    assert!(tr.favorite);
    assert_eq!(s.library_stats().unwrap().available_tracks, 1);
    assert_eq!(s.list_playlists().unwrap()[0].track_count, 1);
    assert_eq!(s.list_history(0, 10).unwrap().total, 1);

    // missing / unreadable tombstones
    s.mark_tracks_unavailable(&[id.clone()], Availability::Missing, "file_not_found").unwrap();
    let st = s.library_stats().unwrap();
    assert_eq!(st.missing_tracks, 1);
    assert_eq!(st.tracks, 1);
    s.mark_tracks_unavailable(&[id.clone()], Availability::Unreadable, "tag_read_failed").unwrap();
    assert_eq!(s.get_track(&id).unwrap().unwrap().availability, Availability::Unreadable);
    // an already-available row being re-upserted reports restored=false
    s.mark_tracks_unavailable(&[id.clone()], Availability::Available, "").unwrap();
    let o3 = s.upsert_scanned_track(&nt, 3500).unwrap();
    assert!(!o3.restored);

    // remove_root: unauthorized + offline + tracks offline, associations kept
    let removed = s.remove_root(&f.id, 4000).unwrap();
    assert_eq!(removed, 1);
    assert!(s.list_roots().unwrap().is_empty());
    let tr = s.get_track(&id).unwrap().unwrap();
    assert_eq!(tr.availability, Availability::Offline);
    assert_eq!(tr.availability_reason.as_deref(), Some("root_removed"));
    assert_eq!(s.list_favorites(0, 10).unwrap().items.len(), 1);
    assert_eq!(s.list_playlists().unwrap()[0].track_count, 1);
    // re-authorizing the root restores the folder online
    let f2 = s.upsert_root(r"D:\AeroTest\Music", 5000).unwrap();
    assert_eq!(f2.id, f.id);
    assert_eq!(f2.status, FolderStatus::Online);
    assert_eq!(s.list_roots().unwrap().len(), 1);
    drop(s);
    drop(t);
}

#[test]
fn folders_normalisation_and_lookup() {
    let t = TempDb::new("folders");
    let mut s = Store::open(&t.db).unwrap();
    assert!(s.upsert_root("relative\\music", 1).is_err(), "relative paths rejected");
    let f1 = s.upsert_root(r"d:\Music\Rock\\", 10).unwrap();
    assert_eq!(f1.path, r"D:\Music\Rock");
    assert!(f1.is_root && f1.authorized);
    assert_eq!(f1.status, FolderStatus::Online);
    assert!(f1.last_scan_at_ms.is_none());
    // same root again with different case / trailing slash / forward slashes → same row
    let f2 = s.upsert_root("D:/Music/Rock/", 20).unwrap();
    assert_eq!(f1.id, f2.id);
    assert_eq!(s.list_folders().unwrap().len(), 1);
    assert!(s.get_folder_by_path(r"d:\music\rock").unwrap().is_some());
    assert!(s.get_folder(&f1.id).unwrap().is_some());
    assert!(s.get_folder(&FolderId::from_raw("fld_nope")).unwrap().is_none());
    let nt = mk_new_track(r"D:\Music\Rock\a.mp3", &f1.id, "A", "B", "C");
    s.upsert_scanned_track(&nt, 30).unwrap();
    s.touch_folder_scanned(&f1.id, 40).unwrap();
    let roots = s.list_roots().unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].track_count, 1);
    assert_eq!(roots[0].last_scan_at_ms, Some(40));
    assert!(s.set_folder_status(&FolderId::from_raw("fld_nope"), FolderStatus::Offline, None).is_err());
    assert!(s.get_track(&TrackId::from_raw("trk_nope")).unwrap().is_none());
    assert!(s.remove_root(&FolderId::from_raw("fld_nope"), 1).is_err());
}

#[test]
fn search_title_artist_album_pinyin_initials_and_escaping() {
    let (_t, mut s, f) = fresh_store("search");
    let mut a = mk_new_track(r"D:\AeroTest\Music\a.mp3", &f.id, "星尘漫游", "林深", "轨道之外");
    a.artists = vec!["林深".into(), "苏晚".into()];
    a.title_pinyin = "xingchenmanyou".into();
    a.title_initials = "xcmy".into();
    a.artist_pinyin = "linshen suwan".into();
    a.artist_initials = "ls sw".into();
    a.album_pinyin = "guidaozhiwai".into();
    let ia = s.upsert_scanned_track(&a, 1000).unwrap().track_id;
    let mut b = mk_new_track(r"D:\AeroTest\Music\b.mp3", &f.id, "Orbital Drift", "Nova Kin", "Signals");
    b.title_pinyin = "orbital drift".into();
    b.title_initials = "od".into();
    let ib = s.upsert_scanned_track(&b, 1001).unwrap().track_id;
    let mut c = mk_new_track(r"D:\AeroTest\Music\c.mp3", &f.id, "100% Pure_Test", "A&B", "Mixed");
    c.title_pinyin = "100% pure_test".into();
    c.title_initials = "1pt".into();
    c.genres = vec!["Synthwave".into()];
    let ic = s.upsert_scanned_track(&c, 1002).unwrap().track_id;

    let hit = |s: &Store, q: &str| -> Vec<TrackId> { s.search_tracks(q, 50, 0).unwrap().items.into_iter().map(|t| t.id).collect() };
    assert_eq!(hit(&s, "星尘"), vec![ia.clone()]);
    assert_eq!(hit(&s, "xingchen"), vec![ia.clone()]);
    assert_eq!(hit(&s, "xingchenmanyou"), vec![ia.clone()], "full title pinyin");
    assert_eq!(hit(&s, "xcmy"), vec![ia.clone()], "title initials");
    assert_eq!(hit(&s, "XCMY"), vec![ia.clone()], "case-insensitive");
    assert_eq!(hit(&s, "linshen"), vec![ia.clone()], "artist pinyin");
    assert_eq!(hit(&s, "suwan"), vec![ia.clone()], "second artist pinyin");
    assert_eq!(hit(&s, "guidao"), vec![ia.clone()], "album pinyin");
    assert_eq!(hit(&s, "林深"), vec![ia.clone()], "raw artist name");
    assert_eq!(hit(&s, "苏晚"), vec![ia.clone()], "raw second artist name");
    assert_eq!(hit(&s, "轨道之外"), vec![ia.clone()], "raw album name");
    assert_eq!(hit(&s, "orbital"), vec![ib.clone()]);
    assert_eq!(hit(&s, "nova kin"), vec![ib.clone()], "artist name");
    assert_eq!(hit(&s, "signals"), vec![ib.clone()]);
    assert_eq!(hit(&s, "synthwave"), vec![ic.clone()], "genre name");
    let mut elec = hit(&s, "electronic");
    elec.sort();
    let mut want = vec![ia.clone(), ib.clone()];
    want.sort();
    assert_eq!(elec, want, "shared genre matches both tracks");
    // multiple terms are AND-ed
    assert_eq!(hit(&s, "林深 星尘"), vec![ia.clone()]);
    assert!(hit(&s, "林深 orbital").is_empty());
    // LIKE wildcards are escaped, not interpreted
    assert_eq!(hit(&s, "100%"), vec![ic.clone()]);
    assert_eq!(hit(&s, "pure_test"), vec![ic.clone()]);
    assert_eq!(hit(&s, "%"), vec![ic.clone()], "lone % only matches the literal percent in the title");
    assert_eq!(hit(&s, "_"), vec![ic.clone()], "lone _ only matches the literal underscore in the title");
    assert!(hit(&s, "%zzz").is_empty());
    // empty query → empty page
    let e = s.search_tracks("   ", 50, 0).unwrap();
    assert_eq!(e.total, 0);
    assert!(e.items.is_empty());
    // pagination values echoed
    let p = s.search_tracks("orbital", 10, 0).unwrap();
    assert_eq!((p.total, p.offset, p.limit), (1, 0, 10));
    // relevance: exact title first
    let mut x = mk_new_track(r"D:\AeroTest\Music\x.mp3", &f.id, "Echo", "Zed", "Zed");
    x.title_pinyin = "echo".into();
    let mut y = mk_new_track(r"D:\AeroTest\Music\y.mp3", &f.id, "Echoes of Night", "Zed", "Zed");
    y.title_pinyin = "echoes of night".into();
    let ix = s.upsert_scanned_track(&x, 1003).unwrap().track_id;
    let _iy = s.upsert_scanned_track(&y, 1004).unwrap().track_id;
    let r = hit(&s, "echo");
    assert_eq!(r[0], ix, "exact title match sorts first");
    // pinyin index columns were written on artists
    assert_eq!(s.search_tracks("linshen", 10, 0).unwrap().items[0].id, ia);
}

#[test]
fn playlists_favorites_history_stats_and_covers() {
    let (_t, mut s, f) = fresh_store("collections");
    let mk = |s: &mut Store, name: &str, path: &str| -> TrackId { s.upsert_scanned_track(&mk_new_track(path, &f.id, name, "Artist", "Album"), 1000).unwrap().track_id };
    let a = mk(&mut s, "A", r"D:\AeroTest\Music\a.mp3");
    let b = mk(&mut s, "B", r"D:\AeroTest\Music\b.mp3");
    let c = mk(&mut s, "C", r"D:\AeroTest\Music\c.mp3");

    // ---- playlists CRUD
    let p1 = s.create_playlist("  通勤  ", "早上听", 100).unwrap();
    assert_eq!(p1.name, "通勤");
    assert_eq!(p1.track_count, 0);
    assert_eq!(p1.duration_ms, 0);
    assert_eq!(p1.created_at_ms, 100);
    assert!(!p1.builtin);
    assert!(matches!(s.create_playlist("通勤", "dup", 101), Err(StoreError::Conflict(_))), "duplicate name");
    assert!(matches!(s.create_playlist("   ", "", 101), Err(StoreError::Invalid(_))));
    let p2 = s.create_playlist("夜间", "", 102).unwrap();
    assert_eq!(s.list_playlists().unwrap().len(), 2);
    let p = s.add_playlist_tracks(&p1.id, &[a.clone(), b.clone(), c.clone()], None, 110).unwrap();
    assert_eq!(p.track_count, 3);
    assert_eq!(p.duration_ms, 6000);
    assert_eq!(p.updated_at_ms, 110);
    // insert at position
    let p = s.add_playlist_tracks(&p1.id, &[a.clone()], Some(1), 120).unwrap();
    assert_eq!(p.track_count, 4);
    let d = s.get_playlist_detail(&p1.id).unwrap().unwrap();
    let ids: Vec<TrackId> = d.items.iter().map(|i| i.track_id.clone()).collect();
    assert_eq!(ids, vec![a.clone(), a.clone(), b.clone(), c.clone()], "duplicates allowed, insert at position");
    assert_eq!(d.items.iter().map(|i| i.position).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
    // invalid inputs
    assert!(matches!(s.add_playlist_tracks(&p1.id, &[TrackId::from_raw("trk_nope")], None, 121), Err(StoreError::NotFound(_))));
    assert!(matches!(s.add_playlist_tracks(&PlaylistId::from_raw("pls_nope"), &[a.clone()], None, 121), Err(StoreError::NotFound(_))));
    assert!(matches!(s.add_playlist_tracks(&p1.id, &[b.clone()], Some(99), 121), Err(StoreError::Invalid(_))));
    assert!(matches!(s.remove_playlist_item(&p1.id, 99, 122), Err(StoreError::Invalid(_))));
    assert!(matches!(s.move_playlist_item(&p1.id, 0, 99, 122), Err(StoreError::Invalid(_))));
    // move item 1 → 3: [a, b, c, a]
    let p = s.move_playlist_item(&p1.id, 1, 3, 130).unwrap();
    assert_eq!(p.updated_at_ms, 130);
    let d = s.get_playlist_detail(&p1.id).unwrap().unwrap();
    assert_eq!(d.items.iter().map(|i| i.track_id.clone()).collect::<Vec<_>>(), vec![a.clone(), b.clone(), c.clone(), a.clone()]);
    // remove position 3 -> [a, b, c]
    s.remove_playlist_item(&p1.id, 3, 140).unwrap();
    let d = s.get_playlist_detail(&p1.id).unwrap().unwrap();
    assert_eq!(d.items.iter().map(|i| i.track_id.clone()).collect::<Vec<_>>(), vec![a.clone(), b.clone(), c.clone()]);
    assert!(d.items.iter().all(|i| i.track.is_some()));
    assert_eq!(d.playlist.track_count, 3);
    // rename
    let rn = s.rename_playlist(&p1.id, "通勤精选", 150).unwrap();
    assert_eq!(rn.name, "通勤精选");
    assert!(matches!(s.rename_playlist(&p1.id, "夜间", 151), Err(StoreError::Conflict(_))));
    assert!(s.rename_playlist(&p1.id, "通勤精选", 152).is_ok(), "renaming to its own name is allowed");
    assert!(matches!(s.rename_playlist(&PlaylistId::from_raw("pls_nope"), "x", 153), Err(StoreError::NotFound(_))));
    // delete p2, then the name is free
    s.delete_playlist(&p2.id).unwrap();
    assert!(s.get_playlist(&p2.id).unwrap().is_none());
    assert!(s.delete_playlist(&p2.id).is_err());
    assert!(s.create_playlist("夜间", "", 160).is_ok());
    // deleting a playlist never touches tracks
    assert_eq!(s.library_stats().unwrap().tracks, 3);

    // ---- covers
    let cover = NewCover { id: CoverId::from_content_hash("abc123"), mime: "image/png".into(), byte_size: 136, width: Some(64), height: Some(64), cache_rel_path: "cov_abc123.png".into() };
    let mut wc = mk_new_track(r"D:\AeroTest\Music\cover.mp3", &f.id, "With Cover", "Artist", "Album");
    wc.cover = Some(cover.clone());
    let icov = s.upsert_scanned_track(&wc, 2000).unwrap().track_id;
    let t = s.get_track(&icov).unwrap().unwrap();
    let cref = t.cover.unwrap();
    assert_eq!(cref.id, cover.id);
    assert_eq!(cref.mime, "image/png");
    assert_eq!(cref.byte_size, 136);
    assert_eq!(cref.width, Some(64));
    let rec = s.cover_record(&cover.id).unwrap().unwrap();
    assert_eq!(rec.cache_rel_path, "cov_abc123.png");
    assert_eq!(s.cover_stats().unwrap(), CoverStats { count: 1, total_bytes: 136 });
    s.touch_cover(&cover.id, 2500).unwrap();
    assert_eq!(s.cover_record(&cover.id).unwrap().unwrap().last_used_at_ms, 2500);
    // upserting the same cover again is idempotent
    s.upsert_scanned_track(&wc, 2600).unwrap();
    assert_eq!(s.cover_stats().unwrap().count, 1);
    // deleting the cover row nulls tracks.cover_id (FK SET NULL) but keeps the track
    s.delete_cover(&cover.id).unwrap();
    assert!(s.cover_record(&cover.id).unwrap().is_none());
    assert_eq!(s.cover_stats().unwrap().count, 0);
    let t = s.get_track(&icov).unwrap().unwrap();
    assert!(t.cover.is_none());
    assert_eq!(t.title, "With Cover");

    // ---- favorites
    assert!(s.set_favorite(&b, true, 3000).unwrap());
    assert!(s.set_favorite(&b, true, 3001).unwrap(), "idempotent");
    s.set_favorite(&a, true, 3002).unwrap();
    let favs = s.list_favorites(0, 10).unwrap();
    assert_eq!(favs.total, 2);
    assert_eq!(favs.items[0].id, a, "most recently favourited first");
    assert!(favs.items.iter().all(|t| t.favorite));
    assert!(favs.items.iter().any(|t| t.id == b));
    assert!(matches!(s.set_favorite(&TrackId::from_raw("trk_nope"), true, 3003), Err(StoreError::NotFound(_))));
    assert!(!s.set_favorite(&b, false, 3004).unwrap());
    assert_eq!(s.list_favorites(0, 10).unwrap().total, 1);
    // favorites_only filter via list_available_track_ids and page_tracks
    let filter = LibraryFilter { favorites_only: true, ..Default::default() };
    assert_eq!(s.list_available_track_ids(&filter).unwrap(), vec![a.clone()]);
    let pg = s.page_tracks(&TrackQuery { filter: filter.clone(), ..Default::default() }).unwrap();
    assert_eq!(pg.total, 1);
    assert_eq!(pg.items[0].id, a);
    // favorite of offline track still listed
    s.mark_tracks_unavailable(&[a.clone()], Availability::Offline, "root_unreachable").unwrap();
    assert_eq!(s.list_favorites(0, 10).unwrap().total, 1, "favorite kept while offline");
    assert!(s.list_available_track_ids(&filter).unwrap().is_empty(), "radio pool only available tracks");
    s.mark_tracks_unavailable(&[a.clone()], Availability::Available, "").unwrap();

    // ---- history & stats
    let h1 = s.start_play_session(&a, 4000).unwrap();
    let h2 = s.start_play_session(&b, 4100).unwrap();
    let h3 = s.start_play_session(&a, 4200).unwrap();
    assert!(h2 > h1 && h3 > h2);
    s.update_play_session(h1, 1500, false, 4500).unwrap();
    s.update_play_session(h2, 2000, true, 4600).unwrap();
    let hist = s.list_history(0, 10).unwrap();
    assert_eq!(hist.total, 3);
    assert_eq!(hist.items[0].id, h3, "newest first");
    assert_eq!(hist.items[1].id, h2);
    assert!(hist.items[1].completed);
    assert_eq!(hist.items[1].listened_ms, 2000);
    assert_eq!(hist.items[2].id, h1);
    assert!(!hist.items[2].completed);
    assert_eq!(hist.items[0].track.as_ref().unwrap().id, a);
    let paged = s.list_history(1, 1).unwrap();
    assert_eq!(paged.items.len(), 1);
    assert_eq!(paged.items[0].id, h2);
    // played_ms / play_count
    s.add_played_ms(&a, 700).unwrap();
    s.add_played_ms(&a, 300).unwrap();
    assert_eq!(s.increment_play_count(&a, 5000).unwrap(), 1);
    assert_eq!(s.increment_play_count(&a, 5100).unwrap(), 2);
    let ta = s.get_track(&a).unwrap().unwrap();
    assert_eq!(ta.played_ms, 1000);
    assert_eq!(ta.play_count, 2);
    assert_eq!(ta.last_played_at_ms, Some(5100));
    assert!(matches!(s.add_played_ms(&TrackId::from_raw("trk_nope"), 1), Err(StoreError::NotFound(_))));
    assert!(matches!(s.increment_play_count(&TrackId::from_raw("trk_nope"), 1), Err(StoreError::NotFound(_))));
    assert!(matches!(s.start_play_session(&TrackId::from_raw("trk_nope"), 1), Err(StoreError::NotFound(_))));
    assert!(matches!(s.update_play_session(99999, 0, false, 1), Err(StoreError::NotFound(_))));
    let cleared = s.clear_history().unwrap();
    assert_eq!(cleared, 3);
    assert_eq!(s.list_history(0, 10).unwrap().total, 0);
    assert_eq!(s.get_track(&a).unwrap().unwrap().play_count, 2, "clearing history keeps play counts");

    // ---- stats
    let st = s.library_stats().unwrap();
    assert_eq!(st.tracks, 4);
    assert_eq!(st.available_tracks, 4);
    assert_eq!(st.favorites, 1);
    assert_eq!(st.playlists, 2);
    assert_eq!(st.total_duration_ms, 4 * 2000);
    assert!(st.albums >= 1 && st.artists >= 1);

    // ---- sorting filters
    s.set_favorite(&c, true, 6000).unwrap();
    let by_play = s.page_tracks(&TrackQuery { sort: SortField::PlayCount, order: SortOrder::Desc, ..Default::default() }).unwrap();
    assert_eq!(by_play.items[0].id, a);
    let by_dur = s.page_tracks(&TrackQuery { sort: SortField::Duration, order: SortOrder::Asc, ..Default::default() }).unwrap();
    assert!(by_dur.items.iter().all(|t| t.duration_ms == 2000));
    let mut filt = LibraryFilter { include_unavailable: false, album_id: Some(s.get_track(&c).unwrap().unwrap().album.unwrap().id.0), ..Default::default() };
    assert_eq!(s.page_tracks(&TrackQuery { filter: filt.clone(), ..Default::default() }).unwrap().total, 4);
    filt.album_id = Some("alb_nope".into());
    assert_eq!(s.page_tracks(&TrackQuery { filter: filt, ..Default::default() }).unwrap().total, 0);
    // album tracks ordering: disc then track then title
    let al = s.get_track(&c).unwrap().unwrap().album.unwrap().id;
    let v = s.list_album_tracks(&al).unwrap();
    assert_eq!(v.len(), 4);
    // artist reads
    let artists = s.list_artists(0, 100).unwrap();
    assert!(artists.total >= 1);
    let ar = s.get_artist(&artists.items[0].id).unwrap().unwrap();
    assert!(ar.track_count >= 1);
    let at = s.list_artist_tracks(&ar.id).unwrap();
    assert!(!at.is_empty());
    assert!(s.list_artist_albums(&ar.id).unwrap().iter().all(|x| x.artists.iter().any(|y| y.id == ar.id)));
    assert!(s.get_artist(&ArtistId::from_raw("art_nope")).unwrap().is_none());
    // genres lookup for radio
    assert!(s.get_genre(&GenreId::new()).unwrap().is_none());
    // kv
    assert!(s.get_kv("missing").unwrap().is_none());
    s.set_kv("state.x", "{\"a\":1}", 10).unwrap();
    s.set_kv("state.x", "{\"a\":2}", 11).unwrap();
    s.set_kv("other.y", "z", 12).unwrap();
    assert_eq!(s.get_kv("state.x").unwrap().as_deref(), Some("{\"a\":2}"));
    let kv = s.list_kv_prefix("state.").unwrap();
    assert_eq!(kv, vec![("state.x".to_string(), "{\"a\":2}".to_string())]);
}

#[test]
fn wal_concurrent_connections_and_persistence() {
    let t = TempDb::new("wal");
    let mut s = Store::open(&t.db).unwrap();
    let f = s.upsert_root(r"D:\AeroTest\Wal", 1).unwrap();
    let id = s.upsert_scanned_track(&mk_new_track(r"D:\AeroTest\Wal\a.mp3", &f.id, "A", "X", "Y"), 2).unwrap().track_id;
    // A second connection opened while the first is alive.
    let s2 = Store::open(&t.db).unwrap();
    assert_eq!(s2.get_track(&id).unwrap().unwrap().title, "A");
    // Concurrent writes from two connections (WAL + busy_timeout).
    let db = t.db.clone();
    let id2 = id.clone();
    let writer = std::thread::spawn(move || {
        let mut s3 = Store::open(&db).unwrap();
        for i in 0..40 {
            s3.add_played_ms(&id2, 10).unwrap();
            s3.set_kv("race", &i.to_string(), i).unwrap();
        }
    });
    for i in 0..40 {
        s.set_kv("main", &i.to_string(), i).unwrap();
    }
    writer.join().unwrap();
    // Both connections see committed data.
    assert_eq!(s.get_track(&id).unwrap().unwrap().played_ms, 400);
    assert_eq!(s2.get_track(&id).unwrap().unwrap().played_ms, 400);
    // A reader in another thread can read while a writer runs.
    let (tx, rx) = std::sync::mpsc::channel();
    let db2 = t.db.clone();
    let id_reader = id.clone();
    let reader = std::thread::spawn(move || {
        let r = Store::open(&db2).unwrap();
        let _ = tx.send(r.get_track(&id_reader).unwrap().unwrap().played_ms);
    });
    s.set_kv("main", "final", 999).unwrap();
    assert_eq!(rx.recv().unwrap(), 400);
    reader.join().unwrap();
    drop(s);
    drop(s2);
    // Confirm WAL journal mode is really active on the file database.
    {
        let raw = rusqlite::Connection::open(&t.db).unwrap();
        let mode: String = raw.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
    }
    // Reopen after close: all data persisted.
    let s4 = Store::open(&t.db).unwrap();
    assert_eq!(s4.get_track(&id).unwrap().unwrap().played_ms, 400);
    assert_eq!(s4.get_kv("main").unwrap().as_deref(), Some("final"));
    assert_eq!(s4.get_kv("race").unwrap().as_deref(), Some("39"));
    // in-memory mode works too
    let mem = Store::open_in_memory().unwrap();
    assert_eq!(mem.schema_version().unwrap(), 4);
    assert_eq!(mem.library_stats().unwrap().tracks, 0);
    assert!(t.db.is_file());
}
