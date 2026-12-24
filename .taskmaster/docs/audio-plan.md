# Audio files (task #179)

**Status:** ready for implementation, 2026-12-24 (revision 6, after five rounds of review by Codex,
whose last verdict was "ready after these changes"; these changes are in). Owner: Ember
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

Each has a recommendation; none is settled until JD says.

1. **Keys while a track plays.** Today, while a video plays, Left and Right seek (±2 s, Shift ±10 s,
   `view.rs:455`), Space pauses, and Shift+Space goes to the next item (`keymap.rs:697`), stopping
   playback. Recommendation: the same for audio, plus **Play Folder** (Playback menu, off by
   default): when a track ends the next audio file starts, skipping photos and videos, in the deck's
   or the shuffle's order; with it on, Shift+Space starts the next track instead of stopping.
2. **Audio in folders of photos.** Recommendation: shown, with **View ▸ Show Audio Files** to hide
   them, like Show Archives. A deck of nothing but audio always shows them.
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
7. **Scope of v1.** Recommendation: in v1, the spectrogram (behind a View choice), chapter pictures
   *replacing* the cover while their chapter plays, WavPack hybrid playing its lossy part (FFmpeg
   ignores the `.wvc`, and Details says so), the Mac downmixing to stereo, and a chained Ogg playing
   link after link (or, if that proves fragile, its first link with a note). Each is a product
   choice and can move out.
8. **Codecs, licences and the website.** After phase 1 measures the real Windows package (§10):
   - which of TAK, Shorten, Speex and GSM to add (the chart in §10 has each one's size and merits);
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

### 1.2 Process gate

**Mockups before any player UI:** the parked view (cover, title, waveform), the playing view, a
coverless track, the thumbnails strip with tracks, and Details for a track.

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

Mockups decide the details. The intent:
- **Browsing.** While moving, a track shows art already in RAM, or the card. Nothing is read or
  decoded for it while keys are held.
- **Parked.** The cover appears (read now, within §5's budget); the waveform (§7) fills in under it,
  or as the picture when there is no cover.
- **Playing.** The movie bar with the waveform as its track (played part tinted, chapters as ticks,
  click or drag to seek). A chapter's picture replaces the cover while it plays (§1.1.7). With the
  spectrogram chosen (View ▸ Audio Visual: Waveform, Spectrogram, Cover Only) it replaces the
  waveform. Keys as §1.1.1. The window never goes dark.
- **Thumbnails strip.** Covers or cards, with an audio badge.

## 4. Classification

- `LibraryItemKind::Audio(AudioContainer)` for extensions that are only ever audio: `mp3 mp2 mpa m4a
  m4b m4r aac adts ogg oga opus spx flac wav wave w64 rf64 bwf aif aiff aifc caf au snd voc ape mpc
  mp+ wv tta tak shn dsf dff wma mka weba ac3 eac3 ec3 dts dtshd thd mlp amr awb gsm`, plus any codec
  JD adds. An `.ogg` holding Theora video plays as audio (§1.1.9).
- **Ambiguous containers** (`mp4 m4v mov qt mkv webm avi wmv asf mpg mpeg 3gp 3g2`) stay `Video` at
  scan. A **stream classification** decides, within §5.3's budget: *audio only*, *real video*,
  *undecodable video* (a video stream no decoder we have can open) or *inconclusive* (budget ran
  out, read failed). Containers with a complete stream table up front (MP4/MOV, Matroska/WebM, ASF,
  AVI, Ogg) are classified from the header. Others list streams as packets arrive: an MPEG program
  stream opens with no streams and shows its MPEG-2 video only on the first packet
  (`pictures.rs:106`, the repository's `fields.mpg`), so classification reads packet headers, without
  decoding, up to the budget, and "only audio so far" when the budget runs out is *inconclusive*,
  never *audio only*. *Audio only* means at least one audio stream and no video stream other than
  attached pictures. It is cached per
  item in RAM and read by posters, thumbnails, Details, badges, the play hint and playback alike.
  Until it is known the item is **unresolved**: it shows the video placeholder, and no passive work
  (poster, poster selection, Details probe, thumbnail, prefetch) is dispatched for it, so no existing
  video path can read an archived audio-only MP4 whole (`engine.rs:706`, Mac `video.rs:183`).
  Classification itself runs only when the deck is still (§5.1), the parked item first. *Real video*
  then takes today's video paths; *audio only* takes the audio ones. *Inconclusive* keeps the
  placeholder and no passive work; pressing P opens it on the restricted input (§5.4) and plays the
  audio if that is all it finds, or hands it to the video route if it finds a real video stream. This
  delays a video's poster by its classification (a header read of at most 2 MB); phase 4 measures that
  against today's poster timing.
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
- `protocol_whitelist=file` is set as well, but isn't relied on (it permits files).

Native routes get the same reader: Media Foundation through an `IMFByteStream` (instead of the URL
route in `mf_stream.rs:238`), and on the Mac AVPlayer through an `AVAssetResourceLoader` delegate
with a private URL scheme (instead of the file URL in `NativeVideoPlayer.swift:105`), which also stops
QuickTime reference movies from opening other files. Only items classified as *real video* take
today's unrestricted video routes (isolating those is a separate task); an unresolved or
*inconclusive* item that is played starts on the restricted input (§4).

Tests: file-system counters show no access beyond the item and the folder-art files the deck's
listing named; read-ahead disabled; AVIO allocation failure; misleading extensions; an allowlist miss.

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
metadata objects; estimated at 2,000 lines and under 100 KB, confirmed in phase 3. `lofty` was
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
authoritative is settled by phase 1's harness, per format. Chapters are read without a video stream, measured from the start of the audio.

**Art.** FFmpeg never decodes a cover. Setting streams to discard is not enough: FFmpeg queues
attached pictures while opening and its stream discovery (`avformat_find_stream_info`) may decode
them anyway (Codex checked 8.1.4: the 1.7 MB PNG packet still came first). So audio inputs never run
general stream discovery: the audio stream's parameters come from the header, and where a format
needs packets to know them (raw ADTS, MP3, MPEG-TS), Blaze reads packets of the chosen audio stream
only and opens only its decoder. `codec_whitelist` on the format context is set to the audio decoders
as well, as a second guard. The picture's bytes come from the attached-picture packet or `blaze-tags`
and go to Blaze's cover path. Verified on a build that has a PNG decoder (Mac, Linux) with
`tags/art_huge_6000px.mp3` under an allocation limit (phase 3). Bytes sniffed, MIME label ignored. Limits per cover: 40 megapixels, 64 MB transient. JPEG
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

**Rules.**
- Its own low-priority worker, never the display decode workers (`decode_pool.rs:24`), with
  read-ahead off.
- Automatic only when still (§5.1), on a local disk (real detection: UNC and mapped drives, remote
  drive types, network mounts), and when the estimated cost (§7.1's speed for the codec × duration)
  is under 5 s of CPU. Otherwise it waits for a click, or fills in from the samples as the track
  plays. Automatic, on-click and while-playing analysis are measured separately (phase 6).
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
- **Spectrogram:** a short-time FFT (`realfft`, MIT/Apache) over the same pass, 256 log-spaced bins,
  coloured on the GPU, only when chosen; while playing, a scrolling view from the played samples.

### 7.1 Measurements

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
- **Formats**: 64-bit float in `pcm.rs` (phase 1); DSD decodes to PCM at 352.8 kHz and is resampled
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

## 9. Platforms

**Windows.** FFmpeg decodes, as the WASAPI engine already prefers; Media Foundation stays the
fallback for what FFmpeg can't open, through the same metered reader. Audio items never go to MF's
video path.

**Linux.** FFmpeg and `pulse.rs` with preroll, propagated drain errors and no catch-up. MPRIS per
§1.1.6.

**Mac.** Two routes, both prototyped in phase 2 and measured before either is chosen:

| | AVPlayer for what it plays, FFmpeg for the rest | FFmpeg for everything |
|---|---|---|
| Formats | MP3, AAC, ALAC, WAV, AIFF, FLAC, CAF by Apple; the rest by FFmpeg | all the same way |
| Today | `NativeVideoPlayer` fails sound without a picture (`:384–397`); needs an audio mode | `SessionAudioPlayer` exists; stereo downmix |
| Paths to test | two | one, shared with Windows and Linux |
| Chapters, tags, durations | Apple's and ours can differ | the same everywhere |
| Gapless, waveform | two decoders, two delays | one |
| Measured | VBR MP3 seek accuracy and time; battery, screen off; media keys; AirPlay; output device changes | the same |

**Quick Look (Mac)** shares the core; an audio preview is later work.

## 10. Codecs, size and licences

**Tiers**, as `configure` flags.
- **A**: what Windows ships (§2).
- **B, core**: decoders `ape, wavpack, tta, mpc7, mpc8, dsd_lsbf, dsd_msbf, dsd_lsbf_planar,
  dsd_msbf_planar, pcm_s8, pcm_u16le/be, pcm_s32be, pcm_f32be, pcm_f64be, pcm_u24le/be, pcm_u32le/be,
  pcm_s16le_planar, adpcm_ima_wav, adpcm_g722, adpcm_g726, adpcm_g726le, adpcm_yamaha, adpcm_swf`;
  demuxers `aiff, ape, wv, tta, mpc, mpc8, dsf, iff, w64, caf, au, voc, amr, eac3, dts, dtshd,
  truehd, mlp, loas`; parsers `mlp, amr`.
- **B, optional (JD's call, §1.1.8)**: TAK (`tak` decoder, demuxer and parser), Shorten (`shorten`),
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

The optional four come to about 115 KB uncompressed by the per-codec figures below. Phase 1 measures
the real Windows packages, x64 and ARM64 (MSVC, with assembly), for A, B core and each optional
codec, before JD decides, as was done for HEVC (`setup-libheif.ps1:221`). It also lists the decoders
each platform's build contains (`av_codec_iterate`), Mac and Linux included.

**Does tier B decode the corpus?** FFmpeg 8.1.4 with exactly B (Linux, its `ffprobe`) decodes every
intended file in `lossy`, `lossless`, `pcm`, `dsd`, `tags`, `chapters`, `gapless`, `folder-art` and,
in `obscure`, Speex, AMR and GSM, apart from the chained Ogg (§8.3). It refuses RealAudio and Codec 2
(tier C; Codec 2 needs an outside library) and raw G.722 (B has the decoder, not the `g722` demuxer).
That is FFmpeg's view; phase 1's harness checks Blaze's.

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
| TAK | 32 KB | niche; closed Windows-only encoder | reverse-engineered | none found | JD |
| Shorten | 17 KB | 1990s concert trading | mature | none found | JD |
| Speex | 48 KB | old podcasts, VoIP | mature | royalty-free | JD |
| GSM 06.10 | 18 KB | voicemail, old phones | mature | expired | JD |
| ATRAC 1/3/3+/9 | 872 KB | MiniDisc, PlayStation | — | 3+ and 9 unverified | out |
| RealAudio | 98 KB | 1990s web | — | unverified | out |
| QDM2, Nellymoser, MACE | 115 KB | old QuickTime, Flash | — | — | out |
| QCELP, EVRC, G.723.1, G.729, iLBC | 181 KB | phone codecs | — | some may be live | out |
| TwinVQ/Metasound, On2 AVC | 620 KB | nearly nobody | — | — | out |
| OptimFROG, LA, MIDI, tracker modules | — | — | no LGPL decoder (MIDI and modules need a synth or libopenmpt) | — | out |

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

Phase 1's harness compares Blaze with the expectations, and phase 3 compares Blaze's tags with
mutagen's. The harness must not require non-zero audio (`pcm/silence_digital.wav` is silent by
design) and must not stop after a fixed number of chunks, as `diag_ff_audio_decode` does today.

Encoders FFmpeg lacks came from their authors: Monkey's Audio 13.73 (console encoder and Shorten,
unpacked from the installer), Musepack SV8 and SV7, TAK 2.3.3; WavPack 5.9, FLAC 1.5, opus-tools,
GPAC, SoX and 7-Zip through scoop. Still to make on a Mac: HE-AAC v1/v2 and xHE-AAC (`afconvert`), gapless
AAC parts from Apple's encoder (which writes `iTunSMPB`), an enhanced podcast with chapter pictures
in an MP4 chapter track, ALAC in CAF from Apple's encoder.

## 13. Phases

Every phase: tests green on Windows and Linux (and the Mac from phase 2), video regression checks for
anything shared with films, and the numbers in its Handoff entry.

0. **JD**: §1.1 decisions (8 after phase 1) and §1.2 mockups.
1. **Evidence.** A corpus harness grown from `diag_ff_audio_decode` (`audio_decoder.rs:687`), run
   against each platform's shipping FFmpeg through Blaze's decoder and sample conversion, with
   64-bit float added to `pcm.rs`. Tier B core in the Windows port, each optional codec measured on
   its own; `ffmpeg-dvd.ps1`'s check covering the audio lists and already-patched installs; the x64
   and ARM64 packages measured; each platform's decoder list. *Done when* every in-scope fixture
   meets its manifest expectation on all three platforms (decoded samples, rate, layout; outcomes
   for `broken/`; for `gapless/`, `presents_samples` read with §8.4's rules: Opus within one sample,
   FFmpeg's AAC parts expected to be longer), and the package sizes are in the Handoff.
2. **Transport**, no UI. `AudioSession` (§8.1) on a fake clock and sink, every rule and transition
   tested; then WASAPI, PulseAudio and both Mac routes. Measured on each platform, from the corpus:
   - **first sound**, from the key event's timestamp to the engine's timestamp for submitting the
     first buffer (WASAPI `ReleaseBuffer`, the PulseAudio write, the Mac render callback), 100 *cold*
     opens (files not opened since the machine started) and 100 *prepared* (opened before), reported
     as p50, p95 and p99;
   - **seek accuracy**: 100 seeded random targets per fixture; exact in samples against the decoded
     reference for lossless fixtures, within one codec frame for lossy;
   - **position**: equal to samples heard ÷ rate, within 20 ms, over an hour (device clocks drift
     against the wall clock, so the check is against samples heard);
   - every §8.1 state reached on real hardware at least once.
   *Done when* those are in the Handoff and the Mac route is chosen from §9's rows.
3. **Bounded reads, tags, art.** §5 and §6. *Done when* the counting source keeps every purpose within
   its budget across the corpus; the file-system counters show nothing outside the item and the
   folder-art files its listing named; each fuzz target has run 4 hours, the last 30 minutes with no
   new coverage, and its crashes are checked in as regression seeds; every audio fixture's tags,
   picture hashes and chapters equal mutagen's reading (or differ only as §6's precedence says,
   recorded case by case; the two Matroska files against what the generator wrote, which mutagen
   can't read; the FLAC cue sheet's track 170, its lead-out, is not a chapter); `art_huge_6000px` is shown and `art_broken_data` carded; and on a PNG-enabled
   FFmpeg (Mac, Linux) opening `art_huge_6000px` under a 64 MB allocation limit never enters a picture
   decoder.
4. **The item.** The kind, classification wired through every consumer, the movement gate, cards and
   shared art, Show Audio Files, picker filters, Quick Sort and Delete with §1.1.5's sidecar rules,
   the privacy tests. *Done when*: holding Right through 5,000 tracks against 5,000 photos of the same
   folder shape on the same machine (strip open and closed, local disk and SMB), missed refreshes are
   no more than one percentage point above the photos' and frame-time p95 no more than 10% above;
   the panicking and counting sources pass every entry point; an audio-only `.mp4` shows as audio in
   the deck, the strip, Details and the play hint once classified, and hides with Show Audio Files;
   a Quick Sort whose sidecar move fails (destination made read-only between the two) either leaves the
   track and its sidecars together where they were or reports where each one is, with no copy
   deleted; a video's poster arrives no more than 10% later (p95) than today's with classification in
   front of it; and the keyboard alone reaches every new control.
5. **Playback, Details, chapters**, to the mockups. *Done when* chapter keys land on chapter starts
   (exact in samples for lossless fixtures); a corrected duration updates the bar within two frames
   of being learned; chapters past an unknown or estimated end are kept and shown without an end time;
   every new control works from the keyboard; the privacy tests pass with playback.
6. **Waveform, then spectrogram.** *Done when*, measured separately for automatic, on-click and
   while-playing analysis on the corpus: first columns within 100 ms (first packet for APE High and
   above); cancellation acknowledged within one frame and retired within one packet plus the blocked
   read; the ceilings hold, counting retiring workers; "Finish" resumes; nothing runs on a share unasked.
7. **Play Folder, gapless, media keys, now-playing**, as decided, each tested on its own: Play Folder
   follows the deck's order and the shuffle order and stops at the end; gapless meets §8.4 at the
   decoder and the Handoff test of §8.1 at sink submission; media keys
   reach the session; with the disclosure setting off, nothing but the media type reaches the system;
   quitting while playing tears down the session, device and any system registration.

## Handoff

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
