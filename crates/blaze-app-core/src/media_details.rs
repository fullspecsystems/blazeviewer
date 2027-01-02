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
//!
//! **What's known belongs to one version of a file** ([`Origin`]). Another program can put another file there, so before
//! a copy, and once each time an item comes up with Details open, a worker looks whether it's still that one.
//!
//! **There's a limit to all of it**: the threads ([`Readers`]), what each of them reads of a file ([`MOST_OF_A_FILE`]),
//! what's kept of one ([`of_photo`], `genmeta`), and what's kept of all of them ([`DetailsCache`]).

use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

use blaze_source::{ItemSource, Revision};

use crate::app_core::ItemDetails;
use crate::readers::{Place, Readers};

/// Where details are from.
#[derive(Clone, Copy, Debug)]
pub struct Origin {
    /// What the file looked like when it was opened.
    pub revision: Revision,
    pub read: Instant,
}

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
    /// It only looks whether the file is still the one that's known, and reads it if not.
    pub looks: bool,
    /// Since when it's under way.
    pub asked: Instant,
    /// How much had been read, and when that was last more than before.
    heard: (u64, Instant),
    /// Whoever looks at the panel knows that it takes long.
    pub(crate) told: bool,
    pub rx: Receiver<Answer>,
    reading: StopsWhenDropped,
}

impl DetailsProbe {
    /// How long a read may go without anything coming in. After that nobody waits for it, but it may go on, since a
    /// drive that was asleep or a share that was gone can come back.
    pub const PATIENCE: Duration = Duration::from_secs(10);

    /// Take note of how far it has got.
    pub(crate) fn listen(&mut self, now: Instant) {
        let bytes = self.reading.0.bytes();
        if bytes != self.heard.0 {
            self.heard = (bytes, now);
        }
    }

    /// When it was last heard of.
    pub(crate) fn heard(&self) -> Instant {
        self.heard.1
    }

    /// It hasn't found another file than the one that's known, as far as anybody has heard.
    pub(crate) fn only_looks(&self) -> bool {
        self.looks && !self.reading.0.another.load(Ordering::Relaxed)
    }

    pub(crate) fn is_stuck(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.heard.1) >= Self::PATIENCE
    }

    /// One that brings whatever comes out of `rx`.
    #[cfg(test)]
    pub fn answering(gen: u64, item: usize, identity: String, rx: Receiver<Answer>) -> Self {
        DetailsProbe {
            gen,
            item,
            identity,
            photo: false,
            looks: false,
            asked: Instant::now(),
            heard: (0, Instant::now()),
            told: false,
            rx,
            reading: Default::default(),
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
pub enum Answer {
    /// The file has been read.
    Read(Box<Probed>),
    /// It's still the one that's known.
    Same,
    /// There's no file any more, or none that anybody can look at.
    Unreachable,
}

/// What a file says.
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

impl From<ItemDetails> for Answer {
    fn from(details: ItemDetails) -> Self {
        Answer::Read(Box::new(details.into()))
    }
}

/// A read, as seen by whoever does it and by whoever waits for it.
#[derive(Clone, Default)]
pub struct Reading {
    off: Arc<AtomicBool>,
    bytes: Arc<AtomicU64>,
    /// The file isn't surely the one that was known, so it's being read.
    another: Arc<AtomicBool>,
}

impl Reading {
    /// One that ends when `off` says so.
    pub fn until(off: Arc<AtomicBool>) -> Self {
        Reading {
            off,
            ..Default::default()
        }
    }

    pub fn stop(&self) {
        self.off.store(true, Ordering::Relaxed);
    }

    fn is_off(&self) -> bool {
        self.off.load(Ordering::Relaxed)
    }

    /// How many bytes have come in.
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    /// The first [`MOST_OF_A_FILE`] bytes of a file of this size.
    fn beginning_of(&self, mut file: std::fs::File, size: u64) -> std::io::Result<Vec<u8>> {
        const AT_ONCE: u64 = 1 << 20;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(size.min(MOST_OF_A_FILE) as usize)?;
        while !self.is_off() {
            let room = AT_ONCE.min(MOST_OF_A_FILE - bytes.len() as u64);
            let more = (&mut file).take(room).read_to_end(&mut bytes)?;
            self.bytes.fetch_add(more as u64, Ordering::Relaxed);
            if more == 0 {
                return Ok(bytes);
            }
        }
        Err(std::io::ErrorKind::Interrupted.into())
    }
}

#[derive(Default)]
struct StopsWhenDropped(Reading);

impl Drop for StopsWhenDropped {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// What the core knows about reading details, apart from the details.
#[derive(Default)]
pub struct DetailsDesk {
    readers: Readers,
    pub(crate) looked: Option<Looked>,
    pub(crate) copy: Option<WaitingCopy>,
    /// Another program has replaced this item's file, and its new picture is on its way.
    pub(crate) coming: Option<usize>,
    /// The picture of this item is from an older file than its details.
    pub(crate) outdated: Option<usize>,
    /// The pictures of these items can be from two versions of their file. From this time on both, and their details, are
    /// read again, as soon as somebody sees them: the file isn't being written any more by then, perhaps.
    pub(crate) later: std::collections::HashMap<usize, Instant>,
}

impl DetailsDesk {
    /// Whoever asks the disk something small while somebody waits uses the same few threads.
    pub(crate) fn readers(&self) -> &Readers {
        &self.readers
    }
}

/// What's known of `item` is about the file that's there now, as far as anybody has looked since it came up.
pub(crate) struct Looked {
    pub item: usize,
    /// Somebody has looked after the details were there, which a copy asks for.
    pub sure: bool,
    /// There was no file to look at.
    pub gone: bool,
}

/// Somebody has asked for a copy, and it isn't done yet.
pub(crate) struct WaitingCopy {
    pub item: usize,
    pub what: DetailsCopy,
    pub asked: Instant,
    /// When there was last a sign of life from the file.
    pub heard: Instant,
    /// They have been told what they're waiting for.
    pub told: bool,
    /// How often the file has been asked about it.
    pub rounds: u32,
    /// The raw generation data, once it has been read.
    pub recipe: Option<Option<String>>,
}

/// What's known of each item. The nearest to the one on screen are kept, up to a number of them and a number of bytes.
#[derive(Default)]
pub struct DetailsCache {
    of: HashMap<usize, ItemDetails>,
    bytes: usize,
}

impl std::ops::Deref for DetailsCache {
    type Target = HashMap<usize, ItemDetails>;
    fn deref(&self) -> &Self::Target {
        &self.of
    }
}

impl DetailsCache {
    /// These come with every photo that's decoded, looked at or not.
    pub const MOST: usize = 1024;
    /// A photo's take about 1 KB, and an AI image's a few. With as long a prompt as Blaze keeps, it's 33 KB. A fixed
    /// amount until there are budgets for each computer (task #112).
    pub const MOST_BYTES: usize = 8 << 20;

    pub fn insert(&mut self, item: usize, details: ItemDetails) {
        self.bytes += details.bytes();
        if let Some(old) = self.of.insert(item, details) {
            self.bytes -= old.bytes();
        }
    }

    pub fn remove(&mut self, item: &usize) -> Option<ItemDetails> {
        let old = self.of.remove(item)?;
        self.bytes -= old.bytes();
        Some(old)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Change what's known of `item`, if anything is.
    pub fn change<T>(
        &mut self,
        item: usize,
        change: impl FnOnce(&mut ItemDetails) -> T,
    ) -> Option<T> {
        let details = self.of.get_mut(&item)?;
        self.bytes -= details.bytes();
        let answer = change(details);
        self.bytes += details.bytes();
        Some(answer)
    }

    /// What all of it takes in memory, or a little more.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Let go of those farthest from `here`, once there are too many or they take too much. Then it's rather more than one,
    /// so that this isn't done for every photo.
    pub(crate) fn trim(&mut self, here: usize) {
        if self.of.len() <= Self::MOST / 4 * 5 && self.bytes <= Self::MOST_BYTES {
            return;
        }
        let mut items: Vec<usize> = self.of.keys().copied().collect();
        items.sort_unstable_by_key(|i| i.abs_diff(here));
        let (mut kept, mut bytes) = (0, 0);
        for item in &items {
            bytes += self.of[item].bytes();
            if kept > 0 && (kept == Self::MOST || bytes > Self::MOST_BYTES / 4 * 3) {
                break;
            }
            kept += 1;
        }
        for item in &items[kept..] {
            self.remove(item);
        }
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
    let graphics = crate::karaoke::read(song, None);
    let mut track = match (&graphics, song.is_graphics()) {
        // There's no sound in it that anything could be said about.
        (Some(g), true) => {
            let facts = blaze_decode::audio_input::AudioFacts {
                format: "CD+G karaoke graphics".into(),
                duration: Some(crate::karaoke::length(g)),
                ..Default::default()
            };
            let tags = blaze_tags::Tags::default();
            let nothing = Vec::new;
            crate::track_details::Track::new(
                &tags,
                &facts,
                Some(facts.clone()),
                nothing,
                generation,
            )
        }
        _ => sound(song, container, generation),
    };
    if let Some(graphics) = graphics {
        track.rows.extend(crate::karaoke::details(&graphics));
    }
    track
}

fn sound(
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
///
/// With `known` it's only read if the file isn't that one any more.
pub fn spawn(
    desk: &DetailsDesk,
    source: &Arc<dyn ItemSource>,
    item: usize,
    known: Option<Revision>,
    (deck_gen, catalog_gen): (u64, u64),
    now: Instant,
) -> DetailsProbe {
    let photo = is_photo(source.as_ref(), item);
    let (tx, rx) = std::sync::mpsc::channel();
    let reading = Reading::default();
    let (its, deck) = (reading.clone(), Arc::clone(source));
    let off = Arc::clone(&reading.off);
    desk.readers
        .run(Place::of_item(source, item), off, move || {
            if let Some(known) = known {
                let now = deck.media_path(item).and_then(|p| Revision::at(p).ok());
                let answer = match now {
                    Some(now) if !known.holds(&now) => None,
                    Some(_) => Some(Answer::Same),
                    None => Some(Answer::Unreachable),
                };
                if let Some(answer) = answer {
                    let _ = tx.send(answer);
                    return;
                }
                its.another.store(true, Ordering::Relaxed);
            }
            let found = match photo {
                _ if its.is_off() => None,
                true => read_photo(deck.as_ref(), item, &its),
                false => Some(probe_job(deck.as_ref(), item, catalog_gen).into()),
            };
            if let Some(found) = found {
                let _ = tx.send(Answer::Read(Box::new(found)));
            }
        });
    DetailsProbe {
        gen: deck_gen,
        item,
        identity: source.name(item).to_string(),
        photo,
        looks: known.is_some(),
        asked: now,
        heard: (0, now),
        told: false,
        rx,
        reading: StopsWhenDropped(reading),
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
        let (mut fields, comment) = blaze_decode::read_exif_facts(bytes, blobs, longest);
        // Which program it was saved with last. EXIF has a "Software" of its own, which stays as it is: on a photo that's
        // often the camera's.
        if let Some((program, last)) = blaze_decode::saved_by(bytes) {
            let what = if last { "Last saved with" } else { "Software" };
            if last || !fields.iter().any(|(tag, _)| tag == what) {
                fields.insert(0, (what.into(), program));
            }
        }
        let text = blaze_decode::read_png_text(bytes);
        (fields, crate::genmeta::parse(&text, comment.as_deref()))
    });
    let (mut fields, gen) = found.unwrap_or_default();
    // Nobody reads a longer list, and a file made for it could have millions of them.
    let mut room = 64usize << 10;
    let fits = fields.iter().take_while(|(tag, value)| {
        let takes = std::mem::size_of::<(String, String)>() + tag.len() + value.len();
        let fits = takes <= room;
        room = room.saturating_sub(takes);
        fits
    });
    let fits = fits.count();
    fields.truncate(fits);
    fields.shrink_to_fit();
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

/// The most that's read of a photo's file for what it says. That's where nearly all of them say it. The four threads
/// together never hold more than four times this.
pub const MOST_OF_A_FILE: u64 = 32 << 20;

/// Read a photo's file for what it says, and for nothing else. `None` when that has been called off.
pub fn read_photo(source: &dyn ItemSource, item: usize, reading: &Reading) -> Option<Probed> {
    let (mut from, mut size) = (None, source.size_hint(item));
    let bytes = match source.path(item) {
        _ if reading.is_off() => return None,
        Some(path) => std::fs::File::open(path)
            .and_then(|file| {
                let (revision, read) = (Revision::of(&file)?, Instant::now());
                (from, size) = (Some(Origin { revision, read }), Some(revision.size()));
                reading.beginning_of(file, revision.size())
            })
            .map(Arc::new),
        // Those that unpack an entry on its own can stop early. The others have it in RAM already, for everybody.
        None if size.is_some_and(|n| n > MOST_OF_A_FILE) && !source.in_ram(item) => {
            let most = MOST_OF_A_FILE as usize;
            source.bytes_prefix(item, most).map(Arc::new)
        }
        None => source.shared_bytes(item),
    };
    // Nobody wants to know any more. Asking a share that doesn't answer another question would take as long again.
    if reading.is_off() {
        return None;
    }
    let Ok(bytes) = bytes else {
        let details = ItemDetails {
            size: size.or_else(|| file_size(source, item)).unwrap_or(0),
            probe_state: ProbeState::Failed,
            from,
            ..Default::default()
        };
        return Some(details.into());
    };
    let held = bytes.len() as u64;
    let size = size.map_or(held, |size| size.max(held));
    let mut details = of_photo(size, &bytes);
    // A JPEG says it at the beginning, whatever its size.
    details.partial = held >= MOST_OF_A_FILE && size > held && !bytes.starts_with(b"\xff\xd8");
    details.from = from;
    let recipe = details.gen.as_ref().and_then(|_| recipe(&bytes));
    Some(Probed { details, recipe })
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
    let read = Instant::now();
    let revision = source.media_path(item).and_then(|p| Revision::at(p).ok());
    let size = revision
        .map(|r| r.size())
        .or_else(|| source.size_hint(item));
    let mut details = probe(source, item, generation, size.unwrap_or(0));
    if revision.is_none() && source.media_path(item).is_some() {
        // Its name says what it is, but it couldn't be looked at. That's worth another try, and takes nothing away from what's known.
        details.probe_state = ProbeState::Failed;
    }
    details.from = revision.map(|revision| Origin { revision, read });
    details
}

fn probe(source: &dyn ItemSource, item: usize, generation: u64, size: u64) -> ItemDetails {
    crate::engine::is_packed_song(source, item);
    // A door's facts are its size and its format. What is inside is unknown until the viewer enters
    // it, and saying so honestly beats opening 2 GB to find out.
    if let crate::video::LibraryItemKind::Archive(kind) = crate::video::item_kind(source, item) {
        let binhex = source.path(item).is_some_and(|path| kind.is_binhex(path));
        let format = match kind {
            blaze_source::ArchiveKind::Disc => "ISO disc image".to_string(),
            _ if binhex => "BinHex file".to_string(),
            kind => format!("{} archive", kind.name()),
        };
        return ItemDetails::ready(size, vec![("Format".to_string(), format)]);
    }
    // Its encoding and its lines are the text view's to say, which reads the file in pieces.
    if let crate::video::LibraryItemKind::Text(_) = crate::video::item_kind(source, item) {
        return ItemDetails::ready(size, Vec::new());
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
        #[cfg(not(any(
            all(target_os = "macos", feature = "ffvideo"),
            all(windows, feature = "ffprobe")
        )))]
        let probe = native();
        #[cfg(all(windows, feature = "ffprobe"))]
        let probe = windows_probe(
            &crate::video::file_input(source, item, path),
            native,
            generation,
        );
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
            let native = || blaze_decode::probe_video_details_input(&input, generation);
            #[cfg(all(windows, not(feature = "ffprobe")))]
            let probe = native();
            #[cfg(all(windows, feature = "ffprobe"))]
            let probe = windows_probe(&input, native, generation);
            #[cfg(windows)]
            if let Ok(probe) = probe {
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
        from: None, // see `probe_job`
        partial: false,
        brief: false,
    }
}

/// A film's facts from the decoder that plays it: for the MPEG films that FFmpeg takes that's FFmpeg, and Windows' own
/// reader isn't asked, as it can hang on them. For the rest it's Windows, and FFmpeg for what Windows can't open, such as Flash.
#[cfg(all(windows, feature = "ffprobe"))]
fn windows_probe(
    input: &crate::video::VideoInput,
    native: impl FnOnce() -> Result<blaze_decode::VideoDetailsProbe, blaze_decode::DecodeError>,
    generation: u64,
) -> Result<blaze_decode::VideoDetailsProbe, blaze_decode::DecodeError> {
    use crate::video::VideoContainer::{Avi, Mpeg};
    let ffmpeg = || blaze_decode::ff_probe_video_details(input, generation);
    let name = input.display_name();
    let ending = std::path::Path::new(&name).extension();
    let kind = ending.and_then(|e| crate::video::VideoContainer::from_extension(e.to_str()?));
    match kind {
        Some(Mpeg | Avi) if blaze_decode::ff_header_route(input) => ffmpeg(),
        _ => native().or_else(|_| ffmpeg()),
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

    /// Media Foundation can't open an old film (tasks #456 and #458), so all of its facts are FFmpeg's, in a ZIP as well.
    #[test]
    fn an_old_films_facts_are_ffmpegs() {
        use std::io::Write;
        let film = std::fs::read(fixture("red.flv")).unwrap();
        let zip_path =
            std::env::temp_dir().join(format!("blaze_md_flv_{}.zip", std::process::id()));
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        zip.start_file("red.flv", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&film).unwrap();
        zip.finish().unwrap();
        let packed = blaze_source::ZipSource::open(&zip_path, None, |ext| ext == "flv").unwrap();
        let loose = probe_job(&FsSource::new(vec![fixture("red.flv")]), 0, 7);
        let packed = probe_job(&packed, 0, 7);
        let _ = std::fs::remove_file(&zip_path);
        for details in [loose, packed] {
            assert_eq!(details.video_format, Some((32, 32, "Sorenson")));
            assert_eq!(details.has_audio, Some(false));
            assert_eq!(details.media.unwrap().backend, MediaBackend::FFmpeg);
        }
    }

    /// Windows names neither the codec of MPEG-1 nor that of MPEG in an AVI. The decoder that plays them does.
    #[test]
    fn an_mpeg_films_facts_are_ffmpegs() {
        for name in ["fields.mpg", "fields-bff.avi"] {
            let details = probe_job(&FsSource::new(vec![fixture(name)]), 0, 7);
            assert_eq!(details.video_format, Some((160, 96, "MPEG-2")), "{name}");
        }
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
