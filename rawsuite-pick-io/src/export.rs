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
}
