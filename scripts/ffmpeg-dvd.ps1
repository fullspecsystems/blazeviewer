# A rebuild can leave the other architecture on the same FFmpeg version
# without DVD or Dolby Vision support. Inspect each shipped DLL's embedded
# configure flags. Dolby Vision playback needs the HEVC decoder and its
# D3D11VA hardware path (the app falls back to Media Foundation without them).
# Does not load or execute the DLL, even when checking another architecture.
function Test-BlazeDvdCodecs([string]$Bin) {
    # Also the audio files' tier B (task #179), so CI and the release script rebuild a tree that
    # predates it instead of shipping one that refuses those formats.
    # And the old films, Flash and RealMedia (tasks #456 and #458).
    $required = @{
        avcodec = @('--enable-decoder=mpeg1video,mpeg2video,hevc,', '--enable-parser=dvdsub,',
            '--enable-hwaccel=hevc_d3d11va,', '--enable-decoder=ape,wavpack,tta,',
            '--enable-decoder=flv,vp6,')
        avfilter = @('--enable-filter=bwdif,scale')
        avformat = @('--enable-demuxer=mpegps,mpegvideo,', '--enable-demuxer=aiff,ape,wv,', '--enable-demuxer=flv,rm')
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
