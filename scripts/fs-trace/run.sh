#!/bin/bash
# What an item that's opened on its own asks of the disk (task #316). See README.md.
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
work=$(cd "$work" && pwd -P); mkdir "$work/album" "$work/home"
clang -dynamiclib -O1 -Wall -mmacosx-version-min=13.0 -o "$work/fs_trace.dylib" scripts/fs-trace/fs_trace.c
features=(--features "${FEATURES:-ffvideo}")
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
test=$(cargo test --locked -p blaze-app-core --lib "${features[@]}" --no-run --message-format=json 2>/dev/null |
  sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -1)
HOME="$work/home" FS_TRACE="$work/album" FS_TRACE_LOG="$work/log" DYLD_INSERT_LIBRARIES="$work/fs_trace.dylib" \
  "$test" --ignored --exact app_core_impl::beside_tests::trace_of_an_item_alone --nocapture
