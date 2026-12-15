//! Safe OS Recycle Bin / Trash operations.
//!
//! **Safety invariant**: RawSuite: Pick NEVER calls `std::fs::remove_file` or `remove_dir_all` on user
//! photos. Every deletion goes through the operating system's Recycle Bin / Trash via the `trash` crate.

use rawsuite_pick_core::model::{CullFlag, ImageEntry, TrashBatchKind, TrashLogEntry};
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
        TrashBatchKind::Duplicates => Vec::new(),
    }
}

/// Moves `paths` to the OS Recycle Bin / Trash using `trash::delete_all` (falling back per-file on partial failure).
///
/// Never permanently deletes files.
pub fn move_paths_to_trash(paths: &[PathBuf], reason: &str) -> TrashOutcome {
    move_paths_to_trash_with_progress(paths, reason, |_, _| {})
}

/// Moves `paths` to the OS Recycle Bin / Trash in bounded chunks while reporting `(done, total)` progress.
pub fn move_paths_to_trash_with_progress<F: FnMut(usize, usize)>(
    paths: &[PathBuf],
    reason: &str,
    mut on_progress: F,
) -> TrashOutcome {
    let existing: Vec<PathBuf> = paths.iter().filter(|p| p.exists()).cloned().collect();
    let total = existing.len();
    let mut moved_paths = Vec::new();
    let mut failed = Vec::new();
    let mut done = 0usize;

    for chunk in existing.chunks(16) {
        match trash::delete_all(chunk) {
            Ok(()) => {
                moved_paths.extend(chunk.iter().cloned());
                done += chunk.len();
                on_progress(done, total);
            }
            Err(batch_err) => {
                // Retry individually so one locked file does not block healthy files.
                for path in chunk {
                    match trash::delete(path) {
                        Ok(()) => moved_paths.push(path.clone()),
                        Err(e) => failed.push((path.clone(), format!("{e} (batch: {batch_err})"))),
                    }
                    done += 1;
                    on_progress(done, total);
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

#[cfg(test)]
mod tests {
    use super::*;
    use rawsuite_pick_core::model::ExifSummary;
    use std::collections::HashSet;

    fn entry(name: &str, flag: CullFlag, rating: u8) -> ImageEntry {
        ImageEntry {
            id: 0,
            path: PathBuf::from(format!("D:/photos/{name}")),
            file_name: name.to_string(),
            extension_lower: "arw".to_string(),
            is_raw: true,
            is_video: false,
            file_size: 1,
            modified_epoch_secs: 0,
            exif: ExifSummary::default(),
            exif_loaded: false,
            flag,
            rating,
        }
    }

    fn sample_entries() -> Vec<ImageEntry> {
        vec![
            entry("pick5.arw", CullFlag::Picked, 5),
            entry("unmarked0.arw", CullFlag::Unmarked, 0),
            entry("reject2.arw", CullFlag::Rejected, 2),
            entry("unmarked3.arw", CullFlag::Unmarked, 3),
            entry("pick0.arw", CullFlag::Picked, 0),
        ]
    }

    #[test]
    fn collect_trash_targets_by_flag_preserves_entry_order() {
        let entries = sample_entries();
        let paths = |kind| collect_trash_targets(&entries, None, kind);

        assert_eq!(
            paths(TrashBatchKind::Rejected),
            [PathBuf::from("D:/photos/reject2.arw")]
        );
        assert_eq!(
            paths(TrashBatchKind::PickedFlagged),
            [
                PathBuf::from("D:/photos/pick5.arw"),
                PathBuf::from("D:/photos/pick0.arw")
            ]
        );
        assert_eq!(
            paths(TrashBatchKind::Unmarked),
            [
                PathBuf::from("D:/photos/unmarked0.arw"),
                PathBuf::from("D:/photos/unmarked3.arw")
            ]
        );
    }

    #[test]
    fn collect_trash_targets_low_rated_is_inclusive_of_threshold() {
        let entries = sample_entries();
        // rating <= max_stars: threshold 0 catches only 0-star entries,
        // regardless of flag.
        assert_eq!(
            collect_trash_targets(&entries, None, TrashBatchKind::LowRated(0)),
            [
                PathBuf::from("D:/photos/unmarked0.arw"),
                PathBuf::from("D:/photos/pick0.arw")
            ]
        );
        assert_eq!(
            collect_trash_targets(&entries, None, TrashBatchKind::LowRated(2)).len(),
            3
        );
        assert_eq!(
            collect_trash_targets(&entries, None, TrashBatchKind::LowRated(5)).len(),
            5
        );
        assert_eq!(
            collect_trash_targets(&entries, None, TrashBatchKind::LowRated(255)).len(),
            5
        );
    }

    #[test]
    fn collect_trash_targets_current_only_handles_none_and_out_of_range() {
        let entries = sample_entries();
        assert_eq!(
            collect_trash_targets(&entries, Some(2), TrashBatchKind::CurrentOnly),
            [PathBuf::from("D:/photos/reject2.arw")]
        );
        assert!(collect_trash_targets(&entries, None, TrashBatchKind::CurrentOnly).is_empty());
        assert!(collect_trash_targets(&entries, Some(5), TrashBatchKind::CurrentOnly).is_empty());
        assert!(
            collect_trash_targets(&entries, Some(usize::MAX), TrashBatchKind::CurrentOnly)
                .is_empty()
        );
        assert!(collect_trash_targets(&[], Some(0), TrashBatchKind::CurrentOnly).is_empty());
    }

    #[test]
    fn collect_trash_targets_duplicates_is_always_empty_here() {
        // Exact-duplicate selection happens in batch_tools, not by flag/rating.
        let entries = sample_entries();
        assert!(collect_trash_targets(&entries, Some(0), TrashBatchKind::Duplicates).is_empty());
        assert!(collect_trash_targets(&[], None, TrashBatchKind::Rejected).is_empty());
    }

    #[test]
    fn move_paths_to_trash_with_only_missing_paths_is_a_safe_no_op() {
        let missing: Vec<PathBuf> = (0..3)
            .map(|i| {
                std::env::temp_dir()
                    .join(format!("rawsuite_pick_trash_missing_{i}_{}", std::process::id()))
            })
            .collect();
        let mut progress_calls = 0usize;
        let outcome = move_paths_to_trash_with_progress(&missing, "test-batch", |done, total| {
            progress_calls += 1;
            assert_eq!((done, total), (0, 0));
        });

        assert!(outcome.moved_paths.is_empty());
        assert!(outcome.failed.is_empty());
        assert_eq!(progress_calls, 0, "no existing files -> no progress reports");
        assert_eq!(outcome.log_entry.reason, "test-batch");
        assert_eq!(outcome.log_entry.moved_count, 0);
        assert_eq!(outcome.log_entry.failed_count, 0);
        assert!(outcome.log_entry.sample_names.is_empty());
        assert!(outcome.log_entry.timestamp_utc_secs > 0);
    }

    #[test]
    fn move_paths_to_trash_empty_input_never_touches_disk() {
        let outcome = move_paths_to_trash(&[], "empty");
        assert!(outcome.moved_paths.is_empty() && outcome.failed.is_empty());
        assert_eq!(outcome.log_entry.reason, "empty");
    }

    #[test]
    fn collected_targets_are_unique_paths_present_in_entries() {
        // Invariant relied on by callers: every collected path belongs to the
        // entry set, with no duplicates introduced by collection itself.
        let entries = sample_entries();
        let entry_paths: HashSet<PathBuf> = entries.iter().map(|e| e.path.clone()).collect();
        for kind in [
            TrashBatchKind::Rejected,
            TrashBatchKind::PickedFlagged,
            TrashBatchKind::Unmarked,
            TrashBatchKind::LowRated(3),
            TrashBatchKind::CurrentOnly,
        ] {
            let collected = collect_trash_targets(&entries, Some(1), kind);
            let unique: HashSet<&PathBuf> = collected.iter().collect();
            assert_eq!(unique.len(), collected.len(), "{kind:?} produced duplicates");
            assert!(
                collected.iter().all(|p| entry_paths.contains(p)),
                "{kind:?} produced a path outside the entries"
            );
        }
    }
}
