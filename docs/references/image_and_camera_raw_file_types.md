# Comprehensive Guide to Image and Camera RAW File Formats

This document provides an extensive reference of standard raster, vector, HDR, and proprietary camera RAW image file formats.

---

## 1. Standard Raster Image Formats (Web & Print)

Raster images are made up of a fixed grid of pixels.

| Extension(s) | Full Name | Compression | Transparency | Common Use Cases |
| :--- | :--- | :--- | :--- | :--- |
| `.jpg`, `.jpeg`, `.jpe`, `.jfif` | Joint Photographic Experts Group | Lossy | No | Photography, web graphics, universal sharing |
| `.png` | Portable Network Graphics | Lossless | Yes | Web graphics, UI elements, screenshots, logos |
| `.gif` | Graphics Interchange Format | Lossless | Yes (1-bit) | Simple animations, memes, low-color graphics |
| `.webp` | WebP | Lossy / Lossless | Yes | Modern web images (smaller than JPG/PNG) |
| `.avif` | AV1 Image File Format | Lossy / Lossless | Yes | Next-gen web images, HDR support, high efficiency |
| `.heic`, `.heif` | High Efficiency Image Container/Format | Lossy / Lossless | Yes | Default mobile photo format (Apple iOS, modern Android) |
| `.bmp`, `.dib` | Bitmap Image File | Uncompressed | Rare | Windows system graphics, simple legacy raster data |
| `.tif`, `.tiff` | Tagged Image File Format | Lossless / Lossy / None | Yes | Print publishing, archival storage, high-end photography |
| `.jp2`, `.j2k`, `.jpf` | JPEG 2000 | Lossy / Lossless | Yes | Medical imaging, digital cinema, archival |
| `.jxl` | JPEG XL | Lossy / Lossless | Yes | Next-gen replacement for JPEG with backward compatibility |
| `.tga`, `.icb`, `.vda` | Truevision Graphics Adapter (Targa) | Lossless / None | Yes | Video game textures, CGI pipelines |
| `.pcx` | Picture Exchange | Lossless | No | Legacy DOS/Windows graphics |
| `.ppm`, `.pgm`, `.pbm`, `.pnm` | Netpbm Formats | None | No | Simple cross-platform image data exchange |

---

## 2. Vector Image Formats

Vector images are defined by mathematical equations (paths, points, curves) and scale infinitely without losing quality.

| Extension(s) | Full Name | Description / Common Use Cases |
| :--- | :--- | :--- |
| `.svg`, `.svgz` | Scalable Vector Graphics | Standard web vector format (XML-based); logos, icons, UI |
| `.ai` | Adobe Illustrator Artwork | Proprietary format for Adobe Illustrator |
| `.eps` | Encapsulated PostScript | Legacy print and publishing vector exchange |
| `.pdf` | Portable Document Format | Universal document format that natively preserves vector data |
| `.cdr` | CorelDRAW Image | Proprietary format for CorelDRAW |
| `.wmf`, `.emf` | Windows / Enhanced Metafile | Legacy Microsoft Office and Windows vector graphics |
| `.cgm` | Computer Graphics Metafile | ISO standard for CAD, technical illustration, and aviation |
| `.dxf` | Drawing Exchange Format | Autodesk CAD vector interchange format |

---

## 3. High Dynamic Range (HDR) & 3D/VFX Formats

Used primarily in visual effects, 3D rendering, and high-end color grading pipelines.

| Extension(s) | Full Name | Description |
| :--- | :--- | :--- |
| `.exr` | OpenEXR | Industry standard for VFX/CGI; supports 16/32-bit float and multiple layers/passes |
| `.hdr`, `.rgbe` | Radiance HDR | High dynamic range lighting maps (HDRI) for 3D environments |
| `.pfm` | Portable Float Map | Uncompressed floating-point HDR format |
| `.dpx` | Digital Picture Exchange | Standard for digital intermediate (DI) film and cinema workflows |
| `.cin` | Cineon | Legacy Kodak format for scanned motion picture film |
| `.dds` | DirectDraw Surface | Compressed texture format used in 3D video games (DirectX) |
| `.ktx`, `.ktx2` | Khronos Texture | Texture format optimized for GPUs (OpenGL/Vulkan) |

---

## 4. Design & Layered Project Formats

Native working files that store layers, masks, adjustment layers, and text.

| Extension(s) | Application | Description |
| :--- | :--- | :--- |
| `.psd` | Adobe Photoshop | Standard layered raster format (up to 2 GB file size) |
| `.psb` | Photoshop Big (Large Document) | Identical to PSD, supporting files over 2 GB and >30,000 px dimensions |
| `.xcf` | GIMP | Native layered format for GNU Image Manipulation Program |
| `.afphoto` | Affinity Photo | Native layered format for Serif Affinity Photo |
| `.kra` | Krita | Native format for Krita digital painting |
| `.clip` | Clip Studio Paint | Native format for Clip Studio Paint (Manga/Illustration) |
| `.pdn` | Paint.NET | Native layered format for Paint.NET |
| `.ora` | OpenRaster | Open standard for exchanging layered raster images |
| `.cpt` | Corel Photo-Paint | Native format for Corel Photo-Paint |
| `.procreate` | Procreate | Native format for Procreate on iPad; stored as a ZIP container with a `Thumbnail.png` composite preview |

---

## 5. Camera RAW Image File Formats

Camera RAW files contain minimally processed data directly from the camera's image sensor, offering maximum flexibility for white balance, exposure, and dynamic range recovery.

### Open / Universal RAW Formats
| Extension | Developer / Standard | Notes |
| :--- | :--- | :--- |
| `.dng` | Adobe (Digital Negative) | Open archival RAW standard; used natively by Leica, Ricoh, Hasselblad, DJI, GoPro, and smartphones (Apple ProRAW, Android) |
| `.gpr` | GoPro | Based on the DNG standard with additional VC-5 compression |

### Major Camera Manufacturers
| Manufacturer | Extension(s) | Notes |
| :--- | :--- | :--- |
| **Canon** | `.crw`, `.cr2`, `.cr3` | `.crw` (legacy); `.cr2` (TIFF-based); `.cr3` (ISO-based, supports C-RAW compressed format) |
| **Nikon** | `.nef`, `.nrw` | `.nef` (DSLR/Mirrorless); `.nrw` (Coolpix/compact cameras) |
| **Sony** | `.arw`, `.srf`, `.sr2` | `.arw` (modern Alpha cameras); `.srf`/`.sr2` (legacy Cybershot/Mavica) |
| **Fujifilm** | `.raf` | Used across X-Series and GFX medium format cameras |
| **Panasonic** | `.raw`, `.rw2` | `.rw2` is standard for modern Lumix cameras |
| **Olympus / OM System** | `.orf` | Olympus RAW Format |
| **Pentax / Ricoh** | `.pef`, `.dng` | `.pef` (Pentax Electronic File); modern Pentax/Ricoh bodies also shoot native `.dng` |
| **Leica** | `.rwl`, `.raw`, `.dng` | `.rwl` (compact/bridge models); M, SL, and Q series typically shoot native `.dng` |
| **Hasselblad** | `.3fr`, `.fff` | `.3fr` (in-camera RAW); `.fff` (processed/Phocus archive format) |
| **Phase One / Mamiya** | `.iiq`, `.mef` | `.iiq` (Intelligent Image Quality); `.mef` (legacy Mamiya) |
| **Sigma** | `.x3f` | Unique layered sensor format for Foveon X3 sensors |
| **Samsung** | `.srw` | Used in Samsung NX-series mirrorless cameras |
| **Minolta / Konica Minolta** | `.mrw` | Legacy Minolta RAW format |
| **Epson** | `.erf` | Legacy Epson R-D1 digital rangefinder |
| **Kodak** | `.dcr`, `.kdc`, `.k25` | Legacy Kodak digital cameras |
| **Leaf** | `.mos` | Legacy Leaf digital backs |
| **Red Digital Cinema** | `.r3d` | REDCODE RAW (cinema/stills frame grabs) |
| **Blackmagic Design** | `.braw` | Blackmagic RAW (cinema/stills frame grabs) |
| **Apple** | `.dng` (ProRAW) | 12-bit linear DNG combining sensor data with computational photography metadata |

---

## 6. Specialized & Scientific Formats

| Extension(s) | Full Name | Domain |
| :--- | :--- | :--- |
| `.dcm`, `.dicom` | Digital Imaging and Communications in Medicine | Medical imaging (MRI, CT, X-ray) |
| `.fits`, `.fit` | Flexible Image Transport System | Astronomy and astrophysics |
| `.ico`, `.cur` | Windows Icon / Cursor | OS icons and mouse pointers |
| `.icns` | Apple Icon Image | macOS application icons |
| `.qoi` | Quite OK Image Format | Fast, simple lossless compression format |