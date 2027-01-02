# Checks the Linux half of the code on a Windows PC: types, unused code and clippy, tests included, without a container. The other way round is check-windows-types.sh.
#
# Linux needs GTK and other libraries, and some crates bring C code. A check links nothing, so stand-ins do for pkg-config and the compiler. Films
# (ffvideo, livephoto) and the other codecs aren't covered: they need the real libraries. Only blaze-app is clean without them: in blaze-app-core,
# what only they use counts as unused. It doesn't replace scripts/check-linux.sh, which also runs the tests.
#
#   pwsh -NoProfile -File scripts/check-linux-types.ps1 [crates, otherwise blaze-app]
param([string[]]$Crates = @('blaze-app'))
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
$triple = 'x86_64-unknown-linux-gnu'
if ((rustup target list --installed) -notcontains $triple) { throw "Missing: rustup target add $triple" }

# A folder of its own, as the stand-ins would spoil a normal build.
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'target\linux-types'
$tools = Join-Path $env:CARGO_TARGET_DIR 'stand-ins'
$null = New-Item -ItemType Directory -Force $tools
Set-Content "$tools\standin.rs" @'
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    if args[0].contains("pkg-config") {
        if has("--version") {
            println!("0.29.2");
        } else if has("--modversion") {
            println!("99.0.0");
        } else if args.iter().any(|a| a.starts_with("--variable")) {
            println!("/usr");
        }
        return;
    }
    if has("--version") || has("-E") {
        println!("gcc 13.0.0");
        return;
    }
    // An empty library, wherever the compiler or ar is told to write one.
    let out = args.iter().position(|a| a == "-o").and_then(|i| args.get(i + 1));
    if let Some(out) = out.or_else(|| args.iter().find(|a| a.ends_with(".a"))) {
        std::fs::write(out, b"!<arch>\n").unwrap();
    }
}
'@
rustc -O "$tools\standin.rs" -o "$tools\cc.exe"
if ($LASTEXITCODE) { throw 'The stand-ins did not build.' }
Copy-Item "$tools\cc.exe" "$tools\ar.exe"
Copy-Item "$tools\cc.exe" "$tools\pkg-config.exe"
$env:CC_x86_64_unknown_linux_gnu = $env:CXX_x86_64_unknown_linux_gnu = "$tools\cc.exe"
$env:AR_x86_64_unknown_linux_gnu = "$tools\ar.exe"
$env:PKG_CONFIG = "$tools\pkg-config.exe"
$env:PKG_CONFIG_ALLOW_CROSS = '1'

foreach ($crate in $Crates) {
    "== $crate for Linux"
    cargo clippy --locked --no-deps -p $crate --all-targets --target $triple -- -D warnings
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
}
'Linux types: fine'
