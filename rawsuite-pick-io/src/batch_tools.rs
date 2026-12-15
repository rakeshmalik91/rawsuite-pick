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
    if let Some((prefix, rest)) = stem.split_once('_')
        && prefix.len() >= 4 && prefix.chars().all(|c| c.is_ascii_digit()) && !rest.is_empty() {
            return rest;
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

    fn unique_batch_dir(tag: &str) -> PathBuf {
        let tmp = std::env::temp_dir().join(format!(
            "rawsuite_pick_batch_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        tmp
    }

    #[test]
    fn strip_seq_prefix_only_strips_four_plus_digit_prefixes() {
        assert_eq!(strip_seq_prefix("0001_DSC0001"), "DSC0001");
        assert_eq!(strip_seq_prefix("00001_DSC"), "DSC");
        assert_eq!(strip_seq_prefix("12345_X"), "X");
        // Too short, non-numeric, missing underscore, or empty rest: unchanged.
        assert_eq!(strip_seq_prefix("123_DSC"), "123_DSC");
        assert_eq!(strip_seq_prefix("abcd_DSC"), "abcd_DSC");
        assert_eq!(strip_seq_prefix("0001DSC"), "0001DSC");
        assert_eq!(strip_seq_prefix("0001_"), "0001_");
        assert_eq!(strip_seq_prefix("DSC0001"), "DSC0001");
        assert_eq!(strip_seq_prefix(""), "");
        // Only the first underscore delimits the sequence prefix.
        assert_eq!(strip_seq_prefix("0002_A_B_C"), "A_B_C");
    }

    #[test]
    fn keep_priority_orders_flag_then_rating_then_copy_penalty() {
        let dir = Path::new("D:/photos");
        let sized = |name: &str, flag, rating| {
            let mut e = entry_with_capture(0, dir, name, None, 0, 1);
            e.flag = flag;
            e.rating = rating;
            e
        };
        let picked = sized("a.arw", CullFlag::Picked, 0);
        let unmarked5 = sized("a.arw", CullFlag::Unmarked, 5);
        let unmarked9 = sized("a.arw", CullFlag::Unmarked, 9);
        let rejected5_copy = sized("a copy.arw", CullFlag::Rejected, 5);

        assert!(keep_priority(&picked) < keep_priority(&unmarked5));
        assert!(keep_priority(&unmarked5) < keep_priority(&rejected5_copy));
        // Ratings above 5 saturate at the 5-star rank.
        assert_eq!(keep_priority(&unmarked5), keep_priority(&unmarked9));

        // Copy penalty: " (n)" suffix or a case-insensitive "copy" substring.
        let plain = sized("DSC1.arw", CullFlag::Unmarked, 0);
        let paren = sized("DSC1 (2).arw", CullFlag::Unmarked, 0);
        let copy = sized("DSC1 COPY.arw", CullFlag::Unmarked, 0);
        assert_eq!(keep_priority(&plain).2, 0);
        assert_eq!(keep_priority(&paren).2, 1);
        assert_eq!(keep_priority(&copy).2, 1);
    }

    #[test]
    fn plan_renames_empty_input_and_already_sequenced_names() {
        assert!(plan_date_taken_renames(&[]).is_empty());

        let dir = Path::new("D:/photos");
        // Already correctly sequenced as the first capture: no plan entry.
        let already = vec![entry_with_capture(
            1,
            dir,
            "0001_DSC0001.ARW",
            Some("2026-11-20 10:00:00"),
            100,
            5,
        )];
        assert!(plan_date_taken_renames(&already).is_empty());

        // Re-running over previously renamed files strips the old prefix.
        let rerun = vec![
            entry_with_capture(
                1,
                dir,
                "0002_DSC0001.ARW",
                Some("2026-11-20 10:00:00"),
                100,
                5,
            ),
            entry_with_capture(
                2,
                dir,
                "0001_DSC0002.ARW",
                Some("2026-11-20 11:00:00"),
                100,
                5,
            ),
        ];
        let plan = plan_date_taken_renames(&rerun);
        assert_eq!(plan.len(), 2);
        assert_eq!(
            plan[0],
            (
                dir.join("0002_DSC0001.ARW"),
                dir.join("0001_DSC0001.ARW")
            )
        );
        assert_eq!(
            plan[1],
            (
                dir.join("0001_DSC0002.ARW"),
                dir.join("0002_DSC0002.ARW")
            )
        );
    }

    #[test]
    fn plan_renames_orders_dated_before_undated_then_mtime_then_name() {
        let dir = Path::new("D:/photos");
        let entries = vec![
            // No EXIF capture time: sorts after every dated entry ("~" prefix).
            entry_with_capture(1, dir, "undated_late.arw", None, 900, 5),
            entry_with_capture(2, dir, "undated_early.arw", None, 100, 5),
            entry_with_capture(
                3,
                dir,
                "b_dated.arw",
                Some("2026-11-20 10:00:00"),
                500,
                5,
            ),
            entry_with_capture(
                4,
                dir,
                "a_dated.arw",
                Some("2026-11-20 10:00:00"),
                500,
                5,
            ),
        ];
        let plan = plan_date_taken_renames(&entries);
        let targets: Vec<String> = plan
            .iter()
            .map(|(_, dst)| dst.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        // Same capture second -> mtime tie -> undated by mtime; a_dated before
        // b_dated on the filename tiebreak at equal mtime.
        assert_eq!(
            targets,
            [
                "0001_a_dated.arw",
                "0002_b_dated.arw",
                "0003_undated_early.arw",
                "0004_undated_late.arw"
            ]
        );
    }

    #[test]
    fn plan_renames_handles_extensionless_and_widens_sequence_past_9999() {
        let dir = Path::new("D:/photos");
        let no_ext = vec![entry_with_capture(
            1,
            dir,
            "IMG_0001",
            Some("2026-11-20 10:00:00"),
            100,
            5,
        )];
        let plan = plan_date_taken_renames(&no_ext);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].1, dir.join("0001_IMG_0001"));

        // 10,000 entries widen the zero-pad width to 5 digits.
        let many: Vec<ImageEntry> = (0..10_000)
            .map(|i| {
                entry_with_capture(
                    i as u64,
                    dir,
                    &format!("IMG_{i:04}.ARW"),
                    Some(&format!("2026-11-20 10:{:02}:{:02}", (i / 60) % 60, i % 60)),
                    i as u64,
                    5,
                )
            })
            .collect();
        let plan = plan_date_taken_renames(&many);
        assert_eq!(plan.len(), 10_000);
        assert!(plan[0].1.to_string_lossy().contains("00001_IMG_"));
        assert!(plan[9999].1.to_string_lossy().contains("10000_IMG_"));
    }

    #[test]
    fn execute_rename_plan_empty_missing_and_existing_destination() {
        assert_eq!(execute_rename_plan(&[]).unwrap(), Vec::new());

        let tmp = unique_batch_dir("exec");
        let src = tmp.join("DSC0001.ARW");
        fs::write(&src, b"data").unwrap();

        // Missing sources are skipped silently, not an error.
        let plan = vec![(tmp.join("gone.ARW"), tmp.join("0001_gone.ARW"))];
        let done = execute_rename_plan(&plan).expect("missing src skipped");
        assert!(done.is_empty());

        // Destination already exists on disk: Err, and the staged source is
        // rolled back to its original name.
        let blocker = tmp.join("0001_DSC0001.ARW");
        fs::write(&blocker, b"blocker").unwrap();
        let err = execute_rename_plan(&[(src.clone(), blocker.clone())])
            .expect_err("existing destination must fail");
        assert!(err.contains("Destination already exists"), "{err}");
        assert!(src.is_file(), "source must be rolled back");
        assert_eq!(fs::read(&src).unwrap(), b"data");
        assert_eq!(fs::read(&blocker).unwrap(), b"blocker");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn execute_rename_plan_moves_xmp_sidecar_and_supports_cycles() {
        let tmp = unique_batch_dir("exec_xmp");
        let a = tmp.join("A.ARW");
        let b = tmp.join("B.ARW");
        fs::write(&a, b"aaaa").unwrap();
        fs::write(&b, b"bbbb").unwrap();
        fs::write(tmp.join("A.xmp"), b"<xmp/>").unwrap();

        // Swap A<->B through the two-pass staging (impossible naive rename).
        let plan = vec![(a.clone(), b.clone()), (b.clone(), a.clone())];
        let done = execute_rename_plan(&plan).expect("swap renames");
        assert_eq!(done.len(), 2);
        assert_eq!(fs::read(&a).unwrap(), b"bbbb");
        assert_eq!(fs::read(&b).unwrap(), b"aaaa");
        // The sidecar followed A to its new name B.xmp.
        assert!(tmp.join("B.xmp").is_file());
        assert!(!tmp.join("A.xmp").exists());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn find_exact_duplicates_picks_keeper_by_flag_rating_and_name() {
        let tmp = unique_batch_dir("dup_priority");
        for name in ["zzz_copy.arw", "aaa.arw", "mmm.arw"] {
            fs::write(tmp.join(name), b"identical-bytes-123456").unwrap();
        }
        let mut picked = entry_with_capture(1, &tmp, "zzz_copy.arw", None, 0, 22);
        picked.flag = CullFlag::Picked;
        let rated = entry_with_capture(2, &tmp, "aaa.arw", None, 0, 22);
        let mut rated_e = rated.clone();
        rated_e.rating = 4;
        let plain = entry_with_capture(3, &tmp, "mmm.arw", None, 0, 22);

        let res = find_exact_duplicates(&[rated, rated_e, plain, picked]);
        assert_eq!(res.group_count, 1);
        assert_eq!(res.kept_originals, 1);
        assert_eq!(res.duplicate_paths.len(), 3);
        // Flag priority beats both the rating and the "copy" filename penalty.
        assert!(!res.duplicate_paths.contains(&tmp.join("zzz_copy.arw")));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn find_exact_duplicates_ignores_zero_size_missing_and_unique_files() {
        let tmp = unique_batch_dir("dup_edge");
        fs::write(tmp.join("empty1.arw"), b"").unwrap();
        fs::write(tmp.join("empty2.arw"), b"").unwrap();
        fs::write(tmp.join("unique.arw"), b"one-of-a-kind-content").unwrap();
        // ghost.arw shares the size bucket but does not exist on disk.
        let entries = vec![
            entry_with_capture(1, &tmp, "empty1.arw", None, 0, 0),
            entry_with_capture(2, &tmp, "empty2.arw", None, 0, 0),
            entry_with_capture(3, &tmp, "unique.arw", None, 0, 21),
            entry_with_capture(4, &tmp, "ghost.arw", None, 0, 21),
        ];
        let res = find_exact_duplicates(&entries);
        assert_eq!(res.group_count, 0);
        assert_eq!(res.kept_originals, 0);
        assert!(res.duplicate_paths.is_empty());

        assert!(find_exact_duplicates(&[]).group_count == 0);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn find_exact_duplicates_counts_multiple_groups() {
        let tmp = unique_batch_dir("dup_groups");
        fs::write(tmp.join("a1.arw"), b"group-a-bytes").unwrap();
        fs::write(tmp.join("a2.arw"), b"group-a-bytes").unwrap();
        fs::write(tmp.join("b1.arw"), b"group-b-bytes-xxxx").unwrap();
        fs::write(tmp.join("b2.arw"), b"group-b-bytes-xxxx").unwrap();
        let entries = vec![
            entry_with_capture(1, &tmp, "a1.arw", None, 0, 13),
            entry_with_capture(2, &tmp, "a2.arw", None, 0, 13),
            entry_with_capture(3, &tmp, "b1.arw", None, 0, 18),
            entry_with_capture(4, &tmp, "b2.arw", None, 0, 18),
        ];
        let res = find_exact_duplicates(&entries);
        assert_eq!(res.group_count, 2);
        assert_eq!(res.kept_originals, 2);
        assert_eq!(res.duplicate_paths.len(), 2);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hash_file_streaming_matches_blake3_and_handles_missing() {
        let tmp = unique_batch_dir("hash");
        let path = tmp.join("data.bin");
        let content = vec![0xABu8; 200_000]; // > 64 KiB streaming buffer
        fs::write(&path, &content).unwrap();
        let expected = blake3::hash(&content);
        assert_eq!(hash_file_streaming(&path), Some(expected));
        assert_eq!(hash_file_streaming(&tmp.join("missing.bin")), None);

        let _ = fs::remove_dir_all(&tmp);
    }
}
