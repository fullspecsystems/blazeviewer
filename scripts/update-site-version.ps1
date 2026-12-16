# Use the same post-upload hook on both Windows build machines and the Mac.
# A published build stays live even if this host cannot deploy the site.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Version,
    [switch]$NoPush,
    [switch]$DryRun
)
$ErrorActionPreference = "Stop"
Push-Location $PSScriptRoot
try {
    # Use Git for Windows' Bash, since bash.exe on PATH can launch WSL.
    $bash = if ($IsWindows) {
        Join-Path (git --exec-path) "../../../bin/bash.exe"
    } else { "bash" }
    $options = @("--version", $Version)
    if ($NoPush) { $options += "--no-push" }
    if ($DryRun) { $options += "--dry-run" }
    & $bash ./update-site-version.sh @options
    if ($LASTEXITCODE -ne 0) { throw "Site sync exited $LASTEXITCODE" }
} catch {
    Write-Warning "Download page sync failed. Run scripts/update-site-version.sh --version $Version from the release checkout. $_"
} finally {
    Pop-Location
}
