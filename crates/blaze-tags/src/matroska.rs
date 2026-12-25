//! Matroska: the walk that `view` needs, the tags and the attached cover. The chapters are FFmpeg's.
use std::collections::BTreeSet;

use crate::{id3, text, Cur, Field, Refused, Res, Tags};

pub struct Element {
    pub at: u64,
    pub id: u32,
    pub body: u64,
    /// Nothing if the file doesn't say, as in a live recording.
    pub end: Option<u64>,
}

fn element(cur: &mut Cur, at: u64) -> Res<Element> {
    cur.step()?;
    let bad = || Refused::Malformed("a Matroska element makes no sense");
    let head = cur.some(at, 12)?.to_vec();
    let width = head.first().map_or(9, |b| b.leading_zeros() as usize + 1);
    let id = head.get(..width).filter(|_| width <= 4).ok_or_else(bad)?;
    let id = id.iter().fold(0, |n, &b| n << 8 | u32::from(b));
    let (size, wide) = number(&head[width..]).ok_or_else(bad)?;
    let body = at + (width + wide) as u64;
    let unknown = size == (1 << (7 * wide)) - 1;
    Ok(Element {
        at,
        id,
        body,
        end: (!unknown).then(|| body.saturating_add(size)),
    })
}

/// A number whose first byte says how long it is.
fn number(b: &[u8]) -> Option<(u64, usize)> {
    let first = *b.first()?;
    let wide = first.leading_zeros() as usize + 1;
    let rest = b.get(1..wide).filter(|_| wide <= 8)?;
    let first = u64::from(first) & ((1 << (8 - wide)) - 1);
    Some((rest.iter().fold(first, |n, &b| n << 8 | u64::from(b)), wide))
}

const SEGMENT: u32 = 0x1853_8067;
const CLUSTER: u32 = 0x1F43_B675;
const SEEK_HEAD: u32 = 0x114D_9B74;
const INFO: u32 = 0x1549_A966;
pub const ATTACHMENTS: u32 = 0x1941_A469;
pub const TAGS: u32 = 0x1254_C367;
pub const CHAPTERS: u32 = 0x1043_A770;
/// An index or tags larger than this are no index and no tags.
pub const LARGE: u64 = 1024 * 1024;

type Visit<'a> = &'a mut dyn FnMut(&mut Cur, &Element, u64) -> Res<()>;

/// The parts before the audio, and the ones the index at the start leads to, with where they end. A
/// file whose index leaves out attachments that come after the audio isn't caught: finding those would
/// mean a read for every few seconds of it.
pub fn parts(cur: &mut Cur, start: u64, visit: Visit) -> Res<()> {
    let head = element(cur, start)?;
    let segment = element(cur, head.end.ok_or(crate::CUT_OFF)?)?;
    if segment.id != SEGMENT {
        return Err(Refused::Malformed("a Matroska file without a segment"));
    }
    let mut at = segment.body;
    let mut later = Vec::new();
    while at < cur.len {
        let e = element(cur, at)?;
        let Some(end) = e.end.filter(|_| e.id != CLUSTER) else {
            break;
        };
        part(cur, &e, end, segment.body, &mut later, visit)?;
        at = end;
    }
    let audio = at;
    let mut visited = BTreeSet::new();
    while let Some(at) = later.pop() {
        // Everything before the audio has been looked at, and an index can lead to itself.
        if at < audio || at >= cur.len || visited.len() > 64 || !visited.insert(at) {
            continue;
        }
        let e = match element(cur, at) {
            Err(Refused::Malformed(_)) => continue, // FFmpeg finds nothing there either
            other => other?,
        };
        if let Some(end) = e.end.filter(|_| e.id != CLUSTER) {
            part(cur, &e, end, segment.body, &mut later, visit)?;
        }
    }
    Ok(())
}

fn part(
    cur: &mut Cur,
    e: &Element,
    end: u64,
    zero: u64,
    later: &mut Vec<u64>,
    visit: Visit,
) -> Res<()> {
    if end > cur.len {
        return Err(Refused::Malformed(
            "a Matroska part runs past the end of the file",
        ));
    }
    if e.id != SEEK_HEAD || end - e.body > LARGE {
        return visit(cur, e, end);
    }
    children(cur, e.body, end, &mut |cur, seek, end| {
        if seek.id != 0x4DBB {
            return Ok(());
        }
        children(cur, seek.body, end, &mut |cur, n, end| {
            if n.id == 0x53AC && end - n.body <= 8 {
                later.push(zero.saturating_add(unsigned(cur, n, end)?));
            }
            Ok(())
        })
    })
}

/// What's inside something from `at` to `end`.
fn children(cur: &mut Cur, mut at: u64, end: u64, visit: Visit) -> Res<()> {
    while at < end {
        let e = element(cur, at)?;
        let next = e.end.filter(|&n| n <= end).ok_or(crate::CUT_OFF)?;
        visit(cur, &e, next)?;
        at = next;
    }
    Ok(())
}

fn unsigned(cur: &mut Cur, e: &Element, end: u64) -> Res<u64> {
    let b = cur.bytes(e.body, (end - e.body).min(8))?;
    Ok(b.iter().fold(0, |n, &b| n << 8 | u64::from(b)))
}

fn string(cur: &mut Cur, e: &Element, end: u64) -> Res<String> {
    Ok(text::cut(text::utf8(&cur.text(e.body, end - e.body)?)))
}

pub fn read(cur: &mut Cur, start: u64, out: &mut Tags) -> Res<()> {
    out.found.push("Matroska");
    // What's said about the song, and about the album it's on.
    let (mut song, mut album) = (Tags::default(), Tags::default());
    let mut title = None;
    let result = parts(cur, start, &mut |cur, e, end| match e.id {
        INFO => children(cur, e.body, end, &mut |cur, e, end| {
            if e.id == 0x7BA9 {
                title = Some(string(cur, e, end)?);
            }
            Ok(())
        }),
        TAGS if end - e.body <= LARGE => children(cur, e.body, end, &mut |cur, e, end| {
            if e.id == 0x7373 {
                tag(cur, e, end, &mut song, &mut album)?;
            }
            Ok(())
        }),
        ATTACHMENTS => children(cur, e.body, end, &mut |cur, e, end| {
            if e.id == 0x61A7 {
                attachment(cur, e, end, &mut song)?;
            }
            Ok(())
        }),
        _ => Ok(()),
    });
    if song.get(Field::Title).next().is_none() {
        song.add(Field::Title, title.as_deref().unwrap_or_default());
    }
    song.fill(album);
    out.fill(song);
    result
}

/// Names and values, about a song (30) or its album (50). Not every writer says which.
fn tag(cur: &mut Cur, e: &Element, end: u64, song: &mut Tags, album: &mut Tags) -> Res<()> {
    let mut level = None;
    let mut values: Vec<(String, String)> = Vec::new();
    children(cur, e.body, end, &mut |cur, e, end| match e.id {
        0x63C0 => children(cur, e.body, end, &mut |cur, e, end| {
            if e.id == 0x68CA {
                level = Some(unsigned(cur, e, end)?);
            }
            Ok(())
        }),
        0x67C8 => {
            let (mut name, mut value) = (String::new(), String::new());
            children(cur, e.body, end, &mut |cur, e, end| {
                match e.id {
                    0x45A3 => name = string(cur, e, end)?.to_ascii_uppercase(),
                    0x4487 => value = string(cur, e, end)?,
                    _ => {}
                }
                Ok(())
            })?;
            if values.len() < 256 {
                values.push((name, value));
            }
            Ok(())
        }
        _ => Ok(()),
    })?;
    let about_album = level.is_some_and(|l| l >= 50);
    let to = if about_album { album } else { song };
    let mut total = None;
    for (name, value) in values {
        let field = match name.as_str() {
            "TITLE" if about_album => Field::Album,
            "TITLE" => Field::Title,
            "ARTIST" if about_album => {
                to.add(Field::AlbumArtist, &value);
                Field::Artist
            }
            "ARTIST" => Field::Artist,
            "ALBUM_ARTIST" | "ALBUMARTIST" => Field::AlbumArtist,
            "ALBUM" => Field::Album,
            "PART_NUMBER" if about_album => Field::Disc,
            "PART_NUMBER" | "TRACK" | "TRACKNUMBER" => Field::Track,
            "TOTAL_PARTS" => {
                total = Some(value);
                continue;
            }
            "DISC" | "DISCNUMBER" => Field::Disc,
            "DATE_RELEASED" | "DATE" => Field::Date,
            "GENRE" => Field::Genre,
            "COMPOSER" => Field::Composer,
            "COMMENT" | "DESCRIPTION" => Field::Comment,
            "LYRICS" => Field::Lyrics,
            _ => match id3::gain(&name) {
                Some(gain) => gain,
                None => continue,
            },
        };
        to.add(field, &value);
    }
    if !about_album {
        to.total(Field::Track, total);
    }
    Ok(())
}

/// A file. The ones called "cover.jpg" and "cover.png" are the front.
fn attachment(cur: &mut Cur, e: &Element, end: u64, out: &mut Tags) -> Res<()> {
    let (mut name, mut mime, mut data) = (String::new(), String::new(), None);
    children(cur, e.body, end, &mut |cur, e, end| {
        match e.id {
            0x466E => name = string(cur, e, end)?.to_ascii_lowercase(),
            0x4660 => mime = string(cur, e, end)?.to_ascii_lowercase(),
            0x465C => data = Some((e.body, end - e.body)),
            _ => {}
        }
        Ok(())
    })?;
    if let Some((at, len)) = data.filter(|_| mime.starts_with("image/")) {
        let front = name.starts_with("cover.");
        let bytes = cur.stretch(at, len)?;
        out.picture(if front { 3 } else { 0 }, bytes);
    }
    Ok(())
}
