#!/usr/bin/env bash
# Build the photo and video libraries the Linux AppImage bundles, from pinned sources.
#
# Why: the AppImage runs on any system with a glibc at least as new as the one it was built on.
# A base old enough for the LTS releases people use ships an FFmpeg and libheif too old for us,
# so we bring our own. This also gives Linux the versions we ship elsewhere (task #235).
#
# The pins live with the other platforms, so they can't drift: libheif, libde265 and dav1d in
# decode-libs-windows.psd1, FFmpeg in build-ffmpeg-macos.sh. The notes there cover vetting.
#
# Runs inside scripts/appimage.Dockerfile. Usage: build-linux-libs.sh PREFIX
set -euo pipefail
PREFIX="${1:?usage: build-linux-libs.sh PREFIX}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORK="$(mktemp -d)"
JOBS="$(nproc)"

pin() { # pin LIB FIELD
	sed -n "/^ *$1 *= *@{/,/}/s/^ *$2 *= *'\([^']*\)'.*/\1/p" "$HERE/decode-libs-windows.psd1"
}
FF_VERSION="$(sed -n 's/^FF_VERSION="\(.*\)"/\1/p' "$HERE/build-ffmpeg-macos.sh")"
FF_SHA256="$(sed -n 's/^FF_SHA256="\(.*\)"/\1/p' "$HERE/build-ffmpeg-macos.sh")"
HEIF="$(pin libheif Version)" DE265="$(pin libde265 Version)" DAV1D="$(pin dav1d Version)"
for v in "$FF_VERSION" "$FF_SHA256" "$HEIF" "$DE265" "$DAV1D"; do
	[[ -n "$v" ]] || { echo "error: a library pin is missing" >&2; exit 1; }
done

quiet() { # show a step's output only if it fails
	"$@" >"$WORK/step.log" 2>&1 || { tail -60 "$WORK/step.log" >&2; echo "error: failed: $*" >&2; exit 1; }
}
fetch() { # fetch URL SUM_TOOL SUM DIR
	local file="$WORK/$4.tar"
	curl -fsSL --retry 3 -o "$file" "$1"
	echo "$3  $file" | "$2" --check --quiet
	mkdir "$WORK/$4"
	tar -xf "$file" -C "$WORK/$4" --strip-components=1
}
export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig" LD_LIBRARY_PATH="$PREFIX/lib"

echo ">> dav1d $DAV1D"
fetch "https://github.com/videolan/dav1d/archive/$DAV1D.tar.gz" sha512sum "$(pin dav1d Sha512)" dav1d
DAV1D_PATCH="$(pin dav1d Patch)"
[[ -z "$DAV1D_PATCH" ]] || quiet patch -d "$WORK/dav1d" -p1 --fuzz=0 -i "$HERE/patches/$DAV1D_PATCH"
quiet meson setup "$WORK/dav1d/build" "$WORK/dav1d" --prefix "$PREFIX" --libdir lib --buildtype release \
	-Denable_tools=false -Denable_tests=false
quiet ninja -C "$WORK/dav1d/build" install

echo ">> libde265 $DE265"
fetch "https://github.com/strukturag/libde265/archive/v$DE265.tar.gz" sha512sum "$(pin libde265 Sha512)" de265
quiet cmake -S "$WORK/de265" -B "$WORK/de265/build" -G Ninja -DCMAKE_BUILD_TYPE=Release \
	-DCMAKE_INSTALL_PREFIX="$PREFIX" -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=ON \
	-DENABLE_SDL=OFF -DENABLE_DECODER=OFF -DENABLE_ENCODER=OFF
quiet ninja -C "$WORK/de265/build" install

# Decoders are built in, as on Windows: no plugin folder to find at run time.
echo ">> libheif $HEIF"
fetch "https://github.com/strukturag/libheif/archive/v$HEIF.tar.gz" sha512sum "$(pin libheif Sha512)" heif
quiet cmake -S "$WORK/heif" -B "$WORK/heif/build" -G Ninja -DCMAKE_BUILD_TYPE=Release \
	-DCMAKE_INSTALL_PREFIX="$PREFIX" -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_PREFIX_PATH="$PREFIX" \
	-DBUILD_SHARED_LIBS=ON -DENABLE_PLUGIN_LOADING=OFF -DBUILD_TESTING=OFF -DBUILD_DOCUMENTATION=OFF \
	-DWITH_EXAMPLES=OFF -DWITH_GDK_PIXBUF=OFF -DWITH_LIBSHARPYUV=OFF \
	-DWITH_LIBDE265=ON -DWITH_LIBDE265_PLUGIN=OFF -DWITH_DAV1D=ON -DWITH_DAV1D_PLUGIN=OFF \
	-DWITH_X265=OFF -DWITH_X264=OFF -DWITH_KVAZAAR=OFF -DWITH_UVG266=OFF -DWITH_VVDEC=OFF -DWITH_VVENC=OFF \
	-DWITH_AOM_DECODER=OFF -DWITH_AOM_ENCODER=OFF -DWITH_SvtEnc=OFF -DWITH_RAV1E=OFF \
	-DWITH_JPEG_DECODER=OFF -DWITH_JPEG_ENCODER=OFF -DWITH_OpenJPEG_DECODER=OFF -DWITH_OpenJPEG_ENCODER=OFF \
	-DWITH_OPENJPH_ENCODER=OFF -DWITH_FFMPEG_DECODER=OFF -DWITH_OpenH264_DECODER=OFF
for d in libde265 dav1d; do
	grep -q "Compiling '$d' as built-in backend" "$WORK/step.log" || { echo "error: libheif has no $d" >&2; exit 1; }
done
quiet ninja -C "$WORK/heif/build" install

# LGPL and decode-only, like the Mac build. Nothing is auto-detected, so a package added to the
# image can't change what we ship.
echo ">> FFmpeg $FF_VERSION"
fetch "https://ffmpeg.org/releases/ffmpeg-$FF_VERSION.tar.xz" sha256sum "$FF_SHA256" ffmpeg
cd "$WORK/ffmpeg"
quiet ./configure --prefix="$PREFIX" --enable-shared --disable-static --enable-pic \
	--disable-autodetect --enable-zlib --enable-bzlib --enable-lzma --enable-libdav1d \
	--disable-programs --disable-doc --disable-encoders --disable-muxers \
	--disable-avdevice --disable-filters --enable-filter=bwdif,scale \
	--disable-network --disable-debug
if grep -qE '^(CONFIG_GPL|CONFIG_NONFREE)=yes' ffbuild/config.mak; then
	echo "error: this FFmpeg build is GPL or nonfree and can't be shipped" >&2
	exit 1
fi
quiet make -j"$JOBS"
quiet make install

printf 'ffmpeg %s\nlibheif %s\nlibde265 %s\ndav1d %s\n' "$FF_VERSION" "$HEIF" "$DE265" "$DAV1D${DAV1D_PATCH:+ with $DAV1D_PATCH}" | tee "$PREFIX/VERSIONS"
rm -rf "$WORK"
