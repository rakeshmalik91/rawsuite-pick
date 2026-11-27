# AI-Based Blurry Image Auto-Rejection Plan — RawSuite: Pick

**Date:** 2026-11-27  
**Status:** Planned  
**Target Crates:** `rawsuite-pick-core`, `rawsuite-pick-io`, `rawsuite-pick-gpu`, `rawsuite-pick-app`

---

## 1. Goals & Scope

Automatically detect and flag genuinely out-of-focus / motion-blurred images as `CullFlag::Rejected` (never permanently deleted — still protected by RawSuite: Pick's Recycle-Bin-safe workflow) while enforcing **strict safeguards** so photographers never lose unique moments or intentional creative shots.

---

## 2. Blur & Focus Quality Assessment

Evaluating blur accurately requires looking at **where the subject is**, not the whole frame (since shallow depth-of-field wildlife/portrait shots are 80% bokeh by area):

1. **Subject & Head/Eye Detection (YOLO + Keypoint/ROI):**
   - Detect primary subject (`person`, `bird`, `animal`, `insect`, etc.) and **head / eye ROI** via YOLO ONNX.
   - Measure high-frequency edge energy (Tenengrad + Laplacian variance + Sobel peak density) inside the **eye/head ROI** first, then **subject ROI**, then **camera AF `FocusPoint` ROI** (`focus_point.rs`).
2. **AI Blur Classifier / Quality Regressor (ONNX):**
   - Run a lightweight blur/no-reference IQA head (distinguishing **true defocus/motion blur** on the subject from **intentional shallow-DoF bokeh**).
   - Normalize thresholds by **ISO** (from EXIF) so high-ISO grain is not misclassified as sharp edges, and smooth low-contrast scenes (fog, minimalism) are not falsely flagged as blur.
3. **Multi-Signal Blur Confidence (`blur_confidence: 0.0..=1.0`):**
   - Combines:
     - Subject / head / eye ROI sharpness score
     - AF `FocusPoint` ROI sharpness score
     - AI motion/defocus blur probability
     - Shutter speed vs. focal length rule-of-thumb risk signal (e.g., `1 / (focal_length * 1.5)`)

---

## 3. Mandatory Auto-Rejection Safeguards

To prevent catastrophic false rejections:

1. **Never Reject All Images of the Same Kind / Subject / Burst:**
   - Before applying any auto-rejection, group images by **burst / visual similarity / subject cluster** (reusing the AI Duplicate Grouping embeddings + capture-time proximity).
   - **Hard Invariant:** Within every similarity group / subject cluster, **at least the top `K` sharpest image(s) (default `K = 1`) MUST be protected** and NEVER auto-rejected — even if every frame in that sequence is slightly soft (e.g., a rare bird or insect sighting where a slightly soft shot is better than nothing).
2. **Never Override User Decisions:**
   - Images already marked `CullFlag::Picked` or rated `>= 1★` are **immune** to auto-rejection.
3. **Minimum Confidence & Review Modal:**
   - Only `CullFlag::Unmarked` images with `blur_confidence >= threshold` (and not protected by Safeguard #1) are candidates.
   - Show a **Review Blurry Candidates** modal/grid (sorted from blurriest to borderline) with side-by-side subject/eye crop previews so the user can inspect and uncheck any false positives before clicking `Mark N as Rejected`.
4. **Zero Permanent Deletion:**
   - Auto-rejection ONLY sets `CullFlag::Rejected` (reversible with `U` / `P`). Files still only move to Recycle Bin when the user explicitly triggers `Move Rejected to Trash`.

---

## 4. UI & Workflow Integration (`rawsuite-pick-app`)

- **Batch Tools → `🔍 Detect Blurry Images`:**
  - Sensitivity presets: `Conservative` (only obvious misses), `Balanced`, `Aggressive`.
  - Toggle: `Protect sharpest keeper in every burst/subject group` (**ON by default, locked or strongly warned if toggled**).
  - Live progress bar with cancellation.
- **Inspector / Card Indicators:**
  - Show `Subject Sharpness`, `Eye/Head ROI` status, and `Blur Confidence` in the right inspector when available.

---

## 5. Phased Implementation Plan

1. **Phase 1 — Shared ROI & ONNX Infrastructure (`rawsuite-pick-io`):**
   - Share YOLO subject/head/eye detector + visual embedding extractor with the Duplicate Grouping pipeline.
2. **Phase 2 — Blur Scoring & Safeguard Engine:**
   - Implement ISO-normalized ROI sharpness + AI blur classifier + mandatory group-keeper protection invariant (`protect_best_per_group`).
3. **Phase 3 — Review Modal & Batch Tool UI (`rawsuite-pick-app`):**
   - Add Batch Tools action, sensitivity controls, and review modal with eye/subject crop previews.
4. **Phase 4 — Hardened Tests:**
   - Unit tests verifying the **never-reject-all-of-same-kind** invariant (e.g., 5 blurry shots of the same bird → at most 4 rejected, sharpest 1 always protected), `Picked`/rated immunity, and backward-compatible session persistence.
