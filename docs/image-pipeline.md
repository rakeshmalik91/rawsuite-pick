# Image & RAW Decoding Pipeline

RawSuite: Pick separates thumbnail generation, screen-fit preview decoding, full-resolution zoom decoding, and full RAW sensor demosaicing into distinct tiers (`DecodeTier`) while strictly bounding disk I/O and RAM per frame.

## Supported Formats

- **Standard Images**: `.jpg`, `.jpeg`, `.png`, `.webp`, `.tif`, `.tiff`, `.bmp`, `.gif`, `.ico`
- **Camera RAW Formats**: `.arw`, `.cr2`, `.cr3`, `.crw`, `.nef`, `.nrw`, `.raf`, `.orf`, `.ori`, `.rw2`, `.dng`, `.pef`, `.srw`, `.erf`, `.rwl`, `.3fr`, `.fff`, `.iiq`, `.kdc`, `.mef`, `.mos`, `.mrw`, `.x3f`

## Seek-Based RAW Embedded Preview Extraction ([src/raw_preview.rs](../src/raw_preview.rs))

Reading an entire 70 MB `.ARW` file or decoding a 60 MP `JpgFromRaw` just for a 320 px thumbnail wastes huge I/O and RAM. Instead, `extract_embedded_jpeg` reads **only the first 256 KB header** (`HEADER_PROBE_BYTES`), collects all TIFF IFD/SubIFD/RAF candidate JPEG offsets, and seeks directly (`SeekFrom::Start` + `read_exact`) to the exact bytes needed:

- **`EmbeddedJpegTarget::FastThumb`**: Selects the smallest embedded preview `>= 48 KB` (for Sony 61 MP `.ARW` files, this hits the `1616 × 1080` ~150–600 KB `IFD0` preview instead of the 12 MB `9504 × 6336` JPEG — **>20× less disk I/O and >30× faster decode**). Used for both thumbnails and fit-view `DecodeTier::Preview` so rapid navigation and culling stay snappy.
- **`EmbeddedJpegTarget::Largest`**: Selects the largest embedded JPEG (e.g., Sony's full `9504 × 6336` `JpgFromRaw`) for razor-sharp `1:1` (`FullRes`) inspection, still skipping ~60 MB of raw sensor payload via targeted seek.
- **CR3 / Stream Fallback**: Scans up to a bounded 24 MB prefix if no TIFF/RAF IFD tag is present.
- **`rawler` Full RAW Demosaic**: Used when no embedded JPEG exists or when the user enables **Full RAW (`R`)**.

## SIMD JPEG, Orientation & Resizing ([src/decoder.rs](../src/decoder.rs))

- **JPEG Decoding**: `zune_jpeg::JpegDecoder` outputs `ColorSpace::RGBA` directly in SIMD with cancellation checkpoints before and after header parsing.
- **Early Source Release**: Raw encoded file/preview byte buffers are explicitly dropped immediately after decoding (`drop(preview)` / `drop(bytes)`) before resizing.
- **EXIF Orientation & SIMD Resize**: Applies tags `1..=8`, then downsamples via `fast_image_resize::Resizer` (`Bilinear` for thumbnails, `CatmullRom` for main previews).

## Compact `SCJ1` Disk Thumbnail Cache

Thumbnails are cached under `%LOCALAPPDATA%\rawsuite-pick\cache\thumbs\` as `<blake3(path + size + mtime)>.scj` containing a 20-byte `SCJ1` header + quality-86 JPEG payload (~18 KB per image instead of 272 KB uncompressed RGBA). Even **25,000 cached thumbnails** occupy only ~450 MB on disk and decode back to RGBA in `<1 ms`.

## Lazy Folder Scanning & EXIF Hydration ([src/scanner.rs](../src/scanner.rs), [src/pipeline.rs](../src/pipeline.rs))

- `scan_folder_fast` traverses directories and collects `ImageEntry` file metadata in tens of milliseconds even on 5,000+ photo shoots.
- `sc-exif-bg` then hydrates EXIF metadata in background batches of 40 using **bounded 256 KB header reads** (`file.take(262_144)`), avoiding full-file memory maps while keeping UI and preview workers completely uncontended.
- **Selective Lookahead Cancellation**: `ImagePipeline::request_selection` tracks a per-task `cancel_flag` and cancels only in-flight decodes that fall outside the new `{current} ∪ lookahead` window (7 directional neighbors: `[+1, +2, +3, -1, +4, +5, -2]` forward, mirrored backward), so rapid navigation or rejection never kills work for the image you are moving to.

## RAW View Mode Benchmark (`DSC00706.ARW`)

Measured in `--release` mode on `resources/test-images/DSC00706.ARW` (`29.6 MB`, `6240 × 4160` Sony `.ARW`) using the `#[ignore]` test `decoder::tests::bench_dsc00706_raw_view_modes`:

```powershell
cargo test --release -p rawsuite-pick-io bench_dsc00706_raw_view_modes -- --ignored --nocapture
```

| Mode | Output | Source | Before (CPU `rawler` demosaic) | After | Speedup |
| :--- | :--- | :--- | ---: | ---: | ---: |
| **Quick Look** | `1616 × 1080` | `FastThumb` (`IFD0` JPEG) | `8.8 ms` | **`8.5 ms`** | — |
| **Embedded Largest (`FullRes`)** | `6240 × 4160` | `JpgFromRaw` (seek + SIMD) | `97.2 ms` | **`110.3 ms`** | — |
| **RAW 25%** | `1616 × 1080` | `FastThumb` (fallback: `rawler`) | `1615.4 ms` | **`9.2 ms`** | **~175× faster** |
| **RAW 50%** | `3120 × 2080` | `JpgFromRaw` → 50% SIMD resize | `1563.4 ms` | **`128.5 ms`** | **~12× faster** |
| **RAW 75%** | `4680 × 3120` | `JpgFromRaw` → 75% SIMD resize | `1542.8 ms` | **`129.2 ms`** | **~12× faster** |
| **RAW 100%** (CPU `rawler`) | `6240 × 4160` | Full 16-bit `rawler` demosaic | `1403.6 ms` | — | baseline |
| **RAW 100%** (GPU `wgpu` warm) | `6240 × 4160` | WGSL Bayer demosaic + CCM + sRGB | `1403.6 ms` | **`80.9 ms`** | **~17.3× faster** |

### `RAW 100%` CPU Phase Breakdown vs GPU (`DSC00706.ARW`)

- **CPU (`1403.6 ms` total)**: `open = 0.4 ms`, `unpack = 29.5 ms`, `develop/demosaic = 1198.7 ms` (85.4%), `to_dynamic_image = 175.0 ms` (12.5%).
- **GPU (`wgpu` WGSL compute, `rawsuite-pick-gpu/src/raw_demosaic.rs`)**: `80.9 ms` steady-state (`89.3 ms` after initial pipeline setup; one-time `wgpu` adapter/device init adds ~780 ms on the very first `RAW 100%` decode). Unpacks the 16-bit Bayer sensor buffer on CPU (~29.5 ms) and performs demosaic, white balance, camera-to-sRGB 3×3 matrix, sRGB OETF, and `RGBA8` packing on the GPU in parallel. Automatically falls back to CPU `rawler` if no GPU is available or the RAW is non-Bayer (e.g. X-Trans / float).

Previously, `RAW 25%` was slower than `RAW 100%` because it performed a full 100% `rawler` sensor demosaic and then downsampled the RGBA output. Sub-100% modes now decode the camera's embedded JPEG via `zune_jpeg` SIMD (falling back to `rawler` if no embedded JPEG exists), and `RAW 100%` uses GPU `wgpu` Bayer demosaicing with automatic CPU fallback.
