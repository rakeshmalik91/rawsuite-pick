# User Guide — RawSuite: Pick

**RawSuite: Pick** is a GPU-accelerated photo culling, inspection, and burst-grouping desktop application built for large RAW and JPEG shoots (`25,000+` photos).

For deeper technical references, see:
- [UI Design, Multi-Tabs & Splash Screen](ui-and-splash.md)
- [Culling Workflow, Trash Safety & Persistence](culling-and-trash.md)
- [Image & RAW Decoding Pipeline](image-pipeline.md)
- [GPU Rendering & Inspection Shaders](gpu-rendering.md)
- [Architecture, Concurrency & Memory Budgets](architecture.md)

---

## 1. Multi-Folder Tabs & Navigation

- **Single-Instance & Tabs:** Launching `rawsuite-pick <folder>` forwards folders to the running instance and opens them in tabs (`Ctrl+O` / `Ctrl+T` to open, `Ctrl+W` / middle-click / `×` to close, `Ctrl+Tab` / `Ctrl+Shift+Tab` to switch).
- **Filtering & Sorting:** Filter by flag/star status (`All`, `Picked`, `Rejected`, `Unmarked`, `1★+`, etc.), sort by filename/date/rating, or search by filename.
- **Keyboard Stepping:** `←` / `→` / `Space` to step, `Shift+←` / `Shift+→` to extend/shrink the multi-selection from the anchor thumbnail, `PageUp` / `PageDown` to jump 10 photos, `Home` / `End` to jump to the start or end.
- **Fullscreen (`F11`):** Hides fixed chrome and opens a collapsible, movable **Controls** bar plus movable, resizable floating **Folders**, **Inspector**, **Filmstrip**, and **Workspaces** windows with configurable opacity in **Settings → Workspace** (`Esc` to exit).
- **System Tray:** Minimizing hides the window to the system tray; click the tray icon to restore.

---

## 2. Views & GPU Inspection

- **Loupe (`E`):** High-speed seek-based embedded JPEG previews with on-demand full RAW demosaicing (`R`). Supports cursor-centered scroll zoom, anchored pinch zoom, drag pan, `Z` / double-click (`1:1` ↔ `Fit` `F`), and a collapsible bottom-right zoom **minimap** (`▾` collapse / `<zoom>% ▴` expand pill).
- **Grid (`G`):** Virtualized multi-column contact sheet with visible-range priority decoding, star badges, and per-card Pick/Reject actions.
- **2-Up Compare (`C`):** Pin any image as `Compare A` (`Shift+C`) and compare it against `Live B`.
- **Right Inspector (`I`):**
  - Live RGB + Luminance histogram, Laplacian sharpness score bar, and clipping percentages.
  - Linear-light **EV exposure trim** slider, **Focus Peaking (`K`)**, and **Clipping Alerts (`J`)**.
  - Grouped collapsible EXIF metadata (`Summary`, `Camera & Lens`, `Exposure & Metering`, `Image & Color`, `Date, GPS & Other`), decode/GPU timing readout, and live RAM/VRAM telemetry.
- **Video Browsing:** Supported video formats appear in the filmstrip/grid with first-frame thumbnails and play silently in Loupe (via `ffmpeg` / `ffprobe` on `PATH` or `RAWSUITE_FFMPEG` / `RAWSUITE_FFPROBE`).

---

## 3. Culling, Multiselect & AI Burst Stacking

- **Flags & Ratings:** `P` (Pick), `X` (Reject), `U` (Unmark), `1`–`5` stars, `0` (clear), `A` (toggle Auto-Advance), and **Unmark All**.
- **Multiselect:** `Ctrl+Click`, `Shift+Click`, `Shift+←` / `Shift+→`, or `Ctrl+A` applies flag and rating changes across all selected thumbnails.
- **Move/Copy Selected to Folder:** Right-click a thumbnail → **Move selected to folder** lists the last 5 folders picked via **Browse…** that images were moved into with this feature (**Recent folders**, shown by full path and remembered across restarts; moves to sibling, **PICKED**/**REJECTED**, or Recent entries are not added, destinations already listed below are not repeated, and folders that no longer exist are hidden), the first 10 sibling folders of the image — subfolders of the folder containing it (if any), excluding **PICKED**/**REJECTED** — plus **PICKED** and **REJECTED** subfolders of the current folder (created on move when missing), and **Browse…** to pick any folder in the file browser. **Copy selected to folder** works the same way (the selected files are copied with their XMP/develop sidecars and the originals stay in place) with its own last-5 Browse-picked Recent folders, except it does not list **PICKED**/**REJECTED**. When the right-clicked thumbnail is part of the multi-selection, all selected files are transferred; name collisions are suffixed instead of overwritten, and a file already in the destination folder is skipped.
- **AI Burst Grouping & Stacking:**
  - Groups similar burst sequences using EXIF `CaptureTime`, `dHash`, 384-dim visual embeddings, AF `FocusPoint`, and subject/eye ROI sharpness.
  - **Stacked Mode:** Collapses each burst to its `#1` sharpest frame with inline expand/collapse stack boxes.
  - **Pick #1 Best:** Marks the sharpest frame in each group (and optionally ungrouped singles) as Picked.

---

## 4. Trash Safety, Sidecars & Handoff

- **OS Recycle Bin Only:** Batch safe-trash, `Delete` / `Backspace`, and any file replace/overwrite operation move older files only to the OS Recycle Bin after confirmation, with an activity log in the Inspector.
- **XMP Interop & Export:** **Export XMP** writes standard `.xmp` sidecars compatible with **RawSuite: Develop** and Lightroom; **Copy Picks** and **Export** copy/render selected photos with EXIF preservation and color matching. Closing the app during an active export prompts to **Cancel**, **Abort & Exit**, or **Complete & Exit**.
- **External Handoff:** Launch **RawSuite: Develop**, **Lightroom**, **GIMP**, or **RawSuite - StarStacker** directly from the right panel or thumbnail context menu (buttons are hidden when the corresponding app is not integrated/found).
