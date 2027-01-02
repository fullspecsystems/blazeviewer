//! What an audio file says about itself: titles, covers and chapters (task #179, audio-plan §5.4, §6).
//!
//! Two things come from here. [`tags`] reads the tags. [`view`] says how to show the file to FFmpeg
//! so that it never sees them: FFmpeg allocates whatever size a tag claims, and Blaze reads the tags
//! itself.
//!
//! Everything works on a [`ReadAt`] with small reads that hop from structure to structure, so a
//! picture of 70 MB costs nothing until someone asks for it. The bytes are untrusted: nothing panics,
//! no claimed size is allocated, and every count and length has a limit below.
use std::fmt;
use std::io;

mod ape;
mod asf;
mod avi;
mod film;
mod id3;
mod matroska;
mod mp4;
mod mpeg;
mod riff;
mod text;
mod view;
mod vorbis;
mod wide;

pub use film::{shot, Shot};
pub use mpeg::{rate_control, RateControl};
pub use view::{view, Format, View};

/// Longer values are cut. Lyrics and show notes are the long ones.
const MAX_TEXT: usize = 256 * 1024;
/// Values, pictures and chapters kept from one file.
const MAX_FIELDS: usize = 512;
const MAX_PICTURES: usize = 64;
const MAX_CHAPTERS: usize = 4096;
/// Frames, blocks, boxes or chunks looked at in one file.
const MAX_STEPS: usize = 16 * 1024;
/// What has to be read into memory as a whole, since it's stored in a changed form.
const MAX_WHOLE: u64 = 32 * 1024 * 1024;

/// A file, or an entry of an archive. The reader behind it keeps the budget and the deadline: an
/// error from it ends the walk and comes back unchanged in [`Refused::Source`].
pub trait ReadAt {
    fn len(&self) -> u64;
    /// Like `Read::read`, at a position. 0 means the end.
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize>;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Lent for a while.
impl<R: ReadAt + ?Sized> ReadAt for &mut R {
    fn len(&self) -> u64 {
        (**self).len()
    }
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        (**self).read_at(at, buf)
    }
    fn is_empty(&self) -> bool {
        (**self).is_empty()
    }
}

impl ReadAt for &[u8] {
    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        let from = usize::try_from(at).ok().and_then(|at| self.get(at..));
        let from = from.unwrap_or_default();
        let n = from.len().min(buf.len());
        buf[..n].copy_from_slice(&from[..n]);
        Ok(n)
    }
}

/// Why there's no answer.
#[derive(Debug)]
pub enum Refused {
    /// The reader failed: its budget, its deadline, a cancelled job or the disk. That says nothing
    /// about the file.
    Source(io::Error),
    /// The file contradicts itself or is cut off, so where its parts end can't be known.
    Malformed(&'static str),
    /// It's consistent, but over one of the limits.
    TooLarge(&'static str),
    /// Real, and left out on purpose.
    NotHandled(&'static str),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Source(e) => write!(f, "{e}"),
            Refused::Malformed(why) | Refused::TooLarge(why) | Refused::NotHandled(why) => {
                f.write_str(why)
            }
        }
    }
}
impl std::error::Error for Refused {}

type Res<T> = Result<T, Refused>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    Title,
    Artist,
    AlbumArtist,
    Album,
    /// "3" or "3/12".
    Track,
    Disc,
    Date,
    Genre,
    Composer,
    Comment,
    Lyrics,
    /// The list of tracks of a CD that's in one file, as in a `.cue` file.
    CueSheet,
    TrackGain,
    AlbumGain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Bytes {
    /// A stretch of the file.
    At(u64, u64),
    Owned(Vec<u8>),
}

/// A picture that hasn't been read yet, unless the file stores it in a changed form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// The number ID3 and FLAC share: 3 is the front cover.
    pub kind: u8,
    bytes: Bytes,
}

impl Picture {
    pub fn len(&self) -> u64 {
        match &self.bytes {
            Bytes::At(_, len) => *len,
            Bytes::Owned(b) => b.len() as u64,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How much of the file it takes up, more or less: Ogg writes pictures as text, a third longer.
    pub fn stored_len(&self) -> u64 {
        match &self.bytes {
            Bytes::At(_, len) => *len,
            Bytes::Owned(b) => b.len() as u64 / 3 * 4,
        }
    }

    /// The encoded picture. What the file calls it isn't reported, since it's often wrong: look at
    /// the bytes.
    pub fn load(&self, src: &mut dyn ReadAt, max: u64) -> Res<Vec<u8>> {
        if self.len() > max {
            return Err(Refused::TooLarge("the picture"));
        }
        match &self.bytes {
            Bytes::At(at, len) => Cur::new(src).bytes(*at, *len),
            Bytes::Owned(b) => Ok(b.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Chapter {
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub title: Option<String>,
    pub picture: Option<Picture>,
}

#[derive(Debug, Default)]
pub struct Tags {
    fields: Vec<(Field, String)>,
    /// In the file's order.
    pub pictures: Vec<Picture>,
    /// By start time.
    pub chapters: Vec<Chapter>,
    /// The kinds of tag found, such as "ID3v2.4".
    pub found: Vec<&'static str>,
    /// Why there may be more than this in the file.
    pub stopped: Option<Refused>,
}

impl Tags {
    pub fn get(&self, field: Field) -> impl Iterator<Item = &str> {
        let of = self.fields.iter().filter(move |(f, _)| *f == field);
        of.map(|(_, v)| v.as_str())
    }

    /// Several values as one: "First Artist, Second Artist".
    pub fn joined(&self, field: Field) -> Option<String> {
        let all: Vec<&str> = self.get(field).collect();
        (!all.is_empty()).then(|| all.join(", "))
    }

    /// The first front cover, or else the first picture.
    pub fn cover(&self) -> Option<&Picture> {
        let front = self.pictures.iter().find(|p| p.kind == 3);
        front.or(self.pictures.first())
    }

    fn add(&mut self, field: Field, value: &str) {
        let value = value.trim_matches(|c: char| c.is_whitespace() || c == '\0');
        let again = self.fields.iter().any(|(f, v)| *f == field && v == value);
        if !value.is_empty() && !again && self.fields.len() < MAX_FIELDS {
            self.fields.push((field, value.into()));
        }
    }

    fn picture(&mut self, kind: u8, bytes: Bytes) {
        let picture = Picture { kind, bytes };
        if !picture.is_empty() && self.pictures.len() < MAX_PICTURES {
            self.pictures.push(picture);
        }
    }

    /// "3" and "12", which some formats keep apart, become "3/12".
    fn total(&mut self, field: Field, total: Option<String>) {
        let Some(total) = total.filter(|t| !t.is_empty() && t != "0") else {
            return;
        };
        if let Some((_, v)) = self.fields.iter_mut().find(|(f, _)| *f == field) {
            if !v.contains('/') {
                *v = format!("{v}/{total}");
            }
        }
    }

    /// Take from another tag of the same file what this one doesn't have, field by field.
    fn fill(&mut self, other: Tags) {
        let had: Vec<Field> = self.fields.iter().map(|(f, _)| *f).collect();
        let new = other.fields.into_iter().filter(|(f, _)| !had.contains(f));
        self.fields.extend(new);
        if self.pictures.is_empty() {
            self.pictures = other.pictures;
        }
        if self.chapters.is_empty() {
            self.chapters = other.chapters;
        }
        self.found.extend(other.found);
        self.stopped = self.stopped.take().or(other.stopped);
    }

    /// Keep what was read when the rest can't be.
    fn stop(&mut self, result: Res<()>) {
        if let Err(why) = result {
            self.stopped.get_or_insert(why);
        }
    }
}

/// Read the tags of a file, whatever its name says: MP3, AAC, FLAC, Ogg, MP4, WAV, AIFF, Matroska,
/// Windows Media, CAF, DSD and those with an APE tag. A file without any gives empty ones.
pub fn tags(src: &mut dyn ReadAt) -> Tags {
    let mut cur = Cur::new(src);
    let mut out = Tags::default();
    let result = read(&mut cur, &mut out);
    out.stop(result);
    out.chapters.sort_by_key(|c| c.start_ms);
    out
}

fn read(cur: &mut Cur, out: &mut Tags) -> Res<()> {
    let mut id3 = Tags::default();
    let result = leading(cur, &mut id3).and_then(|start| the_rest(cur, start, &mut id3, out));
    out.fill(id3);
    result
}

/// ID3v2 tags at the start. What they say counts, even if nothing after them can be read.
fn leading(cur: &mut Cur, out: &mut Tags) -> Res<u64> {
    let mut start = 0;
    for _ in 0..16 {
        let Some(tag) = id3::at(cur, start)? else {
            break;
        };
        let mut one = Tags::default();
        let result = id3::read(cur, &tag, &mut one);
        one.stop(result);
        out.fill(one);
        start = tag.next();
    }
    Ok(start)
}

fn the_rest(cur: &mut Cur, start: u64, id3: &mut Tags, out: &mut Tags) -> Res<()> {
    match view::format_at(cur, start)? {
        Format::Flac => vorbis::flac(cur, start, out),
        Format::Ogg => vorbis::ogg(cur, start, out),
        Format::Mp4 => mp4::read(cur, start, out),
        Format::Wav => riff::read(cur, start, false, out),
        Format::Aiff => riff::read(cur, start, true, out),
        Format::Raw => {
            let mut end = Tags::default();
            let result = ape::read(cur, &mut end);
            id3.fill(end);
            result
        }
        Format::Matroska => matroska::read(cur, start, out),
        Format::Asf => asf::read(cur, start, out),
        Format::Dsf => wide::read_dsf(cur, start, out),
        Format::Dff => wide::read_dff(cur, start, out),
        Format::Caf => wide::read_caf(cur, start, out),
        Format::Avi => riff::read(cur, start, false, out),
        Format::OtherRiff => Ok(()),
    }
}

#[derive(Default)]
struct Window {
    at: u64,
    bytes: Vec<u8>,
}

impl Window {
    fn end(&self) -> u64 {
        self.at + self.bytes.len() as u64
    }
}

/// Reads through a small window, so a run of headers costs one read.
struct Cur<'a> {
    src: &'a mut dyn ReadAt,
    len: u64,
    window: Window,
    /// The one before it.
    before: Window,
    steps: usize,
    /// The positions are places in memory and not in the file.
    memory: bool,
}

const WINDOW: usize = 8 * 1024;
const CUT_OFF: Refused = Refused::Malformed("the file is cut off");

impl<'a> Cur<'a> {
    fn new(src: &'a mut dyn ReadAt) -> Self {
        let len = src.len();
        Cur {
            src,
            len,
            window: Window::default(),
            before: Window::default(),
            steps: 0,
            memory: false,
        }
    }

    /// Count one more structure, so that a chain of millions of tiny ones ends.
    fn step(&mut self) -> Res<()> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return Err(Refused::TooLarge("too many parts"));
        }
        Ok(())
    }

    /// Up to `len` bytes: fewer at the end of the file.
    fn some(&mut self, at: u64, len: usize) -> Res<&[u8]> {
        let len = len.min(self.len.saturating_sub(at) as usize);
        let holds = |w: &Window| at >= w.at && at + len as u64 <= w.end();
        if !holds(&self.window) && holds(&self.before) {
            // A look ahead, and back again.
            std::mem::swap(&mut self.window, &mut self.before);
        }
        if !holds(&self.window) {
            // What's there already isn't read again: going on is cheap, and jumping isn't.
            let w = &mut self.window;
            let kept = if (w.at..=w.end()).contains(&at) {
                w.bytes.split_off((at - w.at) as usize)
            } else {
                Vec::new()
            };
            let from = at + kept.len() as u64;
            let more = self.fetch(from, (len - kept.len()).max(WINDOW))?;
            if kept.is_empty() {
                self.before = std::mem::take(&mut self.window);
            }
            self.window = Window {
                at,
                bytes: [kept, more].concat(),
            };
        }
        let bytes = &self.window.bytes;
        let from = ((at - self.window.at) as usize).min(bytes.len());
        Ok(&bytes[from..(from + len).min(bytes.len())])
    }

    fn fetch(&mut self, at: u64, len: usize) -> Res<Vec<u8>> {
        let len = len.min(self.len.saturating_sub(at) as usize);
        let mut out = Vec::new();
        // Grows with what arrives, not with what was claimed.
        while out.len() < len {
            let from = out.len();
            out.resize(len.min(from + 1024 * 1024), 0);
            let n = self.src.read_at(at + from as u64, &mut out[from..]);
            let n = n.map_err(Refused::Source)?;
            out.truncate(from + n);
            if n == 0 {
                break;
            }
        }
        Ok(out)
    }

    fn get<const N: usize>(&mut self, at: u64) -> Res<[u8; N]> {
        self.some(at, N)?.try_into().map_err(|_| CUT_OFF)
    }

    fn u32(&mut self, at: u64) -> Res<u32> {
        Ok(u32::from_be_bytes(self.get(at)?))
    }

    fn u32_le(&mut self, at: u64) -> Res<u32> {
        Ok(u32::from_le_bytes(self.get(at)?))
    }

    /// All of it, for something whose size is known to be reasonable.
    fn bytes(&mut self, at: u64, len: u64) -> Res<Vec<u8>> {
        if len <= WINDOW as u64 {
            let some = self.some(at, len as usize)?.to_vec();
            return if some.len() as u64 == len {
                Ok(some)
            } else {
                Err(CUT_OFF)
            };
        }
        if at.checked_add(len).is_none_or(|end| end > self.len) {
            return Err(CUT_OFF);
        }
        let all = self.fetch(at, len as usize)?;
        if all.len() as u64 == len {
            Ok(all)
        } else {
            Err(CUT_OFF)
        }
    }

    /// The start of a text that may be longer than anyone will read.
    fn text(&mut self, at: u64, len: u64) -> Res<Vec<u8>> {
        self.bytes(at, len.min(MAX_TEXT as u64))
    }

    /// A picture where it is, or its bytes if this is a copy in memory.
    fn stretch(&mut self, at: u64, len: u64) -> Res<Bytes> {
        if self.memory {
            return Ok(Bytes::Owned(self.bytes(at, len)?));
        }
        Ok(Bytes::At(at, len))
    }
}

#[cfg(test)]
mod tests;
