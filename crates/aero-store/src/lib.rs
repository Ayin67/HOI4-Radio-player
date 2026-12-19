//! # aero-store — SQLite persistence layer for Aero Music
//!
//! One file-backed SQLite database (`<data_dir>/aero.sqlite`) in WAL mode holds
//! the whole library: authorized roots, scanned tracks and their metadata,
//! artists / albums / genres, lyrics, extracted-cover records, playlists,
//! favorites, playback history, source adapters and service key/value
//! snapshots. The public surface is a flat set of methods on [`Store`]; domain
//! types come from [`aero_core`].
//!
//! ## Contract highlights (see `docs/internal/architecture-freeze.md` §3)
//!
//! * **Open**: sets `journal_mode=WAL`, `synchronous=NORMAL`,
//!   `foreign_keys=ON`, `busy_timeout=5000`, then applies pending migrations
//!   (`LATEST_SCHEMA_VERSION = 4`; migrations 0001–0004). Opening twice is
//!   idempotent. Pending upgrades of an existing non-empty file take an
//!   automatic pre-migration backup and restore it if any step fails.
//! * **Never delete tracks**: scans only ever change `tracks.availability` /
//!   `availability_reason`. `favorites`, `playlist_items` and `play_history`
//!   reference `tracks(id)` with the default RESTRICT action and keep working
//!   while a track is `offline` / `missing` / `unreadable`.
//! * **Upsert by `file_path`**: a re-scan of the same path keeps the track id and
//!   every user statistic (`play_count`, `played_ms`, `date_added_ms`,
//!   `last_played_at_ms`, favorite) and rebuilds the metadata relations
//!   (artists, album, genres, lyrics, cover) from the supplied [`NewTrack`].
//! * **Transactions**: every multi-statement write runs in its own transaction
//!   (`BEGIN IMMEDIATE` for read-modify-write paths), so concurrent connections
//!   (WAL, one writer at a time) never observe half-applied writes.
//! * **Paths**: `normalize_path` defines the canonical stored form
//!   (see [`paths::normalize_path`]); `folders.path_norm = to_lowercase()` is the
//!   case-insensitive uniqueness key, `tracks.file_path` is UNIQUE.
//! * **Errors**: [`StoreError`] variants `NotFound` / `Conflict` / `Invalid`
//!   carry a human-readable payload naming the entity, e.g. `track trk_…`,
//!   `playlist pls_…`, `folder fld_…`, `history 12`.
//!
//! ## Semantics decisions worth knowing (all documented inline at the method)
//!
//! * **Album-artist entities**: a non-empty `NewTrack.album_artist` is merged
//!   into `artists` like any track artist and linked through
//!   `track_artists.role = 'album_artist'`; `Track.artists` only exposes
//!   `role = 'artist'`. Artist-facing reads (`list_artist_tracks`,
//!   `list_artist_albums`, `LibraryFilter.artist_id`, `Artist.track_count`,
//!   `Album.artists`) consider both roles. `Artist.track_count` /
//!   `album_count` / `cover` count **available** tracks only, mirroring
//!   `Album.track_count` / `duration_ms`.
//! * **Orphan cleanup**: after a track is re-tagged, artists / albums / genres
//!   that no track references any more are removed so listings never show empty
//!   ghosts. Tracks, favorites, playlist items, history and covers are never
//!   removed by an upsert.
//! * **Lyrics / cover are rebuilt from `NewTrack`**: `lyrics: None` (or an empty
//!   `Lyrics { source: None, lines: [] }`) clears any previously stored lyrics
//!   and sets `lyrics_available = 0`; `cover: None` clears `tracks.cover_id`.
//!   The `covers` row itself is not deleted by an upsert (the LRU cache manager
//!   owns row deletion through [`Store::list_lru_covers`] / [`Store::delete_cover`]).
//! * **Pinyin fallback**: an empty `*_pinyin` / `*_initials` input falls back to
//!   the trimmed, lower-cased source text (title, joined artist names, album
//!   name). Values are stored trimmed + lower-cased.
//! * **`total_duration_ms`** in [`LibraryStats`] sums **available** tracks only.
//!   `Playlist.duration_ms` sums every item currently in the playlist
//!   (regardless of availability — playlist membership never changes offline).
//! * **`last_scan_at_ms`** in `set_folder_status`: `Some(t)` records `t`, `None`
//!   leaves the previous value untouched.
//! * **`content_hash`** column exists (reserved) but [`NewTrack`] carries no hash,
//!   so it stays NULL in round 1.
//!
//! ## Additions beyond the frozen list (nothing renamed / removed)
//!
//! * [`Store::get_genre`] → `Option<Genre>` (alias of [`aero_core::GenreRef`]) for
//!   `radio.start` with `kind: "genre"`.
//! * [`Store::migrate_with`], [`Migration`], [`builtin_migrations`] — test hooks for
//!   failed-migration rollback.
//! * Pure helpers [`normalize_path`], [`is_absolute_normalized`], [`name_norm`],
//!   [`escape_like`].
//! * `#[doc(hidden)]` `Store::open_at_version`, `Store::migrate_to`.
//! * Round-3 vault: [`Store::integrity_check`], [`Store::checkpoint`],
//!   [`Store::vacuum_into`], [`Store::create_backup`], [`Store::list_backups`],
//!   [`Store::restore_backup`], [`Store::recover_from_latest_backup`].  Restore
//!   is associated: close all connections first, then reopen with `open`.
//! * Round-3 portable transfer: [`Store::export_bundle`] and
//!   [`Store::import_bundle`] with [`ImportOptions`] / [`ImportReport`]; see
//!   `docs/internal/vault-design.md` for Merge/Replace and remapping semantics.
//!
//! `Store` is `Send` but not `Sync`; each thread that needs database access
//! opens its own connection via [`Store::open`] (WAL allows concurrent readers
//! with a single writer; `busy_timeout` smooths writer contention).

mod error;
mod migrate;
mod paths;
mod round2;
mod transfer;
mod vault;

pub use error::StoreError;
#[doc(hidden)]
pub use migrate::{builtin_migrations, Migration, LATEST_SCHEMA_VERSION};
pub use paths::{escape_like, is_absolute_normalized, name_norm, normalize_path};
pub use round2::{
    CorpusEntity, CorpusTrack, EditableTags, ListeningStats, SavedSearch, SearchHistoryEntry,
    SmartPlaylist, TagEditLogEntry, ThemeTrackSummary,
};
pub use transfer::{
    track_external_key, ImportMode, ImportOptions, ImportRename, ImportReport, UnmatchedCounts,
    EXPORT_APP_VERSION, EXPORT_FORMAT_VERSION, EXPORT_SCHEMA,
};
pub use vault::{
    BackupInfo, BackupKind, CheckpointReport, ForeignKeyViolation, IntegrityReport, RestoreReport,
};

use aero_core::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Availability, CoverId, CoverRef, Folder, FolderId,
    FolderStatus, GenreId, GenreRef, HistoryEntry, LibraryFilter, Lyrics, LyricsSource, Playlist, PlaylistDetail,
    PlaylistId, PlaylistItem, SortField, SortOrder, SourceDescriptor, SourceId, Track, TrackId,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use migrate::configure_connection;

/// A genre as returned by [`Store::get_genre`]. `aero-core` models genres as
/// [`aero_core::GenreRef`] (`id` + `name`); this alias lets callers write
/// `aero_store::Genre`.
pub type Genre = GenreRef;

// ---------------------------------------------------------------------------
// Public input / output types (frozen in §3.3)
// ---------------------------------------------------------------------------

/// Input of [`Store::upsert_scanned_track`] — the unified track description
/// produced by the scanner (or a single-file import).
#[derive(Debug, Clone, Default)]
pub struct NewTrack {
    pub title: String,
    /// Already split / trimmed / de-duplicated by the scanner; the store trims
    /// again, drops empty names and de-duplicates case-insensitively.
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genres: Vec<String>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<i32>,
    pub duration_ms: u64,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub channels: Option<u16>,
    /// Lower-case container/codec hint: mp3/flac/m4a/aac/ogg/opus/wav.
    pub format: String,
    pub file_path: String,
    pub folder_id: FolderId,
    pub file_size: u64,
    pub mtime_ns: i64,
    pub cover: Option<NewCover>,
    pub lyrics: Option<Lyrics>,
    pub tag_encoding: Option<String>,
    // Pinyin / search fields computed by the scanner. When empty the store
    // falls back to the trimmed lower-cased source text.
    pub title_pinyin: String,
    pub title_initials: String,
    pub artist_pinyin: String,
    pub artist_initials: String,
    pub album_pinyin: String,
    /// Optional ReplayGain metadata read from tags (round 2). Values are dB / linear peak.
    pub rg_track_gain_db: Option<f32>,
    pub rg_track_peak: Option<f32>,
    pub rg_album_gain_db: Option<f32>,
    pub rg_album_peak: Option<f32>,
}

/// A cover image extracted by the scanner. `id` is content-addressed
/// (`cov_<sha256…>`); `cache_rel_path` is relative to the covers directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewCover {
    pub id: CoverId,
    pub mime: String,
    pub byte_size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub cache_rel_path: String,
}

/// Result of [`Store::upsert_scanned_track`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertOutcome {
    pub track_id: TrackId,
    /// True when a new track row was inserted.
    pub created: bool,
    /// True when the existing row was previously not `available` and is
    /// `available` again after this upsert.
    pub restored: bool,
}

/// Query for [`Store::page_tracks`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackQuery {
    pub filter: LibraryFilter,
    pub sort: SortField,
    pub order: SortOrder,
    pub offset: u32,
    pub limit: u32,
}

impl Default for TrackQuery {
    /// Defaults mirror the service listing defaults: no filter, title ascending,
    /// offset 0, limit 200.
    fn default() -> Self {
        Self { filter: LibraryFilter::default(), sort: SortField::Title, order: SortOrder::Asc, offset: 0, limit: 200 }
    }
}

/// A page of results. `total` is the total number of matching rows ignoring
/// `offset` / `limit`; `offset` and `limit` echo the request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub total: u32,
    pub offset: u32,
    pub limit: u32,
    pub items: Vec<T>,
}

impl<T> Page<T> {
    pub fn empty(offset: u32, limit: u32) -> Self {
        Self { total: 0, offset, limit, items: Vec::new() }
    }
}

/// Minimal fingerprint / availability of a stored track file, used by the
/// scanner to decide whether a file needs re-parsing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackFileState {
    pub track_id: TrackId,
    pub file_path: String,
    pub file_size: u64,
    pub mtime_ns: i64,
    pub availability: Availability,
}

/// Full `covers` row (the image bytes live in the cache directory).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverRecord {
    pub id: CoverId,
    pub mime: String,
    pub byte_size: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub cache_rel_path: String,
    pub created_at_ms: i64,
    pub last_used_at_ms: i64,
}

/// Aggregate of the `covers` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverStats {
    pub count: u32,
    pub total_bytes: u64,
}

/// Aggregate of the library for `library.getStats` / `cache.stats`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryStats {
    /// All track rows (available + offline + missing + unreadable).
    pub tracks: u32,
    pub available_tracks: u32,
    pub offline_tracks: u32,
    pub missing_tracks: u32,
    pub albums: u32,
    pub artists: u32,
    pub playlists: u32,
    pub favorites: u32,
    /// Sum of `duration_ms` over **available** tracks only.
    pub total_duration_ms: u64,
}

// ---------------------------------------------------------------------------
// Store
// ---------------------------------------------------------------------------

/// Handle to one SQLite connection. `Send`, not `Sync`: share it behind a mutex
/// (service) or open one connection per thread (scanner / tests).
pub struct Store {
    pub(crate) conn: Connection,
    path: PathBuf,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").field("path", &self.path).finish()
    }
}

impl Store {
    /// Open (creating if necessary) the library database at `db_path` and bring
    /// its schema up to [`LATEST_SCHEMA_VERSION`]. Parent directories are
    /// created when missing. Idempotent: an up-to-date database is untouched.
    pub fn open(db_path: &Path) -> Result<Store, StoreError> {
        Self::open_target(db_path, LATEST_SCHEMA_VERSION)
    }

    /// Open a private in-memory database (tests / ephemeral use). Schema is
    /// migrated to [`LATEST_SCHEMA_VERSION`]; WAL is not applicable to
    /// `:memory:` databases (SQLite reports `memory` and the rest of the
    /// pragmas still apply).
    pub fn open_in_memory() -> Result<Store, StoreError> {
        let conn = Connection::open_in_memory()?;
        configure_connection(&conn)?;
        let mut store = Store { conn, path: PathBuf::from(":memory:") };
        store.ensure_migrations_table()?;
        store.migrate_to(LATEST_SCHEMA_VERSION)?;
        Ok(store)
    }

    /// Migration-test / diagnostic hook: open the database and apply only the
    /// built-in migrations up to `version` (0 = empty schema; 1 = v1 without
    /// pinyin columns; 2 = latest). If the database is already at a *higher*
    /// version than `version`, a `Migration` error is returned (no downgrade).
    #[doc(hidden)]
    pub fn open_at_version(db_path: &Path, version: u32) -> Result<Store, StoreError> {
        if version > LATEST_SCHEMA_VERSION {
            return Err(StoreError::Migration(format!(
                "requested schema version {version} exceeds latest supported version {LATEST_SCHEMA_VERSION}"
            )));
        }
        let store = Self::open_unmigrated(db_path, version)?;
        Ok(store)
    }

    fn open_target(db_path: &Path, target: u32) -> Result<Store, StoreError> {
        Self::open_unmigrated(db_path, target)
    }

    fn open_unmigrated(db_path: &Path, target: u32) -> Result<Store, StoreError> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                std::fs::create_dir_all(parent).map_err(|e| StoreError::Io(format!("create data dir {}: {e}", parent.display())))?;
            }
        }
        let conn = Connection::open(db_path).map_err(|e| StoreError::Sqlite(format!("open {}: {e}", db_path.display())))?;
        configure_connection(&conn)?;
        let mut store = Store { conn, path: db_path.to_path_buf() };
        let current = store.schema_version()?;
        if current > LATEST_SCHEMA_VERSION {
            return Err(StoreError::Migration(format!(
                "database schema version {current} is newer than supported version {LATEST_SCHEMA_VERSION}"
            )));
        }
        if target > current || store.schema_migrations_table_missing()? {
            store.ensure_migrations_table()?;
            store.migrate_to(target)?;
        }
        Ok(store)
    }

    fn schema_migrations_table_missing(&self) -> Result<bool, StoreError> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
            [],
            |r| r.get(0),
        )?;
        Ok(n == 0)
    }

    // `schema_version`, `migrate_to` and `migrate_with` are implemented in `migrate.rs`.

    /// Path this store was opened with (`:memory:` for in-memory stores).
    pub fn db_path(&self) -> &Path {
        &self.path
    }

    /// Begin an IMMEDIATE (write-locked) transaction. Used by every
    /// read-modify-write operation so concurrent connections serialize cleanly
    /// under `busy_timeout = 5000`.
    fn write_tx(&mut self) -> Result<rusqlite::Transaction<'_>, StoreError> {
        Ok(self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?)
    }
}

// ---------------------------------------------------------------------------
// Small free helpers
// ---------------------------------------------------------------------------

fn placeholders(n: usize) -> String {
    let mut s = String::with_capacity(n * 2);
    for i in 0..n {
        if i > 0 {
            s.push(',');
        }
        s.push('?');
    }
    s
}

fn u64_to_i64(value: u64, what: &str) -> Result<i64, StoreError> {
    i64::try_from(value).map_err(|_| StoreError::Invalid(format!("{what} value {value} is out of range")))
}

fn availability_from_str(s: &str) -> Availability {
    match s {
        "offline" => Availability::Offline,
        "missing" => Availability::Missing,
        "unreadable" => Availability::Unreadable,
        _ => Availability::Available,
    }
}

fn folder_status_from_str(s: &str) -> FolderStatus {
    match s {
        "offline" => FolderStatus::Offline,
        _ => FolderStatus::Online,
    }
}

fn lyrics_source_to_str(source: LyricsSource) -> &'static str {
    match source {
        LyricsSource::None => "none",
        LyricsSource::Sidecar => "sidecar",
        LyricsSource::Embedded => "embedded",
    }
}

fn lyrics_source_from_str(s: &str) -> LyricsSource {
    match s {
        "sidecar" => LyricsSource::Sidecar,
        "embedded" => LyricsSource::Embedded,
        _ => LyricsSource::None,
    }
}

/// Trim, drop empty names and de-duplicate by `name_norm`, preserving the first
/// spelling and order.
fn dedupe_names(input: &[String]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for raw in input {
        let name = raw.trim();
        if name.is_empty() {
            continue;
        }
        let norm = name_norm(name);
        if seen.insert(norm) {
            out.push(name.to_string());
        }
    }
    out
}

fn track_cover_fields(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<CoverRef>> {
    let cover_id: Option<String> = row.get("cover_id")?;
    let cover_mime: Option<String> = row.get("cover_mime")?;
    match (cover_id, cover_mime) {
        (Some(id), Some(mime)) => {
            let byte_size = row.get::<_, Option<i64>>("cover_byte_size")?.unwrap_or(0).max(0) as u64;
            let width = row.get::<_, Option<i64>>("cover_width")?.map(|v| v.max(0) as u32);
            let height = row.get::<_, Option<i64>>("cover_height")?.map(|v| v.max(0) as u32);
            Ok(Some(CoverRef { id: CoverId::from_raw(id), mime, byte_size, width, height }))
        }
        _ => Ok(None),
    }
}

// ===========================================================================
// 1. Roots & folders
// ===========================================================================

const FOLDER_SELECT: &str = "SELECT f.id AS id, f.path AS path, f.is_root AS is_root, f.authorized AS authorized, f.status AS status, f.last_scan_at_ms AS last_scan_at_ms, (SELECT COUNT(*) FROM tracks t WHERE t.folder_id = f.id) AS track_count FROM folders f";

fn parse_folder_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Folder> {
    Ok(Folder {
        id: FolderId::from_raw(row.get::<_, String>("id")?),
        path: row.get("path")?,
        is_root: row.get::<_, i64>("is_root")? != 0,
        authorized: row.get::<_, i64>("authorized")? != 0,
        status: folder_status_from_str(&row.get::<_, String>("status")?),
        last_scan_at_ms: row.get("last_scan_at_ms")?,
        track_count: row.get::<_, i64>("track_count")?.max(0) as u32,
    })
}

impl Store {
    /// Register `path` as an authorized library root (or re-authorize an
    /// existing one) and return its [`Folder`].
    ///
    /// * `path` is normalised with [`normalize_path`] (absolute required,
    ///   trailing separators dropped, Windows drive letter upper-cased,
    ///   separators unified to `\` on Windows). Empty or relative paths →
    ///   `Invalid`.
    /// * Lookup is case-insensitive through `folders.path_norm = to_lowercase()`.
    /// * An existing root is set `authorized = 1`, `is_root = 1`,
    ///   `status = 'online'` (re-adding a previously removed/offline root makes
    ///   it online again); its original `id`, `added_at_ms` and
    ///   `last_scan_at_ms` are preserved.
    /// * A new root gets a fresh `FolderId`, `added_at_ms = now_ms`,
    ///   `last_scan_at_ms = None`, `track_count = 0`.
    pub fn upsert_root(&mut self, path: &str, now_ms: i64) -> Result<Folder, StoreError> {
        let norm = normalize_path(path);
        if norm.is_empty() {
            return Err(StoreError::Invalid("root path must not be empty".to_string()));
        }
        if !is_absolute_normalized(&norm) {
            return Err(StoreError::Invalid(format!("root path must be absolute: {path}")));
        }
        let pnorm = norm.to_lowercase();
        let tx = self.write_tx()?;
        let existing: Option<String> = tx
            .query_row("SELECT id FROM folders WHERE path_norm = ?1", params![pnorm], |r| r.get(0))
            .optional()?;
        let id = match existing {
            Some(id) => {
                tx.execute("UPDATE folders SET authorized = 1, is_root = 1, status = 'online' WHERE id = ?1", params![id])?;
                id
            }
            None => {
                let id = FolderId::new().0;
                match tx.execute(
                    "INSERT INTO folders (id, path, path_norm, is_root, authorized, status, added_at_ms, last_scan_at_ms) VALUES (?1, ?2, ?3, 1, 1, 'online', ?4, NULL)",
                    params![id, norm, pnorm, now_ms],
                ) {
                    Ok(_) => id,
                    Err(e) if error::is_constraint_violation(&e) => {
                        // Another connection inserted the same normalised path first.
                        let existing_id: String = tx.query_row("SELECT id FROM folders WHERE path_norm = ?1", params![pnorm], |r| r.get(0))?;
                        tx.execute("UPDATE folders SET authorized = 1, is_root = 1, status = 'online' WHERE id = ?1", params![existing_id])?;
                        existing_id
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        };
        let folder = Self::folder_by_id_conn(&tx, &id)?
            .ok_or_else(|| StoreError::Sqlite("folder vanished during upsert_root".to_string()))?;
        tx.commit()?;
        Ok(folder)
    }

    fn folder_by_id_conn(conn: &Connection, id: &str) -> Result<Option<Folder>, StoreError> {
        let mut stmt = conn.prepare(&format!("{FOLDER_SELECT} WHERE f.id = ?1"))?;
        let folder = stmt.query_row(params![id], parse_folder_row).optional()?;
        Ok(folder)
    }

    /// Look up a folder by id (includes unavailable roots; `track_count` counts
    /// all track rows assigned to it, regardless of availability).
    pub fn get_folder(&self, id: &FolderId) -> Result<Option<Folder>, StoreError> {
        Self::folder_by_id_conn(&self.conn, &id.0)
    }

    /// Look up a folder by path (normalised + case-insensitive via `path_norm`).
    pub fn get_folder_by_path(&self, path: &str) -> Result<Option<Folder>, StoreError> {
        let norm = normalize_path(path);
        if norm.is_empty() {
            return Ok(None);
        }
        let pnorm = norm.to_lowercase();
        let mut stmt = self.conn.prepare(&format!("{FOLDER_SELECT} WHERE f.path_norm = ?1"))?;
        let folder = stmt.query_row(params![pnorm], parse_folder_row).optional()?;
        Ok(folder)
    }

    /// Authorized roots (`authorized = 1`), ordered by `added_at_ms`, then path.
    /// `track_count` = number of track rows currently assigned to the root.
    pub fn list_roots(&self) -> Result<Vec<Folder>, StoreError> {
        let mut stmt = self.conn.prepare(&format!("{FOLDER_SELECT} WHERE f.authorized = 1 ORDER BY f.added_at_ms ASC, f.path_norm ASC"))?;
        let rows = stmt.query_map([], parse_folder_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Every folder row (authorized roots as well as removed/unauthorized ones),
    /// same order as [`Store::list_roots`].
    pub fn list_folders(&self) -> Result<Vec<Folder>, StoreError> {
        let mut stmt = self.conn.prepare(&format!("{FOLDER_SELECT} ORDER BY f.added_at_ms ASC, f.path_norm ASC"))?;
        let rows = stmt.query_map([], parse_folder_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Update a root's reachability `status`. `Some(t)` sets `last_scan_at_ms = t`;
    /// `None` leaves the previous value untouched. Unknown folder → `NotFound`.
    pub fn set_folder_status(&mut self, id: &FolderId, status: FolderStatus, last_scan_at_ms: Option<i64>) -> Result<(), StoreError> {
        let status_str = match status {
            FolderStatus::Online => "online",
            FolderStatus::Offline => "offline",
        };
        let changed = self.conn.execute(
            "UPDATE folders SET status = ?1, last_scan_at_ms = COALESCE(?2, last_scan_at_ms) WHERE id = ?3",
            params![status_str, last_scan_at_ms, id.0],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("folder {id}")));
        }
        Ok(())
    }

    /// Record that the root was (successfully or unsuccessfully) scanned at
    /// `now_ms`: sets `folders.last_scan_at_ms = now_ms`. Unknown folder →
    /// `NotFound`. (Signature note: the frozen doc lists no return type for
    /// this method; it returns `Result<(), StoreError>` like every other
    /// mutating call.)
    pub fn touch_folder_scanned(&mut self, id: &FolderId, now_ms: i64) -> Result<(), StoreError> {
        let changed = self.conn.execute("UPDATE folders SET last_scan_at_ms = ?1 WHERE id = ?2", params![now_ms, id.0])?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("folder {id}")));
        }
        Ok(())
    }

    /// Un-authorize a root without deleting anything: sets `authorized = 0`,
    /// `status = 'offline'` and marks **every** track assigned to it
    /// `availability = 'offline'`, `availability_reason = 'root_removed'`.
    /// Returns the number of track rows updated. Tracks, favorites, playlist
    /// items, history, counts and relations are untouched. Unknown folder →
    /// `NotFound`. (`now_ms` is accepted for signature symmetry; nothing in the
    /// schema records a removal timestamp.)
    pub fn remove_root(&mut self, id: &FolderId, now_ms: i64) -> Result<u32, StoreError> {
        let _ = now_ms;
        let tx = self.write_tx()?;
        let exists: Option<String> = tx.query_row("SELECT id FROM folders WHERE id = ?1", params![id.0], |r| r.get(0)).optional()?;
        if exists.is_none() {
            return Err(StoreError::NotFound(format!("folder {id}")));
        }
        tx.execute("UPDATE folders SET authorized = 0, status = 'offline' WHERE id = ?1", params![id.0])?;
        let affected = tx.execute(
            "UPDATE tracks SET availability = 'offline', availability_reason = 'root_removed' WHERE folder_id = ?1",
            params![id.0],
        )?;
        tx.commit()?;
        Ok(affected as u32)
    }

    /// Snapshot of every track row currently assigned to `root_id` (all
    /// availability states), ordered by `file_path`. Used by the scanner to
    /// compute the added / updated / restored / missing / offline sets.
    pub fn list_track_files_under_root(&self, root_id: &FolderId) -> Result<Vec<TrackFileState>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, file_path, file_size, mtime_ns, availability FROM tracks WHERE folder_id = ?1 ORDER BY file_path ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![root_id.0], |r| {
            Ok(TrackFileState {
                track_id: TrackId::from_raw(r.get::<_, String>("id")?),
                file_path: r.get("file_path")?,
                file_size: r.get::<_, i64>("file_size")?.max(0) as u64,
                mtime_ns: r.get("mtime_ns")?,
                availability: availability_from_str(&r.get::<_, String>("availability")?),
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}

// ===========================================================================
// 2. Scanning upsert + unavailability
// ===========================================================================

impl Store {
    /// Insert or update one scanned track, keyed by `file_path`.
    ///
    /// Runs in a single `BEGIN IMMEDIATE` transaction: either everything (cover
    /// row, artists, album, genres, track, relations, lyrics) is committed or
    /// nothing is.
    ///
    /// * **Existing path** → same track id is kept; `play_count`, `played_ms`,
    ///   `date_added_ms`, `last_played_at_ms`, favorite and `content_hash` are
    ///   preserved. All descriptive metadata, folder assignment, fingerprints
    ///   (`file_size`, `mtime_ns`), format fields, `tag_encoding`, lyrics and
    ///   cover reference are replaced from `new_track`; `availability` becomes
    ///   `available` and `availability_reason` NULL. `created = false`,
    ///   `restored = old availability != 'available'`.
    /// * **New path** → fresh `TrackId`, `date_added_ms = now_ms`, zeroed
    ///   statistics, `created = true`, `restored = false`.
    /// * Artist / album / genre names are merged by `name_norm = trim + lowercase`
    ///   (existing id reused). Album identity is `(album name_norm,
    ///   album_artist_norm)`; an empty second component means "no album artist".
    /// * `new_track.album_artist`, when non-empty, is also registered as an
    ///   artist entity linked with `role = 'album_artist'`.
    /// * Relations (`track_artists`, `track_genres`), lyrics and cover reference
    ///   are rebuilt from scratch on every upsert: `lyrics: None` clears stored
    ///   lyrics (`lyrics_available = 0`); `cover: None` clears `cover_id`.
    /// * Artists / albums / genres no longer referenced by any track after the
    ///   rebuild are garbage-collected so listings never show empty ghosts.
    /// * Lyrics `updated_at_ms` is set to `now_ms`.
    /// * The cover row is inserted or refreshed (`last_used_at_ms = now_ms`;
    ///   `created_at_ms` kept for an existing id; `width`/`height` keep the old
    ///   value when the new one is `None`).
    /// * `duration_ms` / `file_size` must fit in `i64` (else `Invalid`).
    pub fn upsert_scanned_track(&mut self, new_track: &NewTrack, now_ms: i64) -> Result<UpsertOutcome, StoreError> {
        let title = new_track.title.as_str();
        let file_path = normalize_path(&new_track.file_path);
        if file_path.is_empty() {
            return Err(StoreError::Invalid("track file_path must not be empty".to_string()));
        }
        let format = new_track.format.trim().to_ascii_lowercase();
        let duration_i = u64_to_i64(new_track.duration_ms, "duration_ms")?;
        let file_size_i = u64_to_i64(new_track.file_size, "file_size")?;
        let file_size_for_db = file_size_i;

        let artist_names = dedupe_names(&new_track.artists);
        let genre_names = dedupe_names(&new_track.genres);
        let album_name = new_track.album.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let album_artist = new_track.album_artist.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let tag_encoding = new_track.tag_encoding.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);

        // Pinyin / initials with "lower-cased original text" fallback.
        let title_pinyin = paths::pinyin_or(&new_track.title_pinyin, title);
        let title_initials = paths::pinyin_or(&new_track.title_initials, title);
        let artists_joined = artist_names.join(" ");
        let artist_pinyin = paths::pinyin_or(&new_track.artist_pinyin, &artists_joined);
        let artist_initials = paths::pinyin_or(&new_track.artist_initials, &artists_joined);
        let album_text = album_name.clone().unwrap_or_default();
        let album_pinyin = paths::pinyin_or(&new_track.album_pinyin, &album_text);

        let lyrics_to_store: Option<&Lyrics> = match &new_track.lyrics {
            Some(l) if l.source != LyricsSource::None || !l.lines.is_empty() => Some(l),
            _ => None,
        };
        let lyrics_available: i64 = if lyrics_to_store.is_some() { 1 } else { 0 };

        let tx = self.write_tx()?;

        // --- folder must exist (explicit error instead of a raw FK violation) ---
        let folder_exists: i64 = tx.query_row("SELECT COUNT(*) FROM folders WHERE id = ?1", params![new_track.folder_id.0], |r| r.get(0))?;
        if folder_exists == 0 {
            return Err(StoreError::NotFound(format!("folder {}", new_track.folder_id)));
        }

        // --- cover row (content-addressed id: upsert) ---
        let cover_id: Option<String> = if let Some(c) = &new_track.cover {
            let byte_size = u64_to_i64(c.byte_size, "cover.byte_size")?;
            tx.execute(
                "INSERT INTO covers (id, mime, byte_size, width, height, cache_rel_path, created_at_ms, last_used_at_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7) \
                 ON CONFLICT(id) DO UPDATE SET mime = excluded.mime, byte_size = excluded.byte_size, width = COALESCE(excluded.width, covers.width), height = COALESCE(excluded.height, covers.height), cache_rel_path = excluded.cache_rel_path, last_used_at_ms = excluded.last_used_at_ms",
                params![c.id.0, c.mime, byte_size, c.width.map(i64::from), c.height.map(i64::from), c.cache_rel_path, now_ms],
            )?;
            Some(c.id.0.clone())
        } else {
            None
        };

        // --- resolve / create track artists (role = 'artist') ---
        let mut artist_ids: Vec<String> = Vec::with_capacity(artist_names.len());
        let single_artist = artist_names.len() == 1;
        for name in &artist_names {
            let norm = name_norm(name);
            let existing: Option<String> = tx.query_row("SELECT id FROM artists WHERE name_norm = ?1", params![norm], |r| r.get(0)).optional()?;
            let id = match existing {
                Some(id) => {
                    if single_artist {
                        tx.execute(
                            "UPDATE artists SET pinyin = CASE WHEN pinyin = '' THEN ?1 ELSE pinyin END, initials = CASE WHEN initials = '' THEN ?2 ELSE initials END WHERE id = ?3",
                            params![artist_pinyin, artist_initials, id],
                        )?;
                    }
                    id
                }
                None => {
                    let id = ArtistId::new().0;
                    let (py, ini) = if single_artist {
                        (artist_pinyin.clone(), artist_initials.clone())
                    } else {
                        (name.to_lowercase(), name.to_lowercase())
                    };
                    tx.execute(
                        "INSERT INTO artists (id, name, name_norm, pinyin, initials) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![id, name, norm, py, ini],
                    )?;
                    id
                }
            };
            artist_ids.push(id);
        }

        // --- resolve / create the album entity ---
        let mut album_id: Option<String> = None;
        if let Some(aname) = &album_name {
            let anorm = name_norm(aname);
            let aanorm = album_artist.as_deref().map(name_norm).unwrap_or_default();
            let existing: Option<String> = tx
                .query_row("SELECT id FROM albums WHERE name_norm = ?1 AND album_artist_norm = ?2", params![anorm, aanorm], |r| r.get(0))
                .optional()?;
            let id = match existing {
                Some(id) => {
                    // Refresh cover (only when this track has one), year (only when
                    // provided) and pinyin (only when non-empty); keep canonical name.
                    tx.execute(
                        "UPDATE albums SET cover_id = COALESCE(?1, cover_id), year = COALESCE(?2, year), pinyin = CASE WHEN ?3 <> '' THEN ?3 ELSE pinyin END WHERE id = ?4",
                        params![cover_id, new_track.year, album_pinyin, id],
                    )?;
                    id
                }
                None => {
                    let id = AlbumId::new().0;
                    tx.execute(
                        "INSERT INTO albums (id, name, name_norm, album_artist, album_artist_norm, year, cover_id, pinyin) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        params![id, aname, anorm, album_artist, aanorm, new_track.year, cover_id, album_pinyin],
                    )?;
                    id
                }
            };
            album_id = Some(id);
        }

        // --- resolve / create genres ---
        let mut genre_ids: Vec<String> = Vec::with_capacity(genre_names.len());
        for gname in &genre_names {
            let norm = name_norm(gname);
            let existing: Option<String> = tx.query_row("SELECT id FROM genres WHERE name_norm = ?1", params![norm], |r| r.get(0)).optional()?;
            let id = match existing {
                Some(id) => id,
                None => {
                    let id = GenreId::new().0;
                    tx.execute("INSERT INTO genres (id, name, name_norm) VALUES (?1, ?2, ?3)", params![id, gname, norm])?;
                    id
                }
            };
            genre_ids.push(id);
        }

        // --- insert or update the track row ---
        let existing_track: Option<(String, String)> = tx
            .query_row("SELECT id, availability FROM tracks WHERE file_path = ?1", params![file_path], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let media_kind = aero_core::classify_media_kind(&file_path, duration_i.max(0) as u64, &title);
        let (track_id, created, restored): (String, bool, bool) = match existing_track {
            Some((id, old_availability)) => {
                let restored = old_availability != "available";
                tx.execute(
                    "UPDATE tracks SET title = ?1, album_id = ?2, album_artist = ?3, track_no = ?4, disc_no = ?5, year = ?6, duration_ms = ?7, bitrate_kbps = ?8, sample_rate_hz = ?9, channels = ?10, format = ?11, folder_id = ?12, file_size = ?13, mtime_ns = ?14, cover_id = ?15, lyrics_available = ?16, availability = 'available', availability_reason = NULL, tag_encoding = ?17, title_pinyin = ?18, title_initials = ?19, artist_pinyin = ?20, artist_initials = ?21, album_pinyin = ?22, rg_track_gain_db = ?23, rg_track_peak = ?24, rg_album_gain_db = ?25, rg_album_peak = ?26, media_kind = ?27 WHERE id = ?28",
                    params![
                        title,
                        album_id,
                        album_artist,
                        new_track.track_no.map(i64::from),
                        new_track.disc_no.map(i64::from),
                        new_track.year,
                        duration_i,
                        new_track.bitrate_kbps.map(i64::from),
                        new_track.sample_rate_hz.map(i64::from),
                        new_track.channels.map(i64::from),
                        format,
                        new_track.folder_id.0,
                        file_size_for_db,
                        new_track.mtime_ns,
                        cover_id,
                        lyrics_available,
                        tag_encoding,
                        title_pinyin,
                        title_initials,
                        artist_pinyin,
                        artist_initials,
                        album_pinyin,
                        new_track.rg_track_gain_db,
                        new_track.rg_track_peak,
                        new_track.rg_album_gain_db,
                        new_track.rg_album_peak,
                        media_kind,
                        id,
                    ],
                )?;
                (id, false, restored)
            }
            None => {
                let id = TrackId::new().0;
                tx.execute(
                    "INSERT INTO tracks (id, title, album_id, album_artist, track_no, disc_no, year, duration_ms, bitrate_kbps, sample_rate_hz, channels, format, file_path, folder_id, file_size, mtime_ns, cover_id, lyrics_available, availability, availability_reason, play_count, played_ms, date_added_ms, last_played_at_ms, source_id, tag_encoding, content_hash, title_pinyin, title_initials, artist_pinyin, artist_initials, album_pinyin, rg_track_gain_db, rg_track_peak, rg_album_gain_db, rg_album_peak, media_kind) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, 'available', NULL, 0, 0, ?19, NULL, 'src_local', ?20, NULL, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30)",
                    params![
                        id,
                        title,
                        album_id,
                        album_artist,
                        new_track.track_no.map(i64::from),
                        new_track.disc_no.map(i64::from),
                        new_track.year,
                        duration_i,
                        new_track.bitrate_kbps.map(i64::from),
                        new_track.sample_rate_hz.map(i64::from),
                        new_track.channels.map(i64::from),
                        format,
                        file_path,
                        new_track.folder_id.0,
                        file_size_for_db,
                        new_track.mtime_ns,
                        cover_id,
                        lyrics_available,
                        now_ms,
                        tag_encoding,
                        title_pinyin,
                        title_initials,
                        artist_pinyin,
                        artist_initials,
                        album_pinyin,
                        new_track.rg_track_gain_db,
                        new_track.rg_track_peak,
                        new_track.rg_album_gain_db,
                        new_track.rg_album_peak,
                        media_kind,
                    ],
                )?;
                (id, true, false)
            }
        };

        // --- rebuild track_artists (role 'artist' in order, then album_artist) ---
        tx.execute("DELETE FROM track_artists WHERE track_id = ?1", params![track_id])?;
        for (pos, aid) in artist_ids.iter().enumerate() {
            tx.execute(
                "INSERT INTO track_artists (track_id, artist_id, role, position) VALUES (?1, ?2, 'artist', ?3)",
                params![track_id, aid, pos as i64],
            )?;
        }
        if let Some(aa) = &album_artist {
            let norm = name_norm(aa);
            let existing: Option<String> = tx.query_row("SELECT id FROM artists WHERE name_norm = ?1", params![norm], |r| r.get(0)).optional()?;
            let aid = match existing {
                Some(id) => id,
                None => {
                    let id = ArtistId::new().0;
                    let fallback = aa.to_lowercase();
                    tx.execute(
                        "INSERT INTO artists (id, name, name_norm, pinyin, initials) VALUES (?1, ?2, ?3, ?4, ?4)",
                        params![id, aa, norm, fallback],
                    )?;
                    id
                }
            };
            tx.execute(
                "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role, position) VALUES (?1, ?2, 'album_artist', ?3)",
                params![track_id, aid, artist_ids.len() as i64],
            )?;
        }

        // --- rebuild track_genres ---
        tx.execute("DELETE FROM track_genres WHERE track_id = ?1", params![track_id])?;
        for (pos, gid) in genre_ids.iter().enumerate() {
            tx.execute("INSERT INTO track_genres (track_id, genre_id, position) VALUES (?1, ?2, ?3)", params![track_id, gid, pos as i64])?;
        }

        // --- rebuild lyrics ---
        let old_offset: Option<i64> = tx.query_row("SELECT offset_ms FROM lyrics WHERE track_id = ?1", params![track_id], |r| r.get(0)).optional()?;
        tx.execute("DELETE FROM lyrics WHERE track_id = ?1", params![track_id])?;
        if let Some(l) = lyrics_to_store {
            let source = lyrics_source_to_str(l.source);
            let lines_json = serde_json::to_string(&l.lines)?;
            let translations_json = serde_json::to_string(&l.translations)?;
            let raw_lines_json = match &l.raw_lines {
                Some(raw) => Some(serde_json::to_string(raw)?),
                None => None,
            };
            let offset_ms = old_offset.unwrap_or(l.offset_ms);
            let synced: i64 = if l.synced { 1 } else { 0 };
            tx.execute(
                "INSERT INTO lyrics (track_id, source, synced, lines_json, updated_at_ms, translations_json, raw_lines_json, encoding, offset_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![track_id, source, synced, lines_json, now_ms, translations_json, raw_lines_json, l.encoding, offset_ms],
            )?;
        }

        // --- garbage-collect artists / genres / albums that no track references ---
        // (RESTRICT foreign keys guarantee these DELETEs can never orphan a live
        // relation; user data like favorites / playlists / history points at
        // tracks, never at artists / albums / genres.)
        tx.execute("DELETE FROM artists WHERE NOT EXISTS (SELECT 1 FROM track_artists ta WHERE ta.artist_id = artists.id)", [])?;
        tx.execute("DELETE FROM genres WHERE NOT EXISTS (SELECT 1 FROM track_genres tg WHERE tg.genre_id = genres.id)", [])?;
        tx.execute("DELETE FROM albums WHERE NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = albums.id)", [])?;

        tx.commit()?;
        Ok(UpsertOutcome { track_id: TrackId::from_raw(track_id), created, restored })
    }

    /// Mark tracks unavailable (`offline` / `missing` / `unreadable`).
    ///
    /// Only `availability` and `availability_reason` change; **no** track row or
    /// association is ever deleted. Runs in one transaction. Ids that do not
    /// exist are ignored. A reason that is empty, or an `availability` of
    /// `Available`, stores `NULL` as the reason. Returns the number of existing
    /// track rows updated.
    pub fn mark_tracks_unavailable(&mut self, track_ids: &[TrackId], availability: Availability, reason: &str) -> Result<u32, StoreError> {
        if track_ids.is_empty() {
            return Ok(0);
        }
        let availability_str = availability.as_str();
        let reason_opt: Option<&str> = if availability == Availability::Available || reason.is_empty() { None } else { Some(reason) };
        let tx = self.write_tx()?;
        let mut updated: u32 = 0;
        {
            let mut stmt = tx.prepare("UPDATE tracks SET availability = ?1, availability_reason = ?2 WHERE id = ?3")?;
            for id in track_ids {
                updated += stmt.execute(params![availability_str, reason_opt, id.0])? as u32;
            }
        }
        tx.commit()?;
        Ok(updated)
    }
}

// ===========================================================================
// 3. Track reads
// ===========================================================================

const TRACK_SELECT: &str = "SELECT t.id AS id, t.title AS title, t.album_id AS album_id, al.name AS album_name, t.album_artist AS album_artist, t.track_no AS track_no, t.disc_no AS disc_no, t.year AS year, t.duration_ms AS duration_ms, t.bitrate_kbps AS bitrate_kbps, t.sample_rate_hz AS sample_rate_hz, t.channels AS channels, t.format AS format, t.media_kind AS media_kind, t.file_path AS file_path, t.folder_id AS folder_id, t.file_size AS file_size, t.cover_id AS cover_id, c.mime AS cover_mime, c.byte_size AS cover_byte_size, c.width AS cover_width, c.height AS cover_height, t.lyrics_available AS lyrics_available, t.availability AS availability, t.availability_reason AS availability_reason, t.play_count AS play_count, t.played_ms AS played_ms, t.date_added_ms AS date_added_ms, t.last_played_at_ms AS last_played_at_ms, t.source_id AS source_id, t.tag_encoding AS tag_encoding, EXISTS (SELECT 1 FROM favorites f WHERE f.track_id = t.id) AS favorite FROM tracks t LEFT JOIN albums al ON al.id = t.album_id LEFT JOIN covers c ON c.id = t.cover_id";

fn parse_track_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Track> {
    let album_id: Option<String> = row.get("album_id")?;
    let album_name: Option<String> = row.get("album_name")?;
    let album = match (album_id, album_name) {
        (Some(id), Some(name)) => Some(AlbumRef { id: AlbumId::from_raw(id), name }),
        _ => None,
    };
    let cover = track_cover_fields(row)?;
    let availability_text: String = row.get("availability")?;
    Ok(Track {
        id: TrackId::from_raw(row.get::<_, String>("id")?),
        title: row.get("title")?,
        artists: Vec::new(),
        album,
        album_artist: row.get("album_artist")?,
        genres: Vec::new(),
        track_no: row.get::<_, Option<i64>>("track_no")?.map(|v| v.max(0) as u32),
        disc_no: row.get::<_, Option<i64>>("disc_no")?.map(|v| v.max(0) as u32),
        year: row.get::<_, Option<i64>>("year")?.map(|v| v as i32),
        duration_ms: row.get::<_, i64>("duration_ms")?.max(0) as u64,
        bitrate_kbps: row.get::<_, Option<i64>>("bitrate_kbps")?.map(|v| v.max(0) as u32),
        sample_rate_hz: row.get::<_, Option<i64>>("sample_rate_hz")?.map(|v| v.max(0) as u32),
        channels: row.get::<_, Option<i64>>("channels")?.map(|v| v.max(0) as u16),
        format: row.get("format")?,
        media_kind: {
            let stored: String = row.get("media_kind")?;
            if stored.is_empty() {
                let fp: String = row.get("file_path")?;
                let ttl: String = row.get("title")?;
                let dur = row.get::<_, i64>("duration_ms")?.max(0) as u64;
                aero_core::classify_media_kind(&fp, dur, &ttl).to_string()
            } else { stored }
        },
        file_path: row.get("file_path")?,
        folder_id: FolderId::from_raw(row.get::<_, String>("folder_id")?),
        file_size: row.get::<_, i64>("file_size")?.max(0) as u64,
        cover,
        lyrics_available: row.get::<_, i64>("lyrics_available")? != 0,
        availability: availability_from_str(&availability_text),
        availability_reason: row.get("availability_reason")?,
        play_count: row.get::<_, i64>("play_count")?.max(0) as u32,
        played_ms: row.get::<_, i64>("played_ms")?.max(0) as u64,
        favorite: row.get::<_, i64>("favorite")? != 0,
        date_added_ms: row.get("date_added_ms")?,
        last_played_at_ms: row.get("last_played_at_ms")?,
        source_id: row.get("source_id")?,
        tag_encoding: row.get("tag_encoding")?,
    })
}

impl Store {
    /// Fill `artists` (role = 'artist', in `position` order) and `genres` (in
    /// `position` order) for already-parsed tracks using batched queries.
    fn hydrate_tracks(&self, mut tracks: Vec<Track>) -> Result<Vec<Track>, StoreError> {
        if tracks.is_empty() {
            return Ok(tracks);
        }
        let ids: Vec<String> = tracks.iter().map(|t| t.id.0.clone()).collect();
        let mut artist_map: HashMap<String, Vec<ArtistRef>> = HashMap::new();
        let mut genre_map: HashMap<String, Vec<GenreRef>> = HashMap::new();
        for chunk in ids.chunks(400) {
            let ph = placeholders(chunk.len());
            let sql = format!(
                "SELECT ta.track_id AS track_id, ar.id AS id, ar.name AS name FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id WHERE ta.role = 'artist' AND ta.track_id IN ({ph}) ORDER BY ta.track_id ASC, ta.position ASC, ar.name ASC"
            );
            {
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                    Ok((
                        r.get::<_, String>("track_id")?,
                        ArtistRef { id: ArtistId::from_raw(r.get::<_, String>("id")?), name: r.get::<_, String>("name")? },
                    ))
                })?;
                for row in rows {
                    let (tid, artist) = row?;
                    artist_map.entry(tid).or_default().push(artist);
                }
            }
            let sql = format!(
                "SELECT tg.track_id AS track_id, g.id AS id, g.name AS name FROM track_genres tg JOIN genres g ON g.id = tg.genre_id WHERE tg.track_id IN ({ph}) ORDER BY tg.track_id ASC, tg.position ASC, g.name ASC"
            );
            {
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                    Ok((
                        r.get::<_, String>("track_id")?,
                        GenreRef { id: GenreId::from_raw(r.get::<_, String>("id")?), name: r.get::<_, String>("name")? },
                    ))
                })?;
                for row in rows {
                    let (tid, genre) = row?;
                    genre_map.entry(tid).or_default().push(genre);
                }
            }
        }
        for t in tracks.iter_mut() {
            if let Some(v) = artist_map.remove(&t.id.0) {
                t.artists = v;
            }
            if let Some(v) = genre_map.remove(&t.id.0) {
                t.genres = v;
            }
        }
        Ok(tracks)
    }

    /// Hydrate complete tracks for the given ids, keyed by raw id. Order of the
    /// result map is unspecified; callers re-order from their id list.
    fn load_tracks_by_ids(&self, ids: &[TrackId]) -> Result<HashMap<String, Track>, StoreError> {
        let mut unique: Vec<String> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for id in ids {
            if seen.insert(id.0.as_str()) {
                unique.push(id.0.clone());
            }
        }
        let mut tracks: Vec<Track> = Vec::with_capacity(unique.len());
        for chunk in unique.chunks(400) {
            let sql = format!("{TRACK_SELECT} WHERE t.id IN ({})", placeholders(chunk.len()));
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), parse_track_row)?;
            for r in rows {
                tracks.push(r?);
            }
        }
        let hydrated = self.hydrate_tracks(tracks)?;
        Ok(hydrated.into_iter().map(|t| (t.id.0.clone(), t)).collect())
    }

    /// Complete track by id, or `None`.
    pub fn get_track(&self, id: &TrackId) -> Result<Option<Track>, StoreError> {
        let mut map = self.load_tracks_by_ids(std::slice::from_ref(id))?;
        Ok(map.remove(&id.0))
    }

    /// Complete tracks for `ids`, in the **same order as the input** (`None` for
    /// ids that do not exist). Duplicate ids are allowed.
    pub fn get_tracks(&self, ids: &[TrackId]) -> Result<Vec<Option<Track>>, StoreError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut map = self.load_tracks_by_ids(ids)?;
        Ok(ids.iter().map(|id| map.remove(&id.0)).collect())
    }

    /// Filtered / sorted / paginated track listing (`library.listTracks`).
    ///
    /// * `filter`: `artist_id` matches any artist role link (track artist or
    ///   album artist, same as [`Store::list_artist_tracks`]); `album_id`,
    ///   `genre_id`, `folder_id` are exact id matches; `favorites_only` requires
    ///   a favorites row; `include_unavailable = false` restricts to
    ///   `availability = 'available'`. All active conditions are AND-ed.
    ///   Offline / missing tracks are included by default (`LibraryFilter::default`).
    /// * `sort`: Title / Artist / Album use case-insensitive collation; Artist
    ///   uses the first track artist then `album_artist`; Album uses the album
    ///   name; `LastPlayed` always places never-played tracks last, then orders
    ///   by `last_played_at_ms` in the requested direction. Every sort is
    ///   stabilised by `id ASC`.
    /// * `Page.total` ignores offset/limit; `offset` beyond the end yields an
    ///   empty `items`; `limit = 0` yields an empty `items` with the real total.
    pub fn page_tracks(&self, query: &TrackQuery) -> Result<Page<Track>, StoreError> {
        let filter = build_filter(&query.filter);
        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM tracks t{}", filter.sql),
            rusqlite::params_from_iter(filter.params.iter()),
            |r| r.get(0),
        )?;
        let order = order_clause(query.sort, query.order);
        let sql = format!(
            "SELECT t.id AS id FROM tracks t LEFT JOIN albums al ON al.id = t.album_id{} ORDER BY {order} LIMIT ? OFFSET ?",
            filter.sql
        );
        let mut params: Vec<rusqlite::types::Value> = filter.params.clone();
        params.push(rusqlite::types::Value::Integer(query.limit as i64));
        params.push(rusqlite::types::Value::Integer(query.offset as i64));
        let ids: Vec<TrackId> = {
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| r.get::<_, String>("id"))?;
            let mut ids = Vec::new();
            for r in rows {
                ids.push(TrackId::from_raw(r?));
            }
            ids
        };
        let items = self.ordered_tracks(&ids)?;
        Ok(Page { total: total.max(0) as u32, offset: query.offset, limit: query.limit, items })
    }

    fn ordered_tracks(&self, ids: &[TrackId]) -> Result<Vec<Track>, StoreError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut map = self.load_tracks_by_ids(ids)?;
        Ok(ids.iter().filter_map(|id| map.remove(&id.0)).collect())
    }

    /// Full-text library search (`library.search`).
    ///
    /// * The query is trimmed and split on whitespace; **every** term must match
    ///   (AND), and each term may match **any** of: track title, album name,
    ///   album artist, track artists' names, genre names, `title_pinyin`,
    ///   `title_initials`, `artist_pinyin`, `artist_initials`, `album_pinyin`,
    ///   artists' `pinyin` / `initials`, albums' `pinyin`. Matching is
    ///   case-insensitive for ASCII (`LIKE`) and substring-based; `%`, `_` and
    ///   `\` in the query are treated literally (escaped `LIKE`).
    /// * Ranking: title exact match first, then title prefix matches, then
    ///   pinyin / initials exact-or-prefix matches, then all other matches;
    ///   ties are ordered by title (case-insensitive) then id. Offline / missing
    ///   tracks participate in search.
    /// * An empty / whitespace-only query returns an empty page with `total = 0`.
    ///   `total` counts all matches ignoring offset/limit; offset/limit are echoed.
    pub fn search_tracks(&self, query: &str, limit: u32, offset: u32) -> Result<Page<Track>, StoreError> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Page::empty(offset, limit));
        }
        let from = "FROM tracks t LEFT JOIN albums al ON al.id = t.album_id";
        let mut conds: Vec<String> = Vec::new();
        let mut params: Vec<rusqlite::types::Value> = Vec::new();
        for term in q.split_whitespace() {
            let pat = format!("%{}%", escape_like(term));
            let mut ors: Vec<String> = Vec::new();
            for col in ["t.title", "t.album_artist", "t.title_pinyin", "t.title_initials", "t.artist_pinyin", "t.artist_initials", "t.album_pinyin", "al.name", "al.pinyin"] {
                ors.push(format!("{col} LIKE ? ESCAPE '\\'"));
                params.push(rusqlite::types::Value::Text(pat.clone()));
            }
            ors.push("EXISTS (SELECT 1 FROM track_artists ta_s JOIN artists ar_s ON ar_s.id = ta_s.artist_id WHERE ta_s.track_id = t.id AND (ar_s.name LIKE ? ESCAPE '\\' OR ar_s.pinyin LIKE ? ESCAPE '\\' OR ar_s.initials LIKE ? ESCAPE '\\'))".to_string());
            for _ in 0..3 {
                params.push(rusqlite::types::Value::Text(pat.clone()));
            }
            ors.push("EXISTS (SELECT 1 FROM track_genres tg_s JOIN genres g_s ON g_s.id = tg_s.genre_id WHERE tg_s.track_id = t.id AND g_s.name LIKE ? ESCAPE '\\')".to_string());
            params.push(rusqlite::types::Value::Text(pat.clone()));
            conds.push(format!("({})", ors.join(" OR ")));
        }
        let where_sql = conds.join(" AND ");
        let total: i64 = self.conn.query_row(&format!("SELECT COUNT(*) {from} WHERE {where_sql}"), rusqlite::params_from_iter(params.iter()), |r| r.get(0))?;

        let q_lower = q.to_lowercase();
        let q_esc = escape_like(&q_lower);
        let prefix = format!("{q_esc}%");
        let mut all_params = params;
        for v in [q_lower.clone(), prefix.clone(), q_lower.clone(), q_lower.clone(), prefix.clone(), prefix.clone()] {
            all_params.push(rusqlite::types::Value::Text(v));
        }
        all_params.push(rusqlite::types::Value::Integer(limit as i64));
        all_params.push(rusqlite::types::Value::Integer(offset as i64));
        let sql = format!(
            "SELECT t.id AS id {from} WHERE {where_sql} ORDER BY CASE WHEN lower(t.title) = ? THEN 0 WHEN lower(t.title) LIKE ? ESCAPE '\\' THEN 1 WHEN lower(t.title_pinyin) = ? OR lower(t.title_initials) = ? OR lower(t.title_pinyin) LIKE ? ESCAPE '\\' OR lower(t.title_initials) LIKE ? ESCAPE '\\' THEN 2 ELSE 3 END ASC, t.title COLLATE NOCASE ASC, t.id ASC LIMIT ? OFFSET ?"
        );
        let ids: Vec<TrackId> = {
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(all_params.iter()), |r| r.get::<_, String>("id"))?;
            let mut ids = Vec::new();
            for r in rows {
                ids.push(TrackId::from_raw(r?));
            }
            ids
        };
        let items = self.ordered_tracks(&ids)?;
        Ok(Page { total: total.max(0) as u32, offset, limit, items })
    }
}

/// WHERE clause + positional parameters for a [`LibraryFilter`] over alias `t`
/// (`tracks`). The returned `sql` is either empty or starts with `" WHERE "`.
struct FilterSql {
    sql: String,
    params: Vec<rusqlite::types::Value>,
}

fn build_filter(filter: &LibraryFilter) -> FilterSql {
    use rusqlite::types::Value;
    let mut conds: Vec<String> = Vec::new();
    let mut params: Vec<Value> = Vec::new();
    if let Some(artist) = &filter.artist_id {
        conds.push("EXISTS (SELECT 1 FROM track_artists ta_f WHERE ta_f.track_id = t.id AND ta_f.artist_id = ?)".to_string());
        params.push(Value::Text(artist.clone()));
    }
    if let Some(album) = &filter.album_id {
        conds.push("t.album_id = ?".to_string());
        params.push(Value::Text(album.clone()));
    }
    if let Some(genre) = &filter.genre_id {
        conds.push("EXISTS (SELECT 1 FROM track_genres tg_f WHERE tg_f.track_id = t.id AND tg_f.genre_id = ?)".to_string());
        params.push(Value::Text(genre.clone()));
    }
    if let Some(folder) = &filter.folder_id {
        conds.push("t.folder_id = ?".to_string());
        params.push(Value::Text(folder.clone()));
    }
    if filter.favorites_only {
        conds.push("EXISTS (SELECT 1 FROM favorites f_f WHERE f_f.track_id = t.id)".to_string());
    }
    if let Some(kind) = &filter.media_kind {
        conds.push("t.media_kind = ?".to_string());
        params.push(Value::Text(kind.clone()));
    }
    if !filter.include_unavailable {
        conds.push("t.availability = 'available'".to_string());
    }
    let sql = if conds.is_empty() { String::new() } else { format!(" WHERE {}", conds.join(" AND ")) };
    FilterSql { sql, params }
}

fn order_clause(sort: SortField, order: SortOrder) -> String {
    let dir = match order {
        SortOrder::Asc => "ASC",
        SortOrder::Desc => "DESC",
    };
    let expr = match sort {
        SortField::Title => format!("t.title COLLATE NOCASE {dir}"),
        SortField::Artist => format!(
            "COALESCE((SELECT ar_s.name FROM track_artists ta_s JOIN artists ar_s ON ar_s.id = ta_s.artist_id WHERE ta_s.track_id = t.id AND ta_s.role = 'artist' ORDER BY ta_s.position ASC, ar_s.name ASC LIMIT 1), t.album_artist, '') COLLATE NOCASE {dir}"
        ),
        SortField::Album => format!("COALESCE(al.name, '') COLLATE NOCASE {dir}"),
        SortField::DateAdded => format!("t.date_added_ms {dir}"),
        SortField::PlayCount => format!("t.play_count {dir}"),
        // Never-played tracks always sort last, independent of direction.
        SortField::LastPlayed => format!("(t.last_played_at_ms IS NULL) ASC, t.last_played_at_ms {dir}"),
        SortField::Duration => format!("t.duration_ms {dir}"),
    };
    format!("{expr}, t.id ASC")
}

// ===========================================================================
// 4. Albums / artists / genres / aggregate stats
// ===========================================================================

const ALBUM_BASE_SELECT: &str = "SELECT al.id AS id, al.name AS name, al.album_artist AS album_artist, al.year AS year, c.id AS cover_id, c.mime AS cover_mime, c.byte_size AS cover_byte_size, c.width AS cover_width, c.height AS cover_height FROM albums al LEFT JOIN covers c ON c.id = al.cover_id";

const ALBUM_ORDER: &str = "COALESCE(al.album_artist_norm, '') COLLATE NOCASE ASC, al.name COLLATE NOCASE ASC, al.id ASC";

fn parse_album_base_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Album> {
    let cover = track_cover_fields(row)?;
    Ok(Album {
        id: AlbumId::from_raw(row.get::<_, String>("id")?),
        name: row.get("name")?,
        album_artist: row.get("album_artist")?,
        year: row.get::<_, Option<i64>>("year")?.map(|v| v as i32),
        cover,
        track_count: 0,
        duration_ms: 0,
        artists: Vec::new(),
        disc_count: Some(1),
    })
}

impl Store {
    fn album_query(&self, where_sql: &str, order_sql: &str, tail_sql: &str, params: &[String]) -> Result<Vec<Album>, StoreError> {
        let sql = format!("{ALBUM_BASE_SELECT} {where_sql} ORDER BY {order_sql} {tail_sql}");
        let mut albums: Vec<Album> = {
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(params.iter()), parse_album_base_row)?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            out
        };
        if !albums.is_empty() {
            let ids: Vec<String> = albums.iter().map(|a| a.id.0.clone()).collect();
            let mut stats_map: HashMap<String, (u32, u64, u32)> = HashMap::new();
            for chunk in ids.chunks(400) {
                let sql = format!(
                    "SELECT t.album_id AS album_id, \
                     SUM(CASE WHEN t.availability = 'available' THEN 1 ELSE 0 END) AS track_count, \
                     COALESCE(SUM(CASE WHEN t.availability = 'available' THEN t.duration_ms ELSE 0 END), 0) AS duration_ms, \
                     COUNT(DISTINCT COALESCE(t.disc_no, 1)) AS disc_count \
                     FROM tracks t WHERE t.album_id IN ({}) GROUP BY t.album_id",
                    placeholders(chunk.len())
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                    Ok((
                        r.get::<_, String>("album_id")?,
                        r.get::<_, i64>("track_count")?.max(0) as u32,
                        r.get::<_, i64>("duration_ms")?.max(0) as u64,
                        r.get::<_, i64>("disc_count")?.max(1) as u32,
                    ))
                })?;
                for row in rows {
                    let (aid, tc, dur, dc) = row?;
                    stats_map.insert(aid, (tc, dur, dc));
                }
            }
            for album in albums.iter_mut() {
                if let Some(&(tc, dur, dc)) = stats_map.get(&album.id.0) {
                    album.track_count = tc;
                    album.duration_ms = dur;
                    album.disc_count = Some(dc);
                }
            }
        }
        self.attach_album_artists(&mut albums)?;
        Ok(albums)
    }

    /// Attach `Album.artists`: every distinct artist (track artist or album
    /// artist role) linked to any track of the album, ordered by name.
    fn attach_album_artists(&self, albums: &mut [Album]) -> Result<(), StoreError> {
        if albums.is_empty() {
            return Ok(());
        }
        let ids: Vec<String> = albums.iter().map(|a| a.id.0.clone()).collect();
        let mut map: HashMap<String, Vec<ArtistRef>> = HashMap::new();
        for chunk in ids.chunks(400) {
            let sql = format!(
                "SELECT DISTINCT t.album_id AS album_id, ar.id AS artist_id, ar.name AS artist_name FROM tracks t JOIN track_artists ta ON ta.track_id = t.id JOIN artists ar ON ar.id = ta.artist_id WHERE t.album_id IN ({}) ORDER BY t.album_id ASC, ar.name COLLATE NOCASE ASC, ar.id ASC",
                placeholders(chunk.len())
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                Ok((
                    r.get::<_, String>("album_id")?,
                    ArtistRef { id: ArtistId::from_raw(r.get::<_, String>("artist_id")?), name: r.get::<_, String>("artist_name")? },
                ))
            })?;
            for row in rows {
                let (aid, artist) = row?;
                map.entry(aid).or_default().push(artist);
            }
        }
        for album in albums.iter_mut() {
            if let Some(v) = map.remove(&album.id.0) {
                album.artists = v;
            }
        }
        Ok(())
    }

    /// Paginated albums ordered by album artist, then album name
    /// (case-insensitive), then id. `track_count` / `duration_ms` count only
    /// **available** tracks; `artists` lists every linked artist (all roles);
    /// `cover` comes from `albums.cover_id`.
    pub fn list_albums(&self, offset: u32, limit: u32) -> Result<Page<Album>, StoreError> {
        let total: i64 = self.conn.query_row("SELECT COUNT(*) FROM albums", [], |r| r.get(0))?;
        let tail = format!("LIMIT {} OFFSET {}", limit as i64, offset as i64);
        let items = self.album_query("", ALBUM_ORDER, &tail, &[])?;
        Ok(Page { total: total.max(0) as u32, offset, limit, items })
    }

    /// Single album by id (same assembly as [`Store::list_albums`]).
    pub fn get_album(&self, id: &AlbumId) -> Result<Option<Album>, StoreError> {
        let mut albums = self.album_query("WHERE al.id = ?", ALBUM_ORDER, "", std::slice::from_ref(&id.0))?;
        Ok(albums.pop())
    }

    /// Tracks of an album ordered by disc number (`NULL` treated as disc 1),
    /// then track number (`NULL` last), then title (case-insensitive), then id.
    /// Includes unavailable tracks.
    pub fn list_album_tracks(&self, album_id: &AlbumId) -> Result<Vec<Track>, StoreError> {
        let ids: Vec<TrackId> = {
            let mut stmt = self.conn.prepare(
                "SELECT t.id AS id FROM tracks t WHERE t.album_id = ?1 ORDER BY COALESCE(t.disc_no, 1) ASC, (t.track_no IS NULL) ASC, COALESCE(t.track_no, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC",
            )?;
            let rows = stmt.query_map(params![album_id.0], |r| r.get::<_, String>("id"))?;
            let mut ids = Vec::new();
            for r in rows {
                ids.push(TrackId::from_raw(r?));
            }
            ids
        };
        self.ordered_tracks(&ids)
    }

    fn artist_cover(&self, artist_id: &str) -> Result<Option<CoverRef>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id AS id, c.mime AS mime, c.byte_size AS byte_size, c.width AS width, c.height AS height FROM track_artists ta JOIN tracks t ON t.id = ta.track_id JOIN covers c ON c.id = t.cover_id WHERE ta.artist_id = ?1 AND t.availability = 'available' ORDER BY (t.album_id IS NULL) ASC, t.album_id ASC, COALESCE(t.disc_no, 1) ASC, COALESCE(t.track_no, 0) ASC, t.id ASC LIMIT 1",
        )?;
        let cover = stmt
            .query_row(params![artist_id], |r| {
                Ok(CoverRef {
                    id: CoverId::from_raw(r.get::<_, String>("id")?),
                    mime: r.get("mime")?,
                    byte_size: r.get::<_, i64>("byte_size")?.max(0) as u64,
                    width: r.get::<_, Option<i64>>("width")?.map(|v| v.max(0) as u32),
                    height: r.get::<_, Option<i64>>("height")?.map(|v| v.max(0) as u32),
                })
            })
            .optional()?;
        Ok(cover)
    }

    fn artist_query(&self, where_sql: &str, tail_sql: &str, params: &[String]) -> Result<Vec<Artist>, StoreError> {
        let sql = format!(
            "SELECT ar.id AS id, ar.name AS name FROM artists ar {where_sql} ORDER BY ar.name COLLATE NOCASE ASC, ar.id ASC {tail_sql}"
        );
        let mut artists: Vec<Artist> = {
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| {
                Ok(Artist {
                    id: ArtistId::from_raw(r.get::<_, String>("id")?),
                    name: r.get("name")?,
                    album_count: 0,
                    track_count: 0,
                    cover: None,
                })
            })?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            out
        };
        if artists.is_empty() {
            return Ok(artists);
        }
        let ids: Vec<String> = artists.iter().map(|a| a.id.0.clone()).collect();
        let mut counts: HashMap<String, (u32, u32)> = HashMap::new();
        let mut covers: HashMap<String, CoverRef> = HashMap::new();
        for chunk in ids.chunks(400) {
            let ph = placeholders(chunk.len());
            {
                // `CROSS JOIN` is intentional: it pins the join order so SQLite
                // drives from the requested artist ids (covering index on
                // track_artists) instead of scanning every available track and
                // probing track_artists per track. The latter plan made a
                // 1,000-artist page take ~10 s on a 50k library.
                let sql = format!(
                    "SELECT ta.artist_id AS artist_id, \
                     COUNT(DISTINCT t.id) AS track_count, \
                     COUNT(DISTINCT t.album_id) AS album_count \
                     FROM track_artists ta \
                     CROSS JOIN tracks t ON t.id = ta.track_id \
                     WHERE ta.artist_id IN ({ph}) AND t.availability = 'available' \
                     GROUP BY ta.artist_id"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                    Ok((
                        r.get::<_, String>("artist_id")?,
                        r.get::<_, i64>("track_count")?.max(0) as u32,
                        r.get::<_, i64>("album_count")?.max(0) as u32,
                    ))
                })?;
                for row in rows {
                    let (aid, tc, ac) = row?;
                    counts.insert(aid, (tc, ac));
                }
            }
            {
                // Same planner guard as the counts query above: walk only the
                // covered tracks of the requested artists (and their covers),
                // not the whole library. Output is identical: earliest
                // available covered track in album/disc/track order per artist.
                let sql = format!(
                    "SELECT artist_id, cover_id, mime, byte_size, width, height FROM ( \
                       SELECT ta.artist_id AS artist_id, c.id AS cover_id, c.mime AS mime, c.byte_size AS byte_size, c.width AS width, c.height AS height, \
                              ROW_NUMBER() OVER (PARTITION BY ta.artist_id ORDER BY (t.album_id IS NULL) ASC, t.album_id ASC, COALESCE(t.disc_no, 1) ASC, COALESCE(t.track_no, 0) ASC, t.id ASC) AS rn \
                       FROM track_artists ta \
                       CROSS JOIN tracks t ON t.id = ta.track_id \
                       CROSS JOIN covers c ON c.id = t.cover_id \
                       WHERE ta.artist_id IN ({ph}) AND t.availability = 'available' \
                     ) WHERE rn = 1"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                    Ok((
                        r.get::<_, String>("artist_id")?,
                        CoverRef {
                            id: CoverId::from_raw(r.get::<_, String>("cover_id")?),
                            mime: r.get("mime")?,
                            byte_size: r.get::<_, i64>("byte_size")?.max(0) as u64,
                            width: r.get::<_, Option<i64>>("width")?.map(|v| v.max(0) as u32),
                            height: r.get::<_, Option<i64>>("height")?.map(|v| v.max(0) as u32),
                        },
                    ))
                })?;
                for row in rows {
                    let (aid, cov) = row?;
                    covers.insert(aid, cov);
                }
            }
        }
        for artist in artists.iter_mut() {
            if let Some(&(tc, ac)) = counts.get(&artist.id.0) {
                artist.track_count = tc;
                artist.album_count = ac;
            }
            artist.cover = covers.remove(&artist.id.0);
        }
        Ok(artists)
    }

    /// Paginated artists ordered by name (case-insensitive), then id.
    /// `track_count` = number of distinct **available** tracks linked to the
    /// artist (track or album artist role); `album_count` = distinct albums
    /// containing at least one available linked track; `cover` = cover of the
    /// first available linked track that has one.
    pub fn list_artists(&self, offset: u32, limit: u32) -> Result<Page<Artist>, StoreError> {
        let total: i64 = self.conn.query_row("SELECT COUNT(*) FROM artists", [], |r| r.get(0))?;
        let tail = format!("LIMIT {} OFFSET {}", limit as i64, offset as i64);
        let items = self.artist_query("", &tail, &[])?;
        Ok(Page { total: total.max(0) as u32, offset, limit, items })
    }

    /// Single artist by id (same assembly as [`Store::list_artists`]).
    pub fn get_artist(&self, id: &ArtistId) -> Result<Option<Artist>, StoreError> {
        let mut artists = self.artist_query("WHERE ar.id = ?", "", std::slice::from_ref(&id.0))?;
        Ok(artists.pop())
    }

    /// Tracks linked to an artist (track artist **or** album artist role),
    /// including unavailable ones, ordered by album grouping then disc / track
    /// number then title. Unknown artist → empty vec.
    pub fn list_artist_tracks(&self, artist_id: &ArtistId) -> Result<Vec<Track>, StoreError> {
        let ids: Vec<TrackId> = {
            let mut stmt = self.conn.prepare(
                "SELECT t.id AS id FROM tracks t LEFT JOIN albums al ON al.id = t.album_id WHERE EXISTS (SELECT 1 FROM track_artists ta WHERE ta.track_id = t.id AND ta.artist_id = ?1) ORDER BY COALESCE(al.album_artist_norm, '') COLLATE NOCASE ASC, COALESCE(al.name, '') COLLATE NOCASE ASC, COALESCE(t.disc_no, 1) ASC, (t.track_no IS NULL) ASC, COALESCE(t.track_no, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC",
            )?;
            let rows = stmt.query_map(params![artist_id.0], |r| r.get::<_, String>("id"))?;
            let mut ids = Vec::new();
            for r in rows {
                ids.push(TrackId::from_raw(r?));
            }
            ids
        };
        self.ordered_tracks(&ids)
    }

    /// Albums containing at least one track linked to the artist (either role),
    /// ordered like [`Store::list_albums`]; counts are available-only as there.
    pub fn list_artist_albums(&self, artist_id: &ArtistId) -> Result<Vec<Album>, StoreError> {
        self.album_query(
            "WHERE al.id IN (SELECT t.album_id FROM tracks t JOIN track_artists ta ON ta.track_id = t.id WHERE ta.artist_id = ? AND t.album_id IS NOT NULL)",
            ALBUM_ORDER,
            "",
            std::slice::from_ref(&artist_id.0),
        )
    }

    /// Genre by id (`radio.start` with `kind: "genre"`), or `None`.
    pub fn get_genre(&self, id: &GenreId) -> Result<Option<Genre>, StoreError> {
        let genre = self
            .conn
            .query_row("SELECT id, name FROM genres WHERE id = ?1", params![id.0], |r| {
                Ok(GenreRef { id: GenreId::from_raw(r.get::<_, String>("id")?), name: r.get::<_, String>("name")? })
            })
            .optional()?;
        Ok(genre)
    }

    /// Ids of **available** tracks matching `filter`, ordered by title
    /// (case-insensitive) then id. Used by `radio.start`; the service shuffles.
    /// `include_unavailable` in the filter is ignored (always available-only).
    pub fn list_available_track_ids(&self, filter: &LibraryFilter) -> Result<Vec<TrackId>, StoreError> {
        let mut f = build_filter(filter);
        if f.sql.is_empty() {
            f.sql = " WHERE t.availability = 'available'".to_string();
        } else {
            f.sql.push_str(" AND t.availability = 'available'");
        }
        let sql = format!("SELECT t.id AS id FROM tracks t{} ORDER BY t.title COLLATE NOCASE ASC, t.id ASC", f.sql);
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(f.params.iter()), |r| r.get::<_, String>("id"))?;
        let mut ids = Vec::new();
        for r in rows {
            ids.push(TrackId::from_raw(r?));
        }
        Ok(ids)
    }

    /// Aggregate library statistics (see [`LibraryStats`]). `total_duration_ms`
    /// sums available tracks only; `tracks` counts every track row.
    pub fn media_kind_counts(&self) -> Result<HashMap<String, u32>, StoreError> {
        let mut stmt = self.conn.prepare("SELECT media_kind, COUNT(*) AS n FROM tracks GROUP BY media_kind")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u32)))?;
        let mut out = HashMap::new();
        for r in rows { let (k, n) = r?; out.insert(k, n); }
        Ok(out)
    }

    pub fn library_stats(&self) -> Result<LibraryStats, StoreError> {
        self.conn
            .query_row(
                "SELECT \
                 (SELECT COUNT(*) FROM tracks) AS tracks, \
                 (SELECT COUNT(*) FROM tracks WHERE availability = 'available') AS available_tracks, \
                 (SELECT COUNT(*) FROM tracks WHERE availability = 'offline') AS offline_tracks, \
                 (SELECT COUNT(*) FROM tracks WHERE availability = 'missing') AS missing_tracks, \
                 (SELECT COUNT(*) FROM albums) AS albums, \
                 (SELECT COUNT(*) FROM artists) AS artists, \
                 (SELECT COUNT(*) FROM playlists) AS playlists, \
                 (SELECT COUNT(*) FROM favorites) AS favorites, \
                 (SELECT COALESCE(SUM(duration_ms), 0) FROM tracks WHERE availability = 'available') AS total_duration_ms",
                [],
                |r| {
                    Ok(LibraryStats {
                        tracks: r.get::<_, i64>("tracks")?.max(0) as u32,
                        available_tracks: r.get::<_, i64>("available_tracks")?.max(0) as u32,
                        offline_tracks: r.get::<_, i64>("offline_tracks")?.max(0) as u32,
                        missing_tracks: r.get::<_, i64>("missing_tracks")?.max(0) as u32,
                        albums: r.get::<_, i64>("albums")?.max(0) as u32,
                        artists: r.get::<_, i64>("artists")?.max(0) as u32,
                        playlists: r.get::<_, i64>("playlists")?.max(0) as u32,
                        favorites: r.get::<_, i64>("favorites")?.max(0) as u32,
                        total_duration_ms: r.get::<_, i64>("total_duration_ms")?.max(0) as u64,
                    })
                },
            )
            .map_err(Into::into)
    }
}

// ===========================================================================
// 5. Covers & lyrics
// ===========================================================================

const COVER_SELECT: &str = "SELECT id, mime, byte_size, width, height, cache_rel_path, created_at_ms, last_used_at_ms FROM covers";

fn parse_cover_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<CoverRecord> {
    Ok(CoverRecord {
        id: CoverId::from_raw(row.get::<_, String>("id")?),
        mime: row.get("mime")?,
        byte_size: row.get::<_, i64>("byte_size")?.max(0) as u64,
        width: row.get::<_, Option<i64>>("width")?.map(|v| v.max(0) as u32),
        height: row.get::<_, Option<i64>>("height")?.map(|v| v.max(0) as u32),
        cache_rel_path: row.get("cache_rel_path")?,
        created_at_ms: row.get("created_at_ms")?,
        last_used_at_ms: row.get("last_used_at_ms")?,
    })
}

impl Store {
    /// Cover metadata row by id, or `None`.
    pub fn cover_record(&self, id: &CoverId) -> Result<Option<CoverRecord>, StoreError> {
        let mut stmt = self.conn.prepare(&format!("{COVER_SELECT} WHERE id = ?1"))?;
        let rec = stmt.query_row(params![id.0], parse_cover_record).optional()?;
        Ok(rec)
    }

    /// Record usage of a cover at `now_ms` (`last_used_at_ms = now_ms`).
    /// Unknown cover → `NotFound`.
    pub fn touch_cover(&mut self, id: &CoverId, now_ms: i64) -> Result<(), StoreError> {
        let changed = self.conn.execute("UPDATE covers SET last_used_at_ms = ?1 WHERE id = ?2", params![now_ms, id.0])?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("cover {id}")));
        }
        Ok(())
    }

    /// Least-recently-used covers first (`last_used_at_ms ASC, created_at_ms ASC,
    /// id ASC`), at most `limit` rows. `limit = 0` → empty. Used by the scanner's
    /// cover-cache eviction to pick rows/files to delete.
    pub fn list_lru_covers(&self, limit: u32) -> Result<Vec<CoverRecord>, StoreError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(&format!("{COVER_SELECT} ORDER BY last_used_at_ms ASC, created_at_ms ASC, id ASC LIMIT ?1"))?;
        let rows = stmt.query_map(params![limit as i64], parse_cover_record)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Delete a cover row. `tracks.cover_id` and `albums.cover_id` referencing it
    /// are set to NULL by the foreign keys (`ON DELETE SET NULL`); lyrics are
    /// untouched and the cached file on disk is the caller's responsibility.
    /// Idempotent: deleting an unknown id is a no-op `Ok(())`.
    pub fn delete_cover(&mut self, id: &CoverId) -> Result<(), StoreError> {
        let tx = self.write_tx()?;
        tx.execute("DELETE FROM covers WHERE id = ?1", params![id.0])?;
        tx.commit()?;
        Ok(())
    }

    /// Number and total byte size of cover rows.
    pub fn cover_stats(&self) -> Result<CoverStats, StoreError> {
        self.conn
            .query_row("SELECT COUNT(*) AS count, COALESCE(SUM(byte_size), 0) AS total_bytes FROM covers", [], |r| {
                Ok(CoverStats {
                    count: r.get::<_, i64>("count")?.max(0) as u32,
                    total_bytes: r.get::<_, i64>("total_bytes")?.max(0) as u64,
                })
            })
            .map_err(Into::into)
    }

    /// Stored lyrics of a track, or `None` when the track has no lyrics row (or
    /// does not exist). `lines` are decoded from `lines_json`.
    pub fn get_lyrics(&self, track_id: &TrackId) -> Result<Option<Lyrics>, StoreError> {
        let row: Option<(String, i64, String, String, Option<String>, Option<String>, i64)> = self
            .conn
            .query_row("SELECT source, synced, lines_json, translations_json, raw_lines_json, encoding, offset_ms FROM lyrics WHERE track_id = ?1", params![track_id.0], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })
            .optional()?;
        let Some((source, synced, lines_json, translations_json, raw_lines_json, encoding, offset_ms)) = row else {
            return Ok(None);
        };
        let lines: Vec<aero_core::LyricLine> = serde_json::from_str(&lines_json)
            .map_err(|e| StoreError::Sqlite(format!("lyrics of track {track_id} are corrupt: {e}")))?;
        let translations: Vec<aero_core::LyricLine> = serde_json::from_str(&translations_json).unwrap_or_default();
        let raw_lines: Option<Vec<aero_core::RawLyricLine>> = raw_lines_json.as_deref().and_then(|s| serde_json::from_str(s).ok());
        let stored = Lyrics { source: lyrics_source_from_str(&source), synced: synced != 0, lines, offset_ms: 0, encoding, translations, raw_lines };
        Ok(Some(stored.with_offset(offset_ms)))
    }
}

// ===========================================================================
// 6. Playlists
// ===========================================================================

const PLAYLIST_SELECT: &str = "SELECT p.id AS id, p.name AS name, p.description AS description, p.created_at_ms AS created_at_ms, p.updated_at_ms AS updated_at_ms, p.builtin AS builtin, (SELECT COUNT(*) FROM playlist_items pi WHERE pi.playlist_id = p.id) AS track_count, (SELECT COALESCE(SUM(t.duration_ms), 0) FROM playlist_items pi JOIN tracks t ON t.id = pi.track_id WHERE pi.playlist_id = p.id) AS duration_ms FROM playlists p";

fn parse_playlist_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Playlist> {
    Ok(Playlist {
        id: PlaylistId::from_raw(row.get::<_, String>("id")?),
        name: row.get("name")?,
        description: row.get("description")?,
        track_count: row.get::<_, i64>("track_count")?.max(0) as u32,
        duration_ms: row.get::<_, i64>("duration_ms")?.max(0) as u64,
        created_at_ms: row.get("created_at_ms")?,
        updated_at_ms: row.get("updated_at_ms")?,
        builtin: row.get::<_, i64>("builtin")? != 0,
    })
}

fn playlist_by_id_conn(conn: &Connection, id: &str) -> Result<Option<Playlist>, StoreError> {
    let mut stmt = conn.prepare(&format!("{PLAYLIST_SELECT} WHERE p.id = ?1"))?;
    let playlist = stmt.query_row(params![id], parse_playlist_row).optional()?;
    Ok(playlist)
}

fn load_playlist_items(conn: &Connection, playlist_id: &str) -> Result<Vec<(String, i64)>, StoreError> {
    let mut stmt = conn.prepare("SELECT track_id, added_at_ms FROM playlist_items WHERE playlist_id = ?1 ORDER BY position ASC")?;
    let rows = stmt.query_map(params![playlist_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    let mut items = Vec::new();
    for r in rows {
        items.push(r?);
    }
    Ok(items)
}

fn rewrite_playlist_items(conn: &Connection, playlist_id: &str, items: &[(String, i64)]) -> Result<(), StoreError> {
    conn.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", params![playlist_id])?;
    let mut stmt = conn.prepare("INSERT INTO playlist_items (playlist_id, position, track_id, added_at_ms) VALUES (?1, ?2, ?3, ?4)")?;
    for (pos, (track_id, added_at_ms)) in items.iter().enumerate() {
        stmt.execute(params![playlist_id, pos as i64, track_id, added_at_ms])?;
    }
    Ok(())
}

fn touch_playlist(conn: &Connection, playlist_id: &str, now_ms: i64) -> Result<(), StoreError> {
    conn.execute("UPDATE playlists SET updated_at_ms = ?1 WHERE id = ?2", params![now_ms, playlist_id])?;
    Ok(())
}

/// Load a playlist that is about to be mutated: `NotFound` if missing,
/// `Conflict` if it is a read-only built-in playlist.
fn editable_playlist_conn(conn: &Connection, id: &PlaylistId) -> Result<Playlist, StoreError> {
    let playlist = playlist_by_id_conn(conn, &id.0)?.ok_or_else(|| StoreError::NotFound(format!("playlist {id}")))?;
    if playlist.builtin {
        return Err(StoreError::Conflict(format!("playlist {id} is built-in and read-only")));
    }
    Ok(playlist)
}

impl Store {
    /// Create a user playlist. `name` is trimmed; empty → `Invalid`. Names are
    /// unique case-insensitively (`name_norm = trimmed lowercase`); a duplicate →
    /// `Conflict`. `track_count = 0`, `duration_ms = 0`, `builtin = false`,
    /// `created_at_ms = updated_at_ms = now_ms`. `description` is stored verbatim.
    pub fn create_playlist(&mut self, name: &str, description: &str, now_ms: i64) -> Result<Playlist, StoreError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(StoreError::Invalid("playlist name must not be empty".to_string()));
        }
        let norm = name_norm(name);
        let tx = self.write_tx()?;
        let dup: Option<String> = tx.query_row("SELECT id FROM playlists WHERE name_norm = ?1", params![norm], |r| r.get(0)).optional()?;
        if dup.is_some() {
            return Err(StoreError::Conflict(format!("playlist name already exists: {name}")));
        }
        let id = PlaylistId::new();
        match tx.execute(
            "INSERT INTO playlists (id, name, name_norm, description, created_at_ms, updated_at_ms, builtin) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
            params![id.0, name, norm, description, now_ms, now_ms],
        ) {
            Ok(_) => {}
            Err(e) if error::is_constraint_violation(&e) => {
                return Err(StoreError::Conflict(format!("playlist name already exists: {name}")));
            }
            Err(e) => return Err(e.into()),
        }
        let playlist = playlist_by_id_conn(&tx, &id.0)?.ok_or_else(|| StoreError::Sqlite("playlist vanished after insert".to_string()))?;
        tx.commit()?;
        Ok(playlist)
    }

    /// All playlists ordered by creation time, then name. `track_count` counts
    /// every item; `duration_ms` sums the durations of all items (offline tracks
    /// included).
    pub fn list_playlists(&self) -> Result<Vec<Playlist>, StoreError> {
        let mut stmt = self.conn.prepare(&format!("{PLAYLIST_SELECT} ORDER BY p.created_at_ms ASC, p.name COLLATE NOCASE ASC, p.id ASC"))?;
        let rows = stmt.query_map([], parse_playlist_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Playlist summary (with `track_count` / `duration_ms`) by id, or `None`.
    pub fn get_playlist(&self, id: &PlaylistId) -> Result<Option<Playlist>, StoreError> {
        playlist_by_id_conn(&self.conn, &id.0)
    }

    /// Playlist summary plus its ordered items with resolved tracks. Offline /
    /// missing tracks are still resolved (`track: Some(..)` with their
    /// availability). `None` when the playlist does not exist.
    pub fn get_playlist_detail(&self, id: &PlaylistId) -> Result<Option<PlaylistDetail>, StoreError> {
        let Some(playlist) = self.get_playlist(id)? else {
            return Ok(None);
        };
        let rows: Vec<(i64, String, i64)> = {
            let mut stmt = self.conn.prepare("SELECT position, track_id, added_at_ms FROM playlist_items WHERE playlist_id = ?1 ORDER BY position ASC")?;
            let mapped = stmt.query_map(params![id.0], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?;
            let mut out = Vec::new();
            for r in mapped {
                out.push(r?);
            }
            out
        };
        let ids: Vec<TrackId> = rows.iter().map(|(_, tid, _)| TrackId::from_raw(tid.clone())).collect();
        let mut map = self.load_tracks_by_ids(&ids)?;
        let items = rows
            .into_iter()
            .map(|(position, track_id, added_at_ms)| PlaylistItem {
                position: position.max(0) as u32,
                track: map.remove(&track_id),
                track_id: TrackId::from_raw(track_id),
                added_at_ms,
            })
            .collect();
        Ok(Some(PlaylistDetail { playlist, items }))
    }

    /// Rename a playlist. Empty name → `Invalid`; missing → `NotFound`; name
    /// clash with a different playlist → `Conflict`; built-in → `Conflict`.
    /// Changing only letter case of the same playlist's name is allowed and
    /// updates `updated_at_ms = now_ms`. Returns the updated summary.
    pub fn rename_playlist(&mut self, id: &PlaylistId, name: &str, now_ms: i64) -> Result<Playlist, StoreError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(StoreError::Invalid("playlist name must not be empty".to_string()));
        }
        let norm = name_norm(name);
        let tx = self.write_tx()?;
        let _existing = editable_playlist_conn(&tx, id)?;
        let clash: Option<String> = tx
            .query_row("SELECT id FROM playlists WHERE name_norm = ?1 AND id <> ?2", params![norm, id.0], |r| r.get(0))
            .optional()?;
        if clash.is_some() {
            return Err(StoreError::Conflict(format!("playlist name already exists: {name}")));
        }
        match tx.execute("UPDATE playlists SET name = ?1, name_norm = ?2, updated_at_ms = ?3 WHERE id = ?4", params![name, norm, now_ms, id.0]) {
            Ok(_) => {}
            Err(e) if error::is_constraint_violation(&e) => {
                return Err(StoreError::Conflict(format!("playlist name already exists: {name}")));
            }
            Err(e) => return Err(e.into()),
        }
        let updated = playlist_by_id_conn(&tx, &id.0)?.ok_or_else(|| StoreError::NotFound(format!("playlist {id}")))?;
        tx.commit()?;
        Ok(updated)
    }

    /// Delete a playlist and (via `ON DELETE CASCADE`) its items. Missing →
    /// `NotFound`; built-in → `Conflict`. Tracks themselves are never touched.
    pub fn delete_playlist(&mut self, id: &PlaylistId) -> Result<(), StoreError> {
        let tx = self.write_tx()?;
        let _existing = editable_playlist_conn(&tx, id)?;
        tx.execute("DELETE FROM playlists WHERE id = ?1", params![id.0])?;
        tx.commit()?;
        Ok(())
    }

    /// Add tracks to a playlist. `position = None` appends at the end;
    /// `Some(p)` inserts before the current item at index `p` (`p == len`
    /// appends; `p > len` → `Invalid`). Track ids are inserted in the given
    /// order; duplicates (of existing items or within the batch) are allowed.
    /// A missing track → `NotFound("track trk_…")` and nothing is changed.
    /// `added_at_ms` of new items is `now_ms`; existing items keep theirs.
    /// Empty `track_ids` is a no-op returning the playlist unchanged. Updates
    /// `updated_at_ms = now_ms` and returns the refreshed summary.
    pub fn add_playlist_tracks(&mut self, id: &PlaylistId, track_ids: &[TrackId], position: Option<u32>, now_ms: i64) -> Result<Playlist, StoreError> {
        let tx = self.write_tx()?;
        let playlist = editable_playlist_conn(&tx, id)?;
        if track_ids.is_empty() {
            return Ok(playlist);
        }
        let mut items = load_playlist_items(&tx, &id.0)?;
        let len = items.len() as u32;
        let insert_at = match position {
            None => len,
            Some(p) => {
                if p > len {
                    return Err(StoreError::Invalid(format!("position {p} out of range for playlist with {len} item(s)")));
                }
                p
            }
        };
        for tid in track_ids {
            let exists: i64 = tx.query_row("SELECT COUNT(*) FROM tracks WHERE id = ?1", params![tid.0], |r| r.get(0))?;
            if exists == 0 {
                return Err(StoreError::NotFound(format!("track {tid}")));
            }
        }
        let new_items: Vec<(String, i64)> = track_ids.iter().map(|t| (t.0.clone(), now_ms)).collect();
        let idx = insert_at as usize;
        items.splice(idx..idx, new_items);
        rewrite_playlist_items(&tx, &id.0, &items)?;
        touch_playlist(&tx, &id.0, now_ms)?;
        let updated = playlist_by_id_conn(&tx, &id.0)?.ok_or_else(|| StoreError::NotFound(format!("playlist {id}")))?;
        tx.commit()?;
        Ok(updated)
    }

    /// Remove the item at zero-based `position`; later items move up by one.
    /// Missing playlist → `NotFound`; built-in → `Conflict`; `position >= len` →
    /// `Invalid`. Updates `updated_at_ms = now_ms`; returns the refreshed summary.
    pub fn remove_playlist_item(&mut self, id: &PlaylistId, position: u32, now_ms: i64) -> Result<Playlist, StoreError> {
        let tx = self.write_tx()?;
        let _playlist = editable_playlist_conn(&tx, id)?;
        let mut items = load_playlist_items(&tx, &id.0)?;
        let len = items.len();
        if position as usize >= len {
            return Err(StoreError::Invalid(format!("position {position} out of range for playlist with {len} item(s)")));
        }
        items.remove(position as usize);
        rewrite_playlist_items(&tx, &id.0, &items)?;
        touch_playlist(&tx, &id.0, now_ms)?;
        let updated = playlist_by_id_conn(&tx, &id.0)?.ok_or_else(|| StoreError::NotFound(format!("playlist {id}")))?;
        tx.commit()?;
        Ok(updated)
    }

    /// Move the item at zero-based `from` to zero-based `to` (final-position
    /// semantics: the item ends up at index `to`; items in between shift by one).
    /// Missing playlist → `NotFound`; built-in → `Conflict`; either index out of
    /// range → `Invalid`. `from == to` is a no-op returning the summary unchanged
    /// (no `updated_at_ms` bump); otherwise `updated_at_ms = now_ms`.
    pub fn move_playlist_item(&mut self, id: &PlaylistId, from: u32, to: u32, now_ms: i64) -> Result<Playlist, StoreError> {
        let tx = self.write_tx()?;
        let playlist = editable_playlist_conn(&tx, id)?;
        let mut items = load_playlist_items(&tx, &id.0)?;
        let len = items.len();
        if from as usize >= len {
            return Err(StoreError::Invalid(format!("from index {from} out of range for playlist with {len} item(s)")));
        }
        if to as usize >= len {
            return Err(StoreError::Invalid(format!("to index {to} out of range for playlist with {len} item(s)")));
        }
        if from == to {
            return Ok(playlist);
        }
        let item = items.remove(from as usize);
        items.insert(to as usize, item);
        rewrite_playlist_items(&tx, &id.0, &items)?;
        touch_playlist(&tx, &id.0, now_ms)?;
        let updated = playlist_by_id_conn(&tx, &id.0)?.ok_or_else(|| StoreError::NotFound(format!("playlist {id}")))?;
        tx.commit()?;
        Ok(updated)
    }
}

// ===========================================================================
// 7. Favorites
// ===========================================================================

impl Store {
    /// Set or clear the favorite flag of a track (idempotent). `created_at_ms`
    /// of an existing favorite is preserved when re-adding. Unknown track →
    /// `NotFound("track trk_…")`. Returns the resulting flag (`favorite`).
    pub fn set_favorite(&mut self, track_id: &TrackId, favorite: bool, now_ms: i64) -> Result<bool, StoreError> {
        let tx = self.write_tx()?;
        let exists: i64 = tx.query_row("SELECT COUNT(*) FROM tracks WHERE id = ?1", params![track_id.0], |r| r.get(0))?;
        if exists == 0 {
            return Err(StoreError::NotFound(format!("track {track_id}")));
        }
        if favorite {
            tx.execute(
                "INSERT INTO favorites (track_id, created_at_ms) VALUES (?1, ?2) ON CONFLICT(track_id) DO NOTHING",
                params![track_id.0, now_ms],
            )?;
        } else {
            tx.execute("DELETE FROM favorites WHERE track_id = ?1", params![track_id.0])?;
        }
        tx.commit()?;
        Ok(favorite)
    }

    /// Favorites, most recently favorited first (`favorites.created_at_ms DESC`,
    /// tie-break track id), including offline / missing tracks.
    pub fn list_favorites(&self, offset: u32, limit: u32) -> Result<Page<Track>, StoreError> {
        let total: i64 = self.conn.query_row("SELECT COUNT(*) FROM favorites", [], |r| r.get(0))?;
        let ids: Vec<TrackId> = {
            let mut stmt = self.conn.prepare(
                "SELECT f.track_id AS track_id FROM favorites f JOIN tracks t ON t.id = f.track_id ORDER BY f.created_at_ms DESC, t.id ASC LIMIT ?1 OFFSET ?2",
            )?;
            let rows = stmt.query_map(params![limit as i64, offset as i64], |r| r.get::<_, String>("track_id"))?;
            let mut ids = Vec::new();
            for r in rows {
                ids.push(TrackId::from_raw(r?));
            }
            ids
        };
        let items = self.ordered_tracks(&ids)?;
        Ok(Page { total: total.max(0) as u32, offset, limit, items })
    }
}

// ===========================================================================
// 8. Play history & playback statistics
// ===========================================================================

impl Store {
    /// Start a playback session: inserts `play_history(started_at_ms = ended_at_ms
    /// = now_ms, listened_ms = 0, completed = 0)` and sets
    /// `tracks.last_played_at_ms = now_ms`. Unknown track → `NotFound("track trk_…")`.
    /// Returns the new history row id. Does not change `play_count` / `played_ms`.
    pub fn start_play_session(&mut self, track_id: &TrackId, now_ms: i64) -> Result<i64, StoreError> {
        let tx = self.write_tx()?;
        let exists: i64 = tx.query_row("SELECT COUNT(*) FROM tracks WHERE id = ?1", params![track_id.0], |r| r.get(0))?;
        if exists == 0 {
            return Err(StoreError::NotFound(format!("track {track_id}")));
        }
        tx.execute(
            "INSERT INTO play_history (track_id, started_at_ms, ended_at_ms, listened_ms, completed) VALUES (?1, ?2, ?2, 0, 0)",
            params![track_id.0, now_ms],
        )?;
        let history_id = tx.last_insert_rowid();
        tx.execute("UPDATE tracks SET last_played_at_ms = ?1 WHERE id = ?2", params![now_ms, track_id.0])?;
        tx.commit()?;
        Ok(history_id)
    }

    /// Flush the latest measurements of a play session. Unknown history row →
    /// `NotFound("history …")`.
    pub fn update_play_session(&mut self, history_id: i64, listened_ms: u64, completed: bool, ended_at_ms: i64) -> Result<(), StoreError> {
        let listened = u64_to_i64(listened_ms, "listened_ms")?;
        let completed_i: i64 = if completed { 1 } else { 0 };
        let changed = self.conn.execute(
            "UPDATE play_history SET listened_ms = ?1, completed = ?2, ended_at_ms = ?3 WHERE id = ?4",
            params![listened, completed_i, ended_at_ms, history_id],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("history {history_id}")));
        }
        Ok(())
    }

    /// Add `delta_ms` to `tracks.played_ms` (accumulated real playback time).
    /// Unknown track → `NotFound`. `delta_ms = 0` is allowed.
    pub fn add_played_ms(&mut self, track_id: &TrackId, delta_ms: u64) -> Result<(), StoreError> {
        let delta = u64_to_i64(delta_ms, "delta_ms")?;
        let changed = self.conn.execute("UPDATE tracks SET played_ms = played_ms + ?1 WHERE id = ?2", params![delta, track_id.0])?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("track {track_id}")));
        }
        Ok(())
    }

    /// Increment `tracks.play_count` by one and set `last_played_at_ms = now_ms`.
    /// Returns the new count. Unknown track → `NotFound`.
    pub fn increment_play_count(&mut self, track_id: &TrackId, now_ms: i64) -> Result<u32, StoreError> {
        let tx = self.write_tx()?;
        let changed = tx.execute("UPDATE tracks SET play_count = play_count + 1, last_played_at_ms = ?1 WHERE id = ?2", params![now_ms, track_id.0])?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("track {track_id}")));
        }
        let count: i64 = tx.query_row("SELECT play_count FROM tracks WHERE id = ?1", params![track_id.0], |r| r.get(0))?;
        tx.commit()?;
        Ok(count.max(0) as u32)
    }

    /// Playback history, newest first (`started_at_ms DESC, id DESC`), with each
    /// entry's track resolved (offline / missing tracks included). `total` counts
    /// all history rows.
    pub fn list_history(&self, offset: u32, limit: u32) -> Result<Page<HistoryEntry>, StoreError> {
        let total: i64 = self.conn.query_row("SELECT COUNT(*) FROM play_history", [], |r| r.get(0))?;
        let rows: Vec<(i64, String, i64, i64, i64, i64)> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, track_id, started_at_ms, ended_at_ms, listened_ms, completed FROM play_history ORDER BY started_at_ms DESC, id DESC LIMIT ?1 OFFSET ?2",
            )?;
            let mapped = stmt.query_map(params![limit as i64, offset as i64], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?, r.get::<_, i64>(5)?))
            })?;
            let mut out = Vec::new();
            for r in mapped {
                out.push(r?);
            }
            out
        };
        let ids: Vec<TrackId> = rows.iter().map(|(_, tid, _, _, _, _)| TrackId::from_raw(tid.clone())).collect();
        let mut map = self.load_tracks_by_ids(&ids)?;
        let items = rows
            .into_iter()
            .map(|(id, track_id, started_at_ms, ended_at_ms, listened_ms, completed)| HistoryEntry {
                id,
                track: map.remove(&track_id),
                track_id: TrackId::from_raw(track_id),
                started_at_ms,
                ended_at_ms,
                listened_ms: listened_ms.max(0) as u64,
                completed: completed != 0,
            })
            .collect();
        Ok(Page { total: total.max(0) as u32, offset, limit, items })
    }

    /// Delete all play-history rows. Returns how many were removed. Track play
    /// counts, `played_ms`, `last_played_at_ms` and favorites are untouched.
    pub fn clear_history(&mut self) -> Result<u32, StoreError> {
        let removed = self.conn.execute("DELETE FROM play_history", [])?;
        Ok(removed as u32)
    }
}

// ===========================================================================
// 9. Sources & key/value snapshots
// ===========================================================================

impl Store {
    /// Registered media source adapters, ordered by `created_at_ms`, then id.
    /// The local-folder adapter (`src_local`) is seeded by migration 0001.
    pub fn list_sources(&self) -> Result<Vec<SourceDescriptor>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, name, description, enabled, builtin, capabilities_json FROM sources ORDER BY created_at_ms ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>("id")?,
                r.get::<_, String>("kind")?,
                r.get::<_, String>("name")?,
                r.get::<_, String>("description")?,
                r.get::<_, i64>("enabled")?,
                r.get::<_, i64>("builtin")?,
                r.get::<_, String>("capabilities_json")?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, kind, name, description, enabled, builtin, capabilities_json) = row?;
            let capabilities: Vec<String> = serde_json::from_str(&capabilities_json)
                .map_err(|e| StoreError::Sqlite(format!("source {id} has invalid capabilities_json: {e}")))?;
            out.push(SourceDescriptor {
                id: SourceId::from_raw(id),
                kind,
                name,
                description,
                enabled: enabled != 0,
                builtin: builtin != 0,
                capabilities,
            });
        }
        Ok(out)
    }

    /// Read a service snapshot (`queue`, `playback`, `settings`, `view`, `auth`, …).
    pub fn get_kv(&self, key: &str) -> Result<Option<String>, StoreError> {
        let value: Option<String> = self
            .conn
            .query_row("SELECT \"value\" FROM app_kv WHERE \"key\" = ?1", params![key], |r| r.get(0))
            .optional()?;
        Ok(value)
    }

    /// Insert or replace a service snapshot (`updated_at_ms = now_ms`).
    pub fn set_kv(&mut self, key: &str, value: &str, now_ms: i64) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO app_kv (\"key\", \"value\", updated_at_ms) VALUES (?1, ?2, ?3) ON CONFLICT(\"key\") DO UPDATE SET \"value\" = excluded.\"value\", updated_at_ms = excluded.updated_at_ms",
            params![key, value, now_ms],
        )?;
        Ok(())
    }

    /// All `(key, value)` pairs whose key starts with `prefix` (case-sensitive
    /// literal prefix; `%` / `_` in `prefix` are not wildcards), ordered by key.
    /// An empty prefix returns every entry.
    pub fn list_kv_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT \"key\" AS key, \"value\" AS value FROM app_kv WHERE substr(\"key\", 1, length(?1)) = ?1 ORDER BY \"key\" ASC",
        )?;
        let rows = stmt.query_map(params![prefix], |r| Ok((r.get::<_, String>("key")?, r.get::<_, String>("value")?)))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}

// Keep `Connection` import used on all cfgs (helper signatures above).
#[allow(dead_code)]
fn _assert_connection_is_used(_: &Connection) {}
