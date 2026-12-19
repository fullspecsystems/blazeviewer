# Playback diagnostics on Mac

Use the movie lab to exercise the actual player against a folder of movies.
It builds a separate, ad hoc signed **debug** app. It needs the normal Mac
build dependencies, Homebrew FFmpeg (including ffprobe) and Python 3.10+.

```sh
scripts/av-sync/build-soak.sh
python3 -B -m unittest discover -s scripts/av-sync
python3 -B scripts/av-sync/soak.py --display /path/to/movie.mkv
python3 -B scripts/av-sync/soak.py /path/to/movies --trial
caffeinate -i python3 -B scripts/av-sync/soak.py /path/to/movies --hours 7
```

The display check plays one file (at least 15 seconds long) for 12 seconds.
It sends three bursts of six AppKit screen-parameter notifications inside
the player. It changes no monitor settings and needs no sensor access.
Use an MKV with audio to exercise the shared video and audio clocks.
`display.json` must show 18 delivered notifications and **zero**
`display_draws` (synchronous Metal drawable requests in those callbacks).
The slowest burst is `display_max_us`. A burst taking 250 ms or more fails
the check, as do the usual playback issues. Checking drawable requests
catches the original bug even on an idle GPU. This simulates notification
delivery, leaving real display transitions for a separate hardware check.
In all modes, `screen_changes` counts notifications received during playback,
including any injected by this test.

The trial runs up to three short cases. The long run mixes pause, resume, a
forward seek, a rapid series of seeks and switching audio tracks with up to
two 75-minute uninterrupted sessions. It favors high resolution, high bit
rate, multiple audio tracks and a variety of codecs. The scan skips hidden
files, symlinks, clips under five minutes and files of 100 MB or less. To
recheck a specific stretch of a long movie first, set `BLAZE_TEST_ANCHOR`
to its absolute path within that folder. This case seeks to 58m30s and
plays for about eight minutes (one minute in a trial).

Each case gets a fresh, transparent, mouse-ignoring player with temporary
settings, playback muted inside Blaze and system media controls disabled.
The script requires the marked lab bundle. Swift rejects the lab flag outside
a debug build. Do not rebuild that bundle during a run. The optional
`caffeinate -i` wrapper keeps the Mac awake only for the command's lifetime.
It allows the display to sleep.

## Reading the results

The script prints a run directory name. Look under `target/movie-lab/` for
that directory. Create an empty file named `STOP` inside it to end the run
early. Each numbered JSON file is refreshed approximately every 15 seconds.
A null exit code means the case hasn't finished. The `finished` file gives
the case count and total elapsed time. A watchdog bounds a hung case.
Three incomplete cases in a row stop the run.

The reports are opt-in local test data. The parser keeps format facts,
timing, counters and fixed event labels. It discards filenames, titles,
raw diagnostics, audio and pixels. The media path is passed to the player
in its environment and to ffprobe as an argument. Use trusted test folders.
Delete the run directory when finished reviewing it.

- `paired` and `av_ms` measure usable audio/video clock pairs and p50, p95
  and p99 absolute clock difference in milliseconds. Samples are excluded
  while paused, within one second of commands or when the audio clock is over
  750 ms old. Three consecutive differences of 100 ms or more flag a run.
  `seek_clock_wait` flags three consecutive samples waiting for the audio
  clock to acknowledge a seek after the one-second settling period.
  These clocks cannot establish source lip sync or speaker/display latency.
- `worst_gap_ms` and `frame_stalls` measure the selected frames observed by
  the harness outside deliberate pauses and seeks. Gaps of 250 ms or more
  are flagged. `seek_ms` ends at the first selected frame within 1.5 seconds
  of the target. A later seek can supersede an earlier one.
- `timer_ticks` counts heartbeat intervals with timer assistance when display
  callbacks stop. `playing_timer_ticks` limits this to active playback.
  `main_gaps` flags missing heartbeats. A small poster submission says
  nothing about the final pixels. No screen capture is performed.
- The FFmpeg session exposes frame and clock measurements. Native playback
  has less coverage. Check `paired` and `frames` before interpreting a zero.
  An all-grey sequence, a variable frame rate or a rejected stale texture
  during a resize can produce a flag without a visible playback error.

For a manual session, `watch.py` monitors the regular local developer build
in the terminal. It is independent of this debug-only lab. `check.py` runs
the separate scripted audio sync check with generated media.
