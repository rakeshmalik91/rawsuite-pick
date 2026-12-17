@echo off
setlocal enabledelayedexpansion

set "SKIP_RELEASE=0"
for %%A in (%*) do (
    if /I "%%~A"=="--quick" set "SKIP_RELEASE=1"
)

echo === RawSuite: Pick - Clippy ===
cargo clippy --workspace --all-targets -- -D warnings
if errorlevel 1 exit /b %errorlevel%

echo.
echo === RawSuite: Pick - Workspace Unit and Integration Tests ===
cargo test --workspace
if errorlevel 1 exit /b %errorlevel%

echo.
echo === RawSuite: Pick - Check All Targets ===
cargo check --workspace --all-targets
if errorlevel 1 exit /b %errorlevel%

if "!SKIP_RELEASE!"=="0" (
    echo.
    echo === RawSuite: Pick - Release Build ===
    cargo build --release --workspace
    if errorlevel 1 exit /b %errorlevel%
)

where wsl >nul 2>nul
if not errorlevel 1 (
    wsl -d Ubuntu-24.04 -- bash -lc "command -v cargo >/dev/null 2>&1" >nul 2>nul
    if not errorlevel 1 (
        echo.
        echo === RawSuite: Pick - Linux Clippy ^(WSL Ubuntu-24.04^) ===
        for /f "delims=" %%P in ('wsl -d Ubuntu-24.04 wslpath -a "%CD%"') do set "WSL_REPO=%%P"
        wsl -d Ubuntu-24.04 -- bash -lc "cd '!WSL_REPO!' && cargo clippy --workspace --all-targets -- -D warnings"
        if errorlevel 1 exit /b %errorlevel%
    )
)

if defined CC_aarch64_apple_darwin (
    echo.
    echo === RawSuite: Pick - macOS Clippy ^(aarch64-apple-darwin^) ===
    cargo clippy --workspace --all-targets --target aarch64-apple-darwin -- -D warnings
    if errorlevel 1 exit /b %errorlevel%
)

echo.
echo Tip: Pass --quick to skip the release build.
echo All checks passed!
