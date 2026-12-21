# Live Photo playback checks

## Handoff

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
