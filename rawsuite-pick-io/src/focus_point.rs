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

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

    pub fn read_maker_note(exif: &Exif) -> Option<(&[u8], usize)> {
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
        let header_skip =
            if mn_bytes.starts_with(b"SONY DSC \0\0\0") || mn_bytes.starts_with(b"SONY CAM \0\0\0") {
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
                if data.len() >= 28
                    && let Some(fp) = parse_nikon_af_rect(data, 16, endian) {
                        return Some(fp);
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

    #[cfg(test)]
    mod tests {
        use super::super::tiff_reader::Endian;
        use super::parse_nikon_af_rect;

        fn af_data(le: bool, vals: [u16; 6]) -> Vec<u8> {
            let mut data = vec![0u8; 28];
            for (i, v) in vals.iter().enumerate() {
                let bytes = if le { v.to_le_bytes() } else { v.to_be_bytes() };
                data[16 + i * 2..18 + i * 2].copy_from_slice(&bytes);
            }
            data
        }

        #[test]
        fn parse_nikon_af_rect_valid_and_box_rules() {
            // 6000x4000 image, area at (3000, 2000) size 600x400.
            let data = af_data(true, [6000, 4000, 3000, 2000, 600, 400]);
            let fp = parse_nikon_af_rect(&data, 16, Endian::Little).expect("valid rect");
            assert!((fp.norm_x - 0.5).abs() < 1e-6);
            assert!((fp.norm_y - 0.5).abs() < 1e-6);
            assert_eq!(fp.box_w, Some(0.1));
            assert_eq!(fp.box_h, Some(0.1));

            // Big-endian variant parses identically.
            let be = af_data(false, [6000, 4000, 3000, 2000, 600, 400]);
            let fp = parse_nikon_af_rect(&be, 16, Endian::Big).expect("BE rect");
            assert!((fp.norm_x - 0.5).abs() < 1e-6);

            // Area covering the whole width yields no box width.
            let full_w = af_data(true, [6000, 4000, 3000, 2000, 6000, 400]);
            let fp = parse_nikon_af_rect(&full_w, 16, Endian::Little).expect("full width");
            assert_eq!(fp.box_w, None);
            assert_eq!(fp.box_h, Some(0.1));

            // Tiny positive area clamps the box to the 0.01 minimum.
            let tiny = af_data(true, [6000, 4000, 3000, 2000, 30, 20]);
            let fp = parse_nikon_af_rect(&tiny, 16, Endian::Little).expect("tiny area");
            assert_eq!(fp.box_w, Some(0.01));
            assert_eq!(fp.box_h, Some(0.01));
        }

        #[test]
        fn parse_nikon_af_rect_rejects_degenerate_inputs() {
            // Zero image dimensions.
            assert!(parse_nikon_af_rect(
                &af_data(true, [0, 4000, 10, 10, 10, 10]),
                16,
                Endian::Little
            )
            .is_none());
            // Area position at the origin (both zero) means "no AF point".
            assert!(parse_nikon_af_rect(
                &af_data(true, [6000, 4000, 0, 0, 600, 400]),
                16,
                Endian::Little
            )
            .is_none());
            // Area position beyond the image bounds.
            assert!(parse_nikon_af_rect(
                &af_data(true, [6000, 4000, 6001, 2000, 600, 400]),
                16,
                Endian::Little
            )
            .is_none());
            assert!(parse_nikon_af_rect(
                &af_data(true, [6000, 4000, 3000, 4001, 600, 400]),
                16,
                Endian::Little
            )
            .is_none());
            // Truncated buffer.
            assert!(parse_nikon_af_rect(&[0u8; 20], 16, Endian::Little).is_none());
            assert!(parse_nikon_af_rect(&[], 16, Endian::Big).is_none());
        }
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
    use super::tiff_reader::{Endian, detect_tiff_endian, iter_ifd, read_i16, read_raw_bytes, read_u16, read_u16_array, read_u32};
    use super::*;

    fn eps_eq(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-6
    }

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

    #[test]
    fn apply_orientation_covers_all_eight_orientations() {
        // Point (0.25, 0.40) with an asymmetric box (0.10 x 0.20). The
        // transpose family (5-8) swaps x/y and the box dimensions.
        let fp = FocusPoint {
            norm_x: 0.25,
            norm_y: 0.40,
            box_w: Some(0.10),
            box_h: Some(0.20),
        };
        let cases: [(Orientation, f32, f32, bool); 8] = [
            (Orientation::Normal, 0.25, 0.40, false),
            (Orientation::FlipHorizontal, 0.75, 0.40, false),
            (Orientation::Rotate180, 0.75, 0.60, false),
            (Orientation::FlipVertical, 0.25, 0.60, false),
            (Orientation::Transpose, 0.40, 0.25, true),
            (Orientation::Rotate90, 0.60, 0.25, true),
            (Orientation::Transverse, 0.60, 0.75, true),
            (Orientation::Rotate270, 0.40, 0.75, true),
        ];
        for (orientation, want_x, want_y, swap_box) in cases {
            let out = apply_orientation(fp, orientation);
            assert!(
                eps_eq(out.norm_x, want_x) && eps_eq(out.norm_y, want_y),
                "{orientation:?}: got ({}, {}), want ({want_x}, {want_y})",
                out.norm_x,
                out.norm_y
            );
            if swap_box {
                assert_eq!(out.box_w, Some(0.20), "{orientation:?} box_w must swap");
                assert_eq!(out.box_h, Some(0.10), "{orientation:?} box_h must swap");
            } else {
                assert_eq!(out.box_w, Some(0.10), "{orientation:?} box_w must not swap");
                assert_eq!(out.box_h, Some(0.20), "{orientation:?} box_h must not swap");
            }
        }
    }

    #[test]
    fn apply_orientation_clamps_input_and_preserves_missing_box() {
        let fp = FocusPoint {
            norm_x: 1.50,
            norm_y: -0.25,
            box_w: None,
            box_h: None,
        };
        let normal = apply_orientation(fp, Orientation::Normal);
        assert!(eps_eq(normal.norm_x, 1.0));
        assert!(eps_eq(normal.norm_y, 0.0));
        assert_eq!(normal.box_w, None);
        assert_eq!(normal.box_h, None);

        // Rotation happens after clamping into the unit square.
        let rotated = apply_orientation(fp, Orientation::Rotate180);
        assert!(eps_eq(rotated.norm_x, 0.0));
        assert!(eps_eq(rotated.norm_y, 1.0));
    }

    fn put_u16(buf: &mut [u8], off: usize, val: u16, le: bool) {
        let bytes = if le { val.to_le_bytes() } else { val.to_be_bytes() };
        buf[off..off + 2].copy_from_slice(&bytes);
    }

    fn put_u32(buf: &mut [u8], off: usize, val: u32, le: bool) {
        let bytes = if le { val.to_le_bytes() } else { val.to_be_bytes() };
        buf[off..off + 4].copy_from_slice(&bytes);
    }

    #[test]
    fn tiff_reader_endian_detection() {
        assert_eq!(detect_tiff_endian(b"II*\0rest"), Some(Endian::Little));
        assert_eq!(detect_tiff_endian(b"MM\0*rest"), Some(Endian::Big));
        assert_eq!(detect_tiff_endian(b"II"), None);
        assert_eq!(detect_tiff_endian(b""), None);
        assert_eq!(detect_tiff_endian(b"ZZZZ"), None);
    }

    #[test]
    fn tiff_reader_scalar_reads_respect_endianness_and_bounds() {
        let le_buf = [0x34u8, 0x12, 0x78, 0x56, 0xBC, 0x9A];
        assert_eq!(read_u16(&le_buf, 0, Endian::Little), Some(0x1234));
        assert_eq!(read_u16(&le_buf, 0, Endian::Big), Some(0x3412));
        assert_eq!(read_u32(&le_buf, 0, Endian::Little), Some(0x5678_1234));
        assert_eq!(read_u32(&le_buf, 0, Endian::Big), Some(0x3412_7856));
        assert_eq!(read_i16(&le_buf, 4, Endian::Little), Some(-0x6544));

        // Out-of-bounds reads return None instead of panicking.
        assert_eq!(read_u16(&le_buf, 5, Endian::Little), None);
        assert_eq!(read_u32(&le_buf, 3, Endian::Big), None);
        assert_eq!(read_u16(&le_buf, 10_000, Endian::Little), None);
        assert_eq!(read_u16(&[], 0, Endian::Little), None);
    }

    #[test]
    fn tiff_reader_iter_ifd_parses_entries_and_stops_at_truncation() {
        // LE IFD at offset 0: count=2, two 12-byte entries.
        let mut buf = vec![0u8; 64];
        put_u16(&mut buf, 0, 2, true);
        put_u16(&mut buf, 2, 0x2027, true);
        put_u16(&mut buf, 4, 3, true);
        put_u32(&mut buf, 6, 4, true);
        put_u32(&mut buf, 10, 0xDEAD_BEEF, true);
        put_u16(&mut buf, 14, 0x00B7, true);
        put_u16(&mut buf, 16, 4, true);
        put_u32(&mut buf, 18, 9, true);
        put_u32(&mut buf, 22, 128, true);

        let entries = iter_ifd(&buf, 0, Endian::Little);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].tag, 0x2027);
        assert_eq!(entries[0].field_type, 3);
        assert_eq!(entries[0].count, 4);
        assert_eq!(entries[0].value_or_offset, 0xDEAD_BEEF);
        assert_eq!(entries[0].value_bytes_offset, 10);
        assert_eq!(entries[1].tag, 0x00B7);
        assert_eq!(entries[1].value_or_offset, 128);

        // Same bytes read as BE produce byte-swapped fields (sanity that the
        // endian parameter is actually honored).
        let be = iter_ifd(&buf, 0, Endian::Big);
        assert_eq!(be[0].tag, 0x2720);

        // Truncated IFD: declared count runs past the buffer end.
        let mut short = vec![0u8; 16];
        put_u16(&mut short, 0, 5, true);
        assert_eq!(iter_ifd(&short, 0, Endian::Little).len(), 1);

        // Out-of-range IFD offset yields no entries.
        assert!(iter_ifd(&buf, 10_000, Endian::Little).is_empty());
        assert!(iter_ifd(&[], 0, Endian::Little).is_empty());
    }

    #[test]
    fn tiff_reader_read_u16_array_inline_offset_and_guards() {
        // Layout: IFD at 0 with one SHORT-array entry whose values are stored
        // inline (2 shorts = 4 bytes) and one LONG entry stored via offset.
        let mut buf = vec![0u8; 128];
        put_u16(&mut buf, 0, 2, true);
        // Entry 0: tag 1, type SHORT(3), count 2, inline values 11, 22.
        put_u16(&mut buf, 2, 1, true);
        put_u16(&mut buf, 4, 3, true);
        put_u32(&mut buf, 6, 2, true);
        put_u16(&mut buf, 10, 11, true);
        put_u16(&mut buf, 12, 22, true);
        // Entry 1: tag 2, type LONG(4), count 3, values at offset 100.
        put_u16(&mut buf, 14, 2, true);
        put_u16(&mut buf, 16, 4, true);
        put_u32(&mut buf, 18, 3, true);
        put_u32(&mut buf, 22, 100, true);
        put_u32(&mut buf, 100, 1000, true);
        put_u32(&mut buf, 104, 2000, true);
        put_u32(&mut buf, 108, 3000, true);

        let entries = iter_ifd(&buf, 0, Endian::Little);
        assert_eq!(
            read_u16_array(&buf, &entries[0], Endian::Little),
            Some(vec![11, 22])
        );
        assert_eq!(
            read_u16_array(&buf, &entries[1], Endian::Little),
            Some(vec![1000, 2000, 3000])
        );

        // Unsupported field type (BYTE=1) returns None.
        put_u16(&mut buf, 4, 1, true);
        let reparsed = iter_ifd(&buf, 0, Endian::Little);
        assert_eq!(read_u16_array(&buf, &reparsed[0], Endian::Little), None);

        // Offset pointing outside the buffer returns None.
        put_u32(&mut buf, 22, 10_000, true);
        let reparsed = iter_ifd(&buf, 0, Endian::Little);
        assert_eq!(read_u16_array(&buf, &reparsed[1], Endian::Little), None);

        // Count is capped at 64 elements: 64 LONGs need 256 bytes from
        // offset 100, which runs past this 128-byte buffer -> None.
        put_u32(&mut buf, 22, 100, true);
        put_u32(&mut buf, 18, 500, true);
        let reparsed = iter_ifd(&buf, 0, Endian::Little);
        assert_eq!(read_u16_array(&buf, &reparsed[1], Endian::Little), None);
    }

    #[test]
    fn tiff_reader_read_raw_bytes_inline_and_offset() {
        let entries = {
            let mut buf = vec![0u8; 64];
            put_u16(&mut buf, 0, 2, true);
            // Entry 0: count 3 (inline), entry 1: count 6 (via offset 40).
            put_u16(&mut buf, 2, 1, true);
            put_u16(&mut buf, 4, 1, true);
            put_u32(&mut buf, 6, 3, true);
            buf[10..13].copy_from_slice(b"abc");
            put_u16(&mut buf, 14, 2, true);
            put_u16(&mut buf, 16, 1, true);
            put_u32(&mut buf, 18, 6, true);
            put_u32(&mut buf, 22, 40, true);
            buf[40..46].copy_from_slice(b"abcdef");
            iter_ifd(&buf, 0, Endian::Little)
        };
        let mut buf = vec![0u8; 64];
        buf[10..13].copy_from_slice(b"abc");
        buf[40..46].copy_from_slice(b"abcdef");
        assert_eq!(read_raw_bytes(&buf, &entries[0]), Some(&b"abc"[..]));
        assert_eq!(read_raw_bytes(&buf, &entries[1]), Some(&b"abcdef"[..]));

        // Offset outside the buffer -> None.
        let mut buf2 = vec![0u8; 32];
        put_u32(&mut buf2, 22, 1000, true);
        // entries[1] has count 6 via offset field; emulate by direct struct is
        // not possible here, so out-of-range is covered via count overflow:
        let huge = super::tiff_reader::IfdEntry {
            tag: 9,
            field_type: 1,
            count: u32::MAX,
            value_or_offset: 0,
            value_bytes_offset: 0,
        };
        assert_eq!(read_raw_bytes(&buf2, &huge), None);
    }

    /// Builds a minimal parseable EXIF blob with the given PRIMARY fields.
    fn make_exif(fields: &[(exif::Tag, exif::Value)]) -> exif::Exif {
        let mut writer = exif::experimental::Writer::new();
        let owned: Vec<exif::Field> = fields
            .iter()
            .map(|(tag, value)| exif::Field {
                tag: *tag,
                ifd_num: exif::In::PRIMARY,
                value: value.clone(),
            })
            .collect();
        for field in &owned {
            writer.push_field(field);
        }
        let mut cursor = std::io::Cursor::new(Vec::new());
        writer.write(&mut cursor, false).unwrap();
        let bytes = cursor.into_inner();
        exif::Reader::new()
            .read_from_container(&mut std::io::Cursor::new(bytes))
            .expect("synthetic exif must parse")
    }

    #[test]
    fn standard_subject_area_four_value_and_diameter_forms() {
        let dims = [
            (exif::Tag::PixelXDimension, exif::Value::Long(vec![4000])),
            (exif::Tag::PixelYDimension, exif::Value::Long(vec![3000])),
        ];
        let mut fields4 = dims.to_vec();
        fields4.push((
            exif::Tag::SubjectArea,
            exif::Value::Short(vec![1000, 1500, 800, 600]),
        ));
        let exif = make_exif(&fields4);
        let fp = super::standard::extract_subject_area(&exif).expect("subject area");
        assert!(eps_eq(fp.norm_x, 0.25));
        assert!(eps_eq(fp.norm_y, 0.5));
        assert_eq!(fp.box_w, Some(0.2));
        assert_eq!(fp.box_h, Some(0.2));

        // Three-value form [x, y, diameter] applies the diameter to both axes.
        let mut fields2 = dims.to_vec();
        fields2.push((
            exif::Tag::SubjectArea,
            exif::Value::Short(vec![2000, 1500, 1000]),
        ));
        let exif = make_exif(&fields2);
        let fp = super::standard::extract_subject_area(&exif).expect("diameter form");
        assert!(eps_eq(fp.norm_x, 0.5) && eps_eq(fp.norm_y, 0.5));
        assert_eq!(fp.box_w, Some(0.25));
        assert!(fp.box_h.unwrap() > 0.33 && fp.box_h.unwrap() < 0.34);

        // Bare [x, y] form carries no box at all.
        let mut fields_xy = dims.to_vec();
        fields_xy.push((
            exif::Tag::SubjectArea,
            exif::Value::Short(vec![2000, 1500]),
        ));
        let exif = make_exif(&fields_xy);
        let fp = super::standard::extract_subject_area(&exif).expect("xy-only form");
        assert_eq!((fp.box_w, fp.box_h), (None, None));
    }

    #[test]
    fn standard_subject_area_requires_field_and_dimensions() {
        // No SubjectArea field.
        let no_area = make_exif(&[(
            exif::Tag::PixelXDimension,
            exif::Value::Long(vec![4000]),
        )]);
        assert!(super::standard::extract_subject_area(&no_area).is_none());

        // SubjectArea present but no pixel dimensions to normalize against.
        let no_dims = make_exif(&[(
            exif::Tag::SubjectArea,
            exif::Value::Short(vec![10, 10, 4, 4]),
        )]);
        assert!(super::standard::extract_subject_area(&no_dims).is_none());
    }

    #[test]
    fn extract_focus_point_without_any_source_returns_none() {
        let exif = make_exif(&[(
            exif::Tag::Make,
            exif::Value::Ascii(vec![b"UnknownMaker".to_vec()]),
        )]);
        assert!(extract_focus_point(&exif, 1).is_none());
        // Unknown orientation tags fall back to Normal inside from_u16, so a
        // missing focus point stays missing regardless of the tag value.
        assert!(extract_focus_point(&exif, 99).is_none());
    }
}
