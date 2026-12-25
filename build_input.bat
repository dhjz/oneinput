@echo off
setlocal EnableDelayedExpansion

cd /d "%~dp0"

if not defined RUSTUP_HOME set "RUSTUP_HOME=D:\rust\.rustup"
if not defined CARGO_HOME set "CARGO_HOME=D:\rust\.cargo"
set "PATH=%CARGO_HOME%\bin;%CARGO_HOME%\..\w64devkit\bin;%PATH%"

set "VER=0.1.3"
for /f "tokens=3 delims= " %%v in ('findstr /r /c:"^version = " "%~dp0Cargo.toml"') do (
    set "VER=%%~v"
    goto :got_ver
)
:got_ver

set "MODE=%~1"
if "%MODE%"=="" (
    echo Select build mode ^(version %VER%^):
    echo   0: Run ^(debug^)
    echo   1: Release ^(build only^)
    echo   2: Release + Package ^(zip^)
    choice /c 012 /n /m "Enter choice [0/1/2]: "
    if errorlevel 3 (
        set "MODE=2"
    ) else if errorlevel 2 (
        set "MODE=1"
    ) else (
        set "MODE=0"
    )
)

if "%MODE%"=="0" goto :do_run
if "%MODE%"=="1" goto :do_release
if "%MODE%"=="2" goto :do_package
echo [ERROR] Invalid mode: %MODE%
pause
exit /b 1

:do_run
echo [OneInput] Running debug build...
cargo run
if errorlevel 1 goto :fail
if "%~1"=="" pause
goto :eof

:do_release
call :build_release
if errorlevel 1 goto :fail
echo Done! Output: "%~dp0target\release\OneInput.exe"
if "%~1"=="" pause
goto :eof

:do_package
call :build_release
if errorlevel 1 goto :fail
if not exist "%~dp0dist" mkdir "%~dp0dist"
set "ZIP=%~dp0dist\OneInput.%VER%.win_x64.zip"
echo [OneInput] Packaging "!ZIP!"...
if exist "%~dp0data" (
    powershell -NoProfile -Command "Compress-Archive -Path '%~dp0target\release\OneInput.exe','%~dp0data' -DestinationPath '!ZIP!' -Force"
) else (
    powershell -NoProfile -Command "Compress-Archive -Path '%~dp0target\release\OneInput.exe' -DestinationPath '!ZIP!' -Force"
)
if errorlevel 1 goto :fail
echo Done! Output in "%~dp0dist\"
if "%~1"=="" pause
goto :eof

:build_release
echo [OneInput] Building release binary...
cargo build --release
if errorlevel 1 exit /b %errorlevel%
if not exist "%~dp0dist" mkdir "%~dp0dist"
copy /y "%~dp0target\release\OneInput.exe" "%~dp0dist\OneInput.exe" >nul
if errorlevel 1 (
    echo [WARN] Failed to update "%~dp0dist\OneInput.exe" ^(is OneInput still running?^).
) else (
    echo [OneInput] Updated "%~dp0dist\OneInput.exe"
)
if exist "%~dp0data" (
    if not exist "%~dp0target\release\data" mkdir "%~dp0target\release\data"
    xcopy /y /e /i /q "%~dp0data" "%~dp0target\release\data" >nul
)
exit /b 0

:fail
echo [ERROR] Build failed!
pause
exit /b 1

endlocal
