# Run at the repo root in a Visual Studio developer shell (or run scripts/vs-dev-env.ps1 first).
$ErrorActionPreference = 'Stop'
$out = 'target\hdr-check'
New-Item -ItemType Directory -Force $out | Out-Null
rustc --edition=2021 -D warnings --test scripts\hdr\check.rs -o "$out\selftest.exe"
if ($LASTEXITCODE) { exit $LASTEXITCODE }
& "$out\selftest.exe"
if ($LASTEXITCODE) { exit $LASTEXITCODE }
rustc --edition=2021 -D warnings -O scripts\hdr\check.rs -o "$out\check.exe"
if ($LASTEXITCODE) { exit $LASTEXITCODE }
cl /nologo /std:c++20 /EHsc /O2 scripts\hdr\capture.cpp "/Fo:$out\capture.obj" "/Fe:$out\capture.exe" /link d3d11.lib dxgi.lib windowsapp.lib user32.lib
if ($LASTEXITCODE) { exit $LASTEXITCODE }
if ($args[0] -ne '--self-test') {
    & "$out\check.exe" @args
    exit $LASTEXITCODE
}
