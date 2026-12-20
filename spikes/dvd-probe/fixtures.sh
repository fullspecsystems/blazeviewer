#!/bin/sh
# Run in a fresh scratch directory. DVD_AUTHOR_CONTAINER optionally names an
# existing disposable Linux container with this directory mounted at /dvd.
set -eu
author() {
    if [ -n "${DVD_AUTHOR_CONTAINER:-}" ]; then
        docker exec -w "/dvd/$standard" "$DVD_AUTHOR_CONTAINER" env VIDEO_FORMAT="$format" "$@"
    else
        VIDEO_FORMAT="$format" "$@"
    fi
}

for standard in ntsc pal; do (
    mkdir "$standard"
    cd "$standard"
    case "$standard" in
        ntsc) format=NTSC; height=480; rate=30000/1001; aspect=16:9; wide='widescreen="nopanscan"' ;;
        pal) format=PAL; height=576; rate=25; aspect=4:3; wide='' ;;
    esac
    # A short and a long title in the same VOB. The first title is an extra.
    for seconds in 3 12; do
        ffmpeg -nostdin -loglevel error -f lavfi -i "testsrc2=s=720x$height:r=$rate" \
          -f lavfi -i sine=frequency=440:sample_rate=48000 \
          -f lavfi -i sine=frequency=880:sample_rate=48000 \
          -map 0:v -map 1:a -map 2:a -t "$seconds" -target "$standard-dvd" \
          -g 15 -aspect "$aspect" -c:a ac3 -ac 2 -b:a 192k "$seconds.mpg"
    done
    # An asymmetric stripe catches swapped fields. Distinct colors catch
    # palette mistakes that a monochrome subtitle would miss.
    pattern='color=black:s=160x40,format=rgb24'
    pattern="$pattern,drawbox=x=8:y=8:w=144:h=24:color=white:t=fill"
    pattern="$pattern,drawbox=x=8:y=7:w=16:h=1:color=white:t=fill"
    pattern="$pattern,drawbox=x=24:y=12:w=32:h=16:color=red:t=fill"
    pattern="$pattern,drawbox=x=72:y=12:w=32:h=16:color=yellow:t=fill"
    ffmpeg -nostdin -loglevel error -f lavfi \
      -i "$pattern" \
      -frames:v 1 caption.png
    cat > sub.xml <<'XML'
<subpictures><stream>
  <spu start="00:00:02.00" end="00:00:04.00" image="caption.png" transparent="000000" xoffset="280" yoffset="390" force="yes"/>
  <spu start="00:00:07.00" end="00:00:09.00" image="caption.png" transparent="000000" xoffset="280" yoffset="390"/>
</stream></subpictures>
XML
    author sh -ec 'spumux -m dvd -s 0 sub.xml < 12.mpg > main.mpg'
    cat > disc.xml <<XML
<dvdauthor dest="disc">
  <vmgm/>
  <titleset><titles>
    <video format="$standard" aspect="$aspect" $wide/>
    <audio format="ac3" lang="en"/><audio format="ac3" lang="fr"/>
    <subpicture lang="es"/>
    <pgc><vob file="3.mpg"/></pgc>
    <pgc><vob file="main.mpg" chapters="00:00:00,00:00:04,00:00:08"/></pgc>
  </titles></titleset>
</dvdauthor>
XML
    author dvdauthor -x disc.xml
    author genisoimage -quiet -dvd-video -udf -o disc.iso disc
    author lsdvd -x disc
    ffmpeg -nostdin -loglevel error -analyzeduration 30000000 -probesize 32000000 -i disc/VIDEO_TS/VTS_01_1.VOB -map 0:s:0 -c copy -f data captions.spu
    # Split the tiny NTSC test programme on sector boundaries for the
    # application tests. Keep the contiguous authoring fixture intact.
    if [ "$standard" = ntsc ]; then
        mkdir -p split/VIDEO_TS
        cp disc/VIDEO_TS/*.IFO split/VIDEO_TS/
        for n in 1 2 3 4 5 6 7; do
            dd if=disc/VIDEO_TS/VTS_01_1.VOB of="split/VIDEO_TS/VTS_01_${n}.VOB" \
                bs=2048 skip=$(((n-1)*879)) count=879
        done
        cat split/VIDEO_TS/*.VOB | cmp - disc/VIDEO_TS/VTS_01_1.VOB
    fi
); done
