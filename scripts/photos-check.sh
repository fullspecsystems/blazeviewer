#!/usr/bin/env bash
# Try Blaze's Photos code on a real library (task #88): crates/blaze-photos/examples/photos_check.rs.
# It opens the library of whoever runs this, and macOS asks for access first. Only on a Mac whose
# owner agreed. It prints numbers, changes nothing, and downloads nothing without --download N.
#
#   scripts/photos-check.sh [--photos 60] [--download 3] | --listing
#
# macOS ends a program that asks for photos without saying why, so this puts it in a small app
# (target/photos-check/) with that sentence. To take the access away again:
#   tccutil reset Photos com.fullspecsystems.blazeviewer.photoscheck
#
# macOS asks again after every rebuild, unless BLAZE_SIGN_IDENTITY names a certificate to sign with
# (see build-swift-host.sh).
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname)" == Darwin ]] || { echo "Mac only" >&2; exit 1; }

cargo build --release --locked -p blaze-photos --example photos_check
app="$PWD/target/photos-check/Blaze Photos Check.app"
mkdir -p "$app/Contents/MacOS"
cp target/release/examples/photos_check "$app/Contents/MacOS/photos_check"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>com.fullspecsystems.blazeviewer.photoscheck</string>
  <key>CFBundleName</key><string>Blaze Photos Check</string>
  <key>CFBundleExecutable</key><string>photos_check</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSUIElement</key><true/>
  <key>NSPhotoLibraryUsageDescription</key>
  <string>To check that Blaze Viewer can show your photos. Nothing in your library is changed.</string>
</dict></plist>
PLIST
codesign --force --sign "${BLAZE_SIGN_IDENTITY:--}" "$app"

out="$PWD/target/photos-check/result.txt"
: > "$out"
# Through LaunchServices, so that macOS asks about this app and not about the terminal.
open -n -W --stdout "$out" --stderr "$out" "$app" --args "$@"
cat "$out"
