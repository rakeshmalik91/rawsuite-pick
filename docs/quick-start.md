# Quick Start User Guide — RawSuite: Pick

Get started culling RAW photos, burst sequences, and videos in **RawSuite: Pick** in a few minutes.

---

## 1. Launch & Open Folders

- **Launch** `rawsuite-pick.exe` (or run `cargo run --release -p rawsuite-pick-app`).
- Open one or more shoot folders as tabs using **Open Folder** (`Ctrl+O` / `Ctrl+T`), or drag-and-drop folders onto the window.
- Toggle subfolder recursion if your shoot is organized in nested folders.

---

## 2. Navigate & Inspect

- **Switch Views:**
  - **`E` — Loupe:** Single-image inspection with wheel/pinch zoom, drag pan, and `Z` / double-click (`1:1` ↔ `Fit` `F`). When zoomed in, drag the bottom-right **minimap** to pan, or click **`▾`** to collapse it into a compact pill.
  - **`G` — Grid:** Multi-column contact sheet with quick Pick/Reject controls and inline burst stack expand/collapse.
  - **`C` — 2-Up Compare:** Side-by-side split-screen GPU comparison between `PINNED A` (`Shift+C`) and `LIVE B`.
- **Inspection Tools:**
  - **`R`:** Toggle 16-bit Full RAW sensor demosaicing (on top of instant embedded JPEG previews).
  - **`K` / `J`:** Toggle GPU Focus Peaking / Highlight & Shadow Clipping alerts.
  - **`I`:** Toggle the right Inspector (RGB+Luma histogram, Laplacian sharpness score, EV exposure trim, EXIF metadata).

---

## 3. Culling, Ratings & Burst Stacks

- **Flag Photos:** **`P`** = Pick (`✓`), **`X`** = Reject (`✕`), **`U`** = Unmark (`○`).
- **Rate Photos:** **`1`–`5`** stars, **`0`** to clear.
- **Auto-Advance (`A`):** Automatically steps to the next photo after flagging or rating.
- **Multiselect:** Use `Ctrl+Click`, `Shift+Click`, or `Ctrl+A` in the filmstrip or grid to flag/rate multiple photos at once.
- **AI Burst Grouping:** Toggle `Stacked` / `Unstacked` to group burst sequences around their `#1` sharpest frame, or click **Pick #1 Best** to auto-pick the sharpest frame per stack.

---

## 4. Trash, Export & App Handoff

- **Safe Trash:** Press `Delete` or `Backspace` to move rejected or selected photos to the OS Recycle Bin (with confirmation).
- **Copy / Export / Open In:** Press `Ctrl+C` (Windows) to copy the active file to the clipboard, use **Copy Picks** / **Export XMP** in the Inspector, or hand off directly to **RawSuite: Develop**, **Lightroom**, or **RawSuite - StarStacker**.
