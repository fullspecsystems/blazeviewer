#!/usr/bin/env bash
# See whether videos that are only in iCloud start playing: scripts/photos-video-check.swift.
# It opens the library of whoever runs this, and macOS asks for access first. Only on a Mac whose
# owner agreed. It changes nothing. Each play streams a few seconds of a video.
#
#   scripts/photos-video-check.sh             only counts, downloads nothing
#   scripts/photos-video-check.sh --play 20
#
# To take the access away again:
#   tccutil reset Photos com.fullspecsystems.blazeviewer.videocheck
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname)" == Darwin ]] || { echo "Mac only" >&2; exit 1; }

dir="$PWD/target/photos-video-check"
app="$dir/Blaze Video Check.app"
program="$app/Contents/MacOS/videocheck"
# Only when it changed: macOS asks again after every build.
if [[ ! -x "$program" || scripts/photos-video-check.swift -nt "$program" ]]; then
  mkdir -p "$app/Contents/MacOS"
  cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>com.fullspecsystems.blazeviewer.videocheck</string>
  <key>CFBundleName</key><string>Blaze Video Check</string>
  <key>CFBundleExecutable</key><string>videocheck</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSUIElement</key><true/>
  <key>NSPhotoLibraryUsageDescription</key>
  <string>To see how videos that are only in iCloud start playing. Nothing in your library is changed.</string>
</dict></plist>
PLIST
  swiftc -O -suppress-warnings -o "$program" scripts/photos-video-check.swift
  codesign --force --sign "${BLAZE_SIGN_IDENTITY:--}" "$app"
fi

out="$dir/result.txt"
: > "$out"
# Through LaunchServices, so that macOS asks about this app and not about the terminal.
open -n -W --stdout "$out" --stderr "$out" "$app" --args "$@"
cat "$out"
