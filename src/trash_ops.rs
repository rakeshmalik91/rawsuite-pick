//! Safe OS Recycle Bin / Trash operations.
//!
//! **Safety invariant**: SmartCull NEVER calls `std::fs::remove_file` or `remove_dir_all` on user
//! photos. Every deletion goes through the operating system's Recycle Bin / Trash via the `trash` crate.

use crate::model::{CullFlag, ImageEntry, TrashBatchKind, TrashLogEntry};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Result summary of a Recycle Bin move operation.
#[derive(Debug, Clone)]
pub struct TrashOutcome {
    pub moved_paths: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, String)>,
    pub log_entry: TrashLogEntry,
}

/// Collects matching file paths for a requested trash batch without mutating anything on disk.
pub fn collect_trash_targets(
    entries: &[ImageEntry],
    current_index: Option<usize>,
    kind: TrashBatchKind,
) -> Vec<PathBuf> {
    match kind {
        TrashBatchKind::Rejected => entries
            .iter()
            .filter(|e| e.flag == CullFlag::Rejected)
            .map(|e| e.path.clone())
            .collect(),
        TrashBatchKind::PickedFlagged => entries
            .iter()
            .filter(|e| e.flag == CullFlag::Picked)
            .map(|e| e.path.clone())
            .collect(),
        TrashBatchKind::Unmarked => entries
            .iter()
            .filter(|e| e.flag == CullFlag::Unmarked)
            .map(|e| e.path.clone())
            .collect(),
        TrashBatchKind::LowRated(max_stars) => entries
            .iter()
            .filter(|e| e.rating <= max_stars)
            .map(|e| e.path.clone())
            .collect(),
        TrashBatchKind::CurrentOnly => current_index
            .and_then(|idx| entries.get(idx))
            .map(|e| vec![e.path.clone()])
            .unwrap_or_default(),
    }
}

/// Moves `paths` to the OS Recycle Bin / Trash using `trash::delete_all` (falling back per-file on partial failure).
///
/// Never permanently deletes files.
pub fn move_paths_to_trash(paths: &[PathBuf], reason: &str) -> TrashOutcome {
    let existing: Vec<PathBuf> = paths.iter().filter(|p| p.exists()).cloned().collect();
    let mut moved_paths = Vec::new();
    let mut failed = Vec::new();

    if !existing.is_empty() {
        match trash::delete_all(&existing) {
            Ok(()) => {
                moved_paths.extend(existing);
            }
            Err(batch_err) => {
                // Retry individually so one locked file does not block healthy files.
                for path in existing {
                    match trash::delete(&path) {
                        Ok(()) => moved_paths.push(path),
                        Err(e) => failed.push((path, format!("{e} (batch: {batch_err})"))),
                    }
                }
            }
        }
    }

    let sample_names = moved_paths
        .iter()
        .take(5)
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .collect();

    let timestamp_utc_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let log_entry = TrashLogEntry {
        timestamp_utc_secs,
        reason: reason.to_string(),
        moved_count: moved_paths.len(),
        failed_count: failed.len(),
        sample_names,
    };

    TrashOutcome {
        moved_paths,
        failed,
        log_entry,
    }
}
