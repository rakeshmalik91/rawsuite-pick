@echo off
setlocal

set "REPO_DIR=%~dp0"
if "%REPO_DIR:~-1%"=="\" set "REPO_DIR=%REPO_DIR:~0,-1%"

where cargo >nul 2>&1
if errorlevel 1 (
    if exist "%USERPROFILE%\.cargo\bin\cargo.exe" (
        set "CARGO_BIN=%USERPROFILE%\.cargo\bin\cargo.exe"
    ) else (
        echo [ERROR] cargo not found in PATH or "%USERPROFILE%\.cargo\bin\cargo.exe".
        exit /b 1
    )
) else (
    set "CARGO_BIN=cargo"
)

set "SKIP_BUILD=0"
set "NO_PUBLISH=0"
set "REMOVE_OLDER=0"
set "NO_MSI=0"
set "REL_VER="
:parse_args
if "%~1"=="" goto args_done
if /I "%~1"=="--skip-build" (
    set "SKIP_BUILD=1"
) else if /I "%~1"=="--no-publish" (
    set "NO_PUBLISH=1"
) else if /I "%~1"=="--remove-older-releases" (
    set "REMOVE_OLDER=1"
) else if /I "%~1"=="--no-msi" (
    set "NO_MSI=1"
) else if not defined REL_VER (
    set "REL_VER=%~1"
)
shift
goto parse_args
:args_done

if "%SKIP_BUILD%"=="0" (
    echo ============================================
    echo  Building RawSuite: Pick ^(release^)
    echo ============================================
    "%CARGO_BIN%" build --release --workspace --manifest-path "%REPO_DIR%\Cargo.toml"
    if errorlevel 1 (
        echo [ERROR] Release build failed.
        exit /b 1
    )
)

set "PKG_REPO=%REPO_DIR%"
set "PKG_VER=%REL_VER%"
set "PKG_NO_PUBLISH=%NO_PUBLISH%"
set "PKG_REMOVE_OLDER=%REMOVE_OLDER%"
set "PKG_NO_MSI=%NO_MSI%"
powershell -NoProfile -ExecutionPolicy Bypass -Command ^
    "$ErrorActionPreference = 'Stop';" ^
    "$repo = $env:PKG_REPO;" ^
    "$ver = $env:PKG_VER;" ^
    "if ([string]::IsNullOrWhiteSpace($ver)) {" ^
    "  $ver = Get-Date -Format 'yyyy.MM.dd';" ^
    "}" ^
    "$ver = $ver.TrimStart('v');" ^
    "$dist = Join-Path $repo 'target\release\dist';" ^
    "$stage = Join-Path $dist 'stage_pick';" ^
    "$zipName = 'rawsuite-pick-v' + $ver + '-win64.zip';" ^
    "$zipPath = Join-Path $dist $zipName;" ^
    "$checksumPath = Join-Path $dist 'checksums.txt';" ^
    "if (Test-Path $stage) { Remove-Item $stage -Recurse -Force };" ^
    "if (Test-Path $zipPath) { Remove-Item $zipPath -Force };" ^
    "New-Item -ItemType Directory -Force -Path $stage | Out-Null;" ^
    "$exe = Join-Path $repo 'target\release\rawsuite-pick.exe';" ^
    "if (-not (Test-Path $exe)) { throw ('Missing release binary: ' + $exe) };" ^
    "Copy-Item $exe $stage;" ^
    "Copy-Item (Join-Path $repo 'README.md') $stage;" ^
    "Copy-Item (Join-Path $repo 'LICENSE') $stage;" ^
    "Add-Type -AssemblyName System.IO.Compression.FileSystem;" ^
    "[System.IO.Compression.ZipFile]::CreateFromDirectory($stage, $zipPath, [System.IO.Compression.CompressionLevel]::Optimal, $false);" ^
    "Remove-Item $stage -Recurse -Force;" ^
    "$hash = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLower();" ^
    "Set-Content -Path $checksumPath -Value ($hash + '  ' + $zipName);" ^
    "$mb = [math]::Round((Get-Item $zipPath).Length / 1MB, 2);" ^
    "Write-Host ('Packaged: ' + $zipPath + ' (' + $mb + ' MB)');" ^
    "Write-Host ('SHA256:   ' + $hash);" ^
    "$msiName = 'rawsuite-pick-v' + $ver + '-win64.msi';" ^
    "$msiPath = Join-Path $dist $msiName;" ^
    "$releaseFiles = @($zipPath, $checksumPath);" ^
    "if ($env:PKG_NO_MSI -ne '1') {" ^
    "  $light = $null;" ^
    "  $wixCandidates = @();" ^
    "  if ($env:WIX) { $wixCandidates += (Join-Path $env:WIX 'bin\light.exe'); $wixCandidates += (Join-Path $env:WIX 'light.exe') };" ^
    "  $wixCandidates += 'C:\Program Files (x86)\WiX Toolset v3.14\bin\light.exe';" ^
    "  $wixCandidates += (Join-Path $env:LOCALAPPDATA 'WiX\v3.14\bin\light.exe');" ^
    "  $light = @($wixCandidates + (Get-Command light.exe -EA SilentlyContinue).Source | Where-Object { $_ -and (Test-Path $_) })[0];" ^
    "  if (-not $light) { try { $wixCache = Join-Path $env:LOCALAPPDATA 'RawSuite\tools\wix314'; $wixExe = Join-Path $wixCache 'light.exe'; if (-not (Test-Path $wixExe)) { New-Item -ItemType Directory -Force -Path $wixCache | Out-Null; $wixZip = Join-Path $env:TEMP 'wix314-binaries.zip'; Invoke-WebRequest -Uri 'https://github.com/wixtoolset/wix3/releases/download/wix3141rtm/wix314-binaries.zip' -OutFile $wixZip; Expand-Archive -LiteralPath $wixZip -DestinationPath $wixCache -Force; Remove-Item $wixZip -Force }; if (Test-Path $wixExe) { $light = $wixExe } } catch { Write-Host ('[WARN] WiX download failed: ' + $_.Exception.Message) } }" ^
    "  if (-not $light) {" ^
    "    Write-Host '[WARN] WiX unavailable; skipping MSI (pass --no-msi to silence).';" ^
    "  } else {" ^
    "    $candle = Join-Path (Split-Path $light -Parent) 'candle.exe';" ^
    "    $p = @($ver -split '\.' | ForEach-Object { $d = $_ -replace '\D',''; if ($d) { [int]$d } else { 0 } }); if ($p[0] -ge 2000) { $p[0] -= 2000 }; while ($p.Count -lt 3) { $p += 0 }; if ($p[0] -gt 255) { $p[0] = 255 };" ^
    "    $ver4 = ($p[0..2] -join '.');" ^
    "    $msiDir = New-Item -ItemType Directory -Force -Path (Join-Path $dist 'msi'); $wixobj = Join-Path $msiDir 'rawsuite-pick.wixobj';" ^
    "    $candleArgs = @('-nologo','-arch','x64',('-dProductVersion=' + $ver4),('-dReleaseVersion=' + $ver),('-dBinDir=' + (Join-Path $repo 'target\release')),('-dRepoDir=' + $repo),('-dLicenseRtf=' + (Join-Path $repo 'installer\license.rtf')));" ^
    "    & $candle @candleArgs -o $wixobj (Join-Path $repo 'installer\rawsuite-pick.wxs'); if ($LASTEXITCODE -ne 0) { throw 'WiX candle failed' };" ^
    "    & $light -nologo -ext WixUIExtension -o $msiPath $wixobj; if ($LASTEXITCODE -ne 0) { throw 'WiX light failed' };" ^
    "    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $repo 'installer\sign-msi.ps1') -MsiPath $msiPath; if ($LASTEXITCODE -ne 0) { throw 'MSI signing failed' };" ^
    "    Add-Content -Path $checksumPath -Value ((Get-FileHash $msiPath -Algorithm SHA256).Hash.ToLower() + '  ' + $msiName);" ^
    "    $releaseFiles += $msiPath;" ^
    "    Write-Host ('Packaged MSI: ' + $msiPath);" ^
    "  }" ^
    "}" ^
    "if ($env:PKG_NO_PUBLISH -ne '1') {" ^
    "  $gh = Get-Command gh -ErrorAction SilentlyContinue;" ^
    "  if (-not $gh) { throw 'GitHub CLI (gh) not found in PATH.' };" ^
    "  $title = 'rawsuite-pick-' + $ver;" ^
    "  Write-Host ('Tagging and pushing ' + $ver + '...');" ^
    "  $ErrorActionPreference = 'Continue';" ^
    "  git -C $repo tag -f $ver; if ($LASTEXITCODE -ne 0) { throw 'git tag failed' };" ^
    "  git -C $repo push origin main; if ($LASTEXITCODE -ne 0) { throw 'git push origin main failed' };" ^
    "  git -C $repo push -f origin $ver; if ($LASTEXITCODE -ne 0) { throw 'git push tag failed' };" ^
    "  $null = gh release view $ver --repo rakeshmalik91/rawsuite-pick 2>$null;" ^
    "  if ($LASTEXITCODE -eq 0) {" ^
    "    gh release upload $ver @releaseFiles --repo rakeshmalik91/rawsuite-pick --clobber; if ($LASTEXITCODE -ne 0) { throw 'gh release upload failed' };" ^
    "    gh release edit $ver --repo rakeshmalik91/rawsuite-pick --title $title; if ($LASTEXITCODE -ne 0) { throw 'gh release edit failed' };" ^
    "  } else {" ^
    "    gh release create $ver --repo rakeshmalik91/rawsuite-pick --title $title --generate-notes @releaseFiles; if ($LASTEXITCODE -ne 0) { throw 'gh release create failed' };" ^
    "  }" ^
    "  Write-Host ('Published release: ' + $title + ' (' + $ver + ')');" ^
    "}" ^
    "if ($env:PKG_REMOVE_OLDER -eq '1') {" ^
    "  $localOld = @(Get-ChildItem -Path $dist -Include 'rawsuite-pick-v*-win64.zip','rawsuite-pick-v*-win64.msi' -File -ErrorAction SilentlyContinue | Where-Object { $_ -and $_.Name -ne $zipName -and $_.Name -ne $msiName });" ^
    "  $remoteOld = @();" ^
    "  $remoteSkipped = ($env:PKG_NO_PUBLISH -eq '1');" ^
    "  if (-not $remoteSkipped) {" ^
    "    $listJson = gh release list --repo rakeshmalik91/rawsuite-pick --limit 100 --json tagName,name 2>$null;" ^
    "    if ($LASTEXITCODE -ne 0) {" ^
    "      Write-Host '[WARN] Could not list GitHub releases; skipping GitHub cleanup.';" ^
    "    } elseif ($listJson) {" ^
    "      $remoteOld = @(($listJson | ConvertFrom-Json) | Where-Object { $_ -and $_.tagName -ne $ver });" ^
    "    }" ^
    "  }" ^
    "  if ($localOld.Count -eq 0 -and $remoteOld.Count -eq 0) {" ^
    "    Write-Host 'No older releases to remove.';" ^
    "  } else {" ^
    "    Write-Host '';" ^
    "    Write-Host 'Older releases to remove:';" ^
    "    foreach ($f in $localOld) { Write-Host ('  [local]  ' + $f.Name + ' (' + [math]::Round($f.Length / 1MB, 1) + ' MB)') };" ^
    "    foreach ($r in $remoteOld) { $rname = if ([string]::IsNullOrWhiteSpace($r.name)) { $r.tagName } else { $r.name }; Write-Host ('  [github] ' + $rname + ' (tag: ' + $r.tagName + ')') };" ^
    "    if ($remoteSkipped) { Write-Host '  (GitHub cleanup skipped: --no-publish was used.)' };" ^
    "    $confirm = '';" ^
    "    try { $confirm = Read-Host 'Delete the older release(s) listed above? GitHub releases are deleted with their tags. [y/N]' } catch { $confirm = '' };" ^
    "    if ($confirm -match '^\s*(y|yes)\s*$') {" ^
    "      foreach ($f in $localOld) { try { Remove-Item -LiteralPath $f.FullName -Force -ErrorAction Stop; Write-Host ('Deleted local: ' + $f.Name) } catch { Write-Host ('[WARN] Could not delete local ' + $f.Name + ': ' + $_.Exception.Message) } };" ^
    "      foreach ($r in $remoteOld) { gh release delete $r.tagName --repo rakeshmalik91/rawsuite-pick --yes --cleanup-tag; if ($LASTEXITCODE -eq 0) { Write-Host ('Deleted GitHub release: ' + $r.tagName); git -C $repo tag -d $r.tagName 2>$null | Out-Null } else { Write-Host ('[WARN] Could not delete GitHub release: ' + $r.tagName) } };" ^
    "    } else {" ^
    "      Write-Host 'Skipped removing older releases.';" ^
    "    }" ^
    "  }" ^
    "}"

if errorlevel 1 (
    echo [ERROR] Packaging failed.
    exit /b 1
)
exit /b 0
