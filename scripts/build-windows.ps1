<#
.SYNOPSIS
  Build (and optionally run) Blaze Viewer on Windows for **manual testing** — the dev twin of
  scripts/release-windows.ps1, without the sign/pack/upload steps.

.DESCRIPTION
  Locates the vcpkg tree blaze-decode/build.rs links (so HEIC/HEIF decode and animated AVIF match a
  real release build), then runs the cargo command with the **ship feature set**,
  `--features libheif,dav1d,ffprobe`. `ffprobe` is what links FFmpeg, which is what decodes the
  audio codecs Media Foundation refuses (AC-3 / E-AC-3 / DTS — most films). WITHOUT it a build is
  MF-only and every film plays silent (0xC00D36B4), which is the #1 "why is there no sound" trap —
  so it is on by default here, exactly as the release ships it. Debug by default (fast compiles);
  pass -Release for an optimized build (decode is slow in debug — use -Release when testing
  scrubbing/decode throughput). Pass -Run to launch the freshly built exe.

  Because `ffprobe` links FFmpeg, its bindgen needs a VS Developer shell (for the MSVC/SDK include
  paths + libclang) and `VCPKG_ROOT` exported — this script enters one for you when you aren't
  already inside it, so a plain pwsh prompt works. Pass -NoFfmpeg to drop back to
  `libheif,dav1d` (no FFmpeg, no Developer shell needed — films will be silent). Skip the native
  decode libs with -NoNative (add -NoCodecs for a plain `cargo build -p blaze-app`) when you don't need HEIC /
  animated AVIF / film audio and don't have vcpkg set up. (-NoHeif is the old alias for -NoNative.)

  Export's C/C++ codecs (task #89 rung 4) are on too: `export-codecs` = WebP (libwebp, built with
  cc) + JPEG XL (libjxl, built with CMake; its bindings need libclang, so the Developer shell is
  entered for it as for FFmpeg) + jpegli for JPEG (crates/blaze-jpegli, built with cc against
  libjxl's Highway; task #157). CMake must be on PATH (Visual Studio's "C++ CMake tools", or
  `winget install Kitware.CMake`). With NASM 2.15 or newer on PATH (x64), `avif-asm` adds rav1e's
  assembly — AVIF exports several times faster. The codecs build from source (no vcpkg), so
  -NoNative leaves them in; -NoCodecs leaves them out (PNG, JPEG, TIFF and AVIF still export; JPEG with the `image` crate's
  encoder).

  Transcription (`speech`, the Transcript tab, W) is on as well, as in the release. It builds blaze-speech.dll against
  whisper.cpp (scripts/setup-whisper.ps1 -Vulkan puts it in ~\build-deps; BLAZE_WHISPER_ROOT names another folder) and
  needs FFmpeg, so -NoFfmpeg and -NoNative leave it out too. -NoSpeech leaves out only it.

.EXAMPLE
  pwsh scripts/build-windows.ps1               # debug build, libheif + dav1d + ffprobe (film audio) + speech
  pwsh scripts/build-windows.ps1 -Run          # ...then launch it
  pwsh scripts/build-windows.ps1 -Release -Run # optimized build, then launch
  pwsh scripts/build-windows.ps1 -NoSpeech -Run # without transcription (no whisper.cpp needed)
  pwsh scripts/build-windows.ps1 -NoFfmpeg -Run # no FFmpeg (films silent), no Developer shell
  pwsh scripts/build-windows.ps1 -NoNative -Run # skip the vcpkg libs (no vcpkg needed)
  pwsh scripts/build-windows.ps1 -NoNative -NoCodecs -Run # no native code at all (no vcpkg, no CMake)
#>
[CmdletBinding()]
param(
    [switch]$Release,
    [switch]$Run,
    [switch]$NoFfmpeg,
    [switch]$NoNative,
    [switch]$NoCodecs,
    [switch]$NoSpeech,
    [switch]$NoHeif # legacy alias for -NoNative
)
$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

# ── libheif + dav1d + FFmpeg are the ship config — locate the vcpkg tree blaze-decode/build.rs links
#    (same detection as release-windows.ps1). Skipped entirely with -NoNative (or legacy -NoHeif).
$features = @()
$withFfmpeg = $false
if (-not ($NoNative -or $NoHeif)) {
    # The vcpkg triplet blaze-decode/build.rs links: the host arch's DLL triplet (what ships, task
    # #77), or its -static-md twin under the PB_VCPKG_STATIC=1 A/B hatch. This used to be
    # hardcoded to x64-windows-static-md, which broke an ARM64 build and checked a tree a normal
    # build no longer links (found cutting 0.5.0 on the ARM64 VM).
    $arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }
    $triplet = if ($env:PB_VCPKG_STATIC -eq "1") { "$arch-windows-static-md" } else { "$arch-windows" }
    if (-not $env:VCPKG_ROOT) {
        $env:VCPKG_ROOT = @("C:\vcpkg-pb", "$env:USERPROFILE\vcpkg") |
            Where-Object { (Test-Path "$_\installed\$triplet\lib\heif.lib") -and (Test-Path "$_\installed\$triplet\lib\dav1d.lib") } |
            Select-Object -First 1
    }
    foreach ($lib in "heif.lib", "dav1d.lib") {
        if (-not $env:VCPKG_ROOT -or -not (Test-Path "$env:VCPKG_ROOT\installed\$triplet\lib\$lib")) {
            throw "$lib ($triplet) not found (checked VCPKG_ROOT, C:\vcpkg-pb, ~\vcpkg). Run ``scripts/setup-libheif.ps1 -Triplet $triplet`` first, or pass -NoNative to build without HEIC/animated-AVIF support."
        }
    }
    Write-Host "==> native decode libs: $env:VCPKG_ROOT ($triplet)"
    $features = @("libheif", "dav1d")

    # FFmpeg (the `ffprobe` feature) — the film-audio decoder. Unlike heif/dav1d, ffmpeg-sys-next
    # always links the **DLL** triplet (it sets VCPKGRS_DYNAMIC=1), so its DLLs live under
    # installed\<arch>-windows\bin even under PB_VCPKG_STATIC=1. Their soname is in the filename
    # (avcodec-62.dll), so match by prefix, not a version that rots at the next bump.
    if (-not $NoFfmpeg) {
        $ffBin = "$env:VCPKG_ROOT\installed\$arch-windows\bin"
        $haveFfmpeg = ("avcodec", "avformat", "avfilter" | ForEach-Object {
                [bool](Get-ChildItem "$ffBin\$_-*.dll" -ErrorAction SilentlyContinue)
            }) -notcontains $false
        if (-not $haveFfmpeg) {
            throw "FFmpeg DLLs (avcodec/avformat/avfilter, $arch-windows) not found under $ffBin. Run ``scripts/setup-libheif.ps1 -Triplet $arch-windows`` to install the FFmpeg port, or pass -NoFfmpeg to build without it (films will play silent — MF can't decode AC-3/E-AC-3/DTS)."
        }
        . "$PSScriptRoot\ffmpeg-dvd.ps1"
        if (-not (Test-BlazeDvdCodecs $ffBin)) {
            throw "FFmpeg is missing DVD, Dolby Vision, deinterlacing, audio file or old film support. Re-run scripts/setup-libheif.ps1 -Triplet $arch-windows."
        }
        $features += "ffprobe"
        $withFfmpeg = $true

        # Transcription (`speech`, tasks #293, #305), as the release has it. It needs FFmpeg for the sound and
        # whisper.cpp's headers and import libs to build blaze-speech.dll against; blaze-speech/build.rs finds them
        # in BLAZE_WHISPER_ROOT or ~\build-deps\whisper-<version>-<arch>.
        if (-not $NoSpeech) {
            $whisper = if ($env:BLAZE_WHISPER_ROOT) { $env:BLAZE_WHISPER_ROOT } else { Join-Path $HOME "build-deps\whisper-1.9.6-$arch" }
            $why = "whisper.cpp isn't in $whisper. Run ``scripts/setup-whisper.ps1 -Vulkan``, set BLAZE_WHISPER_ROOT, or pass -NoSpeech to build without transcription."
            if (Test-Path (Join-Path $whisper "include\whisper.h")) {
                $features += "speech"
            } elseif ($arch -eq "x64") {
                throw $why # the release has it on x64
            } else {
                Write-Host "    (no transcription: $why)" -ForegroundColor Yellow # an ARM64 box may not have built the engine
            }
        }
    }
}

# ── Export's C/C++ codecs (task #89 rung 4): WebP + JPEG XL, built from source (not vcpkg), so
#    independent of -NoNative. rav1e's assembly for AVIF needs NASM >= 2.15 on x64 (ARM64 is left
#    to the pure-Rust path until that box has tried it).
$withCodecs = -not $NoCodecs
if ($withCodecs) {
    $features += "export-codecs"
    if ($env:PROCESSOR_ARCHITECTURE -ne "ARM64") {
        $nasmVersion = $null
        if (Get-Command nasm -ErrorAction SilentlyContinue) {
            $banner = (& nasm -v 2>$null) -join " "
            if ($banner -match 'version (\d+)\.(\d+)') {
                $nasmVersion = [version]::new([int]$Matches[1], [int]$Matches[2])
            }
        }
        if ($nasmVersion -and $nasmVersion -ge [version]"2.15") {
            $features += "avif-asm"
        } else {
            Write-Host "    (no NASM 2.15+ on PATH: AVIF exports use rav1e's slower pure-Rust path; winget install NASM.NASM)" -ForegroundColor Yellow
        }
    }
}

# FFmpeg's bindgen needs the MSVC/SDK include paths + libclang (task #100) — a plain cargo build
# never did, so enter a VS Developer shell when the caller isn't already in one. No-op inside a VS
# prompt (INCLUDE already set), and this also exports VCPKG_ROOT, which ffmpeg-sys-next's vcpkg
# lookup has no ~/vcpkg fallback for. Needed for FFmpeg, and for libjxl (jxl-sys runs bindgen and
# CMake, which the Developer shell puts on PATH).
if (($withFfmpeg -or $withCodecs) -and (-not $env:INCLUDE -or -not $env:LIBCLANG_PATH)) {
    Write-Host "==> entering VS Developer shell (FFmpeg / libjxl bindgen needs it)" -ForegroundColor Cyan
    & "$PSScriptRoot\vs-dev-env.ps1"
}
if ($withCodecs -and -not (Get-Command cmake -ErrorAction SilentlyContinue)) {
    throw "JPEG XL export (libjxl) builds with CMake, which isn't on PATH. Install Visual Studio's 'C++ CMake tools' or ``winget install Kitware.CMake``, or pass -NoCodecs to build without WebP / JPEG XL export."
}

$profileArgs = if ($Release) { @("--release") } else { @() }
$profileName = if ($Release) { "release" } else { "debug" }
$featureArgs = if ($features) { @("--features", ($features -join ",")) } else { @() }

$buildArgs = @("build", "-p", "blaze-app") + $profileArgs + $featureArgs
Write-Host "==> cargo $($buildArgs -join ' ')" -ForegroundColor Cyan
cargo @buildArgs
if ($LASTEXITCODE -ne 0) { throw "build failed" }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
$Exe = Join-Path $target "$profileName\blazeviewer.exe"
if ($withFfmpeg -and -not (Test-BlazeDvdCodecs (Split-Path $Exe))) {
    throw "The DLLs beside $Exe are missing DVD or audio file support. Close any running Blaze Viewer or tests and rebuild. Check for stale FFmpeg DLLs in the output folder."
}
Write-Host "==> Built $Exe" -ForegroundColor Green
if (-not $withFfmpeg -and -not ($NoNative -or $NoHeif)) {
    Write-Host "    (no FFmpeg — films with AC-3/E-AC-3/DTS audio will play SILENT; drop -NoFfmpeg for sound)" -ForegroundColor Yellow
}

if ($Run) {
    Write-Host "==> Running $Exe" -ForegroundColor Cyan
    & $Exe
}
