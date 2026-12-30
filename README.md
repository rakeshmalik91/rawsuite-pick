<p align="left">
  <img src="resources/icons/rawsuite-pick-128.png" alt="RawSuite: Pick" width="72" />
</p>

# RawSuite: Pick

A high-performance, single-instance, multi-tab GPU-accelerated RAW & photo culling desktop app written in Rust using `wgpu` shaders and `eframe`/`egui` — engineered for instant navigation and culling across **25,000+ camera RAW, JPEG, and video files**.

## Key Features

- **Ultra-Fast Seek-Based RAW Pipeline & GPU Demosaic**: 256 KB header probe + direct embedded JPEG extraction for `.ARW`, `.CR2`, `.CR3`, `.NEF`, `.RAF`, `.DNG`, `.ORF`, `.RW2`, and more. Separate persisted **Navigating** (`Quick Look` default, `RAW 25%`, `RAW 50%`) and **On Zoom** (`Embedded Full-Res` default, `RAW 100%` GPU via `wgpu` WGSL Bayer demosaic, `Disable`) dropdowns, while always exporting full resolution. Procreate `.procreate` files display and export actual canvas dimensions.
- **Bounded Memory & `SCJ1` Disk Cache**: Hard LRU caps (`256 MB` thumb RAM, `768 MB` main RAM, `512 MB` main VRAM, `450` UI textures) with directional lookahead prefetching.
- **GPU Viewport (`wgpu`)**: Linear-light EV exposure trim, highlight/shadow clipping (`J`), Sobel focus peaking (`K`), pinch-to-zoom, and live RGB+Luma histogram.
- **Tactile Culling, Shortcuts & Multiselect**: Pick (`P`), Unmark (`U`), Reject (`X`), 1–5 Stars (`1`–`5`), Grid (`G`), 2-Up Compare (`C`), Multiselect (`Ctrl+Click`, `Shift+Click`, `Shift+←/→`, `Ctrl+A`, plus right-click **Move selected to folder** into sibling/`PICKED`/`REJECTED`/browsed folders), customizable multi-binding shortcuts (`Settings → Shortcuts`), radial dial fullscreen controls, Fullscreen (`F` / `F11`, filmstrip `Shift+F`), `Ctrl+C` clipboard copy, and OS Recycle-Bin-only trash.
- **AI Burst Grouping & Stacking**: Groups visually similar bursts via EXIF `CaptureTime`, `dHash`, 384-dim embeddings, AF `FocusPoint`, and subject/eye ROI sharpness with inline stack expansion and `Pick #1 Best`.
- **Video, Export & App Handoff**: Video browsing/playback via `ffmpeg`/`ffprobe`, EXIF-preserving export, external editor handoff (RawSuite: Develop, Lightroom, GIMP, RawSuite - StarStacker), multi-tab folders, and system tray.
- **Local Network Fullscreen Share**: Built-in LAN web share (unified port `7878` with RawSuite: Develop) mirroring the full interactive fullscreen UI to iPad/tablet browsers with touch, pinch-zoom, and Apple Pencil support while keeping the desktop in windowed mode.

## Screenshots

<img src="docs/assets/screenshot.jpg" alt="RawSuite: Pick Workspace" width="800" />

<img src="docs/assets/screenshot-fullscreen.jpg" alt="RawSuite: Pick Fullscreen Mode with Radial Dial & Floating Inspector" width="800" />

## Dependencies

- **Rust** (stable toolchain, 2024 edition) & Cargo
- **GPU** with Vulkan / DX12 / Metal support (`wgpu`)
- **Optional**: `ffmpeg` & `ffprobe` on `PATH` (or `RAWSUITE_FFMPEG` / `RAWSUITE_FFPROBE`) for video thumbnails and playback; `exiftool` for extended metadata copy on export

## Build & Test

```powershell
cargo test --workspace
cargo check --workspace --all-targets
cargo build --release --workspace
```

Release binary: `target/release/rawsuite-pick.exe`.

## Releases

Versions use `YYYY.MM.DD`. Releases are built and published by GitHub Actions:
dispatch the **Release** workflow manually (**Actions → Release → Run
workflow**; `version` defaults to today's UTC date) or run
`gh workflow run release.yml [-f version=2026.12.15]`. It builds
Windows/Linux/macOS and publishes one release with zip + MSI + tarball + deb +
AppImage + dmg plus a combined `checksums.txt`, creating/moving the version tag
at the latest `main` commit.

Windows-only local packaging via `.\package-release.bat` is documented in
[docs/releasing.md](docs/releasing.md).

## Quick Start

```powershell
# Launch desktop app
cargo run --release -p rawsuite-pick-app

# Open one or more folders as tabs
cargo run --release -p rawsuite-pick-app -- "D:\Photos\Shoot-A" "D:\Photos\Shoot-B"

# Skip splash screen
cargo run --release -p rawsuite-pick-app -- --no-splash "D:\Photos\Shoot-A"
```

## Documentation

- [Quick Start](docs/quick-start.md)
- [User Guide](docs/user-guide.md)
- [Architecture & Memory Budgets](docs/architecture.md)
- [Image & RAW Pipeline](docs/image-pipeline.md)
- [GPU Rendering](docs/gpu-rendering.md)
- [Culling & Trash Safety](docs/culling-and-trash.md)
- [UI Design & Splash](docs/ui-and-splash.md)
- [Local Network Fullscreen Share](docs/local-share.md)
- [Packaging & Releases](docs/releasing.md)
- [Project Webpage (GitHub Pages)](https://rakeshmalik91.github.io/rawsuite-pick/)

## Authors

- **Rakesh Malik**
- Co-authored by **Gemini 4 Hydrogen**, **Meta Muse Ember 1.1** & **GitHub Copilot Fusion**

## License

MIT — see [LICENSE](LICENSE).
