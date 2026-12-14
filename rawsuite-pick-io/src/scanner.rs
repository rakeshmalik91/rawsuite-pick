//! Parallel folder scanning and bounded-header EXIF indexing.

use crate::raw_preview::{format_shutter, read_raw_exif_summary};
use exif::{In, Reader, Tag, Value};
use rawsuite_pick_core::model::{ExifSummary, ImageEntry, SortMode};
use rayon::prelude::*;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

const STANDARD_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "tif", "tiff", "bmp", "gif", "ico", "heic", "heif",
];
const RAW_EXTENSIONS: &[&str] = &[
    "arw", "cr2", "cr3", "crw", "nef", "nrw", "raf", "orf", "ori", "rw2", "dng", "pef", "srw",
    "erf", "rwl", "3fr", "fff", "iiq", "kdc", "mef", "mos", "mrw", "x3f",
];
const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mov", "m4v", "avi", "mkv", "webm", "mts", "m2ts", "mpg", "mpeg", "3gp", "wmv", "flv",
    "vob", "ogv",
];

pub fn is_raw_extension(ext_lower: &str) -> bool {
    RAW_EXTENSIONS.contains(&ext_lower)
}

pub fn is_supported_extension(ext_lower: &str) -> bool {
    STANDARD_EXTENSIONS.contains(&ext_lower)
        || RAW_EXTENSIONS.contains(&ext_lower)
        || VIDEO_EXTENSIONS.contains(&ext_lower)
}

pub fn is_video_extension(ext_lower: &str) -> bool {
    VIDEO_EXTENSIONS.contains(&ext_lower)
}

/// Walks a folder rapidly to list supported files without blocking on per-file EXIF parsing.
/// Suitable for opening 5,000+ RAW folders in tens of milliseconds.
pub fn scan_folder_fast(folder: &Path, recursive: bool) -> Vec<ImageEntry> {
    let walker = if recursive {
        WalkDir::new(folder).follow_links(false)
    } else {
        WalkDir::new(folder).max_depth(1).follow_links(false)
    };

    let candidates: Vec<PathBuf> = walker
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            let p = e.path();
            let ext = p.extension()?.to_str()?.to_ascii_lowercase();
            if is_supported_extension(&ext) {
                Some(p.to_path_buf())
            } else {
                None
            }
        })
        .collect();

    let mut entries: Vec<ImageEntry> = candidates
        .into_par_iter()
        .enumerate()
        .filter_map(|(idx, path)| build_entry_fast(idx as u64 + 1, path))
        .collect();

    sort_entries(&mut entries, SortMode::FileName);
    for (i, entry) in entries.iter_mut().enumerate() {
        entry.id = (i + 1) as u64;
    }
    entries
}

/// Scans a folder for supported standard & RAW image files and extracts metadata in parallel.
pub fn scan_folder(folder: &Path, recursive: bool) -> Vec<ImageEntry> {
    let mut entries = scan_folder_fast(folder, recursive);
    entries.par_iter_mut().for_each(|entry| {
        entry.exif = extract_exif_summary(&entry.path, entry.is_raw);
        entry.exif_loaded = true;
    });
    entries
}

/// Extracts EXIF metadata for a single file using bounded header reads.
pub fn extract_exif_summary(path: &Path, is_raw: bool) -> ExifSummary {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| is_video_extension(&ext.to_ascii_lowercase()))
    {
        return ExifSummary::default();
    }
    if is_raw {
        read_raw_exif_summary(path)
    } else {
        read_standard_exif_summary(path)
    }
}

fn build_entry_fast(id: u64, path: PathBuf) -> Option<ImageEntry> {
    let meta = std::fs::metadata(&path).ok()?;
    let file_size = meta.len();
    let modified_epoch_secs = ImageEntry::modified_secs(&meta);
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let extension_lower = path
        .extension()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let is_raw = is_raw_extension(&extension_lower);
    let is_video = is_video_extension(&extension_lower);

    Some(ImageEntry {
        id,
        path,
        file_name,
        extension_lower,
        is_raw,
        is_video,
        file_size,
        modified_epoch_secs,
        exif: ExifSummary::default(),
        exif_loaded: false,
        flag: rawsuite_pick_core::model::CullFlag::Unmarked,
        rating: 0,
    })
}

fn read_standard_exif_summary(path: &Path) -> ExifSummary {
    let mut summary = ExifSummary::default();
    if let Ok(file) = File::open(path) {
        let mut reader = BufReader::new(file.take(256 * 1024));
        if let Ok(exif) = Reader::new().read_from_container(&mut reader) {
            populate_summary_from_kamadak(&exif, &mut summary);
        }
    }
    summary
}

pub fn populate_summary_from_kamadak(exif: &exif::Exif, summary: &mut ExifSummary) {
    if let Some(f) = exif.get_field(Tag::Make, In::PRIMARY) {
        summary.camera_make = Some(clean_exif_string(&f.display_value().to_string()));
    }
    if let Some(f) = exif.get_field(Tag::Model, In::PRIMARY) {
        summary.camera_model = Some(clean_exif_string(&f.display_value().to_string()));
    }
    if let Some(f) = exif.get_field(Tag::LensModel, In::PRIMARY) {
        summary.lens_model = Some(clean_exif_string(&f.display_value().to_string()));
    }
    if let Some(f) = exif.get_field(Tag::Orientation, In::PRIMARY)
        && let Some(val) = f.value.get_uint(0) {
            summary.orientation_tag = val as u16;
        }
    if let Some(f) = exif.get_field(Tag::PhotographicSensitivity, In::PRIMARY)
        && let Some(val) = f.value.get_uint(0) {
            summary.iso = Some(val);
        }
    if let Some(f) = exif.get_field(Tag::FNumber, In::PRIMARY)
        && let Value::Rational(ref r) = f.value
            && let Some(first) = r.first()
                && first.denom != 0 {
                    summary.aperture_f = Some(first.num as f32 / first.denom as f32);
                }
    if let Some(f) = exif.get_field(Tag::FocalLength, In::PRIMARY)
        && let Value::Rational(ref r) = f.value
            && let Some(first) = r.first()
                && first.denom != 0 {
                    summary.focal_length_mm = Some(first.num as f32 / first.denom as f32);
                }
    if let Some(f) = exif.get_field(Tag::ExposureTime, In::PRIMARY)
        && let Value::Rational(ref r) = f.value
            && let Some(first) = r.first() {
                summary.shutter_speed = Some(format_shutter(first.num, first.denom));
            }
    if let Some(f) = exif
        .get_field(Tag::DateTimeOriginal, In::PRIMARY)
        .or_else(|| exif.get_field(Tag::DateTime, In::PRIMARY))
    {
        summary.capture_time = Some(clean_exif_string(&f.display_value().to_string()));
    }
    if let Some(f) = exif
        .get_field(Tag::SubSecTimeOriginal, In::PRIMARY)
        .or_else(|| exif.get_field(Tag::SubSecTimeDigitized, In::PRIMARY))
        .or_else(|| exif.get_field(Tag::SubSecTime, In::PRIMARY))
    {
        summary.capture_subsec_ms = parse_subsec_ms(&clean_exif_string(&f.display_value().to_string()));
    }
    summary.focus_point = crate::focus_point::extract_focus_point(exif, summary.orientation_tag);

    for f in exif.fields() {
        if f.ifd_num != In::PRIMARY {
            continue;
        }
        let tag_name = f.tag.to_string();
        if tag_name == "MakerNote" {
            continue;
        }
        let val = clean_exif_string(&f.display_value().with_unit(exif).to_string());
        if val.is_empty() || val.len() > 160 {
            continue;
        }
        if !summary.exif_fields.iter().any(|(k, _)| k == &tag_name) {
            summary.exif_fields.push((tag_name, val));
        }
    }
    summary.exif_fields.sort_by(|a, b| a.0.cmp(&b.0));
}

fn parse_subsec_ms(s: &str) -> Option<u16> {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).take(3).collect();
    if digits.is_empty() {
        return None;
    }
    let val: u16 = digits.parse().ok()?;
    let ms = match digits.len() {
        1 => val * 100,
        2 => val * 10,
        _ => val,
    };
    Some(ms.min(999))
}

fn clean_exif_string(s: &str) -> String {
    s.trim().trim_matches('"').trim().to_string()
}

pub fn sort_entries(entries: &mut [ImageEntry], mode: SortMode) {
    entries.sort_by(|a, b| match mode {
        SortMode::FileName => a
            .file_name
            .to_ascii_lowercase()
            .cmp(&b.file_name.to_ascii_lowercase())
            .then_with(|| a.path.cmp(&b.path)),
        SortMode::CaptureTime => a
            .exif
            .capture_time
            .as_deref()
            .unwrap_or("")
            .cmp(b.exif.capture_time.as_deref().unwrap_or(""))
            .then_with(|| {
                a.exif
                    .capture_subsec_ms
                    .unwrap_or(0)
                    .cmp(&b.exif.capture_subsec_ms.unwrap_or(0))
            })
            .then_with(|| {
                a.file_name
                    .to_ascii_lowercase()
                    .cmp(&b.file_name.to_ascii_lowercase())
            }),
        SortMode::FileSizeDesc => b.file_size.cmp(&a.file_size).then_with(|| {
            a.file_name
                .to_ascii_lowercase()
                .cmp(&b.file_name.to_ascii_lowercase())
        }),
        SortMode::RatingDesc => b.rating.cmp(&a.rating).then_with(|| {
            a.file_name
                .to_ascii_lowercase()
                .cmp(&b.file_name.to_ascii_lowercase())
        }),
        SortMode::FlagStatus => flag_rank(a.flag)
            .cmp(&flag_rank(b.flag))
            .then_with(|| b.rating.cmp(&a.rating))
            .then_with(|| {
                a.file_name
                    .to_ascii_lowercase()
                    .cmp(&b.file_name.to_ascii_lowercase())
            }),
    });
}

fn flag_rank(flag: rawsuite_pick_core::model::CullFlag) -> u8 {
    match flag {
        rawsuite_pick_core::model::CullFlag::Picked => 0,
        rawsuite_pick_core::model::CullFlag::Unmarked => 1,
        rawsuite_pick_core::model::CullFlag::Rejected => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_extensions_are_included_in_folder_navigation() {
        for extension in [
            "mp4", "mov", "m4v", "avi", "mkv", "webm", "mts", "m2ts", "mpg", "mpeg", "3gp", "wmv",
            "flv", "vob", "ogv",
        ] {
            assert!(is_supported_extension(extension));
            assert!(is_video_extension(extension));
            assert!(!is_raw_extension(extension));
        }
        assert!(!is_video_extension("jpg"));
    }
}
