# AGENTS.md — RawSuite: Pick

## Build & Verification Policy

Always run workspace tests, target checks, and a release build **before**:
- Every commit
- Completing any large change or feature
- Completing any set of bugfixes

```powershell
cargo test --workspace
cargo check --workspace --all-targets
cargo build --release --workspace
```

Do not commit or consider a code change complete if any test, check, or release build fails.

## Git LFS & Media Hygiene

All camera RAW extensions (`.arw`/`.ARW`, `.nef`/`.NEF`, `.cr2`/`.CR2`, `.cr3`/`.CR3`, `.dng`/`.DNG`, etc.) and sample raster assets under `resources/test-images/` are tracked by Git LFS in `.gitattributes`.

**Mandatory rule when adding or modifying test media:**
1. Verify new RAW or `resources/test-images/` media files are tracked by Git LFS (`git lfs ls-files`) and never committed as raw Git blobs.
2. Keep `rawsuite-pick-app/tests/pipeline_tests.rs` in sync if files are intentionally added to or removed from `resources/test-images/`.

## Documentation Hygiene

- `README.md` stays high-level (major capabilities only). Do not clutter it with small details — exact submenu contents, recent-list behaviour, per-action variants, item counts, or other minor UI specifics.
- Put detailed/nuanced behaviour in `docs/user-guide.md` instead; keep `README.md` mentions to coarse feature naming.

## Periodic Chores (Lint, Code Review & Test Hardening)

Run these checks regularly before releases or after multi-feature batches:

1. **Workspace Lint & Formatting Check**:
   ```powershell
   cargo clippy --workspace --all-targets -- -D warnings
   cargo fmt --check
   ```
2. **Full Workspace Test & Release Build**:
   ```powershell
   cargo test --workspace
   cargo build --release --workspace
   ```
3. **Code Review & Test Hardening**:
   - Audit recent changes for edge cases (empty folders, zero-sized viewports, Unicode filenames, rapid exit persistence in `on_exit`, and GPU resource bounds).
   - Ensure pure geometry/state helpers have deterministic unit tests (and `Output::textures_delta.clear()` in headless `egui::Context::run_ui` tests).
    - Verify `README.md` (high-level only; see Documentation Hygiene), `docs/`, and `AGENTS.md` reflect current UI shortcuts, persistence behavior, and test expectations.
