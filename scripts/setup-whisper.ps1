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
    4. Downloads Silero's voice detector (ggml-silero-v6.2.0.bin, 885 KB, MIT) into its bin, checked
       against a pinned SHA-256. The engine uses it so Whisper makes nothing up over music or silence.

  -Vulkan adds ggml-vulkan.dll (any GPU vendor). Building it needs the Vulkan headers, the loader's import
  library and the glslc shader compiler, which this installs from vcpkg into the same tree as the codec
  libraries (vulkan-headers, vulkan-loader, shaderc): no Vulkan SDK, no installer, no admin rights.
  Running it needs only the vulkan-1.dll every graphics driver installs; the app ships no Vulkan loader.

  On ARM64 it builds with Visual Studio's clang (the "C++ Clang tools for Windows" component), because ggml
  refuses Microsoft's compiler there, and without OpenMP, whose clang runtime would be one more DLL (ggml has its
  own threads). whisper-arm64-windows.patch adds the instruction sets for Windows, which ggml only lists for
  Linux, Android and Apple: ggml-cpu-armv8.0_1.dll runs on every ARM64 PC, the others on newer processors.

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
    [switch]$Vulkan,
    # How many files to compile at once; 0 leaves it to Ninja. Use a small number on a machine short of memory.
    [int]$Jobs = 0,
    # The vcpkg tree -Vulkan installs into: the codec libraries' (VCPKG_ROOT, else ~/vcpkg). Never CI's C:\vcpkg-pb.
    [string]$VcpkgRoot = $(if ($env:VCPKG_ROOT) { $env:VCPKG_ROOT } else { Join-Path $HOME "vcpkg" })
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

if ($arch -eq "arm64") {
    # Applied once: a tree that already has it takes the patch in reverse.
    $patch = Join-Path $PSScriptRoot "whisper-arm64-windows.patch"
    git -C $Source apply --ignore-whitespace --reverse --check $patch 2>$null
    if ($LASTEXITCODE -ne 0) {
        git -C $Source apply --ignore-whitespace $patch
        if ($LASTEXITCODE -ne 0) { throw "$patch doesn't apply to $Source" }
    }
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
if ($arch -eq "arm64") {
    $llvm = Join-Path $env:VCINSTALLDIR "Tools\Llvm\ARM64\bin"
    if (-not (Test-Path (Join-Path $llvm "clang++.exe"))) { throw "No clang in ${llvm}: add 'C++ Clang tools for Windows' in the Visual Studio Installer." }
    $cmakeArgs += @(
        "-DGGML_OPENMP=OFF",
        # Named outright, because Visual Studio's CMake may be an x64 program that takes this PC for one.
        "-DCMAKE_SYSTEM_NAME=Windows",
        "-DCMAKE_SYSTEM_PROCESSOR=ARM64",
        "-DCMAKE_C_COMPILER=$((Join-Path $llvm 'clang.exe') -replace '\\', '/')",
        "-DCMAKE_CXX_COMPILER=$((Join-Path $llvm 'clang++.exe') -replace '\\', '/')",
        "-DCMAKE_C_COMPILER_TARGET=arm64-pc-windows-msvc",
        "-DCMAKE_CXX_COMPILER_TARGET=arm64-pc-windows-msvc"
    )
}
if ($Vulkan) {
    $triplet = "$arch-windows"
    & (Join-Path $VcpkgRoot "vcpkg.exe") install vulkan-headers vulkan-loader shaderc --triplet $triplet
    if ($LASTEXITCODE -ne 0) { throw "vcpkg couldn't install the Vulkan pieces" }
    $vk = Join-Path $VcpkgRoot "installed\$triplet"
    $glslc = Join-Path $vk "tools\shaderc\glslc.exe"
    foreach ($f in (Join-Path $vk "include\vulkan\vulkan.h"), (Join-Path $vk "lib\vulkan-1.lib"), $glslc) {
        if (-not (Test-Path $f)) { throw "$f is missing after the vcpkg install" }
    }
    $cmakeArgs += @(
        "-DGGML_VULKAN=ON",
        "-DVulkan_INCLUDE_DIR=$(Join-Path $vk 'include')",
        "-DVulkan_LIBRARY=$(Join-Path $vk 'lib\vulkan-1.lib')",
        "-DVulkan_GLSLC_EXECUTABLE=$glslc",
        # ggml-vulkan also wants SPIRV-Headers' CMake config, which came with shaderc.
        "-DCMAKE_PREFIX_PATH=$vk"
    )
}
cmake @cmakeArgs
if ($LASTEXITCODE -ne 0) { throw "cmake configure failed" }
if ($Jobs -gt 0) { cmake --build $build --parallel $Jobs } else { cmake --build $build --parallel }
if ($LASTEXITCODE -ne 0) { throw "cmake build failed" }
cmake --install $build
if ($LASTEXITCODE -ne 0) { throw "cmake install failed" }

$baseline = if ($arch -eq "arm64") { "bin\ggml-cpu-armv8.0_1.dll" } else { "bin\ggml-cpu-x64.dll" }
foreach ($f in "include\whisper.h", "include\parakeet.h", "lib\whisper.lib", "lib\parakeet.lib", "bin\whisper.dll", $baseline) {
    if (-not (Test-Path (Join-Path $Prefix $f))) { throw "$f is missing from $Prefix" }
}

# Silero's voice detector (MIT, converted by ggml-org), which goes with the engine so Whisper hears only where
# somebody speaks (blaze_speech::VAD). Into bin, where the build copies it beside the app and the publish script
# packs it with the engine. Pinned by its checksum.
$vad = Join-Path $Prefix "bin\ggml-silero-v6.2.0.bin"
$vadSha = "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987"
if (-not (Test-Path $vad) -or (Get-FileHash -Algorithm SHA256 $vad).Hash.ToLower() -ne $vadSha) {
    & curl.exe -sSfL --proto '=https' -o "$vad.part" "https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v6.2.0.bin"
    if ($LASTEXITCODE -ne 0) { throw "Couldn't download the voice detector." }
    if ((Get-FileHash -Algorithm SHA256 "$vad.part").Hash.ToLower() -ne $vadSha) {
        Remove-Item "$vad.part"
        throw "The voice detector downloaded isn't the one pinned ($vadSha)."
    }
    Move-Item -Force "$vad.part" $vad
}
Write-Host "==> whisper.cpp $Version installed in $Prefix" -ForegroundColor Green
