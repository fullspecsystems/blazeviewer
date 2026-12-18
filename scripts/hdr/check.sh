#!/usr/bin/env bash
# Run at the repo root with the path to the Mach-O inside Blaze Viewer.app.
set -euo pipefail
out=target/hdr-check
mkdir -p "$out"
rustc --edition=2021 -D warnings --test scripts/hdr/check.rs -o "$out/selftest"
"$out/selftest"
rustc --edition=2021 -D warnings -O scripts/hdr/check.rs -o "$out/check"
swiftc -parse-as-library -O scripts/hdr/capture.swift -o "$out/capture"
if [[ "${1:-}" != --self-test ]]; then
    exec "$out/check" "$@"
fi
