<p align="left">
  <img src="resources/icons/rawsuite-pick-128.png" alt="RawSuite: Pick" width="72" />
</p>

# RawSuite: Pick

A high-performance, single-instance, multi-tab GPU-accelerated RAW & photo culling desktop app written in Rust using `wgpu` shaders and `eframe`/`egui`.

Engineered for instant, zero-glitch navigation and culling across **25,000+ 61 MP camera RAW and JPEG photos** — combining seek-based embedded RAW extraction, multicore SIMD decoding, bounded RAM/VRAM caches, and directional lookahead prefetching.

## Key Features

- **Single-Instance & Multi-Folder Tabs**: Launching RawSuite: Pick with new folder paths forwards them to the running instance and opens them in tabs (`Ctrl+T`, `Ctrl+W`, `Ctrl+Tab`).
- **Ultra-Fast Seek-Based RAW Pipeline**: Reads only the 256 KB header and seeks directly to embedded JPEG previews inside `.ARW`, `.CR2`, `.CR3`, `.NEF`, `.RAF`, `.DNG`, `.ORF`, `.RW2`, and other RAW containers — plus on-demand 16-bit full RAW sensor demosaicing (`R`) via `rawler`.
- **Bounded Memory Budgets**: Hard LRU caps (`256 MB` thumb RAM, `768 MB` main RAM, `512 MB` main VRAM, `450` UI thumbnail textures, max `2` concurrent heavy 61 MP decodes) and compact `SCJ1` disk thumbnail caching.
- **GPU-Accelerated Viewport (`wgpu`)**: Asynchronous texture uploads, linear-light EV exposure trim, highlight/shadow clipping alerts (`J`), Sobel focus peaking (`K`), pinch-to-zoom, and live RGB+Luma histogram.
- **Tactile Culling, Multiselect & Recycle-Bin Safety**: **Pick (`P`)**, **Unmark (`U`)**, **Reject (`X`)**, **1–5 Star (`1`–`5`)**, Auto-Advance (`A`), **Grid (`G`)**, **2-Up Compare (`C`)**, thumbnail **Multiselect** (`Ctrl+Click`, `Shift+Click`, `Ctrl+A`) for bulk flagging/rating, **`Unmark All`**, touch-friendly fullscreen workspace (`F11`), `Ctrl+C` File Explorer clipboard copy, and OS Recycle-Bin-only trash actions.
- **AI Burst Grouping & Inline Thumbnail Stacking**: Groups visually similar burst sequences using EXIF `CaptureTime`, `dHash`, 384-dim visual embeddings, AF `FocusPoint`, and hierarchical subject/eye ROI sharpness; stacks groups to their `#1` sharpest frame with inline expand/collapse stack boxes, `Stacked`/`Unstacked` toolbar toggle, and `Pick #1 Best` (with optional ungrouped singles).
- **Video Browsing & Thumbnails**: Browse, thumbnail, and play common video files in the Loupe viewer alongside photos (requires `ffmpeg`/`ffprobe` on `PATH` or via `RAWSUITE_FFMPEG` / `RAWSUITE_FFPROBE`).
- **Export, External App Handoff & System Tray**: Export with embedded-JPEG color matching, persisted export settings, and EXIF preservation; launch RawSuite: Develop, Lightroom, or RawSuite - StarStacker; minimize to system tray; optional horizontal swipe navigation (disabled by default).

## Documentation

- **Quick Start User Guide:** [docs/quick-start.md](docs/quick-start.md)
- **User Guide:** [docs/user-guide.md](docs/user-guide.md)
- **Architecture, Concurrency & Memory Budgets:** [docs/architecture.md](docs/architecture.md)
- **Image & RAW Decoding Pipeline:** [docs/image-pipeline.md](docs/image-pipeline.md)
- **GPU Rendering & Inspection Shaders:** [docs/gpu-rendering.md](docs/gpu-rendering.md)
- **Culling Workflow, Trash Safety & Persistence:** [docs/culling-and-trash.md](docs/culling-and-trash.md)
- **UI Design, Multi-Tabs, Icons & Splash Screen:** [docs/ui-and-splash.md](docs/ui-and-splash.md)
- **Packaging & GitHub Releases:** [docs/releasing.md](docs/releasing.md)

## Workspace Crates

| Crate                | Purpose                                                                                                                                                                                                                                                           |
| :---------------------| :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| `rawsuite-pick-core` | Pure-Rust domain model, culling state (`CullFlag`, star ratings, `SCJ1` cache index), AI grouping/sharpness breakdown models, bounded memory budgets, and directional prefetch scheduling.                                                                        |
| `rawsuite-pick-io`   | Seek-based embedded RAW preview extraction, on-demand full RAW demosaicing via `rawler`, EXIF/focus-point parsing, visual embeddings & ROI sharpness grouping, `.xmp` & AI cache persistence, EXIF-preserving export, and FFmpeg/FFprobe video thumbnails/frames. |
| `rawsuite-pick-gpu`  | Portable `wgpu` inspection pipeline with linear-light EV exposure trim, highlight/shadow clipping alerts (`J`), Sobel focus peaking (`K`), and RGB+Luma histogram computation.                                                                                    |
| `rawsuite-pick-app`  | `eframe`/`egui` single-instance, multi-tab desktop application with Grid (`G`), Loupe, 2-Up Compare (`C`), touch-friendly fullscreen, tactile culling controls, external app handoff, and system tray support.                                                    |

## Build & Test

```powershell
cargo test --workspace
cargo check --workspace --all-targets
cargo build --release --workspace
```

Release binaries are written to `target/release/rawsuite-pick.exe` (Windows GUI subsystem, no terminal window).

## Quick Start

Launch the desktop app:

```powershell
# Run in release mode (recommended for full SIMD & GPU speed)
cargo run --release -p rawsuite-pick-app

# Open one or multiple folders as tabs directly
cargo run --release -p rawsuite-pick-app -- "D:\Photos\Shoot-A" "D:\Photos\Shoot-B"

# Skip splash screen
cargo run --release -p rawsuite-pick-app -- --no-splash "D:\Photos\Shoot-A"
```

## Authors

- **Rakesh Malik**
- Co-authored by **Gemini 4 Hydrogen**, **Meta Muse Ember 1.1** & **GitHub Copilot Fusion**

## License

MIT — see [LICENSE](LICENSE).
