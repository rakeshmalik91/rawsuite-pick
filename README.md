# RawSuite: Pick

**High-performance, single-instance, multi-tab GPU-accelerated RAW & photo culling desktop app built in Rust.**

RawSuite: Pick is engineered for instant, zero-glitch image navigation and culling across **25,000+ 61 MP camera RAW and JPEG photos**—combining seek-based embedded RAW extraction, multicore SIMD decoding, bounded RAM/VRAM caches, directional lookahead prefetching, and a custom `wgpu` inspection shader.

## Key Features

- **Single-Instance & Multi-Folder Tabs**: Launching RawSuite: Pick with new folder paths automatically forwards them to the already-running instance and opens them in tabs (`Ctrl+T`, `Ctrl+W`, `Ctrl+Tab`).
- **Ultra-Fast Seek-Based RAW Pipeline**: Reads only the 256 KB header and seeks directly to embedded JPEG previews inside `.ARW`, `.CR2`, `.CR3`, `.NEF`, `.RAF`, `.DNG`, `.ORF`, `.RW2`, and other RAW containers (choosing medium 1616×1080 previews for instant thumbnails and full 60 MP previews for inspection)—plus on-demand 16-bit full RAW sensor demosaicing (`R`) via `rawler`.
- **Bounded Memory Budgets**: Designed for multi-tab 25,000+ 61 MP workflows with hard LRU caps (`256 MB` thumb RAM, `768 MB` main RAM, `512 MB` main VRAM, `450` UI thumbnail textures, max `2` concurrent heavy 61 MP decodes) and compact `SCJ1` JPEG disk thumbnail caching.
- **GPU-Accelerated Viewport (`wgpu`)**: Asynchronous `sc-gpu-upload` texture transfers onto your discrete GPU (supporting up to `16384 × 16384` px textures), linear-light EV exposure trim, highlight/shadow clipping alerts (`J`), and real-time Sobel focus peaking (`K`).
- **Video Browsing**: Browse and play common video files in the Loupe viewer, alongside photos in folder navigation. FFmpeg and FFprobe must be available on `PATH`; `RAWSUITE_FFMPEG` and `RAWSUITE_FFPROBE` can specify executable paths.
- **Tactile Culling UI & Recycle-Bin Safety**: Large **Flag / Pick (`P`)**, **Unmark (`U`)**, **Reject (`X`)**, and **1–5 Star (`1`–`5`)** controls, Auto-Advance (`A`), **Grid (`G`)**, **2-Up Compare (`C`)**, live RGB+Luma histogram, Laplacian sharpness score, and OS Recycle-Bin-only trash actions (never permanently deletes).
- **External App Integration**: Configure RawSuite: Develop, Lightroom, and RawSuite - StarStacker in Settings; open the active folder in StarStacker from the inspector or folder-tree context menu.
- **System Tray**: Minimizing Pick hides it to the tray; click the tray icon or choose Open to restore it. Choose Exit from the tray menu to close the app.
- **Optional Swipe Navigation**: Horizontal wheel and drag navigation are disabled by default and can be enabled in Settings.

## Quick Start

```powershell
# Run in release mode (recommended for full SIMD & GPU speed)
cargo run --release

# Open one or multiple folders as tabs directly
cargo run --release -- "D:\Photos\Shoot-A" "D:\Photos\Shoot-B"

# Skip splash screen
cargo run --release -- --no-splash "D:\Photos\Shoot-A"
```

## Documentation

- [Architecture, Concurrency & Memory Budgets](docs/architecture.md)
- [Image & RAW Decoding Pipeline](docs/image-pipeline.md)
- [GPU Rendering & Inspection Shaders](docs/gpu-rendering.md)
- [Culling Workflow, Trash Safety & Persistence](docs/culling-and-trash.md)
- [UI Design, Multi-Tabs, Icons & Splash Screen](docs/ui-and-splash.md)
