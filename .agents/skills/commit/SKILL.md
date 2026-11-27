---
name: commit
description: Commits changes with a concise conventional commit message prefix (feat, fix, refactor, test, docs, style, perf, chore). Use this skill whenever the user asks to commit, run /commit, or save changes to git (commit only, no git push).
---

# Commit Skill

Automated runbook to safely verify, stage, and commit changes with a standard conventional commit prefix to the local git repository (**commit only, no push**).

---

## Mandatory Pre-Commit Requirements

Before committing, **ALWAYS** perform the following checks in order:

1. **Ensure all tests, target checks, and release build pass**:
   - Run the full Rust test suite, target check, and release build:
     ```powershell
     cargo test
     cargo check --all-targets
     cargo build --release
     ```
   - If any test, check, or release build fails, do **not** proceed with commit until resolved.

2. **Update Existing Documentation if Applicable**:
   - Review the diff to identify any changed subsystems, behaviors, UI flows, shortcuts, shaders, or data formats.
   - Update corresponding guides in `docs/` (`docs/architecture.md`, `docs/image-pipeline.md`, `docs/gpu-rendering.md`, `docs/culling-and-trash.md`, `docs/ui-and-splash.md`) or `README.md`.
   - Keep documentation accurate and aligned with the active codebase.

3. **Verify Staging Hygiene**:
   - Confirm no build outputs (`target/`), local session/cache dumps, untracked sample images under `resources/`, scratch files, logs, or secrets are staged unintentionally.

---

## Commit Message Prefix Standards

Every commit message **MUST** be a small, concise, one-liner using the appropriate prefix:

| Prefix | Description | Example |
| :--- | :--- | :--- |
| `feat:` | New feature, UI addition, or functional capability | `feat: add 2-up synchronized pan and zoom` |
| `fix:` | Bug fix or regression patch | `fix: clamp texture dimension to gpu device limit` |
| `refactor:` | Code restructuring without behavior changes | `refactor: extract exif orientation normalization helper` |
| `style:` | UI layout, theme, spacing, or visual adjustments | `style: refine darkroom filmstrip badge padding` |
| `test:` | Adding, updating, or fixing unit/integration tests | `test: add pipeline tests for xmp sidecar export` |
| `docs:` | Documentation, guide, or architecture updates | `docs: document raw preview extraction tiers` |
| `perf:` | Performance improvements or optimizations | `perf: cap gpu thumbnail uploads per frame` |
| `chore:` | Dependency bumps, build scripts, or maintenance | `chore: update rawler and eframe dependencies` |

> [!IMPORTANT]
> - Always keep the commit message concise, one-liner, and under 72 characters.
> - Use imperative mood (e.g., `feat: add ...`, not `feat: added ...`).
> - Do not add a trailing period.
> - **COMMIT ONLY**: Do **NOT** push to remote. Never run `git push` unless the user explicitly asks to push in a separate prompt.

---

## Execution Runbook

### Step 1: Ensure All Tests & Release Build Pass
Verify that all unit and integration tests pass with zero failures and the release binary builds cleanly:
```powershell
cargo test
cargo check --all-targets
cargo build --release
```

### Step 2: Ensure Documentation & Hygiene Are Updated
Confirm that relevant guides in `docs/` and `README.md` are current for any modified behavior, shaders, or shortcuts.

### Step 3: Inspect Status & Stage Changes
Review all modifications:
```powershell
git status -s
git diff
```
Stage all intended changes (including documentation, code, and tracked icon assets):
```powershell
git add -A
```
Verify staged files with `git status -s`. Ensure no unintended files (`target/`, untracked test media, temporary scratch files, secrets, local logs) are staged.

### Step 4: Formulate Commit Message
1. Identify the primary category of changes (`feat`, `fix`, `refactor`, `style`, `test`, `docs`, `perf`, `chore`).
2. Draft a clear, concise one-liner with the corresponding prefix (e.g. `perf: cap gpu thumbnail uploads per frame`).

### Step 5: Commit Changes (Local Only)
Execute the commit:
```powershell
git commit -m "<type>: <concise description>"
```

### Step 6: Confirm & Report
Verify that the commit was created and report the commit hash and one-liner message to the user:
```powershell
git log -1 --oneline
```
> [!WARNING]
> Stop here! Do **NOT** execute `git push`.
