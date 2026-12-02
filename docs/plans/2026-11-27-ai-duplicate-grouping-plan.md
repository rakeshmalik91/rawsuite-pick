# AI-Based Duplicate / Burst Grouping & Sharpest Selection Plan — RawSuite: Pick

**Date:** 2026-11-27  
**Status:** Implemented  
**Target Crates:** `rawsuite-pick-core`, `rawsuite-pick-io`, `rawsuite-pick-gpu`, `rawsuite-pick-app`

---

## 1. Goals & Scope

Extend RawSuite: Pick beyond exact byte-identical duplicate detection (`batch_tools::find_exact_duplicates`) to intelligent **burst / near-duplicate visual grouping** and **automatic sharpest-frame selection**:
- Group similar frames (burst sequences, slightly reframed shots, identical compositions taken seconds apart).
- Identify the **subject** — with specialized **animal / bird / insect head & eye detection** — and score sharpness where it actually matters (the eye/head, not a sharp branch in the background!).
- Leverage all available camera signals (**EXIF AF `FocusPoint` / AF area**, **GPU Sobel focus peaking metrics**, **YOLO subject/eye detections**) to rank frames in each group and optionally auto-pick (`CullFlag::Picked`) the sharpest keeper(s).

---

## 2. Multi-Signal Grouping Pipeline

```
Folder Entries (sorted by CaptureTime / FileName)
   │
   ├─► Stage 1: Fast Pre-Clustering
   │      ├── EXIF CaptureTime burst window (e.g., <= 3.0s delta, same camera/lens)
   │      └── Perceptual hash (dHash / pHash on 320px thumb) for quick pre-filtering
   │
   ├─► Stage 2: Visual Embedding Similarity (ONNX)
   │      ├── Lightweight vision encoder (MobileCLIP / DINOv2-small / MobileNetV3 ONNX)
   │      ├── L2-normalized 384/512-dim embedding computed from fast 320px thumbnail
   │      └── Cosine similarity >= threshold (e.g., 0.88–0.94, user-tunable)
   │
   ▼
DuplicateGroup { id, member_paths, best_path, scores }
```

---

## 3. Subject, Head/Eye & Sharpness Scoring

A global sharpness score alone fails on wildlife and portraits when a background branch or rock is sharp while the bird's eye is soft. Each candidate frame is scored using a hierarchical ROI strategy:

1. **Stage A — Subject & Wildlife Head/Eye Detection (YOLO ONNX):**
   - Run lightweight **YOLO** (e.g., YOLOv8n/YOLO11n ONNX) for general subject bounding boxes (`person`, `bird`, `cat`, `dog`, `horse`, `insect`/custom wildlife classes).
   - Run a secondary lightweight **Animal / Bird / Insect Head & Eye Keypoint/Box detector** on the cropped subject ROI to locate the **eye / head / beak** region.
2. **Stage B — Camera AF `FocusPoint` & Focus Peaking Integration:**
   - Read camera AF `FocusPoint` / AF area from `rawsuite-pick-io/src/focus_point.rs` (already supports Sony, Nikon `AFInfo2`, Canon, etc.).
   - Combine with local **Tenengrad / Laplacian / Sobel focus-peaking energy** (`rawsuite-pick-io/src/decoder.rs` & `rawsuite-pick-gpu`).
3. **Composite Sharpness Score (`0.0..=100.0`):**
   - **Priority 1 (Eye/Head ROI detected):** `0.70 * eye_head_sharpness + 0.20 * subject_sharpness + 0.10 * af_point_sharpness`
   - **Priority 2 (Subject ROI + AF Point, no eye detected):** `0.60 * subject_sharpness + 0.40 * af_point_sharpness`
   - **Priority 3 (AF Point only):** `0.75 * af_point_sharpness + 0.25 * global_sharpness`
   - **Priority 4 (No subject & no AF Point):** `global_sharpness`
   - **Tie-breaker:** Prefer frames where AF `FocusPoint` falls *inside* the detected subject/head ROI, and penalize clipped highlights (`highlight_clip_pct`).

---

## 4. UI & Workflow Integration (`rawsuite-pick-app`)

- **Batch Tools → `🧠 Group Similar & Pick Sharpest`:**
  - Configurable sensitivity slider (`Strict` / `Balanced` / `Loose` similarity).
  - Background worker with progress bar + cancel button.
- **Filmstrip & Grid Group Visualization:**
  - Group badge (`G1`, `G2`, ...) and sharpness rank (`#1`, `#2`, ...) on thumbnail cards.
  - Filter mode: `Grouped` / `Best per Group`.
  - **Safe Action:** Marks the top frame in each group as `CullFlag::Picked` (and optionally marks lower-ranked duplicates as `CullFlag::Rejected` only when explicitly chosen by the user in a preview modal).

---

## 5. Phased Implementation Plan

1. **Phase 1 — Core Models & Persistence (`rawsuite-pick-core`, `rawsuite-pick-io`):**
   - Add `GroupId`, `SubjectDetection`, `EyeHeadRoi`, and `SharpnessBreakdown` structs; cache embeddings & detections in `sessions_dir`.
2. **Phase 2 — ONNX Inference (`rawsuite-pick-io`):**
   - Integrate `ort` (DirectML/CoreML/CPU) for embedding extraction + YOLO subject/head/eye detection on 320–640 px decoded thumbnails/previews.
3. **Phase 3 — ROI Sharpness & Grouping Engine:**
   - Combine `focus_point.rs` AF boxes, YOLO subject/eye ROIs, and Sobel/Tenengrad metrics into the composite ranker.
4. **Phase 4 — UI, Review Modal & Hardened Tests:**
   - Group badges, preview modal, and integration tests on burst sequences in `resources/test-images`.
