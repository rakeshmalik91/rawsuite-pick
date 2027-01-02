# Image & RAW Decoding Pipeline

RawSuite: Pick separates thumbnail generation, screen-fit preview decoding, full-resolution zoom decoding, and full RAW sensor demosaicing into distinct tiers (`DecodeTier`) while strictly bounding disk I/O and RAM per frame.

## Supported Formats

- **Standard Images**: `.jpg`, `.jpeg`, `.png`, `.webp`, `.tif`, `.tiff`, `.bmp`, `.gif`, `.ico`
- **Camera RAW Formats**: `.arw`, `.cr2`, `.cr3`, `.crw`, `.nef`, `.nrw`, `.raf`, `.orf`, `.ori`, `.rw2`, `.dng`, `.pef`, `.srw`, `.erf`, `.rwl`, `.3fr`, `.fff`, `.iiq`, `.kdc`, `.mef`, `.mos`, `.mrw`, `.x3f`

## Seek-Based RAW Embedded Preview Extraction ([src/raw_preview.rs](../src/raw_preview.rs))

Reading an entire 70 MB `.ARW` file or decoding a 60 MP `JpgFromRaw` just for a 320 px thumbnail wastes huge I/O and RAM. Instead, `extract_embedded_jpeg` reads **only the first 256 KB header** (`HEADER_PROBE_BYTES`), collects all TIFF IFD/SubIFD/RAF candidate JPEG offsets, and seeks directly (`SeekFrom::Start` + `read_exact`) to the exact bytes needed:

- **`EmbeddedJpegTarget::FastThumb`**: Selects the smallest embedded preview `>= 48 KB` (for Sony 61 MP `.ARW` files, this hits the `1616 × 1080` ~150–600 KB `IFD0` preview instead of the 12 MB `9504 × 6336` JPEG — **>20× less disk I/O and >30× faster decode**). Used for both thumbnails and fit-view `DecodeTier::Preview` so rapid navigation and culling stay snappy.
- **`EmbeddedJpegTarget::Largest`**: Selects the largest embedded JPEG (e.g., Sony's full `9504 × 6336` `JpgFromRaw`) for razor-sharp `1:1` (`FullRes`) inspection, still skipping ~60 MB of raw sensor payload via targeted seek. If only a preview-sized JPEG is available, `FullRes` falls back to sensor demosaicing.
- **CR3 / Stream Fallback**: Scans up to a bounded 24 MB prefix if no TIFF/RAF IFD tag is present.
- **`rawler` Full RAW Demosaic**: Used when `FullRes` cannot find a full-sized embedded JPEG or when the user enables **Full RAW (`R`)**.

## SIMD JPEG, Orientation & Resizing ([src/decoder.rs](../src/decoder.rs))

- **JPEG Decoding**: `zune_jpeg::JpegDecoder` outputs `ColorSpace::RGBA` directly in SIMD with cancellation checkpoints before and after header parsing.
- **Early Source Release**: Raw encoded file/preview byte buffers are explicitly dropped immediately after decoding (`drop(preview)` / `drop(bytes)`) before resizing.
- **EXIF Orientation & SIMD Resize**: Applies tags `1..=8`, then downsamples via `fast_image_resize::Resizer` (`Bilinear` for thumbnails, `CatmullRom` for main previews).
- **Full-Resolution Exports**: Quick exports use the same `FullRes` decoder as zoom inspection, with downscaling disabled; RAW files with only a smaller embedded preview fall back to full sensor demosaicing.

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

| Mode | Output | Source (Byte Size) | Load Time | Notes |
| :--- | :--- | :--- | ---: | :--- |
| **Quick Look** | `1616 × 1080` | `FastThumb` (`208.3 KB`) | **`8.9 ms`** | Raw JPEG decode alone: `7.4 ms` |
| **Full-Res export (`decode_for_export`)** | `6240 × 4160` | `JpgFromRaw` (`2.70 MB`) | — | Shared unbounded `FullRes` decoder; timing not remeasured |
| **Embedded Full-Res (`FullRes 100%`)** | `6240 × 4160` | `JpgFromRaw` (`2.70 MB`) | **`104.1 ms`** | Raw JPEG decode alone: `98.8 ms` |
| **RAW 25%** | `1616 × 1080` | `FastThumb` (`208.3 KB`) | **`9.5 ms`** | Fallback: `rawler` |
| **RAW 50%** | `3120 × 2080` | `JpgFromRaw` → 50% CPU resize | **`179.9 ms`** | ~80 ms spent in CPU SIMD resize |
| **RAW 75%** | `4680 × 3120` | `JpgFromRaw` → 75% CPU resize | **`179.0 ms`** | ~80 ms spent in CPU SIMD resize |
| **RAW 100%** (GPU `wgpu` warm) | `6240 × 4160` | WGSL Bayer demosaic + CCM + sRGB | **`88.2 ms`** | **18.9× faster** than CPU (`94.1 ms` post-init, `807.9 ms` incl. first `wgpu` init) |
| **RAW 100%** (CPU `rawler`) | `6240 × 4160` | Full 16-bit `rawler` demosaic | **`1666.9 ms`** | `open=0.4`, `unpack=30.0`, `demosaic=1405.6`, `to_dynamic_image=231.0 ms` |

### Key Takeaways (`DSC00706.ARW`)

- **Container & Embedded JPEGs**: `28.23 MB` (`29,597,696` bytes) total containing `IFD1` thumbnail (`160 × 120`, `6.1 KB`), `IFD0` medium preview (`1616 × 1080`, `208.3 KB`), and `IFD2` full `JpgFromRaw` (`6240 × 4160`, `2.70 MB`).
- **GPU `RAW 100%` (`88.2 ms` warm)** is faster than both **Embedded Full-Res JPEG (`97–104 ms`)** and **`RAW 50% / 75%` (`~179 ms`)**, because the sub-100% modes pay ~80 ms of CPU SIMD resize overhead on top of the ~99 ms JPEG decode.
- **CPU fallback**: `rawsuite-pick-gpu/src/raw_demosaic.rs` automatically falls back to CPU `rawler` if no GPU is available or the RAW is non-Bayer (e.g. X-Trans / float).
