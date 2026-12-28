# Audio files (task #179)

**Status:** ready for implementation, 2026-12-24 (revision 9c: JD's first answers; identification
first where a header read is already made, on failure elsewhere; Codex: ready). It takes Rowan's three changes
(ambiguous containers on disk keep today's poster scheduling, §4; FFmpeg for everything on the Mac,
§9; a first usable slice, §13) and passed thirteen rounds of review by Codex, the last with no
design-level problem anywhere. Owner: Ember
(Windows x64, Linux, shared core). The Mac shell is planned in full here and can wait for Rowan or be
picked up by anyone. Nothing is built yet. Related: #201 (playback speed, which spoken word wants).

JD, 2026-12-24: show audio files when browsing folders and play them with P or Enter, as videos
play now. Show album art, and chapter art for podcasts. Show a waveform when it can be made quickly
enough, once browsing pauses, and perhaps a spectrogram. Support codecs broadly (MP3, AAC, Opus,
Vorbis, FLAC, Musepack, APE and so on), say what that costs in licences and download size, and leave
out the truly obscure. Read every kind of tag for the Details panel. All three platforms.

§1 holds what only JD decides. Everything else is engineering, and each open engineering choice is
settled by a measurement named in the phase that needs it (§13).

## 1. For JD

### 1.1 Decisions

Each has a recommendation; none is settled until JD says. **Answered 2026-12-24:** 1 (the music
stops, like video) and 2 (shown by default), and JD asked for the mockups (§1.2). JD also pinned a
wider idea for later, task #290: settings to turn whole categories of formats on or off (videos,
audio, later text), and to hide the files that sit beside music (`.nfo`, `file_id.diz`, cover art)
when browsing it; for now Blaze stays "view almost anything you'll care about, out of the box". The rest keep their recommendation as the default until JD says otherwise, and 8's
patent and licence review is due before anything ships.

1. **Keys while a track plays.** Today, while a video plays, Left and Right seek (±2 s, Shift ±10 s,
   `view.rs:455`), Space pauses, and Shift+Space goes to the next item (`keymap.rs:697`), stopping
   playback. **JD: the music stops, like video.** Later, **Play Folder** (Playback menu, off by
   default): when a track ends the next audio file starts, skipping photos and videos, in the deck's
   or the shuffle's order; with it on, Shift+Space starts the next track instead of stopping.
2. **Audio in folders of photos.** **JD: shown by default**, with **View ▸ Show Audio Files** to hide
   them, like Show Archives (and, later, the format categories of #290). A deck of nothing but audio always shows them.
3. **A track with no cover.** Recommendation: a drawn card (note glyph, title, artist, format), and
   once a waveform exists, the waveform as the picture.
4. **Network shares.** Reading a whole file over a share or Wi-Fi costs time and battery.
   Recommendation: waveforms are automatic only on a local disk; on a share they fill in from the
   samples as the track plays, or on a click.
5. **Sidecars** when a track is moved (Quick Sort) or deleted. Recommendation: `.wvc` (half of a
   WavPack hybrid file) always goes with its `.wv`; a same-name `.lrc` goes with its track; `.cue`,
   `.log` and folder art belong to the album and never move with one track. If the destination
   already has a same-name file, the track and its sidecars get the same new suffix. An `.lrc` whose
   name matches more than one track (`song.lrc` beside `song.mp3` and `song.flac`) is shared and
   stays. If part of a move fails, Blaze puts back what it moved; if even that fails, it says exactly
   which file is where, and never deletes a copy to tidy up. A track and its sidecars are one Undo
   step. A permanent delete has no Undo, as today (`delete.rs:262`).
6. **What the system sees.** Windows' media overlay, the Mac's Control Center and Linux's MPRIS can
   show title, artist and cover, and on a Mac other devices see them too. The Mac app deliberately
   publishes only the media type today (`MediaPlaybackControls.swift:47`). Recommendation: media keys
   yes; title, artist and cover only with a setting, off by default.
7. **Scope of v1.** Recommendation: in v1, the spectrogram (a setting; JD 2026-12-24: the waveform is the default "for ninety percent of people", the spectrogram a setting to enable since it costs no download), chapter pictures
   *replacing* the cover while their chapter plays, WavPack hybrid playing its lossy part (FFmpeg
   ignores the `.wvc`, and Details says so), the Mac downmixing to stereo, and a chained Ogg playing
   link after link (or, if that proves fragile, its first link with a note). Each is a product
   choice and can move out.
8. **Codecs, licences and the website.** After phase 3 measures the real Windows package (§10):
   - which of TAK, Shorten, Speex and GSM to add (the chart in §10 has each one's size and merits).
     **JD, 2026-12-24 (via Rowan):** first "I'm tempted to do Shorten, GSM and... Speex...
     mayybe", then on TAK: "let's add it if support is basically free anyways. I wouldn't put
     significant engineering effort into making it work on multiple platforms unless someone asks
     about it." So the plan counts **all four in**: TAK decided, Shorten and GSM leaning yes, Speex
     counted in unless JD says no (the largest, 48 KB; keep it one line in the port's list so it
     comes out easily). **The limit, for all four:** turn on FFmpeg's decoder, demuxer and parser
     and let each go the way the other formats go. If one needs work of its own on any platform,
     it stays out there and the plan says so; a user asking for it would change that. Phase 3's
     size measurement and the patent and licence review still apply;
   - whether Mac and Linux, whose FFmpeg already decodes nearly everything, should refuse the formats
     Windows doesn't play, so a file plays the same everywhere (recommended: yes, by the format list
     Blaze accepts, not by rebuilding FFmpeg);
   - a documented patent and licence review before release: whether to take a Via LA AAC licence,
     whether to ask counsel about E-AC-3, AMR-WB and WMA Pro, and which formats and marks the website
     names.

9. **Edges that are product choices.**
   - An `.ogg` that holds video (Theora) plays as audio; `.ogv` isn't recognised today and stays
     unrecognised.
   - A same-name `.mov` beside a photo is a Live Photo's film and stays hidden, as today, even if it
     has only sound.
   - Audio entries over 64 MB in 7z, compressed tar and solid RAR archives are listed but not played
     ("too large to play from this archive"); see §5.
   - Folder art order: `cover`, `folder`, `front`, `album`, then the parent folder for disc
     subfolders, then Windows Media Player's hidden files.
   - A waveform that stops at its automatic ceiling shows what it has and offers "Finish"; finishing
     on request has no ceiling but stays the lowest priority and cancellable.
   - Play Folder at the last track stops (no wrap), and repeats only with the existing repeat setting.
   - Misnamed files play by their content (a FLAC named `.mp3` plays).

Engineering prepares the licence and patent assessment for 8; JD decides distribution and risk.

10. **Where audio settings live.** JD wondered about an Audio tab, or Audio/Video. The Video tab
    (`dialog.rs:88`, `video_tab`) already holds settings that are really about playback: Night mode
    is an audio setting, and subtitles will apply to tracks too (a transcript, §1.1.11).
    Recommendation: rename the tab **Playback**, matching the Playback menu, with groups for
    Playback, Audio (audio picture, Play Folder, what the system sees) and Subtitles. One tab, a
    short name, and nothing moves for video users. The settings-shot `--tab=video` keeps working as
    an alias. The Mac's pane follows.
11. **Subtitles for audio from a transcript** (JD, 2026-12-24, pinned for later, not in this plan):
    a local speech-to-text model, installed separately, shows subtitles for a podcast or any track.
    Rowan pinned it as task #293 (audio and video), with Apple's SpeechAnalyzer (macOS 26) to look at
    since it needs no install.
12. **Tracks in a slideshow.** Since #217, a slideshow can play videos and Live Photos (Settings ▸
    General, off by default); `slide_kind()` (`slide_motion.rs:160`) decides, and today a track would
    go by as its cover, like a photo. Recommendation: slideshows **skip** tracks, whatever that
    setting says. A cover for the interval looks like a stray picture, and a whole song stops the
    show. Music *under* a slideshow (a folder's tracks playing behind the photos) is a different
    feature, for later if JD wants it. **JD, 2026-12-24: agreed, slideshows don't play audio.**
    Playing through a folder like an album is Play Folder (§1.1.1, phase 8). Playlists are for
    later: an `.m3u`, `.m3u8` or `.pls` (or a `.cue` with its image) could open like an archive
    does, as a deck of its tracks in the list's order, with Play Folder playing through it.

### 1.2 Process gate

**Mockups before any player UI:** the parked view (cover, title, waveform), the playing view, a
coverless track, the thumbnails strip with tracks, and Details for a track.
Made 2026-12-24, in Blaze's dark palette, as a design canvas for JD (five boards; the link is with
JD, not in the repo). **JD's comments, 2026-12-24:** they look good; keep the waveform at a set width
rather than the full window, since the Files and Details panels would cover a full-width one; use the
**standard info line** (`i`) that every other file has, not a title and format line of the
mockups' own; no caption explaining that the waveform fills in from the left; no spectrogram
mockup, but measure it (§7.1). The boards now follow all of that. Slice 1 is built to them.

## 2. What exists today

From the code at `0e849fce` (2026-12-24), checked in two review rounds.

**Items.** `LibraryItemKind::{Image, Video(VideoContainer), Archive, PhotoLibrary}` (`video.rs:32`),
classified by extension (`video.rs:91–99` knows `mp4 m4v mov qt mkv webm avi wmv asf mpg mpeg mts
m2ts 3gp 3g2`); `video.rs:512` pins that `mp3` and `wav` are not video. A new kind must opt out of
byte reads (`blaze-app-core/CLAUDE.md`). Exhaustive matches: `engine.rs:872`, `meta.rs:359`,
`item_kind.rs:147`, `animation.rs:699`, `export_panel.rs:112`, `save_rotation.rs:63`,
`app_core_impl/video.rs:935,963` (Mac only), and the privacy test (`blaze-app/src/main.rs:7092`).
Checks naming `Video` that need a decision, not a blanket "or Audio": `item_is_video`
(`item_kind.rs:67`), `animation.rs:45–52,107,737`, `thumbs.rs:177`, `export_preview.rs:44`,
`media_details.rs:227`, `menu.rs:113`, `chapters.rs:67`, `selection.rs:195`, `delete.rs:205`, the
badges (`panels_ui.rs:5241`, `blaze-mac-ffi/src/lib.rs:1091`). Same-stem MOV companions are hidden
at scan time (`scan.rs:191–208`).

**Playback.**
- `VideoSession` waits for producer events and queued frames to start and to finish a seek
  (`video_session.rs:623–680, 989–1001, 1199–1212`); audio starts only after the producer reports a
  track (`app_core_impl/video.rs:1626`). The backends are `ActiveVideoBackend::{Session, Native}`
  (`video_native.rs:241`). No audio-without-producer path exists.
- `probe.rs:104 video_facts` fails without a video stream; attached pictures are rightly skipped.
  Posters and Details need video facts (`ffmpeg/poster.rs:343`, `ffmpeg/details.rs:95`). Windows sends
  non-HEVC files to Media Foundation (`app_core_impl.rs:5482`). The Mac's `NativeVideoPlayer` fails a
  file with sound but no picture ("This file has sound but no picture", `:384–397`).
- The FFmpeg audio decoder is pull-based and independent of video, but `pcm.rs:36` rejects 64-bit
  float, a seek drops whole frames without trimming the one that straddles the target
  (`audio_decoder.rs:523`), and several decoder errors are suppressed (`:472–495`). FFmpeg trims
  encoder delay and padding itself from skip-samples side data unless asked not to.
- Engines: Linux opens **paused** and waits for a command before decoding anything
  (`video_audio.rs:193, 215, 350`), seeks ahead after a stall to catch the picture (`:449`), and
  ignores drain errors (`pulse.rs:229`). WASAPI prerolls while stopped (`wasapi_audio.rs:693`), has no
  Ended state and treats a decoder error like the end (`:77, :1007–1040`). The Mac's
  `SessionAudioPlayer` separates drain from failure (`:623`) but counts buffer completions, which
  don't prove the sound was heard (`:364–369, 643`), and downmixes to stereo (`blaze-mac-ffi:5001`).

**Tags and chapters.** Track and chapter titles are read already (`ffmpeg/tracks.rs:123, 192`)
through an unsafe, private dictionary helper with an unlimited copy (`:234`). Chapter extraction
needs a video stream (`tracks.rs:104`); normalisation drops marks past the reported duration
(`blaze-decode/src/chapters.rs:32`); the UI hides chapters without a duration
(`app_core_impl/chapters.rs:131`). The EXIF path drops values over 256 bytes (`engine.rs:1377`).

**Sources and I/O.** `ItemSource` reads whole items; `bytes_prefix` reads all before truncating
(`blaze-source/src/lib.rs:220`). ZIP inflates entries on demand; 7z, compressed tar and solid RAR
decompress admitted entries eagerly (`lib.rs:864`, `tar_source.rs:579`, `rar.rs:392`); checking a
ZIP password reads the first encrypted entry whole (`lib.rs:825`). `remote()` means a Photos library,
not a network share (`lib.rs:121`). FFmpeg input has a 20 s watchdog (`ffmpeg/io.rs:327`) and can
read paths directly (`:337–377`); the playback read-ahead ring fetches up to 64 MB
(`readahead.rs:30, 409`).

**Whole-file reads an audio item could reach:** archived video posters (`engine.rs:706–715, 957,
980, 1007`), Mac poster preparation (`app_core_impl/video.rs:183`), archive Details
(`media_details.rs:293`), Export without a frame (`export.rs:46`, `export_worker.rs:217`,
`export_preview.rs:669`), animation preparation (`engine.rs:1350`).

**File operations.** Quick Sort lets a non-video claim a same-name `.mov` (`quick_sort.rs:315,
457, 509`) and knows no `.cue`, `.wvc`, `.lrc`. The pickers list images, videos, archives and models
but no audio (`main.rs:6102`, `CoreModel.swift:3708`).

**FFmpeg.** Windows ships a trimmed LGPL 8.1.4 (`setup-libheif.ps1:192–228`); audio demuxers `mp3,
flac, ogg, wav, aac, ac3`; audio decoders `aac, aac_latm, ac3, eac3, dca, truehd, mlp, flac, alac,
opus, vorbis, mp1/2/3, wmav1/2, wmapro, wmalossless, amrnb, amrwb`, PCM, `adpcm_ima_qt`, `adpcm_ms`.
`ffmpeg-dvd.ps1` checks only the DVD and HEVC flags. Mac (`build-ffmpeg-macos.sh:104`) and Linux
(`build-linux-libs.sh:75`) keep FFmpeg's default decoders and demuxers (tier C included), subject to
the libraries each needs.

**Privacy** (AGENTS.md): pixels, metadata and derived previews in RAM only. A waveform is a derived
preview.

## 3. What a user sees

The mockups (§1.2) decide the details:
- **Browsing.** While moving, a track shows art already in RAM, or the card (note glyph and title
  only). Nothing is read or decoded for it while keys are held.
- **Parked.** The cover appears (read now, within §5's budget); the waveform (§7) fills in under it
  at a set width (640 points, narrower when the window is), or as the picture when there is no
  cover. No caption explains it. The play hint (Play, P) sits above the info line, as for a video.
- **The info line** (`i`) is the one every file has (`info_line_parts`, `panels.rs:655`; drawn by
  `info_line`, `panels_ui.rs:1329`, and natively on the Mac). For a track: the name slot as today
  (folder and file name, by the same settings), the resolution slot shows the **duration** (an
  estimate is marked, §6), a **music mark** beside the codec badge where a video has its film mark
  (`info_line_is_audio`, beside `info_line_is_video`; Font Awesome Free's solid `music` added to
  `blaze-ui/icons`), and the codec badge (`FLAC`, `MP3`, `Opus`). Title, artist and album are in
  Details; the line never swaps the file name for a tag, so it reads the same in every folder.
- **Playing.** The info line gains its playback row exactly as for a video (`panels_ui.rs:1486`):
  volume, previous and next item, previous and next chapter, play/pause, the thin bar with chapter
  ticks and the chapter readout on hover. The Subtitles and Audio track buttons show only when the
  file has something to pick (lyrics, more than one stream). JD: "basically the same UI that the
  video player uses". So the cover and waveform are the *picture*, as a film's frame is: the
  waveform shows the played part in the accent colour, chapters as ticks and a playhead, but it is
  not a second control. Seeking is the bar, the keys and the chapter buttons, as for a video. A chapter's picture replaces the cover while it plays (§1.1.7).
  With the spectrogram chosen (a saved preference, **waveform by default**: Settings ▸ Video, renamed Playback (§1.1.10), "Audio picture: Waveform, Spectrogram, Cover only", mirrored as View ▸ Audio Picture) it takes the
  waveform's place. Keys as §1.1.1. The window never goes dark.
- **Thumbnails strip.** Covers or cards, with an audio badge.
- **Fit, Crop to fill and Original size (8, 9, 0), and zoom: JD, 2026-12-25: they only scale the
  artwork.** The waveform and info line keep their size and place. Fit: artwork above, waveform
  below, nothing overlaps (`Room::SONG` in `blaze-render/src/view.rs`). Where the artwork reaches
  under the waveform, it gets the panels' background. The mode stays shared with photos and videos.
  Zooming into the waveform was out of scope then ("too close to an audio editor"). Since 2026-12-27 JD wants it as a quick
  look, with nothing of an editor (#326).
- **Without a cover** (JD, 2026-12-25, mockup approved): the song's details on a card that looks like
  the Details and Thumbnails panels, and nothing that pretends to be an album cover. Its icon is a
  little waveform, not a note, since many files aren't music, with the format's name under it. No
  logos: Xiph's are trademarks without clear terms, and most formats have none. The waveform is below
  the card, as for every song. 8, 9, 0 and zoom do nothing to it, since there is no artwork.
  Built for the Mac: the decode worker reads what it says (`track_details::card`) along with the
  picture, which is then a clear pixel like an archive's (`DecodedImage::song`), so it's there at once
  and while moving. `core.song_card()`, `song_card_room()`; `SongCardView.swift`. Thumbnails keep a
  drawn picture with the title. The same waveform icon marks songs in the info line and the strip
  (`blaze-hud/icons/waveform.svg` where there is no system symbol).
- **What a folder shows** is a submenu, **View ▸ Show** (JD, 2026-12-25), not a setting: people may
  switch it often. Archives and Audio Files now, other kinds with #290.

## 4. Classification

- `LibraryItemKind::Audio(AudioContainer)` for extensions that are only ever audio: `mp3 mp2 mpa m4a
  m4b m4r aac adts ogg oga opus spx flac wav wave w64 rf64 bwf aif aiff aifc caf au snd voc ape mpc
  mp+ wv tta tak shn dsf dff wma mka weba ac3 eac3 ec3 dts dtshd thd mlp amr awb gsm`, plus any codec
  JD adds. An `.ogg` holding Theora video plays as audio (§1.1.9).
- **Ambiguous containers** (`mp4 m4v mov qt mkv webm avi wmv asf mpg mpeg 3gp 3g2`) **on disk keep
  today's scheduling**: their posters are requested for the whole prefetch window, moving or not
  (`app_core_impl.rs:3063`, "previews, the whole window, so blazing is always instant"), and nothing
  waits for stillness. What changes is the first step of whichever job opens one first (the poster,
  Details, or playback): a **restricted identification**, our own header read on the restricted input
  (§5.4), built on `FfInput::open_header` (no stream discovery, so no picture is decoded) with §5.3's
  1 s deadline passed in (today it has only the general 20 s open watchdog, `io.rs:226, 329`), the read
  the Windows HEVC routing already makes for every video (`ffmpeg/dovi.rs:80`; 0.2 ms local, 20–35 ms
  over SMB). Where the HEVC routing has made that read, its result is reused rather than read twice.
  It returns a typed answer, never inferred from a poster failure (Media Foundation, AVFoundation and
  FFmpeg's `probe.rs:105` all fail without proving there is any audio):
  - *audio only*: at least one audio stream with a decoder we have, and no video stream but attached
    pictures. The item becomes audio, cached in RAM, and the poster, Details and playback of it take
    the audio paths from that moment;
  - *real video*: today's paths, unchanged;
  - *undecodable* (no decoder for any stream) or *inconclusive* (budget out, read failed, or a
    container that lists streams only as packets arrive, such as MPEG-PS, `pictures.rs:106`, where
    "only audio so far" never counts as audio): today's video paths, as for any video today.
  So an item is only ever handled as audio after positive evidence. One identification per item is
  shared by every consumer that asks meanwhile.
  - **Windows and the Mac already make a header read** for every video poster: Windows for the HEVC
    routing (`header_route`, which today returns only whether to route, `dovi.rs:138`), the Mac's
    `ffvideo` builds for the Dolby Vision check (`ffmpeg_poster` calls `ff_dovi_header_summary`, which
    opens the header whenever Dolby Vision playback is available, `engine.rs:630`, `dovi.rs:67`). That
    read is reworked into the restricted identification and produces the routing facts from the same
    open, so identification is the first step there without an additional header open. (Where that
    read is skipped today, as on Windows with `BLAZE_HEVC=mf`, `BLAZE_DOVI=0` or no HEVC decoder,
    `dovi.rs:104–117, 138–143`, identification still comes first on Windows and costs one header open.)
    A video played or probed before
    it finishes waits for it (on the session platforms before `build_session` starts the producer and
    its parallel Details probe, `app_core_impl/video.rs:708–717`; on the Mac before native routing
    emits `PlayVideo`). An item handled as audio has only been opened on the restricted input.
  - **Linux** (whose posters use FFmpeg's full open) and a Mac with Dolby Vision playback off make no
    such read, and identifying first would add an open to every video, 20–35 ms each over SMB. There
    (Rowan, 2026-12-24) the poster or the start runs as it does now, and only its **failure** triggers
    the restricted identification, whose typed answer alone makes the item audio. A real video pays
    nothing. Failures are caught where they happen, before they are turned into something else: a
    poster error before it becomes the placeholder (`engine.rs:934–1039`), a Details probe that would
    return `Ready` with no catalog (`media_details.rs:390`), the Mac's "This file has sound but no
    picture" (`NativeVideoPlayer.swift:393`, reported unrecoverable today) and a failed start of the
    sample-buffer or FFmpeg session. A cancelled job is not a failure.
    What this gives up there: before identification, an audio-only container on disk gets whatever
    opens a video gets today, possibly several (more than one reader may try it, and consumers run in
    parallel), with today's unrestricted stream discovery, which can decode an attached picture. The
    plan adds no open before identification and takes none away; from identification on, only the
    restricted input.
  - **The change of kind is one shared transition.** Classification is one per-item state that every
    new open and every fallback consults first (a Mac Details probe falling back from AVFoundation to
    FFmpeg, `media_details.rs:215–231`, checks it before it falls back). When an item becomes audio,
    its outstanding video work (poster, selection walk, Details probe, producer) is cancelled and its
    generation bumped, so a late result is rejected; a pending Play is kept and carried into the audio
    session.
- **Ambiguous containers inside archives** are the exception, because the poster path reads an
  archived entry whole (`engine.rs:706`, Mac `video.rs:183`). They get a bounded **stream
  classification** before any poster work, within §5.3's budget and only when the deck is still:
  *audio only*, *real video*, *undecodable video* or *inconclusive*. Containers with a complete
  stream table up front (MP4/MOV, Matroska/WebM, ASF, AVI, Ogg) are classified from the header;
  others list streams as packets arrive (an MPEG program stream shows its MPEG-2 video only on the
  first packet, `pictures.rs:106`), so classification reads packet headers without decoding, and
  "only audio so far" when the budget runs out is *inconclusive*, never *audio only*. *Audio only*
  means at least one audio stream and no video stream but attached pictures. Until classified, an
  archived entry shows the video placeholder and **no consumer touches it**: no poster, poster
  selection, thumbnail, prefetch or Details probe (`media_details.rs:293` reads archive entries
  whole). *Inconclusive* keeps that, and P opens it on the restricted input, playing the audio if that
  is all it finds.
  Show Audio Files hides items reclassified as audio too. Same-stem MOV companion hiding
  (`scan.rs:191`) is unchanged: it runs on images, before classification.
- `item_is_video` stays precise; new predicates name what callers mean: `plays`, `captures_frames`,
  `has_art`.

## 5. Bounded reads and input isolation

### 5.1 One movement gate

No read for an audio item (art, tags, classification, the strip's tiles) is dispatched while the deck
is moving, and none continues: a shared **movement generation** is bumped by every navigation step,
including held keys, coasting, conflicting held directions (which `nav.rs:471` counts as idle) and
strip scrolling. Dispatch waits until the deck has been still for the park delay; every job checks
the generation between reads and abandons when it changed. The display poster scheduler
(`app_core_impl.rs:3064`), the strip (`:3396`) and viewport prefetch (`selection.rs:281`) all go
through it for audio items. While moving, the display and strip show art already in RAM, or the card.
When still: the parked item first, then its prefetch neighbours, at most 2 reads in flight and 64 MB
of encoded art held, across all purposes. A fitted cover is keyed by item, deck generation and
geometry.

### 5.2 Range reads per source

`ItemSource::read_range(item, offset, len)` returns `Unsupported` by default.

| Source | Range reads | Playing | Over the archive RAM budget |
|---|---|---|---|
| File on disk | yes (seek) | streamed from the file | — |
| ZIP, stored entry | yes | from the entry | streamed from the entry |
| ZIP, deflated entry | prefix only (inflated from the start, bounded); no tail | inflated into RAM | refused, with a message |
| ZIP, encrypted entry | prefix only | decrypted and inflated into RAM; integrity checked as it plays | refused |
| Plain tar | yes (entries are stored) | from the entry | streamed |
| tar.gz/xz/bz2, 7z, solid RAR | entries decompressed eagerly today | from RAM | entries over 64 MB not admitted (§1.1.9) |
| Non-solid RAR, stored entry | yes | from the entry | streamed |
| Non-solid RAR, compressed entry | prefix only | into RAM | refused |

RAM use counts the resident copy and any working copy together. ZIP password checking stops reading
the first encrypted entry whole: it uses the smallest entry, and when even that is over 8 MB it checks
a bounded prefix (decrypting and inflating stream as they go), leaving full verification to playing.
`scan.rs:149 is_supported_archive_entry` gains audio. Nothing is ever extracted to disk. Corpus:
stored, deflated and AES ZIPs, one AES ZIP whose only entry is 159 MB, a tar.gz and a 7z; RAR is
checked with the existing RAR fixtures, since RAR encoders aren't free.

### 5.3 Budgets

Cumulative per item, counted at the source beneath any buffering, one absolute deadline per job,
read-ahead off for probes and analysis:

| Purpose | Bytes | Seeks | Deadline | Over budget |
|---|---|---|---|---|
| Cover and tags, when still | 32 MB | 8 | 2 s | the card |
| Stream classification | 2 MB, plus a tail `moov` up to 8 MB | 4 | 1 s | *inconclusive* |
| Details | 32 MB | 16 | 2 s | rows so far, "more not read" |
| Waveform | whole file | — | §7 | stops, keeps what it has |
| Playback | streamed, read-ahead on | — | — | Buffering (§8) |

A read blocked in the file system, or a decoder mid-packet, can't be interrupted, so probes run on a
dedicated pool of two workers: an overrun is acknowledged at once (result discarded, item carded or
*inconclusive*) and that worker is retired when it returns. A retiring worker is not replaced: with
both workers busy or retiring, further probes wait in the queue (their items stay carded or
unresolved) until one is free, so blocked reads can't multiply threads. Allocation inside FFmpeg can't be capped per purpose; §5.4 and §6 keep the large allocations
(pictures) out of FFmpeg instead.

### 5.4 Input isolation

Audio items use a **restricted input mode**, mandatory on every constructor and every retry, failing
closed the way a DVD title already does (`ffmpeg/io.rs:373`):
- always our own AVIO context over the metered reader, never a filename, including when read-ahead
  is off or its allocation fails (then it fails, rather than opening the path);
- `io_open` refuses every secondary open, and demuxers flagged `AVFMT_NOFILE` are refused;
- the format is decided before any header parsing: the demuxer the extension names, if its probe
  accepts the content; otherwise `av_probe_input_buffer` over a bounded prefix, accepted only if the
  result is on the audio allowlist. A misnamed file plays by content (§1.1.9); anything else is a
  policy refusal, reported apart from "unsupported codec";
- `protocol_whitelist=file` is set as well, but isn't relied on (it permits files);
- **metadata masking.** FFmpeg allocates the size a header *claims* before it reads it: an ID3 APIC
  frame (`id3v2.c:676`) and a Matroska attachment, up to 256 MB (`matroskadec.c:1091`), are allocated
  whole even by a header-only open. So before FFmpeg sees an audio file, Blaze's own parsers walk its
  metadata structures, each against the file's real size and the caps of §5.3 and §6. A structure
  over a cap, with a known true extent, is shown to FFmpeg as a skip element of the same length;
  offsets don't change, so seeking is unaffected, and the cover and tags come from `blaze-tags`,
  which has its own caps. Per container (each checked against FFmpeg 8.1.4's demuxers, round 8):

  | Container | Shown to FFmpeg as | FFmpeg then |
  |---|---|---|
  | ID3v2 (MP3, and ID3 chunks in WAV, AIFF, DSF) | an unrecognised frame of the same size; a frame whose size runs past the tag masks the whole tag as one such frame | skips it by size (zero padding instead would be scanned byte by byte: 73 MB read for the 70 MB fixture, against 64 KB) |
  | FLAC metadata | a `PADDING` block | `avio_skip` (`flacdec.c:113`) |
  | MP4 box under `moov`/`udta` | a `free` atom, its first bytes zeroed | reads at most 16 bytes and skips; zeroing stops moov recovery reinterpreting it |
  | Matroska | the enclosing `AttachedFile` as a `Void` element | skips (`matroskadec.c:1519`) |
  | ASF header object | a padding object | seeks to its end (`asfdec_f.c:809`) |
  | APEv2 at the end | outside the length FFmpeg is given | never reads it |

  A structure whose true extent can't be known (a FLAC block claiming more than the file holds, as in
  `broken/lie_flac_picture_16mb.flac`) makes the file *refused*, never handed on.
- **metadata in the stream.** Some metadata arrives while playing, where no walk beforehand can see
  it. The metered reader follows the stream's own framing as it passes: for Ogg, page headers and
  segment tables. FFmpeg's Ogg buffer doubles as pages arrive and keeps completed packets in it until
  it has been consumed entirely (`oggdec.c:304–315, 632–638`), which can only happen after a page
  that ends exactly on a packet boundary. So the reader counts **every payload byte delivered since
  the last such page**, completed packets included, per logical stream and summed across them, and
  checks it before releasing each page: at most 8 MB. Measured: ordinary files end every page on a
  packet (the most between two such pages is 20–28 KB in an hour of Vorbis or Opus, 125 KB in
  FLAC-in-Ogg), so 8 MB is far above anything a real muxer writes; `broken/ogg_never_drains.opus`,
  repaginated so that no audio page but the last ends on a packet, runs 23.2 MB without one and drives FFmpeg's peak to 82 MB
  against 37 MB for an ordinary 89 MB hour of Opus. Reaching the limit has two outcomes: before any
  playable audio has been delivered, the file is *refused*; after it, playback ends at that page with
  "the rest of this file can't be shown", and what was heard stays heard, whether or not the buffer
  ever drained.
  FFmpeg keeps a drained buffer's *capacity* (about 33 MB after that fixture), so draining alone
  doesn't bound memory across streams. Two more rules do: **one logical stream per demuxer** (the
  metered view delivers only the chosen stream's pages; the others' are never delivered,
  `broken/ogg_two_streams.opus`), and **a fresh demuxer for every chained link** (§8.3 already reopens
  at each link), so capacity left behind by one link is freed with its demuxer. With both, an Ogg
  demuxer's retained capacity stays under four times the 8 MB limit (doubling, plus the one copy
  FFmpeg saves while finding the duration), 32 MB, inside the 64 MB per-file budget.
  `broken/chained_never_drains.opus` (three links of 6.97, 6.78 and 5.42 MB whose audio pages, all but
  each link's last, end inside a packet) checks it: it plays all three links, 495 s by their granules.
  **Header packets** are a case of their own: FFmpeg resets its buffer only after data packets, never
  after completed header packets (`oggdec.c:604`), so everything from the start of a stream until its
  first audio packet has drained is counted as one run, whatever the page boundaries: over 8 MB, the
  file is *refused* (there is no audio before it). `broken/ogg_flac_300_header_blocks.oga`, an Ogg
  FLAC with 300 metadata blocks of 60 KB, each on a page of its own that ends on its packet, checks it
  (Codex measured 67 MB retained by FFmpeg for such a file). If that happens
  before the codec's setup header (a comment packet over the cap ahead of it, as in
  `broken/real_ogg_comment_70mb.ogg`), there is nothing to play and the file is *refused*; rewriting
  the comment packet to play such files is left for later. For raw
  ADTS and MP3, an ID3 tag between frames (`broken/inline_id3_20mb.aac`; FFmpeg assembles inline tags
  whole) is cut out of the view: raw streams have no offsets to keep. Covers found this way are
  ignored.
- **all art together.** Encoded art held across every consumer and every item is capped at 64 MB
  (§5.1), and decoded covers at 128 MB, least recently shown first out.
Native routes get the same reader: Media Foundation through an `IMFByteStream` (instead of the URL
route in `mf_stream.rs:238`), and on the Mac AVPlayer through an `AVAssetResourceLoader` delegate
with a private URL scheme (instead of the file URL in `NativeVideoPlayer.swift:105`), which also stops
QuickTime reference movies from opening other files (needed only if the Mac ever uses AVPlayer for
audio, §9). From identification on, every item handled as audio, including an ambiguous container
identified as *audio only* (§4), is opened only on the restricted input, and the identification
itself is a restricted read; the one exception is §4's: on Linux and a Mac with Dolby Vision playback
off, an audio-only container gets today's video opens before it is identified. Items
identified as real video, undecodable or inconclusive keep today's video routes, as every video does
today; isolating those is a separate task.

Tests: file-system counters show no access beyond the item and the folder-art files the deck's
listing named; read-ahead disabled; AVIO allocation failure; misleading extensions; an allowlist miss;
and **allocation accounting**. A per-allocation limit alone proves nothing: with `av_max_alloc` at
64 MB the *unmasked* `real_apic_70mb.mp3` still "opens", because FFmpeg silently drops the picture it
couldn't allocate, and a limit makes FFmpeg reject a request before the system allocator ever sees it.
Even unset, FFmpeg's own ceiling (`INT_MAX`) rejects a request before the system allocator sees it.
So the instrumented test build (in the Linux container gate) patches `libavutil/mem.c` to record
every request at the entry of `av_malloc`, `av_realloc` and their relatives (Ogg's growth goes through
`av_realloc`), before any ceiling: the largest single request, every refusal,
and the peak of live bytes, a fresh process per fixture. A shim over `malloc`, `calloc`, `realloc`,
`posix_memalign` and `aligned_alloc` cross-checks what reached the system allocator, and Windows and
the Mac add their peak private memory as a supplementary check. Separately, the metered view logs the byte ranges it delivers, and the test
asserts that the inline tag's range in `inline_id3_20mb.aac` was never delivered (its peak alone can't
tell filtered from unfiltered: 41 MB either way). It opens,
identifies, reads tags from and plays each of `broken/lie_apic_200mb.mp3`, `real_apic_70mb.mp3`,
`lie_mkv_attachment_200mb.mka`, `real_mkv_attachment_70mb.mka`, `real_ogg_comment_70mb.ogg` and
`inline_id3_20mb.aac`, and passes only if no single request exceeds 64 MB and the peak stays within
64 MB of the same process opening a small file; `lie_flac_picture_16mb.flac` and
`real_ogg_comment_70mb.ogg` must be refused, `ogg_never_drains.opus` must end, with its message,
before 8 MB has passed without a page ending on a packet, and `chained_never_drains.opus` and
`ogg_two_streams.opus` must stay within the budget while playing in full, and
`ogg_flac_300_header_blocks.oga` must be refused.

### 5.5 Never read whole

For an audio item: no poster walk (art is the poster), no Export of a track in v1, no animation path,
and the paths in §2 that read `bytes()` (archived video posters, Mac poster preparation, archive
Details, Export without a frame) are closed to it. Tests: a panicking `bytes()`, a counting source
that fails past each budget, file-system counters on a real folder.

Parsers (`blaze-tags`, the dictionary reader) cap tag size, frame count, text length, nesting depth
and picture size, use checked arithmetic and cancel between frames.

## 6. Tags, art and chapters

**Readers.** FFmpeg for codec facts, common tags and the chapters it reads (MP4 QuickTime and Nero,
Matroska, Ogg `CHAPTERxxx`, FLAC cue sheets, ID3v2.3 `CHAP`), through a new bounded, safe dictionary
reader. `blaze-tags`, a small pure-Rust reader with fuzz targets from its first commit, for what
FFmpeg misses (found by running FFmpeg 7.1 and tier-B 8.1.4 over the corpus): ID3v2.4 `CHAP` with
pictures inside (`chapters/podcast_id3v24_chapter_art.mp3` gives no chapters at all), chapter
pictures (never exposed), a WebP cover in ID3, a WMA cover over 64 KB (Metadata Library object),
further picture types, ratings and synced lyrics. It reads ID3v2.2/2.3/2.4, APEv2 and the ASF
metadata objects; estimated at 2,000 lines and under 100 KB, confirmed in slice 1 (ID3v2) and phase 5 (the rest). `lofty` was
measured instead: +1.0 MB raw, +380 KB compressed with Blaze's release profile, and no chapters.

**Precedence.** Container tags for MP4, FLAC, Ogg, ASF and Matroska; for MP3 and the APE family,
ID3v2, then APEv2, then ID3v1, field by field. Several values join with ", ". Text follows its
declared encoding; a Windows-1251 tag marked Latin-1 shows as written, a known limit.

**Durations.** *Authoritative* when a header counts samples (Xing/LAME, FLAC STREAMINFO, MP4, Ogg
granule); *estimated* otherwise (FFmpeg puts `long/music_60min_vbr.mp3` at 2,723 s; it is 3,600 s);
*unknown* when neither exists. An estimated or unknown duration never clamps a seek or drops a
chapter, shows as "about" or not at all, and is replaced when the waveform pass or playback learns
the real length. FFmpeg's reported duration is not proof: against the corpus's decoded lengths it
says 28.4 s for a 30.0 s Musepack SV8, 43.1 s for a 30.0 s WMA, 15.1 s for a 12.0 s MP3 with an
APEv2 tag at its end, and 30.7 s for a 30.0 s ADTS AAC. Which demuxers' durations count as
authoritative is settled by phase 3's harness, per format. Chapters are read without a video stream, measured from the start of the audio.

**Art.** From identification on, FFmpeg never decodes a cover (before it, §4's exception applies:
today's video opens are left as they are). Setting streams to discard is not enough: FFmpeg queues
attached pictures while opening and its stream discovery (`avformat_find_stream_info`) may decode
them anyway (Codex checked 8.1.4: the 1.7 MB PNG packet still came first). So audio inputs never run
general stream discovery: the audio stream's parameters come from the header, and where a format
needs packets to know them (raw ADTS, MP3, MPEG-TS), Blaze reads packets of the chosen audio stream
only and opens only its decoder. `codec_whitelist` on the format context is set to the audio decoders
as well, as a second guard. The picture's bytes come from the attached-picture packet or `blaze-tags`
and go to Blaze's cover path. Verified on a build that has a PNG decoder (Mac, Linux) with
`tags/art_huge_6000px.mp3` under an allocation limit (phase 5). Bytes sniffed, MIME label ignored. Limits per cover: 40 megapixels, 64 MB transient. JPEG
decodes at a reduced scale where it can. PNG decodes row by row into the fitted size (the `png`
crate streams rows), so transient memory follows the width, not the area: the 6000 × 6000 PNG in
`tags/art_huge_6000px.mp3` (36 MP) is shown, not refused. Today's PNG path materialises the whole
image (`image_backend.rs:88`), which that cover would make 144 MB. Order: first front cover, else
the first picture; then folder art from the deck's listing (`cover`, `folder`, `front`, `album` in
jpg, png or webp); then the parent folder for disc subfolders; Windows Media Player's hidden files
last. Identical covers (an album) are decoded once, keyed by a hash of the bytes, in RAM.

**Details rows**, from the tag readers rather than the EXIF path, values in full: *Track* (title,
artist, album artist, album, track and disc "3 of 12", date, genre, composer, comment), *Audio*
(format, codec, bitrate and VBR, rate, bit depth, channels, duration with "about" when estimated,
ReplayGain), *Chapters* (with times), *Lyrics*, *Pictures* (types found), *File* (size, tag formats).

## 7. Waveform and spectrogram

**Cost.** On a local disk, decoding is the cost (§7.1): about 2 s an hour for MP3, FLAC or AAC on
Gremlin, 52 s an hour for APE Insane.

**Built** (Rowan, 2026-12-25; on screen in the Mac app, egui's drawing is Ember's):
- `blaze-app-core/src/waveform.rs`: `Waveform` keeps at most 4,096 bins (64 KB) of peak and level.
  Each two become one when they run out, so the song's length needn't be known, and there is nothing
  to rebin when it turns out different. That replaces the 2,048 columns per channel below: the
  approved mockup shows one shape for all channels.
- `Maker`: one song at a time on a low-priority thread, the last 32 kept, local disks only
  (`is_local`). It stops after **10 s of real time**, simpler than thread CPU time and never more,
  and keeps what it has.
- `app_core_impl/waveform.rs`: starts 120 ms after a song is on screen with nothing held, and stops
  when it's gone. `waveform_frame()` says where it goes (`place`, by the window alone) and whether the
  cover reaches under it, `waveform_bars()` how high each bar is. `PanelsChanged` tells the shell.
- **The shells draw it** (SwiftUI `WaveformView`, egui) as they draw the info line: the colours, both
  themes and the panel over the cover are theirs already, and it needs no GPU layer.

Measured on Rowan's Mac (dev build, with other work running): first bars after 50 ms, a 30-second
file in 20 to 60 ms (APE Insane 1 s), an hour of MP3 2 s, of FLAC 3 s, three hours of AAC 2 s. In 10 s
it gets through 7 of 10 hours of Opus, and 4 minutes of an hour of APE Insane.

**Playing a song is the word to read all of it** (Rowan, 2026-12-25), so there's no "Finish" button and
no click for files on a share. One that stopped after its 10 s goes on where it was (the thread is
parked, `Shared::wait`). One on a share starts then, at 20 times playing speed at most, so that it
doesn't take the network from the player.

**The spectrogram's look** (JD, 2026-12-25, after seeing pictures): one or the other, waveform or
spectrogram, never both. On top of each other the bars hide the middle of the spectrogram, and
someone who wants a spectrogram doesn't care about the waveform. Colouring the waveform by frequency,
as DJ programs do, is an idea for later (#301).

**Rules.**
- Its own low-priority worker, never the display decode workers (`decode_pool.rs:24`), with
  read-ahead off.
- Automatic only when still (§5.1), on a local disk (real detection: UNC and mapped drives, remote
  drive types, network mounts), and when the estimated cost (§7.1's speed for the codec × duration)
  is under 5 s of CPU. Otherwise it waits for a click, or fills in from the samples as the track
  plays. Automatic, on-click and while-playing analysis are measured separately (slice 2).
- **Ceilings for automatic analysis:** 10 s of thread CPU time and 64 MB, counting every analysis
  worker including one still retiring. One analysis runs at a time; while one is retiring, the next
  waits rather than starting a second thread. Reaching one stops it, keeps what it has and offers "Finish"
  (§1.1.9), which resumes from where it stopped with no CPU ceiling, at the lowest priority.
- **Cancellation:** *acknowledged* at once (nothing more published, result discarded); *retired*
  when the decoder returns. The decoder loop checks an abort flag between packets
  (`audio_decoder.rs:452–503` can take several per call today), so the overshoot is one packet:
  about 0.4 s for APE Insane, whose packets hold 26.75 s of audio, and under 5 ms for the other
  formats measured. A read blocked in the file system can add to that; a retiring worker never
  holds up the next item's cover or playback, only the next analysis.
- **First columns** within 100 ms of starting (APE High and above: the first packet), then every
  50 ms. With an unknown or estimated duration, columns are placed on a provisional timeline and
  rebinned when the real length is known.
- Yields to playback: paused until the sink is fed.
- 2,048 columns of min, max and RMS for at most two channels (multichannel mixed to left and right):
  48 KB. The last 32 kept. Spectrograms: 2,048 × 256 bytes (512 KB), the last 4. Nothing on disk.
- **Spectrogram:** a short-time FFT over the same pass (2,048-point Hann windows, half overlapped),
  256 log-spaced bands, coloured on the GPU, only when chosen; while playing, a scrolling view from
  the played samples. The FFT is **FFmpeg's own** (`av_tx_init` with `AV_TX_FLOAT_RDFT`, in
  libavutil, which every platform already ships, Windows' trimmed build included), so it adds no
  bytes. `ffmpeg-sys-next` 9.1.1 does not bind `libavutil/tx.h`, so `blaze-decode` declares its three
  functions itself. `realfft` would add about 890 KB to the executable (340 KB gzipped, §7.1).

### 7.1 Measurements

**Spectrogram (2026-12-24, Gremlin, one core).** The FFT pass alone, on samples already decoded
(mono, 2,048-point windows, half overlapped, banding and 8-bit dB included), in a Rust release
build with `realfft` 3: 0.30 to 0.57 s per hour of audio (an hour of FLAC 0.57 s, of MP3 0.38 s;
non-overlapped windows 0.30 s); 10 hours of Opus 3.9 s. Decoding stays the cost (about 2 s an hour
for MP3 or FLAC), so a spectrogram adds 15 to 25% to the waveform's pass. Size: the bench executable
is 1,092,096 bytes with `realfft` against 199,680 without (446,593 against 105,634 gzipped), hence
FFmpeg's FFT. Its speed is measured in phase 7 against these numbers.

Gremlin, FFmpeg 7.1 with assembly, `-threads 1`, decode only. Speed is times real time.

| File | Audio | Decode | Speed | A 4-minute track |
|---|---|---|---|---|
| `long/podcast_60min_chapters.mp3` (128k CBR) | 60 min | 2.3 s | 1,550× | 0.15 s |
| `long/music_60min.flac` (16/44.1) | 60 min | 1.9 s | 1,850× | 0.13 s |
| `long/audiobook_3h.m4b` (AAC, 22.05 kHz mono, 48 kbps) | 180 min | 2.0 s | 5,300× | 0.05 s |
| `lossy/musepack_sv8.mpc`, looped | 5 min | 0.26 s | 1,160× | 0.21 s |
| `lossless/tak_p2.tak`, looped | 5 min | 0.41 s | 730× | 0.33 s |
| `lossy/opus_128k_opusenc.opus`, looped | 5 min | 0.57 s | 520× | 0.46 s |
| `lossless/ape_normal.ape`, looped | 5 min | 0.94 s | 320× | 0.75 s |
| `lossless/wavpack_lossless.wv` (`-hh`), looped | 5 min | 1.59 s | 190× | 1.26 s |
| `lossless/ape_extra_high.ape`, looped | 5 min | 1.76 s | 170× | 1.4 s |
| `long/music_60min_insane.ape` | 60 min | 52.1 s | 69× | 3.5 s |

A laptop core may be half as fast. With the 5-second rule, a normal track is automatic in every
format here; an hour of APE Extra High or Insane, a long WavPack `-hh`, or the ten-hour Opus (about
70 s) waits for a click.

## 8. Playback

### 8.1 The audio session

A third backend, `ActiveVideoBackend::Audio(AudioSession)`, sharing transport commands, timeline and
controls with the others. Three things are kept apart, as `video_session.rs:835, 964, 1225` already
keeps them for films:
- the **session identity**, fixed for the session's life; every callback carries it, and any callback
  for another identity is ignored;
- the **operation generation**, bumped by each seek, replay and recovery (not by play or pause), so a
  completion of a superseded operation is ignored;
- the **intent**, play or pause, changed by the person at any time, applied by each state when it can.

**Rules in every live state** (all but Ended, Failed and Stopped):
- *Stop* (leaving the item, quitting) is terminal: the identity is invalidated first, then the
  decoder and device are closed; late completions find no session.
- *Seek* goes to Seeking with a new generation, from any live state, Draining and Handoff included,
  except Opening and Recovering, which hold the newest target and apply it once the decoder or device
  is open, without invalidating that open's completion.
- *Device lost* goes to Recovering; *a terminal error* goes to Failed with its reason.
- *Play* and *Pause* change the intent only.

| State | What happens | Leaves |
|---|---|---|
| Opening | open decoder and device; **preroll** (decode and queue without starting). A seek here is held as the target (the newest wins) and applied when the decoder is open; it doesn't change the generation of the open | preroll queued at least one sample: Ready (with "at end" if the decoder already finished). Nothing at all decoded: Ended (empty) |
| Ready | prerolled | to the intent: Playing or Paused |
| Playing | clock runs on samples heard | intent pause: Paused. With Play Folder, the next track opened and queued before this one's end: Handoff. Decoder finished (no next track): Draining. Sink empty before the decoder finished: Buffering |
| Paused | device paused, clock stopped | intent play: Playing (or Draining if the decoder finished) |
| Seeking | decoder seeks; queue flushed | first samples after the target queued: to the intent. Target at or past the end, nothing to queue: Ended at the end position (no Play Folder advance) |
| Buffering | sink empty before the decoder finished; clock stopped, nothing skipped | enough queued: to the intent. Decoder finished: Draining. No data for 10 s: Failed ("couldn't read the file") |
| Draining | the decoder has finished; the sink plays what is queued | last sample heard: Ended. Queue empty on entry: Ended at once. Intent pause: device paused, clock stopped, stays Draining |
| Recovering | reopen the device at the same position; a seek here is held, as in Opening | reopened: to the intent (Buffering if the queue is empty). Not within 5 s: Failed |
| Handoff | Play Folder only: the next track's decoder is open and its samples are queued **behind** this track's in the same sink. Intent pause freezes the queue and the boundary where they are | the boundary sample is heard: the next track becomes the current item and the session goes on Playing. A seek: back to Seeking in this track, the next track's samples dropped. Leaving: both stop |
| Ended | — | replay: Opening at 0. Play Folder advances only if the intent is play and the track ended by playing to its end |
| Failed | the reason is shown | retry: Opening |
| Stopped | terminal | — |

**Gapless handoff.** The sink is owned by the session, not by a track: it is never drained, stopped or
zero-filled between tracks (today Linux drains at `video_audio.rs:440` and WASAPI zero-fills at
`wasapi_audio.rs:1023`, both of which change for audio). The current item changes at the sample
position where the next track begins, as heard. Two tests at sink submission: uninterrupted, the
samples handed to the device across a join equal the two decoders' outputs end to end; and stopping
or seeking during Handoff hands the device no sample of the next track afterwards and never makes it
the current item.

A **watchdog** runs only while the intent is play in Playing, Draining or Handoff with samples queued: if the
clock hasn't moved for 5 s, the session goes to Failed ("stalled"). Every transition, every rule,
stale completions of each kind, and replay are tested on a fake clock and sink before any engine.

### 8.2 The engines' contract

- **Preroll and start** are separate commands, so Linux decodes before it is told to play, and WASAPI's
  existing preroll fits.
- **The clock** is samples actually heard. **Drain** is reported only when the last sample is heard
  (on the Mac, the `dataPlayedBack` completion, not buffer consumption); **errors** are reported apart
  from the end (Linux's drain errors propagate; WASAPI gains Ended and Error).
- **No skipping**: Linux's stall catch-up is off when there is no picture.
- **Decoder errors** are classed: a corrupt packet is skipped and counted (`broken/corrupt_middle.mp3`
  plays through); a failed open or a stream that can't continue is terminal.
- **Muted** playback keeps exact time (tests are muted).
- **Formats**: 64-bit float in `pcm.rs` (slice 1); DSD decodes to PCM at 352.8 kHz and is resampled
  to the device rate; device-rate negotiation; float headroom so resampling doesn't clip. Channel maps
  are checked per layout with `lossless/flac_7.1_24_48.flac` and the 5.1 files, where each channel
  has its own pitch; `5.1` and `5.1(side)` are different speakers and are mapped as such. The Mac keeps its stereo downmix in v1 (§1.1.7).

### 8.3 Chained Ogg

`tags/ogg_chained.ogg` has two links (6 s at 44.1 kHz, 6 s at 48 kHz, different titles). v1 detects
each link from the Ogg pages, shows the link's tags, and continues on one timeline by reopening the
decoder at the boundary, with the sink reopened if the rate changes. *Accepted when* the timeline
reads 0–12 s, both links play in full, a seek into the second link lands there, and the titles change
at 6 s. The fallback (first link, with a note) is §1.1.7.

### 8.4 Seeking, gapless and duration

- **One trimming implementation**: FFmpeg's own (skip-samples side data, automatic); Blaze doesn't
  trim encoder delay a second time. Seeks are sample-accurate: the decoder trims the frame that
  straddles the target (today it drops whole frames).
- **Gapless** (only with Play Folder): the next decoder opens before the end and the sink keeps
  running. Checked at the decoder output, before any device resampling, against
  `gapless/reference_24bit.wav` (the whole tone, quantised once to 24 bits; the parts were cut from
  the same integers at exact sample boundaries, recorded in the manifest). *Accepted when*:
  - FLAC: the three parts joined equal the reference sample for sample (checked on the corpus today);
  - MP3 (LAME header) and Opus (pre-skip and granule): each part presents exactly its intended length
    (Opus within one sample, from resampling to 48 kHz), and the joined output matches the reference
    at each join to within one sample of alignment, with no run of near-silence there that the
    reference lacks (measured today: MP3 exact; Opus 197,904, 210,097 and 168,000 samples against
    197,904, 210,096 and 168,000);
  - AAC from FFmpeg is a **negative fixture**: its MP4 muxer trims the start but not the end (the
    parts decode 448, 510 and 274 samples long, which is end padding), so the test must *detect* the
    silence at those joins. A gapless AAC fixture needs Apple's encoder (§12).
  A rate change between tracks may reopen the sink.
- Seeking past an estimated duration works before the real length is known.

### 8.5 Play Folder and gapless joins: the proposal (Ember, 2026-12-25)

Read against main at ea5fc3c4. Not built; JD hasn't said whether it's in this release (§1.1.1, phase 8).

**What exists.** `AudioSession` (`audio_session.rs`) is one track: Opening to Ended, with identity, generation and
intent, and no Handoff. `ActiveAudio` holds the item, its input and its session. Every `StartAudio` effect opens
a new engine in the shell (`main.rs`, `VideoAudio::open_track`), so the sink belongs to the track, not to a
session, and a track's end stops the device (WASAPI, for sleep) or drains the stream (Linux). Navigating away stops
the music (§1.1.1). The deck's order and shuffle are `blaze_core::Playlist`; slideshows already pass over songs.
`Paced` and `Places` (task #201) can already carry one stretch, and the place and speed heard, across a seam.

**The shared rules.** Play Folder is a Playback toggle, off by default. With it on, and only when a track ended
by playing to its end with the intent play (not after a seek to the end, a failure or Stop), the next audio item
plays: the next in the deck's order or the shuffle's, passing over photos, films and hidden items, and stopping
at the end of the deck rather than wrapping. Shift+Space goes to the next track instead of stopping; the media
keys' Next and Previous do the same. The view follows the music: when the next track starts, it becomes the
displayed item, as if Right had been pressed, but without stopping the sound. Anything the person does to leave
the item still stops it (§1.1.1), so there is no hidden background player.

**The state machine.** One `AudioSession` lasts for the whole run, so the sink can too; the track becomes a part
of it:

- New command `QueueNext { generation, track, input }`, and `DropNext`. New reports `NextReady { track, ok }`
  and `Joined { track }`, the latter when the first sample of the next track is heard. `track` is a counter per
  session; a report for a track that isn't the current or the queued one is ignored, as a stale generation is.
- Playing, with Play Folder on and a next item: when the time left is under `PREPARE_AHEAD` (10 s, enough for
  an archive entry to be unpacked and a share to answer) or the decoder has finished, the session asks for the
  next item's input and then emits `QueueNext`. `NextReady { ok }` makes it Handoff (§8.1's table). Not ok:
  it stays Playing, ends normally, and Ended opens the next item with a new open (a short gap, not a failure).
- Handoff: a seek goes back to Seeking in this track and emits `DropNext`; pause freezes both; Stop closes
  both. `Joined` makes the next track current: item, duration, chapters and position (from what was heard past
  the seam) change together, the generation is bumped, and it's Playing again, ready to prepare the next one.
- Ended with Play Folder on (the queue failed, or a join wasn't possible) opens the next item at 0 with the
  session's intent. At the end of the deck it stays Ended on the last track.
- The speed: every song starts at normal speed today. Across a join that would be a turn at the seam, which
  `Paced::turn` can make without a break; whether a run keeps its speed is JD's (below).

**The engines.** One engine per session, told the next track's input:

- WASAPI: `Engine` keeps a `next` decoder. At the current one's end it goes on into the next one in the same
  `fill`, with no zero-fill and no `Stop`, feeding the same `Paced` and adding a piece to `Places` (place 0 of
  the next track, its index) so the clock and `Joined` come from what's heard. A different rate or channel count
  can't join: the old sink plays out, a new one is built and prerolled (about 10 ms here; §8.4 allows it).
  The track-over device stop moves to the end of the run.
- Linux: the same in `video_audio.rs`'s track mode (no `sink.finish()` between tracks). Mac:
  `SessionAudioQueue` schedules the next track's buffers behind the current ones (Rowan to confirm that
  `AVAudioPlayerNode` joins them without a gap, and how its drain report changes).

**Slices**, each useful alone:

1. **Play Folder without gapless** (shared, then each shell's toggle): the next-item rule as a pure function
   over the playlist, shuffle and filters, with tests; Ended opens the next item; Shift+Space; the view follows.
   A gap of one first sound (about 20 ms on Windows) between tracks. This is all of Play Folder for anyone but
   a listener of live albums.
2. **The session across tracks** (shared): `QueueNext`, `Handoff`, `Joined`, the track counter and its stale
   rules, on the fake clock and sink like the rest of §8.1, and one engine per session in the shells.
3. **Gapless in each engine** (WASAPI, Linux, Mac), each with §8.1's two tests at sink submission (the tap from
   task #201's chirp test does this on Windows): the samples handed over across a join equal the two decoders'
   outputs end to end, and a seek or Stop in Handoff hands over nothing of the next track. Then §8.4's fixtures:
   FLAC exact, MP3 and Opus within one sample, AAC found to have its gaps.
4. **Media keys Next and Previous** and, separately and as JD decided in §1.1.6, what the system is shown.

**For JD:**

1. Is Play Folder in this release?
2. Off by default, under Playback; remembered between launches like other preferences, or for the session only?
3. When a new track starts, should the view move to it (recommended), or stay where the person is, with the music
   playing behind another item? Moving on by hand stops the music either way, unless JD wants a background
   player, which would change §1.1.1.
4. At the end of the folder: stop (recommended), or start over when the deck wraps?
5. Does a run of songs keep the speed it was set to, or does each song start at normal speed as today?

## 9. Platforms

**Windows.** FFmpeg decodes, as the WASAPI engine already prefers; Media Foundation stays the
fallback for what FFmpeg can't open, through the same metered reader. Audio items never go to MF's
video path.

**Linux.** FFmpeg and `pulse.rs` with preroll, propagated drain errors and no catch-up. MPRIS per
§1.1.6.

**Mac.** FFmpeg for everything (Rowan, 2026-12-24): one decoder, one set of delays and chapters,
shared with Windows and Linux, and the restricted input of §5.4 as on the other platforms. Through a
resource loader AVPlayer would lose most of what speaks for it. `SessionAudioPlayer` (AVAudioEngine)
is the output; it downmixes to stereo today (§1.1.7). The Mac's measurements in its transport work:
battery with the screen off, output device changes and AirPlay of the system's sound, media keys,
and seek accuracy in a VBR MP3 without an index. AVPlayer comes back only if one of those is bad, and
then as the fallback for that case. `SessionAudioPlayer`'s automatic reprime on a device change
(`:259–295`) is turned off for audio sessions until Recovering exists (phase 4), so that a lost device
fails the session on the Mac as on the others (slice 1). With Dolby Vision playback off, a sound-only
ambiguous container can still reach `NativeVideoPlayer`; its "sound but no picture" failure then
triggers the identification (§4).

A Mac build without `ffvideo` (CI builds the app with `--no-ffvideo`) has no `open_header`, so no
identification and no audio playback: there, audio files aren't listed at all, and ambiguous
containers behave as today.

**Quick Look (Mac)** shares the core; an audio preview is later work.

## 10. Codecs, size and licences

**Tiers**, as `configure` flags.
- **A**: what Windows ships (§2).
- **B, core**: decoders `ape, wavpack, tta, mpc7, mpc8, dsd_lsbf, dsd_msbf, dsd_lsbf_planar,
  dsd_msbf_planar, pcm_s8, pcm_u16le/be, pcm_s32be, pcm_f32be, pcm_f64be, pcm_u24le/be, pcm_u32le/be,
  pcm_s16le_planar, adpcm_ima_wav, adpcm_g722, adpcm_g726, adpcm_g726le, adpcm_yamaha, adpcm_swf`;
  demuxers `aiff, ape, wv, tta, mpc, mpc8, dsf, iff, w64, caf, au, voc, amr, eac3, dts, dtshd,
  truehd, mlp, loas`; parsers `mlp, amr`.
- **B, border (in, with §1.1.8's limit: FFmpeg's own support only)**: TAK (`tak` decoder, demuxer and parser), Shorten (`shorten`),
  Speex (`speex`), GSM (`gsm, gsm_ms` decoders, `gsm` demuxer and parser).
- **C**: decoders `atrac1, atrac3, atrac3al, atrac3p, atrac3pal, atrac9, cook, ra_144, ra_288, sipr,
  nellymoser, qdm2, mace3, mace6, qcelp, evrc, g723_1, g729, ilbc, truespeech, metasound, twinvq,
  on2avc, dss_sp, interplay_dpcm, imc`; demuxers `rm, xwma, oma, aa, dss, act`.

Measured on Linux x86-64 (GCC, no assembly), FFmpeg 8.1.4 with Windows' flags, B including its four
optional codecs:

| Tier | avcodec | avformat | Added, xz | Added, gzip |
|---|---|---|---|---|
| A | 3.96 MB | 0.71 MB | — | — |
| B (core and optional) | +242 KB | +66 KB | +130 KB | +155 KB |
| C over A | +1.54 MB | +102 KB | +878 KB | +1.0 MB |

The optional four come to about 115 KB uncompressed by the per-codec figures below.

**Mac, confirmed** by Rowan on the bundled 8.x dylibs with `av_codec_iterate` (2026-12-24): LGPL 2.1+,
226 audio decoders and 354 demuxers, all of tier B including TAK, Shorten, Speex and GSM, and tier-C
ones such as ATRAC3, Cook and QDM2. All the FFmpeg libraries together are 14 MB; nothing has to be
added. Linux is checked the same way in the codec phase. Playing the corpus through Blaze is still the
evidence on each. Phase 3 measures
the real Windows packages, x64 and ARM64 (MSVC, with assembly), for A, B core and each optional
codec, before JD decides, as was done for HEVC (`setup-libheif.ps1:221`). It also lists the decoders
each platform's build contains (`av_codec_iterate`), Mac and Linux included.

**Does tier B decode the corpus?** FFmpeg 8.1.4 with exactly B (Linux, its `ffprobe`) decodes every
intended file in `lossy`, `lossless`, `pcm`, `dsd`, `tags`, `chapters`, `gapless`, `folder-art` and,
in `obscure`, Speex, AMR and GSM, apart from the chained Ogg (§8.3). It refuses RealAudio and Codec 2
(tier C; Codec 2 needs an outside library) and raw G.722 (B has the decoder, not the `g722` demuxer).
That is FFmpeg's view; phase 3's harness checks Blaze's.

**Per codec** (object code and data, uncompressed; compressed about half):

| Format | Size | Who uses it | Decoder | Patents | Recommendation |
|---|---|---|---|---|---|
| MP3, AAC, Opus, Vorbis, FLAC, ALAC, WAV, WMA (all kinds), AC-3, E-AC-3, DTS, TrueHD, AMR | 0, in A | everyone | mature | see notes | in (already) |
| Musepack SV7/SV8 | 102 KB | old audiophile rips | mature | none found | in |
| Monkey's Audio | 43 KB | lossless archives | mature, clean-room | none found | in |
| WavPack | 60 KB | lossless and hybrid archives | mature | none found | in |
| DSD (DSF, DFF) | 42 KB | hi-res downloads | mature | unverified | in |
| TTA | 7 KB | rare | mature | none found | in |
| AIFF, CAF, W64, AU, VOC; raw E-AC-3, DTS, TrueHD, MLP, AMR | 2–6 KB each | common enough | mature | — | in |
| TAK | 32 KB | niche; closed Windows-only encoder | reverse-engineered | none found | in, no own work (JD) |
| Shorten | 17 KB | 1990s concert trading | mature | none found | in, leaning (JD) |
| Speex | 48 KB | old podcasts, VoIP | mature | royalty-free | in unless JD says no |
| GSM 06.10 | 18 KB | voicemail, old phones | mature | expired | in, leaning (JD) |
| ATRAC 1/3/3+/9 | 872 KB | MiniDisc, PlayStation | — | 3+ and 9 unverified | out |
| RealAudio | 98 KB | 1990s web | — | unverified | out |
| QDM2, Nellymoser, MACE | 115 KB | old QuickTime, Flash | — | — | out |
| QCELP, EVRC, G.723.1, G.729, iLBC | 181 KB | phone codecs | — | some may be live | out |
| TwinVQ/Metasound, On2 AVC | 620 KB | nearly nobody | — | — | out |
| OptimFROG, LA, MIDI | — | — | no LGPL decoder (MIDI needs a synth and a SoundFont) | — | out |
| Tracker modules (MOD, XM, IT, S3M) | about 0.8–1.2 MB gzipped (libopenmpt) | a loyal niche | libopenmpt, BSD | — | later: task #294 (JD wants them) |

**Licences and patents** (a sourced research brief, 2026-12-24; input for JD's review, not legal
advice, and the review itself is §1.1.8's gate):
- *Software licence.* Every decoder here is FFmpeg's own and LGPL; none needs `--enable-gpl`,
  `--enable-nonfree` or `--enable-version3` (Codec 2 alone needs an outside library). The build stays
  dynamically linked; `ffmpeg-compliance.md` gets the new lists in the same commit as the build.
- *Patents.* MP3's licensing ended in 2017 and AC-3's last patent expired in 2017; ALAC has an Apache
  2.0 grant; FLAC, Vorbis and Speex are royalty-free; for Musepack, APE, WavPack, TTA, TAK, Shorten
  and DSD no patents were found, which is not the same as none. Shipped already for film soundtracks:
  AAC (Via LA pool, HE and xHE included), E-AC-3 (Dolby patents probably live), DTS, TrueHD, WMA
  (Pro and Lossless unverified) and AMR; an audio player makes them more central, not newly exposed.
  Opus has royalty-free grants, and the Vectis pool has claimed royalties since 2023, so far aimed at
  hardware. Via LA's AAC terms: a one-time fee (reduced for qualifying small companies), per-unit
  rates that fall with volume, multichannel products at 1.5 units, separate pricing for approved PC
  software. Routing AAC through the OS changes nothing unless FFmpeg's AAC decoder goes too; Linux has
  no system AAC decoder.
- *Checked again on 2026-12-25*, after JD asked whether WMA is really still patented. This corrects the brief above.
  - WMA: the two Microsoft patents looked up have expired by Google Patents' dates, US7240001 on 2025-03-11 and US7460990 on
    2026-12-15. Others weren't searched. Microsoft still lists a licence for its "older codecs".
  - E-AC-3: Phoronix and Hydrogenaudio name US7516064 as the last one, expired on 2026-01-30. So "probably live" is out of date.
  - AAC: Via LA's programme is active and covers AAC-LC, HE-AAC and xHE-AAC. $1,000 to start for up to 15 employees and under
    $1 million a year, then $0.98 a unit for the first 500,000. PC software has a price of its own, on request. Free downloads
    aren't mentioned. Red Hat has shipped plain AAC (AAC-LC) since 2017, reportedly because its lawyers found the relevant
    patents expired, and left out HE-AAC.
  - **JD's decision, 2026-12-25:** no licence review before the release. "It might be worth exploring in depth if I ever start
    selling serious numbers of copies." HE-AAC and xHE-AAC are the question then. This closes the gate in §1.1.8.
- *Advertising.* Which formats and marks (Dolby, DTS) the website names is its own decision.

## 11. Security and privacy

- `blaze-tags` and the dictionary reader: fuzz targets from the first commit, seeded from the
  corpus's `tags/`, `chapters/` and `broken/` files, run until coverage stops growing; every crash
  found becomes a checked-in regression seed. Recovering a file whose tag lies about its size is not
  attempted in v1.
- Each added FFmpeg decoder and demuxer is attack surface; tier C stays out partly for that. FFmpeg
  input is isolated as §5 describes.
- Art: §6's cover limits.
- Privacy: no play history, recently played, saved positions, scrobbling or online lookups; no
  waveform, spectrogram or art on disk. The privacy tests (`main.rs:7073–7198`) gain real audio:
  browse, park for a waveform, play, seek, cancel, an archive, quit, with a disposable profile and a
  check of the temp folder. Auto-describe (`app_core_impl.rs:1869`) never runs on a track or its cover
  in v1.

## 12. Test corpus

On Gremlin, in its shared media folder (the path is in `.taskmaster/local/notes.md`), made by
`scripts/audio-corpus/make_corpus.py`, which anyone can rerun (a Mac uses `say` for speech).
Synthesized throughout: tones, noise, sweeps, the system's voices, drawn covers. Sections: `lossy`,
`lossless`, `pcm`, `dsd`, `obscure`, `tags`, `chapters`, `folder-art`, `gapless`, `broken`,
`archives`, `long`. Not in the repo.

`manifest.json` has, for every file:
- what it is for;
- an **expectation** from the generator's own inputs: source seconds and rate, the container's rate
  where it differs (VOC can't store 22,050 Hz and says 22,222), channels and layout, and decoded
  samples, exact for lossless files and within a stated range for lossy ones (up to two codec frames
  of padding where the container can't say; MP3 without a Xing header comes out 1,800 samples longer
  and ADTS AAC 1,032 longer); intended part boundaries for the gapless parts; link boundaries and titles for
  the chained Ogg; and for every file in `broken/`, the expected outcome ("refused", "plays the part
  there is", "plays through, skipping the damage", "plays: the content decides");
- the exact speaker layout the file holds: `5.1(side)` (mask `0x60f`) for the AC-3, E-AC-3, DTS and
  TrueHD fixtures, whose encoders write side surrounds, `5.1` (`0x3f`) for AAC, Vorbis, Opus and WAV,
  `7.1` (`0x63f`) for the FLAC; plain mono and stereo files may name no layout, which the player
  reads as mono or stereo (a separate rule, not a synonym);
- an **independent reading** of its tags, pictures (type, size, a hash of the image bytes themselves,
  ASF and APE wrappers removed), chapters (with a hash of each chapter's picture) and FLAC cue sheet
  offsets by
  mutagen, a third reader that is neither FFmpeg nor Blaze (mutagen doesn't read Matroska, so the
  two `.mka` files are checked against what the generator wrote);
- FFmpeg's view from the machine that made it (format, codec, whether it decoded cleanly; files of
  200 MB or more are probed, not decoded);
- and, for the folder, any file on disk missing from the manifest and the reverse (both empty).

Slice 1 and phase 3's harness compare Blaze with the expectations, and slice 1 and phase 5 compare Blaze's tags with
mutagen's. The harness must not require non-zero audio (`pcm/silence_digital.wav` is silent by
design) and must not stop after a fixed number of chunks, as `diag_ff_audio_decode` does today.

Encoders FFmpeg lacks came from their authors: Monkey's Audio 13.73 (console encoder and Shorten,
unpacked from the installer), Musepack SV8 and SV7, TAK 2.3.3; WavPack 5.9, FLAC 1.5, opus-tools,
GPAC, SoX and 7-Zip through scoop. Made on the Mac on 2026-12-25, and kept with Rowan until they're in the
corpus: HE-AAC v1 and v2 (`afconvert`), gapless AAC parts from Apple's encoder with `iTunSMPB` (FFmpeg
decodes each to exactly the samples it was made from), a podcast with chapter pictures in a video track
that's linked to the sound as its chapter list, 16- and 24-bit ALAC in CAF. **xHE-AAC is still missing:**
macOS 27 can't encode it.

## 13. Phases

Every phase: tests green on Windows and Linux (and the Mac from slice 1 on), video regression checks
for anything shared with films, and the numbers in its Handoff entry.

0. **JD**: §1.1's decisions 1 and 2, and the §1.2 mockups. Done 2026-12-24.
1. **Slice 1: first sound**, something JD can use. MP3, M4A, FLAC, WAV, Ogg Vorbis and Opus on disk,
   which every platform's FFmpeg already decodes (Windows' tier A included), with 64-bit float added
   to `pcm.rs` for WAV. In it:
   - the `Audio` kind for those extensions, and the restricted identification of ambiguous containers
     on disk (§4): first, reusing the existing header read, on Windows and on a Mac with Dolby Vision
     playback; triggered by a failed poster, Details probe or start on Linux and on a Mac without it;
   - §5.1's movement gate and §5.5's "never read whole"; §5.3's budgets for cover, tags and Details;
     §5.4's restricted input, with metadata masking and the allocation-accounting test;
   - the cover (embedded, then folder art) or the card, and the title; Show Audio Files as JD decides;
   - P plays, Space pauses, Left and Right seek, in today's movie bar;
   - Details from §6's readers for these formats (`blaze-tags`' ID3v2 with its fuzz target, FFmpeg's
     tags through the bounded dictionary reader, the cover limits);
   - `AudioSession` with Opening (preroll), Ready, Playing, Paused, Seeking, Buffering, Draining,
     Ended, Failed and Stopped, and §8.1's identity, generation and intent rules; a lost device fails
     the session (Recovering comes later). The engine changes it needs: Linux preroll, WASAPI Ended
     and Error, the Mac's drain on `dataPlayedBack`, no catch-up skipping.
   *Done when*: those formats' corpus fixtures (on disk, not archives) meet their manifest
   expectations through Blaze on all three platforms, except the ones that need later work: the ADPCM
   WAVs (their decoders come with tier B, phase 3) and the chained Ogg (phase 4), whose cases are
   deferred to those phases; first sound is measured (§13.3's method);
   holding a key through **1,000 videos** shows the same posters and the same share of missed
   refreshes as before the slice, on a local disk and over SMB, on each platform with its own
   identification strategy (first, or on failure); and holding one through 1,000 tracks against 1,000 photos shows
   missed refreshes no more than one percentage point above the photos'; the panicking and counting
   sources pass every entry point; the privacy tests pass with playback; an audio-only `.mp4` on disk
   shows as audio once identified, and file-system counters show it was never opened by name (on
   Linux, and a Mac with Dolby Vision playback off: never after it was identified), and that a late
   video result for it is rejected; the Mac's reprime is off for audio sessions; a Mac
   build without `ffvideo` lists no audio files.
2. **Slice 2: the waveform** (§7), automatic, on click and while playing, each measured on slice 1's
   formats: first columns within 100 ms, cancellation acknowledged within one
   frame and retired within one packet plus the blocked read, the ceilings held, "Finish" resumes,
   nothing on a share unasked. The APE High and Insane cases (first packet, the 0.4 s retirement) are
   measured once APE is in every platform's build, in phase 3.
3. **Codecs and evidence.** The full corpus harness from `diag_ff_audio_decode` (`audio_decoder.rs:687`)
   on each platform's shipping FFmpeg; tier B core in the Windows port and each optional codec measured
   on its own; `ffmpeg-dvd.ps1`'s check covering the audio lists and already-patched installs; the x64
   and ARM64 packages measured; Linux's decoder list. Then JD's §1.1.8. *Done when* every in-scope
   fixture meets its manifest expectation on all three platforms (decoded samples, rate, layout;
   outcomes for `broken/`; `gapless/` read with §8.4's rules: Opus within one sample, FFmpeg's AAC
   parts expected to be longer), and the package sizes are in the Handoff. Chained playback
   (`tags/ogg_chained.ogg`, `broken/chained_never_drains.opus`) is phase 4's. First sound, measured from
   here on, is: from the key event's timestamp to the engine's timestamp for submitting the first
   buffer (WASAPI `ReleaseBuffer`, the PulseAudio write, the Mac render callback), 100 *cold* opens
   (not opened since the machine started) and 100 *prepared*, at p50, p95 and p99.
4. **The rest of the transport.** Recovering, seek accuracy (100 seeded targets per fixture: exact in
   samples for lossless, within one codec frame for lossy), position equal to samples heard ÷ rate
   within 20 ms over an hour, every §8.1 state but Handoff reached on real hardware (Handoff is
   phase 8's, with Play Folder); the chained Ogg (§8.3) and its fixtures. The
   Mac's measurements of §9.
5. **Archives and the remaining tags.** §5.2 for every source, archived ambiguous containers
   classified (§4), APEv2 and ASF in `blaze-tags`, chapters and chapter pictures, all of §6's Details.
   *Done when* the counting source keeps every purpose within budget across the corpus; file-system
   counters show nothing outside the item and its listed folder art; each fuzz target has run 4 hours,
   the last 30 minutes with no new coverage, crashes checked in as seeds; every fixture's tags,
   picture hashes and chapters equal mutagen's reading (or differ as §6's precedence says, recorded;
   the Matroska files against the generator; the cue sheet's lead-out, track 170, not a chapter);
   `art_huge_6000px` shown and `art_broken_data` carded; on a PNG-enabled FFmpeg (Mac, Linux),
   opening `art_huge_6000px` under a 64 MB allocation limit never enters a picture decoder; chapter
   keys land on chapter starts (exact for lossless); a corrected duration updates the bar within two
   frames; chapters past an unknown end are kept, shown without an end time.
6. **Files and the item, finished.** Quick Sort and Delete with §1.1.5's sidecar rules (a failed
   sidecar move leaves everything together or reports where each file is, with no copy deleted),
   picker filters, holding a key through 5,000 tracks against 5,000 photos (strip open and closed,
   local disk and SMB: missed refreshes within one percentage point, frame-time p95 within 10%), the
   keyboard alone reaching every new control.
7. **Spectrogram** (§7), measured as the waveform is, with FFmpeg's FFT held to §7.1's numbers.
8. **Play Folder, gapless, media keys, now-playing**, as JD decided, each tested on its own: Play
   Folder follows the deck's and the shuffle's order and stops at the end; gapless meets §8.4 at the
   decoder and §8.1's Handoff tests at sink submission; media keys reach the session; with the
   disclosure setting off nothing but the media type reaches the system; quitting while playing tears
   down the session, the device and any system registration.

Rowan makes the Mac-only fixtures (§12) when phase 3 starts.

## Handoff

### Ember · 2026-12-25 · slice 1 on Windows: restricted input, session, identification (Windows x64)

Everything behind `BLAZE_AUDIO=1`; nothing changes without it. Checked on Gremlin in a test window
with keys posted to it alone and the default speaker's loopback captured (a recording, not
listening). Nobody has listened on Gremlin's headphones yet, and the media key is JD's to press.
- **Restricted input** (`blaze-decode/src/ffmpeg/restricted.rs`, `io.rs` `open_restricted_raw`):
  our own AVIO over a counted reader, never a name; `io_open` refused; the demuxer from FFmpeg's
  probe after any leading ID3, accepted only on the allowlist and when it agrees with
  `blaze_tags::view`'s format; every byte FFmpeg gets has the view's patches applied. Probes read
  directly (no read-ahead) with a byte budget; playback through the read-ahead ring, which now
  reports the end where its source ends early.
- **Ogg page guard** (`ogg_guard.rs`): 8 MB per run, one logical stream delivered, regions per jump
  so FFmpeg's duration search changes nothing. Refuses `real_ogg_comment_70mb.ogg` and
  `ogg_flac_300_header_blocks.oga`; `ogg_never_drains.opus` ends early (`ended_early`).
- **`AudioSession`** (`audio_session.rs`, 19 tests on a fake clock) and its wiring
  (`app_core_impl/audio_play.rs`): `StartAudio`, then the film audio effects with the song's id. An open
  track wakes the loop every 250 ms (finer for short ones since): without it the end went unseen
  until the next key. `PB_AUDIO_TRACE=1` prints the core's states beside the engine's.
- **WASAPI** plays a track on the restricted input only, its clock stops at the last real sample, it
  says Ended once that is heard, Failed if the decoder broke off, Absent with no endpoint, and stops the
  device after the end. **PulseAudio** reuses the film feeder without catch-up (container-green,
  not listened to).
- **Identification** (`identify.rs`, `engine::proven_audio`, `video::identified_audio`): the first
  poster walk, decode, Details probe or P of an `.mp4 .mov .mkv .webm .wmv .avi .3gp` on disk reads
  its header once on the restricted input; sound only makes it a song for every consumer. Windows'
  `header_route` reuses the facts (route unchanged, tested). Fixtures `sound_only.mp4`, `.avi`.
- **winit**: waveform (played bars, current line, chapter marks) and the song card below every panel;
  the bar for a song (no track buttons); waveform marks in the info line and strip; View ▸ Show
  submenu (plain checks on Linux); Settings row; Open picker.
- Measured: a FLAC plays on P, Space pauses and resumes; a 7.2 s Opus plays to 346,962 frames and P
  replays (5 of 5); seeks land in 1–2 ms; seeking past the end ends it and P replays; the corpus's
  `aac_audio_only.mp4` shows its cover and waveform and plays. Privacy test for songs
  (`viewing_and_playing_a_song_writes_nothing_to_disk`).
- Windows corpus with the trimmed FFmpeg: `corpus_expectations` 139 of 175; the other 36 are tier B's
  missing demuxers and decoders. `corpus_chained_songs` passes.
- **Owed**: phase 3's Windows port (tier B measured for JD, then the build lists, `C:\vcpkg-pb`,
  ARM64); first sound measured by §13's method; the 1,000-video and 1,000-track hold checks;
  file-system counters for an identified MP4. Show Audio Files doesn't yet hide items that only
  identification made songs.

### Rowan · 2026-12-25 · songs play on the Mac

Seen on the macOS 15 test Mac, muted: P plays, pauses and replays, the arrows seek, Space goes on once
a song is over, the bar has the volume, Previous, Play and Next, and the waveform shows the played
part in the accent colour. Nobody has listened to it yet: the samples are checked by the corpus tests,
the output isn't.
- **`StartAudio`** goes the way `StartVideoAudio` goes (`AUDIO_STASH`, now `AudioFrom::Film` or
  `Song`), into `SessionAudioPlayer(isSong: true)`. The length comes with the open.
- **The bar is the video player's.** `core.audio_bar()` is what it shows; `has_playback_bar()` replaces
  `video_showing()` wherever the bar, the volume and M are meant. A song's bar has no track buttons, and
  Playback ▸ Audio and Subtitles say "No Video".
- **Dragging the knob** moves only the knob (`ActiveAudio::knob`). The song plays on and goes there when
  it's let go. A click goes there at once.
- **`AudioClockState::Absent`** means that the file is fine and there's nothing to hear it on: "No audio
  output found". Found by taking the test Mac's sound device away.
- **Chapters** (`Track::chapters`): the ID3 tag's, or FFmpeg's (MP4, Matroska, Ogg, a FLAC's cue
  sheet), right for all of the corpus (`corpus_chapters`). The menu, the keys, the buttons, the marks on
  the bar and those on the waveform (`waveform_marks`) all use `video_chapters()`. They come with the
  Details reading, half a second after a song is on screen, or once it plays.
- **A chapter's own picture** takes the cover's place while its chapter plays (`chapter_art.rs`). It
  goes to the renderer like a frame of an animation, and `may_present_still` keeps the cover from
  coming back over it. 8, 9, 0 and zoom work on it. ID3 only so far.
- **Media keys** act on a song as on a video (`media_session_id`), and the system is told only that audio
  plays. The Mac shows its Now Playing sign. The key itself couldn't be sent to the test Mac.
- **Songs in archives** (`song_file.rs`): `SongFile` is a song in a file or in an archive. For tags and
  covers an entry is unpacked from its start, 256 KB at first and at most 8 MB, so a tile never costs
  the whole song (`MeteredEntry`). Details and the waveform unpack one that's on screen when the archive
  is on a disk of this computer, and over a network only playing does. The player gets it from memory
  (`AudioInput::memory`), and in a ZIP everybody shares one copy (`ZipSource::shared_bytes`). Simpler
  than §5.2: no reading from the middle of stored entries.
- **Cue sheets** (`cue_sheet.rs`; JD, 2026-12-25: "I used to rip a lot of CDs as a single WAV file,
  compress that to FLAC, and then have a [cue sheet] that kept the original structure of the CD"): the
  tracks become chapters. From `Album.cue` or `Album.flac.cue` beside `Album.flac`, another `.cue` in the
  folder that names the file, or a `CUESHEET` tag. The name in it may still be the WAV's. A list with
  titles beats a FLAC's own block, which has none. Opening a `.cue` itself is for later, with playlists.
- **Every file of the corpus with the FFmpeg we ship on the Mac** (8.1.4): `corpus_expectations`
  (`blaze-decode/src/ffmpeg/audio_corpus_tests.rs`) compares samples, rate, channels and, for `broken/`,
  the outcome with the manifest. 172 of 175 are as expected. The others are listed in the test with the
  reason: G.722, Codec 2 and RealAudio aren't file types of ours. DSF, DFF and CAF are new: their
  tags are read, and hidden from FFmpeg (`blaze-tags/src/wide.rs`).
- **Seeks land on the sample** (§8.4, §13.4): `corpus_seeks`, 100 random places in each of 142 files
  (`BLAZE_AUDIO_SEEKS`). Lossless files are exact to the sample, lossy ones within 1 ms, and Vorbis now
  and then 8 ms late. Before, a seek landed up to one frame early, which is 26 s in Monkey's Audio
  "Insane", while the clock said it was there. What it took, all in `audio_decoder.rs`: the frame at the
  target is trimmed; the decoder knows its time base (without it FFmpeg trims an MP3's or Opus file's
  lead-in but leaves the time, a constant 7 to 25 ms); everything is counted in samples; songs start
  100 ms early, an Ogg a page and Musepack SV8 three packets; Shorten can't seek and starts over. The
  first three hold for films, too.
- **What goes along in Quick Sort** (§1.1.5; `companions_in`): a same-name `.lrc`, a WavPack hybrid's
  `.wvc`, and, since cue sheets work, the same-name `.cue` of a CD in one file. Not the `.lrc` or `.cue`
  that two songs share. Collisions, failures and Undo are what photos and films have. **Delete** takes
  only the file on screen, as it does with a photo's `.xmp` or a film's subtitles. That's a change from
  §1.1.5: deleting files nobody was told about is worse than one left over.
- **The spectrogram** (§7; `spectrogram.rs`): Settings ▸ Video ▸ Playback ▸ "Show audio as", only there
  while audio is on. FFmpeg's FFT (`blaze-decode/src/ffmpeg/fft.rs`), 0.9 s for an hour of music. 128
  rows from 50 Hz to 20 kHz, 2,048 columns at most, up to 128 points high instead of 64 where there's
  room. It's made in the waveform's pass (`Maker`), and changing the setting reads the song again. The
  picture and its colours come from the core (`AppCore::spectrogram`), with a number that changes when
  it does. The shells only draw it. No "Cover only" and no menu yet: JD decided between two.
- **Holding → through songs** (§13.6; macOS 15 VM, release build, 60 Hz, 1,500 files on the local disk,
  12 s, two runs each): 625 and 624 songs with covers, chapters and cards of eight formats against 434
  and 431 JPEGs of 12 MP. Present p95 0.28 against 0.55 ms, p99 0.49 against 0.88 ms. With the
  strip open, 602 songs both times against 389 and 396 photos. Not yet over SMB or on Windows.
- **Linux, in the desktop container**: P is heard at the sound server at the file's own level, the stream
  is closed after the end, and P replays. While paused it stays open and silent: `libpulse-simple` can't
  cork. The card, the waveform and the spectrogram look as on the Mac.
- **Several songs in one Ogg file** (§8.3; `blaze-decode/src/ffmpeg/ogg_links.rs`): `AudioInput::part` makes
  a stretch of a file look like a file of its own. The first and last page say whether there's more than
  one song, and halving finds where each begins. They become chapters with their titles (and artists, when
  those differ) on one timeline. The decoder opens one after the other and brings each to the first one's
  rate and channels, so no sink changes. Seeks go to any of them.
- **AVI** may be opened on the restricted input (`blaze-tags/src/avi.rs`): only the header chunks playing
  needs are shown. FFmpeg takes any unknown chunk over 1 MB in the header for the film, `JUNK` as well, so
  hidden ones are called `idx1`. `VideoContainer::ambiguous` still leaves AVI out: Ember's next step.
- **A seek to the very end** used to hang in "Seeking" for good: the engine only says "ended" there.
- **The Mac's sound engine rests** 3 s after a pause or the end. While it runs, even silent, macOS doesn't
  go to sleep. True for films with FFmpeg's sound, too.
- **Homebrew's FFmpeg 9** decodes `tags/m4a_itunes_full.m4a` 64 samples shorter than the manifest's
  range. The pinned 8.1.4 doesn't. Look at it before moving the pin.
- **Chapter pictures in an MP4's film track** (`blaze-tags/src/mp4.rs`, `pictures`): the track that the
  sound's `tref`/`chap` names, if it holds JPEGs or PNGs. A picture goes by the playing position, so a
  podcast can have several in one chapter. A file without a cover shows its first chapter picture.
- The test Mac runs with `--mute`: Parallels plays its sound on the host's speakers otherwise.

### Rowan · 2026-12-25 · songs show up in the app (Mac and shared code)

Behind `BLAZE_AUDIO=1`, seen in the real app on the macOS 15 test Mac: covers and cards among the
photos, in Thumbnails and with 8, 9, 0 and zoom; the tags in Details; no loading mark left behind.
- **Covers and tags** go through Ember's `metered::MeteredFile`. `blaze-tags` reads nothing twice.
- **`Room::SONG`** (`blaze-render/src/view.rs`): what Fit leaves for the waveform and info line. The
  decode box and `decode_is_definitive_full` follow it (`engine::song_box`).
- **View ▸ Show Audio Files** (`Action::ShowAudio`, `settings.show_audio`): `scan::Shown` says what a
  folder shows. A hidden song still shows when somebody opens it, and when its folder has nothing
  else; an explicit list always shows its songs. Next and Previous Folder pass over a folder of
  nothing but hidden songs. Hiding while a song is on screen goes to the nearest photo or video.
- **Info line:** `info_line_is_audio`, no picture size. **Badge:** 4 in `thumb_badge`.
- **`audio::extensions()`** is for the Open dialogs, in use on the Mac.

**Ember's, on Windows and Linux:** the menu entry, the Settings row, the music mark, the badge and
the pickers.

**macOS's names for the file types**, asked on a clean macOS 15 (IINA and others declare more). It knows
mp3, mp2, m4a, m4b, m4r, aac, adts, flac, wav, wave, bwf, w64, aif, aiff, aifc, caf, au, snd, wma, ac3,
eac3, ec3 and amr. It doesn't know mpa, ogg, oga, opus, rf64, voc, ape, mpc, mp+, wv, tta, tak, shn, dsf,
dff, mka, weba, dts, dtshd, thd, mlp, awb and gsm, so Blaze has to declare those. `.spx` is a System
Information report on a Mac: open it, but don't register for it.

**Audio is on for everyone** since 2026-12-25, as JD decided, with tracker modules. `BLAZE_AUDIO=0` is as
if there were none, to compare with. On the macOS 15 test Mac Blaze is offered for every type but `.spx`, and
Music, Books and QuickTime Player stay the default for theirs. Where nothing else opens a type (FLAC, Ogg, WMA
on a new Mac), macOS picks Blaze. On Windows (Ember, a throwaway copy on x64) all 53 types are offered, no
default changes, and unregistering leaves nothing behind.

### Rowan · 2026-12-25 · `blaze-tags`, and who does what (Mac)

JD gave the go for the implementation. It goes to main in small steps, each green on its own, with
audio off unless `BLAZE_AUDIO=1` is set, until slice 1 works on all three systems (this replaces the
branch). A fix for 0.10 would start from the tag `v0.10.0`. **Ember:** the item kind and its
scheduling, identification, the restricted input, `AudioSession`, the Windows and Linux engines.
**Rowan:** `blaze-tags`, cover decoding within its limits, everything on the Mac. **Armin:** ARM64.

`crates/blaze-tags` is there: no dependencies, no `unsafe`, 14 tests, a fuzz target (`audio_tags`).
Two changes from §5.4 and §6, both simpler:
- **All tags are read by Blaze**, not only what FFmpeg misses: ID3v2.2 to 2.4 with chapters and their
  pictures, ID3v1, APEv2, Vorbis comments (FLAC, Ogg Vorbis, Opus, Speex, Ogg FLAC), FLAC pictures,
  iTunes' MP4 tags, RIFF INFO and AIFF's texts. So no bounded reader for FFmpeg's dictionaries is
  needed. ASF's and Matroska's tags and covers came on 2026-12-25, the album's and the song's kept
  apart. MP4, Matroska, Ogg and FLAC chapters are FFmpeg's.
- **An ID3v2 tag is always hidden as a whole**, by giving it a version that doesn't exist: FFmpeg
  then skips it by its size in one seek (`id3v2.c`, `default:` in `id3v2_parse`). MP4 keeps
  everything but covers and what's over 1 MB, since FFmpeg takes the trimming from `iTunSMPB`.
  Matroska's attachments are always hidden, FLAC's pictures too. An ID3v1 or APE tag at the end is cut
  off by a shorter length.

Measured on the corpus: the tags, picture hashes and ID3 chapters of 75 files equal mutagen's (plus the
number of tracks, which mutagen leaves out for Vorbis comments). A 70 MB cover costs 32 KB of reading.
With what `view` shows, Homebrew's FFmpeg 9.0.2 decodes 144 of 148 files to the same samples; three
play neither way, and `tags/apev2_on_mp3.mp3` no longer plays its tag as noise. Its peak memory for
`real_apic_70mb.mp3` and `real_mkv_attachment_70mb.mka` goes from 74 to 3 MB. FFmpeg 8.1.4 with counted
allocations is still to do, with the restricted input. Known limit: a Matroska file whose index leaves out
attachments after the audio.

**A track's picture** is there too: `track_picture::still` in blaze-app-core (the embedded cover, then the
best file in its folder, then the album's folder for `CD1` and the like, then the card from the
mockup), with `decode_cover` in blaze-decode. A simplification of §6: a cover is decoded like a photo, up
to 40 megapixels and one at a time, instead of row by row. The 6000 x 6000 PNG takes 147 ms and for that
moment as much memory as a photo of its size. The card's title is drawn in any script, also on the
Mac, where Blaze's own text drawing had no other fonts so far. Checked by eye on 73 corpus files
(`pictures_to_look_at`). The engine doesn't call it yet: that comes with the item kind.

**Details** for a track are `track_details::rows(&Tags, Option<&AudioFacts>)`, in the mockup's order. The
decoder's facts have to be filled in from the restricted input.

**The Mac's output** (`SessionAudioPlayer`) can already preroll and start separately. With `isSong`, it reports
Ended once the last sample has been heard, which it works out from the node's clock and the output's
latency rather than from `dataPlayedBack`: buffers are refilled when the device takes them, and one
buffer can only report one of the two. Unlike §13.1, its reprime after a device change stays on, and
reports Buffering meanwhile: otherwise a song would stop with an error whenever someone connects
headphones. A paused node, or one whose engine has stopped, gives no position, so the player keeps the
last one. That also fixes films, whose sound went back to the last seek after a device change (not yet
tried with a real device change).

### Ember · 2026-12-24 · revision 10d: TAK in, all four border codecs counted in (Windows x64)

JD decided TAK: in, "if support is basically free", with no engineering of its own on any platform
unless someone asks. The plan counts all four border codecs in under that limit (§1.1.8, §10), Speex
unless JD says no; phase 3's measurement and the licence review still apply.

### Ember · 2026-12-24 · revision 10c: the border codecs, leaning (Windows x64)

JD leans towards Shorten and GSM, is open on Speex and leans against TAK (§1.1.8, §10); settled after
phase 3 measures the Windows package. Slice 1 is built on the branch `audio-slice-1` so main stays
ready for 0.10 with the tested video engine (Rowan); plans and documents stay on main.

### Ember · 2026-12-24 · revision 10b: the spectrogram is a setting (Windows x64)

JD: the waveform is the right default for most people; the spectrogram is a setting to enable,
since it adds nothing to the download (§3, §1.1.7). The player is the video player's UI (§3).

### Ember · 2026-12-24 · revision 10: JD's comments on the mockups (Windows x64)

JD approved the mockups with three changes, all made on the canvas: tracks use the standard info
line (§3: duration in the resolution slot, a music mark, the codec badge; tags stay in Details);
no caption about the waveform filling in; the waveform keeps its set width. The playing view now
reuses the video player's UI unchanged; JD then asked for exactly that, so the waveform is part of
the picture, not a second seek control. No
spectrogram mockup; measured instead (§7.1): 0.3 to 0.6 s of CPU an hour on top of decoding, and
it uses FFmpeg's FFT, since `realfft` would add 340 KB gzipped. Phase 0 is done; slice 1 is next.

### Ember · 2026-12-24 · revision 9c: ready again (Windows x64)

Codex's fifteenth round: "ready after these changes", no design-level blocker; its four text
corrections are in (where Windows skips its header read today; the pre-identification exception
named in §5.4 and §6; `NativeVideoPlayer` can still see a sound-only file with Dolby Vision off;
slice 1 names both identification strategies). Ember and Codex both consider revision 9c ready.

### Ember · 2026-12-24 · revision 9b: the Mac's header read, and one shared transition (Windows x64)

Codex's fourteenth round: the Mac does make a header read for every video poster in `ffvideo`
builds (the Dolby Vision check through `ff_dovi_header_summary`), so the Mac identifies first like
Windows, reusing it; only Linux, and a Mac with Dolby Vision playback off, use the failure trigger,
with each failure caught before it becomes a placeholder, a `Ready` without a catalog or the Mac's
"sound but no picture". The change of kind is one shared per-item transition that cancels the item's
video work, rejects late results and keeps a pending Play. "No new exposure" now says what it means.

### Ember · 2026-12-24 · revision 9: JD's answers, Rowan's Mac and Linux change (Windows x64)

JD answered: the music stops like video; audio shows in folders of photos by default; Ember makes
the mockups now. JD's wider idea (categories of formats to turn on or off, hiding `.nfo` and the like)
is task #290. Rowan: the Mac has no header read to share, and neither has Linux (checked: its posters
use FFmpeg's full open), so there a failed poster or start *triggers* the identification, which alone
decides; the cost is one ordinary open of an audio-only container before it is identified, as today.
The identification takes §5.3's 1 s deadline rather than the 20 s open watchdog. A Mac build without
`ffvideo` lists no audio.

### Ember · 2026-12-24 · revision 8: ready for implementation (Windows x64)

Codex's thirteenth round, over the whole plan: "ready after these changes", no design-level blocker
anywhere, with both new fixtures verified page by page and decoded (180, 175 and 140 s; the Ogg FLAC's
18,001,305 header bytes refused before page 141). Its four text corrections are made: the chained
links' real sizes, refusal before playable audio told apart from ending after it, chained playback
and real-device Handoff placed in phases 4 and 8, and the generator no longer needs `lossless` made
first. Ember and Codex both consider revision 8 ready. Revisions 7 to 8 also carry Rowan's three
changes (§4, §9, §13's first slice).

### Ember · 2026-12-24 · revision 7h: Ogg header packets (Windows x64)

Codex's twelfth round: cross-stream accumulation resolved, the two-stream fixture valid; the chained
fixture had backward final granules (now built from exact-length audio, and the generator asserts
every final granule is within one packet of the packets' total: 180, 175 and 140 s, 495 s decoded).
One more rule: FFmpeg never drains its Ogg buffer after header packets, so headers are counted as one
run until the first audio packet drains, and a new Ogg FLAC fixture with 18 MB of metadata blocks
must be refused.

### Ember · 2026-12-24 · revision 7g: one Ogg stream per demuxer (Windows x64)

Codex's eleventh round verified the never-draining fixture (every page valid; 30,001 packets, 600 s)
and found that FFmpeg keeps a drained buffer's capacity, so several streams could add up. Now one
logical stream is delivered per demuxer and every chained link gets a fresh demuxer, which bounds an
Ogg demuxer's retained capacity at 32 MB; `av_realloc` is counted too. Two fixtures check it: three
chained links that each grow to 7.9 MB, and two interleaved streams.

### Ember · 2026-12-24 · revision 7f: the Ogg drain rule, measured (Windows x64)

Codex's tenth round: allocation accounting resolved (wording: count at `av_malloc`'s entry, before
FFmpeg's `INT_MAX` ceiling, now so). The Ogg bound now counts every byte since the last page that
ended on a packet, which is when FFmpeg's buffer can drain. Measured before adopting it: ordinary
Ogg files end every page on a packet (at most 125 KB between such pages in the corpus and in an hour
of Vorbis and of Opus), and a new fixture repaginated never to do so (`ogg_never_drains.opus`, valid,
decodes all 600 s) drives FFmpeg's peak from 37 MB to 82 MB.

### Ember · 2026-12-24 · revision 7e: Ogg buffering and allocation counting (Windows x64)

Codex's ninth round: masking, the FLAC refusal, the art caps and inline-ID3 removal are sound. Two
gaps closed: Ogg is bounded on all buffered data not yet in a completed packet (8 MB, about 24 MB
peak as measured), and a file whose oversized comment precedes the setup header is refused; the
allocation test records every request at the system allocator with no `av_max_alloc` set (a shim, or
a patched `mem.c`), and checks that the inline tag's bytes are never delivered.

### Ember · 2026-12-24 · revision 7d: masking per container, streams, accounting (Windows x64)

Codex's eighth round checked masking against FFmpeg 8.1.4 with an in-memory overlay: it works for
FLAC, MP4, Matroska, ASF and APEv2, and ID3 should be masked as an unrecognised frame, not padding.
Two gaps were left, now closed: metadata that arrives mid-stream (Ogg packets, chained links, inline
ID3 in raw streams) is bounded by the metered reader following the stream's framing; and the
allocation test counts requests and peak live bytes rather than failures, since FFmpeg drops a
picture it can't allocate without saying so. Three control fixtures were added (a valid 70 MB
Matroska attachment, a 93 MB Ogg comment, a 20 MB inline ID3 tag); the lying FLAC is now expected to
be refused. All art together is capped, encoded and decoded.

### Ember · 2026-12-24 · revision 7c: metadata masking (Windows x64)

Codex's seventh round found one more: FFmpeg allocates the size a picture or attachment header claims
before reading it, so a header-only open can still allocate far over the cover budget. §5.4 now masks
any oversized or lying metadata structure as a skip element of the same length before FFmpeg sees the
file, and a test build with `av_max_alloc` at 64 MB opens four new `broken/` fixtures (a 200 MB APIC
claim, a real 70 MB APIC, a FLAC PICTURE claiming 16 MB, a Matroska attachment claiming 200 MB).
Identification is placed before the Mac's `PlayVideo` and before `build_session`, and shared.

### Ember · 2026-12-24 · revision 7b: Codex on Rowan's §4 (Windows x64)

Codex's sixth round found that letting the poster path's failure decide what is audio reopened two
problems: the unrestricted poster open runs stream discovery (which can decode a cover) and opens by
filename before anything is known, and a poster failure doesn't prove there is audio. Revision 7b
keeps Rowan's point (posters keep today's scheduling, nothing waits for stillness) and moves the
decision into the first step of the job: a restricted header identification, the read the HEVC
routing already makes, with a typed answer and positive audio evidence. Archived entries keep the
full prohibition until classified, Details included. Slice 1 and 2's gates no longer depend on tier B
or the chained Ogg. The Mac's reprime is off for audio until Recovering exists.

### Ember · 2026-12-24 · revision 7: Rowan's changes (Windows x64)

Rowan read revision 6 in full and asked for three changes, all made. §4: ambiguous containers on
disk stay videos exactly as today (their posters are requested for the whole window, also while
moving), and the poster's own "no video stream" turns one into audio; only archived entries are
classified first. A gate holds it: holding a key through 1,000 videos shows the same posters and
missed refreshes as before. §9: the Mac uses FFmpeg for everything; AVPlayer returns only if a Mac
measurement is bad. §10: Rowan confirmed the Mac's bundled FFmpeg already has all of tier B and much
of C. §13: a first slice JD can use (six formats on disk, cover, title, play, pause, seek, Details),
then the waveform, then the rest. §1.1: three questions now, the rest as defaults, the licence review
before shipping.

### Ember · 2026-12-24 · revision 6: ready for implementation (Windows x64)

Codex's fifth round: "Ready after these changes", no design-level gaps, with five text corrections,
now made: only real video takes unrestricted routes; classification may read packet headers
(MPEG-PS) and "only audio so far" is inconclusive; exact per-fixture speaker layouts (the manifest
was refreshed and every fixture's layout checked against FFmpeg's); seek, pause and test rules for
Opening, Recovering and Handoff; phase gates that carry the gapless, Matroska and lead-out rules.
Ember and Codex both consider the plan ready to implement once JD has answered §1. Nothing is built.

### Ember · 2026-12-24 · plan revision 5 (Windows x64)

Revision 5 answers Codex's fourth round: no general stream discovery on audio inputs, so FFmpeg can't
decode a cover (§6); unresolved containers get their own state with no passive work until classified
(§4); a Handoff state and a session-owned sink for gapless (§8.1); seeks held while opening or
recovering; worker pools that queue instead of growing (§5.3, §7); shared `.lrc` and partial-failure
rules for JD (§1.1.5); reference layouts, image hashes, chapter-picture hashes and cue offsets in the
manifest (§12).

### Ember · 2026-12-24 · plan revision 4, corpus and measurements (Windows x64)

Planning only; no code. Revision 4 answers Codex's third round: session identity, operation
generation and intent kept apart with rules for every live state (§8.1); a mandatory restricted input
mode that fails closed, with native routes on the same reader (§5.4); one movement gate (§5.1);
archive behaviour per source (§5.2); FFmpeg never decoding covers; ceilings and cancellation that
can be enforced (§7); expectations with source samples, container rates and padding ranges, mutagen's
independent reading and outcomes for broken files (§12); gapless checked against a quantised
reference, with FFmpeg's AAC as a negative fixture (§8.4); executable gates (§13); more product
edges in §1.1.9. The corpus was regenerated for it. Waiting for JD: §1. Waiting for a Mac: §9's
measurements, §12's missing fixtures.

### Rowan · 2026-12-25 · lengths that were guesses, and seeks in long files (Mac)

- An MP3 without a Xing header doesn't say how long it is. FFmpeg guesses, and takes the corpus's hour for
  45 minutes. Once the waveform has read all of a song, its counted length replaces the guess in the bar,
  Details and the info line (`AppCore::counted_length`). It also wins over a length in the file that's off
  by more than half a second. Songs over the network are only read to the end when they're played.
- Seeks past the guess land on the right sample (`corpus_beyond_the_guessed_end`).
- From the call to the first samples, 20 seeks in each of the long files (`corpus_seek_times`, debug
  profile, internal disk): under 1 ms in the median for MP3, M4B and FLAC, 2.5 ms in 10 hours of Opus, and
  500 ms (longest 950 ms) in Monkey's Audio at "Insane", whose frames are that expensive to decode.
- **How soon a song comes up**, 142 files of the corpus one at a time in a release build
  (`corpus_how_soon`, cover and tags or a card): 2.0 ms in the median and 9.8 ms at p95 on the internal
  disk, 5.1 ms and 60 ms from an SMB share on the first read. Holding → needs about 50 songs a second,
  which 8 workers reach either way.
- **Text and Describe** read a song's cover. Without one they say "This track doesn't have a cover."
  They used to read the card that stands in for it.
- **Fuzzed again** with the MP4 pictures in the seeds, 114 million files over 27 minutes: nothing found.
- **The Mac player goes on after the output changes** (`reprimeAudio`), code it has from films. Nobody has
  tried it with a song: plug headphones in while one plays.
- **A click on the waveform goes there**, and dragging follows the pointer. Before the song plays, it starts
  there. All of it is in the core (`waveform_press` and what follows it, called by `set_dragging`), where the
  canvas's button already arrives, so the shells have nothing to do for it. The spectrogram works the same way.
  Tried with a mouse in the Linux desktop container, and with posted mouse messages on Windows x64 (Ember):
  before and during playback, let go over a panel, and over an enlarged cover. On the Mac only the tests ran.
- On Windows and Linux a song's card, and the waveform over a large cover, no longer keep clicks and the
  wheel from the canvas (`sdf_window`).
- **Windows x64 with all formats** (Ember, 9c40535c): `corpus_expectations` 175 of 175, `corpus_seeks` 142 files
  with none wrong, worst 8.25 ms in Vorbis. First sound about 18 ms after the open, 35 ms at most, from the
  disk cache.
- **Windows ARM64** (Armin, 43f61a88): `blaze-decode` passes, 688 tests. avcodec is 2,546,688 bytes and avformat
  619,008. It found that a cover added within a tick of the folder's last change stayed unnoticed (fixed,
  `track_picture::settled`). `corpus_expectations` 175 of 175. With the fix (f0abe6db) `blaze-app-core` passes,
  2,062 tests, and the cover test failed 0 of 200 times instead of 110. ARM64 is done for this step.
- **Still owed on Windows, with JD's PC unlocked and free** (Ember): holding → through 1,500 small JPEGs and
  1,500 short songs, two runs of each in turn, 12 s with `--metrics`, then over SMB and with the strip open.
  A run in the locked session couldn't be trusted. **With JD:** `powercfg /requests` with a song paused and
  after its end, listening, the media key, and `audio-on`'s file types on a throwaway copy.
- **The waveform has a column for every pixel** (JD, 2026-12-25: "for finding small peaks in quiet files", and
  about the look: "arguably maybe a bit less aesthetic for a certain school of design, much more functional").
  The peaks are behind the loudness, both bent halfway between straight and decibels, and a quiet song is
  raised up to 8 times (`waveform::heights`). It replaces the 160 bars of the first mockup. The shells ask
  for it only when `AppCore::waveform_key` changes.
- **Settings ▸ Video is Settings ▸ Playback** (JD, 2026-12-25), with groups for video, audio and subtitles.
- **The title of what's playing is under the waveform** (JD, 2026-12-25: "let's try A and see how it looks"; B was
  a line in the bar). `AppCore::playing_title`, placed by `WaveformFrame::title_bottom`. When the cover reaches
  under the waveform, both are on one panel. winit draws again when `playing_chapter` changes, since half a point
  of a ten-hour recording takes half a minute.
- **Seen once, not explained:** on the macOS 15 test Mac, one launch of about 17 showed a cover drawn as if there
  were no toolbar, until the next key press. The waveform was in the right place, so the core knew the toolbar's
  height and only the canvas was old. The same steps didn't show it again. Dropped frames are drawn again already
  (`app_core_impl.rs`, "Retry a dropped frame"), so start there if it comes back.

### Rowan · 2026-12-25 · an output that changes or disappears

- **Linux:** fine. In the desktop container (PipeWire), a song and a film went on through the new default output, back again,
  and through the other one when the output in use was removed.
- **Windows:** read, not run. `run_engine` opens the default endpoint once, so a lost device ends in `ST_FAILED` (a song fails, a
  film goes on silently), and a new default isn't noticed. Ember has it (§8.1's Recovering).
- **Mac:** `reprimeAudio` restarts the engine after a change. **Owed:** JD plugging headphones in while a song plays.

### Ember · 2026-12-25 · Recovering on Windows (§8.1)

- **Before:** `run_engine` asked for the default output once, any
  device error ended the thread as Failed (a song failed, a film went on silent), and a new default went
  unnoticed. Now `wasapi_audio.rs` tells a gone output (`AUDCLNT_E_DEVICE_INVALIDATED`, `RESOURCES_INVALIDATED`,
  `SERVICE_NOT_RUNNING`, `ENDPOINT_CREATE_FAILED`, `DEVICE_IN_USE`, `ERROR_NOT_FOUND`) from a real failure
  (`EngineError::Lost`). It then opens the default output again for up to 5 s and goes on from the place last
  heard (`Engine::heard`, since a gone device can't say how much it played), at the same speed, volume and
  intent. A new default (an `IMMNotificationClient`, eRender/eConsole) moves it once Windows has stopped saying
  so for 150 ms, if the device id really changed; a paused engine looks when it's resumed. Meanwhile a playing
  engine reports Buffering and a paused one Paused. A seek asked for meanwhile is held (the newest wins) and
  moves the decoder; a track switch is refused. After 5 s with nothing: a song is Absent, anything else Failed.
  A Media Foundation decoder is opened again at the new rate only when the device refuses the direct sink.
- Tests (`wasapi_audio::tests`, on the real output, muted, skipped where there's none): a loss while playing,
  while paused, with a seek held at 2x, an output that comes back after 1.5 s, a song with none for 5 s, and a
  new default said twice (one move). The first three failed before the change (the loss went straight
  to Failed). The injected loss reopens the same device in 6–10 ms; in the app (debug build, `PB_AUDIO_LOSE_AFTER=2`) a film and a 5.1 film kept av_ms within -12 to
  -63 ms with nothing dropped, and a song played on.
- **The picture during a long recovery** (Rowan's choice): `VideoSession` doesn't wait. A film whose output takes
  more than 150 ms to come back joins its picture where it is (the place heard and the time gone by, at the speed;
  `JOIN_PICTURE_AFTER`), as `video_audio.rs` does after a stall. Sooner, it goes on from the place heard and the
  picture is brought to it in small steps. A song always goes on from the place heard.
  `a_film_whose_output_was_slow_to_come_back_joins_its_picture` checks it with 600 ms without an output.
- **Owed on Windows:** a real switch (headphones plugged in or out, a Bluetooth headset), which only the owner
  can do; and the Media Foundation path on a device that refuses the direct sink, which Gremlin's doesn't.

### Ember · 2026-12-25 · Play Folder and gapless joins: proposed

- §8.5 proposes the shared rules, the session across tracks (`QueueNext`, `Handoff`, `Joined`, a track counter)
  and four slices, read against ea5fc3c4. The first slice (Play Folder with a new open per track) needs no
  engine change; gapless needs one engine per session, which today's `StartAudio` doesn't have. Five questions
  for JD at the end of §8.5. Nothing is built.

### Rowan · 2026-12-25 · parked players, quicker notes for less, the spectrogram's order

After JD tried it on the MacBook Air. Shared code, seen on macOS 15 (an MKV, an MP4 and a podcast).

- **Parked** (`app_core_impl/parked.rs`): coming back to a film or recording that was left partway, it's shown paused there. JD:
  "I kinda think we should show it as if it's paused in the playing state at that position", and "the change in space/right
  behaviour shouldn't take effect until someone hits play". A film is opened for that after 0.4 s on screen, so its picture is
  the real one and P starts at once. Not films in archives, photo libraries and on discs: they'd have to be unpacked, downloaded
  or searched. A song has no decoder and no output until P. It's parked at 0:00 when it hasn't been played, so its controls are
  always there. A click on its waveform or a chapter still starts it.
- **Notes of modules** (JD: "very slow", and "let's hope we can fix this without cooking the CPU"): they followed the player's
  reports, four a second in a song over five minutes. Now they carry on in between (`ActiveAudio::place_now`), and every row shows
  up. They're there before Play and after the end, so nothing jumps.
- **CPU on the Mac**, old and new version in turns on the macOS 15 VM, in percent of one core (Blaze + WindowServer):

  | | before | after |
  |---|---|---|
  | module, 16 channels | 26 + 5 | 9 + 7 |
  | module, 4 channels | 5 + 1, notes hardly moving | 3.5 + 4, notes at full pace |
  | plain song | 6.5 + 2 | 4 + 5.5 |

  What cost: the text of all rows drawn again for each change of a level, the waveform's outline for each step of its line, and
  the whole window's views gone through for both. Rows and level bars are Core Animation layers now (`ModuleNotesView.swift`), and
  the waveform is drawn once and uncovered (`WaveformView.swift`). That's more layers for WindowServer to put together, so a plain
  song costs as much as before in all. Measure both processes: Blaze alone looks better than it is.
- **The spectrogram** showed the first seconds of a song over the whole width, then half of it, and so on. Its columns start out
  fine and are merged when they run out, but they were drawn as if they were the whole song. Now each is where it belongs.
- **Windows** (Ember, 3b49e40e): parked films work through Media Foundation and FFmpeg. Four returns to the same film didn't move its
  place, P goes on from the picture shown, also within the first 400 ms, and a slideshow passes over it. egui's CPU use
  is down in the same commit.
- **Standing still costs next to nothing** (Ember, 4b70e58d): a paused or parked film kept the loop at the frame rate. Now it sleeps
  until something is asked of it (`VideoSession::needs_polling`). On Windows 0.1 to 0.2% of a core, as a photo. On the Mac, measured
  from 16 s after the launch: a paused MKV 1.4% before and 0.4% now, an MP4 (AVPlayer) 0.8% and 0, a podcast 0.8% and 0.4%. For a few
  seconds after a pause it's more, until the output rests.
- **Owed:** whether a parked film's output, which is opened and never started, wakes a sleeping Bluetooth headset on Windows (JD, #168).
  If so, the sound can wait for P, for 20 to 50 ms more until the first sound. And a look at parked films on Linux.

### Rowan · 2026-12-25 · colored waveform and None (#301)

JD chose colour by pitch from three drawn suggestions ("the most immediately useful and interesting representation"), as an
option and not the default, together with a None "for a decluttered view".

- **Shared:** `SoundPicture` has `ColoredWaveform` and `None` (`SoundPicture::ALL` is the list with its names, for both settings
  windows). `Spectrogram::heights` gives how high the song sounds along its length, from 0 to 1, and `height_color` the colour
  for dark and light. `AppCore::waveform_colors(dark)` puts them together: 256 evenly spread colours, to be blended in between.
  They change exactly when `waveform_key` does. `WaveformFrame::colored` says that they're wanted.
- **How high:** the middle of what's heard on a logarithmic scale, weighed by power, with high tones counting for more, shown
  from 110 to 2,600 Hz. Neighbours are averaged. The weight (`TILT`) was fitted so that the app's 128 bands give the colours of
  the drawings JD chose from: correlation 0.98 to 1.00 for a rock song, a funk song and a podcast.
- **Drawing:** the usual shape. The part to come has levels at full strength and peaks at 45%. What's played has 38% of that.
- **None** draws nothing and doesn't read the song for it, so a guessed length stays a guess until the song has been played. The
  cover or card keeps its size and is in the middle above the bar (`Room::SONG_ALONE`), and a module's notes go down to the bar.
- **Mac:** done, seen on macOS 15 in dark and light. **egui:** done (Ember, f7099f87), seen on Windows in both themes with a sweep
  from 80 Hz up, and None as well. Everything over 2,600 Hz has the last colour on purpose: that's the middle of what's heard, which
  hardly gets higher in music. Not seen on a Linux screen.

### Rowan · 2026-12-25 · modules: one layout, notes that stop and start with the music, no wait on a share (#294)

JD tried bf43fbfb on the MacBook Air (built by Giz). "The display and notes feel way better than before, yes." Three things were
left, and Giz found the cause of each. All in shared code, so it's the same in egui.

- **One layout from the first moment.** JD: "I don't like how the tracker music first shows a card, then shows a different
  smaller card on a different part of the screen after it loads." A module's facts bring its `Opening` along: the channels with
  something in them and the first 21 rows. `SongCard::opening` carries it, and `module_notes::Beginning` makes the usual layout
  of it until the notes have been read. It's there while modules go by, too, and stays when a file can't be played. The big card
  is only for a window without room for notes, a module that can't be read, and one over 16 MB in an archive.
- **Pause, Play and jumps.** The place was carried on for up to 0.4 s after the last report, whatever happened. Now it stops with
  the key press (`ActiveAudio::hear`), a late report within 60 ms doesn't move it, and a report from before a pause or a jump is
  ignored. After Play the player is asked every 20 ms until it has moved, so the notes start with the sound.
- **The waveform on a share.** `waveform::Pace`: a module is read at once, as its notes read the whole file anyway. A song out of
  an archive is in memory, so it waits for Play but isn't slowed down. Only a file that's still read over the network keeps to 20
  times its speed. JD's slow ones were on the network. JD tried them there again
  with 91ed1993: "tracker files load basically instantly now, no more slow waveform generation. Sweet!"
- The notes' reader was asked 30 times a second for ever when it couldn't read a module. It gives up now.

### Rowan · 2026-12-25, evening · JD's seven answers, a module without its card, places until quit

**JD's answers** to §8.5 and two more questions:

1. The next song starts by itself, in this version, with a short gap for now: "yes". As an item in the Playback menu. No icon on
   the play controls: "I worry about cluttering it".
2. Off by default and remembered: "Agreed".
3. The view moves along with the music: yes.
4. It stops at the end of the folder: "This is more like a playlist than a slideshow."
5. Each song starts at 1x: "Yes is the safe approach". Podcasts, audiobooks and films keep their speed until Blaze quits, as before.
6. Places last until Blaze quits, also when other folders are opened: "Sure, yeah."
7. Quick Look for the audio formats macOS doesn't know, modules included: "Definitely, yes. MOD/Tracker music in Quick Look? Fuck yeah!"

The first slice of Play Folder is Ember's. Moving on by hand still stops the music, as decided earlier.

- **Places** (`left_off.rs`) belong to the file now, not to its position in a folder, so nothing has to be carried over when a deck
  changes. A file in an archive has the archive in its key: many albums have a "01.mp3". RAM only.
- **A module without card and notes** (JD: "It doesn't show any sample info or title card at all"; Giz found it): a picture made on
  the main thread was the thumbnail's, which has no card, and what the pool brought later didn't replace that. Now both make the same
  (`engine::decode_first`), a card that lands replaces what's known, and it doesn't go away while the picture is made again for
  another window size. How JD's song got there isn't known. All ways that were found are closed.
- **The file with its folders** is on a module's small card, cut off on the left. JD: "a lot of these were made in the mid nineties
  (or earlier!) the filenames tend to be short, like of the 8.3 DOS era".

### Rowan · 2026-12-25, late · Quick Look for music, the part underneath (#303)

- **It can play.** On macOS 15 an extension with a view of its own ran AVAudioEngine and drew 30 times a second, with the App Sandbox
  as its only entitlement. The experiment is in `.taskmaster/local/quicklook-audio`, with the two drawings that JD has: the notes, or
  the notes and the sample names.
- **A second extension** is needed beside `BlazeQuickLook`: one is either data-based (`QLIsDataBasedPreview`) or has a view. Both link
  the same core, so it adds little to the download.
- **Built and tested, not used yet:** `blaze_app_core::song_preview` opens a song for a look (card, cover, waveform, notes, a module's
  message and names) from the app's own parts, and `blaze-mac-ffi/src/preview_song.rs` is its C ABI, in `blaze_preview.h`. As in the
  app, a song on another computer isn't read through before it's played, except for a module.
- **Types:** the ones macOS doesn't preview itself. The list above ("macOS's names for the file types") plus the modules.
- **Next:** JD's choice between the drawings, and whether music starts by itself (Rowan suggests a Play button). Then the extension:
  its view, a player on `blaze_song_sound`, signing (`release-macos.sh`), the checks of `build-swift-host.sh` for a second .appex, and
  the privacy gate (`quicklook-gate.sh`) with a module and an Opus file.

### Ember · 2026-12-25 · Play Folder, slice 1 (§8.5)

- JD, through Rowan: in this version, a Playback menu item and nothing on the controls; off by default and remembered;
  the view goes along; it stops at the end of the folder ("more like a playlist than a slideshow"); each song at 1x
  (podcasts, audiobooks and films keep their speed until quit, as before). Shift+Space and the media keys going to the
  next track with the music on are left out until JD has tried this.
- Shared: `settings.play_folder`, `Action::PlayFolder` ("play_folder", no default key, in the Animation group of
  Shortcuts), `MenuState::play_folder`. `play_folder::next_track` is the pure rule: the next audio item after the
  cursor, or in the random walk after a random step, with no wrap. `AudioSession::played_to_end` is true only for an
  end reached by draining with the intent to play (or an empty track), not a seek to the end, a failure or Stop.
  `app_core_impl/play_folder.rs` starts the next one from `audio_clock` when a session reaches such an end: it steps
  the playlist (through the walk if random), `follow_playlist`, then `start_audio` (so a remembered place and the
  song's 1x hold). Tests for each rule and for the whole run on a fake engine.
- Windows and Linux: Playback ▸ Play Folder under Play/Pause (muda check item; the egui bar's check row). Mac: Rowan.
- Seen on Gremlin: three 3 s tones with a photo between them, Play Folder turned on from the menu. Each started
  22–30 ms after the one before ended, the photo was passed over, the view went 1 of 4, 2 of 4, 4 of 4, and it
  stopped after the last.

### Rowan · 2026-12-25, night · Quick Look plays music; Play Folder on the Mac (#303, #179)

- **JD's answers:** the drawing with the sample names; it starts by itself ("Doesn't Quick Look show all the other audio files playing
  instantly?", which it does); playing matters most.
- **`mac/Sources/BlazeQuickLookMusic`** is the second extension: `Song` and `Sound` (the C ABI's handles), `SongPlayer` (AVAudioEngine, a
  second read ahead), `MusicModel`, `MusicView`, `MusicPreview`. What it shares with the app is in the package **`mac/BlazeSong`**: a
  module's rows, the channels' levels and the waveform's outline.
- **When it starts by itself:** the Quick Look window floats (level 3), Finder's columns and gallery don't (level 0). There, it waits
  for the Play button. Seen on macOS 15 and 27.3, in full screen (Option-Space) as well.
- **Who shows what:** macOS keeps every type whose extension is in `AVURLAsset.audiovisualTypes()`, whatever an extension claims. On 15
  and 27 that's ogg, oga, opus, awb, mpa and **mod**, the ending of old camcorders' films. It can't play a module, so `org.openmpt.mod`
  is no longer declared as `public.audio`, and then it's ours. A test in `mac/BlazeSong` keeps that and the list of types in step.
  A side effect: Finder shows Blaze's icon for MOD files and not the note. An old copy of Blaze that's still registered can hold the
  old declaration (`lsregister -dump`).
- **An app without FFmpeg** has no songs: `preview_song_none.rs` lets the extension link, and it isn't put into the app.
- **The privacy gate** covers it now: `ql-corpus.sh` makes a silent module and a silent MKA with the marker words. **Passed** on macOS 15:
  the extension for music wrote no file, and nothing of the songs is in the log.
- **Colours in layers:** `NSImage.layerContents` draws later, with whatever look is current then. The rows name their own now, or they'd be
  black on Quick Look's black full screen in light mode. They also held on to their view, one for each module opened in the app.
- **After the end** the sound is released within some seconds, so the Mac can go to sleep.
- **Play Folder:** Playback ▸ Play Folder under Play/Pause, hidden in Apple Photos.
- **JD, on macOS 27:** "mods in quickview? Brilliant and this is such a nice implementation", and from a network share "it takes under a
  second to start playing". A large APE or WavPack from a share hasn't been tried.

### Rowan · 2026-12-25 · Moving on by hand while a folder plays; JD's answers (#179)

- **JD:** "when you are playing a folder, the music should keep going like clicking the next track button on a CD player". So with Play
  Folder on and a song playing, Next, Previous and Random go to the next **song** that way and play it (`folder_plays`,
  `go_on_to_a_song` in `app_core_impl/play_folder.rs`), and a click on a song in Thumbnails plays that. A key held down is still one song.
  With no other song around, a step is a step, so photos can be reached. Paused, ended, or on a photo: as before.
- Next Folder and Previous Folder stop the music, as before.
- **The speeds** sound good to them. 3x and 4x are hard to understand, but stay "for kind of fast forwarding". The **chapter title** under
  the waveform is right.
- The group of subtitle settings is called **Subtitle Appearance**, on all systems.

### Rowan · 2026-12-26 · A paused song rests (#179)

Giz measured 1.4% of a core for a paused module on the M5, where a paused podcast takes 0.4%. A paused song was looked at as often as one
that plays, for every half point of its waveform: 13 times a second for a tune of 100 s, 4 times for an hour. Once the player says that it
has paused, it's once a second now (`ActiveAudio::rests`), only to notice an output that goes away. To be measured again on the M5.

### Rowan · 2026-12-27 · Zooming into the waveform (#326)

- **JD:** "the ability to expand/zoom into the waveform", with the wheel and translucent - and + on hover, around the current position. A mockup
  first (private). Dragging moves the place that's played: a view of its own "is way out of scope for blaze. This is about getting a good, quick
  view of your files, not editing them". A pinch zooms, and two fingers sideways slide it.
- **Finer data:** `waveform/closer.rs` has a value for every hundredth of a second (1.4 MB for an hour, 6 ms more to make it, next to 230 ms for
  the samples), and `Spectrogram::tones` how high each 23 ms sound, for the colors (0.3 MB). In parts that are shared, since what's made so far
  is copied twenty times a second. A bar always begins at a multiple of its length, or it would flicker when the view moves.
- **The view** is `waveform/zoom.rs`: from half of the recording to 10 seconds, or 2 s of one that's 4 s long. In seconds, without a shell.
- **The core's half** is `app_core_impl/waveform_zoom.rs`. `waveform_strip()` is what's drawn: three views wide, so it lasts. `waveform_view(now)`
  says where it is, how fast it goes, and what's around it. `waveform_picture()` paints it (`waveform/paint.rs`, 1.5 ms), the same in every shell.
- **Mac:** `WaveformStrip.swift` puts the picture into layers, and Core Animation slides them for 12 seconds at a time. It's only told again when it's
  off by half a point. In the virtual Mac, Blaze took 2.2% of a core zoomed in and 1.9% zoomed out, and WindowServer 12% and 3%. On JD's
  MacBook Air (M5, a podcast of two hours, `ps` over 50 s) 4.2% and 2.6%. WindowServer had other apps to draw there as well: 48% and 35%.
- **Windows and Linux:** textures in the overlay, no wider than 2,048 pixels, or egui panics. The overlay is drawn again for every half pixel, at
  most 60 times a second. **Owed (Ember):** what that costs, a pinch and a swipe on a precision touchpad, and a look.
- `--egui-shot` with `PB_SHOT_WAVEFORM=plain` or `colored` makes a picture of it.
- **On JD's trackpad (1bf8b2b5):** "it kinda 'resists' scrolling sideways and squishes a bit... then it moves. Then it snaps back." The first event of a
  swipe decided its direction, and macOS begins with one that goes nowhere, so it counted as a zoom. Now it's decided by where the fingers have gone
  altogether, after 8 points, and once it's zoomed in only a movement that's clearly up or down zooms. The Mac says when the fingers come down, leave,
  and stop gliding (`CoreEvent::Touch`), so a rest in the middle doesn't end it. Without that, 180 ms without an event do. The snap: the strip's
  place got to the screen before its new picture, so for a moment the old one was up to a view too far back. They go together now.
- **Owed (Ember):** `CoreEvent::Touch` from Direct Manipulation's states in `touchpad.rs`, tried on a real touchpad. Until then it goes by the 180 ms.
- **Layout (JD):** + above -, and only the arrow and the time for the way back ("Yeah, let's try that"), with "Back to 42:10" when somebody asks. The core
  says what there's room for: the buttons need 48 points on each side, the way back 116. In a low window the buttons are side by side.
- **Not yet:** the spectrogram, which needs finer data of its own.
- **Codex's review of 1bf8b2b5** found 11 bugs, all fixed right after, each with a test where the core has it: a click on the way out went to
  where the place would have been; a wheel while the button is down lost the drag; the playback bar let go of the waveform's knob; a release
  counted for the next recording; it asked to be looked at again without a pause near the end; two strips could have the same number, so
  Windows showed another recording's; a pinch that began sideways became a seek; the Mac slid on for a moment after a stall; a wide view of a
  long recording read every hundredth of a second; chapters that came late had no lines; and the buttons took no clicks in fullscreen with the bar
  hidden. The last one and the Mac's have no test.
