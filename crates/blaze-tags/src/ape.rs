//! APEv2 at the end of a file, before ID3v1 if there is one.
use crate::{id3, text, Cur, Field, Refused, Res, Tags};

const FOOTER: u64 = 32;

/// Where the tag starts, its items start and its footer is, and how many items it says it has.
pub struct Tag {
    pub start: u64,
    items: u64,
    footer: u64,
    count: u32,
}

pub fn find(cur: &mut Cur) -> Res<Option<Tag>> {
    // Both places it can be, in one read.
    cur.some(
        cur.len.saturating_sub(FOOTER + 128),
        (FOOTER + 128) as usize,
    )?;
    for behind in [0, 128] {
        let Some(footer) = cur.len.checked_sub(FOOTER + behind) else {
            continue;
        };
        if cur.get::<8>(footer)? != *b"APETAGEX" {
            continue;
        }
        let size = u64::from(cur.u32_le(footer + 12)?);
        let count = cur.u32_le(footer + 16)?;
        let header = cur.u32_le(footer + 20)? >> 31 != 0;
        let items = (footer + FOOTER).checked_sub(size);
        let start = items.and_then(|i| i.checked_sub(if header { FOOTER } else { 0 }));
        return match (items, start) {
            (Some(items), Some(start)) if items <= footer => Ok(Some(Tag {
                start,
                items,
                footer,
                count,
            })),
            _ => Err(Refused::Malformed("the APE tag is larger than the file")),
        };
    }
    Ok(None)
}

/// APEv2 and then what only ID3v1 has.
pub fn read(cur: &mut Cur, out: &mut Tags) -> Res<()> {
    if cur.len < 128 {
        return Ok(());
    }
    let ape = find(cur).and_then(|tag| match tag {
        Some(tag) => items(cur, &tag, out),
        None => Ok(()),
    });
    let mut old = Tags::default();
    id3::v1(cur, &mut old)?;
    out.fill(old);
    ape
}

fn items(cur: &mut Cur, tag: &Tag, out: &mut Tags) -> Res<()> {
    out.found.push("APEv2");
    let mut at = tag.items;
    for _ in 0..tag.count {
        cur.step()?;
        if at + 8 > tag.footer {
            break;
        }
        let (len, flags) = (u64::from(cur.u32_le(at)?), cur.u32_le(at + 4)?);
        let key = cur.some(at + 8, 256)?;
        let Some((to, next)) = text::end(0, key) else {
            return Err(Refused::Malformed("an APE item without a name"));
        };
        let key = text::latin1(&key[..to]).to_ascii_lowercase();
        let from = at + 8 + next as u64;
        at = from + len;
        if at > tag.footer {
            return Err(Refused::Malformed("an APE item runs past its tag"));
        }
        if flags >> 1 & 3 == 0 {
            one(cur, &key, from, len, out)?;
        } else if let Some(kind) = key.strip_prefix("cover art (") {
            // The picture's file name comes first.
            let head = cur.some(from, len.min(1024) as usize)?;
            if let Some((_, next)) = text::end(0, head) {
                let kind = match kind {
                    "front)" => 3,
                    "back)" => 4,
                    _ => 0,
                };
                let bytes = cur.stretch(from + next as u64, len - next as u64)?;
                out.picture(kind, bytes);
            }
        }
    }
    Ok(())
}

fn one(cur: &mut Cur, key: &str, at: u64, len: u64, out: &mut Tags) -> Res<()> {
    let field = match key {
        "title" => Field::Title,
        "artist" => Field::Artist,
        "album artist" | "albumartist" => Field::AlbumArtist,
        "album" => Field::Album,
        "track" => Field::Track,
        "disc" => Field::Disc,
        // The second one is FFmpeg's.
        "year" | "date" => Field::Date,
        "genre" => Field::Genre,
        "composer" => Field::Composer,
        "comment" => Field::Comment,
        "lyrics" => Field::Lyrics,
        "cuesheet" => Field::CueSheet,
        _ => match id3::gain(key) {
            Some(field) => field,
            None => return Ok(()),
        },
    };
    let value = cur.text(at, len)?;
    for value in value.split(|&b| b == 0) {
        out.add(field, &text::cut(text::utf8(value)));
    }
    Ok(())
}
