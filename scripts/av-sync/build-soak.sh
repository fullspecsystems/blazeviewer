#!/bin/bash
# Build a standalone, debug-only Mac player. No installer, release build or
# LaunchServices document handlers. It only runs under soak.py.
set -euo pipefail
cd "$(dirname "$0")/../.."
scripts/build-swift-host.sh --debug --ffvideo
sdk=$(xcrun --sdk macosx --show-sdk-version)
bin=$(swift build --package-path mac -c debug --show-bin-path)
swift build --package-path mac -c debug --product BlazeViewerMac \
  -Xswiftc -DBLAZE_MOVIE_LAB -Xlinker -platform_version -Xlinker macos \
  -Xlinker 14.0 -Xlinker "$sdk"
base="target/swift-host/debug/Blaze Viewer.app/Contents"
app="target/movie-lab/Blaze Movie Lab.app"
mkdir -p "$app/Contents/MacOS"
staged=$(mktemp "$app/Contents/MacOS/lab.XXXXXXXX")
trap 'rm -f "$staged"' EXIT
cp -p "$bin/BlazeViewerMac" "$staged"
# A concurrent swift test can relink the shared debug executable without the
# lab flag. Never mark a normal viewer as a private, muted test runner.
if ! LC_ALL=C grep -aFq 'BLAZE_MOVIE_FILE' "$staged"; then
  echo "Movie Lab code missing. Rebuild after other Swift builds finish." >&2
  exit 1
fi
mv "$staged" "$app/Contents/MacOS/Blaze Movie Lab"
ditto "$base/Frameworks" "$app/Contents/Frameworks"
cp "$base/Info.plist" "$app/Contents/"
python3 - "$app/Contents/Info.plist" <<'PY'
import plistlib,sys
from pathlib import Path
p = Path(sys.argv[1])
data = plistlib.loads(p.read_bytes())
for key in ["CFBundleDocumentTypes","CFBundleURLTypes","UTImportedTypeDeclarations","SUFeedURL"]:
    data.pop(key, None)
data.update(CFBundleIdentifier="ca.fullspec.blazeviewer.movielab", LSUIElement=True,
            CFBundleName="Blaze Movie Lab", CFBundleDisplayName="Blaze Movie Lab",
            CFBundleExecutable="Blaze Movie Lab", BlazeMovieLab=True)
p.write_bytes(plistlib.dumps(data))
PY
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
