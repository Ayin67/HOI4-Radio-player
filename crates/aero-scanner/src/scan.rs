//! Background incremental scan loop.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use aero_core::{Availability, FolderId, FolderStatus, TrackId};
use crossbeam_channel::Sender;
use walkdir::WalkDir;

use crate::tags;
use crate::{ScanError, ScanEvent, ScanProgress, ScanRequest, ScanSummary, TagOptions};

const AUDIO_EXTS: [&str; 8] = ["mp3", "flac", "m4a", "aac", "ogg", "oga", "opus", "wav"];
const PROGRESS_FILES: u64 = 20;
const PROGRESS_INTERVAL_MS: i64 = 150;

#[derive(Default)]
struct Counters {
    added: u64,
    updated: u64,
    restored: u64,
    unchanged: u64,
    offline: u64,
    missing: u64,
    failed: u64,
    covers_extracted: u64,
    scanned: u64,
    total: Option<u64>,
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn emit_progress(tx: &Sender<ScanEvent>, job_id: &str, phase: &str, c: &Counters, current: Option<String>) {
    let p = ScanProgress {
        job_id: job_id.to_string(),
        phase: phase.to_string(),
        scanned: c.scanned,
        total: c.total,
        added: c.added,
        updated: c.updated,
        restored: c.restored,
        unchanged: c.unchanged,
        offline: c.offline,
        missing: c.missing,
        failed: c.failed,
        current_path: current,
    };
    let _ = tx.send(ScanEvent::Progress(p));
}

/// Body of the background scan thread. Emits `Completed` exactly once.
pub(crate) fn scan_thread(job_id: String, request: ScanRequest, cancel: std::sync::Arc<AtomicBool>, tx: Sender<ScanEvent>) {
    let started = now_ms();
    let mut counters = Counters::default();
    let mut roots: Vec<String> = Vec::new();
    let mut error: Option<String> = None;

    let result = run_scan(&job_id, &request, &cancel, &tx, &mut counters, &mut roots);

    let cancelled = cancel.load(Ordering::SeqCst);
    let state = if cancelled {
        "cancelled"
    } else {
        match &result {
            Ok(()) => "completed",
            Err(e) => {
                error = Some(e.to_string());
                "failed"
            }
        }
    };

    let finished = now_ms();
    let summary = ScanSummary {
        job_id: job_id.clone(),
        state: state.to_string(),
        started_at_ms: started,
        finished_at_ms: finished,
        duration_ms: (finished - started).max(0) as u64,
        total_files: counters.total.unwrap_or(0),
        added: counters.added,
        updated: counters.updated,
        restored: counters.restored,
        unchanged: counters.unchanged,
        offline: counters.offline,
        missing: counters.missing,
        failed: counters.failed,
        skipped: 0,
        covers_extracted: counters.covers_extracted,
        roots,
        error,
    };
    let _ = tx.send(ScanEvent::Completed(summary));
}

fn run_scan(
    job_id: &str,
    request: &ScanRequest,
    cancel: &AtomicBool,
    tx: &Sender<ScanEvent>,
    counters: &mut Counters,
    roots: &mut Vec<String>,
) -> Result<(), ScanError> {
    let opts = TagOptions { legacy_encoding_detection: request.settings.legacy_encoding_detection };
    let mut store = aero_store::Store::open(&request.db_path)?;

    let folders = match &request.root_ids {
        Some(ids) => {
            let mut v = Vec::new();
            for id in ids {
                let f = store.get_folder(id)?.ok_or_else(|| ScanError::TagRead(format!("folder {id} not found")))?;
                v.push(f);
            }
            v
        }
        None => store.list_roots()?,
    };
    for f in &folders {
        roots.push(f.path.clone());
    }

    // --- discovering ---
    emit_progress(tx, job_id, "discovering", counters, None);
    let mut to_scan: Vec<(FolderId, Vec<PathBuf>)> = Vec::new();
    let mut total: u64 = 0;
    for folder in &folders {
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }
        let root_path = Path::new(&folder.path);
        if !root_path.is_dir() {
            let states = store.list_track_files_under_root(&folder.id)?;
            let ids: Vec<TrackId> = states.iter().map(|s| s.track_id.clone()).collect();
            let n = store.mark_tracks_unavailable(&ids, Availability::Offline, "root_unreachable")?;
            store.set_folder_status(&folder.id, FolderStatus::Offline, Some(now_ms()))?;
            counters.offline += n as u64;
            continue;
        }
        let mut files = Vec::new();
        for entry in WalkDir::new(root_path).follow_links(request.settings.follow_symlinks).into_iter().filter_map(|e| e.ok()) {
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            if entry.file_type().is_file() && is_audio(entry.path()) {
                files.push(entry.path().to_path_buf());
            }
        }
        total += files.len() as u64;
        to_scan.push((folder.id.clone(), files));
    }
    counters.total = Some(total);

    // --- scanning ---
    emit_progress(tx, job_id, "scanning", counters, None);
    let mut last = now_ms();
    for (folder_id, files) in &to_scan {
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }
        let states = store.list_track_files_under_root(folder_id)?;
        let mut db: HashMap<String, aero_store::TrackFileState> = HashMap::with_capacity(states.len());
        for s in states {
            db.insert(s.file_path.clone(), s);
        }
        let mut seen: HashSet<String> = HashSet::with_capacity(files.len());

        for path in files {
            if cancel.load(Ordering::SeqCst) {
                return Ok(());
            }
            let path_str = path.to_string_lossy().to_string();
            let norm = aero_store::normalize_path(&path_str);
            seen.insert(norm.clone());

            let (size, mtime) = match std::fs::metadata(path) {
                Ok(m) => (m.len(), tags::mtime_ns(&m)),
                Err(_) => (0u64, 0i64),
            };
            let existing = db.get(&norm);
            let unchanged = matches!(
                existing,
                Some(e) if e.availability == Availability::Available
                    && e.file_size == size
                    && e.mtime_ns == mtime
                    && !request.force_full
            );

            if unchanged {
                counters.unchanged += 1;
            } else {
                match parse_and_upsert(&mut store, &request.covers_dir, path, folder_id, &opts, request.settings.max_cover_bytes, now_ms()) {
                    Ok((has_cover, oc)) => {
                        if oc.created {
                            counters.added += 1;
                        } else if oc.restored {
                            counters.restored += 1;
                        } else {
                            counters.updated += 1;
                        }
                        if has_cover {
                            counters.covers_extracted += 1;
                        }
                    }
                    Err(_) => {
                        counters.failed += 1;
                        if let Some(e) = existing {
                            let _ = store.mark_tracks_unavailable(std::slice::from_ref(&e.track_id), Availability::Unreadable, "tag_read_failed");
                        }
                    }
                }
            }

            counters.scanned += 1;
            let now = now_ms();
            if counters.scanned % PROGRESS_FILES == 0 || now - last >= PROGRESS_INTERVAL_MS {
                last = now;
                emit_progress(tx, job_id, "scanning", counters, Some(norm.clone()));
            }
        }

        // Missing = stored tracks whose file was not seen this scan.
        let missing: Vec<TrackId> = db.iter().filter(|(p, _)| !seen.contains(*p)).map(|(_, s)| s.track_id.clone()).collect();
        if !missing.is_empty() {
            let n = store.mark_tracks_unavailable(&missing, Availability::Missing, "file_not_found")?;
            counters.missing += n as u64;
        }
        store.set_folder_status(folder_id, FolderStatus::Online, Some(now_ms()))?;
        store.touch_folder_scanned(folder_id, now_ms())?;
    }

    // --- finalizing ---
    emit_progress(tx, job_id, "finalizing", counters, None);
    evict_covers(&mut store, &request.covers_dir, request.settings.cover_cache_max_bytes)?;

    Ok(())
}

fn parse_and_upsert(
    store: &mut aero_store::Store,
    covers_dir: &Path,
    path: &Path,
    folder_id: &FolderId,
    opts: &TagOptions,
    max_cover_bytes: u64,
    now: i64,
) -> Result<(bool, aero_store::UpsertOutcome), ScanError> {
    let parsed = tags::parse_audio_file(path, opts, max_cover_bytes)?;
    let has_cover = parsed.cover.is_some();
    let new_track = tags::build_new_track(&parsed, covers_dir, path, folder_id)?;
    let outcome = store.upsert_scanned_track(&new_track, now)?;
    Ok((has_cover, outcome))
}

fn evict_covers(store: &mut aero_store::Store, covers_dir: &Path, max_bytes: u64) -> Result<(), ScanError> {
    let stats = store.cover_stats()?;
    if stats.total_bytes <= max_bytes {
        return Ok(());
    }
    let mut excess = stats.total_bytes - max_bytes;
    let lru = store.list_lru_covers(stats.count)?;
    for rec in lru {
        if excess == 0 {
            break;
        }
        let abs = covers_dir.join(&rec.cache_rel_path);
        let _ = std::fs::remove_file(&abs);
        store.delete_cover(&rec.id)?;
        excess = excess.saturating_sub(rec.byte_size);
    }
    Ok(())
}
