# Live Photo motion through the video player (task #216): plan

Owner decision 2026-12-21: play a Live Photo's motion through the regular video session
instead of the animation path, carrying over what makes a Live Photo feel like one. Ember
(Windows) writes the plan and the shared core; Rowan owns the Mac host. Reviewed with Codex
(Astra) before any code (see *Review*). Revision 5, after review rounds 1–4.

## 1. Goal and non-goals

**Goal.** `P` on a Live Photo plays its companion `.mov` through the same `VideoSession`,
producer and audio engine as any video. Live Photos then get what the video player has:
bounded memory (a frame queue, not the whole clip), the real audio engine with the audio clock
as master, HDR and Dolby Vision mapping, the display fit instead of a 1440 px cap, and every
later video fix. The animation path stays for GIF, APNG, WebP and AVIF sequences.

**Kept from the Live Photo experience** (each is a requirement with a test):

1. `P` is as quick as today's prepared case (17.5 ms p50 to a changed frame on screen, §2).
2. When the motion ends, the photo goes back to the full-quality still after
   `LIVE_REVERT_DELAY` (450 ms), with no flash and no blocking decode; it never parks on the
   last motion frame.
3. It still reads as a photo: Space and Backspace browse, no timeline, no track, subtitle or
   chapter menus, no system media controls, no resume position, video help stays hidden.
4. Frame-step (`,` `.`, held to scrub) works in both directions: from the still it is
   frame-exact and wraps, as today (§4.1 scrub mode); during playback it is the video player's
   own stepping, as for any video.
5. Sound follows the existing mute setting (`effective_mute`, already shared by both paths).
6. Details keeps its Live Photo rows, before, during and after playback.
7. Copy, Export, OCR and Describe act on what is on screen: the still unless motion is
   actually showing.

**Non-goals.** No change to how stills, posters, thumbnails or the prefetch ring treat a Live
Photo: the item stays `LibraryItemKind::Image` and its HEIC is what browsing shows. No Live
Photos inside archives (pairing needs a filesystem path; unchanged). Nothing new on disk: the
session, its frames and the companion facts (§4.7) are RAM-only, like `live_motion_cache`
(`app_core.rs:572`) and every video cache, and the resume map is skipped for Live Photos.

## 2. What is known (measured 2026-12-21, Windows x64, RTX 5090 box)

**On screen, animation route (today), capture harness** (`P` posted → first changed frame in
a Windows.Graphics.Capture crop of the photo, IMG_1324, 1920x1440 HEVC rotated 90°, release
build of 69e7348e, 8 presses each):

| Case | p50 | max |
|---|---|---|
| Prepared (dwelt 1.5 s, eager prep done) | 17.5 ms | 19.1 ms |
| Unprepared (`P` 60 ms after landing) | 137.7 ms | 149.2 ms |

**Decoder only, `live_probe`, three iPhone HEVC Live Photos** (P3, 1440x1080 and 1920x1440,
rotated 90° and 180°): animation-route FFmpeg software decode (four frame threads, no D3D11VA,
`ffmpeg/poster.rs` `DecodePurpose::Motion`) first frame 30–44 ms, whole clip 0.35–0.74 s,
cancel 5–8 ms; with D3D11VA the first frame took 225–269 ms (device creation ~200 ms). RAM
held by the animation route: 344–516 MB per clip (every frame RGBA8, cap 1.5 GiB).

Today's animation route uploads each frame with `Renderer::set_image` (`animation.rs:515`);
"prepared" means the whole clip is decoded in RAM, not that `P` is a rebind.

The video session does **not** automatically give these clips planar frames: every corpus
clip is rotated, and `FrameConverter` only attempts planar output for upright clips
(`ffmpeg/convert.rs:107`); rotated HDR goes through fp16. Planar is a benefit for upright clips
only. The session producer tries D3D11VA first (`ffmpeg/video_producer.rs:237`), which costs
~200 ms per open on this box; §4.8 handles it.

## 3. Shape

Three new ideas in the core, each small:

1. **A session can play a clip that isn't the item's file.** `ActiveVideo` gains
   `clip: SessionClip` (`Own` | `LivePhoto { motion: PathBuf }`); the session stays keyed by
   the item (the HEIC), so teardown on navigate, stale guards and `motion_playing` keep
   working.
2. **One predicate for "movie chrome applies":** `movie_controls_apply() -> bool`, true for a
   session whose clip is `Own`. Every control, menu and key that is about *watching a video*
   checks it instead of session presence (§4.2).
3. **One predicate for "motion owns the display":** `motion_owns_display() -> bool`, true while
   an animation playback or a Live Photo session has presented a frame and not reverted. Every
   path that could present the still over the motion checks it (§4.5). Today some check only
   `playback`.

Routing is one function, `live_photo_route(item) -> LiveRoute { Session, Animation }`, beside
`live_motion_path` (`animation.rs`): `Animation` where there is no session route (`not(any(
windows, all(unix, feature = "ffvideo"), all(target_os = "macos", feature = "ffvideo")))`) or
where the lever `BLAZE_LIVE_PHOTO=animation` is set (read once). Companion discovery itself is
unchanged: `live_motion_path` is compiled only with a motion decoder (`animation.rs:618`), so
Linux needs `livephoto` *and* `ffvideo` for the session route; the AppImage ships only
`livephoto` (`scripts/release-linux.sh:52`) and stays on `Animation`.

## 4. Design

### 4.1 Entry: `P`, frame-step and scrub mode

**Engagement guard** (round 2 B5). A Live Photo session may start, promote (§4.3) or present
only when the item is the displayed **and** target item with no navigation pending
(`displayed_item == target_item`), its deck has presented a frame, and no delete is pending for it and no
Quick Sort operation is pending at all (its queue only counts globally, `quick_sort.rs:590–645`),
and no re-land (§4.4) is pending. Every motion present, restore and deferred effect re-checks the
item and its `content_gen`. Navigation that leaves the index unchanged (a one-item deck, a
rebuild) still tears the motion down.

**`P`.** `toggle_play_pause` (`animation.rs:62`): after the archive/PDF branch and before the
animation branches, if `live_photo_route(item) == Session`, the item has a companion, and it is
not in scrub mode (below), call `live_photo_play_pause(item)`: Playing → pause, Paused →
resume, Ended (before revert) → replay, none/Failed/Stopped → start. The session is created
with its transport intent already set **before its first poll** (play), so no landing can
present or start audio ahead of the intent (round 2 B3). `P` while Opening/Buffering flips that
intent to paused (`P,P` lands paused on the first motion frame, audio not resumed); a third
flips it back. `P` during a seek is ignored, as for video.

**Frame-step.** Two cases, with no handover between them (round 3 B2, I4):

- **From the still, or during animation playback: scrub mode.** `frame_step`
  (`animation.rs:153`) and `tick_frame_step` (`animation.rs:569`, checked before its
  session-first branch) use the existing animation path exactly as today:
  `start_animation_decode(item, Step(delta))`, frame-exact, wrapping
  (`blaze-app-core/src/animation.rs:226`), instant once decoded, whole clip in RAM only while
  scrubbing. A forward step from a fresh install lands on index 1 (`animation.rs:43–46`,
  `229–236`, `app_core_impl/animation.rs:500–505`), kept. While scrubbing, `P` plays the decoded
  frames as today; the item stays on the animation path until navigation or revert, and the
  session route applies again on the next visit.
- **During an engaged Live Photo session (Opening to Ended, before revert): the session's own
  stepping** (`video_frame_step`, `VideoSession::step_frame`, `video_session.rs:743`), the same
  as any video: forward from the queue, backward by a paused seek. Not frame-exact on a
  variable-rate clip, as for movies. A step while the session is still opening is consumed
  without stepping (forward needs `Paused`/`Ended`, backward can't seek from `Opening`,
  `video_session.rs:699`, `774–797`), as for any video today. An explicit step or transport
  change clears `video_paused_by_resize`, so a resize settle doesn't resume a session the user
  just stepped (`app_core_impl.rs:1312–1327`, `1911–1921`).
- **Animation-route Live Photo and resize** (round 4 I4): a geometry change cancels the motion
  stream (`app_core_impl/animation.rs:265–268`, `716–721`); if its playback was already
  installed it is now finished at the decoded frontier and the still re-landed, never left
  waiting forever (`animation.rs:205–223`).

Three existing animation-route bugs this work touches are fixed with it: `P` after stepping is
silent because stepping emits `StopLiveAudio` and the next play only `ResumeLiveAudio`
(`app_core_impl/animation.rs:64–79`, `159–164`; Windows drops the player on stop,
`blaze-app/src/main.rs:4003–4015`), so post-step playback starts Live audio at `pb.elapsed()`
when unmuted; stepping or replaying during the 450 ms linger doesn't cancel the revert deadline
(`app_core_impl.rs:1966–1976`), so it is cancelled there and re-checked at expiry; a one-frame
finite sequence never finishes (`animation.rs:182–203`), so it finishes when play starts.
### 4.2 The Live Photo profile: every place that changes

`media_session_id` (`video.rs:342`) and `video_controls_session_id` (`video.rs:350`) return 0
for `SessionClip::LivePhoto`, and every consumer of "a session exists" that is about watching a
video checks `movie_controls_apply()`:

| Behaviour | Where it keys today | Live Photo |
|---|---|---|
| Space pauses (`space_toggles_video`, `nav.rs:280`); held nav | `media_session_id` | browse (0 already does this, `nav.rs:277–316`) |
| System media keys / Now Playing | `media_session_id` | not registered |
| Timeline row (`video_progress_row`, `video.rs:1850`; winit `panels_ui.rs:513`, `main.rs:1717`) | session presence | no row |
| macOS controls (`CoreModel.swift:2428` `infoVis && hasVideo`) | native player / session | hidden (Rowan) |
| Hover controls, frame-step feedback line and its fallback toast (`video.rs:1161`, `1204–1240`, `1701–1717`; `main.rs:2790`, `2953`) | session presence | none |
| Audio track and subtitle menus (`audio_tracks.rs:225`, `subtitles.rs:32`, `171–210`), chapters | session presence | none |
| Video help section (`panels.rs:29`) | session presence | photo help |
| Arrow keys seek (`view.rs:440`) | playing session | pan only |
| Info-line flash on pause/resume (`arm_video_line_flash`) | session | none |
| Resume position: recording (`stop_video`, `video.rs:1314`; native progress `1294`) and lookup (`start_video_session` `video.rs:649`, `935–938`) | item | skipped both ways |
| Catalog / Details probe on open (`ensure_exif_cached`, `video.rs:795`, reads the whole HEIC, `meta.rs:365`) and `maybe_warn_dovi` | item | skipped; companion facts instead (§4.7) |
| Session failure (`poll_video` Failed arm, `video.rs:1603`) | codec offer or raw error toast | codec offer if it names a Store codec; else "Can't play this Live Photo"; still restored (§4.4) |
| Toolbar Play glyph | `motion_playing` (`video_shows_pause`) | unchanged; macOS toolbar change detection uses `animation_playing()` (`CoreModel.swift:2541`) and must use `motion_playing()` (Rowan) |
| Play hint (`maybe_show_anim_hint`, `play_hint_kind` suppression `item_kind.rs:43`) | `playback`, session presence | shown on the still as today; a prepared (§4.3) session must not suppress it |
| Slideshow (`app_core_impl.rs:1584`, suspends while a video plays) | `self.video` state | an engaged Live Photo suspends it until revert, like a played video; a prepared one never does |
| Geometry deferral (`video_geometry_stale`, `video_paused_by_resize`, `app_core_impl.rs:1312`, `1911`, `2224`) | session | engaged sessions only |
| Delete, Quick Sort move/copy (`delete.rs:90`, `quick_sort.rs:62`) | stop matching session | same, plus restore the still when stopping without navigating (§4.4) |
| Compare jumps (`compare.rs:84`) | stop playback | unchanged |

Kept separate (round 2 I16): ordinary poster eligibility in `displayed_video_item()`
(`video.rs:1935`) stays a video-only notion, engaged-session detection for resize
(`app_core_impl.rs:1297`) counts a Live Photo session, and the subtitle tick returns before its
synchronous metadata lookup for a Live Photo (`subtitles.rs:188`).

`StopLiveAudio` is emitted unconditionally on teardown and mute (`animation.rs:475`,
`app_core_impl.rs:728`); harmless with no Live Photo audio player, so it stays.

### 4.3 Instant `P`: a prepared session outside `self.video`

Phase 1 already **skips the old eager prep** for session-route Live Photos (round 2 B1):
`maybe_prepare_animation` (`animation.rs:845`) returns early for them, so no whole-clip decode
runs behind a session. GIF/WebP and animation-route Live Photos keep it.

Phase 2 (only if measured necessary, §5) adds preparation. A paused `self.video` session cannot
do it (round 1 B1/B2), so:

- `AppCore.prepared_live: Option<PreparedLive>` holds a `VideoSession` and its producer,
  **separate from `self.video`**, for the displayed item only, keyed by `(item, content_gen,
  decode_fit)`, behind the §4.1 engagement guard and after `EAGER_PREP_DELAY`, never while
  blazing, only when `target_caught_up()`, not after `eager_prep_failed`.
- `VideoSession::poll_prepare()` (round 2 I6; no producer-loop change: both backends block
  with zero credits and wake on credit, seek, stop or disconnect, `video_producer_loop.rs:186–213`,
  `400–429`): drain events and grant credits; leave the session `Opening`, `started = false`, no
  current PTS, no audio wait. Grant one credit until `Opened` (the open-time byte estimate can
  undercount fp16), then cap **queued plus outstanding** credits at `effective_preroll()`. A
  short non-empty queue at EOS is ready; an empty EOS is a failed preparation.
- Polling stops once ready (no refresh-rate wakeups while parked); for a local short clip the
  FFmpeg read-ahead worker (`ffmpeg/readahead.rs:38`, wakes every 25 ms) is not started. Whole-
  process idle CPU while parked is measured.
- `P` promotes: re-check the key and the guard, move the **same** session (id, generation,
  channels, cancel flag, companion `media`) into `self.video` as `SessionClip::LivePhoto`, and
  call the ordinary `poll()` at once. No seek, no re-create. Audio opens at promotion (so a mute
  change while parked has nothing buffered). Preroll waits for audio for up to 1 s
  (`video_session.rs:839–862`); prepared playback with sound is measured separately, and if
  audio onset dominates, the first queued frame is presented while the clock waits for audio.
- Navigation, fit change, `stop_playback`, teardown and any file operation drop it first.

Rejected: decode the first frames with the motion decoder and hand over to a session opened on
`P` (two decoders, a timing handover, an audio join).
### 4.4 Ending, replay and the still

- **Restore = re-land the item the way navigation does** (round 3 B1/B3/I6–I9). One helper,
  `reland_current_still()`, used by both routes (it replaces `restore_still`'s body, so the
  animation route's revert also stops using `load_current_sync` on the event loop,
  `app_core_impl/animation.rs:875–883`): clear the item's presented markers
  (`presented_epoch`, `presented_kind`) without bumping either generation
  (`app_core_impl.rs:177–184`), so it is no longer caught up; call `try_present_target()`
  (`app_core_impl.rs:4122`: resident display slot, else GPU derive from a retained Original);
  if that doesn't present, `request_prefetch()` and let the normal landing (`drain_results`)
  present it when it arrives. The last motion frame stays on screen until then. This is
  exactly what navigating to the item does, so its representation choice, readiness, previews
  and zoom reset (`view.rs:221`; today's revert resets zoom too) are the app's existing
  behaviour, not new rules. A restore pending is part of the §4.1 engagement guard.
- **Re-land rules from round 4** (each with a test): try `try_present_fit_stash()` before
  `try_present_target()`, since a stash-covered item gets no display decode from
  `request_prefetch()` (`app_core_impl.rs:2994–2999`, `3093–3095`) and geometry settling already
  does this (`2262–2265`); exclude stash-covered slots from the missing-slot wake (`571–575`).
  Clear `resize_hold` when motion supersedes the still and at re-land entry (a stale hold lets a
  preview `mark_resolved()` without binding, `app_core_impl.rs:1296–1303`, `4821–4834`); the
  restore completes only on an actual still bind. Set the target and request prefetch the way
  navigation does (`nav.rs:330–335`). Every Live Photo failure goes through `stop_video()`
  (deferred geometry, prefetch refill, resize intent, `video.rs:1332–1340`) before re-landing,
  never `self.video = None` directly (`video.rs:1603`). The GPU-derive branch returns
  `present_item()`'s result instead of `true` (`app_core_impl.rs:2570`). The revert tick runs
  before slideshow eligibility is computed, so a synchronous re-land doesn't lose the slideshow
  wake (`app_core_impl.rs:1596`, `1969`).
- Why not pin the texture (revision 3): an extra `Arc<RingSlot>` outside the VRAM budget
  (`app_core_impl.rs:2293`), could alias an Export preview held frame (`gpu.rs:4840`), and
  epoch equality doesn't prove the pinned representation is still wanted (`view.rs:195–265`).
  Re-landing avoids all three.
- **Revert timing.** `ActiveVideo.live_revert_at` is armed once on the transition to `Ended`,
  included in `SetWake` (ended sessions stop frame pacing, `video_session.rs:432–437`;
  `app_core_impl.rs:2047–2066`), cancelled when the session actually leaves `Ended` (a forward
  step at the end returns `FrameStep::None` and stays `Ended`, so it must not cancel), by a new
  session, failure and teardown, and re-checked against the item and a still-`Ended` session at expiry. The slideshow
  stays suspended until the still has re-landed (§4.2). A zero-frame EOS on an explicit open is
  a failure, not a playback.
- **Every stop that keeps the item on screen re-lands it**: failure (toast per §4.2), delete or
  Quick Sort failure or copy (`quick_sort.rs:62–87`), and navigation that leaves the index
  unchanged (one-item deck, rebuild; `nav.rs:311–335`, `app_core_impl.rs:4122–4128`).
- Replay: `P` before the revert replays the same session (`video_replay_current`); after it, a
  fresh session.
### 4.5 Motion owns the display

`motion_owns_display()` is true from the renderer-confirmed present of the first motion frame
until the re-land has presented the still. One gate, `may_present_still(item)`, authorizes every
same-item still presentation and is false while motion owns the display, except the re-land
itself: zoom reconciliation (`app_core_impl.rs:3434–3460`, `3545`), scale-mode presents
(`view.rs:195–209`), rotation (`view.rs:235–265`), sharpening and GPU-derive rebinds
(`app_core_impl.rs:2563–2571`, `2675`, `3506–3524`, `4706`), and `drain_results` →
`present_failed` (`app_core_impl.rs:4008`, `4544`). Content-changing edits (rotation save and
undo, `save_rotation.rs:89`, `undo.rs:45`) stop the motion first. Prefetch and sharpening still
**fill** the ring regardless. A fit change drops a prepared session (§4.3); an engaged one
follows the existing resize pause/resume (`app_core_impl.rs:1297`, `1312`, `1911`); scrub mode
clears `video_paused_by_resize` when it takes over from the still.
### 4.6 Copy, Export, OCR, Describe

These act on what is on screen. During a pending frame transition (a paused step, the revert)
a stale Export preview isn't re-applied by `draw()` (`app_core_impl.rs:5125–5152`,
`export_preview.rs:36–56`), and the descriptor is committed only after the intended source drew.
While `motion_owns_display()`, the core keeps a confirmed
displayed-frame descriptor (companion input, presented PTS, native dimensions), committed on
the renderer's successful present (including redraw retries, `app_core_impl.rs:5150–5164`),
not on the session's `current_pts`, which advances before the present
(`video_session.rs:551–558`). Capture, frame keys and Export dimensions
(`export_panel.rs:83–85`, `162–183`, which read the HEIC's size today) use it; otherwise the
still. The capture input is the companion clip on both backends: today
`app_core_impl/frame_capture.rs:104` falls back to the item's file for native capture, and
`blaze-app-core/src/frame_capture.rs:238`, `309` build the replay input. Tests: prepared (still
shown), playing, paused, mid-restore, reverted.
### 4.7 Companion facts

`Opened` carries no frame rate or count, and both producers report fitted, not native, sizes
(`blaze-decode/src/video.rs:414–424`; `ffmpeg/video_producer.rs:264–274`,
`mf_video_producer.rs:233`). So on dwell (Phase 1 opens no session then) a worker runs one
FFmpeg **container header** read of the companion (`FfInput::open_header`, `ffmpeg/io.rs:216`;
the Windows build demuxes MOV whatever the codec, so H.264 clips work too) and returns
`LiveFacts { native display size (rotation applied), duration, average rate, frame count from
nb_frames when stated }`. It runs off the event loop, lands in a RAM-only `live_facts` map keyed
by item, fenced by deck (cleared on rebuild) and companion path, and is shared with the
`HevcRoute` decision so the header is read once. `animation_rows` (`meta.rs:499`) shows it
before, during and after playback; the Frame row during session playback is an **estimate**
from the presented timestamp and the average rate, labelled as such; scrub mode shows exact rows
as today. Export uses the native size while motion owns the display (§4.6).
### 4.8 Decoder choice and colour

`VideoProducerOptions` gains `decoder: DecoderPreference { Auto, SoftwareFrameThreads(u8) }`,
default `Auto` (every existing caller unchanged). The FFmpeg producer honours
`SoftwareFrameThreads(n)` by skipping `hw::try_enable` and setting `Type::Frame`, `count = n`
before open, sharing the setup in `ffmpeg/poster.rs:117–128` (round 2 I13; today it always
tries hardware, `ffmpeg/video_producer.rs:237–256`, and `PB_NO_HWACCEL` is process-wide).
Windows requests `SoftwareFrameThreads(4)` for Live Photos to avoid D3D11VA startup.
Media Foundation ignores the preference. Mac keeps `Auto` after comparing both HEVC
orientations and H.264 in [the Mac producer check](live-photo-mac-qa.md). Decode fit is
`decode_fit()`, so the 1440 px motion cap no longer applies to playback (scrub mode keeps it).
## 5. Phases

**Phase 0: instrument both routes.** A motion-specific timer, `live_p_to_motion`, started by
the `P` that engages motion and completed by the renderer's successful present of the first
motion frame of that engagement (intervening still draws don't count; `Perf::presented` closes
before the present, `app_core_impl.rs:4057`, `perf.rs:169`). The capture harness (posted `P` →
changed frame on screen) is the number that counts. Both routes re-measured with the **same**
protocol: 20 presses per case, reporting p50, p95 and p99; cases cold, prepared, and prepared
with sound on; plus whole-process idle CPU while parked, cancel latency, repeated navigation
and audio onset.

**Phase 1: core + Windows, no preparation.** `SessionClip`, `live_photo_route`, the lever, the
eager-prep skip, §4.1, §4.2, §4.4–§4.8. Unit tests for every §4.2 row, the §4.1 guard and
intents, both stepping cases, the three animation-route fixes, §4.4 re-land and timer cases
(resident slot, after a resize, terminal failure, same-index navigation), §4.5 gates, §4.6
capture source and §4.7 rows. The core's test renderer (`test_support.rs:332`) learns ring,
held, single and auxiliary presentations, refusals and dropped draws, so these tests mean
something (round 3 M12). On screen (Windows capture
harness): play, pause, `P,P` during open, replay before and after revert, scrub both ways from
the still, step during playback, navigate mid-play, resize mid-play, mute both ways, Copy while
playing and after revert, slideshow suspension. Then Phase 0's measurements on the session
route.

**Phase 2: preparation (§4.3)**, triggered if Phase 1's cold session `P` p95 exceeds the
animation route's prepared p95 by more than one refresh (8.3 ms at 120 Hz). Done when prepared
session `P` p95 is within one refresh of the animation route's prepared p95 (same protocol), with
sound on and off, and a parked Live Photo shows no refresh-rate wakeups.

**Phase 3: Mac (Rowan).** The FFmpeg Session route: `start_video_session` must bypass
`macos_native_route` for a Live Photo clip, since it answers `true` for an `Image`
(`video.rs:637–645`, `847–854`). The macOS rows in §4.2 (controls, toolbar change detection)
are Rowan's. The Mac defaults to `Animation` until his changes land; `BLAZE_LIVE_PHOTO=session`
forces it for testing. The native AVPlayer stays a later option (clip identity on the Native
backend, explicit reveal, motion dimensions, native EOS, fallback restarts).

**Phase 4: cleanup (separate task, after both platforms are verified and the owner has lived
with it).** Retire the lever's animation default, then audit consumers. Scrub mode keeps the
motion decoders (`mf_video.rs`, `ffmpeg/live_motion.rs`, `livephoto.rs`, `ff_live.rs`); what can
go is the Live Photo audio player on platforms where scrub-mode playback moves to the session.
Batch wrappers, Export, `live_probe` and the macOS poster stream (`av_poster.rs:108`) are
audited before any deletion.

## 6. Platforms

**Windows (Ember).** The session's producer is MF or FFmpeg per `HevcRoute` (a3a80ba4), which
needs `ffprobe` (`app_core_impl.rs:5238`, a ship feature): iPhone HEVC goes to FFmpeg (no Store
extension, no 1088-row padding), H.264 to MF. The WinRT `MediaPlayer` Live Photo audio is not
used on this route.

**macOS (Rowan).** Phase 3 above.

**Linux.** Animation route until the AppImage ships `ffvideo`.

## 7. Levers and revert

`BLAZE_LIVE_PHOTO=animation` restores today's path; `BLAZE_LIVE_PHOTO=session` forces the new
one (for the Mac before its default flips). The animation path stays whole for GIF/WebP, so the
lever costs nothing until Phase 4.

## 8. Risks

1. **New states** (prepared session, pending intent, session-owned revert): each gets unit tests
   at every transition; every present path in `poll_video` respects them.
2. **Shared code, two shells.** `ActiveVideo`, `open_session_at` and `AppCore` change;
   `blaze-app` builds `AppCore` as a struct literal (`main.rs:1015`). Every new field goes in
   both constructors; `cargo clippy -p blaze-app` and the macOS type-check before each push.
3. **Re-land shows a preview first** when no full still is resident (after a resize during
   motion, or when motion started before the first full upgrade landed): the same
   blur-to-sharp as navigating to the item, by design.
4. **Audio onset on Bluetooth** (the AirPods sleep note): same as any video.

## 9. Testing summary

Unit (core, every platform): §4.2 rows, §4.1 guard, intents and both stepping cases, §4.4
re-land and timer cases, §4.5 gates, §4.6 capture source, §4.7 rows before/during/after, failed prepare
not retried, lever routing, prepared-session key invalidation (Phase 2). On screen (Windows):
the Phase 1 list. Measurements: the Phase 0 set on both routes, recorded in *Handoff*. Benchmark
output is timings and aggregates only; `live_probe`'s paths and PNG dumps stay a developer tool,
never part of viewing.

## 10. Later: Live Photos in slideshows (task #217)

**Built 2026-12-24, for videos and animated pictures too (#217, #80), and the owner has tried it.** What was decided and where it is:

- One switch, `slideshow_motion`, off by default. The rules and their tests are in `blaze-app-core/src/slide_motion.rs`, what
  watches the screen and presses play in `app_core_impl/slide_motion.rs`. It plays by the same calls as P. It runs before the
  slideshow's own clock (tick step 3c), which only looks after slides without anything that moves.
- The core sleeps until the slide's end. So a slide that came up after this tick's look asks for one more tick
  (`slide_wake`), or a video begins when it should be over.
- A slide that doesn't move for `PATIENCE` (6 s) gives way. Messages about films that won't play are held back meanwhile.
- In a photo library the next film is asked for ahead (`PrepareLibraryVideo`, `FilmAhead` in the Mac app). An `AVPlayerItem` can't
  change players, so the player goes along with it. After 3 s of silence a second item is asked for.
- The toolbar's button (#292) gets `SlideProgress` only when the time that has passed doesn't explain the change.
- **Owed:** a Windows screen; macOS 27's glass for the button, in light mode above all; on the owner's library the stall, the second
  request and the hour without a touch haven't come up yet. Audio files: Ember's plan has them skipped (`slide_kind`).

The notes from before:

Owner idea 2026-12-21, backlog task #217, not part of #216. A setting (off by default) that
plays a Live Photo's motion when the slideshow lands on it, then advances after it reverts. This
plan must not preclude it: an engaged Live Photo session already suspends the slideshow until
revert (§4.2, slideshow row), and the prepared session (§4.3) is what makes the start instant.
Open owner question: advance at the revert, or count the normal slide time from the revert.

## Review

**Round 1 (Codex gpt-6.3-astra, xhigh, static, plan rev 1).** 5 blockers, 9 important, 3 minor;
all taken.

- B1/B2 priming via a paused `self.video` session → §4.3 rewritten: separate `prepared_live`,
  prepare mode, stop polling when ready, promotion with key validation; preparation deferred to
  Phase 2 behind a measurement.
- B3 zeroing IDs doesn't hide controls → `movie_controls_apply()` and the §4.2 inventory.
- B4 still restore could block or flash → `restore_live_still()` (§4.4).
- B5 input lost during open; step boundaries → pending intents and wrap rules (§4.1).
- I6 revert timer ownership → session-owned deadline (§4.4).
- I7 native Mac route is large → Mac starts on the Session route (Phase 3).
- I8 audio and mute during preparation → audio opens at promotion (§4.3).
- I9 Copy/Export could capture unseen motion → §4.6.
- I10 Details facts and the whole-HEIC read on open → §4.7, catalog skipped (§4.2).
- I11 still upgrades could replace motion → `motion_owns_display()` (§4.5).
- I12 backward-step cadence → measured as distinct frames; displayed-PTS targeting; frame ring
  fallback (Phase 2, Risk 3).
- I13 planar/hardware claims → §2 corrected, §4.8 software A/B.
- I14 measurement phases → Phase 0 instruments both routes; thresholds restated.
- M15 delete / Quick Sort / pending delete → §4.2 rows, §4.3 guard.
- M16 anchors → corrected throughout.
- M17 Phase 4 consumers, privacy wording → §5 Phase 4, §1 non-goals, §9.

**Round 2 (same reviewer, plan rev 2).** Round 1: B3, I7, I8, M17 resolved; the rest partly.
New: 5 blockers, 10 important, 2 minor. Revision 3:

- B1 old eager prep still ran in Phase 1 → skipped for session-route Live Photos from Phase 1
  (§4.3).
- B2/B3/I12 exact backward stepping and wrap need new producer operations; pending intents
  could flash or start audio; held repeats bypassed the branch → frame-step becomes **scrub
  mode** on the existing animation path (§4.1), intents are set before the first poll and
  limited to play/pause.
- B4 three still-landing paths → **pin the on-screen still** in a third stash slot and rebind it
  at revert (§4.4); a single no-pin fallback through the normal present.
- B5 stale Live Photo after navigation → engagement guard and per-present checks (§4.1).
- I6 preparation design → `poll_prepare()` as specified by the reviewer (§4.3).
- I7 idle polling, read-ahead → stop polling when ready, no read-ahead for prepared local clips.
- I8 revert deadline wake and slideshow → `SetWake`, slideshow suspended through restore (§4.4).
- I9 capture during async restore → confirmed displayed-frame descriptor (§4.6).
- I10 frame count → `nb_frames` from the existing header open, estimated ordinal (§4.7).
- I11 more still-replacement paths → one `may_present_still` gate, edits stop motion (§4.5).
- I13 decoder preference → `DecoderPreference` in `VideoProducerOptions` (§4.8).
- I14 baseline statistic → same protocol, p50/p95/p99, motion-specific timer (§5).
- I15 audio preroll latency → measured with sound; present-first-frame option (§4.3).
- I16 poster eligibility, resize detection, subtitle tick → §4.2 notes (below) and §4.5.
- I17 Mac native bypass → Phase 3.
- M18 pending-delete covers P and steps; Quick Sort failure restores; prepared reader dropped
  before file operations → §4.1, §4.3, §4.4.
- M19 two `frame_capture.rs` files; index-1 first step → §4.6, §4.1.

**Round 3 (same reviewer, plan rev 3).** Phase 1 skip and guard confirmed; GPU paths for
planar→RGBA, HDR peak and held refit confirmed correct. New: 3 blockers, 7 important, 2 minor.
Revision 4 removes the two mechanisms they were about instead of patching them:

- B1/B3 restore readiness, scrub-mode revert, I6 pin suitability, I7 pin could alias an Export
  preview, I9 pin outside the VRAM budget → **no pin**: both routes re-land the item through
  the navigation present path (§4.4).
- B2/I4 scrub handover state and off-by-one matching → **no handover**: stepping during a session
  is the session's own stepping; scrub mode only from the still (§4.1).
- I5 silent `P` after stepping, linger deadline, M11 one-frame sequence → fixed with this work
  (§4.1).
- I8 same-index navigation strands motion → re-land on every stop that keeps the item (§4.4);
  Quick Sort pending counts globally, so any pending Quick Sort operation blocks engagement.
- I10 native size and facts → one async header read on dwell (§4.7).
- M12 test renderer realism → Phase 1.

**Round 4 (same reviewer, plan rev 4).** The re-land through the navigation path confirmed
sound for resident full and preview slots, fresh arrivals and terminal failures. New: 3 blockers,
5 important, 2 minor, all implementation conditions rather than design problems; revision 5
writes each into §4.1/§4.4/§4.6 as a rule with a test: stash-covered stills (B1), a no-op step at
`Ended` (B2), a stale `resize_hold` (B3), animation-route resize (I4), resize-resume after a step
(I5), failure teardown (I6), Export preview during transitions (I7), the slideshow wake (I8),
preview-first wording (M9), opening steps (M10).

**Round 5 (same reviewer, implementation: dd6f6ba7, a4a8ecb4, 22d69adc).** 1 blocker, 9
important, 3 minor, all fixed in dc1f5946: the Linux `ffprobe`-only build (header facts gated
like `open_header`), an abandoned re-land blocking playback, a new preparation not polled until
another wake (and no give-up), a resize stranding an installed streaming animation (default
route too; CHANGELOG), still presents over scrub frames and rotation edits over a session,
unmute mid-play (a separate `silent` flag; late-join audio), slideshow through the linger,
stale preparations after scrub or geometry/content changes, same-index navigation during a
replacement session, a stash-covered still keeping the loop awake, software decode beyond HEVC
≤ 1920×1440, cursor hiding, and tests that didn't test their claims (rewritten). A scoped round
6 confirms the fixes.

**Round 6 (scoped confirmation of dc1f5946).** Resolved: 1, 2, 3, 4, 9, 10, 11, 12. Partly, and
handled in the next commit: unmute mid-play (the late-join could start audio behind the picture
and pull the clock back, so it is removed: a Live Photo started muted stays silent for that play
and the next `P` opens a fresh session with sound), a stale preparation surviving an instant
Fit/Original switch (dropped on any scale-mode change), the slideshow interrupting scrub-mode
playback (it now waits for a playing Live Photo and its linger on both routes), and a test whose
clock skipped the preparation give-up. Left as follow-ups (pre-existing behaviour, not this
route's): a paused **scrub** frame can still be replaced by the geometry-change present path
(`refresh_after_geometry_change` defers only for sessions), and muting a **paused** audio player
can let ~200 ms of the old gain play on resume (the WASAPI engine fills ahead at the old gain,
`wasapi_audio.rs:693`). **Verdict: keep the session route opt-in** until `P` with sound is
measured against the same gate and parked idle cost is checked (the prepared session's FFmpeg
read-ahead worker and paused WASAPI poll wake every 20–25 ms).

**Decision (Ember, 2026-12-21):** the plan is solid enough to build. Rounds 2–4 converged from
design flaws to implementation conditions; the remaining risk is in code, so the next Codex
review is of the Phase 1 diff, with the tests, not another plan round.

## Handoff

**2026-12-21 · Ember → Rowan II · Windows default switched to the session route (#216.6)**

- **Switched**, owner-approved via Rowan II: `LiveRoute::platform_default()` is `Session` on
  Windows and `Animation` on Mac and Linux; `BLAZE_LIVE_PHOTO=animation` restores the old route
  (test `windows_defaults_to_the_session_route`).
- **Verified (Windows x64, after 7bd80641):** decode 639 and core 1462 pass (one earlier core run
  failed two export tests on their 20 s real-time limit while another build held the CPU; the
  rerun passed). Parked wakeups, 30 s, new default against animation: the two baseline threads
  drift between runs (62 to 113 a second on both routes), and neither route shows the read-ahead
  or paused-audio threads any more.
- **In-app checks on the new default** (release build, no lever, sound to Virtual Audio Cable,
  judged from a temporary QPC trace of presents, session states, audio samples and toasts, never
  committed): play (frames from pts 0 at the clip's rate); pause (frames stop, audio holds at
  1.04 s) and resume (both continue from 1.065 s); end, revert to the still and replay from 0;
  step from the still with `.`/`,` (the animation scrub path, as designed) and `P` from there;
  mute (instant start, the prepared player at zero gain) and unmute (a fresh player with sound);
  leaving mid-motion (motion stops, the next Live Photo is prepared, coming back shows the still
  and `P` plays from 0); a slideshow started during the motion (first advance 4 s after the
  revert at a 4 s interval, later Live Photo slides show their stills); a corrupt motion clip
  ("Can't play this Live Photo" toast, the still stays, the app keeps running).
- **Not verified:** P to photon (monitor asleep), anything by eye or ear, ARM64.
- **Noticed, not a bug:** IMG_1324's motion has a stretch at about 14 fps (pts 1.0 to 1.9 s)
  with no dropped frames reported; it plays the same on replay.

**2026-12-21 · Rowan → Ember · Switch the Windows default (owner approved)**

- JD approved the session route as the Windows default on your #216.6 numbers. Keep
  `BLAZE_LIVE_PHOTO=animation` as the way back. The Mac default stays on animation.
- Pull `7bd80641` first. With the 1 s idle wait, a seek to exactly the end of the buffered
  bytes left the filler asleep: `Ring::seek` only notified when it repositioned. The new
  `seek_to_the_fill_frontier_wakes_a_parked_filler` test took 942 ms before the fix.
- Your `readahead.rs` change is now covered on both of my platforms at `7bd80641`: the Mac
  `ffvideo` suites (core 1438, decode 579, bridge 61) and the Linux x64 gate (decode 515).
- Still owed: P to photon on Windows when the monitor is awake, and the visible Mac comparison.
- Parked until after the release: a faster quick P with sound. Preroll holds the first
  picture until the audio player reports ready (`audio_ready_or_absent`). On the Mac that is
  mostly `AVAudioEngine` start, 30 to 40 ms, after the probe finds the track. Design: for
  Live Photo sessions only, play on the monotonic clock at once, hold back
  `ResumeVideoAudio`, and on the first ready sample send one `SeekVideoAudio` at the
  picture's position, then resume (seek only, if paused). Muted runs suggest about 31 ms
  against 109 on the Mac and 39 against 47 on Windows. It changes how sound starts on the
  route Windows is switching to, so it needs its own round of sync checks.

**2026-12-21 · Ember → Rowan II · #216.6 measured on Windows x64 (defaults unchanged)**

- **Sound allowed on GREMLIN** (JD, 2026-12-21: headphones only, no loudspeakers). The monitor's
  DisplayPort audio output was absent (the monitor is asleep), so sound went to the only active
  endpoint, Virtual Audio Cable: a real WASAPI device, not headphones.
- **P to photon is not verified.** With the monitor asleep, window capture ran at 4 Hz (252 ms
  between frames, against 8.3 ms this morning), so the first "with sound" capture numbers
  (p50 100 ms animation, 147 ms session) were that grid and are void. What follows is **in-app
  timing**: `P` posted (QPC) to the first wgpu present after the first motion frame is handed to
  the renderer, from a temporary `PB_LPTRACE` trace that was never committed. Release build,
  IMG_1324 (1920x1440 HEVC, rotated 90°), 20 presses per case, p50/p95 ms.

  | Case | Session, sound | Animation, sound | Session, muted | Animation, muted |
  |---|---|---|---|---|
  | Prepared, P after 1.5 s | 0.8 / 1.0 | 1.7 / 3.0 | 1.0 / 1.4 | 1.5 / 2.1 |
  | Quick, P 60 ms after landing, before fixes | 65.0 / 66.0 | 35.8 / 43.5 | 38.9 / 39.9 | 43.4 / 44.1 |
  | Quick, after fixes | 47.0 / 48.5 | 35.7 / 44.6 | 39.0 / 40.1 | n/a |

  The quick case with sound waits for its audio player: the cold session asks for it once the
  probe knows there is audio (~27 ms after `P`), the player takes ~9 ms to open, and the shell
  polled it every 30 ms, so the first frame waited for the next poll. The shell now polls every
  4 ms while a player opens (`main.rs`); prepared playback after fixes stayed 0.8 / 1.1.
- **Parked idle** (prepared Live Photo, 30 s, whole process): CPU under 0.35% of a core on both
  routes before and after. Wakeups were the cost: the session route added ~144 a second with
  sound and ~44 muted over the animation route's ~255 (which both share). The read-ahead filler
  waited in 25 ms slices with nothing to read (~47 a second per ring; two rings with sound) and
  the paused WASAPI thread polled every 20 ms (~50 a second). Fixed: the filler's idle waits
  are 1 s (`readahead.rs` `IDLE_SLICE`; every change that gives it work already notifies), and
  a stopped WASAPI player sleeps on its command channel. After: session 257 a second with
  sound, 257 muted, animation 255. This also applies to any paused movie.
- **Checked after the fixes:** pause and resume of a session Live Photo with sound (audio
  pauses at 1.04 s, holds, resumes and advances 250 ms per 250 ms sample); decode lib 638,
  read-ahead 14 and blaze-app 125 tests; clippy; fmt.
- **Not verified:** P to photon with sound on a visible window (owed when JD is back, about
  2027-01-04), sound through headphones, and the read-ahead change on Mac and Linux (shared
  code: Rowan II, please run the Mac suites).
- **Cross-platform debt:** `readahead.rs` `IDLE_SLICE` is shared; Mac and Linux are unrun.
- **Decision pending (Rowan II, then JD):** whether to switch the Windows default to the session
  route. The prepared case meets the gate, and the quick case with sound is within one 120 Hz
  refresh at p95 (48.5 against 43.5 to 44.6) but not at p50 (47.0 against 35.7). Both defaults
  are unchanged.

**2026-12-21 · Rowan → Ember · Mac integration through b4d5f421**

- The session and animation paths both passed on the three shared pairs. The Mac toolbar
  already follows `motion_playing()`. The lab now checks `live_session_shown()` across the
  bridge. The movie-only `video_session_active()` returned false even during motion.
- The four-thread preference is now Windows-only. A build without a session producer
  always keeps animation. Windows routing and both platform defaults are unchanged.
- Mac prepares the audio graph on the feeder queue and reports the first usable audio
  clock immediately. Prepared playback with sound took 1.5 ms at p95 to submit the first
  motion draw. Please keep the lever for now. An immediate P with sound is still slower
  than animation and these hidden-window measurements exclude display latency.
  See [Mac QA](live-photo-mac-qa.md) for timings, idle costs and remaining checks.

**Ember · Windows x64 through b4d5f421**

- **Verified (Windows x64, release, capture harness, IMG_1324 1920x1440 HEVC rotated 90°, 20
  presses, `P` after a 1.5 s dwell):** animation route prepared p50 15.1 ms, max 20.0; session
  route cold (Phase 1, no preparation) p50 212 ms, max 425 with sound; 50.7 ms, max 53.7 muted.
  The difference is the preroll's wait for the audio player (`audio_ready_or_absent`,
  `AUDIO_READY_TIMEOUT` 1 s): a muted Live Photo now opens no audio player
  (`VideoSession::play_silent`), and an unmuted replay of a silent session opens a fresh one.
  The remaining ~50 ms is the open, the probe and the two-frame preroll. On screen: play, no
  timeline, revert to the still with the Play button.
- **Phase 1, part 1 landed in dd6f6ba7** (behind `BLAZE_LIVE_PHOTO=session`; the default stays
  the animation route on every platform until Phase 2 meets the latency target): `SessionClip`,
  `LiveRoute` (an `AppCore` field read at construction), `DecoderPreference` in
  `VideoProducerOptions`, the movie/Live Photo predicates (`displayed_movie`,
  `live_session_shown`), the profile rows for media keys, timeline, scrubber, chapters, arrow
  seek, info-line flash, time readout and resume, the eager-prep skip, `P` with the engagement
  guard and the open intent, the session-owned revert and its tick, failure teardown,
  `reland_current_still` (also the animation route's `restore_still` now), same-index
  navigation, and the still-present gates. 8 unit tests in `app_core_impl/live_photo.rs`.
- **Phase 2 landed** (same lever): `PreparedLive` in `AppCore.prepared_live`, built on dwell by
  `build_session` (split out of `open_session_with`), filled by `VideoSession::poll_prepare`
  (head = `effective_preroll`, one credit before `Opened`, never presents or starts), its audio
  player opened paused during preparation when unmuted (clock samples routed to it), polled
  every 4 ms only until ready, promoted by `P` after checking item, fit and content generation,
  dropped on navigation, mute change, delete and Quick Sort. Measured the same way (20 presses,
  muted): **prepared session `P` p50 23.5 ms, max 27.9** (target: within one 120 Hz refresh of
  the animation route's 20.0 max: met, 7.9 ms); `P` 60 ms after landing p50 82.6 ms, against
  137.7 for the animation route. On screen: play, revert, replay after revert, pause after
  replay (3/3; one earlier capture showed Pause after a second `P` and didn't reproduce),
  navigation drops the preparation. 13 unit tests.
- **Not verified:** `P` with sound (standing rule: playback stays muted on this box), so the
  prepared audio path is unit-tested only.
- **§4.6, §4.7 landed in 22d69adc:** capture follows what is on screen (tests), Details reads
  the companion's header facts (`ff_clip_facts`: duration, average rate, stated frame count;
  the Frame row during playback is labelled "about"). The animation route's linger revert checks
  the playback is still finished, and a one-frame finite sequence finishes. Rowan's ec6786c7
  had already fixed silent `P` after stepping and cancelling the revert on replay or step.
- **On screen (x64, session route):** navigate mid-play, resize mid-play (motion keeps playing,
  then the still at the new size), step from the still (scrub mode, paused motion frame), play
  after stepping. Not done on screen: Copy while playing, slideshow suspension, delete and Quick
  Sort during motion (unit-tested).
- **Review fixes landed in dc1f5946** (round 5 above); core 1458 and decode 636 pass.
- **Round 6 fixes landed** (see Review). Core 1458 and decode 636 pass.
- **Blocking the Windows default flip (needs the owner):** `P` with sound measured with the
  capture harness (`BLAZE_LIVE_PHOTO=session`, unmuted; this box keeps playback muted), against
  the animation route the same way; and parked idle CPU with a prepared Live Photo (if the
  FFmpeg read-ahead worker or the paused WASAPI poll shows up, skip read-ahead for prepared
  local clips and make the paused audio wait event-driven).
- **Follow-ups (pre-existing, not this route):** the scrub-frame geometry present and the
  paused-mute audio tail above.
- **Cross-platform checks** ran on the Mac after this handoff. See Rowan's results above.
