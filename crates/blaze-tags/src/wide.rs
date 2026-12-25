//! The files made of chunks with 64-bit sizes: DSD's two (DSF and DFF) and Apple's CAF.
use crate::view::{View, LARGE, MAX_INDEX};
use crate::{id3, text, Cur, Field, Refused, Res, Tags};

struct Chunk {
    at: u64,
    kind: [u8; 4],
    body: u64,
    end: u64,
}

/// The chunks from `at` to `end`. DFF's begin at even places. The sound may say that it goes on to the
/// end of the file, or claim more than there is.
fn chunks(
    cur: &mut Cur,
    mut at: u64,
    end: u64,
    even: bool,
    each: &mut dyn FnMut(&mut Cur, &Chunk) -> Res<()>,
) -> Res<()> {
    while at + 12 <= end {
        cur.step()?;
        let kind: [u8; 4] = cur.get(at)?;
        let len = u64::from_be_bytes(cur.get(at + 4)?);
        let body = at + 12;
        let sound = matches!(&kind, b"data" | b"DSD " | b"DST ");
        let to = body.checked_add(len).filter(|&to| to <= end);
        let Some(to) = to.or(sound.then_some(end)) else {
            return Err(Refused::Malformed("a chunk runs past the end of the file"));
        };
        let chunk = Chunk {
            at,
            kind,
            body,
            end: to,
        };
        each(cur, &chunk)?;
        at = to + if even { (to - body) & 1 } else { 0 };
    }
    Ok(())
}

// --- DSF: one header, the sound, and an ID3 tag that the header points to

const DSF_TAG: u64 = 20;

fn dsf_tag(cur: &mut Cur, start: u64) -> Res<Option<id3::Tag>> {
    let at = u64::from_le_bytes(cur.get(start + DSF_TAG)?);
    if at < 80 || at >= cur.len {
        return Ok(None);
    }
    id3::at(cur, at)
}

/// The header points to nothing. FFmpeg looks for a tag there, and finds the start of the file.
pub(crate) fn hide_in_dsf(cur: &mut Cur, start: u64, v: &mut View) -> Res<()> {
    let _: [u8; 8] = cur.get(start + DSF_TAG)?;
    v.patch(start + DSF_TAG, vec![0; 8]);
    Ok(())
}

pub fn read_dsf(cur: &mut Cur, start: u64, out: &mut Tags) -> Res<()> {
    match dsf_tag(cur, start)? {
        Some(tag) => id3::read(cur, &tag, out),
        None => Ok(()),
    }
}

// --- DFF: chunks in chunks

fn dff(cur: &mut Cur, start: u64, each: &mut dyn FnMut(&mut Cur, &Chunk) -> Res<()>) -> Res<()> {
    let end = cur.len;
    chunks(cur, start + 16, end, true, &mut |cur, c| {
        each(cur, c)?;
        // The properties say "SND " first.
        let inside = match &c.kind {
            b"PROP" => c.body + 4,
            b"DIIN" => c.body,
            _ => return Ok(()),
        };
        chunks(cur, inside, c.end, true, each)
    })
}

/// A tag, or a text that's too large, gets a name that means nothing.
pub(crate) fn hide_in_dff(cur: &mut Cur, start: u64, v: &mut View) -> Res<()> {
    dff(cur, start, &mut |_, c| {
        let sound = matches!(&c.kind, b"DSD " | b"DST " | b"DSTI");
        if &c.kind == b"ID3 " || c.end - c.body > LARGE && !sound {
            v.patch(c.at, b"JUNK".to_vec());
        }
        Ok(())
    })
}

pub fn read_dff(cur: &mut Cur, start: u64, out: &mut Tags) -> Res<()> {
    let mut own = Tags::default();
    let result = dff(cur, start, &mut |cur, c| {
        let field = match &c.kind {
            b"ID3 " => {
                return match id3::at(cur, c.body)? {
                    Some(tag) => id3::read(cur, &tag, out),
                    None => Ok(()),
                }
            }
            b"DIAR" => Field::Artist,
            b"DITI" => Field::Title,
            _ => return Ok(()),
        };
        if c.end - c.body > 4 {
            let len = u64::from(cur.u32(c.body)?).min(c.end - c.body - 4);
            let bytes = cur.text(c.body + 4, len)?;
            own.add(field, &text::cut(text::utf8(&bytes)));
            own.found = vec!["DSDIFF"];
        }
        Ok(())
    });
    out.fill(own);
    result
}

// --- CAF

fn caf(cur: &mut Cur, start: u64, each: &mut dyn FnMut(&mut Cur, &Chunk) -> Res<()>) -> Res<()> {
    let end = cur.len;
    chunks(cur, start + 8, end, false, each)
}

pub(crate) fn hide_in_caf(cur: &mut Cur, start: u64, v: &mut View) -> Res<()> {
    caf(cur, start, &mut |_, c| {
        let len = c.end - c.body;
        match &c.kind {
            // FFmpeg takes the memory for all of the codec's header at once.
            b"kuki" if len > LARGE => Err(Refused::TooLarge("the CAF codec header")),
            b"pakt" if len > MAX_INDEX => Err(Refused::TooLarge("the CAF index")),
            b"desc" | b"chan" | b"kuki" | b"pakt" | b"data" => Ok(()),
            _ if len > LARGE => {
                v.patch(c.at, b"free".to_vec());
                Ok(())
            }
            _ => Ok(()),
        }
    })
}

/// Names and values, each with a zero at its end.
pub fn read_caf(cur: &mut Cur, start: u64, out: &mut Tags) -> Res<()> {
    caf(cur, start, &mut |cur, c| {
        if &c.kind != b"info" || c.end - c.body < 4 || c.end - c.body > LARGE {
            return Ok(());
        }
        out.found.push("CAF");
        let all = cur.bytes(c.body + 4, c.end - c.body - 4)?;
        let mut texts = all.split(|&b| b == 0).map(text::utf8);
        while let (Some(name), Some(value)) = (texts.next(), texts.next()) {
            let field = match name.to_ascii_lowercase().as_str() {
                "title" => Field::Title,
                "artist" => Field::Artist,
                "album" => Field::Album,
                "track number" | "track" => Field::Track,
                "year" | "date" | "recorded date" => Field::Date,
                "genre" => Field::Genre,
                "composer" => Field::Composer,
                "comments" | "comment" => Field::Comment,
                "lyrics" => Field::Lyrics,
                _ => continue,
            };
            out.add(field, &text::cut(value));
        }
        Ok(())
    })
}
