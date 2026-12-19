//! Error type of the scanner crate.

use thiserror::Error;

/// All failures the scanner can report.
#[derive(Debug, Error)]
pub enum ScanError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to read tags: {0}")]
    TagRead(String),
    #[error("unsupported file format: {0}")]
    Unsupported(String),
    #[error("file not found: {0}")]
    FileNotFound(String),
    #[error("store error: {0}")]
    Store(#[from] aero_store::StoreError),
    #[error("scan cancelled")]
    Cancelled,
}
