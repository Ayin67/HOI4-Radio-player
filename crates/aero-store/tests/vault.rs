//! Round-3 vault drills: real temp-dir SQLite backups, restores, migration
//! rollback, corruption recovery and export/import portability.

use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use aero_core::*;
use aero_store::*;
use serde_json::{json, Value};

const EXPORT_NOW: i64 = 7_000_000_000;

struct Fixture {
    tracks: Vec<TrackId>,
    library: FolderId,
}

fn mk_track(path: &str, folder: &FolderId, title: &str, artist: &str, album: &str, duration_ms: u64) -> NewTrack {
    let format = Path::new(path).extension().and_then(|s| s.to_str()).unwrap_or("mp3").to_ascii_lowercase();
    NewTrack {
        title: title.to_string(),
        artists: vec![artist.to_string()],
        album: Some(album.to_string()),
        album_artist: Some(artist.to_string()),
        genres: vec!["Electronic".to_string()],
        track_no: Some(1),
        disc_no: Some(1),
        year: Some(2026),
        duration_ms,
        bitrate_kbps: Some(320),
        sample_rate_hz: Some(44100),
        channels: Some(2),
        format,
        file_path: path.to_string(),
        folder_id: folder.clone(),
        file_size: 100_000,
        mtime_ns: 123_456_789,
        cover: None,
        lyrics: None,
        tag_encoding: Some("utf-8".to_string()),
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

fn seed_scanned_library(store: &mut Store, base_ms: i64) -> Fixture {
    let root = store.upsert_root(r"D:\AeroVault\Music", base_ms).unwrap();
    let a = store
        .upsert_scanned_track(
            &mk_track(r"D:\AeroVault\Music\Alpha.mp3", &root.id, "星尘漫游", "林深", "轨道之外", 240_000),
            base_ms + 10,
        )
        .unwrap()
        .track_id;
    let b = store
        .upsert_scanned_track(
            &mk_track(r"D:\AeroVault\Music\Beta.flac", &root.id, "Beta Song", "Aero Lab", "Second Light", 180_000),
            base_ms + 20,
        )
        .unwrap()
        .track_id;
    let c = store
        .upsert_scanned_track(
            &mk_track(r"D:\AeroVault\Music\Gamma.mp3", &root.id, "Gamma Ray", "林深", "轨道之外", 200_000),
            base_ms + 30,
        )
        .unwrap()
        .track_id;
    Fixture { tracks: vec![a, b, c], library: root.id }
}

/// Populate every portable data category plus non-portable cache/secret KV rows.
fn populate_rich(store: &mut Store, base_ms: i64) -> Fixture {
    let fx = seed_scanned_library(store, base_ms);
    let a = fx.tracks[0].clone();
    let b = fx.tracks[1].clone();
    let c = fx.tracks[2].clone();

    // Track counters.
    store.add_played_ms(&a, 72_000).unwrap();
    store.increment_play_count(&a, 1100).unwrap();
    store.increment_play_count(&a, 1200).unwrap();
    store.add_played_ms(&b, 12_345).unwrap();
    store.increment_play_count(&b, 1500).unwrap();

    // Favorites.
    store.set_favorite(&a, true, 3000).unwrap();
    store.set_favorite(&c, true, 4000).unwrap();

    // Playlists with ordered items (including a duplicate track position).
    let p1 = store.create_playlist("夜行公路", "night drive", 6000).unwrap();
    store.add_playlist_tracks(&p1.id, &[a.clone(), b.clone()], None, 6001).unwrap();
    store.add_playlist_tracks(&p1.id, &[a.clone()], None, 6002).unwrap();
    let p2 = store.create_playlist("专注", "focus", 6100).unwrap();
    store.add_playlist_tracks(&p2.id, &[c.clone(), b.clone()], None, 6101).unwrap();

    // Histories (different order from ids so export ordering is exercised).
    let h1 = store.start_play_session(&b, 2000).unwrap();
    store.update_play_session(h1, 45_000, false, 50_000).unwrap();
    let h2 = store.start_play_session(&a, 5000).unwrap();
    store.update_play_session(h2, 90_000, true, 100_000).unwrap();
    let h3 = store.start_play_session(&a, 7000).unwrap();
    store.update_play_session(h3, 0, false, 7000).unwrap();

    // Smart playlists, saved searches and search history.
    store
        .create_smart_playlist(
            "Long Songs",
            "duration above three minutes",
            &json!({"match":"all","conditions":[{"field":"durationMs","op":"gt","value":180000}]}),
            7000,
        )
        .unwrap();
    store
        .save_search(None, "星际", "星尘", Some(&json!({"favoritesOnly":true,"sort":"duration"})), 8000)
        .unwrap();
    store.record_search("星尘", 2, 9000, 20).unwrap();
    store.record_search("Beta", 1, 9100, 20).unwrap();

    // Tag-edit undo log (raw before/after payloads preserved).
    store
        .record_tag_edit("undo_1", "edit_1", 10_000, 2, "retag title", "{\"title\":\"old\"}", "{\"title\":\"星尘漫游\"}")
        .unwrap();
    store
        .record_tag_edit("undo_2", "edit_2", 10_500, 1, "retag year", "{\"year\":2025}", "{\"year\":2026}")
        .unwrap();
    store.mark_tag_edit_undone("undo_2", 10_600).unwrap();

    // Settings/preferences and state snapshots.
    for (key, value, ts) in [
        ("state.settings", r#"{"theme":"dark","closeToTray":true,"language":"zh-CN"}"#, 11_000),
        ("state.view", r#"{"mode":"library","zoom":1.0}"#, 11_001),
        ("state.equalizer", r#"{"enabled":true,"bypassed":false,"preampDb":-1.5,"gainsDb":[1.0,0.0]}"#, 11_002),
        ("state.replayGain", r#"{"enabled":true,"mode":"track","preampDb":0.0}"#, 11_003),
        ("state.transition", r#"{"crossfadeMs":3500,"gapless":true}"#, 11_004),
        ("state.personalization", r#"{"lastFmEnabled":false,"discovery":0.5}"#, 11_005),
        ("state.queue", r#"{"currentIndex":0,"repeat":"off"}"#, 11_006),
        ("state.radio.custom", r#"{"seed":"night"}"#, 11_007),
    ] {
        store.set_kv(key, value, ts).unwrap();
    }
    // Must never appear in a portable export.
    store.set_kv("artwork.game.trk_1", r#"C:\Users\Aero\AppData\Roaming\aero\game-art\trk_1.png"#, 11_008).unwrap();
    store.set_kv("auth.apiToken", "super-secret-token-value", 11_009).unwrap();
    store.set_kv("cache.coverIndex", "C:\\Users\\Aero\\AppData\\Roaming\\aero\\covers", 11_010).unwrap();
    fx
}

fn normalized_export(bundle: &Value, exported_at_ms: i64) -> Value {
    let mut v = bundle.clone();
    v["exportedAtMs"] = json!(exported_at_ms);
    // Local track ids are install-specific.  The tracks table is pointer
    // metadata, so normalize that one diagnostic field to the stable external
    // key; every user-facing collection already references trackKey only.
    for t in v["data"]["tracks"].as_array_mut().expect("tracks array") {
        let key = t["trackKey"].as_str().expect("trackKey").to_string();
        t["trackId"] = json!(key);
    }
    v
}

fn backup_path(backups: &Path, info: &BackupInfo) -> PathBuf {
    backups.join(&info.file_name)
}

fn sha256_file_for_test(path: &Path) -> String {
    use std::process::Command;
    let out = Command::new("certutil").args(["-hashfile", path.to_str().unwrap(), "SHA256"]).output();
    if let Ok(out) = out {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            let joined: String = text.lines().filter(|l| l.len() == 64 && l.chars().all(|c| c.is_ascii_hexdigit())).collect();
            if joined.len() == 64 {
                return joined.to_ascii_lowercase();
            }
        }
    }
    String::new()
}

// ===========================================================================
// Integrity / checkpoint / vacuum helpers
// ===========================================================================

#[test]
fn integrity_helpers_and_vacuum_copy_are_consistent() {
    let td = tempfile::tempdir().unwrap();
    let db = td.path().join("aero.sqlite");
    let copy = td.path().join("vacuum-copy.sqlite");
    let mut s = Store::open(&db).unwrap();
    populate_rich(&mut s, 1000);
    let report = s.integrity_check().unwrap();
    assert!(report.ok, "fresh rich store must pass integrity: {report:?}");
    assert_eq!(report.integrity_check, vec!["ok"]);
    assert_eq!(report.quick_check, vec!["ok"]);
    assert!(report.foreign_key_violations.is_empty());
    assert_eq!(report.schema_version, LATEST_SCHEMA_VERSION);
    assert!(report.page_size >= 512 && report.page_count > 0);
    assert!(report.file_size_bytes > 0);
    assert_eq!(report.journal_mode.to_ascii_lowercase(), "wal");

    let checkpoint = s.checkpoint().unwrap();
    assert!(!checkpoint.busy);
    s.vacuum_into(&copy).unwrap();
    assert!(copy.is_file());
    assert!(matches!(s.vacuum_into(&copy), Err(StoreError::Invalid(_))));
    let copied = Store::open(&copy).unwrap();
    assert!(copied.integrity_check().unwrap().ok);
    assert_eq!(copied.export_bundle(EXPORT_NOW).unwrap()["data"], s.export_bundle(EXPORT_NOW).unwrap()["data"]);
}

// ===========================================================================
// Migration safety
// ===========================================================================

#[test]
fn fresh_and_idempotent_opens_never_create_backups() {
    let td = tempfile::tempdir().unwrap();
    let data_dir = td.path().join("data");
    let db = data_dir.join("aero.sqlite");
    let backups = data_dir.join("backups");
    let first = Store::open(&db).unwrap();
    assert_eq!(first.schema_version().unwrap(), LATEST_SCHEMA_VERSION);
    assert!(!backups.exists(), "creating a fresh schema must not create a backups directory");
    assert!(Store::list_backups(&backups).unwrap().is_empty());
    drop(first);
    let second = Store::open(&db).unwrap();
    assert_eq!(second.schema_version().unwrap(), LATEST_SCHEMA_VERSION);
    assert!(Store::list_backups(&backups).unwrap().is_empty());
    assert!(!backups.exists(), "idempotent open must not take a pointless snapshot");
    // An in-memory store never touches the filesystem backup path either.
    let mem = Store::open_in_memory().unwrap();
    assert_eq!(mem.schema_version().unwrap(), LATEST_SCHEMA_VERSION);
    assert!(!backups.exists());
}

#[test]
fn pre_migration_v3_to_v4_auto_backup_preserves_every_row() {
    let td = tempfile::tempdir().unwrap();
    let db = td.path().join("aero.sqlite");
    let backups = td.path().join("backups");
    assert_eq!(LATEST_SCHEMA_VERSION, 4);

    let before_export;
    {
        // Genuine v3 database created by the v3 migration chain only.
        let mut old = Store::open_at_version(&db, 3).unwrap();
        assert_eq!(old.schema_version().unwrap(), 3);
        populate_rich(&mut old, 1000);
        before_export = old.export_bundle(EXPORT_NOW).unwrap();
        assert_eq!(before_export["data"]["tracks"].as_array().unwrap().len(), 3);
    }
    assert!(Store::list_backups(&backups).unwrap().is_empty(), "no backups before first upgrade");

    let upgraded = Store::open(&db).unwrap();
    assert_eq!(upgraded.schema_version().unwrap(), LATEST_SCHEMA_VERSION);
    assert!(upgraded.integrity_check().unwrap().ok);
    assert_eq!(
        upgraded.export_bundle(EXPORT_NOW).unwrap(),
        before_export,
        "v3→v4 additive migration preserves all user data byte-for-byte in export"
    );

    let listed = Store::list_backups(&backups).unwrap();
    assert_eq!(listed.len(), 1, "exactly one automatic pre-migration backup");
    let info = &listed[0];
    assert_eq!(info.kind, BackupKind::PreMigration);
    assert_eq!(info.schema_version, 3);
    assert_eq!(info.from_version, Some(3));
    assert_eq!(info.to_version, Some(4));
    assert!(info.id.starts_with("pre-migration-v3-to-v4-"), "unexpected id {}", info.id);
    assert_eq!(info.file_name, format!("{}.sqlite", info.id));
    assert_eq!(info.byte_size, fs::metadata(backup_path(&backups, info)).unwrap().len());
    assert_eq!(info.sha256.len(), 64);
    assert!(info.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
    // Cross-check checksum with an independent implementation when available.
    let external = sha256_file_for_test(&backup_path(&backups, info));
    if !external.is_empty() {
        assert_eq!(info.sha256, external);
    }

    // The backup is a real, readable v3 database with old rows and no v4 table.
    {
        let raw = rusqlite::Connection::open(backup_path(&backups, info)).unwrap();
        let uv: i64 = raw.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(uv, 3);
        let track_count: i64 = raw.query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0)).unwrap();
        assert_eq!(track_count, 3);
        let backup_log: i64 = raw
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE name='backup_log'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(backup_log, 0, "snapshot was taken before v4 DDL");
        let title: String = raw.query_row("SELECT title FROM tracks WHERE title='星尘漫游'", [], |r| r.get(0)).unwrap();
        assert_eq!(title, "星尘漫游");
    }
    // Live v4 database has the audit row and real table.
    let log_count: i64 = {
        let raw = rusqlite::Connection::open(&db).unwrap();
        raw.query_row("SELECT COUNT(*) FROM backup_log WHERE id=?1", [&info.id], |r| r.get(0)).unwrap()
    };
    assert_eq!(log_count, 1);

    drop(upgraded);
    let reopened = Store::open(&db).unwrap();
    assert_eq!(reopened.schema_version().unwrap(), 4);
    assert_eq!(Store::list_backups(&backups).unwrap().len(), 1, "idempotent open must not take another backup");
    assert_eq!(reopened.export_bundle(EXPORT_NOW).unwrap(), before_export);
}

#[test]
fn failed_upgrade_automatically_restores_original_v1_and_keeps_backup() {
    let td = tempfile::tempdir().unwrap();
    let db = td.path().join("legacy.sqlite");
    let backups = td.path().join("backups");
    {
        let raw = rusqlite::Connection::open(&db).unwrap();
        let m1 = builtin_migrations().into_iter().find(|m| m.version == 1).unwrap();
        raw.execute_batch(&m1.sql).unwrap();
        raw.execute_batch(
            "INSERT INTO folders(id,path,path_norm,is_root,authorized,status,added_at_ms,last_scan_at_ms)
               VALUES('fld_legacy','D:\\AeroVault\\Legacy','d:\\aerovault\\legacy',1,1,'online',10,20);
             INSERT INTO artists(id,name,name_norm) VALUES('art_legacy','老歌手','老歌手');
             INSERT INTO albums(id,name,name_norm,album_artist,album_artist_norm,year) VALUES('alb_legacy','旧专辑','旧专辑','老歌手','老歌手',1999);
             INSERT INTO tracks(id,title,album_id,album_artist,track_no,disc_no,year,duration_ms,bitrate_kbps,sample_rate_hz,channels,format,file_path,folder_id,file_size,mtime_ns,availability,play_count,played_ms,date_added_ms,last_played_at_ms,source_id,tag_encoding)
               VALUES('trk_legacy','旧数据保留','alb_legacy','老歌手',3,2,1999,240000,320,44100,2,'mp3','D:\\AeroVault\\Legacy\\a.mp3','fld_legacy',12345,999,'available',1,4321,25,30,'src_local','gb18030');
             INSERT INTO track_artists(track_id,artist_id,role,position) VALUES('trk_legacy','art_legacy','artist',0);
             INSERT INTO favorites(track_id,created_at_ms) VALUES('trk_legacy',40);
             INSERT INTO playlists(id,name,name_norm,description,created_at_ms,updated_at_ms,builtin) VALUES('pls_legacy','迁移歌单','迁移歌单','v1 data',50,60,0);
             INSERT INTO playlist_items(playlist_id,position,track_id,added_at_ms) VALUES('pls_legacy',0,'trk_legacy',60);
             INSERT INTO play_history(track_id,started_at_ms,ended_at_ms,listened_ms,completed) VALUES('trk_legacy',70,80,1500,1);
             INSERT INTO app_kv(\"key\",\"value\",updated_at_ms) VALUES('state.settings','{\"theme\":\"dark\"}',90);
             CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at_ms INTEGER NOT NULL);
             INSERT INTO schema_migrations(version,name,applied_at_ms) VALUES(1,'0001_initial',10);
             PRAGMA user_version = 1;",
        )
        .unwrap();
    }
    let mut s = Store::open_at_version(&db, 1).unwrap();
    assert_eq!(s.schema_version().unwrap(), 1);
    assert!(Store::list_backups(&backups).unwrap().is_empty());

    // v2 and v3 will commit, then the injected v4 step fails halfway through its SQL.
    let broken = [Migration::new(
        4,
        "0004_round3_injected_failure",
        "CREATE TABLE injected_partial (id INTEGER); INSERT INTO no_such_table VALUES (1);",
    )];
    let err = s.migrate_to_with(4, &broken).unwrap_err();
    let message = err.to_string();
    assert!(matches!(err, StoreError::Migration(_)), "expected Migration error, got {err:?}");
    assert!(message.contains("automatic rollback restored original schema v1"), "{message}");

    // Original schema and every row are back; earlier committed v2/v3 DDL is gone.
    assert_eq!(s.schema_version().unwrap(), 1, "baseline version restored after partial upgrade");
    assert!(s.integrity_check().unwrap().ok);
    let tr = s.get_track(&TrackId::from_raw("trk_legacy")).unwrap().unwrap();
    assert_eq!(tr.title, "旧数据保留");
    assert_eq!(tr.played_ms, 4321);
    assert!(tr.favorite);
    assert_eq!(s.list_playlists().unwrap().len(), 1);
    assert_eq!(s.list_history(0, 10).unwrap().items[0].listened_ms, 1500);
    assert_eq!(s.get_kv("state.settings").unwrap().as_deref(), Some("{\"theme\":\"dark\"}"));
    {
        let raw = rusqlite::Connection::open(&db).unwrap();
        let has_pinyin: i64 = raw
            .query_row("SELECT COUNT(*) FROM pragma_table_info('tracks') WHERE name='title_pinyin'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(has_pinyin, 0, "v2 column must not survive in-place rollback");
        let has_smart: i64 = raw
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE name='smart_playlists'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(has_smart, 0, "v3 table must not survive in-place rollback");
        let has_injected: i64 = raw
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE name='injected_partial'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(has_injected, 0);
    }

    let listed = Store::list_backups(&backups).unwrap();
    assert_eq!(listed.len(), 1);
    let info = &listed[0];
    assert_eq!(info.kind, BackupKind::PreMigration);
    assert_eq!(info.schema_version, 1);
    assert_eq!((info.from_version, info.to_version), (Some(1), Some(4)));
    assert!(info.id.starts_with("pre-migration-v1-to-v4-"));
    let backup_conn = rusqlite::Connection::open(backup_path(&backups, info)).unwrap();
    let uv: i64 = backup_conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(uv, 1);
    let title: String = backup_conn.query_row("SELECT title FROM tracks WHERE id='trk_legacy'", [], |r| r.get(0)).unwrap();
    assert_eq!(title, "旧数据保留");

    // The restored connection remains usable for a real retry.
    s.migrate_to(4).unwrap();
    assert_eq!(s.schema_version().unwrap(), 4);
    assert_eq!(s.get_track(&TrackId::from_raw("trk_legacy")).unwrap().unwrap().played_ms, 4321);
    let pls = s.list_playlists().unwrap();
    assert_eq!(pls.len(), 1);
    assert_eq!(s.get_playlist_detail(&pls[0].id).unwrap().unwrap().items[0].track_id.as_str(), "trk_legacy");
    assert_eq!(Store::list_backups(&backups).unwrap().len(), 2, "retry keeps failed-attempt backup + new backup");
    drop(s);
    let reopened = Store::open(&db).unwrap();
    assert_eq!(reopened.schema_version().unwrap(), 4);
    assert_eq!(reopened.get_track(&TrackId::from_raw("trk_legacy")).unwrap().unwrap().title, "旧数据保留");
}

// ===========================================================================
// Backup / restore / recovery
// ===========================================================================

#[test]
fn backup_mutate_restore_is_exact_and_safety_backup_is_listed() {
    let td = tempfile::tempdir().unwrap();
    let db = td.path().join("aero.sqlite");
    let backups = td.path().join("backups");
    let mut s = Store::open(&db).unwrap();
    let fx = populate_rich(&mut s, 1000);
    let before = s.export_bundle(EXPORT_NOW).unwrap();
    let info = s.create_backup(&backups, "before-mutate", 20_000).unwrap();
    assert_eq!(info.kind, BackupKind::Manual);
    assert_eq!(info.label.as_deref(), Some("before-mutate"));
    assert!(info.id.starts_with("manual-before-mutate-20000-"));
    assert_eq!(info.schema_version, 4);
    assert_eq!(info.sha256.len(), 64);
    assert_eq!(info.byte_size, fs::metadata(backup_path(&backups, &info)).unwrap().len());
    assert_eq!(Store::list_backups(&backups).unwrap(), vec![info.clone()]);
    let external = sha256_file_for_test(&backup_path(&backups, &info));
    if !external.is_empty() {
        assert_eq!(info.sha256, external);
    }

    // Mutate nearly everything while the WAL is live.
    let a = fx.tracks[0].clone();
    let pls = s.list_playlists().unwrap();
    s.delete_playlist(&pls[0].id).unwrap();
    s.clear_history().unwrap();
    s.set_favorite(&a, false, 21_000).unwrap();
    s.add_played_ms(&a, 999).unwrap();
    s.set_kv("state.settings", r#"{"theme":"light"}"#, 21_001).unwrap();
    s.delete_smart_playlist(&s.list_smart_playlists().unwrap()[0].id).unwrap();
    s.upsert_scanned_track(
        &mk_track(r"D:\AeroVault\Music\Delta.ogg", &fx.library, "Delta", "New", "After Backup", 123_000),
        21_002,
    )
    .unwrap();
    let after_mutation = s.export_bundle(EXPORT_NOW).unwrap();
    assert_ne!(before, after_mutation);
    drop(s);

    let report = Store::restore_backup(&db, &backups, &info.id).unwrap();
    assert_eq!(report.backup_id, info.id);
    assert_eq!(report.sha256, info.sha256);
    assert_eq!(report.byte_size, info.byte_size);
    assert_eq!(report.schema_version, 4);
    assert!(report.integrity.ok);
    let safety = report.safety_backup.as_ref().expect("pre-restore safety copy");
    assert_eq!(safety.kind, BackupKind::PreRestore);
    assert!(safety.id.starts_with("pre-restore-"));
    assert!(backup_path(&backups, safety).is_file());
    assert_ne!(safety.sha256, info.sha256, "safety copy captures the mutated pre-restore state");
    let listed = Store::list_backups(&backups).unwrap();
    assert_eq!(listed.len(), 2, "original backup + safety copy; neither deleted");
    assert!(listed.iter().any(|b| b.id == info.id && b.kind == BackupKind::Manual));
    assert!(listed.iter().any(|b| b.id == safety.id && b.kind == BackupKind::PreRestore));
    assert!(backup_path(&backups, &info).is_file());

    let restored = Store::open(&db).unwrap();
    assert_eq!(restored.schema_version().unwrap(), 4);
    assert!(restored.integrity_check().unwrap().ok);
    assert_eq!(restored.export_bundle(EXPORT_NOW).unwrap(), before, "backup→mutate→restore is lossless");
    assert_eq!(restored.list_history(0, 10).unwrap().total, 3);
    assert_eq!(restored.get_kv("state.settings").unwrap().as_deref(), Some(r#"{"theme":"dark","closeToTray":true,"language":"zh-CN"}"#));
    let log_rows: i64 = restored.conn_count_for_test("SELECT COUNT(*) FROM backup_log").unwrap();
    assert_eq!(log_rows, 0, "the snapshot predates its own audit row; operational log is not user data");
}

/// Tiny test-only raw query helper through a second read-only connection, keeping
/// the public Store surface free of test helpers.
trait TestConnCount {
    fn conn_count_for_test(&self, sql: &str) -> Result<i64, StoreError>;
}
impl TestConnCount for Store {
    fn conn_count_for_test(&self, sql: &str) -> Result<i64, StoreError> {
        let raw = rusqlite::Connection::open_with_flags(self.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| StoreError::Sqlite(e.to_string()))?;
        raw.query_row(sql, [], |r| r.get(0)).map_err(|e| StoreError::Sqlite(e.to_string()))
    }
}

#[test]
fn checksum_mismatch_backup_is_rejected_before_touching_live_db() {
    let td = tempfile::tempdir().unwrap();
    let db = td.path().join("aero.sqlite");
    let backups = td.path().join("backups");
    let mut s = Store::open(&db).unwrap();
    populate_rich(&mut s, 1000);
    let before = s.export_bundle(EXPORT_NOW).unwrap();
    let info = s.create_backup(&backups, "tamper-target", 20_000).unwrap();
    let path = backup_path(&backups, &info);
    // Flip one byte in the middle while preserving the exact file length.
    let mut bytes = fs::read(&path).unwrap();
    let idx = bytes.len() / 2;
    bytes[idx] ^= 0x5a;
    fs::write(&path, &bytes).unwrap();

    let err = Store::restore_backup(&db, &backups, &info.id).unwrap_err();
    assert!(matches!(err, StoreError::Invalid(_)), "unexpected error {err:?}");
    let msg = err.to_string();
    assert!(msg.contains("checksum mismatch"), "unexpected message: {msg}");
    // Live DB was not touched, and no safety backup was made for a rejected request.
    assert_eq!(s.export_bundle(EXPORT_NOW).unwrap(), before);
    assert_eq!(s.schema_version().unwrap(), 4);
    assert_eq!(Store::list_backups(&backups).unwrap().len(), 1);
    assert_eq!(fs::read(&path).unwrap(), bytes, "rejected backup is left untouched, never auto-deleted");
    // Even the explicit restore refuses; recovery skips it too.
    drop(s);
    let rec = Store::recover_from_latest_backup(&db, &backups).unwrap_err();
    assert!(rec.to_string().contains("no valid backup"), "{rec}");
    let reopened = Store::open(&db).unwrap();
    assert_eq!(reopened.export_bundle(EXPORT_NOW).unwrap(), before);
}

#[test]
fn corrupted_live_db_is_detected_and_recovers_newest_valid_backup() {
    let td = tempfile::tempdir().unwrap();
    let db = td.path().join("aero.sqlite");
    let backups = td.path().join("backups");
    let state_b;
    let backup_b;
    {
        let mut s = Store::open(&db).unwrap();
        let fx = populate_rich(&mut s, 1000);
        let backup_a = s.create_backup(&backups, "state-a", 20_000).unwrap();
        // State B differs and gets the newest backup.
        s.add_played_ms(&fx.tracks[0], 555).unwrap();
        s.set_kv("state.settings", r#"{"theme":"light","closeToTray":false,"language":"zh-CN"}"#, 30_000).unwrap();
        s.create_playlist("新歌单", "added after first backup", 30_001).unwrap();
        state_b = s.export_bundle(EXPORT_NOW).unwrap();
        backup_b = s.create_backup(&backups, "state-b", 21_000).unwrap();
        assert_ne!(backup_a.id, backup_b.id);
        assert_ne!(backup_a.sha256, backup_b.sha256);
    }

    // Simulate an on-disk primary database destroyed after the last good backup.
    let corrupt_bytes = vec![0xA5u8; 4096];
    {
        let mut file = OpenOptions::new().read(true).write(true).open(&db).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(&corrupt_bytes[..512]).unwrap();
        file.sync_all().unwrap();
    }
    let corrupt_full = fs::read(&db).unwrap();
    assert_eq!(&corrupt_full[..512], &corrupt_bytes[..512]);
    // Detection path 1: opening/configuring the damaged primary fails.
    let open_err = match Store::open(&db) {
        Ok(store) => {
            // If SQLite could open it, its own integrity check MUST flag it.
            let r = store.integrity_check().expect("if readable, check must report");
            assert!(!r.ok, "corrupted primary unexpectedly passed integrity check");
            "integrity_check returned not-ok".to_string()
        }
        Err(e) => e.to_string(),
    };
    assert!(!open_err.is_empty());

    let report = Store::recover_from_latest_backup(&db, &backups).unwrap();
    assert_eq!(report.backup_id, backup_b.id, "newest checksum-valid backup selected");
    assert_eq!(report.sha256, backup_b.sha256);
    assert_eq!(report.schema_version, 4);
    assert!(report.integrity.ok);
    let safety = report.safety_backup.as_ref().expect("damaged primary must be preserved");
    assert_eq!(safety.kind, BackupKind::PreRestore);
    let safety_bytes = fs::read(backup_path(&backups, safety)).unwrap();
    assert_eq!(safety_bytes, corrupt_full, "raw forensic copy of the corrupted primary");
    assert_eq!(Store::list_backups(&backups).unwrap().len(), 3, "no backup deleted");

    let recovered = Store::open(&db).unwrap();
    assert!(recovered.integrity_check().unwrap().ok);
    assert_eq!(recovered.export_bundle(EXPORT_NOW).unwrap(), state_b, "latest state restored exactly");
    assert_eq!(recovered.get_kv("state.settings").unwrap().as_deref(), Some(r#"{"theme":"light","closeToTray":false,"language":"zh-CN"}"#));
}

// ===========================================================================
// Portable export / import
// ===========================================================================

fn source_bundle() -> (tempfile::TempDir, Value) {
    let td = tempfile::tempdir().unwrap();
    let mut s = Store::open(&td.path().join("source.sqlite")).unwrap();
    populate_rich(&mut s, 1000);
    let bundle = s.export_bundle(EXPORT_NOW).unwrap();
    (td, bundle)
}

#[test]
fn export_import_into_fresh_scanned_library_is_normalized_lossless() {
    let (source_dir, bundle) = source_bundle();
    // Source export is read-only and repeatable.
    let source = Store::open(&source_dir.path().join("source.sqlite")).unwrap();
    assert_eq!(source.export_bundle(EXPORT_NOW).unwrap(), bundle);
    assert_eq!(source.schema_version().unwrap(), 4);

    assert_eq!(bundle["schema"], "aero-backup");
    assert_eq!(bundle["formatVersion"], 1);
    assert_eq!(bundle["exportedAtMs"], EXPORT_NOW);
    assert_eq!(bundle["appVersion"], "0.3.0");
    let data = &bundle["data"];
    assert_eq!(data["tracks"].as_array().unwrap().len(), 3);
    assert_eq!(data["playlists"].as_array().unwrap().len(), 2);
    assert_eq!(data["favorites"].as_array().unwrap().len(), 2);
    assert_eq!(data["history"].as_array().unwrap().len(), 3);
    assert_eq!(data["smartPlaylists"].as_array().unwrap().len(), 1);
    assert_eq!(data["savedSearches"].as_array().unwrap().len(), 1);
    assert_eq!(data["searchHistory"].as_array().unwrap().len(), 2);
    assert_eq!(data["tagEditLog"].as_array().unwrap().len(), 2);
    assert_eq!(data["sources"].as_array().unwrap().len(), 1);
    let kv_keys: Vec<&str> = data["settings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        kv_keys,
        vec![
            "state.equalizer",
            "state.personalization",
            "state.queue",
            "state.radio.custom",
            "state.replayGain",
            "state.settings",
            "state.transition",
            "state.view",
        ],
        "all settings/preferences exported; runtime cache + secret rows excluded"
    );
    assert_eq!(data["settings"][5]["value"], r#"{"theme":"dark","closeToTray":true,"language":"zh-CN"}"#);
    assert_eq!(data["settings"][5]["updatedAtMs"], 11_000);
    let serialized = serde_json::to_string(&bundle).unwrap();
    assert!(!serialized.contains("super-secret-token-value"));
    assert!(!serialized.contains("artwork.game"));
    assert!(!serialized.contains("auth.apiToken"));
    assert!(!serialized.contains("cache.coverIndex"));
    assert!(!serialized.contains("game-art"));
    // Collections reference only stable external track keys, never local ids.
    for p in data["playlists"].as_array().unwrap() {
        for item in p["items"].as_array().unwrap() {
            assert!(item.get("trackId").is_none());
            assert!(item["trackKey"].as_str().unwrap().starts_with("path:"));
        }
    }
    // Pointer metadata includes the original id + fingerprint, but no cover blob.
    let t0 = &data["tracks"][0];
    assert!(t0["trackId"].as_str().unwrap().starts_with("trk_"));
    assert!(t0["title"].is_string() && t0["artists"].is_array() && t0["filePath"].is_string());
    assert!(t0.get("cover").is_none() && t0.get("coverBlob").is_none());
    let original_ids: Vec<String> = data["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["trackId"].as_str().unwrap().to_string())
        .collect();

    // Fresh installation: different generated track/folder ids, same music files.
    let target_dir = tempfile::tempdir().unwrap();
    let mut fresh = Store::open(&target_dir.path().join("aero.sqlite")).unwrap();
    let fresh_fx = seed_scanned_library(&mut fresh, 9_000_000);
    let fresh_ids: Vec<String> = fresh_fx.tracks.iter().map(|t| t.0.clone()).collect();
    assert_ne!(fresh_ids, original_ids, "fresh database really has different generated track ids");
    assert_ne!(fresh.export_bundle(EXPORT_NOW).unwrap(), bundle);

    let report = fresh.import_bundle(&bundle, EXPORT_NOW + 1, ImportOptions::merge()).unwrap();
    assert_eq!(report.mode, ImportMode::Merge);
    assert!(!report.dry_run);
    assert_eq!(report.tracks_in_bundle, 3);
    assert_eq!(report.tracks_matched_by_path, 3);
    assert_eq!(report.tracks_matched_by_metadata, 0);
    assert_eq!(report.tracks_unmatched, 0);
    assert!(report.tracks_stats_updated >= 1);
    assert_eq!(report.playlists_imported, 2);
    assert_eq!(report.playlists_skipped, 0);
    assert_eq!(report.playlists_renamed, 0);
    assert_eq!(report.playlist_items_imported, 5);
    assert_eq!(report.playlist_items_unmatched, 0);
    assert_eq!(report.favorites_imported, 2);
    assert_eq!(report.history_imported, 3);
    assert_eq!(report.smart_playlists_imported, 1);
    assert_eq!(report.saved_searches_imported, 1);
    assert_eq!(report.search_history_imported, 2);
    assert_eq!(report.tag_edits_imported, 2);
    assert_eq!(report.settings_imported, 8);
    assert_eq!(report.sources_imported, 0);
    assert_eq!(report.sources_skipped, 1, "built-in src_local already exists");
    assert_eq!(report.unmatched, UnmatchedCounts::default());
    assert!(report.renames.is_empty());

    let after = fresh.export_bundle(EXPORT_NOW).unwrap();
    assert_eq!(
        normalized_export(&after, EXPORT_NOW),
        normalized_export(&bundle, EXPORT_NOW),
        "fresh export matches normalized source export after import"
    );
    // Local identity was not rewritten: fresh ids still back all imported rows.
    let fresh_id_set: std::collections::HashSet<&str> = fresh_ids.iter().map(String::as_str).collect();
    let details = fresh.get_playlist_detail(&fresh.list_playlists().unwrap()[0].id).unwrap().unwrap();
    assert!(details.items.iter().all(|it| fresh_id_set.contains(it.track_id.as_str())));
    assert!(fresh.list_favorites(0, 10).unwrap().items.iter().all(|t| fresh_id_set.contains(t.id.as_str())));
    assert!(fresh.integrity_check().unwrap().ok);
    // Original track stats and timestamps restored onto fresh local rows.
    let imported_tracks = after["data"]["tracks"].as_array().unwrap();
    let alpha = imported_tracks.iter().find(|t| t["title"] == "星尘漫游").unwrap();
    assert_eq!(alpha["playCount"], 2);
    assert_eq!(alpha["playedMs"], 72_000);
    assert_eq!(alpha["dateAddedMs"], 1010);
    assert_eq!(alpha["lastPlayedAtMs"], 7000);
}

#[test]
fn merge_is_idempotent_overwrites_settings_and_preserves_local_additions() {
    let (_source_dir, bundle) = source_bundle();
    let target_dir = tempfile::tempdir().unwrap();
    let mut target = Store::open(&target_dir.path().join("aero.sqlite")).unwrap();
    let fx = seed_scanned_library(&mut target, 9_000_000);
    let a = fx.tracks[0].clone();
    let b = fx.tracks[1].clone();

    let r1 = target.import_bundle(&bundle, EXPORT_NOW + 1, ImportOptions::merge()).unwrap();
    assert_eq!(r1.playlists_imported, 2);
    let e1 = target.export_bundle(EXPORT_NOW).unwrap();

    // Same bundle, same DB, immediately again: additions are all skipped/combined.
    let r2 = target.import_bundle(&bundle, EXPORT_NOW + 2, ImportOptions::merge()).unwrap();
    assert_eq!(r2.playlists_imported, 0);
    assert_eq!(r2.playlists_skipped, 2);
    assert_eq!(r2.playlist_items_imported, 0);
    assert_eq!(r2.favorites_imported, 0);
    assert_eq!(r2.favorites_skipped, 2);
    assert_eq!(r2.history_imported, 0);
    assert_eq!(r2.history_skipped, 3);
    assert_eq!(r2.smart_playlists_imported, 0);
    assert_eq!(r2.smart_playlists_skipped, 1);
    assert_eq!(r2.saved_searches_imported, 0);
    assert_eq!(r2.saved_searches_skipped, 1);
    assert_eq!(r2.search_history_imported, 0);
    assert_eq!(r2.search_history_skipped, 2);
    assert_eq!(r2.tag_edits_imported, 0);
    assert_eq!(r2.tag_edits_skipped, 2);
    assert_eq!(r2.tracks_stats_updated, 0);
    assert_eq!(r2.settings_imported, 8, "Merge always re-applies settings from the bundle");
    assert_eq!(r2.sources_skipped, 1);
    assert_eq!(r2.unmatched, UnmatchedCounts::default());
    let e2 = target.export_bundle(EXPORT_NOW).unwrap();
    assert_eq!(e2, e1, "second Merge is fully idempotent (no duplicate playlist/history/favorite)");

    // Now add newer local user data after the backup snapshot.
    let local_pl = target.create_playlist("Only On This Device", "keep me in merge", 20_000_000).unwrap();
    target.add_playlist_tracks(&local_pl.id, &[a.clone()], None, 20_000_001).unwrap();
    target.set_kv("state.settings", r#"{"theme":"locally-changed"}"#, 20_000_002).unwrap();
    target.add_played_ms(&a, 500).unwrap();
    target.start_play_session(&b, 20_000_100).unwrap();
    target.record_search("Local Only Query", 1, 20_000_200, 20).unwrap();

    let r3 = target.import_bundle(&bundle, EXPORT_NOW + 3, ImportOptions::merge()).unwrap();
    assert_eq!(r3.playlists_imported, 0, "existing bundle ids skipped, local playlist not duplicated");
    assert_eq!(r3.playlists_skipped, 2);
    assert_eq!(r3.favorites_imported, 0);
    assert_eq!(r3.favorites_skipped, 2);
    assert_eq!(r3.history_imported, 0);
    assert_eq!(r3.history_skipped, 3);
    assert_eq!(r3.search_history_imported, 0);
    assert_eq!(r3.search_history_skipped, 2);
    assert_eq!(r3.tracks_stats_updated, 0, "local newer counters are never rolled back by Merge");
    assert_eq!(r3.settings_imported, 8);

    assert_eq!(target.get_kv("state.settings").unwrap().as_deref(), Some(r#"{"theme":"dark","closeToTray":true,"language":"zh-CN"}"#), "settings overwritten by bundle");
    assert!(target.get_playlist(&local_pl.id).unwrap().is_some(), "local-only playlist preserved");
    assert_eq!(target.list_playlists().unwrap().len(), 3);
    assert_eq!(target.list_history(0, 20).unwrap().total, 4, "3 bundle events + 1 newer local event");
    let after = target.export_bundle(EXPORT_NOW).unwrap();
    let alpha = after["data"]["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["title"] == "星尘漫游")
        .unwrap();
    assert_eq!(alpha["playedMs"], 72_500, "local newer listened counter preserved");
    assert_eq!(alpha["playCount"], 2);
    assert!(after["data"]["searchHistory"].as_array().unwrap().iter().any(|s| s["query"] == "Local Only Query"));
    assert!(after["data"]["playlists"].as_array().unwrap().iter().any(|p| p["name"] == "Only On This Device"));
}

#[test]
fn merge_name_conflicts_are_renamed_predictably_and_remain_idempotent() {
    let (_source_dir, bundle) = source_bundle();
    let target_dir = tempfile::tempdir().unwrap();
    let mut target = Store::open(&target_dir.path().join("aero.sqlite")).unwrap();
    let fx = seed_scanned_library(&mut target, 9_000_000);
    // Occupy the same names with different local ids.
    let local_pl = target.create_playlist("夜行公路", "local original", 50_000).unwrap();
    target.add_playlist_tracks(&local_pl.id, &[fx.tracks[2].clone()], None, 50_001).unwrap();
    target.create_smart_playlist("Long Songs", "local smart", &json!({"match":"any"}), 50_002).unwrap();
    target.save_search(None, "星际", "local saved", None, 50_003).unwrap();

    let r = target.import_bundle(&bundle, EXPORT_NOW + 1, ImportOptions::merge()).unwrap();
    assert_eq!(r.playlists_imported, 2);
    assert_eq!(r.playlists_skipped, 0);
    assert_eq!(r.playlists_renamed, 1);
    assert_eq!(r.smart_playlists_imported, 1);
    assert_eq!(r.smart_playlists_renamed, 1);
    assert_eq!(r.saved_searches_imported, 1);
    assert_eq!(r.saved_searches_renamed, 1);
    assert_eq!(r.renames.len(), 3);
    let pl_rename = r.renames.iter().find(|x| x.kind == "playlist").unwrap();
    assert_eq!(pl_rename.from, "夜行公路");
    assert_eq!(pl_rename.to, "夜行公路 (imported)");
    assert_eq!(pl_rename.id, bundle["data"]["playlists"][0]["id"].as_str().unwrap());
    assert!(r.renames.iter().any(|x| x.kind == "smartPlaylist" && x.to == "Long Songs (imported)"));
    assert!(r.renames.iter().any(|x| x.kind == "savedSearch" && x.to == "星际 (imported)"));

    let pls = target.list_playlists().unwrap();
    assert_eq!(pls.len(), 3);
    let original = pls.iter().find(|p| p.id == local_pl.id).unwrap();
    assert_eq!(original.name, "夜行公路");
    assert_eq!(original.track_count, 1);
    let imported = pls.iter().find(|p| p.name == "夜行公路 (imported)").unwrap();
    assert_eq!(imported.id.0, pl_rename.id);
    assert_eq!(imported.track_count, 3);
    assert!(target.list_smart_playlists().unwrap().iter().any(|p| p.name == "Long Songs (imported)"));
    assert!(target.list_saved_searches().unwrap().iter().any(|p| p.name == "星际 (imported)"));

    // Second import: imported ids now exist, so no rename or duplicates are produced.
    let r2 = target.import_bundle(&bundle, EXPORT_NOW + 2, ImportOptions::merge()).unwrap();
    assert_eq!(r2.playlists_imported, 0);
    assert_eq!(r2.playlists_skipped, 2);
    assert_eq!(r2.playlists_renamed, 0);
    assert_eq!(r2.smart_playlists_renamed, 0);
    assert_eq!(r2.saved_searches_renamed, 0);
    assert!(r2.renames.is_empty());
    assert_eq!(target.list_playlists().unwrap().len(), 3);
    assert_eq!(target.list_smart_playlists().unwrap().len(), 2);
    assert_eq!(target.list_saved_searches().unwrap().len(), 2);
}

#[test]
fn replace_mode_is_atomic_lossless_and_idempotent() {
    let (_source_dir, bundle) = source_bundle();
    let target_dir = tempfile::tempdir().unwrap();
    let mut target = Store::open(&target_dir.path().join("aero.sqlite")).unwrap();
    let fx = seed_scanned_library(&mut target, 9_000_000);
    let local_ids: Vec<String> = fx.tracks.iter().map(|t| t.0.clone()).collect();
    let a = fx.tracks[0].clone();
    let b = fx.tracks[1].clone();
    // Existing "other library" user data that Replace must remove.
    let old_pl = target.create_playlist("Old Playlist", "must vanish", 60_000).unwrap();
    target.add_playlist_tracks(&old_pl.id, &[a.clone(), b.clone()], None, 60_001).unwrap();
    target.set_favorite(&b, true, 60_002).unwrap();
    target.start_play_session(&b, 60_003).unwrap();
    target.create_smart_playlist("Old Smart", "", &json!({"match":"any"}), 60_004).unwrap();
    target.save_search(None, "Old Saved", "old", None, 60_005).unwrap();
    target.record_search("obsolete search", 0, 60_006, 20).unwrap();
    target.record_tag_edit("undo_old", "edit_old", 60_007, 1, "old", "{}", "{}").unwrap();
    target.set_kv("state.obsolete", "remove me", 60_008).unwrap();
    target.set_kv("state.settings", r#"{"theme":"old-target"}"#, 60_009).unwrap();
    target.add_played_ms(&a, 999_999).unwrap();
    target.increment_play_count(&a, 60_010).unwrap();
    assert_ne!(target.export_bundle(EXPORT_NOW).unwrap(), bundle);

    let report = target.import_bundle(&bundle, EXPORT_NOW + 1, ImportOptions::replace()).unwrap();
    assert_eq!(report.mode, ImportMode::Replace);
    assert_eq!(report.tracks_in_bundle, 3);
    assert_eq!(report.tracks_matched_by_path, 3);
    assert_eq!(report.tracks_unmatched, 0);
    assert_eq!(report.playlists_imported, 2);
    assert_eq!(report.playlists_skipped, 0);
    assert_eq!(report.playlists_renamed, 0);
    assert_eq!(report.playlist_items_imported, 5);
    assert_eq!(report.favorites_imported, 2);
    assert_eq!(report.history_imported, 3);
    assert_eq!(report.smart_playlists_imported, 1);
    assert_eq!(report.saved_searches_imported, 1);
    assert_eq!(report.search_history_imported, 2);
    assert_eq!(report.tag_edits_imported, 2);
    assert_eq!(report.settings_imported, 8);
    assert_eq!(report.sources_imported, 1, "Replace rewrites the full exported source list");
    assert_eq!(report.unmatched, UnmatchedCounts::default());
    assert!(report.renames.is_empty());

    let after = target.export_bundle(EXPORT_NOW).unwrap();
    assert_eq!(
        normalized_export(&after, EXPORT_NOW),
        normalized_export(&bundle, EXPORT_NOW),
        "Replace reproduces bundle user data exactly"
    );
    // Local matching tracks were kept, not replaced by bundle ids.
    assert_eq!(target.list_playlists().unwrap().len(), 2);
    assert!(target.list_playlists().unwrap().iter().all(|p| p.id != old_pl.id));
    assert!(target.list_smart_playlists().unwrap().iter().all(|p| p.name != "Old Smart"));
    assert!(target.list_saved_searches().unwrap().iter().all(|p| p.name != "Old Saved"));
    assert!(target.list_history(0, 100).unwrap().items.iter().all(|h| local_ids.iter().any(|id| *id == h.track_id.0)));
    assert!(target.list_favorites(0, 10).unwrap().items.iter().all(|t| local_ids.iter().any(|id| *id == t.id.0)));
    assert_eq!(target.get_kv("state.obsolete").unwrap(), None, "old settings rows are removed");
    assert_eq!(target.get_kv("state.settings").unwrap().as_deref(), Some(r#"{"theme":"dark","closeToTray":true,"language":"zh-CN"}"#));
    assert_eq!(target.list_tag_edits(100).unwrap().len(), 2);
    let alpha = after["data"]["tracks"].as_array().unwrap().iter().find(|t| t["title"] == "星尘漫游").unwrap();
    assert_eq!(alpha["playCount"], 2, "Replace writes exact bundle counters, not max/local leftovers");
    assert_eq!(alpha["playedMs"], 72_000);
    assert!(target.integrity_check().unwrap().ok);

    // Replace again is deterministic and idempotent.
    let r2 = target.import_bundle(&bundle, EXPORT_NOW + 2, ImportOptions::replace()).unwrap();
    assert_eq!(r2.playlists_imported, 2);
    assert_eq!(r2.history_imported, 3);
    assert_eq!(target.export_bundle(EXPORT_NOW).unwrap(), after);
}

#[test]
fn import_remaps_by_path_and_metadata_fallback_and_never_fabricates_tracks() {
    let (_source_dir, bundle) = source_bundle();
    let target_dir = tempfile::tempdir().unwrap();
    let mut target = Store::open(&target_dir.path().join("aero.sqlite")).unwrap();
    let root = target.upsert_root(r"D:\AeroVault\Target", 9_000_000).unwrap();
    // Path match with different casing on Windows.
    let local_a = target
        .upsert_scanned_track(
            &mk_track(r"d:\aerovault\music\alpha.mp3", &root.id, "星尘漫游", "林深", "轨道之外", 240_000),
            9_000_010,
        )
        .unwrap()
        .track_id;
    // Metadata-only match: same title/artist/duration at a moved path.
    let local_b = target
        .upsert_scanned_track(
            &mk_track(r"D:\AeroVault\Moved\BetaMoved.flac", &root.id, "Beta Song", "Aero Lab", "Second Light", 180_000),
            9_000_020,
        )
        .unwrap()
        .track_id;
    // Gamma is deliberately absent locally.
    target.add_played_ms(&local_b, 777).unwrap();

    let report = target.import_bundle(&bundle, EXPORT_NOW + 1, ImportOptions::merge()).unwrap();
    assert_eq!(report.tracks_in_bundle, 3);
    assert_eq!(report.tracks_matched_by_path, 1);
    assert_eq!(report.tracks_matched_by_metadata, 1);
    assert_eq!(report.tracks_unmatched, 1);
    assert_eq!(report.unmatched.tracks, 1);
    assert_eq!(report.playlists_imported, 2);
    assert_eq!(report.playlist_items_imported, 4, "3 items in p1 + only Beta in p2");
    assert_eq!(report.playlist_items_unmatched, 1, "p2's Gamma item is dropped, not faked");
    assert_eq!(report.unmatched.playlist_items, 1);
    assert_eq!(report.favorites_imported, 1, "Alpha mapped; Gamma favorite unmatched");
    assert_eq!(report.favorites_unmatched, 1);
    assert_eq!(report.unmatched.favorites, 1);
    assert_eq!(report.history_imported, 3, "all history rows point at Alpha/Beta");
    assert_eq!(report.history_unmatched, 0);
    assert_eq!(report.unmatched.history, 0);

    // Only the two real local track rows exist — no placeholder was created.
    let tracks = target.all_tracks().unwrap();
    assert_eq!(tracks.len(), 2);
    assert!(tracks.iter().all(|t| t.id == local_a || t.id == local_b));
    let pls = target.list_playlists().unwrap();
    let p2 = pls.iter().find(|p| p.name == "专注").unwrap();
    let d2 = target.get_playlist_detail(&p2.id).unwrap().unwrap();
    assert_eq!(d2.items.len(), 1);
    assert_eq!(d2.items[0].track_id, local_b);
    assert_eq!(d2.items[0].position, 0, "remaining item is compacted to the first position");
    let p1 = pls.iter().find(|p| p.name == "夜行公路").unwrap();
    assert_eq!(target.get_playlist_detail(&p1.id).unwrap().unwrap().items.len(), 3);
    let favs = target.list_favorites(0, 10).unwrap();
    assert_eq!(favs.total, 1);
    assert_eq!(favs.items[0].id, local_a);
    // Beta matched by metadata keeps its local id, path, and newer local counter.
    let beta = target.get_track(&local_b).unwrap().unwrap();
    assert_eq!(beta.file_path, r"D:\AeroVault\Moved\BetaMoved.flac");
    assert_eq!(beta.played_ms, 12_345, "bundle's larger counter restored by Merge max");
    assert_eq!(beta.date_added_ms, 1020, "earlier bundle add date restored on metadata match");
}

#[test]
fn round7_own_export_with_extreme_metadata_and_history_is_accepted() {
    // Regression: the importer used to enforce small UI-sized byte limits on
    // values that the scanner/API can persist (e.g. a 16 KiB ID3 title or a
    // long pasted search query). Aero then rejected its own export. Free-text
    // fields are now bounded only by the total bundle cap (256 MiB).
    let (_source_dir, mut bundle) = source_bundle();
    let data = &mut bundle["data"];
    data["tracks"][0]["title"] = json!("长".repeat(16_384)); // > 48 KiB UTF-8
    data["tracks"][0]["artists"][0] = json!("A".repeat(2_048));
    data["tracks"][0]["album"] = json!("B".repeat(4_096));
    data["tracks"][0]["albumArtist"] = json!("C".repeat(4_096));
    data["playlists"][0]["description"] = json!("说明".repeat(30_000));
    data["savedSearches"][0]["query"] = json!("查询".repeat(30_000));
    data["searchHistory"][0]["query"] = json!("Q".repeat(2_048));
    data["tagEditLog"][0]["summary"] = json!("S".repeat(70_000));
    let target_dir = tempfile::tempdir().unwrap();
    let mut target = Store::open(&target_dir.path().join("aero.sqlite")).unwrap();
    let before = target.export_bundle(EXPORT_NOW).unwrap();
    let dry = target
        .import_bundle(&bundle, EXPORT_NOW + 1, ImportOptions::merge().dry_run())
        .expect("Aero's own export must remain importable even with extreme metadata");
    assert_eq!(dry.tracks_in_bundle, 3);
    assert_eq!(target.export_bundle(EXPORT_NOW).unwrap(), before);
    // A NUL in free text is still rejected (not a transport-safe text value).
    let mut nul = bundle.clone();
    nul["data"]["tracks"][0]["title"] = json!("bad\0title");
    assert!(target
        .import_bundle(&nul, EXPORT_NOW + 1, ImportOptions::merge().dry_run())
        .is_err());
}

#[test]
fn invalid_bundles_are_rejected_atomically_and_dry_run_rolls_back() {
    let (source_dir, valid) = source_bundle();
    let target_dir = tempfile::tempdir().unwrap();
    let mut target = Store::open(&target_dir.path().join("aero.sqlite")).unwrap();
    populate_rich(&mut target, 9_000_000);
    // Give target a distinguishable existing library state.
    target.create_playlist("Existing Local Playlist", "keep", 70_000).unwrap();
    target.set_kv("state.settings", r#"{"theme":"existing"}"#, 70_001).unwrap();
    let before = target.export_bundle(EXPORT_NOW).unwrap();

    let mut cases: Vec<(&str, Value)> = Vec::new();
    let mut v = valid.clone();
    v["schema"] = json!("not-aero");
    cases.push(("schema", v));
    let mut v = valid.clone();
    v["formatVersion"] = json!(2);
    cases.push(("formatVersion", v));
    let mut v = valid.clone();
    v["data"]["tracks"][0]["durationMs"] = json!("240000");
    cases.push(("wrong type", v));
    let mut v = valid.clone();
    v["data"]["tracks"][0]["playedMs"] = json!(-1);
    cases.push(("negative u64", v));
    let mut v = valid.clone();
    v["data"]["tracks"][0]["trackKey"] = json!(format!("path:{}", "0".repeat(64)));
    cases.push(("trackKey fingerprint mismatch", v));
    let mut v = valid.clone();
    v["data"]["playlists"][0]["items"][0]["trackKey"] = json!(format!("path:{}", "f".repeat(64)));
    cases.push(("dangling playlist reference", v));
    let mut v = valid.clone();
    v["data"]["favorites"][0]["trackKey"] = json!(format!("path:{}", "e".repeat(64)));
    cases.push(("dangling favorite reference", v));
    let mut v = valid.clone();
    v["data"]["history"][0]["id"] = json!(0);
    cases.push(("non-positive history id", v));
    let mut v = valid.clone();
    v["data"]["settings"][0]["key"] = json!("auth.apiToken");
    cases.push(("restricted secret key", v));
    let mut v = valid.clone();
    v["data"]["tracks"][0]["unknownField"] = json!(true);
    cases.push(("unknown nested field", v));
    let mut v = valid.clone();
    v["extraTopLevel"] = json!(true);
    cases.push(("unknown top-level field", v));
    let mut v = valid.clone();
    v["data"]["tracks"] = json!("not-an-array");
    cases.push(("wrong container type", v));

    for (name, bad) in &cases {
        let merge_err = target.import_bundle(bad, EXPORT_NOW + 1, ImportOptions::merge()).unwrap_err();
        assert!(matches!(merge_err, StoreError::Invalid(_)), "{name}: expected Invalid, got {merge_err:?}");
        let replace_err = target.import_bundle(bad, EXPORT_NOW + 1, ImportOptions::replace()).unwrap_err();
        assert!(matches!(replace_err, StoreError::Invalid(_)), "{name} replace: expected Invalid, got {replace_err:?}");
        assert_eq!(
            normalized_export(&target.export_bundle(EXPORT_NOW).unwrap(), EXPORT_NOW),
            normalized_export(&before, EXPORT_NOW),
            "{name}: rejected import must not change any row"
        );
    }
    // Oversized values/bundles are rejected before any writes. Since Round 7
    // the overall bundle ceiling is 256 MiB (large 200k exports must round-trip);
    // this 65 MiB settings value is caught by the tighter per-value ceiling.
    let mut huge = valid.clone();
    huge["data"]["settings"][0]["value"] = json!("x".repeat(65 * 1024 * 1024));
    let err = target.import_bundle(&huge, EXPORT_NOW + 1, ImportOptions::merge()).unwrap_err();
    assert!(matches!(err, StoreError::Invalid(_)));
    assert!(err.to_string().contains("exceeds"), "{err}");
    assert_eq!(target.export_bundle(EXPORT_NOW).unwrap(), before);

    // Valid dry runs report real counts but roll back both modes.
    let dry_merge = target.import_bundle(&valid, EXPORT_NOW + 2, ImportOptions::merge().dry_run()).unwrap();
    assert!(dry_merge.dry_run);
    assert_eq!(dry_merge.mode, ImportMode::Merge);
    assert_eq!(dry_merge.playlists_imported, 2, "would import two new playlists");
    assert_eq!(
        dry_merge.renames.len(),
        4,
        "source playlist/smart/saved ids are new here, but the independently populated target already uses both smart/saved names"
    );
    let after_dry_merge = target.export_bundle(EXPORT_NOW).unwrap();
    assert_eq!(after_dry_merge, before, "Merge dryRun wrote nothing");
    let dry_replace = target.import_bundle(&valid, EXPORT_NOW + 3, ImportOptions::replace().dry_run()).unwrap();
    assert!(dry_replace.dry_run);
    assert_eq!(dry_replace.mode, ImportMode::Replace);
    assert_eq!(dry_replace.playlists_imported, 2);
    assert_eq!(target.export_bundle(EXPORT_NOW).unwrap(), before, "Replace dryRun did not clear existing rows");
    // Source DB was never touched by any rejected/dry-run request.
    let source = Store::open(&source_dir.path().join("source.sqlite")).unwrap();
    assert_eq!(source.export_bundle(EXPORT_NOW).unwrap(), valid);
}

// ===========================================================================
// Machine-readable evidence
// ===========================================================================

fn wall_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn millis_since(start: Instant) -> f64 {
    (start.elapsed().as_secs_f64() * 1000.0 * 1000.0).round() / 1000.0
}

fn create_legacy_v1_database(db: &Path) {
    let raw = rusqlite::Connection::open(db).unwrap();
    let m1 = builtin_migrations().into_iter().find(|m| m.version == 1).unwrap();
    raw.execute_batch(&m1.sql).unwrap();
    raw.execute_batch(
        "INSERT INTO folders(id,path,path_norm,is_root,authorized,status,added_at_ms,last_scan_at_ms)
           VALUES('fld_legacy','D:\\AeroVault\\Legacy','d:\\aerovault\\legacy',1,1,'online',10,20);
         INSERT INTO artists(id,name,name_norm) VALUES('art_legacy','老歌手','老歌手');
         INSERT INTO albums(id,name,name_norm,album_artist,album_artist_norm,year) VALUES('alb_legacy','旧专辑','旧专辑','老歌手','老歌手',1999);
         INSERT INTO tracks(id,title,album_id,album_artist,track_no,disc_no,year,duration_ms,bitrate_kbps,sample_rate_hz,channels,format,file_path,folder_id,file_size,mtime_ns,availability,play_count,played_ms,date_added_ms,last_played_at_ms,source_id,tag_encoding)
           VALUES('trk_legacy','旧数据保留','alb_legacy','老歌手',3,2,1999,240000,320,44100,2,'mp3','D:\\AeroVault\\Legacy\\a.mp3','fld_legacy',12345,999,'available',1,4321,25,30,'src_local','gb18030');
         INSERT INTO track_artists(track_id,artist_id,role,position) VALUES('trk_legacy','art_legacy','artist',0);
         INSERT INTO favorites(track_id,created_at_ms) VALUES('trk_legacy',40);
         INSERT INTO playlists(id,name,name_norm,description,created_at_ms,updated_at_ms,builtin) VALUES('pls_legacy','迁移歌单','迁移歌单','v1 data',50,60,0);
         INSERT INTO playlist_items(playlist_id,position,track_id,added_at_ms) VALUES('pls_legacy',0,'trk_legacy',60);
         INSERT INTO play_history(track_id,started_at_ms,ended_at_ms,listened_ms,completed) VALUES('trk_legacy',70,80,1500,1);
         INSERT INTO app_kv(\"key\",\"value\",updated_at_ms) VALUES('state.settings','{\"theme\":\"dark\"}',90);
         CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at_ms INTEGER NOT NULL);
         INSERT INTO schema_migrations(version,name,applied_at_ms) VALUES(1,'0001_initial',10);
         PRAGMA user_version = 1;",
    )
    .unwrap();
}

/// Writes `docs/evidence/round3/vault-drills.json` from actual temp-dir drills.
/// Ignored during ordinary test runs so CI never rewrites tracked evidence:
/// `cargo test -p aero-store --test vault drill_round3_vault_evidence -- --ignored --nocapture`.
#[test]
#[ignore = "writes docs/evidence/round3/vault-drills.json from real temp-dir drills"]
fn drill_round3_vault_evidence() {
    let mut drills: Vec<Value> = Vec::new();

    // 1 — automatic backup + v3 → v4 migration
    {
        let t0 = Instant::now();
        let td = tempfile::tempdir().unwrap();
        let db = td.path().join("aero.sqlite");
        let backups = td.path().join("backups");
        let before_export;
        {
            let mut old = Store::open_at_version(&db, 3).unwrap();
            populate_rich(&mut old, 1000);
            before_export = old.export_bundle(EXPORT_NOW).unwrap();
        }
        let upgraded = Store::open(&db).unwrap();
        let listed = Store::list_backups(&backups).unwrap();
        let info = listed.first().unwrap();
        let backup_conn = rusqlite::Connection::open(backup_path(&backups, info)).unwrap();
        let backup_user_version: i64 = backup_conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        let backup_track_count: i64 = backup_conn.query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0)).unwrap();
        let backup_has_backup_log: i64 = backup_conn
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='backup_log'", [], |r| r.get(0))
            .unwrap();
        let after_export = upgraded.export_bundle(EXPORT_NOW).unwrap();
        let export_equivalent = after_export == before_export;
        let live_log: i64 = {
            let raw = rusqlite::Connection::open(&db).unwrap();
            raw.query_row("SELECT COUNT(*) FROM backup_log WHERE id=?1", [&info.id], |r| r.get(0)).unwrap()
        };
        let schema_after = upgraded.schema_version().unwrap();
        drop(upgraded);
        let reopened = Store::open(&db).unwrap();
        let backup_count_after_reopen = Store::list_backups(&backups).unwrap().len();
        let passed = schema_after == 4
            && listed.len() == 1
            && info.kind == BackupKind::PreMigration
            && info.schema_version == 3
            && (info.from_version, info.to_version) == (Some(3), Some(4))
            && info.id.starts_with("pre-migration-v3-to-v4-")
            && backup_user_version == 3
            && backup_track_count == 3
            && backup_has_backup_log == 0
            && live_log == 1
            && export_equivalent
            && backup_count_after_reopen == 1
            && reopened.integrity_check().unwrap().ok;
        drills.push(json!({
            "name": "pre_migration_v3_to_v4_auto_backup",
            "passed": passed,
            "durationMs": millis_since(t0),
            "observed": {
                "fromVersion": 3,
                "toVersion": 4,
                "schemaVersionAfter": schema_after,
                "backupCountAfterUpgrade": listed.len(),
                "backupCountAfterReopen": backup_count_after_reopen,
                "backupId": info.id,
                "backupKind": info.kind,
                "backupSchemaVersion": info.schema_version,
                "backupByteSize": info.byte_size,
                "backupSha256": info.sha256,
                "backupUserVersion": backup_user_version,
                "backupTrackCount": backup_track_count,
                "backupHasV4AuditTable": backup_has_backup_log != 0,
                "liveBackupLogRows": live_log,
                "exportEquivalent": export_equivalent,
                "exportBytes": serde_json::to_vec(&after_export).unwrap().len(),
                "reopenedIntegrityOk": true
            }
        }));
    }

    // 2 — injected failure after v2/v3 committed restores the v1 primary in place
    {
        let t0 = Instant::now();
        let td = tempfile::tempdir().unwrap();
        let db = td.path().join("legacy.sqlite");
        let backups = td.path().join("backups");
        create_legacy_v1_database(&db);
        let mut s = Store::open_at_version(&db, 1).unwrap();
        let broken = [Migration::new(
            4,
            "0004_round3_injected_failure",
            "CREATE TABLE injected_partial (id INTEGER); INSERT INTO no_such_table VALUES (1);",
        )];
        let err = s.migrate_to_with(4, &broken).unwrap_err();
        let error_message = err.to_string();
        let version_after_failure = s.schema_version().unwrap();
        let after_failure_track = s.get_track(&TrackId::from_raw("trk_legacy")).unwrap().unwrap();
        let listed_after_failure = Store::list_backups(&backups).unwrap();
        let info = listed_after_failure[0].clone();
        let backup_conn = rusqlite::Connection::open(backup_path(&backups, &info)).unwrap();
        let backup_user_version: i64 = backup_conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        let live_raw = rusqlite::Connection::open(&db).unwrap();
        let pinyin_columns: i64 = live_raw
            .query_row("SELECT COUNT(*) FROM pragma_table_info('tracks') WHERE name='title_pinyin'", [], |r| r.get(0))
            .unwrap();
        let smart_tables: i64 = live_raw
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE name='smart_playlists'", [], |r| r.get(0))
            .unwrap();
        let injected_tables: i64 = live_raw
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE name='injected_partial'", [], |r| r.get(0))
            .unwrap();
        drop(live_raw);
        let retry_ok = s.migrate_to(4).is_ok();
        let version_after_retry = s.schema_version().unwrap();
        let after_retry_track = s.get_track(&TrackId::from_raw("trk_legacy")).unwrap().unwrap();
        let backups_after_retry = Store::list_backups(&backups).unwrap().len();
        let passed = matches!(err, StoreError::Migration(_))
            && error_message.contains("automatic rollback restored original schema v1")
            && version_after_failure == 1
            && after_failure_track.played_ms == 4321
            && after_failure_track.title == "旧数据保留"
            && after_failure_track.favorite
            && listed_after_failure.len() == 1
            && info.kind == BackupKind::PreMigration
            && info.schema_version == 1
            && (info.from_version, info.to_version) == (Some(1), Some(4))
            && backup_user_version == 1
            && pinyin_columns == 0
            && smart_tables == 0
            && injected_tables == 0
            && retry_ok
            && version_after_retry == 4
            && after_retry_track.played_ms == 4321
            && backups_after_retry == 2;
        drills.push(json!({
            "name": "failed_upgrade_auto_restores_v1",
            "passed": passed,
            "durationMs": millis_since(t0),
            "observed": {
                "injectedFailureVersion": 4,
                "errorMessage": error_message,
                "schemaVersionAfterFailure": version_after_failure,
                "rowsPreservedAfterFailure": {
                    "trackTitle": after_failure_track.title,
                    "playedMs": after_failure_track.played_ms,
                    "favorite": after_failure_track.favorite
                },
                "v2PinyinColumnsRemaining": pinyin_columns,
                "v3SmartPlaylistTableRemaining": smart_tables,
                "injectedPartialTableRemaining": injected_tables,
                "backupCountAfterFailure": listed_after_failure.len(),
                "backupId": info.id,
                "backupKind": info.kind,
                "backupSchemaVersion": info.schema_version,
                "backupFromVersion": info.from_version,
                "backupToVersion": info.to_version,
                "backupByteSize": info.byte_size,
                "backupSha256": info.sha256,
                "backupFileUserVersion": backup_user_version,
                "retrySucceeded": retry_ok,
                "schemaVersionAfterRetry": version_after_retry,
                "playedMsAfterRetry": after_retry_track.played_ms,
                "backupCountAfterRetry": backups_after_retry
            }
        }));
    }

    // 3 — manual online backup, live mutations, exact restore + safety copy
    {
        let t0 = Instant::now();
        let td = tempfile::tempdir().unwrap();
        let db = td.path().join("aero.sqlite");
        let backups = td.path().join("backups");
        let mut s = Store::open(&db).unwrap();
        let fx = populate_rich(&mut s, 1000);
        let before = s.export_bundle(EXPORT_NOW).unwrap();
        let info = s.create_backup(&backups, "before-mutate", 20_000).unwrap();
        let a = fx.tracks[0].clone();
        let p0 = s.list_playlists().unwrap()[0].id.clone();
        s.delete_playlist(&p0).unwrap();
        s.clear_history().unwrap();
        s.set_favorite(&a, false, 21_000).unwrap();
        s.add_played_ms(&a, 999).unwrap();
        s.set_kv("state.settings", r#"{"theme":"light"}"#, 21_001).unwrap();
        let mutated = s.export_bundle(EXPORT_NOW).unwrap();
        drop(s);
        let report = Store::restore_backup(&db, &backups, &info.id).unwrap();
        let reopened = Store::open(&db).unwrap();
        let restored_export = reopened.export_bundle(EXPORT_NOW).unwrap();
        let listed = Store::list_backups(&backups).unwrap();
        let restored_equals_before = restored_export == before;
        let mutated_differs = mutated != before;
        let safety = report.safety_backup.as_ref().unwrap();
        let passed = mutated_differs
            && restored_equals_before
            && report.backup_id == info.id
            && report.sha256 == info.sha256
            && report.integrity.ok
            && reopened.integrity_check().unwrap().ok
            && reopened.schema_version().unwrap() == 4
            && safety.kind == BackupKind::PreRestore
            && safety.sha256 != info.sha256
            && listed.len() == 2
            && backup_path(&backups, &info).is_file()
            && backup_path(&backups, safety).is_file();
        drills.push(json!({
            "name": "backup_mutate_restore_exact",
            "passed": passed,
            "durationMs": millis_since(t0),
            "observed": {
                "backupId": info.id,
                "backupKind": info.kind,
                "backupLabel": info.label,
                "backupSchemaVersion": info.schema_version,
                "backupByteSize": info.byte_size,
                "backupSha256": info.sha256,
                "safetyBackupId": safety.id,
                "safetyBackupKind": safety.kind,
                "safetyBackupByteSize": safety.byte_size,
                "safetyBackupSha256": safety.sha256,
                "mutatedExportDiffers": mutated_differs,
                "restoredExportEqualsOriginal": restored_equals_before,
                "restoreIntegrityOk": report.integrity.ok,
                "restoreSchemaVersion": report.schema_version,
                "backupsRetained": listed.len(),
                "liveTrackCountRestored": reopened.all_tracks().unwrap().len(),
                "livePlaylistCountRestored": reopened.list_playlists().unwrap().len(),
                "liveHistoryCountRestored": reopened.list_history(0, 100).unwrap().total
            }
        }));
    }

    // 4 — corrupt primary detected, newest valid backup recovered, raw forensic copy kept
    {
        let t0 = Instant::now();
        let td = tempfile::tempdir().unwrap();
        let db = td.path().join("aero.sqlite");
        let backups = td.path().join("backups");
        let state_b;
        let backup_b;
        let backup_a;
        {
            let mut s = Store::open(&db).unwrap();
            let fx = populate_rich(&mut s, 1000);
            backup_a = s.create_backup(&backups, "state-a", 20_000).unwrap();
            s.add_played_ms(&fx.tracks[0], 555).unwrap();
            s.set_kv("state.settings", r#"{"theme":"light","closeToTray":false,"language":"zh-CN"}"#, 30_000).unwrap();
            s.create_playlist("新歌单", "added after first backup", 30_001).unwrap();
            state_b = s.export_bundle(EXPORT_NOW).unwrap();
            backup_b = s.create_backup(&backups, "state-b", 21_000).unwrap();
        }
        {
            let mut file = OpenOptions::new().read(true).write(true).open(&db).unwrap();
            file.seek(SeekFrom::Start(0)).unwrap();
            file.write_all(&vec![0xA5u8; 512]).unwrap();
            file.sync_all().unwrap();
        }
        let corrupt_bytes = fs::read(&db).unwrap();
        let open_error = Store::open(&db).err().map(|e| e.to_string());
        let detected = open_error.is_some();
        let report = Store::recover_from_latest_backup(&db, &backups).unwrap();
        let safety = report.safety_backup.as_ref().unwrap();
        let safety_bytes = fs::read(backup_path(&backups, safety)).unwrap();
        let forensic_matches = safety_bytes == corrupt_bytes;
        let reopened = Store::open(&db).unwrap();
        let restored_export = reopened.export_bundle(EXPORT_NOW).unwrap();
        let restored_equals_latest = restored_export == state_b;
        let listed = Store::list_backups(&backups).unwrap();
        let passed = detected
            && report.backup_id == backup_b.id
            && report.backup_id != backup_a.id
            && report.sha256 == backup_b.sha256
            && report.integrity.ok
            && reopened.integrity_check().unwrap().ok
            && forensic_matches
            && restored_equals_latest
            && listed.len() == 3
            && backup_path(&backups, &backup_a).is_file()
            && backup_path(&backups, &backup_b).is_file()
            && backup_path(&backups, safety).is_file();
        drills.push(json!({
            "name": "corrupted_live_db_recovery",
            "passed": passed,
            "durationMs": millis_since(t0),
            "observed": {
                "corruption": "first 512 bytes overwritten with 0xA5; file length preserved",
                "primaryOpenError": open_error.unwrap_or_default(),
                "primaryDetectedUnusableOnOpen": detected,
                "olderBackupId": backup_a.id,
                "olderBackupSha256": backup_a.sha256,
                "latestBackupId": backup_b.id,
                "latestBackupSha256": backup_b.sha256,
                "selectedBackupId": report.backup_id,
                "restoredSha256": report.sha256,
                "restoreIntegrityOk": report.integrity.ok,
                "restoredExportEqualsLatestBackupState": restored_equals_latest,
                "rawSafetyBackupId": safety.id,
                "rawSafetyBackupKind": safety.kind,
                "rawSafetyBackupByteSize": safety.byte_size,
                "rawSafetyBackupSha256": safety.sha256,
                "rawSafetyBackupMatchesCorruptPrimary": forensic_matches,
                "backupsRetained": listed.len()
            }
        }));
    }

    // 5 — tampered backup is rejected before any live mutation
    {
        let t0 = Instant::now();
        let td = tempfile::tempdir().unwrap();
        let db = td.path().join("aero.sqlite");
        let backups = td.path().join("backups");
        let mut s = Store::open(&db).unwrap();
        populate_rich(&mut s, 1000);
        let before = s.export_bundle(EXPORT_NOW).unwrap();
        let info = s.create_backup(&backups, "tamper-target", 20_000).unwrap();
        let path = backup_path(&backups, &info);
        let mut bytes = fs::read(&path).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0x5a;
        fs::write(&path, &bytes).unwrap();
        let err = Store::restore_backup(&db, &backups, &info.id).unwrap_err();
        let error_message = err.to_string();
        let live_unchanged = s.export_bundle(EXPORT_NOW).unwrap() == before;
        let backups_after = Store::list_backups(&backups).unwrap().len();
        let backup_still_tampered = fs::read(&path).unwrap() == bytes;
        drop(s);
        let recovery_error = Store::recover_from_latest_backup(&db, &backups).unwrap_err().to_string();
        let passed = matches!(err, StoreError::Invalid(_))
            && error_message.contains("checksum mismatch")
            && live_unchanged
            && backups_after == 1
            && backup_still_tampered
            && recovery_error.contains("no valid backup");
        drills.push(json!({
            "name": "checksum_mismatch_rejected",
            "passed": passed,
            "durationMs": millis_since(t0),
            "observed": {
                "backupId": info.id,
                "manifestSha256": info.sha256,
                "tamper": "one middle byte XOR 0x5a, same byte length",
                "restoreError": error_message,
                "liveDbUnchanged": live_unchanged,
                "safetyBackupCreated": backups_after != 1,
                "backupCountAfterRejectedRestore": backups_after,
                "tamperedFileLeftUntouched": backup_still_tampered,
                "recoveryError": recovery_error
            }
        }));
    }

    // 6 — export -> import into a fresh scanned library -> normalized export equality
    let exported_bundle: Value;
    {
        let t0 = Instant::now();
        let (_source_dir, bundle) = source_bundle();
        exported_bundle = bundle.clone();
        let target_dir = tempfile::tempdir().unwrap();
        let mut fresh = Store::open(&target_dir.path().join("aero.sqlite")).unwrap();
        seed_scanned_library(&mut fresh, 9_000_000);
        let report = fresh.import_bundle(&bundle, EXPORT_NOW + 1, ImportOptions::merge()).unwrap();
        let after = fresh.export_bundle(EXPORT_NOW).unwrap();
        let equal = normalized_export(&after, EXPORT_NOW) == normalized_export(&bundle, EXPORT_NOW);
        let settings_count = bundle["data"]["settings"].as_array().unwrap().len();
        let secret_absent = !serde_json::to_string(&bundle).unwrap().contains("super-secret-token-value")
            && !serde_json::to_string(&bundle).unwrap().contains("artwork.game");
        let passed = equal
            && secret_absent
            && report.tracks_matched_by_path == 3
            && report.tracks_unmatched == 0
            && report.unmatched == UnmatchedCounts::default()
            && fresh.integrity_check().unwrap().ok
            && fresh.all_tracks().unwrap().len() == 3;
        drills.push(json!({
            "name": "export_import_fresh_library_lossless",
            "passed": passed,
            "durationMs": millis_since(t0),
            "observed": {
                "bundleBytes": serde_json::to_vec(&bundle).unwrap().len(),
                "schema": bundle["schema"],
                "formatVersion": bundle["formatVersion"],
                "appVersion": bundle["appVersion"],
                "exportedTrackCount": bundle["data"]["tracks"].as_array().unwrap().len(),
                "exportedPlaylistCount": bundle["data"]["playlists"].as_array().unwrap().len(),
                "exportedPlaylistItemCount": bundle["data"]["playlists"].as_array().unwrap().iter().map(|p| p["items"].as_array().unwrap().len() as u64).sum::<u64>(),
                "exportedSettingsCount": settings_count,
                "exportedRestrictedRows": 3,
                "restrictedDataAbsent": secret_absent,
                "normalizedExportEqual": equal,
                "report": report
            }
        }));
    }

    // 7 — Merge idempotence + settings overwrite + preservation of newer local data
    {
        let t0 = Instant::now();
        let target_dir = tempfile::tempdir().unwrap();
        let mut target = Store::open(&target_dir.path().join("aero.sqlite")).unwrap();
        let fx = seed_scanned_library(&mut target, 9_000_000);
        let r1 = target.import_bundle(&exported_bundle, EXPORT_NOW + 1, ImportOptions::merge()).unwrap();
        let e1 = target.export_bundle(EXPORT_NOW).unwrap();
        let r2 = target.import_bundle(&exported_bundle, EXPORT_NOW + 2, ImportOptions::merge()).unwrap();
        let e2 = target.export_bundle(EXPORT_NOW).unwrap();
        let pure_idempotent = e1 == e2;
        let local_pl = target.create_playlist("Local Only Evidence", "preserve", 20_000_000).unwrap();
        target.add_playlist_tracks(&local_pl.id, &[fx.tracks[0].clone()], None, 20_000_001).unwrap();
        target.set_kv("state.settings", r#"{"theme":"locally-changed"}"#, 20_000_002).unwrap();
        target.add_played_ms(&fx.tracks[0], 500).unwrap();
        let r3 = target.import_bundle(&exported_bundle, EXPORT_NOW + 3, ImportOptions::merge()).unwrap();
        let e3 = target.export_bundle(EXPORT_NOW).unwrap();
        let settings_overwritten = target.get_kv("state.settings").unwrap().as_deref()
            == Some(r#"{"theme":"dark","closeToTray":true,"language":"zh-CN"}"#);
        let alpha_played = e3["data"]["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["title"] == "星尘漫游")
            .unwrap()["playedMs"]
            .as_u64()
            .unwrap();
        let passed = r1.playlists_imported == 2
            && r2.playlists_imported == 0
            && r2.playlists_skipped == 2
            && r2.favorites_imported == 0
            && r2.favorites_skipped == 2
            && r2.history_imported == 0
            && r2.history_skipped == 3
            && r2.smart_playlists_skipped == 1
            && r2.saved_searches_skipped == 1
            && r2.search_history_skipped == 2
            && r2.tag_edits_skipped == 2
            && r2.settings_imported == 8
            && r2.tracks_stats_updated == 0
            && pure_idempotent
            && r3.playlists_imported == 0
            && r3.playlists_skipped == 2
            && r3.history_imported == 0
            && r3.history_skipped == 3
            && r3.settings_imported == 8
            && settings_overwritten
            && target.get_playlist(&local_pl.id).unwrap().is_some()
            && target.list_playlists().unwrap().len() == 3
            && target.list_history(0, 20).unwrap().total == 3
            && alpha_played == 72_500;
        drills.push(json!({
            "name": "merge_idempotent_preserves_local",
            "passed": passed,
            "durationMs": millis_since(t0),
            "observed": {
                "firstImportPlaylistsImported": r1.playlists_imported,
                "secondImport": r2,
                "thirdImportAfterLocalMutations": r3,
                "rawExportsEqualAfterImmediateSecondMerge": pure_idempotent,
                "localOnlyPlaylistPreserved": target.get_playlist(&local_pl.id).unwrap().is_some(),
                "playlistCountAfterThirdMerge": target.list_playlists().unwrap().len(),
                "historyCountAfterThirdMerge": target.list_history(0, 20).unwrap().total,
                "settingsOverwrittenByBundle": settings_overwritten,
                "localNewerPlayedMsPreserved": alpha_played
            }
        }));
    }

    // 8 — Replace mode exactness + idempotence
    {
        let t0 = Instant::now();
        let target_dir = tempfile::tempdir().unwrap();
        let mut target = Store::open(&target_dir.path().join("aero.sqlite")).unwrap();
        let fx = seed_scanned_library(&mut target, 9_000_000);
        let old = target.create_playlist("Old Playlist", "must vanish", 60_000).unwrap();
        target.add_playlist_tracks(&old.id, &[fx.tracks[0].clone()], None, 60_001).unwrap();
        target.set_kv("state.settings", r#"{"theme":"old-target"}"#, 60_009).unwrap();
        target.set_kv("state.obsolete", "remove", 60_010).unwrap();
        target.add_played_ms(&fx.tracks[0], 999_999).unwrap();
        target.increment_play_count(&fx.tracks[0], 60_011).unwrap();
        let before = target.export_bundle(EXPORT_NOW).unwrap();
        let report = target.import_bundle(&exported_bundle, EXPORT_NOW + 1, ImportOptions::replace()).unwrap();
        let after = target.export_bundle(EXPORT_NOW).unwrap();
        let equal = normalized_export(&after, EXPORT_NOW) == normalized_export(&exported_bundle, EXPORT_NOW);
        let second = target.import_bundle(&exported_bundle, EXPORT_NOW + 2, ImportOptions::replace()).unwrap();
        let after_second = target.export_bundle(EXPORT_NOW).unwrap();
        let passed = before != exported_bundle
            && equal
            && after == after_second
            && !report.dry_run
            && report.mode == ImportMode::Replace
            && report.playlists_imported == 2
            && report.history_imported == 3
            && report.favorites_imported == 2
            && report.settings_imported == 8
            && report.unmatched == UnmatchedCounts::default()
            && target.get_playlist(&old.id).unwrap().is_none()
            && target.get_kv("state.obsolete").unwrap().is_none()
            && second.playlists_imported == 2
            && target.integrity_check().unwrap().ok;
        drills.push(json!({
            "name": "replace_exact_and_idempotent",
            "passed": passed,
            "durationMs": millis_since(t0),
            "observed": {
                "targetBeforeDiffersFromBundle": before != exported_bundle,
                "replaceReport": report,
                "secondReplaceReport": second,
                "normalizedExportEqualsBundle": equal,
                "rawSecondReplaceExportEqual": after == after_second,
                "oldPlaylistRemoved": target.get_playlist(&old.id).unwrap().is_none(),
                "obsoleteSettingRemoved": target.get_kv("state.obsolete").unwrap().is_none(),
                "localTrackCount": target.all_tracks().unwrap().len(),
                "resultingPlaylistCount": target.list_playlists().unwrap().len(),
                "resultingHistoryCount": target.list_history(0, 100).unwrap().total
            }
        }));
    }

    // 9 — invalid bundles and dry runs leave state untouched; remapping reports unmatched
    {
        let t0 = Instant::now();
        let target_dir = tempfile::tempdir().unwrap();
        let mut target = Store::open(&target_dir.path().join("aero.sqlite")).unwrap();
        populate_rich(&mut target, 9_000_000);
        let before = target.export_bundle(EXPORT_NOW).unwrap();
        let mut rejected = 0u32;
        let mut invalid_cases: Vec<Value> = Vec::new();
        let mut cases: Vec<(&str, Value)> = Vec::new();
        let mut v = exported_bundle.clone();
        v["formatVersion"] = json!(2);
        cases.push(("wrongFormatVersion", v));
        let mut v = exported_bundle.clone();
        v["data"]["tracks"][0]["durationMs"] = json!("240000");
        cases.push(("wrongFieldType", v));
        let mut v = exported_bundle.clone();
        v["data"]["playlists"][0]["items"][0]["trackKey"] = json!(format!("path:{}", "f".repeat(64)));
        cases.push(("danglingTrackReference", v));
        let mut v = exported_bundle.clone();
        v["data"]["settings"][0]["key"] = json!("auth.apiToken");
        cases.push(("restrictedSecretSetting", v));
        let mut v = exported_bundle.clone();
        v["data"]["tracks"] = json!("not-an-array");
        cases.push(("wrongContainerType", v));
        for (name, bad) in &cases {
            let merge_err = target.import_bundle(bad, EXPORT_NOW + 1, ImportOptions::merge()).is_err();
            let replace_err = target.import_bundle(bad, EXPORT_NOW + 1, ImportOptions::replace()).is_err();
            let unchanged = target.export_bundle(EXPORT_NOW).unwrap() == before;
            if merge_err && replace_err && unchanged {
                rejected += 1;
            }
            invalid_cases.push(json!({"case": name, "mergeRejected": merge_err, "replaceRejected": replace_err, "stateUnchanged": unchanged}));
        }
        let dry_merge = target.import_bundle(&exported_bundle, EXPORT_NOW + 2, ImportOptions::merge().dry_run()).unwrap();
        let unchanged_after_dry_merge = target.export_bundle(EXPORT_NOW).unwrap() == before;
        let dry_replace = target.import_bundle(&exported_bundle, EXPORT_NOW + 3, ImportOptions::replace().dry_run()).unwrap();
        let unchanged_after_dry_replace = target.export_bundle(EXPORT_NOW).unwrap() == before;
        let passed = rejected == cases.len() as u32
            && unchanged_after_dry_merge
            && unchanged_after_dry_replace
            && dry_merge.dry_run
            && dry_replace.dry_run
            && dry_merge.playlists_imported > 0
            && dry_replace.playlists_imported == 2;
        drills.push(json!({
            "name": "invalid_bundle_atomic_and_dry_run",
            "passed": passed,
            "durationMs": millis_since(t0),
            "observed": {
                "invalidCasesAttempted": cases.len(),
                "invalidCasesRejectedAtomically": rejected,
                "cases": invalid_cases,
                "dryRunMergeReport": dry_merge,
                "dryRunMergeStateUnchanged": unchanged_after_dry_merge,
                "dryRunReplaceReport": dry_replace,
                "dryRunReplaceStateUnchanged": unchanged_after_dry_replace
            }
        }));
    }

    {
        let t0 = Instant::now();
        let target_dir = tempfile::tempdir().unwrap();
        let mut target = Store::open(&target_dir.path().join("aero.sqlite")).unwrap();
        let root = target.upsert_root(r"D:\AeroVault\Target", 9_000_000).unwrap();
        let local_a = target
            .upsert_scanned_track(
                &mk_track(r"d:\aerovault\music\alpha.mp3", &root.id, "星尘漫游", "林深", "轨道之外", 240_000),
                9_000_010,
            )
            .unwrap()
            .track_id;
        let local_b = target
            .upsert_scanned_track(
                &mk_track(r"D:\AeroVault\Moved\BetaMoved.flac", &root.id, "Beta Song", "Aero Lab", "Second Light", 180_000),
                9_000_020,
            )
            .unwrap()
            .track_id;
        let report = target.import_bundle(&exported_bundle, EXPORT_NOW + 1, ImportOptions::merge()).unwrap();
        let local_tracks = target.all_tracks().unwrap();
        let no_placeholder = local_tracks.len() == 2
            && local_tracks.iter().all(|t| t.id == local_a || t.id == local_b)
            && local_tracks.iter().all(|t| t.title != "Gamma Ray");
        let passed = report.tracks_matched_by_path == 1
            && report.tracks_matched_by_metadata == 1
            && report.tracks_unmatched == 1
            && report.unmatched.tracks == 1
            && report.playlist_items_imported == 4
            && report.playlist_items_unmatched == 1
            && report.favorites_imported == 1
            && report.favorites_unmatched == 1
            && report.history_imported == 3
            && report.history_unmatched == 0
            && no_placeholder;
        drills.push(json!({
            "name": "track_remap_fallback_and_unmatched",
            "passed": passed,
            "durationMs": millis_since(t0),
            "observed": {
                "targetLocalTrackCount": local_tracks.len(),
                "pathMatched": report.tracks_matched_by_path,
                "metadataFallbackMatched": report.tracks_matched_by_metadata,
                "tracksUnmatched": report.tracks_unmatched,
                "playlistItemsImported": report.playlist_items_imported,
                "playlistItemsUnmatched": report.playlist_items_unmatched,
                "favoritesImported": report.favorites_imported,
                "favoritesUnmatched": report.favorites_unmatched,
                "historyImported": report.history_imported,
                "historyUnmatched": report.history_unmatched,
                "noFakePlaceholderTracks": no_placeholder
            }
        }));
    }

    let all_passed = drills.iter().all(|d| d["passed"] == json!(true));
    let evidence = json!({
        "schema": "aero-vault-drills",
        "formatVersion": 1,
        "generatedAtMs": wall_now_ms(),
        "crate": "aero-store",
        "crateVersion": env!("CARGO_PKG_VERSION"),
        "schemaVersion": LATEST_SCHEMA_VERSION,
        "os": std::env::consts::OS,
        "allPassed": all_passed,
        "drills": drills
    });
    assert!(all_passed, "one or more evidence drills failed: {evidence:#}");
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("docs")
        .join("evidence")
        .join("round3")
        .join("vault-drills.json");
    fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut text = serde_json::to_string_pretty(&evidence).unwrap();
    text.push('\n');
    fs::write(&out, text).unwrap();
    println!("wrote vault drill evidence: {} ({} drills, allPassed={all_passed})", out.display(), evidence["drills"].as_array().unwrap().len());
}
