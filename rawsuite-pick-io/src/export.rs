//! Image export (JPEG, PNG, 16-bit TIFF) and EXIF metadata preservation for RawSuite: Pick.
//!
//! Mirrors the same export parameters and path-templating available in RawSuite: Develop.

use std::fs::File;
use std::io::{BufReader, BufWriter, Cursor};
use std::path::{Path, PathBuf};

use exif::{Field, In, Reader, Tag, Value};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::tiff::TiffEncoder;
use image::{ExtendedColorType, ImageEncoder};
use rawsuite_pick_core::model::ExifSummary;
use serde::{Deserialize, Serialize};

/// Supported output export formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportFormat {
    Jpeg { quality: u8 },
    Png,
    Tiff16,
}

impl Default for ExportFormat {
    fn default() -> Self {
        Self::Jpeg { quality: 92 }
    }
}

impl ExportFormat {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Jpeg { .. } => "jpg",
            Self::Png => "png",
            Self::Tiff16 => "tiff",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Jpeg { .. } => "JPEG",
            Self::Png => "PNG",
            Self::Tiff16 => "TIFF (16-bit)",
        }
    }
}

/// Output file format kind for the Export dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExportFormatKind {
    #[default]
    Jpeg,
    Png,
    Tiff16,
}

/// Destination directory mode for the Export dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExportTargetDirMode {
    SourceFolder,
    #[default]
    Subfolder,
    SpecificFolder,
}

fn default_jpeg_quality() -> u8 {
    92
}

fn default_subfolder_template() -> String {
    "Exports".to_string()
}

fn default_filename_template() -> String {
    "{name}".to_string()
}

/// Persisted export dialog parameters stored in `UserProfile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportSettings {
    pub format_kind: ExportFormatKind,
    #[serde(default = "default_jpeg_quality")]
    pub jpeg_quality: u8,
    pub target_mode: ExportTargetDirMode,
    #[serde(default = "default_subfolder_template")]
    pub subfolder_template: String,
    #[serde(default)]
    pub specific_dir: String,
    #[serde(default = "default_filename_template")]
    pub filename_template: String,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            format_kind: ExportFormatKind::Jpeg,
            jpeg_quality: default_jpeg_quality(),
            target_mode: ExportTargetDirMode::Subfolder,
            subfolder_template: default_subfolder_template(),
            specific_dir: String::new(),
            filename_template: default_filename_template(),
        }
    }
}

impl ExportSettings {
    pub fn active_format(&self) -> ExportFormat {
        match self.format_kind {
            ExportFormatKind::Jpeg => ExportFormat::Jpeg {
                quality: self.jpeg_quality.clamp(1, 100),
            },
            ExportFormatKind::Png => ExportFormat::Png,
            ExportFormatKind::Tiff16 => ExportFormat::Tiff16,
        }
    }
}

/// Exports 8-bit RGBA sRGB pixels to JPEG, PNG, or promoted 16-bit TIFF.
pub fn export_image(
    pixels_rgba8: &[u8],
    width: u32,
    height: u32,
    format: ExportFormat,
    output_path: &Path,
) -> Result<(), String> {
    let expected = (width as usize) * (height as usize) * 4;
    if pixels_rgba8.len() != expected {
        return Err(format!(
            "Buffer mismatch: expected {expected} bytes, got {}",
            pixels_rgba8.len()
        ));
    }

    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create output dir: {e}"))?;
        }

    let file = File::create(output_path).map_err(|e| format!("Failed to create file: {e}"))?;
    let writer = BufWriter::new(file);

    match format {
        ExportFormat::Jpeg { quality } => {
            let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
            for px in pixels_rgba8.as_chunks::<4>().0 {
                rgb.extend_from_slice(&px[..3]);
            }
            let encoder = JpegEncoder::new_with_quality(writer, quality.clamp(1, 100));
            encoder
                .write_image(&rgb, width, height, ExtendedColorType::Rgb8)
                .map_err(|e| format!("JPEG encoding error: {e}"))?;
        }
        ExportFormat::Png => {
            let encoder = PngEncoder::new(writer);
            encoder
                .write_image(pixels_rgba8, width, height, ExtendedColorType::Rgba8)
                .map_err(|e| format!("PNG encoding error: {e}"))?;
        }
        ExportFormat::Tiff16 => {
            let mut rgb16 = Vec::with_capacity((width as usize) * (height as usize) * 3);
            for px in pixels_rgba8.as_chunks::<4>().0 {
                rgb16.push((px[0] as u16) * 257);
                rgb16.push((px[1] as u16) * 257);
                rgb16.push((px[2] as u16) * 257);
            }
            let byte_slice: &[u8] =
                unsafe { std::slice::from_raw_parts(rgb16.as_ptr() as *const u8, rgb16.len() * 2) };
            let encoder = TiffEncoder::new(writer);
            encoder
                .write_image(byte_slice, width, height, ExtendedColorType::Rgb16)
                .map_err(|e| format!("TIFF encoding error: {e}"))?;
        }
    }

    Ok(())
}

/// Resolves the output path for an exported image using the same template variables
/// as RawSuite: Develop (`{name} {ext} {folder} {date} {year} {month} {day} {camera} {iso}`).
pub fn resolve_export_path(
    src_path: &Path,
    exif: &ExifSummary,
    settings: &ExportSettings,
) -> PathBuf {
    let fmt = settings.active_format();
    let ext = fmt.extension();
    let stem = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("export");
    let folder_name = src_path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("Photos");

    // Extract YYYY-MM-DD from EXIF capture_time if present (e.g. "2026-10-17 08:54:14" or "2026:10:17 08:54:14").
    let (date_str, year_str, month_str, day_str) = exif
        .capture_time
        .as_deref()
        .and_then(|s| {
            let date_part = s.split_whitespace().next()?;
            let normalized = date_part.replace(':', "-");
            let mut parts = normalized.split('-');
            let y = parts.next()?.to_string();
            let m = parts.next()?.to_string();
            let d = parts.next()?.to_string();
            if y.len() == 4 && m.len() == 2 && d.len() == 2 {
                Some((format!("{y}-{m}-{d}"), y, m, d))
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            (
                "0000-00-00".to_string(),
                "0000".to_string(),
                "00".to_string(),
                "00".to_string(),
            )
        });

    let camera_str = exif
        .camera_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Camera")
        .replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
    let iso_str = exif
        .iso
        .map(|v| v.to_string())
        .unwrap_or_else(|| "100".to_string());

    let expand = |tpl: &str| -> String {
        tpl.replace("{name}", stem)
            .replace("{ext}", ext)
            .replace("{folder}", folder_name)
            .replace("{date}", &date_str)
            .replace("{year}", &year_str)
            .replace("{month}", &month_str)
            .replace("{day}", &day_str)
            .replace("{camera}", &camera_str)
            .replace("{iso}", &iso_str)
    };

    let src_dir = src_path.parent().unwrap_or_else(|| Path::new("."));
    let dir = match settings.target_mode {
        ExportTargetDirMode::SourceFolder => src_dir.to_path_buf(),
        ExportTargetDirMode::Subfolder => {
            let sub = expand(settings.subfolder_template.trim());
            if sub.is_empty() {
                src_dir.to_path_buf()
            } else {
                src_dir.join(sub)
            }
        }
        ExportTargetDirMode::SpecificFolder => {
            let spec = expand(settings.specific_dir.trim());
            if spec.is_empty() {
                src_dir.to_path_buf()
            } else {
                PathBuf::from(spec)
            }
        }
    };

    let mut base_name = expand(settings.filename_template.trim());
    if base_name.is_empty() {
        base_name = stem.to_string();
    }
    let mut candidate = dir.join(format!("{base_name}.{ext}"));
    let mut idx = 1_u32;
    while candidate.exists() && idx < 1000 {
        candidate = dir.join(format!("{base_name}_{idx}.{ext}"));
        idx += 1;
    }
    candidate
}

fn should_copy_exif_field(field: &Field) -> bool {
    if field.ifd_num != In::PRIMARY {
        return false;
    }
    if matches!(
        field.tag,
        Tag::ImageWidth
            | Tag::ImageLength
            | Tag::BitsPerSample
            | Tag::Compression
            | Tag::PhotometricInterpretation
            | Tag::StripOffsets
            | Tag::SamplesPerPixel
            | Tag::RowsPerStrip
            | Tag::StripByteCounts
            | Tag::PlanarConfiguration
            | Tag::TileOffsets
            | Tag::TileByteCounts
            | Tag::JPEGInterchangeFormat
            | Tag::JPEGInterchangeFormatLength
            | Tag::MakerNote
            | Tag::Orientation
            | Tag::XResolution
            | Tag::YResolution
            | Tag::ResolutionUnit
    ) || matches!(field.tag.1, 0x0142 | 0x0143 | 0x014a)
    {
        return false;
    }
    if let Value::Undefined(bytes, _) = &field.value
        && bytes.len() > 256 {
            return false;
        }
    true
}

/// Extracts a compact, valid TIFF-EXIF byte buffer from a source image (RAW, JPEG, PNG, TIFF).
/// Sets `Orientation = 1` because exported pixels are already orientation-corrected.
pub fn extract_clean_exif_bytes(source_path: &Path) -> Option<Vec<u8>> {
    let file = File::open(source_path).ok()?;
    let mut reader = BufReader::new(file);
    let exif = Reader::new().read_from_container(&mut reader).ok()?;

    let mut writer = exif::experimental::Writer::new();
    let orientation = Field {
        tag: Tag::Orientation,
        ifd_num: In::PRIMARY,
        value: Value::Short(vec![1]),
    };
    writer.push_field(&orientation);

    let mut copied_fields = Vec::new();
    for field in exif.fields() {
        if should_copy_exif_field(field) {
            copied_fields.push(field.clone());
        }
    }
    for field in &copied_fields {
        writer.push_field(field);
    }

    let mut out = Cursor::new(Vec::new());
    writer.write(&mut out, false).ok()?;
    let bytes = out.into_inner();
    if bytes.len() <= 65500 {
        Some(bytes)
    } else {
        None
    }
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Injects an EXIF TIFF blob into an exported JPEG (`APP1 Exif\0\0`) or PNG (`eXIf` chunk).
pub fn embed_exif_bytes(output_path: &Path, exif_bytes: &[u8]) -> Result<(), String> {
    if exif_bytes.is_empty() {
        return Ok(());
    }
    let ext = output_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "jpg" | "jpeg" => {
            if exif_bytes.len() + 8 > u16::MAX as usize {
                return Ok(());
            }
            let data = std::fs::read(output_path)
                .map_err(|e| format!("Failed reading exported JPEG: {e}"))?;
            if data.len() < 2 || data[0] != 0xFF || data[1] != 0xD8 {
                return Ok(());
            }
            let seg_len = (exif_bytes.len() + 8) as u16;
            let mut out = Vec::with_capacity(data.len() + exif_bytes.len() + 10);
            out.extend_from_slice(&data[..2]);
            out.push(0xFF);
            out.push(0xE1);
            out.extend_from_slice(&seg_len.to_be_bytes());
            out.extend_from_slice(b"Exif\0\0");
            out.extend_from_slice(exif_bytes);
            out.extend_from_slice(&data[2..]);
            std::fs::write(output_path, out)
                .map_err(|e| format!("Failed writing JPEG EXIF: {e}"))?;
        }
        "png" => {
            let data = std::fs::read(output_path)
                .map_err(|e| format!("Failed reading exported PNG: {e}"))?;
            if data.len() < 33 || &data[..8] != b"\x89PNG\r\n\x1a\n" {
                return Ok(());
            }
            let ihdr_len = u32::from_be_bytes([data[8], data[9], data[10], data[11]]) as usize;
            let insert_at = 8 + 4 + 4 + ihdr_len + 4;
            if insert_at > data.len() {
                return Ok(());
            }
            let mut chunk_body = Vec::with_capacity(4 + exif_bytes.len());
            chunk_body.extend_from_slice(b"eXIf");
            chunk_body.extend_from_slice(exif_bytes);
            let crc = crc32_ieee(&chunk_body);

            let mut out = Vec::with_capacity(data.len() + 12 + exif_bytes.len());
            out.extend_from_slice(&data[..insert_at]);
            out.extend_from_slice(&(exif_bytes.len() as u32).to_be_bytes());
            out.extend_from_slice(&chunk_body);
            out.extend_from_slice(&crc.to_be_bytes());
            out.extend_from_slice(&data[insert_at..]);
            std::fs::write(output_path, out)
                .map_err(|e| format!("Failed writing PNG EXIF: {e}"))?;
        }
        _ => {}
    }
    Ok(())
}

/// Copies EXIF metadata from `source_path` into the exported `output_path` (best-effort).
pub fn copy_exif_from_source(source_path: &Path, output_path: &Path) -> Result<(), String> {
    if let Some(exif_bytes) = extract_clean_exif_bytes(source_path) {
        embed_exif_bytes(output_path, &exif_bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn export_settings_serde_roundtrip() {
        let mut s = ExportSettings::default();
        assert_eq!(s.format_kind, ExportFormatKind::Jpeg);
        assert_eq!(s.jpeg_quality, 92);
        assert_eq!(s.target_mode, ExportTargetDirMode::Subfolder);
        assert_eq!(s.subfolder_template, "Exports");
        assert_eq!(s.filename_template, "{name}");

        s.format_kind = ExportFormatKind::Png;
        s.target_mode = ExportTargetDirMode::SpecificFolder;
        s.specific_dir = "D:/Exports".to_string();
        let json = serde_json::to_string(&s).unwrap();
        let back: ExportSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn resolve_export_path_expands_variables() {
        let src = PathBuf::from("C:/photos/Gulmarg/DSC0001.ARW");
        let exif = ExifSummary {
            capture_time: Some("2026-10-17 08:54:14".to_string()),
            camera_model: Some("ILCE-7RM5".to_string()),
            iso: Some(400),
            ..Default::default()
        };

        let s = ExportSettings {
            subfolder_template: "{date}".to_string(),
            filename_template: "{name}_{camera}_ISO{iso}".to_string(),
            ..Default::default()
        };

        let out = resolve_export_path(&src, &exif, &s);
        assert_eq!(
            out,
            PathBuf::from("C:/photos/Gulmarg/2026-10-17/DSC0001_ILCE-7RM5_ISO400.jpg")
        );
    }

    #[test]
    fn export_tiny_image_and_embed_exif() {
        let dir =
            std::env::temp_dir().join(format!("rawsuite_pick_export_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let w = 2u32;
        let h = 2u32;
        let rgba = vec![128u8; (w * h * 4) as usize];

        let jpg = dir.join("test.jpg");
        export_image(&rgba, w, h, ExportFormat::Jpeg { quality: 90 }, &jpg).unwrap();
        assert!(jpg.exists());

        let png = dir.join("test.png");
        export_image(&rgba, w, h, ExportFormat::Png, &png).unwrap();
        assert!(png.exists());

        let tiff = dir.join("test.tiff");
        export_image(&rgba, w, h, ExportFormat::Tiff16, &tiff).unwrap();
        assert!(tiff.exists());

        let mut writer = exif::experimental::Writer::new();
        let make = Field {
            tag: Tag::Make,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![b"SONY".to_vec()]),
        };
        writer.push_field(&make);
        let mut buf = Cursor::new(Vec::new());
        writer.write(&mut buf, false).unwrap();
        let exif_bytes = buf.into_inner();

        embed_exif_bytes(&jpg, &exif_bytes).unwrap();
        embed_exif_bytes(&png, &exif_bytes).unwrap();

        let jpg_exif = Reader::new()
            .read_from_container(&mut BufReader::new(File::open(&jpg).unwrap()))
            .unwrap();
        assert!(
            jpg_exif
                .get_field(Tag::Make, In::PRIMARY)
                .unwrap()
                .display_value()
                .to_string()
                .contains("SONY")
        );

        let png_exif = Reader::new()
            .read_from_container(&mut BufReader::new(File::open(&png).unwrap()))
            .unwrap();
        assert!(
            png_exif
                .get_field(Tag::Make, In::PRIMARY)
                .unwrap()
                .display_value()
                .to_string()
                .contains("SONY")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_export_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn exif_with(capture_time: Option<&str>, model: Option<&str>, iso: Option<u32>) -> ExifSummary {
        ExifSummary {
            capture_time: capture_time.map(str::to_string),
            camera_model: model.map(str::to_string),
            iso,
            ..Default::default()
        }
    }

    #[test]
    fn crc32_ieee_matches_known_check_value() {
        // Standard CRC-32/ISO-HDLC check value for "123456789".
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32_ieee(b""), 0);
        assert_eq!(
            crc32_ieee(b"The quick brown fox jumps over the lazy dog"),
            0x414F_A339
        );
    }

    #[test]
    fn export_format_defaults_extensions_and_labels() {
        assert_eq!(ExportFormat::default(), ExportFormat::Jpeg { quality: 92 });
        assert_eq!(ExportFormat::Jpeg { quality: 1 }.extension(), "jpg");
        assert_eq!(ExportFormat::Png.extension(), "png");
        assert_eq!(ExportFormat::Tiff16.extension(), "tiff");
        assert_eq!(ExportFormat::Jpeg { quality: 50 }.label(), "JPEG");
        assert_eq!(ExportFormat::Png.label(), "PNG");
        assert_eq!(ExportFormat::Tiff16.label(), "TIFF (16-bit)");
        assert_eq!(ExportFormatKind::default(), ExportFormatKind::Jpeg);
        assert_eq!(ExportTargetDirMode::default(), ExportTargetDirMode::Subfolder);
    }

    #[test]
    fn export_settings_legacy_and_partial_json_use_defaults() {
        let empty: ExportSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, ExportSettings::default());

        let partial: ExportSettings =
            serde_json::from_str(r#"{"format_kind":"Png","jpeg_quality":55}"#).unwrap();
        assert_eq!(partial.format_kind, ExportFormatKind::Png);
        assert_eq!(partial.jpeg_quality, 55);
        assert_eq!(partial.target_mode, ExportTargetDirMode::Subfolder);
        assert_eq!(partial.subfolder_template, "Exports");
        assert_eq!(partial.filename_template, "{name}");
        assert!(partial.specific_dir.is_empty());
    }

    #[test]
    fn active_format_clamps_jpeg_quality_into_1_to_100() {
        let with_quality = |quality: u8| ExportSettings {
            jpeg_quality: quality,
            ..Default::default()
        };
        assert_eq!(
            with_quality(0).active_format(),
            ExportFormat::Jpeg { quality: 1 }
        );
        assert_eq!(
            with_quality(255).active_format(),
            ExportFormat::Jpeg { quality: 100 }
        );
        assert_eq!(
            with_quality(42).active_format(),
            ExportFormat::Jpeg { quality: 42 }
        );
        let tiff = ExportSettings {
            format_kind: ExportFormatKind::Tiff16,
            ..Default::default()
        };
        assert_eq!(tiff.active_format(), ExportFormat::Tiff16);
    }

    #[test]
    fn resolve_export_path_target_modes_and_empty_templates() {
        let src = PathBuf::from("C:/photos/Gulmarg/DSC0001.ARW");
        let exif = exif_with(Some("2026-10-17 08:54:14"), Some("ILCE-7RM5"), Some(400));

        let source_folder = ExportSettings {
            target_mode: ExportTargetDirMode::SourceFolder,
            ..Default::default()
        };
        assert_eq!(
            resolve_export_path(&src, &exif, &source_folder),
            PathBuf::from("C:/photos/Gulmarg/DSC0001.jpg")
        );

        // Blank subfolder template falls back to the source folder.
        let blank_sub = ExportSettings {
            subfolder_template: "   ".to_string(),
            ..Default::default()
        };
        assert_eq!(
            resolve_export_path(&src, &exif, &blank_sub),
            PathBuf::from("C:/photos/Gulmarg/DSC0001.jpg")
        );

        // Blank specific dir also falls back to the source folder.
        let blank_specific = ExportSettings {
            target_mode: ExportTargetDirMode::SpecificFolder,
            specific_dir: String::new(),
            ..Default::default()
        };
        assert_eq!(
            resolve_export_path(&src, &exif, &blank_specific),
            PathBuf::from("C:/photos/Gulmarg/DSC0001.jpg")
        );

        // Blank filename template falls back to the source stem.
        let blank_name = ExportSettings {
            target_mode: ExportTargetDirMode::SourceFolder,
            filename_template: "  ".to_string(),
            ..Default::default()
        };
        assert_eq!(
            resolve_export_path(&src, &exif, &blank_name),
            PathBuf::from("C:/photos/Gulmarg/DSC0001.jpg")
        );
    }

    #[test]
    fn resolve_export_path_expands_all_variables_and_sanitizes_camera() {
        let src = PathBuf::from("C:/photos/Gulmarg/DSC0002.ARW");
        let exif = exif_with(
            Some("2026:01:05 08:54:14"), // colon-separated EXIF datetime
            Some("  Canon EOS R5/C:MK II*  "),
            Some(800),
        );
        let settings = ExportSettings {
            target_mode: ExportTargetDirMode::SourceFolder,
            filename_template: "{folder}_{year}-{month}-{day}_{date}_{ext}_{camera}_ISO{iso}".to_string(),
            ..Default::default()
        };
        assert_eq!(
            resolve_export_path(&src, &exif, &settings),
            PathBuf::from(
                "C:/photos/Gulmarg/Gulmarg_2026-01-05_2026-01-05_jpg_Canon EOS R5_C_MK II__ISO800.jpg"
            )
        );
    }

    #[test]
    fn resolve_export_path_missing_or_malformed_exif_uses_fallbacks() {
        let src = PathBuf::from("C:/photos/Gulmarg/DSC0003.ARW");
        let settings = ExportSettings {
            target_mode: ExportTargetDirMode::SourceFolder,
            filename_template: "{date} {camera} ISO{iso}".to_string(),
            ..Default::default()
        };

        let missing = resolve_export_path(&src, &ExifSummary::default(), &settings);
        assert_eq!(
            missing,
            PathBuf::from("C:/photos/Gulmarg/0000-00-00 Camera ISO100.jpg")
        );

        for malformed in ["2026-1-5 08:00:00", "not-a-date", "2026/10/17"] {
            let out = resolve_export_path(
                &src,
                &exif_with(Some(malformed), None, None),
                &settings,
            );
            assert!(
                out.to_string_lossy().contains("0000-00-00"),
                "malformed {malformed:?} must fall back, got {}",
                out.display()
            );
        }

        // Whitespace-only camera model trims to empty and falls back to "Camera".
        let blank_camera = resolve_export_path(
            &src,
            &exif_with(Some("2026-10-17 08:54:14"), Some("   "), Some(200)),
            &settings,
        );
        assert_eq!(
            blank_camera,
            PathBuf::from("C:/photos/Gulmarg/2026-10-17 Camera ISO200.jpg")
        );
    }

    #[test]
    fn resolve_export_path_avoids_existing_files_with_numeric_suffix() {
        let dir = unique_temp_dir("collision");
        let src = dir.join("DSC0004.ARW");
        let settings = ExportSettings {
            target_mode: ExportTargetDirMode::SourceFolder,
            ..Default::default()
        };
        // Occupy the first two candidate names on disk.
        std::fs::write(dir.join("DSC0004.jpg"), b"taken").unwrap();
        std::fs::write(dir.join("DSC0004_1.jpg"), b"taken").unwrap();

        let out = resolve_export_path(&src, &ExifSummary::default(), &settings);
        assert_eq!(out, dir.join("DSC0004_2.jpg"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_image_rejects_buffer_size_mismatch_without_creating_file() {
        let dir = unique_temp_dir("mismatch");
        let out_path = dir.join("bad.jpg");
        let err = export_image(&[0u8; 4], 2, 2, ExportFormat::Png, &out_path)
            .expect_err("short buffer must be rejected");
        assert!(err.contains("Buffer mismatch"), "unexpected error: {err}");
        assert!(!out_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn embed_exif_bytes_no_ops_leave_files_unchanged() {
        let dir = unique_temp_dir("embed_noop");
        let rgba = vec![200u8; 2 * 2 * 4];
        let jpg = dir.join("plain.jpg");
        export_image(&rgba, 2, 2, ExportFormat::Jpeg { quality: 90 }, &jpg).unwrap();
        let png = dir.join("plain.png");
        export_image(&rgba, 2, 2, ExportFormat::Png, &png).unwrap();
        let tiff = dir.join("plain.tiff");
        export_image(&rgba, 2, 2, ExportFormat::Tiff16, &tiff).unwrap();
        let fake_jpg = dir.join("fake.jpg");
        std::fs::write(&fake_jpg, b"this is not a jpeg").unwrap();
        let fake_png = dir.join("fake.png");
        std::fs::write(&fake_png, vec![0u8; 64]).unwrap();

        let some_exif = vec![0xAAu8; 32];
        let jpg_before = std::fs::read(&jpg).unwrap();
        let png_before = std::fs::read(&png).unwrap();
        let tiff_before = std::fs::read(&tiff).unwrap();
        let fake_jpg_before = std::fs::read(&fake_jpg).unwrap();
        let fake_png_before = std::fs::read(&fake_png).unwrap();

        // Empty EXIF payload is a no-op for every format.
        embed_exif_bytes(&jpg, &[]).unwrap();
        embed_exif_bytes(&png, &[]).unwrap();
        // Unsupported extension (TIFF) is a no-op.
        embed_exif_bytes(&tiff, &some_exif).unwrap();
        // Oversized EXIF for JPEG (> u16 segment) is silently skipped.
        embed_exif_bytes(&jpg, &vec![0u8; 70_000]).unwrap();
        // Non-JPEG / non-PNG file contents are silently skipped.
        embed_exif_bytes(&fake_jpg, &some_exif).unwrap();
        embed_exif_bytes(&fake_png, &some_exif).unwrap();

        assert_eq!(std::fs::read(&jpg).unwrap(), jpg_before);
        assert_eq!(std::fs::read(&png).unwrap(), png_before);
        assert_eq!(std::fs::read(&tiff).unwrap(), tiff_before);
        assert_eq!(std::fs::read(&fake_jpg).unwrap(), fake_jpg_before);
        assert_eq!(std::fs::read(&fake_png).unwrap(), fake_png_before);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn should_copy_exif_field_filters_structural_and_oversized_fields() {
        let field = |tag: Tag, ifd_num: In, value: Value| Field {
            tag,
            ifd_num,
            value,
        };
        let short = |v: u16| Value::Short(vec![v]);

        // Copied: ordinary descriptive PRIMARY tags.
        assert!(should_copy_exif_field(&field(
            Tag::Make,
            In::PRIMARY,
            Value::Ascii(vec![b"SONY".to_vec()])
        )));
        assert!(should_copy_exif_field(&field(
            Tag::DateTime,
            In::PRIMARY,
            Value::Ascii(vec![b"2026:10:17 08:54:14".to_vec()])
        )));

        // Rejected: non-PRIMARY IFDs.
        assert!(!should_copy_exif_field(&field(
            Tag::Make,
            In::THUMBNAIL,
            Value::Ascii(vec![b"SONY".to_vec()])
        )));

        // Rejected: geometry/compression/orientation/resolution tags that would
        // corrupt the re-encoded export.
        for tag in [
            Tag::ImageWidth,
            Tag::ImageLength,
            Tag::BitsPerSample,
            Tag::Compression,
            Tag::PhotometricInterpretation,
            Tag::StripOffsets,
            Tag::SamplesPerPixel,
            Tag::RowsPerStrip,
            Tag::StripByteCounts,
            Tag::PlanarConfiguration,
            Tag::TileOffsets,
            Tag::TileByteCounts,
            Tag::JPEGInterchangeFormat,
            Tag::JPEGInterchangeFormatLength,
            Tag::MakerNote,
            Tag::Orientation,
            Tag::XResolution,
            Tag::YResolution,
            Tag::ResolutionUnit,
        ] {
            assert!(
                !should_copy_exif_field(&field(tag, In::PRIMARY, short(1))),
                "{tag:?} must be filtered out"
            );
        }

        // Rejected: oversized Undefined blobs; accepted at exactly 256 bytes.
        assert!(!should_copy_exif_field(&field(
            Tag::Make,
            In::PRIMARY,
            Value::Undefined(vec![0u8; 257], 0)
        )));
        assert!(should_copy_exif_field(&field(
            Tag::Make,
            In::PRIMARY,
            Value::Undefined(vec![0u8; 256], 0)
        )));
    }

    #[test]
    fn extract_clean_exif_bytes_returns_none_for_missing_or_non_image_files() {
        let dir = unique_temp_dir("extract_none");
        assert!(extract_clean_exif_bytes(&dir.join("missing.jpg")).is_none());
        let text = dir.join("notes.txt");
        std::fs::write(&text, b"plain text, definitely not an image").unwrap();
        assert!(extract_clean_exif_bytes(&text).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
