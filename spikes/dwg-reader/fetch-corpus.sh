#!/usr/bin/env bash
# Download LibreDWG's public test drawings (DWG R13 to 2018, DXF, and AutoCAD's own JPG renderings
# of the DWGs) into DIR/files, keeping LibreDWG's folder layout. Needs `gh` (signed in) and curl.
# About 220 files, 36 MB. The files stay out of this repo; see README.md.
set -euo pipefail
dir=${1:?usage: fetch-corpus.sh DIR}
mkdir -p "$dir"
cd "$dir"
{
  gh api repos/LibreDWG/libredwg/contents/test/test-data --jq '.[] | select(.type=="file") | .path' |
    grep -iE '\.(dwg|dxf)$'
  for d in 2000 2004 2007 2010 2013 2018 r14 r13; do
    gh api "repos/LibreDWG/libredwg/contents/test/test-data/$d" --jq '.[] | select(.type=="file") | .path' |
      grep -iE '\.(dwg|dxf|jpg)$'
  done
} > list.txt
wc -l < list.txt
xargs -P 8 -I{} sh -c 'f="{}"; out="files/${f#test/test-data/}"; mkdir -p "$(dirname "$out")"; curl -sfL -o "$out" "https://raw.githubusercontent.com/LibreDWG/libredwg/master/$f" || echo "FAIL $f"' < list.txt
find files -type f | wc -l
