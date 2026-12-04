#!/usr/bin/env bash
# Build the size pair and print each binary's size raw, stripped, and compressed (gzip -9, and
# lzfse where macOS's compression_tool exists). The acad row minus the base row is what acadrust
# adds. The app's real cost is smaller or equal: it already links some of acadrust's dependencies.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
mb() { echo "scale=2; $1/1000000" | bc; }
for v in base acad; do
  (cd "$here/size-$v" && cargo build --release -q)
  f="$here/size-$v/target/release/dwg-size-$v"
  strip -x -o "$f.stripped" "$f" 2>/dev/null || cp "$f" "$f.stripped"
  gz=$(gzip -9c "$f.stripped" | wc -c)
  lz=$(compression_tool -encode -a lzfse -i "$f.stripped" 2>/dev/null | wc -c || echo 0)
  printf '%-5s raw %6s MB  stripped %6s MB  gzip-9 %6s MB  lzfse %6s MB\n' "$v" \
    "$(mb "$(wc -c < "$f")")" "$(mb "$(wc -c < "$f.stripped")")" "$(mb "$gz")" "$(mb "$lz")"
done
