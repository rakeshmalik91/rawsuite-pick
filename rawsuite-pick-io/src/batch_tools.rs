//! Batch folder utilities: date-taken order renaming and exact-byte duplicate detection.

use crate::scanner::extract_exif_summary;
use rawsuite_pick_core::model::{CullFlag, ImageEntry};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Result of scanning a folder's entries for exact byte-for-byte duplicates.
#[derive(Debug, Clone)]
pub struct DuplicateScanResult {
    pub duplicate_paths: Vec<PathBuf>,
    pub group_count: usize,
    pub kept_originals: usize,
}

/// Strips any prior `NNNN_` sequence prefix added by RawSuite: Pick so re-running stays clean.
fn strip_seq_prefix(stem: &str) -> &str {
    if let Some((prefix, rest)) = stem.split_once('_') {
        if prefix.len() >= 4 && prefix.chars().all(|c| c.is_ascii_digit()) && !rest.is_empty() {
            return rest;
        }
    }
    stem
}

/// Plans collision-free renames (`(old_path, new_path)`) sorted by EXIF DateTimeOriginal
/// (falling back to file modified timestamp), retaining the original filename after a
/// zero-padded sequence prefix (e.g. `0001_DSC0001.ARW`, `0002_DSC0001 (2).ARW`).
pub fn plan_date_taken_renames(entries: &[ImageEntry]) -> Vec<(PathBuf, PathBuf)> {
    if entries.is_empty() {
        return Vec::new();
    }

    // Ensure EXIF capture_time is populated for all entries (in parallel for speed).
    let enriched: Vec<(usize, Option<String>, u64)> = entries
        .par_iter()
        .enumerate()
        .map(|(idx, e)| {
            let cap = if e.exif_loaded {
                e.exif.capture_time.clone()
            } else {
                extract_exif_summary(&e.path, e.is_raw).capture_time
            };
            (idx, cap, e.modified_epoch_secs)
        })
        .collect();

    let mut ordered: Vec<(usize, String, u64, &str)> = enriched
        .into_iter()
        .map(|(idx, cap, mtime)| {
            let sort_dt = cap.unwrap_or_else(|| format!("~{mtime:020}"));
            (idx, sort_dt, mtime, entries[idx].file_name.as_str())
        })
        .collect();

    ordered.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.to_ascii_lowercase().cmp(&b.3.to_ascii_lowercase()))
    });

    let width = ordered.len().to_string().len().max(4);
    let mut used_targets: HashSet<PathBuf> = HashSet::with_capacity(ordered.len());
    let mut plan = Vec::new();

    for (seq, (idx, _, _, _)) in ordered.into_iter().enumerate() {
        let entry = &entries[idx];
        let Some(parent) = entry.path.parent() else {
            continue;
        };
        let orig_stem = entry
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(strip_seq_prefix)
            .unwrap_or("image");
        let ext = entry
            .path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("");

        let mut candidate = if ext.is_empty() {
            parent.join(format!("{:0width$}_{orig_stem}", seq + 1))
        } else {
            parent.join(format!("{:0width$}_{orig_stem}.{ext}", seq + 1))
        };

        // Guard against unexpected target collision within the same folder.
        let mut suffix_n = 2usize;
        while used_targets.contains(&candidate) {
            candidate = if ext.is_empty() {
                parent.join(format!("{:0width$}_{orig_stem}_{suffix_n}", seq + 1))
            } else {
                parent.join(format!("{:0width$}_{orig_stem}_{suffix_n}.{ext}", seq + 1))
            };
            suffix_n += 1;
        }
        used_targets.insert(candidate.clone());

        if candidate != entry.path {
            plan.push((entry.path.clone(), candidate));
        }
    }

    plan
}

/// Executes a rename plan safely using a two-pass temporary rename to avoid any cycle/collision.
/// Also renames matching `.xmp` sidecar files when present.
pub fn execute_rename_plan(plan: &[(PathBuf, PathBuf)]) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    if plan.is_empty() {
        return Ok(Vec::new());
    }

    let mut staged: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::with_capacity(plan.len());
    for (i, (src, dst)) in plan.iter().enumerate() {
        if !src.exists() {
            continue;
        }
        let tmp = src.with_file_name(format!(
            ".sc_ren_{i}_{}",
            src.file_name().and_then(|n| n.to_str()).unwrap_or("tmp")
        ));
        fs::rename(src, &tmp).map_err(|e| format!("Failed staging {}: {e}", src.display()))?;
        let xmp_src = src.with_extension("xmp");
        if xmp_src.is_file() {
            let xmp_tmp = tmp.with_extension("xmp");
            let _ = fs::rename(&xmp_src, &xmp_tmp);
        }
        staged.push((src.clone(), tmp, dst.clone()));
    }

    let mut completed = Vec::with_capacity(staged.len());
    for (orig_src, tmp, dst) in staged {
        if dst.exists() {
            // Rollback this item's temp name if destination already exists on disk.
            let _ = fs::rename(&tmp, &orig_src);
            return Err(format!("Destination already exists: {}", dst.display()));
        }
        fs::rename(&tmp, &dst).map_err(|e| format!("Failed renaming to {}: {e}", dst.display()))?;
        let xmp_tmp = tmp.with_extension("xmp");
        if xmp_tmp.is_file() {
            let _ = fs::rename(&xmp_tmp, dst.with_extension("xmp"));
        }
        completed.push((orig_src, dst));
    }

    Ok(completed)
}

/// Detects exact byte-for-byte duplicate files using file-size pre-grouping + streaming BLAKE3.
/// Leaves exactly one original per duplicate group (preferring Picked > higher rating >
/// Unmarked > cleanest filename) and returns all other duplicate paths.
pub fn find_exact_duplicates(entries: &[ImageEntry]) -> DuplicateScanResult {
    let mut by_size: HashMap<u64, Vec<usize>> = HashMap::new();
    for (idx, e) in entries.iter().enumerate() {
        if e.file_size > 0 {
            by_size.entry(e.file_size).or_default().push(idx);
        }
    }

    let candidates: Vec<usize> = by_size
        .into_values()
        .filter(|idxs| idxs.len() >= 2)
        .flatten()
        .collect();

    if candidates.is_empty() {
        return DuplicateScanResult {
            duplicate_paths: Vec::new(),
            group_count: 0,
            kept_originals: 0,
        };
    }

    let hashed: Vec<(usize, Option<blake3::Hash>)> = candidates
        .into_par_iter()
        .map(|idx| (idx, hash_file_streaming(&entries[idx].path)))
        .collect();

    let mut by_hash: HashMap<(u64, [u8; 32]), Vec<usize>> = HashMap::new();
    for (idx, hash_opt) in hashed {
        if let Some(hash) = hash_opt {
            by_hash
                .entry((entries[idx].file_size, *hash.as_bytes()))
                .or_default()
                .push(idx);
        }
    }

    let mut duplicate_paths = Vec::new();
    let mut group_count = 0usize;
    let mut kept_originals = 0usize;

    for mut group in by_hash.into_values() {
        if group.len() < 2 {
            continue;
        }
        group_count += 1;
        kept_originals += 1;

        // Sort so index 0 is the best original to KEEP.
        group.sort_by(|&a, &b| {
            let ea = &entries[a];
            let eb = &entries[b];
            keep_priority(ea)
                .cmp(&keep_priority(eb))
                .then_with(|| ea.file_name.len().cmp(&eb.file_name.len()))
                .then_with(|| {
                    ea.file_name
                        .to_ascii_lowercase()
                        .cmp(&eb.file_name.to_ascii_lowercase())
                })
        });

        for &dup_idx in group.iter().skip(1) {
            duplicate_paths.push(entries[dup_idx].path.clone());
        }
    }

    DuplicateScanResult {
        duplicate_paths,
        group_count,
        kept_originals,
    }
}

fn keep_priority(e: &ImageEntry) -> (u8, u8, u8) {
    let flag_rank = match e.flag {
        CullFlag::Picked => 0,
        CullFlag::Unmarked => 1,
        CullFlag::Rejected => 2,
    };
    let rating_rank = 5u8.saturating_sub(e.rating.min(5));
    let copy_penalty =
        if e.file_name.contains(" (") || e.file_name.to_ascii_lowercase().contains("copy") {
            1
        } else {
            0
        };
    (flag_rank, rating_rank, copy_penalty)
}

fn hash_file_streaming(path: &Path) -> Option<blake3::Hash> {
    let mut file = File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawsuite_pick_core::model::ExifSummary;

    fn entry_with_capture(
        id: u64,
        dir: &Path,
        name: &str,
        capture: Option<&str>,
        mtime: u64,
        size: u64,
    ) -> ImageEntry {
        ImageEntry {
            id,
            path: dir.join(name),
            file_name: name.to_string(),
            extension_lower: "arw".to_string(),
            is_raw: true,
            is_video: false,
            file_size: size,
            modified_epoch_secs: mtime,
            exif: ExifSummary {
                capture_time: capture.map(str::to_string),
                ..Default::default()
            },
            exif_loaded: true,
            flag: CullFlag::Unmarked,
            rating: 0,
        }
    }

    #[test]
    fn date_taken_rename_handles_counter_wrap_and_retains_original_name() {
        let tmp = std::env::temp_dir().join(format!("rawsuite_pick_ren_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        fs::write(tmp.join("DSC09999.ARW"), b"first").unwrap();
        fs::write(tmp.join("DSC0001.ARW"), b"second").unwrap();
        fs::write(tmp.join("DSC0001 (2).ARW"), b"third").unwrap();

        let entries = vec![
            entry_with_capture(
                1,
                &tmp,
                "DSC0001 (2).ARW",
                Some("2026-11-20 10:02:00"),
                300,
                5,
            ),
            entry_with_capture(2, &tmp, "DSC0001.ARW", Some("2026-11-20 10:01:00"), 200, 6),
            entry_with_capture(3, &tmp, "DSC09999.ARW", Some("2026-11-20 10:00:00"), 100, 5),
        ];

        let plan = plan_date_taken_renames(&entries);
        let done = execute_rename_plan(&plan).expect("rename plan");
        assert_eq!(done.len(), 3);
        assert!(tmp.join("0001_DSC09999.ARW").is_file());
        assert!(tmp.join("0002_DSC0001.ARW").is_file());
        assert!(tmp.join("0003_DSC0001 (2).ARW").is_file());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn find_exact_duplicates_keeps_one_and_marks_exact_matches_only() {
        let tmp = std::env::temp_dir().join(format!("rawsuite_pick_dup_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        fs::write(tmp.join("DSC0001.ARW"), b"identical-raw-bytes-1234").unwrap();
        fs::write(tmp.join("DSC0001 (2).ARW"), b"identical-raw-bytes-1234").unwrap();
        fs::write(tmp.join("DSC0002.ARW"), b"different-raw-bytes-9999").unwrap();

        let entries = vec![
            entry_with_capture(1, &tmp, "DSC0001 (2).ARW", None, 100, 24),
            entry_with_capture(2, &tmp, "DSC0001.ARW", None, 100, 24),
            entry_with_capture(3, &tmp, "DSC0002.ARW", None, 100, 24),
        ];

        let res = find_exact_duplicates(&entries);
        assert_eq!(res.group_count, 1);
        assert_eq!(res.kept_originals, 1);
        assert_eq!(res.duplicate_paths, vec![tmp.join("DSC0001 (2).ARW")]);

        let _ = fs::remove_dir_all(&tmp);
    }
}
