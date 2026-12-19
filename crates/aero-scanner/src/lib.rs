//! # aero-scanner
//!
//! Library scanner: legacy-tolerant ID3 tag parsing, cover extraction, pinyin
//! search fields, LRC lyrics and incremental background scanning.

mod cover;
mod encoding;
mod error;
mod id3;
mod lrc;
mod pinyin;
mod scan;
mod split;
mod tags;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use aero_core::FolderId;
use serde::{Deserialize, Serialize};

pub use error::ScanError;
pub use lrc::{parse_lrc, parse_lrc_bytes};
pub use pinyin::{pinyin_fields, PinyinFields};
pub use tags::parse_and_store_file;

/// Default maximum embedded-cover size accepted (8 MiB).
pub const DEFAULT_MAX_COVER_BYTES: u64 = 8 * 1024 * 1024;

/// Tag parsing options.
#[derive(Debug, Clone, Copy)]
pub struct TagOptions {
    pub legacy_encoding_detection: bool,
}

impl Default for TagOptions {
    fn default() -> Self {
        Self { legacy_encoding_detection: true }
    }
}

/// A parsed track plus the outcome of storing it (single-file import).
#[derive(Debug, Clone)]
pub struct ParsedTrack {
    pub new_track: aero_store::NewTrack,
    pub encoding_detail: String,
}

/// Scan settings carried by a [`ScanRequest`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSettings {
    pub legacy_encoding_detection: bool,
    pub follow_symlinks: bool,
    pub cover_cache_max_bytes: u64,
    pub max_cover_bytes: u64,
}

impl Default for ScanSettings {
    fn default() -> Self {
        Self {
            legacy_encoding_detection: true,
            follow_symlinks: false,
            cover_cache_max_bytes: 256 * 1024 * 1024,
            max_cover_bytes: DEFAULT_MAX_COVER_BYTES,
        }
    }
}

/// A scan job request.
#[derive(Debug, Clone)]
pub struct ScanRequest {
    pub db_path: PathBuf,
    pub covers_dir: PathBuf,
    pub root_ids: Option<Vec<FolderId>>,
    pub force_full: bool,
    pub settings: ScanSettings,
}

/// Per-file progress event payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub job_id: String,
    pub phase: String,
    pub scanned: u64,
    pub total: Option<u64>,
    pub added: u64,
    pub updated: u64,
    pub restored: u64,
    pub unchanged: u64,
    pub offline: u64,
    pub missing: u64,
    pub failed: u64,
    pub current_path: Option<String>,
}

/// Final scan summary.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary {
    pub job_id: String,
    pub state: String,
    pub started_at_ms: i64,
    pub finished_at_ms: i64,
    pub duration_ms: u64,
    pub total_files: u64,
    pub added: u64,
    pub updated: u64,
    pub restored: u64,
    pub unchanged: u64,
    pub offline: u64,
    pub missing: u64,
    pub failed: u64,
    pub skipped: u64,
    pub covers_extracted: u64,
    pub roots: Vec<String>,
    pub error: Option<String>,
}

/// An event emitted by a running scan.
#[derive(Debug, Clone)]
pub enum ScanEvent {
    Progress(ScanProgress),
    Completed(ScanSummary),
}

/// Handle to a background scan job.
pub struct ScanHandle {
    pub job_id: String,
    pub cancel: Arc<AtomicBool>,
    pub events: crossbeam_channel::Receiver<ScanEvent>,
    pub join: Option<JoinHandle<()>>,
}

impl ScanHandle {
    /// Request cancellation. The running scan finishes with `state = "cancelled"`.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// Join the background thread and return the final [`ScanSummary`].
    pub fn wait(mut self) -> Option<ScanSummary> {
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
        let mut summary = None;
        for ev in self.events.try_iter() {
            if let ScanEvent::Completed(s) = ev {
                summary = Some(s);
            }
        }
        summary
    }
}

/// Start a background scan. Returns immediately; the thread opens its own
/// `Store` on `request.db_path`.
pub fn start_scan(request: ScanRequest) -> Result<ScanHandle, ScanError> {
    let job_id = format!("scan_{}", random_id());
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = crossbeam_channel::unbounded();
    let thread_cancel = Arc::clone(&cancel);
    let thread_job_id = job_id.clone();
    let handle = std::thread::Builder::new()
        .name(format!("aero-scan-{job_id}"))
        .spawn(move || scan::scan_thread(thread_job_id, request, thread_cancel, tx))
        .map_err(|e| ScanError::TagRead(format!("spawn scan thread: {e}")))?;
    Ok(ScanHandle { job_id, cancel, events: rx, join: Some(handle) })
}

fn random_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}{:x}", std::process::id(), nanos)
}
