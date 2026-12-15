# RawSuite: Pick

A high-performance, single-instance, multi-tab GPU-accelerated RAW & photo culling desktop application built for instant navigation and culling across large RAW, JPEG, and video shoots.

## Quick Start

- **Windows:** Run `rawsuite-pick.exe` (or open a folder from the Explorer context menu if installed via MSI).
- **Linux:** Run `./rawsuite-pick` (from the tarball), launch `RawSuite: Pick` from your desktop menu (`.deb`), or run the `.AppImage`.
- **macOS:** Open `RawSuitePick.app` (right-click -> **Open** on first launch because the app is ad-hoc signed, not notarized).

You can also pass one or more folder paths on the command line:

```text
rawsuite-pick "D:\Photos\Shoot-A" "D:\Photos\Shoot-B"
rawsuite-pick --no-splash "D:\Photos\Shoot-A"
```

## Key Shortcuts

- **Views:** `E` Loupe, `G` Grid (`Ctrl+Scroll` to resize thumbnails), `C` 2-Up Compare (`Shift+C` pin A), `F11` Fullscreen (`Esc` exit)
- **Navigation:** `←` / `→` / `Space` step, `PageUp` / `PageDown` jump 10, `Home` / `End` start/end
- **Zoom & Inspection:** `Z` / double-click (`1:1` ↔ `Fit` `F`), `R` Full RAW demosaic, `J` Clipping alerts, `K` Focus peaking, `I` Inspector
- **Culling & Ratings:** `P` Pick, `X` Reject, `U` Unmark, `1`–`5` Stars (`0` clear), `A` Auto-Advance, `Delete` / `Backspace` move to OS Recycle Bin

## Optional External Tools

- **`ffmpeg` & `ffprobe`:** Required only for video playback/thumbnails and `.heic`/`.heif` decoding. Add them to `PATH` or configure their paths in **Settings** (`RAWSUITE_FFMPEG` / `RAWSUITE_FFPROBE`).
- **`exiftool`:** Optional for extended metadata copying during export.

## Documentation & Source

Full documentation, guides, and source code are available on GitHub:

- Repository: https://github.com/rakeshmalik91/rawsuite-pick
- Quick Start: https://github.com/rakeshmalik91/rawsuite-pick/blob/main/docs/quick-start.md
- User Guide: https://github.com/rakeshmalik91/rawsuite-pick/blob/main/docs/user-guide.md

## License

MIT — see [LICENSE](LICENSE).
