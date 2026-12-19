//! Schema migrations and connection pragmas.
//!
//! # Migration framework
//!
//! * Versions are positive integers; the built-in chain is
//!   `1 = 0001_initial`, `2 = 0002_pinyin_search`, `3 = 0003_round2`,
//!   `4 = 0004_round3` ([`LATEST_SCHEMA_VERSION`]).
//! * Bookkeeping lives in `schema_migrations(version PRIMARY KEY, name, applied_at_ms)`
//!   **and** in `PRAGMA user_version` (both are written inside the same
//!   transaction as the migration's DDL/DML, so they can never disagree after a
//!   crash).
//! * Every migration runs in its **own transaction** (DDL + bookkeeping INSERT +
//!   `PRAGMA user_version` + COMMIT). If any statement fails, the transaction is
//!   rolled back (no tables, no index, no `schema_migrations` row, no
//!   `user_version` bump is left behind) and [`crate::StoreError::Migration`] is
//!   returned.
//! * **Round-3 automatic backup**: before the normal `migrate_to` /
//!   [`Store::open`] path applies pending built-in migrations to an existing,
//!   non-empty file-backed database, it writes a consistent online backup to
//!   `<db parent>/backups/pre-migration-v{from}-to-v{to}-*.sqlite` (plus a
//!   manifest).  If any step then fails, the original database content is
//!   restored automatically from that backup, even when earlier steps in the
//!   same upgrade had already committed.  Fresh/empty databases do not create
//!   backups.  The low-level `migrate_with` hook intentionally keeps only
//!   per-step transaction rollback because it is an arbitrary-migration test
//!   hook, not the production upgrade path.
//! * Opening an already up-to-date database is a no-op and idempotent.
//! * A database whose recorded version is newer than this build supports is
//!   rejected with [`crate::StoreError::Migration`] instead of being touched.
//!
//! `open_at_version` / `migrate_to` / `migrate_with` are public but
//! `#[doc(hidden)]`: they exist for migration tests and diagnostics.

use crate::error::StoreError;
use crate::vault::BackupKind;
use crate::Store;
use rusqlite::{backup::Progress, Connection, DatabaseName};

/// Highest schema version this build knows how to create / upgrade to.
pub const LATEST_SCHEMA_VERSION: u32 = 5;

/// One schema migration: a version number, a human-readable name and the SQL
/// script that is executed atomically inside a transaction.
///
/// Only used with [`Store::migrate_with`] (test / diagnostic hook).
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Migration {
    pub version: u32,
    pub name: String,
    pub sql: String,
}

impl Migration {
    pub fn new(version: u32, name: impl Into<String>, sql: impl Into<String>) -> Self {
        Self { version, name: name.into(), sql: sql.into() }
    }
}

/// The built-in migration chain shipped with the crate (embedded at compile time).
#[doc(hidden)]
pub fn builtin_migrations() -> Vec<Migration> {
    vec![
        Migration::new(1, "0001_initial", include_str!("../migrations/0001_initial.sql")),
        Migration::new(2, "0002_pinyin_search", include_str!("../migrations/0002_pinyin_search.sql")),
        Migration::new(3, "0003_round2", include_str!("../migrations/0003_round2.sql")),
        Migration::new(4, "0004_round3", include_str!("../migrations/0004_round3.sql")),
        Migration::new(5, "0005_media_kind", include_str!("../migrations/0005_media_kind.sql")),
    ]
}

/// Current wall-clock time as Unix milliseconds (best effort; 0 before the epoch).
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Configure a freshly opened connection: WAL, synchronous=NORMAL,
/// foreign_keys=ON, busy_timeout=5000. Must run outside a transaction.
pub(crate) fn configure_connection(conn: &Connection) -> Result<(), StoreError> {
    // `PRAGMA journal_mode` returns a row ("wal", or "memory" for :memory:), so it
    // is executed with query_row rather than execute_batch.
    let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
    conn.execute_batch("PRAGMA synchronous = NORMAL;")?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    conn.execute_batch("PRAGMA temp_store = MEMORY; PRAGMA cache_size = -32768;")?;
    conn.busy_timeout(std::time::Duration::from_millis(5000))?;
    Ok(())
}

impl Store {
    /// Apply the built-in migrations up to and including `target`.
    ///
    /// * `target > LATEST_SCHEMA_VERSION` → `Migration` error (unknown version).
    /// * `target < current` → `Migration` error (downgrades are not supported).
    /// * `target == current` → `Ok(())`.
    ///
    /// `#[doc(hidden)]` — public for tests/diagnostics.
    #[doc(hidden)]
    pub fn migrate_to(&mut self, target: u32) -> Result<(), StoreError> {
        self.migrate_to_with(target, &[])
    }

    /// Round-3 test/diagnostic variant of [`Store::migrate_to`]: `overrides`
    /// replaces built-in migrations of the same version (or appends a custom
    /// one) while keeping the real production safety behaviour — automatic
    /// pre-migration backup and automatic restore on failure.  Integration
    /// tests use this to inject a deliberately broken v4 migration without
    /// shipping any test-only branch in the normal upgrade path.
    #[doc(hidden)]
    pub fn migrate_to_with(&mut self, target: u32, overrides: &[Migration]) -> Result<(), StoreError> {
        if target > LATEST_SCHEMA_VERSION {
            return Err(StoreError::Migration(format!(
                "requested schema version {target} exceeds latest supported version {LATEST_SCHEMA_VERSION}"
            )));
        }
        let current = self.schema_version()?;
        if target < current {
            return Err(StoreError::Migration(format!(
                "cannot downgrade schema from version {current} to {target}"
            )));
        }
        if target == current {
            return Ok(());
        }
        let mut all = builtin_migrations();
        for over in overrides {
            if over.version == 0 || over.version > target {
                return Err(StoreError::Migration(format!(
                    "override migration version {} is outside the pending range 1..={target}",
                    over.version
                )));
            }
            if let Some(slot) = all.iter_mut().find(|m| m.version == over.version) {
                *slot = over.clone();
            } else {
                all.push(over.clone());
            }
        }
        let up_to: Vec<Migration> = all.into_iter().filter(|m| m.version <= target).collect();
        let baseline = current;
        let backups_dir = self.backups_dir();
        let pre_backup = if self.is_file_backed()
            && (baseline > 0 || self.has_application_tables()?)
        {
            let info = self
                .create_backup_internal(
                    &backups_dir,
                    BackupKind::PreMigration,
                    Some("automatic pre-migration backup"),
                    now_ms(),
                    Some(baseline),
                    Some(target),
                )
                .map_err(|e| {
                    StoreError::Migration(format!(
                        "pre-migration backup failed; schema left at v{baseline} and no migration was attempted: {e}"
                    ))
                })?;
            Some(info)
        } else {
            None
        };

        self.ensure_migrations_table()?;
        match self.apply_migrations(&up_to) {
            Ok(()) => {
                if let Some(info) = &pre_backup {
                    self.log_backup_best_effort(info);
                }
                Ok(())
            }
            Err(err) => {
                let Some(info) = &pre_backup else {
                    // Fresh/empty database: each step was already rolled back;
                    // there is no user data to restore.
                    return Err(err);
                };
                let backup_path = backups_dir.join(&info.file_name);
                let restore_result = (|| -> Result<(), StoreError> {
                    self.conn
                        .restore(DatabaseName::Main, &backup_path, None::<fn(Progress)>)
                        .map_err(|e| StoreError::Sqlite(format!("restore {} in place: {e}", backup_path.display())))?;
                    let restored_version = self.schema_version()?;
                    if restored_version != baseline {
                        return Err(StoreError::Migration(format!(
                            "restored schema version is {restored_version}, expected original v{baseline}"
                        )));
                    }
                    let report = self.integrity_check()?;
                    if !report.ok {
                        return Err(StoreError::Migration(format!(
                            "restored database failed integrity check: {:?}",
                            report.integrity_check
                        )));
                    }
                    Ok(())
                })();
                match restore_result {
                    Ok(()) => Err(StoreError::Migration(format!(
                        "{err}; automatic rollback restored original schema v{baseline} from pre-migration backup {}",
                        info.id
                    ))),
                    Err(restore_err) => Err(StoreError::Migration(format!(
                        "{err}; original schema v{baseline} remains preserved in pre-migration backup {}, but automatic in-place restore failed: {restore_err}",
                        info.id
                    ))),
                }
            }
        }
    }

    pub(crate) fn is_file_backed(&self) -> bool {
        self.path != std::path::Path::new(":memory:")
    }

    fn backups_dir(&self) -> std::path::PathBuf {
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        parent.join("backups")
    }

    /// Any real table other than SQLite's internal tables / our bookkeeping?
    fn has_application_tables(&self) -> Result<bool, StoreError> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name <> 'schema_migrations'",
            [],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// Low-level test / diagnostic hook: apply an arbitrary list of migrations
    /// (each in its own transaction), skipping any whose `version` is already
    /// recorded as applied.
    ///
    /// Migrations are applied in ascending `version` order. If one fails, its
    /// transaction is rolled back, nothing is recorded for it, and a
    /// [`StoreError::Migration`] naming the version is returned; migrations that
    /// committed earlier stay applied.
    ///
    /// This is how the failure-rollback test injects a broken migration:
    /// ```ignore
    /// let broken = [Migration::new(2, "broken", "CREATE TABLE x (id INTEGER); INSERT INTO nope VALUES (1);")];
    /// let err = store.migrate_with(&broken).unwrap_err();
    /// ```
    #[doc(hidden)]
    pub fn migrate_with(&mut self, migrations: &[Migration]) -> Result<(), StoreError> {
        self.ensure_migrations_table()?;
        self.apply_migrations(migrations)
    }

    /// Current schema version: the greater of `PRAGMA user_version` and the
    /// highest version recorded in `schema_migrations`. (Both are written in the
    /// same transaction; taking the max heals a database where only one side was
    /// bumped externally.)
    pub fn schema_version(&self) -> Result<u32, StoreError> {
        let user_version: i64 = self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let mut version = user_version.max(0) as u32;
        let table_exists: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
            [],
            |r| r.get(0),
        )?;
        if table_exists > 0 {
            let recorded: i64 =
                self.conn.query_row("SELECT COALESCE(MAX(version), 0) FROM schema_migrations", [], |r| r.get(0))?;
            version = version.max(recorded.max(0) as u32);
        }
        Ok(version)
    }

    pub(crate) fn ensure_migrations_table(&self) -> Result<(), StoreError> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                 version INTEGER PRIMARY KEY,
                 name TEXT NOT NULL,
                 applied_at_ms INTEGER NOT NULL
             );",
        )?;
        Ok(())
    }

    fn apply_migrations(&mut self, migrations: &[Migration]) -> Result<(), StoreError> {
        let mut current = self.schema_version()?;
        let mut sorted: Vec<&Migration> = migrations.iter().collect();
        sorted.sort_by_key(|m| m.version);

        for m in sorted {
            if m.version == 0 {
                return Err(StoreError::Migration("migration version 0 is reserved".to_string()));
            }
            if m.version <= current {
                continue; // already applied — idempotent
            }
            let step = (|| -> Result<(), StoreError> {
                let tx = self.conn.transaction()?;
                tx.execute_batch(&m.sql)
                    .map_err(|e| StoreError::Migration(format!("migration {} ({}) failed: {e}", m.version, m.name)))?;
                tx.execute(
                    "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
                    rusqlite::params![m.version as i64, m.name, now_ms()],
                )
                .map_err(|e| {
                    StoreError::Migration(format!("migration {} ({}) bookkeeping failed: {e}", m.version, m.name))
                })?;
                // `PRAGMA user_version` is transactional: it commits or rolls back
                // together with the DDL above.
                tx.execute_batch(&format!("PRAGMA user_version = {};", m.version)).map_err(|e| {
                    StoreError::Migration(format!("migration {} ({}) user_version failed: {e}", m.version, m.name))
                })?;
                tx.commit().map_err(|e| {
                    StoreError::Migration(format!("migration {} ({}) commit failed: {e}", m.version, m.name))
                })?;
                Ok(())
            })();
            // On error the Transaction was dropped above → SQLite rolled it back.
            step?;
            current = m.version;
        }

        // Heal user_version if it lagged behind schema_migrations (e.g. a database
        // whose header was edited by an external tool). Never lowers it.
        let user_version: i64 = self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if (user_version.max(0) as u32) < current {
            self.conn.execute_batch(&format!("PRAGMA user_version = {current};"))?;
        }
        Ok(())
    }
}
