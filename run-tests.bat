@echo off
setlocal enabledelayedexpansion

echo === RawSuite: Pick - Clippy ===
cargo clippy --all-targets -- -D warnings
if errorlevel 1 exit /b %errorlevel%

echo.
echo === RawSuite: Pick - Workspace Unit and Integration Tests ===
cargo test --workspace
if errorlevel 1 exit /b %errorlevel%

echo.
echo All checks passed!
