#!/usr/bin/env bash
# Regenerate the synthetic HDR test cards for the brightness audit (task #146,
# crates/blaze-decode/src/hdr_audit.rs). Flat grey (and colour) patches of known light, so they are safe in a
# public repo. Every encoder here is independent of the decoders under test.
#
# Needs: python3, avifenc (libavif), heif-enc (libheif + x265), cjxl (libjxl), ffmpeg (libx265).
#   brew install libavif libheif jpeg-xl ffmpeg
#
# Run from anywhere: writes next to this script. `generate-hdr-cards.sh color` makes only the
# colour cards (the grey row over six colour patches, make_card.py --color) and leaves the
# grey ones untouched; `grey` makes only those. Their clips are scripts/hdr/motion.sh's.
set -euo pipefail
cd "$(dirname "$0")"
what=${1:-all}

if [[ $what != grey ]]; then
  for spec in pq:16 hlg:18; do
    IFS=: read -r name tc <<<"$spec"
    python3 make_card.py "$name" --color "$name-color.png"
    # The same encodes as the grey cards. The encoder converts R'G'B' to BT.2020 YCbCr here,
    # so a matrix error in a decoder built on the same library (libheif) would cancel.
    avifenc -d 10 -y 444 --cicp "9/$tc/9" -r full -q 100 --ignore-icc \
      "$name-color.png" "$name-color.avif" >/dev/null
    heif-enc -b 10 --matrix_coefficients 9 --colour_primaries 9 \
      --transfer_characteristic "$tc" --full_range_flag 1 -p chroma=444 -q 95 \
      "$name-color.png" -o "$name-color.heic" >/dev/null
  done
  [[ $what == color ]] && { ls -la ./*-color.*; exit 0; }
fi

for spec in pq:16:smpte2084 hlg:18:arib-std-b67; do
  IFS=: read -r name tc trc <<<"$spec"

  # The source: a 16-bit RGB PNG with exact code values + a cICP chunk (BT.2020, PQ/HLG).
  python3 make_card.py "$name" "$name-card.png"

  # AVIF, 10-bit 4:4:4, full range, BT.2020 NCL — the shape Image I/O / WIC decode.
  avifenc -d 10 -y 444 --cicp "9/$tc/9" -r full -q 100 --ignore-icc \
    "$name-card.png" "$name-card.avif" >/dev/null

  # HEIC, 10-bit 4:4:4 (x265), same code points.
  heif-enc -b 10 --matrix_coefficients 9 --colour_primaries 9 \
    --transfer_characteristic "$tc" --full_range_flag 1 -p chroma=444 -q 95 \
    "$name-card.png" -o "$name-card.heic" >/dev/null

  # JPEG XL, lossless; cjxl takes the colour encoding from the PNG's cICP chunk.
  cjxl "$name-card.png" "$name-card.jxl" -d 0 >/dev/null 2>&1

  # A 3-frame HEVC clip, 10-bit 4:2:0 limited range, tagged in BOTH the bitstream (x265 VUI)
  # and the container (colr). FFmpeg trusts the VUI and AVFoundation the container, so a clip
  # tagged in only one place reads as SDR on one route.
  # Supply the exact limited-range samples. An RGB conversion here can
  # cancel an inverse range error in the decoder and hide a brightness bug.
  python3 make_card.py "$name" --yuv 3 --every 3 - | \
    ffmpeg -hide_banner -loglevel error -y -f rawvideo -pix_fmt yuv420p10le -s 384x64 \
    -framerate 30 -color_primaries bt2020 -color_trc "$trc" -colorspace bt2020nc -color_range tv -i - \
    -c:v libx265 \
    -x265-params "log-level=error:crf=4:colorprim=bt2020:transfer=$trc:colormatrix=bt2020nc:range=limited" \
    -color_primaries bt2020 -color_trc "$trc" -colorspace bt2020nc -color_range tv \
    -tag:v hvc1 "$name-card.mp4"
  # Fail loudly if the VUI lost the transfer (it has happened — see above).
  got=$(ffprobe -v error -select_streams v:0 -read_intervals %+#1 \
    -show_entries frame=color_transfer -of csv=p=0 "$name-card.mp4" | head -1 | tr -d ',')
  [[ "$got" == "$trc" ]] || { echo "$name-card.mp4: VUI transfer is '$got', want $trc" >&2; exit 1; }

  # The same stream in Matroska with no colour description in the container, like most HDR
  # MKVs: Windows' Matroska source then reports no transfer or primaries, so only the HEVC VUI
  # says the clip is HDR (vui.rs).
  ffmpeg -hide_banner -loglevel error -y -i "$name-card.mp4" -c copy \
    -color_primaries unknown -color_trc unknown -colorspace unknown "$name-card.mkv"
done

# A 4K60 PQ card, heavy enough that Windows decodes it on the GPU (mf_video_producer.rs). The
# YUV comes from make_card.py with exact code values (ffmpeg's RGB conversion lands 2 to 4
# codes high), scaled by pixel replication and letterboxed in video black. Six frames. Then
# a copy that displays rotated, which only a video processor can turn upright.
tags=(-color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc -color_range tv)
python3 make_card.py pq --yuv 6 - |
  ffmpeg -hide_banner -loglevel error -y -f rawvideo -pix_fmt yuv420p10le -s 384x64 \
    -framerate 60 "${tags[@]}" -i - -vf "scale=3840:640:flags=neighbor,pad=3840:2160:0:760:black" \
    -c:v libx265 -pix_fmt yuv420p10le \
    -x265-params "log-level=error:crf=4:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:range=limited" \
    "${tags[@]}" -tag:v hvc1 pq-card-4k.mp4
ffmpeg -hide_banner -loglevel error -y -display_rotation 90 -i pq-card-4k.mp4 -c copy pq-card-4k-rot90.mp4
ls -la ./*-card.*
