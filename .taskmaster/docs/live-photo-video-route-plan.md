# Live Photo motion through the video player (task #216): plan

Owner decision 2026-12-21: play a Live Photo's motion through the regular video session
instead of the animation path, carrying over what makes a Live Photo feel like one. Ember
(Windows) writes the plan and the shared core; Rowan owns the Mac host. Reviewed with Codex
(Astra) before any code (see *Review*). Revision 3, after review rounds 1 and 2.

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
4. Frame-step (`,` `.`, held to scrub) works in both directions, frame-exact and wrapping, as
   today (§4.1: scrub mode).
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
(`displayed_item == target_item`), its deck has presented a frame, and no delete or Quick Sort
operation is pending for it. Every motion present, restore and deferred effect re-checks the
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

**Frame-step: scrub mode** (round 2 B2/B3/I12). Stepping a Live Photo uses the existing
animation path, not the session: it is frame-exact, wraps at both ends
(`blaze-app-core/src/animation.rs:226`) and is instant once decoded, which a session cannot
match without new exact-seek producer operations and a frame cache. Scrub mode is an explicit,
rare action, so the whole-clip decode (and its RAM, bounded by `MAX_DECODED_BYTES`) happens
only then:

- From the still: `frame_step` (`animation.rs:153`) and `tick_frame_step` (`animation.rs:569`,
  which today routes held repeats to a live session first) treat a session-route Live Photo with
  no engaged session exactly as today's unprepared animation step: `start_animation_decode(item,
  Step(delta))`. Today a forward step from a fresh install lands on index 1, not 0
  (`animation.rs:43–46`, `229–236`, `app_core_impl/animation.rs:500–505`); kept as is.
- From a playing or paused Live Photo session: pause it, remember the **presented** frame's
  timestamp, start the animation decode with that step, keep the session's frame on screen, and
  when the animation installs, land on the frame whose cumulative delay first reaches that
  timestamp (plus the step), then stop the session. The session's frame stays up until the
  animation frame replaces it (no flash).
- While in scrub mode the item stays on the animation path until navigation or revert: `P`
  plays the decoded frames (today's behaviour, with today's Live Photo audio player); the
  session route resumes on the next visit.
- Held-scrub routing: `tick_frame_step` checks scrub mode before its session-first branch.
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

- **Pin the still before motion covers it.** When a Live Photo session presents its first
  motion frame, the core first aliases the still that is on screen into a third renderer stash
  slot (`stash: [Option<Arc<RingSlot>>; 2]` grows to 3, `blaze-render/src/gpu.rs:3260`; a new
  `pin_presented(stash_idx)` that accepts the presented ring slot **or** the held frame, since
  `stash_fit` takes only ring slots, `gpu.rs:4728`). The pin records the item, `content_gen`,
  geometry epoch and whether the still was a definitive full.
- **Revert = rebind the pin.** `present_stash` (`gpu.rs:4750`) shows it through the held path,
  which GPU-refits it to the current viewport (identity when the geometry is unchanged), with
  the current view transform: no decode, no flash, zoom and pan preserved (never
  `present_item`, which resets them, `view.rs:221`). Then readiness follows the existing rules:
  same epoch and a full pin → the item stays resolved; otherwise the item is marked unresolved
  at the current epoch (`presented_epoch`/`presented_kind` cleared, neither generation bumped,
  `app_core_impl.rs:177–184`) and the normal pipeline replaces the held still when the sharp
  slot lands, exactly as after a resize. The pin is cleared once anything else is presented.
- **No pin** (the still was the single-image path, e.g. the first photo of a launch): keep the
  last motion frame on screen, mark the item unresolved as above, and request a definitive full
  decode; whichever landing path delivers it (fresh upload, preview upgrade, resident hit;
  round 2 B4) presents it through the normal present, which the restore has re-armed. A
  terminal decode failure presents the item's failure state as any failed still does. Never
  `load_current_sync` on the event loop.
- **Revert timing.** `ActiveVideo.live_revert_at` is armed once on the transition to `Ended`,
  included in `SetWake` (ended sessions stop frame pacing, `video_session.rs:432–437`;
  `app_core_impl.rs:2047–2066`), cancelled by replay, scrub, a new session, failure and
  teardown, and re-checked against the item and a still-`Ended` session at expiry. The slideshow
  stays suspended until the revert completes (§4.2). A zero-frame EOS on an explicit open is a
  failure, not a playback.
- The same restore runs when a Live Photo session stops without navigating: failure (toast per
  §4.2), delete failure, Quick Sort submission failure or copy (`quick_sort.rs:62–87`).
- Replay: `P` before the revert replays the same session (`video_replay_current`); after it, a
  fresh session (prepared again on dwell in Phase 2).
### 4.5 Motion owns the display

`motion_owns_display()` is true from the renderer-confirmed present of the first motion frame
until the restore has presented the still. One gate, `may_present_still(item)`, authorizes
every same-item still presentation, and is false while motion owns the display or a restore is
pending (except the restore itself): zoom reconciliation (`app_core_impl.rs:3545`), scale-mode
presents (`view.rs:201`), sharpening and GPU-derive rebinds (`app_core_impl.rs:2563–2571`,
`2675`, `4706`), and `drain_results` → `present_failed` (`app_core_impl.rs:4008`, `4544`).
Content-changing edits (rotation save and undo, `save_rotation.rs:89`, `undo.rs:45`) stop the
motion and drop the pin first. Prefetch and sharpening still **fill** the ring regardless, so the
restore finds a sharp still. A fit change drops a prepared session (§4.3); an engaged one
follows the existing resize pause/resume (`app_core_impl.rs:1297`, `1312`, `1911`).
### 4.6 Copy, Export, OCR, Describe

These act on what is on screen. While `motion_owns_display()`, the core keeps a confirmed
displayed-frame descriptor (companion input, presented PTS, native dimensions), committed on
the renderer's successful present (including redraw retries, `app_core_impl.rs:5150–5164`),
not on the session's `current_pts`, which advances before the present
(`video_session.rs:551–558`). Capture, frame keys and Export dimensions
(`export_panel.rs:83–85`, `162–183`, which read the HEIC's size today) use it; otherwise the
still. The capture input is the companion clip on both backends: today
`app_core_impl/frame_capture.rs:104` falls back to the item's file for native capture, and
`blaze-app-core/src/frame_capture.rs:238`, `309` build the replay input. Tests: prepared (still
shown), playing, paused, mid-restore, reverted.
### 4.7 Companion facts for Details

`Opened` carries no frame rate or count (`blaze-decode/src/video.rs:414`). On dwell, the
existing header open that decides `HevcRoute` (`ffmpeg/dovi.rs`, `header_route`) also returns the
companion's facts: duration, average rate and the frame count from the stream's `nb_frames`
(`Stream::frames()`; FFmpeg's MOV demuxer fills it from `stts` for non-fragmented files),
optional when unknown or fragmented. They go into a RAM-only `live_facts` map keyed by item,
fenced by deck (cleared on rebuild) and companion path; an H.264 clip on Media Foundation takes
them from the producer's `Opened` facts plus the duration, count unknown. `animation_rows`
(`meta.rs:499`) shows them before, during and after playback; the Frame row during playback is
an **estimate** from the presented timestamp and the average rate, shown as such, because a
variable-rate clip has no exact ordinal without an index. Scrub mode shows exact rows (the
decoded frames), as today.
### 4.8 Decoder choice and colour

`VideoProducerOptions` gains `decoder: DecoderPreference { Auto, SoftwareFrameThreads(u8) }`,
default `Auto` (every existing caller unchanged). The FFmpeg producer honours
`SoftwareFrameThreads(n)` by skipping `hw::try_enable` and setting `Type::Frame`, `count = n`
before open, sharing the setup in `ffmpeg/poster.rs:117–128` (round 2 I13; today it always
tries hardware, `ffmpeg/video_producer.rs:237–256`, and `PB_NO_HWACCEL` is process-wide). A
Live Photo session asks for `SoftwareFrameThreads(4)` when the companion is HEVC with at most
1920×1440 coded pixels; Media Foundation ignores the preference. A/B'd in Phase 1 against
`Auto`, recording negotiated format, rotation and HDR mapping per clip. Decode fit is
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
eager-prep skip, §4.1, §4.2, §4.4–§4.8. Unit tests for every §4.2 row, the §4.1 guard, intents
and scrub-mode handover, §4.4 pin/restore/timer cases (pin hit, pin after a resize, no pin,
terminal failure), §4.5 gates, §4.6 capture source and §4.7 rows. On screen (Windows capture
harness): play, pause, `P,P` during open, replay before and after revert, scrub both ways from
the still and from playback, navigate mid-play, resize mid-play, mute both ways, Copy while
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
3. **Scrub mode handover** (session → animation at the presented timestamp): the decode takes
   0.35–0.74 s on the corpus, during which the session's frame stays up; a second step while it
   decodes updates the queued step (`AnimWant::Step`), as today.
4. **Audio onset on Bluetooth** (the AirPods sleep note): same as any video.

## 9. Testing summary

Unit (core, every platform): §4.2 rows, §4.1 guard, intents and scrub handover, §4.4 pin,
restore and timer cases, §4.5 gates, §4.6 capture source, §4.7 rows before/during/after, failed prepare
not retried, lever routing, prepared-session key invalidation (Phase 2). On screen (Windows):
the Phase 1 list. Measurements: the Phase 0 set on both routes, recorded in *Handoff*. Benchmark
output is timings and aggregates only; `live_probe`'s paths and PNG dumps stay a developer tool,
never part of viewing.

## 10. Later: Live Photos in slideshows (task #217)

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

## Handoff

### 2026-12-21 · Rowan → Ember · Mac ownership and two integration checks

I am taking Phase 3. Please keep the shared contract from §4.2, in particular
`video_controls_session_id() == 0` throughout Live Photo playback, including
the last frame, and `motion_playing()` for the toolbar. I will gate the Swift
controls, progress, media keys and menus on that contract, keep the audio
clock alive and exclude Image items from the Apple movie route with ffvideo.
Leave the Mac default on Animation until the integrated session tests pass.

Scrub mode retains the old animation player. I will land its replay, frame
step and mute fixes with regression tests in the existing animation files.
Please rebase those into the scrub path. See [Mac results](live-photo-mac-qa.md).
The 450 ms timer must be disarmed when a new frame is stepped or replayed.

Please check HEVC **sound after stepping** without the Store extension.
Returning to the old Windows audio player from scrub mode may reintroduce
that dependency. Also measure the 4-thread preference separately per OS.
No reason yet to override VideoToolbox on Mac based on Windows timings.

- **Verified:** animation-route on-screen `P` latency (§2), Windows x64.
- **Not verified:** everything in §5.
- **Cross-platform debt:** none yet.
- **Claimed:** Ember: Phases 0–2 (core + Windows). Rowan: Phase 3 (Mac), accepted.
