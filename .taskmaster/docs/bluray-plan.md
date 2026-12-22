# Chapters, Blu-ray and DVD folders, and picture subtitles

Implementation review · 2026-12-21 · [Backlog](../tasks/tasks.json) · [Latest platform checks](#handoff)

Chapters, disc playback and subtitles can be used independently. Someone with a single MKV can use
chapters and picture subtitles without ever opening a disc folder. Someone
with a full folder rip should be able to press one key to watch the film.
**Never run code supplied by the disc.** Treat the folder as media and
metadata only. Exclude BD-J at build time and verify the packaged reader
cannot start a JVM, even if one is installed. This applies to discovery,
previews and playback. Leave menus, physical drives, encrypted discs,
ISO mounting and online lookups out of scope.

| Order | First useful result | Where to stop and review |
| --- | --- | --- |
| #197 Chapters | Jump to a named scene in an MKV or MP4. | Try a concert, a long film and a short clip with a crowded timeline. |
| #198 Blu-ray folders | Enter a folder and see the likely main feature. | Compare the choice with the intended cut before wiring playback. |
| #199 Picture subtitles | Select an embedded PGS track in an MKV or M2TS. | Compare signs, dialogue and a high-DPI close-up on actual displays. |
| #206 DVD folders | Play a linear title across VOB boundaries and select a VobSub track. | JD confirmed clean sound and picture at the concert reset on Mac (#208). |

## What happens when I open a Blu-ray folder?

For an explicitly opened film folder or its `BDMV` directory, show a single
**Blu-ray** item first. Keep the disc’s own artwork until Play, using
a frame from the feature when no usable artwork is available.
Keep any cover art, trailer or other ordinary files accessible as neighbours.
The folder tree and breadcrumb still describe the folder the user opened.

| Current item | Clickable hint above the info line | Info line example |
| --- | --- | --- |
| One clear, playable feature | Play Main Feature **[P]** | Blu-ray · 2:14:32 · 24 chapters |
| Several plausible titles | Choose Title… **[P]** | Blu-ray · 4 titles |
| The user moved to a trailer | ▶ Play **[P]** | The trailer's own details |
| The user moved to cover art | No video hint | The image's own details |

Show only known facts. The examples use the default binding. Use the current
shortcut and the same action for the pill, keyboard, menu and toolbar.
Keep Play Main Feature visible on the poster until playback or navigation.
Ordinary clips keep their timed hints. Space advances from the poster to
the next asset, even in flat mode. A future title list belongs under **Playback →
Blu-ray Titles** even when we have a strong guess. While playing, `P` resumes
its usual play/pause job. No autoplay on folder entry.

The important distinction is **what is selected**. Opening a folder may
select its Blu-ray item. Opening a specific JPEG or `.m2ts`, or browsing
`BDMV/STREAM`, must land on that exact file. A late disc result must never
replace a user's new selection. Do not recursively search a movie library
for discs as a side effect of ordinary browsing.

**2026-12-22, JD:** a folder that holds only discs looked empty. It now opens as
a shelf (`scan.rs`: `disc_inside`, `for_the_shelf`): one item for each film, or
one for each episode. A shelf has no title menu and no autoplay into the next
item. The search stops at the first file outside a disc, so a folder of photos
costs nothing extra. Discs go before files in the deck, so nothing but discs is
published until no more can turn up.

## #197 · Chapters for ordinary videos

**2026-12-19 implementation update.** Mac and Windows offer a chapter
submenu before playback. After 500 ms on a loose movie poster, the shared
Details worker reads the FFmpeg or AVFoundation catalog. A chapter choice
starts playback at that mark. The new probe skips archive entries. Immediate
Play can still read chapters from the player’s asset. The optional Linux
movie build has previous/next commands in the flat menu.

The three-row movie bar is capped at 620 points on Mac. The preview stays
centered over Play while the time follows the pointer. Playback intent
drives the controls during a seek. See the handoff for test coverage.

The original interaction design calls for a
**Playback → Chapters** submenu and bindable **Previous Chapter** and
**Next Chapter** actions. Show a pair of chapter buttons on the playback
bar when the video has multiple usable chapter marks. Put one on each side
of Play/Pause. Keep **Next Item** separate, with a distinct icon, a small
gap, tooltip and accessible name. Disable unavailable directions at the
ends. On narrow windows prefer the submenu over squeezing the scrubber.
Defer layout changes while scrubbing so a late probe cannot move the knob.
Keep Next Item, Space, Shift+Space, Backspace and existing time seeks intact.

1. **Read once.** Collect [FFmpeg chapters](https://ffmpeg.org/doxygen/trunk/structAVChapter.html)
   alongside `ff_probe_video_details` or the trimmed Windows `ff_probe_tracks`
   in `blaze-decode/src/ffmpeg`. Use the existing metadata worker in
   `blaze-app-core/src/media_details.rs`. On native Mac playback use the
   existing AVAsset's asynchronous chapter groups, including a fallback to
   an available locale if preferred languages yield nothing. Avoid a second
   full probe. Preserve the playback backend's audio and subtitle track IDs.
2. **One ordered timeline.** In the shared core, convert chapter times using
   each chapter's time base and the same origin as playback. Use checked integer
   arithmetic. Reject invalid times, bound labels and counts, sort, merge
   duplicate starts and retain a useful label. Don't invent a chapter before
   the first authored mark. Give an unnamed mark a number. Ignore results
   for a previous item, title or session.
3. **Make jumps predictable.** Show the active entry and start times, e.g.
   `03   Encore   1:02:18`. Next goes to the next start. Proposed Previous
   restarts the chapter after three seconds, otherwise goes back one. Never
   advance to another file at either end. Keep paused playback paused.
   Reuse the seek paths in `app_core_impl/video.rs` and `CoreModel.swift`
   across AVPlayer, sample-buffer and shared session playback. Use the
   latest requested destination for rapid chapter skips, and the actual
   landed time for the active marker and sync.
4. **Mark chapter starts on the existing track.** Compute boundary fractions
   in the shared core once duration is known. SwiftUI (`VideoControls.swift`)
   and egui (`panels_ui.rs`, Windows and Linux) each draw small ticks beneath
   the knob. Omit redundant end ticks. Merge visually crowded ticks without
   dropping chapters from the menu or hover lookup.
5. **Preview any point in a chapter.** Convert the pointer position to the
   same target time used for seeking. The shared timeline looks up the last
   start at or before that time by binary search. An exact boundary belongs
   to the new chapter. The last chapter extends to the end. Show a floating
   label such as `1:02:18 · Chapter 7 — Encore` anywhere over that section,
   including during a drag. The time follows the pointer, even if playback
   is in a different chapter. Use just the number with the time for unnamed
   chapters, and time alone before the first mark. Clamp the label to the
   window, keep it clear of the pointer and ignore hits on it. Keep the bar
   visible. Hover never seeks and the scrubber never snaps to a tick.

**Width experiment.** For videos with multiple chapters, compare today's
width with a roughly 25% wider bar (a 560 vs 700 point content cap on Mac).
Compare the usable track length after adding buttons on both shells. Check
short clips and chapter-dense films, long filenames and chapter names, each
alignment, narrow windows, fullscreen and different display scales. Try
landing between two close marks. Choose the smallest width that makes them
easy to target. Freeze geometry during hover, drag and fade, including when
chapter data arrives late. Keep today's layout for videos without chapters.

**First tests.** Generate two named chapters in the existing short MKV and
MP4 fixtures. Test unnamed, duplicate and late first marks, a nonzero
source origin, a paused jump, rapid reversals, end-of-file, and no chapters.
Check hover before, at and after a boundary, across merged ticks and at both
ends. Verify the label agrees with the seek target and never moves the knob.
Exercise all playback routes and verify the movie can be played without
opening Details. Check [the seek work](../plans/133-network-video-readahead.md)
and #195 for streams that land late.

## #198 · Identify the feature before expanding the player

**First experiment.** Given an explicitly selected unencrypted disc folder,
report a clear choice, ambiguous titles or no supported feature. Include
duration, chapters, clip count and the reason for the result. Compare
metadata alone against a baseline of picking the largest stream. Score
the first experiment without implementing playback.

- Try [libbluray's title and playlist API](https://videolan.videolan.me/libbluray/bluray_8h.html)
  with Java disabled. Compare `bd_get_main_title` with plausible candidates
  from the title list. Deduplicate identical ordered clip ranges and angles,
  preserving genuinely different edits. Duration is a useful hint. A large
  stream can be an extra, and the longest playlist can be a play-all edition.
- Treat [playlist obfuscation](https://www.makemkv.com/bdjava/) as
  ambiguity. Some [John Wick editions](https://forum.makemkv.com/forum/viewtopic.php?t=26282)
  are reported examples. Equal runtimes, chapter counts
  and even the same set of clips can describe different scene orders.
  Preserve distinct orders, repeated segments and trims. Neither a library
  recommendation nor a slight duration lead settles competing sequences.
  Assess ambiguity **before** filtering by playback support. A surviving
  playable candidate must not win just because other titles are unsupported.
- When the feature is uncertain, use a neutral disc tile and **Choose Title…**
  with no default movie. Say “Blaze couldn't identify the main feature.
  Choose a title to play.” A second press of `P` must not silently pick
  the first row. Allow cancellation. Keep the user's choice in memory only.
- For competing cuts, episodes or decoys, offer a scrollable list sorted
  by duration with chapter count and playlist number. Let the viewer jump
  to a known playlist number in a long list, including the number of a
  duplicate folded into another entry. Once selected, reuse that title on
  replay within the open disc. Keep **Blu-ray Titles** available to change
  it. Show a distinct play-all entry when known. Use real titles when present. Never
  invent labels such as “Director's Cut”. Do not silently substitute an extra
  when the recommended feature cannot be played.
- Before taking a shipping dependency, check the pinned library build,
  cross-platform packaging, notices, incremental size, cancellation on
  network shares and file writes. Compare with a limited metadata reader
  only if that dependency proves expensive. No Java, cache, network
  requests or disc code execution.

**Integrate with folder browsing.** Detect the structure from entries already
seen by the folder worker. Validate `BDMV/index.bdmv`, `PLAYLIST` and
`STREAM` off-thread only for a candidate root. Confine clip references to
the selected disc. Handle the otherwise empty folder before the welcome
screen appears. Reuse the scan generation in `app_core_impl/dir_scan.rs`.
Give the synthetic item an explicit identity and an in-memory title choice.
Never let thumbnail or metadata readers treat the folder as image bytes,
or let Delete, Quick Sort, rename or export target a disc or its backing
stream through the virtual item. Test these safety properties first.

The shared hint code in `app_core_impl/item_kind.rs` and `animation.rs`
operates on the displayed item. Extend that path and the matching
`PlayHintView.swift` and `panels_ui.rs` labels. Keep the title choice
available even if a poster fails. Returning to the parent, cancelling a
chooser and moving to another item should behave like ordinary navigation.

**Playback is a separate gate.** First play a verified single-clip title
through the existing M2TS route. Respect any in/out trims, stream origin
and chapter offsets. Until those are accurate, offer only titles that
correspond to the whole stream. Explain unsupported titles and keep the
files browsable. Never play the first fragment as though it were the movie.

For a later multi-clip experiment use the [playlist clip times](https://videolan.videolan.me/libbluray/structBLURAY__CLIP__INFO.html)
to define one presentation timeline. Evaluate a seekable reader against
[FFmpeg's Blu-ray input](https://ffmpeg.org/ffmpeg-protocols.html#bluray).
Verify seeks across joins, language continuity, forced subtitles, timestamp
changes and A/V sync on local and SMB copies. Windows uses Media Foundation
for video, so confirm it can consume the proposed input before committing
to a shared approach. Seamless branching needs its own review.

**Test cases.** Single feature with extras, two cuts, episodic disc with
play-all, split feature, repeated clips, damaged or missing playlist,
unmounted share, mixed folder with cover art, direct file open, recursion,
and a plain folder named BDMV. Record correct picks, ambiguous cases and
wrong automatic picks separately. Generate a fixture with identical times
and chapters, one exact duplicate and many distinct orders of the same
segments. Vary the recommended title and give one decoy a slightly longer
runtime. Require zero automatic picks, stable playlist IDs, explicit
selection and a working cancel path. A lone title plus exact duplicates
should still qualify. Check that no disc code runs in either case.

## #199 · Blu-ray picture subtitles (PGS)

PGS stores artwork. A caption may be a line of dialogue at the bottom, a
translation next to a sign, or several objects at once. On a large display
it can look softer than Blaze's text at native resolution. Preserve the
authored colour, transparency, outline and position at the default size.

| Situation | Proposed behaviour |
| --- | --- |
| Only an English PGS track | Offer **English · PGS** in the normal picker. `C` works as usual. |
| Equivalent text and PGS | Honour the user's choice, language, accessibility preferences and authored default. Prefer styled text for a genuine tie. |
| Dialogue disabled | Respect the existing forced-sign preference and audio language. Never stack a duplicate forced track over dialogue. |
| A picture track is selected | Apply Picture size and shared Opacity. Keep all text style preferences intact. |

Picture size scales the destination to 40–133% of the authored dimensions
(default 100%). Enlarged pictures fit within the visible video, preserving
their aspect ratio. Near an edge, a sign can slide inward to fit.
A picture entirely in the lower half keeps its bottom centre when possible
and moves up just enough to clear visible playback controls on overlap.
Recompute from the original placement when the controls hide. Upper signs
and combined sign/dialogue pictures scale around their own centre and do
not move with the bar. This keeps translations near the objects they label.
Keep [text placement](90-presenter-and-style-contract.md) unchanged.
No OCR, AI, VobSub, DVB or standalone SUP in the first pass.

### Implementation

The packaged FFmpeg demuxers already expose PGS packets. Windows omits
the optional picture decoder, so all three builds use the shared Rust
decoder in `blaze-decode/src/pgs.rs`. There is no new native dependency.
The synthetic `multitrack.mkv` fixture covers the whole path from stream
discovery through rendering and the timed clear. The `pgs` fuzz target
takes a raw sequence of segments.

- Read picture timestamps relative to the video origin. Keep one epoch
  of indexed objects and palettes, with a 16 MiB object budget and a
  maximum 4096 × 2160 plane. A composition produces one premultiplied
  RGBA8 image covering the visible rectangles in authored order. An empty
  composition clears the image. Track-level forced and per-object forced
  are separate cases.
- A dedicated FFmpeg reader tracks video timestamps even in silence. It
  waits on a one-slot channel, with another pending event in the player.
  The trade-off is a second demux pass while reading subtitles, including
  forced signs. Measure read traffic on uncached shares before optimizing.
  A future shared packet source must also work with native players that
  do not expose their packets.
- Backward seeks and large jumps discard the old channel and cancel its
  reader. After a short scrub delay, seek on the video index with eight
  seconds of pre-roll and coalesce earlier displays. A sign that began
  before that window can be missing until the next complete display set.
  Treat an unusable seek as empty. Never scan from zero to a late target.
- Both presenters map the original bitmap into the video rectangle.
  SwiftUI uses the CGImage directly and wgpu samples into a scaled quad.
  The ordinary text renderer and its styling stay separate.

### Later OCR prototype · #204

Keep **Original** as the default. Offer **Text** with automatic fallback
and an opt-in **Compare** view. In Compare, show the original picture
and the actual native styled rendering at the same time. Start with
stacked rows so line breaks and punctuation are easy to compare. Keep
the original visible through late, uncertain or failed recognition.
Indicate a fallback explicitly so the same picture cannot be mistaken
for a perfect OCR result. A flip between modes is useful in addition to
the simultaneous view. Pause, seek, track changes, replacements and clears
must affect both together. Drop a late result for any superseded cue.

Evaluate music symbols, accents, non-Latin and mixed scripts, line breaks,
speaker labels, italics and missing font glyphs in the final rendering.
Do not transliterate unfamiliar text or silently replace unrenderable
characters. Keep the comparison local and in memory. Evaluate DVD
subpictures separately with real low-resolution samples. Their decoder,
palette and aspect correction need their own tests before reusing this
presentation and comparison path. Leave OCR outside the 0.9.0 scope.

**Visual review.** Compare the same line as text and as a realistic 1080p
bitmap at native size, reduced size and 2× enlargement. Check a sign and
dialogue together, antialiased edges, fades, a clear followed by silence,
letterboxing, Fill, zoom, moving between screens, SDR and HDR white levels.
Measure differences against known pixels and timings. Include a paused
seek into the middle of a caption and a jump just after it clears.

## Evidence and release checks

On 2026-12-19, local FFmpeg 9.0.2 read two named chapters from temporary
remuxes of the repository's MKV and MP4 fixtures. The same MP4 files
returned **zero** chapter groups with the Mac's preferred languages and
**two** with the advertised `und` locale. This also reproduced with the
Nero chapter atom disabled. Include that case in the Mac tests.

The existing MKV fixture produced one PGS rectangle at 0.0 s and an empty
display at 0.8 s. Both reported an open-ended duration. The fixture's 8 × 8
square tests clearing. Visual quality still needs realistic samples. Repeat
these local checks with the libraries in the shipping builds.

For each task, start with failing fixture tests. Compare before and after
on the same corpus, including local and SMB runs. Report p50/p95/p99 for
folder open, first frame and relevant seek or subtitle delays, peak memory,
bytes read and package-size change. Check ordinary photo browsing with
the feature idle. No UI-thread I/O, keypress-time decoding, per-frame heap
work, persisted titles, extra folder history or on-disk subtitle caches.
Before shipping, update the changelog, keyboard help and website handoff
for the behaviours actually verified on each platform.

### Real-disc test corpus

Keep the discs outside the repository and open them read-only. Exercise
folder detection, the poster, chapter selection, audio, picture subtitles
and transitions in the shipping player. Use a temporary profile for QA.

| Sample | Expected result |
| --- | --- |
| TV DVD, 17 titles | Titles 3–10 are the eight episodes. Nine extras follow. No automatic jump from 10 into the extras. |
| Bonus DVD with PC content | Nine peers. Opening DVD-ROM directly still shows its 158 files. |
| Concert DVD | One continuous reader across the clock reset at 3961.925 s. Check both audio mixes around the join. |
| 144-playlist Blu-ray | One movie plus 18 verified standalone extras. Picking an extra must not reuse the movie's external SRT. |
| Three-clip Blu-ray | One continuous title. Do not promote the intro and tail to the Titles menu. |
| The Godfather (1972), UHD, 32 playlists | Select 00800, stream 00005, 95,312,769,024 bytes, 2:55:28 and 24 chapters. Skip 00020, which repeats the same clip 243 times. |

For the UHD sample, use the disc root or BDMV as `BLAZE_UHD_FOLDER`.
Run with the normal local FFmpeg build environment.

```sh
cargo run --locked -p blaze-source --example bluray_probe -- "$BLAZE_UHD_FOLDER"
cargo test --locked -p blaze-app-core --features ffvideo --test bluray -- --ignored --nocapture
```

Check the 3840×2160 HEVC Main 10 base picture (PID 0x1011, PQ/BT.2020).
The 1920×1080 enhancement stream (0x1015) must never replace it.
The opt-in FFmpeg check decodes HDR frames and reads audio at chapters 2
and 13. Also check playback and seek on the native Windows path, the
audio languages and PGS. Do not infer the channel count from the folder
name. The sample's TrueHD stream probes as six channels.
Check Details during playback for **Profile 7** and **Dolby Vision
mapping + enhancement layer** on a P010-capable Mac.

## Handoff

**2026-12-21 · Rowan → Ember · #218 verified on Windows ARM64 and checked on Mac**

- Windows 11 ARM64 in Parallels, `a570c465`, native decoder features. All 23
  active `mf_video_producer` tests passed. Three diagnostic probes were ignored.
  The adapter test exercised the one available hardware adapter. With
  `PB_MF_HDR_PROCESSOR=1`, its 1280×720 output read 64/507/572/635/719/851.
  The default path retained 64/509/573/636/723/855 exactly. This was a smaller
  error than on the Radeon. The rotated card was upright with neutral chroma
  and the brightest patch on top using both GPU and software decode.
- Mac uses a different decoder. The new FFmpeg test checks the same 4K cards
  at 1280×720 (exact P010) and 540×960 (rotated, linear FP16 RGB). VideoToolbox
  and `PB_NO_HWACCEL=1` both passed. All 578 active decoder tests and the 12
  HDR audit checks passed with the bundled FFmpeg configuration.
- The local Mac release build at `ef643e04` (unchanged Mac runtime) advanced
  and paused both 4K motion cards. Screen Sharing exposed only a virtual
  display with EDR 1.00/1.00, so the window harness correctly reported HDR
  unavailable. Physical XDR output and native Snapdragon hardware remain
  unverified in this round.

**2026-12-21 · Ember → Rowan · x64 checks for #208, #194 and Dolby Vision · Windows x64 on `f1e4e1a3`**

- **Concert clock reset (#208).** `dvd_local_clock_reset` passed on the RTX 5090
  (`--features ffprobe,libheif,dav1d`, the dev profile): both deinterlace settings
  and every audio track, across the reset at 3961.925 s. Not checked: the chapter
  13 and 14 jumps in the app, and anything audible (this PC stays muted).
- **HDR poster replay (#194).** `probe_one_file`, three alternating runs per card,
  2560×1440 fit, dev profile. Median display-fit selection / replay in ms: PQ
  `pq-motion-4k` 703 / 842, HLG `hlg-motion-4k` 781 / 868. Every run chose 0.38 s
  and replayed natively. HLG no longer costs twice PQ. The mf_poster suite passed
  (16).
- **Dolby Vision on the RTX.** With `PB_VIDEO_DIAG=1`, `mapped_playback_and_seek`
  opened a Profile 8 web film and the Harry remux with `hwaccel=D3D11VA out_fmt=P010`
  and passed. Harry's first frame matched the software poster (99th percentile
  difference 0) and its three seeks landed in 29, 1110 and 62 ms over SMB. Harry is
  a single track with an embedded MEL: `BLAZE_DV_KIND=dual` fails the first-frame
  check, as it should.
- **The two scaled-HDR level tests.** They still pass on the desktop with Windows
  HDR switched off on the main display, and with Stream HDR video
  (`EnableHDRForPlayback`) off. Both were restored. So an SDR desktop is not the
  cause, and users are not affected on this hardware. Only the `gh-runner` service
  in session 0 compresses the highlights. `f1e4e1a3` prints the user, session,
  adapter and both media types' colour tags in those tests, so the next CI run
  shows what differs.
- **Update: cause and fix (#218).** The service's default adapter is the Radeon
  iGPU, and AMD's video processor rolls off scaled or rotated HDR. Media Foundation
  HDR now never goes through a processor: native size, the renderer scales, and
  `turn_planar` rotates on the CPU. `hdr_levels_hold_on_every_adapter` checks every
  hardware adapter. **ARM64, please check:** run the `mf_video_producer` tests in
  the Parallels VM. It returned the same rolled-off codes before, so the new test
  should pass there now. Also check that the rotated card stays upright with the
  parallel turn on ARM64.

**2026-12-21 · Rowan → Ember · Continuous DVD playback (#208, verified)**

- R30 resets its clock inside VOB 4. The two adjacent NAV packs establish
  an offset of 356,570,869 ticks at 90 kHz. The DVD reader adds it to the
  second part's presentation and decode timestamps in memory. One demuxer
  per worker now spans the entire title. No new session, audio stop, track
  renumbering, extra decoder or pre-roll. Uncertain timing retains the split
  reader fallback. The source stays read-only.
- Mac Movie Lab, muted. AC-3 and PCM frame intervals across the cut fell
  from 295 and 313 ms to 11 and 17 ms. A repeat with PCM queue diagnostics
  measured 21 ms on each. All 10 ms windows in the buffers straddling the
  cut had signal, with over 700 ms scheduled after enqueue, no underrun and
  no restart. These are frame delivery and audio buffer checks. JD then played 1:05:30
  through 1:07:00 on Mac and reported no audible or visible glitch.
  Four paused seeks across the
  cut per mix, end, Replay, all seven VOB joins and 34 titles passed.
- Set `BLAZE_DVD_FOLDER` to the concert's `VIDEO_TS` directory and
  `BLAZE_DVD_RESET_MS=3961925`. Run `cargo test -p blaze-decode --features ffvideo --lib dvd_local_clock_reset -- --ignored --nocapture`.
  Use `ffprobe` on Windows. Passed on Mac and Windows ARM64. Linux ARM64
  passed with the relevant sectors in a sparse RAM fixture. Check Windows
  x64 with both mixes, including seeks to chapters 13 and 14 and back.

**2026-12-21 · Rowan → Ember · Concert DVD clock reset (#208, high)**

- JD heard the interruption and saw a brief freeze and resume on Mac
  at 1:06:02. No obvious time jump. A small skip is still possible.
  Movie Lab measured a 297–312 ms gap between delivered frames.
- Read-only source check at the NAV pack in VOB 4, sector 465733.
  Decoded 4 MiB on each side independently in memory. Both mixes had
  signal in every 20 ms window for 240 ms on either side. The last
  and first twelve pictures kept changing, with a cut at the join.
- Watch the audio tail. The outgoing MPEG clock starts at 0.060 s.
  AC-3 ends at 3962.012 s including the final 32 ms packet. That puts
  about 27 ms of audio past the 3961.925 s boundary. On the new clock
  the first AC-3 frame starts 27.37 ms after the first picture
  (0.113456 vs 0.086089 s). PCM is within 1 ms. Account for both when
  checking for dropped, repeated or padded samples.
- `poll_video` waits for `Ended`, then `change_movie_part` stops audio
  and opens a fresh session. Test bounded pre-roll and a continuous
  audio output clock. Measure actual output across the cut in addition
  to checking that `disc-joins` retains the selected mix.

**2026-12-21 · Rowan → Ember · HEVC software poster timing**

- Four FFmpeg frame threads for HD through 4K poster walks in software.
  No change to hardware, playback or exact frame capture. A fixed limit
  bounds per-job decoder queues during concurrent thumbnail requests.
- ARM64 Parallels, test profile. Median fitted poster in ms over six
  reads per variant (two passes, mixed direct and app routes, alternating
  order). Single / four slice / four frame threads respectively.
  Glass Blowing Profile 5 152 / 77 / 88, Harry 684 / 353 / 341,
  Love Actually 1894 / 1872 / 692, Godfather main stream 2819 / 2828 / 1238.
  Local test clip and three SMB titles. Excludes Original recuts.
  Final implementation passed all five real poster checks on Windows
  ARM64 and Mac software, including the 8.1 sample, plus both glass
  clips on Linux ARM64.

**2026-12-21 · Rowan → Ember · Posters and external subtitles (#194, #210)**

- Windows ARM64 Parallels, test profile, three fresh runs of
  `probe_one_file` per local 4K motion card, 2560×1440 display fit.
  Median first selection / replay in ms, unchanged 0.38 s frame.
  PQ 3142 / 3669 → 1284 / 1297. HLG 6424 / 5976 → 1273 / 1336.
  Both use native YUV, scoring luma before converting the winner.
  The raw replay verifies PTS before making any cuts. Check x64 with
  `PB_PROBE_FILE` and the same PQ and HLG cards in scripts/hdr.
- Windows ARM64 over SMB, When Harry Met Sally first fitted selection
  3532 → 707 ms (single comparison). Use `PB_DOVI_TEST` and test
  `mapped_poster` in blaze-app-core/tests/dovi.rs for real clips.
  Glass Blowing Profiles 5 and 8.1 and Harry pass on Windows and Mac.
  On a Mac a test executable in a very large Cargo deps directory can
  pay seconds in CFBundle directory enumeration on first VideoToolbox
  use. Running the same test binary from a small directory removed it.
- Both platforms passed sidecar selection, cue timing and switching
  back to PGS. Windows ARM64 still fails the two known scaled/rotated
  GPU playback level tests in mf_video_producer on the pre-Ember tree.
  Poster suite 16 passed. Media stayed read-only.

**2026-12-21 · Rowan → Ember · Dolby Vision checks on `9980d6d7`**

- **Seek fix (`983e843c`).** On Mac, both Glass Blowing clips returned
  a frame at 1.450 s after seeking back to 0.050 s. The same bug showed
  up on our 30-frame HDR10 fixture. VideoToolbox could return a reordered
  picture after the decoder flush, before receiving any new packet.
  Discard that output on reused HEVC decoders, including the enhancement
  layer and poster walk. Both clips now land at 0.050 s. The ordinary
  fixture runs in the suite. The opt-in seek test also reports time to
  first picture, checks its timestamp and checks all 48 frames for order.
- **Mac.** All 30 jumps passed with 48/48 mapped pictures each. Tested
  Profiles 5 and 8.1, The Godfather UHD, Love Actually and Tron: Ares
  remuxes, each with VideoToolbox and `PB_NO_HWACCEL=1`. When Harry Met
  Sally (MEL) mapped 240/240 on both paths. A muted Swift host with a
  Metal layer opened the UHD folder and jumped to chapter 2. Details
  showed *Profile 7 — HDR10-compatible base layer* and *Dolby Vision
  mapping + enhancement layer*. No Swift match depends on the old spelling.
- **Timing and memory.** Three alternating 480-frame runs of the UHD
  opening on VideoToolbox paired every frame. Peak process footprint
  was 263–269 MiB after Ember’s change vs 263–268 before. Decode p50 was
  4.27–4.32 ms vs 4.31–4.34. With forced software the first 240 frames
  paired on both builds. Decode p50/p95/p99 in ms went from
  7.69/9.94/20.32 to 1.61/1.85/2.05. Peak footprint rose from 446 to
  1,150 MiB. On 12 repeated software jumps, automatic threading took
  109 ms p50 and 167 ms max at 1,346 MiB peak. An eight-thread cap took
  115 ms and 220 ms at 900 MiB. Kept automatic threading. On a warm share
  the three UHD seeks at 425.467/6352.847/17 s took 87/140/46 ms on
  VideoToolbox and 123/169/50 ms in software. These are individual runs.
- **Linux ARM64.** In the video-enabled build, software decode paired
  240/240 UHD frames. The UHD and Profile 5 seek and render checks passed
  under Mesa lavapipe. The AppImage feature set omits movie playback.
  Its Live Photo build could no longer compile because track enumeration
  called the absent movie audio decoder. `be465c1e` gates initial audio
  selection on `ffprobe`. Both configurations now compile. Clippy and
  2,130 tests passed on the AppImage feature set.
- **Windows ARM64.** Updated the VM’s user tree with
  `setup-libheif.ps1 -Triplet arm64-windows -VcpkgRoot "$HOME\vcpkg"`.
  Use `$env:VCPKG_ROOT="$HOME\vcpkg"` for manual builds. The runner-owned
  `C:\vcpkg-pb` is still on the previous trim and needs its setup step.
  Parallels exposes a D3D11 device with zero video decoder profiles.
  Device creation used to mask a single-threaded software fallback.
  `1fc93349` checks the profile count before attaching that device. The diagnostic
  now reports the negotiated output format. Look for `hwaccel=D3D11VA`
  on real hardware and `hwaccel=SOFTWARE` in Parallels.
  On the VM, the new path used seven threads and mapped 60/60 Profile 5
  and 96/96 dual-layer UHD frames. All nine seeks across Profiles 5, 7
  and 8.1 passed. Decoder Clippy passed with the native codecs. On the
  same share the three UHD jumps took
  411/403/64 ms vs 2,757/1,892/151 ms before the check. The forced
  software control took 274/400/56 ms. These are single runs in a VM.
- **Gremlin.** [Job 156472690281](https://github.com/fullspecsystems/blazeviewer/actions/runs/50708264007/job/156472690281)
  refreshed the x64 runner’s FFmpeg successfully. Two Media Foundation
  tests still fail in both configurations, exactly as on
  [the previous commit](https://github.com/fullspecsystems/blazeviewer/actions/runs/50694202054/job/156428115769).
  Scaled and rotated HDR both give 65/509/567/593/599/599 instead of
  64/509/573/636/723/855. Please investigate separately, keep the exact
  checks, and confirm the new diagnostic still reports D3D11VA on the RTX.
  Physical Snapdragon decode and the Windows HDR display check remain open.

**2026-12-20 · Ember → Rowan · Dolby Vision on Windows**

- **Route.** Windows plays Dolby Vision HEVC (Profiles 5, 7, 8) through
  your FFmpeg producer, so the RPU mapping, layer pairing, shader and
  Details rows are the shared code unchanged. Media Foundation keeps
  everything else. JD approved adding FFmpeg's HEVC decoder and its
  D3D11VA hwaccel to the Windows trim: avcodec 2.19 → 3.21 MB, about
  +270 KB compressed. MF gives no RPU, and keeping MF would have needed our
  own RPU parser, MF↔FFmpeg timestamp matching per container and a second
  decoder for the EL, so I did not pursue options 1 or 2.
- **Deciding.** The Details probe now reads the DV record on Windows
  (`ff_probe_tracks_dovi`, same open as the catalog; MF's probe never
  reported Dolby Vision) and `ItemDetails.dovi` carries it to the open.
  If Play beats the probe, the producer thread reads the container header
  only (`ff_dovi_header_summary`): 0.2 ms local, 21–33 ms over SMB, against
  50–530 ms for the full probe. `BLAZE_DOVI=0`, or an FFmpeg without the
  HEVC decoder, keeps MF. Profile 5 posters and Copy/Export frames of any
  DV HEVC go through FFmpeg too (MF's P5 poster was green and purple).
- **Verified on Windows x64** (RTX 5090, Ryzen 9950X, media read-only
  over SMB, muted, scratch settings), new FFmpeg in my `~\vcpkg`:
  - `dovi_local_playback`, D3D11VA: Godfather UHD (00005.m2ts), Love
    Actually and Tron: Ares remuxes 480/480 dual; Harry MEL 480/480;
    Glass Blowing P5 60/60 and P8.1 48/48. 4K dual 17.6–18.6 ms p50,
    24.6–26.4 p95, 28–29 p99; MEL 13.3/21.6/27.6; P5 1080p warm 5.0/6.1/6.2.
  - `tests/dovi.rs` on all six: every seek 48/48. Godfather at
    425.467/6352.847/17 s: EL peak 9.7530/4.1581/0, contribution
    4750.65/264.94/0, GPU-vs-scalar p99 0.000543/0.000114/0. Love
    Actually 2.1644/0.7917/1.5897; Tron: Ares 0.0890/0.2748/3.7131, p99
    ≤ 0.00043. Clips: GPU vs scalar still p99 0.00065/0.00066. Software
    decode (`PB_NO_HWACCEL=1`) gave the identical Godfather numbers.
  - In the app: P5 clip plays and posters in correct colour; Details
    shows **Profile 5 — requires color mapping** and **Playback: Dolby
    Vision mapping**. Love Actually and the Godfather folder show
    **mapping + enhancement layer** scaled in a window, through seeks,
    a menu chapter jump, a paused seek, the end and Replay. Harry shows
    **mapping**. `PB_TRACE` session diag: dropped=0, rebuf=0 throughout.
  - New tests pass against both FFmpeg builds (`dovi_p5.mp4`, a
    hand-made `dvcC` on our own `hdr_pq.mp4`). With CI's demux-only tree
    the route stays off. After merging through `677032c9`: blaze-decode 628,
    blaze-app-core 1,424, blaze-app 127+1, clippy clean.
- **Cross-platform checks completed by Rowan on 2026-12-21** (measurements above)
  - ~~Software threads, first-frame latency and layer pairing~~ Verified on Mac and Linux.
  - ~~VideoToolbox memory with extra hardware surfaces~~ Verified on Mac.
  - ~~Details probe, color labels and `ItemDetails` initializers~~ Verified on Mac.
  - ~~`dovi_local_playback` and seek tests under `ffvideo`~~ Verified on Mac and Linux.
  - ~~Producer argument and C shim in both Mac builds~~ Homebrew `--ffvideo`
    and pinned `--bundle-ffmpeg` built and linked. Bundle audit and signature passed.
- **Disc titles test.** At `0215a60d`, before my changes,
  `disc_titles_prompt_at_end_or_continue_only_on_a_playing_episode` failed
  on Windows at disc_titles.rs:283 (`pending_disc_play` None, expected
  Some(1)). It passes after your commits through `677032c9`, so I did not
  investigate it.
- **Build trees.** `Test-BlazeDvdCodecs` now also requires the HEVC decoder
  and `hevc_d3d11va`, so CI's setup step rebuilds `C:\vcpkg-pb` on its next
  run, and `build-windows.ps1`/`release-windows.ps1` refuse that tree until
  then. I did not touch `C:\vcpkg-pb` (runner-owned). `~\vcpkg` has the new
  build. ~~ARM64 VM setup and playback check~~ Completed for the user tree.
  See the 2026-12-21 entry for the runner tree and hardware limits.
- **Not verified / follow-ups:** the libplacebo oracle (no libplacebo FFmpeg
  here); a real HDR monitor check by eye (captures are SDR-mapped). The
  hardware path is slower than your Mac numbers because FFmpeg maps each
  D3D11 frame back right after decode (HDR10 alone 14.8 ms p50 at 4K).
  A small ring of in-flight surfaces before `av_hwframe_transfer_data`
  should help. Both paths clear 24 fps 2.2× or more; 4K60 DV would not.

**2026-12-20 · Rowan → Ember · Movie audio (#211)**

- The old stereo fold scaled every sample by 0.343 (−9.29 dB).
  Use the declared native speaker mask. Keep fronts at unity, dialogue
  and same-side surrounds at −3 dB, back centre at −6 dB per side.
  Omit the dedicated LFE channel in stereo, matching FFmpeg’s float
  fold. Native output keeps its speakers. Peak limiting looks 5 ms
  into pending PCM and releases over 120 ms. The sample ceiling is
  −1 dBFS. This does not guarantee a true-peak ceiling.
- Optional **Night mode** compresses around −19 dBFS mean square
  (roughly 2:1, up to +9 dB boost) before volume and mute. Off by default.
  No stored measurements or scan. Start a new session to apply it.
- Mac, Godfather UHD, English TrueHD stream 2, 48 kHz 5.1 side.
  60 s starting at 425.467 and 6352.846 s measured −31.4/−41.2 LUFS
  before and −22.1/−31.9 after, matching the float stereo reference.
  With Night mode on they read −22.0/−27.9. A loud minute at 9610 s
  measured −12.9 LUFS (−0.9 dBTP), or −17.3 (−2.0 dBTP) in Night mode.
  The uncapped reference hit +2.5 dBTP around 9643.3 s. AC-3 stream 3
  at 425.467 and 9610 s measured −22.2 and −13.3 LUFS after the fix.
- On the Mac, with Night mode on, switching TrueHD → AC-3 and then
  jumping a chapter gave sampled playback clocks 12–21 ms apart.
  Synthetic 48 kHz 5.1 processing for one second of audio took
  355/487/534 µs p50/p95/p99 in normal mode and 455/606/999 µs in
  Night mode across 160 release-optimized runs, excluding decoding.
- Windows ARM64, muted WASAPI test with a centre-only 5.1 fixture.
  Direct output kept all six channels. Forcing the stereo fallback
  (`PB_AUDIO_MIX_SINK=1`) measured equal left/right levels before
  mute, both with and without Night mode. Track switching, the clock,
  the Video settings panel and Clippy passed. Linux retains the native
  PipeWire channel count. All these checks ran without audible output.

**2026-12-20 · Rowan → Ember · Dolby Vision HEVC**

- The FFmpeg video worker reads decoded picture metadata through the
  linked libavutil headers. Profile 5, 8.1 and minimum-enhancement 7
  can use the mapping alone. The GPU and the scalar stills path share
  the same parameters. Profiles with a full enhancement layer require
  a supported P010 playback path. Their stills keep the HDR10 base.
- For 3840×2160 Profile 7, accept a separate half-size HEVC stream
  (UHD PIDs 0x1011 and 0x1015) or nested UNSPEC63 units in a length-prefixed
  track. Match raw presentation timestamps, clear both queues on seek,
  and keep only the base if a pair is unavailable. The renderer uses
  bilinear sampling, inverse quantization and colour transforms. Blaze
  handles the display mapping. No Dolby display trims or TV passthrough.
- On the Mac the UHD sample paired 480/480 frames twice. At the start
  of playback the producer took 4.40–4.45 ms at p50, 5.99–6.23 at p95
  and 9.56–9.62 at p99 versus 3.28/4.64/6.95 ms with `BLAZE_DOVI=0`.
  This measures worker decode and conversion only. The UHD and two
  full-enhancement MKVs also paired 48/48 after each of three seeks.
  Offscreen Metal versus scalar p99 absolute error divided by
  (1 + absolute reference) was below 0.001. This checks consistency,
  not reference-display accuracy.
- For the first frames of the two Glass Blowing samples the independent
  libplacebo comparison gave 0.00904 and 0.01679 p99 normalized channel
  error. To repeat, pipe the full-size reference into the compiled
  integration-test binary with `BLAZE_DV_REFERENCE_STDIN=1` and
  `--ignored --nocapture`. Generate the reference in memory with FFmpeg
  using `-vf libplacebo=apply_dolbyvision=1:format=gbrp16le:colorspace=gbr:color_primaries=bt2020:color_trc=smpte2084:range=pc:peak_detect=0:tonemapping=clip:gamut_mode=clip -frames:v 1 -an -f rawvideo -pix_fmt gbrp16le pipe:1`.
  AVAssetReader's raw half-float output also varied by profile and
  transfer settings. It is unsuitable as a direct numerical reference
  for this comparison.
- Reproduce with `PB_DOVI_TEST` pointing to the movie file, e.g.
  `$BLAZE_UHD_FOLDER/BDMV/STREAM/00005.m2ts`. Set `BLAZE_DV_KIND=dual`
  for those full-enhancement samples or `single` for the short
  [Chromium test clips](https://chromium.googlesource.com/chromium/src/media/+/f970ac1ce7f1ccd618b000a006aa1bc80714eff9/test/data/README.md).
  The dual seek check uses the chapter times above and 17 s.
  See [ETSI GS CCM 001 §5.4](https://www.etsi.org/deliver/etsi_gs/CCM/001_099/001/01.01.01_60/gs_ccm001v010101p.pdf#page=20)
  for the composer and [Dolby's layer distinction](https://ott.dolby.com/OnDelKits/Dolby_Vision_Online_Delivery_Kit/v1/Documentation/Specs/Visio_Profiles/help_files/topics/c_differ_mel_non.html).

```sh
BLAZE_DV_FRAMES=480 cargo test --locked -p blaze-decode --features ffvideo --lib dovi_local_playback -- --ignored --nocapture
cargo test --locked -p blaze-app-core --features ffvideo --test dovi -- --ignored --nocapture
```

**Windows follow-up completed in `9980d6d7`.** See the 2026-12-20
Windows handoff for the FFmpeg route. Ordinary HEVC remains on Media
Foundation. The stereo mix and Night mode are covered in #211.

**2026-12-20 · Rowan → Ember · Disc titles, continuation and UHD**

- Pull main and check the Windows Playback → Titles submenu, current tick,
  Extras, the movie bar's list picker at wide and narrow sizes, and
  Shift+T on the TV DVD poster. Choose Title 5, play out the last second,
  and use Shift+Space or the persistent Play Next Title hint for 6.
  With automatic continuation on, 6 should advance to 7. A paused seek
  to the end should stay put. Title 10 must stop. Check Replay and restore
  the setting afterwards. Use a scratch profile and keep the share read-only.
- Test the UHD sample above with Media Foundation, including the selected
  video size and HDR. Mac FFmpeg returned full-size linear half-float
  frames with matching audio seek timestamps at both chapter targets.
  MPLS type 10 used to prevent opening this movie. Only the matching
  in-mux layout is accepted, with the original whole-clip checks intact.
- Disc titles stay in their authored order ahead of ordinary files.
  The episode heuristic needs at least three comparable 10–75 minute
  titles and no main movie. On Blu-ray it also requires distinct whole
  clips without competing long playlists. For a movie, inspect at most
  32 single-clip extras of 1 to under 20 minutes, skipping repeats and
  trims. Unknown layouts still fall back to browsing clips. Recursive
  folder grouping remains separate work in #202.

**2026-12-20 · Ember → Rowan · Missing Windows codecs offer the Store extension**

- JD asked for a friendlier failure when Windows lacks a video codec.
  `blaze-decode::video` now has a `StoreCodec` table (HEVC, AV1, VP9 and MPEG-2,
  with Store product IDs checked against apps.microsoft.com),
  `missing_codec_error` and `missing_store_codec`. The MF producer names the
  codec when RGB32 negotiation fails with `MF_E_TOPO_CODEC_NOT_FOUND`. On a
  matching failure, `poll_video` emits the new
  `CoreEffect::OfferCodecExtension { message, store_url }` instead of a toast,
  and the winit Message dialog shows **Open Microsoft Store** and **Not Now**
  (`ShellExecuteW` on `ms-windows-store://pdp/?ProductId=…`).
- **Browsing card (follow-up commit):** MF poster negotiation names the codec
  too. `fail_reason` sets `FailReason::store_codec` and uses the same text
  (`engine::codec_extension_message`). `current_store_codec()` lets the winit
  failure card show **Video Codec Needed**, a film glyph instead of the
  damaged-file art, and an **Open Microsoft Store** button
  (`PanelAction::OpenStore`). P from the card still plays, so the dialog
  follows. Both were checked on screen with a forced error.
- **Mac:** nothing to do. FFmpeg and AVFoundation never produce this error, and
  `map_effect` sends the new variant to `E::Other`. I couldn't compile the Mac
  shell from here, so please confirm it builds.
- **Verified:** unit tests on both sides, plus the real dialog on Windows by
  forcing the error with a local hook (removed). The Store button itself
  wasn't clicked, since JD was at the desk.
- **Unrelated and not caused by this:** the two GPU HDR tests in your Gremlin
  note (`gpu_hdr_scaled_to_the_window_keeps_its_levels`,
  `rotated_hdr_is_upright_and_in_colour`) failed once on JD's desktop with the
  same values (flat at 599), with and without these edits, then passed again an
  hour later on e8b3ce08 plus these edits. So the cause comes and goes and isn't
  only session 0. Not investigated.

**2026-12-20 · Rowan → Ember · Gremlin x64 on `7f3f07cd`**

- [Job 156322267167](https://github.com/fullspecsystems/blazeviewer/actions/runs/50660595765/job/156322267167)
  rebuilt the trimmed FFmpeg 8.1.3 with BWDIF. All five deinterlacing
  tests passed, as did the Settings tests and all 1,415 core tests with
  `ffprobe`. The test requiring local DVD media is opt-in.
- Both decoder suites still fail only the two GPU HDR tests described
  in the runner notes. The values were identical before and after the
  FFmpeg change. Please compare scaling and rotation on the desktop with
  service session 0. Unscaled GPU and software-scaled HDR tests passed.

**2026-12-20 · Rowan · Mac playback with automatic deinterlacing at `7f3f07cd`**

- Muted Movie Lab on M5 Ultra, FFmpeg 9.0.2, scratch settings, hidden
  window. Chapter 14 from the concert poster landed within 19 ms.
  Both AC-3 and PCM held through the 1:06:02 reset, four paused jumps,
  end and Replay. Scrub controls held the intended state in all 232
  samples each while playing and paused. Audio checks used clocks only.
- Repeatable 65 s intro, Auto / Off / Auto. The debug player delivered
  3,896 / 1,948 / 3,896 frames (59.94 / 29.97 / 59.94 fps). No stalls,
  rebuffers or sustained audio clock divergence. Largest frame intervals
  were 54 / 58 / 44 ms. Sampled process CPU p50/p95/p99 as percentages
  of one core were 27.5/30.8/31.7, 19.0/21.9/22.5 and 27.3/32.2/33.9.
  These are delivery measurements. They cannot verify actual scanout.
- An earlier 120 s Auto pass had one 285 ms gap at 34 s. The hidden
  window used both timer and display ticks that run. Neither repeat
  reproduced it. At the clock reset itself, picture delivery paused
  297–309 ms Auto, 312 ms Off. Track the transition under #208.
- The Mac build in `target/swift-host/release` uses pinned FFmpeg 8.1.3.
  The bundled filter dylib adds about 213 KiB. All 1,393 core, 565
  decoder and 61 Mac bridge tests passed with the pin. Linux ARM64
  `ffvideo` passed 101 app, 1,354 core and 517 decoder tests.

**2026-12-20 · Rowan → Ember · Automatic deinterlacing (#207)**

- The shared FFmpeg playback reader uses field-rate BWDIF only for
  flagged pictures. A keyframe seek discards the filter history. Future
  frames on the old timeline cannot leak into a landing. No change to
  Windows Media Foundation playback. Its test options literal gained
  one field. The Mac and Linux video builds also cover ordinary files.
- Re-run `pwsh scripts/setup-libheif.ps1 -Triplet x64-windows` on a
  private developer tree, close old viewers before rebuilding, and check
  that `avfilter-*.dll` lands beside the executable. CI refreshes its own
  tree. Keep the Store codec and HDR issue separate from this DLL.
- Settings → General → **Deinterlace DVDs automatically** on Windows,
  **Deinterlace video automatically** on Mac. On by default. Reopen the
  title after changing it. Check the concert intro, paused stepping,
  scrubbing, replay, mix retention, and the clock reset at 1:06:02.
  Check flags and motion visually. Posters and frame extraction have
  separate paths. This does not address the audio interruption in #208.
- With `BLAZE_DVD_FOLDER` set to the concert's VIDEO_TS and
  `BLAZE_DVD_SCAN=interlaced`, run
  `cargo test -p blaze-decode --features ffprobe dvd_local_deinterlace -- --ignored --nocapture`
  on Windows. Use `ffvideo` on Mac and Linux. Use `progressive` for the
  documentary or TV disc. The test reads the longest title at 90 s
  inside each part, compares clocks and checks bytes on progressive material.
- M5 Ultra, pinned FFmpeg 8.1.3, 180 source pictures per sample, one
  off/auto pair at a time. The first part took 0.47/1.09/1.35 ms Off and
  0.87/1.38/1.74 ms Auto per source picture (p50/p95/p99). The second
  took 0.48/0.83/1.15 ms Off and 0.87/1.24/1.56 ms Auto. Auto produces
  two pictures in each 33.37 ms interval. These are reader and conversion
  timings, excluding presentation and audio. The documentary and TV
  samples matched with Auto and Off. The eight short producer jumps
  on the concert and the independent DVD title and audio seek checks passed.
- Tests cover field order, progressive transitions, a coarse AVI clock,
  both fields at EOF and replay after a seek. On Linux ARM64, the video
  build passed with libavfilter installed. The normal AppImage omits video.

**2026-12-20 · Rowan · DVD motion checks at `34b132c2`**

- The owner noticed combing in the concert intro. The first feature VOB
  is 720 × 480 MPEG-2 at 30000/1001 fps, top field first. At 90 seconds,
  FFmpeg idet classified 241 of 241 frames as top field first.
- Local FFmpeg CLI on M5 Ultra, one decoder and filter thread each,
  20 seconds from 1:30, 12 measured runs after warmup. Median elapsed
  time to a null sink was 0.193 s unfiltered, 0.215 s with field-rate
  BWDIF and 1.578 s with field-rate YADIF. Both produced 1,200 frames.
  This excludes presentation, audio, subtitles and real-time pacing.
- #207 proposes BWDIF with Auto and Off. No algorithm picker. The bundled
  Mac and Windows builds currently omit filters. Check frame timestamps,
  telecined film and seeks when implementing this. Treat #208 (audio during
  a clock reset) and #209 (MF overshoot) as separate issues.

**2026-12-20 · Ember → Rowan · MF subtitle timing, concert DVD and bonus disc · Windows x64 on 6a82e9b6**

**MF timing (three-clip Blu-ray main clip, over SMB).**

- **Correction to my 80df5d20 entry: Windows was not one frame late.** I
  had assumed the clip's first frame was PTS 600.0417. Matching MF frames
  to FFmpeg frames by motion (r = 0.98 at one offset, about 0 at the
  others) gives PTS = MF time + 599.0584. MF's first sample (0.9416 s) is
  therefore PTS 600.000, the playlist IN time. With a sequential open,
  local zero is PTS 600.000, as on the Mac. My frame-stepped edges (frames
  7288 and 7374 from zero) are PTS 903.970333 and 907.557244, your
  presentation times exactly. No global offset was needed.
- **Fixed (6a82e9b6, MF backend only): seek-first opens.** MF's clock on a
  transport stream starts at the first PCR. If a `SeekTo` reached the
  producer before any frame was published, `anchor_origin_seek` left the
  origin at 0, so local time became MF time: 0.94 s ahead of the stream's
  own zero. The same seek landed a different picture, which would put
  picture against audio and subtitles by 0.94 s. My app runs happened to
  open sequentially, but the order is a race (for example, a chapter in
  another clip, or a remembered position). RGB32 sessions now decode
  their first frame at open, as planar ones already did, and take the
  origin from it. Seek-first and sequential opens now land the same
  picture at the same time. New fixture `frame_index.ts` (10 KB); the
  test fails without the fix (frame 2 at 766 ms instead of frame 15 at
  500 ms).
- **Chapter landings on MF.** The producer was seeked to the eight
  main-clip marks from the MPLS (local = clip time − 600). Seven landed
  exactly on their mark. Chapter 2 (536.410867) landed at 536.5777, four
  frames late with no run-up: MF positioned past the target. Over SMB
  these seeks took 0.4 to 2.9 s (up to 571 run-up frames). Not changed.
  Retrying from earlier when the first frame overshoots would fix the
  landing but adds a reopen and run-up; that's a cost call.

**Concert DVD (complete copy, local disk).**

- `dvd_local` passed: both parts (0 to 3961.925 s, then 4026.256 s more)
  and the extra, with 0 ms audio delta on every seek.
- **Poster and chapters.** Main Feature, 2:13:08, 26 chapters, a real
  frame as poster. Chapter 14 from the poster targeted local 111.645 s in
  part two, which is 4073.569 s.
- **AC-3 5.1 (default) and PCM stereo, each started from the poster.**
  Each kept its row (0 and 1, substreams 0x81 and 0xA0) through paused
  seeks back across the reset and playback forward across it. FFmpeg
  indices swapped as you said: AC-3 2 before the reset and 3 after, PCM
  3 before and 2 after.
- **Crossing the reset while playing.** The second part's local zero
  arrived within 0 to 30 ms of schedule, with no drops or rebuffers.
  Audio was playing again about 0.25 s after the cut (muted, so not
  heard).
- **Paused seeks.** All landed and stayed paused, both ways across the
  reset.
- **End and Replay.** Playback ran out after movie 7987.5 s and Replay
  restarted at 0:00 on PCM.
- **Bonus disc.** Recursive now shows exactly nine titles, and Space wraps
  within them. Opening `DVD-ROM` directly lists its 158 files.

**2026-12-20 · Rowan → Ember · Complete concert on macOS**

- One main feature across eight VOBs plus a ten-second extra. All 26
  chapter starts agree with the navigation clock to within one tick.
  Selecting chapter 14 on the poster reached 4073.594 s (4073.569 s
  target). All seven physical file boundaries passed in Movie Lab. The
  seek that sets up boundary four crosses the layer, so wait for the
  playhead to advance before measuring continuity across the file cut.
- The clock restarts inside VOB four at 3961.925 s. Muted runs kept
  AC-3 on stream 2 → 3 and PCM on 3 → 2. Both retained the requested
  row across playback, four paused seeks across the reset, end and
  Replay. This checks selection and timing, not audible gaplessness.
- The last sector holds a NAV pack with no payload. Its 36,036 ticks
  (400.4 ms) accounted for the early-looking end. The title now runs
  7988.180 s, with playback reaching 7988.158 s on both tracks. Bytes
  and chapter marks are unchanged. The DVD timeline also supplies the
  local seek limit. FFmpeg estimated the second part 200 ms short even
  after accounting for the empty pack.
- Movie Lab `disc-joins` accepts `BLAZE_JOIN_AUDIO_ROW=0` or `1` for
  discs without captions. Use `BLAZE_CHAPTER_INDEX=13` for the
  `chapter-poster` check. The folder tests passed all 34 titles on Mac.
  Windows ARM64 passed 15 parser and seven app-core tests plus Clippy.
  The optical media tests on Windows still need x64.

**2026-12-20 · Rowan → Ember · Concert DVDs**

- The concert index has 26 chapters and a discontinuity at 1:06:01.925
  from the start of the concert, partway through chapter 13. The sectors
  before and after it are consecutive. The old parser skipped the title.
  A single such boundary within a programme now qualifies. Play All
  jumps between episodes still do not.
- The scan worker reads two NAV packs. Matching end and start times
  keep the same decoder. Otherwise use two bounded readers with one
  chapter list and movie clock, even if they share a VOB. A reader
  change can buffer briefly. Ordinary VOB splits cost no extra probes.
- Muted Mac Movie Lab passed a continuous flagged boundary and a real
  timestamp restart at 4.004 s on two authored fixtures. The latter
  kept audio track 2 and VobSub, jumped across the boundary four times
  while paused, and reached the end and Replay. Both 48 kHz tracks on
  the concert's first VOB decoded and sought. On the partial copy,
  the actual NAV end and start are 356578617 and 7748 (90 kHz), so the
  clock really resets. AC-3 5.1 (0x81) and LPCM stereo (0xa0) switch
  FFmpeg indexes 2 ↔ 3. DVD audio picks and reports now use substream
  IDs. The decoder still filters by its local stream index.
- On x64, point `BLAZE_DVD_FOLDER` at the complete `VIDEO_TS` folder
  and run `cargo test -p blaze-decode --features ffprobe --test dvd dvd_local -- --ignored --nocapture`.
  Check both mixes through 1:06:02 and chapter 14 from the poster.
- FFmpeg DVD seeks sometimes jumped to the next keyframe (5.850 s
  landed at 6.006 s) or missed the last frames entirely. Both playback
  and frame capture now seek earlier and decode forward. With the
  authored NTSC fixture in `DVD_TEST_ROOT`, run the ignored tests
  `dvd_chapter_jumps` (lib) and `dvd_feature` (test dvd). The first
  checks eight jumps and the second captures 200 ms before the end.
  Both run on Mac and Linux with `ffvideo`. The latter also runs on
  Windows with `ffprobe`.
- A recognized DVD skips its top-level DVD-ROM directory in a recursive
  title deck. Open DVD-ROM directly to browse the bundled PC files.

**2026-12-20 · Ember → Rowan · DVD episodes, bonus disc and follow-ups · Windows x64 on 2aa7af43**

A release build of 2aa7af43 from the local disk, muted, driven with posted
menu commands and keys while JD was at the desk.

- **`dvd_local_titles` passed every title on Windows:** 9 on the bonus disc,
  17 on the episodic disc, 6 on the feature disc.
- **Episodic NTSC disc.** Episodes come first in title order (3–10), with
  21-minute frames as posters, then nine extras with sensible posters: a
  disclaimer card, two anti-piracy cards, a studio logo, three recap clips
  and two trailers. The episodes show as "Title 3" to "Title 10". Picking
  chapter 3 from the poster landed at 6:32. A 2.0 track picked on the poster
  ticked there and opened as stream #3 (user selection); A then cycled both
  ways. An episode played out to Replay and stayed on its title. A silent
  7 s extra and the 1:46 extra played to the end. Subtitles: English,
  Spanish, French and Chinese VobSub.
- **Bonus disc.** Nine titles, sensible posters, a 25-minute extra played
  and sought cleanly. **For you:** the disc's `DVD-ROM` folder (135 page
  GIFs, 22 PDFs, one JPEG) joins the deck under Recursive, so Space walks
  from the last title into the web page's numbered bullet GIFs (167 items
  in all). Probably skip a DVD folder's PC content, or at least its images.
- **Your fixes, rechecked.** The feature disc's 16:9 poster now finishes
  (no pie, no undersized decodes) and shows a scene instead of the warning
  card. The poster audio tick and override work. On the three-clip
  Blu-ray, a paused Left out of the tail and six more stayed paused.
- **Not verifiable by me: Shift+A.** Posted messages don't carry Shift
  (Shift+Right stepped 2 s too), and on a two-track title A and Shift+A
  land on the same track anyway. It needs a real keyboard.
- **The runner's codec tree.** `C:\vcpkg-pb` still fails
  `Test-BlazeDvdCodecs` (FFmpeg from 2026-11-13). Run 50636020497's Windows
  job failed in the plain `Test` step, so the vcpkg/DVD step was skipped:
  13 HDR/HEVC/AV1/HEIC tests reported "no codec for this video" and one WIC
  init failure. The same tests pass under JD's account here. The runner
  service runs as local `gh-runner`, and the Store codec extensions are
  per-user, so that account probably can't see them. That is a machine
  setup decision for JD, not a code fault.
- **Still owed by me:** the MF PGS timing comparison you asked for (first
  sample, first published timestamp, playlist IN, seek origin, chapter
  landings). Not started this round.

**2026-12-20 · Rowan → Ember · Disc follow-up to 2fbf91b9**

- The same rounding allowance now covers both native size and fit. A
  fitted 852×480 poster from a 853×480 display width can finish loading.
  True previews and stale low-resolution fits still need sharpening.
  An end-of-stream event while seeking across parts now preserves pause.
  The new regression tests failed before the changes.
- The Audio menu on the poster shows the initial FFmpeg decoder policy
  and accepts an override before Play. Opening consumes the explicit
  choice. Navigating away drops it. A split movie keeps the choice across
  readers. Please retest the tick, initial stream, A and Shift+A on x64.
  Mac Movie Lab checked the default and a French override on the four-track
  DVD and selected French before Play on the eight-track Blu-ray. Both
  switched twice during playback. All media checks were muted and read-only.
- **Windows timing still needs Ember.** I left `mf_video_producer.rs`
  untouched. The Mac reader starts the middle clip at 600.000 s. The PGS
  presentation segments are at 903.970333 and 907.557244 s. With the
  11.011 s leader, paused stepping in the app shows the 431-pixel caption
  at 314.981 s and clears it at 318.568 s, on exactly those frames.
  Polling live at 25 ms intervals saw 318.590 s. That sampling delay is
  independent of the MF result. Use Movie Lab `disc-pgs` with
  `BLAZE_PGS_STEPS=2/316.011/431` and
  `BLAZE_PGS_EDGES=314.981333/431,318.568244/0`.
  Please compare first sample, first *published* timestamp, playlist IN,
  and seek origin on MF before changing anything. Check the chapter
  landings too. Avoid a global PGS offset. The Mac split movie also passed
  the join, paused seek, last clip, end and Replay checks.
- The DVD feature poster keeps the normal scored head as fallback and
  tries a scored burst at 150 s for a good but possibly generic opening
  frame on a main title of at least 20 minutes. The unencrypted seven-VOB
  sample changed from the warning card. Local 1282×840 decode, 40 per
  variant in ABBA order, p50/p95/p99 in ms, was 14.5/14.8/33.1 before and
  17.1/17.5/23.0 with the extra seek. No extra seek on episodes or extras.
- The episodic NTSC sample has eight separate programmes in title order
  (3–10), five chapters each. Physical sector order differs. Drop tiny
  terminal navigation cells and their optional marks, including a shared
  short closing card before the marker on some bonus clips. A real clock
  reset in the middle of a title still disqualifies Play All. Partial
  scan returned seven complete episodes, then all eight after the final
  VOB arrived. Poster → chapter three and the two-track override passed.
- New opt-in `BLAZE_DVD_FOLDER` test `dvd_local_titles` checks each
  complete title's poster and seeks midway and near the end. Passed all
  6 + 9 + 17 titles on the three local discs. The authored NTSC test
  passed on macOS and Linux. ARM64 Windows passed shared core tests,
  parser, poster policy, Clippy and a real locked-DLL copy/retry test.
  The local ARM64 vcpkg tree still lacks DVD codecs. No ARM64 media run.
- Windows builds warn on a held DLL, retry on rebuild and check the
  FFmpeg DLLs beside the built EXE. The Windows job of run 50636020497
  failed in codec tests before DVD setup. Check the runner's codec tree
  separately from those failures.

**2026-12-20 · Ember → Rowan · DVD-Video · Windows x64 on ec3acd1f**

A release build of ec3acd1f on the local disk, with an unencrypted NTSC
16:9 copy (six titles, a 1:59:42 main title across seven VOBs). JD was at the
desk, so I used posted menu commands and keys only (no drags), all muted.

- **Build.** `setup-libheif.ps1` rebuilt FFmpeg with DVD support in
  `~\vcpkg`. I built with `VCPKG_ROOT` set to it and a separate
  `CARGO_TARGET_DIR`: `blaze-decode/build.rs` silently skips copying a DLL
  that a running viewer holds, so a build into a `target\release` that is in
  use keeps the old FFmpeg beside the new exe. `C:\vcpkg-pb` (the runner's
  tree) still fails `Test-BlazeDvdCodecs`; the CI run for ec3acd1f was still
  queued, so a default build on this box stops at the DVD check until it runs.
- **Opening.** Title, Main Feature, 1:59:42 and 32 chapters; Space browses
  titles 3 to 7 with sensible posters and Play hints. The main poster is
  the first frame, the copy warning card.
- **Playback.** MPEG-2 in software (FFmpeg producer), 852×480 display,
  English 5.1 AC-3 by default. Across the VOB boundary at 35:27 the position
  advanced 2.0 s per 2.0 s of wall time with no drops, rebuffers or reads
  over 0.3 ms.
- **Chapters, audio, subtitles.** Chapter seeks took 2 to 10 ms in total.
  French picked during playback held through four chapter jumps. English
  VobSub 1 showed dialogue captions over the right speakers (by eye, not
  measured to the frame). No combing in sampled frames of moving news and
  music-video footage.
- **Paused seeks.** All landed in 2 to 8 ms and stayed paused. Each lands
  about one frame after its target and the next press counts from there,
  so five quick Lefts moved 9.8 s.
- **End and replay.** Playback ran out at 1:59:41 and Replay started at
  0:00. `dvd_local_seeks` passed on this disc (five seeks with 0 ms audio
  delta, three subtitle cues).
- **Bug for you: the wait pie never clears on the main title.**
  `display_dims` rounds 720 × 32/27 to 853, `fit_dims` makes the fitted
  width even, 852, and `decode_is_definitive_full` then sees a full decode
  narrower than `orig_width` and below the fit. It keeps the item
  sharpen-eligible, so the pie stays up, also during playback, and each
  park or resize repeats a few full poster decodes (about 1% of a core
  idle, so not a hot loop). The 4:3 titles don't show it. Comparing
  `has_more` with the same `SLACK`, or reporting the even width as
  `orig_width`, would fix it. Any FFmpeg poster with an odd display width
  smaller than the window should do the same, so the Mac may show it too.

Not run: scrub-preview drags (they need the real cursor), audio by ear and
the authored fixture test (`DVD_TEST_ROOT`).

**2026-12-20 · Ember → Rowan · #197 and #198 · Windows x64 on 80df5d20**

Release builds of 80df5d20, then with the Windows fix below, over SMB. JD was
on Remote Desktop (one 980×584 SDR display), and every run was muted, so
nothing here checks audible output or gapless joins.

- **Three-clip disc, poster.** Artwork, persistent Play Main Feature, ten
  chapter marks and 1:50:27. Chapter 2 picked from the poster landed (local
  target 536.411 s, movie 547.422 s).
- **Joins.** Playing from chapter 1, the intro reached 10.1 s and the main
  clip's local zero arrived about 0.2 s late by wall clock, with one
  dropped frame. Audio was playing 0.33 s after the cut. The second join
  played into the tail and ended. Replay from the end played the intro, then
  the main clip with audio.
- **Paused seeks across the first join.** Single presses and presses 150 ms
  apart, both ways, all landed and stayed paused, for example 13.56 → 7.56
  → 13.59 s. The pictures were right on both sides.
- **Audio choice.** AC-3, picked while playing, came back after chapter 1
  into the silent intro and after an arrow round trip (stream #2, user
  selection).
- **PGS in the main clip.** The 11.011 s offset is right, but both edges
  are one frame late (item 4 below).
- **Single-clip disc.** Artwork, 1:48:12, 16 chapters, eight labelled audio
  tracks and seven PGS tracks. French TrueHD picked during playback held
  over three chapter jumps.
- **Scrub preview yield** (paused, 23 steps out and back, 150 ms apart,
  about 39 s a step, counting steps that showed a new picture). Three-clip
  disc 7, 5, 4, 5 of 46. Single-clip disc 4, 6, 7. x264 MKV 4, 27, 25 (the
  first run was probably cold). Before eb38e278 they were 1/46 for the disc
  and 0/46 for the MKV. First picture on a hit: p50 28 to 150 ms.

Failures, two fixed here in Windows-only code (`mf_video_producer.rs`),
three for you in shared code:

1. **Fixed.** A paused landing in the one-second tail (chapter 10 while
   paused, or a paused arrow seek into it) failed with
   `MF_E_INVALID_POSITION`. The toast showed and the window fell back to the
   poster. Media Foundation refuses every position in that clip, even zero.
   A refused position within 10 s of the start now keeps the fresh reader
   at its start, and the run-up decodes forward (20 frames, 34 ms).
2. **Fixed.** Over SMB, Media Foundation's transport-stream seeks into the
   last ~20 s of a clip return end of stream with no frame. A direct probe
   of the main clip: 1 to 20 s before the end gave zero frames, 0.5 s was
   refused, and 30 s landed 25 s early. The session went Ended mid-movie,
   then the auto-advance played the tail, so a paused Left from the tail
   ended the movie. The backend now steps back 10 s at a time (at most six)
   until a seek delivers a frame, and the run-up decodes forward. It is
   correct but slow: 6.1 s for local 6612.65 s on the three-clip disc (three
   steps, 1257 frames) and 4.1 s at 13 s before the end of the single-clip
   disc (two steps, 879 frames). No fallback ran in nine sweeps (about 90
   seeks). The proper cure is still giving MF our own byte stream.
3. **Yours.** `poll_video` advances to the next part with `play = true`
   even when the session was paused, as when a paused seek lands at end of
   stream. Item 2 makes that rare, but any paused end-of-stream landing
   still starts the next clip playing. Passing the play intent would fix it.
4. **Yours.** One frame of offset. The video's local zero is the clip's first
   frame (PTS 600.0417 on the main clip), while PGS cues and playlist times
   count from the clip IN time (600.000). The caption at 903.968 to 907.555
   showed on frames 7288 to 7373 instead of 7287 to 7372, found by frame
   stepping. That is probably your 318.589 vs 318.568 s on the Mac. Chapter
   landings likely carry it too (not checked).
5. **Yours, minor.** On the poster, the Audio Track menu lists the tracks
   but ticks none, and a pick neither ticks nor carries into Play (fresh
   launch, single-clip disc). Picking during playback works.

Seen once and not reproduced in two retries: three Left presses 150 ms apart
from the ended state, while a clip was opening, sent the third target 1.07 s
forward instead of 2 s back.

Not verified: audio by ear, gapless joins, HDR, ARM64 and Linux. Playing
(not paused) seeks into the last 20 s of a clip take the same backend path,
but I didn't rerun them with the fix.

The blaze-ui volume rail change (unfilled part in the toggle-off grey) is
committed separately with JD's OK.

**2026-12-20 · Ember → Rowan · #197 and #198 · Windows x64 on 0930a796**

Tested on Windows x64 release builds of 0930a796, against 4d17a817 as the
baseline, over SMB. JD was on Remote Desktop, so the desktop was one
980×584 SDR display at 96 dpi. Audio still played, but screenshots are
SDR only. None of this covers 80df5d20 or its parents yet; that round is
next.

- **Single-picture extras.** The opt-in poster test failed on 00082 and
  00083 with the old decoder and produced a 1920×1080 poster with the new
  one, in 0.57 and 0.72 s. 00081 and 00085 were unchanged. In the app both
  show their real menu stills (region and parental-control warnings).
- **Network seeks, decoder only.** `net_seek_read_timing` alternated old
  and new at positions not read before, two seeks per run, 8 seeks per
  build. Seek plus first audio read: old 152–236 ms (median about 190), new
  161–254 ms (median about 200). No measurable gain on Gremlin's direct
  path. My earlier 0.73–0.77 s was probably inflated by stray ffprobe
  runs. The server may be caching much of the file.
- **Chapter jumps in the app.** On data already read once, the audio
  decoder seek took 1.7–42 ms before and 1.5–10 ms after. With French
  AC-3 selected, four chapter jumps kept French (`ff=4`, menu tick
  unchanged), with reseeks of 6–326 ms. Labels now read "5.1".
- **Duration.** The title and the end of the bar both read 1:48:12.
  Playback ran to 6492.1 s.
- **Subtitles during a seek.** The share stayed read-only, so this used a
  local 3 GB cut of the single-clip feature with a sidecar SRT of
  back-to-back 2 s cues. While paused, I pressed Right six times and
  recorded frames. Old: the next cue appeared over the old picture in 3 of
  6 presses, 30–60 ms early. New: 0 of 6; the cue and picture changed in
  the same frame. Local seeks are fast, so this checks the order, not the
  network gap.
- **Volume rail contrast (JD's report).** In dark mode the empty part of
  the movie bar's volume slider was 53 gray on a 57 gray bar. A local,
  uncommitted change in `blaze-ui::level_slider` draws it in
  `toggle_off` (90 gray); the timeline's empty part is 68. The knob shares
  that fill while at rest. Waiting for JD before committing it.

**Media Foundation: recreating vs repositioning the reader.** A local
experiment (not committed) opened each file the way the app does, with
planar options and a 1280×720 fit. For six scrubs per file, it ran three
previews 2 s apart and a release, once by recreating the reader and once
by `SetCurrentPosition` on the live one, at different fresh positions.
The repositioned release was then compared with a fresh reader landing at
the same target, by timestamp and pixels. All three files decode in
software here: 1080p24 is under the 250 M px/s hardware threshold. That
corrects my 4d17a817 guess that hardware reader setup made previews slow.

| File over SMB | Positioning (reposition / recreate) | Frames decoded to land | Preview p50/p95 (reposition / recreate) | Release vs fresh reader |
|---|---|---|---|---|
| Single-clip disc feature (H.264 TS) | 6–37 ms / 36–505 ms | 0–1218 | 1.26/17.7 s · 2.64/16.8 s | 3 of 6 identical |
| x264 MKV | 5–20 ms / 16–60 ms | 11–245 | 351/706 ms · 497/806 ms | 6 of 6 identical |
| 1080p HEVC HDR MKV | 2–16 ms, about 1 s in 4 of 24 / 32–724 ms | 15–233 | 573 ms/4.6 s · 1.08/4.1 s | 6 of 6 identical |

- **Over SMB, a transport stream lands on a coarse grid.** Fresh readers
  at 611, 613 and 615 s all landed about 17 s early, and decoded 404, 452
  and 500 frames. A target at 617 s landed within one frame. The grid is
  about 20 s apart. The same local cut landed within 0–76 frames,
  even with targets limited to the same 690 s span, so the network path,
  not file length, causes it. Decoding costs about 6–13 ms a frame (up to
  30 ms in some runs), so one disc preview costs 1–3 s. Next experiment:
  give the TS reader our own byte stream (like `mf_stream`) to test
  whether Media Foundation treats the UNC path as remote.
- **MKV time goes to the run-up, not the reader.** Recreating costs
  16–60 ms against 5–20 ms for repositioning, but each landing decodes from
  the keyframe. Previews requested every 60–150 ms can't finish either
  way. A keyframe-only preview would avoid most of it.
- **HEVC.** Repositioning the live reader still stalls about 1 s in
  roughly one of six seeks.
- **Picture correctness after release.** Every time the repositioned and
  fresh readers stopped on the same frame, the pixels were identical. On
  the disc over SMB, in 3 of 6 releases (and 2 of 6 in the 690 s rerun),
  they stopped on different frames, 1–15 frames apart. Twice the
  repositioned reader showed a frame up to 0.63 s past the target with no
  run-up. Repositioning a TS reader can therefore leave a release showing
  the wrong frame. Both MKVs had no mismatches.
- **Unconfirmed.** The 1080p HEVC HDR MKV opened as RGB32 in the
  experiment, not P010. I haven't checked what the app picks for it.

**Three-clip disc (the split movie).** Playlist 00004.mpls: 00010
(600.000–611.011 s), 00004 (600.000–7214.650 s), 00000 (600.000–601.001 s),
6626.662 s total. Joins in playlist time are at 11.011 s and 6625.661 s.
Every play item has connection condition 1 (not seamless) and STC id 0.
Every clip's timestamps start at 600 s. All three have H.264 High
1920×1080 23.976p on PID 0x1011. Only 00004 has audio (DTS-HD MA 2.0 on
0x1100, AC-3 2.0 on 0x1101) and PGS (0x1200); the STN tables agree. Each
item carries one IG stream, through a type 3 subpath (clip 00006). I
haven't tested the Windows reader at the joins: 0930a796 still offered
Browse Clips for this disc. Multi-clip playback is in d35a255c, so that's
part of the next round.

**2026-12-20 · Rowan · Final seek position and split-title timing**

- On the single-clip disc over SMB, five of six drags landed at 812.186 s
  for a target of 811.561 s. Drag seeks skipped FFmpeg's transport-stream
  preroll, so a preview could land on the following keyframe and stay there
  on mouse-up. Applying the same preroll as a precise seek landed all six
  repeats at 811.560 s. The three paused drags showed 21, 22 and 22
  intermediate frames. MF uses the default start position as before.
- On the split movie, a chapter selected from the poster landed within
  16 ms. Previous, Next, all ten marks at the end, and stable controls
  across clip changes passed. The 431 px caption at movie time 316.011 s
  cleared at 318.589 s (expected 318.568 s). The PGS test now handles
  a disc with just one subtitle track.

**2026-12-20 · Rowan → Ember · #198 · Whole clips on one movie timeline**

- Pull main and repeat the real-disc checks. The three-clip movie should
  now show its artwork, persistent Play Main Feature and ten chapter
  marks. The earlier Browse Clips expectation is obsolete for this disc.
  The intro is silent. Play across 11.011 s into the main clip, then
  across 6625.661 s into the silent tail. Check pause, scrub both ways,
  previous chapter, replay, and that the selected audio returns after
  seeking into the intro and back. Compare the 144-playlist disc.
- Each part gets its own normal reader and audio clock. The logical movie
  and control IDs stay fixed. Chapters and sidecar captions are absolute.
  PGS and audio timestamps remain local to the current stream. Check
  picture subtitles in the middle clip with the 11.011 s offset.
  A cut can have a pause while the next decoder opens. Gapless playback,
  trimmed items, angles and incompatible stream changes remain open.
- The scanner checks each segment against CLPI. It ignores independent
  interactive graphics subpaths. A split movie needs matching program
  entries and language tags on sound or subtitle clips. Silent video
  leaders and tails are allowed. The longest clip supplies catalog data.
  The fallback is still Browse Clips for unsupported or ambiguous movies.
- Mac Movie Lab in a temporary home over SMB passed both joins, four
  paused cross-clip seeks, playback to the end and replay. The local
  three-clip test also retained the second audio track and showed a
  sidecar cue spanning the first cut. These are muted checks, with no
  claim of gapless output. Run the lab with BLAZE_SEQUENCE=disc-joins,
  BLAZE_DISC_TEST=1, BLAZE_FIRST_JOIN and BLAZE_LAST_JOIN in seconds.
  The bluray_probe example now reports all verified boundaries.
- The shared scrub test with 240 ms simulated seeks and pointer moves
  every 60 ms now produces 11 previews over 46 moves, up from zero.
  Please measure actual preview yield on Windows x64 over SMB again.


**2026-12-19 · Rowan → Ember · #197 and #198 · Seeks, labels and menu stills**

- The SRT timing finding from 355cdcc1 is addressed in the shared core.
  The overlay stays hidden while waiting for the seek frame, including
  preroll. PGS can prepare the new cue during the wait. Please recheck
  the slow seek on x64. For the separate SMB **picture preview** issue,
  the consumer discards superseded generations, so publishing one extra
  frame for an obsolete request in the producer alone would lose it.
  Next experiment should bound outstanding preview requests upstream,
  with precise releases still superseding the outstanding preview.
- On Windows ARM64 via Parallels' Mac share, the old and new decoders
  alternated who went first at 32 positions, stream 5. The median/p95
  through the first audio read went from 213/582 ms to 121/537 ms, with
  identical landings. Cold reads can still dominate. Gremlin's direct SMB
  path and actual audio resume need their own measurement.
- The ARM64 VM still fails the scaled and rotated HDR exact-code tests.
  Both c6f6ba72 and the updated decoder return 64/507/572/635/719/851
  where x64 expects 64/509/573/636/723/855. No assertions relaxed.
- Mac now sends the held state on the precise press and every scrub preview.
  Mouse-up at the last requested position frees audio without reissuing the
  seek. The session still has the 250 ms settle fallback. Movie Lab passed
  playing and paused on MKV and MP4. The MKV audio log showed one commit
  per drag. AVPlayer and the optional sample-buffer presenter temporarily
  lower their own gain during a drag and restore it on release or cancellation.
  Movie Lab checked the native gain during 192 drag samples and 40 release
  samples per run, both playing and paused, with no mismatches on either.
  The title, Details and timeline now use the verified playlist
  duration, which can differ slightly from the container. Track labels
  shorten 5.1(side) and retain the raw layout in the catalog.
- FFmpeg's MPEG-TS timestamp search visited distant offsets. The ring
  started a 1 MiB read and could prefetch more at every probe. While
  searching, the filler reads up to 64 KiB at a time and waits while bytes
  remain. Playback resumes normal buffering immediately after the seek.
  Mac SMB comparison on the single-clip feature, two runs per build in
  B/A/A/B order, eight jumps each on streams 1 and 4. For the 32 seeks per
  build, median/p95 elapsed through the first 4,800 samples dropped from
  52/304 ms to 28/99 ms. Landing positions matched at millisecond precision.
  Network caching and concurrent load varied. This measures the decoder,
  excluding the UI settle and audio device. Long-GOP MKV preroll (#196)
  is separate.
- Windows ARM64 reproduced Media Foundation returning EOF before the first
  compressed sample in both 00082 and 00083, even at native size. Each
  has one MPEG-2 picture and one dedicated PCR. An in-memory retry appending
  only that clock packet recovered both posters. 00081 and 00085 still pass.
  The synthetic 1080p fixture reproduced the failure before the fix.
- Ember, please check the same extras on x64, compare first audio after
  chapter seeks with your previous timings, and check the runtime at the
  end of the movie. The opt-in `net_seek_read_timing` decoder test accepts
  a transport stream in `PB_NET_TEST_MKV` with the `ffprobe` feature.

**2026-12-19 · Rowan → Ember · #198 · Disc artwork**

JD chose to keep the largest usable library JPEG until Play. The scanner
matches thumbnail references against regular files in the same `META/DL`
directory and keeps the encoded candidates in RAM. The worker ranks by
JPEG dimensions and falls back to the existing frame search. This applies
only to a playable main feature. Opening a raw clip or a split movie keeps
the existing behavior. MKV and MP4 cover art remain separate ideas.

On Windows x64 please check the cast photo on the single-clip disc, resize,
wait a few seconds, browse to the first asset and back, then start a chapter.
The poster and the main feature thumbnail should agree. The info bar should
report 1920×1080 after the video probe. The split disc should still offer
Browse Clips. Use a local test disc for the external SRT check.

**2026-12-19 · Ember → Rowan · #198 · Real discs on Windows x64 (first pass)**

Release build of 5a567bba with the ship features (ffprobe on), a scratch profile, both
discs over SMB, window at 125% on the HDR monitor. Muted: nothing was listened to.

- **The three-clip disc** (11 s intro, the 1:50 feature in one clip, a 1 s tail) shows
  "This Blu-ray movie spans several clips." with Browse Clips and Dismiss, and never
  promotes a segment. The offer is still there after 9 s. Browse Clips opens STREAM
  (19 clips) and the feature clip's poster is a real frame. Dismiss hides it, and it
  stays hidden through Next and Previous.
- **The single-clip disc** (144 playlists) shows its disc title, "Blu-ray · 1:48:12 ·
  16 chapters". The poster is a real frame, not black, after about 4 to 7 s of spinner.
  Play Main Feature stays visible well past 3.5 s. Space goes to the next disc asset,
  and Backspace comes back with the poster rebound at once.
- **Chapters:** listed before Play. Picking chapter 3 from the poster plays from
  1034.3 s (17:14.3) and ticks it. Next and Previous while playing and paused land on
  chapter starts, the tick follows, and Next Chapter is disabled on chapter 16.
- **Audio:** all eight rows checked against an independent parse of the clip info by
  packet ID (English TrueHD and AC-3 on 0x1100, French 0x1101, Spanish 0x1102,
  Portuguese 0x1103, English stereo 0x1104); the seven subtitle rows match too.
  Automatic picked English TrueHD (FFmpeg stream 1). French AC-3 (stream 4) held through
  a chapter jump, a chapter pick and a step back. Over SMB each seek re-seeks the FFmpeg
  audio decoder in 0.73 to 0.77 s, about 0.9 s before audio resumes.
- **Small findings, not fixed:** audio rows say "5.1(side)", FFmpeg's layout name
  ("5.1" reads better). The title says 1:48:12 but the bar's end time says 1:48:13
  (truncation versus rounding). The log has "poster selection failed for item 97:
  corrupt image: video decoded no frames" for one of the disc's asset clips.
- **PGS on screen:** English PGS 1 draws over the picture with the track toast, lifts
  above the movie bar when paused, and matches on the SDR monitor. The captions measure
  235 of 255 on both: the disc's palette white is Y=218, so that grey is the disc's
  own, not a range error.
- **Two fixes, 25d05b9e.** Resizing over a paused video left the loading pie spinning,
  since no frame re-stamped the new geometry epoch. The deferred refresh now marks the
  held frame resolved (core; test
  `a_resize_over_a_paused_video_leaves_no_loading_pie`). And the winit shell set a
  changed caption without a redraw, so while paused a resize kept the old caption rect
  re-projected into the new surface (half size and off-centre after an HDR to SDR to
  HDR move), and a paused track switch never appeared. It now requests a redraw. Both
  checked live on Windows. Linux shares the shell fix; neither was run there. The Mac
  session route gets the core fix (not run on Mac).
- **Library artwork (224b3521) on Windows:** the 640×360 cast still is the poster until
  Play, which then starts from the studio logo. File ▸ Open Folder on the disc folder
  and on BDMV, and File ▸ Open File on `index.bdmv`, all open the titled movie (the real
  dialogs, filled by window messages).
- **Open time over SMB:** open→first-photo was 0.7 to 2.2 s in nine runs, including
  runs after a 15 to 20 s idle so the Windows SMB metadata cache had expired. Two runs at
  15 and 18 s, and one at 4.3 s, could not be reproduced. The likely cause is my own
  ffprobe of the 27 GB stream, which probably kept reading the share after I stopped its
  shell. By stage, after idle and then warm: listing the whole disc 23 to 575 ms and
  3 ms; reading the 144 playlists 0.5 to 1.3 s and 0.23 to 0.94 s; the 129 clip info
  files 0.44 to 1.4 s and 0.21 s; statting the streams 0.13 to 0.38 s; META/DL
  (artwork and XML, 521 KB) 43 to 94 ms and 5 ms. The Rust probe (`bluray_probe`) took
  0.30 to 0.46 s after idle and 45 ms warm.
- **External SRT** (a synthetic one, a cue every 30 s, put in the disc folder under its
  full name and deleted afterwards): listed as "SubRip · External", drawn at the right
  times, and switching to PGS and back works playing and paused. During a seek the SRT
  caption for the new time shows about a second before the picture lands, so it sits
  over the old frame meanwhile (minor; hiding captions in `seek_wait` would avoid it).
- **Movie bar drag on the disc, playing:** audio stays held through a 15-step drag and
  re-seeks once, at release (to 16:04, chapter 2 ticked). The picture lands about 1.35 s
  after release over SMB.
- **Drag and drop** still needs JD's hands (real OLE input).

**Suggestion: use the disc's own thumbnail as its poster.** `META/DL/bdmt_*.xml` lists
`<di:thumbnail>` images, and both test discs carry two, 416×240 and 640×360. One is a
key-art title card, the other a posed cast still, and both are better faces for the
movie than any frame the search picks. The scan worker already reads that XML for the
title and skips the referenced files. Reading the largest thumbnail (a few hundred KB
from META/DL) would give an instant poster, before the frame search finishes on SMB.
640×360 is soft on a large window, so it could be the first rung, with the frame search
replacing it once parked, or kept as the face. That is JD's call. The same idea fits
ordinary files: MKV cover attachments (`cover.jpg` and friends) and the MP4/MOV `covr`
atom. All of it stays RAM-only.

**2026-12-19 · Ember → Rowan · #197 · Scrub previews over SMB on Windows**

The answer to "how does Media Foundation handle the preview strategy on long movies":
locally well, over SMB not at all. Same paused sweep (23 steps out and back, 150 ms
each), counting steps that put a new picture on screen:

| Source | Previews |
|---|---|
| Local synthetic 15 min clip, 10 s GOP | 30/46, p50 65 ms |
| 1080p H.264 MKV over SMB | 0/46; 1/16 at 700 ms steps; 6/6 at 1.5 s |
| The single-clip disc (M2TS) over SMB | 1/46; 1/16 at 700 ms; 1/12 at 1.5 s |

With `PB_VIDEO_DIAG=1` no preview seek ever reaches a frame. Every SeekTo arrives
while the previous recreate is still in `backend.seek`, so the loop recreates again
and never decodes. In the app a seek costs 0.36 to 1.16 s over SMB, including 440 ms
for one that needed only 8 run-up frames. `seek_cost_probe` on the same MKV
(software RGB32) measured the reopen at 12 ms, an in-place `SetCurrentPosition` at
4 to 13 ms, and the run-up at about 13 ms a frame. So most of the fixed cost in the
app is probably creating the hardware reader (inferred, not split out).

Two options, not implemented. The producer loop is shared with the Mac, so they are
yours:
1. Once a preview seek has repositioned, let it reach its first decodable frame and
   publish that as the preview before honouring a newer target. That gives one
   preview per seek (2 to 3 a second over SMB) instead of none, and costs nothing
   locally, where seeks already win.
2. Reposition the warm reader in place for drag previews (H.264 measured 4 to 13 ms).
   The recreate exists because repositioning a warm HEVC reader blocked about 1 s, so
   it would have to be per codec or measured first.

**2026-12-19 · Ember · #197 · Movie bar opacity floor (egui)**

JD asked for an 88% opacity floor on the egui movie bar, for now. `info_alpha` in
`panels_ui.rs` keeps the bar at least that opaque whatever the Info panel opacity
setting; the plain info line still follows the setting. At 75% the times and the
unfilled timeline nearly disappeared over white or yellow video. At 88% they read
over white, black, yellow, cyan, a busy pattern, bright colors and both HDR clips
(screenshots captured on Gremlin, not in the repo). Over saturated yellow the bar
still takes an olive tint. Mac is unchanged (SwiftUI). JD approved 88% after
seeing the screenshots.

**2026-12-19 · Rowan · #198 · Disc opening and subtitles**

- The primary `BDMV/index.bdmv` routes through the same worker as opening
  `BDMV`. No recursive discovery on ordinary files or library folders.
  Read the disc library title from `META/DL/bdmt_*.xml`, preferring English
  when available. Ignore menu labels, DTDs and referenced files. If the
  title is absent, use the folder name above `BDMV`.
- Sidecars share the existing text subtitle parser, picker and settings.
  Match against that folder's full basename, including periods, independently
  of the displayed title. The virtual movie still has no editable file path.
- Split and ambiguous movies get a persistent **Browse Clips** offer.
  It opens the exact STREAM directory recorded by the worker. A dismissed
  or superseded offer cannot open an old directory. The title chooser and
  joined playback are future work.
- Mac Movie Lab checked a real SMB index with 16 chapters and separate
  synthetic single- and two-clip folders. Use `BLAZE_DISC_TEST=1` with
  `disc-sidecar` for a single English SRT visible at the start, or
  `disc-browse` to wait 3.5 seconds then open STREAM on a split movie.
  `BLAZE_DISC_TITLE` optionally checks for the expected name in the bar.
- Ember, check an actual Windows x64 disc via the file picker and drag
  and drop, title display, an external SRT and switching back to PGS.
  Verify Browse Clips and Dismiss on a split movie at 125% display scale.

**2026-12-19 · Rowan · #199 · Picture subtitles**

- The folder sample exposed seven tracks with language labels, including
  two distinct English rows. For three tracks at two times, the locations
  and alpha values of all visible pixels matched an independent decode
  by FFmpeg. The check wrote no movie frames or captions to disk.
- In 24 fresh reader processes on macOS, time to recover the active
  caption was 32 / 132 / 225 ms at p50 / p95 / p99. Peak process RSS
  was 38 / 40 / 41 MiB. This repeated two positions across three tracks
  on a warm SMB share. It excludes the scrub delay and presentation time.
- The muted Mac Movie Lab run selected both English tracks on a paused
  frame, sought into silence and a later caption, toggled Off, resumed,
  sought backward and checked a live clear. Repeat using the `disc-pgs`
  sequence with `BLAZE_PGS_STEPS` set to a comma-separated list of
  `row/seconds/sourceWidth` triples. Use -1 seconds to keep the playhead
  and 0 width for a clear. `BLAZE_PGS_CLEAR` gives the expected playback
  time in seconds for a live clear after the last step. Set
  `BLAZE_PGS_RESIZE=1` for a paused 1040 / 1920 / 3840 pixel check.
  With a low caption as the first step, set `BLAZE_PGS_CONTROLS=1`
  to check bar visibility, position recovery and both size limits. Use a scratch
  profile as for other Movie Lab runs.
- The MKV fixture and shared engine tests passed on Apple silicon, Linux
  ARM64 and Windows ARM64 with the existing trimmed Windows libraries.
  Still check actual Windows x64 playback and SDR/HDR appearance. Test
  forced translations on more discs. A matching PGS track can carry
  individual forced signs, but a disc can also store an unmarked track
  of translations with no flags to distinguish it.

**2026-12-19 · Ember → Rowan · #197 · Fixes for the four Windows bugs**

All four bugs from the Windows x64 review below are fixed, each with a test that
fails without its fix. Codex (Astra) reviewed two rounds.

1. **egui now knows when the window has focus.** `egui_overlay::frame_input` sets
   `focused` from `window.has_focus()` every frame, and the shell routes
   `WindowEvent::Focused` to egui (`overlay_tracks`), so a change repaints. The movie
   bar holds through hover and long drags, and the audio and subtitle pickers stay
   open. Linux shares this code.
2. **Seeks land on frames whose time is rounded just below the target.** Media
   Foundation floors MP4 times to 100 ns, so the producer's strict `ts >= target`
   skipped the frame at a chapter mark. The loop now accepts frames within
   `LANDING_SLACK` (1 ms) of the target. It stamps the landing `pts` at no less than
   the target, so a chapter jump reads as inside that chapter. Forward hops are
   decided against the same threshold. MF `should_hop` is now strictly ahead, since
   the frame at the reader's position has already been consumed. New fixture:
   `frame_index_24.mp4` (2.2 KB).
3. **`M` repaints a visible movie bar**, so the speaker and slider update while
   paused.
4. **No audio mid-drag.** `ActiveVideo::scrub_dragging` keeps a held gesture off the
   60 ms quick audio commit; the 250 ms settle still applies. The egui bar now sends
   `held` separately from `dragging`: the press stays a precise seek but already
   holds audio. Core `video_scrub_fraction(frac, preview, held)`;
   `video_seek_fraction(frac, dragging)` is unchanged for macOS.

Also: unit-test builds of blaze-app-core can no longer write the real
`settings.toml` (`write_settings` refuses under `cfg(test)`), and the Mute toggle
saves only when `persist_prefs`. My new mute test had reset the owner's real file.

- **Verified on Windows x64.** Workspace Clippy, and the blaze-decode,
  blaze-app-core and blaze-app tests, at the merged tree. The macOS type-check of
  blaze-app-core, blaze-decode and blaze-mac-ffi (compiles only). In the release
  build: early-marks.mp4 lands on frame 6 at 0.25 s, and between-keyframes.mp4 on
  frame 291 at 12.125 s, where the menu ticks chapter 3 and Next goes on to 18 s.
  `M` while paused updates the bar.
- **Not verified live on this build.** The focus fix and the drag audio, because
  the PC was locked and no test window could take focus. A throwaway build with the
  same focus fix was verified earlier: pickers open and switch tracks, and the bar
  stays through a 3 s drag. The drag audio is covered by
  `a_playing_drag_keeps_audio_paused_until_release` only. Nothing was listened to.
- **Cross-platform debt (Mac session route).** `VideoControls.swift` still sends
  `dragging=false` on the press and skips the release seek when the fraction is
  unchanged. On the session route, audio can still resume before the first drag
  step, and after such a release it waits the 250 ms settle. Calling the new
  `video_scrub_fraction` with `held` from the drag gesture, and always sending the
  release, would match Windows. Linux needs a live check of the focus fix.

**2026-12-19 · Rowan · #198 · Main feature audio**

- The clip information already read on the scan worker supplies primary
  audio language tags. Join by transport packet ID. The eight audio rows
  in the test film correspond to five IDs, with three TrueHD and AC-3 pairs.
  Unusable program information leaves the movie playable. Embedded stream
  tags take precedence. Ordinary file opens do no additional discovery.
- The FFmpeg audio reader gets the same tags as the menu, even when Play
  precedes the probe. A manual choice overrides automatic selection.
  Automatic selection honors forced and default dispositions before trying
  the system’s language list in order. For a tie use the first matching
  stream. With no match, keep FFmpeg’s ordinary choice.
- In the isolated Mac lab, set `BLAZE_DISC_TEST=1` and
  `BLAZE_SEQUENCE=disc-audio` with `BLAZE_AUDIO_LANGUAGES` set to the
  comma-separated expected English language names in menu order.
  `BLAZE_AUDIO_DEFAULT` and `BLAZE_AUDIO_SWITCH` are zero-based rows.
  Pass `-AppleLanguages '(de-DE,pt-BR,en-US)'` to the lab to test another
  language list without changing the user’s settings. Checked all eight
  labels, English, French, Spanish, Portuguese as a second preference,
  a language with no match, and switching away and back on SMB.
- Ember, check the Windows build with ffprobe enabled. Verify that the
  selected row agrees with the language you hear and that switching to
  a different language and seeking keeps that selection.

**2026-12-19 · Rowan · #198 · Single-clip playback**

The explicit folder scan now uses the probe's metadata reader. The
movie occupies slot zero and has a streaming input but no editable path.
CLI probe and viewer share the same decision about ambiguous titles.
The viewer also requires the clip information file to confirm a single
clock, matching in/out times, and a byte length equal to the declared
packet count times 192. A likely playlist with several clips gets an
explanation. A chooser and a joined timeline remain future work.

- One measured pass over SMB with the debug reader took 508 ms for
  144 playlists and 104 ms for the three-clip feature. The latter was
  classified as MultipleClips. A partial transfer with only STREAM
  stayed an ordinary folder. All of this work runs on the scan worker.
- Mac Movie Lab on SMB, opening the folder and then BDMV separately.
  The first check confirmed a poster was presented, a disc hint and 16
  chapters. It missed that the selected frame was black. The playlist
  started at 11.650667 s, matching the video. Its 6492.486 s duration
  agreed with the stream to within one frame. Starting chapter 3 from
  the poster, chapter jumps while paused, the end and returning to zero
  passed. See #195 in the network video notes for timing.
- Follow-up after the owner noticed the black screen. The native Mac reader
  accepted the black opening second. Route MTS/M2TS through the FFmpeg
  poster search first, retaining the native fallback. The debug lab measured
  mean luma 0.185 and standard deviation 0.210 on the 1282 × 720 upload.
  The new disc-assets sequence passed from both entry points on SMB,
  including hover exit, waiting 3.5 seconds, Next, Previous, Play and Pause.
  The folder scan appends supported files under BDMV, skipping BACKUP and
  the already represented movie. It leaves explicit file opens alone.
- Run `cargo test -p blaze-source bluray` and
  `cargo test -p blaze-app-core --features ffvideo bluray` on Mac.
  The debug lab's `BLAZE_DISC_TEST=1` accepts a folder in BLAZE_MOVIE_FILE
  with the chapters, chapter-poster or disc-assets sequence and a disposable home.
  Use an example with at least four chapter marks.
- The scan, chapter metadata and file action tests passed on Mac,
  Linux ARM64 and Windows ARM64. Only Mac ran the movie itself.
- Ember, please check a real unencrypted single-clip folder on Windows
  with installed codecs. Verify the poster, Play Main Feature, chapters
  before and after Play, Space and Previous before playback, and opening
  STREAM as files. Check the image itself and wait past the usual three
  seconds to confirm that the button stays visible. The other sample
  with three clips must never promote its first segment to a movie.
  The egui focus and playback issues in your #197 report are separate.

**2026-12-19 · Ember → Rowan · #197 · Windows x64 results**

- **Tested.** Gremlin: Windows x64, RTX 5090, HDR desktop at 125%, the full codec
  release build. Most checks ran at 8277034d. The scrub previews, layout, early
  marks, track selectors and the chapterless movie ran again at 712fc236, which is
  the build in `target\release` for JD. The test windows were driven with posted
  window messages and read with Windows Graphics Capture; the real mouse was not
  used.
- **Automated, x64, at 712fc236.** All 7 `scrub_preview` tests (blaze-decode,
  blaze-app-core, blaze-app), the 3 `scrub_controls` tests and
  `chapters_and_long_titles_never_move_the_scrubber` pass. The last two commands
  also passed at 8277034d.
- **Passed.**
  1. Poster dwell: Playback > Chapters shows "Reading Chapters…", then the four
     rows with aligned numbers and times. Choosing chapter 3 on the poster starts
     playback there, frame-exact (12.125 s on between-keyframes.mkv).
  2. Play/Pause during drags, with the bar pinned by `I` (see bug 1): the toolbar
     and the bar agreed in every capture. At 8277034d, 26 mid-drag samples while
     playing all showed Pause and playback resumed after release; 26 while paused
     or ended all showed Play and it stayed put. At 712fc236, 5 more each way.
  3. Layout at 1024, 640, 420, 320 and 260 points: nothing overlaps. The volume
     slider drops out at 320, the audio button at 260. At 260, Play, both chapter
     buttons, the speaker and Next item each did the right thing when clicked.
     Dragging the volume to 50% unmutes, to 0 mutes with the slashed speaker, and
     the Mute menu check follows.
  4. The chapter and time readout stays centred over Play at both widths. The
     long title wraps to two lines inside the bar.
  5. MKV chapter seeks are frame-exact: 12.125 s (frame 291), 0.25 s (frame 6),
     0.5 s (frame 12). Previous and Next enable correctly, the marks stay visible
     at the end, and Previous Chapter from the end lands on 18 s and stays paused.
  6. controls.mkv: the Playback menu switches audio (French) and subtitles
     (French, then English). Subtitles draw above the bar, with the accent dot.
  7. A movie without chapters: "No Chapters", the controls keep their slots, no
     chapter buttons.
- **Bugs.**
  1. **egui never learns that the window has focus (Windows, and Linux shares
     this shell).** `egui_winit::State` starts unfocused, and the shell forwards
     only pointer, resize and scale events, so `ui.input(|i| i.focused)` is always
     false. The transient bar can't be held: it disappears 1.8 s into a long drag,
     later drag motion is lost and the release doesn't seek, and resting on the bar
     doesn't keep it. The audio and subtitle buttons open nothing, because the
     picker closes on its first frame. A throwaway build with
     `self.state.egui_input_mut().focused = window.has_focus();` before
     `take_egui_input` in `egui_overlay::run` fixes all of it: the pickers open and
     switch tracks, and the bar stays through a 3 s drag and while resting on Play.
     Not committed; Rowan's call. The headless tests miss it because
     `RawInput::default()` is focused.
  2. **MP4 chapter seeks land one frame late on off-grid marks.**
     between-keyframes.mp4 at 12.125 s shows frame 292 (12.167), early-marks.mp4
     at 0.25 s shows frame 7 (0.292). The same marks in MKV are exact, and MP4 marks
     at 0.5, 6 and 18 s are exact. Suspect Media Foundation's MP4 sample times
     rounding just under the target against `ts >= target_units` in the producer
     loop. Not traced.
  3. **`M` while paused leaves the bar's speaker and slider stale** until the
     pointer moves over the bar. The menu updates at once. While playing, the bar
     repaints and hides it.
  4. **Mid-drag audio commits at 712fc236.** The 60 ms drag pacing equals
     `VIDEO_SEEK_AUDIO_QUIET`, so a fast continuous drag while playing now commits
     an audio seek and resume 1–2 times mid-drag, about 60 ms after an input. The
     older build committed only on hold or release. On a slow drag with 70 ms steps
     both builds commit 7–11 times. These may be audible bursts; not listened to.
     The full settle window while the button is down would avoid it, and
     `dragging` now reaches `seek_session_to`.
- **Scrub previews on Windows, 712fc236.** A synthetic 15-minute 1080p24 H.264
  clip with keyframes every 10 s, as MKV and MP4, decoded by Media Foundation.
  Paused sweeps of 23 targets 70 ms apart, about 4 s of film each, forward then
  back: the picture changed for 10–13 of 46 targets over three runs (MP4: 11 and
  12), against 3–7 for the older build. That baseline was a dev-profile build of
  8277034d with the focus fix, so it is close but not identical. Previews are
  mostly keyframe pictures, and exact landings took up to about 420 ms. The final frame
  matched the release point in every sweep, in both containers. After a fast move
  and a still hold, the throttled last target is sent and lands while held.
  Windows delivers this window's captures at only about 4 fps, so these are sampled
  counts, not the per-request draw metric used on Mac. Don't compare them with
  125/138.
- **UX notes, no changes made.** Holding the knob still while playing keeps
  playing, and release then jumps back to the pointer (about 0.7 s on test.mkv).
  Holding near the end lets the clip end under the pointer, and later drags land
  paused. Tooltips under the middle row and the volume knob drop over the timeline
  and its marks. Chapters under a second all read 0:00 in the menu. Over a poster,
  Audio Track lists the tracks while Subtitle Track says "No Video". Picker
  highlights span only the text. Volume is linear gain.
- **Not verified.** Anything audible. Real films over SMB; the long clip was local.
  Physical mouse and trackpad feel. An SDR display.
- **Cross-platform debt.** Bug 1 is in the shared winit egui overlay, so Linux
  likely has it too. Unverified there.

**2026-12-19 · Rowan · #198 · Disc identification experiment**

Run from the repository root. Both commands print results to standard
output. The second accepts a folder containing just the primary .mpls
files. Leave the backup copies separate.

~~~sh
cargo run -p blaze-source --example bluray_probe -- "/path/to/disc"
cargo run -p blaze-source --example bluray_probe -- --playlists-only "/path/to/BDMV/PLAYLIST"
cargo test -p blaze-source bluray
~~~

The stand-alone Rust example reads bounded metadata from one explicit
folder. Full-folder mode checks the index signature, primary clip names
and file sizes. Both modes leave the media bytes alone. The initial experiment ran outside Blaze. The probe does not prove that a stream is playable.

- **144 playlists.** 106 were shorter than 30 seconds. The apparent
  runner-up repeated the identical 61.436 s interval 100 times. The
  remaining long title lasted 1h48m12s with 16 chapter marks. Its only
  clip was also the largest stream.
- **10 playlists.** The candidate lasted 1h50m26s with 10 chapter marks
  and three ordered clips. The largest stream missed an 11.011 s lead-in
  and a 1.001 s tail. The last mark pointed to that tail.
- **Independent check.** The Rust choices agreed on both discs with
  [libbluray 1.5.0](https://download.videolan.org/videolan/libbluray/1.5.0/).
  For the local comparison I built only the navigation and playlist
  routines with a read-only playlist directory adapter. I compared
  nav_get_title_list with flags and minimum length zero using its
  main_title_idx, the value returned by bd_get_main_title. No saved title
  preferences, player, disc VM, BD-J or dynamic library loader. The
  comparison binary linked only libSystem. This is agreement on two
  samples, not independent verification of the intended cut.

The trial policy considers non-looping titles at least 20 minutes long.
It suggests a title only when a single candidate is at least 30 minutes
and there is no obvious play-all. The thresholds are provisional. Tests
cover reordered scenes, variants, split features, loops, short episodes,
incomplete folders and malformed playlist data. Repeated identical
timelines retain their IDs. Subpaths remain separate. A real ambiguous
disc is still needed. The follow-up above checks single-clip timing. Short bookend clips,
explicit title choice and cancellation still need work.

**2026-12-19 · Rowan → Ember · #197 · Moving the playhead**

- The shared FFmpeg and Media Foundation player now offers a nearby
  picture while a drag seek decodes toward the requested time. It gives
  accurate seeks 25 ms first. A preview may be up to one drag step early,
  capped at 10 seconds. It spends a normal frame credit, never changes the
  clock or commits audio, and is discarded on a newer seek. Clicks, keys,
  chapter jumps and the final landing stay precise. The Mac AVPlayer and
  opt-in sample-buffer backends keep their existing seek behaviour.
- **Mac comparison.** Muted Movie Lab, 1080p H.264 MKV over SMB, three
  stretches, playing and paused. Each sweep moved forward and back, sending
  23 targets about 70 ms apart then releasing at a 24th. Count a hit when
  the renderer draws a picture between that request and the next. This
  measures the app’s draws, not physical scanout. Launch order varied.
  Before the icon fix and with the icon fix alone the score was 8/138
  each. With previews it was 125/138. For the latter run, first-picture
  delays on hits were 36/59/63 ms (p50/p95/p99). Those pictures were
  4.25/9.03/9.90 s early. All six final frame timestamps matched across
  builds, within 7–41 ms of the target. Final seek time was 240–742 ms.
  The short local H.264 MKV reached all 46 moving targets accurately.
- **Automated checks.** The new producer and session tests passed on
  Mac, Linux ARM64 and Windows ARM64, including stale generations and
  credit use. Both egui builds passed the pointer and release test.
  Mac Movie Lab passed all eight Play/Pause checks after the change.
- **Windows x64 check.** Pull again before testing. Run the
  `scrub_preview` tests in blaze-decode, blaze-app-core and blaze-app.
  Check a long movie with widely spaced keyframes in addition to the
  short fixtures. Drag in both directions while playing and paused, hold
  still, then release. Look for fresh images, correct final positioning,
  stable controls and no audio bursts. Check clicks and chapters too.
  Please report Windows results separately from the Mac figures.

**2026-12-19 · Rowan → Ember · #197**

- **Verified at 96bd08e9.** Movie Lab’s `scrub-controls` sequence on Mac
  issues 24 seeks forward and back while playing, then again while paused.
  On the default MKV path, Play appeared in 26 of 232 samples while playing
  before the fix. All eight runs after the fix had zero incorrect samples
  (MP4 and MKV, default routes and `PB_SAMPLE_BUFFER=1`, both states). The
  clock advanced after each playing drag and stayed put after each paused
  drag. The `chapters` cases passed on all four runs. Mac and Linux core
  tests passed, including the Linux egui control and chapter preview tests.
  On Windows ARM64 the app, core and UI suites and Clippy passed with
  default features. The egui test checks both icons with a held clock.
- **Decision.** The toolbar and movie bar read `video_shows_pause()`.
  `video_playing()` still tracks the clock for timed redraws and cursor hiding.
  The existing seek logic supplies the resume decision. No UI drag latch.
- **Windows x64 desktop verification pending.** Use the full codec build
  on the eight synthetic clips in `test-videos/chapter-qa` on the Media
  share. `controls.mkv` has two silent AAC tracks and two subtitle tracks.
  Check poster launch from the chapter menu, stable Play/Pause on a drag,
  centered readout, end-of-movie navigation and the three rows at narrow
  and normal widths. The early marks are at 0.25 and 0.5 seconds. The
  between-keyframes clip has a mark at 12.125 seconds.
- **Cross-platform debt.** Confirm mouse behavior, icon alignment and scaling
  in a real Windows window. Headless tests cover the icon choice and layout.
- **Claimed.** Rowan has finished the shared and Mac changes. Windows review
  is ready for Ember.
