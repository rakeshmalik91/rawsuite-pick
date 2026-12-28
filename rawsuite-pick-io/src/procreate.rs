//! Pure-Rust full-resolution decoder for Apple Procreate (`.procreate`) documents.
//!
//! Reads `Document.archive` (Apple `bplist00` `NSKeyedArchiver`), extracts the
//! pre-composited `<composite.UUID>/<col>~<row>.chunk` LZO1X-1 RGBA tiles,
//! assembles the full-resolution canvas, and applies Procreate orientation and
//! flip flags. Zero extra crate dependencies required.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use flate2::read::DeflateDecoder;
use image::{DynamicImage, RgbaImage, imageops};

/// Decoded Procreate document metadata extracted from `Document.archive`.
#[derive(Debug, Clone)]
pub struct ProcreateMeta {
    pub width: u32,
    pub height: u32,
    pub tile_size: u32,
    pub orientation: i64,
    pub flipped_h: bool,
    pub flipped_v: bool,
    pub composite_uuid: String,
}

/// Decodes a `.procreate` archive at full resolution from its `composite`
/// LZO1X tile layer.
pub fn decode_procreate(path: &Path) -> Result<DynamicImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Open error: {e}"))?;
    decode_procreate_bytes(&bytes)
}

/// Decodes a `.procreate` archive from raw bytes at full resolution.
pub fn decode_procreate_bytes(bytes: &[u8]) -> Result<DynamicImage, String> {
    let entries = parse_zip_entries(bytes)?;
    let archive_entry = entries
        .get("document.archive")
        .ok_or_else(|| "Missing Document.archive in .procreate".to_string())?;
    let archive_bytes = extract_zip_entry(bytes, archive_entry)?;
    let meta = parse_document_archive(&archive_bytes)?;

    let prefix = format!("{}/", meta.composite_uuid.to_ascii_lowercase());
    let tile_size = meta.tile_size.max(1);
    let mut canvas = RgbaImage::new(meta.width, meta.height);
    let mut found_chunks = 0usize;

    for (name_lc, entry) in &entries {
        let Some(rest) = name_lc.strip_prefix(&prefix) else {
            continue;
        };
        let (coords, is_lz4) = if let Some(c) = rest.strip_suffix(".chunk") {
            (c, false)
        } else if let Some(c) = rest.strip_suffix(".lz4") {
            (c, true)
        } else {
            continue;
        };
        let Some((col_s, row_s)) = coords.split_once('~') else {
            continue;
        };
        let (Ok(col), Ok(row)) = (col_s.parse::<u32>(), row_s.parse::<u32>()) else {
            continue;
        };
        let x0 = col.saturating_mul(tile_size);
        let y0 = row.saturating_mul(tile_size);
        if x0 >= meta.width || y0 >= meta.height {
            continue;
        }
        let tile_w = tile_size.min(meta.width - x0);
        let tile_h = tile_size.min(meta.height - y0);
        let expected = (tile_w as usize) * (tile_h as usize) * 4;

        let raw_chunk = extract_zip_entry(bytes, entry)?;
        let pixels = if raw_chunk.len() == expected && !is_lz4 {
            raw_chunk
        } else if is_lz4 {
            apple_lz4_decompress(&raw_chunk, expected)?
        } else {
            lzo1x_decompress(&raw_chunk, expected)?
        };
        if pixels.len() < expected {
            return Err(format!(
                "Procreate chunk {col}~{row} too short: got {} bytes, expected {expected}",
                pixels.len()
            ));
        }

        // Procreate stores tile pixel rows bottom-to-top inside each chunk, and
        // chunk row 0 sits at the bottom of the canvas.
        let canvas_w = meta.width as usize;
        let canvas_buf = canvas.as_mut();
        for ty in 0..tile_h {
            let src_y = ty as usize;
            let dst_y = (meta.height - 1).saturating_sub(y0 + ty) as usize;
            let src_off = src_y * (tile_w as usize) * 4;
            let dst_off = (dst_y * canvas_w + x0 as usize) * 4;
            let row_bytes = (tile_w as usize) * 4;
            canvas_buf[dst_off..dst_off + row_bytes]
                .copy_from_slice(&pixels[src_off..src_off + row_bytes]);
        }
        found_chunks += 1;
    }

    if found_chunks == 0 {
        return Err(format!(
            "No composite tile chunks found for UUID {}",
            meta.composite_uuid
        ));
    }

    // Procreate stores premultiplied RGBA; un-premultiply so colors and
    // transparency render identically to procreate_to_jpg.py.
    for px in canvas.as_mut().as_chunks_mut::<4>().0 {
        let a = px[3];
        if a > 0 && a < 255 {
            let af = a as f32 / 255.0;
            px[0] = ((px[0] as f32 / af).round().clamp(0.0, 255.0)) as u8;
            px[1] = ((px[1] as f32 / af).round().clamp(0.0, 255.0)) as u8;
            px[2] = ((px[2] as f32 / af).round().clamp(0.0, 255.0)) as u8;
        }
    }

    let mut img = DynamicImage::ImageRgba8(canvas);
    if meta.flipped_h {
        img = DynamicImage::ImageRgba8(imageops::flip_horizontal(&img));
    }
    if meta.flipped_v {
        img = DynamicImage::ImageRgba8(imageops::flip_vertical(&img));
    }
    img = match meta.orientation {
        2 => DynamicImage::ImageRgba8(imageops::rotate180(&img)),
        3 => DynamicImage::ImageRgba8(imageops::rotate270(&img)),
        4 => DynamicImage::ImageRgba8(imageops::rotate90(&img)),
        _ => img,
    };
    Ok(img)
}

// ---------------------------------------------------------------------------
// Minimal ZIP central-directory reader
// ---------------------------------------------------------------------------

struct ZipEntry {
    method: u16,
    comp_size: u32,
    local_off: usize,
}

fn parse_zip_entries(bytes: &[u8]) -> Result<HashMap<String, ZipEntry>, String> {
    let min_eocd = bytes.len().saturating_sub(65_557);
    let eocd_pos = (min_eocd..=bytes.len().saturating_sub(22))
        .rev()
        .find(|&p| bytes[p..p + 4] == [0x50, 0x4B, 0x05, 0x06])
        .ok_or_else(|| "Invalid ZIP container (missing EOCD)".to_string())?;
    let cd_offset = u32::from_le_bytes(bytes[eocd_pos + 16..eocd_pos + 20].try_into().unwrap()) as usize;
    let cd_size = u32::from_le_bytes(bytes[eocd_pos + 12..eocd_pos + 16].try_into().unwrap()) as usize;
    let cd_end = cd_offset.saturating_add(cd_size).min(bytes.len());
    let mut pos = cd_offset;
    let mut map = HashMap::new();
    while pos + 46 <= cd_end && bytes[pos..pos + 4] == [0x50, 0x4B, 0x01, 0x02] {
        let method = u16::from_le_bytes(bytes[pos + 10..pos + 12].try_into().unwrap());
        let comp_size = u32::from_le_bytes(bytes[pos + 20..pos + 24].try_into().unwrap());
        let name_len = u16::from_le_bytes(bytes[pos + 28..pos + 30].try_into().unwrap()) as usize;
        let extra_len = u16::from_le_bytes(bytes[pos + 30..pos + 32].try_into().unwrap()) as usize;
        let comment_len = u16::from_le_bytes(bytes[pos + 32..pos + 34].try_into().unwrap()) as usize;
        let local_off = u32::from_le_bytes(bytes[pos + 42..pos + 46].try_into().unwrap()) as usize;
        let name_start = pos + 46;
        let name_end = (name_start + name_len).min(cd_end);
        let name_lc = String::from_utf8_lossy(&bytes[name_start..name_end]).to_ascii_lowercase();
        map.insert(
            name_lc,
            ZipEntry {
                method,
                comp_size,
                local_off,
            },
        );
        pos = name_end + extra_len + comment_len;
    }
    Ok(map)
}

fn extract_zip_entry(bytes: &[u8], entry: &ZipEntry) -> Result<Vec<u8>, String> {
    let off = entry.local_off;
    if off + 30 > bytes.len() || bytes[off..off + 4] != [0x50, 0x4B, 0x03, 0x04] {
        return Err("Invalid ZIP local file header".to_string());
    }
    let name_len = u16::from_le_bytes(bytes[off + 26..off + 28].try_into().unwrap()) as usize;
    let extra_len = u16::from_le_bytes(bytes[off + 28..off + 30].try_into().unwrap()) as usize;
    let data_start = off + 30 + name_len + extra_len;
    let data_end = data_start
        .checked_add(entry.comp_size as usize)
        .filter(|&e| e <= bytes.len())
        .ok_or_else(|| "Truncated ZIP entry".to_string())?;
    let raw = &bytes[data_start..data_end];
    match entry.method {
        0 => Ok(raw.to_vec()),
        8 => {
            let mut out = Vec::new();
            DeflateDecoder::new(raw)
                .read_to_end(&mut out)
                .map_err(|e| format!("ZIP inflate error: {e}"))?;
            Ok(out)
        }
        m => Err(format!("Unsupported ZIP compression method {m}")),
    }
}

// ---------------------------------------------------------------------------
// Minimal pure-Rust Apple LZ4 (`bv41` / `bv4-` / `bv4$`) decompressor
// ---------------------------------------------------------------------------

fn apple_lz4_decompress(data: &[u8], expected_size: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(expected_size);
    let mut offset = 0usize;
    while offset + 4 <= data.len() {
        let header = &data[offset..offset + 4];
        if header == b"bv41" {
            if offset + 12 > data.len() {
                return Err("Apple LZ4 truncated bv41 header".to_string());
            }
            let uncomp_size = u32::from_le_bytes(data[offset + 4..offset + 8].try_into().unwrap()) as usize;
            let comp_size = u32::from_le_bytes(data[offset + 8..offset + 12].try_into().unwrap()) as usize;
            let start = offset + 12;
            let end = start
                .checked_add(comp_size)
                .filter(|&e| e <= data.len())
                .ok_or_else(|| "Apple LZ4 truncated bv41 payload".to_string())?;
            lz4_block_decompress_into(&data[start..end], uncomp_size, &mut out)?;
            offset = end;
            if out.len() >= expected_size {
                break;
            }
        } else if header == b"bv4-" {
            if offset + 12 > data.len() {
                return Err("Apple LZ4 truncated bv4- header".to_string());
            }
            let comp_size = u32::from_le_bytes(data[offset + 8..offset + 12].try_into().unwrap()) as usize;
            let start = offset + 12;
            let end = start
                .checked_add(comp_size)
                .filter(|&e| e <= data.len())
                .ok_or_else(|| "Apple LZ4 truncated bv4- payload".to_string())?;
            out.extend_from_slice(&data[start..end]);
            offset = end;
            if out.len() >= expected_size {
                break;
            }
        } else if header == b"bv4$" {
            break;
        } else {
            return Err(format!("Apple LZ4 unknown block header at offset {offset}"));
        }
    }
    out.truncate(expected_size);
    Ok(out)
}

/// Decompresses a single raw LZ4 block directly into `out`, allowing match
/// offsets to reference previously decoded bytes in `out` (dictionary chaining).
fn lz4_block_decompress_into(src: &[u8], expected_len: usize, out: &mut Vec<u8>) -> Result<(), String> {
    let target_len = out.len().saturating_add(expected_len);
    let mut ip = 0usize;
    while ip < src.len() {
        let token = src[ip];
        ip += 1;
        let mut lit_len = (token >> 4) as usize;
        if lit_len == 15 {
            loop {
                if ip >= src.len() {
                    return Err("LZ4 truncated literal length".to_string());
                }
                let b = src[ip] as usize;
                ip += 1;
                lit_len += b;
                if b != 255 {
                    break;
                }
            }
        }
        if ip + lit_len > src.len() {
            return Err("LZ4 truncated literals".to_string());
        }
        out.extend_from_slice(&src[ip..ip + lit_len]);
        ip += lit_len;
        if ip >= src.len() || out.len() >= target_len {
            break;
        }
        if ip + 2 > src.len() {
            return Err("LZ4 truncated match offset".to_string());
        }
        let dist = u16::from_le_bytes([src[ip], src[ip + 1]]) as usize;
        ip += 2;
        if dist == 0 || dist > out.len() {
            return Err(format!("LZ4 invalid match offset {dist} (out={})", out.len()));
        }
        let mut match_len = (token & 0x0f) as usize + 4;
        if (token & 0x0f) == 15 {
            loop {
                if ip >= src.len() {
                    return Err("LZ4 truncated match length".to_string());
                }
                let b = src[ip] as usize;
                ip += 1;
                match_len += b;
                if b != 255 {
                    break;
                }
            }
        }
        let m_pos = out.len() - dist;
        for i in 0..match_len {
            let b = out[m_pos + i];
            out.push(b);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Minimal pure-Rust LZO1X-1 decompressor
// ---------------------------------------------------------------------------

fn lzo1x_decompress(src: &[u8], max_out: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(max_out);
    let mut ip = 0usize;
    let n = src.len();
    if n == 0 {
        return Ok(out);
    }
    let mut state: usize = 0;

    if src[ip] > 17 {
        let t = (src[ip] - 17) as usize;
        ip += 1;
        if ip + t > n {
            return Err("LZO1X truncated initial literal".to_string());
        }
        out.extend_from_slice(&src[ip..ip + t]);
        ip += t;
        state = t;
    }

    while ip < n {
        let mut t = src[ip] as usize;
        ip += 1;
        let (m_pos, m_len, trailing): (usize, usize, usize);
        if t < 16 {
            if state == 0 {
                if t == 0 {
                    while ip < n && src[ip] == 0 {
                        t += 255;
                        ip += 1;
                    }
                    if ip >= n {
                        return Err("LZO1X truncated literal length".to_string());
                    }
                    t += 15 + src[ip] as usize;
                    ip += 1;
                }
                let lit = t + 3;
                if ip + lit > n {
                    return Err("LZO1X truncated literal run".to_string());
                }
                out.extend_from_slice(&src[ip..ip + lit]);
                ip += lit;
                state = lit;
                continue;
            } else {
                if ip >= n {
                    return Err("LZO1X truncated short match".to_string());
                }
                let b = src[ip] as usize;
                ip += 1;
                let dist = if state < 4 {
                    1 + (t >> 2) + (b << 2)
                } else {
                    1 + 0x0800 + (t >> 2) + (b << 2)
                };
                if dist > out.len() {
                    return Err("LZO1X invalid short match offset".to_string());
                }
                m_pos = out.len() - dist;
                m_len = if state < 4 { 2 } else { 3 };
                trailing = t & 3;
            }
        } else if t < 32 {
            let mut dist = (t & 8) << 11;
            let mut len = t & 7;
            if len == 0 {
                while ip < n && src[ip] == 0 {
                    len += 255;
                    ip += 1;
                }
                if ip >= n {
                    return Err("LZO1X truncated M4 length".to_string());
                }
                len += 7 + src[ip] as usize;
                ip += 1;
            }
            if ip + 2 > n {
                return Err("LZO1X truncated M4 offset".to_string());
            }
            let lo = src[ip] as usize;
            let hi = src[ip + 1] as usize;
            ip += 2;
            dist += (lo >> 2) + (hi << 6);
            if dist == 0 {
                // End-of-stream marker
                return Ok(out);
            }
            dist += 0x4000;
            if dist > out.len() {
                return Err("LZO1X invalid M4 match offset".to_string());
            }
            m_pos = out.len() - dist;
            m_len = len + 2;
            trailing = lo & 3;
        } else if t < 64 {
            let mut len = t & 31;
            if len == 0 {
                while ip < n && src[ip] == 0 {
                    len += 255;
                    ip += 1;
                }
                if ip >= n {
                    return Err("LZO1X truncated M3 length".to_string());
                }
                len += 31 + src[ip] as usize;
                ip += 1;
            }
            if ip + 2 > n {
                return Err("LZO1X truncated M3 offset".to_string());
            }
            let lo = src[ip] as usize;
            let hi = src[ip + 1] as usize;
            ip += 2;
            let dist = 1 + (lo >> 2) + (hi << 6);
            if dist > out.len() {
                return Err("LZO1X invalid M3 match offset".to_string());
            }
            m_pos = out.len() - dist;
            m_len = len + 2;
            trailing = lo & 3;
        } else {
            if ip >= n {
                return Err("LZO1X truncated M2 offset".to_string());
            }
            let b = src[ip] as usize;
            ip += 1;
            let dist = 1 + ((t >> 2) & 7) + (b << 3);
            if dist > out.len() {
                return Err("LZO1X invalid M2 match offset".to_string());
            }
            m_pos = out.len() - dist;
            m_len = (t >> 5) + 1;
            trailing = t & 3;
        }

        for i in 0..m_len {
            let byte = out[m_pos + i];
            out.push(byte);
        }
        state = trailing;
        if trailing > 0 {
            if ip + trailing > n {
                return Err("LZO1X truncated trailing literal".to_string());
            }
            out.extend_from_slice(&src[ip..ip + trailing]);
            ip += trailing;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Minimal Apple binary plist (`bplist00`) reader for `Document.archive`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum PlistVal {
    Bool(bool),
    Int(i64),
    String(String),
    Uid(usize),
    Dict(Vec<(usize, usize)>),
    Other,
}

fn parse_document_archive(data: &[u8]) -> Result<ProcreateMeta, String> {
    if data.len() < 40 || &data[0..8] != b"bplist00" {
        return Err("Document.archive is not a bplist00 file".to_string());
    }
    let tr = &data[data.len() - 32..];
    let offset_int_size = tr[6] as usize;
    let object_ref_size = tr[7] as usize;
    let num_objects = u64::from_be_bytes(tr[8..16].try_into().unwrap()) as usize;
    let top_object = u64::from_be_bytes(tr[16..24].try_into().unwrap()) as usize;
    let offset_table_offset = u64::from_be_bytes(tr[24..32].try_into().unwrap()) as usize;
    if offset_int_size == 0 || object_ref_size == 0 || top_object >= num_objects {
        return Err("Invalid bplist00 trailer".to_string());
    }

    let read_be_uint = |off: usize, size: usize| -> Result<usize, String> {
        if off + size > data.len() {
            return Err("bplist00 out of bounds".to_string());
        }
        let mut v = 0u64;
        for &b in &data[off..off + size] {
            v = (v << 8) | b as u64;
        }
        Ok(v as usize)
    };

    let mut offsets = Vec::with_capacity(num_objects);
    for i in 0..num_objects {
        offsets.push(read_be_uint(offset_table_offset + i * offset_int_size, offset_int_size)?);
    }

    let read_len = |pos: &mut usize, low: u8| -> Result<usize, String> {
        if low < 0x0f {
            return Ok(low as usize);
        }
        if *pos >= data.len() {
            return Err("bplist00 truncated length".to_string());
        }
        let marker = data[*pos];
        *pos += 1;
        let int_bytes = 1usize << (marker & 0x0f);
        let len = read_be_uint(*pos, int_bytes)?;
        *pos += int_bytes;
        Ok(len)
    };

    let mut objects = Vec::with_capacity(num_objects);
    for &off in &offsets {
        if off >= data.len() {
            objects.push(PlistVal::Other);
            continue;
        }
        let marker = data[off];
        let kind = marker >> 4;
        let low = marker & 0x0f;
        let mut pos = off + 1;
        let val = match kind {
            0x0 => match low {
                0x08 => PlistVal::Bool(false),
                0x09 => PlistVal::Bool(true),
                _ => PlistVal::Other,
            },
            0x1 => {
                let int_bytes = 1usize << low;
                if pos + int_bytes > data.len() {
                    return Err("bplist00 truncated int".to_string());
                }
                let mut v = 0i64;
                for &b in &data[pos..pos + int_bytes] {
                    v = (v << 8) | b as i64;
                }
                PlistVal::Int(v)
            }
            0x5 => {
                let len = read_len(&mut pos, low)?;
                if pos + len > data.len() {
                    return Err("bplist00 truncated ascii string".to_string());
                }
                PlistVal::String(String::from_utf8_lossy(&data[pos..pos + len]).into_owned())
            }
            0x6 => {
                let chars = read_len(&mut pos, low)?;
                let byte_len = chars * 2;
                if pos + byte_len > data.len() {
                    return Err("bplist00 truncated utf16 string".to_string());
                }
                let units: Vec<u16> = data[pos..pos + byte_len]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&[b0, b1]| u16::from_be_bytes([b0, b1]))
                    .collect();
                PlistVal::String(String::from_utf16_lossy(&units))
            }
            0x8 => {
                let uid_bytes = (low as usize) + 1;
                let uid = read_be_uint(pos, uid_bytes)?;
                PlistVal::Uid(uid)
            }
            0xd => {
                let count = read_len(&mut pos, low)?;
                let mut pairs = Vec::with_capacity(count);
                let vals_start = pos + count * object_ref_size;
                for i in 0..count {
                    let k = read_be_uint(pos + i * object_ref_size, object_ref_size)?;
                    let v = read_be_uint(vals_start + i * object_ref_size, object_ref_size)?;
                    pairs.push((k, v));
                }
                PlistVal::Dict(pairs)
            }
            _ => PlistVal::Other,
        };
        objects.push(val);
    }

    let get_str = |idx: usize| -> Option<&str> {
        match objects.get(idx) {
            Some(PlistVal::String(s)) => Some(s.as_str()),
            _ => None,
        }
    };
    let resolve = |idx: usize| -> Option<&PlistVal> {
        match objects.get(idx) {
            Some(PlistVal::Uid(u)) => objects.get(*u),
            other => other,
        }
    };
    let dict_lookup = |pairs: &[(usize, usize)], key: &str| -> Option<usize> {
        pairs.iter().find_map(|&(k, v)| (get_str(k) == Some(key)).then_some(v))
    };

    // Navigate $top -> $objects[1] (NSKeyedArchiver root SilicaDocument)
    let Some(PlistVal::Dict(top_pairs)) = objects.get(top_object) else {
        return Err("Invalid bplist00 root dict".to_string());
    };
    let objects_idx = dict_lookup(top_pairs, "$objects")
        .ok_or_else(|| "Missing $objects in Document.archive".to_string())?;
    let objects_off = offsets[objects_idx];
    let mut pos = objects_off + 1;
    let arr_len = read_len(&mut pos, data[objects_off] & 0x0f)?;
    if arr_len < 2 {
        return Err("Empty $objects array in Document.archive".to_string());
    }
    let ns_objs_root = read_be_uint(pos + object_ref_size, object_ref_size)?; // index 1
    let mut ns_objects = Vec::with_capacity(arr_len);
    for i in 0..arr_len {
        ns_objects.push(read_be_uint(pos + i * object_ref_size, object_ref_size)?);
    }
    let ns_resolve = |plist_idx: usize| -> Option<&PlistVal> {
        match objects.get(plist_idx) {
            Some(PlistVal::Uid(ns_i)) => ns_objects.get(*ns_i).and_then(|&o| objects.get(o)),
            other => other,
        }
    };
    let _ = resolve;

    let Some(PlistVal::Dict(doc_pairs)) = objects.get(ns_objs_root) else {
        return Err("Invalid SilicaDocument root in Document.archive".to_string());
    };
    let size_idx = dict_lookup(doc_pairs, "size")
        .ok_or_else(|| "Missing size in Document.archive".to_string())?;
    let size_str = match ns_resolve(size_idx) {
        Some(PlistVal::String(s)) => s,
        _ => return Err("Invalid size value in Document.archive".to_string()),
    };
    let (width, height) = parse_cg_size(size_str)?;

    let tile_size = dict_lookup(doc_pairs, "tileSize")
        .and_then(|i| match ns_resolve(i) {
            Some(PlistVal::Int(n)) if *n > 0 => Some(*n as u32),
            _ => None,
        })
        .unwrap_or(256);

    let orientation = dict_lookup(doc_pairs, "orientation")
        .and_then(|i| match ns_resolve(i) {
            Some(PlistVal::Int(n)) => Some(*n),
            _ => None,
        })
        .unwrap_or(1);

    let flipped_h = dict_lookup(doc_pairs, "flippedHorizontally")
        .and_then(|i| match ns_resolve(i) {
            Some(PlistVal::Bool(b)) => Some(*b),
            _ => None,
        })
        .unwrap_or(false);

    let flipped_v = dict_lookup(doc_pairs, "flippedVertically")
        .and_then(|i| match ns_resolve(i) {
            Some(PlistVal::Bool(b)) => Some(*b),
            _ => None,
        })
        .unwrap_or(false);

    let comp_idx = dict_lookup(doc_pairs, "composite")
        .ok_or_else(|| "Missing composite layer in Document.archive".to_string())?;
    let Some(PlistVal::Dict(comp_pairs)) = ns_resolve(comp_idx) else {
        return Err("Invalid composite layer in Document.archive".to_string());
    };
    let uuid_idx = dict_lookup(comp_pairs, "UUID")
        .ok_or_else(|| "Missing composite UUID in Document.archive".to_string())?;
    let composite_uuid = match ns_resolve(uuid_idx) {
        Some(PlistVal::String(s)) => s.clone(),
        _ => return Err("Invalid composite UUID in Document.archive".to_string()),
    };

    Ok(ProcreateMeta {
        width,
        height,
        tile_size,
        orientation,
        flipped_h,
        flipped_v,
        composite_uuid,
    })
}

fn parse_cg_size(s: &str) -> Result<(u32, u32), String> {
    let inner = s.trim().trim_start_matches('{').trim_end_matches('}');
    let (w, h) = inner
        .split_once(',')
        .ok_or_else(|| format!("Invalid Procreate canvas size: {s}"))?;
    let width = w
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| *v >= 1.0 && v.is_finite())
        .ok_or_else(|| format!("Invalid Procreate canvas width: {s}"))?
        .round() as u32;
    let height = h
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| *v >= 1.0 && v.is_finite())
        .ok_or_else(|| format!("Invalid Procreate canvas height: {s}"))?
        .round() as u32;
    Ok((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_deer_procreate_at_full_resolution() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../resources/test-images/Deer.procreate");
        if !path.is_file() {
            return;
        }
        let img = decode_procreate(&path).expect("full-res procreate decode should succeed");
        // Document.archive size is {1668, 2388} with orientation = 3 -> 2388 x 1668
        assert_eq!(img.width(), 2388);
        assert_eq!(img.height(), 1668);
        let rgba = img.to_rgba8();
        assert!(rgba.as_raw().iter().any(|&b| b != 0));

        // Verify orientation matches QuickLook/Thumbnail.png pixel-wise.
        let bytes = std::fs::read(&path).unwrap();
        let entries = parse_zip_entries(&bytes).unwrap();
        let ql_entry = entries.get("quicklook/thumbnail.png").unwrap();
        let ql_bytes = extract_zip_entry(&bytes, ql_entry).unwrap();
        let ql = image::load_from_memory(&ql_bytes).unwrap();
        let a = img
            .resize_exact(64, 64, imageops::FilterType::Triangle)
            .to_rgb8();
        let b = ql
            .resize_exact(64, 64, imageops::FilterType::Triangle)
            .to_rgb8();
        let mae: f64 = a
            .as_raw()
            .iter()
            .zip(b.as_raw().iter())
            .map(|(&x, &y)| (x as i32 - y as i32).abs() as f64)
            .sum::<f64>()
            / a.as_raw().len() as f64;
        assert!(
            mae < 5.0,
            "decoded procreate orientation should match QuickLook/Thumbnail.png (MAE={mae:.2})"
        );
    }

    #[test]
    fn decodes_lz4_procreate_at_full_resolution() {
        let path = Path::new(r"D:\Pictures\My Paintings\Procreate\Eye.procreate");
        if !path.is_file() {
            return;
        }
        let img = decode_procreate(path).expect("LZ4 procreate decode should succeed");
        assert_eq!(img.width(), 2216);
        assert_eq!(img.height(), 1570);
        let rgba = img.to_rgba8();
        assert!(rgba.as_raw().iter().any(|&b| b != 0));
    }
}
