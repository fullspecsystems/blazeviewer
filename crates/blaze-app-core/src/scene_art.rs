//! **Scene art in the library** (task #173, phase 7): which files are ANSI, BinaryText, XBIN and
//! the drawing programs' pictures, what Details says about one, and how a piece much longer than
//! the window is framed.
//! The `AppCore` half is `app_core_impl/scene_art.rs` (two-halves rule). Reading and drawing are
//! `blaze-ansi` and `blaze-decode`'s `scene.rs`.
//!
//! A piece is a picture to the library, a photo by [`crate::media::Media`]. `.ans`, `.ice`,
//! `.xb`, `.idf` and `.tnd` are known by their names. A `.bin` is much else besides, so somebody
//! looks into it, and only after the looks for a karaoke song and a disc ([`look_into_bin`]).
//! An `.adf` is an Amiga disk as well, and is looked into too ([`look_into_adf`]). `.nfo`,
//! `.diz` and `.asc` are text, and the text view's.
//!
//! Until it's been seen, all of this is behind the same switch as text files.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::video::LibraryItemKind;

/// Whether scene art is part of the library: with text files, for now.
pub fn enabled() -> bool {
    crate::text_file::enabled()
}

/// Endings that are a picture of scene art by themselves.
pub const PICTURE_ENDINGS: &[&str] = &["ans", "ice", "xb", "idf", "tnd"];

/// Whether an ending (no dot, any case) is one of [`PICTURE_ENDINGS`].
pub fn is_picture_ending(ext: &str) -> bool {
    let same = |e: &&str| e.eq_ignore_ascii_case(ext);
    enabled() && PICTURE_ENDINGS.iter().any(same)
}

/// Whether a picture with this name is scene art. Only for an item that's known to be a
/// picture: a `.bin` is one only after a look has said so, and an `.nfo` only with codes in it.
pub fn is_art_name(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    enabled() && blaze_decode::is_scene_extension(ending)
}

/// What the core keeps about the piece on screen.
#[derive(Default)]
pub struct State {
    /// The piece that's shown whole because somebody asked for the fit. A long one is as wide
    /// as the window otherwise.
    pub whole: Option<usize>,
    /// The blinking of the piece on screen, if some of its text blinks.
    pub blink: Option<Blink>,
    /// Less motion was asked for in the system's settings: nothing blinks.
    pub reduce_motion: bool,
    /// The piece that's being played at a modem's speed (`crate::scene_play`).
    pub play: Option<crate::scene_play::Playing>,
    /// The Text tab's Copy was pressed while this piece was still being read: what's copied when it's there is what the
    /// tab shows, and not all of the piece, which is the command's way.
    pub copies_words_of: Option<usize>,
    /// The speed chosen in this sitting, as a place in `scene_play::BAUDS`. The usual one
    /// until somebody chooses.
    pub baud: Option<usize>,
    /// The [look generation](blaze_decode::look_generation) that pieces must be drawn at: one
    /// decoded before the look was last chosen may be in the old one, and is dropped.
    pub stills_look: u64,
    /// The few threads that read a piece again, for blinking and for playing. A drive that
    /// has stopped answering holds on to no more than its share of them.
    pub readers: crate::readers::Readers,
    /// The look into the text on screen that has one of scene art's endings: whether it's a
    /// picture after all.
    pub art_look: Option<ArtLook>,
    /// What that look said, and about which file.
    pub art_text: Option<(PathBuf, bool)>,
    /// The text on screen that's becoming its picture, and since when.
    pub art_turning: Option<(PathBuf, std::time::Instant)>,
    /// The look (by when its wait ended) whose text was drawn after all, as it took too long.
    pub art_waited: Option<std::time::Instant>,
}

/// A look into a text file, whether it's art: colour codes, or a record that says so.
pub struct ArtLook {
    pub path: PathBuf,
    pub answer: std::sync::mpsc::Receiver<bool>,
    /// Nobody waits for it any more.
    pub off: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub since: std::time::Instant,
}

impl Drop for ArtLook {
    fn drop(&mut self) {
        self.off.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// The most of a text that's read to see whether it's art. An `.nfo` is a few kilobytes, and
/// one with a picture in it a few dozen.
pub const ART_TEXT_BYTES: usize = 1 << 20;

/// Whether a name has one of the endings that are text, and now and then art: `.nfo`, `.diz`
/// and `.asc`.
pub fn may_be_art_text(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    enabled()
        && ["nfo", "diz", "asc"]
            .iter()
            .any(|e| e.eq_ignore_ascii_case(ending))
}

/// Whether the text file at `path` is art: it has colour codes, or its record says it's a
/// picture for a text screen. Reads at most a megabyte, on a worker. A larger file isn't.
pub fn text_file_is_art(path: &Path) -> bool {
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path)
        .and_then(|file| file.take(ART_TEXT_BYTES as u64 + 1).read_to_end(&mut bytes));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    read.is_ok() && bytes.len() <= ART_TEXT_BYTES && blaze_decode::is_scene_file(name, &bytes)
}

/// One of blinking's two halves, as a picture at the size on screen.
pub struct Half {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Which piece blinks, and how it's drawn: another piece, another look or another size of the
/// window needs its halves made anew.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlinkKey {
    pub item: usize,
    pub content_gen: u64,
    pub epoch: u64,
    /// The look that's chosen, and not the generation of all that changes decoded pixels: a
    /// model's new colour is nothing to a piece (and a test beside this one may choose one).
    pub look: (blaze_decode::SceneLook, blaze_decode::SceneIce),
}

/// A blinking piece on screen. Its text is there for [`blaze_decode::blaze_ansi::BLINK_HALF`],
/// then gone as long, as on a DOS screen. Both halves are drawn once, on a worker, and then
/// only changed over.
pub struct Blink {
    pub key: BlinkKey,
    /// The half with the text, and the one without, once they're made.
    pub halves: Option<[Half; 2]>,
    pub making: Option<std::sync::mpsc::Receiver<Option<[Half; 2]>>>,
    /// The half on screen is the one without the text.
    pub dark: bool,
    /// When the halves change over next.
    pub change_at: std::time::Instant,
    /// The still picture it was last drawn over: when another one is put up, that's the half
    /// with the text again.
    pub over: Option<std::time::Instant>,
    /// Nobody wants the halves any more: making them isn't begun, or gives up.
    pub off: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Blink {
    fn drop(&mut self) {
        self.off.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// Makes both halves of a piece, at the size within `fit`. For a worker: it reads the file
/// and draws it twice.
pub fn halves(
    source: &dyn blaze_source::ItemSource,
    item: usize,
    fit: Option<blaze_decode::FitBox>,
) -> Option<[Half; 2]> {
    halves_unless(source, item, fit, &Default::default())
}

/// [`halves`], given up after the reading when `off` says nobody wants them any more.
pub fn halves_unless(
    source: &dyn blaze_source::ItemSource,
    item: usize,
    fit: Option<blaze_decode::FitBox>,
    off: &std::sync::atomic::AtomicBool,
) -> Option<[Half; 2]> {
    let bytes = bytes(source, item).ok()?;
    if off.load(std::sync::atomic::Ordering::Acquire) {
        return None;
    }
    let picture = blaze_decode::ScenePicture::open(source.name(item), &bytes).ok()?;
    if !picture.blinks() {
        return None;
    }
    let half = |dark: bool| {
        let img = picture.draw_phase(fit, dark).ok()?;
        Some(Half {
            width: img.width,
            height: img.height,
            rgba: img.pixels,
        })
    };
    Some([half(false)?, half(true)?])
}

/// A piece is long when, as wide as the window, it's at least this many windows tall. Up to
/// that the whole of it is easier to take in than a part.
pub const LONG: f32 = 2.0;

/// The columns a screen had: a narrower piece gets cells of the size they'd have on one, and
/// isn't blown up to the window's width.
const SCREEN_COLUMNS: f32 = 80.0;

/// Whether long pieces fit the window's width and scroll. `BLAZE_LONG_ART=0` shows them whole
/// like every picture, which is how it was before and what to compare with.
pub fn long_pieces_scroll() -> bool {
    #[cfg(test)]
    return LONG_OFF.with(|off| !off.get());
    #[cfg(not(test))]
    {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("BLAZE_LONG_ART").map_or(true, |v| v != "0"))
    }
}

#[cfg(test)]
thread_local! {
    static LONG_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Long pieces shown whole for the thread of this test, as with `BLAZE_LONG_ART=0`, until the
/// guard drops.
#[cfg(test)]
pub(crate) fn long_pieces_off() -> LongOff {
    LongOff(LONG_OFF.with(|off| off.replace(true)))
}

#[cfg(test)]
pub(crate) struct LongOff(bool);

#[cfg(test)]
impl Drop for LongOff {
    fn drop(&mut self) {
        LONG_OFF.with(|off| off.set(self.0));
    }
}

/// The room a piece gets that's much longer than the window: all of the window's width, or the
/// share an 80-column screen would give a narrower piece, and no end downwards. `None` for a
/// piece that isn't long, which is fitted whole like any picture.
///
/// `size` is what the piece is to look at in pixels, `columns` its width in characters and
/// `screen` the part of the window the picture has.
pub fn long_room(size: (u32, u32), columns: u32, screen: (u32, u32)) -> Option<blaze_render::Room> {
    let (width, height) = (size.0 as f32, size.1 as f32);
    let (screen_width, screen_height) = (screen.0 as f32, screen.1 as f32);
    if width < 1.0 || height < 1.0 || screen_width < 1.0 || screen_height < 1.0 || columns == 0 {
        return None;
    }
    let share = (columns as f32 / SCREEN_COLUMNS).min(1.0);
    let as_wide = screen_width * share / width;
    (height * as_wide >= screen_height * LONG).then_some(blaze_render::Room {
        width: share,
        // Never what stops it: the width is.
        height: f32::MAX,
        lift: 0.0,
    })
}

/// A piece's bytes, and never more than a piece has ([`blaze_decode::MAX_SCENE_BYTES`]): a file
/// of gigabytes that has one of the endings is refused by its size. Where the size is known
/// without reading, as an archive knows its entries', nothing is read or unpacked at all.
/// Otherwise at most the limit and one byte more are read, and that byte says it's too large.
///
/// Everything that reads a piece goes through here: the decode for the window and for a
/// thumbnail, the sharp redraw, blinking and Copy Text.
pub fn bytes(source: &dyn blaze_source::ItemSource, item: usize) -> std::io::Result<Vec<u8>> {
    bytes_and_revision(source, item).map(|(bytes, _)| bytes)
}

/// [`bytes`], and which version of its file they're from.
pub fn bytes_and_revision(
    source: &dyn blaze_source::ItemSource,
    item: usize,
) -> std::io::Result<(Vec<u8>, Option<blaze_source::Revision>)> {
    let most = blaze_decode::MAX_SCENE_BYTES;
    let too_large = || std::io::Error::from(std::io::ErrorKind::FileTooLarge);
    if source
        .size_hint(item)
        .is_some_and(|size| size > most as u64)
    {
        return Err(too_large());
    }
    let (bytes, revision) = source.bytes_and_revision(item, Some(most + 1))?;
    if bytes.len() > most {
        return Err(too_large());
    }
    Ok((bytes, revision))
}

/// A read error as the decode says it: too large is a note on a card, as the file is
/// something else than a piece, and anything else is a read error.
pub fn read_error(error: std::io::Error) -> blaze_decode::DecodeError {
    match error.kind() {
        std::io::ErrorKind::FileTooLarge => {
            blaze_decode::DecodeError::NothingToShow(blaze_decode::SCENE_TOO_LARGE.into())
        }
        _ => blaze_decode::DecodeError::Corrupt(format!("read error: {error}")),
    }
}

/// A `FILE_ID.DIZ` for an archive's card: the few lines that say what's in it, drawn the way a
/// bulletin board showed them.
#[derive(Clone)]
pub struct Diz {
    /// Another number for every one that's drawn, and never 0: a host that keeps a picture
    /// made from these pixels asks by it whether they're still the same. Where the pixels
    /// are in memory wouldn't do for that, as the next ones may be put in the same place.
    pub id: u64,
    /// Its words, a line for each row: for whoever has the card read aloud, and for a shell
    /// that can't show the picture.
    pub text: String,
    /// The picture in the DOS font, one pixel for each of the font's: RGBA, opaque. It's to be
    /// shown at a whole multiple of its size, unsmoothed.
    pub width: u32,
    pub height: u32,
    pub rgba: std::sync::Arc<Vec<u8>>,
}

/// Two are equal when they show the same: the number is only for asking whether pixels that
/// somebody has are still these.
impl PartialEq for Diz {
    fn eq(&self, other: &Diz) -> bool {
        (&self.text, self.width, self.height) == (&other.text, other.width, other.height)
            && self.rgba == other.rgba
    }
}

impl Eq for Diz {}

impl std::fmt::Debug for Diz {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Diz({} by {}, {:?})", self.width, self.height, self.text)
    }
}

/// The most of a `FILE_ID.DIZ` that's read: they were meant to be ten lines of 45 characters,
/// and one with colours is a few times that.
pub const DIZ_BYTES: u64 = 8 << 10;
/// The most rows of one a card shows. The rest is left out.
pub const DIZ_ROWS: u32 = 16;
/// The name it has, in any case.
const DIZ_NAME: &str = "file_id.diz";
/// A ZIP with more entries than this, folders and all, has none read. Finding the file means
/// going through the ZIP's table of contents once more, which took 0.3 ms for a pack of 40
/// files and 0.6 ms for 2,000 (measured on a Mac's own disk, 2027-01-01,
/// `how_long_a_diz_takes`). So the card of any ZIP waits a millisecond or two for it at most,
/// and a pack is never this large. The ZIP's own end says how many it has.
pub const DIZ_FILES: usize = 10_000;

/// The `FILE_ID.DIZ` at the top of the ZIP at `path`, for its card. `files` is the ZIP's
/// table of contents, which is read already: without a small, unencrypted file of that name
/// in it, the ZIP isn't opened. Only that one file is unpacked. For the worker that looks
/// into an archive once somebody has stopped at it, never while archives go by.
pub fn diz_of(
    path: &Path,
    kind: blaze_source::ArchiveKind,
    files: &[blaze_source::Listed],
) -> Option<Diz> {
    if !enabled() || kind != blaze_source::ArchiveKind::Zip || files.len() > DIZ_FILES {
        return None;
    }
    let listed = files
        .iter()
        .find(|file| file.name.eq_ignore_ascii_case(DIZ_NAME))?;
    if listed.encrypted || listed.size == 0 || listed.size > DIZ_BYTES {
        return None;
    }
    #[cfg(test)]
    read_for_tests::note(path);
    let most = DIZ_FILES as u64;
    diz_from(&blaze_source::zip_small_file(
        path, DIZ_NAME, DIZ_BYTES, most,
    )?)
}

/// Which ZIPs had their `FILE_ID.DIZ` read, for the tests that say when that mustn't happen:
/// a worker reads it, so a test can't see it any other way. By path, as every test has a
/// folder of its own.
#[cfg(test)]
pub(crate) mod read_for_tests {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static READ: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    pub fn note(path: &Path) {
        let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
        read.push(path.to_path_buf());
    }

    /// How often the DIZ of the ZIP at `path` was read.
    pub fn times(path: &Path) -> usize {
        let read = READ.lock().unwrap_or_else(|e| e.into_inner());
        read.iter().filter(|p| p.as_path() == path).count()
    }
}

/// A `FILE_ID.DIZ`'s bytes as its card's picture and words. `None` when there's nothing in
/// it to show. At most 80 columns and [`DIZ_ROWS`] rows, whatever the file asks for.
pub fn diz_from(bytes: &[u8]) -> Option<Diz> {
    use blaze_decode::blaze_ansi::{open, Format, Limits, Look};
    let bytes = &bytes[..bytes.len().min(DIZ_BYTES as usize)];
    let limits = Limits {
        max_cells: 80 * 50,
        max_columns: 80,
    };
    let whole = open(Format::Diz, bytes, &limits).ok()?;
    let rows = whole.grid.height().min(DIZ_ROWS);
    let shown = whole.window(0, rows);
    let text = shown.grid.text();
    let text = text.trim_end_matches('\n');
    if text.trim().is_empty() {
        return None;
    }
    // Eight pixels a cell and square ones, so that a whole multiple of it is sharp.
    let look = Look {
        nine: false,
        dos_aspect: false,
        ice: whole.ice,
        blink_off: false,
    };
    let (width, height) = shown.native_size(look);
    let rgba = shown
        .draw(look, [0.0, 0.0, 1.0, 1.0], (width, height))
        .ok()?;
    static DRAWN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    Some(Diz {
        id: DRAWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1,
        text: text.to_string(),
        width,
        height,
        rgba: std::sync::Arc::new(rgba),
    })
}

/// The largest file that may be a screen's memory: 4,000 rows of 160 columns, which is as far
/// as `blaze_ansi::looks_like_binary_text` goes.
const WHOLE: u64 = 4000 * 320;
/// Past this a `.bin` isn't scene art, whatever its record says: no piece comes near it.
const LARGEST: u64 = 16 << 20;
/// So many files' answers are kept.
const MOST: usize = 4096;

/// What looks have said, also "no", and of which version of the file: a folder of other `.bin`
/// files is read once, and a file that has changed since is looked into again.
static LOOKED: Mutex<Option<HashMap<PathBuf, (blaze_source::Revision, bool)>>> = Mutex::new(None);

/// Looks into a `.bin` that's neither a karaoke song nor a disc, whether it's scene art: its
/// record says so, it begins as an XBIN, or it's a screen's memory. If so it's a picture from
/// now on. Reads 136 bytes of most files and 24 KB more of a few, so only on a worker: whoever
/// counts what's in a folder comes by here for every `.bin` in it.
pub fn look_into_bin(path: &Path) {
    if enabled() {
        look(path, || bin_is_art(path).0);
    }
}

/// Looks into an `.adf`, which is an Artworx picture or an Amiga disk: its first 193 bytes
/// say. For whoever lists a folder, on a worker. Nothing is downloaded for it.
pub fn look_into_adf(path: &Path) {
    let ending = path.extension().and_then(|e| e.to_str());
    if !enabled()
        || !ending.is_some_and(|e| e.eq_ignore_ascii_case("adf"))
        || crate::browse_counts::only_in_the_cloud(path)
    {
        return;
    }
    look(path, || {
        let mut head = Vec::with_capacity(ADF_HEAD as usize);
        let file = std::fs::File::open(path).ok()?;
        file.take(ADF_HEAD).read_to_end(&mut head).ok()?;
        // With less than that it can't be told yet: it may still be on its way here.
        (head.len() as u64 == ADF_HEAD).then(|| blaze_decode::is_scene_file("a.adf", &head))
    });
}

/// What of an `.adf` says whether it's Artworx: its version and its 64 colours.
const ADF_HEAD: u64 = 193;

/// Asks `is_art` about a file, and says so if it's a picture. The answer is kept with the
/// version of the file it's about, also "no", so that nobody reads the file again until it's
/// another one by its size or its dates.
///
/// `None` from `is_art` means it couldn't be told: the file can't be read just now, or is too
/// short so far. Nothing is remembered then, as a file that's being copied here is like that
/// for a moment, and was never looked into again afterwards (Codex's finding, 2027-01-01).
/// What was said about it before stays until a look can tell.
fn look(path: &Path, is_art: impl FnOnce() -> Option<bool>) {
    let lock = || LOOKED.lock().unwrap_or_else(|e| e.into_inner());
    // What it is before it's read: a file that changes meanwhile is looked into once more.
    let Ok(now) = blaze_source::Revision::at(path) else {
        return;
    };
    let same = |known: &(blaze_source::Revision, bool)| known.0.holds(&now);
    if lock().as_ref().and_then(|l| l.get(path)).is_some_and(same) {
        return;
    }
    let Some(is_art) = is_art() else {
        if let Some(looked) = lock().as_mut() {
            looked.remove(path);
        }
        return;
    };
    use crate::text_file::proven;
    if is_art {
        proven::say(path, LibraryItemKind::Image);
    } else if proven::known(path) == Some(LibraryItemKind::Image) {
        // Another file has this name by now, and it's no piece: its name counts again.
        proven::unsay(path);
    }
    let mut looked = lock();
    let looked = looked.get_or_insert_default();
    if looked.len() >= MOST {
        looked.clear();
    }
    looked.insert(path.to_path_buf(), (now, is_art));
}

/// Whether the `.bin` at `path` is scene art, and how many bytes were read to say so. As little
/// as will do, in this order:
///
/// 1. Its size: past 16 MB it's no piece, and nothing is read.
/// 2. Its first 8 bytes and its last 128: an XBIN begins with its name, and a record at the
///    end says what the file is.
/// 3. Without either it has to be a screen's memory, which is whole rows of 160 columns: its
///    size says whether it can be. Most files stop here.
/// 4. Then what it's made of (`blaze_ansi::looks_like_binary_text`): all of a file of up to
///    three screens, and of a longer one a screen from its top, its middle and its end.
///
/// `None`: nothing can be said, as for a file that's empty or can't be read just now.
fn bin_is_art(path: &Path) -> (Option<bool>, u64) {
    use blaze_decode::blaze_ansi;
    /// A row of 160 columns, and a screen of 25 of them.
    const ROW: u64 = 320;
    const SCREEN: u64 = 25 * ROW;
    let Ok(mut file) = std::fs::File::open(path) else {
        return (None, 0);
    };
    let len = match file.metadata() {
        Ok(about) if about.is_file() && about.len() > 0 => about.len(),
        _ => return (None, 0),
    };
    if len > LARGEST {
        return (Some(false), 0);
    }
    let mut read = 0u64;
    let mut part = |file: &mut std::fs::File, from: u64, len: u64| -> Option<Vec<u8>> {
        let mut bytes = vec![0u8; len as usize];
        file.seek(SeekFrom::Start(from)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        read += len;
        Some(bytes)
    };
    let ends =
        part(&mut file, 0, len.min(8)).zip(part(&mut file, len.saturating_sub(128), len.min(128)));
    let Some((head, tail)) = ends else {
        return (None, read);
    };
    if blaze_decode::record_says_art(&tail) || blaze_ansi::is_xbin(&head) {
        return (Some(true), read);
    }
    if !len.is_multiple_of(ROW) || len > WHOLE {
        return (Some(false), read);
    }
    let parts = match len <= 3 * SCREEN {
        true => vec![(0, len)],
        // A screen from its top, its middle and its end.
        false => vec![
            (0, SCREEN),
            ((len / 2 / ROW) * ROW, SCREEN),
            (len - SCREEN, SCREEN),
        ],
    };
    let mut rows = Vec::new();
    for (from, len) in parts {
        match part(&mut file, from, len) {
            Some(bytes) => rows.extend(bytes),
            None => return (None, read),
        }
    }
    (Some(blaze_ansi::looks_like_binary_text(&rows)), read)
}

/// The rows Details shows for a piece, after its size in the window and before the file's.
pub fn fields(info: &blaze_decode::SceneInfo) -> Vec<(&'static str, String)> {
    let mut fields = Vec::new();
    let mut add = |name: &'static str, value: String| {
        if !value.trim().is_empty() {
            fields.push((name, value));
        }
    };
    add("Title", info.title.clone());
    add("Artist", info.artist.clone());
    add("Group", info.group.clone());
    if let Some((year, month, day)) = info.date {
        add(
            "Date",
            match (month, day) {
                (0, _) => format!("{year}"),
                (month, 0) => format!("{year}-{month:02}"),
                (month, day) => format!("{year}-{month:02}-{day:02}"),
            },
        );
    }
    add(
        "Font",
        match (info.own_font, info.font_missing, info.font.as_str()) {
            (true, ..) => "Its own".into(),
            (_, true, name) => format!("{name} (shown in IBM VGA)"),
            (_, false, "") => format!("IBM VGA, {} rows", info.cell.1),
            (_, false, name) => name.into(),
        },
    );
    let pixels = match info.dos_aspect {
        true => "DOS screen",
        false => "square pixels",
    };
    add("Cells", format!("{} px wide, {pixels}", info.cell.0));
    if info.ice {
        add("Colors", "iCE colors (bright backgrounds)".into());
    } else if info.blinks {
        add("Colors", "Some text blinks".into());
    }
    add(
        "Comment",
        info.comments
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    );
    if info.cut_short {
        add("Note", "Only part of it is shown".into());
    }
    fields
}

/// A piece's size as Details says it: what it's made of, and how large that is to look at.
pub fn dimensions(info: &blaze_decode::SceneInfo) -> String {
    format!(
        "{} × {} characters, {} × {} px",
        blaze_hud::hud::format_thousands(info.columns.into()),
        blaze_hud::hud::format_thousands(info.rows.into()),
        blaze_hud::hud::format_thousands(info.size.0.into()),
        blaze_hud::hud::format_thousands(info.size.1.into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::classify_library_file;
    use std::sync::Arc;

    fn info() -> blaze_decode::SceneInfo {
        blaze_decode::SceneInfo {
            kind: "ANSI",
            columns: 80,
            rows: 1205,
            size: (720, 26028),
            title: "A Title".into(),
            artist: "Somebody".into(),
            group: "A Group".into(),
            date: Some((1996, 9, 1)),
            comments: vec!["first  line".into(), "second".into()],
            font: String::new(),
            font_missing: false,
            own_font: false,
            cell: (9, 16),
            dos_aspect: true,
            ice: false,
            blinks: true,
            plays: true,
            cut_short: false,
        }
    }

    #[test]
    fn the_picture_endings_are_pictures_and_only_with_the_switch() {
        for name in ["a.ans", "A.ANS", "b.ice", "c.xb", "d.idf", "e.TND"] {
            assert_eq!(
                classify_library_file(Path::new(name)),
                Some(LibraryItemKind::Image),
                "{name}"
            );
        }
        // A `.bin` or an `.adf` is nothing until somebody has looked, and text stays text.
        assert_eq!(classify_library_file(Path::new("d.bin")), None);
        assert_eq!(classify_library_file(Path::new("d.adf")), None);
        for name in ["e.nfo", "file_id.diz", "f.asc"] {
            assert!(
                matches!(
                    classify_library_file(Path::new(name)),
                    Some(LibraryItemKind::Text(_))
                ),
                "{name}"
            );
        }
        let _off = crate::text_file::force(false);
        for name in ["a.ans", "b.ice", "c.xb", "d.idf", "e.tnd"] {
            assert_eq!(classify_library_file(Path::new(name)), None, "{name}");
        }
        assert!(!is_art_name("a.ans"));
    }

    #[test]
    fn a_picture_with_one_of_the_endings_is_scene_art() {
        for name in [
            "a.ans",
            "b.ICE",
            "c.xb",
            "d.bin",
            "e.nfo",
            "dir/f.diz",
            "g.adf",
            "h.idf",
            "i.tnd",
        ] {
            assert!(is_art_name(name), "{name}");
        }
        for name in ["a.jpg", "b.txt", "noending", "c.svg"] {
            assert!(!is_art_name(name), "{name}");
        }
    }

    /// A `.bin` becomes a picture when a look says it's a screen's memory, an XBIN or a piece
    /// with a record, and stays nothing otherwise. Large ones are told by their two ends.
    #[test]
    fn a_look_into_a_bin_says_whether_its_art() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let screen = put("screen.bin", &[0xDB, 0x1F, b' ', 0x07].repeat(160));
        let mut xb = blaze_decode::blaze_ansi::xbin_header(2, 1, 16, 0);
        xb.extend(b"a\x07b\x07");
        let xbin = put("xbin.bin", &xb);
        let program: Vec<u8> = (0..6400u32).map(|i| (i * 7 % 251) as u8).collect();
        let other = put("program.bin", &program);
        let zeros = put("zeros.bin", &[0u8; 6400]);
        // Too large to be read whole: an XBIN by its start, and a piece by the record at its end.
        let mut long = blaze_decode::blaze_ansi::xbin_header(80, 25, 16, 0);
        long.resize(WHOLE as usize + 100, 0);
        let large_xbin = put("large.bin", &long);
        let mut recorded = vec![b' '; WHOLE as usize + 100];
        recorded.extend(blaze_decode::blaze_ansi::sauce::record(
            5,
            80,
            [0, 0],
            0,
            "",
        ));
        let large_record = put("recorded.bin", &recorded);
        let large_other = put("disc.bin", &vec![7u8; WHOLE as usize + 100]);
        let all = [
            &screen,
            &xbin,
            &other,
            &zeros,
            &large_xbin,
            &large_record,
            &large_other,
        ];
        for path in all {
            assert_eq!(classify_library_file(path), None, "{path:?} before a look");
            look_into_bin(path);
        }
        for path in [&screen, &xbin, &large_xbin, &large_record] {
            assert_eq!(
                classify_library_file(path),
                Some(LibraryItemKind::Image),
                "{path:?}"
            );
        }
        for path in [&other, &zeros, &large_other] {
            assert_eq!(classify_library_file(path), None, "{path:?}");
        }
    }

    /// A file with one of the endings that has no end: every read gives as many bytes as were
    /// asked for. It notes what was asked: `None` for all of it.
    struct Endless {
        name: &'static str,
        /// What an archive knows of an entry without reading it.
        size: Option<u64>,
        asked: Mutex<Vec<Option<usize>>>,
    }

    impl Endless {
        fn named(name: &'static str, size: Option<u64>) -> Endless {
            Endless {
                name,
                size,
                asked: Mutex::new(Vec::new()),
            }
        }

        fn asked(&self) -> Vec<Option<usize>> {
            self.asked.lock().unwrap().clone()
        }
    }

    impl blaze_source::ItemSource for Endless {
        fn len(&self) -> usize {
            1
        }
        fn name(&self, _: usize) -> &str {
            self.name
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            self.asked.lock().unwrap().push(None);
            // All of it would never come. A little stands in for it.
            Ok(vec![b'x'; 64])
        }
        fn bytes_prefix(&self, _: usize, max: usize) -> std::io::Result<Vec<u8>> {
            self.asked.lock().unwrap().push(Some(max));
            Ok(vec![b'x'; max])
        }
        fn size_hint(&self, _: usize) -> Option<u64> {
            self.size
        }
    }

    const MOST_BYTES: usize = blaze_decode::MAX_SCENE_BYTES;

    /// A file of gigabytes that's called `large.ans` is an image to the deck. It's refused by
    /// its size: for its thumbnail and for the window, at most a piece's bytes and one more are
    /// read, and never all of it.
    #[test]
    fn a_huge_file_with_the_ending_is_never_read_whole() {
        use crate::decode_pool::Purpose;
        let go = std::sync::atomic::AtomicBool::new(false);
        for name in [
            "large.ans",
            "large.XB",
            "large.idf",
            "large.tnd",
            "large.ice",
        ] {
            for purpose in [Purpose::Thumb, Purpose::Display] {
                let file = Endless::named(name, None);
                let got = crate::engine::decode_item_for(&file, 0, None, true, purpose, &go);
                assert!(
                    matches!(got, Err(blaze_decode::DecodeError::NothingToShow(_))),
                    "{name} {purpose:?}: {:?}",
                    got.map(|img| (img.width, img.height))
                );
                assert_eq!(file.asked(), [Some(MOST_BYTES + 1)], "{name} {purpose:?}");
            }
        }
    }

    /// Copy Image is one more reader. Before it draws the picture it tries to keep the
    /// photo's colour profile, and for that it read the whole file, whatever it was: all of a
    /// `large.ans` of gigabytes that the window had refused (the review of 2027-01-01). A
    /// piece has no profile, and goes the way the window's picture goes.
    #[test]
    fn copy_image_never_reads_a_huge_piece_whole() {
        use crate::frame_capture::{copy_pixels, FrameSource};
        for name in ["large.ans", "large.XB", "large.tnd"] {
            let file = Endless::named(name, None);
            let copied = copy_pixels(&file, 0, &FrameSource::Still, blaze_render::Rotation::R0);
            let why = copied.err().unwrap_or_default();
            assert!(why.ends_with(blaze_decode::SCENE_TOO_LARGE), "{why}");
            assert_eq!(file.asked(), [Some(MOST_BYTES + 1)], "{name}");
        }
    }

    /// The number beside a folder in Browse is counted without anybody having opened that
    /// folder. Such a count goes by names and by what's known: it opens no file. It went the
    /// way a real listing goes, which looks into every `.bin` and `.adf` (the second look at
    /// the repairs, 2027-01-01). A piece that nobody has looked into isn't counted until
    /// somebody opens the folder, and then it's known to the next count as well.
    #[test]
    fn counting_a_folder_nobody_opened_looks_into_no_file() {
        let _on = crate::text_file::force(true);
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            // It's been there for a while: one that was only just written is looked into again.
            let then = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
            let open = std::fs::File::options().write(true).open(&path).unwrap();
            open.set_modified(then).unwrap();
            path
        };
        file("photo.jpg", b"a photo");
        let piece = file("screen.bin", &[0xDB, 0x1F].repeat(160 * 25));
        let data = file("data.bin", &[7u8; 5000]);
        let looked = |path: &Path| {
            let all = LOOKED.lock().unwrap_or_else(|e| e.into_inner());
            all.as_ref().is_some_and(|all| all.contains_key(path))
        };
        let off = std::sync::atomic::AtomicBool::new(false);
        let shown = crate::scan::Shown::ALL;
        let count = crate::browse_folder::count(dir.path(), shown, &off);
        assert_eq!(count, Some(1), "the photo");
        assert!(!looked(&piece) && !looked(&data));
        // Somebody opens the folder: that's a look into each.
        let listed = crate::browse_folder::read(dir.path(), shown, &off)
            .ok()
            .unwrap();
        assert_eq!(listed.len(), 2, "the photo and the piece");
        assert!(looked(&piece) && looked(&data));
        // From then on the count knows, too, still without opening anything.
        assert_eq!(
            crate::browse_folder::count(dir.path(), shown, &off),
            Some(2)
        );
    }

    /// A name that says nothing is a picture to the deck until somebody knows better, and a file
    /// with such a name can be anything, of any size. The window's decoder refuses it unread.
    /// The thumbnail's and Copy Image's ways read all of it first (the second look at the
    /// repairs, 2027-01-01). Nobody reads a file whose name doesn't say that it's a picture.
    #[test]
    fn a_name_that_says_nothing_is_never_read_whole() {
        use crate::decode_pool::Purpose;
        use crate::frame_capture::{copy_pixels, FrameSource};
        let go = std::sync::atomic::AtomicBool::new(false);
        for name in ["Journal", "notes.xyz", "archive.dat"] {
            let file = Endless::named(name, None);
            let thumb = crate::engine::decode_item_for(&file, 0, None, true, Purpose::Thumb, &go);
            assert!(thumb.is_err(), "{name}");
            assert_eq!(file.asked(), [], "{name}: for a thumbnail");
            let copied = copy_pixels(&file, 0, &FrameSource::Still, blaze_render::Rotation::R0);
            assert!(copied.is_err(), "{name}");
            assert_eq!(file.asked(), [], "{name}: for Copy Image");
        }
        // A photo is read as ever.
        let photo = Endless::named("photo.png", None);
        let _ = crate::engine::decode_item_for(&photo, 0, None, true, Purpose::Thumb, &go);
        assert_eq!(photo.asked(), [None]);
    }

    /// The source crate has its own copy of the limit and of the endings, as it can't see
    /// this one's. They say the same: every ending that's a picture by its name has the
    /// limit, in an archive too, and nothing else has.
    #[test]
    fn archives_know_the_limit_of_a_piece() {
        assert_eq!(blaze_source::MAX_SCENE_ENTRY_BYTES, MOST_BYTES as u64);
        for ending in [
            "ans", "ice", "xb", "idf", "tnd", "jpg", "bin", "adf", "nfo", "txt", "mkv",
        ] {
            let by_name = is_picture_ending(ending);
            let ceiling = blaze_source::entry_ceiling(&format!("pack/a.{ending}"));
            assert_eq!(ceiling == MOST_BYTES as u64, by_name, "{ending}");
            assert!(ceiling >= MOST_BYTES as u64);
        }
    }

    /// An archive says how large an entry is. One that's too large isn't unpacked at all.
    #[test]
    fn a_huge_entry_of_an_archive_isnt_unpacked() {
        use crate::decode_pool::Purpose;
        let go = std::sync::atomic::AtomicBool::new(false);
        for purpose in [Purpose::Thumb, Purpose::Display] {
            let entry = Endless::named("pack/large.ans", Some(3 << 30));
            let got = crate::engine::decode_item_for(&entry, 0, None, true, purpose, &go);
            assert!(matches!(
                got,
                Err(blaze_decode::DecodeError::NothingToShow(_))
            ));
            assert_eq!(entry.asked(), [], "{purpose:?}");
        }
        // One byte over is over, and the limit itself is read.
        let over = Endless::named("a.ans", Some(MOST_BYTES as u64 + 1));
        assert!(bytes(&over, 0).is_err());
        assert_eq!(over.asked(), []);
        let fits = Endless::named("a.ans", Some(MOST_BYTES as u64));
        // (This one gives more than it said, which is a file that grew: refused after the read.)
        assert!(bytes(&fits, 0).is_err());
        assert_eq!(fits.asked(), [Some(MOST_BYTES + 1)]);
    }

    /// The same for what reads a piece again later: blinking's two halves and Copy Text. And
    /// playing it as an animation, which is for pictures with frames, reads nothing of it.
    #[test]
    fn blinking_copy_text_and_play_dont_read_a_huge_file_either() {
        let file = Endless::named("large.ans", None);
        assert!(halves(&file, 0, None).is_none());
        assert_eq!(file.asked(), [Some(MOST_BYTES + 1)]);

        let file = Endless::named("large.ans", None);
        let still = crate::frame_capture::FrameSource::Still;
        let text = crate::image_text::scan_job(&file, 0, &still, Default::default());
        assert!(text.is_empty());
        assert_eq!(file.asked(), [Some(MOST_BYTES + 1)]);

        let file = Arc::new(Endless::named("large.ans", None));
        let source: Arc<dyn blaze_source::ItemSource> = file.clone();
        let go = std::sync::atomic::AtomicBool::new(false);
        assert!(crate::engine::decode_motion_job(None, &source, 0, None, &go).is_err());
        assert_eq!(file.asked(), []);
    }

    /// A real file on a drive, 17 MB of nothing: refused, and a piece of ordinary size beside it
    /// is drawn.
    #[test]
    fn a_real_file_over_the_limit_is_refused() {
        use crate::decode_pool::Purpose;
        let dir = tempfile::tempdir().unwrap();
        let large = dir.path().join("large.ans");
        let file = std::fs::File::create(&large).unwrap();
        file.set_len(MOST_BYTES as u64 + (1 << 20)).unwrap();
        drop(file);
        let small = dir.path().join("small.ans");
        std::fs::write(&small, b"\x1b[1;33mpiece").unwrap();
        let source = blaze_source::FsSource::new(vec![large, small]);
        let go = std::sync::atomic::AtomicBool::new(false);
        for purpose in [Purpose::Thumb, Purpose::Display] {
            let got = crate::engine::decode_item_for(&source, 0, None, true, purpose, &go);
            match got {
                Err(blaze_decode::DecodeError::NothingToShow(why)) => {
                    assert_eq!(why, blaze_decode::SCENE_TOO_LARGE)
                }
                other => panic!("{purpose:?}: {:?}", other.map(|img| img.width)),
            }
            assert!(crate::engine::decode_item_for(&source, 1, None, true, purpose, &go).is_ok());
        }
        assert!(bytes(&source, 0).is_err());
        assert_eq!(bytes(&source, 1).unwrap(), b"\x1b[1;33mpiece");
    }

    /// A `FILE_ID.DIZ` becomes a small picture in the DOS font, one pixel for each of the
    /// font's, and its words.
    /// The limit is about what's in the ZIP's table of contents, folders and all, as that's
    /// what is gone through to find the file. The list that's handed in has only the files
    /// Blaze cares for: a ZIP of ten thousand empty folders and a DIZ has one (the review of
    /// 2027-01-01).
    #[test]
    fn folders_count_for_the_most_a_zip_may_have() {
        use blaze_source::{ArchiveKind, Listed};
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let pack = |folders: usize| {
            let path = dir.path().join(format!("{folders}.zip"));
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            let how = zip::write::SimpleFileOptions::default();
            for folder in 0..folders {
                zip.add_directory(format!("f{folder}"), how).unwrap();
            }
            zip.start_file("FILE_ID.DIZ", how).unwrap();
            zip.write_all(b"A pack of mine").unwrap();
            zip.finish().unwrap();
            path
        };
        let files = [Listed {
            name: "FILE_ID.DIZ".into(),
            size: 14,
            encrypted: false,
        }];
        let fits = pack(DIZ_FILES - 1);
        assert!(diz_of(&fits, ArchiveKind::Zip, &files).is_some());
        let over = pack(DIZ_FILES);
        assert_eq!(diz_of(&over, ArchiveKind::Zip, &files), None);
    }

    #[test]
    fn every_diz_thats_drawn_has_a_number_of_its_own() {
        // The same file twice is two pictures: a host that asks by the number fetches the
        // second, even if its pixels happen to lie where the first one's lay.
        let (first, again) = (diz_from(b"A pack").unwrap(), diz_from(b"A pack").unwrap());
        assert!(first.id != 0 && again.id != 0 && first.id != again.id);
        assert_eq!(first, again, "they show the same");
        // A copy of one is the same picture.
        assert_eq!(first.clone().id, first.id);
    }

    #[test]
    fn a_diz_is_a_small_picture_and_its_words() {
        let diz =
            diz_from(b"Blaze Art Pack #1\r\n\xda\xc4\xbf 12 pieces\r\n\xc0\xc4\xd9\r\n").unwrap();
        assert_eq!(diz.text, "Blaze Art Pack #1\n┌─┐ 12 pieces\n└─┘");
        // Cut to the 17 columns it uses: 136 pixels, and three rows of 16.
        assert_eq!((diz.width, diz.height), (136, 48));
        assert_eq!(diz.rgba.len(), 136 * 48 * 4);
        assert!(diz.rgba.chunks_exact(4).all(|p| p[3] == 255));
        // Grey letters on black, and something of both is there.
        assert!(diz.rgba.chunks_exact(4).any(|p| p[..3] == [170, 170, 170]));
        assert_eq!(&diz.rgba[..3], [0, 0, 0]);
        // Saved by an editor of today, it's the same picture.
        let modern = diz_from("Blaze Art Pack #1\r\n┌─┐ 12 pieces\r\n└─┘\r\n".as_bytes()).unwrap();
        assert_eq!(modern, diz);
        // Colour codes are colours, and not in the words.
        let red = diz_from(b"\x1b[1;31mNEW\x1b[0m today").unwrap();
        assert_eq!(red.text, "NEW today");
        assert!(red.rgba.chunks_exact(4).any(|p| p[..3] == [255, 85, 85]));
    }

    /// A card has room for sixteen rows and a screen's width. What's past that is left out,
    /// and a file with nothing in it gives no picture.
    #[test]
    fn a_diz_is_cut_to_what_a_card_holds() {
        let long: Vec<u8> = (0..40)
            .flat_map(|row| format!("row {row}\r\n").into_bytes())
            .collect();
        let diz = diz_from(&long).unwrap();
        assert_eq!(diz.text.lines().count(), 16);
        assert_eq!(diz.height, 16 * 16);
        assert!(diz.text.ends_with("row 15"));
        // 200 letters in a line wrap at a screen's 80 columns.
        let wide = diz_from(&[b'w'; 200]).unwrap();
        assert_eq!((wide.width, wide.height), (640, 48));
        // However much arrives, 8 KB of it are looked at.
        let huge = vec![b'x'; 1 << 20];
        assert_eq!(diz_from(&huge).unwrap().height, 16 * 16);
        for nothing in [&b""[..], b"   \r\n \r\n", b"\x1a", b"\x1b[2J"] {
            assert_eq!(diz_from(nothing), None, "{nothing:?}");
        }
    }

    /// Only a small, unencrypted `FILE_ID.DIZ` at the top of a ZIP is read, and only with the
    /// switch. What the table of contents rules out isn't looked for in the ZIP at all.
    #[test]
    fn only_a_zips_small_diz_is_read() {
        use blaze_source::{ArchiveKind, Listed};
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pack.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let how = zip::write::SimpleFileOptions::default();
        for (name, bytes) in [
            ("piece.ans", &b"art"[..]),
            ("File_Id.Diz", b"A pack of mine"),
        ] {
            zip.start_file(name, how).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        let listed = |name: &str, size: u64, encrypted: bool| Listed {
            name: name.into(),
            size,
            encrypted,
        };
        let files = [
            listed("piece.ans", 3, false),
            listed("File_Id.Diz", 14, false),
        ];
        let diz = diz_of(&path, ArchiveKind::Zip, &files).unwrap();
        assert_eq!(diz.text, "A pack of mine");
        // The table of contents says no: too large, encrypted, in a folder, or not there.
        let nowhere = dir.path().join("never-opened.zip");
        for files in [
            vec![listed("FILE_ID.DIZ", DIZ_BYTES + 1, false)],
            vec![listed("FILE_ID.DIZ", 14, true)],
            vec![listed("sub/FILE_ID.DIZ", 14, false)],
            vec![listed("piece.ans", 3, false)],
            vec![listed("FILE_ID.DIZ", 0, false)],
        ] {
            assert_eq!(diz_of(&path, ArchiveKind::Zip, &files), None, "{files:?}");
            assert_eq!(diz_of(&nowhere, ArchiveKind::Zip, &files), None);
        }
        // A ZIP of more files than any pack has isn't gone through once more for it.
        let mut many: Vec<Listed> = (0..DIZ_FILES - 1)
            .map(|i| listed(&format!("{i}.jpg"), 3, false))
            .collect();
        many.push(listed("File_Id.Diz", 14, false));
        assert!(diz_of(&path, ArchiveKind::Zip, &many).is_some());
        let before = read_for_tests::times(&path);
        many.push(listed("one-more.jpg", 3, false));
        assert_eq!(diz_of(&path, ArchiveKind::Zip, &many), None);
        assert_eq!(read_for_tests::times(&path), before, "and isn't opened");
        // Another kind of archive would have to be unpacked further, and isn't.
        assert_eq!(diz_of(&path, ArchiveKind::SevenZ, &files), None);
        let _off = crate::text_file::force(false);
        assert_eq!(diz_of(&path, ArchiveKind::Zip, &files), None);
    }

    /// An `.adf` is an Artworx picture or an Amiga disk. Its first bytes say which, and only
    /// the picture is let in.
    #[test]
    fn a_look_into_an_adf_tells_a_picture_from_a_disk() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        // Version 1, 64 colours, a font, and a row of cells.
        let mut artworx = vec![1u8];
        artworx.extend([42u8; 192]);
        artworx.extend([0u8; 4096]);
        artworx.extend([0xDB, 0x1F].repeat(80));
        let picture = put("Piece.ADF", &artworx);
        let mut amiga = b"DOS\0".to_vec();
        amiga.resize(901_120, 0);
        let disk = put("game.adf", &amiga);
        let short = put("short.adf", &[1, 2, 3]);
        let other = put("piece.dat", &artworx);
        for path in [&picture, &disk, &short, &other] {
            assert_eq!(classify_library_file(path), None, "{path:?} before a look");
            look_into_adf(path);
        }
        assert_eq!(
            classify_library_file(&picture),
            Some(LibraryItemKind::Image)
        );
        for path in [&disk, &short, &other] {
            assert_eq!(classify_library_file(path), None, "{path:?}");
        }
        // And it's drawn: 80 columns, one row, by its own font.
        let img = blaze_decode::decode_named_bytes("Piece.ADF", &artworx, None, false).unwrap();
        let facts = img.model.as_ref().unwrap().scene.as_ref().unwrap();
        assert_eq!((facts.columns, facts.rows, facts.own_font), (80, 1, true));
    }

    /// A file that's still being copied here is short, or not what it will be. Once it's all
    /// there it's looked into again and found: an answer is about one version of a file, and
    /// a read that couldn't tell is no answer. (It stayed unknown until Blaze was started
    /// again: Codex's finding, 2027-01-01.)
    #[test]
    fn a_file_thats_still_being_copied_is_looked_into_again() {
        let dir = tempfile::tempdir().unwrap();
        // An Artworx file with only its first hundred bytes here so far.
        let mut artworx = vec![1u8];
        artworx.extend([42u8; 192]);
        artworx.extend([0u8; 4096]);
        artworx.extend([0xDB, 0x1F].repeat(80));
        let adf = dir.path().join("piece.adf");
        std::fs::write(&adf, &artworx[..100]).unwrap();
        look_into_adf(&adf);
        assert_eq!(classify_library_file(&adf), None);
        std::fs::write(&adf, &artworx).unwrap();
        look_into_adf(&adf);
        assert_eq!(classify_library_file(&adf), Some(LibraryItemKind::Image));

        // A screen's memory of which half a row is here, then all of it.
        let screen = [0xDB, 0x1F].repeat(320);
        let bin = dir.path().join("later.bin");
        std::fs::write(&bin, &screen[..100]).unwrap();
        look_into_bin(&bin);
        assert_eq!(classify_library_file(&bin), None);
        std::fs::write(&bin, &screen).unwrap();
        look_into_bin(&bin);
        assert_eq!(classify_library_file(&bin), Some(LibraryItemKind::Image));

        // Empty, or not there yet: nothing is remembered about it either.
        let empty = dir.path().join("empty.bin");
        std::fs::write(&empty, b"").unwrap();
        look_into_bin(&empty);
        look_into_bin(&dir.path().join("not-yet.bin"));
        std::fs::write(&empty, &screen).unwrap();
        look_into_bin(&empty);
        assert_eq!(classify_library_file(&empty), Some(LibraryItemKind::Image));
    }

    /// A file that was a piece, and another one has its name by now: it's no picture any more.
    #[test]
    fn a_file_that_stops_being_a_piece_is_taken_back() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("was.bin");
        std::fs::write(&bin, [0xDB, 0x1F].repeat(320)).unwrap();
        look_into_bin(&bin);
        assert_eq!(classify_library_file(&bin), Some(LibraryItemKind::Image));
        // A program's data under the same name.
        let data: Vec<u8> = (0..4097u32).map(|i| (i * 7 % 256) as u8).collect();
        std::fs::write(&bin, &data).unwrap();
        look_into_bin(&bin);
        assert_eq!(classify_library_file(&bin), None);
        // What a look into a text said is none of this one's business.
        let ts = dir.path().join("app.ts");
        std::fs::write(&ts, b"const a = 1;\n").unwrap();
        crate::text_file::proven::look(&ts);
        let said = classify_library_file(&ts);
        assert!(matches!(said, Some(LibraryItemKind::Text(_))));
        look(&ts, || Some(false));
        assert_eq!(classify_library_file(&ts), said);
    }

    /// Whoever counts what's in a folder looks into every `.bin` in it, so a look has to be
    /// cheap: the file's size, its first 8 bytes and its last 128 say most of the time, and of
    /// a file that might be a screen's memory a few screens are read, never all of it. It was
    /// all of any file up to 1.28 MB: a count of a folder of 100,000 such files asked the
    /// drive for nearly 100 GiB (the review of 2027-01-01).
    #[test]
    fn a_look_into_a_bin_reads_little() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        // A megabyte of zeros, as a program's data is: its size isn't whole rows.
        let zeros = file("zeros.bin", &vec![0u8; 1 << 20]);
        assert_eq!(bin_is_art(&zeros), (Some(false), 136));
        // A megabyte that is whole rows: three screens of it are read.
        let rows = file("rows.bin", &vec![0u8; 1_024_000]);
        assert_eq!(bin_is_art(&rows), (Some(false), 136 + 3 * 8000));
        // A long piece of blocks is still one, by three screens of it.
        let long = file("long.bin", &[0xDB, 0x1F].repeat(160 * 2000));
        assert_eq!(bin_is_art(&long), (Some(true), 136 + 3 * 8000));
        // A screen, and a piece with a record, are read as they were.
        let screen = file("screen.bin", &[0xDB, 0x1F].repeat(160 * 25));
        assert_eq!(bin_is_art(&screen), (Some(true), 136 + 8000));
        use blaze_decode::blaze_ansi::sauce;
        let mut recorded = b"A\x07".repeat(333);
        recorded.push(0x1A);
        recorded.extend(sauce::record(sauce::BINARY_TEXT, 0, [0, 0], 0, ""));
        let recorded = file("recorded.bin", &recorded);
        assert_eq!(bin_is_art(&recorded), (Some(true), 136));
        // Past 16 MB nothing is read at all, and of an empty file nothing can be said.
        let huge = dir.path().join("huge.bin");
        std::fs::File::create(&huge)
            .unwrap()
            .set_len(LARGEST + 1)
            .unwrap();
        assert_eq!(bin_is_art(&huge), (Some(false), 0));
        assert_eq!(bin_is_art(&file("empty.bin", b"")), (None, 0));
    }

    #[test]
    fn without_the_switch_nobody_looks() {
        let _off = crate::text_file::force(false);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("screen.bin");
        std::fs::write(&path, [0xDB, 0x1F].repeat(320)).unwrap();
        look_into_bin(&path);
        assert!(crate::text_file::proven::known(&path).is_none());
        let mut artworx = vec![1u8; 193];
        artworx.extend([0u8; 4096 + 160]);
        let path = dir.path().join("piece.adf");
        std::fs::write(&path, artworx).unwrap();
        look_into_adf(&path);
        assert!(crate::text_file::proven::known(&path).is_none());
    }

    /// A piece that's at least two windows tall at the window's width gets that width, and a
    /// shorter one is fitted whole.
    #[test]
    fn a_long_piece_gets_the_windows_width() {
        let screen = (2560, 1440);
        // 80 columns of 8 pixels, square: a screen of 25 rows, one of 50, and 200 rows.
        assert_eq!(long_room((640, 400), 80, screen), None);
        // 50 rows at four times are 3,200 pixels: more than two windows of 1,440.
        let room = long_room((640, 800), 80, screen).unwrap();
        assert_eq!((room.width, room.lift), (1.0, 0.0));
        assert!(long_room((640, 3200), 80, screen).is_some());
        // 44 rows are 2,816: just under two windows.
        assert_eq!(long_room((640, 704), 80, screen), None);
        // In a tall window the same piece is shown whole.
        assert_eq!(long_room((640, 800), 80, (1000, 2000)), None);
        for nothing in [
            ((0, 800), 80, screen),
            ((640, 800), 0, screen),
            ((640, 800), 80, (0, 0)),
        ] {
            assert_eq!(long_room(nothing.0, nothing.1, nothing.2), None);
        }
    }

    /// A piece narrower than a screen's 80 columns keeps the size its cells would have on one:
    /// 40 columns get half the window. A wider one gets all of it.
    #[test]
    fn a_narrow_piece_isnt_blown_up_to_the_window() {
        let room = long_room((320, 3200), 40, (2560, 1440)).unwrap();
        assert_eq!(room.width, 0.5);
        // At half the window's width it has to be long, too: this one is 1.4 windows then.
        assert_eq!(long_room((320, 500), 40, (2560, 1440)), None);
        let wide = long_room((1280, 3200), 160, (2560, 1440)).unwrap();
        assert_eq!(wide.width, 1.0);
    }

    /// The room does what it's for: the picture is as wide as the window, or its share of it.
    #[test]
    fn the_room_makes_the_picture_as_wide_as_the_window() {
        for (size, columns, want) in [((640, 6400), 80, 2560.0), ((320, 6400), 40, 1280.0)] {
            let view = blaze_render::ViewTransform {
                room: long_room(size, columns, (2560, 1440)),
                ..Default::default()
            };
            let placed = view.placement(size.0, size.1, 2560, 1440);
            assert!((placed.w - want).abs() < 0.5, "{} for {size:?}", placed.w);
        }
    }

    #[test]
    fn details_say_who_made_it_and_how_its_drawn() {
        let rows = fields(&info());
        let row = |name: &str| {
            rows.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(row("Title"), Some("A Title"));
        assert_eq!(row("Artist"), Some("Somebody"));
        assert_eq!(row("Group"), Some("A Group"));
        assert_eq!(row("Date"), Some("1996-09-01"));
        assert_eq!(row("Font"), Some("IBM VGA, 16 rows"));
        assert_eq!(row("Cells"), Some("9 px wide, DOS screen"));
        assert_eq!(row("Colors"), Some("Some text blinks"));
        assert_eq!(row("Comment"), Some("first line second"));
        assert_eq!(row("Note"), None);
        assert_eq!(
            dimensions(&info()),
            "80 × 1,205 characters, 720 × 26,028 px"
        );
    }

    #[test]
    fn details_leave_out_what_the_file_doesnt_say() {
        let bare = blaze_decode::SceneInfo {
            title: String::new(),
            artist: "  ".into(),
            group: String::new(),
            date: Some((2019, 0, 0)),
            comments: Vec::new(),
            font: "Amiga Topaz 2+".into(),
            font_missing: true,
            cell: (8, 16),
            dos_aspect: false,
            ice: true,
            blinks: false,
            plays: false,
            cut_short: true,
            ..info()
        };
        let rows = fields(&bare);
        let names: Vec<&str> = rows.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["Date", "Font", "Cells", "Colors", "Note"]);
        let row = |name: &str| {
            rows.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(row("Date"), Some("2019"));
        assert_eq!(row("Font"), Some("Amiga Topaz 2+ (shown in IBM VGA)"));
        assert_eq!(row("Cells"), Some("8 px wide, square pixels"));
        assert_eq!(row("Colors"), Some("iCE colors (bright backgrounds)"));
        let own = blaze_decode::SceneInfo {
            own_font: true,
            date: Some((2013, 11, 0)),
            ..bare
        };
        let rows = fields(&own);
        let row = |name: &str| {
            rows.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(
            (row("Font"), row("Date")),
            (Some("Its own"), Some("2013-11"))
        );
    }
}
