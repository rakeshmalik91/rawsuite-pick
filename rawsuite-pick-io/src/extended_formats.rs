//! Decoders for extended image, HDR, layered, scientific, and vector formats.

use image::{DynamicImage, ImageFormat, ImageReader, RgbaImage};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

/// Decodes an extended raster/vector/HDR format into a `DynamicImage` when it
/// needs specialized handling beyond standard `image::ImageReader` guessing.
/// Returns `Ok(None)` when the extension should fall through to `ImageReader` or FFmpeg.
pub fn decode_extended_image(
    path: &Path,
    ext_lower: &str,
    max_edge: u32,
) -> Result<Option<(DynamicImage, &'static str)>, String> {
    match ext_lower {
        "jxl" => decode_jxl(path).map(|img| Some((img, "JPEG XL (jxl-oxide)"))),
        "svg" | "svgz" => decode_svg(path, ext_lower == "svgz", max_edge)
            .map(|img| Some((img, "SVG Vector (resvg)"))),
        "tga" | "icb" | "vda" => decode_with_format(path, ImageFormat::Tga)
            .map(|img| Some((img, "TGA Decode"))),
        "hdr" | "rgbe" => decode_with_format(path, ImageFormat::Hdr)
            .map(|img| Some((img, "Radiance HDR"))),
        "ppm" | "pgm" | "pbm" | "pnm" => decode_with_format(path, ImageFormat::Pnm)
            .map(|img| Some((img, "Netpbm Decode"))),
        "pfm" => decode_pfm(path).map(|img| Some((img, "PFM HDR Decode"))),
        "cur" => decode_cur(path).map(|img| Some((img, "CUR Decode"))),
        "icns" => decode_icns(path).map(|img| Some((img, "ICNS Decode"))),
        "ora" | "kra" => decode_zip_preview_png(path, &["mergedimage.png", "preview.png"])
            .map(|img| Some((img, "Layered Preview"))),
        "procreate" => crate::procreate::decode_procreate(path)
            .map(|img| Some((img, "Procreate Composite")))
            .or_else(|_| {
                decode_zip_preview_png(path, &["Thumbnail.png"])
                    .map(|img| Some((img, "Procreate Thumbnail")))
            }),
        "fits" | "fit" => decode_fits(path).map(|img| Some((img, "FITS Decode"))),
        _ => Ok(None),
    }
}

/// Returns `true` for raster/image formats that should try FFmpeg (`image2`/codec decode)
/// instead of or after `image::ImageReader`.
pub fn should_try_ffmpeg_image(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "heic"
            | "heif"
            | "avif"
            | "jp2"
            | "j2k"
            | "jpf"
            | "pcx"
            | "dpx"
            | "cin"
            | "psd"
            | "dib"
            | "dds"
    )
}

fn decode_with_format(path: &Path, format: ImageFormat) -> Result<DynamicImage, String> {
    let file = File::open(path).map_err(|e| format!("Open error: {e}"))?;
    let mut reader = ImageReader::new(BufReader::new(file));
    reader.set_format(format);
    reader
        .decode()
        .map_err(|e| format!("Decode error: {e}"))
}

fn decode_jxl(path: &Path) -> Result<DynamicImage, String> {
    let image = jxl_oxide::JxlImage::builder()
        .open(path)
        .map_err(|e| format!("JXL open error: {e}"))?;
    let render = image
        .render_frame(0)
        .map_err(|e| format!("JXL render error: {e}"))?;
    let fb = render.image_all_channels();
    let w = fb.width() as u32;
    let h = fb.height() as u32;
    let channels = fb.channels();
    let buf = fb.buf();
    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for px in buf.chunks_exact(channels) {
        let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        match channels {
            1 => {
                let g = to_u8(px[0]);
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
            2 => {
                let g = to_u8(px[0]);
                rgba.extend_from_slice(&[g, g, g, to_u8(px[1])]);
            }
            3 => {
                rgba.extend_from_slice(&[to_u8(px[0]), to_u8(px[1]), to_u8(px[2]), 255]);
            }
            _ => {
                rgba.extend_from_slice(&[
                    to_u8(px[0]),
                    to_u8(px[1]),
                    to_u8(px[2]),
                    to_u8(px[3]),
                ]);
            }
        }
    }
    RgbaImage::from_raw(w, h, rgba)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "JXL buffer size mismatch".to_string())
}

fn decode_svg(path: &Path, is_gzipped: bool, max_edge: u32) -> Result<DynamicImage, String> {
    let raw = std::fs::read(path).map_err(|e| format!("Open error: {e}"))?;
    let xml = if is_gzipped {
        let mut decoder = flate2::read::GzDecoder::new(raw.as_slice());
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|e| format!("SVGZ decompress error: {e}"))?;
        out
    } else {
        raw
    };
    let opt = resvg::usvg::Options::default();
    let tree =
        resvg::usvg::Tree::from_data(&xml, &opt).map_err(|e| format!("SVG parse error: {e}"))?;
    let size = tree.size();
    let src_w = size.width().max(1.0);
    let src_h = size.height().max(1.0);
    let target_max = if max_edge > 0 {
        max_edge.clamp(64, 2048) as f32
    } else {
        2048.0
    };
    let scale = (target_max / src_w.max(src_h)).clamp(0.1, 16.0);
    let dst_w = ((src_w * scale).round() as u32).max(1);
    let dst_h = ((src_h * scale).round() as u32).max(1);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(dst_w, dst_h)
        .ok_or_else(|| "SVG pixmap allocation failed".to_string())?;
    let transform = resvg::tiny_skia::Transform::from_scale(
        dst_w as f32 / src_w,
        dst_h as f32 / src_h,
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    // tiny-skia uses premultiplied RGBA; unpremultiply for standard RgbaImage.
    let mut rgba = pixmap.take();
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a > 0 && a < 255 {
            let af = 255.0 / a as f32;
            px[0] = (px[0] as f32 * af).round().min(255.0) as u8;
            px[1] = (px[1] as f32 * af).round().min(255.0) as u8;
            px[2] = (px[2] as f32 * af).round().min(255.0) as u8;
        }
    }
    RgbaImage::from_raw(dst_w, dst_h, rgba)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "SVG pixmap size mismatch".to_string())
}

fn decode_pfm(path: &Path) -> Result<DynamicImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Open error: {e}"))?;
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() && tokens.len() < 4 {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i > start {
            tokens.push(String::from_utf8_lossy(&bytes[start..i]).to_string());
        }
    }
    if tokens.len() < 4 || i >= bytes.len() {
        return Err("Invalid PFM header".to_string());
    }
    // Single whitespace byte after the scale factor separates header from raster payload.
    i += 1;
    let color = match tokens[0].as_str() {
        "PF" => true,
        "Pf" => false,
        other => return Err(format!("Unsupported PFM magic: {other}")),
    };
    let w: u32 = tokens[1].parse().map_err(|_| "Invalid PFM width")?;
    let h: u32 = tokens[2].parse().map_err(|_| "Invalid PFM height")?;
    let scale: f32 = tokens[3].parse().map_err(|_| "Invalid PFM scale")?;
    let little_endian = scale < 0.0;
    let norm = scale.abs().max(1e-6);
    let channels = if color { 3 } else { 1 };
    let expected = (w as usize) * (h as usize) * channels * 4;
    if bytes.len() < i + expected {
        return Err("Truncated PFM pixel data".to_string());
    }
    let payload = &bytes[i..i + expected];
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    let read_f32 = |chunk: &[u8]| {
        let arr: [u8; 4] = chunk.try_into().unwrap_or([0; 4]);
        let val = if little_endian {
            f32::from_le_bytes(arr)
        } else {
            f32::from_be_bytes(arr)
        };
        let linear = (val / norm).max(0.0);
        let mapped = linear / (1.0 + linear);
        (mapped.powf(1.0 / 2.2).clamp(0.0, 1.0) * 255.0).round() as u8
    };
    // PFM rows are stored bottom-to-top.
    for y in 0..h as usize {
        let dst_y = (h as usize - 1) - y;
        for x in 0..w as usize {
            let s = (y * w as usize + x) * channels * 4;
            let d = (dst_y * w as usize + x) * 4;
            if color {
                rgba[d] = read_f32(&payload[s..s + 4]);
                rgba[d + 1] = read_f32(&payload[s + 4..s + 8]);
                rgba[d + 2] = read_f32(&payload[s + 8..s + 12]);
            } else {
                let g = read_f32(&payload[s..s + 4]);
                rgba[d] = g;
                rgba[d + 1] = g;
                rgba[d + 2] = g;
            }
            rgba[d + 3] = 255;
        }
    }
    RgbaImage::from_raw(w, h, rgba)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "PFM buffer mismatch".to_string())
}

fn decode_cur(path: &Path) -> Result<DynamicImage, String> {
    let mut bytes = std::fs::read(path).map_err(|e| format!("Open error: {e}"))?;
    if bytes.len() < 6 || bytes[0..2] != [0, 0] || bytes[2..4] != [2, 0] {
        return Err("Invalid CUR header".to_string());
    }
    // CUR shares the exact ICO container layout except image type 2 -> 1.
    bytes[2] = 1;
    image::load_from_memory_with_format(&bytes, ImageFormat::Ico)
        .map_err(|e| format!("CUR decode error: {e}"))
}

fn decode_icns(path: &Path) -> Result<DynamicImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Open error: {e}"))?;
    if bytes.len() < 8 || &bytes[0..4] != b"icns" {
        return Err("Invalid ICNS header".to_string());
    }
    let mut pos = 8usize;
    let mut best_png: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[pos + 4..pos + 8].try_into().unwrap_or([0; 4])) as usize;
        if len < 8 || pos + len > bytes.len() {
            break;
        }
        let payload = &bytes[pos + 8..pos + len];
        if payload.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
            && best_png.is_none_or(|cur| payload.len() > cur.len())
        {
            best_png = Some(payload);
        }
        pos += len;
    }
    let png = best_png.ok_or_else(|| "No PNG icon payload found in ICNS".to_string())?;
    image::load_from_memory_with_format(png, ImageFormat::Png)
        .map_err(|e| format!("ICNS PNG decode error: {e}"))
}

/// Extracts a preview PNG (e.g. `mergedimage.png`, `preview.png`, or Procreate's
/// `Thumbnail.png`) from a ZIP container by walking its central directory.
/// Entry names are matched case-insensitively; if no candidate name matches, the
/// first `.png` entry in the archive is used as a fallback.
fn decode_zip_preview_png(path: &Path, names: &[&str]) -> Result<DynamicImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Open error: {e}"))?;
    // Locate End of Central Directory (PK\x05\x06).
    let min_eocd = bytes.len().saturating_sub(65_557);
    let eocd_pos = (min_eocd..=bytes.len().saturating_sub(22))
        .rev()
        .find(|&p| bytes[p..p + 4] == [0x50, 0x4B, 0x05, 0x06])
        .ok_or_else(|| "Invalid ZIP container (missing EOCD)".to_string())?;
    let cd_offset = u32::from_le_bytes(bytes[eocd_pos + 16..eocd_pos + 20].try_into().unwrap()) as usize;
    let cd_size = u32::from_le_bytes(bytes[eocd_pos + 12..eocd_pos + 16].try_into().unwrap()) as usize;
    let mut pos = cd_offset;
    let cd_end = cd_offset.saturating_add(cd_size).min(bytes.len());
    let mut candidate: Option<(u16, u32, u32, usize)> = None;
    let mut fallback: Option<(u16, u32, u32, usize)> = None;
    let names_lower: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    while pos + 46 <= cd_end && bytes[pos..pos + 4] == [0x50, 0x4B, 0x01, 0x02] {
        let method = u16::from_le_bytes(bytes[pos + 10..pos + 12].try_into().unwrap());
        let comp_size = u32::from_le_bytes(bytes[pos + 20..pos + 24].try_into().unwrap());
        let uncomp_size = u32::from_le_bytes(bytes[pos + 24..pos + 28].try_into().unwrap());
        let name_len = u16::from_le_bytes(bytes[pos + 28..pos + 30].try_into().unwrap()) as usize;
        let extra_len = u16::from_le_bytes(bytes[pos + 30..pos + 32].try_into().unwrap()) as usize;
        let comment_len = u16::from_le_bytes(bytes[pos + 32..pos + 34].try_into().unwrap()) as usize;
        let local_off = u32::from_le_bytes(bytes[pos + 42..pos + 46].try_into().unwrap()) as usize;
        let name_start = pos + 46;
        let name_end = (name_start + name_len).min(cd_end);
        let name = String::from_utf8_lossy(&bytes[name_start..name_end]);
        let name_lc = name.to_ascii_lowercase();
        let is_png = name_lc.ends_with(".png");
        let found = names_lower.iter().any(|n| name_lc.as_str() == n.as_str());
        if found {
            let prefer = name_lc == "mergedimage.png";
            if prefer || candidate.is_none() {
                candidate = Some((method, comp_size, uncomp_size, local_off));
                if prefer {
                    break;
                }
            }
        } else if is_png && fallback.is_none() {
            fallback = Some((method, comp_size, uncomp_size, local_off));
        }
        pos = name_end + extra_len + comment_len;
    }
    let chosen = candidate.or(fallback);
    let (method, comp_size, _uncomp_size, local_off) =
        chosen.ok_or_else(|| "No matching preview entry in ZIP archive".to_string())?;
    if local_off + 30 > bytes.len() || bytes[local_off..local_off + 4] != [0x50, 0x4B, 0x03, 0x04] {
        return Err("Corrupt ZIP local header".to_string());
    }
    let l_name = u16::from_le_bytes(bytes[local_off + 26..local_off + 28].try_into().unwrap()) as usize;
    let l_extra = u16::from_le_bytes(bytes[local_off + 28..local_off + 30].try_into().unwrap()) as usize;
    let data_start = local_off + 30 + l_name + l_extra;
    let data_end = data_start.saturating_add(comp_size as usize).min(bytes.len());
    let compressed = &bytes[data_start..data_end];
    let png_bytes = match method {
        0 => compressed.to_vec(),
        8 => {
            let mut dec = flate2::read::DeflateDecoder::new(compressed);
            let mut out = Vec::new();
            dec.read_to_end(&mut out)
                .map_err(|e| format!("ZIP inflate error: {e}"))?;
            out
        }
        _ => return Err(format!("Unsupported ZIP compression method {method}")),
    };
    image::load_from_memory_with_format(&png_bytes, ImageFormat::Png)
        .map_err(|e| format!("Archive PNG decode error: {e}"))
}

fn decode_fits(path: &Path) -> Result<DynamicImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Open error: {e}"))?;
    if bytes.len() < 2880 || !bytes.starts_with(b"SIMPLE  =") {
        return Err("Invalid FITS header".to_string());
    }
    let mut bitpix: i32 = 0;
    let mut naxis: usize = 0;
    let mut naxis1: usize = 0;
    let mut naxis2: usize = 0;
    let mut data_offset = 0usize;
    'blocks: for block_idx in 0..(bytes.len() / 2880) {
        let base = block_idx * 2880;
        for card in bytes[base..base + 2880].as_chunks::<80>().0 {
            let line = String::from_utf8_lossy(card);
            if line.starts_with("END     ") || line.trim_end() == "END" {
                data_offset = (block_idx + 1) * 2880;
                break 'blocks;
            }
            if let Some((k, rest)) = line.split_once('=') {
                let val_str = rest.split('/').next().unwrap_or("").trim();
                match k.trim() {
                    "BITPIX" => bitpix = val_str.parse().unwrap_or(0),
                    "NAXIS" => naxis = val_str.parse().unwrap_or(0),
                    "NAXIS1" => naxis1 = val_str.parse().unwrap_or(0),
                    "NAXIS2" => naxis2 = val_str.parse().unwrap_or(0),
                    _ => {}
                }
            }
        }
    }
    if data_offset == 0 || naxis < 2 || naxis1 == 0 || naxis2 == 0 {
        return Err("Unsupported FITS image dimensions".to_string());
    }
    let count = naxis1 * naxis2;
    let elem_bytes = (bitpix.abs() / 8) as usize;
    if elem_bytes == 0 || bytes.len() < data_offset + count * elem_bytes {
        return Err("Truncated FITS pixel payload".to_string());
    }
    let payload = &bytes[data_offset..data_offset + count * elem_bytes];
    let mut vals = Vec::with_capacity(count);
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for chunk in payload.chunks_exact(elem_bytes) {
        let v = match bitpix {
            8 => chunk[0] as f64,
            16 => i16::from_be_bytes([chunk[0], chunk[1]]) as f64,
            32 => i32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f64,
            -32 => f32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f64,
            -64 => f64::from_be_bytes(chunk.try_into().unwrap_or([0; 8])),
            _ => return Err(format!("Unsupported FITS BITPIX {bitpix}")),
        };
        if v.is_finite() {
            min_v = min_v.min(v);
            max_v = max_v.max(v);
        }
        vals.push(v);
    }
    let span = (max_v - min_v).max(1e-9);
    let mut rgba = Vec::with_capacity(count * 4);
    for y in 0..naxis2 {
        let src_y = naxis2 - 1 - y;
        for x in 0..naxis1 {
            let v = vals[src_y * naxis1 + x];
            let g = if v.is_finite() {
                (((v - min_v) / span).clamp(0.0, 1.0) * 255.0).round() as u8
            } else {
                0
            };
            rgba.extend_from_slice(&[g, g, g, 255]);
        }
    }
    RgbaImage::from_raw(naxis1 as u32, naxis2 as u32, rgba)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "FITS buffer mismatch".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFF;
        for &byte in data {
            crc ^= byte as u32;
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let mut crc_data = tag.to_vec();
        crc_data.extend_from_slice(data);
        out.extend_from_slice(&crc32(&crc_data).to_be_bytes());
        out
    }

    fn encode_png(w: u32, h: u32, px: &[u8; 3]) -> Vec<u8> {
        let mut raw = Vec::with_capacity((h as usize) * (1 + w as usize * 3));
        for _ in 0..h {
            raw.push(0); // filter byte per row
            for _ in 0..w {
                raw.extend_from_slice(px);
            }
        }
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&raw).unwrap();
        let idat = enc.finish().unwrap();

        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = vec![0u8; 8];
        ihdr[0..4].copy_from_slice(&w.to_be_bytes());
        ihdr[4..8].copy_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
        png.extend_from_slice(&chunk(b"IHDR", &ihdr));
        png.extend_from_slice(&chunk(b"IDAT", &idat));
        png.extend_from_slice(&chunk(b"IEND", &[]));
        png
    }

    /// Builds a minimal stored-entry ZIP containing `name -> payload`.
    fn build_zip(name: &[u8], payload: &[u8]) -> Vec<u8> {
        let crc = crc32(payload);
        let mut local = b"PK\x03\x04".to_vec();
        local.extend_from_slice(&[20, 0]); // version needed
        local.extend_from_slice(&[0, 0]); // flags
        local.extend_from_slice(&[0, 0]); // method 0 = stored
        local.extend_from_slice(&[0, 0, 0, 0]); // mod time/date
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        local.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&[0, 0]); // extra
        local.extend_from_slice(name);
        local.extend_from_slice(payload);

        let mut cd = b"PK\x01\x02".to_vec();
        cd.extend_from_slice(&[20, 0]); // version made by
        cd.extend_from_slice(&[20, 0]); // version needed
        cd.extend_from_slice(&[0, 0]); // flags
        cd.extend_from_slice(&[0, 0]); // method
        cd.extend_from_slice(&[0, 0, 0, 0]); // mod time/date
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
        cd.extend_from_slice(&[0, 0]); // extra
        cd.extend_from_slice(&[0, 0]); // comment
        cd.extend_from_slice(&[0, 0]); // disk start
        cd.extend_from_slice(&[0, 0]); // internal attr
        cd.extend_from_slice(&[0, 0, 0, 0]); // external attr
        cd.extend_from_slice(&0u32.to_le_bytes()); // local header offset
        cd.extend_from_slice(name);

        let cd_offset = local.len() as u32;
        let cd_size = cd.len() as u32;
        let mut eocd = b"PK\x05\x06".to_vec();
        eocd.extend_from_slice(&[0, 0, 0, 0]);
        eocd.extend_from_slice(&1u16.to_le_bytes());
        eocd.extend_from_slice(&1u16.to_le_bytes());
        eocd.extend_from_slice(&cd_size.to_le_bytes());
        eocd.extend_from_slice(&cd_offset.to_le_bytes());
        eocd.extend_from_slice(&[0, 0]);

        let mut zip = local;
        zip.extend_from_slice(&cd);
        zip.extend_from_slice(&eocd);
        zip
    }

    #[test]
    fn decodes_procreate_thumbnail_from_zip() {
        let png = encode_png(2, 2, &[200, 50, 30]);
        let zip = build_zip(b"Thumbnail.png", &png);
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_procreate_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("art.procreate");
        std::fs::write(&path, &zip).unwrap();

        let img = decode_zip_preview_png(&path, &["Thumbnail.png"]).expect("decode thumbnail");
        assert_eq!((img.width(), img.height()), (2, 2));
        assert_eq!(img.into_rgba8().get_pixel(0, 0).0, [200, 50, 30, 255]);

        let decoded = decode_extended_image(&path, "procreate", 0)
            .expect("procreate maps to extended decoder")
            .expect("Thumbnail.png present in archive");
        assert_eq!(decoded.1, "Procreate Thumbnail");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn procreate_missing_thumbnail_returns_err() {
        let zip = build_zip(b"data.json", b"{}");
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_procreate_bad_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("broken.procreate");
        std::fs::write(&path, &zip).unwrap();
        assert!(decode_zip_preview_png(&path, &["Thumbnail.png"]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn procreate_case_insensitive_thumbnail_match() {
        let png = encode_png(2, 2, &[10, 120, 60]);
        let zip = build_zip(b"thumbnail.png", &png);
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_procreate_lower_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("art.procreate");
        std::fs::write(&path, &zip).unwrap();

        let img = decode_zip_preview_png(&path, &["Thumbnail.png"]).expect("decode lowercase thumbnail");
        assert_eq!((img.width(), img.height()), (2, 2));
        assert_eq!(img.into_rgba8().get_pixel(0, 0).0, [10, 120, 60, 255]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn procreate_any_png_entry_is_fallback_thumbnail() {
        let png = encode_png(1, 1, &[7, 8, 9]);
        // No candidate-named entry; only a differently-named PNG present.
        let zip = build_zip(b"Preview Image.png", &png);
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_procreate_fallback_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("art.procreate");
        std::fs::write(&path, &zip).unwrap();

        let img = decode_zip_preview_png(&path, &["Thumbnail.png"]).expect("decode fallback PNG");
        assert_eq!((img.width(), img.height()), (1, 1));
        assert_eq!(img.into_rgba8().get_pixel(0, 0).0, [7, 8, 9, 255]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
