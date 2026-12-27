//! The off-thread **Details probe** (task #98, phase 2, and #312 for photos).
//!
//! Opening a container to read its stream table is not something the event loop should
//! ever wait on. It was ~15–25 ms for the basic facts, the track catalog asks the demuxer
//! for more, and neither number is the one that matters: a damaged container, a file on a
//! slow network share, or a codec that makes the OS reader work hard can take
//! *arbitrarily* long. A synchronous probe turns any of those into a visible hitch on the
//! very keypress that opened the Inspector.
//!
//! So the probe runs on a worker and the result is picked up in `tick`, exactly like the
//! OCR scan ([`crate::image_text::TextScan`]) — same shape, same staleness discipline, so
//! there is one async-panel pattern in the core rather than two.
//!
//! **A photo's facts come with its pixels** ([`of_photo`]): whoever decodes it has all of its bytes. It's only read here
//! when they didn't, so for a photo that can't be drawn, and for the raw text of an AI image. A photo library's files are in
//! RAM already, or not here at all, so those never come this way.

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use blaze_source::ItemSource;

use crate::app_core::ItemDetails;

/// An in-flight Details probe. Held as a single `Option` on the core: replacing it drops
/// the receiver, the worker's `send` fails, and its thread exits quietly — so replacement
/// *is* cancellation, and no separate request id is needed to tell an old result from a
/// new one (the old one can no longer be received at all).
pub struct DetailsProbe {
    /// The deck generation when the probe was requested. Item indices are reassigned on a
    /// playlist rebuild, so a result minted against an older deck names a *different file*
    /// and must be dropped.
    pub gen: u64,
    pub item: usize,
    /// The item's name when the probe was requested. The generation guards a rebuild; this
    /// guards the subtler case — the deck being re-sourced such that index `item` now
    /// points at another file. Cheap (one `String` per probe, off the hot path) and it
    /// makes "same index, different file" unrepresentable rather than merely unlikely.
    pub identity: String,
    /// A photo. Nobody needs its details after it's gone from the screen.
    pub photo: bool,
    /// Copy this to the clipboard when they land (the command ran while the probe was still in
    /// flight). Mirrors [`crate::image_text::TextScan::copy_when_done`] — a user command must
    /// produce the *complete* copy, not whatever happened to be cached when they pressed it.
    pub copy_when_done: Option<DetailsCopy>,
    /// Since when it's under way.
    pub asked: Instant,
    /// Somebody who waits for a copy has been told what for.
    pub told: bool,
    pub rx: Receiver<Probed>,
    pub(crate) _cancel: Cancel,
}

#[cfg(test)]
impl DetailsProbe {
    /// One that brings whatever comes out of `rx`.
    pub fn answering(gen: u64, item: usize, identity: String, rx: Receiver<Probed>) -> Self {
        DetailsProbe {
            gen,
            item,
            identity,
            photo: false,
            copy_when_done: None,
            asked: Instant::now(),
            told: false,
            rx,
            _cancel: Default::default(),
        }
    }
}

/// What to copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailsCopy {
    Details,
    Prompt,
    GenerationData,
}

/// What a probe brings.
pub struct Probed {
    pub details: ItemDetails,
    /// An AI image's recipe as it is in the file. Only to be copied, never kept (see
    /// [`ItemDetails::gen`]).
    pub recipe: Option<String>,
}

impl From<ItemDetails> for Probed {
    fn from(details: ItemDetails) -> Self {
        Probed {
            details,
            recipe: None,
        }
    }
}

/// Stops the read when its probe is let go of.
#[derive(Default)]
pub(crate) struct Cancel(Arc<AtomicBool>);

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// The threads that read. No more than [`MOST`](Self::MOST), however many files on a dead share somebody passes. The
/// last job waits then, and takes the place of the one that waited.
#[derive(Default)]
pub struct Readers(Arc<Mutex<Queue>>);

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Queue {
    next: Option<Job>,
    running: usize,
}

impl Readers {
    pub const MOST: usize = 3;

    fn run(&self, mut job: Job) {
        let mut queue = self.0.lock().unwrap();
        if queue.running == Self::MOST {
            queue.next = Some(job);
            return;
        }
        queue.running += 1;
        drop(queue);
        let queue = Arc::clone(&self.0);
        std::thread::spawn(move || loop {
            // One that trips over a broken file never answers, which is an answer, too.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            let mut queue = queue.lock().unwrap();
            match queue.next.take() {
                Some(next) => job = next,
                None => {
                    queue.running -= 1;
                    return;
                }
            }
        });
    }
}

/// How far a Details entry's probe got. (There is no `Idle`: an entry only exists once a
/// probe has been started, so an idle state would be unreachable — the *absence* of the
/// cache entry is what "not started" means.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProbeState {
    /// A worker is probing; the panel shows this honestly rather than an empty table.
    #[default]
    Loading,
    /// Done. (Including "done, and the container told us nothing" — the catalog's own
    /// completeness carries *that* distinction, not this.)
    Ready,
    /// The worker died, or couldn't read the file. Distinct from `Ready`-with-nothing so a stuck entry can't sit on
    /// "Reading…" forever.
    Failed,
}

/// A song's tags, and what the decoder says about its sound. What can't be read is left out.
fn track(
    song: crate::song_file::SongFile<'_>,
    container: &str,
    generation: u64,
) -> crate::track_details::Track {
    let file = song.open(crate::metered::Budget::DETAILS, None);
    let tags = file.map(|mut f| blaze_tags::tags(f.as_mut()));
    // An entry of an archive has to be unpacked for this, which isn't worth it over a network.
    let near = song.path().is_some() || song.is_local();
    let facts = near.then(|| crate::track_details::facts(song, container, None));
    let facts = facts.flatten();
    let shown = facts
        .clone()
        .unwrap_or_else(|| blaze_decode::audio_input::AudioFacts {
            format: container.into(),
            ..Default::default()
        });
    let tags = tags.unwrap_or_default();
    let beside = || crate::cue_sheet::beside(song);
    crate::track_details::Track::new(&tags, &shown, facts, beside, generation)
}

/// Spawn the probe for `item`, returning the handle to poll. The worker owns an `Arc` of
/// the source, so it stays alive even if the deck is rebuilt underneath it.
/// `deck_gen` and `catalog_gen` answer **different questions and must not be the same
/// number** — passing one value for both was a real defect (see [`crate::app_core::AppCore`]'s
/// `catalog_seq`). `deck_gen` guards the *result* ("is index `item` still this file?");
/// `catalog_gen` stamps the *ids* ("which catalog is this `local_id` from?"). A deck
/// generation shared by every file in a folder made the second guard unable to fire.
pub fn spawn(
    readers: &Readers,
    source: &Arc<dyn ItemSource>,
    item: usize,
    deck_gen: u64,
    catalog_gen: u64,
    now: Instant,
) -> DetailsProbe {
    let photo = is_photo(source.as_ref(), item);
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = Cancel::default();
    let (stop, deck) = (Arc::clone(&cancel.0), Arc::clone(source));
    readers.run(Box::new(move || {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let _ = tx.send(match photo {
            true => read_photo(deck.as_ref(), item, &stop),
            false => probe_job(deck.as_ref(), item, catalog_gen).into(),
        });
    }));
    DetailsProbe {
        gen: deck_gen,
        item,
        identity: source.name(item).to_string(),
        photo,
        copy_when_done: None,
        asked: now,
        told: false,
        rx,
        _cancel: cancel,
    }
}

/// An image whose facts are in its own bytes, unlike a page of a PDF.
pub fn is_photo(source: &dyn ItemSource, item: usize) -> bool {
    let kind = crate::video::item_kind(source, item);
    kind == crate::video::LibraryItemKind::Image && !blaze_decode::pdf::is_pdf(source.name(item))
}

/// How many bytes it has, without reading them.
pub(crate) fn file_size(source: &dyn ItemSource, item: usize) -> Option<u64> {
    let file = source
        .media_path(item)
        .and_then(|p| std::fs::metadata(p).ok());
    file.map(|m| m.len()).or_else(|| source.size_hint(item))
}

/// What a photo's bytes say about it. A JPEG's beginning is enough, and `size` is that of all of it.
pub fn of_photo(size: u64, bytes: &[u8]) -> ItemDetails {
    // The readers of others may trip over a broken file, as with every decoder.
    let found = std::panic::catch_unwind(|| {
        let (blobs, longest) = (&crate::engine::EXIF_BLOBS, crate::engine::EXIF_BLOB_LEN);
        let (fields, comment) = blaze_decode::read_exif_facts(bytes, blobs, longest);
        let text = blaze_decode::read_png_text(bytes);
        (fields, crate::genmeta::parse(&text, comment.as_deref()))
    });
    let (fields, gen) = found.unwrap_or_default();
    ItemDetails::ready(size, fields).with_gen(gen)
}

/// The raw text an AI tool left in an image, as it is, so that it can be pasted back into that tool. ComfyUI's
/// `workflow`, which is what it loads, before its `prompt`, then the `parameters` of Automatic1111.
pub fn recipe(bytes: &[u8]) -> Option<String> {
    let chunks = blaze_decode::read_png_text(bytes);
    let text = |key: &str| {
        chunks
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    ["workflow", "prompt", "parameters"]
        .into_iter()
        .find_map(text)
        .or_else(|| blaze_decode::read_exif_user_comment(bytes))
}

/// Read a photo's file for what it says, and for nothing else.
pub fn read_photo(source: &dyn ItemSource, item: usize, cancel: &AtomicBool) -> Probed {
    let bytes = match source.path(item) {
        Some(file) => read_while_wanted(file, cancel).map(Arc::new),
        None => source.shared_bytes(item),
    };
    let Ok(bytes) = bytes else {
        return ItemDetails {
            size: file_size(source, item).unwrap_or(0),
            probe_state: ProbeState::Failed,
            ..Default::default()
        }
        .into();
    };
    let details = of_photo(bytes.len() as u64, &bytes);
    let recipe = details.gen.as_ref().and_then(|_| recipe(&bytes));
    Probed { details, recipe }
}

fn read_while_wanted(file: &std::path::Path, cancel: &AtomicBool) -> std::io::Result<Vec<u8>> {
    const AT_ONCE: u64 = 1 << 20;
    let mut file = std::fs::File::open(file)?;
    let mut bytes = Vec::new();
    while !cancel.load(Ordering::Relaxed) {
        if (&mut file).take(AT_ONCE).read_to_end(&mut bytes)? == 0 {
            return Ok(bytes);
        }
    }
    Err(std::io::ErrorKind::Interrupted.into())
}

/// The whole worker-thread job: stat the file, then probe the container for its basic
/// facts and its track catalog. Never returns an `Err` — a container we can't open yields
/// an entry with no catalog, which the Details rows render as "details unavailable"
/// rather than as a claim about the file.
///
/// `generation` stamps every [`blaze_decode::TrackId`] in the catalog, so a `TrackId` minted
/// here can never resolve against the deck that replaced this one.
pub fn probe_job(source: &dyn ItemSource, item: usize, generation: u64) -> ItemDetails {
    // The panel's file size comes from a stat, or the archive directory's size hint for an
    // entry — never from reading the file.
    let size = file_size(source, item).unwrap_or(0);

    // A door's facts are its size and its format. What is inside is unknown until the viewer enters
    // it, and saying so honestly beats opening 2 GB to find out.
    if let crate::video::LibraryItemKind::Archive(kind) = crate::video::item_kind(source, item) {
        let format = format!("{} archive", kind.name());
        return ItemDetails::ready(size, vec![("Format".to_string(), format)]);
    }

    // An ambiguous container is identified before any reader opens it (audio plan §4); one
    // that holds only sound gets a song's Details below.
    crate::engine::proven_audio(source, item, &std::sync::atomic::AtomicBool::new(false));
    if let crate::video::LibraryItemKind::Audio(container) = crate::video::item_kind(source, item) {
        let mut details = ItemDetails::ready(size, Vec::new());
        let song = crate::song_file::SongFile::new(source, item);
        details.track = Some(track(song, container.name(), generation));
        return details;
    }

    if blaze_decode::pdf::is_pdf(source.name(item)) {
        let mut fields = crate::pdf::details(source, item).unwrap_or_default();
        for (_, value) in &mut fields {
            if let std::borrow::Cow::Owned(s) = crate::mojibake::repair(value) {
                *value = s;
            }
        }
        return ItemDetails::ready(size, fields);
    }

    // The Windows (Media Foundation), macOS (AVFoundation), and Linux (FFmpeg, task #84)
    // probes below fill these; on other platforms they stay empty, so `mut` reads as
    // unused — suppress it there rather than drop `mut`.
    #[cfg_attr(
        not(any(windows, target_os = "macos", all(unix, feature = "ffvideo"))),
        allow(unused_mut)
    )]
    let mut fields: Vec<(String, String)> = Vec::new();
    #[cfg_attr(
        not(any(windows, target_os = "macos", all(unix, feature = "ffvideo"))),
        allow(unused_mut)
    )]
    let mut media: Option<blaze_decode::MediaTrackCatalog> = None;
    #[cfg_attr(
        not(any(windows, target_os = "macos", all(unix, feature = "ffvideo"))),
        allow(unused_mut)
    )]
    let mut video_format = None;
    #[cfg_attr(
        not(any(windows, target_os = "macos", all(unix, feature = "ffvideo"))),
        allow(unused_mut)
    )]
    let mut video_fps = None;
    #[cfg_attr(
        not(any(windows, target_os = "macos", all(unix, feature = "ffvideo"))),
        allow(unused_mut)
    )]
    let mut has_audio: Option<bool> = None;
    #[cfg_attr(
        not(any(windows, target_os = "macos", all(unix, feature = "ffvideo"))),
        allow(unused_mut)
    )]
    let mut dovi_incompatible = false;
    #[cfg_attr(
        not(any(windows, target_os = "macos", all(unix, feature = "ffvideo"))),
        allow(unused_mut)
    )]
    let mut dovi: Option<blaze_decode::DoviSummary> = None;
    // Windows: Media Foundation reports no Dolby Vision configuration, so the
    // FFmpeg catalog probe reads it from the same open.
    #[cfg(all(windows, feature = "ffprobe"))]
    let mut ff_dovi: Option<blaze_decode::DoviSummary> = None;

    // One shared row builder so the three platform probes can't drift on copy. The bare
    // `Audio: Yes/No` row it used to add is gone: the real per-track listing (task #98)
    // supersedes it, and `track_rows` reports "No" from the catalog's own completeness
    // rather than from a bool.
    #[cfg(any(windows, target_os = "macos", all(unix, feature = "ffvideo")))]
    let mut fill_rows = |info: &blaze_decode::VideoStreamInfo| {
        video_fps = Some(info.fps);
        if info.width > 0 && info.height > 0 {
            let (w, h) = if matches!(info.rotation, 90 | 270) {
                (info.height, info.width)
            } else {
                (info.width, info.height)
            };
            video_format = Some((w, h, info.codec));
        }
        if let Some(d) = source
            .feature(item)
            .map(|movie| movie.duration)
            .or(info.duration)
        {
            fields.push(("Duration".into(), crate::video::format_video_duration(d)));
        }
        fields.push(("Video codec".into(), info.codec.to_string()));
        if info.fps > 0.0 {
            fields.push(("Frame rate".into(), format!("{:.2} fps", info.fps)));
        }
        has_audio = Some(info.has_audio);
        // Dolby Vision, stated honestly (macos-video-smoothness §2): compat-id 0
        // (Profile 5) cannot show correct color without RPU reshaping — say so
        // here and let playback warn once; other profiles play their base layer.
        if let Some(found) = info.dovi {
            fields.push(("Dolby Vision".into(), dovi_row_value(&found)));
            dovi_incompatible = found.base_layer_incompatible();
            dovi = Some(found);
        }
    };

    // A DVD title can start midway through a VOB and continue across
    // several more. Never fall back to probing the first physical file.
    #[cfg(any(windows, target_os = "macos"))]
    let dvd = source.feature(item).and_then(|t| t.dvd.as_ref());
    #[cfg(any(
        all(windows, feature = "ffprobe"),
        all(target_os = "macos", feature = "ffvideo")
    ))]
    if let Some(title) = dvd {
        let input = crate::video::VideoInput::Dvd(title.clone());
        if let Ok(probe) = blaze_decode::ff_probe_video_details(&input, generation) {
            fill_rows(&probe.video);
            media = Some(probe.tracks);
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    if let Some(path) = source.media_path(item).filter(|_| dvd.is_none()) {
        let native = || blaze_decode::probe_video_details(path, generation);
        #[cfg(all(target_os = "macos", feature = "ffvideo"))]
        let probe = {
            use crate::video::{item_kind, LibraryItemKind};
            let ffmpeg = || {
                let input = crate::video::file_input(source, item, path);
                blaze_decode::ff_probe_video_details(&input, generation)
            };
            // Match the playback route. AVFoundation can successfully probe a
            // transport stream yet report zero audio tracks. Even a nonempty
            // AV catalog lacks the stream indices the FFmpeg player needs.
            if matches!(item_kind(source, item), LibraryItemKind::Video(c) if !c.macos_native()) {
                ffmpeg().or_else(|_| native())
            } else {
                native().or_else(|_| ffmpeg())
            }
        };
        #[cfg(not(all(target_os = "macos", feature = "ffvideo")))]
        let probe = native();
        if let Ok(probe) = probe {
            fill_rows(&probe.video);
            media = Some(probe.tracks);
        }

        // The Mac's own player shows the subtitles inside an MP4, but AVFoundation doesn't hand over their text, so
        // Blaze can neither draw them nor list them in the Transcript tab. FFmpeg can read them.
        #[cfg(all(target_os = "macos", feature = "ffprobe"))]
        if let Some(catalog) = media.as_mut() {
            use blaze_decode::tracks::TrackLocator;
            let macos = |t: &blaze_decode::MediaTrack| {
                matches!(catalog.locator(t.id), Some(TrackLocator::AvOption { .. }))
            };
            if catalog.subtitles.tracks.iter().any(macos) {
                let input = crate::video::VideoInput::Path(path.into());
                let found = blaze_decode::ff_probe_tracks(&input, generation).ok();
                let text = |c: &blaze_decode::MediaTrackCatalog| {
                    let mut tracks = c.subtitles.tracks.iter();
                    tracks.any(|t| t.capability.is_renderable_text())
                };
                if let Some(found) = found.filter(text) {
                    catalog.take_subtitles(found);
                }
            }
        }

        // Windows (task #100): Media Foundation gave the video facts above — keep them,
        // they come from the same reader that decodes the poster, so rotation/color stay
        // identical to it by construction. But MF's catalog is the weakest of the three
        // backends: its media sources do not model subtitle tracks *at all* (a source's
        // presentation descriptor reports 3 streams for a file holding 7), and it exposes
        // no authored dispositions or named channel layouts. FFmpeg reads the container's
        // real stream table, so where it can open the file its catalog supersedes.
        //
        // MF's catalog stays as the fallback for anything FFmpeg can't open — it is now
        // the second-choice Windows backend, not the only one. The catalog names its own
        // `backend`, so the panel stays honest about which one spoke.
        // Catalog only — `ff_probe_video_details` would also build a VideoStreamInfo,
        // which needs a video decoder the demuxers-only Windows FFmpeg does not have
        // (it would fail, and the supersede would silently never happen). MF already
        // gave us the facts; FFmpeg is asked for exactly the part MF cannot answer.
        // (There is deliberately NO FFmpeg→MF locator bridge here. One existed for a
        // day — audio rows got their FfStream locator REPLACED by the MF twin's — and
        // it was the root of three owner-hit defects at once, because the catalog holds
        // one locator per track and the engine decodes FFmpeg-first: the startup tick
        // couldn't resolve, and switches were forced onto the MF decoder, which
        // decodes film codecs badly or not at all. FFmpeg's catalog keeps FFmpeg's
        // locators; MF's own catalog — the no-ffprobe fallback — keeps MF's.)
        #[cfg(all(windows, feature = "ffprobe"))]
        {
            let input = crate::video::file_input(source, item, path);
            if let Ok((tracks, found)) = blaze_decode::ff_probe_tracks_dovi(&input, generation) {
                media = Some(tracks);
                ff_dovi = found;
            }
        }
    }
    // Linux (task #84): the FFmpeg probe, path or in-RAM archive bytes alike.
    #[cfg(all(unix, not(target_os = "macos"), feature = "ffvideo"))]
    if let Some(path) = source.media_path(item) {
        let input = crate::video::file_input(source, item, path);
        if let Ok(probe) = blaze_decode::ff_probe_video_details(&input, generation) {
            fill_rows(&probe.video);
            media = Some(probe.tracks);
        }
    }

    // --- archive entries (task 98.7) --------------------------------------------------
    //
    // An archive entry has no path, so every probe above skipped it and the panel showed
    // a loose MKV and *the same MKV inside a ZIP* differently. The entry's bytes are the
    // input instead, over the same `VideoInput::Bytes` seam playback already uses.
    //
    // This inflates the entry into RAM, which is exactly why it used to be refused here —
    // but the objection was that it happened **on the event loop**, and 98.6 moved this
    // whole job to a worker. RAM-only and dropped with the probe, so the no-trace
    // guarantee is untouched. (7z entries are already resident: that source is
    // eager-decode-to-RAM.)
    #[cfg(any(windows, feature = "ffvideo"))]
    if media.is_none() && source.media_path(item).is_none() {
        if let Ok(data) = source.shared_bytes(item) {
            let input = crate::video::VideoInput::Bytes {
                data,
                // The name carries the real extension, which is what routes the container
                // handler — a byte stream has no URL to sniff.
                name: source.name(item).to_string(),
            };
            // Linux/macOS: FFmpeg owns both the facts and the catalog.
            #[cfg(all(feature = "ffvideo", not(windows)))]
            if let Ok(probe) = blaze_decode::ff_probe_video_details(&input, generation) {
                fill_rows(&probe.video);
                media = Some(probe.tracks);
            }
            // Windows: Media Foundation reads the entry through its in-RAM byte stream —
            // the same reader the filesystem path uses, so an archived video gets the
            // same facts (98.5) as a loose one.
            #[cfg(windows)]
            if let Ok(probe) = blaze_decode::probe_video_details_input(&input, generation) {
                fill_rows(&probe.video);
                media = Some(probe.tracks);
            }
            // ...and the catalog goes to FFmpeg exactly as on the filesystem path above
            // (task #100), so archive parity holds on the thing 98.7 exists to guarantee:
            // a video in a ZIP reports what the same file reports loose. Without this the
            // two would now disagree about subtitles.
            #[cfg(all(windows, feature = "ffprobe"))]
            if let Ok((tracks, found)) = blaze_decode::ff_probe_tracks_dovi(&input, generation) {
                media = Some(tracks);
                ff_dovi = found;
            }
        }
    }
    #[cfg(all(windows, feature = "ffprobe"))]
    if let Some(found) = ff_dovi.filter(|_| dovi.is_none()) {
        let after = fields
            .iter()
            .rposition(|(k, _)| k == "Frame rate" || k == "Video codec")
            .map_or(fields.len(), |i| i + 1);
        fields.insert(after, ("Dolby Vision".into(), dovi_row_value(&found)));
        dovi_incompatible = found.base_layer_incompatible();
        dovi = Some(found);
    }
    // The chapter table belongs to the playlist, not the transport stream.
    // Even a failed track probe must leave the disc's chapter menu available.
    if let Some(movie) = source.feature(item) {
        let catalog = media.get_or_insert_with(|| {
            let backend = if cfg!(windows) {
                blaze_decode::MediaBackend::MediaFoundation
            } else {
                blaze_decode::MediaBackend::FFmpeg
            };
            blaze_decode::MediaTrackCatalog::unavailable(generation, backend)
        });
        catalog.chapters = movie
            .chapters
            .iter()
            .map(|&at| blaze_decode::chapters::Chapter::new(at, ""))
            .collect();
    }

    // --- sidecar subtitles (task #90.1) -----------------------------------------------
    //
    // Files beside the video (`movie.en.forced.srt`) are subtitle tracks too, and the user
    // should not have to care that one lives inside the container and one next to it. They
    // are appended after the container's own streams, sharing the catalog's id namespace.
    //
    // Only when there *is* a catalog: with no backend able to describe the container, the
    // subtitle set's completeness is a statement about the backend, and appending to it
    // would quietly turn "we couldn't enumerate" into a half-truth.
    if let Some(catalog) = media.as_mut() {
        let found = crate::sidecar::discover(source, item);
        if !found.is_empty() {
            if let Some(fps) = video_fps.filter(|_| catalog.video_fps().is_none()) {
                catalog.set_video_fps(fps);
            }
            // Continue the id sequence past every track the backend already minted.
            let mut next_local_id = catalog
                .tracks()
                .map(|t| t.id.local_id + 1)
                .max()
                .unwrap_or(0);
            for (track, locator) in
                crate::sidecar::sidecar_tracks(&found, generation, &mut next_local_id)
            {
                let local_id = track.id.local_id;
                catalog.subtitles.tracks.push(track);
                catalog.set_locator(local_id, locator);
            }
            // The set now describes container streams *and* sidecars. Its completeness is
            // still the backend's word about the container — a backend that could not
            // enumerate does not become `Complete` just because a .srt turned up beside it.
            catalog.subtitles.total =
                Some(catalog.subtitles.tracks.len().min(u16::MAX as usize) as u16);
        }
    }

    ItemDetails {
        size,
        fields,
        media,
        video_format,
        has_audio,
        probe_state: ProbeState::Ready,
        dovi_incompatible,
        dovi,
        // This is the video container probe; a video carries no generation
        // recipe. Stills get theirs on the `Image` arm of `ensure_exif_cached`.
        gen: None,
        track: None,
    }
}

/// The Details row's value for a Dolby Vision stream — names the profile and what
/// the base layer amounts to on a renderer without RPU reshaping.
#[cfg(any(windows, target_os = "macos", all(unix, feature = "ffvideo")))]
pub(crate) fn dovi_row_value(dovi: &blaze_decode::DoviSummary) -> String {
    let base = match dovi.bl_compat_id {
        0 => "requires color mapping",
        1 | 6 => "HDR10-compatible base layer",
        2 => "SDR-compatible base layer",
        4 => "HLG-compatible base layer",
        _ => "base-layer compatible",
    };
    format!("Profile {} — {}", dovi.profile, base)
}

#[cfg(all(
    test,
    any(windows, target_os = "macos", all(unix, feature = "ffvideo"))
))]
mod dovi_row_tests {
    use super::*;

    /// The DoVi Details row names the profile and states the base layer honestly
    /// (macos-video-smoothness §2) — and only compat-id 0 flags the warning.
    #[test]
    fn dovi_rows_name_the_profile_and_base_layer() {
        let p5 = blaze_decode::DoviSummary {
            profile: 5,
            bl_compat_id: 0,
        };
        assert!(p5.base_layer_incompatible());
        assert_eq!(dovi_row_value(&p5), "Profile 5 — requires color mapping");
        assert_eq!(
            dovi_row_value(&blaze_decode::DoviSummary {
                profile: 7,
                bl_compat_id: 6
            }),
            "Profile 7 — HDR10-compatible base layer"
        );

        let p8 = blaze_decode::DoviSummary {
            profile: 8,
            bl_compat_id: 1,
        };
        assert!(!p8.base_layer_incompatible());
        assert_eq!(
            dovi_row_value(&p8),
            "Profile 8 — HDR10-compatible base layer"
        );

        for compat in [2u8, 4] {
            let d = blaze_decode::DoviSummary {
                profile: 8,
                bl_compat_id: compat,
            };
            assert!(
                !d.base_layer_incompatible(),
                "compat {compat} degrades cleanly"
            );
        }
    }
}

#[cfg(all(test, any(feature = "ffvideo", all(windows, feature = "ffprobe"))))]
#[test]
fn disc_audio_labels_use_stream_id_not_menu_position() {
    // The fixture's one audio stream has id 2, index 1, menu row 0 and language und.
    let movie = blaze_source::bluray::MainFeature {
        playlist: None,
        dvd: None,
        parts: Vec::new(),
        artwork: Default::default(),
        title: None,
        path: std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/color_with_tone.mp4"),
        duration: std::time::Duration::from_secs(1),
        chapters: vec![],
        stream_languages: std::sync::Arc::new(std::collections::BTreeMap::from([
            (1, "spa".into()),
            (2, "eng".into()),
        ])),
    };
    let source = blaze_source::FsSource::with_feature(vec![], Some(std::sync::Arc::new(movie)));
    let cat = probe_job(&source, 0, 7).media.unwrap();
    assert_eq!(cat.audio.tracks[0].language.as_deref(), Some("eng"));
    assert!(crate::tracks::audio_picker_rows(&cat, None)[0]
        .label
        .contains("English"));
}

/// Windows track-catalog wiring (task #100).
///
/// The interesting assertion is *which backend won*: Media Foundation keeps the video
/// facts, but its catalog must be superseded by FFmpeg's, because MF cannot enumerate
/// subtitle tracks at all. Compiling is not evidence of that — only the resolved catalog
/// is. Runs only where FFmpeg is actually linked.
#[cfg(all(test, windows, feature = "ffprobe"))]
mod windows_ffprobe_tests {
    use super::*;
    use blaze_decode::tracks::{MediaBackend, TrackCompleteness};
    use blaze_source::FsSource;

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video")
            .join(name)
    }

    #[test]
    fn windows_details_take_the_ffmpeg_catalog_and_the_mf_video_facts() {
        let src = FsSource::new(vec![fixture("multitrack.mkv")]);
        let d = probe_job(&src, 0, 7);

        // The catalog is FFmpeg's — MF's would carry no subtitles at all.
        let cat = d.media.expect("a video must produce a catalog");
        assert_eq!(cat.backend, MediaBackend::FFmpeg);
        assert_eq!(cat.generation, 7);
        assert_eq!(cat.subtitles.completeness, TrackCompleteness::Complete);
        assert_eq!(cat.subtitles.total, Some(4), "MF reports 0 of these 4");
        assert_eq!(cat.audio.total, Some(2));
        // The dispositions + named layout MF cannot see.
        assert!(cat.audio.tracks[0].flags.default);
        assert_eq!(
            cat.audio.tracks[1]
                .audio
                .as_ref()
                .unwrap()
                .layout
                .as_deref(),
            Some("5.1(side)")
        );

        // ...while the video facts still came from Media Foundation's reader — the same
        // one that decodes the poster, which is what keeps rotation/color identical to it.
        assert!(d.has_audio == Some(true));
        let codec = d
            .fields
            .iter()
            .find(|(k, _)| k == "Video codec")
            .map(|(_, v)| v.clone())
            .expect("MF fills the video rows");
        assert_eq!(codec, "H.264");
    }

    /// **Regression** — the runtime catalog's audio rows must keep their **FFmpeg**
    /// locators. A one-day FFmpeg→MF "bridge" REPLACED them with MF stream indices
    /// (the catalog holds one locator per track), which broke three things at once
    /// on an engine that decodes FFmpeg-first: the startup tick couldn't resolve the
    /// playing stream to a row, and every switch was forced onto the MF decoder —
    /// crackly for the codecs it half-handles, refused for the rest (owner-hit).
    #[test]
    fn audio_rows_keep_their_ffmpeg_locators() {
        use blaze_decode::tracks::TrackLocator;

        let d = probe_job(&FsSource::new(vec![fixture("multitrack.mp4")]), 0, 3);
        let cat = d.media.expect("catalog");
        assert_eq!(cat.backend, MediaBackend::FFmpeg);
        assert_eq!(cat.audio.total, Some(2));
        for track in &cat.audio.tracks {
            assert!(
                matches!(
                    cat.locator(track.id),
                    Some(&TrackLocator::FfStream(i)) if i as u64 == track.id.local_id
                ),
                "audio row {} must carry its FfStream locator, got {:?}",
                track.id.local_id,
                cat.locator(track.id)
            );
        }
    }

    /// Diagnostic (opt-in): probe a real file and print its audio rows + locators —
    /// a native menu's contents and a catalog's locator map are otherwise invisible.
    /// `PB_PROBE_FILE=<path> cargo test -p blaze-app-core --features ffprobe --lib -- --ignored diag_audio_locators --nocapture`
    #[test]
    #[ignore = "diagnostic — needs PB_PROBE_FILE"]
    fn diag_audio_locators() {
        let Ok(path) = std::env::var("PB_PROBE_FILE") else {
            eprintln!("PB_PROBE_FILE not set");
            return;
        };
        let src = FsSource::new(vec![path.clone().into()]);
        let d = probe_job(&src, 0, 1);
        let Some(cat) = d.media else {
            eprintln!("{path}: no catalog");
            return;
        };
        eprintln!(
            "{path}\n  backend={:?} audio total={:?}",
            cat.backend, cat.audio.total
        );
        for (i, t) in cat.audio.tracks.iter().enumerate() {
            eprintln!(
                "  row {i}: lang={:?} codec={} ch={:?} title={:?} locator={:?}",
                t.language,
                t.codec,
                t.audio.as_ref().map(|a| a.channels),
                t.title,
                cat.locator(t.id)
            );
        }
    }

    /// Archive parity (98.7's whole point): a video inside a ZIP must report what the
    /// same file reports loose — including the subtitles FFmpeg adds. Without the
    /// archive branch's own FFmpeg supersede, the two would silently disagree.
    #[test]
    fn an_archived_video_reports_the_same_tracks_as_the_loose_file() {
        use std::io::Write;

        let loose = probe_job(&FsSource::new(vec![fixture("multitrack.mkv")]), 0, 1)
            .media
            .expect("loose catalog");

        let zip_path = std::env::temp_dir().join(format!("blaze_md_ff_{}.zip", std::process::id()));
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file("clip.mkv", zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(&std::fs::read(fixture("multitrack.mkv")).unwrap())
                .unwrap();
            zw.finish().unwrap();
        }
        let src =
            blaze_source::ZipSource::open(&zip_path, None, |ext| ext == "mkv").expect("open zip");
        let archived = probe_job(&src, 0, 1).media.expect("archived catalog");
        let _ = std::fs::remove_file(&zip_path);

        assert_eq!(archived.backend, loose.backend);
        assert_eq!(archived.subtitles.total, loose.subtitles.total);
        assert_eq!(archived.audio.total, loose.audio.total);
    }
}

#[cfg(all(test, target_os = "macos", feature = "ffvideo"))]
#[test]
fn transport_stream_uses_the_playback_catalog() {
    use blaze_decode::tracks::{MediaBackend, TrackLocator};

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../blaze-decode/tests/fixtures/video/two-track.m2ts");
    let src = blaze_source::FsSource::new(vec![path]);
    let catalog = probe_job(&src, 0, 7).media.expect("audio catalog");
    assert_eq!(catalog.backend, MediaBackend::FFmpeg);
    assert_eq!(catalog.audio.tracks.len(), 2);
    for track in &catalog.audio.tracks {
        assert!(matches!(
            catalog.locator(track.id),
            Some(TrackLocator::FfStream(_))
        ));
    }
}

#[cfg(all(test, feature = "ffprobe"))]
mod song_tests {
    use super::*;
    use blaze_source::FsSource;

    /// Every chapter in the audio corpus, whoever reads it: ID3, MP4, Matroska, Ogg and FLAC.
    /// `BLAZE_AUDIO_CORPUS=<folder> cargo test -p blaze-app-core --features ffvideo --lib -- --ignored corpus_chapters`
    #[test]
    #[ignore = "needs the audio corpus"]
    fn corpus_chapters() {
        let _on = crate::audio::force(true);
        let root = std::path::PathBuf::from(std::env::var("BLAZE_AUDIO_CORPUS").unwrap());
        let manifest = std::fs::read(root.join("manifest.json")).unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
        let (mut seen, mut wrong) = (0, Vec::new());
        for file in manifest["files"].as_array().unwrap() {
            let Some(count) = file["chapters"].as_u64() else {
                continue;
            };
            seen += 1;
            let name = file["file"].as_str().unwrap();
            let src = FsSource::new(vec![root.join(name)]);
            let track = probe_job(&src, 0, 1).track.unwrap();
            let said = file["mutagen"]["chapters"].as_array();
            let starts = said.into_iter().flatten();
            let mut starts: Vec<u64> = starts.filter_map(|c| c["start_ms"].as_u64()).collect();
            starts.sort();
            let close = |(a, b): (&u64, &blaze_decode::chapters::Chapter)| {
                a.abs_diff(b.start.as_millis() as u64) <= 1
            };
            let pictures = if file["chapter_art"] == true {
                count
            } else {
                0
            };
            // The CD image's titles are in the `.cue` file beside it.
            let titled = track.chapters.iter().all(|c| !c.title.is_empty());
            let right = titled
                && track.chapters.len() as u64 == count
                && starts.iter().zip(track.chapters.iter()).all(close)
                && track.pictured.len() as u64 == pictures;
            if !right {
                wrong.push(format!("{name}: {:?} {:?}", track.chapters, track.pictured));
            }
        }
        assert!(seen > 8, "{seen}");
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
