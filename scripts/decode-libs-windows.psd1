# The HEIC and AV1 decode libraries Windows builds against (task #227). One place, read by:
#   setup-libheif.ps1   patches each pinned vcpkg port to this version and source hash, then
#                       rebuilds any installed copy that differs (native-pins.ps1).
#   release-windows.ps1 refuses to package any other installed version, so a box that pulled
#                       a new pin but never re-ran setup cannot ship the old one.
#
# Why not move -VcpkgRef: the same reason as ffmpeg-windows.psd1. Upstream vcpkg would also
# move FFmpeg to 9.0 (a soname major); these three are patched in place instead.
#
# 2026-12-21: libheif 1.23.0 -> 1.23.7, libde265 1.1.1 -> 1.1.3, dav1d 1.5.3 -> 1.5.5, for
# security fixes reachable from a crafted photo (libheif 1.23.2 to 1.23.7, including two rated
# critical; libde265 1.1.2's use-after-free in threaded decoding; dav1d 1.5.5's out-of-bounds
# read on AVX-512). libheif and libde265 describe each of these releases as ABI- and
# API-compatible.
#
# 2027-01-01: dav1d 1.5.5 gets one fix from 1.6.0 (scripts/patches/blaze-dav1d-emu-edge.patch), a write past
# its memory on x86 that a crafted file can cause. 1.6.0 itself rebuilt the threading and was ten days old.
# A pin with a Patch has a PortVersion, which vcpkg records, so that an unpatched copy is told apart.
#
# Re-pin checklist (all three were done for these versions on 2026-12-21):
#   1. The tag exists where vcpkg downloads it (GitHub). dav1d's home is VideoLAN's GitLab, so
#      the GitHub mirror's tag must name the same commit:
#        git ls-remote https://github.com/videolan/dav1d       refs/tags/X.Y.Z
#        git ls-remote https://code.videolan.org/videolan/dav1d.git refs/tags/X.Y.Z
#   2. Sha512 is the hash of the archive vcpkg fetches:
#        libheif   https://github.com/strukturag/libheif/archive/vX.Y.Z.tar.gz
#        libde265  https://github.com/strukturag/libde265/archive/vX.Y.Z.tar.gz
#        dav1d     https://github.com/videolan/dav1d/archive/X.Y.Z.tar.gz
#      (Sanity check: the old libheif v1.23.0 archive still hashes to the port's own SHA512.)
#   3. Every patch in ports\libheif and ports\libde265 still applies (git apply --check).
@{
    libheif  = @{
        Version = '1.23.7'
        Sha512  = 'e3b59c0ab6da9a86273d3f6de693d5d1fc955c84d97ca5514c58c62b6ff8ece44e81e215a126d6dbb4248b1e344f60251443c520058033fd71a7282263492180'
    }
    libde265 = @{
        Version = '1.1.3'
        Sha512  = '58eabdac466c0b59e0bc82e4d2b6d4fc9cbf6ee0af9562e36d63c0601c92c2fe21bd3dfca2a119934ee4a9dcc73e7207f6ea25dba78382752e901374896c4471'
    }
    dav1d    = @{
        Version = '1.5.5'
        Sha512  = '1bd117c17b6cb0a40278d87c068e76bffef80baa196662b08711b9fa4b10b8ac37fecb2ba00c77cfac9c3d1d94eb3e942663f7bf0fa3e4168723e4d08d937152'
        Patch   = 'blaze-dav1d-emu-edge.patch'
        PortVersion = '1'
    }
}
