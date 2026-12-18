#!/usr/bin/env bash
# Source this before a Linux --features linux-pdf build. The viewer has no
# downloader. Both CI and packaging use this exact non-V8 build and its notices.
setup_blaze_pdfium() {
    local version=8206 arch sha archive cache tmp
    case "$(uname -m)" in
        x86_64) arch=x64; sha=d9a0530e58ba813240eb699ad47c1c699e4dd6f967941b4a76ca1e9e61f38d89 ;;
        aarch64) arch=arm64; sha=f45c3e58b3d1a478533ac19fd8a508e19c6bb847a98de6b320c0e51b14628971 ;;
        *) echo "No pinned PDFium for $(uname -m)" >&2; return 1 ;;
    esac
    cache="${CARGO_TARGET_DIR:-target}/pdfium"
    mkdir -p "$cache" || return 1
    cache="$(cd "$cache" && pwd)" || return 1
    archive="$cache/pdfium-$version-$arch.tgz"
    if [ ! -f "$archive" ] || ! echo "$sha  $archive" | sha256sum --check --status 2>/dev/null; then
        tmp="$(mktemp "$cache/fetch.XXXXXXXX")" || return 1
        if ! curl -fsSL --retry 3 -o "$tmp" \
            "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F$version/pdfium-linux-$arch.tgz" ||
            ! echo "$sha  $tmp" | sha256sum --check; then
            rm -- "$tmp"
            return 1
        fi
        mv "$tmp" "$archive" || return 1
    fi
    export PDFIUM_ROOT="$cache/$version-$arch"
    # Extract flat paths. Nested tar extraction needs openat2, missing under Rosetta.
    mkdir -p "$PDFIUM_ROOT/lib" "$PDFIUM_ROOT/licenses" "$PDFIUM_ROOT/include" || return 1
    tar -xzf "$archive" --strip-components=1 -C "$PDFIUM_ROOT/include" include/fpdfview.h include/fpdf_formfill.h || return 1
    tar -xzf "$archive" -C "$PDFIUM_ROOT" LICENSE || return 1
    tar -xzf "$archive" --strip-components=1 -C "$PDFIUM_ROOT/lib" lib/libpdfium.so || return 1
    tar -xzf "$archive" --strip-components=1 -C "$PDFIUM_ROOT/licenses" licenses || return 1
    export LIBRARY_PATH="$PDFIUM_ROOT/lib${LIBRARY_PATH:+:$LIBRARY_PATH}"
    export LD_LIBRARY_PATH="$PDFIUM_ROOT/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
}
setup_blaze_pdfium
