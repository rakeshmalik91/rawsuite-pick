//! Multicore SIMD image decoder, EXIF orientation normalizer, JPEG-compressed disk
//! thumbnail cache (`SCJ1`), and image quality metrics (RGB+Luma histogram, Laplacian sharpness).

use crate::raw_preview::{EmbeddedJpegTarget, decode_via_rawler, extract_embedded_jpeg};
use fast_image_resize::images::Image as FirImage;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ExtendedColorType, GenericImageView, ImageReader, RgbaImage};
use rawsuite_pick_core::model::{DecodeTier, DecodedFrame, ImageStats, Orientation};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

/// Compact JPEG-compressed disk thumbnail cache header magic (`SCJ1`).
/// Shrinks 25,000 thumbnails from ~6.8 GB raw RGBA to ~450 MB on disk while decoding in <0.5 ms.
const THUMB_JPEG_MAGIC: [u8; 4] = *b"SCJ1";

/// Decodes a fast thumbnail (reading/writing the compact `SCJ1` disk cache when `cache_dir` is set).
pub fn decode_thumbnail(
    path: &Path,
    fingerprint: &str,
    max_edge: u32,
    cache_dir: Option<&Path>,
    cancel_flag: Option<&Arc<AtomicBool>>,
) -> Result<DecodedFrame, String> {
    let start = Instant::now();

    if let Some(dir) = cache_dir
        && let Some(cached) = try_read_disk_thumb(dir, fingerprint, path, start) {
            return Ok(cached);
        }

    if cancel_flag.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Cancelled".to_string());
    }

    let (rgba, src_w, src_h, source_kind) = if is_video_path(path) {
        decode_video_thumbnail(path, max_edge)?
    } else {
        decode_to_rgba_bounded(
            path,
            max_edge,
            false,
            100,
            false,
            true,
            EmbeddedJpegTarget::FastThumb,
            cancel_flag,
        )?
    };

    let width = rgba.width();
    let height = rgba.height();
    let raw_bytes = rgba.into_raw();

    if let Some(dir) = cache_dir {
        let _ = write_disk_thumb(dir, fingerprint, width, height, src_w, src_h, &raw_bytes);
    }

    Ok(DecodedFrame {
        path: path.to_path_buf(),
        width,
        height,
        source_width: src_w,
        source_height: src_h,
        tier: DecodeTier::Thumbnail,
        rgba: Arc::new(raw_bytes),
        decode_ms: start.elapsed().as_secs_f32() * 1000.0,
        source_kind,
        stats: None,
        exif: None,
    })
}

fn is_video_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            crate::scanner::is_video_extension(&extension.to_ascii_lowercase())
        })
}

fn decode_video_thumbnail(
    path: &Path,
    max_edge: u32,
) -> Result<(RgbaImage, u32, u32, String), String> {
    let ffmpeg = find_ffmpeg_for_thumbnail()?;
    let mut command = Command::new(ffmpeg);
    command
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-an", "-frames:v", "1", "-vf"])
        .arg(format!(
            "scale={max_edge}:{max_edge}:force_original_aspect_ratio=decrease"
        ))
        .args(["-f", "image2pipe", "-vcodec", "png", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_hidden_console(&mut command);
    let output = command
        .output()
        .map_err(|error| format!("Failed to start FFmpeg for video thumbnail: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "FFmpeg could not create a video thumbnail: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }

    let thumbnail = image::load_from_memory(&output.stdout)
        .map_err(|error| format!("FFmpeg returned an invalid video thumbnail: {error}"))?
        .into_rgba8();
    let width = thumbnail.width();
    let height = thumbnail.height();
    Ok((
        thumbnail,
        width,
        height,
        "Video thumbnail (FFmpeg)".to_string(),
    ))
}

fn decode_heic_via_ffmpeg(path: &Path) -> Result<DynamicImage, String> {
    let ffmpeg = find_ffmpeg_for_thumbnail()?;
    let mut command = Command::new(ffmpeg);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command
        .arg("-v")
        .arg("error")
        .arg("-i")
        .arg(path)
        .arg("-frames:v")
        .arg("1")
        .arg("-f")
        .arg("image2pipe")
        .arg("-vcodec")
        .arg("png")
        .arg("-")
        .output()
        .map_err(|error| format!("Failed to start FFmpeg for HEIC decode: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "FFmpeg could not decode HEIC image: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    image::load_from_memory(&output.stdout)
        .map_err(|error| format!("FFmpeg returned invalid HEIC image data: {error}"))
}

fn find_ffmpeg_for_thumbnail() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("RAWSUITE_FFMPEG").map(PathBuf::from)
        && path.is_file()
    {
        return Ok(path);
    }

    let executable = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    if let Some(path) = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|directory| directory.join(executable))
        .find(|path| path.is_file())
    {
        return Ok(path);
    }

    Err(
        "ffmpeg was not found. Install FFmpeg and add it to PATH, or configure RAWSUITE_FFMPEG."
            .to_string(),
    )
}

fn configure_hidden_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

/// Decodes a full-resolution image for export.
///
/// For RAW files, extracts and decodes the **largest embedded JPEG** (camera-processed, full-res)
/// so the exported colors match the in-camera preview (and therefore the Pick viewport preview).
/// Falls back to rawler full demosaic if no embedded JPEG is available.
/// For standard image formats, decodes at full resolution with no downscaling.
pub fn decode_for_export(
    path: &Path,
    cancel_flag: Option<&Arc<AtomicBool>>,
) -> Result<DecodedFrame, String> {
    let start = Instant::now();
    if cancel_flag.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Cancelled".to_string());
    }

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let is_raw = crate::scanner::is_raw_extension(&ext);

    if is_raw {
        // Try the largest embedded JPEG first — this preserves camera color rendering.
        if let Some(preview) = extract_embedded_jpeg(path, EmbeddedJpegTarget::Largest) {
            let (rgba, orig_w, orig_h) = decode_jpeg_bytes_rgba(&preview.jpeg_bytes, cancel_flag)?;
            let orient = preview.orientation;
            let source_note = "RAW Embedded JPEG (Full Export)";
            drop(preview);
            let oriented = apply_orientation_rgba(rgba, orient);
            let (ow, oh) = rotated_dims(orig_w, orig_h, orient);
            let width = oriented.width();
            let height = oriented.height();
            let raw_bytes = oriented.into_raw();

            return Ok(DecodedFrame {
                path: path.to_path_buf(),
                width,
                height,
                source_width: ow,
                source_height: oh,
                tier: DecodeTier::FullRes,
                rgba: Arc::new(raw_bytes),
                decode_ms: start.elapsed().as_secs_f32() * 1000.0,
                source_kind: source_note.to_string(),
                stats: None,
                exif: None,
            });
        }

        // No embedded JPEG — fall back to full rawler demosaic.
        let (dyn_img, orient, note) = decode_via_rawler(path, true)?;
        let (orig_w, orig_h) = dyn_img.dimensions();
        let oriented = apply_orientation_rgba(dyn_img.into_rgba8(), orient);
        let (ow, oh) = rotated_dims(orig_w, orig_h, orient);
        let width = oriented.width();
        let height = oriented.height();
        let raw_bytes = oriented.into_raw();

        return Ok(DecodedFrame {
            path: path.to_path_buf(),
            width,
            height,
            source_width: ow,
            source_height: oh,
            tier: DecodeTier::FullRaw,
            rgba: Arc::new(raw_bytes),
            decode_ms: start.elapsed().as_secs_f32() * 1000.0,
            source_kind: note.to_string(),
            stats: None,
            exif: None,
        });
    }

    // Standard image formats — decode at full resolution (max_edge=0 means no limit).
    decode_main_image(path, DecodeTier::FullRes, 0, 0, cancel_flag)
}

/// Decodes a main viewport image at `DecodeTier::Preview`, `FullRes`, or `FullRaw`.
pub fn decode_main_image(
    path: &Path,
    tier: DecodeTier,
    max_gpu_dim: u32,
    preview_cap: u32,
    cancel_flag: Option<&Arc<AtomicBool>>,
) -> Result<DecodedFrame, String> {
    decode_main_image_with_scale(path, tier, max_gpu_dim, preview_cap, 100, cancel_flag)
}

pub fn decode_main_image_with_scale(
    path: &Path,
    tier: DecodeTier,
    max_gpu_dim: u32,
    preview_cap: u32,
    raw_scale_pct: u8,
    cancel_flag: Option<&Arc<AtomicBool>>,
) -> Result<DecodedFrame, String> {
    let start = Instant::now();
    if cancel_flag.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Cancelled".to_string());
    }

    let target_cap = match tier {
        DecodeTier::Thumbnail => 320,
        DecodeTier::Preview => preview_cap.min(max_gpu_dim),
        DecodeTier::FullRes | DecodeTier::FullRaw => max_gpu_dim,
    };
    let full_raw = tier == DecodeTier::FullRaw;
    let require_full_res_raw = tier == DecodeTier::FullRes;
    // Use the smaller embedded quick-look JPEG (e.g. Sony 1616x1080) for fast fit-view
    // previews during rapid navigation/culling; reserve full-size JpgFromRaw for FullRes zoom.
    let raw_target = match tier {
        DecodeTier::Preview => EmbeddedJpegTarget::FastThumb,
        _ => EmbeddedJpegTarget::Largest,
    };

    let (rgba, src_w, src_h, source_kind) = decode_to_rgba_bounded(
        path,
        target_cap,
        full_raw,
        raw_scale_pct,
        require_full_res_raw,
        false,
        raw_target,
        cancel_flag,
    )?;

    if cancel_flag.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Cancelled".to_string());
    }

    let width = rgba.width();
    let height = rgba.height();
    let raw_bytes = rgba.into_raw();
    let stats = compute_stats(&raw_bytes, width, height);

    Ok(DecodedFrame {
        path: path.to_path_buf(),
        width,
        height,
        source_width: src_w,
        source_height: src_h,
        tier,
        rgba: Arc::new(raw_bytes),
        decode_ms: start.elapsed().as_secs_f32() * 1000.0,
        source_kind,
        stats: Some(stats),
        exif: None,
    })
}

/// Decodes an image file (RAW or standard) into an oriented RGBA8 buffer bounded by `max_edge`.
#[allow(clippy::too_many_arguments)]
fn decode_to_rgba_bounded(
    path: &Path,
    max_edge: u32,
    full_raw: bool,
    raw_scale_pct: u8,
    require_full_res_raw: bool,
    fast_resize: bool,
    raw_target: EmbeddedJpegTarget,
    cancel_flag: Option<&Arc<AtomicBool>>,
) -> Result<(RgbaImage, u32, u32, String), String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let is_raw = crate::scanner::is_raw_extension(&ext);

    let (oriented_rgba, src_w, src_h, source_kind) = if is_raw {
        if !full_raw {
            if let Some((rgba, orig_w, orig_h, orient, note)) =
                extract_embedded_jpeg(path, raw_target).and_then(|preview| {
                    decode_jpeg_bytes_rgba(&preview.jpeg_bytes, cancel_flag)
                        .ok()
                        .map(|(rgba, w, h)| (rgba, w, h, preview.orientation, preview.source_note))
                })
            {
                if require_full_res_raw && orig_w.max(orig_h) < 2048 {
                    let (dyn_img, orient, note) = decode_via_rawler(path, true)?;
                    let (full_w, full_h) = dyn_img.dimensions();
                    let oriented = apply_orientation_rgba(dyn_img.into_rgba8(), orient);
                    let (ow, oh) = rotated_dims(full_w, full_h, orient);
                    (oriented, ow, oh, note.to_string())
                } else {
                    let oriented = apply_orientation_rgba(rgba, orient);
                    let (ow, oh) = rotated_dims(orig_w, orig_h, orient);
                    (oriented, ow, oh, note.to_string())
                }
            } else {
                let (dyn_img, orient, note) = decode_via_rawler(path, false)?;
                let (orig_w, orig_h) = dyn_img.dimensions();
                let oriented = apply_orientation_rgba(dyn_img.into_rgba8(), orient);
                let (ow, oh) = rotated_dims(orig_w, orig_h, orient);
                (oriented, ow, oh, note.to_string())
            }
        } else {
            let pct = raw_scale_pct.clamp(1, 100);
            if pct < 100 {
                // For sub-100% RAW preview steps, decode the camera's embedded JPEG via SIMD
                // instead of paying the full 100% rawler sensor demosaic cost only to downsample.
                let target = if pct <= 25 {
                    EmbeddedJpegTarget::FastThumb
                } else {
                    EmbeddedJpegTarget::Largest
                };
                if let Some((rgba, orig_w, orig_h, orient, note)) =
                    extract_embedded_jpeg(path, target).and_then(|preview| {
                        decode_jpeg_bytes_rgba(&preview.jpeg_bytes, cancel_flag)
                            .ok()
                            .map(|(rgba, w, h)| {
                                (rgba, w, h, preview.orientation, preview.source_note)
                            })
                    })
                {
                    let oriented = apply_orientation_rgba(rgba, orient);
                    let (ow, oh) = rotated_dims(orig_w, orig_h, orient);
                    let src_long = ow.max(oh) as f64;
                    let dst_long = (src_long * (pct as f64 / 100.0)).round().max(1.0);
                    let resized = if target == EmbeddedJpegTarget::Largest
                        && (orig_w.max(orig_h) as f64) > dst_long
                    {
                        let scale = dst_long / orig_w.max(orig_h) as f64;
                        let dst_w = ((ow as f64 * scale).round() as u32).max(1);
                        let dst_h = ((oh as f64 * scale).round() as u32).max(1);
                        simd_resize_rgba(oriented, dst_w, dst_h, false)?
                    } else {
                        oriented
                    };
                    (resized, ow, oh, format!("{note} ({pct}%)"))
                } else {
                    let (dyn_img, orient, note) = decode_via_rawler(path, true)?;
                    let (orig_w, orig_h) = dyn_img.dimensions();
                    let oriented = apply_orientation_rgba(dyn_img.into_rgba8(), orient);
                    let (ow, oh) = rotated_dims(orig_w, orig_h, orient);
                    let scale = pct as f64 / 100.0;
                    let dst_w = ((ow as f64 * scale).round() as u32).max(1);
                    let dst_h = ((oh as f64 * scale).round() as u32).max(1);
                    let resized = simd_resize_rgba(oriented, dst_w, dst_h, false)?;
                    (resized, ow, oh, format!("{note} ({pct}%)"))
                }
            } else if let Ok(Some((rgba, orient, note))) =
                crate::raw_preview::try_gpu_demosaic_rgba(path)
            {
                let (orig_w, orig_h) = rgba.dimensions();
                let oriented = apply_orientation_rgba(rgba, orient);
                let (ow, oh) = rotated_dims(orig_w, orig_h, orient);
                (oriented, ow, oh, note.to_string())
            } else {
                let (dyn_img, orient, note) = decode_via_rawler(path, true)?;
                let (orig_w, orig_h) = dyn_img.dimensions();
                let oriented = apply_orientation_rgba(dyn_img.into_rgba8(), orient);
                let (ow, oh) = rotated_dims(orig_w, orig_h, orient);
                (oriented, ow, oh, note.to_string())
            }
        }
    } else if ext == "jpg" || ext == "jpeg" {
        if fast_resize
            && raw_target == EmbeddedJpegTarget::FastThumb
            && max_edge > 0
            && let Some(res) = try_decode_jpeg_exif_thumbnail(path, max_edge, cancel_flag)
        {
            return Ok(res);
        }
        let bytes =
            fs::read(path).map_err(|e| format!("Failed reading {}: {e}", path.display()))?;
        let orient = detect_jpeg_orientation(&bytes);
        let (rgba, orig_w, orig_h) = decode_jpeg_bytes_rgba(&bytes, cancel_flag)?;
        drop(bytes);
        let (ow, oh) = rotated_dims(orig_w, orig_h, orient);
        let long_edge = orig_w.max(orig_h);
        let resized = if max_edge > 0 && long_edge > max_edge {
            let scale = max_edge as f64 / long_edge as f64;
            let dst_w = ((orig_w as f64 * scale).round() as u32).max(1);
            let dst_h = ((orig_h as f64 * scale).round() as u32).max(1);
            if fast_resize && long_edge > max_edge * 4 {
                fast_thumb_downsample_rgba(&rgba, dst_w, dst_h)
            } else {
                simd_resize_rgba(rgba, dst_w, dst_h, fast_resize)?
            }
        } else {
            rgba
        };
        let oriented = apply_orientation_rgba(resized, orient);
        return Ok((oriented, ow, oh, "JPEG (zune-jpeg SIMD)".to_string()));
    } else if let Some((dyn_img, kind)) =
        crate::extended_formats::decode_extended_image(path, &ext, max_edge)?
    {
        let orient = detect_file_orientation(path);
        let (orig_w, orig_h) = dyn_img.dimensions();
        let oriented = apply_orientation_rgba(dyn_img.into_rgba8(), orient);
        let (ow, oh) = rotated_dims(orig_w, orig_h, orient);
        (oriented, ow, oh, kind.to_string())
    } else if crate::extended_formats::should_try_ffmpeg_image(&ext) {
        let dyn_img = decode_heic_via_ffmpeg(path)?;
        let orient = detect_file_orientation(path);
        let (orig_w, orig_h) = dyn_img.dimensions();
        let oriented = apply_orientation_rgba(dyn_img.into_rgba8(), orient);
        let (ow, oh) = rotated_dims(orig_w, orig_h, orient);
        (
            oriented,
            ow,
            oh,
            format!("{} Decode (FFmpeg)", ext.to_ascii_uppercase()),
        )
    } else {
        let dyn_img = ImageReader::open(path)
            .map_err(|e| format!("Open error: {e}"))?
            .with_guessed_format()
            .map_err(|e| format!("Format detect error: {e}"))?
            .decode()
            .map_err(|e| format!("Decode error: {e}"))?;
        let orient = detect_file_orientation(path);
        let (orig_w, orig_h) = dyn_img.dimensions();
        let oriented = apply_orientation_rgba(dyn_img.into_rgba8(), orient);
        let (ow, oh) = rotated_dims(orig_w, orig_h, orient);
        (
            oriented,
            ow,
            oh,
            format!("{} Decode", ext.to_ascii_uppercase()),
        )
    };

    if cancel_flag.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Cancelled".to_string());
    }

    let cur_w = oriented_rgba.width();
    let cur_h = oriented_rgba.height();
    let long_edge = cur_w.max(cur_h);
    if long_edge <= max_edge || max_edge == 0 {
        return Ok((oriented_rgba, src_w, src_h, source_kind));
    }

    let scale = max_edge as f64 / long_edge as f64;
    let dst_w = ((cur_w as f64 * scale).round() as u32).max(1);
    let dst_h = ((cur_h as f64 * scale).round() as u32).max(1);

    let resized = simd_resize_rgba(oriented_rgba, dst_w, dst_h, fast_resize)?;
    Ok((resized, src_w, src_h, source_kind))
}

fn rotated_dims(w: u32, h: u32, orient: Orientation) -> (u32, u32) {
    if matches!(
        orient,
        Orientation::Transpose
            | Orientation::Rotate90
            | Orientation::Transverse
            | Orientation::Rotate270
    ) {
        (h, w)
    } else {
        (w, h)
    }
}

/// Decodes JPEG bytes straight to RGBA8 using `zune-jpeg` with cooperative cancellation checkpoints.
pub fn decode_jpeg_bytes_rgba(
    bytes: &[u8],
    cancel_flag: Option<&Arc<AtomicBool>>,
) -> Result<(RgbaImage, u32, u32), String> {
    if cancel_flag.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Cancelled".to_string());
    }
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder
        .decode_headers()
        .map_err(|e| format!("JPEG header error: {e:?}"))?;
    if cancel_flag.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Cancelled".to_string());
    }
    let info = decoder
        .info()
        .ok_or_else(|| "Missing JPEG image info".to_string())?;
    let width = info.width as u32;
    let height = info.height as u32;
    let out_cs = decoder.output_colorspace().unwrap_or(ColorSpace::RGBA);

    let pixels = decoder
        .decode()
        .map_err(|e| format!("JPEG decode error: {e:?}"))?;

    let rgba_buf = match out_cs {
        ColorSpace::RGBA => pixels,
        ColorSpace::RGB => rgb_to_rgba(&pixels),
        ColorSpace::Luma => luma_to_rgba(&pixels),
        ColorSpace::LumaA => lumaa_to_rgba(&pixels),
        _ => {
            let dyn_img = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
                .map_err(|e| format!("Fallback JPEG decode failed: {e}"))?;
            return Ok((dyn_img.into_rgba8(), width, height));
        }
    };

    let expected = width as usize * height as usize * 4;
    if rgba_buf.len() < expected {
        return Err("Decoded JPEG buffer shorter than expected".to_string());
    }
    let mut owned = rgba_buf;
    owned.truncate(expected);
    let img = RgbaImage::from_raw(width, height, owned)
        .ok_or_else(|| "Failed to build RgbaImage from JPEG buffer".to_string())?;
    Ok((img, width, height))
}

fn try_decode_jpeg_exif_thumbnail(
    path: &Path,
    max_edge: u32,
    cancel_flag: Option<&Arc<AtomicBool>>,
) -> Option<(RgbaImage, u32, u32, String)> {
    let file = File::open(path).ok()?;
    let mut header = Vec::with_capacity(64 * 1024);
    file.take(256 * 1024).read_to_end(&mut header).ok()?;

    let mut cursor = std::io::Cursor::new(&header);
    let exif = exif::Reader::new().read_from_container(&mut cursor).ok()?;
    let orient = exif
        .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .map(|v| Orientation::from_u16(v as u16))
        .unwrap_or(Orientation::Normal);

    let offset = exif
        .get_field(exif::Tag::JPEGInterchangeFormat, exif::In::THUMBNAIL)?
        .value
        .get_uint(0)? as usize;
    let len = exif
        .get_field(exif::Tag::JPEGInterchangeFormatLength, exif::In::THUMBNAIL)?
        .value
        .get_uint(0)? as usize;
    let raw_exif = exif.buf();
    let end = offset.checked_add(len)?;
    if len < 64 || end > raw_exif.len() {
        return None;
    }
    let thumb_bytes = &raw_exif[offset..end];
    if !thumb_bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }

    let (thumb_rgba, tw, th) = decode_jpeg_bytes_rgba(thumb_bytes, cancel_flag).ok()?;
    if tw.max(th) < 120 {
        return None;
    }

    let mut hdr_dec = JpegDecoder::new_with_options(
        ZCursor::new(&header),
        DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA),
    );
    let (src_w, src_h) = if hdr_dec.decode_headers().is_ok()
        && let Some(info) = hdr_dec.info()
    {
        rotated_dims(info.width as u32, info.height as u32, orient)
    } else {
        rotated_dims(tw, th, orient)
    };

    let oriented = apply_orientation_rgba(thumb_rgba, orient);
    let cur_w = oriented.width();
    let cur_h = oriented.height();
    let long_edge = cur_w.max(cur_h);
    let final_img = if long_edge > max_edge && max_edge > 0 {
        let scale = max_edge as f64 / long_edge as f64;
        let dst_w = ((cur_w as f64 * scale).round() as u32).max(1);
        let dst_h = ((cur_h as f64 * scale).round() as u32).max(1);
        simd_resize_rgba(oriented, dst_w, dst_h, true).ok()?
    } else {
        oriented
    };
    Some((
        final_img,
        src_w,
        src_h,
        "JPEG EXIF Thumbnail (<1ms)".to_string(),
    ))
}

fn fast_thumb_downsample_rgba(src: &RgbaImage, dst_w: u32, dst_h: u32) -> RgbaImage {
    use rayon::prelude::*;
    let src_w = src.width().max(1) as usize;
    let src_h = src.height().max(1) as usize;
    let dw = dst_w.max(1) as usize;
    let dh = dst_h.max(1) as usize;
    let src_raw = src.as_raw();
    let mut dst_raw = vec![0u8; dw * dh * 4];

    dst_raw
        .par_chunks_exact_mut(dw * 4)
        .enumerate()
        .for_each(|(dy, row)| {
            let y0 = (dy * src_h) / dh;
            let y1 = (((dy + 1) * src_h) / dh).max(y0 + 1).min(src_h);
            let ym = (y0 + y1) / 2;
            let ys = [y0, ym, (y1 - 1).max(y0)];
            for dx in 0..dw {
                let x0 = (dx * src_w) / dw;
                let x1 = (((dx + 1) * src_w) / dw).max(x0 + 1).min(src_w);
                let xm = (x0 + x1) / 2;
                let xs = [x0, xm, (x1 - 1).max(x0)];
                let mut acc = [0u32; 4];
                for &sy in &ys {
                    let row_off = sy * src_w * 4;
                    for &sx in &xs {
                        let p = row_off + sx * 4;
                        acc[0] += src_raw[p] as u32;
                        acc[1] += src_raw[p + 1] as u32;
                        acc[2] += src_raw[p + 2] as u32;
                        acc[3] += src_raw[p + 3] as u32;
                    }
                }
                let out = dx * 4;
                row[out] = (acc[0] / 9) as u8;
                row[out + 1] = (acc[1] / 9) as u8;
                row[out + 2] = (acc[2] / 9) as u8;
                row[out + 3] = (acc[3] / 9) as u8;
            }
        });

    RgbaImage::from_raw(dst_w.max(1), dst_h.max(1), dst_raw).expect("dst buffer size")
}

fn rgb_to_rgba(rgb: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity((rgb.len() / 3) * 4);
    for px in rgb.as_chunks::<3>().0 {
        out.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    out
}

fn luma_to_rgba(luma: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(luma.len() * 4);
    for &y in luma {
        out.extend_from_slice(&[y, y, y, 255]);
    }
    out
}

fn lumaa_to_rgba(la: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(la.len() * 2);
    for px in la.as_chunks::<2>().0 {
        out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
    }
    out
}

/// Resizes an RGBA8 image using SIMD (`fast_image_resize`).
pub fn simd_resize_rgba(
    src: RgbaImage,
    dst_w: u32,
    dst_h: u32,
    fast_filter: bool,
) -> Result<RgbaImage, String> {
    let src_w = src.width();
    let src_h = src.height();
    let src_img = FirImage::from_vec_u8(src_w, src_h, src.into_raw(), PixelType::U8x4)
        .map_err(|e| format!("FIR src error: {e}"))?;
    let mut dst_img = FirImage::new(dst_w, dst_h, PixelType::U8x4);
    let mut resizer = Resizer::new();

    let alg = if fast_filter {
        ResizeAlg::Convolution(FilterType::Bilinear)
    } else {
        ResizeAlg::Convolution(FilterType::CatmullRom)
    };
    let options = ResizeOptions::new().resize_alg(alg).use_alpha(false);
    resizer
        .resize(&src_img, &mut dst_img, &options)
        .map_err(|e| format!("FIR resize error: {e}"))?;

    RgbaImage::from_raw(dst_w, dst_h, dst_img.into_vec())
        .ok_or_else(|| "Failed to build resized RgbaImage".to_string())
}

pub fn apply_orientation_rgba(img: RgbaImage, orientation: Orientation) -> RgbaImage {
    match orientation {
        Orientation::Normal => img,
        Orientation::FlipHorizontal => DynamicImage::ImageRgba8(img).fliph().into_rgba8(),
        Orientation::Rotate180 => DynamicImage::ImageRgba8(img).rotate180().into_rgba8(),
        Orientation::FlipVertical => DynamicImage::ImageRgba8(img).flipv().into_rgba8(),
        Orientation::Transpose => DynamicImage::ImageRgba8(img)
            .rotate90()
            .fliph()
            .into_rgba8(),
        Orientation::Rotate90 => DynamicImage::ImageRgba8(img).rotate90().into_rgba8(),
        Orientation::Transverse => DynamicImage::ImageRgba8(img)
            .rotate270()
            .fliph()
            .into_rgba8(),
        Orientation::Rotate270 => DynamicImage::ImageRgba8(img).rotate270().into_rgba8(),
    }
}

fn detect_jpeg_orientation(bytes: &[u8]) -> Orientation {
    let mut cursor = std::io::Cursor::new(bytes);
    if let Ok(exif) = exif::Reader::new().read_from_container(&mut cursor)
        && let Some(f) = exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
            && let Some(v) = f.value.get_uint(0) {
                return Orientation::from_u16(v as u16);
            }
    Orientation::Normal
}

fn detect_file_orientation(path: &Path) -> Orientation {
    if let Ok(file) = File::open(path) {
        let mut reader = BufReader::new(file.take(256 * 1024));
        if let Ok(exif) = exif::Reader::new().read_from_container(&mut reader)
            && let Some(f) = exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                && let Some(v) = f.value.get_uint(0) {
                    return Orientation::from_u16(v as u16);
                }
    }
    Orientation::Normal
}

/// Computes RGB + Luminance histogram, highlight/shadow clipping %, and Laplacian sharpness score.
pub fn compute_stats(rgba: &[u8], width: u32, height: u32) -> ImageStats {
    let mut r = [0u32; 256];
    let mut g = [0u32; 256];
    let mut b = [0u32; 256];
    let mut luma = [0u32; 256];

    let total_px = (width as usize).saturating_mul(height as usize);
    if total_px == 0 || rgba.len() < total_px * 4 {
        return ImageStats {
            r,
            g,
            b,
            luma,
            max_bin: 1,
            sharpness_score: 0.0,
            highlight_clip_pct: 0.0,
            shadow_clip_pct: 0.0,
        };
    }

    let step = (total_px / 250_000).max(1);
    let mut sampled = 0u64;
    let mut hi_clip = 0u64;
    let mut lo_clip = 0u64;

    let mut idx = 0usize;
    while idx < total_px {
        let off = idx * 4;
        let rv = rgba[off];
        let gv = rgba[off + 1];
        let bv = rgba[off + 2];
        let lv = ((77u32 * rv as u32 + 150u32 * gv as u32 + 29u32 * bv as u32) >> 8) as usize;

        r[rv as usize] += 1;
        g[gv as usize] += 1;
        b[bv as usize] += 1;
        luma[lv] += 1;

        if rv >= 253 || gv >= 253 || bv >= 253 {
            hi_clip += 1;
        }
        if rv <= 2 && gv <= 2 && bv <= 2 {
            lo_clip += 1;
        }

        sampled += 1;
        idx += step;
    }

    let max_bin = r
        .iter()
        .chain(g.iter())
        .chain(b.iter())
        .chain(luma.iter())
        .copied()
        .max()
        .unwrap_or(1)
        .max(1);

    let sharpness_score = compute_laplacian_sharpness(rgba, width as usize, height as usize);

    let denom = sampled.max(1) as f32;
    ImageStats {
        r,
        g,
        b,
        luma,
        max_bin,
        sharpness_score,
        highlight_clip_pct: (hi_clip as f32 / denom) * 100.0,
        shadow_clip_pct: (lo_clip as f32 / denom) * 100.0,
    }
}

fn compute_laplacian_sharpness(rgba: &[u8], w: usize, h: usize) -> f32 {
    if w < 16 || h < 16 {
        return 0.0;
    }
    let y0 = h / 5;
    let y1 = (h * 4) / 5;
    let x0 = w / 5;
    let x1 = (w * 4) / 5;
    let row_step = ((y1 - y0) / 180).max(1);
    let col_step = ((x1 - x0) / 240).max(1);

    let luma_at = |x: usize, y: usize| -> f32 {
        let off = (y * w + x) * 4;
        0.299 * rgba[off] as f32 + 0.587 * rgba[off + 1] as f32 + 0.114 * rgba[off + 2] as f32
    };

    let mut energy_sum = 0.0f64;
    let mut count = 0u64;
    let mut y = y0.max(1);
    while y < y1.min(h - 1) {
        let mut x = x0.max(1);
        while x < x1.min(w - 1) {
            let center = luma_at(x, y);
            let lap = 4.0 * center
                - luma_at(x - 1, y)
                - luma_at(x + 1, y)
                - luma_at(x, y - 1)
                - luma_at(x, y + 1);
            energy_sum += (lap * lap) as f64;
            count += 1;
            x += col_step;
        }
        y += row_step;
    }

    if count == 0 {
        return 0.0;
    }
    let rms = (energy_sum / count as f64).sqrt() as f32;
    (rms * 2.2).clamp(0.0, 100.0)
}

fn thumb_cache_path(cache_dir: &Path, fingerprint: &str) -> PathBuf {
    cache_dir.join(format!("{fingerprint}.scj"))
}

fn try_read_disk_thumb(
    cache_dir: &Path,
    fingerprint: &str,
    path: &Path,
    start: Instant,
) -> Option<DecodedFrame> {
    let cache_path = thumb_cache_path(cache_dir, fingerprint);
    let mut file = File::open(cache_path).ok()?;
    let mut header = [0u8; 20];
    file.read_exact(&mut header).ok()?;
    if header[0..4] != THUMB_JPEG_MAGIC {
        return None;
    }
    let width = u32::from_le_bytes(header[4..8].try_into().ok()?);
    let height = u32::from_le_bytes(header[8..12].try_into().ok()?);
    let src_w = u32::from_le_bytes(header[12..16].try_into().ok()?);
    let src_h = u32::from_le_bytes(header[16..20].try_into().ok()?);
    if width == 0 || height == 0 || width > 1024 || height > 1024 {
        return None;
    }

    let mut jpeg_bytes = Vec::new();
    file.take(1024 * 1024).read_to_end(&mut jpeg_bytes).ok()?;
    let (img, dw, dh) = decode_jpeg_bytes_rgba(&jpeg_bytes, None).ok()?;
    if dw != width || dh != height {
        return None;
    }

    Some(DecodedFrame {
        path: path.to_path_buf(),
        width: dw,
        height: dh,
        source_width: src_w,
        source_height: src_h,
        tier: DecodeTier::Thumbnail,
        rgba: Arc::new(img.into_raw()),
        decode_ms: start.elapsed().as_secs_f32() * 1000.0,
        source_kind: "Disk Thumb Cache".to_string(),
        stats: None,
        exif: None,
    })
}

fn write_disk_thumb(
    cache_dir: &Path,
    fingerprint: &str,
    width: u32,
    height: u32,
    src_w: u32,
    src_h: u32,
    rgba_pixels: &[u8],
) -> std::io::Result<()> {
    fs::create_dir_all(cache_dir)?;
    let mut rgb = Vec::with_capacity((rgba_pixels.len() / 4) * 3);
    for px in rgba_pixels.as_chunks::<4>().0 {
        let a = px[3] as u16;
        if a == 255 {
            rgb.extend_from_slice(&px[0..3]);
        } else {
            // Composite over darkroom backdrop (#12151E) before JPEG compression.
            let inv = 255 - a;
            let r = ((px[0] as u16 * a + 18 * inv) / 255) as u8;
            let g = ((px[1] as u16 * a + 21 * inv) / 255) as u8;
            let b = ((px[2] as u16 * a + 30 * inv) / 255) as u8;
            rgb.extend_from_slice(&[r, g, b]);
        }
    }

    let mut jpeg_buf = Vec::with_capacity(24 * 1024);
    let mut enc = JpegEncoder::new_with_quality(&mut jpeg_buf, 86);
    enc.encode(&rgb, width, height, ExtendedColorType::Rgb8)
        .map_err(|e| std::io::Error::other(format!("{e}")))?;

    let cache_path = thumb_cache_path(cache_dir, fingerprint);
    let file = File::create(cache_path)?;
    let mut writer = BufWriter::new(file);
    writer.write_all(&THUMB_JPEG_MAGIC)?;
    writer.write_all(&width.to_le_bytes())?;
    writer.write_all(&height.to_le_bytes())?;
    writer.write_all(&src_w.to_le_bytes())?;
    writer.write_all(&src_h.to_le_bytes())?;
    writer.write_all(&jpeg_buf)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_first_video_frame_to_an_aspect_preserving_thumbnail() {
        let Ok(ffmpeg) = find_ffmpeg_for_thumbnail() else {
            return;
        };
        let path = std::env::temp_dir().join(format!(
            "rawsuite-pick-video-thumb-test-{}.avi",
            std::process::id()
        ));
        let mut command = Command::new(ffmpeg);
        command
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=640x360:d=1:r=2",
                "-c:v",
                "mpeg4",
                "-threads",
                "1",
                "-y",
            ])
            .arg(&path);
        configure_hidden_console(&mut command);
        let generated = command.status().expect("generate video thumbnail fixture");
        assert!(generated.success());

        let thumbnail = decode_thumbnail(&path, "video-thumb-test", 320, None, None)
            .expect("decode first video frame");
        let _ = std::fs::remove_file(path);

        assert_eq!((thumbnail.width, thumbnail.height), (320, 180));
        assert_eq!(thumbnail.tier, DecodeTier::Thumbnail);
        assert!(thumbnail.source_kind.starts_with("Video thumbnail"));
        assert!(thumbnail.rgba[0] > thumbnail.rgba[1]);
    }

    fn solid_rgba(w: u32, h: u32, px: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            out.extend_from_slice(&px);
        }
        out
    }

    fn rgba_image(w: u32, h: u32, pixels: &[[u8; 4]]) -> RgbaImage {
        assert_eq!(pixels.len(), (w * h) as usize);
        let mut raw = Vec::with_capacity(pixels.len() * 4);
        for px in pixels {
            raw.extend_from_slice(px);
        }
        RgbaImage::from_raw(w, h, raw).expect("valid test image")
    }

    #[test]
    fn compute_stats_zero_and_short_buffers_return_zeroed_stats() {
        for (w, h, len) in [(0, 0, 0), (0, 10, 0), (10, 0, 0), (4, 4, 10)] {
            let stats = compute_stats(&vec![255u8; len], w, h);
            assert_eq!(stats.max_bin, 1, "({w},{h},{len})");
            assert_eq!(stats.r.iter().sum::<u32>(), 0);
            assert_eq!(stats.luma.iter().sum::<u32>(), 0);
            assert_eq!(stats.sharpness_score, 0.0);
            assert_eq!(stats.highlight_clip_pct, 0.0);
            assert_eq!(stats.shadow_clip_pct, 0.0);
        }
    }

    #[test]
    fn compute_stats_histograms_luma_weights_and_clip_thresholds() {
        // 5 pixels exercising the >=253 highlight and <=2 shadow thresholds.
        // Alpha is ignored by the stats (first pixel alpha=0 still counts).
        let rgba = [
            255, 255, 255, 0, // highlight clip
            253, 10, 10, 255, // highlight clip (r == 253)
            252, 252, 252, 255, // just below the highlight threshold
            0, 0, 0, 255, // shadow clip
            2, 2, 2, 255, // shadow clip (all channels <= 2)
        ];
        let stats = compute_stats(&rgba, 5, 1);
        assert_eq!(stats.r[255], 1);
        assert_eq!(stats.r[253], 1);
        assert_eq!(stats.r[252], 1);
        assert_eq!(stats.r[0], 1);
        assert_eq!(stats.r[2], 1);
        assert_eq!(stats.g[10], 1);
        // Luma = (77R + 150G + 29B) >> 8: pure green 255 -> 149, blue -> 28.
        assert_eq!(stats.luma[255], 1); // white
        assert_eq!(stats.luma[252], 1); // 252 gray -> 252
        assert_eq!(stats.luma[0], 1); // black
        assert_eq!(stats.luma[2], 1); // 2 gray -> 2
        assert!((stats.highlight_clip_pct - 40.0).abs() < 1e-4);
        assert!((stats.shadow_clip_pct - 40.0).abs() < 1e-4);
        assert_eq!(stats.max_bin, 1, "every occupied bin has exactly one sample");

        // Pure primaries pin the exact integer luma weights.
        let red = compute_stats(&[255, 0, 0, 255], 1, 1);
        assert_eq!(red.luma[76], 1);
        let green = compute_stats(&[0, 255, 0, 255], 1, 1);
        assert_eq!(green.luma[149], 1);
        let blue = compute_stats(&[0, 0, 255, 255], 1, 1);
        assert_eq!(blue.luma[28], 1);
        // Single-channel extremes: red 255 alone is a highlight clip but not
        // a shadow clip; black is the opposite.
        assert_eq!(red.highlight_clip_pct, 100.0);
        assert_eq!(red.shadow_clip_pct, 0.0);
        assert_eq!(blue.shadow_clip_pct, 0.0);
    }

    #[test]
    fn laplacian_sharpness_is_zero_for_flat_and_tiny_and_positive_for_edges() {
        let flat_small = solid_rgba(8, 8, [128, 128, 128, 255]);
        assert_eq!(compute_stats(&flat_small, 8, 8).sharpness_score, 0.0);

        let flat = solid_rgba(64, 64, [128, 128, 128, 255]);
        assert_eq!(compute_stats(&flat, 64, 64).sharpness_score, 0.0);

        // 1px checkerboard maximizes Laplacian energy.
        let mut checker = Vec::with_capacity(64 * 64 * 4);
        for y in 0..64 {
            for x in 0..64 {
                let v = if (x + y) % 2 == 0 { 0u8 } else { 255u8 };
                checker.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let stats = compute_stats(&checker, 64, 64);
        assert!(stats.sharpness_score > 50.0, "got {}", stats.sharpness_score);
        assert!(stats.sharpness_score <= 100.0);
        assert_eq!(compute_laplacian_sharpness(&checker, 8, 64), 0.0);
        assert_eq!(compute_laplacian_sharpness(&checker, 64, 8), 0.0);
    }

    #[test]
    fn apply_orientation_rgba_maps_every_orientation() {
        // Distinct reds: A B / C D in row-major order.
        let (a, b, c, d) = (
            [10u8, 0, 0, 255],
            [20, 0, 0, 255],
            [30, 0, 0, 255],
            [40, 0, 0, 255],
        );
        let src = || rgba_image(2, 2, &[a, b, c, d]);
        let red = |img: &RgbaImage, x: u32, y: u32| img.get_pixel(x, y)[0];

        let out = apply_orientation_rgba(src(), Orientation::Normal);
        assert_eq!([red(&out, 0, 0), red(&out, 1, 0), red(&out, 0, 1), red(&out, 1, 1)], [10, 20, 30, 40]);

        let out = apply_orientation_rgba(src(), Orientation::FlipHorizontal);
        assert_eq!([red(&out, 0, 0), red(&out, 1, 0), red(&out, 0, 1), red(&out, 1, 1)], [20, 10, 40, 30]);

        let out = apply_orientation_rgba(src(), Orientation::Rotate180);
        assert_eq!([red(&out, 0, 0), red(&out, 1, 0), red(&out, 0, 1), red(&out, 1, 1)], [40, 30, 20, 10]);

        let out = apply_orientation_rgba(src(), Orientation::FlipVertical);
        assert_eq!([red(&out, 0, 0), red(&out, 1, 0), red(&out, 0, 1), red(&out, 1, 1)], [30, 40, 10, 20]);

        let out = apply_orientation_rgba(src(), Orientation::Transpose);
        assert_eq!([red(&out, 0, 0), red(&out, 1, 0), red(&out, 0, 1), red(&out, 1, 1)], [10, 30, 20, 40]);

        let out = apply_orientation_rgba(src(), Orientation::Rotate90);
        assert_eq!([red(&out, 0, 0), red(&out, 1, 0), red(&out, 0, 1), red(&out, 1, 1)], [30, 10, 40, 20]);

        let out = apply_orientation_rgba(src(), Orientation::Transverse);
        assert_eq!([red(&out, 0, 0), red(&out, 1, 0), red(&out, 0, 1), red(&out, 1, 1)], [40, 20, 30, 10]);

        let out = apply_orientation_rgba(src(), Orientation::Rotate270);
        assert_eq!([red(&out, 0, 0), red(&out, 1, 0), red(&out, 0, 1), red(&out, 1, 1)], [20, 40, 10, 30]);
    }

    #[test]
    fn apply_orientation_rgba_swaps_dimensions_for_transpose_family() {
        let wide = || rgba_image(3, 2, &[[1, 0, 0, 255]; 6]);
        for orientation in [
            Orientation::Transpose,
            Orientation::Rotate90,
            Orientation::Transverse,
            Orientation::Rotate270,
        ] {
            let out = apply_orientation_rgba(wide(), orientation);
            assert_eq!((out.width(), out.height()), (2, 3), "{orientation:?}");
            assert_eq!(rotated_dims(3, 2, orientation), (2, 3));
        }
        for orientation in [
            Orientation::Normal,
            Orientation::FlipHorizontal,
            Orientation::Rotate180,
            Orientation::FlipVertical,
        ] {
            let out = apply_orientation_rgba(wide(), orientation);
            assert_eq!((out.width(), out.height()), (3, 2), "{orientation:?}");
            assert_eq!(rotated_dims(3, 2, orientation), (3, 2));
        }
        assert_eq!(rotated_dims(0, 0, Orientation::Rotate90), (0, 0));
    }

    #[test]
    fn channel_expansion_helpers_are_exact_and_drop_partials() {
        assert_eq!(rgb_to_rgba(&[]), Vec::<u8>::new());
        assert_eq!(rgb_to_rgba(&[1, 2, 3]), vec![1, 2, 3, 255]);
        assert_eq!(
            rgb_to_rgba(&[1, 2, 3, 4, 5, 6, 7]),
            vec![1, 2, 3, 255, 4, 5, 6, 255],
            "trailing partial pixel is dropped"
        );

        assert_eq!(luma_to_rgba(&[]), Vec::<u8>::new());
        assert_eq!(luma_to_rgba(&[9, 200]), vec![9, 9, 9, 255, 200, 200, 200, 255]);

        assert_eq!(lumaa_to_rgba(&[]), Vec::<u8>::new());
        assert_eq!(lumaa_to_rgba(&[9, 128, 200, 64]), vec![9, 9, 9, 128, 200, 200, 200, 64]);
        assert_eq!(lumaa_to_rgba(&[9]), Vec::<u8>::new(), "partial pixel dropped");
    }

    #[test]
    fn fast_thumb_downsample_preserves_solid_color_and_minimum_size() {
        let src = rgba_image(8, 8, &[[10, 20, 30, 255]; 64]);
        let small = fast_thumb_downsample_rgba(&src, 4, 2);
        assert_eq!((small.width(), small.height()), (4, 2));
        assert!(small.as_raw().as_chunks::<4>().0.iter().all(|px| px == &[10, 20, 30, 255]));

        // Zero destination dims clamp to 1x1 rather than panicking.
        let tiny = fast_thumb_downsample_rgba(&src, 0, 0);
        assert_eq!((tiny.width(), tiny.height()), (1, 1));
        assert_eq!(tiny.get_pixel(0, 0).0, [10, 20, 30, 255]);
    }

    #[test]
    fn simd_resize_rgba_produces_requested_dims_and_solid_color() {
        let src = rgba_image(4, 4, &[[200, 100, 50, 255]; 16]);
        let grown = simd_resize_rgba(src.clone(), 8, 3, true).expect("resize");
        assert_eq!((grown.width(), grown.height()), (8, 3));
        assert!(grown.as_raw().as_chunks::<4>().0.iter().all(|px| px == &[200, 100, 50, 255]));

        let shrunk = simd_resize_rgba(src, 1, 1, false).expect("resize to 1x1");
        assert_eq!((shrunk.width(), shrunk.height()), (1, 1));
        assert_eq!(shrunk.get_pixel(0, 0).0, [200, 100, 50, 255]);
    }

    fn encode_jpeg(w: u32, h: u32, rgb: &[u8]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut encoder = JpegEncoder::new_with_quality(&mut buf, 92);
        encoder
            .encode(rgb, w, h, ExtendedColorType::Rgb8)
            .expect("encode test jpeg");
        buf.into_inner()
    }

    #[test]
    fn decode_jpeg_bytes_rgba_cancel_flag_short_circuits_before_parsing() {
        let cancelled = Arc::new(AtomicBool::new(true));
        let err = decode_jpeg_bytes_rgba(b"garbage, not a jpeg", Some(&cancelled))
            .expect_err("preset cancel flag must abort");
        assert_eq!(err, "Cancelled");

        let clear = Arc::new(AtomicBool::new(false));
        assert!(decode_jpeg_bytes_rgba(b"garbage, not a jpeg", Some(&clear)).is_err());
    }

    #[test]
    fn decode_jpeg_bytes_rgba_decodes_color_jpeg_and_rejects_garbage() {
        let rgb = solid_rgba(4, 3, [220, 10, 10, 255])
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|px| [px[0], px[1], px[2]])
            .collect::<Vec<u8>>();
        let jpeg = encode_jpeg(4, 3, &rgb);
        let (img, w, h) = decode_jpeg_bytes_rgba(&jpeg, None).expect("decode color jpeg");
        assert_eq!((w, h), (4, 3));
        assert_eq!(img.as_raw().len(), 4 * 3 * 4);
        let px = img.get_pixel(0, 0).0;
        assert!(px[0] > 150 && px[1] < 100 && px[2] < 100, "red px: {px:?}");
        assert_eq!(px[3], 255);

        assert!(decode_jpeg_bytes_rgba(&[], None).is_err());
        assert!(decode_jpeg_bytes_rgba(b"\xFF\xD8\xFF truncated", None).is_err());
    }

    #[test]
    fn decode_jpeg_bytes_rgba_decodes_grayscale_jpeg() {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut encoder = JpegEncoder::new_with_quality(&mut buf, 92);
        encoder
            .encode(&[128u8; 16], 4, 4, ExtendedColorType::L8)
            .expect("encode luma jpeg");
        let jpeg = buf.into_inner();
        let (img, w, h) = decode_jpeg_bytes_rgba(&jpeg, None).expect("decode luma jpeg");
        assert_eq!((w, h), (4, 4));
        let px = img.get_pixel(0, 0).0;
        assert_eq!(px[0], px[1]);
        assert_eq!(px[1], px[2]);
        assert!((128i32 - px[0] as i32).abs() <= 4, "gray px: {px:?}");
    }

    #[test]
    fn detect_jpeg_orientation_reads_embedded_exif_orientation() {
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_detect_orient_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("oriented.jpg");
        let rgba = solid_rgba(4, 4, [90, 90, 90, 255]);
        crate::export::export_image(&rgba, 4, 4, crate::export::ExportFormat::Jpeg { quality: 90 }, &path)
            .unwrap();

        let plain_bytes = std::fs::read(&path).unwrap();
        assert_eq!(detect_jpeg_orientation(&plain_bytes), Orientation::Normal);

        // Embed Orientation=6 (Rotate90) and re-read.
        let mut writer = exif::experimental::Writer::new();
        let field = exif::Field {
            tag: exif::Tag::Orientation,
            ifd_num: exif::In::PRIMARY,
            value: exif::Value::Short(vec![6]),
        };
        writer.push_field(&field);
        let mut cursor = std::io::Cursor::new(Vec::new());
        writer.write(&mut cursor, false).unwrap();
        crate::export::embed_exif_bytes(&path, &cursor.into_inner()).unwrap();

        let oriented_bytes = std::fs::read(&path).unwrap();
        assert_eq!(detect_jpeg_orientation(&oriented_bytes), Orientation::Rotate90);
        assert_eq!(detect_jpeg_orientation(b"garbage"), Orientation::Normal);
        assert_eq!(detect_jpeg_orientation(&[]), Orientation::Normal);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_thumb_roundtrip_and_corrupt_cache_rejection() {
        let dir = std::env::temp_dir().join(format!(
            "rawsuite_pick_diskthumb_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src_path = dir.join("photo.jpg");
        let rgba = solid_rgba(4, 4, [190, 40, 40, 255]);

        assert_eq!(
            thumb_cache_path(&dir, "fp1"),
            dir.join("fp1.scj")
        );

        write_disk_thumb(&dir, "fp1", 4, 4, 8, 8, &rgba).expect("write disk thumb");
        let frame = try_read_disk_thumb(&dir, "fp1", &src_path, Instant::now())
            .expect("disk thumb roundtrip");
        assert_eq!((frame.width, frame.height), (4, 4));
        assert_eq!((frame.source_width, frame.source_height), (8, 8));
        assert_eq!(frame.tier, DecodeTier::Thumbnail);
        assert_eq!(frame.source_kind, "Disk Thumb Cache");
        assert_eq!(frame.path, src_path);
        let px = &frame.rgba[0..4];
        assert!(px[0] > 120 && px[1] < 110, "approx red preserved: {px:?}");

        // Cache miss returns None.
        assert!(try_read_disk_thumb(&dir, "nope", &src_path, Instant::now()).is_none());

        // Corrupt magic is rejected.
        let mut corrupt = THUMB_JPEG_MAGIC;
        corrupt[0] = b'X';
        let mut bytes = corrupt.to_vec();
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());
        std::fs::write(dir.join("bad.scj"), &bytes).unwrap();
        assert!(try_read_disk_thumb(&dir, "bad", &src_path, Instant::now()).is_none());

        // Oversized declared dimensions (>1024) are rejected before decoding.
        let mut big = THUMB_JPEG_MAGIC.to_vec();
        big.extend_from_slice(&2000u32.to_le_bytes());
        big.extend_from_slice(&4u32.to_le_bytes());
        big.extend_from_slice(&8u32.to_le_bytes());
        big.extend_from_slice(&8u32.to_le_bytes());
        std::fs::write(dir.join("big.scj"), &big).unwrap();
        assert!(try_read_disk_thumb(&dir, "big", &src_path, Instant::now()).is_none());

        // Truncated header (< 20 bytes) is rejected.
        std::fs::write(dir.join("tiny.scj"), b"SCJ1\x04").unwrap();
        assert!(try_read_disk_thumb(&dir, "tiny", &src_path, Instant::now()).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "Manual RAW view mode benchmark on DSC00706.ARW"]
    fn bench_dsc00706_raw_view_modes() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../resources/test-images/DSC00706.ARW");
        assert!(path.is_file(), "missing {}", path.display());

        let t = Instant::now();
        let f_quick = decode_main_image_with_scale(&path, DecodeTier::Preview, 8192, 3200, 0, None).unwrap();
        let ms_quick = t.elapsed().as_secs_f64() * 1000.0;
        println!(
            "Quick Look (FastThumb): {}x{} (src {}x{}) in {:.1} ms [{}]",
            f_quick.width, f_quick.height, f_quick.source_width, f_quick.source_height, ms_quick, f_quick.source_kind
        );

        let t = Instant::now();
        let f_largest = decode_main_image_with_scale(&path, DecodeTier::FullRes, 8192, 3200, 100, None).unwrap();
        let ms_largest = t.elapsed().as_secs_f64() * 1000.0;
        println!(
            "Embedded Full-Res JPEG (FullRes 100%): {}x{} (src {}x{}) in {:.1} ms [{}]",
            f_largest.width, f_largest.height, f_largest.source_width, f_largest.source_height, ms_largest, f_largest.source_kind
        );

        let t_export = Instant::now();
        let f_export = decode_for_export(&path, None).unwrap();
        let ms_export = t_export.elapsed().as_secs_f64() * 1000.0;
        println!(
            "Embedded Full-Res JPEG (decode_for_export): {}x{} (src {}x{}) in {:.1} ms [{}]",
            f_export.width, f_export.height, f_export.source_width, f_export.source_height, ms_export, f_export.source_kind
        );

        if let Some(p_fast) = extract_embedded_jpeg(&path, EmbeddedJpegTarget::FastThumb) {
            let t_ex = Instant::now();
            let (rgba, w, h) = decode_jpeg_bytes_rgba(&p_fast.jpeg_bytes, None).unwrap();
            let ms_dec = t_ex.elapsed().as_secs_f64() * 1000.0;
            println!(
                "Raw extract+decode FastThumb: {} bytes ({:.1} KB) -> {}x{} in {:.1} ms",
                p_fast.jpeg_bytes.len(),
                p_fast.jpeg_bytes.len() as f64 / 1024.0,
                w,
                h,
                ms_dec
            );
            drop(rgba);
        }
        if let Some(p_full) = extract_embedded_jpeg(&path, EmbeddedJpegTarget::Largest) {
            let t_ex = Instant::now();
            let (rgba, w, h) = decode_jpeg_bytes_rgba(&p_full.jpeg_bytes, None).unwrap();
            let ms_dec = t_ex.elapsed().as_secs_f64() * 1000.0;
            println!(
                "Raw extract+decode Largest JPEG: {} bytes ({:.2} MB) -> {}x{} in {:.1} ms",
                p_full.jpeg_bytes.len(),
                p_full.jpeg_bytes.len() as f64 / (1024.0 * 1024.0),
                w,
                h,
                ms_dec
            );
            drop(rgba);
        }

        for pct in [25u8, 50, 75, 100] {
            let t = Instant::now();
            let f = decode_main_image_with_scale(&path, DecodeTier::FullRaw, 8192, 3200, pct, None).unwrap();
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            println!(
                "RAW {pct}%: {}x{} (src {}x{}) in {:.1} ms [{}]",
                f.width, f.height, f.source_width, f.source_height, ms, f.source_kind
            );
        }

        // Phase breakdown for full RAW 100% (unpack vs CPU demosaic/develop vs DynamicImage convert)
        let t0 = Instant::now();
        let raw_source = rawler::rawsource::RawSource::new(&path).unwrap();
        let decoder = rawler::get_decoder(&raw_source).unwrap();
        let t_open = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = Instant::now();
        let raw_image = decoder
            .raw_image(&raw_source, &rawler::decoders::RawDecodeParams::default(), false)
            .unwrap();
        let t_unpack = t1.elapsed().as_secs_f64() * 1000.0;

        let t2 = Instant::now();
        let intermediate = rawler::imgop::develop::RawDevelop::default()
            .develop_intermediate(&raw_image)
            .unwrap();
        let t_develop = t2.elapsed().as_secs_f64() * 1000.0;

        let t3 = Instant::now();
        let dyn_img = intermediate.to_dynamic_image().unwrap();
        let t_convert = t3.elapsed().as_secs_f64() * 1000.0;

        println!(
            "RAW 100% CPU breakdown: open={:.1} ms, unpack={:.1} ms, develop/demosaic={:.1} ms, to_dynamic_image={:.1} ms (total {:.1} ms, {}x{})",
            t_open,
            t_unpack,
            t_develop,
            t_convert,
            t_open + t_unpack + t_develop + t_convert,
            dyn_img.width(),
            dyn_img.height()
        );

        // GPU demosaic warmup + steady-state timing
        let t_gpu_init = Instant::now();
        let _ = crate::raw_preview::try_gpu_demosaic_rgba(&path).unwrap();
        let ms_gpu_cold = t_gpu_init.elapsed().as_secs_f64() * 1000.0;
        let t_gpu_warm = Instant::now();
        if let Some((rgba, _, note)) = crate::raw_preview::try_gpu_demosaic_rgba(&path).unwrap() {
            let ms_gpu_warm = t_gpu_warm.elapsed().as_secs_f64() * 1000.0;
            println!(
                "RAW 100% GPU: {}x{} cold={:.1} ms, warm={:.1} ms [{}]",
                rgba.width(),
                rgba.height(),
                ms_gpu_cold,
                ms_gpu_warm,
                note
            );
        } else {
            println!("RAW 100% GPU: unavailable on this machine");
        }
    }
}
