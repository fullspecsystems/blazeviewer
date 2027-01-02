<#
.SYNOPSIS
  Phase 0 for the libheif HEIC decode backend (see .taskmaster/docs/heic-decode-plan.md).
  Bootstraps vcpkg (if needed) and builds a decode-only, plugin-loader-free
  libheif that `blaze-decode/build.rs` links when built with `--features libheif`.

.DESCRIPTION
  Idempotent — safe to re-run (e.g. after a `git pull` in the vcpkg tree, which
  reverts the portfile patch). It:
    1. Clones vcpkg at $VCPKG_ROOT (default: ~/vcpkg) if absent, pins the tree to the
       recorded known-good commit (-VcpkgRef), and bootstraps the matching vcpkg.exe. The
       pin makes port versions — and the C ABI our FFI builds against — reproducible across
       boxes (task #76). Four ports are then patched in place to newer versions, because
       moving the ref would also move FFmpeg across a soname major: libheif 1.23.7,
       libde265 1.1.3 and dav1d 1.5.5 (step 1c, decode-libs-windows.psd1, task #227) and
       FFmpeg (step 5, ffmpeg-windows.psd1, task #141). Each is rebuilt whenever the
       installed copy differs from its pin.
    2. Patches the libheif portfile to add -DENABLE_PLUGIN_LOADING=OFF. This kills
       the dynamic-plugin scanner (which on Windows spams ~one LoadLibraryA per HEVC
       grid tile, ~98 per iPhone image, all failing) at the source. The built-in libde265 backend still works.
    3. Installs libheif[core]:x64-windows — `core` drops the x265 *encoder*
       default; libde265 (HEVC *decode*) is a hard dep so it's always present.
       Includes the trimmed FFmpeg build for film audio and DVD folders.

  Prerequisite: MSVC C++ build tools (VS 2022 / Build Tools with the C++ workload).

  Architecture: -Triplet selects the vcpkg triplet, which must match the build target
  (blaze-decode/build.rs derives it from CARGO_CFG_TARGET_ARCH). Build each arch you ship on
  its own native box: x64-windows (default) on x64, arm64-windows on ARM64.

.EXAMPLE
  pwsh scripts/setup-libheif.ps1                                # x64 (default)
  pwsh scripts/setup-libheif.ps1 -Triplet arm64-windows   # native ARM64
  # then:  cargo run -p blaze-app --release --features libheif -- "<folder>" -r
#>
[CmdletBinding()]
param(
    # Same preference order as build-windows.ps1 / release-windows.ps1 (and CI's VCPKG_ROOT):
    # VCPKG_ROOT, then C:\vcpkg-pb when it exists, then ~/vcpkg. Defaulting straight to ~/vcpkg
    # updated a tree the build never read on a box that has both (hit by task #141).
    [string]$VcpkgRoot = $(if ($env:VCPKG_ROOT) { $env:VCPKG_ROOT } elseif (Test-Path "C:\vcpkg-pb\.git") { "C:\vcpkg-pb" } else { "$env:USERPROFILE\vcpkg" }),
    # DLLs, not static libs — an LGPL requirement, not a preference (task #77): libheif +
    # libde265 (LGPL-3.0 §4) and FFmpeg (LGPL-2.1 §6) oblige us to let a user relink the app
    # against a modified library, which a static link into a proprietary binary does not allow.
    # vcpkg's plain `x64-windows` / `arm64-windows` triplets are the DLL ones; the historical
    # `-static-md` default is the non-compliant configuration and must not ship.
    [string]$Triplet = "x64-windows",
    # The recorded known-good vcpkg commit (2026-06-26 tip: libheif 1.23.0, libde265 1.1.1,
    # dav1d 1.5.3, FFmpeg 8.1.2, each then pinned newer in place, see step 1c and step 5).
    # Override to move the pin deliberately — then update this default so every box (x64,
    # ARM64, CI) builds the same port versions.
    [string]$VcpkgRef = "a0400024711b283056538ac19ced80b91a83c24c"
)
$ErrorActionPreference = "Stop"
Write-Host "vcpkg tree: $VcpkgRoot ($Triplet)" -ForegroundColor Cyan

# 1. vcpkg present?
if (-not (Test-Path "$VcpkgRoot\.git")) {
    Write-Host "Cloning vcpkg into $VcpkgRoot ..." -ForegroundColor Cyan
    git clone --depth 1 https://github.com/microsoft/vcpkg.git $VcpkgRoot
}

# 1b. Pin the tree to the recorded known-good commit — a bare clone tracks the moving tip, so
# without this no ABI/version assumption is reproducible across boxes. `checkout -f` discards
# the portfile patch; step 2 re-applies it. Drop vcpkg.exe on a ref change so the bootstrap
# below rebuilds the tool version the tree expects.
# Stop if git can't read the tree (task #233). On a tree owned by another account (CI's on the
# ARM64 VM) git refuses it for "dubious ownership"; rev-parse then printed nothing, the script
# took that for the wrong commit, re-pinned, deleted vcpkg.exe and bootstrapped again.
$head = git -C $VcpkgRoot rev-parse HEAD 2>&1
if ($LASTEXITCODE -ne 0 -or "$head" -notmatch '^[0-9a-f]{40}$') {
    throw ("git can't read the vcpkg tree at $VcpkgRoot, so nothing was changed. git said: $head`n" +
        "If it mentions dubious ownership, the tree belongs to another account. Run this script as " +
        "that account, or trust the tree for this session only: " +
        "`$env:GIT_CONFIG_COUNT=1; `$env:GIT_CONFIG_KEY_0='safe.directory'; `$env:GIT_CONFIG_VALUE_0='$($VcpkgRoot -replace '\\','/')'")
}
if ($head -ne $VcpkgRef) {
    Write-Host "Pinning vcpkg to $VcpkgRef (was $head) ..." -ForegroundColor Cyan
    git -C $VcpkgRoot fetch --depth 1 origin $VcpkgRef
    git -C $VcpkgRoot checkout -f $VcpkgRef
    if (Test-Path "$VcpkgRoot\vcpkg.exe") { Remove-Item "$VcpkgRoot\vcpkg.exe" -Force }
}

if (-not (Test-Path "$VcpkgRoot\vcpkg.exe")) {
    Write-Host "Bootstrapping vcpkg ..." -ForegroundColor Cyan
    & "$VcpkgRoot\bootstrap-vcpkg.bat" -disableMetrics
}

# 1c. Pin libheif, libde265 and dav1d to decode-libs-windows.psd1 (task #227): security fixes
# reachable from a crafted photo. Like FFmpeg, the ports are patched in place, and classic mode
# never re-evaluates a changed port, so any installed copy at another version is removed first.
# `--recurse` also removes what depends on it (libheif on libde265); step 3 reinstalls both.
. "$PSScriptRoot\native-pins.ps1"
$decodePins = Import-PowerShellDataFile "$PSScriptRoot\decode-libs-windows.psd1"
foreach ($name in 'libde265', 'libheif', 'dav1d') {
    [void](Set-VcpkgPortPin $VcpkgRoot $name $decodePins[$name])
    $got = Get-VcpkgInstalledVersion $VcpkgRoot $name $Triplet
    if ($got -and -not (Test-VcpkgPin $VcpkgRoot $name $Triplet $decodePins[$name])) {
        Write-Host "Removing installed ${name}:$Triplet ($got) so the pinned $($decodePins[$name].Version) replaces it ..." -ForegroundColor Cyan
        & "$VcpkgRoot\vcpkg.exe" remove "${name}:$Triplet" --recurse --disable-metrics
    }
}

# 2. Patch the portfile (idempotent).
$portfile = "$VcpkgRoot\ports\libheif\portfile.cmake"
if (-not (Test-Path $portfile)) { throw "libheif portfile not found at $portfile" }
$content = Get-Content $portfile -Raw
if ($content -match 'ENABLE_PLUGIN_LOADING') {
    Write-Host "Portfile already patched (ENABLE_PLUGIN_LOADING present)." -ForegroundColor DarkGray
} else {
    $anchor = '-DPLUGIN_DIRECTORY=  # empty'
    if ($content -notmatch [regex]::Escape($anchor)) {
        throw "Could not find the '-DPLUGIN_DIRECTORY=' anchor in $portfile; upstream layout changed. Add '-DENABLE_PLUGIN_LOADING=OFF' to the vcpkg_cmake_configure OPTIONS manually."
    }
    $patched = $content -replace [regex]::Escape($anchor), "$anchor`r`n        -DENABLE_PLUGIN_LOADING=OFF  # Blaze Viewer: avoid per-tile plugin scans"
    Set-Content -Path $portfile -Value $patched -NoNewline
    Write-Host "Patched portfile: added -DENABLE_PLUGIN_LOADING=OFF" -ForegroundColor Green
    # Force a rebuild even if a binary cache hit exists for the old port hash.
    & "$VcpkgRoot\vcpkg.exe" remove "libheif:$Triplet" --disable-metrics 2>$null
}

# 3. Install (decode-only).
Write-Host "Installing libheif[core]:$Triplet ..." -ForegroundColor Cyan
& "$VcpkgRoot\vcpkg.exe" install "libheif[core]:$Triplet" --disable-metrics

# 4. dav1d — the AV1 decoder for animated AVIF playback (task #76; blaze-decode's
# `dav1d` feature links it and compiles the C shim against this tree's headers).
Write-Host "Installing dav1d:$Triplet ..." -ForegroundColor Cyan
& "$VcpkgRoot\vcpkg.exe" install "dav1d:$Triplet" --disable-metrics

# 5. Trim FFmpeg to container probes, audio, subtitles, DVD MPEG video and Dolby Vision HEVC.
# Media Foundation still handles regular video playback.
. "$PSScriptRoot\ffmpeg-dvd.ps1"
$ffPortfile = "$VcpkgRoot\ports\ffmpeg\portfile.cmake"
$ffManifest = "$VcpkgRoot\ports\ffmpeg\vcpkg.json"
foreach ($f in $ffPortfile, $ffManifest) { if (-not (Test-Path $f)) { throw "ffmpeg port file not found at $f" } }
$ffRebuild = $false

# 5a. Pin the FFmpeg version (task #141). The port at -VcpkgRef is 8.1.2, and upstream vcpkg
# jumped from there to 9.0.x (a soname major), so a security point release is taken by
# patching this port in place rather than by moving the ref. The pin and how it was vetted
# live in ffmpeg-windows.psd1. The port downloads `REF "n${VERSION}"`, so the version in
# vcpkg.json picks the tag and SHA512 vouches for the archive.
$ffPin = Import-PowerShellDataFile "$PSScriptRoot\ffmpeg-windows.psd1"
$ffJson = Get-Content $ffManifest -Raw
$ffVer = [regex]::Match($ffJson, '(?m)^  "version": "([^"]+)",')
if (-not $ffVer.Success) { throw "Could not find the top-level `"version`" in $ffManifest; upstream layout changed. Re-derive the pin from task #141." }
if ($ffVer.Groups[1].Value -ne $ffPin.Version) {
    # Only a same-minor point bump is safe here: the port's patches and our trim were written
    # for 8.1. A ref that moved the port to another minor needs task #141 redone, not this.
    $minor = { param($v) ($v -split '\.')[0..1] -join '.' }
    if ((& $minor $ffVer.Groups[1].Value) -ne (& $minor $ffPin.Version)) {
        throw "The vcpkg ffmpeg port is $($ffVer.Groups[1].Value) but ffmpeg-windows.psd1 pins $($ffPin.Version). Pinning across a minor is not a point bump; revisit task #141."
    }
    $ffJson = $ffJson.Remove($ffVer.Groups[1].Index, $ffVer.Groups[1].Length).Insert($ffVer.Groups[1].Index, $ffPin.Version)
    Set-Content -Path $ffManifest -Value $ffJson -NoNewline
    Write-Host "Pinned ffmpeg port version: $($ffVer.Groups[1].Value) -> $($ffPin.Version)" -ForegroundColor Green
    $ffRebuild = $true
}
$ffContent = Get-Content $ffPortfile -Raw
$ffSha = [regex]::Match($ffContent, 'REF "n\$\{VERSION\}"\s+SHA512 ([0-9a-f]{128})')
if (-not $ffSha.Success) { throw "Could not find the 'REF `"n`${VERSION}`" / SHA512' anchor in $ffPortfile; upstream layout changed. Re-derive the pin from task #141." }
if ($ffSha.Groups[1].Value -ne $ffPin.Sha512) {
    $ffContent = $ffContent.Remove($ffSha.Groups[1].Index, 128).Insert($ffSha.Groups[1].Index, $ffPin.Sha512)
    Set-Content -Path $ffPortfile -Value $ffContent -NoNewline
    Write-Host "Pinned ffmpeg source SHA512 for n$($ffPin.Version)" -ForegroundColor Green
    $ffRebuild = $true
}

# 5b. Match both generations of the trim marker, including the earlier
# demux-only builds. Do not append a second block to an existing port.
if ($ffContent -notmatch '(?m)^# --- [^\r\n]+ task #100: [^\r\n]*FFmpeg -+') {
    $ffAnchor = 'set(OPTIONS "--enable-pic --disable-doc --enable-runtime-cpudetect --disable-autodetect")'
    if ($ffContent -notmatch [regex]::Escape($ffAnchor)) {
        throw "Could not find the base OPTIONS anchor in $ffPortfile; upstream layout changed. Re-derive the trim from task #100.5 and apply it to the configure OPTIONS manually."
    }
    # The audio decoders are load-bearing twice. Playback decodes audio FFmpeg-first (the
    # WASAPI engine, blaze_decode::ffmpeg::audio_decoder), because MF cannot decode AC-3 /
    # E-AC-3 / DTS at all: drop them and most films play silent. And avformat_find_stream_info
    # opens each audio codec to read its config, which is the only source of a NAMED channel
    # layout; without them a 5.1 track reads "6 channels". They are keyed to the codecs
    # blaze_decode::tracks::audio_codec_display already knows how to name.
    #
    # SUBTITLES ARE ASYMMETRIC ON PURPOSE (task #100.8): the subtitle DECODERS are enabled but
    # the subtitle DEMUXERS (srt/webvtt/ass) are not. Cues inside a container therefore work
    # (mov+movtext, matroska+subrip/ass/webvtt), while a STANDALONE .srt/.vtt/.ass sidecar
    # cannot be opened at all -- a decoder turns packets into cues, it cannot open a file.
    # That is a real constraint on #90's sidecar tier, and Windows-only (Linux/macOS link a
    # full FFmpeg). If #90 chooses to open sidecars via FFmpeg rather than parse them in Rust,
    # add `--enable-demuxer=srt,webvtt,ass` here and re-measure. See #100.8.
    $ffTrim = @'
# --- Blaze Viewer task #100: trimmed FFmpeg -----------------------
string(APPEND OPTIONS " --disable-everything --disable-network --disable-encoders"
       " --disable-muxers --disable-devices --disable-filters --disable-programs"
       " --disable-mediafoundation --disable-d3d11va --disable-d3d12va --disable-dxva2"
       " --enable-protocol=file"
       " --enable-demuxer=matroska,mov,avi,asf,mpegts,mp3,flac,ogg,wav,aac,ac3"
       " --enable-decoder=subrip,ass,ssa,movtext,webvtt,text"
       " --enable-decoder=aac,aac_latm,ac3,eac3,dca,truehd,mlp,flac,alac,opus,vorbis"
       " --enable-decoder=mp1,mp1float,mp2,mp2float,mp3,mp3float"
       " --enable-decoder=wmav1,wmav2,wmapro,wmalossless,amrnb,amrwb"
       " --enable-decoder=pcm_s16le,pcm_s16be,pcm_s24le,pcm_s24be,pcm_s32le,pcm_f32le"
       " --enable-decoder=pcm_f64le,pcm_u8,pcm_alaw,pcm_mulaw,pcm_bluray,pcm_dvd"
       " --enable-decoder=adpcm_ima_qt,adpcm_ms"
       " --enable-parser=h264,hevc,aac,aac_latm,ac3,dca,flac,opus,vorbis,mpegaudio"
       " --enable-parser=vp8,vp9,av1,mpeg4video,mpegvideo,vc1,webp,png,mjpeg"
       " --enable-bsf=extract_extradata,aac_adtstoasc,h264_mp4toannexb,hevc_mp4toannexb"
       " --enable-bsf=vp9_superframe,av1_frame_split,mpeg4_unpack_bframes,vp9_superframe_split")
# ---------------------------------------------------------------------------
'@
    $ffContent = $ffContent -replace [regex]::Escape($ffAnchor), "$ffAnchor`r`n$ffTrim"
    $ffRebuild = $true
}

# Apply to both a fresh trim and a tree patched by an earlier Blaze.
# The PS demuxer delegates stream identification to the elementary
# mpegvideo demuxer. Without it a DVD can have audio but no usable video.
# Dolby Vision HEVC plays through FFmpeg, which reads each picture's RPU and
# decodes any enhancement layer; Media Foundation shows only the base layer.
# The HEVC decoder parses, D3D11VA decodes on the GPU, and it falls back to
# software. Owner decision 2026-12-20: +1.0 MB avcodec (~2.2 -> 3.2 MB),
# about +270 KB compressed. LGPL; macOS and Linux already ship this decoder.
$ffPatched = $ffContent.Replace('--disable-filters --disable-programs', '--disable-filters --enable-filter=bwdif,scale --disable-programs').
    Replace('--enable-demuxer=matroska', '--enable-demuxer=mpegps,mpegvideo,matroska').
    Replace('--enable-decoder=subrip', '--enable-decoder=mpeg1video,mpeg2video,subrip').
    Replace('--enable-parser=h264', '--enable-parser=dvdsub,h264').
    Replace('mpeg1video,mpeg2video,subrip', 'mpeg1video,mpeg2video,hevc,subrip').
    Replace('--disable-d3d11va', '--enable-d3d11va --enable-hwaccel=hevc_d3d11va,hevc_d3d11va2')
# Audio files (task #179, phase 3): tier B of the audio plan's section 10, decoders and demuxers
# FFmpeg has of its own (Monkey's Audio, WavPack, TTA, Musepack, DSD, AIFF/CAF/W64/AU/VOC,
# raw DTS/E-AC-3/TrueHD/MLP/AMR, TAK, Shorten, Speex, GSM and the PCM/ADPCM variants those
# containers carry). Owner decision 2026-12-25, measured on x64 MSVC: avcodec 3.22 -> 3.40 MB,
# avformat 577 -> 631 KB, about +132 KB compressed. All LGPL; macOS and Linux already have
# them. Only the restricted input (blaze-decode ffmpeg/restricted.rs) opens these demuxers.
$ffTierB = @'
# --- Blaze Viewer task #179: audio files (tier B) ----------------------
string(APPEND OPTIONS " --enable-decoder=ape,wavpack,tta,mpc7,mpc8,tak,shorten,speex,gsm,gsm_ms"
       " --enable-decoder=dsd_lsbf,dsd_msbf,dsd_lsbf_planar,dsd_msbf_planar"
       " --enable-decoder=pcm_s8,pcm_u16le,pcm_u16be,pcm_s32be,pcm_f32be,pcm_f64be,pcm_u24le"
       " --enable-decoder=pcm_u24be,pcm_u32le,pcm_u32be,pcm_s16le_planar"
       " --enable-decoder=adpcm_ima_wav,adpcm_g722,adpcm_g726,adpcm_g726le,adpcm_yamaha,adpcm_swf"
       " --enable-demuxer=aiff,ape,wv,tta,mpc,mpc8,tak,shorten,gsm,dsf,iff,w64,caf,au,voc,amr"
       " --enable-demuxer=eac3,dts,dtshd,truehd,mlp,loas"
       " --enable-parser=mlp,amr,tak,gsm")
'@
# Old films (tasks #456 and #458): Flash (.flv with Sorenson or VP6) and RealMedia (.rm, .rmvb, .ra),
# which Windows has nothing for. Measured on ARM64 MSVC, 2027-01-01: avcodec 2.55 -> 3.61 MB, avformat
# 619 -> 656 KB, +374 KB compressed. All of them are FFmpeg's own and LGPL. H.264 isn't among them:
# for a newer .flv, Blaze asks Windows' own. Flash Screen Video isn't either, as it needs zlib, which this build lacks.
$ffOld = @'
# --- Blaze Viewer tasks #456 and #458: Flash and RealMedia ----------------
string(APPEND OPTIONS " --enable-demuxer=flv,rm"
       " --enable-decoder=flv,vp6,vp6a,vp6f,nellymoser,rv10,rv20,rv30,rv40,rv60"
       " --enable-decoder=ra_144,ra_288,cook,sipr,ralf,atrac3"
       " --enable-parser=h263,rv34,cook,sipr")
'@
$ffTrimEnd = '# ---------------------------------------------------------------------------'
if ($ffPatched -notmatch 'task #179: audio files') {
    if ($ffPatched -notmatch [regex]::Escape($ffTrimEnd)) {
        throw "Could not find the end of the task #100 trim block in $ffPortfile; add the tier B audio options by hand."
    }
    $ffPatched = ([regex][regex]::Escape($ffTrimEnd)).Replace($ffPatched, "$ffTierB`r`n$ffTrimEnd", 1)
}
if ($ffPatched -notmatch 'tasks #456 and #458: Flash') {
    if ($ffPatched -notmatch [regex]::Escape($ffTrimEnd)) {
        throw "Could not find the end of the task #100 trim block in $ffPortfile; add the options for old films by hand."
    }
    $ffPatched = ([regex][regex]::Escape($ffTrimEnd)).Replace($ffPatched, "$ffOld`r`n$ffTrimEnd", 1)
}
if ($ffRebuild -or $ffPatched -ne $ffContent) {
    Set-Content -Path $ffPortfile -Value $ffPatched -NoNewline
    Write-Host "Patched FFmpeg portfile for DVD, Dolby Vision, deinterlacing, audio files and old films." -ForegroundColor Green
    $ffRebuild = $true
}

# 5c. vcpkg classic mode only asks "is it installed?" -- it never re-evaluates a changed port,
# so an install over an existing ffmpeg is a no-op that silently keeps the OLD build: the
# untrimmed one after the first trim, or the previous version after a pin bump. Remove it
# whenever this run changed the port, and also whenever what is installed is not the pin
# (a box whose port was patched by an earlier run that never got as far as the install).
$ffVersionH = "$VcpkgRoot\installed\$Triplet\include\libavutil\ffversion.h"
function Get-InstalledFfmpegVersion {
    if (-not (Test-Path $ffVersionH)) { return $null }
    if ((Get-Content $ffVersionH -Raw) -match 'FFMPEG_VERSION "([^"]+)"') { return $Matches[1] }
    return "unknown"
}
$ffInstalled = Get-InstalledFfmpegVersion
$ffBin = "$VcpkgRoot\installed\$Triplet\bin"
$checkDvd = $Triplet -match '-windows$'
if ($ffInstalled -and ($ffRebuild -or $ffInstalled -ne $ffPin.Version -or
    ($checkDvd -and -not (Test-BlazeDvdCodecs $ffBin)))) {
    Write-Host "Removing installed ffmpeg:$Triplet ($ffInstalled) so the pinned $($ffPin.Version) build replaces it ..." -ForegroundColor Cyan
    & "$VcpkgRoot\vcpkg.exe" remove "ffmpeg:$Triplet" --disable-metrics 2>$null
}
Write-Host "Installing ffmpeg[core,avcodec,avformat,avfilter,swresample,swscale]:$Triplet ..." -ForegroundColor Cyan
& "$VcpkgRoot\vcpkg.exe" install "ffmpeg[core,avcodec,avformat,avfilter,swresample,swscale]:$Triplet" --disable-metrics

$libdir = "$VcpkgRoot\installed\$Triplet\lib"
foreach ($lib in "heif.lib", "dav1d.lib", "avcodec.lib", "avformat.lib", "avfilter.lib") {
    if (-not (Test-Path "$libdir\$lib")) { throw "Install reported success but $libdir\$lib is missing." }
}
# The version checks are fatal: they are the bump trap above, and a release must not ship it.
$decodeOff = @(Get-DecodeLibPinMismatches $VcpkgRoot $Triplet $decodePins)
if ($decodeOff.Count) {
    throw "Decode libraries for $Triplet are not the pinned versions: $($decodeOff -join '; '). Run: $VcpkgRoot\vcpkg.exe remove <name>:$Triplet --recurse, then re-run this script."
}
Write-Host "Decode libraries for ${Triplet}: $(($decodePins.Keys | Sort-Object | ForEach-Object { "$_ $($decodePins[$_].Version)" }) -join ', ')." -ForegroundColor Green
$ffInstalled = Get-InstalledFfmpegVersion
if ($ffInstalled -ne $ffPin.Version) {
    throw "ffmpeg:$Triplet installed as '$ffInstalled' but ffmpeg-windows.psd1 pins $($ffPin.Version). Run: $VcpkgRoot\vcpkg.exe remove ffmpeg:$Triplet, then re-run this script."
}
if ($checkDvd -and -not (Test-BlazeDvdCodecs $ffBin)) {
    throw "FFmpeg for $Triplet lacks the required DVD, Dolby Vision, audio file or old film codecs or the BWDIF filter. Check the portfile trim."
}
Write-Host "FFmpeg $ffInstalled installed for $Triplet." -ForegroundColor Green
# A guard against the trim trap above. Size the DLL when there is one: on the DLL triplets we
# ship, avcodec.lib is only an import library, so its size says nothing about the trim.
# Measured trimmed sizes: avcodec-62.dll ~2.0 MB (2026-11-13), 3.1 MB with the HEVC decoder
# (2026-12-20), 3.6 MB with Flash and RealMedia (ARM64, 2027-01-01); static avcodec.lib ~23 MB vs
# ~131 MB untrimmed (2026-07-14). The untrimmed DLL was not measured; 7 MB is about twice the trimmed one.
$avcodecDll = Get-ChildItem "$VcpkgRoot\installed\$Triplet\bin" -Filter "avcodec-*.dll" -ErrorAction SilentlyContinue | Select-Object -First 1
$avcodecFile, $limitMB, $expect = if ($avcodecDll) { $avcodecDll, 7, "~3.6 MB" } else { (Get-Item "$libdir\avcodec.lib"), 40, "~23 MB" }
$avcodecMB = [math]::Round($avcodecFile.Length / 1MB, 1)
if ($avcodecMB -gt $limitMB) {
    Write-Host "WARNING: $($avcodecFile.Name) is $avcodecMB MB - expected $expect for the trimmed build." -ForegroundColor Yellow
    Write-Host "         The portfile patch likely did not take effect. Run:" -ForegroundColor Yellow
    Write-Host "         $VcpkgRoot\vcpkg.exe remove ffmpeg:$Triplet   # then re-run this script" -ForegroundColor Yellow
} else {
    Write-Host "Trim check: $($avcodecFile.Name) is $avcodecMB MB (trimmed)." -ForegroundColor DarkGray
}
Write-Host "`nNative decode libs ready: $libdir\{heif,dav1d,avcodec,avformat,avfilter}.lib" -ForegroundColor Green
Write-Host "Set VCPKG_ROOT=$VcpkgRoot (or keep it at ~/vcpkg) and build with --features libheif,dav1d,ffprobe." -ForegroundColor Green
Write-Host "ffprobe (FFmpeg) additionally needs, at BUILD time only:" -ForegroundColor Green
Write-Host "  * LIBCLANG_PATH -> a libclang for bindgen. Visual Studio already ships one:" -ForegroundColor Green
Write-Host "      <VS>\VC\Tools\Llvm\{x64,ARM64}\bin   (no separate LLVM install needed)" -ForegroundColor Green
Write-Host "  * a Developer shell (Enter-VsDevShell / vcvars): bindgen's clang reads INCLUDE" -ForegroundColor Green
Write-Host "    to find stdint.h. A plain cargo build does not need this; bindgen does." -ForegroundColor Green
