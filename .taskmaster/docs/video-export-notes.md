# Exporting video: first notes

Rowan · started 2026-12-28 · for task #350 (backlog, a later major release). Nothing here is decided except where it says so.

## Export for Web

The owner's idea, 2026-12-28: a preset that makes **a set of files** which is as small as today's browsers allow and plays in all modern
ones, with **one slider from fast to most efficient**. The owner was a web developer and has a script that does this with FFmpeg. It works,
but it's very slow. It makes H.264, HEVC and VP9 at 1280 pixels, AV1 at 1920, and a WebP poster, all without sound.

A proposal for what the preset does:

- Two files are enough for most: **AV1**, which most visitors get, and **H.264** for everybody else. As far as we could find out, Safari
  plays AV1 only on Apple devices that decode it in hardware, so it can't stand alone. HEVC for older Apple devices is a third file that can
  be switched on. VP9 adds little. Check caniuse again before building this.
- A poster image (WebP or AVIF, which Blaze writes already).
- "Without sound" as a checkbox, for background videos. A width: 1920, 1280 or the original.
- Copy the finished `<video>` element: the sources in the right order (AV1, HEVC, H.264, since a browser takes the first one it can play), each
  with its full `type` and `codecs`, the poster, width and height. HEVC needs the `hvc1` tag for Safari, and an MP4 its index at the front.
- All or nothing: if one of the files fails, nobody should upload half a set.

## What was measured

Five seconds of Big Buck Bunny (1080p, 30 fps) on an M5 Ultra. One animated clip says little about other films, so repeat this with real
ones before relying on it. VMAF is a measure of how close the picture is to the original (100 is the same), against the original at 1080p.

| Encoder | Time | Size | VMAF |
|---|---|---|---|
| The script's AV1 (libaom, `-cpu-used 4`, 1920) | 65.8 s | 436 KB | 78.1 |
| SVT-AV1 preset 10, at the same size | 0.7 s | 445 KB | 74.9 |
| SVT-AV1 preset 6 | 1.6 s | 448 KB | 80.0 |
| SVT-AV1 preset 4 | 3.0 s | 436 KB | 80.5 |
| SVT-AV1 preset 2 | 12.8 s | 448 KB | 81.7 |

- libaom took 92% of the script's time. SVT-AV1 at preset 6 was about 40 times as fast and a little better at the same size.
- So the slider can be SVT-AV1's preset, from 10 to 2, with 6 in the middle. From there to the slow end it takes eight times as long for
  little more.

The files at 1280 pixels, measured against the original at 1280 (so these can't be compared with the table above):

| Encoder | Size | VMAF |
|---|---|---|
| x264, slow | 1064 KB | 90.1 |
| The Mac's H.264 (VideoToolbox, FFmpeg's defaults) | 1100 KB | 68.3 |
| The Mac's H.264, higher quality | 2590 KB | 84.0 |
| x265, medium | 558 KB | 86.5 |
| The Mac's HEVC | 617 KB | 67.2 |

**This is the catch.** x264 and x265 are GPL and can't ship with Blaze. The Mac's own encoders are fast, but the files are more than twice as
large for less quality. To try: VideoToolbox's better settings and more than one pass, Media Foundation on Windows, OpenH264 (BSD).

One way round it, as with OpenSCAD (#171): if somebody has an FFmpeg of their own with x264, Blaze could use that one. Web developers often do.

## Licenses to check

SVT-AV1 should be BSD with a patent grant, and Opus BSD. Read the current texts, and FFmpeg's own list, before choosing. An encoder is
large, so it's probably a component that's downloaded when it's first needed.
