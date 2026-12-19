#!/usr/bin/env bash
# Regenerate the silent playback probes. Requires python3 and ffmpeg with libx265.
#
#   {pq,hlg}-motion.mp4       10-bit HEVC Main 10, the usual HDR video
#   {pq,hlg}-motion.mkv       the same stream in Matroska with no Colour element, so
#                             only the HEVC VUI says it is HDR (Windows reads it there)
#   {pq,hlg}-motion-8bit.mp4  8-bit HEVC Main, which Windows must decode as NV12
#   {pq,hlg}-motion-4k.mp4    10-bit at 4K60, heavy enough that Windows decodes on the GPU
#
# make_card.py writes the YUV, counter included. ffmpeg's RGB to limited-range 10-bit
# conversion lands each patch 2 to 4 codes high, and its drawbox filter quietly turns a
# 10-bit clip into an 8-bit one. The input carries the output's colour tags, or ffmpeg
# inserts a conversion that moves the 8-bit patches a code.
set -euo pipefail
cd "$(dirname "$0")"
card=../../crates/blaze-decode/tests/fixtures/hdr/make_card.py
for spec in pq:smpte2084 hlg:arib-std-b67; do
    IFS=: read -r name trc <<<"$spec"
    tags=(-color_primaries bt2020 -color_trc "$trc" -colorspace bt2020nc -color_range tv)
    x265="log-level=error:crf=4:colorprim=bt2020:transfer=$trc:colormatrix=bt2020nc:range=limited"
    # clip BITS RATE FRAMES EVERY OUTPUT [FILTERS]
    clip() {
        local pix=yuv420p10le
        [[ $1 == 8 ]] && pix=yuv420p
        python3 "$card" "$name" --yuv "$3" --bits "$1" --every "$4" - |
            ffmpeg -hide_banner -loglevel error -y -f rawvideo -pix_fmt "$pix" -s 384x64 \
                -framerate "$2" "${tags[@]}" -i - ${6:+-vf "$6"} -c:v libx265 -pix_fmt "$pix" \
                -x265-params "$x265" "${tags[@]}" -tag:v hvc1 "$5"
    }
    clip 10 8 256 1 "$name-motion.mp4"
    clip 8 8 256 1 "$name-motion-8bit.mp4"
    # Nearest-neighbour scaling keeps the code values; the padding is video black.
    clip 10 60 256 1 "$name-motion-4k.mp4" "scale=3840:640:flags=neighbor,pad=3840:2160:0:760:black"
    ffmpeg -hide_banner -loglevel error -y -i "$name-motion.mp4" -c copy \
        -color_primaries unknown -color_trc unknown -colorspace unknown "$name-motion.mkv"
done
