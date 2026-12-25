//! ID3v2.2 to 2.4 at the start of a file or in a chunk of its own, and ID3v1 at the end.
use crate::{text, Bytes, Chapter, Cur, Field, Refused, Res, Tags, MAX_CHAPTERS, MAX_WHOLE};

/// Where a tag is. Its frames are from `at + 10` to `end`.
#[derive(Debug, Clone, Copy)]
pub struct Tag {
    pub at: u64,
    pub version: u8,
    pub flags: u8,
    pub end: u64,
}

impl Tag {
    /// The first byte after the tag. A footer isn't part of the size.
    pub fn next(&self) -> u64 {
        self.end
            + if self.version == 4 && self.flags & 0x10 != 0 {
                10
            } else {
                0
            }
    }
}

/// Four bytes of seven bits.
pub fn syncsafe(b: [u8; 4]) -> Option<u64> {
    let sum = |n: u64, &b: &u8| (b < 0x80).then_some(n << 7 | u64::from(b));
    b.iter().try_fold(0, sum)
}

pub fn at(cur: &mut Cur, at: u64) -> Res<Option<Tag>> {
    let Ok(&[b'I', b'D', b'3', version, minor, flags, a, b, c, d]) =
        <&[u8; 10]>::try_from(cur.some(at, 10)?)
    else {
        return Ok(None);
    };
    let size = syncsafe([a, b, c, d]);
    let (Some(size), true) = (size, version != 0xFF && minor != 0xFF) else {
        return Ok(None);
    };
    Ok(Some(Tag {
        at,
        version,
        flags,
        end: at + 10 + size,
    }))
}

/// The tags at the start, one after the other, and where the rest of the file begins.
pub fn leading(cur: &mut Cur) -> Res<(Vec<Tag>, u64)> {
    let (mut tags, mut pos) = (Vec::new(), 0);
    while let Some(tag) = at(cur, pos)? {
        pos = tag.next();
        if pos > cur.len {
            return Err(Refused::Malformed(
                "the ID3 tag runs past the end of the file",
            ));
        }
        tags.push(tag);
        if tags.len() == 16 {
            break;
        }
    }
    Ok((tags, pos))
}

/// Take out the zeros that were put in after each 0xFF.
fn deunsync(bytes: Vec<u8>) -> Vec<u8> {
    let mut last = 0;
    let keep = |b: &u8| {
        let stuffed = last == 0xFF && *b == 0;
        last = if stuffed { 0 } else { *b };
        !stuffed
    };
    bytes.into_iter().filter(keep).collect()
}

pub fn read(cur: &mut Cur, tag: &Tag, out: &mut Tags) -> Res<()> {
    let (name, compressed) = match tag.version {
        2 => ("ID3v2.2", tag.flags & 0x40 != 0),
        3 => ("ID3v2.3", false),
        4 => ("ID3v2.4", false),
        _ => return Err(Refused::NotHandled("a version of ID3 that doesn't exist")),
    };
    if compressed {
        return Err(Refused::NotHandled("a compressed ID3v2.2 tag"));
    }
    out.found.push(name);
    let (from, end) = (tag.at + 10, tag.end.min(cur.len));
    let unsync = tag.flags & 0x80 != 0;
    if unsync && tag.version < 4 {
        // The sizes inside count the bytes before the zeros were put in.
        if end - from > MAX_WHOLE {
            return Err(Refused::TooLarge("the ID3 tag"));
        }
        let body = deunsync(cur.bytes(from, end - from)?);
        let mut body = body.as_slice();
        let mut mem = Cur::new(&mut body);
        mem.memory = true;
        let len = mem.len;
        return frames(&mut mem, tag, 0, len, out, false);
    }
    frames(cur, tag, from, end, out, false)
}

struct Frame {
    id: [u8; 4],
    at: u64,
    len: u64,
    unsync: bool,
}

fn frames(cur: &mut Cur, tag: &Tag, from: u64, end: u64, out: &mut Tags, inner: bool) -> Res<()> {
    let mut at = from;
    if tag.version > 2 && tag.flags & 0x40 != 0 && !inner {
        let size = cur.get(at)?;
        at += match tag.version {
            4 => syncsafe(size).unwrap_or(0),
            _ => 4 + u64::from(u32::from_be_bytes(size)),
        };
    }
    while let Some((frame, next)) = frame(cur, tag, at, end)? {
        cur.step()?;
        // One damaged frame doesn't spoil the others.
        match one(cur, tag, &frame, out, inner) {
            Err(Refused::Source(e)) => return Err(Refused::Source(e)),
            Err(why) => out.stop(Err(why)),
            Ok(()) => {}
        }
        at = next;
    }
    Ok(())
}

/// The next frame and what follows it, or nothing at the padding or the end.
fn frame(cur: &mut Cur, tag: &Tag, at: u64, end: u64) -> Res<Option<(Frame, u64)>> {
    let short = tag.version == 2;
    let head = if short { 6 } else { 10 };
    if at + head > end {
        return Ok(None);
    }
    let h: [u8; 10] = if short {
        let [a, b, c, x, y, z] = cur.get(at)?;
        [a, b, c, b' ', 0, x, y, z, 0, 0]
    } else {
        cur.get(at)?
    };
    let id = [h[0], h[1], h[2], h[3]];
    if !named(&id) {
        return Ok(None);
    }
    let raw = [h[4], h[5], h[6], h[7]];
    let mut len = u64::from(u32::from_be_bytes(raw));
    if tag.version == 4 {
        // Some programs wrote plain numbers here. The frame after this one tells.
        let safe = syncsafe(raw);
        let plain = len;
        len = safe.unwrap_or(plain);
        if safe.is_some_and(|s| s != plain)
            && !follows(cur, at + 10 + len, end)?
            && follows(cur, at + 10 + plain, end)?
        {
            len = plain;
        }
    }
    let mut body = at + head;
    let next = body + len;
    if next > end {
        return Err(Refused::Malformed("an ID3 frame runs past its tag"));
    }
    let flags = h[9];
    let (packed, extra, unsync) = match tag.version {
        3 => (flags & 0xC0 != 0, u64::from(flags & 0x20 != 0), false),
        4 => {
            let extra = u64::from(flags & 0x40 != 0) + 4 * u64::from(flags & 1);
            (
                flags & 0x0C != 0,
                extra,
                flags & 2 != 0 || tag.flags & 0x80 != 0,
            )
        }
        _ => (false, 0, false),
    };
    body = (body + extra).min(next);
    // Compressed and encrypted frames are left out.
    let id = if packed { *b"----" } else { id };
    let frame = Frame {
        id,
        at: body,
        len: next - body,
        unsync,
    };
    Ok(Some((frame, next)))
}

fn named(id: &[u8; 4]) -> bool {
    let ok = |b: &u8| b.is_ascii_uppercase() || b.is_ascii_digit();
    id[..3].iter().all(ok) && (ok(&id[3]) || id[3] == b' ')
}

fn follows(cur: &mut Cur, at: u64, end: u64) -> Res<bool> {
    if at >= end {
        return Ok(at == end);
    }
    let Ok(id) = <[u8; 4]>::try_from(cur.some(at, 4)?) else {
        return Ok(false);
    };
    Ok(named(&id) || id == [0; 4])
}

fn one(cur: &mut Cur, tag: &Tag, f: &Frame, out: &mut Tags, inner: bool) -> Res<()> {
    let field = match &f.id {
        b"TIT2" | b"TT2 " => Field::Title,
        b"TPE1" | b"TP1 " => Field::Artist,
        b"TPE2" | b"TP2 " => Field::AlbumArtist,
        b"TALB" | b"TAL " => Field::Album,
        b"TRCK" | b"TRK " => Field::Track,
        b"TPOS" | b"TPA " => Field::Disc,
        b"TDRC" | b"TYER" | b"TYE " => Field::Date,
        b"TCON" | b"TCO " => Field::Genre,
        b"TCOM" | b"TCM " => Field::Composer,
        b"COMM" | b"COM " => return note(cur, f, Field::Comment, out),
        b"USLT" | b"ULT " => return note(cur, f, Field::Lyrics, out),
        b"TXXX" | b"TXX " => return named_text(cur, f, out),
        b"APIC" | b"PIC " => return picture(cur, f, out),
        b"CHAP" if !inner => return chapter(cur, tag, f, out),
        _ => return Ok(()),
    };
    let body = body(cur, f)?;
    let Some((&encoding, text)) = body.split_first() else {
        return Ok(());
    };
    for value in text::id3_values(encoding, text) {
        match field {
            Field::Genre => genres(&value).iter().for_each(|g| out.add(field, g)),
            // 2026-12-24T10:30
            Field::Date => out.add(field, &value.replacen('T', " ", 1)),
            _ => out.add(field, &value),
        }
    }
    Ok(())
}

/// A frame of text, cut if it's endless.
fn body(cur: &mut Cur, f: &Frame) -> Res<Vec<u8>> {
    let body = cur.text(f.at, f.len)?;
    Ok(if f.unsync { deunsync(body) } else { body })
}

/// Encoding, language, a short description, the text.
fn note(cur: &mut Cur, f: &Frame, field: Field, out: &mut Tags) -> Res<()> {
    let body = body(cur, f)?;
    let (Some(&encoding), Some(rest)) = (body.first(), body.get(4..)) else {
        return Ok(());
    };
    let Some((to, next)) = text::end(encoding, rest) else {
        return Ok(());
    };
    // Programs keep their own numbers in comments that have a name.
    let own = text::id3(encoding, &rest[..to]);
    if field == Field::Lyrics || !own.starts_with("iTun") {
        out.add(field, &text::id3(encoding, &rest[next..]));
    }
    Ok(())
}

fn named_text(cur: &mut Cur, f: &Frame, out: &mut Tags) -> Res<()> {
    let body = body(cur, f)?;
    let Some((&encoding, rest)) = body.split_first() else {
        return Ok(());
    };
    if let Some((to, next)) = text::end(encoding, rest) {
        if let Some(field) = gain(&text::id3(encoding, &rest[..to])) {
            out.add(field, &text::id3(encoding, &rest[next..]));
        }
    }
    Ok(())
}

pub fn gain(name: &str) -> Option<Field> {
    let is = |s: &str| name.eq_ignore_ascii_case(s);
    if is("replaygain_track_gain") {
        return Some(Field::TrackGain);
    }
    is("replaygain_album_gain").then_some(Field::AlbumGain)
}

/// Encoding, type (three letters in 2.2), kind, a description, the picture.
fn picture(cur: &mut Cur, f: &Frame, out: &mut Tags) -> Res<()> {
    if let Some((kind, bytes)) = picture_in(cur, f)? {
        out.picture(kind, bytes);
    }
    Ok(())
}

fn picture_in(cur: &mut Cur, f: &Frame) -> Res<Option<(u8, Bytes)>> {
    let whole = if f.unsync {
        if f.len > MAX_WHOLE {
            return Err(Refused::TooLarge("a picture"));
        }
        Some(deunsync(cur.bytes(f.at, f.len)?))
    } else {
        None
    };
    let head = match &whole {
        Some(all) => all.get(..all.len().min(4096)).unwrap_or_default().to_vec(),
        None => cur.some(f.at, f.len.min(4096) as usize)?.to_vec(),
    };
    let Some(start) = picture_start(&f.id, &head) else {
        return Ok(None);
    };
    let kind = start.0;
    let from = start.1 as u64;
    let bytes = match whole {
        Some(mut all) => Bytes::Owned(all.split_off(start.1)),
        None => cur.stretch(f.at + from, f.len - from)?,
    };
    Ok(Some((kind, bytes)))
}

fn picture_start(id: &[u8; 4], head: &[u8]) -> Option<(u8, usize)> {
    let encoding = *head.first()?;
    let kind = match id {
        b"PIC " => 4,
        _ => 1 + text::end(0, &head[1..])?.1,
    };
    let text = head.get(kind + 1..)?;
    let (_, next) = text::end(encoding, text)?;
    Some((head[kind], kind + 1 + next))
}

/// A name, four numbers, then frames of its own: a title, perhaps a picture.
fn chapter(cur: &mut Cur, tag: &Tag, f: &Frame, out: &mut Tags) -> Res<()> {
    if out.chapters.len() >= MAX_CHAPTERS {
        return Err(Refused::TooLarge("more chapters than anyone needs"));
    }
    if f.unsync {
        if f.len > MAX_WHOLE {
            return Err(Refused::TooLarge("a chapter"));
        }
        let body = deunsync(cur.bytes(f.at, f.len)?);
        let mut body = body.as_slice();
        let mut mem = Cur::new(&mut body);
        mem.memory = true;
        let len = mem.len;
        let plain = Tag { flags: 0, ..*tag };
        return chapter(
            &mut mem,
            &plain,
            &Frame {
                at: 0,
                len,
                unsync: false,
                ..*f
            },
            out,
        );
    }
    let head = cur.some(f.at, f.len.min(1024) as usize)?;
    let Some((_, next)) = text::end(0, head) else {
        return Ok(());
    };
    let Some(times) = head.get(next..next + 8) else {
        return Ok(());
    };
    let ms = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    let (start, end) = (ms(&times[..4]), ms(&times[4..]));
    let from = f.at + next as u64 + 16;
    let mut own = Tags::default();
    if from < f.at + f.len {
        frames(cur, tag, from, f.at + f.len, &mut own, true)?;
    }
    out.chapters.push(Chapter {
        start_ms: start.into(),
        end_ms: (end > start && end != u32::MAX).then_some(end.into()),
        title: own.joined(Field::Title),
        picture: own.cover().cloned(),
    });
    Ok(())
}

/// The last 128 bytes, if they are a tag.
pub fn v1(cur: &mut Cur, out: &mut Tags) -> Res<bool> {
    let Some(at) = cur.len.checked_sub(128) else {
        return Ok(false);
    };
    let t: [u8; 128] = cur.get(at)?;
    if !t.starts_with(b"TAG") {
        return Ok(false);
    }
    let text = |from: usize, to: usize| {
        let t = &t[from..to];
        let end = t.iter().position(|&b| b == 0).unwrap_or(t.len());
        text::latin1(&t[..end])
    };
    out.found.push("ID3v1");
    out.add(Field::Title, &text(3, 33));
    out.add(Field::Artist, &text(33, 63));
    out.add(Field::Album, &text(63, 93));
    out.add(Field::Date, &text(93, 97));
    out.add(Field::Comment, &text(97, 127));
    if t[125] == 0 && t[126] != 0 {
        out.add(Field::Track, &t[126].to_string());
    }
    if let Some(genre) = GENRES.get(usize::from(t[127])) {
        out.add(Field::Genre, genre);
    }
    Ok(true)
}

/// "(52)Electronic", "52", "(4)(8)" or just a name.
pub fn genres(value: &str) -> Vec<String> {
    let name = |n: &str| match n {
        "RX" => Some("Remix".to_string()),
        "CR" => Some("Cover".to_string()),
        _ => Some(GENRES.get(n.parse::<usize>().ok()?)?.to_string()),
    };
    if let Some(one) = name(value) {
        return vec![one];
    }
    let (mut out, mut rest) = (Vec::new(), value);
    while let Some((n, after)) = rest.strip_prefix('(').and_then(|r| r.split_once(')')) {
        let Some(one) = name(n) else { break };
        out.push(one);
        rest = after;
    }
    let rest = rest
        .strip_prefix('(')
        .filter(|r| r.starts_with('('))
        .unwrap_or(rest);
    if !rest.is_empty() && !out.iter().any(|g| g == rest) {
        out.push(rest.into());
    }
    out
}

/// ID3v1's list with Winamp's additions.
#[rustfmt::skip]
pub const GENRES: [&str; 192] = [
    "Blues", "Classic Rock", "Country", "Dance", "Disco", "Funk", "Grunge", "Hip-Hop", "Jazz", "Metal",
    "New Age", "Oldies", "Other", "Pop", "R&B", "Rap", "Reggae", "Rock", "Techno", "Industrial",
    "Alternative", "Ska", "Death Metal", "Pranks", "Soundtrack", "Euro-Techno", "Ambient", "Trip-Hop", "Vocal", "Jazz+Funk",
    "Fusion", "Trance", "Classical", "Instrumental", "Acid", "House", "Game", "Sound Clip", "Gospel", "Noise",
    "Alt. Rock", "Bass", "Soul", "Punk", "Space", "Meditative", "Instrumental Pop", "Instrumental Rock", "Ethnic", "Gothic",
    "Darkwave", "Techno-Industrial", "Electronic", "Pop-Folk", "Eurodance", "Dream", "Southern Rock", "Comedy", "Cult", "Gangsta Rap",
    "Top 40", "Christian Rap", "Pop/Funk", "Jungle", "Native American", "Cabaret", "New Wave", "Psychedelic", "Rave", "Showtunes",
    "Trailer", "Lo-Fi", "Tribal", "Acid Punk", "Acid Jazz", "Polka", "Retro", "Musical", "Rock & Roll", "Hard Rock",
    "Folk", "Folk-Rock", "National Folk", "Swing", "Fast-Fusion", "Bebop", "Latin", "Revival", "Celtic", "Bluegrass",
    "Avantgarde", "Gothic Rock", "Progressive Rock", "Psychedelic Rock", "Symphonic Rock", "Slow Rock", "Big Band", "Chorus", "Easy Listening", "Acoustic",
    "Humour", "Speech", "Chanson", "Opera", "Chamber Music", "Sonata", "Symphony", "Booty Bass", "Primus", "Porn Groove",
    "Satire", "Slow Jam", "Club", "Tango", "Samba", "Folklore", "Ballad", "Power Ballad", "Rhythmic Soul", "Freestyle",
    "Duet", "Punk Rock", "Drum Solo", "A Cappella", "Euro-House", "Dance Hall", "Goa", "Drum & Bass", "Club-House", "Hardcore",
    "Terror", "Indie", "BritPop", "Afro-Punk", "Polsk Punk", "Beat", "Christian Gangsta Rap", "Heavy Metal", "Black Metal", "Crossover",
    "Contemporary Christian", "Christian Rock", "Merengue", "Salsa", "Thrash Metal", "Anime", "JPop", "Synthpop", "Abstract", "Art Rock",
    "Baroque", "Bhangra", "Big Beat", "Breakbeat", "Chillout", "Downtempo", "Dub", "EBM", "Eclectic", "Electro",
    "Electroclash", "Emo", "Experimental", "Garage", "Global", "IDM", "Illbient", "Industro-Goth", "Jam Band", "Krautrock",
    "Leftfield", "Lounge", "Math Rock", "New Romantic", "Nu-Breakz", "Post-Punk", "Post-Rock", "Psytrance", "Shoegaze", "Space Rock",
    "Trop Rock", "World Music", "Neoclassical", "Audiobook", "Audio Theatre", "Neue Deutsche Welle", "Podcast", "Indie Rock", "G-Funk", "Dubstep",
    "Garage Rock", "Psybient",
];
