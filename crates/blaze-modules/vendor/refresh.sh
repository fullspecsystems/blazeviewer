#!/usr/bin/env bash
# Puts the parts of libopenmpt that crates/blaze-modules compiles into vendor/libopenmpt, from the
# pinned release. For a new version change both lines, then run
#   cargo test --release -p blaze-modules --features openmpt -- --include-ignored
set -euo pipefail
VERSION=0.8.11
SHA256=ae4066f3b1d2d1dd7989d6cefd94a01a3b4c4ef486a534e4bdb3a70eaad755ca
HERE="$(cd "$(dirname "$0")" && pwd)"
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
mkdir "$TMP/all" "$TMP/new"
tar xzf "$TMP/src.tar.gz" -C "$TMP/all" --strip-components 1
cd "$TMP/all"
cp -R LICENSE src common soundlib sounddsp "$TMP/new/"
mkdir "$TMP/new/build" && cp -R build/svn_version "$TMP/new/build/"
mkdir -p "$TMP/new/libopenmpt" "$TMP/new/include" "$TMP/new/test"
cp libopenmpt/*.cpp libopenmpt/*.h libopenmpt/*.hpp "$TMP/new/libopenmpt/"
cp -R include/miniz include/minimp3 include/stb_vorbis "$TMP/new/include/"
cp test/test.mod test/test.mptm test/test.s3m test/test.xm "$TMP/new/test/"
rm -rf "$HERE/libopenmpt"
mv "$TMP/new" "$HERE/libopenmpt"
echo "libopenmpt $VERSION is in $HERE/libopenmpt"
