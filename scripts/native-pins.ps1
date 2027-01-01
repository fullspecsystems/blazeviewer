# Helpers for the pinned vcpkg ports (task #227), dot-sourced by setup-libheif.ps1 and
# release-windows.ps1. The pins themselves live in decode-libs-windows.psd1.

# The version vcpkg recorded for an installed package, or $null when it is not installed.
# Reads installed\vcpkg\status, the file `vcpkg list` reads; a package's own paragraph has no
# Feature line (feature paragraphs repeat the package name).
# With -PortVersion it's that instead, "0" where vcpkg records none.
function Get-VcpkgInstalledVersion([string]$VcpkgRoot, [string]$Package, [string]$Triplet, [switch]$PortVersion) {
    $status = Join-Path $VcpkgRoot "installed\vcpkg\status"
    if (-not (Test-Path $status)) { return $null }
    $found = $null
    foreach ($para in ((Get-Content $status -Raw) -split "(\r?\n){2,}")) {
        if ($para -notmatch "(?m)^Package: $([regex]::Escape($Package))\s*$") { continue }
        if ($para -notmatch "(?m)^Architecture: $([regex]::Escape($Triplet))\s*$") { continue }
        if ($para -match "(?m)^Feature:") { continue }
        if ($para -notmatch "(?m)^Status: install ok installed\s*$") { continue }
        if ($PortVersion) { $found = if ($para -match "(?m)^Port-Version: (\S+)") { $Matches[1] } else { '0' } }
        elseif ($para -match "(?m)^Version: (\S+)") { $found = $Matches[1] }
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
    if (Set-VcpkgPortPatch $manifest $portfile $Pin) {
        Write-Host "Pinned $Port patch: $(if ($Pin.Patch) { $Pin.Patch } else { 'none' })" -ForegroundColor Green
        $changed = $true
    }
    return $changed
}

# Our own patch for a port (scripts\patches\blaze-*.patch), and the port-version that tells a patched copy apart. A pin
# without a Patch takes out the one of an earlier pin. Returns $true when it changed a file.
function Set-VcpkgPortPatch([string]$Manifest, [string]$Portfile, [hashtable]$Pin) {
    $ours = '(?m)^    PATCHES blaze-\S+\.patch\r?\n'
    $cmake = Get-Content $Portfile -Raw
    $json = Get-Content $Manifest -Raw
    $newCmake = $cmake -replace $ours, ''
    $newJson = $json
    if ($newCmake -ne $cmake) { $newJson = $json -replace '(?m)^\s*"port-version": \d+,\r?\n', '' }
    if ($Pin.Patch) {
        Copy-Item "$PSScriptRoot\patches\$($Pin.Patch)" (Split-Path $Portfile) -Force
        $newCmake = $newCmake -replace '(?m)^(    SHA512 [0-9a-f]{128})(\r?\n)', "`$1`$2    PATCHES $($Pin.Patch)`$2"
        $newJson = $newJson -replace '(?m)^(\s*"version": "[^"]+",)(\r?\n)', "`$1`$2  `"port-version`": $($Pin.PortVersion),`$2"
        if ($newCmake -notmatch $ours) { throw "Could not add $($Pin.Patch) to $Portfile; upstream layout changed." }
        if ($newJson -notmatch '"port-version"') { throw "Could not add a port-version to $Manifest; upstream layout changed." }
    }
    if ($newCmake -ne $cmake) { Set-Content -Path $Portfile -Value $newCmake -NoNewline }
    if ($newJson -ne $json) { Set-Content -Path $Manifest -Value $newJson -NoNewline }
    return ($newCmake -ne $cmake) -or ($newJson -ne $json)
}

# Whether the installed copy of a library is the pinned one, its patch included.
function Test-VcpkgPin([string]$VcpkgRoot, [string]$Package, [string]$Triplet, [hashtable]$Pin) {
    if ((Get-VcpkgInstalledVersion $VcpkgRoot $Package $Triplet) -ne $Pin.Version) { return $false }
    if (-not $Pin.PortVersion) { return $true }
    return (Get-VcpkgInstalledVersion $VcpkgRoot $Package $Triplet -PortVersion) -eq $Pin.PortVersion
}

# Every pinned decode library that is installed for $Triplet at another version, as
# "name installed (pins X)" strings. Empty when all match. A library that is not installed at
# all is reported too, since a release needs all three.
function Get-DecodeLibPinMismatches([string]$VcpkgRoot, [string]$Triplet, [hashtable]$Pins) {
    foreach ($name in $Pins.Keys | Sort-Object) {
        $got = Get-VcpkgInstalledVersion $VcpkgRoot $name $Triplet
        if (-not (Test-VcpkgPin $VcpkgRoot $name $Triplet $Pins[$name])) {
            $patch = if ($Pins[$name].Patch) { " with $($Pins[$name].Patch)" }
            "$name $(if ($got) { $got } else { 'missing' }) (pins $($Pins[$name].Version)$patch)"
        }
    }
}
