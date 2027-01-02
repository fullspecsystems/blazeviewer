//! Video playback session contracts (task #79, phase 0) — the shell-neutral model the
//! `VideoSession` (phase 4) is built on: typed library items, the session state machine's
//! states + legal transitions, the audio-clock return path, and the byte-budgeted queue
//! admission invariant.
//!
//! This is a *contract module*: pure data + pure rules, unit-tested, no I/O, no codecs.
//! The plan (`.taskmaster/plans/79-video-playback-tier2.md`, rev2) is the spec; the
//! decisions encoded here are locked there (rebuffer-don't-drift, byte-budgeted 2-3-frame
//! queue, MKV-visible-with-error → one cross-platform container list, path-only video
//! items typed *before* any `source.bytes()`).

use std::path::Path;
use std::time::Duration;

pub use blaze_decode::video::{
    video_content_type, Pace, SeekGeneration, VideoColorInfo, VideoFrame, VideoInput,
    VideoProducerEvent, VideoProducerMsg, VideoSessionId,
};
pub use blaze_decode::TrackLocator;
use blaze_source::ItemSource;

// ---------------------------------------------------------------------------
// Item model: typed classification, dispatched before any bytes() request.
// ---------------------------------------------------------------------------

/// What a scanned library entry *is* — decided at scan time from the path, carried on
/// the item, and dispatched on **before** any `ItemSource::bytes()` call. Today the
/// engine reads bytes unconditionally (`engine.rs::decode_item`); video items are
/// path-only (the platform readers stream from disk), so the type — not a convention —
/// keeps whole-file RAM reads off the video path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryItemKind {
    /// A still (or animated) image: the existing decode path, bytes-in-RAM.
    Image,
    /// A video, identified by container. Path-backed for a filesystem item (the
    /// platform readers stream it from disk); an archive entry plays from its
    /// in-RAM bytes through the `VideoInput::Bytes` seam.
    Video(VideoContainer),
    /// An archive **on disk** — a "door" (task #104). Displays as a placeholder
    /// tile; `P` enters it, which is the only thing that ever reads it. The
    /// decode path returns the tile *before* requesting bytes, so prefetching a
    /// door costs a solid-colour tile and never a decompression.
    ///
    /// Unlike [`Video`](LibraryItemKind::Video) this is decided by the item's
    /// **path**, not its name, and the asymmetry is deliberate: an archived clip
    /// is playable from RAM, but an archive inside an archive is not enterable
    /// (nesting is a non-goal). An entry has no path, so a nested archive cannot
    /// be represented as a door at all.
    Archive(blaze_source::ArchiveKind),
    /// A photo library on disk, such as Photos' (task #256). It shows a card saying Blaze
    /// doesn't support it yet. Nothing in it is read, and nothing changes it.
    PhotoLibrary,
    /// An audio file on disk (task #179), named by an extension that is only ever audio, and
    /// only while [`crate::audio::enabled`]. Never read whole: its cover and tags come from
    /// bounded reads, and it plays from the file through the restricted input (plan §5).
    Audio(crate::audio::AudioContainer),
    /// A text file, going by its name (task #173), and only while [`crate::text_file::enabled`]. Never read whole: the text view reads
    /// the rows around what's on the screen.
    Text(crate::text_file::names::TextKind),
}

impl LibraryItemKind {
    /// Whether `P` plays it in the movie bar: a video or a track.
    pub fn plays(self) -> bool {
        match self {
            LibraryItemKind::Video(_) | LibraryItemKind::Audio(_) => true,
            LibraryItemKind::Image
            | LibraryItemKind::Archive(_)
            | LibraryItemKind::Text(_)
            | LibraryItemKind::PhotoLibrary => false,
        }
    }

    /// Whether Copy, Export, Describe and text recognition take a frame of it: a picture or a
    /// video. A track's cover is the file's tags, not a frame (audio plan §5.5).
    pub fn captures_frames(self) -> bool {
        match self {
            LibraryItemKind::Image | LibraryItemKind::Video(_) => true,
            LibraryItemKind::Audio(_)
            | LibraryItemKind::Archive(_)
            | LibraryItemKind::Text(_)
            | LibraryItemKind::PhotoLibrary => false,
        }
    }

    /// Whether its picture is art found for it (an embedded cover, folder art or the card)
    /// rather than decoded from the item.
    pub fn has_art(self) -> bool {
        match self {
            LibraryItemKind::Audio(_) => true,
            LibraryItemKind::Image
            | LibraryItemKind::Video(_)
            | LibraryItemKind::Archive(_)
            | LibraryItemKind::Text(_)
            | LibraryItemKind::PhotoLibrary => false,
        }
    }
}

/// The **one cross-platform recognition list** of video containers (locked decision:
/// unsupported containers are *visible* items with a placeholder poster and a useful
/// error on play — per-file capability is a runtime property, the poster attempt is
/// the probe). Recognition ≠ playability: MKV is recognized everywhere and may only
/// play where the OS has a handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoContainer {
    /// .mp4 / .m4v
    Mp4,
    /// .mov (QuickTime) — also the Live Photo companion container; companion dedup
    /// (same-stem rule) happens at scan before classification matters.
    Mov,
    /// .mkv — Windows 10+ ships a native MF byte-stream handler (phase-0 spike
    /// verifies real coverage); macOS has none.
    Mkv,
    /// .webm — plays on Windows only with the Web Media Extensions.
    Webm,
    /// .avi
    Avi,
    /// .wmv / .asf
    Wmv,
    /// .mpg / .mpeg (MPEG-1/2 program streams)
    Mpeg,
    /// .mts / .m2ts (AVCHD camcorders)
    Avchd,
    /// .3gp / .3g2 (old phones)
    ThreeGp,
    /// .flv (Flash video, task #458). Only FFmpeg reads it, and so the next one.
    Flash,
    /// .rm / .rmvb (RealMedia, task #456)
    Real,
}

/// Whether this build plays the films and songs that only FFmpeg reads: .flv, .rm, .rmvb and .ra. Without FFmpeg, they stay with the files
/// that can't be shown. The small FFmpeg for Windows has the old decoders. H.264, which newer .flv files hold, is decoded by Windows.
pub(crate) const OLD_FILMS: bool = cfg!(any(
    all(feature = "ffvideo", not(windows)),
    all(feature = "ffprobe", windows)
));

impl VideoContainer {
    /// Classify a file extension (no dot, any case) as a recognized video container.
    /// Deliberately separate from `blaze_decode::is_supported_extension` (images); the
    /// archive predicate (`scan::is_supported_archive_entry`) is the union of both,
    /// so videos inside a ZIP/7z are indexed and typed like loose ones.
    pub fn from_extension(ext: &str) -> Option<VideoContainer> {
        Some(match ext.to_ascii_lowercase().as_str() {
            // .f4v is an MP4 by another name.
            "mp4" | "m4v" | "f4v" => VideoContainer::Mp4,
            "mov" | "qt" => VideoContainer::Mov,
            "mkv" => VideoContainer::Mkv,
            "webm" => VideoContainer::Webm,
            "avi" => VideoContainer::Avi,
            "wmv" | "asf" => VideoContainer::Wmv,
            "mpg" | "mpeg" => VideoContainer::Mpeg,
            "mts" | "m2ts" => VideoContainer::Avchd,
            "3gp" | "3g2" => VideoContainer::ThreeGp,
            "flv" if OLD_FILMS => VideoContainer::Flash,
            "rm" | "rmvb" if OLD_FILMS => VideoContainer::Real,
            _ => return None,
        })
    }

    /// Whether AVFoundation nominally handles this container — the macOS
    /// dual-backend's **level-1 route** (task #84 plan §8a): known-unsupported
    /// containers go straight to the FFmpeg session (MKV/WebM — no demuxer;
    /// WMV/ASF, MPEG-PS, AVCHD's MPEG-TS — likewise); nominally-native ones try
    /// `AVPlayer` first and fall back only on a classified failure (level 2 —
    /// which also catches the codec-inside-container cases this extension test
    /// can't see, e.g. an AVI whose codec QuickTime never shipped).
    pub fn macos_native(self) -> bool {
        match self {
            VideoContainer::Mp4
            | VideoContainer::Mov
            | VideoContainer::ThreeGp
            // AVFoundation opens *some* AVIs (MJPEG-era); level 2 catches the rest.
            | VideoContainer::Avi => true,
            VideoContainer::Mkv
            | VideoContainer::Webm
            | VideoContainer::Wmv
            | VideoContainer::Mpeg
            | VideoContainer::Avchd
            | VideoContainer::Flash
            | VideoContainer::Real => false,
        }
    }

    /// Whether a file in this container may hold only sound (audio plan §4): those are
    /// identified on the restricted input before any video work. MPEG and AVCHD are left as
    /// videos: their streams show only as packets arrive, so a header can't prove sound only.
    pub fn ambiguous(self) -> bool {
        match self {
            VideoContainer::Mp4
            | VideoContainer::Mov
            | VideoContainer::Mkv
            | VideoContainer::Webm
            | VideoContainer::Wmv
            | VideoContainer::Avi
            | VideoContainer::ThreeGp
            | VideoContainer::Flash
            | VideoContainer::Real => true,
            VideoContainer::Mpeg | VideoContainer::Avchd => false,
        }
    }

    /// Display name for HUD/panel/error copy.
    pub fn name(self) -> &'static str {
        match self {
            VideoContainer::Mp4 => "MP4",
            VideoContainer::Mov => "QuickTime",
            VideoContainer::Mkv => "MKV",
            VideoContainer::Webm => "WebM",
            VideoContainer::Avi => "AVI",
            VideoContainer::Wmv => "WMV",
            VideoContainer::Mpeg => "MPEG",
            VideoContainer::Avchd => "AVCHD",
            VideoContainer::ThreeGp => "3GP",
            VideoContainer::Flash => "Flash",
            VideoContainer::Real => "RealMedia",
        }
    }
}

/// Classify a filesystem path as a library item — the **scanner's** predicate (phase 1
/// predicate split): images + loose videos. `None` = not a library file (skip it).
/// Archive entries go through the separate `scan::is_supported_archive_entry` instead.
///
/// ⚠ This doc used to say archive scanners were images-only, "so a video inside a ZIP/7z
/// is never indexed (video items are path-only by construction)". That stopped being true
/// when archived videos gained the `VideoInput::Bytes` seam — `scan::is_supported_archive_entry`
/// is a **union** predicate (image ∪ video), and `zip_indexes_videos_under_a_union_predicate…`
/// pins it. Do not rely on "archive entries are images" or on video being path-only.
pub fn classify_library_file(path: &Path) -> Option<LibraryItemKind> {
    if let Some(said) = crate::text_file::proven::known(path) {
        return Some(said);
    }
    // Text comes last: what Blaze knows as something else stays that. Many of those files have no ending at all.
    by_its_ending(path).or_else(|| {
        let name = path.file_name()?.to_str()?;
        crate::text_file::kind_of(name).map(LibraryItemKind::Text)
    })
}

fn by_its_ending(path: &Path) -> Option<LibraryItemKind> {
    let ext = path.extension()?.to_str()?;
    if blaze_decode::is_supported_extension(ext) {
        return Some(LibraryItemKind::Image);
    }
    // Scene art is a picture (task #173): `.ans`, `.ice` and `.xb` by their names. A `.bin` is
    // one only after a look into it, which `text_file::proven` remembers and which was asked
    // before this.
    if crate::scene_art::is_picture_ending(ext) {
        return Some(LibraryItemKind::Image);
    }
    if let Some(c) = VideoContainer::from_extension(ext) {
        return Some(LibraryItemKind::Video(c));
    }
    if let Some(c) = path
        .file_name()?
        .to_str()
        .and_then(crate::audio::container_of)
    {
        return Some(LibraryItemKind::Audio(c));
    }
    // A karaoke song as a CD drive reads it, once somebody has looked (task #420). It plays as what `RawSong` makes of it.
    if let Some(blaze_source::RawBin::Song(song)) = blaze_source::RawBin::known(path) {
        let name = blaze_source::ItemSource::name(song.as_ref(), 0);
        return crate::audio::container_of(name).map(LibraryItemKind::Audio);
    }
    // Archives are doors (task #104). Classified off the **whole path**, not the
    // extension above, because `archive_kind` is the one classifier that knows
    // `.tar.gz` is not a `.gz`. Must agree with `item_kind`'s archive arm — a
    // file admitted here as a door has to decode as one.
    if blaze_source::is_photo_library(path) {
        return Some(LibraryItemKind::PhotoLibrary);
    }
    blaze_source::archive_kind(path).map(LibraryItemKind::Archive)
}

/// Give the catalog probe and the audio worker the same disc metadata.
/// Neither needs to reopen CLIPINF or wait for the other to finish.
#[cfg(any(windows, feature = "ffvideo"))]
pub(crate) fn file_input(source: &dyn ItemSource, item: usize, path: &Path) -> VideoInput {
    if let Some(movie) = source.feature(item) {
        if let Some(t) = &movie.dvd {
            return VideoInput::Dvd(t.clone());
        }
        VideoInput::BluRay {
            path: path.to_owned(),
            stream_languages: movie.stream_languages.clone(),
        }
    } else {
        VideoInput::Path(path.to_owned())
    }
}

/// Why a film from a disc can't be played, when that's plain from its first 6 KB. It only reads those of an `.m2ts`.
#[cfg(any(windows, feature = "ffvideo"))]
pub(crate) fn why_it_cant_play(input: &VideoInput) -> Option<&'static str> {
    use blaze_source::bluray::{unreadable, Unreadable};
    let (VideoInput::Path(path) | VideoInput::BluRay { path, .. }) = input else {
        return None;
    };
    let ext = path.extension()?.to_str()?;
    let why = ext.eq_ignore_ascii_case("m2ts").then(|| unreadable(path));
    Some(match why?? {
        Unreadable::Encrypted => "This video is copy-protected, so Blaze can't play it",
        Unreadable::Blank => "There's no video in this file. It may not have finished copying",
    })
}

/// What item `item` of `source` *is* — the dispatch the decode scheduler runs **before**
/// any `source.bytes()` request. A virtual disc item is an MPEG program or transport
/// stream. Other video is decided by the item **name's**
/// extension (the same rule the scanner/archive predicate admitted it under). The name
/// covers both worlds — a filesystem item's file name and an archive entry's
/// archive-relative name both end in the real extension (a `ItemSource` contract).
pub fn item_kind(source: &dyn ItemSource, item: usize) -> LibraryItemKind {
    if let Some(kind) = crate::text_file::drawing::source_of(source.name(item)) {
        return LibraryItemKind::Text(kind);
    }
    let photo = || source.path(item).is_some_and(crate::book::photo::is_on);
    if crate::text_file::names::is_book(source.name(item))
        && !crate::text_file::drawing::as_files()
        && photo()
    {
        return LibraryItemKind::Image;
    }
    file_kind(source, item)
}

/// What its small picture is of: an `.svg` has one also while the viewer shows its source.
pub fn small_kind(source: &dyn ItemSource, item: usize) -> LibraryItemKind {
    let _pictures = crate::text_file::drawing::AsFiles::now();
    item_kind(source, item)
}

/// Whether it's a book that Blaze reads (task #461).
pub fn is_book(source: &dyn ItemSource, item: usize) -> bool {
    crate::text_file::names::is_book(source.name(item))
        && matches!(file_kind(source, item), LibraryItemKind::Text(_))
}

/// Whether there can be a small picture of it. An archive or a photo library is only ever a sign for what's in there, and a text has
/// its system's icon: the decoder's stand-in for one is a clear dot, which hid the icon. A book has its cover.
pub fn has_small_picture(source: &dyn ItemSource, item: usize) -> bool {
    match small_kind(source, item) {
        LibraryItemKind::Archive(_) | LibraryItemKind::PhotoLibrary => false,
        LibraryItemKind::Text(_) => is_book(source, item),
        LibraryItemKind::Image | LibraryItemKind::Video(_) | LibraryItemKind::Audio(_) => true,
    }
}

/// What the file is, also while the viewer shows the source of a drawing instead of its picture ([`item_kind`]).
pub fn file_kind(source: &dyn ItemSource, item: usize) -> LibraryItemKind {
    if let Some(said) = source.path(item).and_then(crate::text_file::proven::known) {
        return said;
    }
    if let Some(movie) = source.feature(item) {
        return LibraryItemKind::Video(if movie.dvd.is_some() {
            VideoContainer::Mpeg
        } else {
            VideoContainer::Avchd
        });
    }
    if let Some(c) = source
        .name(item)
        .rsplit_once('.')
        .map(|(_, ext)| ext)
        .and_then(VideoContainer::from_extension)
    {
        // Identified as sound only (audio plan §4): a song from now on, for every consumer.
        if let Some(a) = identified_audio(source, item, c) {
            return LibraryItemKind::Audio(a);
        }
        return LibraryItemKind::Video(c);
    }
    if let Some(c) = crate::audio::container_of(source.name(item)) {
        return LibraryItemKind::Audio(c);
    }
    // A karaoke song in a ZIP of its own, once somebody has looked into it (task #418).
    let song = source.song_inside(item);
    if let Some(c) = song.and_then(|s| crate::audio::container_of(s.name(0))) {
        return LibraryItemKind::Audio(c);
    }
    // Doors are **path**-gated (task #104): only an archive sitting on disk is
    // enterable, so an archive entry (`path` = `None`) can never be one. This is
    // what makes nested archives unrepresentable rather than merely disallowed.
    // Still O(1) and off the event loop — `item_kind` runs on decode workers.
    if let Some(kind) = source.path(item).and_then(blaze_source::archive_kind) {
        return LibraryItemKind::Archive(kind);
    }
    if source
        .path(item)
        .is_some_and(blaze_source::is_photo_library)
    {
        return LibraryItemKind::PhotoLibrary;
    }
    if let Some(kind) = crate::text_file::kind_of(source.name(item)) {
        return LibraryItemKind::Text(kind);
    }
    LibraryItemKind::Image
}

/// The song an ambiguous container on disk has proven to be, from the identification already
/// made (`engine::proven_audio`): O(1), no I/O. `None` while audio is off, before
/// identification, and for anything that isn't sound only.
fn identified_audio(
    source: &dyn ItemSource,
    item: usize,
    c: VideoContainer,
) -> Option<crate::audio::AudioContainer> {
    identified_audio_at(source.path(item)?, c)
}

/// [`identified_audio`] for a path: what a scan asks when Show Audio Files is off, so a file
/// that only identification made a song is hidden like any other.
pub(crate) fn identified_audio_at(
    path: &Path,
    c: VideoContainer,
) -> Option<crate::audio::AudioContainer> {
    #[cfg(feature = "ffprobe")]
    {
        if !c.ambiguous() || !crate::audio::enabled() {
            return None;
        }
        let id = blaze_decode::ff_identified(path)?;
        (id.identity == blaze_decode::Identity::AudioOnly).then_some(match c {
            VideoContainer::Mkv | VideoContainer::Webm => crate::audio::AudioContainer::Matroska,
            VideoContainer::Wmv => crate::audio::AudioContainer::Wma,
            VideoContainer::Real => crate::audio::AudioContainer::Real,
            VideoContainer::Flash => crate::audio::AudioContainer::Flash,
            // An AVI holding only sound is a RIFF file, as a WAV is.
            VideoContainer::Avi => crate::audio::AudioContainer::Wav,
            _ => crate::audio::AudioContainer::Mp4,
        })
    }
    #[cfg(not(feature = "ffprobe"))]
    {
        let _ = (path, c);
        None
    }
}

/// Whether a file is a **photo**: a still that can own a Live Photo's movie.
///
/// To the deck a PDF, a drawing, a 3D model and a piece of scene art are images as well, and
/// none of them is a photo: `intro.ans` and `intro.mov` are a piece and a film. Whoever hides
/// a movie behind its still (the scan) or takes it along when the still is moved, renamed or
/// deleted (the filing) asks here, so that they can't disagree.
///
/// Scene art goes by its ending, which covers a `.bin`, an `.adf` or an `.nfo` that a look has
/// found to be a picture: with one of those endings nothing else is an image.
pub fn is_photo(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let ending = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    matches!(classify_library_file(path), Some(LibraryItemKind::Image))
        && !blaze_decode::pdf::is_pdf(name)
        && !blaze_decode::is_drawn_to_fit(ending)
        && !blaze_decode::is_scene_extension(ending)
}

/// Whether `path` is a Live-Photo *companion candidate* — a `.mov`/`.qt` video, the only
/// container Apple pairs with a still (`IMG_1234.HEIC` + `IMG_1234.MOV`). The scan-side
/// dedup hides exactly these when a same-stem image sits in the same directory; an
/// `IMG_1234.mp4` next to `IMG_1234.jpg` is *not* a companion and stays visible.
pub fn is_companion_candidate(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mov") || e.eq_ignore_ascii_case("qt"))
}

/// The pairing key for companion dedup: (parent directory, lowercased stem). Same-stem
/// matching is per-directory — recursive scans never pair across folders.
pub fn companion_key(path: &Path) -> Option<(std::path::PathBuf, String)> {
    let parent = path.parent()?.to_path_buf();
    // Letter by letter, as the scan sorts (`blaze_source::order`). `str::to_lowercase` treats a
    // Greek sigma at the end of a word differently, and a pair would come apart.
    let stem = path.file_stem()?.to_str()?;
    let stem = stem.chars().flat_map(char::to_lowercase).collect();
    Some((parent, stem))
}

/// Everything the UI knows about a video before (and without) playing it. Flows from
/// the platform reader at poster time — **never** from a whole-file RAM read; every
/// field the reader can't cheaply report stays `None`/default. Supplements
/// `PhotoMeta.animated` rather than forcing video through `Option<AnimationKind>`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VideoMetadata {
    /// Media duration, when the container reports one (VFR/streams may not).
    pub duration: Option<Duration>,
    pub container: Option<VideoContainer>,
    /// Human codec name as the reader reports it (e.g. "H.264", "HEVC").
    pub codec: Option<String>,
    /// Source pixel dimensions (pre-rotation), when known.
    pub dims: Option<(u32, u32)>,
    /// Display rotation in degrees CW the reader says the container requests
    /// (0/90/180/270). Platform paths that pre-rotate (MF advanced processing)
    /// report 0 here — the field describes what the *consumer* must still apply.
    pub rotation: u16,
    /// Whether the container has an audio track. `None` = not probed yet.
    pub has_audio: Option<bool>,
}

/// A media duration for the panel/HUD: `m:ss` under an hour, `h:mm:ss` above
/// (`0:07`, `3:05`, `1:02:07`). Sub-second clips round to `0:01` so a real clip
/// never reads as empty.
pub fn format_video_duration(d: Duration) -> String {
    let total = d
        .as_secs_f64()
        .round()
        .max(if d.is_zero() { 0.0 } else { 1.0 }) as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

// ---------------------------------------------------------------------------
// Session state machine: states + legal transitions (pure rules, tested).
// ---------------------------------------------------------------------------

/// The `VideoSession` lifecycle (plan rev2):
/// `Opening → Buffering → Playing ⇄ Paused → Seeking → Buffering → … → Ended`,
/// with `Failed` and `Stopped` terminal. A separate machine from `Playback`
/// (Live Photos / GIF / avis stay untouched).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoSessionState {
    /// Reader/producer being created; nothing decoded yet.
    Opening,
    /// Filling the preroll (2 frames + audio ready-or-absent) — initial fill,
    /// post-seek refill, and mid-play rebuffer all land here.
    Buffering,
    Playing,
    Paused,
    /// A seek target is being landed (flush → reposition → decode-forward).
    Seeking,
    /// EOS reached: the true last frame stays parked; replay starts a fresh landing
    /// at t=0.
    Ended,
    /// Terminal: producer/audio failure surfaced to the user (no audio ≠ Failed —
    /// audio-absent playback is silent, not dead).
    Failed,
    /// Terminal: torn down (navigation, explicit stop). Resources retire in the
    /// background; a new play is a new session with a fresh id.
    Stopped,
}

impl VideoSessionState {
    /// No further transitions leave these states — a new session id is the only exit.
    pub fn is_terminal(self) -> bool {
        matches!(self, VideoSessionState::Failed | VideoSessionState::Stopped)
    }

    /// The legal transition relation. Everything not listed is a contract violation
    /// (phase 4's session asserts on it in debug).
    pub fn can_transition_to(self, to: VideoSessionState) -> bool {
        use VideoSessionState::*;
        // Failure and teardown can interrupt any non-terminal state.
        if self.is_terminal() {
            return false;
        }
        if matches!(to, Failed | Stopped) {
            return true;
        }
        matches!(
            (self, to),
            // Preroll after open; an empty/instant EOS stream can end from Buffering.
            (Opening, Buffering)
                | (Buffering, Playing)
                | (Buffering, Paused)   // seek-while-paused refills, then stays paused
                | (Buffering, Ended)
                | (Buffering, Seeking)  // a held scrub supersedes mid-fill (latest-value)
                | (Playing, Paused)
                | (Playing, Seeking)
                | (Playing, Buffering)  // rebuffer-don't-drift underrun
                | (Playing, Ended)
                | (Paused, Playing)
                | (Paused, Seeking)
                | (Seeking, Buffering)
                | (Ended, Seeking) // replay = land t=0 through the seek path
        )
    }
}

// ---------------------------------------------------------------------------
// Audio clock return path (new core⇄shell contract; wiring lands in phase 5).
// ---------------------------------------------------------------------------

/// What the platform audio player is doing, from the session's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioClockState {
    Opening,
    Playing,
    Paused,
    Buffering,
    Ended,
    /// Audio is broken (missing codec, device loss). Playback continues silently on
    /// the monotonic clock.
    Failed,
    /// The item has no audio track — expected, not an error.
    Absent,
}

/// One sample of the audio clock, flowing shell → core ~4×/s. Master clock when
/// audio is present and playing; between samples the session extrapolates via
/// monotonic time with small bounded corrections, and **hard re-anchors** (never
/// smooths) on pause/seek/rebuffer.
///
/// `sampled_at_monotonic` is the shell's monotonic timestamp for when `position` was
/// read, as a duration from an epoch both sides share (the session's start instant) —
/// a plain `Duration` keeps the contract `Instant`-free and testable.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioClockSample {
    /// Guards against a straggler sample from a replaced player re-anchoring a new
    /// session.
    pub session_id: VideoSessionId,
    pub state: AudioClockState,
    /// Media position of the audio track at the sample instant.
    pub position: Duration,
    /// Monotonic time the position was read, relative to the session clock epoch.
    pub sampled_at_monotonic: Duration,
    /// Device latency already subtracted by the player, when known. Diagnostic only.
    pub output_latency: Option<Duration>,
    /// How fast what's heard goes, when the player says so. After a change it's the old speed until the
    /// new one has got to the speakers (task #201).
    pub speed: Option<f32>,
}

// ---------------------------------------------------------------------------
// Byte-budgeted queue admission (locked decision: bytes, not frames).
// ---------------------------------------------------------------------------

/// Hard frame-count ceiling on decoded frames **queued plus in flight** (the
/// session's accounting charges granted credits against this cap too).
///
/// This is the **runaway guard, not the working budget** — bytes are the locked
/// sizing decision (below). Raised 4 → 30 (macos-video-smoothness follow-up,
/// owner-observed SMB stutters): at 4 the cap bound *every* sub-4K clip to
/// ~165 ms of lookahead @ 24 fps, while measured SMB read spikes reach ~273 ms —
/// one spike outlasted the whole buffer, a stutter every couple of minutes. At
/// 30 the byte budget binds first for everything 1080p-RGBA and larger (24
/// frames ≈ 1 s @ 24 fps for 1080p; 4K fp16 unchanged at ~3), and the cap still
/// stops tiny-frame clips from queueing unbounded decode-ahead. Worst-case RAM
/// is unchanged — the byte budget was always the ceiling; small frames may now
/// actually use it.
pub const VIDEO_QUEUE_MAX_FRAMES: usize = 30;

/// The byte budget for queued + in-flight decoded frames: 3× one fitted 4K
/// RGBA16F frame (~190 MiB, constant — the overhaul plan 1A sizing). Sized so
/// the *largest supported non-exceptional frame* (4K HDR fp16, 8 B/px) keeps two
/// queued frames plus one in-flight decode: the old 3×RGBA8 budget (~95 MiB)
/// admitted only ONE fp16 frame, which deadlocked the 2-frame preroll (R1) —
/// and anything that serializes the credit round-trip plays below real time
/// (the owner-reported 2/3× on a 4K60 HEVC clip). This byte cap is what binds
/// for 1080p-and-up frames now that [`VIDEO_QUEUE_MAX_FRAMES`] is the tiny-frame
/// guard rather than the working limit. Admission still enforces the one-frame
/// exception when a single fitted frame (8K) exceeds the whole budget, and
/// preroll clamps to what the budget actually admits.
pub const VIDEO_QUEUE_BYTE_BUDGET: u64 = 3 * 3840 * 2160 * 8;

/// Pure admission rule for the producer→session frame queue. The session owns one;
/// the producer receives *credits* only when `admits` says the next frame fits, so
/// backpressure is demand-driven and a full queue can never deafen the command
/// channel.
///
/// Invariant (unit-tested here, structurally re-asserted by the phase-4 queue):
/// `queued_bytes ≤ max(budget, largest_single_frame) ∧ queued_frames ≤ max_frames`.
#[derive(Debug, Clone, Copy)]
pub struct VideoQueueBudget {
    pub max_bytes: u64,
    pub max_frames: usize,
}

impl Default for VideoQueueBudget {
    fn default() -> Self {
        VideoQueueBudget {
            max_bytes: VIDEO_QUEUE_BYTE_BUDGET,
            max_frames: VIDEO_QUEUE_MAX_FRAMES,
        }
    }
}

impl VideoQueueBudget {
    /// May a frame of `frame_bytes` join a queue currently holding `queued_frames`
    /// frames totalling `queued_bytes`?
    ///
    /// - The frame cap always binds.
    /// - Within the byte budget: admit while `queued_bytes + frame_bytes ≤ max_bytes`.
    /// - **One-frame exception:** a single frame larger than the whole budget is
    ///   admitted only into an *empty* queue (playback must not wedge on 8K video),
    ///   and nothing more is admitted behind it until it drains.
    pub fn admits(&self, queued_bytes: u64, queued_frames: usize, frame_bytes: u64) -> bool {
        if queued_frames >= self.max_frames {
            return false;
        }
        if frame_bytes > self.max_bytes {
            return queued_frames == 0;
        }
        queued_bytes.saturating_add(frame_bytes) <= self.max_bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use VideoSessionState::*;

    // --- item model -------------------------------------------------------

    /// The scan pairs a Live Photo as names go by in order, so what sorts together must pair.
    /// A photo is what a camera or a paint program makes. What Blaze draws from a description
    /// (a page, a drawing, a model, a screen of characters) is an image in the deck and no photo.
    #[test]
    fn a_photo_is_an_image_thats_neither_drawn_nor_a_page_nor_scene_art() {
        let photo = |name: &str| is_photo(std::path::Path::new(name));
        for name in ["a.jpg", "dir/b.PNG", "c.cr3", "d.avif", "e.gif", "f.tiff"] {
            assert!(photo(name), "{name}");
        }
        for name in [
            "a.pdf", "b.svg", "c.stl", "d.dxf", "e.ans", "f.ICE", "g.xb", "h.idf", "i.tnd",
            "j.mov", "k.mp3", "l.zip", "m.txt", "n.nfo", "o.bin", "p.adf", "noending", "",
        ] {
            assert!(!photo(name), "{name}");
        }
        // A `.bin` that a look found to be scene art is an image from then on, and no photo.
        let dir = tempfile::tempdir().unwrap();
        let screen = dir.path().join("screen.bin");
        std::fs::write(&screen, [0xDB, 0x1F].repeat(160)).unwrap();
        crate::scene_art::look_into_bin(&screen);
        assert_eq!(classify_library_file(&screen), Some(LibraryItemKind::Image));
        assert!(!is_photo(&screen));
    }

    #[test]
    fn names_that_sort_together_have_one_companion_key() {
        let key = |n: &str| companion_key(std::path::Path::new(n)).unwrap().1;
        for (still, movie) in [("AΣ1.jpg", "Aσ1.mov"), ("ΟΔΟΣ.heic", "οδοσ.mov")] {
            assert_eq!(key(still), key(movie));
        }
    }

    #[test]
    fn container_classification_covers_the_locked_list_and_nothing_else() {
        assert_eq!(
            VideoContainer::from_extension("MP4"),
            Some(VideoContainer::Mp4)
        );
        assert_eq!(
            VideoContainer::from_extension("m4v"),
            Some(VideoContainer::Mp4)
        );
        assert_eq!(
            VideoContainer::from_extension("MoV"),
            Some(VideoContainer::Mov)
        );
        assert_eq!(
            VideoContainer::from_extension("mkv"),
            Some(VideoContainer::Mkv)
        );
        assert_eq!(
            VideoContainer::from_extension("webm"),
            Some(VideoContainer::Webm)
        );
        assert_eq!(
            VideoContainer::from_extension("m2ts"),
            Some(VideoContainer::Avchd)
        );
        assert_eq!(
            VideoContainer::from_extension("3gp"),
            Some(VideoContainer::ThreeGp)
        );
        // Images, junk, and empty never classify as video.
        for not_video in ["jpg", "heic", "avif", "gif", "docx", "", "mp3", "wav"] {
            assert_eq!(
                VideoContainer::from_extension(not_video),
                None,
                "{not_video}"
            );
        }
    }

    /// Only where something plays them (#456, #458).
    #[test]
    fn old_films_are_films_where_ffmpeg_reads_them() {
        let of = VideoContainer::from_extension;
        assert_eq!(of("F4V"), Some(VideoContainer::Mp4), "an MP4 everywhere");
        for (ending, film) in [
            ("flv", VideoContainer::Flash),
            ("rm", VideoContainer::Real),
            ("RMVB", VideoContainer::Real),
        ] {
            assert_eq!(of(ending), OLD_FILMS.then_some(film), "{ending}");
        }
        let _on = crate::audio::force(true);
        let song = crate::audio::AudioContainer::from_extension("ra");
        assert_eq!(song.is_some(), OLD_FILMS);
        assert!(!VideoContainer::Real.macos_native() && !VideoContainer::Flash.macos_native());
    }

    #[test]
    fn video_and_image_extension_sets_are_disjoint() {
        // The predicate split's core guarantee: nothing is both an image
        // (bytes-decoded) and a video (streamed by the platform readers).
        for ext in [
            "mp4", "m4v", "mov", "qt", "mkv", "webm", "avi", "wmv", "asf", "mpg", "mpeg", "mts",
            "m2ts", "3gp", "3g2",
        ] {
            assert!(
                VideoContainer::from_extension(ext).is_some(),
                "{ext} should classify"
            );
            assert!(
                !blaze_decode::is_supported_extension(ext),
                "{ext} must not be an image extension"
            );
        }
    }

    #[test]
    fn what_each_kind_offers() {
        let audio = LibraryItemKind::Audio(crate::audio::AudioContainer::Flac);
        let video = LibraryItemKind::Video(VideoContainer::Mp4);
        assert!(audio.plays() && video.plays() && !LibraryItemKind::Image.plays());
        assert!(!audio.captures_frames() && video.captures_frames());
        assert!(LibraryItemKind::Image.captures_frames());
        assert!(audio.has_art() && !video.has_art() && !LibraryItemKind::Image.has_art());
        let door = LibraryItemKind::Archive(blaze_source::ArchiveKind::Zip);
        assert!(!door.plays() && !door.captures_frames() && !door.has_art());
    }

    #[test]
    fn audio_files_are_listed_only_when_audio_is_on() {
        use std::path::PathBuf;
        let song = PathBuf::from(r"C:\music\song.FLAC");
        {
            let _off = crate::audio::force(false);
            assert_eq!(classify_library_file(&song), None, "not listed at all");
            assert!(!crate::scan::admits_library_file(
                &song,
                crate::scan::Shown::ALL
            ));
        }
        let _on = crate::audio::force(true);
        assert_eq!(
            classify_library_file(&song),
            Some(LibraryItemKind::Audio(crate::audio::AudioContainer::Flac))
        );
        assert!(crate::scan::admits_library_file(
            &song,
            crate::scan::Shown::ALL
        ));
        // Ambiguous containers stay videos until identified (plan §4).
        assert_eq!(
            classify_library_file(&PathBuf::from(r"C:\music\song.m4v")),
            Some(LibraryItemKind::Video(VideoContainer::Mp4))
        );
        let src = blaze_source::FsSource::new(vec![song]);
        assert_eq!(
            item_kind(&src, 0),
            LibraryItemKind::Audio(crate::audio::AudioContainer::Flac)
        );
    }

    #[test]
    fn classify_library_file_splits_images_videos_and_junk() {
        use std::path::PathBuf;
        assert_eq!(
            classify_library_file(&PathBuf::from(r"C:\pics\a.JPG")),
            Some(LibraryItemKind::Image)
        );
        // HEIC is an image only where a still decoder exists (WIC on Windows, ImageIO on
        // macOS, `libheif` on Linux). Mirror `is_supported_extension` so classify's answer
        // is asserted correctly in every build config rather than assuming Windows/macOS.
        let heic_kind =
            blaze_decode::is_supported_extension("heic").then_some(LibraryItemKind::Image);
        assert_eq!(
            classify_library_file(&PathBuf::from(r"C:\pics\a.heic")),
            heic_kind
        );
        assert_eq!(
            classify_library_file(&PathBuf::from(r"C:\pics\clip.MP4")),
            Some(LibraryItemKind::Video(VideoContainer::Mp4))
        );
        assert_eq!(
            classify_library_file(&PathBuf::from(r"C:\pics\clip.mkv")),
            Some(LibraryItemKind::Video(VideoContainer::Mkv))
        );
        assert_eq!(
            classify_library_file(&PathBuf::from(r"C:\pics\note.docx")),
            None
        );
        assert_eq!(
            classify_library_file(&PathBuf::from(r"C:\pics\noext")),
            None
        );
    }

    /// Task #151: a 3MF is a ZIP on disk, and must never become an archive **door** — it is
    /// an image item whose decoder renders the model. `archive_kind` is extension-only today,
    /// which is what keeps it so; this pins it against a "smarter" magic-sniffing classifier.
    #[test]
    fn three_d_models_are_image_items_never_doors() {
        use blaze_source::FsSource;
        use std::path::PathBuf;
        for name in ["part.stl", "scan.obj", "plate.3mf", "Plate.gcode.3MF"] {
            let path = PathBuf::from(r"C:\prints").join(name);
            assert_eq!(blaze_source::archive_kind(&path), None, "{name}");
            assert_eq!(
                classify_library_file(&path),
                Some(LibraryItemKind::Image),
                "{name}"
            );
            let src = FsSource::new(vec![path]);
            assert_eq!(item_kind(&src, 0), LibraryItemKind::Image, "{name}");
        }
        // And a model inside an archive is indexed like a loose one (a ZIP of STLs).
        assert!(crate::scan::is_supported_archive_entry("stl"));
        assert!(crate::scan::is_supported_archive_entry("3mf"));
    }

    #[test]
    fn item_kind_types_fs_videos_by_name() {
        use blaze_source::FsSource;
        use std::path::PathBuf;
        // Paths need not exist — classification is pure (no I/O before dispatch).
        let src = FsSource::new(vec![
            PathBuf::from(r"C:\nope\a.jpg"),
            PathBuf::from(r"C:\nope\b.mov"),
            PathBuf::from(r"C:\nope\c.webm"),
        ]);
        assert_eq!(item_kind(&src, 0), LibraryItemKind::Image);
        assert_eq!(
            item_kind(&src, 1),
            LibraryItemKind::Video(VideoContainer::Mov)
        );
        assert_eq!(
            item_kind(&src, 2),
            LibraryItemKind::Video(VideoContainer::Webm)
        );
        // Out of range degrades to Image (empty name), matching the bytes-decode fallback.
        assert_eq!(item_kind(&src, 99), LibraryItemKind::Image);
    }

    /// Archive entries classify by their entry name — a video inside a ZIP/7z is a
    /// typed `Video` item exactly like a loose one (it plays from RAM bytes).
    #[test]
    fn item_kind_types_archive_video_entries_by_name() {
        struct FakeArchive;
        impl blaze_source::ItemSource for FakeArchive {
            fn len(&self) -> usize {
                2
            }
            fn name(&self, i: usize) -> &str {
                ["folder/clip.MP4", "folder/photo.jpg"][i]
            }
            fn bytes(&self, _i: usize) -> std::io::Result<Vec<u8>> {
                unreachable!("item_kind must never read bytes")
            }
        }
        assert_eq!(
            item_kind(&FakeArchive, 0),
            LibraryItemKind::Video(VideoContainer::Mp4)
        );
        assert_eq!(item_kind(&FakeArchive, 1), LibraryItemKind::Image);
    }

    #[test]
    fn companion_candidates_are_mov_qt_only_and_keys_are_per_directory() {
        use std::path::PathBuf;
        assert!(is_companion_candidate(&PathBuf::from(r"D:\p\IMG_1.MOV")));
        assert!(is_companion_candidate(&PathBuf::from(r"D:\p\IMG_1.qt")));
        assert!(!is_companion_candidate(&PathBuf::from(r"D:\p\IMG_1.mp4")));
        assert!(!is_companion_candidate(&PathBuf::from(r"D:\p\IMG_1.jpg")));
        let a = companion_key(&PathBuf::from(r"D:\p\IMG_1.MOV")).unwrap();
        let b = companion_key(&PathBuf::from(r"D:\p\img_1.HEIC")).unwrap();
        let c = companion_key(&PathBuf::from(r"D:\q\IMG_1.HEIC")).unwrap();
        assert_eq!(a, b, "case-insensitive stem, same dir");
        assert_ne!(a, c, "different directory never pairs");
    }

    #[test]
    fn durations_format_like_a_player() {
        use std::time::Duration as D;
        assert_eq!(format_video_duration(D::from_secs(0)), "0:00");
        assert_eq!(format_video_duration(D::from_millis(400)), "0:01");
        assert_eq!(format_video_duration(D::from_secs(7)), "0:07");
        assert_eq!(format_video_duration(D::from_secs(185)), "3:05");
        assert_eq!(format_video_duration(D::from_secs(3727)), "1:02:07");
    }

    #[test]
    fn metadata_defaults_leave_everything_unknown() {
        let m = VideoMetadata::default();
        assert_eq!(m.duration, None);
        assert_eq!(m.codec, None);
        assert_eq!(m.dims, None);
        assert_eq!(m.has_audio, None);
        assert_eq!(m.rotation, 0);
    }

    // --- state machine ----------------------------------------------------

    const ALL: [VideoSessionState; 8] = [
        Opening, Buffering, Playing, Paused, Seeking, Ended, Failed, Stopped,
    ];

    #[test]
    fn terminals_absorb() {
        for from in [Failed, Stopped] {
            for to in ALL {
                assert!(!from.can_transition_to(to), "{from:?} → {to:?}");
            }
        }
    }

    #[test]
    fn every_live_state_can_fail_or_stop() {
        for from in ALL.iter().filter(|s| !s.is_terminal()) {
            assert!(from.can_transition_to(Failed), "{from:?} → Failed");
            assert!(from.can_transition_to(Stopped), "{from:?} → Stopped");
        }
    }

    #[test]
    fn the_happy_path_is_legal() {
        // Open → preroll → play → pause → resume → seek → refill → play → end → replay.
        let path = [
            Opening, Buffering, Playing, Paused, Playing, Seeking, Buffering, Playing, Ended,
            Seeking, Buffering, Playing,
        ];
        for w in path.windows(2) {
            assert!(w[0].can_transition_to(w[1]), "{:?} → {:?}", w[0], w[1]);
        }
    }

    #[test]
    fn rebuffer_and_paused_seek_are_legal() {
        // Underrun: Playing → Buffering (freeze) → Playing (re-anchored resume).
        assert!(Playing.can_transition_to(Buffering));
        assert!(Buffering.can_transition_to(Playing));
        // Seek while paused: Paused → Seeking → Buffering → Paused (stays paused).
        assert!(Paused.can_transition_to(Seeking));
        assert!(Seeking.can_transition_to(Buffering));
        assert!(Buffering.can_transition_to(Paused));
    }

    #[test]
    fn nonsense_transitions_are_rejected() {
        assert!(
            !Opening.can_transition_to(Playing),
            "no play without preroll"
        );
        assert!(!Opening.can_transition_to(Seeking));
        assert!(!Playing.can_transition_to(Opening));
        assert!(
            !Ended.can_transition_to(Playing),
            "replay lands via Seeking"
        );
        assert!(!Ended.can_transition_to(Buffering));
        assert!(
            !Paused.can_transition_to(Buffering),
            "paused holds its frame"
        );
        assert!(!Seeking.can_transition_to(Playing), "a seek refills first");
        assert!(
            Buffering.can_transition_to(Seeking),
            "a held scrub supersedes mid-fill (latest-value)"
        );
        for s in ALL {
            assert!(!s.can_transition_to(s), "no self-loops: {s:?}");
        }
    }

    // --- byte budget --------------------------------------------------------

    /// One fitted 4K RGBA8 frame.
    const FRAME_4K: u64 = 3840 * 2160 * 4;
    /// One fitted 4K RGBA16F (HDR) frame — the budget's sizing unit (plan 1A).
    const FRAME_4K_F16: u64 = 3840 * 2160 * 8;

    #[test]
    fn budget_is_three_fitted_4k_fp16_frames() {
        assert_eq!(VIDEO_QUEUE_BYTE_BUDGET, 3 * FRAME_4K_F16);
        // ~190 MiB — constant and documented (queue + in-flight, see the consts).
        let b = VideoQueueBudget::default();
        assert!(b.max_bytes < 200 * 1024 * 1024);
        assert_eq!(b.max_frames, VIDEO_QUEUE_MAX_FRAMES);
    }

    #[test]
    fn admits_within_budget_up_to_the_frame_cap() {
        let b = VideoQueueBudget::default();
        // A tiny frame (audio-cover-art-sized video): bytes never bind, the
        // frame cap is the runaway guard.
        let f = 64 * 64 * 4u64;
        for n in 0..b.max_frames {
            assert!(b.admits(n as u64 * f, n, f), "frame {n} admits");
        }
        assert!(
            !b.admits(b.max_frames as u64 * f, b.max_frames, f),
            "frame cap"
        );
    }

    /// The SMB-stutter fix (macos-video-smoothness follow-up): a 1080p RGBA
    /// clip buffers ~1 s of frames (24 @ 24 fps) — the byte budget binds, not
    /// the old 4-frame cap that a single ~273 ms network read spike outlasted.
    #[test]
    fn a_1080p_clip_buffers_about_a_second() {
        let b = VideoQueueBudget::default();
        let f = 1920 * 1080 * 4u64;
        let mut queued = 0u64;
        let mut frames = 0usize;
        while b.admits(queued, frames, f) {
            queued += f;
            frames += 1;
        }
        assert_eq!(frames, 24, "byte budget admits exactly 24 1080p frames");
        assert!(frames < b.max_frames, "bytes bind before the frame cap");
    }

    #[test]
    fn byte_budget_binds_for_4k_fp16() {
        let b = VideoQueueBudget::default();
        assert!(b.admits(0, 0, FRAME_4K_F16));
        assert!(b.admits(FRAME_4K_F16, 1, FRAME_4K_F16));
        assert!(
            b.admits(2 * FRAME_4K_F16, 2, FRAME_4K_F16),
            "exactly at budget"
        );
        assert!(
            !b.admits(3 * FRAME_4K_F16, 3, FRAME_4K_F16),
            "fourth 4K fp16 frame exceeds bytes before the frame cap"
        );
        // SDR 4K RGBA8: the byte budget admits exactly six.
        assert!(b.admits(5 * FRAME_4K, 5, FRAME_4K), "sixth fits exactly");
        assert!(
            !b.admits(6 * FRAME_4K, 6, FRAME_4K),
            "seventh exceeds bytes"
        );
    }

    #[test]
    fn oversized_single_frame_only_enters_an_empty_queue() {
        let b = VideoQueueBudget::default();
        let f8k = 7680 * 4320 * 8u64; // one 8K fp16 frame > the whole budget
        assert!(f8k > b.max_bytes);
        assert!(b.admits(0, 0, f8k), "one-frame exception");
        assert!(!b.admits(f8k, 1, f8k), "never two oversized frames");
        assert!(
            !b.admits(f8k, 1, 1024),
            "nothing rides behind an oversized frame"
        );
    }

    #[test]
    fn admission_preserves_the_invariant_for_any_admitted_sequence() {
        // Structural property check: replay random-ish admit/pop traffic and assert
        // the invariant after every admitted frame. Deterministic pattern (no RNG on
        // purpose — reproducible), mixing tiny, 4K, and oversized frames.
        let b = VideoQueueBudget::default();
        let sizes = [
            1024u64,
            FRAME_4K,
            7680 * 4320 * 4,
            FRAME_4K / 2,
            333,
            FRAME_4K,
        ];
        let mut queue: Vec<u64> = Vec::new();
        for step in 0..1000usize {
            let f = sizes[step % sizes.len()];
            let bytes: u64 = queue.iter().sum();
            if b.admits(bytes, queue.len(), f) {
                queue.push(f);
                let now: u64 = queue.iter().sum();
                let largest = *queue.iter().max().unwrap();
                assert!(
                    now <= b.max_bytes.max(largest),
                    "byte invariant broke at step {step}: {now}"
                );
                assert!(queue.len() <= b.max_frames, "frame invariant at {step}");
            }
            // Drain one frame every other step (consumer pace).
            if step % 2 == 1 && !queue.is_empty() {
                queue.remove(0);
            }
        }
    }

    // --- archive doors (task #104) ----------------------------------------

    /// A filesystem-backed item: it has a `path`, like `FsSource`.
    struct DiskSource(PathBuf);
    impl blaze_source::ItemSource for DiskSource {
        fn len(&self) -> usize {
            1
        }
        fn name(&self, _i: usize) -> &str {
            self.0.file_name().and_then(|n| n.to_str()).unwrap_or("")
        }
        fn path(&self, _i: usize) -> Option<&Path> {
            Some(&self.0)
        }
        fn bytes(&self, _i: usize) -> std::io::Result<Vec<u8>> {
            panic!("a door must never have its bytes read")
        }
    }

    /// An archive **entry**: a name but no path — what a Zip/7z source looks like.
    struct EntrySource(String);
    impl blaze_source::ItemSource for EntrySource {
        fn len(&self) -> usize {
            1
        }
        fn name(&self, _i: usize) -> &str {
            &self.0
        }
        fn bytes(&self, _i: usize) -> std::io::Result<Vec<u8>> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn an_archive_on_disk_is_a_door() {
        for (file, want) in [
            ("holiday.zip", blaze_source::ArchiveKind::Zip),
            ("holiday.7z", blaze_source::ArchiveKind::SevenZ),
            ("book.cbz", blaze_source::ArchiveKind::Zip),
            ("book.cbr", blaze_source::ArchiveKind::Rar),
            ("stuff.rar", blaze_source::ArchiveKind::Rar),
        ] {
            let src = DiskSource(PathBuf::from("/photos").join(file));
            assert_eq!(
                item_kind(&src, 0),
                LibraryItemKind::Archive(want),
                "{file} should be a door"
            );
        }
    }

    /// The reason the archive arm is **path**-based rather than name-based: a
    /// name-based classifier splits on the last dot and sees `gz`, which is not
    /// a `.tar.gz`. `archive_kind` takes the whole path and gets it right.
    #[test]
    fn a_tar_gz_door_is_not_mistaken_for_a_gz() {
        let src = DiskSource(PathBuf::from("/photos/backup.tar.gz"));
        assert_eq!(
            item_kind(&src, 0),
            LibraryItemKind::Archive(blaze_source::ArchiveKind::TarGz)
        );
    }

    /// Nested archives are a non-goal, and the typing makes them unrepresentable
    /// rather than forbidden: an archive entry has no `path`, so it can never be
    /// a door — no rule, no guard to forget.
    #[test]
    fn an_archive_inside_an_archive_is_never_a_door() {
        let src = EntrySource("inner.zip".to_string());
        assert_eq!(
            item_kind(&src, 0),
            LibraryItemKind::Image,
            "a .zip entry has no path, so it cannot be a door"
        );
    }

    /// Videos keep their **name**-based rule: an archived clip plays from RAM
    /// through `VideoInput::Bytes`, so it must still type as a video with no path.
    #[test]
    fn an_archived_video_still_types_as_video_without_a_path() {
        let src = EntrySource("clip.mp4".to_string());
        assert_eq!(
            item_kind(&src, 0),
            LibraryItemKind::Video(VideoContainer::Mp4)
        );
    }

    #[test]
    fn the_scanner_admits_archives_as_library_items() {
        assert_eq!(
            classify_library_file(Path::new("/p/a.zip")),
            Some(LibraryItemKind::Archive(blaze_source::ArchiveKind::Zip))
        );
        assert_eq!(
            classify_library_file(Path::new("/p/a.tar.zst")),
            Some(LibraryItemKind::Archive(blaze_source::ArchiveKind::TarZst))
        );
        // Images and videos keep their existing answers; junk stays skipped.
        assert_eq!(
            classify_library_file(Path::new("/p/a.jpg")),
            Some(LibraryItemKind::Image)
        );
        assert_eq!(
            classify_library_file(Path::new("/p/a.mp4")),
            Some(LibraryItemKind::Video(VideoContainer::Mp4))
        );
        assert_eq!(classify_library_file(Path::new("/p/a.docx")), None);
    }

    /// The scanner's gate and the decode dispatch must agree, or an item is
    /// admitted as one kind and decoded as another.
    #[test]
    fn the_scanner_and_the_decode_dispatch_agree_on_a_disk_archive() {
        let p = PathBuf::from("/photos/holiday.7z");
        let src = DiskSource(p.clone());
        assert_eq!(classify_library_file(&p), Some(item_kind(&src, 0)));
    }
}
