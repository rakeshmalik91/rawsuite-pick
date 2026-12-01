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

        if let Some((offset, len)) = chosen {
            if let Some(jpeg_bytes) = read_exact_jpeg_at(&mut file, file_len, offset, len) {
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
    if len < 2048 || len > MAX_EMBEDDED_JPEG_BYTES || offset.checked_add(len)? > file_len {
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
    if let Ok(exif) = exif::Reader::new().read_from_container(&mut cursor) {
        if let Some(field) = exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY) {
            if let Some(val) = field.value.get_uint(0) {
                return Orientation::from_u16(val as u16);
            }
        }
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
            if let (Some(off), Some(len)) = (o, l) {
                if len >= 2048
                    && len <= MAX_EMBEDDED_JPEG_BYTES
                    && off.checked_add(len).is_some_and(|end| end <= file_len)
                {
                    out.push((off, len));
                }
            }
        }

        let next_ifd_ptr = ifd_off + 2 + count * 12;
        if let Some(next_off) = read_u32(next_ifd_ptr) {
            if next_off != 0 {
                stack.push(next_off as usize);
            }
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
            if matches!(marker, 0xE0..=0xEF | 0xDB | 0xC4 | 0xC0 | 0xC2) {
                if let Some(slice) = extract_jpeg_until_eoi(&data[i..]) {
                    if slice.len() > 24 * 1024 && best.map_or(true, |b| slice.len() > b.len()) {
                        let mut dec =
                            zune_jpeg::JpegDecoder::new(zune_core::bytestream::ZCursor::new(slice));
                        if dec.decode_headers().is_ok() {
                            best = Some(slice);
                            i += slice.len();
                            continue;
                        }
                    }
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
    while pos + 4 <= buf.len() {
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
