//! Domain models for image items, culling decisions, filters, sorting, and memory metrics.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

/// Culling decision attached to an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum CullFlag {
    /// Kept / Picked image (shortcut `P`).
    Picked,
    /// Not yet decided (shortcut `U`).
    #[default]
    Unmarked,
    /// Marked for rejection / trash (shortcut `X`).
    Rejected,
}

impl CullFlag {
    pub fn label(self) -> &'static str {
        match self {
            Self::Picked => "Picked",
            Self::Unmarked => "Unmarked",
            Self::Rejected => "Rejected",
        }
    }
}

/// Active workspace layout mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ViewMode {
    /// Single large image loupe with bottom filmstrip.
    #[default]
    Loupe,
    /// Multi-column contact sheet grid.
    Grid,
    /// Side-by-side synchronized A/B compare view.
    Compare,
    /// Multi-image synchronized compare view (up to 5 images).
    #[serde(alias = "SplitCompare")]
    MultiCompare,
}

/// Filter applied to the visible image list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FilterMode {
    #[default]
    All,
    Picked,
    Unmarked,
    Rejected,
    MinStars(u8),
    Grouped,
    BestPerGroup,
}

impl FilterMode {
    pub fn matches(self, flag: CullFlag, rating: u8) -> bool {
        match self {
            Self::All => true,
            Self::Picked => flag == CullFlag::Picked,
            Self::Unmarked => flag == CullFlag::Unmarked,
            Self::Rejected => flag == CullFlag::Rejected,
            Self::MinStars(min) => rating >= min,
            Self::Grouped | Self::BestPerGroup => true,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Picked => "Flagged / Picks",
            Self::Unmarked => "Unmarked",
            Self::Rejected => "Rejected",
            Self::MinStars(1) => "1+ Stars",
            Self::MinStars(2) => "2+ Stars",
            Self::MinStars(3) => "3+ Stars",
            Self::MinStars(4) => "4+ Stars",
            Self::MinStars(5) => "5 Stars",
            Self::MinStars(_) => "Rated",
            Self::Grouped => "Grouped",
            Self::BestPerGroup => "Best per Group",
        }
    }
}

/// Sort order for the image collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SortMode {
    #[default]
    FileName,
    CaptureTime,
    FileSizeDesc,
    RatingDesc,
    FlagStatus,
}

impl SortMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::FileName => "Name",
            Self::CaptureTime => "Capture Time",
            Self::FileSizeDesc => "Size (Largest)",
            Self::RatingDesc => "Rating (High -> Low)",
            Self::FlagStatus => "Flag Status",
        }
    }
}

/// Decoded resolution tier for an image asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DecodeTier {
    /// Fast 320px filmstrip/grid thumbnail.
    Thumbnail,
    /// Screen-optimized fast preview (up to ~3200px long edge).
    Preview,
    /// Full native resolution up to GPU texture limit.
    FullRes,
    /// Full RAW sensor demosaicing via `rawler`.
    FullRaw,
}

impl DecodeTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Thumbnail => "Thumb",
            Self::Preview => "Fast Preview",
            Self::FullRes => "Full Res (1:1)",
            Self::FullRaw => "Full RAW Demosaic",
        }
    }
}

/// EXIF orientation values `1..=8`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Orientation {
    #[default]
    Normal,
    FlipHorizontal,
    Rotate180,
    FlipVertical,
    Transpose,
    Rotate90,
    Transverse,
    Rotate270,
}

impl Orientation {
    pub fn from_u16(value: u16) -> Self {
        match value {
            2 => Self::FlipHorizontal,
            3 => Self::Rotate180,
            4 => Self::FlipVertical,
            5 => Self::Transpose,
            6 => Self::Rotate90,
            7 => Self::Transverse,
            8 => Self::Rotate270,
            _ => Self::Normal,
        }
    }
}

/// Normalized AF / focus point in orientation-corrected image coordinates (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FocusPoint {
    pub norm_x: f32,
    pub norm_y: f32,
    pub box_w: Option<f32>,
    pub box_h: Option<f32>,
}

/// Lightweight EXIF & file metadata extracted during scan or preview decode.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExifSummary {
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub lens_model: Option<String>,
    pub focal_length_mm: Option<f32>,
    pub aperture_f: Option<f32>,
    pub shutter_speed: Option<String>,
    pub iso: Option<u32>,
    pub capture_time: Option<String>,
    #[serde(default)]
    pub capture_subsec_ms: Option<u16>,
    pub orientation_tag: u16,
    pub raw_dimensions: Option<(u32, u32)>,
    #[serde(default)]
    pub focus_point: Option<FocusPoint>,
    #[serde(default)]
    pub exif_fields: Vec<(String, String)>,
}

/// Precomputed RGB + Luminance histogram and sharpness/clipping diagnostics.
#[derive(Debug, Clone)]
pub struct ImageStats {
    pub r: [u32; 256],
    pub g: [u32; 256],
    pub b: [u32; 256],
    pub luma: [u32; 256],
    pub max_bin: u32,
    /// Normalized sharpness indicator (0.0..=100.0) derived from Laplacian gradient energy.
    pub sharpness_score: f32,
    /// Percentage of pixels near pure white (>= 253).
    pub highlight_clip_pct: f32,
    /// Percentage of pixels near pure black (<= 2).
    pub shadow_clip_pct: f32,
}

/// Decoded RGBA8 pixel frame ready for GPU texture upload.
#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    /// Original unresized source pixel dimensions (if known).
    pub source_width: u32,
    pub source_height: u32,
    pub tier: DecodeTier,
    /// Packed RGBA8 sRGB pixels (`width * height * 4` bytes).
    pub rgba: Arc<Vec<u8>>,
    pub decode_ms: f32,
    pub source_kind: String,
    pub stats: Option<ImageStats>,
    pub exif: Option<ExifSummary>,
}

impl DecodedFrame {
    pub fn byte_size(&self) -> usize {
        self.rgba.len()
    }
}

/// Compact per-image index entry (~320 bytes; 25,000 items consume <10 MB RAM).
#[derive(Debug, Clone)]
pub struct ImageEntry {
    pub id: u64,
    pub path: PathBuf,
    pub file_name: String,
    pub extension_lower: String,
    pub is_raw: bool,
    pub is_video: bool,
    pub file_size: u64,
    pub modified_epoch_secs: u64,
    pub exif: ExifSummary,
    pub exif_loaded: bool,
    pub flag: CullFlag,
    /// Star rating `0..=5`.
    pub rating: u8,
}

impl ImageEntry {
    pub fn modified_secs(meta: &std::fs::Metadata) -> u64 {
        meta.modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    /// Cache key incorporating path, size, and modified timestamp.
    pub fn fingerprint(&self) -> String {
        let mut hasher = blake3::Hasher::new();
        hasher.update(self.path.to_string_lossy().as_bytes());
        hasher.update(&self.file_size.to_le_bytes());
        hasher.update(&self.modified_epoch_secs.to_le_bytes());
        hasher.finalize().to_hex().to_string()
    }
}

/// Target group for Recycle Bin batch trash operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrashBatchKind {
    Rejected,
    PickedFlagged,
    Unmarked,
    CurrentOnly,
    Duplicates,
    LowRated(u8),
}

impl TrashBatchKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Rejected => "Move Rejected Images to Trash",
            Self::PickedFlagged => "Move Flagged (Picked) Images to Trash",
            Self::Unmarked => "Move Unmarked Images to Trash",
            Self::CurrentOnly => "Move Current Image to Trash",
            Self::Duplicates => "Move Exact Duplicates to Trash",
            Self::LowRated(_) => "Move Low-Rated Images to Trash",
        }
    }
}

/// Recorded history entry whenever files are moved to the OS Recycle Bin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrashLogEntry {
    pub timestamp_utc_secs: u64,
    pub reason: String,
    pub moved_count: usize,
    pub failed_count: usize,
    pub sample_names: Vec<String>,
}

/// Live RAM & VRAM budget telemetry shown in the workspace.
#[derive(Debug, Clone, Copy, Default)]
pub struct MemoryBudgetStats {
    pub thumb_ram_bytes: usize,
    pub thumb_ram_cap_bytes: usize,
    pub main_ram_bytes: usize,
    pub main_ram_cap_bytes: usize,
    pub vram_main_bytes: usize,
    pub vram_main_cap_bytes: usize,
    pub ui_thumb_tex_count: usize,
    pub ui_thumb_tex_cap: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entry(path: &str, file_size: u64, modified_epoch_secs: u64) -> ImageEntry {
        ImageEntry {
            id: 1,
            path: PathBuf::from(path),
            file_name: "sample.arw".to_string(),
            extension_lower: "arw".to_string(),
            is_raw: true,
            is_video: false,
            file_size,
            modified_epoch_secs,
            exif: ExifSummary::default(),
            exif_loaded: false,
            flag: CullFlag::Unmarked,
            rating: 0,
        }
    }

    #[test]
    fn filter_mode_matches_flags_and_star_thresholds() {
        assert!(FilterMode::All.matches(CullFlag::Rejected, 0));
        assert!(FilterMode::Picked.matches(CullFlag::Picked, 0));
        assert!(!FilterMode::Picked.matches(CullFlag::Unmarked, 5));
        assert!(FilterMode::Unmarked.matches(CullFlag::Unmarked, 2));
        assert!(FilterMode::Rejected.matches(CullFlag::Rejected, 1));
        assert!(FilterMode::MinStars(3).matches(CullFlag::Rejected, 3));
        assert!(FilterMode::MinStars(3).matches(CullFlag::Picked, 5));
        assert!(!FilterMode::MinStars(3).matches(CullFlag::Picked, 2));
    }

    #[test]
    fn image_entry_fingerprint_changes_on_metadata_or_path_change() {
        let base = sample_entry("D:/photos/IMG_0001.ARW", 1024, 1_700_000_000);
        let same = sample_entry("D:/photos/IMG_0001.ARW", 1024, 1_700_000_000);
        let diff_size = sample_entry("D:/photos/IMG_0001.ARW", 2048, 1_700_000_000);
        let diff_mtime = sample_entry("D:/photos/IMG_0001.ARW", 1024, 1_700_000_001);
        let diff_path = sample_entry("D:/photos/IMG_0002.ARW", 1024, 1_700_000_000);

        assert_eq!(base.fingerprint(), same.fingerprint());
        assert_ne!(base.fingerprint(), diff_size.fingerprint());
        assert_ne!(base.fingerprint(), diff_mtime.fingerprint());
        assert_ne!(base.fingerprint(), diff_path.fingerprint());
    }

    #[test]
    fn labels_and_titles_are_non_empty() {
        assert_eq!(CullFlag::Picked.label(), "Picked");
        assert_eq!(CullFlag::Unmarked.label(), "Unmarked");
        assert_eq!(CullFlag::Rejected.label(), "Rejected");
        assert_eq!(FilterMode::MinStars(5).label(), "5 Stars");
        assert_eq!(FilterMode::MinStars(9).label(), "Rated");
        assert_eq!(SortMode::FileName.label(), "Name");
        assert!(!TrashBatchKind::Duplicates.title().is_empty());
    }

    #[test]
    fn labels_cover_every_variant() {
        assert_eq!(FilterMode::All.label(), "All");
        assert_eq!(FilterMode::Picked.label(), "Flagged / Picks");
        assert_eq!(FilterMode::Unmarked.label(), "Unmarked");
        assert_eq!(FilterMode::Rejected.label(), "Rejected");
        for min in 1..=4 {
            assert_eq!(FilterMode::MinStars(min).label(), format!("{min}+ Stars"));
        }
        assert_eq!(FilterMode::MinStars(0).label(), "Rated");
        assert_eq!(FilterMode::Grouped.label(), "Grouped");
        assert_eq!(FilterMode::BestPerGroup.label(), "Best per Group");

        assert_eq!(SortMode::CaptureTime.label(), "Capture Time");
        assert_eq!(SortMode::FileSizeDesc.label(), "Size (Largest)");
        assert_eq!(SortMode::RatingDesc.label(), "Rating (High -> Low)");
        assert_eq!(SortMode::FlagStatus.label(), "Flag Status");

        assert_eq!(DecodeTier::Thumbnail.label(), "Thumb");
        assert_eq!(DecodeTier::Preview.label(), "Fast Preview");
        assert_eq!(DecodeTier::FullRes.label(), "Full Res (1:1)");
        assert_eq!(DecodeTier::FullRaw.label(), "Full RAW Demosaic");

        assert_eq!(
            TrashBatchKind::Rejected.title(),
            "Move Rejected Images to Trash"
        );
        assert_eq!(
            TrashBatchKind::PickedFlagged.title(),
            "Move Flagged (Picked) Images to Trash"
        );
        assert_eq!(
            TrashBatchKind::Unmarked.title(),
            "Move Unmarked Images to Trash"
        );
        assert_eq!(
            TrashBatchKind::CurrentOnly.title(),
            "Move Current Image to Trash"
        );
        assert_eq!(TrashBatchKind::LowRated(2).title(), "Move Low-Rated Images to Trash");
    }

    #[test]
    fn filter_mode_group_modes_match_everything_and_min_stars_zero_is_permissive() {
        for flag in [CullFlag::Picked, CullFlag::Unmarked, CullFlag::Rejected] {
            assert!(FilterMode::Grouped.matches(flag, 0));
            assert!(FilterMode::BestPerGroup.matches(flag, 0));
            assert!(FilterMode::MinStars(0).matches(flag, 0));
        }
        assert!(FilterMode::MinStars(1).matches(CullFlag::Unmarked, 1));
        assert!(!FilterMode::MinStars(1).matches(CullFlag::Unmarked, 0));
        assert!(!FilterMode::Picked.matches(CullFlag::Rejected, 5));
        assert!(!FilterMode::Rejected.matches(CullFlag::Picked, 5));
        assert!(!FilterMode::Unmarked.matches(CullFlag::Rejected, 5));
    }

    #[test]
    fn orientation_from_u16_covers_all_tags_and_defaults_unknown_to_normal() {
        assert_eq!(Orientation::from_u16(1), Orientation::Normal);
        assert_eq!(Orientation::from_u16(2), Orientation::FlipHorizontal);
        assert_eq!(Orientation::from_u16(3), Orientation::Rotate180);
        assert_eq!(Orientation::from_u16(4), Orientation::FlipVertical);
        assert_eq!(Orientation::from_u16(5), Orientation::Transpose);
        assert_eq!(Orientation::from_u16(6), Orientation::Rotate90);
        assert_eq!(Orientation::from_u16(7), Orientation::Transverse);
        assert_eq!(Orientation::from_u16(8), Orientation::Rotate270);
        for invalid in [0u16, 9, 255, u16::MAX] {
            assert_eq!(Orientation::from_u16(invalid), Orientation::Normal);
        }
        assert_eq!(Orientation::default(), Orientation::Normal);
    }

    #[test]
    fn decode_tier_ordering_is_thumbnail_preview_fullres_fullraw() {
        assert!(DecodeTier::Thumbnail < DecodeTier::Preview);
        assert!(DecodeTier::Preview < DecodeTier::FullRes);
        assert!(DecodeTier::FullRes < DecodeTier::FullRaw);
        let mut tiers = [
            DecodeTier::FullRaw,
            DecodeTier::Thumbnail,
            DecodeTier::FullRes,
            DecodeTier::Preview,
        ];
        tiers.sort();
        assert_eq!(
            tiers,
            [
                DecodeTier::Thumbnail,
                DecodeTier::Preview,
                DecodeTier::FullRes,
                DecodeTier::FullRaw
            ]
        );
    }

    #[test]
    fn enum_serde_roundtrips_and_view_mode_legacy_alias() {
        for flag in [CullFlag::Picked, CullFlag::Unmarked, CullFlag::Rejected] {
            let json = serde_json::to_string(&flag).unwrap();
            assert_eq!(serde_json::from_str::<CullFlag>(&json).unwrap(), flag);
        }
        assert_eq!(CullFlag::default(), CullFlag::Unmarked);

        for mode in [
            ViewMode::Loupe,
            ViewMode::Grid,
            ViewMode::Compare,
            ViewMode::MultiCompare,
        ] {
            let json = serde_json::to_string(&mode).unwrap();
            assert_eq!(serde_json::from_str::<ViewMode>(&json).unwrap(), mode);
        }
        // Legacy serialized name must keep deserializing as MultiCompare.
        assert_eq!(
            serde_json::from_str::<ViewMode>(r#""SplitCompare""#).unwrap(),
            ViewMode::MultiCompare
        );
        assert_eq!(ViewMode::default(), ViewMode::Loupe);

        for filter in [
            FilterMode::All,
            FilterMode::MinStars(3),
            FilterMode::MinStars(0),
            FilterMode::BestPerGroup,
        ] {
            let json = serde_json::to_string(&filter).unwrap();
            assert_eq!(serde_json::from_str::<FilterMode>(&json).unwrap(), filter);
        }
        assert_eq!(FilterMode::default(), FilterMode::All);

        for sort in [
            SortMode::FileName,
            SortMode::CaptureTime,
            SortMode::FileSizeDesc,
            SortMode::RatingDesc,
            SortMode::FlagStatus,
        ] {
            let json = serde_json::to_string(&sort).unwrap();
            assert_eq!(serde_json::from_str::<SortMode>(&json).unwrap(), sort);
        }
        assert_eq!(SortMode::default(), SortMode::FileName);
    }

    #[test]
    fn exif_summary_legacy_json_without_newer_fields_deserializes_with_defaults() {
        // JSON persisted before capture_subsec_ms / focus_point / exif_fields existed.
        let legacy = r#"{
            "camera_make": "SONY",
            "camera_model": "ILCE-7RM5",
            "lens_model": null,
            "focal_length_mm": 85.0,
            "aperture_f": 1.4,
            "shutter_speed": "1/250s",
            "iso": 400,
            "capture_time": "2026-10-17 08:54:14",
            "orientation_tag": 6,
            "raw_dimensions": [9504, 6336]
        }"#;
        let parsed: ExifSummary = serde_json::from_str(legacy).expect("legacy exif parse");
        assert_eq!(parsed.camera_make.as_deref(), Some("SONY"));
        assert_eq!(parsed.orientation_tag, 6);
        assert_eq!(parsed.capture_subsec_ms, None);
        assert_eq!(parsed.focus_point, None);
        assert!(parsed.exif_fields.is_empty());

        let full = ExifSummary {
            capture_subsec_ms: Some(250),
            focus_point: Some(FocusPoint {
                norm_x: 0.5,
                norm_y: 0.25,
                box_w: Some(0.1),
                box_h: None,
            }),
            exif_fields: vec![("ISO".to_string(), "400".to_string())],
            ..ExifSummary::default()
        };
        let json = serde_json::to_string(&full).unwrap();
        let back: ExifSummary = serde_json::from_str(&json).unwrap();
        assert_eq!(back.capture_subsec_ms, Some(250));
        assert_eq!(back.focus_point, full.focus_point);
        assert_eq!(back.exif_fields, full.exif_fields);
    }

    #[test]
    fn fingerprint_ignores_flag_rating_and_id() {
        let base = sample_entry("D:/photos/IMG_0001.ARW", 1024, 1_700_000_000);
        let mut decorated = base.clone();
        decorated.id = 99;
        decorated.flag = CullFlag::Picked;
        decorated.rating = 5;
        decorated.exif_loaded = true;
        assert_eq!(base.fingerprint(), decorated.fingerprint());
        // blake3 hex digest is exactly 64 lowercase hex chars.
        let fp = base.fingerprint();
        assert_eq!(fp.len(), 64);
        assert!(fp.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    #[test]
    fn decoded_frame_byte_size_matches_rgba_len() {
        let frame = DecodedFrame {
            path: PathBuf::from("x.jpg"),
            width: 2,
            height: 2,
            source_width: 2,
            source_height: 2,
            tier: DecodeTier::Thumbnail,
            rgba: Arc::new(vec![0u8; 16]),
            decode_ms: 0.0,
            source_kind: String::new(),
            stats: None,
            exif: None,
        };
        assert_eq!(frame.byte_size(), 16);
    }

    #[test]
    fn modified_secs_reads_real_file_mtime() {
        let path = std::env::temp_dir().join(format!(
            "rawsuite_pick_model_mtime_{}_{}.tmp",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::write(&path, b"x").unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        let secs = ImageEntry::modified_secs(&meta);
        assert!(secs > 0, "fresh file mtime must be post-epoch");
        let expected = meta
            .modified()
            .unwrap()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(secs, expected);
        let _ = std::fs::remove_file(&path);
    }
}
