//! WAV's and AIFF's chunks. They differ in the byte order and in the names.
use crate::{id3, text, Cur, Field, Res, Tags};

#[derive(Debug, Clone, Copy)]
pub struct Chunk {
    pub at: u64,
    pub kind: [u8; 4],
    pub body: u64,
    pub len: u64,
}

/// Every chunk that's completely in the file. A recording that was cut off ends with a `data` chunk
/// that isn't, and nothing comes after that.
pub fn chunks(
    cur: &mut Cur,
    start: u64,
    big: bool,
    mut each: impl FnMut(&mut Cur, &Chunk) -> Res<()>,
) -> Res<()> {
    let mut at = start + 12;
    let mut data64 = None;
    while at + 8 <= cur.len {
        cur.step()?;
        let kind = cur.get(at)?;
        let len = if big {
            cur.u32(at + 4)?
        } else {
            cur.u32_le(at + 4)?
        };
        let mut len = u64::from(len);
        if &kind == b"ds64" && len >= 16 {
            // RF64 keeps the size of its data here.
            data64 = Some(u64::from_le_bytes(cur.get(at + 16)?));
        }
        if let (b"data", 0xFFFF_FFFF, Some(real)) = (&kind, len, data64) {
            len = real;
        }
        let body = at + 8;
        let Some(end) = body.checked_add(len).filter(|&end| end <= cur.len) else {
            break;
        };
        each(
            cur,
            &Chunk {
                at,
                kind,
                body,
                len,
            },
        )?;
        at = end + (len & 1);
    }
    Ok(())
}

pub fn read(cur: &mut Cur, start: u64, big: bool, out: &mut Tags) -> Res<()> {
    let mut id3s = Tags::default();
    chunks(cur, start, big, |cur, c| {
        match &c.kind {
            b"id3 " | b"ID3 " => {
                if let Some(tag) = id3::at(cur, c.body)? {
                    let tag = id3::Tag {
                        end: tag.end.min(c.body + c.len),
                        ..tag
                    };
                    let mut one = Tags::default();
                    let result = id3::read(cur, &tag, &mut one);
                    one.stop(result);
                    id3s.fill(one);
                }
            }
            b"LIST" if !big && cur.some(c.body, 4)? == b"INFO" => info(cur, c, out)?,
            b"NAME" if big => add(cur, Field::Title, c.body, c.len, out)?,
            b"AUTH" if big => add(cur, Field::Artist, c.body, c.len, out)?,
            b"ANNO" if big => add(cur, Field::Comment, c.body, c.len, out)?,
            _ => {}
        }
        Ok(())
    })?;
    // ID3 says more, and in Unicode.
    let plain = std::mem::take(out);
    out.fill(id3s);
    out.fill(plain);
    Ok(())
}

fn add(cur: &mut Cur, field: Field, at: u64, len: u64, out: &mut Tags) -> Res<()> {
    let value = cur.text(at, len)?;
    let value = value.split(|&b| b == 0).next().unwrap_or_default();
    // Nobody ever agreed on an encoding.
    let value = match std::str::from_utf8(value) {
        Ok(s) => s.to_string(),
        Err(_) => text::latin1(value),
    };
    out.add(field, &text::cut(value));
    Ok(())
}

fn info(cur: &mut Cur, list: &Chunk, out: &mut Tags) -> Res<()> {
    out.found.push("RIFF INFO");
    let (mut at, end) = (list.body + 4, list.body + list.len);
    while at + 8 <= end {
        cur.step()?;
        let kind: [u8; 4] = cur.get(at)?;
        let len = u64::from(cur.u32_le(at + 4)?).min(end - at - 8);
        let field = match &kind {
            b"INAM" => Some(Field::Title),
            b"IART" => Some(Field::Artist),
            b"IPRD" => Some(Field::Album),
            b"IPRT" | b"ITRK" => Some(Field::Track),
            b"ICRD" => Some(Field::Date),
            b"IGNR" => Some(Field::Genre),
            b"ICMT" => Some(Field::Comment),
            _ => None,
        };
        if let Some(field) = field {
            add(cur, field, at + 8, len, out)?;
        }
        at += 8 + len + (len & 1);
    }
    Ok(())
}
