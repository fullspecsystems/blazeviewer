# Helpers for the pinned vcpkg ports (task #227), dot-sourced by setup-libheif.ps1 and
# release-windows.ps1. The pins themselves live in decode-libs-windows.psd1.

# The version vcpkg recorded for an installed package, or $null when it is not installed.
# Reads installed\vcpkg\status, the file `vcpkg list` reads; a package's own paragraph has no
# Feature line (feature paragraphs repeat the package name).
function Get-VcpkgInstalledVersion([string]$VcpkgRoot, [string]$Package, [string]$Triplet) {
    $status = Join-Path $VcpkgRoot "installed\vcpkg\status"
    if (-not (Test-Path $status)) { return $null }
    $found = $null
    foreach ($para in ((Get-Content $status -Raw) -split "(\r?\n){2,}")) {
        if ($para -notmatch "(?m)^Package: $([regex]::Escape($Package))\s*$") { continue }
        if ($para -notmatch "(?m)^Architecture: $([regex]::Escape($Triplet))\s*$") { continue }
        if ($para -match "(?m)^Feature:") { continue }
        if ($para -notmatch "(?m)^Status: install ok installed\s*$") { continue }
        if ($para -match "(?m)^Version: (\S+)") { $found = $Matches[1] }
    }
    return $found
}

# Point one vcpkg port at a pinned version and source hash, in place. The port downloads
# `REF "v${VERSION}"` (or `"${VERSION}"`), so the version in vcpkg.json picks the tag and the
# SHA512 vouches for the archive. Returns $true when it changed a file.
function Set-VcpkgPortPin([string]$VcpkgRoot, [string]$Port, [hashtable]$Pin) {
    $manifest = Join-Path $VcpkgRoot "ports\$Port\vcpkg.json"
    $portfile = Join-Path $VcpkgRoot "ports\$Port\portfile.cmake"
    foreach ($f in $manifest, $portfile) { if (-not (Test-Path $f)) { throw "$Port port file not found at $f" } }
    $changed = $false

    $json = Get-Content $manifest -Raw
    $ver = [regex]::Match($json, '(?m)^\s*"version":\s*"([^"]+)"')
    if (-not $ver.Success) { throw "Could not find the top-level `"version`" in $manifest; upstream layout changed." }
    if ($ver.Groups[1].Value -ne $Pin.Version) {
        $json = $json.Remove($ver.Groups[1].Index, $ver.Groups[1].Length).Insert($ver.Groups[1].Index, $Pin.Version)
        Set-Content -Path $manifest -Value $json -NoNewline
        Write-Host "Pinned $Port port version: $($ver.Groups[1].Value) -> $($Pin.Version)" -ForegroundColor Green
        $changed = $true
    }

    $cmake = Get-Content $portfile -Raw
    $sha = [regex]::Match($cmake, 'REF "v?\$\{VERSION\}"\s+SHA512 ([0-9a-f]{128})')
    if (-not $sha.Success) { throw "Could not find the 'REF `"`${VERSION}`" / SHA512' anchor in $portfile; upstream layout changed." }
    if ($sha.Groups[1].Value -ne $Pin.Sha512) {
        $cmake = $cmake.Remove($sha.Groups[1].Index, 128).Insert($sha.Groups[1].Index, $Pin.Sha512)
        Set-Content -Path $portfile -Value $cmake -NoNewline
        Write-Host "Pinned $Port source SHA512 for $($Pin.Version)" -ForegroundColor Green
        $changed = $true
    }
    return $changed
}

# Every pinned decode library that is installed for $Triplet at another version, as
# "name installed (pins X)" strings. Empty when all match. A library that is not installed at
# all is reported too, since a release needs all three.
function Get-DecodeLibPinMismatches([string]$VcpkgRoot, [string]$Triplet, [hashtable]$Pins) {
    foreach ($name in $Pins.Keys | Sort-Object) {
        $got = Get-VcpkgInstalledVersion $VcpkgRoot $name $Triplet
        if ($got -ne $Pins[$name].Version) {
            "$name $(if ($got) { $got } else { 'missing' }) (pins $($Pins[$name].Version))"
        }
    }
}
