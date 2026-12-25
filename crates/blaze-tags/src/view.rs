//! What FFmpeg gets to see of a file (audio-plan §5.4).
//!
//! FFmpeg allocates a tag's claimed size before it reads it. So the parts that can be large are shown
//! to it as something it skips. Nothing moves: a hidden part keeps its place and its length, so every
//! position in the file stays right. Checked against FFmpeg 8.1's demuxers.
use crate::{ape, asf, avi, id3, matroska, mp4, riff, vorbis, wide, Cur, ReadAt, Refused, Res};

/// What the content is, whatever the name says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// A row of frames, like MP3 and ADTS, or anything not in this list.
    Raw,
    Flac,
    Ogg,
    Mp4,
    Wav,
    Aiff,
    Matroska,
    Asf,
    /// DSD in Sony's file, and in Philips'.
    Dsf,
    Dff,
    Caf,
    Avi,
    /// Such as WebP.
    OtherRiff,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Patch {
    at: u64,
    bytes: Vec<u8>,
}

/// Read the file as it is, stop at `len`, and call [`View::apply`] on everything that's read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// Shorter than the file if it ends with an ID3v1 or APE tag, which are hidden that way.
    pub len: u64,
    pub format: Format,
    /// By position, and none overlaps another.
    pub(crate) patches: Vec<Patch>,
}

impl View {
    /// Put the changed bytes into `buf`, which was read at `at`.
    pub fn apply(&self, at: u64, buf: &mut [u8]) {
        let end = at + buf.len() as u64;
        let first = self
            .patches
            .partition_point(|p| p.at + p.bytes.len() as u64 <= at);
        for p in self.patches[first..].iter().take_while(|p| p.at < end) {
            let from = p.at.max(at);
            let to = (p.at + p.bytes.len() as u64).min(end);
            let new = &p.bytes[(from - p.at) as usize..(to - p.at) as usize];
            buf[(from - at) as usize..(to - at) as usize].copy_from_slice(new);
        }
    }
}

/// Texts and tables over this are hidden too. FFmpeg needs none of them to play.
pub(crate) const LARGE: u64 = 1024 * 1024;
/// An index with more entries than this belongs to a week of music.
pub(crate) const MAX_INDEX: u64 = 64 * 1024 * 1024;

/// Look at a file's structure, without its audio, and say what to hide.
///
/// It's refused if its parts contradict each other: then their real ends aren't known, and nothing
/// can be hidden safely. An error from the reader is [`Refused::Source`], unchanged.
pub fn view(src: &mut dyn ReadAt) -> Result<View, Refused> {
    let mut cur = Cur::new(src);
    let cur = &mut cur;
    if cur.len == 0 {
        return Err(Refused::Malformed("the file is empty"));
    }
    let mut v = View {
        len: cur.len,
        format: Format::Raw,
        patches: Vec::new(),
    };
    let (tags, start) = id3::leading(cur)?;
    for tag in &tags {
        hide_id3(tag, &mut v);
    }
    v.format = format_at(cur, start)?;
    match v.format {
        Format::Flac => {
            vorbis::blocks(cur, start, |cur, kind, at, len| {
                // A picture, or comments with pictures in them: shown as padding.
                if kind == 6 || kind == 4 && len > LARGE {
                    let [head] = cur.get(at - 4)?;
                    v.patch(at - 4, vec![head & 0x80 | 1]);
                }
                Ok(())
            })?;
            cut_end(cur, start, &mut v)?;
        }
        Format::Raw => cut_end(cur, start, &mut v)?,
        Format::Mp4 => mp4(cur, start, &mut v)?,
        Format::Wav | Format::Aiff => chunks(cur, start, &mut v)?,
        Format::Matroska => matroska(cur, start, &mut v)?,
        Format::Asf => asf(cur, start, &mut v)?,
        Format::Dsf => wide::hide_in_dsf(cur, start, &mut v)?,
        Format::Dff => wide::hide_in_dff(cur, start, &mut v)?,
        Format::Caf => wide::hide_in_caf(cur, start, &mut v)?,
        Format::Avi => avi::hide(cur, start, &mut v)?,
        Format::Ogg | Format::OtherRiff => {}
    }
    v.patches.sort_by_key(|p| p.at);
    Ok(v)
}

pub fn format_at(cur: &mut Cur, at: u64) -> Res<Format> {
    let mut head = [0; 16];
    let some = cur.some(at, 16)?;
    head[..some.len()].copy_from_slice(some);
    Ok(match &head {
        [b'f', b'L', b'a', b'C', ..] => Format::Flac,
        [b'O', b'g', b'g', b'S', ..] => Format::Ogg,
        [0x1A, 0x45, 0xDF, 0xA3, ..] => Format::Matroska,
        [b'R', b'I', b'F', b'F', ..]
        | [b'R', b'F', b'6', b'4', ..]
        | [b'B', b'W', b'6', b'4', ..] => {
            if &head[8..12] == b"WAVE" {
                Format::Wav
            } else if &head[..4] == b"RIFF" && &head[8..12] == b"AVI " {
                Format::Avi
            } else {
                Format::OtherRiff
            }
        }
        [b'F', b'O', b'R', b'M', _, _, _, _, b'A', b'I', b'F', b'F' | b'C', ..] => Format::Aiff,
        _ if head == asf::HEADER => Format::Asf,
        [b'D', b'S', b'D', b' ', 28, 0, 0, 0, 0, 0, 0, 0, ..] => Format::Dsf,
        [b'F', b'R', b'M', b'8', _, _, _, _, _, _, _, _, b'D', b'S', b'D', b' '] => Format::Dff,
        [b'c', b'a', b'f', b'f', 0, 1, ..] => Format::Caf,
        [_, _, _, _, kind @ ..] => match &kind[..4] {
            b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide" | b"pnot" => Format::Mp4,
            _ => Format::Raw,
        },
    })
}

impl View {
    pub(crate) fn patch(&mut self, at: u64, bytes: Vec<u8>) {
        self.patches.push(Patch { at, bytes });
    }
}

/// FFmpeg skips a tag whose version it doesn't know in one go. It would leave a footer standing, so
/// the size includes that.
fn hide_id3(tag: &id3::Tag, v: &mut View) {
    let size = tag.next() - tag.at - 10;
    let seven = |shift: u32| (size >> shift) as u8 & 0x7F;
    v.patch(
        tag.at + 3,
        vec![9, 0, 0, seven(21), seven(14), seven(7), seven(0)],
    );
}

/// An ID3v1 or APE tag at the end isn't audio, and FFmpeg would count it as some.
fn cut_end(cur: &mut Cur, start: u64, v: &mut View) -> Res<()> {
    let whole = cur.len;
    if whole.saturating_sub(start) < 128 {
        return Ok(());
    }
    if cur.get::<3>(whole - 128)? == *b"TAG" {
        v.len = whole - 128;
    }
    match ape::find(cur) {
        Ok(Some(tag)) if tag.start >= start => v.len = tag.start,
        Err(Refused::Source(e)) => return Err(Refused::Source(e)),
        // Without a size to trust, the footer and what's before it stay. They're only noise.
        _ => {}
    }
    Ok(())
}

fn chunks(cur: &mut Cur, start: u64, v: &mut View) -> Res<()> {
    let aiff = v.format == Format::Aiff;
    riff::chunks(cur, start, aiff, |cur, c| {
        match &c.kind {
            b"id3 " | b"ID3 " => match id3::at(cur, c.body)? {
                Some(tag) if tag.next() <= c.body + c.len => hide_id3(&tag, v),
                _ => v.patch(c.at, b"JUNK".to_vec()),
            },
            b"LIST" | b"NAME" | b"AUTH" | b"ANNO" | b"(c) " if c.len > LARGE => {
                v.patch(c.at, b"JUNK".to_vec());
            }
            _ => {}
        }
        Ok(())
    })
}

/// FFmpeg reads on until it has the index and has come to the audio.
fn mp4(cur: &mut Cur, start: u64, v: &mut View) -> Res<()> {
    let (mut at, mut index, mut audio) = (start, false, false);
    while !(index && audio) {
        let Some(b) = mp4::atom(cur, at, cur.len)? else {
            break;
        };
        at = b.end;
        match &b.kind {
            b"moov" if b.over => return Err(Refused::Malformed("the MP4 index is cut off")),
            b"mdat" | b"moof" => audio = true,
            b"free" | b"skip" | b"wide" => {}
            kind => {
                index |= kind == b"moov";
                boxes(cur, b.at, b.end, 0, v)?;
            }
        }
    }
    if !index {
        return Err(Refused::Malformed("an MP4 without its index"));
    }
    Ok(())
}

fn boxes(cur: &mut Cur, from: u64, end: u64, depth: u8, v: &mut View) -> Res<()> {
    let mut at = from;
    while let Some(b) = mp4::atom(cur, at, end)? {
        at = b.end;
        let len = b.end - b.body;
        match &b.kind {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"udta" | b"ilst" | b"edts"
            | b"mvex"
                if depth < 8 =>
            {
                boxes(cur, b.body, b.end, depth + 1, v)?;
            }
            b"meta" if depth < 8 => {
                let skip = mp4::meta_skip(cur, &b)?;
                boxes(cur, b.body + skip, b.end, depth + 1, v)?;
            }
            b"cmov" => return Err(Refused::NotHandled("a compressed MP4 index")),
            b"stts" | b"ctts" | b"stsc" | b"stsz" | b"stz2" | b"stco" | b"co64" | b"stss" => {
                table(cur, &b)?;
            }
            // FFmpeg reads a few bytes of a `free` box and looks for more boxes in them.
            _ if &b.kind == b"covr" || len > LARGE => {
                v.patch(b.at + 4, b"free".to_vec());
                v.patch(b.body, vec![0; len.min(16) as usize]);
            }
            _ => {}
        }
    }
    Ok(())
}

/// FFmpeg makes room for as many entries as a table claims.
fn table(cur: &mut Cur, b: &mp4::Atom) -> Res<()> {
    let count = |cur: &mut Cur, at: u64| Ok(u64::from(cur.u32(b.body + at)?));
    let (entries, bits, head) = match &b.kind {
        b"stsz" if cur.u32(b.body + 4)? != 0 => return Ok(()),
        b"stsz" => (count(cur, 8)?, 32, 12),
        b"stz2" => {
            let [.., bits] = cur.get::<8>(b.body)?;
            (count(cur, 8)?, u64::from(bits), 12)
        }
        b"stsc" => (count(cur, 4)?, 96, 8),
        b"stts" | b"ctts" | b"co64" => (count(cur, 4)?, 64, 8),
        _ => (count(cur, 4)?, 32, 8),
    };
    let size = entries * bits / 8;
    if b.over || b.body + head + size > b.end {
        return Err(Refused::Malformed("an MP4 table is larger than its box"));
    }
    if size > MAX_INDEX {
        return Err(Refused::TooLarge("the MP4 index"));
    }
    Ok(())
}

fn matroska(cur: &mut Cur, start: u64, v: &mut View) -> Res<()> {
    matroska::parts(cur, start, &mut |_, e, end| {
        match e.id {
            matroska::ATTACHMENTS => void(e, end, v),
            matroska::TAGS | matroska::CHAPTERS if end - e.body > LARGE => void(e, end, v),
            _ => {}
        }
        Ok(())
    })
}

/// Show an element as an empty one of the same length.
fn void(e: &matroska::Element, end: u64, v: &mut View) {
    let wide = (e.body - e.at - 1).min(8);
    let size = end - e.at - 1 - wide;
    let mut bytes = (size | 1 << (7 * wide)).to_be_bytes()[8 - wide as usize..].to_vec();
    bytes.insert(0, 0xEC);
    v.patch(e.at, bytes);
}

fn asf(cur: &mut Cur, start: u64, v: &mut View) -> Res<()> {
    asf::objects(cur, start, &mut |_, o| {
        if o.end - o.at > LARGE {
            v.patch(o.at, asf::NOTHING.to_vec());
        }
        Ok(())
    })
}
