//! Domain models for AI-based near-duplicate / burst grouping, subject/eye ROI detection,
//! and hierarchical composite sharpness scoring.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;

/// Identifier for a visual similarity / burst group (`G1`, `G2`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GroupId(pub u32);

impl fmt::Display for GroupId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "G{}", self.0)
    }
}

/// Normalized bounding box in orientation-corrected image coordinates (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NormalizedRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl NormalizedRect {
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        let a = x0.clamp(0.0, 1.0);
        let b = y0.clamp(0.0, 1.0);
        let c = x1.clamp(0.0, 1.0);
        let d = y1.clamp(0.0, 1.0);
        Self {
            x0: a.min(c),
            y0: b.min(d),
            x1: a.max(c),
            y1: b.max(d),
        }
    }

    pub fn from_center_size(cx: f32, cy: f32, w: f32, h: f32) -> Self {
        let hw = (w.abs() * 0.5).clamp(0.005, 0.5);
        let hh = (h.abs() * 0.5).clamp(0.005, 0.5);
        Self::new(cx - hw, cy - hh, cx + hw, cy + hh)
    }

    pub fn width(self) -> f32 {
        (self.x1 - self.x0).max(0.0)
    }

    pub fn height(self) -> f32 {
        (self.y1 - self.y0).max(0.0)
    }

    pub fn area(self) -> f32 {
        self.width() * self.height()
    }

    pub fn contains_point(self, x: f32, y: f32) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }
}

/// Detected subject category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SubjectClass {
    Person,
    Bird,
    Cat,
    Dog,
    Horse,
    Wildlife,
    Insect,
    Object,
}

impl SubjectClass {
    pub fn label(self) -> &'static str {
        match self {
            Self::Person => "Person",
            Self::Bird => "Bird",
            Self::Cat => "Cat",
            Self::Dog => "Dog",
            Self::Horse => "Horse",
            Self::Wildlife => "Wildlife",
            Self::Insect => "Insect",
            Self::Object => "Subject",
        }
    }
}

/// Detected primary subject bounding box.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SubjectDetection {
    pub class: SubjectClass,
    pub confidence: f32,
    pub bbox: NormalizedRect,
}

/// Sub-region within a subject corresponding to head, eye, or beak/face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EyeHeadKind {
    Eye,
    Head,
    BeakFace,
}

impl EyeHeadKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Eye => "Eye",
            Self::Head => "Head",
            Self::BeakFace => "Face/Beak",
        }
    }
}

/// Detected head or eye ROI used to prioritize critical focus sharpness.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EyeHeadRoi {
    pub kind: EyeHeadKind,
    pub confidence: f32,
    pub bbox: NormalizedRect,
}

/// Which hierarchical weighting tier was used to compute the composite sharpness score.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SharpnessPriority {
    /// Priority 1: `0.70 * eye_head + 0.20 * subject + 0.10 * af_point`
    EyeHead,
    /// Priority 2: `0.60 * subject + 0.40 * af_point`
    SubjectAndAf,
    /// Priority 3: `0.75 * af_point + 0.25 * global`
    AfPointOnly,
    /// Priority 4: `global`
    GlobalOnly,
}

impl SharpnessPriority {
    pub fn label(self) -> &'static str {
        match self {
            Self::EyeHead => "Eye/Head ROI",
            Self::SubjectAndAf => "Subject + AF",
            Self::AfPointOnly => "AF Focus Point",
            Self::GlobalOnly => "Global Frame",
        }
    }
}

/// Detailed per-ROI sharpness breakdown for a frame (`0.0..=100.0`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SharpnessBreakdown {
    pub eye_head_sharpness: Option<f32>,
    pub subject_sharpness: Option<f32>,
    pub af_point_sharpness: Option<f32>,
    pub global_sharpness: f32,
    pub highlight_clip_pct: f32,
    pub af_inside_subject: bool,
    pub priority: SharpnessPriority,
    pub composite_score: f32,
}

/// User-selectable similarity sensitivity preset or custom cosine threshold.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub enum SimilaritySensitivity {
    Strict,
    #[default]
    Balanced,
    Loose,
    Custom(f32),
}

impl SimilaritySensitivity {
    pub fn threshold(self) -> f32 {
        match self {
            Self::Strict => 0.94,
            Self::Balanced => 0.90,
            Self::Loose => 0.85,
            Self::Custom(v) => v.clamp(0.70, 0.99),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Strict => "Strict (0.94)",
            Self::Balanced => "Balanced (0.90)",
            Self::Loose => "Loose (0.85)",
            Self::Custom(_) => "Custom",
        }
    }
}

/// Strategy used to group photos into stacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GroupingMode {
    /// Group consecutive frames shot within the configured EXIF time gap (same camera/lens).
    BurstTimeGapOnly,
    /// Group frames using both EXIF burst time gap and visual similarity.
    #[default]
    BurstAndVisualSimilarity,
}

impl GroupingMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::BurstTimeGapOnly => "Burst Time Gap Only",
            Self::BurstAndVisualSimilarity => "Burst + Visual Similarity",
        }
    }
}

/// User-configurable options for grouping similar/burst photos.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GroupingOptions {
    pub mode: GroupingMode,
    /// Maximum capture time gap in milliseconds between consecutive burst frames.
    pub burst_gap_ms: i64,
    pub sensitivity: SimilaritySensitivity,
}

impl Default for GroupingOptions {
    fn default() -> Self {
        Self {
            mode: GroupingMode::BurstAndVisualSimilarity,
            burst_gap_ms: 4000,
            sensitivity: SimilaritySensitivity::Balanced,
        }
    }
}

/// Per-member ranking and sharpness breakdown inside a `DuplicateGroup`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupMemberScore {
    pub path: PathBuf,
    pub file_name: String,
    /// 1-based rank within the group (`1` = sharpest keeper).
    pub rank: usize,
    pub breakdown: SharpnessBreakdown,
    pub subjects: Vec<SubjectDetection>,
    pub eye_heads: Vec<EyeHeadRoi>,
}

/// A cluster of visually similar / burst frames with its sharpest frame selected.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateGroup {
    pub id: GroupId,
    pub member_paths: Vec<PathBuf>,
    pub best_path: PathBuf,
    pub scores: Vec<GroupMemberScore>,
}

/// Compact per-image badge info stored on the active tab for filmstrip/grid rendering.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GroupAssignment {
    pub group_id: GroupId,
    pub rank: usize,
    pub is_best: bool,
    pub composite_score: f32,
}

/// Full output of a similarity grouping & sharpness selection run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupingResult {
    pub groups: Vec<DuplicateGroup>,
    pub assignments: HashMap<PathBuf, GroupAssignment>,
    pub total_analyzed: usize,
    pub grouped_images: usize,
    pub cancelled: bool,
}

impl GroupingResult {
    /// Filters out paths no longer present in the folder and drops groups with fewer than 2 remaining members.
    pub fn retain_existing_paths(&mut self, valid_paths: &std::collections::HashSet<PathBuf>) {
        self.assignments.clear();
        let mut kept_groups = Vec::with_capacity(self.groups.len());
        let mut grouped_images = 0usize;

        for mut group in self.groups.drain(..) {
            group.member_paths.retain(|p| valid_paths.contains(p));
            group.scores.retain(|s| valid_paths.contains(&s.path));
            if group.member_paths.len() < 2 {
                continue;
            }
            if !valid_paths.contains(&group.best_path)
                && let Some(first) = group.member_paths.first()
            {
                group.best_path = first.clone();
            }
            for (idx, s) in group.scores.iter_mut().enumerate() {
                s.rank = idx + 1;
            }
            for (idx, path) in group.member_paths.iter().enumerate() {
                let rank = idx + 1;
                let composite_score = group
                    .scores
                    .iter()
                    .find(|s| &s.path == path)
                    .map(|s| s.breakdown.composite_score)
                    .unwrap_or(0.0);
                self.assignments.insert(
                    path.clone(),
                    GroupAssignment {
                        group_id: group.id,
                        rank,
                        is_best: *path == group.best_path,
                        composite_score,
                    },
                );
            }
            grouped_images += group.member_paths.len();
            kept_groups.push(group);
        }

        self.groups = kept_groups;
        self.grouped_images = grouped_images;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn epsilon_eq(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn group_id_and_rect_helpers_work() {
        assert_eq!(GroupId(3).to_string(), "G3");
        let rect = NormalizedRect::from_center_size(0.5, 0.5, 0.2, 0.4);
        assert!(rect.contains_point(0.5, 0.5));
        assert!(!rect.contains_point(0.1, 0.1));
        assert!((rect.width() - 0.2).abs() < 1e-5);
        assert!((rect.height() - 0.4).abs() < 1e-5);
        assert_eq!(SimilaritySensitivity::Strict.threshold(), 0.94);
        assert_eq!(SimilaritySensitivity::Balanced.threshold(), 0.90);
        assert_eq!(SimilaritySensitivity::Loose.threshold(), 0.85);
        assert_eq!(SimilaritySensitivity::Custom(0.50).threshold(), 0.70);
    }

    #[test]
    fn group_id_display_and_ordering() {
        assert_eq!(GroupId(0).to_string(), "G0");
        assert_eq!(GroupId(42).to_string(), "G42");
        assert!(GroupId(1) < GroupId(2));
        assert!(GroupId(2) > GroupId(1));
        assert_eq!(GroupId(7), GroupId(7));
    }

    #[test]
    fn normalized_rect_new_clamps_and_sorts_corners() {
        // Inverted corners are swapped; out-of-range coords clamp to 0..=1.
        let rect = NormalizedRect::new(1.5, 0.9, -0.25, 0.1);
        assert!(epsilon_eq(rect.x0, 0.0));
        assert!(epsilon_eq(rect.y0, 0.1));
        assert!(epsilon_eq(rect.x1, 1.0));
        assert!(epsilon_eq(rect.y1, 0.9));
        assert!(epsilon_eq(rect.width(), 1.0));
        assert!(epsilon_eq(rect.height(), 0.8));
        assert!(epsilon_eq(rect.area(), 0.8));

        let degenerate = NormalizedRect::new(0.5, 0.5, 0.5, 0.5);
        assert!(epsilon_eq(degenerate.width(), 0.0));
        assert!(epsilon_eq(degenerate.height(), 0.0));
        assert!(epsilon_eq(degenerate.area(), 0.0));
        assert!(degenerate.contains_point(0.5, 0.5));
    }

    #[test]
    fn normalized_rect_from_center_size_clamps_at_edges_and_min_size() {
        // Center near the corner: rect is clamped inside the unit square.
        let corner = NormalizedRect::from_center_size(0.0, 1.0, 0.4, 0.4);
        assert!(corner.x0 >= 0.0 && corner.y0 >= 0.0);
        assert!(corner.x1 <= 1.0 && corner.y1 <= 1.0);
        assert!(corner.contains_point(0.0, 1.0));

        // Negative sizes are treated as their absolute value.
        let neg = NormalizedRect::from_center_size(0.5, 0.5, -0.2, -0.4);
        let pos = NormalizedRect::from_center_size(0.5, 0.5, 0.2, 0.4);
        assert_eq!(neg, pos);

        // Zero size clamps to the 0.01 minimum width/height (0.005 half-size).
        let tiny = NormalizedRect::from_center_size(0.5, 0.5, 0.0, 0.0);
        assert!(epsilon_eq(tiny.width(), 0.01));
        assert!(epsilon_eq(tiny.height(), 0.01));

        // Oversized sizes clamp to at most the full frame.
        let huge = NormalizedRect::from_center_size(0.5, 0.5, 10.0, 10.0);
        assert!(huge.width() <= 1.0 && huge.height() <= 1.0);
        assert!(epsilon_eq(huge.area(), 1.0));
    }

    #[test]
    fn normalized_rect_contains_point_is_inclusive_on_all_edges() {
        let rect = NormalizedRect::new(0.25, 0.25, 0.75, 0.75);
        for (x, y) in [(0.25, 0.25), (0.75, 0.75), (0.25, 0.75), (0.75, 0.25), (0.5, 0.25)] {
            assert!(rect.contains_point(x, y), "({x}, {y}) must be inside");
        }
        for (x, y) in [(0.249, 0.5), (0.751, 0.5), (0.5, 0.249), (0.5, 0.751)] {
            assert!(!rect.contains_point(x, y), "({x}, {y}) must be outside");
        }
    }

    #[test]
    fn similarity_sensitivity_threshold_clamps_and_labels() {
        assert_eq!(SimilaritySensitivity::Custom(1.5).threshold(), 0.99);
        assert_eq!(SimilaritySensitivity::Custom(0.92).threshold(), 0.92);
        assert_eq!(SimilaritySensitivity::default(), SimilaritySensitivity::Balanced);
        assert_eq!(SimilaritySensitivity::Strict.label(), "Strict (0.94)");
        assert_eq!(SimilaritySensitivity::Balanced.label(), "Balanced (0.90)");
        assert_eq!(SimilaritySensitivity::Loose.label(), "Loose (0.85)");
        assert_eq!(SimilaritySensitivity::Custom(0.9).label(), "Custom");
    }

    #[test]
    fn grouping_options_and_mode_defaults() {
        let opts = GroupingOptions::default();
        assert_eq!(opts.mode, GroupingMode::BurstAndVisualSimilarity);
        assert_eq!(opts.burst_gap_ms, 4000);
        assert_eq!(opts.sensitivity, SimilaritySensitivity::Balanced);
        assert_eq!(GroupingMode::default(), GroupingMode::BurstAndVisualSimilarity);
        assert_eq!(
            GroupingMode::BurstTimeGapOnly.label(),
            "Burst Time Gap Only"
        );
        assert_eq!(
            GroupingMode::BurstAndVisualSimilarity.label(),
            "Burst + Visual Similarity"
        );
    }

    #[test]
    fn subject_and_sharpness_labels_cover_all_variants() {
        assert_eq!(SubjectClass::Person.label(), "Person");
        assert_eq!(SubjectClass::Bird.label(), "Bird");
        assert_eq!(SubjectClass::Cat.label(), "Cat");
        assert_eq!(SubjectClass::Dog.label(), "Dog");
        assert_eq!(SubjectClass::Horse.label(), "Horse");
        assert_eq!(SubjectClass::Wildlife.label(), "Wildlife");
        assert_eq!(SubjectClass::Insect.label(), "Insect");
        assert_eq!(SubjectClass::Object.label(), "Subject");

        assert_eq!(EyeHeadKind::Eye.label(), "Eye");
        assert_eq!(EyeHeadKind::Head.label(), "Head");
        assert_eq!(EyeHeadKind::BeakFace.label(), "Face/Beak");

        assert_eq!(SharpnessPriority::EyeHead.label(), "Eye/Head ROI");
        assert_eq!(SharpnessPriority::SubjectAndAf.label(), "Subject + AF");
        assert_eq!(SharpnessPriority::AfPointOnly.label(), "AF Focus Point");
        assert_eq!(SharpnessPriority::GlobalOnly.label(), "Global Frame");
    }

    fn member_score(path: &str, composite_score: f32) -> GroupMemberScore {
        GroupMemberScore {
            path: PathBuf::from(path),
            file_name: path.rsplit('/').next().unwrap_or(path).to_string(),
            rank: 99,
            breakdown: SharpnessBreakdown {
                eye_head_sharpness: None,
                subject_sharpness: None,
                af_point_sharpness: None,
                global_sharpness: composite_score,
                highlight_clip_pct: 0.0,
                af_inside_subject: false,
                priority: SharpnessPriority::GlobalOnly,
                composite_score,
            },
            subjects: Vec::new(),
            eye_heads: Vec::new(),
        }
    }

    fn test_group(
        id: u32,
        members: &[&str],
        best: &str,
        scores: &[(&str, f32)],
    ) -> DuplicateGroup {
        DuplicateGroup {
            id: GroupId(id),
            member_paths: members.iter().map(PathBuf::from).collect(),
            best_path: PathBuf::from(best),
            scores: scores.iter().map(|(p, s)| member_score(p, *s)).collect(),
        }
    }

    #[test]
    fn retain_existing_paths_drops_missing_and_shrunk_groups_and_reassigns_best() {
        let a = "D:/burst/a.arw";
        let b = "D:/burst/b.arw";
        let c = "D:/burst/c.arw";
        let d = "D:/burst/d.arw";
        let mut result = GroupingResult {
            groups: vec![
                test_group(1, &[a, b, c], a, &[(a, 90.0), (b, 80.0), (c, 70.0)]),
                test_group(2, &[d, "D:/burst/gone.arw"], d, &[(d, 50.0)]),
            ],
            assignments: HashMap::new(),
            total_analyzed: 5,
            grouped_images: 5,
            cancelled: false,
        };
        // Best `a` is gone; group 2 shrinks below 2 members and must be dropped.
        let valid: HashSet<PathBuf> = [b, c, d].iter().map(PathBuf::from).collect();
        result.retain_existing_paths(&valid);

        assert_eq!(result.groups.len(), 1);
        let group = &result.groups[0];
        assert_eq!(group.id, GroupId(1));
        assert_eq!(group.member_paths, vec![PathBuf::from(b), PathBuf::from(c)]);
        // Best falls back to the first surviving member.
        assert_eq!(group.best_path, PathBuf::from(b));
        // Ranks reassigned 1-based in surviving order for scores and assignments.
        assert_eq!(group.scores.len(), 2);
        assert_eq!(group.scores[0].rank, 1);
        assert_eq!(group.scores[1].rank, 2);
        assert_eq!(result.grouped_images, 2);
        assert_eq!(result.assignments.len(), 2);

        let assignment_b = result.assignments[&PathBuf::from(b)];
        assert_eq!(assignment_b.group_id, GroupId(1));
        assert_eq!(assignment_b.rank, 1);
        assert!(assignment_b.is_best);
        assert!(epsilon_eq(assignment_b.composite_score, 80.0));

        let assignment_c = result.assignments[&PathBuf::from(c)];
        assert_eq!(assignment_c.rank, 2);
        assert!(!assignment_c.is_best);
        assert!(epsilon_eq(assignment_c.composite_score, 70.0));

        assert!(!result.assignments.contains_key(&PathBuf::from(a)));
        assert!(!result.assignments.contains_key(&PathBuf::from(d)));
    }

    #[test]
    fn retain_existing_paths_keeps_valid_best_and_zeroes_missing_score() {
        let a = "D:/burst/a.arw";
        let b = "D:/burst/b.arw";
        let c = "D:/burst/c.arw";
        // Scores list intentionally omits `c`: its assignment score must be 0.0.
        let mut result = GroupingResult {
            groups: vec![test_group(3, &[a, b, c], b, &[(a, 10.0), (b, 20.0)])],
            assignments: HashMap::new(),
            total_analyzed: 3,
            grouped_images: 3,
            cancelled: false,
        };
        let valid: HashSet<PathBuf> = [a, b, c].iter().map(PathBuf::from).collect();
        result.retain_existing_paths(&valid);

        assert_eq!(result.groups.len(), 1);
        assert_eq!(result.groups[0].best_path, PathBuf::from(b));
        assert!(result.assignments[&PathBuf::from(b)].is_best);
        assert!(!result.assignments[&PathBuf::from(a)].is_best);
        assert!(epsilon_eq(
            result.assignments[&PathBuf::from(c)].composite_score,
            0.0
        ));
        assert_eq!(result.grouped_images, 3);
    }

    #[test]
    fn retain_existing_paths_with_empty_valid_set_clears_everything() {
        let mut result = GroupingResult {
            groups: vec![test_group(
                1,
                &["D:/burst/a.arw", "D:/burst/b.arw"],
                "D:/burst/a.arw",
                &[("D:/burst/a.arw", 1.0), ("D:/burst/b.arw", 2.0)],
            )],
            assignments: HashMap::new(),
            total_analyzed: 2,
            grouped_images: 2,
            cancelled: false,
        };
        result.retain_existing_paths(&HashSet::new());
        assert!(result.groups.is_empty());
        assert!(result.assignments.is_empty());
        assert_eq!(result.grouped_images, 0);
    }
}
