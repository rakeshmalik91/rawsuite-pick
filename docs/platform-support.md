# Platform Support Matrix — RawSuite: Pick

Windows is the primary, fully tested platform. Linux and macOS support is in active bring-up via [linux-macos-support.md](plans/linux-macos-support.md).

## Feature Status by OS

| Area | Windows | Linux (`x86_64`) | macOS (`arm64`) | Notes |
| --- | --- | --- | --- | --- |
| RAW/JPEG/HEIC decode, burst grouping, XMP & session persistence | Supported & tested | Supported (CI-tested) | Supported (CI-tested) | Pure Rust / cross-platform |
| GPU viewport (`wgpu`: DX12 / Vulkan / Metal) | Supported & tested | Supported (untested on hardware GPU) | Supported (untested on hardware GPU) | CI runs headless without physical GPU |
| Single-instance IPC (`single_instance.rs`) | Supported & tested | Supported | Supported | File lock + loopback TCP |
| Keyboard shortcuts (`Ctrl` / `Cmd`) | Supported & tested | Supported (`Ctrl`) | Supported (`Cmd` via `modifiers.command`) | — |
| `Ctrl+C` / `Cmd+C` file-list clipboard copy | Supported (`CF_HDROP`) | **Unimplemented** | **Unimplemented** | Gated `#[cfg(windows)]` in `shortcuts.rs` |
| External file drag-and-drop (`DoDragDrop`) | Supported (OLE `CF_HDROP`) | **Unsupported** | **Unsupported** | Windows OLE-only |
| OS Trash / Recycle Bin (`file_ops.rs`) | Supported (`SHFileOperationW`) | Supported (`trash` crate: freedesktop.org) | Supported (`trash` crate: Finder/NSFileManager) | App-managed culling trash & `trash_ops` both support all 3 OSes |
| File associations & Explorer context menus (`win_shell.rs`) | Supported & tested (`HKCU` registry) | **Unimplemented** (`.desktop` pending) | **Unimplemented** (`Info.plist` pending) | Settings toggles are Windows-only stubs off-Windows |
| Sibling Develop / StarStacker auto-detect | Supported & tested | Supported (`~/.local/bin`, `/usr/local/bin`, `/usr/bin`, `PATH`) | Supported (`/Applications/RawSuite*.app`, `PATH`) | Manual path override works on all OSes |
| Video thumbnails & playback (`ffmpeg` / `ffprobe`) | Supported & tested | Supported via `PATH` / `RAWSUITE_FFMPEG` (**untested on CI**) | Supported via `PATH` / `RAWSUITE_FFMPEG` (**untested on CI**) | Requires system `ffmpeg`/`ffprobe` off-Windows |
| In-app Updater check & download | Supported (`.msi` / `-win64.zip`) | Asset matching implemented (`.AppImage` / `-linux*.tar.gz`), **untested** | Asset matching implemented (`.dmg` / `-macos*.tar.gz`), **untested** | Linux/macOS release bundles not yet published |
| Packaging & Installers | `.msi` + `-win64.zip` | **Unimplemented** | **Unimplemented** | Tarball/AppImage/DMG + signing planned |

## Untested on Linux / macOS
- Interactive GUI rendering on X11, Wayland, and macOS Retina/Metal.
- `tray-icon` system tray integration on GNOME/KDE (StatusNotifier) and macOS menu bar.
- Video thumbnailing and playback via system `ffmpeg`/`ffprobe`.
- End-to-end auto-update download and package launch on Linux/macOS.
