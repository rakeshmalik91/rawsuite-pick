# Comprehensive Guide to Video and Cinema RAW File Formats

This document provides an extensive reference of standard video container formats and broadcast/cinema RAW video formats.

## 1. Standard Video Container Formats

Video files are typically *containers* (wrappers) that hold video streams, audio tracks, subtitles, and metadata.

| Extension(s) | Full Name | Common Codecs | Common Use Cases | 
| ----- | ----- | ----- | ----- | 
| `.mp4`, `.m4v` | MPEG-4 Part 14 | H.264, H.265 (HEVC), AV1, AAC | Universal playback, streaming, mobile, social media | 
| `.mov` | Apple QuickTime Movie | ProRes, H.264, H.265, DNxHD | Video editing, macOS/iOS, Apple ecosystems | 
| `.mkv` | Matroska Video | H.264, H.265, VP9, AV1, FLAC | Archival, high-definition media with multiple audio/subtitle tracks | 
| `.avi` | Audio Video Interleave | DivX, Xvid, Uncompressed, MJPEG | Legacy Windows video | 
| `.wmv`, `.asf` | Windows Media Video | WMV, VC-1 | Legacy Windows streaming and playback | 
| `.webm` | WebM | VP8, VP9, AV1, Opus/Vorbis | Open, royalty-free web streaming (HTML5) | 
| `.flv`, `.f4v` | Flash Video | Sorenson Spark, VP6, H.264 | Legacy web video (Adobe Flash) | 
| `.mpg`, `.mpeg`, `.m2v` | MPEG-1 / MPEG-2 | MPEG-1, MPEG-2 | DVDs, legacy broadcast television | 
| `.ts`, `.m2ts`, `.mts` | MPEG Transport Stream | MPEG-2, H.264 | Broadcast, Blu-ray Discs, AVCHD camcorders | 
| `.vob` | Video Object | MPEG-2 | DVD video structure | 
| `.3gp`, `.3g2` | 3GPP / 3GPP2 | H.263, H.264, AMR | Legacy 3G mobile phones | 
| `.ogv`, `.ogg` | Ogg Video | Theora, Vorbis | Open-source web video | 
| `.rm`, `.rmvb` | RealMedia | RealVideo | Legacy internet streaming | 
| `.mxf` | Material eXchange Format | XAVC, ProRes, DNxHD, MPEG-2 | Professional broadcast, cinema, archival interchange | 

## 2. Cinema & Broadcast RAW Video Formats

Used in high-end filmmaking, commercial production, and VFX pipelines to retain full sensor dynamic range and color depth.

| Manufacturer / Developer | Extension(s) | Format Name | Notes | 
| ----- | ----- | ----- | ----- | 
| **ARRI** | `.ari`, `.mxf` | ARRIRAW | Uncompressed/lossless sensor data from ARRI Alexa cameras (wrapped in `.mxf` on newer models) | 
| **RED Digital Cinema** | `.r3d` | REDCODE RAW | Wavelet-compressed proprietary RAW video format | 
| **Blackmagic Design** | `.braw` | Blackmagic RAW | Partially de-bayered hardware/software accelerated RAW format | 
| **Apple** | `.mov` | ProRes RAW | Compressed RAW video format developed by Apple (ProRes RAW / ProRes RAW HQ) | 
| **Canon** | `.crm` | Cinema RAW Light | Compressed RAW format used in Canon Cinema EOS cameras (e.g., C70, C300 III, R5 C) | 
| **Sony** | `.mxf` | X-OCN | Extended tonal range Original Camera Negative (used on Venice / Burano) | 
| **Nikon** | `.nev` | N-RAW | Nikon's proprietary compressed RAW video format (based on intoPIX TicoRAW) | 
| **Adobe / CinemaDNG** | `.dng` (sequence) | CinemaDNG | Folder of individual DNG image frames + WAV audio | 
| **Panasonic / Atomos** | `.mov` | ProRes RAW / V-RAW | Often recorded externally via Atomos recorders | 