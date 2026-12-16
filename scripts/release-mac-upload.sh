#!/usr/bin/env bash
# Publish the macOS Blaze Viewer DMG + Sparkle appcast to the downloads.blazeviewer.app feed —
# straight from the Mac, no Windows detour.
#
# This is the Mac-native equivalent of scripts/release-mac-upload.ps1. Because the DMG is built
# on the Mac (scripts/release-macos.sh), scp'ing it to jdlien.com directly from here is one hop
# instead of "copy to the Windows box, then PowerShell scp". The remote mac/ dir is jdlien-owned,
# so no sudo is involved.
#
# It uploads the DMG, its .sha256 sidecar, and appcast.xml (the Sparkle feed, task #65), then
# repoints BlazeViewer-latest.dmg → the uploaded DMG so /latest/mac serves the newest.
# Idempotent: re-running with the same DMG just re-uploads and re-points to the same target.
#
# Usage:
#   scripts/release-mac-upload.sh                       # newest BlazeViewer-*.dmg in dist/
#   scripts/release-mac-upload.sh --source <dir>        # from another folder
#   scripts/release-mac-upload.sh --dmg <path-to.dmg>   # a specific DMG
#   scripts/release-mac-upload.sh --check               # the publish gates only; uploads nothing
set -euo pipefail

SOURCE="dist"
DMG=""
CHECK_ONLY=0
UPLOAD_HOST="jdlien.com"
REMOTE_DIR="/var/www/downloads.blazeviewer.app/mac"
while [[ $# -gt 0 ]]; do
	case "$1" in
		--source) SOURCE="$2"; shift 2 ;;
		--dmg) DMG="$2"; shift 2 ;;
		--check) CHECK_ONLY=1; shift ;;
		--host) UPLOAD_HOST="$2"; shift 2 ;;
		--remote-dir) REMOTE_DIR="$2"; shift 2 ;;
		-*) echo "unknown flag: $1" >&2; exit 2 ;;
		*) echo "unexpected arg: $1" >&2; exit 2 ;;
	esac
done

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

# 1) Locate the DMG: explicit --dmg, else the newest BlazeViewer-*.dmg in --source (never the alias).
if [[ -n "$DMG" ]]; then
	[[ -f "$DMG" ]] || { echo "error: --dmg not found: $DMG" >&2; exit 1; }
else
	DMG="$(ls -t "$SOURCE"/BlazeViewer-*.dmg 2>/dev/null | grep -v 'BlazeViewer-latest.dmg' | head -1 || true)"
	[[ -n "$DMG" ]] || { echo "error: no BlazeViewer-*.dmg in $SOURCE (pass --dmg <path> or --source <dir>)" >&2; exit 1; }
fi
DMG_DIR="$(cd "$(dirname "$DMG")" && pwd)"
NAME="$(basename "$DMG")"
[[ "$NAME" != "BlazeViewer-latest.dmg" ]] || { echo "error: refusing to publish the 'latest' alias; need a versioned DMG" >&2; exit 1; }
echo "==> DMG: $DMG_DIR/$NAME"

# 1b) Only a notarized, stapled DMG that Gatekeeper accepts is ever published. A release run
#     without notary credentials still leaves a signed DMG in dist/ (and any older appcast
#     beside it), so this is checked here, at the last step before the feed (task #172 review).
if ! xcrun stapler validate "$DMG" >/dev/null 2>&1; then
	echo "error: $NAME is not notarized and stapled (xcrun stapler validate); refusing to publish" >&2
	exit 1
fi
if ! spctl -a -t open --context context:primary-signature "$DMG" >/dev/null 2>&1; then
	echo "error: Gatekeeper rejects $NAME (spctl -a -t open); refusing to publish" >&2
	exit 1
fi

# 2) Assemble the upload set: the DMG, its .sha256 sidecar, and the Sparkle appcast, which must
#    describe this DMG (its name and byte length): a stale appcast from an earlier build would
#    point Sparkle at the wrong file, or at this one with the wrong signature.
FILES=("$NAME")
if [[ -f "$DMG_DIR/$NAME.sha256" ]]; then FILES+=("$NAME.sha256"); else echo "    (no $NAME.sha256 sidecar; uploading the DMG only)"; fi
APPCAST="$DMG_DIR/appcast.xml"
[[ -f "$APPCAST" ]] || { echo "error: no appcast.xml beside $NAME (release-macos.sh writes it for a notarized build)" >&2; exit 1; }
DMG_SIZE="$(stat -f %z "$DMG")"
if ! grep -q "/$NAME\"" "$APPCAST" || ! grep -q "length=\"$DMG_SIZE\"" "$APPCAST"; then
	echo "error: appcast.xml doesn't describe $NAME ($DMG_SIZE bytes): a stale appcast from another build?" >&2
	exit 1
fi
FILES+=("appcast.xml")
if [[ $CHECK_ONLY == 1 ]]; then
	echo "==> Publish gates pass for $NAME (stapled, Gatekeeper, appcast); --check uploads nothing"
	exit 0
fi

# 3) scp the file(s). cd into the source so scp uses bare names.
echo "==> scp ${FILES[*]} -> ${UPLOAD_HOST}:${REMOTE_DIR}/"
( cd "$DMG_DIR" && scp "${FILES[@]}" "${UPLOAD_HOST}:${REMOTE_DIR}/" )

# 4) Repoint the permanent "latest" symlink (relative target so it stays valid within the dir).
echo "==> repoint BlazeViewer-latest.dmg -> $NAME"
ssh -o BatchMode=yes "$UPLOAD_HOST" "cd '$REMOTE_DIR' && ln -sfn '$NAME' BlazeViewer-latest.dmg && ls -l BlazeViewer-latest.dmg"

# 5) Verify the permanent URLs now serve this build. /latest/mac is a 302 → the DMG,
#    so follow redirects (-L) and check the final status.
LATEST_CODE="$(curl -sL -o /dev/null -w '%{http_code}' -I https://downloads.blazeviewer.app/latest/mac || true)"
[[ "$LATEST_CODE" == "200" ]] || { echo "error: latest/mac returned HTTP $LATEST_CODE (after redirects)" >&2; exit 1; }
echo "==> Live:"
echo "    https://downloads.blazeviewer.app/latest/mac   (HTTP 200)"
echo "    https://downloads.blazeviewer.app/mac/$NAME"
if [[ -f "$DMG_DIR/appcast.xml" ]]; then
	echo "    https://downloads.blazeviewer.app/mac/appcast.xml  (Sparkle feed)"
fi

# 6) Sync the version printed on blazeviewer.app/download. Idempotent, so the linux
#    upload calling it too is a free no-op. Runs last, after the URLs above verified:
#    the page must not announce a version before its binaries are downloadable.
#    Never fatal — this release is already published, and a stale marketing string is
#    not worth a non-zero exit that reads as "the upload failed".
[[ "$UPLOAD_HOST" == "jdlien.com" && "$REMOTE_DIR" == "/var/www/downloads.blazeviewer.app/mac" ]] || exit 0
VERSION="${NAME#BlazeViewer-}"
if ! "$REPO_ROOT/scripts/update-site-version.sh" --version "${VERSION%.dmg}"; then
	echo "warning: download page version NOT updated — bump it by hand:" >&2
	echo "         scripts/update-site-version.sh --version ${VERSION%.dmg}" >&2
fi
