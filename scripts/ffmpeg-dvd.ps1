# A rebuild can leave the other architecture on the same FFmpeg version
# without DVD support. Inspect each shipped DLL's embedded configure flags.
# Does not load or execute the DLL, even when checking another architecture.
function Test-BlazeDvdCodecs([string]$Bin) {
    $required = @{
        avcodec = @('--enable-decoder=mpeg1video,mpeg2video,', '--enable-parser=dvdsub,')
        avfilter = @('--enable-filter=bwdif,scale')
        avformat = @('--enable-demuxer=mpegps,mpegvideo,')
    }
    foreach ($name in $required.Keys) {
        $dlls = @(Get-ChildItem "$Bin\$name-*.dll" -ErrorAction SilentlyContinue)
        if ($dlls.Count -ne 1) { return $false }
        $config = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($dlls[0].FullName)).Replace("'", "")
        foreach ($flag in $required[$name]) {
            if (-not $config.Contains($flag)) { return $false }
        }
    }
    return $true
}
