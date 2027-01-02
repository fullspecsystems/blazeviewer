#!/usr/bin/env bash
# The **Linux gate** (task #71): clippy `-D warnings` + tests + a release build over the whole
# workspace, run inside the Ubuntu 22.04 appimage container — the only environment with the
# FFmpeg 8 / libheif 1.23 the `livephoto`+`libheif` build links (a stock `ubuntu-latest` runner
# does NOT have them, which is why this can't be a plain hosted job).
#
# Reusable: run it locally on a Mac/Windows via OrbStack/Docker, or from the self-hosted CI
# runner (same image, same command → the same result). `--locked` everywhere, so a drifted
# Cargo.lock fails the gate. The container installs the EXACT toolchain from rust-toolchain.toml
# (the Dockerfile reads it), and the first step asserts `rustc --version` matches the pin.
#
# This is the gate that would have caught the Linux-only dead code + new-compiler lints fixed in
# f71c0720 — CI never lints blaze-app (or the full graph) on Linux otherwise.
#
# Usage:  scripts/check-linux.sh [amd64|arm64]   (default amd64 — runs under Rosetta on Apple Silicon)
#         DOCKER=podman scripts/check-linux.sh
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$(pwd)"

ARCH="${1:-amd64}"
case "$ARCH" in
  amd64|x86_64) ARCH=amd64 ;;
  arm64|aarch64) ARCH=arm64 ;;
  *) echo "usage: $0 [amd64|arm64]" >&2; exit 1 ;;
esac
PLATFORM="linux/$ARCH"
IMAGE="blazeviewer-appimage-builder:$ARCH"
ENGINE="${DOCKER:-docker}" # OrbStack provides the `docker` CLI; override for podman/etc.

# Gate on the DAEMON answering, not just the CLI existing. OrbStack's `docker` shim stays on
# PATH while its VM is down, so the old `command -v` check passed and the `docker build` below
# was left to block on a dead socket — silently, for the job's whole 45-minute timeout, leaking
# a spinning orphan runner worker each time. docker-preflight.sh carries the full story.
# shellcheck source=scripts/docker-preflight.sh
source "$ROOT/scripts/docker-preflight.sh"
docker_preflight "$ENGINE" || exit 1

echo ">> Linux gate  ($PLATFORM, via $ENGINE)"

# Builder image — cached; rebuilds only when the Dockerfile or the rust-toolchain.toml pin change
# (the Dockerfile COPYs the pin file, so a bump invalidates the rust layer).
"$ENGINE" build --platform "$PLATFORM" -t "$IMAGE" -f scripts/appimage.Dockerfile .

# The full lint surface: every crate's OWN clippy runs (compiling a crate as a mere dependency does
# not run its lints — blaze-decode + blaze-ui both had fixes in f71c0720). Features are package-qualified
# to blaze-app so the non-livephoto crates (blaze-core, blaze-ui, …) don't get asked for a feature they lack;
# blaze-app/livephoto + blaze-app/libheif still pull the livephoto/libheif paths through blaze-app-core/blaze-decode.
CLIPPY_PKGS="-p blaze-app -p blaze-app-core -p blaze-ansi -p blaze-pict -p blaze-sit -p blaze-oldmac -p blaze-fonts -p blaze-core -p blaze-decode -p blaze-dvd -p blaze-tags -p blaze-source -p blaze-render -p blaze-hud -p blaze-ui"
TEST_PKGS="-p blaze-app -p blaze-app-core -p blaze-ansi -p blaze-pict -p blaze-sit -p blaze-oldmac -p blaze-fonts -p blaze-hud -p blaze-ui -p blaze-core -p blaze-decode -p blaze-dvd -p blaze-tags"
FEATURES="blaze-app/ffvideo,blaze-app/livephoto,blaze-app/libheif,blaze-app/linux-pdf"

# A container-only target dir (cached volume) keeps it off the host's macOS `target/`; the shared
# (BLAZE_LINUX_TARGET=folder puts it there, for a Mac whose own drive is full.)
# cargo registry volume is read-mostly. APPIMAGE_EXTRACT_AND_RUN isn't needed (no packaging here).
"$ENGINE" run --rm --platform "$PLATFORM" \
  -v "$PWD":/src -w /src \
  -v "${BLAZE_LINUX_TARGET:-blazeviewer-target-2204-$ARCH}:/cargo-target" \
  -v "blazeviewer-cargo-registry:/opt/cargo/registry" \
  -e CARGO_TARGET_DIR=/cargo-target \
  -e CARGO_INCREMENTAL=0 \
  "$IMAGE" bash -euo pipefail -c "
    echo '== toolchain (must match rust-toolchain.toml) =='
    rustc --version
    source scripts/setup-pdfium.sh
    echo '== clippy -D warnings (full workspace) =='
    cargo clippy --locked --all-targets $CLIPPY_PKGS --features $FEATURES -- -D warnings
    echo '== tests =='
    cargo test --locked --no-fail-fast $TEST_PKGS --features $FEATURES
    echo '== release build =='
    cargo build --release --locked -p blaze-app --features ffvideo,livephoto,libheif,linux-pdf
  "

echo ""
echo ">> Linux gate: PASS"
