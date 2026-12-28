#!/usr/bin/env bash
# Try a dev build's Quick Look extension in Finder (task #172) without touching the installed
# Blaze Viewer. Copies "target/swift-host/<profile>/Blaze Viewer.app" (build it first with
# scripts/build-swift-host.sh) to "~/Applications/Blaze QL Test.app" under its own bundle ids,
# with no document types (so it never shows in Open With or becomes anyone's default app) and no
# update checks, re-signs it ad-hoc, registers it, and runs it once (macOS keeps an app's
# extensions off until the app has run).
#
#   scripts/quicklook-dev-install.sh [--debug|--release]   install (replacing an older copy)
#   scripts/quicklook-dev-install.sh --remove              unregister and delete it
#
# Then select a DWG, DXF, 3MF, STEP, LBX, QOI, PNM/PAM, farbfeld, CBZ/CBR, MKV/WebM/AVI/WMV, .scad or a song
# that macOS can't play in Finder and press Space (scripts/ql-corpus.sh makes a folder of each). Turn it off any time in
# System Settings > General > Login Items & Extensions > Quick Look.
set -euo pipefail

PROFILE=release
REMOVE=0
for a in "$@"; do
	case "$a" in
		--debug) PROFILE=debug ;;
		--release) PROFILE=release ;;
		--remove) REMOVE=1 ;;
		*) echo "usage: quicklook-dev-install.sh [--debug|--release|--remove]" >&2; exit 2 ;;
	esac
done

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="$HOME/Applications/Blaze QL Test.app"
ID="ca.fullspec.BlazeViewer.qltest"
LSREG=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister

if [[ -d "$DEST" ]]; then
	osascript -e "quit app id \"$ID\"" >/dev/null 2>&1 || true
	for one in "$DEST"/Contents/PlugIns/*.appex; do
		pluginkit -r "$one" 2>/dev/null || true
	done
	"$LSREG" -u "$DEST" 2>/dev/null || true
	rm -rf "$DEST"
fi
if [[ $REMOVE == 1 ]]; then
	qlmanage -r >/dev/null 2>&1 || true
	echo "Removed $DEST"
	exit 0
fi

SRC="$REPO/target/swift-host/$PROFILE/Blaze Viewer.app"
[[ -d "$SRC/Contents/PlugIns/BlazeQuickLook.appex" ]] ||
	{ echo "error: no extension in $SRC; build it with scripts/build-swift-host.sh --$PROFILE (not --static-core)" >&2; exit 1; }

echo "==> Copying to $DEST"
mkdir -p "$HOME/Applications"
cp -R "$SRC" "$DEST"
PB=/usr/libexec/PlistBuddy
INFO="$DEST/Contents/Info.plist"
$PB -c "Set :CFBundleIdentifier $ID" "$INFO"
$PB -c "Set :CFBundleName Blaze QL Test" "$INFO"
$PB -c "Delete :CFBundleDisplayName" "$INFO" 2>/dev/null || true
$PB -c "Add :CFBundleDisplayName string Blaze QL Test" "$INFO"
$PB -c "Delete :CFBundleDocumentTypes" "$INFO" 2>/dev/null || true
$PB -c "Delete :SUFeedURL" "$INFO" 2>/dev/null || true
$PB -c "Delete :SUEnableAutomaticChecks" "$INFO" 2>/dev/null || true
$PB -c "Add :SUEnableAutomaticChecks bool false" "$INFO"

echo "==> Signing ad-hoc (core, extensions with their sandbox, app)"
codesign --force --sign - "$DEST/Contents/Frameworks/libblaze_mac_ffi.dylib"
# There's one for pictures and pages, and one for music. With the installed app's id they'd compete with its own.
for one in "$DEST"/Contents/PlugIns/*.appex; do
	was="$($PB -c "Print :CFBundleIdentifier" "$one/Contents/Info.plist")"
	$PB -c "Set :CFBundleIdentifier $ID.${was##*.}" "$one/Contents/Info.plist"
	codesign --force --sign - --entitlements "$REPO/packaging/macos/BlazeQuickLook.entitlements" "$one"
done
codesign --force --sign - "$DEST"
codesign --verify --deep --strict "$DEST"

echo "==> Registering"
"$LSREG" -f "$DEST"
for one in "$DEST"/Contents/PlugIns/*.appex; do pluginkit -a "$one"; done
# Until the container app has run once, macOS keeps its extension switched off.
open -g -j "$DEST"
sleep 3
osascript -e "quit app id \"$ID\"" >/dev/null 2>&1 || true
qlmanage -r >/dev/null 2>&1 || true
for one in "$DEST"/Contents/PlugIns/*.appex; do
	pluginkit -m -v -i "$($PB -c "Print :CFBundleIdentifier" "$one/Contents/Info.plist")"
done
echo "Done. Select a file in Finder and press Space. Remove with: $0 --remove"
