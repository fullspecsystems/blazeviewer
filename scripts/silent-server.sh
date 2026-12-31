#!/usr/bin/env bash
# A server that goes silent without saying that it's gone (task #391), and Blaze in the middle of it.
#
#   scripts/silent-server.sh [SOURCE]
#
# In a Linux container: a small file server (bindfs) at /mnt/nas, which Blaze takes for another drive. The test
# `a_silent_server_never_holds_the_window` stops it with SIGSTOP and does everything a person can do. It measures how long
# the window's thread is held each time. Needs Docker or OrbStack and the image of scripts/check-linux.sh.
set -euo pipefail

SRC="$(cd "${1:-$(dirname "$0")/..}" && pwd)"
IMAGE="${BLAZE_LINUX_IMAGE:-blazeviewer-appimage-builder:arm64}"
PLATFORM="${BLAZE_LINUX_PLATFORM:-linux/arm64}"

docker run --rm --platform "$PLATFORM" \
  --device /dev/fuse --cap-add SYS_ADMIN --security-opt apparmor=unconfined \
  -v "$SRC":/src:ro -w /src \
  -v blazeviewer-target-2204-arm64:/cargo-target -v blazeviewer-cargo-registry:/opt/cargo/registry \
  -e CARGO_TARGET_DIR=/cargo-target -e CARGO_INCREMENTAL=0 -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" \
  "$IMAGE" bash -euo pipefail -c '
    command -v bindfs >/dev/null || { apt-get update -qq; apt-get install -y -qq bindfs; } >/dev/null 2>&1
    mkdir -p /tmp/real /mnt/nas
    # Nothing is kept from one question to the next, or a short memory would hide who asks.
    bindfs -o attr_timeout=0,entry_timeout=0,negative_timeout=0 /tmp/real /mnt/nas
    export BLAZE_SILENT_SHARE=/mnt/nas
    export BLAZE_SILENT_STOP="pkill -STOP -x bindfs" BLAZE_SILENT_GO="pkill -CONT -x bindfs"
    cargo test --locked -p blaze-app-core --lib --features ffvideo \
      -- --ignored --nocapture --test-threads=1 a_silent_server_never_holds_the_window
  '
