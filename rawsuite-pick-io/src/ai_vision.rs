//! Visual embedding extraction, perceptual hashing, subject/head/eye ROI detection,
//! and hierarchical ROI sharpness scoring (Tenengrad/Sobel + Laplacian).

use crate::persistence::app_data_root;
use rawsuite_pick_core::{
    EyeHeadKind, EyeHeadRoi, FocusPoint, NormalizedRect, SharpnessBreakdown, SharpnessPriority,
    SubjectClass, SubjectDetection,
};
use std::path::PathBuf;

/// Discovered optional ONNX model paths on disk (`app_data_root/models` or `resources/models`).
#[derive(Debug, Clone, Default)]
pub struct OnnxModelPaths {
    pub vision_embed: Option<PathBuf>,
    pub yolo_subject: Option<PathBuf>,
    pub yolo_eye_head: Option<PathBuf>,
}

impl OnnxModelPaths {
    pub fn discover() -> Self {
        let mut dirs = vec![app_data_root().join("models")];
        if let Ok(cwd) = std::env::current_dir() {
            dirs.push(cwd.join("resources").join("models"));
        }
        let find_file = |name: &str| -> Option<PathBuf> {
            dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
        };
        Self {
            vision_embed: find_file("vision_embed.onnx"),
            yolo_subject: find_file("yolo_subject.onnx"),
            yolo_eye_head: find_file("yolo_eye_head.onnx"),
        }
    }
}

/// Output from analyzing a single decoded 320-640px frame.
#[derive(Debug, Clone)]
pub struct VisionAnalysis {
    pub dhash: u64,
    pub embedding: Vec<f32>,
    pub subjects: Vec<SubjectDetection>,
    pub eye_heads: Vec<EyeHeadRoi>,
}

/// Abstraction for vision embedding + YOLO subject/eye detection backends.
pub trait VisionBackend: Send + Sync {
    fn analyze(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        focus_point: Option<FocusPoint>,
    ) -> VisionAnalysis;
}

/// Fast, zero-dependency pure-Rust vision backend:
/// - 64-bit dHash
/// - 384-dim L2-normalized multi-scale spatial color + gradient-orientation embedding
/// - Saliency/contrast + AF-prior subject & head/eye ROI proposal
#[derive(Debug, Default, Clone, Copy)]
pub struct NativeVisionBackend;

impl VisionBackend for NativeVisionBackend {
    fn analyze(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        focus_point: Option<FocusPoint>,
    ) -> VisionAnalysis {
        let dhash = compute_dhash(rgba, width, height);
        let embedding = compute_visual_embedding(rgba, width, height);
        let (subjects, eye_heads) = propose_subject_and_eye_rois(rgba, width, height, focus_point);
        VisionAnalysis {
            dhash,
            embedding,
            subjects,
            eye_heads,
        }
    }
}

#[inline]
fn rgb_luma(r: u8, g: u8, b: u8) -> f32 {
    0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32
}

/// Computes a 64-bit difference hash (dHash) on a 9x8 sampled grayscale grid.
pub fn compute_dhash(rgba: &[u8], width: u32, height: u32) -> u64 {
    let w = width as usize;
    let h = height as usize;
    if w < 9 || h < 8 || rgba.len() < w * h * 4 {
        return 0;
    }

    let mut grid = [0.0f32; 9 * 8];
    for gy in 0..8 {
        let y0 = (gy * h) / 8;
        let y1 = (((gy + 1) * h) / 8).max(y0 + 1);
        for gx in 0..9 {
            let x0 = (gx * w) / 9;
            let x1 = (((gx + 1) * w) / 9).max(x0 + 1);
            let mut sum = 0.0f32;
            let mut cnt = 0u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let off = (y * w + x) * 4;
                    sum += rgb_luma(rgba[off], rgba[off + 1], rgba[off + 2]);
                    cnt += 1;
                }
            }
            grid[gy * 9 + gx] = if cnt > 0 { sum / cnt as f32 } else { 0.0 };
        }
    }

    let mut hash = 0u64;
    let mut bit = 0u32;
    for gy in 0..8 {
        for gx in 0..8 {
            if grid[gy * 9 + gx] > grid[gy * 9 + gx + 1] {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    hash
}

/// Hamming distance between two 64-bit dHashes (`0..=64`).
#[inline]
pub fn dhash_hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Computes an L2-normalized 384-dimensional visual embedding combining:
/// - 4x4 spatial opponent-color & luminance statistics (mean, std)
/// - 2x2 coarse color statistics & global luma/chroma histogram
/// - 4x4 spatial 8-bin Sobel gradient orientation histograms + quadrant edge energies
pub fn compute_visual_embedding(rgba: &[u8], width: u32, height: u32) -> Vec<f32> {
    const DIM: usize = 384;
    let mut emb = vec![0.0f32; DIM];
    let w = width as usize;
    let h = height as usize;
    if w < 8 || h < 8 || rgba.len() < w * h * 4 {
        return emb;
    }

    // 1. 4x4 spatial grid: 16 cells * 6 stats (mean L, mean RG, mean BY, std L, std RG, std BY) = 96 dims
    for cy in 0..4 {
        let y0 = (cy * h) / 4;
        let y1 = (((cy + 1) * h) / 4).max(y0 + 1);
        for cx in 0..4 {
            let x0 = (cx * w) / 4;
            let x1 = (((cx + 1) * w) / 4).max(x0 + 1);
            let mut sum = [0.0f64; 3];
            let mut sq = [0.0f64; 3];
            let mut cnt = 0.0f64;
            let step_y = ((y1 - y0) / 24).max(1);
            let step_x = ((x1 - x0) / 24).max(1);

            let mut y = y0;
            while y < y1 {
                let mut x = x0;
                while x < x1 {
                    let off = (y * w + x) * 4;
                    let r = rgba[off] as f64 / 255.0;
                    let g = rgba[off + 1] as f64 / 255.0;
                    let b = rgba[off + 2] as f64 / 255.0;
                    let l = 0.299 * r + 0.587 * g + 0.114 * b;
                    let rg = (r - g) * 0.5 + 0.5;
                    let by = (0.5 * (r + g) - b) * 0.5 + 0.5;
                    let vals = [l, rg, by];
                    for k in 0..3 {
                        sum[k] += vals[k];
                        sq[k] += vals[k] * vals[k];
                    }
                    cnt += 1.0;
                    x += step_x;
                }
                y += step_y;
            }
            let base = (cy * 4 + cx) * 6;
            if cnt > 0.0 {
                for k in 0..3 {
                    let mean = sum[k] / cnt;
                    let var = (sq[k] / cnt - mean * mean).max(0.0);
                    emb[base + k] = mean as f32;
                    emb[base + 3 + k] = (var.sqrt() * 2.0) as f32;
                }
            }
        }
    }

    // 2. Global 32-bin luma + 32-bin RG + 32-bin BY histograms = 96 dims (offsets 96..192)
    let step = ((w * h) / 4096).max(1);
    let mut idx = 0usize;
    let mut hist_cnt = 0.0f32;
    while idx < w * h {
        let off = idx * 4;
        let r = rgba[off] as f32 / 255.0;
        let g = rgba[off + 1] as f32 / 255.0;
        let b = rgba[off + 2] as f32 / 255.0;
        let l = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 0.999);
        let rg = ((r - g) * 0.5 + 0.5).clamp(0.0, 0.999);
        let by = ((0.5 * (r + g) - b) * 0.5 + 0.5).clamp(0.0, 0.999);
        emb[96 + (l * 32.0) as usize] += 1.0;
        emb[128 + (rg * 32.0) as usize] += 1.0;
        emb[160 + (by * 32.0) as usize] += 1.0;
        hist_cnt += 1.0;
        idx += step;
    }
    if hist_cnt > 0.0 {
        for v in &mut emb[96..192] {
            *v /= hist_cnt;
        }
    }

    // 3. 4x4 spatial grid: 16 cells * 12 dims (8-bin Sobel orientation + 4 sub-quadrant energy) = 192 dims (192..384)
    let luma_at = |x: usize, y: usize| -> f32 {
        let off = (y * w + x) * 4;
        rgb_luma(rgba[off], rgba[off + 1], rgba[off + 2]) / 255.0
    };

    for cy in 0..4 {
        let y0 = ((cy * h) / 4).max(1);
        let y1 = (((cy + 1) * h) / 4).min(h - 1).max(y0);
        for cx in 0..4 {
            let x0 = ((cx * w) / 4).max(1);
            let x1 = (((cx + 1) * w) / 4).min(w - 1).max(x0);
            let base = 192 + (cy * 4 + cx) * 12;
            let step_y = ((y1 - y0) / 20).max(1);
            let step_x = ((x1 - x0) / 20).max(1);
            let mid_x = (x0 + x1) / 2;
            let mid_y = (y0 + y1) / 2;

            let mut cell_energy = 0.0f32;
            let mut y = y0;
            while y < y1 {
                let mut x = x0;
                while x < x1 {
                    let gx = -luma_at(x - 1, y - 1) + luma_at(x + 1, y - 1)
                        - 2.0 * luma_at(x - 1, y)
                        + 2.0 * luma_at(x + 1, y)
                        - luma_at(x - 1, y + 1)
                        + luma_at(x + 1, y + 1);
                    let gy = -luma_at(x - 1, y - 1)
                        - 2.0 * luma_at(x, y - 1)
                        - luma_at(x + 1, y - 1)
                        + luma_at(x - 1, y + 1)
                        + 2.0 * luma_at(x, y + 1)
                        + luma_at(x + 1, y + 1);
                    let mag = (gx * gx + gy * gy).sqrt();
                    if mag > 0.01 {
                        let angle = gy.atan2(gx) + std::f32::consts::PI; // 0..2pi
                        let bin = ((angle / (2.0 * std::f32::consts::PI)) * 8.0) as usize % 8;
                        emb[base + bin] += mag;
                        let q = ((y >= mid_y) as usize) * 2 + ((x >= mid_x) as usize);
                        emb[base + 8 + q] += mag;
                        cell_energy += mag;
                    }
                    x += step_x;
                }
                y += step_y;
            }
            if cell_energy > 0.0 {
                let norm = cell_energy.max(1e-6);
                for v in &mut emb[base..base + 12] {
                    *v /= norm;
                }
            }
        }
    }

    // L2 normalize full vector
    let norm = emb.iter().map(|&v| v * v).sum::<f32>().sqrt();
    if norm > 1e-8 {
        for v in &mut emb {
            *v /= norm;
        }
    }
    emb
}

/// Cosine similarity between two L2-normalized embeddings (`-1.0..=1.0`).
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b.iter()).map(|(&x, &y)| x * y).sum();
    dot.clamp(-1.0, 1.0)
}

/// Proposes subject and head/eye ROIs from local saliency/contrast + optional AF `FocusPoint`.
fn propose_subject_and_eye_rois(
    rgba: &[u8],
    width: u32,
    height: u32,
    focus_point: Option<FocusPoint>,
) -> (Vec<SubjectDetection>, Vec<EyeHeadRoi>) {
    let w = width as usize;
    let h = height as usize;
    if w < 32 || h < 32 || rgba.len() < w * h * 4 {
        return (Vec::new(), Vec::new());
    }

    const GW: usize = 12;
    const GH: usize = 9;
    let mut cell_energy = [0.0f32; GW * GH];
    let mut total_energy = 0.0f32;

    for gy in 0..GH {
        let y0 = (gy * h) / GH;
        let y1 = (((gy + 1) * h) / GH).max(y0 + 1);
        for gx in 0..GW {
            let x0 = (gx * w) / GW;
            let x1 = (((gx + 1) * w) / GW).max(x0 + 1);
            let roi = NormalizedRect::new(
                x0 as f32 / w as f32,
                y0 as f32 / h as f32,
                x1 as f32 / w as f32,
                y1 as f32 / h as f32,
            );
            let e = compute_roi_sharpness(rgba, width, height, roi);
            // Center-bias + AF-prior weighting so foreground subject stands out from uniform bokeh
            let cx = (gx as f32 + 0.5) / GW as f32;
            let cy = (gy as f32 + 0.5) / GH as f32;
            let center_dist = ((cx - 0.5).powi(2) + (cy - 0.5).powi(2)).sqrt();
            let center_w = (1.15 - center_dist * 0.6).clamp(0.5, 1.15);
            let af_w = if let Some(fp) = focus_point {
                let d = ((cx - fp.norm_x).powi(2) + (cy - fp.norm_y).powi(2)).sqrt();
                if d < 0.22 { 1.35 } else { 1.0 }
            } else {
                1.0
            };
            let weighted = e * center_w * af_w;
            cell_energy[gy * GW + gx] = weighted;
            total_energy += weighted;
        }
    }

    let mean_energy = total_energy / (GW * GH) as f32;
    let max_energy = cell_energy.iter().copied().fold(0.0f32, f32::max);
    if max_energy < 6.0 || max_energy < mean_energy * 1.35 {
        return (Vec::new(), Vec::new());
    }

    let thresh = (mean_energy + max_energy) * 0.45;
    let mut min_gx = GW;
    let mut max_gx = 0usize;
    let mut min_gy = GH;
    let mut max_gy = 0usize;
    let mut peak_gx = 0usize;
    let mut peak_gy = 0usize;
    let mut peak_val = 0.0f32;

    for gy in 0..GH {
        for gx in 0..GW {
            let v = cell_energy[gy * GW + gx];
            if v >= thresh {
                min_gx = min_gx.min(gx);
                max_gx = max_gx.max(gx);
                min_gy = min_gy.min(gy);
                max_gy = max_gy.max(gy);
            }
            if v > peak_val {
                peak_val = v;
                peak_gx = gx;
                peak_gy = gy;
            }
        }
    }

    if min_gx > max_gx || min_gy > max_gy {
        return (Vec::new(), Vec::new());
    }

    let subj_rect = NormalizedRect::new(
        min_gx as f32 / GW as f32,
        min_gy as f32 / GH as f32,
        (max_gx + 1) as f32 / GW as f32,
        (max_gy + 1) as f32 / GH as f32,
    );

    // Avoid claiming the entire frame as a single subject
    if subj_rect.area() > 0.85 {
        return (Vec::new(), Vec::new());
    }

    let conf = (max_energy / (mean_energy.max(1.0) * 2.5)).clamp(0.45, 0.92);
    let subject = SubjectDetection {
        class: SubjectClass::Object,
        confidence: conf,
        bbox: subj_rect,
    };

    // Propose an eye/head ROI around the sharpest peak inside the subject if sufficiently localized
    let eye_cx = (peak_gx as f32 + 0.5) / GW as f32;
    let eye_cy = (peak_gy as f32 + 0.5) / GH as f32;
    let mut eye_heads = Vec::new();
    if subj_rect.contains_point(eye_cx, eye_cy) && peak_val >= mean_energy * 1.8 {
        let eye_rect = NormalizedRect::from_center_size(
            eye_cx,
            eye_cy,
            (subj_rect.width() * 0.38).clamp(0.06, 0.22),
            (subj_rect.height() * 0.38).clamp(0.06, 0.22),
        );
        eye_heads.push(EyeHeadRoi {
            kind: EyeHeadKind::Head,
            confidence: (conf * 0.9).clamp(0.4, 0.88),
            bbox: eye_rect,
        });
    }

    (vec![subject], eye_heads)
}

/// Computes local Tenengrad (Sobel) + Laplacian sharpness inside a normalized ROI (`0.0..=100.0`).
pub fn compute_roi_sharpness(
    rgba: &[u8],
    width: u32,
    height: u32,
    roi: NormalizedRect,
) -> f32 {
    let w = width as usize;
    let h = height as usize;
    if w < 16 || h < 16 || rgba.len() < w * h * 4 {
        return 0.0;
    }

    let x0 = ((roi.x0 * w as f32).floor() as usize).clamp(1, w - 2);
    let x1 = ((roi.x1 * w as f32).ceil() as usize).clamp(x0 + 1, w - 1);
    let y0 = ((roi.y0 * h as f32).floor() as usize).clamp(1, h - 2);
    let y1 = ((roi.y1 * h as f32).ceil() as usize).clamp(y0 + 1, h - 1);

    let row_step = ((y1 - y0) / 140).max(1);
    let col_step = ((x1 - x0) / 180).max(1);

    let luma_at = |x: usize, y: usize| -> f32 {
        let off = (y * w + x) * 4;
        rgb_luma(rgba[off], rgba[off + 1], rgba[off + 2])
    };

    let mut tenengrad_sum = 0.0f64;
    let mut lap_sum = 0.0f64;
    let mut count = 0u64;

    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            let c = luma_at(x, y);
            let l = luma_at(x - 1, y);
            let r = luma_at(x + 1, y);
            let u = luma_at(x, y - 1);
            let d = luma_at(x, y + 1);
            let ul = luma_at(x - 1, y - 1);
            let ur = luma_at(x + 1, y - 1);
            let dl = luma_at(x - 1, y + 1);
            let dr = luma_at(x + 1, y + 1);

            let gx = -ul + ur - 2.0 * l + 2.0 * r - dl + dr;
            let gy = -ul - 2.0 * u - ur + dl + 2.0 * d + dr;
            tenengrad_sum += (gx * gx + gy * gy) as f64;

            let lap = 4.0 * c - l - r - u - d;
            lap_sum += (lap * lap) as f64;

            count += 1;
            x += col_step;
        }
        y += row_step;
    }

    if count == 0 {
        return 0.0;
    }
    let ten_rms = (tenengrad_sum / count as f64).sqrt() as f32;
    let lap_rms = (lap_sum / count as f64).sqrt() as f32;
    // Blend Tenengrad (scaled to match Laplacian magnitude) and Laplacian RMS into 0..=100
    let combined = 0.65 * (ten_rms * 0.55) + 0.35 * (lap_rms * 2.2);
    combined.clamp(0.0, 100.0)
}

/// Computes the hierarchical composite sharpness score (`0.0..=100.0`) from subject, eye/head,
/// camera AF `FocusPoint`, and global frame metrics.
pub fn compute_sharpness_breakdown(
    rgba: &[u8],
    width: u32,
    height: u32,
    subjects: &[SubjectDetection],
    eye_heads: &[EyeHeadRoi],
    focus_point: Option<FocusPoint>,
    highlight_clip_pct: f32,
) -> SharpnessBreakdown {
    let global_sharpness =
        compute_roi_sharpness(rgba, width, height, NormalizedRect::new(0.1, 0.1, 0.9, 0.9));

    let eye_head_sharpness = if eye_heads.is_empty() {
        None
    } else {
        let best = eye_heads
            .iter()
            .map(|eh| compute_roi_sharpness(rgba, width, height, eh.bbox))
            .fold(0.0f32, f32::max);
        Some(best)
    };

    let subject_sharpness = if subjects.is_empty() {
        None
    } else {
        let best = subjects
            .iter()
            .map(|s| compute_roi_sharpness(rgba, width, height, s.bbox))
            .fold(0.0f32, f32::max);
        Some(best)
    };

    let af_point_sharpness = focus_point.map(|fp| {
        let bw = fp.box_w.unwrap_or(0.10).clamp(0.04, 0.35);
        let bh = fp.box_h.unwrap_or(0.10).clamp(0.04, 0.35);
        let roi = NormalizedRect::from_center_size(fp.norm_x, fp.norm_y, bw, bh);
        compute_roi_sharpness(rgba, width, height, roi)
    });

    let af_inside_subject = focus_point.is_some_and(|fp| {
        subjects
            .iter()
            .any(|s| s.bbox.contains_point(fp.norm_x, fp.norm_y))
            || eye_heads
                .iter()
                .any(|eh| eh.bbox.contains_point(fp.norm_x, fp.norm_y))
    });

    let (priority, base_score) = match (eye_head_sharpness, subject_sharpness, af_point_sharpness) {
        (Some(eh), subj_opt, af_opt) => {
            let subj = subj_opt.unwrap_or(eh);
            let af = af_opt.unwrap_or(subj);
            (
                SharpnessPriority::EyeHead,
                0.70 * eh + 0.20 * subj + 0.10 * af,
            )
        }
        (None, Some(subj), Some(af)) => (
            SharpnessPriority::SubjectAndAf,
            0.60 * subj + 0.40 * af,
        ),
        (None, Some(subj), None) => (
            SharpnessPriority::SubjectAndAf,
            0.75 * subj + 0.25 * global_sharpness,
        ),
        (None, None, Some(af)) => (
            SharpnessPriority::AfPointOnly,
            0.75 * af + 0.25 * global_sharpness,
        ),
        (None, None, None) => (SharpnessPriority::GlobalOnly, global_sharpness),
    };

    let af_bonus = if af_inside_subject { 1.5 } else { 0.0 };
    let clip_penalty = (highlight_clip_pct.max(0.0) * 0.25).min(10.0);
    let composite_score = (base_score + af_bonus - clip_penalty).clamp(0.0, 100.0);

    SharpnessBreakdown {
        eye_head_sharpness,
        subject_sharpness,
        af_point_sharpness,
        global_sharpness,
        highlight_clip_pct,
        af_inside_subject,
        priority,
        composite_score,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_checker_rgba(w: u32, h: u32, block: usize, sharp_center_only: bool) -> Vec<u8> {
        let mut buf = vec![128u8; (w * h * 4) as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let in_center = x >= (w as usize / 3)
                    && x <= (w as usize * 2 / 3)
                    && y >= (h as usize / 3)
                    && y <= (h as usize * 2 / 3);
                let val = if sharp_center_only && !in_center {
                    100
                } else if ((x / block) + (y / block)).is_multiple_of(2) {
                    145
                } else {
                    110
                };
                let off = (y * w as usize + x) * 4;
                buf[off] = val;
                buf[off + 1] = val;
                buf[off + 2] = val;
                buf[off + 3] = 255;
            }
        }
        buf
    }

    fn make_color_gradient_rgba(w: u32, h: u32) -> Vec<u8> {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let off = (y * w as usize + x) * 4;
                buf[off] = ((x * 255) / w as usize) as u8;
                buf[off + 1] = ((y * 200) / h as usize) as u8;
                buf[off + 2] = 220u8.saturating_sub(((x * 180) / w as usize) as u8);
                buf[off + 3] = 255;
            }
        }
        buf
    }

    #[test]
    fn embedding_and_dhash_distinguish_identical_vs_distinct_scenes() {
        let a = make_checker_rgba(160, 120, 4, true);
        let b = make_checker_rgba(160, 120, 4, true);
        let c = make_color_gradient_rgba(160, 120);

        let ha = compute_dhash(&a, 160, 120);
        let hb = compute_dhash(&b, 160, 120);
        assert_eq!(dhash_hamming(ha, hb), 0);

        let ea = compute_visual_embedding(&a, 160, 120);
        let eb = compute_visual_embedding(&b, 160, 120);
        let ec = compute_visual_embedding(&c, 160, 120);
        assert_eq!(ea.len(), 384);
        assert!(cosine_similarity(&ea, &eb) > 0.999);
        assert!(cosine_similarity(&ea, &ec) < 0.75);
    }

    #[test]
    fn composite_sharpness_prioritizes_eye_head_and_penalizes_clipping() {
        // Sharp center subject (eye) vs flat background
        let sharp_eye_img = make_checker_rgba(180, 120, 2, true);
        let subjects = vec![SubjectDetection {
            class: SubjectClass::Bird,
            confidence: 0.95,
            bbox: NormalizedRect::new(0.30, 0.30, 0.70, 0.70),
        }];
        let eyes = vec![EyeHeadRoi {
            kind: EyeHeadKind::Eye,
            confidence: 0.90,
            bbox: NormalizedRect::new(0.42, 0.42, 0.58, 0.58),
        }];
        let fp = Some(FocusPoint {
            norm_x: 0.50,
            norm_y: 0.50,
            box_w: Some(0.10),
            box_h: Some(0.10),
        });

        let p1 = compute_sharpness_breakdown(&sharp_eye_img, 180, 120, &subjects, &eyes, fp, 0.0);
        assert_eq!(p1.priority, SharpnessPriority::EyeHead);
        assert!(p1.af_inside_subject);
        assert!(p1.composite_score > p1.global_sharpness);

        let p1_clipped =
            compute_sharpness_breakdown(&sharp_eye_img, 180, 120, &subjects, &eyes, fp, 20.0);
        assert!(p1_clipped.composite_score < p1.composite_score);

        let p2 = compute_sharpness_breakdown(&sharp_eye_img, 180, 120, &subjects, &[], fp, 0.0);
        assert_eq!(p2.priority, SharpnessPriority::SubjectAndAf);

        let p3 = compute_sharpness_breakdown(&sharp_eye_img, 180, 120, &[], &[], fp, 0.0);
        assert_eq!(p3.priority, SharpnessPriority::AfPointOnly);

        let p4 = compute_sharpness_breakdown(&sharp_eye_img, 180, 120, &[], &[], None, 0.0);
        assert_eq!(p4.priority, SharpnessPriority::GlobalOnly);
    }

    fn solid_rgba(w: u32, h: u32, px: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            out.extend_from_slice(&px);
        }
        out
    }

    fn gradient_rgba(w: u32, h: u32, decreasing: bool) -> Vec<u8> {
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for _y in 0..h {
            for x in 0..w {
                let frac = x as f32 / (w - 1) as f32;
                let v = if decreasing {
                    (255.0 * (1.0 - frac)) as u8
                } else {
                    (255.0 * frac) as u8
                };
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
        out
    }

    #[test]
    fn dhash_guards_and_extreme_gradients() {
        // Undersized dimensions and short buffers hash to 0.
        assert_eq!(compute_dhash(&solid_rgba(8, 64, [9, 9, 9, 255]), 8, 64), 0);
        assert_eq!(compute_dhash(&solid_rgba(64, 7, [9, 9, 9, 255]), 64, 7), 0);
        assert_eq!(compute_dhash(&[0u8; 16], 64, 64), 0);
        assert_eq!(compute_dhash(&[], 0, 0), 0);

        // Flat images have no decreasing neighbor pairs.
        assert_eq!(compute_dhash(&solid_rgba(72, 64, [128, 128, 128, 255]), 72, 64), 0);

        // Strictly decreasing left->right sets every comparison bit;
        // strictly increasing sets none.
        assert_eq!(
            compute_dhash(&gradient_rgba(72, 64, true), 72, 64),
            u64::MAX
        );
        assert_eq!(compute_dhash(&gradient_rgba(72, 64, false), 72, 64), 0);
    }

    #[test]
    fn dhash_hamming_counts_differing_bits() {
        assert_eq!(dhash_hamming(0, 0), 0);
        assert_eq!(dhash_hamming(0xDEAD_BEEF, 0xDEAD_BEEF), 0);
        assert_eq!(dhash_hamming(0, u64::MAX), 64);
        assert_eq!(dhash_hamming(0b1010, 0b0101), 4);
        assert_eq!(dhash_hamming(1 << 63, 0), 1);
        // Symmetric.
        assert_eq!(dhash_hamming(0xF0F0, 0x0FF0), dhash_hamming(0x0FF0, 0xF0F0));
    }

    #[test]
    fn visual_embedding_guards_and_unit_norm() {
        // Too small / short buffer -> 384 all-zero dims (never normalized).
        let tiny = compute_visual_embedding(&solid_rgba(7, 8, [1, 2, 3, 255]), 7, 8);
        assert_eq!(tiny.len(), 384);
        assert!(tiny.iter().all(|v| *v == 0.0));
        let short = compute_visual_embedding(&[0u8; 32], 64, 64);
        assert!(short.iter().all(|v| *v == 0.0));

        // Non-trivial images are L2-normalized to unit length.
        let checker = make_checker_rgba(160, 120, 4, true);
        let norm = compute_visual_embedding(&checker, 160, 120)
            .iter()
            .map(|v| v * v)
            .sum::<f32>()
            .sqrt();
        assert!((norm - 1.0).abs() < 1e-4, "norm={norm}");

        let black = compute_visual_embedding(&solid_rgba(64, 64, [0, 0, 0, 255]), 64, 64);
        let black_norm = black.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!((black_norm - 1.0).abs() < 1e-4, "black norm={black_norm}");

        // Solid red vs solid blue are far apart; an image matches itself.
        let red = compute_visual_embedding(&solid_rgba(64, 64, [255, 0, 0, 255]), 64, 64);
        let blue = compute_visual_embedding(&solid_rgba(64, 64, [0, 0, 255, 255]), 64, 64);
        assert!(cosine_similarity(&red, &red) > 0.999);
        assert!(cosine_similarity(&red, &blue) < 0.9);
    }

    #[test]
    fn cosine_similarity_edge_cases() {
        assert_eq!(cosine_similarity(&[], &[]), 0.0);
        assert_eq!(cosine_similarity(&[1.0], &[1.0, 0.0]), 0.0, "length mismatch");
        assert_eq!(cosine_similarity(&[1.0, 0.0], &[0.0, 1.0]), 0.0, "orthogonal");
        assert!((cosine_similarity(&[1.0, 0.0], &[-1.0, 0.0]) + 1.0).abs() < 1e-6);
        // Unnormalized inputs can exceed 1 before clamping.
        assert_eq!(cosine_similarity(&[2.0, 0.0], &[2.0, 0.0]), 1.0);
        assert!((cosine_similarity(&[0.6, 0.8], &[0.6, 0.8]) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn roi_sharpness_guards_flat_and_edge_rois() {
        let flat = solid_rgba(64, 64, [128, 128, 128, 255]);
        let full = NormalizedRect::new(0.0, 0.0, 1.0, 1.0);
        assert_eq!(compute_roi_sharpness(&flat, 64, 64, full), 0.0);
        assert_eq!(compute_roi_sharpness(&flat, 15, 15, full), 0.0, "below 16px guard");
        assert_eq!(compute_roi_sharpness(&[0u8; 8], 64, 64, full), 0.0, "short buffer");

        let checker = make_checker_rgba(64, 64, 2, false);
        assert!(compute_roi_sharpness(&checker, 64, 64, full) > 5.0);
        // Degenerate point ROI still computes a finite, in-range score.
        let point = NormalizedRect::new(0.5, 0.5, 0.5, 0.5);
        let score = compute_roi_sharpness(&checker, 64, 64, point);
        assert!(score.is_finite() && (0.0..=100.0).contains(&score));
        // A known flat corner region of the sharp-center image scores ~0.
        let sharp_center = make_checker_rgba(180, 120, 2, true);
        let corner = NormalizedRect::new(0.0, 0.0, 0.2, 0.2);
        assert_eq!(compute_roi_sharpness(&sharp_center, 180, 120, corner), 0.0);
    }

    #[test]
    fn sharpness_breakdown_subject_only_and_eye_only_formulas() {
        let img = make_checker_rgba(180, 120, 2, true);
        let subject = SubjectDetection {
            class: SubjectClass::Object,
            confidence: 0.8,
            bbox: NormalizedRect::new(0.3, 0.3, 0.7, 0.7),
        };

        // Subject without AF point: 0.75*subject + 0.25*global, no bonus.
        let p = compute_sharpness_breakdown(&img, 180, 120, &[subject], &[], None, 0.0);
        assert_eq!(p.priority, SharpnessPriority::SubjectAndAf);
        assert!(!p.af_inside_subject);
        let expected = 0.75 * p.subject_sharpness.unwrap() + 0.25 * p.global_sharpness;
        assert!((p.composite_score - expected).abs() < 1e-3);

        // Eye/head alone (no subject, no AF): subj and af both fall back to
        // the eye/head score, so the blend is exactly the eye/head sharpness.
        let eye = EyeHeadRoi {
            kind: EyeHeadKind::Eye,
            confidence: 0.9,
            bbox: NormalizedRect::new(0.42, 0.42, 0.58, 0.58),
        };
        let p = compute_sharpness_breakdown(&img, 180, 120, &[], &[eye], None, 0.0);
        assert_eq!(p.priority, SharpnessPriority::EyeHead);
        let eh = p.eye_head_sharpness.unwrap();
        assert!((p.composite_score - eh).abs() < 1e-3, "composite {} vs eh {eh}", p.composite_score);
        assert_eq!(p.subject_sharpness, None);
        assert_eq!(p.af_point_sharpness, None);
    }

    #[test]
    fn sharpness_breakdown_clip_penalty_caps_and_ignores_negative_clip() {
        let img = make_checker_rgba(180, 120, 2, false);
        let clean = compute_sharpness_breakdown(&img, 180, 120, &[], &[], None, 0.0);
        assert!(clean.global_sharpness > 15.0, "need headroom: {}", clean.global_sharpness);

        // Penalty = min(clip * 0.25, 10): a huge clip value caps at -10.
        let clipped = compute_sharpness_breakdown(&img, 180, 120, &[], &[], None, 1000.0);
        assert!((clipped.composite_score - (clean.global_sharpness - 10.0)).abs() < 1e-3);
        assert_eq!(clipped.highlight_clip_pct, 1000.0, "raw clip value is preserved");

        // Negative clip percentages contribute no penalty.
        let negative = compute_sharpness_breakdown(&img, 180, 120, &[], &[], None, -50.0);
        assert_eq!(negative.composite_score, clean.composite_score);
    }

    #[test]
    fn sharpness_breakdown_af_bonus_only_when_inside_subject_or_eye() {
        let img = make_checker_rgba(180, 120, 2, true);
        let subject = SubjectDetection {
            class: SubjectClass::Bird,
            confidence: 0.9,
            bbox: NormalizedRect::new(0.3, 0.3, 0.7, 0.7),
        };
        let eye = EyeHeadRoi {
            kind: EyeHeadKind::Eye,
            confidence: 0.9,
            bbox: NormalizedRect::new(0.42, 0.42, 0.58, 0.58),
        };
        let outside = FocusPoint {
            norm_x: 0.05,
            norm_y: 0.05,
            box_w: Some(0.1),
            box_h: Some(0.1),
        };
        let p = compute_sharpness_breakdown(&img, 180, 120, &[subject], &[eye], Some(outside), 0.0);
        assert!(!p.af_inside_subject);
        assert_eq!(p.priority, SharpnessPriority::EyeHead);
        assert!(p.af_point_sharpness.is_some());
        // Without the +1.5 bonus the composite is the plain weighted blend.
        let expected = 0.70 * p.eye_head_sharpness.unwrap()
            + 0.20 * p.subject_sharpness.unwrap()
            + 0.10 * p.af_point_sharpness.unwrap();
        assert!((p.composite_score - expected).abs() < 1e-3);

        // AF point inside the eye ROI (but outside any subject) still counts.
        let in_eye = FocusPoint {
            norm_x: 0.5,
            norm_y: 0.5,
            box_w: Some(0.1),
            box_h: Some(0.1),
        };
        let p2 = compute_sharpness_breakdown(&img, 180, 120, &[], &[
            EyeHeadRoi {
                kind: EyeHeadKind::Head,
                confidence: 0.9,
                bbox: NormalizedRect::new(0.42, 0.42, 0.58, 0.58),
            },
        ], Some(in_eye), 0.0);
        assert!(p2.af_inside_subject);
    }

    #[test]
    fn sharpness_breakdown_takes_max_over_subjects_and_defaults_af_box() {
        let img = make_checker_rgba(180, 120, 2, true);
        let flat_corner = SubjectDetection {
            class: SubjectClass::Object,
            confidence: 0.5,
            bbox: NormalizedRect::new(0.0, 0.0, 0.2, 0.2),
        };
        let sharp_center = SubjectDetection {
            class: SubjectClass::Object,
            confidence: 0.9,
            bbox: NormalizedRect::new(0.3, 0.3, 0.7, 0.7),
        };
        let both = compute_sharpness_breakdown(
            &img,
            180,
            120,
            &[flat_corner, sharp_center],
            &[],
            None,
            0.0,
        );
        let only_sharp = compute_sharpness_breakdown(&img, 180, 120, &[sharp_center], &[], None, 0.0);
        assert_eq!(both.subject_sharpness, only_sharp.subject_sharpness);
        assert!(both.subject_sharpness.unwrap() > 0.0);

        // No explicit AF box size: a 0.10 default box is used.
        let fp_no_box = FocusPoint {
            norm_x: 0.5,
            norm_y: 0.5,
            box_w: None,
            box_h: None,
        };
        let p = compute_sharpness_breakdown(&img, 180, 120, &[], &[], Some(fp_no_box), 0.0);
        assert!(p.af_point_sharpness.unwrap() > 0.0);
        assert_eq!(p.priority, SharpnessPriority::AfPointOnly);
    }

    #[test]
    fn native_backend_flat_and_tiny_images_propose_no_rois() {
        let backend = NativeVisionBackend;
        let flat = solid_rgba(160, 120, [128, 128, 128, 255]);
        let analysis = backend.analyze(&flat, 160, 120, None);
        assert!(analysis.subjects.is_empty());
        assert!(analysis.eye_heads.is_empty());
        assert_eq!(analysis.embedding.len(), 384);
        assert_eq!(analysis.dhash, compute_dhash(&flat, 160, 120));

        // Below the 32px ROI-proposal guard, but embedding/dhash still run.
        let tiny = make_checker_rgba(20, 20, 2, false);
        let analysis = backend.analyze(&tiny, 20, 20, None);
        assert!(analysis.subjects.is_empty() && analysis.eye_heads.is_empty());
        assert_eq!(analysis.embedding.len(), 384);
    }
}
