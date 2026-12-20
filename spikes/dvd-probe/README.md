# DVD-Video folder evaluation

**Recommendation, 2026-12-20.** Try the IFO and subtitle modules of
[oxideav-dvd 0.0.6](https://crates.io/crates/oxideav-dvd/0.0.6) on real,
unencrypted VIDEO_TS folders. The synthetic tests support using them for
linear titles. Keep disc images, menus and navigation commands out of the
first implementation. This standalone workspace adds no dependency to Blaze.

The crate uses the [MIT license](https://opensource.org/license/mit).
Keep its copyright and license notice with any distributed build that
incorporates it. Disabling default features leaves zero transitive crates.
[FFmpeg's dvdvideo demuxer](https://ffmpeg.org/ffmpeg-formats.html#dvdvideo)
requires a GPL-enabled build with libdvdnav and libdvdread. This experiment
uses ordinary MPEG program streams. Continue to review the actual libraries
distributed with Blaze against [FFmpeg's licensing guidance](https://ffmpeg.org/legal.html).

The app now has its own [DVD reader and playback tests](../../crates/blaze-dvd/tests/fixtures/README.md).
Run `cargo run --locked -p blaze-dvd --example dvd_probe -- /path/to/VIDEO_TS`
from the repository root to inspect the titles Blaze actually offers.

## Reproduce

From this directory with Rust 1.95 or newer, inspect an unencrypted disc
folder or its VIDEO_TS subdirectory. The CLI reads uppercase IFO files only,
prints title and stream metadata without paths, and writes no reports.
It assumes angle 1, reports languages enabled in the first program chain
and stops if it cannot map the chapters to a static cell plan. It cannot
verify the presence or playability of the media from IFO files alone.

```sh
cargo run --locked -- /path/to/disc/VIDEO_TS
```

The four opt-in tests use synthetic media only. Run from this directory
with ffmpeg, dvdauthor, spumux, genisoimage and lsdvd on PATH. These are
developer tools. The authoring script writes only into the scratch folder.
To run the last four tools in a container, set DVD_AUTHOR_CONTAINER to the
name of a running Linux container with that scratch folder mounted at /dvd.

```sh
export DVD_FIXTURES="$(mktemp -d)"
script="$PWD/fixtures.sh"
(cd "$DVD_FIXTURES" && "$script")
cargo test --locked --release -- --include-ignored
cargo clippy --locked --all-targets -- -D warnings
```

Remove the generated scratch directory when finished. The initial run used
FFmpeg 9.0.2, dvdauthor 0.7.2 and lsdvd 0.21. If encoder versions change
keyframe placement, check the chapter boundaries in the lsdvd output.

## What passed

Each disc shares one VOB between a three-second extra and a twelve-second
feature. The second title has three chapters, English and French AC-3 stereo
tracks and Spanish bitmap subtitles. The extra has no subtitle track enabled.

| Disc | Chapter starts from both the probe and lsdvd | Decoded streams matching source |
| --- | --- | --- |
| NTSC 720×480 widescreen | 0, 4, 8 s | 2 video, 4 audio |
| PAL 720×576 4:3 | 0, 4.2, 7.8 s | 2 video, 4 audio |

- The test takes the exact sector ranges from the cell plan, decodes them
  through the local FFmpeg CLI and compares video and audio hashes with
  the pre-authoring clips. This checks content and order. It does not test
  presentation timestamps, seeking or A/V sync. Only the synthetic test
  loads a complete VOB into memory.
- All four subtitle cues matched their forced/ordinary display commands,
  stop times within one tick, placement, field order, transparency and
  white, red and yellow pixels within two RGB levels. A default FFmpeg
  probe missed the late subtitle stream. Use IFO track information at open.
- In a separate local check, the Mac FFmpeg 8.1.3 libraries reported
  LGPL 2.1 or later and decoded the complete VOBs to 450 NTSC and 375 PAL
  video frames, plus 469 AC-3 frames per audio stream on each disc.

## Caveats and next test

- The documented DvdChapter.playback_time value covers the program chain.
  The probe sums selected cell durations to locate chapter starts. Check
  long NTSC titles against actual timestamps before using this for seeks.
- Both dual-filesystem images reproduced a UDF offset bug in 0.0.6.
  DvdDisc::from_reader put VIDEO_TS.IFO at sector 20 instead of 277, omitting
  the partition start of 257. Enumerating titles failed. The explicit
  ISO 9660 reader returned the same cell plans as the folders. The image
  test checks this discrepancy. It does not establish general ISO support.
- Next try a film spanning several VOBs and a disc with multiple episodes.
  Validate a seekable, read-only view of selected cells across file splits,
  timestamp resets, chapter seeks, language mapping, interlacing, audio
  sync and subtitle timing. Keep the original folder browsable if playback
  needs navigation commands or the title choice is ambiguous.
- Windows currently omits the MPEG program stream demuxer from the FFmpeg
  build in scripts/setup-libheif.ps1. Verify MPEG-2 playback independently.
  The shipping Linux build also needs a separate playback check. No
  cross-platform player integration was exercised here.
