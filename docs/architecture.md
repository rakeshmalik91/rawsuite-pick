# RawSuite: Pick Architecture

RawSuite: Pick is a native, single-instance, multi-tab, GPU-accelerated RAW and photo culling desktop application written in Rust (`edition = 2024`). It is engineered for zero-glitch scrubbing across **25,000+ high-megapixel (61 MP+)** files spread across multiple open folder tabs using bounded RAM/VRAM budgets, seek-based embedded RAW extraction, multicore SIMD decoding, and a custom `wgpu` fragment shader inside `eframe`/`egui`.

## System Overview

```mermaid
flowchart TB
    CLI["New Process Launch (CLI / Explorer)"] -->|try_lock + TCP IPC| SI["SingleInstanceGuard (src/single_instance.rs)"]
    SI -->|OpenFolders / Focus| UI["UI Thread (RawSuitePickApp + Multi-Tab Workspace)"]
    UI -->|scan_folder_fast| Scan["Fast Folder Scanner (walkdir + rayon)"]
    UI -->|Visible range & epochs| ThumbPool["Thumbnail Worker Pool (sc-thumb-0..N)"]
    ThumbPool <-->|SCJ1 JPEG disk cache| DiskCache["Disk Cache (%LOCALAPPDATA%/rawsuite-pick/cache/thumbs)"]
    ThumbPool -->|256 MB ByteLruCache| MemCache["Bounded RAM Caches (256 MB Thumb + 768 MB Main)"]
    UI -->|Selection + Lookahead + CancelGen| MainPool["Main Worker Pool (sc-main-0..M, Heavy Gate = 2)"]
    MainPool -->|768 MB ByteLruCache| MemCache
    UI -->|256 KB header reads| ExifPool["Background EXIF Worker (sc-exif-bg)"]
    MainPool -->|Async VRAM enqueue| GPUUpload["sc-gpu-upload Thread (GpuUploaderHandle)"]
    GPUUpload -->|512 MB VRAM LRU| GPU["wgpu Shader Viewport (GpuViewportState)"]
    UI -->|PaintCallback| GPU
    UI -->|Confirmed Batch| Trash["OS Recycle Bin (trash::delete_all)"]
    UI -->|Auto-save / Tab Switch / Exit| Session["Session Store (%LOCALAPPDATA%/rawsuite-pick/sessions/*.json)"]
```

## Module Structure

| File | Responsibility |
| :--- | :--- |
| [src/main.rs](../src/main.rs) | CLI parsing (`clap` accepting multiple folder paths), OS single-instance check (`acquire_or_forward`), `wgpu` high-performance adapter & 16384 px texture limit setup, embedded window icon, `eframe::run_native`. |
| [src/single_instance.rs](../src/single_instance.rs) | Pure-`std` `File::try_lock()` single-instance lock + localhost TCP IPC server (`sc-ipc-server`) forwarding new folders and window focus commands from secondary launches to the running instance. |
| [src/lib.rs](../src/lib.rs) | Library exports exposing all core modules for binary and integration test targets. |
| [src/model.rs](../src/model.rs) | Compact domain models: `ImageEntry` (~320 bytes), `CullFlag`, `ViewMode`, `FilterMode`, `SortMode`, `DecodeTier`, `DecodedFrame`, `ImageStats`, `ExifSummary`, `TrashBatchKind`, `TrashLogEntry`, `MemoryBudgetStats`. |
| [src/scanner.rs](../src/scanner.rs) | `scan_folder_fast` parallel directory listing (<50 ms for 5,000+ files), bounded 256 KB header EXIF extraction (`extract_exif_summary`), and deterministic sorting (`sort_entries`). |
| [src/raw_preview.rs](../src/raw_preview.rs) | 256 KB header-only TIFF/RAF parsing + `seek`/`read_exact` embedded JPEG extraction (`EmbeddedJpegTarget::FastThumb` vs `Largest`) and `rawler` full RAW demosaicing fallback/override. |
| [src/decoder.rs](../src/decoder.rs) | `zune-jpeg` SIMD JPEG decoding, `fast_image_resize` SIMD downscaling, EXIF orientation normalization, JPEG-compressed `SCJ1` disk thumbnail cache, RGB+Luma histogram, clipping %, and Laplacian sharpness scoring. |
| [src/pipeline.rs](../src/pipeline.rs) | Multicore `ImagePipeline` enforcing hard byte budgets (`256 MB` thumb RAM, `768 MB` main RAM), max `2` concurrent heavy 61 MP decodes (`HeavyPermit`), visible-first thumbnail queue, directional lookahead prefetching, and `sc-exif-bg` batch hydration. |
| [src/gpu_canvas.rs](../src/gpu_canvas.rs) | `GpuViewportState`, `sc-gpu-upload` async texture uploader (`GpuUploaderHandle`), 512 MB VRAM LRU cache, and `ViewportPaintCallback` (`egui_wgpu::CallbackTrait`). |
| [src/shader_viewport.wgsl](../src/shader_viewport.wgsl) | WGSL vertex & fragment shaders for aspect-correct zoom/pan, alpha checkerboard, linear-space EV exposure trim, clipping warnings, and Sobel focus peaking. |
| [src/trash_ops.rs](../src/trash_ops.rs) | Recycle-Bin-only deletion (`trash::delete_all` / `trash::delete`) and target collection with strict safety invariants. |
| `rawsuite-pick-core/src/grouping.rs` | AI grouping & sharpness domain models: `GroupId`, `SubjectDetection`, `EyeHeadRoi`, `SharpnessBreakdown`, `SharpnessPriority`, `SimilaritySensitivity`, `DuplicateGroup`, `GroupingResult`. |
| `rawsuite-pick-io/src/ai_vision.rs` | Visual embedding extraction (384-dim L2-normalized spatial color + Sobel gradient), `dHash`, saliency/AF-prior ROI proposals, and hierarchical Tenengrad/Laplacian ROI sharpness scoring. |
| `rawsuite-pick-io/src/grouping.rs` | Multi-signal burst clustering (EXIF `CaptureTime` window + `dHash` + cosine similarity Union-Find) and `#1` sharpest ranking. |
| [src/persistence.rs](../src/persistence.rs) | Per-folder JSON session persistence (`*.json`) and AI feature/grouping cache (`*.ai.json`) in OS local app data, plus Lightroom/Darktable-compatible `.xmp` sidecar export. Settings > Cache configures startup, daily, and on-change age/size cleanup for disk thumbnails and app-managed AI cache files, with a manual Clean Now action; folder-local AI sidecars and culling/session data are preserved. |
| [src/app.rs](../src/app.rs) | `RawSuitePickApp` (`eframe::App`) and `FolderTab`: splash screen, multi-folder tab bar, bounded 450-slot UI thumbnail LRU, Loupe/Grid/2-Up Compare views, large Flag/Reject/Star/Trash dock, inspector, and modals. |

## Memory Budget & Concurrency Guarantees (25,000+ 61 MP Files)

| Pool / Cache | Cap / Limit | Behavior on Overflow |
| :--- | :--- | :--- |
| Image index (`Vec<ImageEntry>` across 5 tabs) | ~8–10 MB total for 25,000 items | Lightweight metadata only; no full-file buffers stored |
| RAM Thumbnail Cache (`ByteLruCache`) | **256 MB** (`MAX_THUMB_RAM_BYTES`) | Evicts LRU frames; reloads from `SCJ1` disk cache in `<1 ms` |
| RAM Main Frame Cache (`ByteLruCache`) | **768 MB** (`MAX_MAIN_RAM_BYTES`) | Evicts LRU frames across all tabs |
| Concurrent Heavy 61 MP Decodes (`HeavyPermit`) | **2 threads** (`MAX_CONCURRENT_HEAVY_DECODES`) | Bounds transient decode peaks under ~500 MB |
| UI GPU Thumbnail Textures (`thumb_textures`) | **450 textures** (~120 MB VRAM) | Drops LRU `TextureHandle`s immediately freeing VRAM |
| Main GPU Viewport Textures (`VramTextureCache`) | **512 MB** (`MAX_MAIN_VRAM_BYTES`) | Evicts LRU `wgpu::Texture`s; allows at least 1 active 61 MP frame |
