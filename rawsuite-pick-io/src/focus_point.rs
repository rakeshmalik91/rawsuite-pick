//! Modular AF / focus-point extraction from standard EXIF and camera-maker MakerNotes.
//!
//! Each camera manufacturer (`sony`, `nikon`, `canon`, `fujifilm`) has its own isolated
//! handler module because MakerNote binary layouts, header prefixes, offset bases, and
//! tag IDs differ per maker. Standard EXIF `SubjectArea` (`0x9214`) is used as fallback.

use exif::{Exif, In, Tag};
use rawsuite_pick_core::model::{FocusPoint, Orientation};

/// Extracts an orientation-corrected normalized `FocusPoint` (`0.0..=1.0`) if present.
pub fn extract_focus_point(exif: &Exif, orientation_tag: u16) -> Option<FocusPoint> {
    let make_lower = exif
        .get_field(Tag::Make, In::PRIMARY)
        .map(|f| f.display_value().to_string().to_ascii_lowercase())
        .unwrap_or_default();

    let raw_fp = if make_lower.contains("sony") {
        sony::extract(exif)
    } else if make_lower.contains("nikon") {
        nikon::extract(exif)
    } else if make_lower.contains("canon") {
        canon::extract(exif)
    } else if make_lower.contains("fuji") {
        fujifilm::extract(exif)
    } else {
        None
    }
    .or_else(|| standard::extract_subject_area(exif))?;

    Some(apply_orientation(
        raw_fp,
        Orientation::from_u16(orientation_tag),
    ))
}

fn apply_orientation(fp: FocusPoint, orientation: Orientation) -> FocusPoint {
    let x = fp.norm_x.clamp(0.0, 1.0);
    let y = fp.norm_y.clamp(0.0, 1.0);
    let (nx, ny, swap_wh) = match orientation {
        Orientation::Normal => (x, y, false),
        Orientation::FlipHorizontal => (1.0 - x, y, false),
        Orientation::Rotate180 => (1.0 - x, 1.0 - y, false),
        Orientation::FlipVertical => (x, 1.0 - y, false),
        Orientation::Transpose => (y, x, true),
        Orientation::Rotate90 => (1.0 - y, x, true),
        Orientation::Transverse => (1.0 - y, 1.0 - x, true),
        Orientation::Rotate270 => (y, 1.0 - x, true),
    };
    let (box_w, box_h) = if swap_wh {
        (fp.box_h, fp.box_w)
    } else {
        (fp.box_w, fp.box_h)
    };
    FocusPoint {
        norm_x: nx,
        norm_y: ny,
        box_w,
        box_h,
    }
}

/// Shared binary helpers for parsing TIFF-like MakerNote IFDs safely without panics.
mod tiff_reader {
    use exif::{Exif, In, Tag, Value};

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum Endian {
        Little,
        Big,
    }

    pub fn detect_tiff_endian(buf: &[u8]) -> Option<Endian> {
        if buf.len() < 4 {
            return None;
        }
        match &buf[0..2] {
            b"II" => Some(Endian::Little),
            b"MM" => Some(Endian::Big),
            _ => None,
        }
    }

    pub fn read_u16(buf: &[u8], off: usize, endian: Endian) -> Option<u16> {
        let slice = buf.get(off..off + 2)?;
        let arr: [u8; 2] = slice.try_into().ok()?;
        Some(match endian {
            Endian::Little => u16::from_le_bytes(arr),
            Endian::Big => u16::from_be_bytes(arr),
        })
    }

    pub fn read_i16(buf: &[u8], off: usize, endian: Endian) -> Option<i16> {
        read_u16(buf, off, endian).map(|v| v as i16)
    }

    pub fn read_u32(buf: &[u8], off: usize, endian: Endian) -> Option<u32> {
        let slice = buf.get(off..off + 4)?;
        let arr: [u8; 4] = slice.try_into().ok()?;
        Some(match endian {
            Endian::Little => u32::from_le_bytes(arr),
            Endian::Big => u32::from_be_bytes(arr),
        })
    }

    pub fn read_maker_note<'a>(exif: &'a Exif) -> Option<(&'a [u8], usize)> {
        let field = exif.get_field(Tag::MakerNote, In::PRIMARY)?;
        if let Value::Undefined(ref bytes, tiff_offset) = field.value {
            Some((bytes.as_slice(), tiff_offset as usize))
        } else {
            None
        }
    }

    pub fn image_dimensions_from_exif(exif: &Exif) -> Option<(u32, u32)> {
        let w = exif
            .get_field(Tag::PixelXDimension, In::PRIMARY)
            .or_else(|| exif.get_field(Tag::ImageWidth, In::PRIMARY))
            .and_then(|f| f.value.get_uint(0));
        let h = exif
            .get_field(Tag::PixelYDimension, In::PRIMARY)
            .or_else(|| exif.get_field(Tag::ImageLength, In::PRIMARY))
            .and_then(|f| f.value.get_uint(0));
        match (w, h) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
            _ => None,
        }
    }

    pub struct IfdEntry {
        pub tag: u16,
        pub field_type: u16,
        pub count: u32,
        pub value_or_offset: u32,
        pub value_bytes_offset: usize,
    }

    pub fn iter_ifd(buf: &[u8], ifd_offset: usize, endian: Endian) -> Vec<IfdEntry> {
        let Some(num_entries) = read_u16(buf, ifd_offset, endian) else {
            return Vec::new();
        };
        let cap = (num_entries as usize).min(256);
        let mut out = Vec::with_capacity(cap);
        for i in 0..cap {
            let entry_off = ifd_offset + 2 + i * 12;
            if entry_off + 12 > buf.len() {
                break;
            }
            let Some(tag) = read_u16(buf, entry_off, endian) else {
                break;
            };
            let Some(field_type) = read_u16(buf, entry_off + 2, endian) else {
                break;
            };
            let Some(count) = read_u32(buf, entry_off + 4, endian) else {
                break;
            };
            let Some(value_or_offset) = read_u32(buf, entry_off + 8, endian) else {
                break;
            };
            out.push(IfdEntry {
                tag,
                field_type,
                count,
                value_or_offset,
                value_bytes_offset: entry_off + 8,
            });
        }
        out
    }

    pub fn read_u16_array(buf: &[u8], entry: &IfdEntry, endian: Endian) -> Option<Vec<u16>> {
        // TIFF type 3 = SHORT (2 bytes), type 4 = LONG (4 bytes)
        let elem_size = match entry.field_type {
            3 => 2usize,
            4 => 4usize,
            _ => return None,
        };
        let count = (entry.count as usize).min(64);
        let total_bytes = count.checked_mul(elem_size)?;
        let data_off = if total_bytes <= 4 {
            entry.value_bytes_offset
        } else {
            entry.value_or_offset as usize
        };
        if data_off + total_bytes > buf.len() {
            return None;
        }
        let mut vals = Vec::with_capacity(count);
        for i in 0..count {
            let off = data_off + i * elem_size;
            if elem_size == 2 {
                vals.push(read_u16(buf, off, endian)?);
            } else {
                vals.push(read_u32(buf, off, endian)? as u16);
            }
        }
        Some(vals)
    }

    pub fn read_raw_bytes<'a>(buf: &'a [u8], entry: &IfdEntry) -> Option<&'a [u8]> {
        let count = entry.count as usize;
        let data_off = if count <= 4 {
            entry.value_bytes_offset
        } else {
            entry.value_or_offset as usize
        };
        buf.get(data_off..data_off.checked_add(count)?)
    }
}

/// Sony ARW / JPEG MakerNote handler (`FocusLocation` tag `0x2027`).
pub mod sony {
    use super::tiff_reader::{detect_tiff_endian, iter_ifd, read_maker_note, read_u16_array};
    use exif::Exif;
    use rawsuite_pick_core::model::FocusPoint;

    const TAG_FOCUS_LOCATION: u16 = 0x2027;

    pub fn extract(exif: &Exif) -> Option<FocusPoint> {
        let tiff_buf = exif.buf();
        let endian = detect_tiff_endian(tiff_buf)?;
        let (mn_bytes, mn_tiff_offset) = read_maker_note(exif)?;

        // Sony MakerNotes typically start with "SONY DSC \0\0\0" (12 bytes) before the IFD,
        // or directly with the IFD on older models. Offsets are relative to `tiff_buf`.
        let header_skip = if mn_bytes.starts_with(b"SONY DSC \0\0\0") {
            12
        } else if mn_bytes.starts_with(b"SONY CAM \0\0\0") {
            12
        } else {
            0
        };

        let ifd_off = mn_tiff_offset + header_skip;
        for entry in iter_ifd(tiff_buf, ifd_off, endian) {
            if entry.tag == TAG_FOCUS_LOCATION {
                let vals = read_u16_array(tiff_buf, &entry, endian)?;
                if vals.len() >= 4 {
                    let frame_w = vals[0] as f32;
                    let frame_h = vals[1] as f32;
                    let fx = vals[2] as f32;
                    let fy = vals[3] as f32;
                    if frame_w > 0.0 && frame_h > 0.0 && (vals[2] > 0 || vals[3] > 0) {
                        return Some(FocusPoint {
                            norm_x: (fx / frame_w).clamp(0.0, 1.0),
                            norm_y: (fy / frame_h).clamp(0.0, 1.0),
                            box_w: None,
                            box_h: None,
                        });
                    }
                }
            }
        }
        None
    }
}

/// Nikon NEF / JPEG MakerNote handler (`AFInfo2` tag `0x00B7`).
pub mod nikon {
    use super::tiff_reader::{
        Endian, detect_tiff_endian, iter_ifd, read_maker_note, read_raw_bytes, read_u16, read_u32,
    };
    use exif::Exif;
    use rawsuite_pick_core::model::FocusPoint;

    const TAG_AF_INFO_2: u16 = 0x00B7;

    pub fn extract(exif: &Exif) -> Option<FocusPoint> {
        let (mn_bytes, _) = read_maker_note(exif)?;
        // Nikon v3 MakerNote: "Nikon\0" (6) + version (2) + pad (2) + embedded TIFF header
        if mn_bytes.len() < 18 || !mn_bytes.starts_with(b"Nikon\0") {
            return None;
        }
        let tiff_sub = &mn_bytes[10..];
        let endian = detect_tiff_endian(tiff_sub)?;
        let ifd_off = read_u32(tiff_sub, 4, endian)? as usize;

        for entry in iter_ifd(tiff_sub, ifd_off, endian) {
            if entry.tag == TAG_AF_INFO_2 {
                let data = read_raw_bytes(tiff_sub, &entry)?;
                // AFInfo2 version "0100" / "0101" / "0200" (Z/DSLR):
                // Bytes 0..4: version ASCII, ContrastDetectAF at 4, AFAreaMode at 5,
                // PhaseDetectAF at 6, PrimaryAFPoint at 7, AFPointsUsed at 8..16,
                // then at offset 16 (version 0100) or 18 (some variants):
                // AFImageWidth (u16), AFImageHeight (u16), AFAreaXPosition (u16),
                // AFAreaYPosition (u16), AFAreaWidth (u16), AFAreaHeight (u16).
                if data.len() >= 28 {
                    if let Some(fp) = parse_nikon_af_rect(data, 16, endian) {
                        return Some(fp);
                    }
                }
            }
        }
        None
    }

    fn parse_nikon_af_rect(data: &[u8], off: usize, endian: Endian) -> Option<FocusPoint> {
        let img_w = read_u16(data, off, endian)? as f32;
        let img_h = read_u16(data, off + 2, endian)? as f32;
        let area_x = read_u16(data, off + 4, endian)? as f32;
        let area_y = read_u16(data, off + 6, endian)? as f32;
        let area_w = read_u16(data, off + 8, endian)? as f32;
        let area_h = read_u16(data, off + 10, endian)? as f32;
        if img_w <= 0.0 || img_h <= 0.0 || (area_x <= 0.0 && area_y <= 0.0) {
            return None;
        }
        if area_x > img_w || area_y > img_h {
            return None;
        }
        Some(FocusPoint {
            norm_x: (area_x / img_w).clamp(0.0, 1.0),
            norm_y: (area_y / img_h).clamp(0.0, 1.0),
            box_w: if area_w > 0.0 && area_w < img_w {
                Some((area_w / img_w).clamp(0.01, 0.5))
            } else {
                None
            },
            box_h: if area_h > 0.0 && area_h < img_h {
                Some((area_h / img_h).clamp(0.01, 0.5))
            } else {
                None
            },
        })
    }
}

/// Canon CR2 / CR3 / JPEG MakerNote handler (`AFInfo` / `AFInfo2` / `AFInfo3`).
pub mod canon {
    use super::tiff_reader::{
        detect_tiff_endian, iter_ifd, read_i16, read_maker_note, read_u16, read_u16_array,
    };
    use exif::Exif;
    use rawsuite_pick_core::model::FocusPoint;

    const TAG_AF_INFO: u16 = 0x0012;
    const TAG_AF_INFO_2: u16 = 0x0026;
    const TAG_AF_INFO_3: u16 = 0x003C;

    pub fn extract(exif: &Exif) -> Option<FocusPoint> {
        let tiff_buf = exif.buf();
        let endian = detect_tiff_endian(tiff_buf)?;
        let (_, mn_tiff_offset) = read_maker_note(exif)?;

        for entry in iter_ifd(tiff_buf, mn_tiff_offset, endian) {
            if matches!(entry.tag, TAG_AF_INFO | TAG_AF_INFO_2 | TAG_AF_INFO_3) {
                let vals = read_u16_array(tiff_buf, &entry, endian)?;
                // Canon AFInfo2/3 layout (array of i16/u16):
                // [0] NumAFPoints, [1] ValidAFPoints, [2] CanonImageWidth, [3] CanonImageHeight,
                // [4] AFImageWidth, [5] AFImageHeight, ...
                // For AFInfo2/3: [6] AFAreaMode, [7] NumAFPoints, ...
                // Then arrays of AFAreaWidths[n], AFAreaHeights[n], AFAreaXPositions[n], AFAreaYPositions[n],
                // followed by AFPointsInFocus bitmask.
                if vals.len() >= 12 {
                    let valid = vals[1] as usize;
                    let af_w = vals[4] as f32;
                    let af_h = vals[5] as f32;
                    if valid > 0 && valid <= 64 && af_w > 0.0 && af_h > 0.0 {
                        // In AFInfo2 (0x0026) / AFInfo3 (0x003C), arrays start around index 8.
                        let base = 8usize;
                        let widths_off = base;
                        let heights_off = base + valid;
                        let x_off = base + valid * 2;
                        let y_off = base + valid * 3;
                        if y_off + valid <= vals.len() {
                            // Use first active point (center-relative signed coordinates in Canon AFInfo)
                            let raw_bytes_start = entry.value_or_offset as usize;
                            if raw_bytes_start + (y_off + 1) * 2 <= tiff_buf.len() {
                                let cx =
                                    read_i16(tiff_buf, raw_bytes_start + x_off * 2, endian)? as f32;
                                let cy =
                                    read_i16(tiff_buf, raw_bytes_start + y_off * 2, endian)? as f32;
                                let bw =
                                    read_u16(tiff_buf, raw_bytes_start + widths_off * 2, endian)?
                                        as f32;
                                let bh =
                                    read_u16(tiff_buf, raw_bytes_start + heights_off * 2, endian)?
                                        as f32;
                                return Some(FocusPoint {
                                    norm_x: (0.5 + cx / af_w).clamp(0.0, 1.0),
                                    norm_y: (0.5 - cy / af_h).clamp(0.0, 1.0),
                                    box_w: if bw > 0.0 && bw < af_w {
                                        Some((bw / af_w).clamp(0.01, 0.5))
                                    } else {
                                        None
                                    },
                                    box_h: if bh > 0.0 && bh < af_h {
                                        Some((bh / af_h).clamp(0.01, 0.5))
                                    } else {
                                        None
                                    },
                                });
                            }
                        }
                    }
                }
            }
        }
        None
    }
}

/// Fujifilm RAF / JPEG MakerNote handler (`FocusPixel` tag `0x1023`).
pub mod fujifilm {
    use super::tiff_reader::{
        Endian, image_dimensions_from_exif, iter_ifd, read_maker_note, read_u16_array, read_u32,
    };
    use exif::Exif;
    use rawsuite_pick_core::model::FocusPoint;

    const TAG_FOCUS_PIXEL: u16 = 0x1023;

    pub fn extract(exif: &Exif) -> Option<FocusPoint> {
        let (mn_bytes, _) = read_maker_note(exif)?;
        if mn_bytes.len() < 12 || !mn_bytes.starts_with(b"FUJIFILM") {
            return None;
        }
        let endian = Endian::Little;
        let ifd_off = read_u32(mn_bytes, 8, endian)? as usize;
        let (img_w, img_h) = image_dimensions_from_exif(exif)?;

        for entry in iter_ifd(mn_bytes, ifd_off, endian) {
            if entry.tag == TAG_FOCUS_PIXEL {
                let vals = read_u16_array(mn_bytes, &entry, endian)?;
                if vals.len() >= 2 {
                    let fx = vals[0] as f32;
                    let fy = vals[1] as f32;
                    if fx > 0.0 || fy > 0.0 {
                        return Some(FocusPoint {
                            norm_x: (fx / img_w as f32).clamp(0.0, 1.0),
                            norm_y: (fy / img_h as f32).clamp(0.0, 1.0),
                            box_w: None,
                            box_h: None,
                        });
                    }
                }
            }
        }
        None
    }
}

/// Standard EXIF `SubjectArea` (`0x9214`) fallback (Apple, Leica, Pentax, standard JPEGs).
pub mod standard {
    use super::tiff_reader::image_dimensions_from_exif;
    use exif::{Exif, In, Tag};
    use rawsuite_pick_core::model::FocusPoint;

    pub fn extract_subject_area(exif: &Exif) -> Option<FocusPoint> {
        let field = exif.get_field(Tag::SubjectArea, In::PRIMARY)?;
        let (img_w, img_h) = image_dimensions_from_exif(exif)?;
        let iw = img_w as f32;
        let ih = img_h as f32;

        let x = field.value.get_uint(0)? as f32;
        let y = field.value.get_uint(1)? as f32;
        let v2 = field.value.get_uint(2).map(|v| v as f32);
        let v3 = field.value.get_uint(3).map(|v| v as f32);

        let (box_w, box_h) = match (v2, v3) {
            (Some(w), Some(h)) if w > 0.0 && h > 0.0 => (
                Some((w / iw).clamp(0.01, 0.5)),
                Some((h / ih).clamp(0.01, 0.5)),
            ),
            (Some(diam), None) if diam > 0.0 => (
                Some((diam / iw).clamp(0.01, 0.5)),
                Some((diam / ih).clamp(0.01, 0.5)),
            ),
            _ => (None, None),
        };

        Some(FocusPoint {
            norm_x: (x / iw).clamp(0.0, 1.0),
            norm_y: (y / ih).clamp(0.0, 1.0),
            box_w,
            box_h,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_orientation_rotates_focus_point_accurately() {
        let fp = FocusPoint {
            norm_x: 0.25,
            norm_y: 0.40,
            box_w: Some(0.10),
            box_h: Some(0.20),
        };
        let r90 = apply_orientation(fp, Orientation::Rotate90);
        assert!((r90.norm_x - 0.60).abs() < 1e-5);
        assert!((r90.norm_y - 0.25).abs() < 1e-5);
        assert_eq!(r90.box_w, Some(0.20));
        assert_eq!(r90.box_h, Some(0.10));

        let r180 = apply_orientation(fp, Orientation::Rotate180);
        assert!((r180.norm_x - 0.75).abs() < 1e-5);
        assert!((r180.norm_y - 0.60).abs() < 1e-5);
    }
}
