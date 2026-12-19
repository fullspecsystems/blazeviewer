#!/bin/sh
# Two half-second chapters, same source as the poster tests.
set -eu
cd "$(dirname "$0")"
for ext in mp4 mkv; do
    ffmpeg -loglevel error -y -i "black_then_color.$ext" -f ffmetadata -i - \
        -map 0:v:0 -c copy -map_chapters 1 "chapters.$ext" <<'META'
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=500
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=500
END=1000
title=Épilogue
META
done
