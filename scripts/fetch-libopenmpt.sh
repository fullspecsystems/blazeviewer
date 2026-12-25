#!/usr/bin/env bash
# The source of libopenmpt, which plays tracker modules (task #294), into third_party/libopenmpt.
# crates/blaze-modules compiles it. BSD-3-Clause, see LICENSE in there.
set -euo pipefail
VERSION=0.8.11
SHA256=ae4066f3b1d2d1dd7989d6cefd94a01a3b4c4ef486a534e4bdb3a70eaad755ca
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TO="$ROOT/third_party/libopenmpt"
if [[ "$(cat "$TO/.version" 2>/dev/null)" == "$VERSION" ]]; then
	echo "libopenmpt $VERSION is there"
	exit 0
fi
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
curl -fsSL -o "$TMP/src.tar.gz" \
	"https://lib.openmpt.org/files/libopenmpt/src/libopenmpt-$VERSION+release.makefile.tar.gz"
# macOS has shasum, and Linux and Git Bash have sha256sum.
if command -v sha256sum >/dev/null; then SUM=(sha256sum); else SUM=(shasum -a 256); fi
echo "$SHA256  $TMP/src.tar.gz" | "${SUM[@]}" -c - >/dev/null || {
	echo "error: libopenmpt $VERSION isn't the archive that was checked" >&2
	exit 1
}
mkdir -p "$TMP/src" "$ROOT/third_party"
tar xzf "$TMP/src.tar.gz" -C "$TMP/src" --strip-components 1
echo "$VERSION" > "$TMP/src/.version"
[[ -d "$TO" ]] && mv "$TO" "$TMP/old"
mv "$TMP/src" "$TO"
echo "libopenmpt $VERSION is in third_party/libopenmpt"
