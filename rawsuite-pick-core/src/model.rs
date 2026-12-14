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
}
