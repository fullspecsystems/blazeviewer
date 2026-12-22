#!/usr/bin/env bash
# Generate the EdDSA-signed Sparkle appcast for the macOS auto-updater (task #65).
#
# Sparkle rides the existing notarized DMG on downloads.blazeviewer.app via this appcast.xml,
# hosted next to the DMG (SUFeedURL in Info-swift-host.plist). release-macos.sh calls this
# after notarizing + stapling; release-mac-upload.ps1 uploads the appcast alongside the DMG.
#
# We emit a SINGLE-item appcast (the newest release). Sparkle offers the newest item that is
# newer than the running build, so one item updates any older version in a single hop — no
# need to accumulate history here. (If per-version release notes on the feed are ever wanted,
# switch to Sparkle's `generate_appcast` over a directory that retains old DMGs.)
#
# The enclosure signature is made with the PRIVATE EdDSA key in the release Mac's login
# keychain (generated once via Sparkle's generate_keys; the matching SUPublicEDKey ships in
# Info.plist). sign_update reads that key automatically.
#
# Usage: scripts/generate-mac-appcast.sh <dmg> <version> [out.xml]
#   <dmg>      path to the notarized BlazeViewer-<version>.dmg
#   <version>  the release version (matches CFBundleVersion / CFBundleShortVersionString)
#   [out.xml]  output path (default: dist/appcast.xml)
set -euo pipefail

DMG="${1:?usage: generate-mac-appcast.sh <dmg> <version> [out.xml]}"
VERSION="${2:?missing <version>}"
OUT="${3:-dist/appcast.xml}"

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

[[ -f "$DMG" ]] || { echo "error: DMG not found: $DMG" >&2; exit 1; }

# Sparkle's sign_update lives in the SPM binary artifacts (present after a swift build, which
# release-macos.sh always runs first). It prints the enclosure attributes we splice in:
#   sparkle:edSignature="…" length="…"
SIGN="$(find mac/.build/artifacts -name sign_update -path '*bin*' 2>/dev/null | head -1)"
[[ -x "$SIGN" ]] || { echo "error: sign_update not found under mac/.build/artifacts (build the swift host first)" >&2; exit 1; }

# A new Sparkle version brings a new sign_update, and macOS asks once whether it may use the key.
# With nobody at the screen that prompt waits forever, so give up after two minutes.
SIG_ATTRS="$(perl -e 'alarm shift; exec @ARGV' 120 "$SIGN" "$DMG")" || {
	echo "error: sign_update failed or timed out. If Sparkle was just updated, run it once at this" >&2
	echo "       Mac and choose Always Allow: $SIGN <any file>" >&2
	exit 1
}   # e.g. sparkle:edSignature="AbC…" length="10485760"
[[ "$SIG_ATTRS" == *edSignature* ]] || { echo "error: sign_update produced no signature (is the EdDSA private key in your keychain?)" >&2; exit 1; }

DMG_NAME="$(basename "$DMG")"
# The base the <enclosure> URL is built on. Defaults to the production feed; the local
# Sparkle staging test (scripts/test-sparkle-update.sh) overrides it to a localhost server.
BASE_URL="${PB_APPCAST_BASE_URL:-https://downloads.blazeviewer.app/mac}"
ENCLOSURE_URL="$BASE_URL/$DMG_NAME"
PUB_DATE="$(date -u "+%a, %d %b %Y %H:%M:%S +0000")"

# Shared with the post-upload website sync. Keep the full Markdown for GitHub.
NOTES_HTML="$(bash scripts/changelog-section.sh "$VERSION" --highlights-html)"

mkdir -p "$(dirname "$OUT")"
cat > "$OUT" <<XML
<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <channel>
    <title>Blaze Viewer</title>
    <link>https://downloads.blazeviewer.app/mac/appcast.xml</link>
    <description>Blaze Viewer updates for macOS.</description>
    <language>en</language>
    <item>
      <title>Version $VERSION</title>
      <pubDate>$PUB_DATE</pubDate>
      <sparkle:version>$VERSION</sparkle:version>
      <sparkle:shortVersionString>$VERSION</sparkle:shortVersionString>
      <sparkle:minimumSystemVersion>14.0</sparkle:minimumSystemVersion>
      <description><![CDATA[$NOTES_HTML]]></description>
      <enclosure url="$ENCLOSURE_URL" type="application/octet-stream" $SIG_ATTRS />
    </item>
  </channel>
</rss>
XML

echo "==> Wrote $OUT"
echo "    enclosure: $ENCLOSURE_URL"
echo "    $SIG_ATTRS"
