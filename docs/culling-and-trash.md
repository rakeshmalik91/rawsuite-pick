# Culling Workflow, Trash Safety & Persistence

RawSuite: Pick is built around high-speed, non-destructive photo triage with strict OS Recycle Bin safety guarantees.

## Culling Model ([src/model.rs](../src/model.rs))

Every `ImageEntry` carries:
- **`CullFlag`**: `Picked` (Flagged / Keep, `P`), `Unmarked` (`U`), or `Rejected` (`X`).
- **Star Rating (`0..=5`)**: Set via large interactive `★` buttons or keyboard keys `1`–`5` (`0` clears).

### Large Action Dock ([src/app.rs](../src/app.rs))

The bottom Action Dock provides oversized, high-contrast buttons directly beneath the canvas:
- **Prev / Next** (`◀` / `▶`) and **Auto-Next (`A`)** toggle (automatically advances to the next photo after flagging or rating)
- **✓ FLAG / PICK (`P`)** — Emerald highlight button
- **○ UNMARK (`U`)** — Neutral slate button
- **✕ REJECT (`X`)** — Crimson button
- **★ ★ ★ ★ ★ (`1`–`5` / `0`)** — Large interactive star bar
- **🗑 Trash Current (`Del`)**, **🗑 Trash Rejected (`N`)**, **🗑 Trash Flagged (`N`)**

## Filtering, Sorting & 2-Up Compare

- **Filters**: `All`, `Flagged / Picks`, `Unmarked`, `Rejected`, `1+ ★` through `5 ★`, plus live filename search.
- **Sorting**: `FileName`, `CaptureTime` (EXIF DateTimeOriginal), `FileSizeDesc`, `RatingDesc`, `FlagStatus`.
- **2-Up Compare (`C` / `Shift+C`)**: Pins a reference shot in Slot A (`PINNED A`) and compares it side-by-side against the live selection in Slot B (`LIVE B`) with synchronized pan, zoom, and GPU inspection overlays.

## Recycle-Bin-Only Safety Policy ([src/trash_ops.rs](../src/trash_ops.rs))

> **Hard Safety Invariant**: RawSuite: Pick never calls `std::fs::remove_file` or `std::fs::remove_dir_all` on user media.

1. All trash buttons (`Trash Current`, `Trash Rejected`, `Trash Flagged`, `Trash Unmarked`) first run `collect_trash_targets` and open a **confirmation modal** displaying the exact count, safety guarantee banner, and scrollable list of filenames.
2. Upon confirmation, `move_paths_to_trash` invokes `trash::delete_all` (falling back per-file to `trash::delete` on partial lock errors), moving files strictly to the OS Recycle Bin / Trash.
3. Trashed files are immediately evicted from `ImagePipeline` RAM caches, `thumb_textures`, and `GpuViewportState` VRAM caches, and logged to `trash_history` (visible in the right Inspector).

## Persistence & Export ([src/persistence.rs](../src/persistence.rs))

- **Folder Sessions**: Automatically saved in `%LOCALAPPDATA%\rawsuite-pick\data\sessions\<blake3(folder)>.json` (preserving flags, star ratings, `auto_advance`, last selected filename, and `trash_history`) without modifying source folders or RAW files.
- **Copy Picks**: Copies all `Picked` files to a chosen destination folder.
- **Export XMP Sidecars**: Writes standard Adobe/Lightroom/Darktable-compatible `.xmp` sidecar files (`xmp:Rating`, `xmp:Label`, `lr:pick`) next to flagged/rated images on demand.
