# Linux & macOS Support Plan — RawSuite: Pick

Status: **in progress (CI + core cross-platform portability implemented 2026-12-14; packaging/release pending)**. Scope: RawSuite: Pick only
(StarStacker is out of scope). Windows remains the primary platform; nothing
in this plan may regress Windows behavior.

Implemented so far:
- Cross-platform GitHub Actions CI (`.github/workflows/ci.yml`) for `windows-latest`, `ubuntu-latest`, and `macos-latest` (clippy, workspace tests).
- `modifiers.command` shortcuts for macOS `Cmd` + Windows/Linux `Ctrl` parity.
- Cross-platform sibling Develop/StarStacker autodetect (`/Applications/RawSuite*.app`, `~/.local/bin`, `/usr/local/bin`, `/usr/bin`) and OS-aware updater asset selection/launch (`.dmg` / `.AppImage` / `.tar.gz`).

## Goals

1. Pick runs natively on Linux (x86_64 first) and macOS (Apple Silicon first)
   with feature parity for culling: RAW/JPEG/video browsing, GPU inspection,
   ratings/flags/trash, sessions (`.rawsuite-pick.json` / SCJ1 caches), export,
   video thumbnails, system tray, single-instance forwarding, and the
   in-app updater.
2. OS integration parity where it matters: default-app file associations,
   "View in RawSuite: Pick" file context menu, OS trash, sibling-app
   (Develop) handoff discovery, and update checks.
3. Reproducible packaging per OS from the same release flow
   (`package-release`-style scripts + GitHub Release assets).

## Non-goals (v1)

- StarStacker on Linux/macOS.
- Explorer-equivalent context menus on day one (see Phase 4 — deferred).
- Distro store submissions (Snap/Flatpak/App Store) — evaluate after tarball /
  AppImage / DMG prove out.
- Intel-Mac or ARM-Linux builds unless they fall out of CI almost for free.

## Current state (audit, 2026-12)

Already portable — no change expected:

- UI/GPU stack is cross-platform: `eframe`/`egui` + `wgpu` (Vulkan/Metal),
  `rawler` RAW previews. XMP/`SCJ1` sidecars are plain files.
- Settings/profile/cache locations already go through the `directories`
  crate (`rawsuite-pick-io/src/persistence.rs`: `BaseDirs`/`ProjectDirs`),
  which resolves XDG (`~/.local/share`, `~/.cache`) and
  `~/Library/Application Support` correctly. The `~/.rawsuite-pick` fallback
  also works unchanged.
- Single-instance + folder forwarding is pure `std`
  (`rawsuite-pick-app/src/single_instance.rs`: `File::try_lock` + loopback
  TCP) — already portable.
- Window icon embedding in `build.rs` early-returns on non-Windows, and
  256/512 PNG icons already exist under `resources/icons/`.
- Clipboard (`arboard`), file dialogs, and the tray (`tray-icon`) use
  cross-platform crates.

Windows-only today — the work items:

| Area | Where | Notes |
| --- | --- | --- |
| Explorer integration (folder + file context menus) | `rawsuite-pick-app/src/app/win_shell.rs` | HKCU registry; stubbed off-Windows already |
| File associations | `win_shell.rs` (`set_file_associations_registered`) | Registry ProgId; off-Windows needs `.desktop`/Info.plist equivalents |
| Updater install-version + MSI launch | `rawsuite-pick-app/src/app/updater.rs` | Reads `InstallVersion`, shells to `msiexec` |
| OS trash (delete file ops) | `rawsuite-pick-app/src/app/file_ops.rs` | `#[cfg(windows)]` SHFileOpW path |
| Drive enumeration in folder tree | `rawsuite-pick-app/src/app/folder_tree.rs` | Windows drives; Unix needs root/home mounts model |
| Ctrl+C copy shortcut | `rawsuite-pick-app/src/app/shortcuts.rs` | Gated `#[cfg(windows)]`; macOS needs Cmd, Linux Ctrl |
| Hidden-console child processes | `rawsuite-pick-app/src/app/video.rs` | ffmpeg spawn flag; no-op off-Windows is fine |
| ffmpeg discovery | `rawsuite-pick-io/src/decoder.rs` (`find_ffmpeg_for_thumbnail`) | Env override exists (`RAWSUITE_FFMPEG`); binary name/`ffmpeg.exe` and HEIC-capable builds vary by OS |
| Develop sibling autodetect | `rawsuite-pick-io/src/persistence.rs` | Scans `LOCALAPPDATA`/`ProgramFiles` for the Develop install |
| Packaging | `package-release.bat`, `installer/rawsuite-pick.wxs` | Windows-only; no CI workflows exist yet |

## Target platforms (tiers)

- **Tier 1 (v1):** Linux x86_64 (Ubuntu 24.04+ baseline, X11 and Wayland),
  macOS `aarch64` (Apple Silicon, macOS 14+).
- **Tier 2 (stretch):** macOS x86_64 (universal binary if CI cost is low),
  Linux `aarch64`.

## Phases

### Phase 0 — Compile-only CI & cfg hygiene (~2–4 days)

- Add GitHub Actions jobs (ubuntu-latest, macos-latest) running
  `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace` on every PR. No packaging yet.
- Fix fallout: gate remaining Windows-only code the way `win_shell.rs`
  already does (real impl on Windows, functional stubs elsewhere — never
  `compile_error!`), fix path-separator assumptions in tests.
- Exit criteria: green CI on all three OSes from a clean checkout.

### Phase 1 — Headless/core bring-up (~1 week)

- Verify profile/cache/session paths land in the right XDG/macOS locations;
  add a `--no-splash` smoke run against a sample photo folder (headless CI
  has no display — run with `xvfb` on Linux) and assert a session file is
  created and readable.
- ffmpeg strategy decision (spike, see Risks): system `ffmpeg` on PATH vs
  bundled static build. `RAWSUITE_FFMPEG` override already exists — keep it.
- Exit criteria: core crates test-pass on Linux/macOS; a folder can be
  scanned, rated, and session-saved headlessly.

### Phase 2 — GUI bring-up (~1–2 weeks)

- Linux: X11 first, then Wayland (winit handles both; watch clipboard and
  drag-and-drop differences). macOS: Metal via wgpu, Retina scaling
  (verify `egui` zoom/PPM defaults), native-looking window controls.
- Keyboard audit: replace `ctrl` checks with `command` where macOS expects
  Cmd (copy/paste/find), keep Ctrl on Linux/Windows. Ungate the Ctrl+C copy
  shortcut per-OS correctly (`shortcuts.rs`).
- Folder tree: replace drive enumeration with Unix roots (Home, `/` mounts
  via `dirs`/mounts listing) behind the existing cfg module boundary.
- GPU parity check: run the existing GPU tests (Sobel peaking, histogram,
  exposure trim) on Vulkan (Linux) and Metal (macOS) hardware; software
  rasterizer (llvmpipe) fallback must still open the app.
- Exit criteria: interactive culling session works end-to-end on both OSes;
  screenshots reviewed for font/rendering regressions.

### Phase 3 — OS integration (~1 week)

- File associations: Linux — install a
  `rawsuite-pick.desktop` (MimeType = supported image/video/RAW types) +
  `update-desktop-database`; macOS — `Info.plist`
  `CFBundleDocumentTypes`/`UTExportedTypeDeclarations` in the `.app`
  bundle + `LSRegister`. Settings toggles gain per-OS backends next to the
  registry ones in `win_shell.rs` (rename module to `os_shell.rs` when a
  third backend lands).
- OS trash: implement freedesktop Trash spec on Linux (or adopt the
  `trash` crate) and `NSFileManager` trashItemAtURL on macOS, behind the
  existing `file_ops` cfg boundary. App-managed culling trash is already
  platform-neutral.
- Sibling handoff: replace `LOCALAPPDATA`/`ProgramFiles` scanning with
  per-OS locations (`/Applications/RawSuiteDevelop.app`, `~/.local/share`
  installs, `PATH` lookup) — keep the explicit user-set path override.
- Tray: verify `tray-icon` on macOS (menu-bar extra) and Linux
  (StatusNotifier — GNOME needs the AppIndicator extension; document it).
- Exit criteria: associations can be toggled from Settings on each OS and
  survive reboot; trash/delete behaves like the native file manager.

### Phase 4 — Context menus (deferred, ~1 week when scheduled)

- Linux: Nautilus extension (Python `nautilus-python`) is the only
  supported hook; other file managers differ. Ship as an optional,
  separately-installed component, off by default.
- macOS: Finder Sync extension (app extension target) — significant
  sandbox/entitlement overhead; only if Phase 3 shows demand.
- Decision point after Phase 3: these are explicitly **not** v1 blockers.

### Phase 5 — Packaging & signing (~1–2 weeks)

- Linux: `.tar.gz` mirroring the Windows zip layout first; then AppImage
  (linuxdeploy) if dynamic-link surprises (ffmpeg, wgpu drivers) stay
  contained. `.deb` only if asked.
- macOS: hand-rolled `.app` bundle (Info.plist, icons from existing PNGs,
  `resources/` layout mirroring Windows) → `.dmg`; code-sign with
  Developer ID + notarize (`notarytool`/`stapler`) so Gatekeeper opens it
  without warnings. Decide universal-binary vs arm64-only by CI time.
- Bundle ffmpeg statically only if the Phase 1 spike says system ffmpeg is
  unreliable (license care: LGPL build, no GPL codecs, ship notices).
- Exit criteria: clean-machine install on Ubuntu 24.04 and macOS 14+
  launches, opens RAW/video folders, associates files (Phase 3), uninstalls
  cleanly.

### Phase 6 — Updates parity (~2–4 days)

- Release assets gain OS suffixes (e.g.
  `rawsuite-pick-v<ver>-linux-x64.tar.gz`,
  `rawsuite-pick-v<ver>-macos-arm64.dmg`); `updater.rs` asset selection
  becomes OS/arch-aware (today: `.msi` / `-win64.zip`).
- Install flow v1: download + open the disk image/installer manually
  (macOS) or `tar` replacement guidance (Linux). In-place self-replace of
  a running `.app` is a non-goal for v1.
- The existing checks (unauthenticated API → `gh` fallback) work unchanged
  cross-platform.

## Testing / QA matrix

- CI: clippy + workspace tests on Windows/Ubuntu/macOS per PR.
- Corpus regression: same RAW/JPEG/HEIC/video sample folders on all three
  OSes; session files written on one OS must open on the others.
- Display: X11 + Wayland (GNOME/KDE), macOS Retina + external monitor,
  llvmpipe software rendering.
- Packaging: clean-VM installs per OS per release (extends
  `docs/releasing.md`).

## Risks & open questions

- **Wayland:** clipboard ownership, global shortcuts, and drag-and-drop
  differ from X11/Win32; budget a spike in Phase 2.
- **ffmpeg availability:** distro builds vary (HEIC/libheif support in
  particular). Mitigation: bundle a static LGPL ffmpeg if Phase 1 shows
  breakage; macOS fallback could shell out to `sips` for HEIC stills.
- **Apple signing costs/tooling:** Developer ID enrollment + notarization
  is mandatory for a frictionless DMG; unsigned fallback is "right-click
  → Open" documentation.
- **GPU variance:** Metal/Vulkan feature differences may expose wgpu
  assumptions that Win32/D3D hid; llvmpipe fallback keeps the app usable.

## Effort summary

| Phase | Estimate |
| --- | --- |
| 0 CI/cfg hygiene | 2–4 days |
| 1 Headless/core | ~1 week |
| 2 GUI bring-up | 1–2 weeks |
| 3 OS integration | ~1 week |
| 4 Context menus (deferred) | ~1 week |
| 5 Packaging/signing | 1–2 weeks |
| 6 Updates parity | 2–4 days |
| **Total to v1 (excl. Phase 4)** | **~5–8 weeks** |
