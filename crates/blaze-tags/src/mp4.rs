//! MP4's boxes: the tags iTunes writes, and the walk that `view` needs.
use crate::{id3, text, Bytes, Chapter, Cur, Field, Picture, Refused, Res, Tags, MAX_CHAPTERS};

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

pub fn child(cur: &mut Cur, of: &Atom, skip: u64, kind: &[u8; 4]) -> Res<Option<Atom>> {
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
    let result = itunes(cur, &moov, out);
    pictures(cur, &moov, out)?;
    result
}

/// The way down through several boxes.
fn within(cur: &mut Cur, of: &Atom, path: &[&[u8; 4]]) -> Res<Option<Atom>> {
    let mut here = *of;
    for kind in path {
        match child(cur, &here, 0, kind)? {
            Some(b) => here = b,
            None => return Ok(None),
        }
    }
    Ok(Some(here))
}

/// A podcast's pictures: a film track that the sound names as its chapters. The titles are in a text
/// track, which FFmpeg reads.
fn pictures(cur: &mut Cur, moov: &Atom, out: &mut Tags) -> Res<()> {
    let (mut films, mut named) = (vec![], vec![]);
    let mut at = moov.body;
    while let Some(trak) = atom(cur, at, moov.end)? {
        at = trak.end;
        if &trak.kind != b"trak" {
            continue;
        }
        let Some(hdlr) = within(cur, &trak, &[b"mdia", b"hdlr"])? else {
            continue;
        };
        match &cur.get(hdlr.body + 8)? {
            b"soun" => {
                let chap = within(cur, &trak, &[b"tref", b"chap"])?;
                let ids = chap.map_or(0..0, |c| c.body..c.end.min(c.body + 64));
                for id in ids.step_by(4) {
                    named.push(cur.u32(id)?);
                }
            }
            b"vide" => {
                if let Some(tkhd) = child(cur, &trak, 0, b"tkhd")? {
                    let [version] = cur.get(tkhd.body)?;
                    let id = cur.u32(tkhd.body + if version == 1 { 20 } else { 12 })?;
                    films.push((id, trak));
                }
            }
            _ => {}
        }
    }
    match films.iter().find(|(id, _)| named.contains(id)) {
        Some((_, film)) if out.chapters.is_empty() => samples(cur, film, out),
        _ => Ok(()),
    }
}

/// When each picture is shown, and where in the file it is.
fn samples(cur: &mut Cur, trak: &Atom, out: &mut Tags) -> Res<()> {
    let Some(mdhd) = within(cur, trak, &[b"mdia", b"mdhd"])? else {
        return Ok(());
    };
    let [version] = cur.get(mdhd.body)?;
    let scale = u64::from(cur.u32(mdhd.body + if version == 1 { 20 } else { 12 })?).max(1);
    let Some(stbl) = within(cur, trak, &[b"mdia", b"minf", b"stbl"])? else {
        return Ok(());
    };
    let table = |cur: &mut Cur, kind| child(cur, &stbl, 0, kind);
    let (stsd, stts) = (table(cur, b"stsd")?, table(cur, b"stts")?);
    let (stsz, stsc) = (table(cur, b"stsz")?, table(cur, b"stsc")?);
    let (stco, co64) = (table(cur, b"stco")?, table(cur, b"co64")?);
    let (Some(stsd), Some(stts), Some(stsz), Some(stsc)) = (stsd, stts, stsz, stsc) else {
        return Ok(());
    };
    let (Some(chunks), wide) = (co64.or(stco), co64.is_some()) else {
        return Ok(());
    };
    // Apple's encoder writes `mjpg`. A film's pictures need the ones before them.
    let whole = [b"jpeg", b"mjpg", b"png ", b"mp4v"];
    if !whole.contains(&&cur.get(stsd.body + 12)?) {
        return Ok(());
    }

    let count = (cur.u32(stsz.body + 8)? as usize).min(MAX_CHAPTERS);
    let same = cur.u32(stsz.body + 4)?;
    let mut sizes = Vec::with_capacity(count);
    for i in 0..count as u64 {
        let size = if same > 0 {
            same
        } else {
            cur.u32(stsz.body + 12 + 4 * i)?
        };
        sizes.push(u64::from(size));
    }
    let mut places = Vec::with_capacity(count);
    let (runs, all) = (cur.u32(stsc.body + 4)?, cur.u32(chunks.body + 4)?);
    let (mut run, mut chunk, mut each) = (0, 0, 0);
    while places.len() < count && chunk < all {
        cur.step()?;
        // From this chunk on, so many are in each. Chunks count from 1.
        while run < runs && cur.u32(stsc.body + 8 + 12 * u64::from(run))? <= chunk + 1 {
            each = cur.u32(stsc.body + 12 + 12 * u64::from(run))?;
            run += 1;
        }
        let mut at = if wide {
            u64::from_be_bytes(cur.get(chunks.body + 8 + 8 * u64::from(chunk))?)
        } else {
            cur.u32(chunks.body + 8 + 4 * u64::from(chunk))?.into()
        };
        for _ in 0..each {
            let Some(size) = sizes.get(places.len()) else {
                break;
            };
            places.push((at, *size));
            at = at.saturating_add(*size);
        }
        chunk += 1;
    }

    let (mut left, mut lasts, mut entry, mut time) = (0, 0, 0, 0_u64);
    let entries = u64::from(cur.u32(stts.body + 4)?);
    for (at, size) in places {
        while left == 0 {
            if entry == entries {
                return Ok(());
            }
            cur.step()?;
            left = cur.u32(stts.body + 8 + 8 * entry)?;
            lasts = cur.u32(stts.body + 12 + 8 * entry)?.into();
            entry += 1;
        }
        left -= 1;
        let start = time;
        time += lasts;
        // An empty one is a time without a picture.
        if size > 8 && at.checked_add(size).is_some_and(|end| end <= cur.len) {
            let bytes: Bytes = cur.stretch(at, size)?;
            out.chapters.push(Chapter {
                start_ms: start * 1000 / scale,
                end_ms: Some(time * 1000 / scale),
                title: None,
                picture: Some(Picture { kind: 0, bytes }),
            });
        }
    }
    Ok(())
}

fn itunes(cur: &mut Cur, moov: &Atom, out: &mut Tags) -> Res<()> {
    let Some(udta) = child(cur, moov, 0, b"udta")? else {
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
