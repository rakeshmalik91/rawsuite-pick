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
# Defaults to today's date (YYYY.MM.DD), builds --release, and creates zip + checksums.txt
.\package-release.bat

# Or specify a version explicitly / skip rebuild if target\release is already up to date
.\package-release.bat 2026.12.07
.\package-release.bat --skip-build

# Optionally delete all older releases after publishing (off by default):
# lists the older local zips and GitHub releases by name, then asks for confirmation ([y/N])
.\package-release.bat --remove-older-releases
```

With `--remove-older-releases` (off by default), after the new release is packaged (and published, unless `--no-publish` is also used) the script lists every older release — local `rawsuite-pick-v*-win64.zip` files in `target\release\dist\` and, when publishing, all other GitHub releases — and asks for confirmation by release name before deleting anything. Confirming deletes the local zips and deletes each older GitHub release together with its tag (`gh release delete --cleanup-tag`, plus the local tag) for `rakeshmalik91/rawsuite-pick`; the current version is always kept. With `--no-publish` only the local zips are cleaned up. Anything other than `y`/`yes` (including just pressing Enter) skips the cleanup.

Outputs are written to `target\release\dist\`:
- `rawsuite-pick-v<version>-win64.zip` (`rawsuite-pick.exe`, `README.md`, `LICENSE`)
- `rawsuite-pick-v<version>-win64.msi` (per-user MSI installer, see below)
- `checksums.txt` (SHA-256 checksums)

### Windows MSI installer

When WiX Toolset v3 (`light.exe`) is found — via `%WIX%\bin`, `%LOCALAPPDATA%\WiX\v3.14\bin`, `C:\Program Files (x86)\WiX Toolset v3.14\bin`, or `PATH` — the script also builds `rawsuite-pick-v<version>-win64.msi` from [`installer/rawsuite-pick.wxs`](../installer/rawsuite-pick.wxs) and attaches it to the GitHub release. Pass `--no-msi` to skip the MSI build. If WiX is not found, the script downloads the portable WiX v3.14 binaries from GitHub into `%LOCALAPPDATA%\RawSuite\tools\wix314` (one-time) and uses them; only if that also fails does it warn and continue with the zip only.

The MSI is a per-user install (no elevation) into `%LOCALAPPDATA%\RawSuitePick` with a Start Menu shortcut. Its feature tree lets the user choose **File type associations** and **Explorer context menu** features; both can be re-toggled later in the app's Preferences (Workspace tab). Date versions map to MSI ProductVersions as `(year-2000).month.day` (MSI major versions must be < 256); the full version string is recorded in the `InstallVersion` registry value the in-app updater reads. Update checks use the unauthenticated GitHub API when the repo is public and fall back to the authenticated GitHub CLI (`gh auth login`) for private repos.

### Signing the MSI

`package-release.bat` signs the MSI via [`installer/sign-msi.ps1`](../installer/sign-msi.ps1) (`signtool` is auto-downloaded from the `Microsoft.Windows.SDK.BuildTools` NuGet package into `%LOCALAPPDATA%\RawSuite\tools\sdkbuildtools` when not installed), so Windows shows a publisher instead of "Unknown publisher". By default it uses a self-signed `CN=RawSuite` certificate created in the CurrentUser store (10-year validity) — that names the publisher in signature details but does not build SmartScreen reputation. For trusted SmartScreen behavior, set `RAWSUITE_SIGN_PFX`/`RAWSUITE_SIGN_PASSWORD` (CA-issued code-signing certificate) or `RAWSUITE_SIGN_THUMBPRINT` before running the script. Signing is mandatory by default: if signing fails, the release fails instead of uploading an unsigned MSI (set `RAWSUITE_ALLOW_UNSIGNED_MSI=1` to downgrade signing failures to warnings, e.g. on offline machines).

> **SmartScreen note:** a self-signed certificate does **not** remove the "Windows protected your PC" SmartScreen prompt — it still shows "Unknown publisher" because the certificate chain is untrusted (verified against the 2026.12.13 release). Removing that prompt requires a CA-issued code-signing certificate (EV certificates skip SmartScreen immediately; OV certificates build reputation over time) — set `RAWSUITE_SIGN_PFX`/`RAWSUITE_SIGN_PASSWORD` or `RAWSUITE_SIGN_THUMBPRINT` as above. As an interim step for a specific build, its hash can be submitted for reputation review via the Microsoft Security Intelligence submission portal: https://www.microsoft.com/en-us/wdsi/filesubmission

## 4. CI Release — All Platforms (Recommended)

[`.github/workflows/release.yml`](../.github/workflows/release.yml) builds and publishes a release for every platform. It runs Clippy + workspace tests first, then builds on native runners and attaches everything to a single GitHub Release titled `rawsuite-pick-<version>`:

| Platform | Runner target | Assets |
| --- | --- | --- |
| Windows (x64) | `x86_64-pc-windows-msvc` | `rawsuite-pick-v<ver>-win64.zip`, `rawsuite-pick-v<ver>-win64.msi` |
| Linux (x64) | `x86_64-unknown-linux-gnu` | `rawsuite-pick-v<ver>-linux-x64.tar.gz`, `rawsuite-pick-v<ver>-linux-x64.deb`, `rawsuite-pick-v<ver>-linux-x64.AppImage` |
| macOS (Apple Silicon) | `aarch64-apple-darwin` | `rawsuite-pick-v<ver>-macos-arm64.tar.gz` (contains `RawSuitePick.app`), `rawsuite-pick-v<ver>-macos-arm64.dmg` |

`checksums.txt` (SHA-256) is generated in CI over all assets. The asset names match what the in-app updater looks for (`-win64.zip`/`.msi`, `macos*.tar.gz`/`.dmg`, `linux*.tar.gz`/`.AppImage`).

The workflow is **manual-only**: it never runs on pushes to `main` or on tags, and it always builds the latest commit on `main`. Trigger it from **Actions → Release → Run workflow** (branch `main`; `version` blank = today's date UTC; optional `prerelease` / `draft`), or from the CLI:

```powershell
gh workflow run release.yml                       # version = today's date (UTC)
gh workflow run release.yml -f version=2026.12.15 # explicit YYYY.MM.DD or vX.Y.Z tag
```

At startup the workflow creates and pushes the tag (`<version>`, or today's date) at the latest `main` commit — before building anything — so the published release always points at the exact commit that was built. If that tag already exists at a different commit the run fails immediately with a "choose a different version" error; re-running the same workflow after a failure reuses the tag it already created at that commit.

Notes:

- **macOS** ships `RawSuitePick.app` (from [`packaging/macos/Info.plist`](../packaging/macos/Info.plist)) ad-hoc signed — it avoids the "app is damaged" error but is **not notarized**, so first launch still needs right-click → Open. Intel Mac builds are not produced (no Intel macOS runners remain; say so if you need one).
- **Linux** `.deb` dependencies are generated from the libraries the binary links against (`packaging/linux/control.template`); `ffmpeg` is a Suggests, not a hard dependency. The tarball needs the same system libraries present. The `.AppImage` step is best-effort — if it fails, the tarball ships alone and the updater falls back to it.
- **Windows MSI in CI** is also best-effort (same behaviour as the local script) and is signed via [`installer/sign-msi.ps1`](../installer/sign-msi.ps1). Set repo secrets `RAWSUITE_SIGN_PFX_BASE64` (base64 `.pfx`) and optionally `RAWSUITE_SIGN_PASSWORD` for CA signing; without them CI falls back to a self-signed `CN=RawSuite` certificate with `RAWSUITE_ALLOW_UNSIGNED_MSI=1` so a signing hiccup never blocks the release. Certificate-thumbprint signing (`RAWSUITE_SIGN_THUMBPRINT`) stays local-only. See the SmartScreen note above.
- If the release already exists (e.g. created by the local script below), the CI publish job uploads/clobbers assets onto it instead of failing — the CI `checksums.txt` then lists every platform's assets.

## 5. Push & Publish to GitHub Releases (Local / Manual)

> [!NOTE]
> The CI workflow (§4) is manual-only and never runs on pushes or tags, so this local flow publishes Windows assets only. If you later run CI manually for the same version while the tag still points at the latest `main` commit, it uploads the Linux/macOS assets (and a full `checksums.txt`) onto the same release; if `main` has moved on, the CI run stops at tag creation and asks for a new version. Prefer §4 alone for a full all-platform release.

### Option A: GitHub CLI (`gh`)

Install and authenticate `gh` once if not already set up:

```powershell
winget install GitHub.cli
gh auth login
```

Push `main` (including Git LFS objects) and publish the release:

```powershell
git push origin main
gh release create 2026.12.07 `
  --repo rakeshmalik91/rawsuite-pick `
  --title "rawsuite-pick2026.12.07" `
  --generate-notes `
  target\release\dist\rawsuite-pick-v2026.12.07-win64.zip `
  target\release\dist\checksums.txt
```

> [!NOTE]
> Release tags/versions use `YYYY.MM.DD` and release titles use `<app-name>-YYYY.MM.DD`. If you rewrote local history with `git lfs migrate`, use `git push --force-with-lease origin main` once to update the remote branch.

### Option B: GitHub Web UI

1. Push your branch and tag (`git tag 2026.12.07; git push origin main 2026.12.07`).
2. Open **Releases → Draft a new release** on GitHub, select the `2026.12.07` tag, set title `rawsuite-pick2026.12.07`, attach `rawsuite-pick-v2026.12.07-win64.zip` and `checksums.txt`, and publish.
