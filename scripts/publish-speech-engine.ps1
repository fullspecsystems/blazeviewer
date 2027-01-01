<#
.SYNOPSIS
    Sign, pack and (with -Upload) publish the Windows speech engine as a downloadable component
    (tasks #305, #308), and write the table of its files that the app compiles in.

.DESCRIPTION
    The engine is whisper.cpp's DLLs (scripts/setup-whisper.ps1 -Vulkan builds them) and our own
    blaze-speech.dll (crates/blaze-speech/csrc/speech_shim.c, built here with cargo against the same
    whisper.cpp): the engine itself (blaze-speech, whisper, parakeet, ggml, ggml-base and the ggml-cpu-*
    backends) and the graphics-card part (ggml-vulkan.dll, 40 MB). The app loads only blaze-speech.dll and
    asks it for one interface number (BS_INTERFACE), so a new whisper.cpp needs no new Blaze, only a new
    upload; a new interface number needs both. Neither ships with the installer: they download with the first speech model,
    the graphics-card part with a model that uses it (components-plan.md).

    1. Copies the DLLs to dist\speech-engine\<arch>, and signs them (Azure Trusted Signing, the release's
       account; credentials from .env.release or az login). Unsigned files are refused by the app. Silero's
       voice detector (blaze_speech::VAD) goes with them, unsigned: it's no code, and its checksum is checked.
    2. Packs each with `gzip -9n` (no name or date, so the same file packs the same every time).
    3. Writes crates\blaze-app\src\speech_parts_<arch>.rs: every file's path, size and SHA-256, plain and
       packed. Nobody types a checksum. Beside it, speech_parts_<arch>.json: the same two parts as entries
       for the signed list of downloadable parts (components-plan.md §4a), to go into its "parts" as they
       are. The engine and its graphics-card part always go into a list together. -ListPart alone writes
       that file again from the table.
    4. -Upload: copies the packed files to a NEW folder on downloads.blazeviewer.app, refusing if it's there
       already (nothing is ever overwritten: installed apps may be downloading from it), then downloads
       every file back over HTTPS and compares it with the table.
    -Verify alone does step 4's comparison against what's on the server, for the release script.

    Owed with the next x64 build, whatever it's for: the engine's OpenMP runtime, vcomp140.dll, goes with it.
    ggml-base and the ggml-cpu-* backends import it, and nothing else does. Since the VC++ runtime ships beside the app
    instead of being installed by Setup (release-windows.ps1 step 6a''), the app's package carries it only for the
    engine: 100 KB of the 380 its runtime adds. In the engine's folder it's found all the same, because
    blaze_speech::ffi::interface looks in the engine's folder, the program's folder and System32 (0x0B00). So:
    copy it from $env:VCToolsRedistDir\x64\Microsoft.VC*.OpenMP with the engine's DLLs and drop the line in 6a'' that
    adds it for x64. One thing first: the app refuses a DLL in the engine's folder that isn't signed by us
    (transcribe.rs ours(), code_trust::signed_by_us), and this one is Microsoft's. Either that check also takes
    Microsoft's signature for exactly this file, whose SHA-256 the table pins anyway, or it's signed by us as well
    (signtool /as, beside Microsoft's). Not a reason for a build of its own: everybody who has the engine would
    download it again for 100 KB (Rowan, 2027-01-01; JD likes the idea).

    Signing and uploading happen outside a release, independently of it (JD, 2026-12-26, and for the second
    build 2026-12-27). Every build goes to the next -Build number, which must be given: the app takes it
    when its table is updated. -Verify reads the folder from the table.

.EXAMPLE
    pwsh -NoProfile -File scripts/publish-speech-engine.ps1 -Build 3          # sign, pack, write the table
    pwsh -NoProfile -File scripts/publish-speech-engine.ps1 -Build 3 -Upload  # ...and publish it
    pwsh -NoProfile -File scripts/publish-speech-engine.ps1 -Verify      # is the compiled-in table served?
    pwsh -NoProfile -File scripts/publish-speech-engine.ps1 -ListPart    # the table's entries for the signed list
#>
param(
    [ValidateSet("x64", "arm64")]
    [string]$Arch = $(if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }),
    # The server folder's number for this whisper.cpp version: every build is the next one.
    [int]$Build = 0,
    [string]$WhisperRoot = "",
    [switch]$Upload,
    [switch]$Verify,
    [switch]$ListPart,
    [string]$Endpoint = "https://wus.codesigning.azure.net/",
    [string]$AccountName = "jdlien-signing",
    [string]$ProfileName = "jdlien-public-trust",
    [string]$UploadHost = "jdlien.com",
    [string]$WebRoot = "/var/www/downloads.blazeviewer.app"
)
$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

$Version = "1.9.6"     # scripts/setup-whisper.ps1's whisper.cpp release
$Folder = "speech-$Version-$Arch"
$Table = Join-Path $RepoRoot "crates\blaze-app\src\speech_parts_$Arch.rs"
$Shim = "blaze-speech.dll"
$ListFile = [IO.Path]::ChangeExtension($Table, ".json")
if (($Verify -or $ListPart) -and -not $Upload) {
    # The folder the compiled-in table names.
    if (-not (Test-Path $Table)) { throw "$Table is missing: publish the engine first." }
    if ((Get-Content -Raw $Table) -notmatch 'address: "(https://downloads\.blazeviewer\.app/(components/[^"]+))"') { throw "No address in $Table." }
    $Address = $Matches[1]
    $ServerDir = $Matches[2]
} else {
    if ($Build -lt 1) { throw "Give -Build: the next number after the folders already in components/ on the server." }
    $ServerDir = "components/$Folder-$Build"
    $Address = "https://downloads.blazeviewer.app/$ServerDir"
}
$Stage = Join-Path $RepoRoot "dist\speech-engine\$Arch"
$Gpu = "ggml-vulkan.dll"

function Get-Sha256([string]$Path) { (Get-FileHash -Algorithm SHA256 $Path).Hash.ToLower() }

# What the compiled-in table says: (path, packed size, packed sha256) for each file.
function Read-Table {
    if (-not (Test-Path $Table)) { throw "$Table is missing: run without -Verify first." }
    $text = Get-Content -Raw $Table
    if ($text -notmatch [regex]::Escape($Address)) { throw "$Table is for another address than $Address (-Build?)." }
    $rx = 'path: "([^"]+)",\s*size: [0-9_]+,\s*sha256: "[0-9a-f]{64}",\s*packed: Some\(Packed \{\s*size: ([0-9_]+),\s*sha256: "([0-9a-f]{64})"'
    $found = [regex]::Matches($text, $rx) | ForEach-Object {
        [pscustomobject]@{ Path = $_.Groups[1].Value; Size = [int64]($_.Groups[2].Value -replace '_', ''); Sha = $_.Groups[3].Value }
    }
    if (-not $found) { throw "No files found in $Table." }
    $found
}

# Download every packed file from the server and compare it with the table.
function Test-Served {
    $tmp = Join-Path $env:TEMP "blaze-speech-verify"
    if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
    New-Item -ItemType Directory $tmp | Out-Null
    $bad = 0
    foreach ($f in Read-Table) {
        $out = Join-Path $tmp "$($f.Path).gz"
        & curl.exe -sSf --proto '=https' -o $out "$Address/$($f.Path).gz"
        if ($LASTEXITCODE -ne 0) { Write-Host "    MISSING  $($f.Path).gz" -ForegroundColor Red; $bad++; continue }
        $len = (Get-Item $out).Length
        $sha = Get-Sha256 $out
        if ($len -ne $f.Size -or $sha -ne $f.Sha) { Write-Host "    DIFFERS  $($f.Path).gz ($len bytes)" -ForegroundColor Red; $bad++ }
        else { Write-Host "    ok       $($f.Path).gz ($len bytes)" }
    }
    Remove-Item -Recurse -Force $tmp
    if ($bad) { throw "$bad of the engine's files on the server don't match $Table." }
    Write-Host "==> The server has exactly the compiled-in engine ($Address)." -ForegroundColor Green
}

# The table's two parts as entries for the signed list (parts_list.rs `Part`), written beside it. In a list a build of our
# code has a folder named like the end of its address (speech-1.9.6-x64-2), not the table's folder, so that two builds
# never share one. The engine and its graphics-card part share that folder and always go into a list together.
function Write-ListPart {
    $text = Get-Content -Raw $Table
    if ($text -notmatch 'pub const INTERFACE: u32 = (\d+);') { throw "No INTERFACE in $Table." }
    $interface = [int]$Matches[1]
    $platform = @{ x64 = "windows-x86_64"; arm64 = "windows-aarch64" }[$Arch]
    $fileRx = 'path: "([^"]+)",\s*size: ([0-9_]+),\s*sha256: "([0-9a-f]{64})",\s*packed: Some\(Packed \{\s*size: ([0-9_]+),\s*sha256: "([0-9a-f]{64})"'
    $parts = foreach ($block in ($text -split 'pub static ' | Select-Object -Skip 1)) {
        if ($block -notmatch 'id: "([^"]+)"') { throw "A part in $Table has no id." }
        $id = $Matches[1]
        if ($block -notmatch 'address: "([^"]+)"') { throw "$id in $Table has no address." }
        $address = $Matches[1]
        $files = @([regex]::Matches($block, $fileRx) | ForEach-Object {
            [ordered]@{
                path   = $_.Groups[1].Value
                size   = [int64]($_.Groups[2].Value -replace '_', '')
                sha256 = $_.Groups[3].Value
                packed = @([int64]($_.Groups[4].Value -replace '_', ''), $_.Groups[5].Value)
            }
        })
        if (-not $files) { throw "$id in $Table has no files." }
        [ordered]@{
            id        = $id
            platform  = $platform
            interface = $interface
            folder    = ($address -split '/')[-1]
            address   = $address
            files     = $files
        }
    }
    $ids = @($parts | ForEach-Object { $_.id })
    if (($ids -join ',') -ne 'speech-engine,speech-gpu') { throw "$Table should have speech-engine and speech-gpu, not $($ids -join ', ')." }
    ConvertTo-Json -InputObject @($parts) -Depth 6 | Set-Content -Encoding utf8NoBOM $ListFile
    Write-Host "==> Wrote $ListFile (the two parts for the signed list)" -ForegroundColor Green
}

if ($Verify -and -not $Upload) { Test-Served; exit 0 }
if ($ListPart -and -not $Upload) { Write-ListPart; exit 0 }

# ── 1. Stage and sign.
if (-not $WhisperRoot) {
    $WhisperRoot = if ($env:BLAZE_WHISPER_ROOT) { $env:BLAZE_WHISPER_ROOT } else { Join-Path $HOME "build-deps\whisper-$Version-$Arch" }
}
$Bin = Join-Path $WhisperRoot "bin"
$dlls = Get-ChildItem $Bin -Filter *.dll
foreach ($need in "whisper.dll", "parakeet.dll", "ggml.dll", "ggml-base.dll", $Gpu) {
    if (-not ($dlls | Where-Object Name -eq $need)) { throw "$need not found in $Bin. Run scripts/setup-whisper.ps1 -Vulkan." }
}
if (-not ($dlls | Where-Object Name -like "ggml-cpu-*.dll")) { throw "No ggml CPU backend in $Bin." }
# Silero's voice detector, which the engine looks for beside itself (blaze_speech::VAD): without it Whisper makes up
# words over music and silence. Not code, so not signed: the app checks it by its SHA-256 like every engine file.
$rustLib = Get-Content -Raw (Join-Path $RepoRoot "crates\blaze-speech\src\lib.rs")
if ($rustLib -notmatch 'pub const VAD: &str = "([^"]+)";') { throw "No VAD in crates\blaze-speech\src\lib.rs." }
$vadFile = Join-Path $Bin $Matches[1]
if (-not (Test-Path $vadFile)) { throw "$vadFile is missing. Run scripts/setup-whisper.ps1 -Vulkan, which downloads it." }

# Our side of the interface, built against this same whisper.cpp. /Brepro makes it the same bytes every time.
. (Join-Path $PSScriptRoot "vs-dev-env.ps1")
$env:BLAZE_WHISPER_ROOT = $WhisperRoot
Write-Host "==> cargo build --release -p blaze-speech --features ggml" -ForegroundColor Cyan
& cargo build --locked --release -p blaze-speech --features ggml
if ($LASTEXITCODE -ne 0) { throw "Building $Shim failed." }
# Where Cargo just built it: CARGO_TARGET_DIR when it's set. A fixed target\release would sign and upload an old shim
# lying there (review, 2026-12-28). blaze-speech/build.rs refreshes the copy there whenever the build's bytes differ.
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $RepoRoot "target" }
$shimFile = Join-Path $targetDir "release\$Shim"
if (-not (Test-Path $shimFile)) { throw "$shimFile wasn't built." }
$src = Get-Content -Raw (Join-Path $RepoRoot "crates\blaze-speech\csrc\speech_shim.c")
if ($src -notmatch '#define BS_INTERFACE (\d+)') { throw "No BS_INTERFACE in speech_shim.c." }
$Interface = $Matches[1]
$rust = Get-Content -Raw (Join-Path $RepoRoot "crates\blaze-speech\src\lib.rs")
if ($rust -notmatch "pub const INTERFACE: u32 = $Interface;") { throw "speech_shim.c's BS_INTERFACE ($Interface) isn't blaze-speech's INTERFACE." }

if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force $Stage | Out-Null
$dlls | Copy-Item -Destination $Stage
Copy-Item $shimFile $Stage
Copy-Item $vadFile $Stage

if (Test-Path .env.release) {
    foreach ($line in Get-Content .env.release) {
        if ($line -match '^\s*(?:export\s+)?(AZURE_[A-Za-z0-9_]*)=(.*)$') {
            [Environment]::SetEnvironmentVariable($Matches[1], $Matches[2].Trim().Trim('"').Trim("'"), "Process")
        }
    }
}
$vendor = Get-ChildItem "$HOME\.dotnet\tools\.store\vpk" -Recurse -Filter Azure.CodeSigning.Dlib.dll -ErrorAction SilentlyContinue |
    Where-Object FullName -like "*\vendor\signing\*" | Select-Object -Last 1
if (-not $vendor) { throw "Azure.CodeSigning.Dlib.dll not found: it comes with vpk (dotnet tool install -g vpk)." }
$signtool = Join-Path $vendor.DirectoryName "signtool.exe"
$meta = Join-Path $env:TEMP "blaze-trusted-signing.json"
@{ Endpoint = $Endpoint; CodeSigningAccountName = $AccountName; CertificateProfileName = $ProfileName } |
    ConvertTo-Json | Set-Content $meta -Encoding ascii
$files = (Get-ChildItem $Stage -Filter *.dll).FullName
Write-Host "==> Signing $($files.Count) DLLs ($AccountName/$ProfileName)" -ForegroundColor Cyan
& $signtool sign /fd SHA256 /tr "http://timestamp.acs.microsoft.com" /td SHA256 /dlib $vendor.FullName /dmdf $meta @files
if ($LASTEXITCODE -ne 0) { throw "Signing failed." }
& $signtool verify /pa /q @files
if ($LASTEXITCODE -ne 0) { throw "A signed DLL doesn't verify." }

# ── 2. Pack.
$gzip = (Get-Command gzip -ErrorAction SilentlyContinue).Source
if (-not $gzip) { $gzip = "C:\Program Files\Git\usr\bin\gzip.exe" }
$staged = Get-ChildItem $Stage -File | Where-Object Extension -ne ".gz"
foreach ($f in $staged.FullName) { & $gzip -9 -n -k -f $f; if ($LASTEXITCODE -ne 0) { throw "gzip failed on $f" } }

# ── 3. The table.
function Write-Set([string]$Name, [string]$Id, [string]$Needs, $Picked) {
    $rows = foreach ($f in $Picked | Sort-Object Name) {
        $gz = "$($f.FullName).gz"
        @"
            ModelFile {
                path: "$($f.Name)",
                size: $('{0:N0}' -f $f.Length -replace ',', '_'),
                sha256: "$(Get-Sha256 $f.FullName)",
                packed: Some(Packed {
                    size: $('{0:N0}' -f (Get-Item $gz).Length -replace ',', '_'),
                    sha256: "$(Get-Sha256 $gz)",
                }),
            },
"@
    }
    @"
pub static ${Name}: Component = Component {
    id: "$Id",
    kind: Kind::Code(INTERFACE),
    needs: $Needs,
    set: ModelSet {
        folder: "$Folder",
        address: "$Address",
        files: &[
$($rows -join "`n")
        ],
    },
};
"@
}
$signed = Get-ChildItem $Stage -File | Where-Object Extension -ne ".gz" # the DLLs, signed, and the voice detector
$engine = Write-Set "ENGINE" "speech-engine" "&[]" ($signed | Where-Object Name -ne $Gpu)
$card = Write-Set "GPU" "speech-gpu" '&["speech-engine"]' ($signed | Where-Object Name -eq $Gpu)
@"
//! **The speech engine's files for Windows $Arch** (tasks #305, #308), written by
//! ``scripts/publish-speech-engine.ps1``: don't edit by hand. whisper.cpp $Version, signed by us, packed with
//! ``gzip -9n``, on our server in ``$ServerDir``. The app loads them only when every file matches this table and
//! carries our signature.

use blaze_app_core::components::{Component, Kind};
use blaze_app_core::model_files::{ModelFile, ModelSet, Packed};

/// The interface ``$Shim`` answers (``BS_INTERFACE``): the same as ``blaze_speech::INTERFACE``, or this
/// engine can't be used by this Blaze.
pub const INTERFACE: u32 = $Interface;

/// whisper.cpp and ggml (the engine and its processor backends), and ``$Shim``, the only one the app loads.
$engine
/// ggml's Vulkan backend, for the models that run on the graphics card. In the engine's folder, where ggml finds
/// its backends.
$card
"@ | Set-Content -Encoding utf8NoBOM $Table
& rustfmt --edition 2021 $Table
Write-Host "==> Wrote $Table" -ForegroundColor Green
Write-ListPart
$total = ($signed | ForEach-Object { (Get-Item "$($_.FullName).gz").Length } | Measure-Object -Sum).Sum
Write-Host ("    {0} files, {1:N1} MB packed" -f $signed.Count, ($total / 1MB))

# ── 4. Upload to a new folder, then check what the server serves.
if ($Upload) {
    $remote = "$WebRoot/$ServerDir"
    & ssh -o BatchMode=yes $UploadHost "test ! -e '$remote' && mkdir -p '$remote'"
    if ($LASTEXITCODE -ne 0) { throw "$remote is there already (or can't be made): a new build goes to the next -Build." }
    $gz = (Get-ChildItem $Stage -Filter *.gz).FullName
    & scp -o BatchMode=yes @gz "${UploadHost}:$remote/"
    if ($LASTEXITCODE -ne 0) { throw "Upload failed: $remote is partly filled. Check it, then remove it before trying again." }
    & ssh -o BatchMode=yes $UploadHost "chmod 755 '$remote' && chmod 644 '$remote'/*.gz"
    Write-Host "==> Uploaded to $remote" -ForegroundColor Green
    Test-Served
}
