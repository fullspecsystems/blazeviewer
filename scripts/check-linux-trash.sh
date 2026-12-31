#!/usr/bin/env bash
# Deleting for good from the real Trash on Linux (task #412), in a container that's thrown away.
#
#   scripts/check-linux-trash.sh [SOURCE]
#
# Runs the ignored test `only_ours_goes_from_the_real_trash` with a made-up home folder. Never run that test outside a container: the Trash it empties
# items from would be somebody's. Needs Docker or OrbStack and the image of scripts/check-linux.sh.
set -euo pipefail

SRC="$(cd "${1:-$(dirname "$0")/..}" && pwd)"
IMAGE="${BLAZE_LINUX_IMAGE:-blazeviewer-appimage-builder:arm64}"
PLATFORM="${BLAZE_LINUX_PLATFORM:-linux/arm64}"

docker run --rm --platform "$PLATFORM" \
  -v "$SRC":/src:ro -w /src \
  -v blazeviewer-target-2204-arm64:/cargo-target -v blazeviewer-cargo-registry:/opt/cargo/registry \
  -e CARGO_TARGET_DIR=/cargo-target -e CARGO_INCREMENTAL=0 -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" \
  "$IMAGE" bash -euo pipefail -c '
    export HOME=/tmp/made-up-home BLAZE_REAL_TRASH=1
    mkdir -p "$HOME"
    cargo test --locked -p blaze-app-core --lib -- trashed only_ours_goes
    cargo test --locked -p blaze-app-core --lib -- --ignored --nocapture only_ours_goes_from_the_real_trash'
