<#
.SYNOPSIS
  Builds whisper.cpp 1.9.6 (Whisper and Parakeet, MIT) for the `speech` feature (task #305).

.DESCRIPTION
  Idempotent. It:
    1. Clones github.com/ggml-org/whisper.cpp into -Source (default ~/build-deps/whisper.cpp) at
       the pinned commit, and refuses a tree at any other commit.
    2. Builds it with CMake and Ninja as shared libraries: whisper.dll, parakeet.dll, ggml.dll and
       ggml-base.dll, with ggml's CPU backend in one DLL per instruction set (ggml-cpu-haswell.dll,
       -skylakex, -icelake and so on), which ggml chooses between when it starts. OpenMP is on, as
       in the official build: its runtime (vcomp140.dll) comes with the VC++ redistributable. No
       examples, tests, server, SDL or curl.
    3. Installs headers, import libraries and DLLs into -Prefix (default
       ~/build-deps/whisper-1.9.6-<arch>), where blaze-speech/build.rs looks (or set
       BLAZE_WHISPER_ROOT).

  -Vulkan adds ggml-vulkan.dll (any GPU vendor); it needs the Vulkan SDK when building, and only
  the graphics driver when running.

  Prerequisites: a VS 2022 Developer environment (scripts/vs-dev-env.ps1 is entered if needed),
  CMake, Ninja and git.

.EXAMPLE
  pwsh scripts/setup-whisper.ps1
  # then:  cargo build -p blaze-app --release --features libheif,dav1d,ffprobe,speech
#>
[CmdletBinding()]
param(
    [string]$Source = (Join-Path $HOME "build-deps\whisper.cpp"),
    [string]$Prefix,
    [switch]$Vulkan
)
$ErrorActionPreference = "Stop"

$Version = "1.9.6"
# The commit tag v1.9.6 points to (the tag itself is an annotated tag object).
$Commit = "96ec4d9823e9d0211944172da35f9f29134af990"
$arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }
if (-not $Prefix) { $Prefix = Join-Path $HOME "build-deps\whisper-$Version-$arch" }

if (-not (Test-Path (Join-Path $Source ".git"))) {
    New-Item -ItemType Directory -Force (Split-Path $Source) | Out-Null
    git clone --quiet --depth 1 --branch "v$Version" https://github.com/ggml-org/whisper.cpp $Source
    if ($LASTEXITCODE -ne 0) { throw "git clone failed" }
}
$head = (git -C $Source rev-parse HEAD).Trim()
if ($head -ne $Commit) {
    throw "$Source is at $head, not whisper.cpp v$Version ($Commit). Check it out, or pass another -Source."
}

if (-not $env:INCLUDE) { & "$PSScriptRoot\vs-dev-env.ps1" | Out-Null }

$build = Join-Path (Split-Path $Source) ("whisper-build-$arch" + $(if ($Vulkan) { "-vulkan" } else { "" }))
$cmakeArgs = @(
    "-S", $Source, "-B", $build, "-G", "Ninja",
    "-DCMAKE_BUILD_TYPE=Release",
    "-DBUILD_SHARED_LIBS=ON",
    "-DGGML_NATIVE=OFF",
    "-DGGML_BACKEND_DL=ON",
    "-DGGML_CPU_ALL_VARIANTS=ON",
    "-DGGML_OPENMP=ON",
    "-DWHISPER_BUILD_EXAMPLES=OFF",
    "-DWHISPER_BUILD_TESTS=OFF",
    "-DWHISPER_BUILD_SERVER=OFF",
    "-DWHISPER_SDL2=OFF",
    "-DWHISPER_CURL=OFF",
    "-DCMAKE_INSTALL_PREFIX=$Prefix"
)
if ($Vulkan) {
    if (-not $env:VULKAN_SDK) { throw "-Vulkan needs the Vulkan SDK (VULKAN_SDK isn't set)." }
    $cmakeArgs += "-DGGML_VULKAN=ON"
}
cmake @cmakeArgs
if ($LASTEXITCODE -ne 0) { throw "cmake configure failed" }
cmake --build $build --parallel
if ($LASTEXITCODE -ne 0) { throw "cmake build failed" }
cmake --install $build
if ($LASTEXITCODE -ne 0) { throw "cmake install failed" }

foreach ($f in "include\whisper.h", "include\parakeet.h", "lib\whisper.lib", "lib\parakeet.lib", "bin\whisper.dll", "bin\ggml-cpu-x64.dll") {
    if (-not (Test-Path (Join-Path $Prefix $f))) { throw "$f is missing from $Prefix" }
}
Write-Host "==> whisper.cpp $Version installed in $Prefix" -ForegroundColor Green
