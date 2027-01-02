#!/usr/bin/env bash
#
# Build a self-contained Blaze Viewer **AppImage** for Linux.
#
# Philosophy (matches the AppImage excludelist): bundle the *specialized* libraries a
# desktop won't already have — libheif, FFmpeg and the AV1/HEVC decoders, all built from
# pinned sources by scripts/build-linux-libs.sh — while leaving the ~universal system stack (glibc, GTK, Mesa/GL, X11,
# Wayland) to the host. The result is one executable file the user downloads, marks
# executable, and runs: no `apt install`, no dependency hunt.
#
# Full-feature build: `ffvideo` (movies), `libheif` (HEIC/AVIF stills) and `livephoto` (Live
# Photo motion and animated AVIF/HEIC), all with our FFmpeg. Sound goes through the desktop's own
# PulseAudio client library, which PipeWire answers too. Without it movies play silently.
#
# Usage:  ./scripts/release-linux.sh          (PB_ALLOW_DIRTY=1 to downgrade the clean-tree
#                                              gate to a warning — throwaway builds ONLY; the
#                                              artifact is still stamped -dirty)
# Output: dist/BlazeViewer-<version>-<arch>.AppImage
#
# NOTE: the AppImage is built for the *host* architecture. Run it on an x86_64 box to
# produce the x86_64 artifact (and on aarch64 for the arm64 one); there is no cross-build.
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$(pwd)"

# Gate 1 of 2: refuse a dirty tree (build.rs would stamp the About dialog -dirty), having
# run cargo first so a pending Cargo.lock rewrite surfaces here instead of mid-build.
# PB_ALLOW_DIRTY=1 is the dev escape hatch — this script takes no flags.
# shellcheck source=scripts/release-preflight.sh
source "$ROOT/scripts/release-preflight.sh"
ALLOW_DIRTY="${PB_ALLOW_DIRTY:-0}"
release_preflight "$ALLOW_DIRTY"

VERSION="$(grep -m1 '^version' crates/blaze-app/Cargo.toml | sed -E 's/.*"(.*)".*/\1/')"
ARCH="$(uname -m)"
DIST="$ROOT/dist"
APPDIR="$DIST/BlazeViewer.AppDir"
TOOLS="$DIST/appimage-tools"
OUTPUT="BlazeViewer-$VERSION-$ARCH.AppImage"

echo ">> Blaze Viewer $VERSION  ($ARCH)  ->  $OUTPUT"

# Running an AppImage-packaged tool *inside* this build (linuxdeploy, appimagetool) can nest
# FUSE mounts awkwardly (especially in a VM), so extract-and-run sidesteps FUSE entirely.
export APPIMAGE_EXTRACT_AND_RUN=1

# ── 1. Build the full-feature release binary ─────────────────────────────────────────
# shellcheck source=scripts/setup-pdfium.sh
source "$ROOT/scripts/setup-pdfium.sh"
cargo build --release -p blaze-app --features ffvideo,livephoto,libheif,linux-pdf
# Gate 2 of 2: this build is what rewrites Cargo.lock after a version bump, so a tree that
# passed the preflight can be dirty NOW — and build.rs already stamped that into the binary
# above. Check before we spend minutes on linuxdeploy + AppImage packaging.
assert_tree_clean_after_build "$ALLOW_DIRTY"
# Honor a custom target dir (the Docker builder points this at a cached volume so it never
# clashes with the host's macOS `target/`).
BIN="${CARGO_TARGET_DIR:-target}/release/blazeviewer"

# ── 2. Assemble the AppDir skeleton ──────────────────────────────────────────────────
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/lib" \
         "$APPDIR/usr/share/applications" \
         "$APPDIR/usr/share/icons/hicolor/256x256/apps"
cp "$BIN" "$APPDIR/usr/bin/blazeviewer"

# Bundled-library license texts + the notices summary (task #77). The AppImage bundles libheif,
# its libde265 and dav1d decoders, and FFmpeg as shared libraries, which satisfies the LGPL *relink*
# condition by construction — but "You must supply a copy of this License" (LGPL-2.1 §6) and
# "accompany the Combined Work with a copy of the GNU GPL and this License" (LGPL-3.0 §4(b)) are
# separate clauses that dynamic linking does not answer. They live inside the AppImage, next to
# the libraries they cover, and the About dialog names the path.
mkdir -p "$APPDIR/usr/share/licenses"
cp licenses/* "$APPDIR/usr/share/licenses/"
cp THIRD-PARTY-NOTICES.md "$APPDIR/usr/share/licenses/"
mkdir -p "$APPDIR/usr/share/licenses/pdfium"
cp "$PDFIUM_ROOT/LICENSE" "$PDFIUM_ROOT"/licenses/* "$APPDIR/usr/share/licenses/pdfium/"
test -s "$APPDIR/usr/share/licenses/pdfium/pdfium.txt"
for lic in libheif-COPYING.txt libde265-COPYING.txt ffmpeg-COPYING.LGPLv2.1.txt; do
    [ -f "$APPDIR/usr/share/licenses/$lic" ] ||
        { echo "error: licenses/$lic missing from the AppDir — LGPL requires the license text to ship with the binary." >&2; exit 1; }
done

# Icon (AppImage wants a top-level <name>.png plus the hicolor path).
cp icons/blazeviewer-icon-v3-windows.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/blazeviewer.png"
cp icons/blazeviewer-icon-v3-windows.png "$APPDIR/blazeviewer.png"

# Desktop entry (the app's identity + the image types it opens).
DESKTOP="$APPDIR/usr/share/applications/blazeviewer.desktop"
cat > "$DESKTOP" <<'EOF'
[Desktop Entry]
Type=Application
Name=Blaze Viewer
GenericName=Photo Viewer
Comment=A blazing-fast, keyboard-driven photo viewer
Exec=blazeviewer %F
Icon=blazeviewer
Categories=Graphics;Viewer;Photography;
Terminal=false
MimeType=application/pdf;image/jpeg;image/png;image/gif;image/webp;image/avif;image/heic;image/heif;image/tiff;image/bmp;image/x-adobe-dng;image/jxl;image/svg+xml;video/mp4;video/quicktime;video/x-matroska;video/webm;video/x-msvideo;video/x-ms-wmv;video/mpeg;video/mp2t;video/3gpp;video/3gpp2;video/x-flv;application/vnd.rn-realmedia;application/vnd.rn-realmedia-vbr;audio/vnd.rn-realaudio;audio/mpeg;audio/mp4;audio/aac;audio/ogg;audio/x-vorbis+ogg;audio/x-opus+ogg;audio/x-speex+ogg;audio/flac;audio/x-flac+ogg;audio/vnd.wave;audio/x-wav;audio/x-aiff;audio/x-aifc;audio/basic;audio/x-caf;audio/x-voc;audio/x-ape;audio/x-musepack;audio/x-wavpack;audio/x-tta;audio/x-dsf;audio/x-dff;audio/x-ms-wma;audio/x-matroska;audio/webm;audio/ac3;audio/eac3;audio/vnd.dts;audio/vnd.dts.hd;audio/AMR;audio/AMR-WB;audio/x-gsm;audio/x-m4b;audio/mp2;audio/x-speex;application/x-shorten;audio/x-mod;audio/x-xm;audio/x-it;audio/x-s3m;audio/x-mo3;
EOF
cp "$DESKTOP" "$APPDIR/blazeviewer.desktop"

# Custom launcher. Don't set LD_LIBRARY_PATH here: every program Blaze starts would inherit it
# and load our older libraries, which broke xdg-open's helpers on newer systems (task #235).
# linuxdeploy gives the app and each bundled library a relative runpath, so nothing needs it.
# Written *outside* the AppDir — linuxdeploy copies it in as AppRun (copying it onto itself
# would fail), so it must not already sit at the destination path.
APPRUN_TMPL="$DIST/AppRun.template"
cat > "$APPRUN_TMPL" <<'EOF'
#!/bin/bash
HERE="$(dirname "$(readlink -f "${0}")")"
exec "$HERE/usr/bin/blazeviewer" "$@"
EOF
chmod +x "$APPRUN_TMPL"

# ── 3. Bundle the deps linuxdeploy CAN see (walks the binary's NEEDED libs) ───────────
LD="$TOOLS/linuxdeploy-$ARCH.AppImage"
if [ ! -x "$LD" ]; then
  echo ">> fetching linuxdeploy"
  mkdir -p "$TOOLS"
  curl -fL --retry 3 -o "$LD" \
    "https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-$ARCH.AppImage"
  chmod +x "$LD"
fi
# libxkbcommon must come from the user's system. Its other half, libxkbcommon-x11, is loaded from
# there at run time, and the two share private structures: with ours bundled, the first key press
# crashed on Ubuntu 26.04 (task #235). Any desktop has it, since GTK needs it.
"$LD" --appdir "$APPDIR" --custom-apprun "$APPRUN_TMPL" --exclude-library 'libxkbcommon*'
if compgen -G "$APPDIR/usr/lib/libxkbcommon*" >/dev/null; then
  echo "error: libxkbcommon is in the bundle" >&2; exit 1
fi
test -s "$APPDIR/usr/lib/libpdfium.so" || { echo "Missing bundled PDFium" >&2; exit 1; }

# ── 4. Check the bundle: our own libraries, and nothing newer than the glibc we promise ──
# libheif's decoders are built in (scripts/build-linux-libs.sh), so there are no plugins to copy.
for lib in libheif.so.1 libde265.so.0 libdav1d.so.7 libavcodec.so.62 libavformat.so.62; do
  test -s "$APPDIR/usr/lib/$lib" || { echo "error: $lib is missing from the bundle" >&2; exit 1; }
  cmp -s <(readelf -n "$APPDIR/usr/lib/$lib" | grep 'Build ID') <(readelf -n "/opt/blaze-libs/lib/$lib" | grep 'Build ID') ||
    { echo "error: the bundled $lib isn't the one we built" >&2; exit 1; }
done
# The AppImage can't start on a system older than this. The website states it (task #235).
GLIBC_FLOOR=2.35
NEEDS="$(find "$APPDIR/usr" -type f \( -name '*.so*' -o -name blazeviewer \) -exec objdump -T {} + 2>/dev/null |
  grep -o 'GLIBC_2\.[0-9.]*' | sort -uV | tail -1)"
[ "$(printf 'GLIBC_%s\n%s\n' "$GLIBC_FLOOR" "$NEEDS" | sort -V | tail -1)" = "GLIBC_$GLIBC_FLOOR" ] ||
  { echo "error: the bundle needs $NEEDS, newer than glibc $GLIBC_FLOOR" >&2; exit 1; }
echo ">> bundle needs $NEEDS (limit $GLIBC_FLOOR)"

# ── 5. Package the AppDir into a single .AppImage ─────────────────────────────────────
PKG="$TOOLS/linuxdeploy-plugin-appimage-$ARCH.AppImage"
if [ ! -x "$PKG" ]; then
  echo ">> fetching linuxdeploy-plugin-appimage"
  curl -fL --retry 3 -o "$PKG" \
    "https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/download/continuous/linuxdeploy-plugin-appimage-$ARCH.AppImage"
  chmod +x "$PKG"
fi
( cd "$DIST" && OUTPUT="$OUTPUT" VERSION="$VERSION" "$PKG" --appdir "$APPDIR" )

echo ""
echo ">> built  dist/$OUTPUT"
ls -lh "$DIST/$OUTPUT"
