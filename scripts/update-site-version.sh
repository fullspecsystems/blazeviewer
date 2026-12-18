#!/usr/bin/env bash
# Sync the version shown on https://blazeviewer.app/download with this repo's version.
#
# The chooser has one data-release marker and a block of Sparkle release notes.
# Keep older Mac/Linux builds in the archive only when their original files exist.
#
# The page itself lives in a DIFFERENT repo (blazeviewer.app, deployed to Cloudflare
# Workers on push to main). Pushing here therefore deploys the marketing page.
#
# Design notes, all of which are load-bearing:
#
#   • Idempotent. Already at the target version -> no commit, exit 0. That is what makes
#     it safe to call from every platform's upload script; whichever runs first does the
#     work and the rest are free no-ops. Do not add "only run on macOS" logic.
#
#   • Commit ONE file. Never include other work staged in the site checkout.
#
#   • Runs AFTER the upload in each caller, never before. The page should not announce a
#     version until its binaries are actually downloadable.
#
#   • A missing site repo is a skip, not a failure — the release is already published and
#     the marketing page is not worth aborting over. But a page that no longer matches the
#     expected pattern is a hard error: silent no-match is the exact drift this exists to
#     prevent, so it must be loud.
#
# Usage:
#   scripts/update-site-version.sh                  # version from crates/blaze-app/Cargo.toml
#   scripts/update-site-version.sh --version 0.3.1  # explicit
#   scripts/update-site-version.sh --no-push        # commit locally, don't deploy
#   scripts/update-site-version.sh --dry-run        # report what would change
#
#   BLAZEVIEWER_SITE_DIR=/path/to/blazeviewer-site  # default: ../blazeviewer-site
set -euo pipefail

VERSION=""
DO_PUSH=1
DRY_RUN=0
while [[ $# -gt 0 ]]; do
	case "$1" in
		--version) VERSION="$2"; shift 2 ;;
		--no-push) DO_PUSH=0; shift ;;
		--dry-run) DRY_RUN=1; shift ;;
		-*) echo "unknown flag: $1" >&2; exit 2 ;;
		*) echo "unexpected arg: $1" >&2; exit 2 ;;
	esac
done

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# 1) Version to publish.
if [[ -z "$VERSION" ]]; then
	VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$REPO_ROOT/crates/blaze-app/Cargo.toml" | head -1)"
	[[ -n "$VERSION" ]] || { echo "error: no version in crates/blaze-app/Cargo.toml (pass --version)" >&2; exit 1; }
fi
# Guard against a tag-shaped value ("v0.3.0") reaching the page, which reads "version v0.3.0".
VERSION="${VERSION#v}"
version_pattern='^[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9.-]+)?(\+[a-zA-Z0-9.-]+)?$'
[[ "$VERSION" =~ $version_pattern ]] || { echo "error: invalid version '$VERSION'" >&2; exit 1; }

# 2) Locate the site repo. Absent is a skip: the release itself is fine.
SITE_DIR="${BLAZEVIEWER_SITE_DIR:-$REPO_ROOT/../blazeviewer-site}"
if [[ ! -e "$SITE_DIR/.git" ]]; then
	echo "==> site repo not found at $SITE_DIR — skipping the version bump on the download page."
	echo "    Set BLAZEVIEWER_SITE_DIR, or update it by hand:"
	echo "    https://github.com/fullspecsystems/blazeviewer.app -> public/download/index.html"
	exit 0
fi
SITE_DIR="$(cd "$SITE_DIR" && pwd)"
PAGE="$SITE_DIR/public/download/index.html"
PAGE_REL="public/download/index.html"
[[ -f "$PAGE" ]] || { echo "error: $PAGE not found — has the page moved?" >&2; exit 1; }

# 3) Check the markers before touching the page, including on a repeated upload.
page_version() {
	sed -n 's/.*<b data-release>\([^<]*\)<\/b>.*/\1/p' "$1"
}
CURRENT="$(page_version "$PAGE")"
if [[ ! "$CURRENT" =~ $version_pattern ]] ||
	[[ "$(grep -o '<b data-release>' "$PAGE" | wc -l)" -ne 1 ]] ||
	[[ "$(grep -c '^[[:space:]]*<!-- older-builds -->[[:space:]]*$' "$PAGE")" -ne 1 ]]; then
	echo "error: expected one <b data-release>x.y.z</b> and one <!-- older-builds --> line in $PAGE_REL" >&2
	exit 1
fi

# Older checkouts just link to GitHub. Never rewrite a partial or duplicated block.
notes_markers="$(sed -nE 's@^[[:space:]]*<!-- (/?release-notes) -->[[:space:]]*$@\1@p' "$PAGE")"
if [[ "$notes_markers" != $'release-notes\n/release-notes' ]] &&
    { [[ -n "$notes_markers" ]] || grep -Fq 'id="changelog"' "$PAGE"; }; then
	echo "error: expected a single release-notes block in $PAGE_REL" >&2
	exit 1
fi

if [[ "$CURRENT" == "$VERSION" ]]; then
	echo "==> download page already at $VERSION — nothing to do."
	exit 0
fi

echo "==> download page: $CURRENT -> $VERSION"
if [[ "$DRY_RUN" == "1" ]]; then
	echo "    (--dry-run; no changes written)"
	exit 0
fi

cd "$SITE_DIR"
if ! git diff --quiet HEAD -- "$PAGE_REL"; then
	echo "error: $PAGE_REL has local edits. Commit or set them aside before syncing." >&2
	exit 1
fi

# 4) Only the DMG and AppImages retain their filenames across releases. Windows
# overwrites Setup.exe and the portable ZIP. Never offer updater packages instead.
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
archive_link() {
	local url="https://downloads.blazeviewer.app/$1" status
	status="$(curl -sSI --max-time 10 -o /dev/null -w '%{http_code}' "$url" || true)"
	case "$status" in
		200) printf '            <a class="link" href="%s" aria-label="%s %s">%s</a>\n' "$url" "$2" "$CURRENT" "$2" ;;
		404) ;; # This platform didn't ship this version.
		*) echo "warning: skipping unverified archive link $url (HTTP $status)" >&2 ;;
	esac
}
{
	archive_link "mac/BlazeViewer-$CURRENT.dmg" macOS
	archive_link "linux/BlazeViewer-$CURRENT-x86_64.AppImage" "Linux x86_64"
	archive_link "linux/BlazeViewer-$CURRENT-aarch64.AppImage" "Linux ARM64"
} > "$TMP/links"
: > "$TMP/row"
if [[ -s "$TMP/links" ]] && ! grep -Fq "<b>$CURRENT</b>" "$PAGE"; then
	{
		printf '          <li>\n            <b>%s</b>\n' "$CURRENT"
		cat "$TMP/links"
		printf '          </li>\n'
	} > "$TMP/row"
fi
sed -e "s|<b data-release>[^<]*</b>|<b data-release>$VERSION</b>|" \
	-e "/<!-- older-builds -->/r $TMP/row" "$PAGE" > "$TMP/page"
if [[ -n "$notes_markers" ]]; then
	# Use the requested release, never [Unreleased] or whichever platform shipped last.
	# If this host lacks Perl or the release entry is missing, keep the full changelog
	# link and drop the old highlights rather than mislabel them with the new version.
	if ! notes="$(bash "$REPO_ROOT/scripts/changelog-section.sh" "$VERSION" --highlights-html)"; then
		echo "warning: no highlights for $VERSION, leaving the full changelog link" >&2
		notes=""
	fi
	{
		printf '        <h2 id="changes-title">What’s New in %s</h2>\n' "$VERSION"
		if [[ -n "$notes" ]]; then printf '        %s\n' "$notes"; fi
	} > "$TMP/notes"
	sed -e "/<!-- release-notes -->/r $TMP/notes" \
		-e '/<!-- release-notes -->/,/<!-- \/release-notes -->/{ /<!-- .*release-notes -->/!d; }' \
		"$TMP/page" > "$TMP/with-notes"
	mv "$TMP/with-notes" "$TMP/page"
fi
[[ "$(page_version "$TMP/page")" == "$VERSION" ]] || { echo "error: rewrite failed" >&2; exit 1; }
cat "$TMP/page" > "$PAGE"

# 5) Commit only the download page, even if another file is already staged.
git commit --only -q -m "Download page: version $VERSION

Released $VERSION. Bumped by scripts/update-site-version.sh in the blazeviewer
repo, so the page tracks the release instead of being hand-edited after it." -- "$PAGE_REL"
echo "==> committed in $SITE_DIR"

# 6) Push = deploy (Workers Builds on main). Never fatal: the binaries are already live,
#    and a failed push leaves a correct local commit to send by hand.
if [[ "$DO_PUSH" == "0" ]]; then
	echo "==> --no-push; commit is local. \`git -C $SITE_DIR push\` to deploy."
	exit 0
fi
BRANCH="$(git branch --show-current)"
if [[ "$BRANCH" != "main" ]]; then
	echo "==> site repo is on '$BRANCH', not main — not pushing (main is what deploys)." >&2
	exit 0
fi
if git push -q origin main; then
	echo "==> pushed; Cloudflare will deploy https://blazeviewer.app/download shortly."
else
	echo "warning: push failed. The commit is local and correct — push it by hand:" >&2
	echo "         git -C $SITE_DIR push origin main" >&2
fi
