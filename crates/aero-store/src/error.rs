//! Error type of the persistence layer.
//!
//! `aero-service` maps these variants onto protocol error codes:
//! `NotFound` → `not_found`, `Conflict` → `conflict`, `Invalid` → `invalid_params`,
//! everything else → `storage_error`.

/// All failures that a [`crate::Store`] operation can report.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// SQLite reported an error (I/O, corrupt database, SQL failure, …).
    #[error("sqlite error: {0}")]
    Sqlite(String),
    /// A referenced entity does not exist. The payload names it, e.g. `track trk_…`.
    #[error("not found: {0}")]
    NotFound(String),
    /// The operation conflicts with existing state (duplicate playlist name, …).
    #[error("conflict: {0}")]
    Conflict(String),
    /// A caller-supplied argument is out of range or malformed.
    #[error("invalid argument: {0}")]
    Invalid(String),
    /// Schema migration failed; the failing migration's transaction was rolled back.
    #[error("migration error: {0}")]
    Migration(String),
    /// Filesystem I/O (creating the data directory, …).
    #[error("io error: {0}")]
    Io(String),
}

impl StoreError {
    /// Stable machine-readable tag (useful for logging / mapping to protocol codes).
    pub fn kind(&self) -> &'static str {
        match self {
            StoreError::Sqlite(_) => "sqlite",
            StoreError::NotFound(_) => "not_found",
            StoreError::Conflict(_) => "conflict",
            StoreError::Invalid(_) => "invalid",
            StoreError::Migration(_) => "migration",
            StoreError::Io(_) => "io",
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Sqlite(e.to_string())
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::Io(e.to_string())
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(e: serde_json::Error) -> Self {
        StoreError::Sqlite(format!("json error: {e}"))
    }
}

/// True when the SQLite error is a UNIQUE / PRIMARY KEY / CHECK constraint violation.
#[allow(dead_code)]
pub(crate) fn is_constraint_violation(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(err, _)
            if err.code == rusqlite::ErrorCode::ConstraintViolation
    )
}
