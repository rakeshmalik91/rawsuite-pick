@echo off
setlocal enabledelayedexpansion

set "RAWSUITE_PICK_DIR=%~dp0"
if "%RAWSUITE_PICK_DIR:~-1%"=="\" set "RAWSUITE_PICK_DIR=%RAWSUITE_PICK_DIR:~0,-1%"
for %%I in ("%RAWSUITE_PICK_DIR%\..\rawsuite-develop") do set "RAWSUITE_DEVELOP_DIR=%%~fI"

where cargo >nul 2>&1
if %ERRORLEVEL%==0 (
    set "CARGO_BIN=cargo"
) else if exist "%USERPROFILE%\.cargo\bin\cargo.exe" (
    set "CARGO_BIN=%USERPROFILE%\.cargo\bin\cargo.exe"
) else (
    echo [ERROR] cargo not found in PATH or "%USERPROFILE%\.cargo\bin\cargo.exe".
    exit /b 1
)

echo ============================================
echo  Building RawSuite: Pick (release)
echo ============================================
pushd "%RAWSUITE_PICK_DIR%"
"%CARGO_BIN%" build --release -p rawsuite-pick-app
if errorlevel 1 (
    popd
    echo [ERROR] RawSuite: Pick build failed.
    exit /b 1
)
popd

if not exist "%RAWSUITE_DEVELOP_DIR%\Cargo.toml" (
    echo [ERROR] RawSuite: Develop repo not found at "%RAWSUITE_DEVELOP_DIR%".
    exit /b 1
)

echo.
echo ============================================
echo  Building RawSuite: Develop (release)
echo ============================================
pushd "%RAWSUITE_DEVELOP_DIR%"
"%CARGO_BIN%" build --release -p rawsuite-develop-app
if errorlevel 1 (
    popd
    echo [ERROR] RawSuite: Develop build failed.
    exit /b 1
)
popd

echo.
echo ============================================
echo  Both release builds succeeded!
echo  - "%RAWSUITE_PICK_DIR%\target\release\rawsuite-pick.exe"
echo  - "%RAWSUITE_DEVELOP_DIR%\target\release\rawsuite-develop.exe"
echo ============================================
exit /b 0
