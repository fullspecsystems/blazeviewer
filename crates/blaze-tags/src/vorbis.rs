//! Vorbis comments, in FLAC and in Ogg, and FLAC's pictures.
use crate::{id3, text, Cur, Field, Refused, Res, Tags, MAX_WHOLE};

/// Ogg's headers. A file with more before its audio isn't played either.
const MAX_HEADERS: u64 = 8 * 1024 * 1024;

/// FLAC's metadata blocks: what each is, where its content is, and whether it's the last.
pub fn blocks(
    cur: &mut Cur,
    start: u64,
    mut each: impl FnMut(&mut Cur, u8, u64, u64) -> Res<()>,
) -> Res<u64> {
    let mut at = start + 4;
    loop {
        cur.step()?;
        let [kind, a, b, c] = cur.get(at)?;
        let len = u64::from(u32::from_be_bytes([0, a, b, c]));
        if at + 4 + len > cur.len {
            return Err(Refused::Malformed(
                "a FLAC block runs past the end of the file",
            ));
        }
        each(cur, kind & 0x7F, at + 4, len)?;
        at += 4 + len;
        if kind & 0x80 != 0 {
            return Ok(at);
        }
    }
}

pub fn flac(cur: &mut Cur, start: u64, out: &mut Tags) -> Res<()> {
    blocks(cur, start, |cur, kind, at, len| match kind {
        4 => comments(cur, at, len, out),
        6 => picture(cur, at, len, out),
        _ => Ok(()),
    })?;
    Ok(())
}

/// A picture block: kind, type, description, four numbers, the picture. Each text has its length
/// before it.
fn picture(cur: &mut Cur, at: u64, len: u64, out: &mut Tags) -> Res<()> {
    let end = at + len;
    let kind = cur.u32(at)?;
    let mut pos = at + 4;
    for _ in 0..2 {
        pos += 4 + u64::from(cur.u32(pos)?);
        if pos > end {
            return Err(Refused::Malformed(
                "a FLAC picture's name runs past its block",
            ));
        }
    }
    let size = u64::from(cur.u32(pos + 16)?);
    pos += 20;
    if pos + size > end {
        return Err(Refused::Malformed("a FLAC picture runs past its block"));
    }
    let bytes = cur.stretch(pos, size)?;
    out.picture(kind.min(255) as u8, bytes);
    Ok(())
}

/// The maker's name, a count, then "NAME=value" with lengths before them.
fn comments(cur: &mut Cur, at: u64, len: u64, out: &mut Tags) -> Res<()> {
    out.found.push("Vorbis comments");
    let end = at + len;
    let mut pos = at + 4 + u64::from(cur.u32_le(at)?);
    if pos + 4 > end {
        return Err(Refused::Malformed("the comments are cut off"));
    }
    let count = cur.u32_le(pos)?;
    pos += 4;
    let (mut tracks, mut discs) = (None, None);
    for _ in 0..count {
        cur.step()?;
        if pos + 4 > end {
            break;
        }
        let len = u64::from(cur.u32_le(pos)?);
        pos += 4;
        if pos + len > end {
            return Err(Refused::Malformed("a comment runs past the others"));
        }
        let from = pos;
        pos += len;
        let head = cur.some(from, len.min(64) as usize)?;
        let Some(eq) = head.iter().position(|&b| b == b'=') else {
            continue;
        };
        let name = text::latin1(&head[..eq]).to_ascii_lowercase();
        let (from, len) = (from + eq as u64 + 1, len - eq as u64 - 1);
        let field = match name.as_str() {
            "title" => Field::Title,
            "artist" => Field::Artist,
            "albumartist" | "album artist" => Field::AlbumArtist,
            "album" => Field::Album,
            "tracknumber" => Field::Track,
            "discnumber" => Field::Disc,
            "date" => Field::Date,
            "genre" => Field::Genre,
            "composer" => Field::Composer,
            "description" | "comment" => Field::Comment,
            "lyrics" | "unsyncedlyrics" => Field::Lyrics,
            "cuesheet" => Field::CueSheet,
            "tracktotal" | "totaltracks" => {
                tracks = Some(text::utf8(&cur.text(from, len)?));
                continue;
            }
            "disctotal" | "totaldiscs" => {
                discs = Some(text::utf8(&cur.text(from, len)?));
                continue;
            }
            "metadata_block_picture" => {
                encoded(cur, from, len, out)?;
                continue;
            }
            _ => match id3::gain(&name) {
                Some(field) => field,
                None => continue,
            },
        };
        let value = cur.text(from, len)?;
        out.add(field, &text::cut(text::utf8(&value)));
    }
    out.total(Field::Track, tracks);
    out.total(Field::Disc, discs);
    Ok(())
}

fn encoded(cur: &mut Cur, at: u64, len: u64, out: &mut Tags) -> Res<()> {
    if len > MAX_WHOLE {
        return Err(Refused::TooLarge("a picture"));
    }
    let Some(block) = text::base64(&cur.bytes(at, len)?) else {
        return Ok(());
    };
    let mut block = block.as_slice();
    let mut mem = Cur::new(&mut block);
    mem.memory = true;
    let len = mem.len;
    // A damaged picture doesn't spoil the comments after it.
    let result = picture(&mut mem, 0, len, out);
    out.stop(result);
    Ok(())
}

/// The second packet of the first audio stream holds the comments. It can go on for many pages.
pub fn ogg(cur: &mut Cur, start: u64, out: &mut Tags) -> Res<()> {
    let mut at = start;
    let mut stream: Option<(u32, Codec)> = None;
    let mut packet: Vec<u8> = Vec::new();
    let mut read = 0u64;
    loop {
        cur.step()?;
        let head: [u8; 27] = cur.get(at)?;
        if !head.starts_with(b"OggS") {
            return Err(Refused::Malformed("an Ogg page isn't where it should be"));
        }
        let serial = u32::from_le_bytes([head[14], head[15], head[16], head[17]]);
        let table = cur.bytes(at + 27, head[26].into())?;
        let mut body = at + 27 + table.len() as u64;
        let len: u64 = table.iter().map(|&b| u64::from(b)).sum();
        at = body + len;
        let first = head[5] & 2 != 0;
        match (&stream, first) {
            (None, true) => {
                let ident = cur.some(body, 16)?;
                if let Some(codec) = Codec::of(ident) {
                    stream = Some((serial, codec));
                }
                continue;
            }
            (None, false) => return Err(Refused::NotHandled("an Ogg without known audio")),
            (Some((ours, _)), _) if *ours != serial => continue,
            _ => {}
        }
        read += len;
        if read > MAX_HEADERS {
            return Err(Refused::TooLarge("the comments"));
        }
        for lace in table {
            packet.extend(cur.some(body, lace.into())?);
            body += u64::from(lace);
            if lace == 255 {
                continue;
            }
            let codec = stream.as_ref().map(|s| s.1);
            if codec.is_some_and(|c| c.done(&packet, out)) {
                return Ok(());
            }
            packet.clear();
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Codec {
    Vorbis,
    Opus,
    Speex,
    Flac,
}

impl Codec {
    fn of(ident: &[u8]) -> Option<Codec> {
        let is = |s: &[u8]| ident.starts_with(s);
        [
            (is(b"\x01vorbis"), Codec::Vorbis),
            (is(b"OpusHead"), Codec::Opus),
            (is(b"Speex   "), Codec::Speex),
            (is(b"\x7FFLAC"), Codec::Flac),
        ]
        .into_iter()
        .find_map(|(yes, codec)| yes.then_some(codec))
    }

    /// Take what's in a header packet. True after the last one that can hold tags.
    fn done(self, packet: &[u8], out: &mut Tags) -> bool {
        let skip = match self {
            Codec::Vorbis => 7,
            Codec::Opus => 8,
            Codec::Speex => 0,
            Codec::Flac => 4,
        };
        let mut packet = packet;
        let kind = packet.first().map_or(0, |b| b & 0x7F);
        let last = self != Codec::Flac || packet.first().is_none_or(|b| b & 0x80 != 0);
        let mut mem = Cur::new(&mut packet);
        mem.memory = true;
        let Some(len) = mem.len.checked_sub(skip) else {
            return true;
        };
        let result = match (self, kind) {
            (Codec::Flac, 6) => picture(&mut mem, skip, len, out),
            (Codec::Flac, 4) => comments(&mut mem, skip, len, out),
            (Codec::Flac, _) => Ok(()),
            _ => comments(&mut mem, skip, len, out),
        };
        out.stop(result);
        last
    }
}
