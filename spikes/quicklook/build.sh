#!/usr/bin/env bash
# Task #172 Phase 0: build the placeholder Quick Look extension and its container app.
#
#   spikes/quicklook/build.sh [--entitlements sandbox|sandbox-user-selected] [--frameworks DIR]
#
# Output: target/qlspike/QL Spike.app (ad-hoc signed; the extension with its entitlements).
# --frameworks DIR copies every *.dylib in DIR into Contents/Frameworks (Phase 0.3: the real
# Rust core and the FFmpeg dylibs it depends on).
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
ENT="sandbox"
FRAMEWORKS=""
while [[ $# -gt 0 ]]; do
	case "$1" in
		--entitlements) ENT="$2"; shift 2 ;;
		--frameworks) FRAMEWORKS="$(cd "$2" && pwd)"; shift 2 ;;
		*) echo "unknown arg: $1" >&2; exit 2 ;;
	esac
done

swift build --package-path "$HERE" -c release --product QLSpikeHost
# With the core, the extension links it at launch (weakly, so a core-less copy still runs): dyld
# maps launch-time libraries before the App Sandbox starts, but a later dlopen of the container
# app's Contents/Frameworks is blocked wherever the sandbox can't read the app, e.g. ~/Applications
# on macOS 27 (2026-12-10).
LINK=()
if [[ -n "$FRAMEWORKS" ]]; then
	LINK=(-Xlinker -weak_library -Xlinker "$FRAMEWORKS/libblaze_mac_ffi.dylib"
		-Xlinker -rpath -Xlinker @executable_path/../../../../Frameworks)
fi
swift build --package-path "$HERE" -c release --product QLSpikePreview ${LINK[@]+"${LINK[@]}"}
BIN="$(swift build --package-path "$HERE" -c release --show-bin-path)"

OUT="$REPO/target/qlspike"
APP="$OUT/QL Spike.app"
APPEX="$APP/Contents/PlugIns/QLSpikePreview.appex"
BUILD="$(date +%Y%m%d%H%M%S)"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APPEX/Contents/MacOS"

sed "s/__BUILD__/$BUILD/" "$HERE/bundle/Info-host.plist" > "$APP/Contents/Info.plist"
# The same imported UTIs as Blaze Viewer, copied from its plist so the spike types files the same.
python3 -I - "$REPO/packaging/macos/Info-swift-host.plist" "$APP/Contents/Info.plist" <<'PY'
import plistlib, sys
with open(sys.argv[1], "rb") as f: blaze = plistlib.load(f)
with open(sys.argv[2], "rb") as f: host = plistlib.load(f)
host["UTImportedTypeDeclarations"] = blaze["UTImportedTypeDeclarations"]
with open(sys.argv[2], "wb") as f: plistlib.dump(host, f)
PY
cp "$BIN/QLSpikeHost" "$APP/Contents/MacOS/QLSpikeHost"
sed "s/__BUILD__/$BUILD/" "$HERE/bundle/Info-appex.plist" > "$APPEX/Contents/Info.plist"
cp "$BIN/QLSpikePreview" "$APPEX/Contents/MacOS/QLSpikePreview"
printf 'XPC!????' > "$APPEX/Contents/PkgInfo"
printf 'APPL????' > "$APP/Contents/PkgInfo"

if [[ -n "$FRAMEWORKS" ]]; then
	mkdir -p "$APP/Contents/Frameworks"
	cp "$FRAMEWORKS"/*.dylib "$APP/Contents/Frameworks/"
	for d in "$APP/Contents/Frameworks"/*.dylib; do codesign --force -s - "$d"; done
fi

# Inside-out: the extension (with its entitlements), then the app.
codesign --force -s - --entitlements "$HERE/bundle/$ENT.entitlements" "$APPEX"
codesign --force -s - "$APP"
codesign --verify --deep --strict "$APP"
echo "==> $APP (build $BUILD, entitlements: $ENT${FRAMEWORKS:+, frameworks from $FRAMEWORKS})"
