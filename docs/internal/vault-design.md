# Aero Music round 3 — vault, recovery and portable transfer

Owner: `aero-store` (`crates/aero-store/src/{vault,transfer,migrate}.rs`).

## 1. Schema and migration safety

- Latest schema version: **4** (`LATEST_SCHEMA_VERSION = 4`).
- `migrations/0004_round3.sql` is additive: it only creates `backup_log` and
  `idx_backup_log_created`. `backup_log` is an operational audit mirror of the
  adjacent backup manifests; it is **not** exported as user data.
- All normal upgrades (`Store::open`, `Store::open_at_version`,
  `Store::migrate_to`) go through `migrate_to_with`:
  1. If the database is file-backed and already has a version or application
     tables, it first writes a consistent online-backup snapshot to
     `<db parent>/backups/pre-migration-v{from}-to-v{to}-{nowMs}-{suffix}.sqlite`
     plus its manifest. Fresh/empty databases and in-memory stores never create
     pre-migration files.
  2. Each migration still runs in its own transaction (DDL + bookkeeping row +
     `PRAGMA user_version`).
  3. If any step fails after earlier steps committed, the original content is
     restored in place with SQLite's online backup API from the pre-migration
     file. The error is `StoreError::Migration` and says either that automatic
     rollback restored schema `v{baseline}` from backup `<id>`, or that the
     backup is preserved but in-place restore failed.
- `Store::migrate_with` remains the low-level arbitrary-migration test hook and
  only provides per-step transaction rollback. `Store::migrate_to_with(target,
  &[Migration])` is the doc-hidden test hook used to inject a broken pending
  step while exercising the real production backup/restore path.
- Existing repository tests were updated only for the expected schema number
  (3 → 4) and the old "unknown version 4" assertion now uses version 5.

## 2. Backups, integrity and recovery

### Public API (all re-exported from `aero_store`)

```rust
pub const LATEST_SCHEMA_VERSION: u32 = 4;

impl Store {
    pub fn schema_version(&self) -> Result<u32, StoreError>;
    pub fn integrity_check(&self) -> Result<IntegrityReport, StoreError>;
    pub fn checkpoint(&self) -> Result<CheckpointReport, StoreError>;
    pub fn vacuum_into(&self, dest: &Path) -> Result<(), StoreError>;
    pub fn create_backup(&self, backups_dir: &Path, label: &str, now_ms: i64)
        -> Result<BackupInfo, StoreError>;
    pub fn list_backups(backups_dir: &Path) -> Result<Vec<BackupInfo>, StoreError>;
    pub fn restore_backup(db_path: &Path, backups_dir: &Path, backup_id: &str)
        -> Result<RestoreReport, StoreError>;
    pub fn recover_from_latest_backup(db_path: &Path, backups_dir: &Path)
        -> Result<RestoreReport, StoreError>;
}
```

`IntegrityReport` carries `ok`, `integrityCheck`, `quickCheck`,
`foreignKeyViolations`, `schemaVersion`, `pageSize`, `pageCount`,
`freelistCount`, `fileSizeBytes`, `walSizeBytes`, `journalMode`.
`CheckpointReport` carries `busy`, `logFrames`, `checkpointedFrames`.
`BackupInfo` carries `id`, `fileName`, `kind` (`manual` / `preMigration` /
`preRestore`), `createdAtMs`, `schemaVersion`, `byteSize`, `sha256`, optional
`label`, `fromVersion`, `toVersion`.
`RestoreReport` carries `backupId`, `restoredAtMs`, `sha256`, `byteSize`,
`schemaVersion`, `safetyBackup: Option<BackupInfo>` and `integrity`.

### Layout and checksums

`<data_dir>/backups/<id>.sqlite` and `<id>.manifest.json`. Manifests use
`schema: "aero-backup-manifest"`, `formatVersion: 1`, embedded `backup`.
SHA-256 is implemented in-crate (no extra lockfile dependency) and writes
lower-case hex. Backups are created with SQLite's online backup API, fsynced,
hash-checked and integrity-checked before publication. No backup file is
overwritten or automatically deleted.

### Restore contract

`restore_backup` is associated because it replaces the primary file. **Drop all
`Store`/raw SQLite connections, then restore and reopen with `Store::open`.**
The service owns that lifecycle. `backups_dir` is the app's `<data_dir>/backups`.
Backup ids are restricted to ASCII alphanumerics, `-` and `_`; a manifest's
`fileName` must be exactly `<id>.sqlite`, so an id/manifest cannot escape the
backups directory.

Order:

1. Read manifest; validate byte size, SHA-256 and SQLite integrity of the
   backup; reject a newer-than-supported backup schema. This happens before any
   write to the primary or backups directory.
2. Checkpoint the primary and save a `pre-restore-*` safety copy. A healthy
   primary is checkpointed and snapshotted via the online API. If SQLite cannot
   read the damaged primary, fall back to raw copies of the main DB and its
   `-wal`/`-shm`/`-journal` sidecars. Such a raw forensic copy can itself be
   corrupt; it is for evidence, never auto-deleted and will be skipped as a
   recovery source if it fails validation.
3. Remove stale sidecars, copy the verified backup to a sibling temp file,
   fsync and re-hash the temp, atomically rename it over the primary, verify
   integrity of the result. An older backup is left at its old schema version;
   the next `Store::open` migrates it forward (taking its own pre-migration
   backup).

`recover_from_latest_backup` lists manifests newest-first (`createdAtMs`, then
id), picks the first passing checksum + integrity validation, and restores it
through the same path. All existing backups remain on disk. It only reads
manifests/backup files inside the supplied `backups_dir` and writes the target
`db_path` plus safety copy in `backups_dir`.

`vacuum_into` uses `VACUUM INTO` to a new fsynced file; `checkpoint` runs
`PRAGMA wal_checkpoint(TRUNCATE)`. Neither is used by restore in place of the
explicit safety/rename sequence above.

## 3. Portable export / import

### Public API

```rust
pub const EXPORT_SCHEMA: &str = "aero-backup";
pub const EXPORT_FORMAT_VERSION: u32 = 1;
pub const EXPORT_APP_VERSION: &str = "0.3.0";
pub fn track_external_key(file_path: &str) -> String;

pub enum ImportMode { Merge, Replace } // serde "merge" / "replace"
pub struct ImportOptions { pub mode: ImportMode, pub dry_run: bool }
impl Default for ImportOptions; // Merge, dry_run=false
impl ImportOptions {
    pub fn merge() -> Self;
    pub fn replace() -> Self;
    pub fn dry_run(self) -> Self;
}

impl Store {
    pub fn export_bundle(&self, now_ms: i64) -> Result<serde_json::Value, StoreError>;
    pub fn import_bundle(&mut self, bundle: &serde_json::Value, now_ms: i64,
        options: ImportOptions) -> Result<ImportReport, StoreError>;
}
```

`now_ms` in export sets `exportedAtMs`. `now_ms` in import is currently reserved
(exported entity timestamps are authoritative). Reports serialize camelCase with
the exact `ImportMode`/`ImportOptions`, `ImportReport` (per-entity imported /
skipped / renamed counts, `tracksMatchedByPath`, `tracksMatchedByMetadata`,
`unmatched: {tracks, playlistItems, favorites, history}`, `renames` entries
`{kind,id,from,to}`) and `UnmatchedCounts` types re-exported from `aero_store`.

### Shape and contents

Top level: `schema`, `formatVersion`, `exportedAtMs`, `appVersion`, `data`.
`data` contains sorted arrays: `tracks`, `playlists` (items inline in position
order), `favorites`, `history`, `smartPlaylists`, `savedSearches`,
`searchHistory`, `tagEditLog`, `settings`, `sources`.

- Tracks: original `trackId` + `trackKey` + title/artists/album/albumArtist/
  durationMs/format/filePath fingerprint + playback counters (`playCount`,
  `playedMs`, `dateAddedMs`, `lastPlayedAtMs`). No lyrics, cover blobs, local
  folder ids, scan fingerprints or DB indexes.
- Collections reference tracks only by `trackKey`:
  `path:<sha256(lower-case(normalized user music path))>`.
- `settings` is the full portable `app_kv` snapshot as `{key,value,updatedAtMs}`
  including `state.settings`, `state.view`, `state.equalizer`,
  `state.replayGain`, `state.transition`, `state.personalization`, queue/playback
  state and custom state keys. Deliberately excluded: `artwork.*`/`cache.*`
  (cache/data-dir paths) and keys containing token/secret/password/passwd/
  credential/cookie/authorization/session. No cover blobs are exported.
- `tagEditLog` preserves raw before/after JSON as opaque data. Restored on the
  same/normalized fresh library for roundtrip fidelity; undo payloads containing
  original local ids may not be meaningful after remapping to different local ids.
- `sources` preserves built-in and custom source descriptors. `backup_log` is
  operational and excluded. Export is read-only and does not checkpoint.

### Import validation and atomicity

Before any write, the value is serialized to enforce a 64 MiB bundle cap, then
deserialized with `deny_unknown_fields` into v1 typed structs. Schema/version
must match. Counts have explicit limits (tracks 200k, playlists 10k, items per
playlist 100k / total 1M, favorites 200k, history 1M, smart 5k, saved 5k,
search history 50k, tag edits 10k, settings 5k, sources 128; KV values ≤4 MiB;
structured rules/filters ≤4 MiB). Text lengths, non-negative ranges, duplicate
ids/names/keys and all track-key references are checked; a track's `trackKey`
must equal the fingerprint of its `filePath`. Restricted KV keys are rejected.
The whole import then runs inside one `BEGIN IMMEDIATE` transaction. Any error
rolls back all changes. `dryRun` runs the actual operations/conflict logic in
that transaction, computes the real report, then rolls back.

### Track remapping

Bundle tracks are matched to existing local rows one-to-one: first by normalized
file path (lower-cased on Windows), then by metadata fingerprint
`(trimmed-lowercase title, lower-cased artist list, durationMs)`. Matching never
rewrites local ids/paths and never creates placeholder tracks. Unmatched bundle
tracks and references to them are omitted and counted. Playlist remaining items
are compacted into positions `0..n-1`, preserving order and `addedAtMs`.

### Merge vs Replace

| Area | Merge | Replace |
| --- | --- | --- |
| Scope | Preserves existing rows; adds missing entities | Clears and rewrites covered tables in one tx |
| Entity id already exists | Skip bundle entity (this makes re-import idempotent) | Tables empty, original id written |
| Playlist / smart playlist / saved search name collides with a different id | Import under `<name> (imported)`, then `(imported 2)`… with original id; increment `renamed`, record `renames` | No collision after clear; names exact |
| Favorites existing | Skip incoming favorite, keep original timestamp | Exact bundle rows |
| History | Skip if same id and tuple, or same natural `(localTrack,start,end,listened,completed)` tuple; otherwise insert with original id if free, else allocate new autoincrement id | Exact bundle ids/timestamps for matched tracks |
| Search history | Insert if missing; update only when bundle timestamp is newer; else skip | Exact bundle rows |
| Smart/saved/tag/sources | Skip existing ids; sources existing id skipped; tag `INSERT OR IGNORE` | Exact bundle rows |
| Settings | Overwrite key-by-key with bundle value + timestamp | Clear all KV then insert bundle settings |
| Matched track counters | `max(playCount)`, `max(playedMs)`, earlier `dateAddedMs`, latest `lastPlayedAtMs`; metadata/availability stays local | Exact bundle counters/date/last-played; local metadata/availability stays local |
| Unmatched local tracks | Untouched | Keep file/row/metadata; playback counters reset to 0/NULL |

**Roundtrip caveat:** a bundle is a user-data snapshot, not music audio or a
track recreation format. Lossless import requires the same local music library
(matching paths, or metadata-fallback matches for moved files). On a fresh DB
with the same scanned tracks, export after import equals the source export after
normalizing only each `tracks[].trackId` diagnostic field to its stable
`trackKey` (fresh installs necessarily have different generated local ids);
all user-facing collections/settings/counters/timestamps compare exactly. Merge
intentionally keeps newer local track counters; Replace writes exact snapshot
counters. Unmatched references are reported, not fabricated.

## 4. Tests and evidence

- `tests/vault.rs`: 13 integration tests (migration auto-backup and injected
  failure rollback, fresh no-backup, backup→mutate→restore, checksum mismatch,
  corrupted primary detection/last-good recovery, fresh-library normalized
  export/import, Merge idempotence/settings/local preservation, rename
  conflicts, Replace exact/idempotent, path/metadata/unmatched remapping,
  invalid bundles + atomicity + dry runs, integrity/vacuum helpers).
- One additional ignored evidence test generates
  `docs/evidence/round3/vault-drills.json` by running ten real drills in isolated
  temp dirs and recording observed durations, counts, hashes, and outcomes.
  Run with
  `cargo test -p aero-store --test vault drill_round3_vault_evidence -- --ignored --nocapture`.
- All 9 original `tests/store.rs` integration tests and all 4 original library
  unit tests remain green (one new SHA-256 NIST-vector unit test brings library
  unit tests to 5). Debug `cargo test -p aero-store`: **27 passed, 0 failed,
  2 ignored** (the evidence drill and the pre-existing ignored doc example).

