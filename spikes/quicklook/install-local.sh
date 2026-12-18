#!/usr/bin/env bash
# Try the Quick Look spike on THIS Mac (task #172). For the owner to run; an agent never installs
# it into the owner's account.
#
#   spikes/quicklook/install-local.sh           build the core + the spike, install, register
#   spikes/quicklook/install-local.sh --remove  unregister and delete it
#
# Installs "QL Spike.app" into ~/Applications. Its extension previews DWG, DXF, 3MF and STEP in
# Finder (Space, the column view's preview pane, gallery, Get Info) with Blaze Viewer's readers,
# and shows .scad files as highlighted source.
# It writes nothing (the Phase 0 privacy gate) and has no network access (sandbox). Turn it off any
# time in System Settings > General > Login Items & Extensions > Quick Look, or --remove it.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
DEST="$HOME/Applications/QL Spike.app"
APPEX="$DEST/Contents/PlugIns/QLSpikePreview.appex"
LSREG=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister

if [[ "${1:-}" == "--remove" ]]; then
	[[ -d "$APPEX" ]] && pluginkit -r "$APPEX" 2>/dev/null || true
	[[ -d "$DEST" ]] && "$LSREG" -u "$DEST" 2>/dev/null || true
	rm -rf "$DEST"
	qlmanage -r >/dev/null 2>&1 || true
	echo "Removed $DEST"
	exit 0
fi

cd "$REPO"
echo "==> Building the Rust core as a dylib (release, pinned LGPL FFmpeg, its own target dir)"
FF="$REPO/third_party/ffmpeg/$(uname -m)"
[[ -e "$FF/lib/libavcodec.dylib" ]] || { echo "Pinned FFmpeg missing: run scripts/build-ffmpeg-macos.sh first" >&2; exit 1; }
(
	unset FFMPEG_DIR PKG_CONFIG_PATH
	export PKG_CONFIG_LIBDIR="$FF/lib/pkgconfig" MACOSX_DEPLOYMENT_TARGET=14.0 CARGO_TARGET_DIR="$REPO/target/qlspike-core"
	cargo rustc -p blaze-mac-ffi --release --target aarch64-apple-darwin --crate-type cdylib \
		--features export-codecs,avif-asm,ffvideo -- \
		-C link-arg=-Wl,-install_name,@rpath/libblaze_mac_ffi.dylib -C link-arg=-Wl,-rpath,@loader_path \
		-C link-arg=-Wl,-application_extension
)
FW="$REPO/target/qlspike-frameworks"
rm -rf "$FW"; mkdir -p "$FW"
cp "$REPO/target/qlspike-core/aarch64-apple-darwin/release/libblaze_mac_ffi.dylib" "$FW/"
for n in libavcodec.62 libavformat.62 libavutil.60 libswscale.9 libswresample.6; do cp "$FF/lib/$n.dylib" "$FW/"; done

echo "==> Building the spike"
"$HERE/build.sh" --frameworks "$FW"

echo "==> Installing to $DEST"
mkdir -p "$HOME/Applications"
rm -rf "$DEST"
cp -R "$REPO/target/qlspike/QL Spike.app" "$DEST"
"$LSREG" -f "$DEST"
pluginkit -a "$APPEX"
# Until the container app has run once, macOS keeps the extension inactive.
open -g "$DEST"
sleep 2
qlmanage -r >/dev/null 2>&1 || true
pluginkit -m -v -i ca.fullspec.qlspike.preview
echo "Done. Select a DWG, DXF, 3MF or STEP in Finder and press Space."
