//! Multi-signal near-duplicate / burst grouping and sharpest-frame selection pipeline.

use crate::ai_vision::{
    NativeVisionBackend, VisionBackend, compute_sharpness_breakdown, cosine_similarity,
    dhash_hamming,
};
use crate::decoder::{compute_stats, decode_thumbnail};
use crate::persistence::{
    AiImageFeatures, AppPaths, FolderAiCache, load_folder_ai_cache_with_mode,
    save_folder_ai_cache_with_mode,
};
use crate::scanner::extract_exif_summary;
use rawsuite_pick_core::model::ImageEntry;
use rawsuite_pick_core::{
    DuplicateGroup, EyeHeadRoi, GroupAssignment, GroupId, GroupMemberScore, GroupingMode,
    GroupingOptions, GroupingResult, SharpnessBreakdown, SimilaritySensitivity, SubjectDetection,
};
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Maximum dHash Hamming distance for Stage 1 perceptual pre-filtering.
const DHASH_PREFILTER_MAX_DIST: u32 = 12;

/// Intermediate analyzed record for a single image frame.
#[derive(Debug, Clone)]
pub struct AnalyzedCandidate {
    pub path: PathBuf,
    pub file_name: String,
    pub capture_epoch_ms: Option<i64>,
    pub camera_model: Option<String>,
    pub lens_model: Option<String>,
    pub dhash: u64,
    pub embedding: Vec<f32>,
    pub subjects: Vec<SubjectDetection>,
    pub eye_heads: Vec<EyeHeadRoi>,
    pub breakdown: SharpnessBreakdown,
}

/// Parses EXIF `YYYY:MM:DD HH:MM:SS` (or ISO `YYYY-MM-DD HH:MM:SS`) into approximate epoch seconds
/// for fast burst-delta comparisons without external date crates.
pub fn parse_exif_datetime_secs(dt: &str) -> Option<i64> {
    let clean = dt.trim();
    if clean.len() < 19 {
        return None;
    }
    let bytes = clean.as_bytes();
    let parse_2 = |s: &str| s.parse::<i64>().ok();
    let year: i64 = clean.get(0..4)?.parse().ok()?;
    let month: i64 = parse_2(clean.get(5..7)?)?;
    let day: i64 = parse_2(clean.get(8..10)?)?;
    let hour: i64 = parse_2(clean.get(11..13)?)?;
    let min: i64 = parse_2(clean.get(14..16)?)?;
    let sec: i64 = parse_2(clean.get(17..19)?)?;
    let _ = bytes;

    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    // Howard Hinnant's civil-from-days inverse (days since 1970-01-01)
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + hour * 3600 + min * 60 + sec)
}

/// Parses EXIF `YYYY:MM:DD HH:MM:SS` plus optional sub-second milliseconds into epoch milliseconds.
pub fn parse_exif_datetime_ms(dt: &str, subsec_ms: Option<u16>) -> Option<i64> {
    let secs = parse_exif_datetime_secs(dt)?;
    let ms = subsec_ms.unwrap_or(0).min(999) as i64;
    Some(secs * 1000 + ms)
}

/// Runs the full multi-signal grouping & sharpest-frame selection pipeline on `entries`.
pub fn group_similar_and_pick_sharpest<F>(
    entries: &[ImageEntry],
    sensitivity: SimilaritySensitivity,
    app_paths: Option<&AppPaths>,
    folder: Option<&Path>,
    cancel: &AtomicBool,
    progress_cb: F,
) -> GroupingResult
where
    F: Fn(usize, usize) + Send + Sync,
{
    group_similar_and_pick_sharpest_with_options(
        entries,
        GroupingOptions {
            sensitivity,
            ..GroupingOptions::default()
        },
        app_paths,
        folder,
        false,
        cancel,
        progress_cb,
    )
}

/// Runs the configurable grouping & sharpest-frame selection pipeline on `entries`.
pub fn group_similar_and_pick_sharpest_with_options<F>(
    entries: &[ImageEntry],
    options: GroupingOptions,
    app_paths: Option<&AppPaths>,
    folder: Option<&Path>,
    store_in_working_folder: bool,
    cancel: &AtomicBool,
    progress_cb: F,
) -> GroupingResult
where
    F: Fn(usize, usize) + Send + Sync,
{
    let image_entries: Vec<&ImageEntry> = entries.iter().filter(|e| !e.is_video).collect();
    let total = image_entries.len();
    if total < 2 {
        return GroupingResult {
            total_analyzed: total,
            ..Default::default()
        };
    }

    let mut cache = match (app_paths, folder) {
        (Some(paths), Some(dir)) => {
            load_folder_ai_cache_with_mode(paths, dir, store_in_working_folder)
        }
        _ => FolderAiCache::default(),
    };

    let backend = NativeVisionBackend;
    let done_counter = AtomicUsize::new(0);
    progress_cb(0, total);

    let results: Vec<Option<(String, AiImageFeatures, AnalyzedCandidate)>> = image_entries
        .par_iter()
        .map(|entry| {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let fp = entry.fingerprint();
            let exif = if entry.exif_loaded {
                entry.exif.clone()
            } else {
                extract_exif_summary(&entry.path, entry.is_raw)
            };
            let capture_epoch_ms = exif
                .capture_time
                .as_deref()
                .and_then(|dt| parse_exif_datetime_ms(dt, exif.capture_subsec_ms));

            let thumb_cache_dir = app_paths.map(|p| p.thumb_cache_dir.as_path());
            let feat = if let Some(cached) = cache.features.get(&fp) {
                cached.clone()
            } else {
                let frame =
                    decode_thumbnail(&entry.path, &fp, 320, thumb_cache_dir, None).ok()?;
                let fp_focus = exif
                    .focus_point
                    .or_else(|| frame.exif.as_ref().and_then(|e| e.focus_point));
                let highlight_clip_pct = frame
                    .stats
                    .as_ref()
                    .map(|s| s.highlight_clip_pct)
                    .unwrap_or_else(|| {
                        compute_stats(&frame.rgba, frame.width, frame.height).highlight_clip_pct
                    });
                let analysis =
                    backend.analyze(&frame.rgba, frame.width, frame.height, fp_focus);
                let breakdown = compute_sharpness_breakdown(
                    &frame.rgba,
                    frame.width,
                    frame.height,
                    &analysis.subjects,
                    &analysis.eye_heads,
                    fp_focus,
                    highlight_clip_pct,
                );
                AiImageFeatures {
                    fingerprint: fp.clone(),
                    dhash: analysis.dhash,
                    embedding: analysis.embedding,
                    subjects: analysis.subjects,
                    eye_heads: analysis.eye_heads,
                    breakdown,
                }
            };

            let done = done_counter.fetch_add(1, Ordering::Relaxed) + 1;
            progress_cb(done, total);

            let candidate = AnalyzedCandidate {
                path: entry.path.clone(),
                file_name: entry.file_name.clone(),
                capture_epoch_ms,
                camera_model: exif.camera_model,
                lens_model: exif.lens_model,
                dhash: feat.dhash,
                embedding: feat.embedding.clone(),
                subjects: feat.subjects.clone(),
                eye_heads: feat.eye_heads.clone(),
                breakdown: feat.breakdown,
            };
            Some((fp, feat, candidate))
        })
        .collect();

    if cancel.load(Ordering::Relaxed) {
        return GroupingResult {
            total_analyzed: done_counter.load(Ordering::Relaxed),
            cancelled: true,
            ..Default::default()
        };
    }

    let mut candidates = Vec::with_capacity(results.len());
    for item in results.into_iter().flatten() {
        cache.features.insert(item.0, item.1);
        candidates.push(item.2);
    }

    let mut grouping = cluster_and_rank_candidates_with_options(&candidates, options);
    grouping.total_analyzed = candidates.len();

    if let (Some(paths), Some(dir)) = (app_paths, folder) {
        cache.last_grouping = Some(grouping.clone());
        let _ = save_folder_ai_cache_with_mode(paths, dir, &cache, store_in_working_folder);
    }

    grouping
}

fn same_camera_gear(a: &AnalyzedCandidate, b: &AnalyzedCandidate) -> bool {
    if let (Some(ca), Some(cb)) = (&a.camera_model, &b.camera_model)
        && ca != cb {
            return false;
        }
    if let (Some(la), Some(lb)) = (&a.lens_model, &b.lens_model)
        && la != lb {
            return false;
        }
    true
}

/// Clusters pre-analyzed candidates using default `GroupingOptions` and the given `sensitivity`.
pub fn cluster_and_rank_candidates(
    candidates: &[AnalyzedCandidate],
    sensitivity: SimilaritySensitivity,
) -> GroupingResult {
    cluster_and_rank_candidates_with_options(
        candidates,
        GroupingOptions {
            sensitivity,
            ..GroupingOptions::default()
        },
    )
}

/// Clusters pre-analyzed candidates using either burst-time-gap-only or anchor-bounded
/// burst + visual similarity clustering, then ranks each group by hierarchical composite sharpness.
pub fn cluster_and_rank_candidates_with_options(
    candidates: &[AnalyzedCandidate],
    options: GroupingOptions,
) -> GroupingResult {
    let n = candidates.len();
    if n < 2 {
        return GroupingResult {
            total_analyzed: n,
            ..Default::default()
        };
    }

    // Sort indices by capture time (if present) then filename for sequential burst window checks.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        candidates[a]
            .capture_epoch_ms
            .cmp(&candidates[b].capture_epoch_ms)
            .then_with(|| {
                candidates[a]
                    .file_name
                    .to_ascii_lowercase()
                    .cmp(&candidates[b].file_name.to_ascii_lowercase())
            })
    });

    let burst_gap_ms = options.burst_gap_ms.max(0);
    let sim_thresh = options.sensitivity.threshold();
    let mut assigned = vec![false; n];
    let mut raw_groups: Vec<Vec<usize>> = Vec::new();

    for pos_i in 0..n {
        let anchor = order[pos_i];
        if assigned[anchor] {
            continue;
        }
        let c_anchor = &candidates[anchor];
        let mut members = vec![anchor];
        let mut last_time = c_anchor.capture_epoch_ms;

        for &j in &order[(pos_i + 1)..n] {
            if assigned[j] {
                continue;
            }
            let cj = &candidates[j];
            if !same_camera_gear(c_anchor, cj) {
                continue;
            }

            let in_burst_window = match (last_time, cj.capture_epoch_ms) {
                (Some(tl), Some(tj)) => (tj - tl).abs() <= burst_gap_ms,
                _ => false,
            };

            match options.mode {
                GroupingMode::BurstTimeGapOnly => {
                    if in_burst_window {
                        members.push(j);
                        last_time = cj.capture_epoch_ms;
                    } else if last_time.is_some() && cj.capture_epoch_ms.is_some() {
                        // Sorted by capture_epoch_ms, so subsequent frames have even larger gap.
                        break;
                    }
                }
                GroupingMode::BurstAndVisualSimilarity => {
                    let dhash_close =
                        dhash_hamming(c_anchor.dhash, cj.dhash) <= DHASH_PREFILTER_MAX_DIST;
                    if !in_burst_window && !dhash_close {
                        continue;
                    }
                    // Compare against the group anchor (not transitive union-find) to prevent chaining unrelated scenes.
                    let sim = cosine_similarity(&c_anchor.embedding, &cj.embedding);
                    if sim >= sim_thresh {
                        members.push(j);
                        if in_burst_window {
                            last_time = cj.capture_epoch_ms;
                        }
                    }
                }
            }
        }

        if members.len() >= 2 {
            for &m in &members {
                assigned[m] = true;
            }
            raw_groups.push(members);
        }
    }

    // Order groups deterministically by earliest capture time / filename
    raw_groups.sort_by(|ga, gb| {
        let a0 = &candidates[ga[0]];
        let b0 = &candidates[gb[0]];
        a0.capture_epoch_ms
            .cmp(&b0.capture_epoch_ms)
            .then_with(|| {
                a0.file_name
                    .to_ascii_lowercase()
                    .cmp(&b0.file_name.to_ascii_lowercase())
            })
    });

    let mut groups = Vec::with_capacity(raw_groups.len());
    let mut assignments = HashMap::new();
    let mut grouped_images = 0usize;

    for (idx, mut members) in raw_groups.into_iter().enumerate() {
        let group_id = GroupId((idx + 1) as u32);

        // Rank by composite sharpness descending, then AF-inside-subject, then lower highlight clip, then filename
        members.sort_by(|&a, &b| {
            let ba = &candidates[a].breakdown;
            let bb = &candidates[b].breakdown;
            bb.composite_score
                .partial_cmp(&ba.composite_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| bb.af_inside_subject.cmp(&ba.af_inside_subject))
                .then_with(|| {
                    ba.highlight_clip_pct
                        .partial_cmp(&bb.highlight_clip_pct)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| {
                    candidates[a]
                        .file_name
                        .to_ascii_lowercase()
                        .cmp(&candidates[b].file_name.to_ascii_lowercase())
                })
        });

        let best_path = candidates[members[0]].path.clone();
        let member_paths: Vec<PathBuf> = members.iter().map(|&m| candidates[m].path.clone()).collect();
        let mut scores = Vec::with_capacity(members.len());

        for (rank_idx, &m) in members.iter().enumerate() {
            let c = &candidates[m];
            let rank = rank_idx + 1;
            let is_best = rank == 1;
            assignments.insert(
                c.path.clone(),
                GroupAssignment {
                    group_id,
                    rank,
                    is_best,
                    composite_score: c.breakdown.composite_score,
                },
            );
            scores.push(GroupMemberScore {
                path: c.path.clone(),
                file_name: c.file_name.clone(),
                rank,
                breakdown: c.breakdown,
                subjects: c.subjects.clone(),
                eye_heads: c.eye_heads.clone(),
            });
        }

        grouped_images += member_paths.len();
        groups.push(DuplicateGroup {
            id: group_id,
            member_paths,
            best_path,
            scores,
        });
    }

    GroupingResult {
        groups,
        assignments,
        total_analyzed: n,
        grouped_images,
        cancelled: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawsuite_pick_core::SharpnessPriority;

    fn mk_emb(seed: f32) -> Vec<f32> {
        let mut v = vec![0.0f32; 384];
        v[0] = seed;
        v[1] = 1.0 - seed * 0.1;
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        for x in &mut v {
            *x /= norm;
        }
        v
    }

    fn mk_cand(
        name: &str,
        ts_ms: i64,
        dhash: u64,
        emb: Vec<f32>,
        score: f32,
    ) -> AnalyzedCandidate {
        AnalyzedCandidate {
            path: PathBuf::from(format!("D:/burst/{name}")),
            file_name: name.to_string(),
            capture_epoch_ms: Some(ts_ms),
            camera_model: Some("Sony A1".to_string()),
            lens_model: Some("200-600mm".to_string()),
            dhash,
            embedding: emb,
            subjects: Vec::new(),
            eye_heads: Vec::new(),
            breakdown: SharpnessBreakdown {
                eye_head_sharpness: None,
                subject_sharpness: None,
                af_point_sharpness: None,
                global_sharpness: score,
                highlight_clip_pct: 0.0,
                af_inside_subject: false,
                priority: SharpnessPriority::GlobalOnly,
                composite_score: score,
            },
        }
    }

    #[test]
    fn parse_exif_datetime_and_cluster_burst_selects_sharpest() {
        let t0 = parse_exif_datetime_ms("2026:11:27 08:15:00", Some(100)).unwrap();
        let t1 = parse_exif_datetime_ms("2026:11:27 08:15:01", Some(250)).unwrap();
        let t2 = parse_exif_datetime_ms("2026:11:27 08:15:02", Some(400)).unwrap();
        let t3 = parse_exif_datetime_ms("2026:11:27 08:25:00", None).unwrap();
        assert_eq!(t1 - t0, 1150);
        assert_eq!(t2 - t0, 2300);

        let emb_burst = mk_emb(1.0);
        let mut emb_other = vec![0.0f32; 384];
        emb_other[200] = 1.0;

        let candidates = vec![
            mk_cand("IMG_001.ARW", t0, 0xAAAA_AAAA_AAAA_AAAA, emb_burst.clone(), 42.0),
            mk_cand("IMG_002.ARW", t1, 0xAAAA_AAAA_AAAA_AAAB, emb_burst.clone(), 87.5),
            mk_cand("IMG_003.ARW", t2, 0xAAAA_AAAA_AAAA_AAAC, emb_burst, 61.0),
            mk_cand("IMG_004.ARW", t3, 0x0F0F_0F0F_0F0F_0F0F, emb_other, 90.0),
        ];

        let res = cluster_and_rank_candidates(&candidates, SimilaritySensitivity::Balanced);
        assert_eq!(res.groups.len(), 1);
        let g = &res.groups[0];
        assert_eq!(g.id, GroupId(1));
        assert_eq!(g.member_paths.len(), 3);
        assert_eq!(g.best_path, PathBuf::from("D:/burst/IMG_002.ARW"));
        assert_eq!(g.scores[0].rank, 1);
        assert_eq!(g.scores[1].rank, 2);
        assert_eq!(g.scores[2].rank, 3);
        assert!(!res.assignments.contains_key(&PathBuf::from("D:/burst/IMG_004.ARW")));
    }

    #[test]
    fn burst_time_gap_only_groups_even_divergent_embeddings_and_respects_gap() {
        let t0 = parse_exif_datetime_ms("2026:11:27 08:15:00", Some(200)).unwrap();
        let mut emb_a = vec![0.0f32; 384];
        emb_a[0] = 1.0;
        let mut emb_b = vec![0.0f32; 384];
        emb_b[100] = 1.0;

        let candidates = vec![
            mk_cand("IMG_001.ARW", t0, 0x1111_1111_1111_1111, emb_a, 50.0),
            mk_cand("IMG_002.ARW", t0 + 350, 0xFFFF_FFFF_FFFF_FFFF, emb_b.clone(), 80.0),
            mk_cand("IMG_003.ARW", t0 + 1200, 0x2222_2222_2222_2222, emb_b, 90.0),
        ];

        // Gap = 250ms: none grouped
        let res_250ms = cluster_and_rank_candidates_with_options(
            &candidates,
            GroupingOptions {
                mode: GroupingMode::BurstTimeGapOnly,
                burst_gap_ms: 250,
                sensitivity: SimilaritySensitivity::Balanced,
            },
        );
        assert!(res_250ms.groups.is_empty());

        // Gap = 500ms: IMG_001 & IMG_002 grouped (350ms gap), IMG_003 (850ms from IMG_002) is separate
        let res_500ms = cluster_and_rank_candidates_with_options(
            &candidates,
            GroupingOptions {
                mode: GroupingMode::BurstTimeGapOnly,
                burst_gap_ms: 500,
                sensitivity: SimilaritySensitivity::Balanced,
            },
        );
        assert_eq!(res_500ms.groups.len(), 1);
        assert_eq!(res_500ms.groups[0].member_paths.len(), 2);
        assert_eq!(
            res_500ms.groups[0].best_path,
            PathBuf::from("D:/burst/IMG_002.ARW")
        );
    }

    #[test]
    fn anchor_clustering_prevents_transitive_chaining() {
        let t0 = parse_exif_datetime_ms("2026:11:27 08:15:00", None).unwrap();
        let mut emb_a = vec![0.0f32; 384];
        emb_a[0] = 1.0;
        let mut emb_b = vec![0.0f32; 384];
        emb_b[0] = 0.91;
        emb_b[1] = (1.0f32 - 0.91 * 0.91).sqrt();
        let mut emb_c = vec![0.0f32; 384];
        emb_c[0] = 0.70;
        emb_c[1] = 0.65;
        let norm_c = (emb_c[0] * emb_c[0] + emb_c[1] * emb_c[1]).sqrt();
        emb_c[0] /= norm_c;
        emb_c[1] /= norm_c;

        // A~B (>=0.90) and B~C (>=0.90), but A~C (~0.73 < 0.90)
        let candidates = vec![
            mk_cand("IMG_001.ARW", t0, 0xAAAA_AAAA_AAAA_AAAA, emb_a, 80.0),
            mk_cand("IMG_002.ARW", t0 + 1000, 0xAAAA_AAAA_AAAA_AAAB, emb_b, 70.0),
            mk_cand("IMG_003.ARW", t0 + 2000, 0xAAAA_AAAA_AAAA_AAAC, emb_c, 90.0),
        ];

        let res = cluster_and_rank_candidates(&candidates, SimilaritySensitivity::Balanced);
        assert_eq!(res.groups.len(), 1);
        assert_eq!(res.groups[0].member_paths.len(), 2);
        assert!(!res.assignments.contains_key(&PathBuf::from("D:/burst/IMG_003.ARW")));
    }

    fn cand_with(
        name: &str,
        ts_ms: i64,
        dhash: u64,
        emb: Vec<f32>,
        score: f32,
    ) -> AnalyzedCandidate {
        mk_cand(name, ts_ms, dhash, emb, score)
    }

    #[test]
    fn parse_exif_datetime_known_epochs_and_calendar_differences() {
        assert_eq!(parse_exif_datetime_secs("1970:01:01 00:00:00"), Some(0));
        assert_eq!(parse_exif_datetime_secs("1970:01:01 00:00:01"), Some(1));
        assert_eq!(parse_exif_datetime_secs("1970:01:02 00:00:00"), Some(86_400));
        // Pre-epoch dates exercise the negative-era branch of the algorithm.
        assert_eq!(parse_exif_datetime_secs("1969:12:31 23:59:59"), Some(-1));

        // Dashed ISO separators parse identically to colon EXIF separators.
        assert_eq!(
            parse_exif_datetime_secs("2026-10-17 08:54:14"),
            parse_exif_datetime_secs("2026:10:17 08:54:14")
        );

        // Leap day: 2024-02-29 exists; the next day is exactly +86400s.
        let leap = parse_exif_datetime_secs("2024:02:29 12:00:00").unwrap();
        let mar1 = parse_exif_datetime_secs("2024:03:01 12:00:00").unwrap();
        assert_eq!(mar1 - leap, 86_400);

        // Year boundary.
        let nye = parse_exif_datetime_secs("2026:12:31 23:59:59").unwrap();
        let next = parse_exif_datetime_secs("2027:01:01 00:00:00").unwrap();
        assert_eq!(next - nye, 1);

        // Surrounding whitespace is tolerated.
        assert_eq!(
            parse_exif_datetime_secs("  2026:10:17 08:54:14  "),
            parse_exif_datetime_secs("2026:10:17 08:54:14")
        );
    }

    #[test]
    fn parse_exif_datetime_rejects_invalid_fields() {
        assert_eq!(parse_exif_datetime_secs(""), None);
        assert_eq!(parse_exif_datetime_secs("2026:10:17"), None, "too short");
        assert_eq!(parse_exif_datetime_secs("2026:13:17 08:54:14"), None, "month 13");
        assert_eq!(parse_exif_datetime_secs("2026:00:17 08:54:14"), None, "month 0");
        assert_eq!(parse_exif_datetime_secs("2026:10:00 08:54:14"), None, "day 0");
        assert_eq!(parse_exif_datetime_secs("2026:10:32 08:54:14"), None, "day 32");
        assert_eq!(parse_exif_datetime_secs("2026:1a:17 08:54:14"), None, "non-digit month");
        assert_eq!(parse_exif_datetime_secs("abcd:10:17 08:54:14"), None, "non-digit year");
        assert_eq!(parse_exif_datetime_secs("2026:10:17 08:54:1x"), None, "non-digit second");
    }

    #[test]
    fn parse_exif_datetime_ms_clamps_subseconds() {
        let base = parse_exif_datetime_secs("2026:11:27 08:15:00").unwrap() * 1000;
        assert_eq!(parse_exif_datetime_ms("2026:11:27 08:15:00", None), Some(base));
        assert_eq!(parse_exif_datetime_ms("2026:11:27 08:15:00", Some(0)), Some(base));
        assert_eq!(
            parse_exif_datetime_ms("2026:11:27 08:15:00", Some(999)),
            Some(base + 999)
        );
        assert_eq!(
            parse_exif_datetime_ms("2026:11:27 08:15:00", Some(1500)),
            Some(base + 999),
            "subsec ms above 999 must clamp"
        );
        assert_eq!(parse_exif_datetime_ms("not a date at all......", Some(5)), None);
    }

    #[test]
    fn cluster_rejects_too_few_candidates_and_reports_totals() {
        let empty: Vec<AnalyzedCandidate> = Vec::new();
        let res = cluster_and_rank_candidates(&empty, SimilaritySensitivity::Balanced);
        assert_eq!(res.total_analyzed, 0);
        assert!(res.groups.is_empty() && res.assignments.is_empty());
        assert_eq!(res.grouped_images, 0);
        assert!(!res.cancelled);

        let one = vec![cand_with("IMG_001.ARW", 1000, 0, mk_emb(1.0), 50.0)];
        let res = cluster_and_rank_candidates(&one, SimilaritySensitivity::Balanced);
        assert_eq!(res.total_analyzed, 1);
        assert!(res.groups.is_empty());
    }

    #[test]
    fn cluster_requires_same_camera_and_lens_when_both_present() {
        let t0 = parse_exif_datetime_ms("2026:11:27 08:15:00", None).unwrap();
        let emb = mk_emb(1.0);

        let mut other_camera = cand_with("IMG_002.ARW", t0 + 100, 0xAAAA, emb.clone(), 60.0);
        other_camera.camera_model = Some("Canon R5".to_string());
        let res = cluster_and_rank_candidates(
            &[cand_with("IMG_001.ARW", t0, 0xAAAA, emb.clone(), 50.0), other_camera.clone()],
            SimilaritySensitivity::Balanced,
        );
        assert!(res.groups.is_empty(), "different camera bodies never group");

        let mut other_lens = cand_with("IMG_002.ARW", t0 + 100, 0xAAAA, emb.clone(), 60.0);
        other_lens.lens_model = Some("24-70mm".to_string());
        let res = cluster_and_rank_candidates(
            &[cand_with("IMG_001.ARW", t0, 0xAAAA, emb.clone(), 50.0), other_lens],
            SimilaritySensitivity::Balanced,
        );
        assert!(res.groups.is_empty(), "different lenses never group");

        // A missing (None) camera on one side does not block grouping.
        let mut unknown_camera = cand_with("IMG_002.ARW", t0 + 100, 0xAAAA, emb.clone(), 60.0);
        unknown_camera.camera_model = None;
        let res = cluster_and_rank_candidates(
            &[cand_with("IMG_001.ARW", t0, 0xAAAA, emb, 50.0), unknown_camera],
            SimilaritySensitivity::Balanced,
        );
        assert_eq!(res.groups.len(), 1);
    }

    #[test]
    fn cluster_ranking_tiebreaks_af_inside_then_clip_then_filename() {
        let t0 = parse_exif_datetime_ms("2026:11:27 08:15:00", None).unwrap();
        let emb = mk_emb(1.0);
        let mut a = cand_with("a_first.arw", t0, 0xAAAA, emb.clone(), 50.0);
        let mut b = cand_with("b_second.arw", t0 + 100, 0xAAAA, emb.clone(), 50.0);
        let mut c = cand_with("c_third.arw", t0 + 200, 0xAAAA, emb.clone(), 50.0);

        // Equal composite scores: AF-inside-subject wins first.
        b.breakdown.af_inside_subject = true;
        let res = cluster_and_rank_candidates(
            &[a.clone(), b.clone(), c.clone()],
            SimilaritySensitivity::Balanced,
        );
        assert_eq!(res.groups[0].best_path, PathBuf::from("D:/burst/b_second.arw"));

        // Then lower highlight clipping wins over filename order.
        b.breakdown.af_inside_subject = false;
        a.breakdown.highlight_clip_pct = 5.0;
        // b and c both have 0.0 clip; b precedes c by filename.
        c.breakdown.highlight_clip_pct = 9.0;
        let res = cluster_and_rank_candidates(&[a.clone(), b, c], SimilaritySensitivity::Balanced);
        assert_eq!(res.groups[0].best_path, PathBuf::from("D:/burst/b_second.arw"));
        assert_eq!(res.groups[0].scores[0].path, PathBuf::from("D:/burst/b_second.arw"));
        // Clip order 0 (b) < 5 (a) < 9 (c) decides the remaining ranks.
        assert_eq!(res.groups[0].scores[1].path, PathBuf::from("D:/burst/a_first.arw"));
        assert_eq!(res.groups[0].scores[2].path, PathBuf::from("D:/burst/c_third.arw"));
    }

    #[test]
    fn cluster_visual_match_outside_burst_window_requires_close_dhash() {
        let t0 = parse_exif_datetime_ms("2026:11:27 08:15:00", None).unwrap();
        let emb = mk_emb(1.0);
        let hour_later = t0 + 3_600_000;

        // Identical dHash + embedding far outside the burst gap still groups
        // via the visual-similarity path.
        let close_dhash = cluster_and_rank_candidates(
            &[
                cand_with("IMG_001.ARW", t0, 0xAAAA, emb.clone(), 50.0),
                cand_with("IMG_002.ARW", hour_later, 0xAAAB, emb.clone(), 60.0),
            ],
            SimilaritySensitivity::Balanced,
        );
        assert_eq!(close_dhash.groups.len(), 1);

        // A distant dHash fails the Stage-1 prefilter even with an identical
        // embedding, so the pair stays ungrouped outside the burst window.
        let far_dhash = cluster_and_rank_candidates(
            &[
                cand_with("IMG_001.ARW", t0, 0x0000_0000_0000_0000, emb.clone(), 50.0),
                cand_with("IMG_002.ARW", hour_later, 0xFFFF_FFFF_FFFF_FFFF, emb, 60.0),
            ],
            SimilaritySensitivity::Balanced,
        );
        assert!(far_dhash.groups.is_empty());
    }

    #[test]
    fn cluster_negative_burst_gap_clamps_to_zero() {
        let t0 = parse_exif_datetime_ms("2026:11:27 08:15:00", None).unwrap();
        let options = GroupingOptions {
            mode: GroupingMode::BurstTimeGapOnly,
            burst_gap_ms: -500,
            sensitivity: SimilaritySensitivity::Balanced,
        };

        // Identical timestamps are within a zero gap.
        let same_ts = cluster_and_rank_candidates_with_options(
            &[
                cand_with("IMG_001.ARW", t0, 1, mk_emb(1.0), 50.0),
                cand_with("IMG_002.ARW", t0, 2, mk_emb(2.0), 60.0),
            ],
            options,
        );
        assert_eq!(same_ts.groups.len(), 1);

        // 1 ms apart exceeds the clamped zero gap.
        let apart = cluster_and_rank_candidates_with_options(
            &[
                cand_with("IMG_001.ARW", t0, 1, mk_emb(1.0), 50.0),
                cand_with("IMG_002.ARW", t0 + 1, 2, mk_emb(2.0), 60.0),
            ],
            options,
        );
        assert!(apart.groups.is_empty());
    }

    #[test]
    fn cluster_two_groups_get_sequential_ids_in_capture_order() {
        let t0 = parse_exif_datetime_ms("2026:11:27 08:15:00", None).unwrap();
        let emb_a = mk_emb(1.0);
        let mut emb_b = vec![0.0f32; 384];
        emb_b[200] = 1.0;
        let later = t0 + 3_600_000;

        let candidates = vec![
            cand_with("b1.arw", later, 0x1111, emb_b.clone(), 40.0),
            cand_with("a1.arw", t0, 0xAAAA, emb_a.clone(), 50.0),
            cand_with("b2.arw", later + 100, 0x1112, emb_b, 90.0),
            cand_with("a2.arw", t0 + 100, 0xAAAB, emb_a, 80.0),
        ];
        let res = cluster_and_rank_candidates(&candidates, SimilaritySensitivity::Balanced);
        assert_eq!(res.groups.len(), 2);
        assert_eq!(res.total_analyzed, 4);
        assert_eq!(res.grouped_images, 4);
        assert_eq!(res.assignments.len(), 4);

        // Earliest capture group is G1 even though input order interleaved.
        assert_eq!(res.groups[0].id, GroupId(1));
        assert_eq!(res.groups[0].best_path, PathBuf::from("D:/burst/a2.arw"));
        assert_eq!(res.groups[1].id, GroupId(2));
        assert_eq!(res.groups[1].best_path, PathBuf::from("D:/burst/b2.arw"));

        let assignment = res.assignments[&PathBuf::from("D:/burst/b1.arw")];
        assert_eq!(assignment.group_id, GroupId(2));
        assert_eq!(assignment.rank, 2);
        assert!(!assignment.is_best);
        assert!((assignment.composite_score - 40.0).abs() < 1e-6);
    }

    fn wrapper_entry(name: &str, is_video: bool) -> ImageEntry {
        ImageEntry {
            id: 0,
            path: PathBuf::from(format!("D:/wrapper/{name}")),
            file_name: name.to_string(),
            extension_lower: if is_video { "mp4" } else { "arw" }.to_string(),
            is_raw: !is_video,
            is_video,
            file_size: 10,
            modified_epoch_secs: 0,
            exif: rawsuite_pick_core::model::ExifSummary {
                capture_time: Some("2026:11:27 08:15:00".to_string()),
                ..Default::default()
            },
            exif_loaded: true,
            flag: rawsuite_pick_core::model::CullFlag::Unmarked,
            rating: 0,
        }
    }

    #[test]
    fn wrapper_filters_videos_before_counting() {
        let entries = vec![
            wrapper_entry("a.arw", false),
            wrapper_entry("clip.mp4", true),
        ];
        let cancel = AtomicBool::new(false);
        let res = group_similar_and_pick_sharpest(
            &entries,
            SimilaritySensitivity::Balanced,
            None,
            None,
            &cancel,
            |_, _| {},
        );
        assert_eq!(res.total_analyzed, 1, "videos are excluded from analysis");
        assert!(res.groups.is_empty());
        assert!(!res.cancelled);
    }

    #[test]
    fn wrapper_pre_cancelled_returns_cancelled_result_and_reports_progress() {
        let entries = vec![
            wrapper_entry("a.arw", false),
            wrapper_entry("b.arw", false),
            wrapper_entry("c.arw", false),
        ];
        let cancel = AtomicBool::new(true);
        let calls = std::sync::Mutex::new(Vec::new());
        let res = group_similar_and_pick_sharpest(
            &entries,
            SimilaritySensitivity::Balanced,
            None,
            None,
            &cancel,
            |done, total| calls.lock().unwrap().push((done, total)),
        );
        assert!(res.cancelled);
        assert!(res.groups.is_empty());
        assert_eq!(calls.lock().unwrap().first(), Some(&(0, 3)));
    }
}
