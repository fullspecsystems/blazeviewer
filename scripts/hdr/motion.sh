#!/usr/bin/env bash
# Regenerate the small, silent playback probes. Requires ffmpeg with libx265.
set -euo pipefail
cd "$(dirname "$0")"
cards=../../crates/blaze-decode/tests/fixtures/hdr
# A frame counter in the last 12 columns, clear of the sampled interiors.
# Bit zero is at the top. The greys are identical on every frame.
filters="scale=out_color_matrix=bt2020nc:out_range=tv,format=yuv420p10le"
for bit in {0..7}; do
    filters+=",drawbox=x=372:y=$((bit*8)):w=12:h=8:c=black:t=fill:enable='mod(floor(n/$((1<<bit))),2)'"
done
for spec in pq:smpte2084 hlg:arib-std-b67; do
    IFS=: read -r name trc <<<"$spec"
    ffmpeg -hide_banner -loglevel error -y -loop 1 -framerate 8 -i "$cards/$name-card.png" \
        -frames:v 256 -vf "$filters" -c:v libx265 -pix_fmt yuv420p10le \
        -x265-params "log-level=error:crf=4:colorprim=bt2020:transfer=$trc:colormatrix=bt2020nc:range=limited" \
        -color_primaries bt2020 -color_trc "$trc" -colorspace bt2020nc -color_range tv \
        -tag:v hvc1 "$name-motion.mp4"
done
