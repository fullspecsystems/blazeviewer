# Video test fixtures (tasks #79, #84)

Tiny committed clips for the poster/metadata probes (`mf_poster.rs` tests) and the
FFmpeg producer/poster (`ffmpeg/` tests, `--features ffvideo`). All lavfi-generated
(no provenance/licensing exposure). Windows tests that depend on an optional decoder
need a machine with that codec. The **FFmpeg tests also use the VP8/VP9/MKV fixtures
below** — those decoders are built into every FFmpeg, so committing them is safe.

## fields.mpg (#207)

Twelve top-field-first MPEG-2 pictures from 24 distinct source frames.
Auto restores the 59.94 Hz cadence, including both fields at end of stream.

```sh
ffmpeg -f lavfi -i "testsrc2=size=160x96:rate=60000/1001" \
  -vf tinterlace=interleave_top -frames:v 12 -flags +ilme+ildct \
  -c:v mpeg2video -g 6 -bf 0 -q:v 4 -f mpeg fields.mpg
```

## fields-bff.avi (#207)

The reverse field order, in an AVI whose clock advances once per picture.
Rounding a second field back to that clock loses half the motion.

```sh
ffmpeg -f lavfi -i "testsrc2=size=160x96:rate=60000/1001" \
  -vf tinterlace=interleave_bottom -frames:v 12 -flags +ilme+ildct \
  -c:v mpeg2video -g 6 -bf 0 -q:v 4 -f avi fields-bff.avi
```

## red.flv (#458)

Two seconds of red in Flash's Sorenson H.263, 32 pixels wide, ten pictures a second. `ffmpeg/old_film_tests.rs` makes it bit by bit
and checks the file: `WRITE_FIXTURES=1 cargo test -p blaze-decode --features ffprobe --lib old_film` on Windows.

## disc-still.m2ts (#198)

Run `python3 generate-disc-still.py` to generate one 1080p MPEG-2 picture
with a single clock-only packet. Smaller files did not reproduce Media
Foundation's empty read. The packet test runs without a video decoder.
The poster test skips the specific missing-codec error on Windows.

## frame_index.ts

`frame_index.mp4` in a transport stream: 30 frames at 30 fps, frame k a flat
grey of 16 + 8k. The muxer starts timestamps at about 1.47 s, so Media
Foundation's clock (which starts at the first PCR) is ahead of the first
frame. Checks that a seek sent before the first frame lands on the same
picture as one sent during playback. `generate-frame-index.sh` writes both.

## seek-gop.m2ts (#195)

Twelve seconds of grey at 24 fps with keyframes every five seconds.
Tests the actual FFmpeg playback loop when a transport seek lands between
keyframes or beyond the last one. Regenerate in this directory with

~~~sh
ffmpeg -f lavfi -i color=c=gray:size=160x96:rate=24:duration=12 -c:v libx264 -g 120 -keyint_min 120 -sc_threshold 0 -pix_fmt yuv420p -mpegts_m2ts_mode 1 -an seek-gop.m2ts
~~~

## longgop.mkv / shortgop.mkv (seek-robustness plan §T3)

320×240 @ 24 fps, 30 s, H.264 + a 440 Hz AAC tone. Identical but for GOP length:

- **longgop.mkv** — 5 s GOP (keyframes at 0/5/10/15/20/25 s). The H1
  pre-roll-starvation repro: a 2 s hop inside a 5 s GOP decodes a long
  `DoNotDisplay` pre-roll. Used by the demux seek-contract tests (`seek_lands_on_
  keyframe_at_or_before_target`, `seek_exactly_on_keyframe`, `seek_near_eos_…`).
- **shortgop.mkv** — 0.5 s GOP. The control: the same seek property must hold on it
  before AND after any seek fix, so a long-GOP-only regression can't hide.

Regen (both): `./generate-gop-fixtures.sh`. ⚠ These carry **no burned-in timecode** —
this box's ffmpeg lacks `drawtext`. That is fine for the Rust demux seek tests (they
assert packet timestamps, not the picture); the Swift **visual** harness (plan §T2)
must regenerate them on a `--enable-libfreetype` ffmpeg, which the script does
automatically when `drawtext` is present.

## black_then_color.mp4

64×64 @ 30 fps, ~1 s, H.264 yuv420p, no audio: ~12 black frames then solid orange —
exercises the first-non-black mean-luma walk (the poster must skip the lead-in).

Regen:

```sh
ffmpeg -y -f lavfi -i "color=black:size=64x64:rate=30:duration=0.4" \
       -f lavfi -i "color=orange:size=64x64:rate=30:duration=0.6" \
       -filter_complex "[0:v][1:v]concat=n=2:v=1:a=0" \
       -c:v libx264 -pix_fmt yuv420p -crf 30 black_then_color.mp4
```

## color_with_tone.mp4

64×64 @ 30 fps, 1 s, H.264 + a 440 Hz AAC tone — exercises `has_audio` detection
(the producer's `Opened` event, phase 5's start-the-audio-player signal).

Regen:

```sh
ffmpeg -y -f lavfi -i "color=orange:size=64x64:rate=30:duration=1" \
       -f lavfi -i "sine=frequency=440:duration=1" \
       -c:v libx264 -pix_fmt yuv420p -crf 30 -c:a aac -b:a 32k -shortest color_with_tone.mp4
```

## color_vp9.webm / color_vp8.webm (task #84)

64×64 @ 30 fps, 1 s, solid orange, VP9 / VP8 in WebM, no audio — the macOS-fallback
flagship formats (AVFoundation can't demux WebM or decode VP8/VP9) through the FFmpeg
producer end-to-end.

Regen:

```sh
ffmpeg -y -f lavfi -i "color=orange:size=64x64:rate=30:duration=1" \
       -c:v libvpx-vp9 -pix_fmt yuv420p -b:v 50k color_vp9.webm
ffmpeg -y -f lavfi -i "color=orange:size=64x64:rate=30:duration=1" \
       -c:v libvpx -pix_fmt yuv420p -b:v 50k color_vp8.webm
```

## black_then_color.mkv (task #84)

The `black_then_color.mp4` content re-muxed as H.264-in-Matroska — the "MKV commonly
wraps H.264" case AVFoundation can't demux. Same poster-walk contract as the mp4.

Regen: the `black_then_color.mp4` command with an `.mkv` output name.

## rotated90.mp4 (task #84)

64×32 @ 30 fps, 1 s, orange, H.264 with a 90° display-matrix — the FFmpeg
producer/poster must emit upright 32×64 frames (rotation applied post-scale).

Regen:

```sh
ffmpeg -y -f lavfi -i "color=orange:size=64x32:rate=30:duration=1" \
       -c:v libx264 -pix_fmt yuv420p -crf 30 /tmp/src.mp4
ffmpeg -y -display_rotation 90 -i /tmp/src.mp4 -c copy rotated90.mp4
```

## multitrack.mkv / multitrack.mp4 (task #98)

The media-track catalog fixtures — one file per *backend*, because the two backends
honestly enumerate differently (see `.taskmaster/docs/98-phase0-spike-findings.md`).

**`multitrack.mkv`** (~20 KB) is the FFmpeg reference: 64×64 H.264 + **2 audio** (AAC
stereo `eng` *default*; AC-3 5.1 `fra` titled "Director's Commentary" with the `comment`
disposition — the commentary-by-title *and* by-disposition case) + **4 subtitles** (SubRip
`eng` *default*; SubRip `eng` *forced+hearing_impaired* titled "English SDH"; a **bitmap
PGS** track `spa`; SubRip `jpn` titled "日本語字幕" — non-Latin title *and* language).

**`multitrack.mp4`** (~13 KB) is the AVFoundation fixture: 2 AAC tracks (`eng` default /
`fra`) + 2 tx3g subtitle tracks (`eng` default / `fra` forced). AVFoundation expands those
2 subtitle tracks into **4** legible options (it synthesizes forced-only variants) — the
tests assert that, since it is what the backend really reports.

> **The PGS track is hand-built.** FFmpeg has no PGS encoder and refuses text→bitmap
> subtitle transcoding, so `bitmap.sup` is generated by a small script that emits the raw
> HDMV Presentation Graphic Stream segments (PCS/WDS/PDS/ODS/END, then a clearing display
> set) for one 8×8 opaque square, and muxed with `-c:s copy`. FFmpeg's `sup` demuxer reads
> it back as a genuine `hdmv_pgs_subtitle` stream.

Regen:

```sh
printf '1\n00:00:00,100 --> 00:00:00,900\nHello\n'        > eng.srt
printf '1\n00:00:00,100 --> 00:00:00,900\n[door creaks]\n' > sdh.srt
printf '1\n00:00:00,100 --> 00:00:00,900\nこんにちは\n'      > jpn.srt

# bitmap.sup — a minimal one-cue PGS stream (no FFmpeg encoder exists for this).
python3 - > bitmap.sup <<'PY'
import struct, sys
def seg(pts, typ, payload):
    return b"PG" + struct.pack(">IIB H", pts, 0, typ, len(payload)) + payload
def rle_solid(w, h, color):
    out = b""
    for _ in range(h):
        n = w
        while n > 0:
            run = min(n, 63); out += bytes([0x00, 0x80 | run, color]); n -= run
        out += b"\x00\x00"          # end of line
    return out
W = H = 64; OW = OH = 8
start, end = int(0.1 * 90000), int(0.9 * 90000)
pcs = lambda num, state, objs: struct.pack(">HHBHBBBB", W, H, 0x10, num, state, 0, 0, len(objs)) + \
      b"".join(struct.pack(">HBBHH", o, w, 0, x, y) for (o, w, x, y) in objs)
data = struct.pack(">HH", OW, OH) + rle_solid(OW, OH, 1)
out  = seg(start, 0x16, pcs(0, 0x80, [(0, 0, 28, 28)]))
out += seg(start, 0x17, struct.pack(">BBHHHH", 1, 0, 28, 28, OW, OH))
out += seg(start, 0x14, struct.pack(">BB", 0, 0) + struct.pack(">BBBBB", 1, 235, 128, 128, 255))
out += seg(start, 0x15, struct.pack(">HBB", 0, 0, 0xC0) + len(data).to_bytes(3, "big") + data)
out += seg(start, 0x80, b"") + seg(end, 0x16, pcs(1, 0x00, [])) + seg(end, 0x80, b"")
sys.stdout.buffer.write(out)
PY

ffmpeg -y -f lavfi -i "color=orange:size=64x64:rate=30:duration=1" \
  -f lavfi -i "sine=frequency=440:duration=1" \
  -f lavfi -i "sine=frequency=220:duration=1:sample_rate=48000" \
  -i eng.srt -i sdh.srt -i bitmap.sup -i jpn.srt \
  -map 0:v -map 1:a -map 2:a -map 3:s -map 4:s -map 5:s -map 6:s \
  -c:v libx264 -pix_fmt yuv420p -crf 40 \
  -c:a:0 aac -b:a:0 32k -ac:a:0 2 -c:a:1 ac3 -b:a:1 96k -ac:a:1 6 \
  -c:s:0 subrip -c:s:1 subrip -c:s:2 copy -c:s:3 subrip \
  -metadata:s:a:0 language=eng -disposition:a:0 default \
  -metadata:s:a:1 language=fra -metadata:s:a:1 "title=Director's Commentary" -disposition:a:1 comment \
  -metadata:s:s:0 language=eng -disposition:s:0 default \
  -metadata:s:s:1 language=eng -metadata:s:s:1 "title=English SDH" -disposition:s:1 forced+hearing_impaired \
  -metadata:s:s:2 language=spa \
  -metadata:s:s:3 language=jpn -metadata:s:s:3 "title=日本語字幕" \
  -t 1 multitrack.mkv

ffmpeg -y -f lavfi -i "color=orange:size=64x64:rate=30:duration=1" \
  -f lavfi -i "sine=frequency=440:duration=1" -f lavfi -i "sine=frequency=220:duration=1" \
  -i eng.srt -i sdh.srt \
  -map 0:v -map 1:a -map 2:a -map 3:s -map 4:s \
  -c:v libx264 -pix_fmt yuv420p -crf 40 -c:a aac -b:a 32k -ac 2 -c:s mov_text \
  -metadata:s:a:0 language=eng -disposition:a:0 default \
  -metadata:s:a:1 language=fra -disposition:a:1 comment \
  -metadata:s:s:0 language=eng -disposition:s:0 default \
  -metadata:s:s:1 language=fra -disposition:s:1 forced \
  -tag:v avc1 -t 1 multitrack.mp4
```

## hdr_pq.mp4 (task #84)

64×64 @ 30 fps, 1 s, orange, HEVC 10-bit PQ (smpte2084 / bt2020 / bt2020nc) — the
FFmpeg fp16 HDR path (plan §9): frames must leave as scene-linear scRGB Rgba16F,
never tone-mapped RGBA8.

Regen:

```sh
ffmpeg -y -f lavfi -i "color=orange:size=64x64:rate=30:duration=1" \
       -c:v libx265 -pix_fmt yuv420p10le \
       -x265-params "colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc" \
       -tag:v hvc1 hdr_pq.mp4
```

## hdr_pq.mkv (macos-video-smoothness §4)

The same HEVC PQ stream remuxed into **Matroska** — proves HDR metadata carriage
is container-independent on the Session route, which is what plays MKVs on macOS
now (the sample-buffer route is parked). Same fp16 contract as `hdr_pq.mp4`.

Regen:

```sh
ffmpeg -i hdr_pq.mp4 -c copy hdr_pq.mkv
```

## dovi_p5.mp4 (Windows Dolby Vision route)

`hdr_pq.mp4` with a hand-written Dolby Vision `dvcC` box after its `hvcC`: Profile 5,
level 6, base-layer compatibility 0. The pictures carry no RPU, so this tests detection
and the Windows routing gate only, never colour mapping. Real mapping checks use the
opt-in clips in the Blu-ray plan's Handoff.

Regen:

```sh
python generate-dovi-header.py
```

## two-track.m2ts

The Mac track menu needs FFmpeg stream indices for AVCHD playback. AVFoundation
can read this file's video while reporting no audio. Regenerate with FFmpeg.

```sh
ffmpeg -f lavfi -i color=s=320x180:r=24 -f lavfi -i anullsrc=r=48000:cl=stereo \
  -t 1 -map 0:v -map 1:a -map 1:a -c:v libx264 -threads 2 -c:a ac3 -b:a 96k \
  -mpegts_m2ts_mode 1 -metadata:s:a:0 language=eng -metadata:s:a:1 language=fra two-track.m2ts
```

## frame_index_24.mp4

24 frames at 24 fps, frame *k* a flat grey of luma 16 + 8k, H.264 with two
B-frames and an edit list. Media Foundation floors MP4 sample times to 100 ns,
so several frames (0.25 s among them) arrive just before their exact time. The
seek tests use it to check that a seek still lands on that frame. 2.2 KB.

```sh
ffmpeg -f lavfi -i "color=black:s=64x64:r=24:d=1" -vf "geq=lum='16+8*N':cb=128:cr=128" \
  -frames:v 24 -c:v libx264 -preset veryslow -bf 2 -g 24 -keyint_min 24 -sc_threshold 0 \
  -pix_fmt yuv420p -an frame_index_24.mp4
```

## sound_only.mp4

Half a second of a 440 Hz tone, AAC in MP4, with no video stream: an ambiguous container
that holds only sound (task #179, audio plan §4). Identification calls it audio, and the
app plays it as a song. 3 KB.

```sh
ffmpeg -f lavfi -i "sine=frequency=440:sample_rate=44100:duration=0.5" -c:a aac -b:a 32k \
  -map_metadata -1 -fflags +bitexact -movflags +faststart sound_only.mp4
```

## sound_only.avi

A quarter of a second of a 440 Hz tone, 8 kHz PCM in AVI, with no video stream: the
AVI case of `sound_only.mp4` (task #179). 10 KB.

```sh
ffmpeg -f lavfi -i "sine=frequency=440:sample_rate=8000:duration=0.25" -c:a pcm_s16le \
  -map_metadata -1 -fflags +bitexact sound_only.avi
```

## sound_only.flv

A second of a 440 Hz tone in a Flash file, packed with Nellymoser as the players in web pages recorded it, and no picture. Its header says nothing about what's in it
(task #458). 7 KB.

```sh
ffmpeg -f lavfi -i "sine=frequency=440:duration=1" -ac 1 -ar 22050 -c:a nellymoser \
  -map_metadata -1 -fflags +bitexact sound_only.flv
```

## breaks-off.rm

Two seconds of a test picture and a tone as RealMedia (RealVideo 2 and AC-3), and the last quarter of the file is cut off. FFmpeg says "invalid data" at the end of it, and
not that the file is over. 17 KB.

```sh
ffmpeg -f lavfi -i "testsrc=size=96x64:rate=15:duration=2" -f lavfi -i "sine=440:duration=2" \
  -c:v rv20 -b:v 40k -g 15 -c:a ac3 -ac 1 -b:a 32k -map_metadata -1 whole.rm
head -c $(($(stat -f %z whole.rm) * 73 / 100)) whole.rm > breaks-off.rm
```
