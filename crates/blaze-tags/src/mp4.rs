//! MP4's boxes: the tags iTunes writes, and the walk that `view` needs.
use crate::{id3, text, Cur, Field, Refused, Res, Tags};

#[derive(Debug, Clone, Copy)]
pub struct Atom {
    pub at: u64,
    pub kind: [u8; 4],
    pub body: u64,
    pub end: u64,
    /// It says it's larger than what it's in.
    pub over: bool,
}

/// The box at `at`, inside something that ends at `end`. Nothing at the end or at a terminator.
pub fn atom(cur: &mut Cur, at: u64, end: u64) -> Res<Option<Atom>> {
    if at + 8 > end {
        return Ok(None);
    }
    cur.step()?;
    let [a, b, c, d, kind @ ..]: [u8; 8] = cur.get(at)?;
    let (mut body, mut size) = (at + 8, u64::from(u32::from_be_bytes([a, b, c, d])));
    match size {
        0 if kind == [0; 4] => return Ok(None),
        0 => size = end - at,
        1 => {
            size = u64::from_be_bytes(cur.get(body)?);
            body += 8;
            if body > end {
                return Err(Refused::Malformed("an MP4 box ends inside its own header"));
            }
        }
        _ => {}
    }
    if size < body - at {
        return Err(Refused::Malformed(
            "an MP4 box is smaller than its own header",
        ));
    }
    let claimed = at.saturating_add(size);
    Ok(Some(Atom {
        at,
        kind,
        body,
        end: claimed.min(end),
        over: claimed > end,
    }))
}

/// The `moov` box: what the file holds.
pub fn moov(cur: &mut Cur, start: u64) -> Res<Atom> {
    let mut at = start;
    while let Some(b) = atom(cur, at, cur.len)? {
        if &b.kind == b"moov" {
            if b.over {
                return Err(Refused::Malformed("the MP4 index is cut off"));
            }
            return Ok(b);
        }
        at = b.end;
    }
    Err(Refused::Malformed("an MP4 without its index"))
}

fn child(cur: &mut Cur, of: &Atom, skip: u64, kind: &[u8; 4]) -> Res<Option<Atom>> {
    let mut at = of.body + skip;
    while let Some(b) = atom(cur, at, of.end)? {
        if &b.kind == kind {
            return Ok(Some(b));
        }
        at = b.end;
    }
    Ok(None)
}

/// `meta` has four bytes before its boxes in MP4, and none in QuickTime.
pub fn meta_skip(cur: &mut Cur, meta: &Atom) -> Res<u64> {
    let quicktime = cur.some(meta.body + 4, 4)? == b"hdlr";
    Ok(if quicktime { 0 } else { 4 })
}

pub fn read(cur: &mut Cur, start: u64, out: &mut Tags) -> Res<()> {
    let moov = moov(cur, start)?;
    let Some(udta) = child(cur, &moov, 0, b"udta")? else {
        return Ok(());
    };
    let Some(meta) = child(cur, &udta, 0, b"meta")? else {
        return Ok(());
    };
    let skip = meta_skip(cur, &meta)?;
    let Some(ilst) = child(cur, &meta, skip, b"ilst")? else {
        return Ok(());
    };
    out.found.push("iTunes");
    let mut at = ilst.body;
    while let Some(item) = atom(cur, at, ilst.end)? {
        entry(cur, &item, out)?;
        at = item.end;
    }
    Ok(())
}

fn entry(cur: &mut Cur, item: &Atom, out: &mut Tags) -> Res<()> {
    let field = match &item.kind {
        b"\xA9nam" => Field::Title,
        b"\xA9ART" => Field::Artist,
        b"aART" => Field::AlbumArtist,
        b"\xA9alb" => Field::Album,
        b"trkn" => Field::Track,
        b"disk" => Field::Disc,
        b"\xA9day" => Field::Date,
        b"\xA9gen" | b"gnre" => Field::Genre,
        b"\xA9wrt" => Field::Composer,
        b"\xA9cmt" => Field::Comment,
        b"\xA9lyr" => Field::Lyrics,
        b"covr" => Field::Title, // not used: each value is a picture
        b"----" => {
            let Some(name) = child(cur, item, 0, b"name")? else {
                return Ok(());
            };
            let name = cur.text(name.body, name.end - name.body)?;
            match id3::gain(&text::utf8(name.get(4..).unwrap_or_default())) {
                Some(field) => field,
                None => return Ok(()),
            }
        }
        _ => return Ok(()),
    };
    let mut at = item.body;
    while let Some(data) = atom(cur, at, item.end)? {
        at = data.end;
        // What kind of value it is, a language, the value.
        let from = data.body + 8;
        if &data.kind != b"data" || from > data.end {
            continue;
        }
        if &item.kind == b"covr" {
            let bytes = cur.stretch(from, data.end - from)?;
            out.picture(3, bytes);
            continue;
        }
        let utf16 = cur.u32(data.body)? == 2;
        let value = cur.text(from, data.end - from)?;
        match (&item.kind, value.as_slice()) {
            (b"trkn" | b"disk", &[_, _, a, b, c, d, ..]) => {
                let (n, of) = (u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]));
                if n > 0 {
                    out.add(field, &n.to_string());
                    out.total(field, Some(of.to_string()));
                }
            }
            (b"gnre", &[a, b, ..]) => {
                let n = usize::from(u16::from_be_bytes([a, b]));
                if let Some(genre) = n.checked_sub(1).and_then(|n| id3::GENRES.get(n)) {
                    out.add(field, genre);
                }
            }
            (b"trkn" | b"disk" | b"gnre", _) => {}
            (_, value) if utf16 => out.add(field, &text::cut(text::utf16(value, true))),
            (_, value) => out.add(field, &text::cut(text::utf8(value))),
        }
    }
    Ok(())
}
