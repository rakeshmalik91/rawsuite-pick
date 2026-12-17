use rawsuite_pick_app::single_instance::{InstanceStart, acquire_or_forward};
use rawsuite_pick_core::model::{CullFlag, DecodeTier, DecodedFrame, TrashBatchKind};
use rawsuite_pick_io::decoder::{compute_stats, decode_main_image, decode_thumbnail};
use rawsuite_pick_io::persistence::{
    AppPaths, apply_session_to_entries, export_xmp_sidecars, load_folder_session,
    save_folder_session,
};
use rawsuite_pick_io::pipeline::ByteLruCache;
use rawsuite_pick_io::raw_preview::{EmbeddedJpegTarget, extract_embedded_jpeg};
use rawsuite_pick_io::scanner::{scan_folder, scan_folder_fast};
use rawsuite_pick_io::trash_ops::{collect_trash_targets, move_paths_to_trash};
use std::path::PathBuf;
use std::sync::Arc;

fn test_images_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../resources/test-images")
}

#[test]
fn scan_test_images_finds_raw_and_standard() {
    let dir = test_images_dir();
    assert!(
        dir.is_dir(),
        "expected resources/test-images directory to exist"
    );
    let fast_entries = scan_folder_fast(&dir, false);
    assert_eq!(
        fast_entries.len(),
        60,
        "expected 60 supported test files (10 RAW + 50 standard/vector/video)"
    );
    let entries = scan_folder(&dir, false);
    assert_eq!(entries.len(), fast_entries.len());
    let raw_count = entries.iter().filter(|e| e.is_raw).count();
    let non_raw_count = entries.iter().filter(|e| !e.is_raw).count();
    let video_count = entries.iter().filter(|e| e.is_video).count();
    assert_eq!(
        raw_count, 10,
        "expected 10 RAW files in test-images"
    );
    assert_eq!(
        non_raw_count, 50,
        "expected 50 standard/vector/video files in test-images"
    );
    assert_eq!(
        video_count, 13,
        "expected 13 video files in test-images"
    );
}

#[test]
fn raw_embedded_jpeg_seek_extraction_fast_thumb_and_largest() {
    let dir = test_images_dir();
    assert!(
        dir.is_dir(),
        "expected resources/test-images directory to exist (run git lfs pull)"
    );
    let entries = scan_folder_fast(&dir, false);
    let mut embedded_checked = 0usize;
    for entry in entries.iter().filter(|e| e.is_raw) {
        let Some(thumb_preview) = extract_embedded_jpeg(&entry.path, EmbeddedJpegTarget::FastThumb)
        else {
            continue;
        };
        let large_preview = extract_embedded_jpeg(&entry.path, EmbeddedJpegTarget::Largest)
            .unwrap_or_else(|| panic!("expected Largest JPEG in {}", entry.file_name));
        assert!(
            large_preview.jpeg_bytes.len() >= thumb_preview.jpeg_bytes.len(),
            "largest preview should be >= fast thumb for {}",
            entry.file_name
        );
        assert!(
            thumb_preview.jpeg_bytes.len() > 40_000,
            "thumb preview unexpectedly small for {}",
            entry.file_name
        );
        embedded_checked += 1;
    }
    assert!(embedded_checked >= 3);
}

#[test]
fn decode_raw_jpeg_pano_and_png_successfully() {
    let dir = test_images_dir();
    assert!(
        dir.is_dir(),
        "expected resources/test-images directory to exist"
    );

    let tmp_cache =
        std::env::temp_dir().join(format!("rawsuite_pick_tcache_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_cache);

    let arw = dir.join("DSC00706.ARW");
    let thumb =
        decode_thumbnail(&arw, "test-arw-fp", 320, Some(&tmp_cache), None).expect("arw thumb");
    assert!(thumb.width <= 320 && thumb.height <= 320);
    assert_eq!(thumb.rgba.len(), (thumb.width * thumb.height * 4) as usize);

    // Second read should hit SCJ1 compressed JPEG disk cache.
    let thumb_cached =
        decode_thumbnail(&arw, "test-arw-fp", 320, Some(&tmp_cache), None).expect("cached thumb");
    assert_eq!(thumb_cached.source_kind, "Disk Thumb Cache");
    assert_eq!(thumb_cached.width, thumb.width);

    let preview =
        decode_main_image(&arw, DecodeTier::Preview, 16384, 3200, None).expect("arw preview");
    assert!(preview.width <= 3200 && preview.height <= 3200);
    let stats = preview.stats.expect("stats computed");
    assert!(stats.sharpness_score > 0.0);

    for name in [
        "DSC00224.JPEG",
        "DSC09830-Enhanced-NR.jpg",
        "PXL_20250924_070901136.PANO.jpg",
        "2025.06.15.perf.png",
        "artwork.ora",
        "bike.jxl",
        "detail-16.avif",
        "painting.kra",
        "photo.bmp",
        "photo.cur",
        "photo.dds",
        "photo.dpx",
        "photo.exr",
        "photo.fits",
        "photo.gif",
        "photo.hdr",
        "photo.heif",
        "photo.icns",
        "photo.ico",
        "photo.jfif",
        "photo.jp2",
        "photo.jpe",
        "photo.pbm",
        "photo.pcx",
        "photo.pfm",
        "photo.pgm",
        "photo.ppm",
        "photo.psd",
        "photo.qoi",
        "photo.tga",
        "photo.tif",
        "photo.tiff",
        "photo.webp",
        "vector.svg",
        "vector.svgz",
    ] {
        let path = dir.join(name);
        let frame = decode_main_image(&path, DecodeTier::Preview, 16384, 3200, None)
            .unwrap_or_else(|e| panic!("preview decode failed for {name}: {e}"));
        assert!(frame.width > 0 && frame.height > 0);
        assert!(frame.width <= 3200 && frame.height <= 3200);
    }

    for entry in scan_folder_fast(&dir, false).into_iter().filter(|e| !e.is_raw) {
        let thumb = decode_thumbnail(&entry.path, &entry.file_name, 256, None, None)
            .unwrap_or_else(|e| panic!("thumbnail decode failed for {}: {e}", entry.file_name));
        assert!(thumb.width > 0 && thumb.height > 0, "{}", entry.file_name);
    }

    let png = dir.join("IMG_6961.PNG");
    let png_frame =
        decode_main_image(&png, DecodeTier::Preview, 16384, 3200, None).expect("png decode");
    assert_eq!(png_frame.width, 2388);
    assert_eq!(png_frame.height, 1668);

    let dng = dir.join("DSC09932-Enhanced-NR.dng");
    let dng_thumb =
        decode_thumbnail(&dng, "test-dng-fp", 320, Some(&tmp_cache), None).expect("dng thumb");
    assert!(dng_thumb.width > 0 && dng_thumb.height > 0);
    let dng_full =
        decode_main_image(&dng, DecodeTier::FullRes, 16384, 3200, None).expect("dng fullres");
    assert_eq!(dng_full.source_width, 9504);
    assert_eq!(dng_full.source_height, 6336);

    let nef = dir.join("DSC_7278.NEF");
    let nef_thumb =
        decode_thumbnail(&nef, "test-nef-fp", 320, Some(&tmp_cache), None).expect("nef thumb");
    assert!(nef_thumb.width > 0 && nef_thumb.height > 0);
    let nef_preview =
        decode_main_image(&nef, DecodeTier::Preview, 16384, 3200, None).expect("nef preview");
    assert!(nef_preview.width > 0 && nef_preview.height > 0);

    let _ = std::fs::remove_dir_all(&tmp_cache);
}

#[test]
fn session_last_selected_file_roundtrip_persists_across_reloads() {
    let dir = test_images_dir();
    assert!(
        dir.is_dir(),
        "expected resources/test-images directory to exist (run git lfs pull)"
    );
    let tmp_root = std::env::temp_dir().join(format!("rawsuite_pick_sess_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_root);
    let paths = AppPaths {
        thumb_cache_dir: tmp_root.join("cache"),
        sessions_dir: tmp_root.join("sessions"),
    };
    let _ = std::fs::create_dir_all(&paths.sessions_dir);

    let mut entries = scan_folder_fast(&dir, false);
    assert!(entries.len() >= 3);
    entries[2].flag = CullFlag::Picked;
    entries[2].rating = 4;
    let expected_name = entries[2].file_name.clone();

    save_folder_session(
        &paths,
        &dir,
        &entries,
        &[],
        true,
        Some(expected_name.clone()),
    )
    .expect("save folder session");

    let loaded = load_folder_session(&paths, &dir);
    assert_eq!(
        loaded.last_selected_file.as_deref(),
        Some(expected_name.as_str())
    );
    assert!(loaded.auto_advance);

    let mut fresh = scan_folder_fast(&dir, false);
    apply_session_to_entries(&loaded, &mut fresh);
    let restored = fresh.iter().find(|e| e.file_name == expected_name).unwrap();
    assert_eq!(restored.flag, CullFlag::Picked);
    assert_eq!(restored.rating, 4);

    let _ = std::fs::remove_dir_all(&tmp_root);
}

#[test]
fn trash_target_collection_and_empty_move_are_safe() {
    let dir = test_images_dir();
    assert!(
        dir.is_dir(),
        "expected resources/test-images directory to exist (run git lfs pull)"
    );
    let mut entries = scan_folder_fast(&dir, false);
    entries[0].flag = CullFlag::Picked;
    entries[1].flag = CullFlag::Rejected;
    entries[2].flag = CullFlag::Rejected;
    entries[3].rating = 1;

    let rejected = collect_trash_targets(&entries, Some(0), TrashBatchKind::Rejected);
    assert_eq!(rejected.len(), 2);

    let flagged = collect_trash_targets(&entries, Some(0), TrashBatchKind::PickedFlagged);
    assert_eq!(flagged.len(), 1);
    assert_eq!(flagged[0], entries[0].path);

    let current = collect_trash_targets(&entries, Some(4), TrashBatchKind::CurrentOnly);
    assert_eq!(current, vec![entries[4].path.clone()]);

    let outcome = move_paths_to_trash(&[], "Empty test");
    assert_eq!(outcome.moved_paths.len(), 0);
    assert_eq!(outcome.failed.len(), 0);
}

#[test]
fn session_persistence_and_xmp_export_roundtrip() {
    let tmp = std::env::temp_dir().join(format!("rawsuite_pick_test_{}", std::process::id()));
    let folder = tmp.join("shoot");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&folder).unwrap();

    let dummy_img = folder.join("IMG_0001.JPG");
    std::fs::write(&dummy_img, b"dummy").unwrap();

    let app_paths = AppPaths {
        sessions_dir: tmp.join("sessions"),
        thumb_cache_dir: tmp.join("thumbs"),
    };

    let mut entry = rawsuite_pick_core::model::ImageEntry {
        id: 1,
        path: dummy_img.clone(),
        file_name: "IMG_0001.JPG".to_string(),
        extension_lower: "jpg".to_string(),
        is_raw: false,
        is_video: false,
        file_size: 5,
        modified_epoch_secs: 0,
        exif: Default::default(),
        exif_loaded: true,
        flag: CullFlag::Picked,
        rating: 5,
    };

    save_folder_session(
        &app_paths,
        &folder,
        std::slice::from_ref(&entry),
        &[],
        true,
        Some("IMG_0001.JPG".to_string()),
    )
    .unwrap();

    entry.flag = CullFlag::Unmarked;
    entry.rating = 0;

    let loaded = load_folder_session(&app_paths, &folder);
    apply_session_to_entries(&loaded, std::slice::from_mut(&mut entry));
    assert_eq!(entry.flag, CullFlag::Picked);
    assert_eq!(entry.rating, 5);
    assert!(loaded.auto_advance);

    let xmp_count = export_xmp_sidecars(std::slice::from_ref(&entry)).unwrap();
    assert_eq!(xmp_count, 1);
    let xmp_content = std::fs::read_to_string(dummy_img.with_extension("xmp")).unwrap();
    assert!(xmp_content.contains(r#"xmp:Rating="5""#));
    assert!(xmp_content.contains(r#"xmp:Label="Green""#));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn byte_lru_cache_enforces_hard_memory_cap() {
    let mut cache: ByteLruCache<u32> = ByteLruCache::new(100);
    let make_frame = |id: u32, bytes: usize| DecodedFrame {
        path: PathBuf::from(format!("{id}.arw")),
        width: 1,
        height: 1,
        source_width: 1,
        source_height: 1,
        tier: DecodeTier::Preview,
        rgba: Arc::new(vec![0u8; bytes]),
        decode_ms: 1.0,
        source_kind: "test".to_string(),
        stats: None,
        exif: None,
    };

    cache.put(1, make_frame(1, 40));
    cache.put(2, make_frame(2, 40));
    assert_eq!(cache.current_bytes(), 80);

    // Adding 40 bytes must evict key 1 so total stays <= 100 bytes.
    cache.put(3, make_frame(3, 40));
    assert_eq!(cache.current_bytes(), 80);
    assert!(!cache.contains(&1));
    assert!(cache.contains(&2));
    assert!(cache.contains(&3));
}

#[test]
fn single_instance_forwards_folder_over_ipc() {
    let tmp = std::env::temp_dir().join(format!("rawsuite_pick_ipc_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let primary = match acquire_or_forward(&tmp, &[], None) {
        InstanceStart::Primary(guard) => guard,
        InstanceStart::ForwardedToExisting => panic!("expected primary instance"),
    };
    let rx = primary.receiver();

    let extra_folder = tmp.clone();
    match acquire_or_forward(&tmp, std::slice::from_ref(&extra_folder), None) {
        InstanceStart::Primary(_) => panic!("expected secondary instance to forward"),
        InstanceStart::ForwardedToExisting => {}
    }

    let cmd = rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("expected IPC command from secondary instance");
    match cmd {
        rawsuite_pick_app::single_instance::IpcCommand::OpenFolders(paths) => {
            assert_eq!(paths.len(), 1);
        }
        _ => panic!("expected OpenFolders IPC command"),
    }

    drop(primary);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn compute_stats_detects_sharp_edges_and_clipping() {
    let w = 64u32;
    let h = 64u32;
    let mut checkerboard = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let val = if (x + y) % 2 == 0 { 255 } else { 0 };
            let off = ((y * w + x) * 4) as usize;
            checkerboard[off] = val;
            checkerboard[off + 1] = val;
            checkerboard[off + 2] = val;
            checkerboard[off + 3] = 255;
        }
    }
    let stats = compute_stats(&checkerboard, w, h);
    assert!(stats.sharpness_score > 50.0);
    assert!(stats.highlight_clip_pct > 40.0);
    assert!(stats.shadow_clip_pct > 40.0);
}

#[test]
fn decode_all_test_images_preview_and_one_full_raw() {
    let dir = test_images_dir();
    assert!(
        dir.is_dir(),
        "expected resources/test-images directory to exist (run git lfs pull)"
    );
    let t0 = std::time::Instant::now();
    let entries = scan_folder_fast(&dir, false);
    let scan_ms = t0.elapsed().as_secs_f32() * 1000.0;
    println!("Fast-scanned {} files in {:.1} ms", entries.len(), scan_ms);

    for entry in &entries {
        let thumb = decode_thumbnail(&entry.path, &entry.fingerprint(), 320, None, None)
            .unwrap_or_else(|e| panic!("thumb failed for {}: {e}", entry.file_name));
        assert!(thumb.width > 0 && thumb.height > 0);
        if entry.is_video {
            println!(
                "  {:<45} VID -> thumb {:.1} ms ({})",
                entry.file_name, thumb.decode_ms, thumb.source_kind,
            );
            continue;
        }

        let preview = decode_main_image(&entry.path, DecodeTier::Preview, 16384, 3200, None)
            .unwrap_or_else(|e| panic!("preview failed for {}: {e}", entry.file_name));
        assert!(preview.width > 0 && preview.height > 0);
        println!(
            "  {:<45} {} -> thumb {:.1} ms ({}) | preview {}x{} ({:.1} ms)",
            entry.file_name,
            if entry.is_raw { "RAW" } else { "STD" },
            thumb.decode_ms,
            thumb.source_kind,
            preview.width,
            preview.height,
            preview.decode_ms,
        );
    }

    let arw_small = dir.join("DSC00706.ARW");
    if arw_small.is_file() {
        let full_raw = decode_main_image(&arw_small, DecodeTier::FullRaw, 16384, 3200, None)
            .expect("full raw demosaic failed");
        assert!(full_raw.width >= 6000 && full_raw.height >= 4000);
        println!(
            "  Full RAW demosaic DSC00706.ARW: {}x{} in {:.1} ms",
            full_raw.width, full_raw.height, full_raw.decode_ms
        );
    }
}

#[test]
fn extract_focus_point_from_test_images_and_bounds() {
    let dir = test_images_dir();
    assert!(
        dir.is_dir(),
        "expected resources/test-images directory to exist"
    );
    let entries = scan_folder_fast(&dir, false);
    let mut found_arw = false;
    for entry in &entries {
        let summary = rawsuite_pick_io::scanner::extract_exif_summary(&entry.path, entry.is_raw);
        if let Some(fp) = summary.focus_point {
            assert!(
                (0.0..=1.0).contains(&fp.norm_x),
                "norm_x out of bounds for {}",
                entry.file_name
            );
            assert!(
                (0.0..=1.0).contains(&fp.norm_y),
                "norm_y out of bounds for {}",
                entry.file_name
            );
            if entry.file_name == "DSC00706.ARW" {
                found_arw = true;
            }
        }
    }
    assert!(found_arw, "expected FocusPoint from Sony DSC00706.ARW");
}

#[test]
fn group_similar_burst_sequences_and_cache_roundtrip() {
    use rawsuite_pick_core::{GroupId, SimilaritySensitivity};
    use rawsuite_pick_io::grouping::group_similar_and_pick_sharpest;
    use rawsuite_pick_io::persistence::{AppPaths, load_folder_ai_cache};
    use std::sync::atomic::AtomicBool;

    let tmp = std::env::temp_dir().join(format!("rawsuite_pick_group_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let img_dir = tmp.join("burst");
    std::fs::create_dir_all(&img_dir).unwrap();

    // Create 2 visually similar burst frames (one sharp, one Gaussian-blurred) + 1 distinct scene
    let sharp_scene_a: image::RgbaImage = image::ImageBuffer::from_fn(160, 120, |x, y| {
        let in_subj = (40..120).contains(&x) && (30..90).contains(&y);
        if in_subj {
            let v: u8 = if ((x / 4) + (y / 4)) % 2 == 0 {
                230
            } else {
                30
            };
            image::Rgba([v, (v / 2).saturating_add(40), 60, 255])
        } else {
            image::Rgba([45, 70, 50, 255])
        }
    });
    let soft_scene_a = image::imageops::blur(&sharp_scene_a, 2.2);
    let scene_b = image::ImageBuffer::from_fn(160, 120, |x, y| {
        image::Rgba([20, ((x * 2) % 255) as u8, ((y * 2) % 255) as u8, 255])
    });

    soft_scene_a.save(img_dir.join("burst_01_soft.png")).unwrap();
    sharp_scene_a.save(img_dir.join("burst_02_sharp.png")).unwrap();
    scene_b.save(img_dir.join("other_03.png")).unwrap();

    let entries = scan_folder_fast(&img_dir, false);
    assert_eq!(entries.len(), 3);

    let app_paths = AppPaths {
        sessions_dir: tmp.join("sessions"),
        thumb_cache_dir: tmp.join("thumbs"),
    };
    let cancel = AtomicBool::new(false);
    let res = group_similar_and_pick_sharpest(
        &entries,
        SimilaritySensitivity::Loose,
        Some(&app_paths),
        Some(&img_dir),
        &cancel,
        |_, _| {},
    );

    assert!(!res.cancelled);
    assert_eq!(res.total_analyzed, 3);
    assert_eq!(res.groups.len(), 1);
    assert_eq!(res.groups[0].id, GroupId(1));
    assert_eq!(
        res.groups[0].best_path.file_name().unwrap().to_string_lossy(),
        "burst_02_sharp.png"
    );

    // Verify AI cache was persisted in sessions_dir
    let cache = load_folder_ai_cache(&app_paths, &img_dir);
    assert_eq!(cache.features.len(), 3);
    assert!(cache.last_grouping.is_some());

    let _ = std::fs::remove_dir_all(&tmp);
}
