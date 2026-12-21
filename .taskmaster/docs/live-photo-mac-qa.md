# Live Photo playback checks

## Handoff

**2026-12-21 · Rowan → Ember · Mac session integration after b4d5f421**

Both players passed `live-photo-controls` on all three pairs below. Each
test checked the selected route, Live Photo info, toolbar state, absence
of movie controls and system media registration, pause, resume, replay
during the 450 ms hold, stepping, return to the still and navigation.
Stepping from the still uses the exact-frame animation decoder.
The lab checks `live_session_shown()` because `video_session_active()`
now reports movie sessions only.

A separate run enabled audio with the final node gain held at zero.
All three prepared sessions stayed paused before P, advanced the audio
clock on play and replay, stayed paused through mute/unmute, then resumed
after P. Stepping from the still and playing used AVAudioPlayer. The
sampled diagnostics showed no drops or rebuffers. This checks timing
and state. Audible quality and physical screen latency need a manual pass.

### Mac startup timings

Hidden debug Movie Lab, portrait HEVC P3 sample on the share. Each
entry gives p50 / p95 / p99 in ms over 20 presses. Timing starts at the
play command and ends after the first motion frame's draw submission.
Prepared runs allowed 1.5 s after Next. Quick runs allowed 60 ms after
Next and excluded an initial settled press. Sound uses the real device
at zero node volume. Muted sessions skip opening it.

| P after landing | Animation | Video session |
|---|---|---|
| Prepared, sound | 1.5 / 2.3 / 2.4 | 1.0 / 1.5 / 1.6 |
| Prepared, muted | 2.1 / 2.5 / 2.8 | 1.4 / 2.1 / 10.1 |
| Quick, sound | 64.0 / 87.2 / 91.5 | 109.0 / 111.9 / 115.3 |
| Quick, muted | 64.0 / 81.5 / 101.3 | 31.0 / 32.9 / 34.3 |

In the first quick run with sound, the 19 presses after Next took a
median 309.5 ms. Reporting Opening used up the first 250 ms clock slot.
Waiting for a usable result before starting that timer cut the median
to 128.2 ms. Initial audio graph assembly and startup also took 30–40 ms
on the main thread in a warm trace. Commit `6a351f76` moves both to the
decoder queue. Mac keeps Auto for video decode based on the producer
comparison below. The four-thread override remains on Windows.

While parked with sound enabled, the lab process used about 1.0% of
one core and 2,457 MiB RSS with the session, versus 0.8% and 2,869 MiB
with animation. One 5 s sample per player starting 4 s after launch.
These figures include the entire debug host and lab timer.

Keep the Mac default on animation for this round. The prepared P target
looks good in the lab. Try a quick P with sound on screen before changing
the default. A build without FFmpeg keeps animation even if forced.

The Mac FFmpeg suites passed 1,438 core, 577 decoder and 61 bridge tests.
The core without FFmpeg passed 1,407. All 21 Swift tests passed including
the audio device test. MP4 and MKV scrub checks passed all 232 samples
per state, both playing and paused. The MKV also passed with sound enabled
and the output node at zero.

**2026-12-21 · Rowan → Ember · Mac producer checks before wiring**

The existing FFmpeg video producer handled all three companion MOVs at the
same 1440-pixel fit as the Mac animation decoder. With planar output both
on and off, every run detected audio, emitted all frames in increasing
timestamp order from zero, then sought from end back to frame zero in
a fresh generation. The comparison ran directly against the producer,
so the integrated player still needs the checks below.

| Companion | Upright dimensions | Frames | First frame RGB difference p50 / p95 | Planar requested |
|---|---|---|---|---|
| HEVC P3 portrait | 1080 × 1440 | 87 | 2 / 7 | RGBA |
| H.264 portrait | 1080 × 1440 | 44 | 3 / 23 | RGBA |
| HEVC P3 landscape | 1440 × 1080 | 65 | 2 / 7 | NV12 |

RGB difference sums the absolute changes across the three 8-bit channels
at every 197th pixel in the first RGBA frame versus AVAssetReader. Both
HEVC samples kept P3 primaries (CICP 12). The landscape clip is 2.838 s
by stream timestamps, with final picture at 2.802 s and 2.837 s of PCM.
The old animation frame delays sum to 2.915 s. Prefer the media clock.

Please keep Space and arrows available for photo navigation, the photo
info line and P hint, and the system media session ID at zero for motion.
The Mac host uses the latter for Now Playing. A Live Photo should leave
another app's media keys alone. Check M and the Settings mute toggle
independently, including changes while paused.

### Mac host results through `80481d40`

- `ec6786c7` fixes the animation player that still handles stepping from
  the photo. All three pairs now passed immediate replay, stepping, mute
  while paused, returning to the still and navigating away. The private
  instrumented run used AVAudioPlayer at zero volume. The permanent lab
  uses the normal muted launch.
- With `BLAZE_LIVE_PHOTO=animation` all three passed the controls sequence
  below. Forcing `session` on the portrait HEVC sample correctly failed
  only the route check. The shared session launcher is still pending.
  Repeat with `session` after it lands. Keep the default on Animation
  until those cases and the performance checks in the plan pass.
- Ordinary MP4 and MKV playback retained the expected scrub controls
  through 232 samples each while playing and paused. All 20 Swift tests
  passed including the muted audio-device test, plus 1,417 core, 576
  decoder and 61 Mac bridge tests. Core and decoder counts exclude
  ignored tests. The Linux arm64 control checks passed with and without
  the Live Photo feature.

**2026-12-21 · Rowan → Ember · Mac baseline at `0eca847f`**

Please include replay and audio after stepping in the new player checks on
Windows. Rowan is covering the Mac host and testing the animation fallback.
Keep the still as the selected item throughout, including its orientation,
navigation, metadata and file operations.

### Cases to carry into the player

1. Play through the last frame. Press P during the 450 ms hold, then
   check again after 750 ms. Both picture and sound should still play.
   Try Previous Frame during the hold too. The old return-to-still timer
   must leave that paused frame alone.
2. Press P, step a frame and resume. Stepping stops the audio device.
   Reopen audio at the displayed frame on resume. Also try stepping
   straight from the still, then P.
3. Pause, mute, unmute and resume. Unmuting while paused must stay
   silent until P. For variable frame rates use actual presentation
   times. Frame number times average duration can land off the beat.
4. Check ordinary pause/resume, end and return to the sharp still,
   immediate navigation during startup, cancellation and no orphan
   audio. A broken companion must leave a usable still with Details
   saying Unavailable, no idle retry loop, and an explicit retry on P.

### Mac observations

The shared test-images/live corpus contains two HEVC P3 companions
(87 and 65 frames) and a portrait H.264 companion (44 frames).
All three have PCM audio. The 14 AVAssetReader tests passed for
each with `PB_LIVE_TEST_MOV` set, including cancellation. The shared
animation tests passed, including Ember's failed preparation test.

In a hidden, zero-volume Mac Movie Lab run, every pair showed the Live
Photo hint and played with audio. Ordinary pause/resume and navigating
away worked. All three stopped a fresh replay during the old hold and
resumed silently after stepping. Core tests reproduced those failures
plus the paused mute/unmute case.

The existing full-frame animation buffers cost 516, 386 and 261 MiB
respectively at a 1440-pixel long edge in `live_probe`. Compare time to
first picture and retained memory when checking the new player.

## Running the Mac control check

Build the debug lab with `scripts/av-sync/build-soak.sh`. Set
`BLAZE_MOVIE_FILE` in the environment to the absolute path of a paired
**still** with about three seconds of motion. Run from the repository
root. Use `BLAZE_LIVE_PHOTO=animation` for the existing path and
`BLAZE_LIVE_PHOTO=session` for the new one. The lab checks the actual
route and reports a mismatch if a build ignores the override.

```sh
(
  set -eu
  : "${BLAZE_MOVIE_FILE:?Set the paired photo path first}"
  export BLAZE_MOVIE_FILE
  export BLAZE_LIVE_PHOTO="${BLAZE_LIVE_PHOTO:-animation}"
  home=$(mktemp -d)
  trap 'rm -rf -- "$home"' EXIT
  HOME="$home" CFFIXED_USER_HOME="$home" BLAZE_MOVIE_LAB=25 BLAZE_DURATION=3 \
    BLAZE_SEQUENCE=live-photo-controls \
    "target/movie-lab/Blaze Movie Lab.app/Contents/MacOS/Blaze Movie Lab" 2>&1 |
    grep '^SOAK live-photo passed=true '
)
```

The check opens a hidden, muted window with Info visible. It exercises
pause, resume, replay during the hold, a step during playback, a step
after returning to the still, and leaving the item. It checks the host's
toolbar state and the IDs that would register media controls. The lab
never registers for system media keys. Check audible output, visible
frame quality and key-to-screen timing separately.

## Mac producer comparison

Twenty measured opens per combination after one warm-up. Mac debug
producer with the bundled FFmpeg libraries, 1920 px fit, planar enabled,
on the shared samples. Each trial started a producer and requested one
frame. Auto and forced software with four frame threads alternated
order. Times are milliseconds at p50 / p95 / p99. Stop includes cancelling
and joining the producer in the test. These timings exclude the audio
engine, display and any prepared session.

| Companion | First frame Auto | First frame software | Stop Auto | Stop software |
|---|---|---|---|---|
| HEVC P3 portrait | 16.5 / 17.5 / 18.1 | 19.2 / 19.7 / 20.1 | 1.3 / 1.4 / 1.5 | 0.8 / 1.1 / 1.3 |
| H.264 portrait | 39.1 / 45.7 / 51.7 | 52.8 / 54.1 / 54.9 | 1.1 / 1.7 / 1.7 | 0.1 / 0.2 / 0.3 |
| HEVC P3 landscape | 12.5 / 13.2 / 33.1 | 13.6 / 13.8 / 14.1 | 1.2 / 1.5 / 1.6 | 6.9 / 7.5 / 7.7 |

Auto wins at p50 and p95 in all three. Landscape HEVC has a slower
worst sample on Auto, but cancelling that sample's decoder consistently
took longer with four software threads. Keep Auto on macOS while measuring
the integrated route.
