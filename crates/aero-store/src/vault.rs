//! Round-3 data resilience: integrity checks, checksummed online backups,
//! atomic restore and last-known-good recovery.
//!
//! All backup files and manifests live in one caller-supplied `backups_dir`
//! (the application passes `<data_dir>/backups`).  A backup is never deleted by
//! this module.  Restores keep a forensic `pre-restore-*` safety copy first,
//! including a raw copy of a damaged primary database.

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, DatabaseName, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::{Store, StoreError, LATEST_SCHEMA_VERSION};

const MANIFEST_SCHEMA: &str = "aero-backup-manifest";
const MANIFEST_FORMAT_VERSION: u32 = 1;

// ---------------------------------------------------------------------------
// Public report / manifest-facing types
// ---------------------------------------------------------------------------

/// Why a backup file was created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupKind {
    /// Explicitly requested by the user / service.
    Manual,
    /// Automatic snapshot taken before a schema upgrade.
    PreMigration,
    /// Automatic safety copy of the live database immediately before restore.
    PreRestore,
}

impl BackupKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BackupKind::Manual => "manual",
            BackupKind::PreMigration => "preMigration",
            BackupKind::PreRestore => "preRestore",
        }
    }
}

/// One coherent SQLite snapshot.  `id` is the manifest/backup identifier;
/// `file_name` is always `<id>.sqlite` inside the backups directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInfo {
    pub id: String,
    pub file_name: String,
    pub kind: BackupKind,
    pub created_at_ms: i64,
    pub schema_version: u32,
    pub byte_size: u64,
    /// Lower-case hex SHA-256 of the complete backup SQLite file.
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_version: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_version: Option<u32>,
}

/// One row returned by `PRAGMA foreign_key_check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForeignKeyViolation {
    pub table: String,
    pub rowid: Option<i64>,
    pub parent: String,
    pub fkid: i64,
}

/// Result of `PRAGMA integrity_check`, `PRAGMA quick_check`, the foreign-key
/// check and the page/file counters of one SQLite database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrityReport {
    pub ok: bool,
    pub integrity_check: Vec<String>,
    pub quick_check: Vec<String>,
    pub foreign_key_violations: Vec<ForeignKeyViolation>,
    pub schema_version: u32,
    pub page_size: u32,
    pub page_count: u32,
    pub freelist_count: u32,
    pub file_size_bytes: u64,
    /// Size of the adjacent `-wal` file, or 0 when there is none.
    pub wal_size_bytes: u64,
    pub journal_mode: String,
}

/// Result of [`Store::checkpoint`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointReport {
    pub busy: bool,
    pub log_frames: u32,
    pub checkpointed_frames: u32,
}

/// Result of [`Store::restore_backup`] / [`Store::recover_from_latest_backup`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReport {
    pub backup_id: String,
    pub restored_at_ms: i64,
    pub sha256: String,
    pub byte_size: u64,
    /// Schema version of the restored file.  Reopen through [`Store::open`] to
    /// migrate an older backup forward (which takes its own pre-migration copy).
    pub schema_version: u32,
    /// Always present when a primary database existed before the restore.
    pub safety_backup: Option<BackupInfo>,
    pub integrity: IntegrityReport,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredManifest {
    schema: String,
    format_version: u32,
    backup: BackupInfo,
}

// ---------------------------------------------------------------------------
// Small filesystem helpers
// ---------------------------------------------------------------------------

pub(crate) fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

pub(crate) fn fsync_file(path: &Path) -> Result<(), StoreError> {
    let file = OpenOptions::new().read(true).write(true).open(path)?;
    file.sync_all()?;
    Ok(())
}

pub(crate) fn fsync_dir_best_effort(dir: &Path) {
    #[cfg(unix)]
    {
        if let Ok(f) = File::open(dir) {
            let _ = f.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
}

fn remove_if_exists(path: &Path) -> Result<(), StoreError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(StoreError::Io(format!("remove {}: {e}", path.display()))),
    }
}

fn clean_backup_temps(tmp: &Path) {
    let _ = fs::remove_file(tmp);
    for suffix in ["-journal", "-wal", "-shm"] {
        let _ = fs::remove_file(sidecar_path(tmp, suffix));
    }
}

fn suffix8() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_string()
}

// ---------------------------------------------------------------------------
// SHA-256 (self-contained so the crate needs no extra lockfile dependency)
// ---------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(SHA256_K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, val) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(val);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            let take = need.min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.state, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            Self::compress(&mut self.state, &block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        while self.buf_len != 56 {
            self.update(&[0]);
        }
        // `update` adjusts total_len, which no longer matters; emit the original
        // message length captured above.
        let mut block = self.buf;
        block[56..64].copy_from_slice(&bit_len.to_be_bytes());
        Self::compress(&mut self.state, &block);
        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex(&h.finalize())
}

fn sha256_file(path: &Path) -> Result<(String, u64), StoreError> {
    let mut file = File::open(path).map_err(|e| StoreError::Io(format!("open {} for hashing: {e}", path.display())))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|e| StoreError::Io(format!("read {} for hashing: {e}", path.display())))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hex(&h.finalize()), total))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod sha_tests {
    use super::sha256_hex;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(sha256_hex(&vec![b'a'; 1000]), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
    }
}

// ---------------------------------------------------------------------------
// Integrity / checkpoint / vacuum helpers
// ---------------------------------------------------------------------------

fn schema_version_conn(conn: &Connection) -> rusqlite::Result<u32> {
    let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let mut version = user_version.max(0) as u32;
    let table_exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
        [],
        |r| r.get(0),
    )?;
    if table_exists > 0 {
        let recorded: i64 = conn.query_row("SELECT COALESCE(MAX(version), 0) FROM schema_migrations", [], |r| r.get(0))?;
        version = version.max(recorded.max(0) as u32);
    }
    Ok(version)
}

fn integrity_check_conn(conn: &Connection, path: &Path) -> Result<IntegrityReport, StoreError> {
    let integrity_check: Vec<String> = {
        let mut stmt = conn.prepare("PRAGMA integrity_check")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let quick_check: Vec<String> = {
        let mut stmt = conn.prepare("PRAGMA quick_check")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let foreign_key_violations: Vec<ForeignKeyViolation> = {
        let mut stmt = conn.prepare("PRAGMA foreign_key_check")?;
        let rows = stmt.query_map([], |r| {
            Ok(ForeignKeyViolation {
                table: r.get::<_, String>(0)?,
                rowid: r.get::<_, Option<i64>>(1)?,
                parent: r.get::<_, String>(2)?,
                fkid: r.get::<_, i64>(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let page_size: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
    let page_count: i64 = conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    let freelist_count: i64 = conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
    let journal_mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
    let db_size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let wal_size = fs::metadata(sidecar_path(path, "-wal")).map(|m| m.len()).unwrap_or(0);
    let ok = integrity_check.len() == 1
        && integrity_check[0].eq_ignore_ascii_case("ok")
        && quick_check.len() == 1
        && quick_check[0].eq_ignore_ascii_case("ok")
        && foreign_key_violations.is_empty();
    Ok(IntegrityReport {
        ok,
        integrity_check,
        quick_check,
        foreign_key_violations,
        schema_version: schema_version_conn(conn)?,
        page_size: page_size.max(0) as u32,
        page_count: page_count.max(0) as u32,
        freelist_count: freelist_count.max(0) as u32,
        file_size_bytes: db_size,
        wal_size_bytes: wal_size,
        journal_mode,
    })
}

fn integrity_check_path(path: &Path) -> Result<IntegrityReport, StoreError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)
        .map_err(|e| StoreError::Sqlite(format!("open {} read-only: {e}", path.display())))?;
    integrity_check_conn(&conn, path)
}

impl Store {
    /// Run `PRAGMA integrity_check`, `PRAGMA quick_check` and
    /// `PRAGMA foreign_key_check` on the live connection, plus page/file sizes.
    /// A corrupt database can also make this return `Err(Sqlite)`; callers
    /// should treat either an error or `!report.ok` as unhealthy.
    pub fn integrity_check(&self) -> Result<IntegrityReport, StoreError> {
        integrity_check_conn(&self.conn, &self.path)
    }

    /// Fold the WAL back into the main database.  Read-only (`&self`) because
    /// SQLite checkpoints are driven by a PRAGMA, not a Rust `&mut` write.
    pub fn checkpoint(&self) -> Result<CheckpointReport, StoreError> {
        let (busy, log, checkpointed): (i64, i64, i64) =
            self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(CheckpointReport {
            busy: busy != 0,
            log_frames: log.max(0) as u32,
            checkpointed_frames: checkpointed.max(0) as u32,
        })
    }

    /// Write a consistent compact copy of the live database to a new file via
    /// SQLite's `VACUUM INTO` (including committed WAL contents), then fsync.
    /// `dest` must not already exist.
    pub fn vacuum_into(&self, dest: &Path) -> Result<(), StoreError> {
        if dest.as_os_str().is_empty() {
            return Err(StoreError::Invalid("vacuum destination must not be empty".to_string()));
        }
        if dest.exists() {
            return Err(StoreError::Invalid(format!("vacuum destination already exists: {}", dest.display())));
        }
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let dest_str = dest.to_string_lossy().into_owned();
        self.conn.execute("VACUUM INTO ?1", rusqlite::params![dest_str])?;
        fsync_file(dest)?;
        if let Some(parent) = dest.parent() {
            fsync_dir_best_effort(parent);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Manifests, listing, backup creation
// ---------------------------------------------------------------------------

fn valid_backup_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn manifest_path(backups_dir: &Path, id: &str) -> PathBuf {
    backups_dir.join(format!("{id}.manifest.json"))
}

fn backup_file_path_for(backups_dir: &Path, info: &BackupInfo) -> Result<PathBuf, StoreError> {
    if !valid_backup_id(&info.id) {
        return Err(StoreError::Invalid(format!("invalid backup id: {}", info.id)));
    }
    let expected_name = format!("{}.sqlite", info.id);
    if info.file_name != expected_name {
        return Err(StoreError::Invalid(format!(
            "backup {} manifest names unexpected file {}",
            info.id, info.file_name
        )));
    }
    Ok(backups_dir.join(&expected_name))
}

fn read_manifest(backups_dir: &Path, id: &str) -> Result<BackupInfo, StoreError> {
    if !valid_backup_id(id) {
        return Err(StoreError::Invalid(format!("invalid backup id: {id}")));
    }
    let path = manifest_path(backups_dir, id);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(StoreError::NotFound(format!("backup {id}")));
        }
        Err(e) => return Err(StoreError::Io(format!("read manifest {}: {e}", path.display()))),
    };
    let manifest: StoredManifest = serde_json::from_slice(&bytes)
        .map_err(|e| StoreError::Invalid(format!("backup {id} has an invalid manifest: {e}")))?;
    if manifest.schema != MANIFEST_SCHEMA || manifest.format_version != MANIFEST_FORMAT_VERSION {
        return Err(StoreError::Invalid(format!("backup {id} uses an unsupported manifest format")));
    }
    if manifest.backup.id != id {
        return Err(StoreError::Invalid(format!("backup {id} manifest id does not match its file name")));
    }
    backup_file_path_for(backups_dir, &manifest.backup)?;
    Ok(manifest.backup)
}

fn write_manifest(backups_dir: &Path, info: &BackupInfo) -> Result<(), StoreError> {
    fs::create_dir_all(backups_dir)?;
    let manifest = StoredManifest {
        schema: MANIFEST_SCHEMA.to_string(),
        format_version: MANIFEST_FORMAT_VERSION,
        backup: info.clone(),
    };
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| StoreError::Io(format!("encode backup manifest: {e}")))?;
    let tmp = backups_dir.join(format!(".{}.manifest.tmp", info.id));
    let final_path = manifest_path(backups_dir, &info.id);
    fs::write(&tmp, &bytes).map_err(|e| StoreError::Io(format!("write {}: {e}", tmp.display())))?;
    if let Err(e) = fsync_file(&tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, &final_path) {
        let _ = fs::remove_file(&tmp);
        return Err(StoreError::Io(format!("publish manifest {}: {e}", final_path.display())));
    }
    fsync_dir_best_effort(backups_dir);
    Ok(())
}

fn sanitize_label(label: &str) -> String {
    let mut out = String::new();
    for ch in label.trim().chars() {
        if out.len() >= 40 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

impl Store {
    /// Create a consistent online backup of the live database (WAL included)
    /// under `backups_dir`, fsync it, verify its checksum and SQLite integrity,
    /// then publish `<id>.sqlite` + `<id>.manifest.json`.
    ///
    /// `label` is an optional human label such as `"before-import"`; an empty
    /// label produces a `manual-…` id.  Never overwrites an existing backup.
    pub fn create_backup(&self, backups_dir: &Path, label: &str, now_ms: i64) -> Result<BackupInfo, StoreError> {
        let label_trim = label.trim();
        let label_opt = if label_trim.is_empty() { None } else { Some(label_trim.chars().take(128).collect::<String>()) };
        self.create_backup_internal(backups_dir, BackupKind::Manual, label_opt.as_deref(), now_ms, None, None)
    }

    pub(crate) fn create_backup_internal(
        &self,
        backups_dir: &Path,
        kind: BackupKind,
        label: Option<&str>,
        now_ms: i64,
        from_version: Option<u32>,
        to_version: Option<u32>,
    ) -> Result<BackupInfo, StoreError> {
        fs::create_dir_all(backups_dir)
            .map_err(|e| StoreError::Io(format!("create backups dir {}: {e}", backups_dir.display())))?;
        let suffix = suffix8();
        let id = match kind {
            BackupKind::Manual => match label.map(sanitize_label).filter(|s| !s.is_empty()) {
                Some(slug) if slug != "manual" => format!("manual-{slug}-{now_ms}-{suffix}"),
                _ => format!("manual-{now_ms}-{suffix}"),
            },
            BackupKind::PreMigration => format!(
                "pre-migration-v{}-to-v{}-{now_ms}-{suffix}",
                from_version.unwrap_or(0),
                to_version.unwrap_or(LATEST_SCHEMA_VERSION)
            ),
            BackupKind::PreRestore => format!("pre-restore-{now_ms}-{suffix}"),
        };
        let file_name = format!("{id}.sqlite");
        let final_path = backups_dir.join(&file_name);
        let tmp = backups_dir.join(format!(".{id}.tmp"));
        clean_backup_temps(&tmp);

        // Online backup API: source is the live connection, so committed WAL
        // frames are part of the snapshot.
        let backed_up = self
            .conn
            .backup(DatabaseName::Main, &tmp, None)
            .map_err(|e| StoreError::Sqlite(format!("online backup to {}: {e}", tmp.display())))
            .and_then(|()| fsync_file(&tmp));
        if let Err(e) = backed_up {
            clean_backup_temps(&tmp);
            return Err(e);
        }

        let hash_and_size = sha256_file(&tmp);
        let (sha256, byte_size) = match hash_and_size {
            Ok(v) => v,
            Err(e) => {
                clean_backup_temps(&tmp);
                return Err(e);
            }
        };
        let integrity = match integrity_check_path(&tmp) {
            Ok(r) if r.ok => r,
            Ok(r) => {
                clean_backup_temps(&tmp);
                return Err(StoreError::Sqlite(format!(
                    "new backup failed SQLite integrity check: {:?}",
                    r.integrity_check
                )));
            }
            Err(e) => {
                clean_backup_temps(&tmp);
                return Err(e);
            }
        };

        if let Err(e) = fs::rename(&tmp, &final_path) {
            clean_backup_temps(&tmp);
            return Err(StoreError::Io(format!("publish backup {}: {e}", final_path.display())));
        }
        fsync_dir_best_effort(backups_dir);

        let info = BackupInfo {
            id,
            file_name,
            kind,
            created_at_ms: now_ms,
            schema_version: integrity.schema_version,
            byte_size,
            sha256,
            label: label.map(str::to_string),
            from_version,
            to_version,
        };
        if let Err(e) = write_manifest(backups_dir, &info) {
            // Do not leave an unlisted snapshot that looks like a complete backup.
            let _ = fs::remove_file(&final_path);
            return Err(e);
        }
        self.log_backup_best_effort(&info);
        Ok(info)
    }

    /// List parseable backup manifests in `backups_dir`, newest first
    /// (`created_at_ms DESC, id DESC`).  A missing directory is an empty list.
    /// Orphaned files and malformed manifests are ignored (not deleted).
    pub fn list_backups(backups_dir: &Path) -> Result<Vec<BackupInfo>, StoreError> {
        let entries = match fs::read_dir(backups_dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(StoreError::Io(format!("read backups dir {}: {e}", backups_dir.display()))),
        };
        let mut out = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else { continue };
            let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
            let Some(id) = name.strip_suffix(".manifest.json") else { continue };
            if let Ok(info) = read_manifest(backups_dir, id) {
                out.push(info);
            }
        }
        out.sort_by(|a, b| b.created_at_ms.cmp(&a.created_at_ms).then_with(|| b.id.cmp(&a.id)));
        Ok(out)
    }

    /// Mirror a backup manifest into the queryable `backup_log` table when that
    /// table exists (schema v4+).  Audit logging is best-effort and never
    /// fails backup creation or rollback.
    pub(crate) fn log_backup_best_effort(&self, info: &BackupInfo) {
        let has_table: rusqlite::Result<i64> = self.conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='backup_log'",
            [],
            |r| r.get(0),
        );
        if !matches!(has_table, Ok(n) if n > 0) {
            return;
        }
        let _ = self.conn.execute(
            "INSERT OR IGNORE INTO backup_log (id, kind, file_name, created_at_ms, schema_version, byte_size, sha256, from_version, to_version, label) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params![
                info.id,
                info.kind.as_str(),
                info.file_name,
                info.created_at_ms,
                info.schema_version as i64,
                info.byte_size as i64,
                info.sha256,
                info.from_version.map(i64::from),
                info.to_version.map(i64::from),
                info.label,
            ],
        );
    }
}

// ---------------------------------------------------------------------------
// Validation, safety copy, restore, recovery
// ---------------------------------------------------------------------------

/// Validate a manifest's backup: exact byte count, SHA-256 and SQLite integrity
/// of the backup itself.  Never modifies the backup.
fn validate_backup(backups_dir: &Path, info: &BackupInfo) -> Result<IntegrityReport, StoreError> {
    let path = backup_file_path_for(backups_dir, info)?;
    let meta = fs::metadata(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            StoreError::NotFound(format!("backup file for {} missing", info.id))
        } else {
            StoreError::Io(format!("stat backup {}: {e}", path.display()))
        }
    })?;
    if meta.len() != info.byte_size {
        return Err(StoreError::Invalid(format!(
            "backup {} size mismatch: manifest {}, file {}",
            info.id,
            info.byte_size,
            meta.len()
        )));
    }
    let (actual_sha, _) = sha256_file(&path)?;
    if !actual_sha.eq_ignore_ascii_case(&info.sha256) {
        return Err(StoreError::Invalid(format!(
            "backup {} checksum mismatch: manifest {}, file {}",
            info.id, info.sha256, actual_sha
        )));
    }
    let report = integrity_check_path(&path)
        .map_err(|e| StoreError::Invalid(format!("backup {} failed SQLite integrity check: {e}", info.id)))?;
    if !report.ok {
        return Err(StoreError::Invalid(format!(
            "backup {} failed SQLite integrity check: integrity={:?}, quick={:?}, foreignKeyViolations={}",
            info.id,
            report.integrity_check,
            report.quick_check,
            report.foreign_key_violations.len()
        )));
    }
    if report.schema_version > LATEST_SCHEMA_VERSION {
        return Err(StoreError::Invalid(format!(
            "backup {} schema version {} is newer than supported version {}",
            info.id, report.schema_version, LATEST_SCHEMA_VERSION
        )));
    }
    Ok(report)
}

/// Keep a safety copy of the pre-restore primary.  Healthy databases are
/// checkpointed and snapshotted with SQLite's online backup API.  If the
/// primary is too damaged for SQLite to read, fall back to a byte-for-byte copy
/// of the primary and its `-wal` / `-shm` / `-journal` sidecars.  The fallback
/// may intentionally be unhealthy; it is forensic evidence, never deleted.
fn create_safety_backup(db_path: &Path, backups_dir: &Path, now_ms: i64) -> Result<Option<BackupInfo>, StoreError> {
    if !db_path.exists() {
        return Ok(None);
    }
    fs::create_dir_all(backups_dir)
        .map_err(|e| StoreError::Io(format!("create backups dir {}: {e}", backups_dir.display())))?;
    let id = format!("pre-restore-{now_ms}-{}", suffix8());
    let file_name = format!("{id}.sqlite");
    let final_path = backups_dir.join(&file_name);
    let tmp = backups_dir.join(format!(".{id}.tmp"));
    clean_backup_temps(&tmp);

    let mut api_ok = false;
    {
        if let Ok(conn) = Connection::open(db_path) {
            let _ = conn.busy_timeout(Duration::from_millis(5000));
            // A healthy primary is checkpointed first so the safety snapshot is
            // self-contained and no committed WAL frame is left behind.
            let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
            if conn.backup(DatabaseName::Main, &tmp, None).is_ok() && fsync_file(&tmp).is_ok() {
                api_ok = integrity_check_path(&tmp).map(|r| r.ok).unwrap_or(false);
            }
        }
    }

    if !api_ok {
        clean_backup_temps(&tmp);
        fs::copy(db_path, &tmp).map_err(|e| {
            StoreError::Io(format!("raw safety copy {} -> {}: {e}", db_path.display(), tmp.display()))
        })?;
        fsync_file(&tmp)?;
        for suffix in ["-wal", "-shm", "-journal"] {
            let src = sidecar_path(db_path, suffix);
            if src.exists() {
                let dst = sidecar_path(&tmp, suffix);
                fs::copy(&src, &dst).map_err(|e| {
                    StoreError::Io(format!("raw safety sidecar copy {} -> {}: {e}", src.display(), dst.display()))
                })?;
                fsync_file(&dst)?;
            }
        }
    }

    let (sha256, byte_size) = sha256_file(&tmp)?;
    let schema_version = integrity_check_path(&tmp).map(|r| r.schema_version).unwrap_or(0);
    fs::rename(&tmp, &final_path)
        .map_err(|e| StoreError::Io(format!("publish safety backup {}: {e}", final_path.display())))?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let src = sidecar_path(&tmp, suffix);
        if src.exists() {
            let dst = sidecar_path(&final_path, suffix);
            if let Err(e) = fs::rename(&src, &dst) {
                return Err(StoreError::Io(format!("publish safety sidecar {}: {e}", dst.display())));
            }
        }
    }
    fsync_dir_best_effort(backups_dir);
    let info = BackupInfo {
        id,
        file_name,
        kind: BackupKind::PreRestore,
        created_at_ms: now_ms,
        schema_version,
        byte_size,
        sha256,
        label: Some("automatic pre-restore safety copy".to_string()),
        from_version: None,
        to_version: None,
    };
    write_manifest(backups_dir, &info)?;
    Ok(Some(info))
}

impl Store {
    /// Restore a verified backup over the primary database at `db_path`.
    ///
    /// **Caller contract:** this is an associated function because it replaces
    /// the database file.  Drop/close every [`Store`] (and any other SQLite
    /// connection) to `db_path` before calling, then reopen with
    /// [`Store::open`] / restart the service.  `backups_dir` must be the app's
    /// `<data_dir>/backups` directory; an untrusted backup id cannot escape it.
    ///
    /// Safety order: validate size + SHA-256 + integrity of the backup first;
    /// checkpoint the primary and save a `pre-restore-*` safety copy; remove
    /// stale `-wal`/`-shm`/`-journal` sidecars; copy the backup to a sibling
    /// temporary file, fsync and verify it; rename it over `db_path`; verify the
    /// restored file.  No existing backup file is ever deleted.
    pub fn restore_backup(db_path: &Path, backups_dir: &Path, backup_id: &str) -> Result<RestoreReport, StoreError> {
        if db_path == Path::new(":memory:") {
            return Err(StoreError::Invalid("restore_backup requires a file-backed database path".to_string()));
        }
        let info = read_manifest(backups_dir, backup_id)?;
        let backup_path = backup_file_path_for(backups_dir, &info)?;
        // Must pass before the primary or backups directory is modified.
        validate_backup(backups_dir, &info)?;

        let parent = db_path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let now = crate::migrate::now_ms();
        let safety_backup = create_safety_backup(db_path, backups_dir, now)?;

        let tmp = parent.join(format!(".aero-restore-{}.tmp", uuid::Uuid::new_v4().simple()));
        let staged = (|| -> Result<(), StoreError> {
            fs::copy(&backup_path, &tmp)
                .map_err(|e| StoreError::Io(format!("stage restore {} -> {}: {e}", backup_path.display(), tmp.display())))?;
            let (staged_sha, staged_len) = sha256_file(&tmp)?;
            if staged_len != info.byte_size || !staged_sha.eq_ignore_ascii_case(&info.sha256) {
                return Err(StoreError::Io(format!("staged restore copy of backup {} failed checksum", info.id)));
            }
            fsync_file(&tmp)?;
            Ok(())
        })();
        if let Err(e) = staged {
            clean_backup_temps(&tmp);
            return Err(e);
        }

        // From here on the safety copy exists.  Old WAL/SHM must never be
        // replayed against the replacement database.
        for suffix in ["-wal", "-shm", "-journal"] {
            if let Err(e) = remove_if_exists(&sidecar_path(db_path, suffix)) {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        }
        if let Err(e) = fs::rename(&tmp, db_path) {
            let _ = fs::remove_file(&tmp);
            return Err(StoreError::Io(format!("atomically replace {}: {e}", db_path.display())));
        }
        fsync_dir_best_effort(parent);

        let integrity = integrity_check_path(db_path).map_err(|e| {
            StoreError::Sqlite(format!(
                "restored database {} could not be verified: {e}; pre-restore safety copy: {:?}",
                db_path.display(),
                safety_backup.as_ref().map(|b| b.id.as_str())
            ))
        })?;
        if !integrity.ok {
            return Err(StoreError::Sqlite(format!(
                "restored database {} failed post-restore integrity check: {:?}; pre-restore safety copy: {:?}",
                db_path.display(),
                integrity.integrity_check,
                safety_backup.as_ref().map(|b| b.id.as_str())
            )));
        }
        Ok(RestoreReport {
            backup_id: info.id.clone(),
            restored_at_ms: now,
            sha256: info.sha256.clone(),
            byte_size: info.byte_size,
            schema_version: integrity.schema_version,
            safety_backup,
            integrity,
        })
    }

    /// Pick the newest backup (by manifest `createdAtMs`, then id) that passes
    /// checksum + SQLite integrity validation and restore it.  Invalid/corrupt
    /// backups are skipped but never deleted.  Takes a pre-restore safety copy
    /// of the damaged primary via [`Store::restore_backup`].
    ///
    /// Only manifests in `backups_dir` are considered; restore targets only
    /// `db_path`.  Call with no open connections, then reopen [`Store::open`].
    pub fn recover_from_latest_backup(db_path: &Path, backups_dir: &Path) -> Result<RestoreReport, StoreError> {
        if db_path == Path::new(":memory:") {
            return Err(StoreError::Invalid("recover_from_latest_backup requires a file-backed database path".to_string()));
        }
        let backups = Self::list_backups(backups_dir)?;
        if backups.is_empty() {
            return Err(StoreError::NotFound(format!("no backups found in {}", backups_dir.display())));
        }
        let mut rejected = Vec::new();
        for info in &backups {
            match validate_backup(backups_dir, info) {
                Ok(_) => return Self::restore_backup(db_path, backups_dir, &info.id),
                Err(e) => rejected.push(format!("{}: {e}", info.id)),
            }
        }
        Err(StoreError::Invalid(format!(
            "no valid backup could be restored; rejected {} candidate(s): {}",
            rejected.len(),
            rejected.join("; ")
        )))
    }
}

/// Live (in-process) restore used by the running service. The offline
/// file-replacement API above remains the recovery path when the primary
/// database cannot be opened at all.
impl Store {
    /// Restore a verified backup **into the currently open connection** using
    /// SQLite's online backup API, so the service does not have to release its
    /// `Store` (and the source hub's second WAL connection keeps working).
    ///
    /// Safety order: validate manifest checksum + SQLite integrity of the backup
    /// first; save a `pre-restore` safety backup of the live database; copy the
    /// backup into the live connection; bring the schema up to the latest version
    /// (a backup from an older schema is migrated through the normal lossless
    /// path); then run a full integrity check. Existing backup files are never
    /// deleted or overwritten.
    pub fn restore_backup_online(&mut self, backups_dir: &Path, backup_id: &str, now_ms: i64) -> Result<RestoreReport, StoreError> {
        if !self.is_file_backed() {
            return Err(StoreError::Invalid("live restore requires a file-backed database".to_string()));
        }
        let info = read_manifest(backups_dir, backup_id)?;
        let backup_path = backup_file_path_for(backups_dir, &info)?;
        validate_backup(backups_dir, &info)?;
        let safety_backup = self.create_backup(backups_dir, "pre-restore", now_ms).ok();
        {
            let src = Connection::open_with_flags(&backup_path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
                .map_err(|e| StoreError::Sqlite(format!("open backup {} for live restore: {e}", info.id)))?;
            let backup = rusqlite::backup::Backup::new(&src, &mut self.conn).map_err(|e| StoreError::Sqlite(format!("start live restore: {e}")))?;
            backup.run_to_completion(64, Duration::from_millis(2), None).map_err(|e| StoreError::Sqlite(format!("live restore copy failed: {e}")))?;
        }
        let _ = self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        // Older backups are migrated losslessly to the current schema (idempotent no-op for current backups).
        self.migrate_to(LATEST_SCHEMA_VERSION)?;
        let integrity = self.integrity_check()?;
        if !integrity.ok {
            return Err(StoreError::Sqlite(format!(
                "live restore of {} failed post-restore integrity check: {:?}; pre-restore safety backup: {:?}",
                info.id, integrity.integrity_check, safety_backup.as_ref().map(|b| b.id.as_str())
            )));
        }
        Ok(RestoreReport {
            backup_id: info.id.clone(),
            restored_at_ms: now_ms,
            sha256: info.sha256.clone(),
            byte_size: info.byte_size,
            schema_version: integrity.schema_version,
            safety_backup,
            integrity,
        })
    }
}
