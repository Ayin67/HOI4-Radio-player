//! Portable user-data export / import (round 3).
//!
//! # Bundle contract
//!
//! ```json
//! {
//!   "schema": "aero-backup",
//!   "formatVersion": 1,
//!   "exportedAtMs": 1760000000000,
//!   "appVersion": "0.3.0",
//!   "data": { "tracks": [], "playlists": [], "...": [] }
//! }
//! ```
//!
//! The bundle is a *user-data* snapshot, not a playable media or cover cache.
//! Local music files stay where the scanner found them; cover blobs, folders,
//! search indexes and backup logs are deliberately not exported.
//!
//! Tracks are represented by a stable external key (`path:<sha256 of the
//! lower-cased normalised user music path>`), plus the original local
//! `trackId` for diagnostics and a metadata fingerprint.  Collections
//! (playlists, favorites, history) refer to tracks only by that external key.
//! On import each bundle track is matched against an existing local track:
//! first by file path (case-insensitive on Windows), then by
//! `(title, artist list, durationMs)`.  Missing local tracks are never
//! fabricated; affected references are omitted and counted as `unmatched`.
//!
//! ## Modes
//!
//! * **Merge** keeps existing playlists/smart playlists/saved searches/
//!   favorites/history/search history/sources/tag log.  A bundle entity whose
//!   id already exists is skipped (this is what makes repeated imports
//!   idempotent).  If an id is new but its name is already used locally, the
//!   incoming playlist is imported under `<name> (imported)` (then
//!   ` (imported 2)`, …) with its original id; the rename is reported.
//!   Settings are overwritten key-by-key.  Track counters are combined
//!   monotonically (max plays/listened/last played, earlier dateAdded).
//! * **Replace** clears the user-data tables covered by the bundle and writes
//!   the matched bundle content exactly (original ids/timestamps, exact
//!   counters and settings).  Tracks themselves are never deleted or created;
//!   unmatched local tracks keep their files/metadata but have their playback
//!   counters reset.  If a bundle track has no local match, its references are
//!   omitted and counted, so a bundle is only lossless when the same local
//!   music library is present.
//!
//! All validation happens before a single write, and the whole import runs in
//! one `BEGIN IMMEDIATE` transaction.  `dryRun` rolls that transaction back
//! after computing the real report.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::vault::sha256_hex;
use crate::{name_norm, normalize_path, Store, StoreError};

pub const EXPORT_SCHEMA: &str = "aero-backup";
pub const EXPORT_FORMAT_VERSION: u32 = 1;
pub const EXPORT_APP_VERSION: &str = "0.3.0";

// Round 7: a real 200k-track library exported to pretty JSON is ~109 MiB
// (measured), so the previous 64 MiB import cap rejected Aero's own export.
// Keep a generous hard cap (also the per-field ceiling for free-text values)
// while leaving the much smaller structural limits below in place.
const MAX_BUNDLE_BYTES: usize = 256 * 1024 * 1024;
/// Free-text fields that originate from untrusted media tags or user input may
/// legitimately be longer than a UI-sized limit. Their only safe hard ceiling
/// is the total bundle ceiling; `check_text` still rejects NUL and enforces
/// minimum lengths. This keeps "export -> import" lossless for every bundle
/// the application itself can produce.
const MAX_FREE_TEXT_BYTES: usize = MAX_BUNDLE_BYTES;
const MAX_TRACKS: usize = 200_000;
const MAX_ARTISTS_PER_TRACK: usize = 128;
const MAX_PLAYLISTS: usize = 10_000;
const MAX_PLAYLIST_ITEMS_PER_PLAYLIST: usize = 100_000;
const MAX_PLAYLIST_ITEMS_TOTAL: usize = 1_000_000;
const MAX_FAVORITES: usize = 200_000;
const MAX_HISTORY: usize = 1_000_000;
const MAX_SMART_PLAYLISTS: usize = 5_000;
const MAX_SAVED_SEARCHES: usize = 5_000;
const MAX_SEARCH_HISTORY: usize = 50_000;
const MAX_TAG_EDITS: usize = 10_000;
const MAX_SETTINGS: usize = 5_000;
const MAX_SOURCES: usize = 128;
const MAX_KV_VALUE_BYTES: usize = 4 * 1024 * 1024;
const MAX_STRUCTURED_BYTES: usize = 4 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Public options / reports
// ---------------------------------------------------------------------------

/// Import merge policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ImportMode {
    /// Preserve existing data and add missing bundle entities (idempotent).
    #[default]
    Merge,
    /// Atomically replace the covered user-data tables with bundle content.
    Replace,
}

/// Options for [`Store::import_bundle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportOptions {
    pub mode: ImportMode,
    /// Validate, run the real import in a transaction, then roll it back.
    pub dry_run: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self { mode: ImportMode::Merge, dry_run: false }
    }
}

impl ImportOptions {
    /// Merge into existing data (never destroys existing user entities).
    pub fn merge() -> Self {
        Self { mode: ImportMode::Merge, dry_run: false }
    }

    /// Replace covered user data with bundle content.
    pub fn replace() -> Self {
        Self { mode: ImportMode::Replace, dry_run: false }
    }

    /// Request a dry run that keeps the same mode.
    pub fn dry_run(mut self) -> Self {
        self.dry_run = true;
        self
    }
}

/// Counts of imported references that could not be mapped to a local track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UnmatchedCounts {
    pub tracks: u32,
    pub playlist_items: u32,
    pub favorites: u32,
    pub history: u32,
}

/// One predictable Merge rename of a colliding display name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRename {
    /// `playlist`, `smartPlaylist` or `savedSearch`.
    pub kind: String,
    pub id: String,
    pub from: String,
    pub to: String,
}

/// Observed result of one import (also produced by `dryRun` without writes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub mode: ImportMode,
    pub dry_run: bool,
    pub tracks_in_bundle: u32,
    pub tracks_matched_by_path: u32,
    pub tracks_matched_by_metadata: u32,
    pub tracks_unmatched: u32,
    pub tracks_stats_updated: u32,
    pub playlists_imported: u32,
    pub playlists_skipped: u32,
    pub playlists_renamed: u32,
    pub playlist_items_imported: u32,
    pub playlist_items_unmatched: u32,
    pub favorites_imported: u32,
    pub favorites_skipped: u32,
    pub favorites_unmatched: u32,
    pub history_imported: u32,
    pub history_skipped: u32,
    pub history_unmatched: u32,
    pub smart_playlists_imported: u32,
    pub smart_playlists_skipped: u32,
    pub smart_playlists_renamed: u32,
    pub saved_searches_imported: u32,
    pub saved_searches_skipped: u32,
    pub saved_searches_renamed: u32,
    pub search_history_imported: u32,
    pub search_history_skipped: u32,
    pub tag_edits_imported: u32,
    pub tag_edits_skipped: u32,
    pub settings_imported: u32,
    pub sources_imported: u32,
    pub sources_skipped: u32,
    pub unmatched: UnmatchedCounts,
    pub renames: Vec<ImportRename>,
}

impl Default for ImportReport {
    fn default() -> Self {
        Self {
            mode: ImportMode::Merge,
            dry_run: false,
            tracks_in_bundle: 0,
            tracks_matched_by_path: 0,
            tracks_matched_by_metadata: 0,
            tracks_unmatched: 0,
            tracks_stats_updated: 0,
            playlists_imported: 0,
            playlists_skipped: 0,
            playlists_renamed: 0,
            playlist_items_imported: 0,
            playlist_items_unmatched: 0,
            favorites_imported: 0,
            favorites_skipped: 0,
            favorites_unmatched: 0,
            history_imported: 0,
            history_skipped: 0,
            history_unmatched: 0,
            smart_playlists_imported: 0,
            smart_playlists_skipped: 0,
            smart_playlists_renamed: 0,
            saved_searches_imported: 0,
            saved_searches_skipped: 0,
            saved_searches_renamed: 0,
            search_history_imported: 0,
            search_history_skipped: 0,
            tag_edits_imported: 0,
            tag_edits_skipped: 0,
            settings_imported: 0,
            sources_imported: 0,
            sources_skipped: 0,
            unmatched: UnmatchedCounts::default(),
            renames: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Version-1 wire schema (private typed parser = strict validation)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundleEnvelope {
    schema: String,
    format_version: u32,
    exported_at_ms: i64,
    app_version: String,
    data: BundleData,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundleData {
    tracks: Vec<BundleTrack>,
    playlists: Vec<BundlePlaylist>,
    favorites: Vec<BundleFavorite>,
    history: Vec<BundleHistoryEntry>,
    smart_playlists: Vec<BundleSmartPlaylist>,
    saved_searches: Vec<BundleSavedSearch>,
    search_history: Vec<BundleSearchHistoryEntry>,
    tag_edit_log: Vec<BundleTagEdit>,
    settings: Vec<BundleKvEntry>,
    sources: Vec<BundleSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundleTrack {
    track_id: String,
    track_key: String,
    title: String,
    artists: Vec<String>,
    album: Option<String>,
    album_artist: Option<String>,
    duration_ms: u64,
    format: String,
    file_path: String,
    play_count: u32,
    played_ms: u64,
    date_added_ms: i64,
    last_played_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundlePlaylist {
    id: String,
    name: String,
    description: String,
    created_at_ms: i64,
    updated_at_ms: i64,
    builtin: bool,
    items: Vec<BundlePlaylistItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundlePlaylistItem {
    track_key: String,
    added_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundleFavorite {
    track_key: String,
    created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundleHistoryEntry {
    id: i64,
    track_key: String,
    started_at_ms: i64,
    ended_at_ms: i64,
    listened_ms: u64,
    completed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundleSmartPlaylist {
    id: String,
    name: String,
    description: String,
    rules: Value,
    created_at_ms: i64,
    updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundleSavedSearch {
    id: String,
    name: String,
    query: String,
    filters: Option<Value>,
    created_at_ms: i64,
    updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundleSearchHistoryEntry {
    query: String,
    searched_at_ms: i64,
    result_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundleTagEdit {
    undo_id: String,
    edit_id: String,
    applied_at_ms: i64,
    undone_at_ms: Option<i64>,
    updated: u32,
    summary: String,
    before_json: String,
    after_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundleKvEntry {
    key: String,
    value: String,
    updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BundleSource {
    id: String,
    kind: String,
    name: String,
    description: String,
    enabled: bool,
    builtin: bool,
    capabilities: Vec<String>,
    created_at_ms: i64,
}

// ---------------------------------------------------------------------------
// Stable track keys and export
// ---------------------------------------------------------------------------

/// Stable external key for a user music file path.  It is intentionally
/// independent of local generated ids, so bundles stay meaningful when imported
/// into a fresh database or another installation.
pub fn track_external_key(file_path: &str) -> String {
    let canonical = normalize_path(file_path).to_lowercase();
    format!("path:{}", sha256_hex(canonical.as_bytes()))
}

/// Runtime/cache/secret-looking keys deliberately excluded from exports.
/// `artwork.*` may contain absolute data-directory cache paths; credential-like
/// names must never leak into a portable user backup.
fn is_restricted_kv_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    if lower.starts_with("artwork.") || lower.starts_with("cache.") {
        return true;
    }
    ["token", "secret", "password", "passwd", "credential", "cookie", "authorization", "session"]
        .iter()
        .any(|needle| lower.contains(needle))
}

impl Store {
    /// Export all portable user data as a `schema: "aero-backup"` JSON value.
    /// `now_ms` becomes the envelope's `exportedAtMs`; all entity timestamps,
    /// ids and counters are preserved exactly.  Read-only; does not checkpoint
    /// or otherwise mutate the live database.
    pub fn export_bundle(&self, now_ms: i64) -> Result<Value, StoreError> {
        let data = self.collect_bundle_data()?;
        let envelope = BundleEnvelope {
            schema: EXPORT_SCHEMA.to_string(),
            format_version: EXPORT_FORMAT_VERSION,
            exported_at_ms: now_ms,
            app_version: EXPORT_APP_VERSION.to_string(),
            data,
        };
        serde_json::to_value(&envelope).map_err(|e| StoreError::Sqlite(format!("encode export bundle: {e}")))
    }

    fn collect_bundle_data(&self) -> Result<BundleData, StoreError> {
        // ---- tracks + id -> external key lookup ----
        struct RawTrack {
            id: String,
            title: String,
            album: Option<String>,
            album_artist: Option<String>,
            duration_ms: i64,
            format: String,
            file_path: String,
            play_count: i64,
            played_ms: i64,
            date_added_ms: i64,
            last_played_at_ms: Option<i64>,
        }
        let mut raw_tracks: Vec<RawTrack> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT t.id, t.title, al.name AS album_name, t.album_artist, t.duration_ms, t.format, t.file_path, \
                        t.play_count, t.played_ms, t.date_added_ms, t.last_played_at_ms \
                 FROM tracks t LEFT JOIN albums al ON al.id = t.album_id ORDER BY t.id ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(RawTrack {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    album: r.get(2)?,
                    album_artist: r.get(3)?,
                    duration_ms: r.get(4)?,
                    format: r.get(5)?,
                    file_path: r.get(6)?,
                    play_count: r.get(7)?,
                    played_ms: r.get(8)?,
                    date_added_ms: r.get(9)?,
                    last_played_at_ms: r.get(10)?,
                })
            })?;
            for row in rows {
                raw_tracks.push(row?);
            }
        }
        let mut artists_by_track: HashMap<String, Vec<String>> = HashMap::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT ta.track_id, ar.name FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id \
                 WHERE ta.role = 'artist' ORDER BY ta.track_id ASC, ta.position ASC, ar.name ASC",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (tid, name) = row?;
                artists_by_track.entry(tid).or_default().push(name);
            }
        }
        let mut id_to_key: HashMap<String, String> = HashMap::new();
        let mut tracks: Vec<BundleTrack> = Vec::with_capacity(raw_tracks.len());
        for t in raw_tracks {
            let track_key = track_external_key(&t.file_path);
            id_to_key.insert(t.id.clone(), track_key.clone());
            let artists = artists_by_track.remove(&t.id).unwrap_or_default();
            tracks.push(BundleTrack {
                track_id: t.id,
                track_key,
                title: t.title,
                artists,
                album: t.album,
                album_artist: t.album_artist,
                duration_ms: t.duration_ms.max(0) as u64,
                format: t.format,
                file_path: t.file_path,
                play_count: t.play_count.max(0) as u32,
                played_ms: t.played_ms.max(0) as u64,
                date_added_ms: t.date_added_ms,
                last_played_at_ms: t.last_played_at_ms,
            });
        }
        tracks.sort_by(|a, b| a.track_key.cmp(&b.track_key).then_with(|| a.track_id.cmp(&b.track_id)));
        // A case-only duplicate on a case-sensitive filesystem would share a
        // lower-cased path key.  Keep the external key injective for this DB.
        for pair in tracks.windows(2) {
            if pair[0].track_key == pair[1].track_key {
                return Err(StoreError::Invalid(format!(
                    "cannot export: tracks {} and {} map to the same external path key",
                    pair[0].track_id, pair[1].track_id
                )));
            }
        }

        // ---- playlists + ordered items ----
        let mut playlists: Vec<BundlePlaylist> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, name, description, created_at_ms, updated_at_ms, builtin FROM playlists \
                 ORDER BY created_at_ms ASC, id ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)? != 0,
                ))
            })?;
            for row in rows {
                let (id, name, description, created_at_ms, updated_at_ms, builtin) = row?;
                playlists.push(BundlePlaylist {
                    id,
                    name,
                    description,
                    created_at_ms,
                    updated_at_ms,
                    builtin,
                    items: Vec::new(),
                });
            }
        }
        for p in &mut playlists {
            let mut stmt = self.conn.prepare(
                "SELECT track_id, added_at_ms FROM playlist_items WHERE playlist_id = ?1 ORDER BY position ASC",
            )?;
            let rows = stmt.query_map(params![p.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (tid, added_at_ms) = row?;
                let key = id_to_key.get(&tid).ok_or_else(|| {
                    StoreError::Sqlite(format!("playlist {} references missing track {tid}", p.id))
                })?;
                p.items.push(BundlePlaylistItem { track_key: key.clone(), added_at_ms });
            }
        }

        // ---- favorites ----
        let mut favorites: Vec<BundleFavorite> = Vec::new();
        {
            let mut stmt = self.conn.prepare("SELECT track_id, created_at_ms FROM favorites")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (tid, created_at_ms) = row?;
                if let Some(key) = id_to_key.get(&tid) {
                    favorites.push(BundleFavorite { track_key: key.clone(), created_at_ms });
                }
            }
        }
        favorites.sort_by(|a, b| a.created_at_ms.cmp(&b.created_at_ms).then_with(|| a.track_key.cmp(&b.track_key)));

        // ---- play history (raw ids and order preserved) ----
        let mut history: Vec<BundleHistoryEntry> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, track_id, started_at_ms, ended_at_ms, listened_ms, completed FROM play_history \
                 ORDER BY started_at_ms ASC, id ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)? != 0,
                ))
            })?;
            for row in rows {
                let (id, tid, started_at_ms, ended_at_ms, listened_ms, completed) = row?;
                let key = id_to_key
                    .get(&tid)
                    .ok_or_else(|| StoreError::Sqlite(format!("history {id} references missing track {tid}")))?;
                history.push(BundleHistoryEntry {
                    id,
                    track_key: key.clone(),
                    started_at_ms,
                    ended_at_ms,
                    listened_ms: listened_ms.max(0) as u64,
                    completed,
                });
            }
        }

        // ---- smart playlists ----
        let mut smart_playlists: Vec<BundleSmartPlaylist> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, name, description, rules_json, created_at_ms, updated_at_ms FROM smart_playlists \
                 ORDER BY created_at_ms ASC, id ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })?;
            for row in rows {
                let (id, name, description, rules_json, created_at_ms, updated_at_ms) = row?;
                let rules: Value = serde_json::from_str(&rules_json)
                    .map_err(|e| StoreError::Sqlite(format!("smart playlist {id} rules corrupt: {e}")))?;
                smart_playlists.push(BundleSmartPlaylist { id, name, description, rules, created_at_ms, updated_at_ms });
            }
        }

        // ---- saved searches ----
        let mut saved_searches: Vec<BundleSavedSearch> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, name, query, filters_json, created_at_ms, updated_at_ms FROM saved_searches \
                 ORDER BY created_at_ms ASC, id ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })?;
            for row in rows {
                let (id, name, query, filters_json, created_at_ms, updated_at_ms) = row?;
                let filters = match filters_json {
                    Some(s) if !s.trim().is_empty() => Some(
                        serde_json::from_str(&s)
                            .map_err(|e| StoreError::Sqlite(format!("saved search {id} filters corrupt: {e}")))?,
                    ),
                    _ => None,
                };
                saved_searches.push(BundleSavedSearch { id, name, query, filters, created_at_ms, updated_at_ms });
            }
        }

        // ---- search history ----
        let mut search_history: Vec<BundleSearchHistoryEntry> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT query, searched_at_ms, result_count FROM search_history ORDER BY searched_at_ms ASC, query ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(BundleSearchHistoryEntry {
                    query: r.get(0)?,
                    searched_at_ms: r.get(1)?,
                    result_count: r.get::<_, i64>(2)?.max(0) as u32,
                })
            })?;
            for row in rows {
                search_history.push(row?);
            }
        }

        // ---- tag-edit undo log ----
        let mut tag_edit_log: Vec<BundleTagEdit> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT undo_id, edit_id, applied_at_ms, undone_at_ms, updated, summary, before_json, after_json \
                 FROM tag_edit_log ORDER BY applied_at_ms ASC, undo_id ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(BundleTagEdit {
                    undo_id: r.get(0)?,
                    edit_id: r.get(1)?,
                    applied_at_ms: r.get(2)?,
                    undone_at_ms: r.get(3)?,
                    updated: r.get::<_, i64>(4)?.max(0) as u32,
                    summary: r.get(5)?,
                    before_json: r.get(6)?,
                    after_json: r.get(7)?,
                })
            })?;
            for row in rows {
                tag_edit_log.push(row?);
            }
        }

        // ---- settings / app state KV (no cache paths or secrets) ----
        let mut settings: Vec<BundleKvEntry> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT \"key\", \"value\", updated_at_ms FROM app_kv ORDER BY \"key\" ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(BundleKvEntry { key: r.get(0)?, value: r.get(1)?, updated_at_ms: r.get(2)? })
            })?;
            for row in rows {
                let entry = row?;
                if !is_restricted_kv_key(&entry.key) {
                    settings.push(entry);
                }
            }
        }

        // ---- registered source adapters (built-in + user-added) ----
        let mut sources: Vec<BundleSource> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, kind, name, description, enabled, builtin, capabilities_json, created_at_ms \
                 FROM sources ORDER BY created_at_ms ASC, id ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)? != 0,
                    r.get::<_, i64>(5)? != 0,
                    r.get::<_, String>(6)?,
                    r.get::<_, i64>(7)?,
                ))
            })?;
            for row in rows {
                let (id, kind, name, description, enabled, builtin, capabilities_json, created_at_ms) = row?;
                let capabilities: Vec<String> = serde_json::from_str(&capabilities_json)
                    .map_err(|e| StoreError::Sqlite(format!("source {id} capabilities corrupt: {e}")))?;
                sources.push(BundleSource {
                    id,
                    kind,
                    name,
                    description,
                    enabled,
                    builtin,
                    capabilities,
                    created_at_ms,
                });
            }
        }

        Ok(BundleData {
            tracks,
            playlists,
            favorites,
            history,
            smart_playlists,
            saved_searches,
            search_history,
            tag_edit_log,
            settings,
            sources,
        })
    }
}

// ---------------------------------------------------------------------------
// Strict validation
// ---------------------------------------------------------------------------

fn invalid(msg: impl Into<String>) -> StoreError {
    StoreError::Invalid(format!("invalid bundle: {}", msg.into()))
}

fn check_text(field: &str, value: &str, min: usize, max: usize) -> Result<(), StoreError> {
    if value.len() < min || value.len() > max {
        return Err(invalid(format!("{field} length {} is outside {min}..={max}", value.len())));
    }
    if value.contains('\0') {
        return Err(invalid(format!("{field} contains a NUL character")));
    }
    Ok(())
}

fn check_opt_text(field: &str, value: &Option<String>, max: usize) -> Result<(), StoreError> {
    if let Some(v) = value {
        check_text(field, v, 0, max)?;
    }
    Ok(())
}

fn check_count(field: &str, count: usize, max: usize) -> Result<(), StoreError> {
    if count > max {
        return Err(invalid(format!("{field} count {count} exceeds limit {max}")));
    }
    Ok(())
}

fn checked_structured(field: &str, value: &Value) -> Result<(), StoreError> {
    let encoded = serde_json::to_vec(value).map_err(|e| invalid(format!("{field} cannot be encoded: {e}")))?;
    if encoded.len() > MAX_STRUCTURED_BYTES {
        return Err(invalid(format!("{field} exceeds {MAX_STRUCTURED_BYTES} bytes")));
    }
    Ok(())
}

fn validate_bundle(env: &BundleEnvelope) -> Result<(), StoreError> {
    if env.schema != EXPORT_SCHEMA {
        return Err(invalid(format!("unsupported schema {:?}", env.schema)));
    }
    if env.format_version != EXPORT_FORMAT_VERSION {
        return Err(invalid(format!(
            "unsupported formatVersion {} (supported: {})",
            env.format_version, EXPORT_FORMAT_VERSION
        )));
    }
    check_text("appVersion", &env.app_version, 1, 64)?;
    let d = &env.data;

    // ---- tracks ----
    check_count("tracks", d.tracks.len(), MAX_TRACKS)?;
    let mut track_keys: HashSet<&str> = HashSet::new();
    let mut track_ids: HashSet<&str> = HashSet::new();
    for (i, t) in d.tracks.iter().enumerate() {
        check_text(&format!("tracks[{i}].trackId"), &t.track_id, 1, 128)?;
        check_text(&format!("tracks[{i}].trackKey"), &t.track_key, 1, 128)?;
        if t.track_key.len() != 5 + 64 || !t.track_key.starts_with("path:") {
            return Err(invalid(format!("tracks[{i}].trackKey is not a path:<sha256> key")));
        }
        check_text(&format!("tracks[{i}].title"), &t.title, 0, MAX_FREE_TEXT_BYTES)?;
        check_count(&format!("tracks[{i}].artists"), t.artists.len(), MAX_ARTISTS_PER_TRACK)?;
        for (j, a) in t.artists.iter().enumerate() {
            check_text(&format!("tracks[{i}].artists[{j}]"), a, 0, MAX_FREE_TEXT_BYTES)?;
        }
        check_opt_text(&format!("tracks[{i}].album"), &t.album, MAX_FREE_TEXT_BYTES)?;
        check_opt_text(&format!("tracks[{i}].albumArtist"), &t.album_artist, MAX_FREE_TEXT_BYTES)?;
        check_text(&format!("tracks[{i}].format"), &t.format, 0, 64)?;
        check_text(&format!("tracks[{i}].filePath"), &t.file_path, 1, MAX_FREE_TEXT_BYTES)?;
        if t.duration_ms > i64::MAX as u64 || t.played_ms > i64::MAX as u64 {
            return Err(invalid(format!("tracks[{i}] duration/playedMs exceeds SQLite i64 range")));
        }
        if t.track_key != track_external_key(&t.file_path) {
            return Err(invalid(format!("tracks[{i}].trackKey does not match filePath fingerprint")));
        }
        if !track_keys.insert(&t.track_key) {
            return Err(invalid(format!("duplicate trackKey {}", t.track_key)));
        }
        if !track_ids.insert(&t.track_id) {
            return Err(invalid(format!("duplicate trackId {}", t.track_id)));
        }
    }

    // ---- playlists ----
    check_count("playlists", d.playlists.len(), MAX_PLAYLISTS)?;
    let mut playlist_ids: HashSet<&str> = HashSet::new();
    let mut playlist_names: HashSet<String> = HashSet::new();
    let mut total_playlist_items: usize = 0;
    for (i, p) in d.playlists.iter().enumerate() {
        check_text(&format!("playlists[{i}].id"), &p.id, 1, 128)?;
        check_text(&format!("playlists[{i}].name"), p.name.trim(), 1, 512)?;
        if p.name != p.name.trim() {
            return Err(invalid(format!("playlists[{i}].name has surrounding whitespace")));
        }
        check_text(&format!("playlists[{i}].description"), &p.description, 0, MAX_FREE_TEXT_BYTES)?;
        if !playlist_ids.insert(&p.id) {
            return Err(invalid(format!("duplicate playlist id {}", p.id)));
        }
        if !playlist_names.insert(p.name.trim().to_lowercase()) {
            return Err(invalid(format!("duplicate playlist name {}", p.name)));
        }
        check_count(&format!("playlists[{i}].items"), p.items.len(), MAX_PLAYLIST_ITEMS_PER_PLAYLIST)?;
        total_playlist_items = total_playlist_items
            .checked_add(p.items.len())
            .ok_or_else(|| invalid("playlist item count overflow"))?;
        check_count("playlist items total", total_playlist_items, MAX_PLAYLIST_ITEMS_TOTAL)?;
        for (j, item) in p.items.iter().enumerate() {
            if !track_keys.contains(item.track_key.as_str()) {
                return Err(invalid(format!(
                    "playlists[{i}].items[{j}] references unknown trackKey {}",
                    item.track_key
                )));
            }
        }
    }

    // ---- favorites ----
    check_count("favorites", d.favorites.len(), MAX_FAVORITES)?;
    let mut favorite_keys: HashSet<&str> = HashSet::new();
    for (i, f) in d.favorites.iter().enumerate() {
        if !track_keys.contains(f.track_key.as_str()) {
            return Err(invalid(format!("favorites[{i}] references unknown trackKey {}", f.track_key)));
        }
        if !favorite_keys.insert(&f.track_key) {
            return Err(invalid(format!("duplicate favorite trackKey {}", f.track_key)));
        }
    }

    // ---- history ----
    check_count("history", d.history.len(), MAX_HISTORY)?;
    let mut history_ids: HashSet<i64> = HashSet::new();
    for (i, h) in d.history.iter().enumerate() {
        if h.id < 1 {
            return Err(invalid(format!("history[{i}].id must be >= 1")));
        }
        if !history_ids.insert(h.id) {
            return Err(invalid(format!("duplicate history id {}", h.id)));
        }
        if !track_keys.contains(h.track_key.as_str()) {
            return Err(invalid(format!("history[{i}] references unknown trackKey {}", h.track_key)));
        }
        if h.listened_ms > i64::MAX as u64 {
            return Err(invalid(format!("history[{i}].listenedMs exceeds SQLite i64 range")));
        }
    }

    // ---- smart playlists ----
    check_count("smartPlaylists", d.smart_playlists.len(), MAX_SMART_PLAYLISTS)?;
    let mut smart_ids: HashSet<&str> = HashSet::new();
    let mut smart_names: HashSet<String> = HashSet::new();
    for (i, s) in d.smart_playlists.iter().enumerate() {
        check_text(&format!("smartPlaylists[{i}].id"), &s.id, 1, 128)?;
        check_text(&format!("smartPlaylists[{i}].name"), s.name.trim(), 1, 512)?;
        if s.name != s.name.trim() {
            return Err(invalid(format!("smartPlaylists[{i}].name has surrounding whitespace")));
        }
        check_text(&format!("smartPlaylists[{i}].description"), &s.description, 0, MAX_FREE_TEXT_BYTES)?;
        checked_structured(&format!("smartPlaylists[{i}].rules"), &s.rules)?;
        if !smart_ids.insert(&s.id) {
            return Err(invalid(format!("duplicate smart playlist id {}", s.id)));
        }
        if !smart_names.insert(s.name.trim().to_lowercase()) {
            return Err(invalid(format!("duplicate smart playlist name {}", s.name)));
        }
    }

    // ---- saved searches ----
    check_count("savedSearches", d.saved_searches.len(), MAX_SAVED_SEARCHES)?;
    let mut saved_ids: HashSet<&str> = HashSet::new();
    let mut saved_names: HashSet<String> = HashSet::new();
    for (i, s) in d.saved_searches.iter().enumerate() {
        check_text(&format!("savedSearches[{i}].id"), &s.id, 1, 128)?;
        check_text(&format!("savedSearches[{i}].name"), s.name.trim(), 1, 512)?;
        if s.name != s.name.trim() {
            return Err(invalid(format!("savedSearches[{i}].name has surrounding whitespace")));
        }
        check_text(&format!("savedSearches[{i}].query"), &s.query, 0, MAX_FREE_TEXT_BYTES)?;
        if let Some(f) = &s.filters {
            checked_structured(&format!("savedSearches[{i}].filters"), f)?;
        }
        if !saved_ids.insert(&s.id) {
            return Err(invalid(format!("duplicate saved search id {}", s.id)));
        }
        if !saved_names.insert(s.name.trim().to_lowercase()) {
            return Err(invalid(format!("duplicate saved search name {}", s.name)));
        }
    }

    // ---- search history ----
    check_count("searchHistory", d.search_history.len(), MAX_SEARCH_HISTORY)?;
    let mut search_norms: HashSet<String> = HashSet::new();
    for (i, s) in d.search_history.iter().enumerate() {
        check_text(&format!("searchHistory[{i}].query"), s.query.trim(), 1, MAX_FREE_TEXT_BYTES)?;
        if s.query != s.query.trim() {
            return Err(invalid(format!("searchHistory[{i}].query has surrounding whitespace")));
        }
        let norm = s.query.trim().to_lowercase();
        if !search_norms.insert(norm) {
            return Err(invalid(format!("duplicate searchHistory query {}", s.query)));
        }
    }

    // ---- tag edit log ----
    check_count("tagEditLog", d.tag_edit_log.len(), MAX_TAG_EDITS)?;
    let mut undo_ids: HashSet<&str> = HashSet::new();
    for (i, t) in d.tag_edit_log.iter().enumerate() {
        check_text(&format!("tagEditLog[{i}].undoId"), &t.undo_id, 1, 128)?;
        check_text(&format!("tagEditLog[{i}].editId"), &t.edit_id, 1, 128)?;
        check_text(&format!("tagEditLog[{i}].summary"), &t.summary, 0, MAX_FREE_TEXT_BYTES)?;
        check_text(&format!("tagEditLog[{i}].beforeJson"), &t.before_json, 0, MAX_FREE_TEXT_BYTES)?;
        check_text(&format!("tagEditLog[{i}].afterJson"), &t.after_json, 0, MAX_FREE_TEXT_BYTES)?;
        if !undo_ids.insert(&t.undo_id) {
            return Err(invalid(format!("duplicate tagEditLog undoId {}", t.undo_id)));
        }
    }

    // ---- settings ----
    check_count("settings", d.settings.len(), MAX_SETTINGS)?;
    let mut kv_keys: HashSet<&str> = HashSet::new();
    for (i, s) in d.settings.iter().enumerate() {
        check_text(&format!("settings[{i}].key"), &s.key, 1, 256)?;
        if is_restricted_kv_key(&s.key) {
            return Err(invalid(format!("settings[{i}].key {:?} is runtime/cache/credential data and is not portable", s.key)));
        }
        if s.value.len() > MAX_KV_VALUE_BYTES {
            return Err(invalid(format!("settings[{i}].value exceeds {MAX_KV_VALUE_BYTES} bytes")));
        }
        if s.value.contains('\0') {
            return Err(invalid(format!("settings[{i}].value contains a NUL character")));
        }
        if !kv_keys.insert(&s.key) {
            return Err(invalid(format!("duplicate settings key {}", s.key)));
        }
    }

    // ---- sources ----
    check_count("sources", d.sources.len(), MAX_SOURCES)?;
    let mut source_ids: HashSet<&str> = HashSet::new();
    for (i, s) in d.sources.iter().enumerate() {
        check_text(&format!("sources[{i}].id"), &s.id, 1, 128)?;
        check_text(&format!("sources[{i}].kind"), &s.kind, 1, 256)?;
        check_text(&format!("sources[{i}].name"), &s.name, 1, 512)?;
        check_text(&format!("sources[{i}].description"), &s.description, 0, 65536)?;
        check_count(&format!("sources[{i}].capabilities"), s.capabilities.len(), 128)?;
        for (j, c) in s.capabilities.iter().enumerate() {
            check_text(&format!("sources[{i}].capabilities[{j}]"), c, 0, 128)?;
        }
        if !source_ids.insert(&s.id) {
            return Err(invalid(format!("duplicate source id {}", s.id)));
        }
    }
    Ok(())
}

fn parse_bundle(bundle: &Value) -> Result<BundleEnvelope, StoreError> {
    let bytes = serde_json::to_vec(bundle).map_err(|e| invalid(format!("cannot encode bundle for validation: {e}")))?;
    if bytes.len() > MAX_BUNDLE_BYTES {
        return Err(invalid(format!("bundle size {} exceeds limit {MAX_BUNDLE_BYTES} bytes", bytes.len())));
    }
    let env: BundleEnvelope =
        serde_json::from_slice(&bytes).map_err(|e| invalid(format!("schema/type validation failed: {e}")))?;
    validate_bundle(&env)?;
    Ok(env)
}

// ---------------------------------------------------------------------------
// Track remapping
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct LocalTrackInfo {
    id: String,
    file_path: String,
    title: String,
    artists: Vec<String>,
    duration_ms: i64,
}

struct TrackMapping {
    /// bundle trackKey -> local track id
    to_local: HashMap<String, String>,
    local: Vec<LocalTrackInfo>,
    matched_by_path: u32,
    matched_by_metadata: u32,
    unmatched: u32,
}

fn path_match_key(path: &str) -> String {
    let norm = normalize_path(path);
    #[cfg(windows)]
    {
        norm.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        norm
    }
}

fn metadata_match_key(title: &str, artists: &[String], duration_ms: i64) -> String {
    let title_norm = title.trim().to_lowercase();
    let artist_norm = artists
        .iter()
        .map(|a| a.trim().to_lowercase())
        .collect::<Vec<_>>()
        .join("\u{1f}");
    format!("{title_norm}\u{1e}{artist_norm}\u{1e}{duration_ms}")
}

fn load_local_tracks(conn: &Connection) -> Result<Vec<LocalTrackInfo>, StoreError> {
    let mut tracks: Vec<LocalTrackInfo> = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT id, file_path, title, duration_ms FROM tracks ORDER BY file_path ASC, id ASC")?;
        let rows = stmt.query_map([], |r| {
            Ok(LocalTrackInfo {
                id: r.get(0)?,
                file_path: r.get(1)?,
                title: r.get(2)?,
                artists: Vec::new(),
                duration_ms: r.get(3)?,
            })
        })?;
        for row in rows {
            tracks.push(row?);
        }
    }
    let mut index_by_id: HashMap<String, usize> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        index_by_id.insert(t.id.clone(), i);
    }
    {
        let mut stmt = conn.prepare(
            "SELECT ta.track_id, ar.name FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id \
             WHERE ta.role = 'artist' ORDER BY ta.track_id ASC, ta.position ASC, ar.name ASC",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (tid, name) = row?;
            if let Some(&idx) = index_by_id.get(&tid) {
                tracks[idx].artists.push(name);
            }
        }
    }
    Ok(tracks)
}

fn resolve_tracks(conn: &Connection, bundle_tracks: &[BundleTrack]) -> Result<TrackMapping, StoreError> {
    let local = load_local_tracks(conn)?;
    let mut by_path: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_meta: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, t) in local.iter().enumerate() {
        by_path.entry(path_match_key(&t.file_path)).or_default().push(i);
        by_meta
            .entry(metadata_match_key(&t.title, &t.artists, t.duration_ms))
            .or_default()
            .push(i);
    }
    let mut used = vec![false; local.len()];
    let mut to_local: HashMap<String, String> = HashMap::new();
    let mut matched_by_path = 0u32;
    let mut matched_by_metadata = 0u32;
    let mut unmatched = 0u32;

    // Pass 1: exact music-file path (case-insensitive on Windows).
    for bt in bundle_tracks {
        let candidates = by_path.get(&path_match_key(&bt.file_path));
        let chosen = candidates.and_then(|v| v.iter().copied().find(|&i| !used[i]));
        if let Some(i) = chosen {
            used[i] = true;
            to_local.insert(bt.track_key.clone(), local[i].id.clone());
            matched_by_path += 1;
        }
    }
    // Pass 2: metadata fingerprint fallback for moved / renamed music files.
    for bt in bundle_tracks {
        if to_local.contains_key(&bt.track_key) {
            continue;
        }
        let key = metadata_match_key(&bt.title, &bt.artists, bt.duration_ms as i64);
        let chosen = by_meta.get(&key).and_then(|v| v.iter().copied().find(|&i| !used[i]));
        if let Some(i) = chosen {
            used[i] = true;
            to_local.insert(bt.track_key.clone(), local[i].id.clone());
            matched_by_metadata += 1;
        } else {
            unmatched += 1;
        }
    }
    Ok(TrackMapping { to_local, local, matched_by_path, matched_by_metadata, unmatched })
}

// ---------------------------------------------------------------------------
// Transactional import
// ---------------------------------------------------------------------------

fn update_track_stats(
    tx: &Connection,
    local_id: &str,
    bt: &BundleTrack,
    replace: bool,
) -> Result<bool, StoreError> {
    let (old_count, old_ms, old_added, old_last): (i64, i64, i64, Option<i64>) = tx.query_row(
        "SELECT play_count, played_ms, date_added_ms, last_played_at_ms FROM tracks WHERE id = ?1",
        params![local_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let (new_count, new_ms, new_added, new_last) = if replace {
        (
            bt.play_count as i64,
            bt.played_ms as i64,
            bt.date_added_ms,
            bt.last_played_at_ms,
        )
    } else {
        let last = match (old_last, bt.last_played_at_ms) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (None, Some(b)) => Some(b),
            (a, None) => a,
        };
        (
            old_count.max(bt.play_count as i64),
            old_ms.max(bt.played_ms as i64),
            old_added.min(bt.date_added_ms),
            last,
        )
    };
    if (old_count, old_ms, old_added, old_last) == (new_count, new_ms, new_added, new_last) {
        return Ok(false);
    }
    tx.execute(
        "UPDATE tracks SET play_count = ?1, played_ms = ?2, date_added_ms = ?3, last_played_at_ms = ?4 WHERE id = ?5",
        params![new_count, new_ms, new_added, new_last, local_id],
    )?;
    Ok(true)
}

fn unique_import_name(tx: &Connection, table: &str, base: &str) -> Result<String, StoreError> {
    debug_assert!(matches!(table, "playlists" | "smart_playlists" | "saved_searches"));
    let base = base.trim();
    let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE name_norm = ?1)");
    let norm = name_norm(base);
    let exists: i64 = tx.query_row(&sql, params![norm], |r| r.get(0))?;
    if exists == 0 {
        return Ok(base.to_string());
    }
    for n in 1u32..=100_000 {
        let candidate = if n == 1 {
            format!("{base} (imported)")
        } else {
            format!("{base} (imported {n})")
        };
        let exists: i64 = tx.query_row(&sql, params![name_norm(&candidate)], |r| r.get(0))?;
        if exists == 0 {
            return Ok(candidate);
        }
    }
    Err(StoreError::Conflict(format!("could not find a free imported name for {base}")))
}

impl Store {
    /// Validate and import an `aero-backup` v1 bundle.
    ///
    /// Validation (schema, formatVersion, strict field types, size/count limits,
    /// referential integrity of all `trackKey` references) happens before the
    /// single `BEGIN IMMEDIATE` transaction.  Any error rolls the transaction
    /// back completely.  See the module docs for Merge/Replace semantics.
    pub fn import_bundle(
        &mut self,
        bundle: &Value,
        _now_ms: i64,
        options: ImportOptions,
    ) -> Result<ImportReport, StoreError> {
        let env = parse_bundle(bundle)?;
        let data = &env.data;
        let replace = options.mode == ImportMode::Replace;
        let mapping = resolve_tracks(&self.conn, &data.tracks)?;

        let mut report = ImportReport { mode: options.mode, dry_run: options.dry_run, ..ImportReport::default() };
        report.tracks_in_bundle = data.tracks.len() as u32;
        report.tracks_matched_by_path = mapping.matched_by_path;
        report.tracks_matched_by_metadata = mapping.matched_by_metadata;
        report.tracks_unmatched = mapping.unmatched;
        report.unmatched.tracks = mapping.unmatched;

        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        if replace {
            // Cascades remove playlist_items.  Tracks/media and audit backups
            // stay untouched; only covered portable user data is replaced.
            tx.execute("DELETE FROM playlists", [])?;
            tx.execute("DELETE FROM favorites", [])?;
            tx.execute("DELETE FROM play_history", [])?;
            tx.execute("DELETE FROM smart_playlists", [])?;
            tx.execute("DELETE FROM saved_searches", [])?;
            tx.execute("DELETE FROM search_history", [])?;
            tx.execute("DELETE FROM tag_edit_log", [])?;
            tx.execute("DELETE FROM app_kv", [])?;
            tx.execute("DELETE FROM sources", [])?;
        }

        // ---- matched track counters ----
        let mut mapped_local_ids: HashSet<String> = HashSet::new();
        for bt in &data.tracks {
            let Some(local_id) = mapping.to_local.get(&bt.track_key) else { continue };
            mapped_local_ids.insert(local_id.clone());
            if update_track_stats(&tx, local_id, bt, replace)? {
                report.tracks_stats_updated += 1;
            }
        }
        if replace {
            // No stale counters may survive on local tracks absent from the bundle.
            for lt in &mapping.local {
                if mapped_local_ids.contains(&lt.id) {
                    continue;
                }
                let changed = tx.execute(
                    "UPDATE tracks SET play_count = 0, played_ms = 0, last_played_at_ms = NULL \
                     WHERE id = ?1 AND (play_count <> 0 OR played_ms <> 0 OR last_played_at_ms IS NOT NULL)",
                    params![lt.id],
                )?;
                if changed > 0 {
                    report.tracks_stats_updated += 1;
                }
            }
        }

        // ---- playlists + ordered items ----
        for p in &data.playlists {
            if !replace {
                let exists: Option<String> = tx
                    .query_row("SELECT id FROM playlists WHERE id = ?1", params![p.id], |r| r.get(0))
                    .optional()?;
                if exists.is_some() {
                    report.playlists_skipped += 1;
                    continue;
                }
            }
            let final_name = if replace {
                p.name.trim().to_string()
            } else {
                let chosen = unique_import_name(&tx, "playlists", &p.name)?;
                if chosen != p.name.trim() {
                    report.playlists_renamed += 1;
                    report.renames.push(ImportRename {
                        kind: "playlist".to_string(),
                        id: p.id.clone(),
                        from: p.name.clone(),
                        to: chosen.clone(),
                    });
                }
                chosen
            };
            tx.execute(
                "INSERT INTO playlists (id, name, name_norm, description, created_at_ms, updated_at_ms, builtin) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    p.id,
                    final_name,
                    name_norm(&final_name),
                    p.description,
                    p.created_at_ms,
                    p.updated_at_ms,
                    if p.builtin { 1i64 } else { 0i64 }
                ],
            )?;
            report.playlists_imported += 1;
            let mut position: i64 = 0;
            for item in &p.items {
                match mapping.to_local.get(&item.track_key) {
                    Some(local_id) => {
                        tx.execute(
                            "INSERT INTO playlist_items (playlist_id, position, track_id, added_at_ms) \
                             VALUES (?1, ?2, ?3, ?4)",
                            params![p.id, position, local_id, item.added_at_ms],
                        )?;
                        position += 1;
                        report.playlist_items_imported += 1;
                    }
                    None => {
                        report.playlist_items_unmatched += 1;
                        report.unmatched.playlist_items += 1;
                    }
                }
            }
        }

        // ---- smart playlists ----
        for s in &data.smart_playlists {
            if !replace {
                let exists: Option<String> = tx
                    .query_row("SELECT id FROM smart_playlists WHERE id = ?1", params![s.id], |r| r.get(0))
                    .optional()?;
                if exists.is_some() {
                    report.smart_playlists_skipped += 1;
                    continue;
                }
            }
            let final_name = if replace {
                s.name.trim().to_string()
            } else {
                let chosen = unique_import_name(&tx, "smart_playlists", &s.name)?;
                if chosen != s.name.trim() {
                    report.smart_playlists_renamed += 1;
                    report.renames.push(ImportRename {
                        kind: "smartPlaylist".to_string(),
                        id: s.id.clone(),
                        from: s.name.clone(),
                        to: chosen.clone(),
                    });
                }
                chosen
            };
            let rules_json = serde_json::to_string(&s.rules)
                .map_err(|e| StoreError::Invalid(format!("encode smart playlist rules: {e}")))?;
            tx.execute(
                "INSERT INTO smart_playlists (id, name, name_norm, description, rules_json, created_at_ms, updated_at_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    s.id,
                    final_name,
                    name_norm(&final_name),
                    s.description,
                    rules_json,
                    s.created_at_ms,
                    s.updated_at_ms
                ],
            )?;
            report.smart_playlists_imported += 1;
        }

        // ---- saved searches ----
        for s in &data.saved_searches {
            if !replace {
                let exists: Option<String> = tx
                    .query_row("SELECT id FROM saved_searches WHERE id = ?1", params![s.id], |r| r.get(0))
                    .optional()?;
                if exists.is_some() {
                    report.saved_searches_skipped += 1;
                    continue;
                }
            }
            let final_name = if replace {
                s.name.trim().to_string()
            } else {
                let chosen = unique_import_name(&tx, "saved_searches", &s.name)?;
                if chosen != s.name.trim() {
                    report.saved_searches_renamed += 1;
                    report.renames.push(ImportRename {
                        kind: "savedSearch".to_string(),
                        id: s.id.clone(),
                        from: s.name.clone(),
                        to: chosen.clone(),
                    });
                }
                chosen
            };
            let filters_json = match &s.filters {
                Some(v) => Some(
                    serde_json::to_string(v)
                        .map_err(|e| StoreError::Invalid(format!("encode saved search filters: {e}")))?,
                ),
                None => None,
            };
            tx.execute(
                "INSERT INTO saved_searches (id, name, name_norm, query, filters_json, created_at_ms, updated_at_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    s.id,
                    final_name,
                    name_norm(&final_name),
                    s.query,
                    filters_json,
                    s.created_at_ms,
                    s.updated_at_ms
                ],
            )?;
            report.saved_searches_imported += 1;
        }

        // ---- favorites ----
        for f in &data.favorites {
            let Some(local_id) = mapping.to_local.get(&f.track_key) else {
                report.favorites_unmatched += 1;
                report.unmatched.favorites += 1;
                continue;
            };
            if !replace {
                let exists: Option<i64> = tx
                    .query_row("SELECT 1 FROM favorites WHERE track_id = ?1", params![local_id], |r| r.get(0))
                    .optional()?;
                if exists.is_some() {
                    report.favorites_skipped += 1;
                    continue;
                }
            }
            tx.execute(
                "INSERT INTO favorites (track_id, created_at_ms) VALUES (?1, ?2)",
                params![local_id, f.created_at_ms],
            )?;
            report.favorites_imported += 1;
        }

        // ---- history (ids and timestamps preserved; idempotent by id/natural tuple) ----
        for h in &data.history {
            let Some(local_id) = mapping.to_local.get(&h.track_key) else {
                report.history_unmatched += 1;
                report.unmatched.history += 1;
                continue;
            };
            let listened = h.listened_ms as i64;
            let completed = if h.completed { 1i64 } else { 0i64 };
            if !replace {
                let existing: Option<(String, i64, i64, i64, i64)> = tx
                    .query_row(
                        "SELECT track_id, started_at_ms, ended_at_ms, listened_ms, completed FROM play_history WHERE id = ?1",
                        params![h.id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                    )
                    .optional()?;
                if let Some((et, es, ee, el, ec)) = existing {
                    if et == *local_id && es == h.started_at_ms && ee == h.ended_at_ms && el == listened && ec == completed {
                        report.history_skipped += 1;
                        continue;
                    }
                }
                // Same-source re-import after an id collision was re-keyed on
                // the first pass: the natural event tuple is already present.
                let natural: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM play_history WHERE track_id = ?1 AND started_at_ms = ?2 AND ended_at_ms = ?3 \
                     AND listened_ms = ?4 AND completed = ?5 AND id <> ?6",
                    params![local_id, h.started_at_ms, h.ended_at_ms, listened, completed, h.id],
                    |r| r.get(0),
                )?;
                if natural > 0 {
                    report.history_skipped += 1;
                    continue;
                }
            }
            // If our original id is occupied by a different local event, let
            // SQLite allocate a fresh autoincrement id for this imported event.
            let id_free: i64 = tx.query_row(
                "SELECT COUNT(*) FROM play_history WHERE id = ?1",
                params![h.id],
                |r| r.get(0),
            )?;
            if id_free == 0 {
                tx.execute(
                    "INSERT INTO play_history (id, track_id, started_at_ms, ended_at_ms, listened_ms, completed) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![h.id, local_id, h.started_at_ms, h.ended_at_ms, listened, completed],
                )?;
            } else {
                tx.execute(
                    "INSERT INTO play_history (track_id, started_at_ms, ended_at_ms, listened_ms, completed) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![local_id, h.started_at_ms, h.ended_at_ms, listened, completed],
                )?;
            }
            report.history_imported += 1;
        }

        // ---- search history ----
        for s in &data.search_history {
            let query = s.query.trim();
            let norm = query.to_lowercase();
            if replace {
                tx.execute(
                    "INSERT INTO search_history (query_norm, query, searched_at_ms, result_count) VALUES (?1, ?2, ?3, ?4)",
                    params![norm, query, s.searched_at_ms, s.result_count as i64],
                )?;
                report.search_history_imported += 1;
            } else {
                let existing: Option<i64> = tx
                    .query_row(
                        "SELECT searched_at_ms FROM search_history WHERE query_norm = ?1",
                        params![norm],
                        |r| r.get(0),
                    )
                    .optional()?;
                match existing {
                    None => {
                        tx.execute(
                            "INSERT INTO search_history (query_norm, query, searched_at_ms, result_count) VALUES (?1, ?2, ?3, ?4)",
                            params![norm, query, s.searched_at_ms, s.result_count as i64],
                        )?;
                        report.search_history_imported += 1;
                    }
                    Some(old_ts) if s.searched_at_ms > old_ts => {
                        tx.execute(
                            "UPDATE search_history SET query = ?1, searched_at_ms = ?2, result_count = ?3 WHERE query_norm = ?4",
                            params![query, s.searched_at_ms, s.result_count as i64, norm],
                        )?;
                        report.search_history_imported += 1;
                    }
                    Some(_) => report.search_history_skipped += 1,
                }
            }
        }

        // ---- tag edit undo log (raw opaque before/after JSON preserved) ----
        for t in &data.tag_edit_log {
            let changed = tx.execute(
                "INSERT OR IGNORE INTO tag_edit_log \
                 (undo_id, edit_id, applied_at_ms, undone_at_ms, updated, summary, before_json, after_json) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    t.undo_id,
                    t.edit_id,
                    t.applied_at_ms,
                    t.undone_at_ms,
                    t.updated as i64,
                    t.summary,
                    t.before_json,
                    t.after_json
                ],
            )?;
            if changed > 0 {
                report.tag_edits_imported += 1;
            } else {
                report.tag_edits_skipped += 1;
            }
        }

        // ---- sources ----
        for s in &data.sources {
            if !replace {
                let exists: Option<String> = tx
                    .query_row("SELECT id FROM sources WHERE id = ?1", params![s.id], |r| r.get(0))
                    .optional()?;
                if exists.is_some() {
                    report.sources_skipped += 1;
                    continue;
                }
            }
            let caps_json = serde_json::to_string(&s.capabilities)
                .map_err(|e| StoreError::Invalid(format!("encode source capabilities: {e}")))?;
            tx.execute(
                "INSERT INTO sources (id, kind, name, description, enabled, builtin, capabilities_json, created_at_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    s.id,
                    s.kind,
                    s.name,
                    s.description,
                    if s.enabled { 1i64 } else { 0i64 },
                    if s.builtin { 1i64 } else { 0i64 },
                    caps_json,
                    s.created_at_ms
                ],
            )?;
            report.sources_imported += 1;
        }

        // ---- settings overwrite key-by-key in both modes ----
        for s in &data.settings {
            tx.execute(
                "INSERT INTO app_kv (\"key\", \"value\", updated_at_ms) VALUES (?1, ?2, ?3) \
                 ON CONFLICT(\"key\") DO UPDATE SET \"value\" = excluded.\"value\", updated_at_ms = excluded.updated_at_ms",
                params![s.key, s.value, s.updated_at_ms],
            )?;
            report.settings_imported += 1;
        }

        let _ = _now_ms; // reserved for future audit logging; exported timestamps stay authoritative
        if options.dry_run {
            tx.rollback()?;
        } else {
            tx.commit()?;
        }
        Ok(report)
    }
}
