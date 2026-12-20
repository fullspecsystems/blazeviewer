# Read the Appx registrations of the identity running the tests. An extension
# installed for a desktop user need not be visible to a service account.
# Use the runner's usual pwsh and the Windows Appx module. No installation or
# licence changes here. The actual WIC/MF decode tests remain authoritative.
$session = (Get-Process -Id $PID).SessionId
Write-Host "Windows codec inventory for $env:USERNAME (session $session)"
try {
    $packages = Get-AppxPackage -ErrorAction Stop
    foreach ($codec in 'HEVCVideo', 'AV1Video', 'HEIFImage', 'MPEG2Video') {
        $matchesForCodec = @($packages | Where-Object Name -Like "Microsoft.${codec}Extension*")
        if (!$matchesForCodec.Count) {
            Write-Host "::warning::No Microsoft.${codec}Extension registration for the runner. Check this account if WIC or Media Foundation tests fail."
        }
        foreach ($package in $matchesForCodec) {
            Write-Host "$($package.Name) $($package.Version) ($($package.Status))"
        }
    }
} catch {
    Write-Host "::warning::Could not query the runner's Appx registrations. Check the Windows codec tests."
    Write-Host $_.Exception.Message
}
