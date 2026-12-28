//! Ultra-fast RAW embedded JPEG preview extraction and full sensor demosaicing.
//!
//! Memory-conscious design for 61 MP+ RAW libraries (25,000+ files):
//! - Reads ONLY the first 256 KB header of TIFF/ARW/CR2/NEF/DNG/RAF files to locate embedded JPEG offsets.
//! - Uses `seek` + `read_exact` to fetch ONLY the chosen embedded JPEG payload (skipping 60+ MB raw sensor data).
//! - For thumbnails (`EmbeddedJpegTarget::FastThumb`), selects the medium IFD0 preview (e.g., 1616x1080 ~200-500 KB
//!   in Sony ARW) instead of the 12 MB 60 MP `JpgFromRaw`, cutting thumbnail I/O and RAM by >20x.

use image::DynamicImage;
use rawler::decoders::RawDecodeParams;
use rawler::imgop::develop::RawDevelop;
use rawler::rawsource::RawSource;
use rawsuite_pick_core::model::{ExifSummary, Orientation};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const HEADER_PROBE_BYTES: usize = 256 * 1024;
const MAX_EMBEDDED_JPEG_BYTES: usize = 48 * 1024 * 1024;

/// Controls which embedded JPEG stream inside a RAW container is preferred.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbeddedJpegTarget {
    /// Prefer a medium-res preview (`>= 48 KB` and `<= 1.5 MB`, e.g. Sony 1616x1080) for ultra-fast thumbnails.
    FastThumb,
    /// Always pick the largest embedded JPEG (e.g. Sony 9504x6336 60 MP `JpgFromRaw`).
    Largest,
}

/// Extracted embedded preview bytes + orientation discovered in the RAW container.
pub struct RawPreviewBytes {
    pub jpeg_bytes: Vec<u8>,
    pub orientation: Orientation,
    pub source_note: &'static str,
}

/// Extracts an embedded JPEG from a RAW file using bounded header reads and targeted seeks.
pub fn extract_embedded_jpeg(path: &Path, target: EmbeddedJpegTarget) -> Option<RawPreviewBytes> {
    let mut file = File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len() as usize;
    if file_len < 64 {
        return None;
    }

    let probe_len = file_len.min(HEADER_PROBE_BYTES);
    let mut header = vec![0u8; probe_len];
    file.read_exact(&mut header).ok()?;

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let orientation = detect_raw_orientation_from_bytes(&header);

    // 1. Fujifilm RAF stores a direct JPEG offset at bytes 84..88 and length at 88..92 (big endian).
    if ext == "raf" && header.starts_with(b"FUJIFILMCCD-RAW ") && header.len() >= 96 {
        let offset = u32::from_be_bytes([header[84], header[85], header[86], header[87]]) as usize;
        let len = u32::from_be_bytes([header[88], header[89], header[90], header[91]]) as usize;
        if let Some(jpeg_bytes) = read_exact_jpeg_at(&mut file, file_len, offset, len) {
            return Some(RawPreviewBytes {
                jpeg_bytes,
                orientation,
                source_note: "RAF Embedded JPEG",
            });
        }
    }

    // 2. TIFF / EXIF IFD scan (ARW, CR2, NEF, NRW, DNG, ORF, PEF, RW2, SRW, RWL, 3FR, IIQ).
    let mut candidates = collect_tiff_jpeg_candidates(&header, file_len);
    candidates.retain(|&(offset, _)| is_jpeg_at(&mut file, offset));
    if !candidates.is_empty() {
        let chosen = match target {
            EmbeddedJpegTarget::FastThumb => {
                // Prefer the smallest candidate >= 48 KB (hits Sony's 1616x1080 ~150-600 KB preview),
                // falling back to largest available if none meet >= 48 KB.
                candidates
                    .iter()
                    .filter(|&&(_, len)| len >= 48 * 1024)
                    .min_by_key(|&&(_, len)| len)
                    .copied()
                    .or_else(|| candidates.iter().max_by_key(|&&(_, len)| len).copied())
            }
            EmbeddedJpegTarget::Largest => candidates.iter().max_by_key(|&&(_, len)| len).copied(),
        };

        if let Some((offset, len)) = chosen
            && let Some(jpeg_bytes) = read_exact_jpeg_at(&mut file, file_len, offset, len) {
                let note = if target == EmbeddedJpegTarget::FastThumb && len < 1_800_000 {
                    "RAW Medium Preview (Seek)"
                } else {
                    "RAW Embedded JPEG (Seek)"
                };
                return Some(RawPreviewBytes {
                    jpeg_bytes,
                    orientation,
                    source_note: note,
                });
            }
    }

    // 3. Fallback for Canon CR3 ISOBMFF or non-TIFF containers: scan bounded prefix (<= 24 MB).
    let scan_cap = file_len.min(24 * 1024 * 1024);
    let mut prefix = Vec::with_capacity(scan_cap);
    prefix.extend_from_slice(&header);
    if scan_cap > header.len() && file.seek(SeekFrom::Start(header.len() as u64)).is_ok() {
        let mut rest = vec![0u8; scan_cap - header.len()];
        if file.read_exact(&mut rest).is_ok() {
            prefix.extend_from_slice(&rest);
        }
    }
    if let Some(slice) = find_largest_embedded_jpeg_scan(&prefix) {
        return Some(RawPreviewBytes {
            jpeg_bytes: slice.to_vec(),
            orientation,
            source_note: "RAW Embedded JPEG (Stream)",
        });
    }

    None
}

fn is_jpeg_at(file: &mut File, offset: usize) -> bool {
    if file.seek(SeekFrom::Start(offset as u64)).is_err() {
        return false;
    }
    let mut magic = [0u8; 3];
    file.read_exact(&mut magic).is_ok() && magic == [0xFF, 0xD8, 0xFF]
}

fn read_exact_jpeg_at(
    file: &mut File,
    file_len: usize,
    offset: usize,
    len: usize,
) -> Option<Vec<u8>> {
    if !(2048..=MAX_EMBEDDED_JPEG_BYTES).contains(&len) || offset.checked_add(len)? > file_len {
        return None;
    }
    file.seek(SeekFrom::Start(offset as u64)).ok()?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf).ok()?;
    if buf.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(buf)
    } else {
        None
    }
}

/// Uses `rawler` to decode either an embedded preview or full demosaiced RAW image.
pub fn decode_via_rawler(
    path: &Path,
    full_demosaic: bool,
) -> Result<(DynamicImage, Orientation, &'static str), String> {
    let raw_source = RawSource::new(path).map_err(|e| format!("RawSource open error: {e}"))?;
    let decoder =
        rawler::get_decoder(&raw_source).map_err(|e| format!("RAW decoder lookup failed: {e}"))?;
    let params = RawDecodeParams::default();

    let orientation = decoder
        .raw_metadata(&raw_source, &params)
        .ok()
        .and_then(|m| m.exif.orientation)
        .map(Orientation::from_u16)
        .unwrap_or(Orientation::Normal);

    if !full_demosaic {
        if let Ok(Some(img)) = decoder.full_image(&raw_source, &params) {
            return Ok((img, orientation, "rawler Full Embedded Preview"));
        }
        if let Ok(Some(img)) = decoder.preview_image(&raw_source, &params) {
            return Ok((img, orientation, "rawler Preview"));
        }
        if let Ok(Some(img)) = decoder.thumbnail_image(&raw_source, &params) {
            return Ok((img, orientation, "rawler Thumbnail"));
        }
    }

    let raw_image = decoder
        .raw_image(&raw_source, &params, false)
        .map_err(|e| format!("RAW decode failed: {e}"))?;
    let develop = RawDevelop::default();
    let intermediate = develop
        .develop_intermediate(&raw_image)
        .map_err(|e| format!("RAW develop failed: {e}"))?;
    let dyn_img = intermediate
        .to_dynamic_image()
        .ok_or_else(|| "RAW intermediate conversion produced empty image".to_string())?;
    Ok((dyn_img, orientation, "Full RAW Demosaic (rawler)"))
}

/// Attempts GPU-accelerated Bayer RAW demosaicing via `wgpu` compute shader.
/// Returns `Ok(Some((rgba, orientation, note)))` on success, `Ok(None)` if the image
/// is not a supported 16-bit Bayer RAW or no GPU is available, so callers fall back
/// cleanly to CPU `decode_via_rawler`.
pub fn try_gpu_demosaic_rgba(
    path: &Path,
) -> Result<Option<(image::RgbaImage, Orientation, &'static str)>, String> {
    let Some(gpu_mutex) = rawsuite_pick_gpu::GpuRawDemosaic::shared() else {
        return Ok(None);
    };

    let raw_source = RawSource::new(path).map_err(|e| format!("RawSource open error: {e}"))?;
    let decoder =
        rawler::get_decoder(&raw_source).map_err(|e| format!("RAW decoder lookup failed: {e}"))?;
    let params = RawDecodeParams::default();

    let orientation = decoder
        .raw_metadata(&raw_source, &params)
        .ok()
        .and_then(|m| m.exif.orientation)
        .map(Orientation::from_u16)
        .unwrap_or(Orientation::Normal);

    let raw_image = decoder
        .raw_image(&raw_source, &params, false)
        .map_err(|e| format!("RAW decode failed: {e}"))?;

    if raw_image.cpp != 1 || raw_image.camera.cfa.width != 2 || raw_image.camera.cfa.height != 2 {
        return Ok(None);
    }

    let raw_u16 = match &raw_image.data {
        rawler::RawImageData::Integer(data) => data,
        rawler::RawImageData::Float(_) => return Ok(None),
    };

    let crop = raw_image.crop_area;
    let (crop_x, crop_y, out_w, out_h) = match crop {
        Some(rect) => (
            rect.p.x as u32,
            rect.p.y as u32,
            rect.d.w as u32,
            rect.d.h as u32,
        ),
        None => (0, 0, raw_image.width as u32, raw_image.height as u32),
    };
    if out_w == 0 || out_h == 0 {
        return Ok(None);
    }

    // CFA color index (0=R, 1=G, 2=B) for (even,even), (odd,even), (even,odd), (odd,odd).
    let cfa_at = |x: usize, y: usize| -> u32 {
        match raw_image.camera.cfa.color_at(y, x) {
            0 => 0, // R
            2 => 2, // B
            _ => 1, // G
        }
    };
    let cfa = [cfa_at(0, 0), cfa_at(1, 0), cfa_at(0, 1), cfa_at(1, 1)];

    let mut black_level = [0.0f32; 4];
    let mut inv_range = [1.0f32; 4];
    let bl = &raw_image.blacklevel;
    let wl = &raw_image.whitelevel;
    for phase in 0..4usize {
        let b = if !bl.levels.is_empty() {
            let r = bl.levels[phase % bl.levels.len()];
            if r.d != 0 {
                r.n as f32 / r.d as f32
            } else {
                0.0
            }
        } else {
            0.0
        };
        let w = if !wl.0.is_empty() {
            wl.0[phase % wl.0.len()] as f32
        } else {
            16383.0
        };
        black_level[phase] = b;
        inv_range[phase] = 1.0 / (w - b).max(1.0);
    }

    let g_wb = if raw_image.wb_coeffs[1].is_finite() && raw_image.wb_coeffs[1] > 1e-4 {
        raw_image.wb_coeffs[1]
    } else {
        1.0
    };
    let wb_r = if raw_image.wb_coeffs[0].is_finite() && raw_image.wb_coeffs[0] > 1e-4 {
        raw_image.wb_coeffs[0] / g_wb
    } else {
        1.0
    };
    let wb_b = if raw_image.wb_coeffs[2].is_finite() && raw_image.wb_coeffs[2] > 1e-4 {
        raw_image.wb_coeffs[2] / g_wb
    } else {
        1.0
    };
    let wb_coeffs = [wb_r, 1.0, wb_b, 1.0];

    // Build camera -> sRGB 3x3 matrix from rawler's D65 XYZ->cam matrix (if available).
    let (ccm0, ccm1, ccm2) = build_cam_to_srgb_matrix(&raw_image);

    let gpu_params = rawsuite_pick_gpu::RawDemosaicParams {
        raw_width: raw_image.width as u32,
        raw_height: raw_image.height as u32,
        crop_x,
        crop_y,
        out_width: out_w,
        out_height: out_h,
        _pad0: 0,
        _pad1: 0,
        cfa,
        black_level,
        inv_range,
        wb_coeffs,
        ccm0,
        ccm1,
        ccm2,
    };

    let rgba_bytes = gpu_mutex.lock().demosaic_u16(raw_u16, &gpu_params)?;
    let img = image::RgbaImage::from_raw(out_w, out_h, rgba_bytes)
        .ok_or_else(|| "Failed to build RgbaImage from GPU output".to_string())?;
    Ok(Some((img, orientation, "Full RAW Demosaic (GPU wgpu)")))
}

fn build_cam_to_srgb_matrix(raw_image: &rawler::RawImage) -> ([f32; 4], [f32; 4], [f32; 4]) {
    let identity = (
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    );
    let Some(xyz_to_cam) = raw_image
        .color_matrix
        .get(&rawler::imgop::xyz::Illuminant::D65)
        .or_else(|| raw_image.color_matrix.values().next())
    else {
        return identity;
    };
    if xyz_to_cam.len() < 9 {
        return identity;
    }
    let m = [
        [xyz_to_cam[0], xyz_to_cam[1], xyz_to_cam[2]],
        [xyz_to_cam[3], xyz_to_cam[4], xyz_to_cam[5]],
        [xyz_to_cam[6], xyz_to_cam[7], xyz_to_cam[8]],
    ];
    // sRGB -> XYZ D65 matrix
    let srgb_to_xyz = [
        [0.4124564f32, 0.3575761, 0.1804375],
        [0.2126729, 0.7151522, 0.0721750],
        [0.0193339, 0.1191920, 0.9503041],
    ];
    // srgb_to_cam = xyz_to_cam * srgb_to_xyz
    let mut s2c = [[0.0f32; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            s2c[i][j] =
                m[i][0] * srgb_to_xyz[0][j] + m[i][1] * srgb_to_xyz[1][j] + m[i][2] * srgb_to_xyz[2][j];
        }
    }
    // Invert 3x3 s2c -> cam_to_srgb
    let det = s2c[0][0] * (s2c[1][1] * s2c[2][2] - s2c[1][2] * s2c[2][1])
        - s2c[0][1] * (s2c[1][0] * s2c[2][2] - s2c[1][2] * s2c[2][0])
        + s2c[0][2] * (s2c[1][0] * s2c[2][1] - s2c[1][1] * s2c[2][0]);
    if det.abs() < 1e-6 || !det.is_finite() {
        return identity;
    }
    let inv_det = 1.0 / det;
    let inv = [
        [
            (s2c[1][1] * s2c[2][2] - s2c[1][2] * s2c[2][1]) * inv_det,
            (s2c[0][2] * s2c[2][1] - s2c[0][1] * s2c[2][2]) * inv_det,
            (s2c[0][1] * s2c[1][2] - s2c[0][2] * s2c[1][1]) * inv_det,
        ],
        [
            (s2c[1][2] * s2c[2][0] - s2c[1][0] * s2c[2][2]) * inv_det,
            (s2c[0][0] * s2c[2][2] - s2c[0][2] * s2c[2][0]) * inv_det,
            (s2c[0][2] * s2c[1][0] - s2c[0][0] * s2c[1][2]) * inv_det,
        ],
        [
            (s2c[1][0] * s2c[2][1] - s2c[1][1] * s2c[2][0]) * inv_det,
            (s2c[0][1] * s2c[2][0] - s2c[0][0] * s2c[2][1]) * inv_det,
            (s2c[0][0] * s2c[1][1] - s2c[0][1] * s2c[1][0]) * inv_det,
        ],
    ];
    // Normalize rows so neutral gray (1, 1, 1) stays neutral.
    let norm_row = |row: [f32; 3]| -> [f32; 4] {
        let sum = row[0] + row[1] + row[2];
        let s = if sum.abs() > 1e-4 { 1.0 / sum } else { 1.0 };
        [row[0] * s, row[1] * s, row[2] * s, 0.0]
    };
    (norm_row(inv[0]), norm_row(inv[1]), norm_row(inv[2]))
}

/// Extracts EXIF metadata quickly using ONLY a bounded 256 KB header read (never full-file mmap).
pub fn read_raw_exif_summary(path: &Path) -> ExifSummary {
    let mut summary = ExifSummary::default();

    if let Ok(file) = File::open(path) {
        let mut bounded = std::io::BufReader::new(file.take(HEADER_PROBE_BYTES as u64));
        if let Ok(exif) = exif::Reader::new().read_from_container(&mut bounded) {
            crate::scanner::populate_summary_from_kamadak(&exif, &mut summary);
        }
    }

    summary
}

pub fn format_shutter(num: u32, den: u32) -> String {
    if num == 0 || den == 0 {
        return "-".to_string();
    }
    if num >= den {
        let secs = num as f32 / den as f32;
        if (secs - secs.round()).abs() < 0.05 {
            format!("{:.0}s", secs)
        } else {
            format!("{:.1}s", secs)
        }
    } else {
        let inv = (den as f32 / num as f32).round() as u32;
        format!("1/{}s", inv.max(1))
    }
}

fn detect_raw_orientation_from_bytes(header: &[u8]) -> Orientation {
    let mut cursor = std::io::Cursor::new(header);
    if let Ok(exif) = exif::Reader::new().read_from_container(&mut cursor)
        && let Some(field) = exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
            && let Some(val) = field.value.get_uint(0) {
                return Orientation::from_u16(val as u16);
            }
    Orientation::Normal
}

/// Walks TIFF IFD0, IFD1, SubIFDs, and ExifIFD within `header` and returns valid `(offset, len)` candidates.
fn collect_tiff_jpeg_candidates(header: &[u8], file_len: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if header.len() < 16 {
        return out;
    }
    let le = match &header[0..4] {
        [0x49, 0x49, 0x2A, 0x00] => true,
        [0x4D, 0x4D, 0x00, 0x2A] => false,
        _ => return out,
    };

    let read_u16 = |off: usize| -> Option<u16> {
        let bytes: [u8; 2] = header.get(off..off + 2)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    };
    let read_u32 = |off: usize| -> Option<u32> {
        let bytes: [u8; 4] = header.get(off..off + 4)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        })
    };

    let Some(first_ifd) = read_u32(4) else {
        return out;
    };
    let mut stack = vec![first_ifd as usize];
    let mut visited = Vec::with_capacity(16);

    while let Some(ifd_off) = stack.pop() {
        if ifd_off == 0
            || ifd_off + 2 > header.len()
            || visited.contains(&ifd_off)
            || visited.len() > 48
        {
            continue;
        }
        visited.push(ifd_off);
        let Some(count) = read_u16(ifd_off) else {
            continue;
        };
        let count = (count as usize).min(512);

        let mut jpg_off: Option<usize> = None;
        let mut jpg_len: Option<usize> = None;
        let mut strip_off: Option<usize> = None;
        let mut strip_len: Option<usize> = None;

        for i in 0..count {
            let entry_off = ifd_off + 2 + i * 12;
            let Some(tag) = read_u16(entry_off) else {
                break;
            };
            let Some(ty) = read_u16(entry_off + 2) else {
                break;
            };
            let Some(cnt) = read_u32(entry_off + 4) else {
                break;
            };
            let Some(val_or_off) = read_u32(entry_off + 8) else {
                break;
            };

            match tag {
                0x0201 => jpg_off = Some(val_or_off as usize),
                0x0202 => jpg_len = Some(val_or_off as usize),
                0x0111 if cnt == 1 => strip_off = Some(val_or_off as usize),
                0x0117 if cnt == 1 => strip_len = Some(val_or_off as usize),
                0x014A | 0x8769 => {
                    if cnt == 1 && (ty == 4 || ty == 13) {
                        stack.push(val_or_off as usize);
                    } else if cnt > 1 && cnt <= 16 && (ty == 4 || ty == 13) {
                        for k in 0..cnt as usize {
                            if let Some(sub) = read_u32(val_or_off as usize + k * 4) {
                                stack.push(sub as usize);
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        for (o, l) in [(jpg_off, jpg_len), (strip_off, strip_len)] {
            if let (Some(off), Some(len)) = (o, l)
                && (2048..=MAX_EMBEDDED_JPEG_BYTES).contains(&len)
                    && off.checked_add(len).is_some_and(|end| end <= file_len)
                {
                    out.push((off, len));
                }
        }

        let next_ifd_ptr = ifd_off + 2 + count * 12;
        if let Some(next_off) = read_u32(next_ifd_ptr)
            && next_off != 0 {
                stack.push(next_off as usize);
            }
    }

    out
}

fn find_largest_embedded_jpeg_scan(data: &[u8]) -> Option<&[u8]> {
    let mut best: Option<&[u8]> = None;
    let mut i = 0usize;
    let len = data.len();

    while i + 16 < len {
        if data[i] == 0xFF && data[i + 1] == 0xD8 && data[i + 2] == 0xFF {
            let marker = data[i + 3];
            if matches!(marker, 0xE0..=0xEF | 0xDB | 0xC4 | 0xC0 | 0xC2)
                && let Some(slice) = extract_jpeg_until_eoi(&data[i..])
                    && slice.len() > 24 * 1024 && best.is_none_or(|b| slice.len() > b.len()) {
                        let mut dec =
                            zune_jpeg::JpegDecoder::new(zune_core::bytestream::ZCursor::new(slice));
                        if dec.decode_headers().is_ok() {
                            best = Some(slice);
                            i += slice.len();
                            continue;
                        }
                    }
        }
        i += 1;
    }

    best
}

fn extract_jpeg_until_eoi(buf: &[u8]) -> Option<&[u8]> {
    if buf.len() < 4 || buf[0] != 0xFF || buf[1] != 0xD8 {
        return None;
    }
    let mut pos = 2usize;
    while pos + 2 <= buf.len() {
        if buf[pos] != 0xFF {
            pos += 1;
            continue;
        }
        while pos < buf.len() && buf[pos] == 0xFF {
            pos += 1;
        }
        if pos >= buf.len() {
            return None;
        }
        let marker = buf[pos];
        pos += 1;
        if marker == 0xD9 {
            return Some(&buf[..pos]);
        }
        if marker == 0x00 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        if pos + 2 > buf.len() {
            return None;
        }
        let seg_len = u16::from_be_bytes([buf[pos], buf[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > buf.len() {
            return None;
        }
        pos += seg_len;
        if marker == 0xDA {
            while pos + 1 < buf.len() {
                if buf[pos] == 0xFF {
                    let next = buf[pos + 1];
                    if next == 0xD9 {
                        return Some(&buf[..pos + 2]);
                    }
                    if next != 0x00 && !(0xD0..=0xD7).contains(&next) && next != 0xFF {
                        break;
                    }
                }
                pos += 1;
            }
        }
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_file(tag: &str, ext: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "rawsuite_pick_rawprev_{tag}_{}_{}.{ext}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ))
    }

    #[test]
    fn format_shutter_handles_zero_fractions_and_whole_seconds() {
        assert_eq!(format_shutter(0, 250), "-");
        assert_eq!(format_shutter(1, 0), "-");
        assert_eq!(format_shutter(0, 0), "-");
        assert_eq!(format_shutter(250, 1), "250s");
        assert_eq!(format_shutter(2, 1), "2s");
        assert_eq!(format_shutter(3, 2), "1.5s");
        assert_eq!(format_shutter(5, 2), "2.5s");
        assert_eq!(format_shutter(1, 250), "1/250s");
        assert_eq!(format_shutter(2, 500), "1/250s");
        assert_eq!(format_shutter(3, 2 * 125), "1/83s");
    }

    #[test]
    fn extract_jpeg_until_eoi_walks_segments() {
        // SOI + APP0 segment (len includes its own 2 bytes) + EOI.
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        jpeg.extend_from_slice(b"JFIF\0");
        jpeg.extend_from_slice(&[0u8; 9]);
        jpeg.extend_from_slice(&[0xFF, 0xD9]);
        let slice = extract_jpeg_until_eoi(&jpeg).expect("complete jpeg");
        assert_eq!(slice, jpeg.as_slice());

        // Trailing garbage after EOI is excluded.
        let mut with_tail = jpeg.clone();
        with_tail.extend_from_slice(b"trailing");
        assert_eq!(
            extract_jpeg_until_eoi(&with_tail).unwrap(),
            jpeg.as_slice()
        );
    }

    #[test]
    fn extract_jpeg_until_eoi_handles_sos_stuffing_and_restart_markers() {
        let mut jpeg = vec![0xFF, 0xD8];
        // SOS segment: marker FF DA, length 6 (incl. length bytes), 4 payload.
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x06, 1, 2, 3, 4]);
        // Entropy data: stuffed FF00, restart FFD0, raw byte, then EOI.
        jpeg.extend_from_slice(&[0x11, 0xFF, 0x00, 0x22, 0xFF, 0xD0, 0x33, 0xFF, 0xD9]);
        let slice = extract_jpeg_until_eoi(&jpeg).expect("sos jpeg");
        assert_eq!(slice, jpeg.as_slice());

        // A bare stuffed byte in segment space must not end the scan early.
        let stuffed = [0xFF, 0xD8, 0xFF, 0x00, 0xFF, 0xD9];
        assert_eq!(extract_jpeg_until_eoi(&stuffed).unwrap(), &stuffed);
    }

    #[test]
    fn extract_jpeg_until_eoi_rejects_truncated_or_non_jpeg_buffers() {
        assert_eq!(extract_jpeg_until_eoi(&[]), None);
        assert_eq!(extract_jpeg_until_eoi(&[0xFF, 0xD8, 0xFF]), None);
        assert_eq!(extract_jpeg_until_eoi(b"not a jpeg at all"), None);
        // APP0 segment length running past the buffer end.
        let truncated = [0xFF, 0xD8, 0xFF, 0xE0, 0x01, 0x00, 0xAA];
        assert_eq!(extract_jpeg_until_eoi(&truncated), None);
        // Segment without any EOI before the buffer ends.
        let no_eoi = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0xAA, 0xBB];
        assert_eq!(extract_jpeg_until_eoi(&no_eoi), None);
        // Fill bytes (FF FF ...) before a marker are skipped.
        let padded = [0xFF, 0xD8, 0xFF, 0xFF, 0xFF, 0xD9];
        assert_eq!(extract_jpeg_until_eoi(&padded).unwrap(), &padded);
    }

    #[test]
    fn find_largest_embedded_jpeg_scan_returns_none_without_large_valid_jpeg() {
        assert_eq!(find_largest_embedded_jpeg_scan(&[]), None);
        assert_eq!(find_largest_embedded_jpeg_scan(b"no markers here"), None);
        // Structurally valid but far below the 24 KB acceptance threshold.
        let mut small = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        small.extend_from_slice(&[0u8; 14]);
        small.extend_from_slice(&[0xFF, 0xD9]);
        assert_eq!(find_largest_embedded_jpeg_scan(&small), None);
        // Fake SOI markers with junk segment lengths cannot produce a slice.
        let mut junk = vec![0u8; 4096];
        for i in (0..junk.len()).step_by(64) {
            junk[i] = 0xFF;
            junk[i + 1] = 0xD8;
            junk[i + 2] = 0xFF;
            junk[i + 3] = 0xE0;
        }
        assert_eq!(find_largest_embedded_jpeg_scan(&junk), None);
    }

    fn write_u16(buf: &mut [u8], off: usize, val: u16, le: bool) {
        let bytes = if le { val.to_le_bytes() } else { val.to_be_bytes() };
        buf[off..off + 2].copy_from_slice(&bytes);
    }

    fn write_u32(buf: &mut [u8], off: usize, val: u32, le: bool) {
        let bytes = if le { val.to_le_bytes() } else { val.to_be_bytes() };
        buf[off..off + 4].copy_from_slice(&bytes);
    }

    /// Builds a single-IFD TIFF header at offset 8 with the given entries.
    fn make_tiff_header(
        le: bool,
        entries: &[(u16, u16, u32, u32)],
        next_ifd: u32,
        total_len: usize,
    ) -> Vec<u8> {
        let mut buf = vec![0u8; total_len];
        if le {
            buf[0..4].copy_from_slice(&[0x49, 0x49, 0x2A, 0x00]);
        } else {
            buf[0..4].copy_from_slice(&[0x4D, 0x4D, 0x00, 0x2A]);
        }
        write_u32(&mut buf, 4, 8, le);
        write_u16(&mut buf, 8, entries.len() as u16, le);
        for (i, &(tag, ty, count, val)) in entries.iter().enumerate() {
            let off = 10 + i * 12;
            write_u16(&mut buf, off, tag, le);
            write_u16(&mut buf, off + 2, ty, le);
            write_u32(&mut buf, off + 4, count, le);
            write_u32(&mut buf, off + 8, val, le);
        }
        write_u32(&mut buf, 10 + entries.len() * 12, next_ifd, le);
        buf
    }

    #[test]
    fn collect_tiff_candidates_reads_le_jpeg_interchange_tags() {
        let header = make_tiff_header(
            true,
            &[(0x0201, 4, 1, 1000), (0x0202, 4, 1, 4096)],
            0,
            8192,
        );
        assert_eq!(collect_tiff_jpeg_candidates(&header, 8192), [(1000, 4096)]);
    }

    #[test]
    fn collect_tiff_candidates_reads_be_and_strip_tags() {
        let header = make_tiff_header(
            false,
            &[(0x0111, 4, 1, 2048), (0x0117, 4, 1, 8192)],
            0,
            16384,
        );
        assert_eq!(collect_tiff_jpeg_candidates(&header, 16384), [(2048, 8192)]);
    }

    #[test]
    fn collect_tiff_candidates_rejects_out_of_range_and_wrong_counts() {
        // Length below the 2048-byte floor.
        let too_small = make_tiff_header(
            true,
            &[(0x0201, 4, 1, 1000), (0x0202, 4, 1, 1024)],
            0,
            8192,
        );
        assert!(collect_tiff_jpeg_candidates(&too_small, 8192).is_empty());

        // Offset + length beyond EOF.
        let beyond = make_tiff_header(
            true,
            &[(0x0201, 4, 1, 7000), (0x0202, 4, 1, 4096)],
            0,
            8192,
        );
        assert!(collect_tiff_jpeg_candidates(&beyond, 8192).is_empty());

        // StripOffsets with count != 1 is not a single-strip candidate.
        let multi_strip = make_tiff_header(
            true,
            &[(0x0111, 4, 3, 2048), (0x0117, 4, 3, 8192)],
            0,
            16384,
        );
        assert!(collect_tiff_jpeg_candidates(&multi_strip, 16384).is_empty());

        // Missing the length tag -> no pair, no candidate.
        let unpaired = make_tiff_header(true, &[(0x0201, 4, 1, 1000)], 0, 8192);
        assert!(collect_tiff_jpeg_candidates(&unpaired, 8192).is_empty());
    }

    #[test]
    fn collect_tiff_candidates_rejects_bad_magic_and_short_headers() {
        assert!(collect_tiff_jpeg_candidates(&[], 8192).is_empty());
        assert!(collect_tiff_jpeg_candidates(&[0x49, 0x49], 8192).is_empty());
        let not_tiff = vec![0x55u8; 64];
        assert!(collect_tiff_jpeg_candidates(&not_tiff, 8192).is_empty());
        // Valid magic but the IFD offset points outside the header.
        let mut dangling = make_tiff_header(true, &[], 0, 64);
        write_u32(&mut dangling, 4, 10_000, true);
        assert!(collect_tiff_jpeg_candidates(&dangling, 8192).is_empty());
    }

    #[test]
    fn collect_tiff_candidates_follows_next_ifd_and_subifd_and_survives_loops() {
        // IFD0 (at 8) has no entries and chains to IFD1 at 14.
        let mut buf = make_tiff_header(true, &[], 14, 8192);
        // IFD1 at 14: JPEG interchange pair pointing at 1000/4096.
        write_u16(&mut buf, 14, 2, true);
        write_u16(&mut buf, 16, 0x0201, true);
        write_u16(&mut buf, 18, 4, true);
        write_u32(&mut buf, 20, 1, true);
        write_u32(&mut buf, 24, 1000, true);
        write_u16(&mut buf, 28, 0x0202, true);
        write_u16(&mut buf, 30, 4, true);
        write_u32(&mut buf, 32, 1, true);
        write_u32(&mut buf, 36, 4096, true);
        write_u32(&mut buf, 40, 0, true);
        assert_eq!(collect_tiff_jpeg_candidates(&buf, 8192), [(1000, 4096)]);

        // Self-looping next-IFD pointer must terminate via the visited set.
        let looping = make_tiff_header(true, &[], 8, 128);
        assert!(collect_tiff_jpeg_candidates(&looping, 8192).is_empty());

        // Exif SubIFD pointer (0x8769) is followed like a chained IFD.
        let mut sub = make_tiff_header(true, &[(0x8769, 4, 1, 100)], 0, 8192);
        write_u16(&mut sub, 100, 2, true);
        write_u16(&mut sub, 102, 0x0201, true);
        write_u16(&mut sub, 104, 4, true);
        write_u32(&mut sub, 106, 1, true);
        write_u32(&mut sub, 110, 2000, true);
        write_u16(&mut sub, 114, 0x0202, true);
        write_u16(&mut sub, 116, 4, true);
        write_u32(&mut sub, 118, 1, true);
        write_u32(&mut sub, 122, 3000, true);
        assert_eq!(collect_tiff_jpeg_candidates(&sub, 8192), [(2000, 3000)]);
    }

    #[test]
    fn detect_orientation_from_synthetic_exif_blob() {
        let make_blob = |orientation: u16| {
            let mut writer = exif::experimental::Writer::new();
            let field = exif::Field {
                tag: exif::Tag::Orientation,
                ifd_num: exif::In::PRIMARY,
                value: exif::Value::Short(vec![orientation]),
            };
            writer.push_field(&field);
            let mut cursor = std::io::Cursor::new(Vec::new());
            writer.write(&mut cursor, false).unwrap();
            cursor.into_inner()
        };
        assert_eq!(
            detect_raw_orientation_from_bytes(&make_blob(6)),
            Orientation::Rotate90
        );
        assert_eq!(
            detect_raw_orientation_from_bytes(&make_blob(3)),
            Orientation::Rotate180
        );
        assert_eq!(detect_raw_orientation_from_bytes(&[]), Orientation::Normal);
        assert_eq!(
            detect_raw_orientation_from_bytes(b"garbage garbage garbage"),
            Orientation::Normal
        );
    }

    #[test]
    fn read_exact_jpeg_at_enforces_bounds_and_magic() {
        let path = unique_temp_file("exact", "arw");
        let mut contents = vec![0u8; 8192];
        contents[100..103].copy_from_slice(&[0xFF, 0xD8, 0xFF]);
        contents[5000..5002].copy_from_slice(&[0xFF, 0xD8]);
        std::fs::write(&path, &contents).unwrap();
        let mut file = File::open(&path).unwrap();

        // Happy path: in-range length at a real JPEG SOI.
        let got = read_exact_jpeg_at(&mut file, 8192, 100, 2048).expect("valid slice");
        assert_eq!(got.len(), 2048);
        assert!(got.starts_with(&[0xFF, 0xD8, 0xFF]));

        // Length floor and ceiling.
        assert!(read_exact_jpeg_at(&mut file, 8192, 100, 2047).is_none());
        assert!(read_exact_jpeg_at(&mut file, 8192, 100, MAX_EMBEDDED_JPEG_BYTES + 1).is_none());
        // Offset+len beyond EOF.
        assert!(read_exact_jpeg_at(&mut file, 8192, 7000, 2048).is_none());
        // No SOI at the offset.
        assert!(read_exact_jpeg_at(&mut file, 8192, 200, 2048).is_none());

        drop(file);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn extract_embedded_jpeg_raf_container_and_failure_modes() {
        // Missing file and tiny file both yield None.
        let missing = unique_temp_file("raf_missing", "raf");
        assert!(extract_embedded_jpeg(&missing, EmbeddedJpegTarget::Largest).is_none());
        let tiny = unique_temp_file("raf_tiny", "raf");
        std::fs::write(&tiny, b"FUJIFILM").unwrap();
        assert!(extract_embedded_jpeg(&tiny, EmbeddedJpegTarget::Largest).is_none());
        let _ = std::fs::remove_file(&tiny);

        // Synthetic RAF: header + BE offset/length at 84/88 + JPEG payload.
        let path = unique_temp_file("raf_ok", "raf");
        let mut contents = vec![0u8; 200 + 3000];
        contents[0..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
        contents[84..88].copy_from_slice(&200u32.to_be_bytes());
        contents[88..92].copy_from_slice(&3000u32.to_be_bytes());
        contents[200..203].copy_from_slice(&[0xFF, 0xD8, 0xFF]);
        contents[200 + 2998..200 + 3000].copy_from_slice(&[0xFF, 0xD9]);
        std::fs::write(&path, &contents).unwrap();

        let extracted = extract_embedded_jpeg(&path, EmbeddedJpegTarget::FastThumb)
            .expect("RAF embedded jpeg");
        assert_eq!(extracted.jpeg_bytes.len(), 3000);
        assert_eq!(&extracted.jpeg_bytes[..3], &[0xFF, 0xD8, 0xFF]);
        assert_eq!(extracted.source_note, "RAF Embedded JPEG");
        assert_eq!(extracted.orientation, Orientation::Normal);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn extract_embedded_jpeg_raf_with_out_of_range_offset_falls_through_to_none() {
        let path = unique_temp_file("raf_oob", "raf");
        let mut contents = vec![0u8; 512];
        contents[0..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
        contents[84..88].copy_from_slice(&6000u32.to_be_bytes());
        contents[88..92].copy_from_slice(&3000u32.to_be_bytes());
        std::fs::write(&path, &contents).unwrap();
        assert!(extract_embedded_jpeg(&path, EmbeddedJpegTarget::Largest).is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn read_raw_exif_summary_missing_file_is_default() {
        let missing = unique_temp_file("exif_missing", "arw");
        let summary = read_raw_exif_summary(&missing);
        assert_eq!(summary.camera_model, None);
        assert_eq!(summary.orientation_tag, 0);
        assert!(summary.exif_fields.is_empty());
        assert_eq!(summary.focus_point, None);
    }

    #[test]
    fn is_jpeg_at_checks_seek_and_magic() {
        let path = unique_temp_file("isjpg", "arw");
        let mut contents = vec![0u8; 64];
        contents[10..13].copy_from_slice(&[0xFF, 0xD8, 0xFF]);
        std::fs::write(&path, &contents).unwrap();
        let mut file = File::open(&path).unwrap();
        assert!(is_jpeg_at(&mut file, 10));
        assert!(!is_jpeg_at(&mut file, 11));
        assert!(!is_jpeg_at(&mut file, 62));
        assert!(!is_jpeg_at(&mut file, 10_000));
        drop(file);
        let _ = std::fs::remove_file(&path);
    }
}
