@echo off
rem Builds dist\DiscordPlusSetup-<version>.exe: RustCord's installer for Windows,
rem and next to it DiscordPlusSetup-<version>.exe.sha256, its checksum (for
rem anyone downloading it to check they got exactly this file), and, on the
rem PC that has RustCord's update key, DiscordPlusSetup-<version>.exe.sig: the
rem signature installed copies need before they update to it (see
rem apps\setup\src\bin\sign.rs).
rem It builds RustCord, the uninstaller and the setup program, then
rem DiscordPlus-pack appends the first two to the setup program as a ZIP archive
rem (a self-extracting ZIP's layout, which ZIP tools and scanners can open).
setlocal
cd /d "%~dp0"

rem Paths on the building PC (its user folder, where the code is) stay out of
rem the programs: file names in panic messages start at "~" or "DiscordPlus".
rem (Set as Windows' flags, next to .cargo\config.toml's: with those set, Cargo
rem would ignore the same flags given as build.rustflags.)
set "REMAP=--config "target.'cfg(windows)'.rustflags=['--remap-path-prefix=%USERPROFILE%=~','--remap-path-prefix=%CD%=DiscordPlus']""
rem (The same for C and C++ code built along the way, such as Opus and BoringSSL: MSVC's file-name trim.)
set "CFLAGS=/d1trimfile:%USERPROFILE%\"
set "CXXFLAGS=%CFLAGS%"

rem The registry's address (server\README.md) is built in from the environment
rem variable RUSTCORD_REGISTRY_URL or, without it, from the first line of
rem registry-url.local (a file that stays on this PC). Neither: no registry.
if not defined RUSTCORD_REGISTRY_URL if exist registry-url.local set /p RUSTCORD_REGISTRY_URL=<registry-url.local
if defined RUSTCORD_REGISTRY_URL (echo Registry: built in) else (echo Registry: none)

rem NASM builds BoringSSL's assembly (the TLS library of RustCord's connection
rem to Discord, crates\discord) and gives OpenH264 (the video codec for Go Live
rem and cameras) its fast one. Its installer doesn't add it to PATH: take it
rem from where it puts it then (per user since NASM 3). CMake finds it through
rem ASM_NASM, OpenH264 through NASM.
if not defined NASM if exist "%LOCALAPPDATA%\bin\NASM\nasm.exe" set "NASM=%LOCALAPPDATA%\bin\NASM\nasm.exe"
if not defined NASM if exist "%ProgramFiles%\NASM\nasm.exe" set "NASM=%ProgramFiles%\NASM\nasm.exe"
if not defined NASM for /f "delims=" %%n in ('where nasm 2^>nul') do if not defined NASM set "NASM=%%n"
if not defined NASM (echo NASM is missing: install it, see the README's Quick Start. & exit /b 1)
if not defined ASM_NASM set "ASM_NASM=%NASM%"
echo NASM: found

rem LLVM's libclang makes BoringSSL's Rust bindings.
if not defined LIBCLANG_PATH if exist "%ProgramFiles%\LLVM\bin\libclang.dll" set "LIBCLANG_PATH=%ProgramFiles%\LLVM\bin"
if not defined LIBCLANG_PATH (echo LLVM is missing: install it, see the README's Quick Start. & exit /b 1)
echo LLVM: found

cargo build --release %REMAP% -p rustcord || exit /b 1
cargo build --release %REMAP% -p rustcord-setup || exit /b 1

rem The installer's name carries the version (the workspace's, in Cargo.toml).
set "VER="
for /f "tokens=2 delims== " %%v in ('findstr /b /c:"version = " Cargo.toml') do if not defined VER set "VER=%%~v"
if not defined VER (echo Couldn't read the version from Cargo.toml & exit /b 1)

if not exist dist mkdir dist
target\release\DiscordPlus-pack.exe target\release\DiscordPlusSetup.exe "dist\DiscordPlusSetup-%VER%.exe" || exit /b 1
powershell -NoProfile -Command "$h = (Get-FileHash -Algorithm SHA256 'dist\DiscordPlusSetup-%VER%.exe').Hash.ToLower(); Set-Content -Encoding ascii 'dist\DiscordPlusSetup-%VER%.exe.sha256' ($h + '  DiscordPlusSetup-%VER%.exe')" || exit /b 1

rem The update key's signature, made where the key is (only the maintainer's PC).
if exist "dist\DiscordPlusSetup-%VER%.exe.sig" del "dist\DiscordPlusSetup-%VER%.exe.sig"
set "KEY=%RUSTCORD_UPDATE_KEY%"
if not defined KEY set "KEY=%USERPROFILE%\.rustcord-release\update-key"
if exist "%KEY%" (
    target\release\DiscordPlus-sign.exe sign "dist\DiscordPlusSetup-%VER%.exe" %VER% || exit /b 1
) else (
    echo No update key on this PC: not signed. Installed copies only update to signed installers.
)
echo.
echo Built dist\DiscordPlusSetup-%VER%.exe
type "dist\DiscordPlusSetup-%VER%.exe.sha256"
