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
    // Standard raster
    "jpg", "jpeg", "jpe", "jfif", "png", "gif", "webp", "avif", "heic", "heif", "bmp", "dib",
    "tif", "tiff", "jp2", "j2k", "jpf", "jxl", "tga", "icb", "vda", "pcx", "ppm", "pgm", "pbm",
    "pnm",
    // Vector (Pick only)
    "svg", "svgz", "ai", "eps", "pdf", "cdr", "wmf", "emf", "cgm", "dxf",
    // HDR & 3D/VFX
    "exr", "hdr", "rgbe", "pfm", "dpx", "cin", "dds", "ktx", "ktx2",
    // Design & layered project
    "psd", "psb", "xcf", "afphoto", "kra", "clip", "pdn", "ora", "cpt", "procreate",
    // Specialized & scientific
    "ico", "cur", "icns", "qoi", "fits", "fit", "dcm", "dicom",
];
const RAW_EXTENSIONS: &[&str] = &[
    "arw", "cr2", "cr3", "crw", "nef", "nrw", "raf", "orf", "ori", "rw2", "dng", "gpr", "pef",
    "srw", "erf", "rwl", "raw", "sr2", "srf", "3fr", "fff", "iiq", "kdc", "dcr", "k25", "mef",
    "mos", "mrw", "x3f",
];
const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "avi", "wmv", "asf", "webm", "flv", "f4v", "mpg", "mpeg",
    "m2v", "ts", "m2ts", "mts", "vob", "3gp", "3g2", "ogv", "ogg", "rm", "rmvb", "mxf",
    // Cinema & broadcast RAW video
    "ari", "r3d", "braw", "crm", "nev",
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
    use rawsuite_pick_core::model::CullFlag;

    fn sort_entry(
        name: &str,
        flag: CullFlag,
        rating: u8,
        file_size: u64,
        capture_time: Option<&str>,
        subsec_ms: Option<u16>,
    ) -> ImageEntry {
        ImageEntry {
            id: 0,
            path: PathBuf::from(format!("D:/photos/{name}")),
            file_name: name.to_string(),
            extension_lower: "arw".to_string(),
            is_raw: true,
            is_video: false,
            file_size,
            modified_epoch_secs: 0,
            exif: ExifSummary {
                capture_time: capture_time.map(str::to_string),
                capture_subsec_ms: subsec_ms,
                ..Default::default()
            },
            exif_loaded: true,
            flag,
            rating,
        }
    }

    fn names(entries: &[ImageEntry]) -> Vec<&str> {
        entries.iter().map(|e| e.file_name.as_str()).collect()
    }

    #[test]
    fn video_extensions_are_included_in_folder_navigation() {
        for extension in [
            "mp4", "mov", "m4v", "avi", "mkv", "webm", "mts", "m2ts", "ts", "mpg", "mpeg", "m2v",
            "3gp", "3g2", "wmv", "asf", "flv", "f4v", "vob", "ogv", "ogg", "rm", "rmvb", "mxf",
            "ari", "r3d", "braw", "crm", "nev",
        ] {
            assert!(is_supported_extension(extension));
            assert!(is_video_extension(extension));
            assert!(!is_raw_extension(extension));
        }
        assert!(!is_video_extension("jpg"));
    }

    #[test]
    fn raw_and_standard_extensions_are_classified() {
        for extension in [
            "arw", "cr2", "cr3", "crw", "nef", "nrw", "raf", "orf", "ori", "rw2", "dng", "gpr",
            "pef", "srw", "erf", "rwl", "raw", "sr2", "srf", "3fr", "fff", "iiq", "kdc", "dcr",
            "k25", "mef", "mos", "mrw", "x3f",
        ] {
            assert!(is_raw_extension(extension), "{extension} must be RAW");
            assert!(is_supported_extension(extension));
            assert!(!is_video_extension(extension));
        }
        for extension in [
            "jpg", "jpeg", "jpe", "jfif", "png", "webp", "avif", "tif", "tiff", "bmp", "dib",
            "gif", "ico", "cur", "icns", "heic", "heif", "jp2", "j2k", "jpf", "jxl", "tga", "icb",
            "vda", "pcx", "ppm", "pgm", "pbm", "pnm", "svg", "svgz", "exr", "hdr", "rgbe", "pfm",
            "dpx", "cin",             "dds", "ktx", "ktx2", "psd", "ora", "kra", "qoi", "fits", "fit", "dcm",
            "dicom", "procreate", "procreate",
        ] {
            assert!(is_supported_extension(extension), "{extension} must be supported");
            assert!(!is_raw_extension(extension));
            assert!(!is_video_extension(extension));
        }
        for extension in ["", "txt", "xmp", "json", "cr2x", "jpg2"] {
            assert!(!is_supported_extension(extension), "{extension:?} unsupported");
            assert!(!is_raw_extension(extension));
            assert!(!is_video_extension(extension));
        }
        // The helpers take already-lowercased extensions (scan lowercases);
        // mixed case is intentionally not matched.
        assert!(!is_supported_extension("JPG"));
        assert!(!is_raw_extension("ARW"));
    }

    #[test]
    fn parse_subsec_ms_scales_fraction_digits() {
        assert_eq!(parse_subsec_ms("4"), Some(400));
        assert_eq!(parse_subsec_ms("45"), Some(450));
        assert_eq!(parse_subsec_ms("456"), Some(456));
        assert_eq!(parse_subsec_ms("4567"), Some(456), "extra digits ignored");
        assert_eq!(parse_subsec_ms("0"), Some(0));
        assert_eq!(parse_subsec_ms("999"), Some(999));
        assert_eq!(parse_subsec_ms(""), None);
        assert_eq!(parse_subsec_ms("abc"), None);
        assert_eq!(parse_subsec_ms(" 7 "), Some(700));
        // Non-digit characters are skipped before taking up to 3 digits.
        assert_eq!(parse_subsec_ms("1a2"), Some(120));
    }

    #[test]
    fn clean_exif_string_trims_whitespace_and_quotes() {
        assert_eq!(clean_exif_string("  SONY  "), "SONY");
        assert_eq!(clean_exif_string("\"ILCE-7RM5\""), "ILCE-7RM5");
        assert_eq!(clean_exif_string(" \" 85mm \" "), "85mm");
        assert_eq!(clean_exif_string(""), "");
        assert_eq!(clean_exif_string("\"\""), "");
    }

    #[test]
    fn sort_by_filename_is_case_insensitive_with_path_tiebreak() {
        let mut entries = vec![
            sort_entry("b.ARW", CullFlag::Unmarked, 0, 0, None, None),
            sort_entry("A.arw", CullFlag::Unmarked, 0, 0, None, None),
            sort_entry("a.ARW", CullFlag::Unmarked, 0, 0, None, None),
            sort_entry("C.arw", CullFlag::Unmarked, 0, 0, None, None),
        ];
        sort_entries(&mut entries, SortMode::FileName);
        // "A.arw"/"a.ARW" fold equal; the path tiebreak orders uppercase first.
        assert_eq!(names(&entries), ["A.arw", "a.ARW", "b.ARW", "C.arw"]);
    }

    #[test]
    fn sort_by_capture_time_puts_missing_first_then_subsec_then_name() {
        let mut entries = vec![
            sort_entry(
                "late.arw",
                CullFlag::Unmarked,
                0,
                0,
                Some("2026-10-17 09:00:00"),
                Some(0),
            ),
            sort_entry("missing.arw", CullFlag::Unmarked, 0, 0, None, Some(500)),
            sort_entry(
                "early_sub.arw",
                CullFlag::Unmarked,
                0,
                0,
                Some("2026-10-17 08:00:00"),
                Some(750),
            ),
            sort_entry(
                "early.arw",
                CullFlag::Unmarked,
                0,
                0,
                Some("2026-10-17 08:00:00"),
                Some(250),
            ),
            sort_entry(
                "early_b.arw",
                CullFlag::Unmarked,
                0,
                0,
                Some("2026-10-17 08:00:00"),
                Some(250),
            ),
        ];
        sort_entries(&mut entries, SortMode::CaptureTime);
        assert_eq!(
            names(&entries),
            ["missing.arw", "early.arw", "early_b.arw", "early_sub.arw", "late.arw"]
        );
    }

    #[test]
    fn sort_by_size_rating_and_flag_use_documented_tiebreaks() {
        let mut by_size = vec![
            sort_entry("small.arw", CullFlag::Unmarked, 0, 10, None, None),
            sort_entry("big_b.arw", CullFlag::Unmarked, 0, 900, None, None),
            sort_entry("big_a.arw", CullFlag::Unmarked, 0, 900, None, None),
            sort_entry("mid.arw", CullFlag::Unmarked, 0, 100, None, None),
        ];
        sort_entries(&mut by_size, SortMode::FileSizeDesc);
        assert_eq!(names(&by_size), ["big_a.arw", "big_b.arw", "mid.arw", "small.arw"]);

        let mut by_rating = vec![
            sort_entry("r1.arw", CullFlag::Unmarked, 1, 0, None, None),
            sort_entry("r5_b.arw", CullFlag::Unmarked, 5, 0, None, None),
            sort_entry("r5_a.arw", CullFlag::Unmarked, 5, 0, None, None),
            sort_entry("r0.arw", CullFlag::Unmarked, 0, 0, None, None),
        ];
        sort_entries(&mut by_rating, SortMode::RatingDesc);
        assert_eq!(names(&by_rating), ["r5_a.arw", "r5_b.arw", "r1.arw", "r0.arw"]);

        // FlagStatus: Picked first, then Unmarked, then Rejected; within a
        // flag, higher rating first, then filename.
        let mut by_flag = vec![
            sort_entry("rej5.arw", CullFlag::Rejected, 5, 0, None, None),
            sort_entry("unm0.arw", CullFlag::Unmarked, 0, 0, None, None),
            sort_entry("pick0.arw", CullFlag::Picked, 0, 0, None, None),
            sort_entry("pick3.arw", CullFlag::Picked, 3, 0, None, None),
            sort_entry("rej0.arw", CullFlag::Rejected, 0, 0, None, None),
        ];
        sort_entries(&mut by_flag, SortMode::FlagStatus);
        assert_eq!(
            names(&by_flag),
            ["pick3.arw", "pick0.arw", "unm0.arw", "rej5.arw", "rej0.arw"]
        );
    }

    fn unique_scan_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_scan_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scan_folder_fast_filters_extensions_flags_kinds_and_recursion() {
        let dir = unique_scan_dir("fast");
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(dir.join("B.ARW"), b"raw-bytes").unwrap();
        std::fs::write(dir.join("a.jpg"), b"jpeg").unwrap();
        std::fs::write(dir.join("clip.MP4"), b"movie").unwrap();
        std::fs::write(dir.join("notes.txt"), b"ignored").unwrap();
        std::fs::write(dir.join("noext"), b"ignored").unwrap();
        std::fs::write(sub.join("nested.cr2"), b"raw").unwrap();

        // Non-recursive: only top-level supported files, filename-sorted
        // (case-insensitive), ids reassigned sequentially after sorting.
        let flat = scan_folder_fast(&dir, false);
        assert_eq!(names(&flat), ["a.jpg", "B.ARW", "clip.MP4"]);
        assert_eq!(flat.iter().map(|e| e.id).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(!flat[0].is_raw && !flat[0].is_video);
        assert!(flat[1].is_raw && !flat[1].is_video);
        assert_eq!(flat[1].extension_lower, "arw");
        assert_eq!(flat[1].file_size, 9);
        assert!(flat[2].is_video && !flat[2].is_raw);
        assert!(flat.iter().all(|e| !e.exif_loaded && e.rating == 0));
        assert!(flat.iter().all(|e| e.flag == CullFlag::Unmarked));

        // Recursive: nested RAW file included in sorted position.
        let recursive = scan_folder_fast(&dir, true);
        assert_eq!(
            names(&recursive),
            ["a.jpg", "B.ARW", "clip.MP4", "nested.cr2"]
        );
        assert!(recursive[3].is_raw);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_folder_fast_on_missing_or_empty_dir_returns_no_entries() {
        let missing = std::env::temp_dir().join(format!(
            "rawsuite_pick_scan_missing_{}",
            std::process::id()
        ));
        assert!(scan_folder_fast(&missing, false).is_empty());

        let dir = unique_scan_dir("empty");
        assert!(scan_folder_fast(&dir, true).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_exif_summary_for_video_and_missing_files_is_default() {
        // Videos never get EXIF extraction, even when the file exists.
        let dir = unique_scan_dir("exif");
        let video = dir.join("clip.mp4");
        std::fs::write(&video, b"not really a video").unwrap();
        let summary = extract_exif_summary(&video, false);
        assert_eq!(summary.capture_time, None);
        assert_eq!(summary.camera_model, None);
        assert_eq!(summary.orientation_tag, 0);

        // Missing standard/RAW files yield an all-default summary.
        for is_raw in [false, true] {
            let summary = extract_exif_summary(&dir.join("gone.arw"), is_raw);
            assert_eq!(summary.capture_time, None);
            assert_eq!(summary.camera_model, None);
            assert_eq!(summary.iso, None);
            assert_eq!(summary.orientation_tag, 0);
            assert!(summary.exif_fields.is_empty());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
