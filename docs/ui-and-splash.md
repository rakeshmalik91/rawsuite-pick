# UI Design, Multi-Tabs, Single-Instance & Splash Screen

## App Icon Assets ([resources/icons](../resources/icons))

The RawSuite: Pick icon combines a darkroom obsidian squircle backdrop, precision camera viewfinder corner brackets, a luminous cyan-indigo 6-blade optical aperture, an emerald culling pick checkmark, and an amber rating star badge:

- `resources/icons/rawsuite-pick.svg` — Master scalable vector source
- `resources/icons/rawsuite-pick-1024.png`, `512.png`, `256.png`, `128.png`, `64.png` — Anti-aliased RGBA PNG exports (`256.png` embedded in native window/taskbar via `eframe::icon_data::from_png_bytes`, `512.png` displayed on splash & empty state)
- `resources/icons/rawsuite-pick.ico` — Multi-resolution Windows icon (`16`, `24`, `32`, `48`, `64`, `128`, `256` px), embedded directly into the Windows executable via [build.rs](../build.rs)

## Single-Instance & Multi-Folder Tabs ([src/single_instance.rs](../src/single_instance.rs), [src/app.rs](../src/app.rs))

- **Single-Instance Lock + IPC**: RawSuite: Pick holds an OS file lock (`%LOCALAPPDATA%\rawsuite-pick\instance.lock`). Launching `rawsuite-pick <folder>` while an instance is already running forwards the folder path(s) over localhost TCP (`ipc.port`) to the running window, opens them in new tabs (or focuses an already-open tab for that folder), restores/focuses the window, and exits the secondary process immediately.
- **Tab Bar**: Supports opening multiple large shoots side-by-side (`Ctrl+O` / `Ctrl+T` / `+ Folder Tab`), switching via click or `Ctrl+Tab` / `Ctrl+Shift+Tab`, and closing via `×`, middle-click, or `Ctrl+W` (automatically flushing session state and freeing per-tab memory).
- **Bounded UI Thumbnail Textures**: A shared 450-slot `LruCache<PathBuf, egui::TextureHandle>` bounds filmstrip/grid VRAM under ~120 MB across all open tabs; evicted thumbnails reload on scroll from the `SCJ1` disk cache in `<1 ms`.

## Splash Screen ([src/app.rs](../src/app.rs))

On launch (unless `--no-splash` is passed), `RawSuitePickApp::render_splash_overlay` renders a centered darkroom splash card while background folder scanning and decoder thread pools initialize concurrently:
- Displays the 104×104 px RawSuite: Pick emblem, title, active `wgpu` GPU adapter summary, and worker thread count
- Shows live boot progress (`Initializing wgpu` → `Warming bounded RAM/VRAM pools` → `Indexing folder`)
- Dismisses automatically after `1.25s` (once initial scan finishes) or immediately on any click / `Space` / `Enter` / `Esc`.

## Workspace Views & Panels

1. **Top Toolbar + Tab Bar**: Folder tab opener, subfolder recursion toggle, view switcher (`Loupe`, `Grid`, `2-Up`), status/star filter pills, sort mode, filename search, `Full RAW [R]`, `Peak [K]`, `Clip [J]`, `Inspector [I]`, live RAM/VRAM telemetry badge, and shortcut help (`?`).
2. **Main Canvas**:
   - **Loupe (`E`)**: GPU-rendered full viewport with cursor-centered wheel zoom, pinch zoom anchored to the gesture center, drag pan, collapsible bottom-right zoom minimap (`▾` collapse button / `<zoom>% ▴` expand pill), and `1:1` (`Z`) / `Fit` (`F`).
   - **Grid (`G`)**: Virtualized `ScrollArea::show_rows` multi-column contact sheet with visible-range priority decoding and per-card quick Pick/Reject buttons.
   - **2-Up Compare (`C`)**: Split-screen GPU comparison between `PINNED A` and `LIVE B`.
3. **Right Inspector (`I`)**: Live RGB + Luminance histogram, Laplacian sharpness score bar, highlight/shadow clipping percentages, EV exposure trim slider, grouped collapsible EXIF metadata (`Summary`, `Camera & Lens`, `Exposure & Metering`, `Image & Color`, `Date, GPS & Other`) + pipeline timing table, live RAM/VRAM memory budget readout, batch safe-trash controls, Copy Picks / Export XMP buttons, and Recycle Bin activity log. Folder-tree and Inspector wheel scrolling is accelerated 10×.
4. **Bottom Filmstrip**: Smooth horizontal virtualized thumbnail strip with mouse-wheel horizontal scroll, auto-centering, flag badges, `RAW` tags, video badges, and star indicators.
5. **Video Playback**: MP4, MOV, M4V, AVI, MKV, WebM, MTS/M2TS, MPG/MPEG, 3GP, WMV, FLV, VOB, and OGV files appear in folder navigation, show first-frame thumbnails in the filmstrip/grid, and play in Loupe. Playback uses FFmpeg/FFprobe and thumbnails use FFmpeg from `PATH`; playback can use executable overrides `RAWSUITE_FFMPEG` and `RAWSUITE_FFPROBE`, and thumbnail generation uses `RAWSUITE_FFMPEG`. Playback is silent.
6. **Fullscreen (`F11`)**: Expands the image/grid to the full viewport and replaces fixed chrome with a collapsible, movable **Controls** bar and large touch controls for navigation, zoom, views, flags, and ratings. Folders, Inspector, Filmstrip, and Workspaces open as movable, resizable floating windows with configurable opacity (50% default in **Settings → Workspace**); `Esc` or `Exit` returns to the regular layout.
7. **System Tray**: Minimizing the window hides it to the tray. Click the tray icon or choose Open to restore it; choose Exit in the tray menu to close the app.

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl + O` / `Ctrl + T` | Open folder in new tab |
| `Ctrl + W` | Close current folder tab |
| `Ctrl + Tab` / `Ctrl + Shift + Tab` | Next / Previous folder tab |
| `Ctrl + C` (Windows) | Copy active file to the clipboard for pasting in File Explorer |
| `←` / `→` / `Space` | Previous / Next photo |
| `PageUp` / `PageDown` / `Home` / `End` | Jump 10 photos or jump to start/end |
| `P` / `X` / `U` | Flag (Pick) / Reject / Unmark |
| `1`–`5` / `0` | Assign 1–5 star rating / Clear rating |
| `Delete` / `Backspace` | Move current image to OS Recycle Bin (with confirmation) |
| `E` / `G` / `C` | Loupe / Grid / 2-Up Compare view |
| `Shift + C` | Pin current image as Compare A |
| `Z` / Double-click | Toggle `1:1` (100%) zoom (Fit to screen is unbound by default) |
| Two-finger pinch | Zoom around the pinch center in Loupe and Compare views |
| `R` | Toggle Full RAW sensor demosaicing |
| `K` / `J` | Toggle GPU Focus Peaking / Highlight & Shadow Clipping |
| `I` / `Shift + F` / `A` | Toggle Inspector / Filmstrip / Auto-Advance |
| `F` / `F11` / `Esc` | Enter fullscreen / exit fullscreen |
| `F1` / `?` | Toggle keyboard shortcut modal |
| Settings → Workspace | Enable horizontal swipe navigation (off by default), fullscreen floating panel opacity |
| Settings → Fullscreen Controls | Choose radial dial (default) or horizontal list, and customize visible buttons |
| Settings → Shortcuts | Customize single or multiple bindings per action (updates tooltips, menus, and Help modal live) |
| Settings → File Associations | Explorer folder context menu & per-extension Windows file associations |
| Settings → Updates | Startup update check toggle & manual check/install |
