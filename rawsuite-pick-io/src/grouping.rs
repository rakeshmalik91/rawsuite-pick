//! Multi-signal near-duplicate / burst grouping and sharpest-frame selection pipeline.

use crate::ai_vision::{
    NativeVisionBackend, VisionBackend, compute_sharpness_breakdown, cosine_similarity,
    dhash_hamming,
};
use crate::decoder::{compute_stats, decode_thumbnail};
use crate::persistence::{
    AiImageFeatures, AppPaths, FolderAiCache, load_folder_ai_cache, save_folder_ai_cache,
};
use crate::scanner::extract_exif_summary;
use rawsuite_pick_core::model::ImageEntry;
use rawsuite_pick_core::{
    DuplicateGroup, EyeHeadRoi, GroupAssignment, GroupId, GroupMemberScore, GroupingResult,
    SharpnessBreakdown, SimilaritySensitivity, SubjectDetection,
};
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Default EXIF capture-time burst window in seconds for Stage 1 pre-clustering.
const BURST_WINDOW_SECS: i64 = 4;
/// Maximum dHash Hamming distance for Stage 1 perceptual pre-filtering.
const DHASH_PREFILTER_MAX_DIST: u32 = 16;

/// Intermediate analyzed record for a single image frame.
#[derive(Debug, Clone)]
pub struct AnalyzedCandidate {
    pub path: PathBuf,
    pub file_name: String,
    pub capture_epoch_secs: Option<i64>,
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
    let image_entries: Vec<&ImageEntry> = entries.iter().filter(|e| !e.is_video).collect();
    let total = image_entries.len();
    if total < 2 {
        return GroupingResult {
            total_analyzed: total,
            ..Default::default()
        };
    }

    let mut cache = match (app_paths, folder) {
        (Some(paths), Some(dir)) => load_folder_ai_cache(paths, dir),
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
            let capture_epoch_secs = exif
                .capture_time
                .as_deref()
                .and_then(parse_exif_datetime_secs);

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
                capture_epoch_secs,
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

    let mut grouping = cluster_and_rank_candidates(&candidates, sensitivity);
    grouping.total_analyzed = candidates.len();

    if let (Some(paths), Some(dir)) = (app_paths, folder) {
        cache.last_grouping = Some(grouping.clone());
        let _ = save_folder_ai_cache(paths, dir, &cache);
    }

    grouping
}

struct DisjointSet {
    parent: Vec<usize>,
}

impl DisjointSet {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

fn same_camera_gear(a: &AnalyzedCandidate, b: &AnalyzedCandidate) -> bool {
    if let (Some(ca), Some(cb)) = (&a.camera_model, &b.camera_model) {
        if ca != cb {
            return false;
        }
    }
    if let (Some(la), Some(lb)) = (&a.lens_model, &b.lens_model) {
        if la != lb {
            return false;
        }
    }
    true
}

/// Clusters pre-analyzed candidates using Stage 1 (EXIF burst window + dHash pre-filter)
/// and Stage 2 (L2-normalized visual embedding cosine similarity), then ranks each group
/// by hierarchical composite sharpness.
pub fn cluster_and_rank_candidates(
    candidates: &[AnalyzedCandidate],
    sensitivity: SimilaritySensitivity,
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
            .capture_epoch_secs
            .cmp(&candidates[b].capture_epoch_secs)
            .then_with(|| {
                candidates[a]
                    .file_name
                    .to_ascii_lowercase()
                    .cmp(&candidates[b].file_name.to_ascii_lowercase())
            })
    });

    let sim_thresh = sensitivity.threshold();
    let mut dsu = DisjointSet::new(n);

    for pos_i in 0..n {
        let i = order[pos_i];
        let ci = &candidates[i];

        for pos_j in (pos_i + 1)..n {
            let j = order[pos_j];
            let cj = &candidates[j];

            // Stage 1: EXIF burst window OR perceptual dHash pre-filter
            let in_burst_window = match (ci.capture_epoch_secs, cj.capture_epoch_secs) {
                (Some(ti), Some(tj)) => {
                    (tj - ti).abs() <= BURST_WINDOW_SECS && same_camera_gear(ci, cj)
                }
                _ => false,
            };
            let dhash_close = dhash_hamming(ci.dhash, cj.dhash) <= DHASH_PREFILTER_MAX_DIST;

            if !in_burst_window && !dhash_close {
                continue;
            }

            // Stage 2: Visual embedding cosine similarity
            let sim = cosine_similarity(&ci.embedding, &cj.embedding);
            if sim >= sim_thresh {
                dsu.union(i, j);
            }
        }
    }

    // Collect clusters with >= 2 members
    let mut clusters: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        let root = dsu.find(i);
        clusters.entry(root).or_default().push(i);
    }

    let mut raw_groups: Vec<Vec<usize>> = clusters
        .into_values()
        .filter(|members| members.len() >= 2)
        .collect();

    // Order groups deterministically by earliest capture time / filename
    raw_groups.sort_by(|ga, gb| {
        let a0 = &candidates[ga[0]];
        let b0 = &candidates[gb[0]];
        a0.capture_epoch_secs
            .cmp(&b0.capture_epoch_secs)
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
        ts: i64,
        dhash: u64,
        emb: Vec<f32>,
        score: f32,
    ) -> AnalyzedCandidate {
        AnalyzedCandidate {
            path: PathBuf::from(format!("D:/burst/{name}")),
            file_name: name.to_string(),
            capture_epoch_secs: Some(ts),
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
        let t0 = parse_exif_datetime_secs("2026:11:27 08:15:00").unwrap();
        let t1 = parse_exif_datetime_secs("2026:11:27 08:15:01").unwrap();
        let t2 = parse_exif_datetime_secs("2026:11:27 08:15:02").unwrap();
        let t3 = parse_exif_datetime_secs("2026:11:27 08:25:00").unwrap();
        assert_eq!(t1 - t0, 1);
        assert_eq!(t2 - t0, 2);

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
}
