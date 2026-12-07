# Releasing RawSuite: Pick

This guide covers building, packaging, and publishing a release of **RawSuite: Pick** to GitHub Releases.

## 1. Pre-Release Checks

Run workspace lint, tests, and target checks before tagging a release:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
cargo test --workspace
cargo check --workspace --all-targets
```

## 2. Bump Version & Commit

1. Update `version = "X.Y.Z"` in `rawsuite-pick-app/Cargo.toml` (and workspace crates if needed).
2. Commit the version bump:
   ```powershell
   git add -A
   git commit -m "chore: bump version to vX.Y.Z"
   ```

## 3. Build & Package Release Zip

Run [package-release.bat](../package-release.bat) from the repository root:

```powershell
# Reads version from rawsuite-pick-app/Cargo.toml, builds --release, and creates zip + checksums.txt
.\package-release.bat

# Or specify a version explicitly / skip rebuild if target\release is already up to date
.\package-release.bat 0.1.0
.\package-release.bat --skip-build
```

Outputs are written to `target\release\dist\`:
- `rawsuite-pick-v<version>-win64.zip` (`rawsuite-pick.exe`, `README.md`, `LICENSE`)
- `checksums.txt` (SHA-256 checksum)

## 4. Push & Publish to GitHub Releases

### Option A: GitHub CLI (`gh`)

Install and authenticate `gh` once if not already set up:

```powershell
winget install GitHub.cli
gh auth login
```

Push `main` (including Git LFS objects) and publish the release:

```powershell
git push origin main
gh release create v0.1.0 `
  --repo rakeshmalik91/rawsuite-pick `
  --title "RawSuite: Pick v0.1.0" `
  --generate-notes `
  target\release\dist\rawsuite-pick-v0.1.0-win64.zip `
  target\release\dist\checksums.txt
```

> [!NOTE]
> If you rewrote local history with `git lfs migrate`, use `git push --force-with-lease origin main` once to update the remote branch.

### Option B: GitHub Web UI

1. Push your branch and tag (`git tag v0.1.0; git push origin main v0.1.0`).
2. Open **Releases → Draft a new release** on GitHub, select the `v0.1.0` tag, attach `rawsuite-pick-v0.1.0-win64.zip` and `checksums.txt`, and publish.
