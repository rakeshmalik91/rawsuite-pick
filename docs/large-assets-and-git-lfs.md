# Managing Large Assets with Git LFS

RawSuite: Pick stores large RAW test assets (such as large `.dng` files) with Git Large File
Storage (Git LFS). Git keeps a small pointer file in normal history; the binary contents live in
GitHub's LFS storage. Tracked patterns live in the root `.gitattributes` file:

```text
*.dng
```

For example, `resources/test-images/DSC09932-Enhanced-NR.dng` (~169 MB) is stored in LFS. Tests
and workflows that decode `.dng` fixtures require the actual file contents rather than a pointer-only
checkout.

## Requirements

Install Git LFS on each development machine, then initialize its Git hooks:

```powershell
git lfs install
```

GitHub LFS storage and bandwidth are quota-limited according to the repository owner's plan. Check
the applicable per-file limit and account quota before adding additional large assets.

## Clone and Retrieve Assets

With Git LFS installed, a normal clone downloads the tracked assets automatically. To retrieve
them explicitly after cloning or switching branches:

```powershell
git lfs pull origin main
git lfs ls-files
git lfs status
```

To clone without downloading large assets immediately, set `GIT_LFS_SKIP_SMUDGE=1` for the clone,
then run `git lfs pull` when the fixtures are needed. Integration tests that decode `.dng` files
require the actual binary contents, not the pointer.

## Add or Update a Large Asset

Track a new pattern or file before committing it so Git creates an LFS pointer from the start:

```powershell
git lfs track "*.dng"
git add .gitattributes "resources/test-images/example.dng"
git commit -m "chore: track large assets with git lfs"
```

Verify that the asset is tracked and present locally:

```powershell
git lfs ls-files
git lfs status
Get-Item "resources\test-images\DSC09932-Enhanced-NR.dng" | Select-Object Name,Length
```

If `Get-Content` on a tracked file shows a short pointer containing
`version https://git-lfs.github.com/spec/v1` instead of binary data, fetch the asset with
`git lfs pull`.

## Push Changes

The Git LFS pre-push hook normally uploads required LFS objects as part of `git push`. To upload
them explicitly first and then push the Git branch:

```powershell
git lfs push origin main
git push origin main
```

Use the correct remote and branch for your checkout. Check `git lfs status` before pushing; it
lists LFS objects that still need to reach the remote.

## Migrating an Asset Already Committed as a Regular Git Blob

GitHub rejects regular Git blobs larger than its per-file limit (currently 100 MB). Adding an LFS
tracking rule does not convert an existing commit. If an oversized commit has **not** been pushed,
track the pattern and migrate the unpushed branch history:

```powershell
git lfs track "*.dng"
git add .gitattributes
git lfs migrate import --include="*.dng" --include-ref=refs/heads/main
git lfs ls-files
git lfs status
```

Migration rewrites commit IDs. Once verified, use the push commands above.
