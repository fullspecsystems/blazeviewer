#!/usr/bin/env bash
#
# Build the Linux **AppImage** inside a container — so you can produce it from a Mac (or
# Windows) with no Linux VM, and pick the target CPU arch.
#
# On Apple Silicon + OrbStack (or Docker Desktop), `linux/amd64` runs under Rosetta, so the
# **x86_64** AppImage most Linux users want builds at near-native speed. Pass `arm64` for the
# aarch64 build instead. The container is Ubuntu 22.04 (scripts/appimage.Dockerfile), so
# the AppImage runs on that release and later; inside it, this runs the normal
# scripts/release-linux.sh.
#
# Usage:
#   ./scripts/release-linux-docker.sh                 # x86_64 (default)
#   ./scripts/release-linux-docker.sh arm64           # aarch64
#   ./scripts/release-linux-docker.sh both            # x86_64 then aarch64
#   ./scripts/release-linux-docker.sh both --upload   # build both, then publish to the feed
#   DOCKER=podman ./scripts/release-linux-docker.sh
#
# --upload runs scripts/release-linux-upload.sh AFTER the build(s) succeed — from the host (it
# needs your ssh keys), scp'ing whatever this run produced to downloads.blazeviewer.app.
#
# The Linux gate runs FIRST (scripts/check-linux.sh: clippy -D warnings + tests + a release
# build, in the same container). release-linux.sh itself runs no tests, and CI's linux-gate lane
# needs a self-hosted Mac runner that is usually offline, so without this a Linux-only break
# would ship unnoticed (owner decision 2026-11-29: check Linux at release time, not per push).
# A failure stops the release before anything is built or uploaded. The gate runs once, on the
# first arch requested (amd64 for `both`, matching CI); lints and tests are arch-independent.
# --skip-gate exists for a deliberate rebuild of an already-gated commit; never for a release.
#
# Output: dist/BlazeViewer-<version>-<arch>.AppImage  (owned by you via the bind mount)
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$(pwd)"

ARCH_ARG="amd64"
UPLOAD=0
GATE=1
for a in "$@"; do
  case "$a" in
    --upload) UPLOAD=1 ;;
    --skip-gate) GATE=0 ;;
    amd64|x86_64|arm64|aarch64|both) ARCH_ARG="$a" ;;
    *) echo "usage: $0 [amd64|arm64|both] [--upload] [--skip-gate]" >&2; exit 1 ;;
  esac
done

case "$ARCH_ARG" in
  amd64|x86_64) ARCHES=(amd64) ;;
  arm64|aarch64) ARCHES=(arm64) ;;
  both) ARCHES=(amd64 arm64) ;;
esac

ENGINE="${DOCKER:-docker}"   # OrbStack provides the `docker` CLI; override for podman/etc.
# Same gate as the Linux CI lane: `command -v` only proves OrbStack's CLI shim is installed,
# not that its VM is up, so a stopped/half-booted OrbStack used to surface as a silent hang
# in the first `docker build` instead of a message here. See docker-preflight.sh.
# shellcheck source=scripts/docker-preflight.sh
source "$ROOT/scripts/docker-preflight.sh"
docker_preflight "$ENGINE" || exit 1

VERSION="$(grep -m1 '^version' crates/blaze-app/Cargo.toml | sed -E 's/.*"(.*)".*/\1/')"

build_arch() {
  local arch="$1" platform="linux/$1" image="blazeviewer-appimage-builder:$1"
  echo ">> Blaze Viewer AppImage  ($platform, via $ENGINE)"

  # 1. Builder image — cached; only rebuilds when the Dockerfile / toolchain pin change.
  "$ENGINE" build --platform "$platform" -t "$image" -f scripts/appimage.Dockerfile .

  # 2. Run the standard release script inside the container. A container-only target dir and a
  # cached registry volume keep it off the host's macOS `target/` and make repeat builds fast.
  # APPIMAGE_EXTRACT_AND_RUN avoids FUSE (no --privileged / /dev/fuse needed).
  "$ENGINE" run --rm --platform "$platform" \
    -v "$PWD":/src -w /src \
    -v "blazeviewer-target-2204-$arch:/cargo-target" \
    -v "blazeviewer-cargo-registry:/opt/cargo/registry" \
    -e CARGO_TARGET_DIR=/cargo-target \
    -e CARGO_INCREMENTAL=0 \
    -e APPIMAGE_EXTRACT_AND_RUN=1 \
    "$image" bash scripts/release-linux.sh
}

# 0. The Linux gate, before any build (see the header). check-linux.sh exits non-zero on any
# clippy warning, test failure or build error, and `set -e` stops the release there.
if [ "$GATE" -eq 1 ]; then
  echo ">> Linux gate first (clippy + tests + release build, ${ARCHES[0]})"
  bash scripts/check-linux.sh "${ARCHES[0]}"
  echo ""
else
  echo ">> WARNING: --skip-gate: no Linux clippy/tests for this build. Never for a release." >&2
fi

for arch in "${ARCHES[@]}"; do
  build_arch "$arch"
  triple=x86_64; [ "$arch" = arm64 ] && triple=aarch64
  bash scripts/test-appimage.sh "$arch" "dist/BlazeViewer-$VERSION-$triple.AppImage"
  echo ">> done -> dist/BlazeViewer-$VERSION-$triple.AppImage"
  echo ""
done

# 3. Publish (host-side; needs your ssh keys / YubiKey — runs after the container work).
if [ "$UPLOAD" -eq 1 ]; then
  echo ">> uploading to downloads.blazeviewer.app"
  bash scripts/release-linux-upload.sh
fi
