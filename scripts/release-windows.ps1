<#
.SYNOPSIS
  Build, sign, and package the Blaze Viewer Windows release with **Velopack** (per-user installer +
  built-in auto-update), locally. Replaces the retired WiX/MSI flow. Twin of scripts/release-macos.sh.

.DESCRIPTION
  Pipeline: cargo build --release (libheif,dav1d,ffprobe + export-codecs, + speech on x64) → `vpk pack` (Azure Trusted Signing signs the
  app exe + Setup.exe + Update.exe; bundles the icon, install splash, and the VC++ runtime beside the exe) →
  the flat feed lands in dist\feed (releases.win.json + .nupkg packages + BlazeViewer-win-Setup.exe).
  Pass -Upload to rsync that feed to the downloads.blazeviewer.app web root, which the app reads over
  HTTP for auto-update (see crates/blaze-app/src/update.rs FEED_URL).

  Version comes from Cargo.toml (blaze-app), so the package always matches the app. Velopack packs a
  full release each time and auto-generates deltas; the flat feed serves whichever is smaller.

  Signing = Azure Trusted Signing (the same account/profile the old MSI used). vpk bundles a
  compatible signtool + dlib, so we only supply the metadata.json + credentials:
    a) service-principal env vars (AZURE_TENANT_ID / AZURE_CLIENT_ID / AZURE_CLIENT_SECRET) in
       .env.release (gitignored; sourced here), or
    b) `az login` with the "Trusted Signing Certificate Profile Signer" role.
  Needs the .NET 8+ runtime (vpk's ATS signing) — present with the .NET SDK. vpk itself is installed
  on first use as a dotnet global tool. Signing skips cleanly (unsigned) when no credentials exist.

  Architecture: defaults to the host arch. x64 ships as the historical `win` channel; arm64 as
  `win-arm64`. Both channels live in the same flat feed dir and an install only auto-updates within
  its own channel (Velopack tracks the install channel), so the two arches never cross. Build each on
  its own native box (no cross toolchain here) after `setup-libheif.ps1 -Triplet <arch>-windows`
  (the DLL triplet — NOT `-static-md`; see the $ArchCfg note on task #77).

.EXAMPLE
  pwsh scripts/release-windows.ps1            # host arch: build + sign + pack → dist\feed
  pwsh scripts/release-windows.ps1 -Upload    # ...then rsync the feed to downloads.blazeviewer.app
  pwsh scripts/release-windows.ps1 -Arch arm64 -Upload   # native ARM64 build (run on an ARM64 box)
#>
[CmdletBinding()]
param(
    # Target CPU architecture. Defaults to the host arch (this script builds for the host — a native
    # ARM64 build must run on an ARM64 box, an x64 build on x64; there's no cross-compile here).
    # Each arch ships as its OWN Velopack channel (x64 = `win`, arm64 = `win-arm64`) into the SAME
    # flat feed dir, so an install only ever auto-updates within its own arch (Velopack tracks the
    # channel the app was installed from — see crates/blaze-app/src/update.rs). The native decode libs must
    # be built for the matching vcpkg triplet first: `scripts/setup-libheif.ps1 -Triplet <arch>-windows`
    # — the DLL triplet, NOT `-static-md` (task #77: LGPL relink; step 2 below throws without it).
    [ValidateSet("x64", "arm64")]
    [string]$Arch = $(if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }),
    # Signing account defaults to the owner's public-trust setup; override for a different account.
    [string]$Endpoint = "https://wus.codesigning.azure.net/",
    [string]$AccountName = "jdlien-signing",
    [string]$ProfileName = "jdlien-public-trust",
    # Push the packed feed to the droplet's downloads.blazeviewer.app web root over SSH. Off by default
    # so a plain run just produces the feed locally. SSH host is jdlien.com (same droplet); the path
    # is the downloads.blazeviewer.app site root. Pass a full `[user@]host:/path` to override.
    [switch]$Upload,
    [string]$UploadTarget = "jdlien.com:/var/www/downloads.blazeviewer.app/win/",
    # Escape hatch for a deliberate throwaway build. NEVER for a real release: the artifact is
    # stamped -dirty and the About dialog shows it. See the gates at steps 1b and 2b.
    [switch]$AllowDirty,
    # Leave out Export's C/C++ codecs (WebP, JPEG XL, jpegli for JPEG — `export-codecs`, task #89
    # rung 4 / #157). The lever if a box can't build them: the ARM64 box has never tried (MSVC
    # ARM64 for libjxl's CMake build, libwebp and jpegli). Without them a release exports PNG,
    # JPEG (the `image` crate's encoder, ~14% bigger files), TIFF and AVIF, and the CHANGELOG
    # line about WebP / JPEG XL on Windows must say so.
    [switch]$NoCodecs,
    # Leave out transcription (`speech`, tasks #293, #305), on by default since JD's word on 2026-12-27. Building it needs
    # whisper.cpp's headers and import libs (scripts/setup-whisper.ps1, with -Vulkan on x64, or BLAZE_WHISPER_ROOT). On x64
    # the engine downloads with the first speech model, and step 6a' checks that our server has it. On ARM64 it's in the
    # package (5.4 MB, 2.7 MB packed), on the processor alone.
    [switch]$NoSpeech
)
$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

# ── 0. Credentials: .env.release (gitignored) is sourced like the mac script does.
if (Test-Path .env.release) {
    foreach ($line in Get-Content .env.release) {
        if ($line -match '^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)=(.*)$') {
            Set-Item -Path "env:$($Matches[1])" -Value $Matches[2].Trim().Trim('"')
        }
    }
}

# ── 1. Version from Cargo.toml (blaze-app) — the package and the app always agree.
#      `cargo metadata` also SETTLES Cargo.lock, which matters for the gate below: a version
#      bump changes blaze-app's lockfile entry, and nothing rewrites it until cargo runs.
$Version = ((cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages |
    Where-Object { $_.name -eq 'blaze-app' }).version

# ── 1b. Gate 1 of 2: refuse a dirty tree. crates/blaze-app/build.rs stamps the build id -dirty
#       on ANY git status output (untracked included) and it ships in the About dialog.
#       Deliberately AFTER cargo metadata: checking first would sail past a pending Cargo.lock
#       rewrite, which is exactly how 0.2.1 shipped dirty on its first attempt despite a tree
#       verified clean minutes earlier. The bash twin lives in scripts/release-preflight.sh
#       (PowerShell can't source it, so the logic is mirrored here).
$Dirty = (git status --porcelain 2>$null | Out-String).Trim()
if ($Dirty) {
    if ($AllowDirty) {
        Write-Host "==> WARNING: -AllowDirty — this build WILL be stamped -dirty. Never ship it." -ForegroundColor Yellow
    } else {
        Write-Host $Dirty
        throw ("Refusing to release from a dirty working tree (above). build.rs stamps the build id " +
               "-dirty and it ships in the About dialog. If that is only Cargo.lock, this gate just " +
               "did its job: the version bump changes blaze-app's lockfile entry — commit it with the " +
               "bump. Commit or .gitignore, then re-run. -AllowDirty overrides (dev only).")
    }
}

# Per-arch knobs: the vcpkg triplet blaze-decode/build.rs links, the Rust target triple and the Velopack
# channel. x64 keeps the historical `win` channel so existing x64 installs keep updating; arm64 gets its
# own `win-arm64`.
$ArchCfg = @{
    # The DLL triplets (no `-static-md`). Not a preference: libheif/libde265 (LGPL-3.0 §4) and
    # FFmpeg (LGPL-2.1 §6) require that a user can relink the app against a modified library,
    # which a static link into a proprietary binary does not permit (task #77). Measured cost of
    # the switch: +0.8 MB on disk.
    x64   = @{ Triplet = "x64-windows";   Target = "x86_64-pc-windows-msvc";  Channel = "win" }
    arm64 = @{ Triplet = "arm64-windows"; Target = "aarch64-pc-windows-msvc"; Channel = "win-arm64" }
}[$Arch]
$HostArch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }
Write-Host "==> Blaze Viewer $Version (Windows / Velopack / $Arch → channel '$($ArchCfg.Channel)')" -ForegroundColor Cyan
if ($Arch -ne $HostArch) {
    # This script builds native (no cross toolchain wired up): the vcpkg libheif and the Rust MSVC
    # link both need the arch's native tools. Build arm64 on an arm64 box, x64 on x64.
    throw "Requested -Arch $Arch on a $HostArch host. This script builds for the host arch only — run it on a $Arch machine."
}

# ── 2. libheif + dav1d + FFmpeg are the ship config — locate the vcpkg tree blaze-decode/build.rs
#      links (this arch's triplet). All three come from the same pinned tree (tasks #76 / #100).
$Triplet = $ArchCfg.Triplet
if (-not $env:VCPKG_ROOT) {
    $env:VCPKG_ROOT = @("C:\vcpkg-pb", "$env:USERPROFILE\vcpkg") |
        Where-Object { (Test-Path "$_\installed\$Triplet\bin\heif.dll") -and (Test-Path "$_\installed\$Triplet\bin\dav1d.dll") } |
        Select-Object -First 1
}
# Probe the **bin** dir, not lib: an import lib and a static lib have the same name, so
# checking `lib\heif.lib` would happily accept the static tree and ship a non-compliant
# binary (task #77). Only the DLL triplet has bin\*.dll.
foreach ($dll in "heif.dll", "libde265.dll", "dav1d.dll") {
    if (-not $env:VCPKG_ROOT -or -not (Test-Path "$env:VCPKG_ROOT\installed\$Triplet\bin\$dll")) {
        throw "$dll ($Triplet) not found (checked VCPKG_ROOT, C:\vcpkg-pb, ~\vcpkg). Run ``scripts/setup-libheif.ps1 -Triplet $Triplet`` first — the release ships --features libheif,dav1d,ffprobe against the DLL triplet (LGPL relink, task #77)."
    }
}
# FFmpeg's DLLs carry their soname (avcodec-62.dll), so match by prefix rather than by a
# version that would rot at the next bump.
foreach ($stem in "avcodec", "avformat", "avfilter") {
    if (-not (Get-ChildItem "$env:VCPKG_ROOT\installed\$Triplet\bin" -Filter "$stem-*.dll" -ErrorAction SilentlyContinue)) {
        throw "$stem-*.dll ($Triplet) not found. Run ``scripts/setup-libheif.ps1 -Triplet $Triplet`` first."
    }
}
# ...and they must be the pinned version (task #141). A pin bump arrives with `git pull`, but the
# DLLs only change when setup re-runs, so without this check a box that skipped that step
# (each arch builds on its own box) would quietly package the old FFmpeg.
$ffPin = Import-PowerShellDataFile "$PSScriptRoot\ffmpeg-windows.psd1"
$ffVersionH = "$env:VCPKG_ROOT\installed\$Triplet\include\libavutil\ffversion.h"
$ffGot = if ((Test-Path $ffVersionH) -and ((Get-Content $ffVersionH -Raw) -match 'FFMPEG_VERSION "([^"]+)"')) { $Matches[1] } else { "unknown" }
if ($ffGot -ne $ffPin.Version) {
    throw "FFmpeg ($Triplet) is $ffGot but scripts/ffmpeg-windows.psd1 pins $($ffPin.Version). Run ``scripts/setup-libheif.ps1 -Triplet $Triplet`` to rebuild it."
}
. "$PSScriptRoot\ffmpeg-dvd.ps1"
if (-not (Test-BlazeDvdCodecs "$env:VCPKG_ROOT\installed\$Triplet\bin")) {
    throw "FFmpeg is missing DVD, Dolby Vision, deinterlacing, audio file or old film support. Re-run scripts/setup-libheif.ps1 -Triplet $Triplet."
}
# The same for libheif, libde265 and dav1d (task #227): their pins carry security fixes, so a
# box that skipped setup after the bump must not package the old ones.
. "$PSScriptRoot\native-pins.ps1"
$decodePins = Import-PowerShellDataFile "$PSScriptRoot\decode-libs-windows.psd1"
$decodeOff = @(Get-DecodeLibPinMismatches $env:VCPKG_ROOT $Triplet $decodePins)
if ($decodeOff.Count) {
    throw "Decode libraries ($Triplet) are not the pinned versions: $($decodeOff -join '; '). Run ``scripts/setup-libheif.ps1 -Triplet $Triplet`` to rebuild them."
}
$decodeGot = ($decodePins.Keys | Sort-Object | ForEach-Object { "$_ $($decodePins[$_].Version)" }) -join ', '
Write-Host "==> native decode libs: $env:VCPKG_ROOT ($Triplet, FFmpeg $ffGot, $decodeGot)"

# ── 2b. FFmpeg's bindgen needs libclang AND the MSVC/SDK include paths (task #100) — new
#       with `ffprobe`, since a plain cargo build never needed a Developer shell. Skipped
#       when the caller is already inside one (INCLUDE set), so running this from a VS
#       prompt costs nothing. The host builds natively, so the triplet's arch is the host's.
if (-not $env:INCLUDE -or -not $env:LIBCLANG_PATH) {
    & "$PSScriptRoot\vs-dev-env.ps1" -Arch $(if ($Triplet -like 'arm64*') { 'arm64' } else { 'x64' })
}

# ── 2b'. The signed list of downloadable parts (task #308, components-plan.md §4a) counts instead of what's compiled in
#       while its number is higher. So a release has to know at least the number of the list on our server, or that
#       list would put an older speech engine over the one this release brings. The same question as
#       release-preflight.sh's assert_parts_list_is_older: a server that can't be reached is no yes. Without a key
#       compiled in, the answer is yes at once.
Write-Host "==> Checking the signed list of downloadable parts on our server" -ForegroundColor Cyan
cargo run --quiet --locked -p blaze-app-core --example parts_list -- release
if ($LASTEXITCODE -ne 0) {
    if ($AllowDirty) {
        Write-Host "==> WARNING: -AllowDirty, so it goes on without that. Never ship it." -ForegroundColor Yellow
    } else {
        throw "This release knows less than the list of parts on our server (above)."
    }
}

# ── 2c. Export's C/C++ codecs (task #89 rung 4, #157): WebP (libwebp, cc), JPEG XL (libjxl —
#       CMake + bindgen, inside the Developer shell above) and jpegli for JPEG (cc, against
#       libjxl's Highway). First built and verified on Windows x64 on 2026-11-26 (export-plan.md,
#       Handoff). rav1e's assembly (`avif-asm`, several times faster AVIF) needs NASM >= 2.15 on
#       x64; ARM64 stays on the pure-Rust path until that box has tried it.
$Features = @("libheif", "dav1d", "ffprobe")
if (-not $NoCodecs) {
    if (-not (Get-Command cmake -ErrorAction SilentlyContinue)) {
        throw "JPEG XL export (libjxl) builds with CMake, which isn't on PATH. Install Visual Studio's 'C++ CMake tools' or ``winget install Kitware.CMake``, or pass -NoCodecs (and say so in the CHANGELOG)."
    }
    $Features += "export-codecs"
    if ($Arch -eq "x64") {
        $nasmVersion = $null
        if (Get-Command nasm -ErrorAction SilentlyContinue) {
            if (((& nasm -v 2>$null) -join " ") -match 'version (\d+)\.(\d+)') {
                $nasmVersion = [version]::new([int]$Matches[1], [int]$Matches[2])
            }
        }
        if ($nasmVersion -and $nasmVersion -ge [version]"2.15") {
            $Features += "avif-asm"
        } else {
            Write-Warning "No NASM 2.15+ on PATH: this release's AVIF exports use rav1e's pure-Rust path (several times slower). winget install NASM.NASM"
        }
    }
}
# Transcription. The x64 engine is downloaded, the ARM64 one ships beside the exe (step 6a').
if (-not $NoSpeech) {
    $Features += "speech"
}
$FeatureList = $Features -join ","

# ── 3. Always build fresh — a stale exe must never be silently signed/packaged. Building for the
#      host arch, so no --target (keeps the output in target\release and avoids a full rebuild).
Write-Host "==> cargo build --release -p blaze-app --features $FeatureList" -ForegroundColor Cyan
cargo build --release -p blaze-app --features $FeatureList
if ($LASTEXITCODE -ne 0) { throw "build failed" }
# Where Cargo just built: CARGO_TARGET_DIR when it's set, as build-windows.ps1 does. A fixed target\release would sign
# and pack whatever old exe lay there (review, 2026-12-28).
$Release = Join-Path $(if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $RepoRoot "target" }) "release"
$Exe = Join-Path $Release "blazeviewer.exe"
if (-not (Test-Path $Exe)) { throw "$Exe not found after build" }
# And it's this commit's exe: build.rs stamps `git rev-parse --short HEAD` into it (PB_BUILD_ID, the About dialog), once,
# as plain text. A stale exe from any other cause fails here, before anything is signed.
$Head = (git rev-parse --short HEAD).Trim()
$Bytes = [System.Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($Exe))
if (-not $Bytes.Contains($Head)) {
    throw "$Exe doesn't carry this commit's build id ($Head): it wasn't built from this tree. Nothing was signed."
}
if ($Bytes.Contains("$Head-dirty") -and -not $AllowDirty) {
    throw "$Exe carries $Head-dirty: it was built from a dirty tree. Nothing was signed."
}
Write-Host "==> $Exe carries build id $Head" -ForegroundColor Green

# ── 3b. Gate 2 of 2: the build we just ran is itself what rewrites Cargo.lock after a version
#       bump, so a tree that passed the preflight can be dirty NOW — and build.rs stamped that
#       into the exe above. Abort before Azure Trusted Signing rather than sign a dead build.
#       The mac script asserts the id the artifact actually carries (read from Info.plist);
#       here we re-check the tree instead, because a release exe is GUI-subsystem
#       (windows_subsystem = "windows" — crates/blaze-app/src/main.rs:1) and its `--version`
#       goes to the attached console, not a pipe pwsh can capture.
$Dirty = (git status --porcelain 2>$null | Out-String).Trim()
if ($Dirty) {
    if ($AllowDirty) {
        Write-Host "==> WARNING: tree went dirty during the build (-AllowDirty). Never ship it." -ForegroundColor Yellow
    } else {
        Write-Host $Dirty
        throw ("The tree went dirty DURING the build, so the exe is stamped -dirty. The preflight " +
               "could not have caught this — it was clean when it looked. Commit the above and re-run.")
    }
} else {
    Write-Host "==> tree still clean after the build (build id is not -dirty)" -ForegroundColor Green
}

# ── 4. vpk (Velopack CLI) — a dotnet global tool; install on first use, cache after.
if (-not (Get-Command vpk -ErrorAction SilentlyContinue)) {
    $toolPath = Join-Path $env:USERPROFILE ".dotnet\tools"
    if (-not (Test-Path (Join-Path $toolPath "vpk.exe"))) {
        Write-Host "==> Installing vpk (Velopack CLI)" -ForegroundColor Cyan
        dotnet tool install -g vpk
        if ($LASTEXITCODE -ne 0) { throw "dotnet tool install -g vpk failed" }
    }
    $env:PATH = "$toolPath;$env:PATH"   # ~\.dotnet\tools may not be on PATH this session
}

# ── 5. Signing (Azure Trusted Signing). vpk bundles a compatible signtool + dlib, so we only hand
#      it the metadata.json; credentials come from the env vars (DefaultAzureCredential) or az login.
#      Skips cleanly (unsigned) when neither is available.
$HaveEnvCreds = -not [string]::IsNullOrEmpty($env:AZURE_CLIENT_SECRET)
$HaveAzLogin = $false
if (-not $HaveEnvCreds -and (Get-Command az -ErrorAction SilentlyContinue)) {
    az account show *> $null
    $HaveAzLogin = ($LASTEXITCODE -eq 0)
}
$SignArgs = @()
if ($HaveEnvCreds -or $HaveAzLogin) {
    $meta = Join-Path $env:TEMP "blaze-trusted-signing.json"
    @{ Endpoint = $Endpoint; CodeSigningAccountName = $AccountName; CertificateProfileName = $ProfileName } |
        ConvertTo-Json | Set-Content $meta -Encoding ascii
    $SignArgs = @("--azureTrustedSignFile", $meta)
    $how = if ($HaveEnvCreds) { "service-principal env vars" } else { "az login" }
    Write-Host "==> Signing enabled ($how; $AccountName/$ProfileName)" -ForegroundColor Green
} else {
    Write-Host "==> Signing SKIPPED — no AZURE_CLIENT_SECRET (.env.release) and no az login" -ForegroundColor Yellow
}

# ── 6. Stage the exe and pack. The VC++ runtime goes beside the exe (6a''); the flat feed keeps
#      auto-generated deltas usable.
$Stage = Join-Path $RepoRoot "dist\stage"
$Feed = Join-Path $RepoRoot "dist\feed"
if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force $Stage, $Feed | Out-Null
Copy-Item $Exe (Join-Path $Stage "blazeviewer.exe") -Force

# ── 6a. The native libraries ship as DLLs beside the exe (task #77). This *is* the LGPL
#       compliance mechanism, not packaging trivia: shipping libheif/libde265 (LGPL-3.0 §4) and
#       FFmpeg (LGPL-2.1 §6) as replaceable shared libraries is what lets a user relink the app
#       against a modified copy. Drop these and the binary is back to being non-distributable.
#
#       The set is computed from the exe's real import table rather than hardcoded, because
#       FFmpeg's DLLs carry their soname (avcodec-62.dll) — any fixed list silently rots at the
#       next FFmpeg bump, and "silently" here means shipping a package that cannot start.
#       vpk signs DLLs in the pack dir by default (we never pass --signSkipDll), so staging them
#       is also what gets them signed.
# dumpbin's answer for one file, or the build stops: its processor ("8664" for x64, "AA64" for ARM64) and the DLLs it
# imports, delay-loaded ones included. Every walk below asks through here. It used to read dumpbin's output without asking
# whether dumpbin had worked: a file it couldn't read printed no imports, and so seemed to need nothing (Codex,
# 2027-01-01). So a non-zero exit, a listing without its closing Summary, or one without a processor throws.
function Get-PeInfo([string]$Path) {
    $out = @(& dumpbin /nologo /headers /dependents $Path 2>&1 | ForEach-Object { "$_" })
    if ($LASTEXITCODE -ne 0) { throw "dumpbin failed on $Path (exit $LASTEXITCODE): $($out | Select-Object -Last 1)" }
    if (-not ($out -match '^\s+Summary\s*$')) { throw "dumpbin's listing of $Path ended before its Summary." }
    $machine = $out | Select-String -Pattern '^\s+([0-9A-F]+) machine \(' | Select-Object -First 1
    if (-not $machine) { throw "dumpbin named no processor for $Path." }
    $imports = [System.Collections.Generic.List[string]]::new()
    $inList = $false
    foreach ($line in $out) {
        if ($line -match '^\s+Image has the following (delay load )?dependencies:\s*$') { $inList = $true; continue }
        if (-not $inList) { continue }
        if ($line -match '^\s{4}(\S+\.dll)\s*$') { $imports.Add($Matches[1]) }
        elseif ($line -match '\S') { $inList = $false }
    }
    [pscustomobject]@{ Machine = $machine.Matches[0].Groups[1].Value; Imports = $imports }
}
$Machine = @{ x64 = "8664"; arm64 = "AA64" }[$Arch]

$VcpkgBin = Join-Path $env:VCPKG_ROOT "installed\$Triplet\bin"
$dllSeen = @{}
$dllQueue = [System.Collections.Queue]::new()
(Get-PeInfo $Exe).Imports | ForEach-Object { $dllQueue.Enqueue($_) }
while ($dllQueue.Count) {
    $d = $dllQueue.Dequeue()
    if ($dllSeen.ContainsKey($d.ToLower())) { continue }
    $src = Join-Path $VcpkgBin $d
    # Not in the vcpkg tree => an OS DLL (kernel32, mfplat, …). Never ours to redistribute.
    if (-not (Test-Path $src)) { continue }
    $dllSeen[$d.ToLower()] = $true
    Copy-Item $src $Stage -Force
    (Get-PeInfo $src).Imports | ForEach-Object { $dllQueue.Enqueue($_) }
}
if ($dllSeen.Count -eq 0) {
    throw "No vcpkg DLLs were staged. The exe imports none, which means it was built against the STATIC triplet — that build cannot ship (LGPL relink, task #77). Check PB_VCPKG_STATIC is unset and that $Triplet is the DLL tree."
}
Write-Host "==> staged $($dllSeen.Count) native DLLs: $($dllSeen.Keys -join ', ')"

# ── 6a'. Transcription's engine (tasks #305, #308), only when the build has `speech`. On x64 it isn't in the
#       package: it downloads with the first speech model, from the folder scripts/publish-speech-engine.ps1
#       uploaded, and the app loads only the files whose checksums it has compiled in
#       (crates/blaze-app/src/speech_parts_x64.rs). So a release is refused unless the server serves exactly
#       those files: an app whose engine can't be downloaded can't transcribe. ARM64 has no published engine:
#       it carries it beside the exe (the graphics-card part excepted), with blaze-speech.dll, the
#       engine's side of the interface, which the build put in target\release.
#       whisper.cpp's MIT licence ships either way (below). The exe imports none of them (it loads
#       blaze-speech.dll by its path), so the feature list tells whether the build has transcription.
$importsWhisper = $Features -contains "speech"
if ($importsWhisper -and $Arch -eq "x64") {
    Write-Host "==> Checking that the speech engine the app downloads is on the server"
    & pwsh -NoProfile -File (Join-Path $RepoRoot "scripts\publish-speech-engine.ps1") -Arch $Arch -Verify
    if ($LASTEXITCODE -ne 0) { throw "The compiled-in speech engine isn't served as built: publish it first (scripts/publish-speech-engine.ps1 -Upload)." }
} elseif ($importsWhisper) {
    $WhisperRoot = if ($env:BLAZE_WHISPER_ROOT) { $env:BLAZE_WHISPER_ROOT } else { Join-Path $HOME "build-deps\whisper-1.9.6-$Arch" }
    $WhisperBin = Join-Path $WhisperRoot "bin"
    # The graphics-card backend is not in the package: it downloads with a GPU model (JD, 2026-12-26; 12.4 MB).
    $engineDlls = Get-ChildItem $WhisperBin -Filter "*.dll" -ErrorAction SilentlyContinue |
        Where-Object Name -notlike "ggml-vulkan*.dll"
    foreach ($need in "whisper.dll", "parakeet.dll", "ggml.dll", "ggml-base.dll") {
        if (-not ($engineDlls | Where-Object Name -eq $need)) { throw "$need not found in $WhisperBin. Run scripts/setup-whisper.ps1." }
    }
    if (-not ($engineDlls | Where-Object Name -like "ggml-cpu-*.dll")) { throw "No ggml CPU backend in ${WhisperBin}, so transcription would find no device." }
    $shim = Join-Path $Release "blaze-speech.dll"
    if (-not (Test-Path $shim)) { throw "$shim wasn't built: blaze-speech builds it with the ``speech`` feature." }
    # Silero's voice detector, for Settings' "Skip music and silence" (blaze_speech::VAD); setup-whisper.ps1 put it in bin.
    $vad = Join-Path $WhisperBin "ggml-silero-v6.2.0.bin"
    if (-not (Test-Path $vad)) { throw "$vad is missing: without it Skip music and silence does nothing. Run scripts/setup-whisper.ps1." }
    $engineDlls = @($engineDlls) + (Get-Item $shim) + (Get-Item $vad)
    $engineDlls | Copy-Item -Destination $Stage -Force
    Write-Host "==> staged $($engineDlls.Count) speech engine DLLs from $WhisperBin"
}

# ── 6a''. The VC++ runtime ships beside the exe, the way Microsoft allows an app to carry it ("app-local"). Until
#       0.12.0 vpk's --framework vcredist143-<arch> had Setup install Microsoft's package instead. Most PCs have it
#       because another program installed it (Windows Update doesn't bring it). Where none had, Setup stopped to
#       download about 25 MB from Microsoft and asked for admin rights (the package installs for the whole PC), so a
#       PC without admin couldn't install Blaze at all, and the portable zip, which has no Setup, couldn't start
#       ("vcruntime140.dll was not found"). These files cost about 380 KB compressed, and the process loaded the same
#       ones from System32 before. Windows looks in the program's folder before System32 for them (none is a
#       KnownDLL), and Blaze's own updates bring each release's copies, standing in for the security fixes Microsoft's
#       package gets.
#       The set is what the staged files import, from the redist folder of the Visual Studio that built them (its
#       copies are at least as new as the compiler, which the runtime requires), plus the OpenMP runtime the x64
#       speech engine needs: that engine downloads later and loads it from here (blaze_speech::ffi::interface). That
#       one (100 KB of the 380) moves into the engine's own download with its next build (publish-speech-engine.ps1).
#       vpk skips files that are already signed, so Microsoft's signatures stay.
if (-not $env:VCToolsRedistDir) { throw "VCToolsRedistDir isn't set: the VS developer shell (scripts/vs-dev-env.ps1) didn't run." }
$RedistArch = Join-Path $env:VCToolsRedistDir $Arch
$Runtime = @{}
Get-ChildItem $RedistArch -Directory -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -like "Microsoft.VC*.CRT" -or $_.Name -like "Microsoft.VC*.OpenMP" } |
    Get-ChildItem -Filter "*.dll" | ForEach-Object { $Runtime[$_.Name.ToLower()] = $_.FullName }
if (-not $Runtime.ContainsKey("vcruntime140.dll")) { throw "No VC++ runtime in $RedistArch. Install the MSVC $Arch build tools in Visual Studio." }
$runtimeNeeded = @{}
Get-ChildItem $Stage -File | Where-Object Extension -in ".exe", ".dll" | ForEach-Object {
    (Get-PeInfo $_.FullName).Imports | Where-Object { $Runtime.ContainsKey($_.ToLower()) } |
        ForEach-Object { $runtimeNeeded[$_.ToLower()] = $true }
}
if ($importsWhisper -and $Arch -eq "x64") { $runtimeNeeded["vcomp140.dll"] = $true }
if (-not $runtimeNeeded.ContainsKey("vcruntime140.dll")) { throw "dumpbin found no VC++ runtime import in $Exe, so the walk above is broken." }
foreach ($name in $runtimeNeeded.Keys) {
    if (-not $Runtime.ContainsKey($name)) { throw "$name is needed but isn't in $RedistArch." }
    Copy-Item $Runtime[$name] $Stage -Force
}
Write-Host "==> staged the VC++ runtime from ${RedistArch}: $(($runtimeNeeded.Keys | Sort-Object) -join ', ')"

# ── 6a'''. Nothing in the package may import a DLL that is neither in the package nor part of Windows. A PC that has
#       Microsoft's VC++ package hides a missing runtime file, and the build box always has it, so this is the only
#       place that sees the gap before a user does (0.12.0 on a Windows 10 PC without it). The VC++ runtime and its
#       debug builds never count as Windows', even where this box's System32 has them; API sets (api-ms-*, ext-ms-*)
#       do. It can't tell a DLL that only newer Windows has: that still needs a try on the oldest Windows we support.
#       Every file must also be for this package's processor: an x64 DLL in the ARM64 package starts nowhere.
$System32 = Join-Path $env:SystemRoot "System32"
$packaged = @{}
Get-ChildItem $Stage -File | ForEach-Object { $packaged[$_.Name.ToLower()] = $true }
$unresolved = [System.Collections.Generic.List[string]]::new()
Get-ChildItem $Stage -File | Where-Object Extension -in ".exe", ".dll" | ForEach-Object {
    $file = $_.Name
    $pe = Get-PeInfo $_.FullName
    if ($pe.Machine -ne $Machine) { $unresolved.Add("$file is for processor $($pe.Machine), not $Arch ($Machine)") }
    $pe.Imports | ForEach-Object {
        $d = $_.ToLower()
        if ($packaged.ContainsKey($d) -or $d -like "api-ms-*" -or $d -like "ext-ms-*") { return }
        $vcRuntime = $Runtime.ContainsKey($d) -or $d -match '^(vcruntime|msvcp|vcomp|concrt|vccorlib|mfc|ucrtbased)'
        if (-not $vcRuntime -and (Test-Path (Join-Path $System32 $d))) { return }
        $unresolved.Add("$file imports $d")
    }
}
if ($unresolved.Count) {
    throw "The package would not start everywhere:`n  $($unresolved -join "`n  ")`nStage what's missing (6a-6a''), drop the import, or take the file for the right processor."
}
Write-Host "==> every import in the package is in it or part of Windows"

# Third-party license notices ship next to the exe — dav1d's BSD-2 (and friends) require the
# license text to accompany binary distributions (see THIRD-PARTY-NOTICES.md, task #76).
Copy-Item (Join-Path $RepoRoot "THIRD-PARTY-NOTICES.md") $Stage -Force
# ...and the license TEXTS themselves, which the notices file only summarizes (task #77).
# This is not optional politeness: LGPL-2.1 §6 says "You must supply a copy of this License"
# (FFmpeg) and LGPL-3.0 §4(b) says to accompany the work with "a copy of the GNU GPL and this
# License" (libheif/libde265). The About dialog points users here by name, so the folder name
# is load-bearing — keep them in step.
$LicSrc = Join-Path $RepoRoot "licenses"
$LicDst = Join-Path $Stage "licenses"
New-Item -ItemType Directory -Force $LicDst | Out-Null
Copy-Item (Join-Path $LicSrc "*") $LicDst -Recurse -Force
foreach ($lic in "libheif-COPYING.txt", "libde265-COPYING.txt", "ffmpeg-COPYING.LGPLv2.1.txt", "dav1d-COPYING.txt") {
    if (-not (Test-Path (Join-Path $LicDst $lic))) { throw "licenses\$lic missing from the package — LGPL requires the license text to ship with the binary." }
}
if ($importsWhisper -and -not (Test-Path (Join-Path $LicDst "whisper.cpp-LICENSE.txt"))) {
    throw "licenses\whisper.cpp-LICENSE.txt missing: whisper.cpp and ggml are MIT, whose notice must ship with them."
}
# The PDF text reader's data (task #182): Adobe's BSD-3 and AFM terms require their notices to travel
# with a binary, and Apache-2.0 its license text.
foreach ($lic in "pdftext-LICENSE-MIT.txt", "adobe-glyph-list-LICENSE.txt", "adobe-core14-afm-ReadMe.txt", "apache-2.0.txt") {
    if (-not (Test-Path (Join-Path $LicDst $lic))) { throw "licenses\$lic missing from the package — the PDF text reader's data requires it." }
}

$packArgs = @(
    "pack",
    "--packId", "BlazeViewer",
    "--packVersion", $Version,
    "--packDir", $Stage,
    "--mainExe", "blazeviewer.exe",
    "--packTitle", "Blaze Viewer",
    "--packAuthors", "FullSpec Systems",
    "--icon", "crates\blaze-app\icons\blazeviewer.ico",
    "--splashImage", "crates\blaze-app\icons\blazeviewer-splash.png",
    "--splashProgressColor", "#FF4915",
    "--channel", $ArchCfg.Channel,
    "--outputDir", $Feed
) + $SignArgs
Write-Host "==> vpk pack $Version" -ForegroundColor Cyan
vpk @packArgs
if ($LASTEXITCODE -ne 0) { throw "vpk pack failed" }

$Setup = Get-ChildItem (Join-Path $Feed "*Setup.exe") | Select-Object -First 1
Write-Host "==> Packed → $Feed" -ForegroundColor Green
Write-Host "    Installer: $($Setup.Name)"
if ($SignArgs.Count -eq 0) { Write-Host "    (UNSIGNED — set AZURE_* in .env.release or az login)" -ForegroundColor Yellow }

# ── 7. Upload the feed to downloads.blazeviewer.app (opt-in). Prefers rsync (incremental); falls back
#      to scp — stock Windows has no rsync, only OpenSSH. Both add/overwrite files and leave the
#      rest in place, so the delta chain + older versions stay reachable. Prune superseded packages
#      on the server later. $UploadTarget may carry a `user@` prefix, or resolve it via ~/.ssh/config.
if ($Upload) {
    $uploaded = $false
    # cd into the flat feed so a relative source (./ or bare names) is used — the Windows
    # drive-letter colon (C:\...) would otherwise be misread as an rsync/scp remote-host separator.
    Push-Location $Feed
    try {
        # rsync is incremental but flaky on Windows (cwRsync invokes its own bundled ssh that can't
        # see the OpenSSH key → protocol error 12), so try it, then fall back to scp — Windows-native
        # OpenSSH, reliable, just re-sends the whole (small) flat feed.
        if (Get-Command rsync -ErrorAction SilentlyContinue) {
            Write-Host "==> rsync → $UploadTarget" -ForegroundColor Cyan
            rsync -avz ./ $UploadTarget
            if ($LASTEXITCODE -eq 0) { $uploaded = $true }
            else { Write-Host "    rsync failed (exit $LASTEXITCODE); falling back to scp" -ForegroundColor Yellow }
        }
        if (-not $uploaded -and (Get-Command scp -ErrorAction SilentlyContinue)) {
            $names = (Get-ChildItem -File).Name
            Write-Host "==> scp $($names.Count) file(s) → $UploadTarget" -ForegroundColor Cyan
            scp @names $UploadTarget
            if ($LASTEXITCODE -eq 0) { $uploaded = $true }
        }
    } finally { Pop-Location }
    if (-not $uploaded) { throw "upload failed — no working rsync/scp (scp ships with Windows OpenSSH)." }
    Write-Host "==> Uploaded $($ArchCfg.Channel) to $UploadTarget" -ForegroundColor Green
    if ($UploadTarget -eq "jdlien.com:/var/www/downloads.blazeviewer.app/win/") {
        & "$PSScriptRoot/update-site-version.ps1" -Version $Version
    }
} else {
    Write-Host "==> Not uploaded (pass -Upload). Feed: $Feed" -ForegroundColor Yellow
}
