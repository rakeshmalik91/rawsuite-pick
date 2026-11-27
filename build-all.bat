@echo off
setlocal enabledelayedexpansion

set "SMARTCULL_DIR=%~dp0"
if "%SMARTCULL_DIR:~-1%"=="\" set "SMARTCULL_DIR=%SMARTCULL_DIR:~0,-1%"
for %%I in ("%SMARTCULL_DIR%\..\bright-room") do set "BRIGHTROOM_DIR=%%~fI"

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
echo  Building SmartCull (release)
echo ============================================
pushd "%SMARTCULL_DIR%"
"%CARGO_BIN%" build --release -p smart-cull-app
if errorlevel 1 (
    popd
    echo [ERROR] SmartCull build failed.
    exit /b 1
)
popd

if not exist "%BRIGHTROOM_DIR%\Cargo.toml" (
    echo [ERROR] BrightRoom repo not found at "%BRIGHTROOM_DIR%".
    exit /b 1
)

echo.
echo ============================================
echo  Building BrightRoom (release)
echo ============================================
pushd "%BRIGHTROOM_DIR%"
"%CARGO_BIN%" build --release -p brightroom-app
if errorlevel 1 (
    popd
    echo [ERROR] BrightRoom build failed.
    exit /b 1
)
popd

echo.
echo ============================================
echo  Both release builds succeeded!
echo  - "%SMARTCULL_DIR%\target\release\smart-cull.exe"
echo  - "%BRIGHTROOM_DIR%\target\release\brightroom-app.exe"
echo ============================================
exit /b 0
