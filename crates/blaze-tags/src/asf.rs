//! ASF, which Windows Media files are: the walk that `view` needs, and the tags.
use crate::{id3, text, Bytes, Cur, Field, Refused, Res, Tags};

const EXTENSION: [u8; 16] = guid(0x5FBF_03B5, 0xA92E, 0x11CF, 0x8EE3_00C0_0C20_5365);
const PADDING: [u8; 16] = guid(0x1806_D474, 0xCADF, 0x4509, 0xA4BA_9AAB_CB96_AAE8);
const DESCRIPTION: [u8; 16] = guid(0x75B2_2633, 0x668E, 0x11CF, 0xA6D9_00AA_0062_CE6C);
const EXTENDED: [u8; 16] = guid(0xD2D0_A440, 0xE307, 0x11D2, 0x97F0_00A0_C95E_A850);
const METADATA: [u8; 16] = guid(0xC5F8_CBEA, 0x5BAF, 0x4877, 0x8467_AA8C_44FA_4CCA);
const LIBRARY: [u8; 16] = guid(0x4423_1C94, 0x9498, 0x49D1, 0xA141_1D13_4E45_7054);
pub const HEADER: [u8; 16] = guid(0x75B2_2630, 0x668E, 0x11CF, 0xA6D9_00AA_0062_CE6C);

/// What an object says it is, for one that is to be passed over.
pub const NOTHING: [u8; 16] = PADDING;

const fn guid(a: u32, b: u16, c: u16, d: u64) -> [u8; 16] {
    let (a, b, c, d) = (
        a.to_le_bytes(),
        b.to_le_bytes(),
        c.to_le_bytes(),
        d.to_be_bytes(),
    );
    [
        a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d[0], d[1], d[2], d[3], d[4], d[5], d[6],
        d[7],
    ]
}

/// One of the header's objects. `body` to `end` is what's in it.
pub struct Object {
    pub kind: [u8; 16],
    pub at: u64,
    pub body: u64,
    pub end: u64,
}

pub fn objects(
    cur: &mut Cur,
    start: u64,
    visit: &mut dyn FnMut(&mut Cur, &Object) -> Res<()>,
) -> Res<()> {
    let end = start.saturating_add(u64::from_le_bytes(cur.get(start + 16)?));
    if end > cur.len {
        return Err(Refused::Malformed(
            "the ASF header runs past the end of the file",
        ));
    }
    let mut at = start + 30;
    while at + 24 <= end {
        cur.step()?;
        let kind: [u8; 16] = cur.get(at)?;
        let len = u64::from_le_bytes(cur.get(at + 16)?);
        // The objects inside this one are looked at like the ones around it, as FFmpeg does.
        if kind == EXTENSION {
            at += 46;
            continue;
        }
        let next = at.checked_add(len).filter(|&n| len >= 24 && n <= end);
        let Some(next) = next else {
            return Err(Refused::Malformed("an ASF object runs past its header"));
        };
        let object = Object {
            kind,
            at,
            body: at + 24,
            end: next,
        };
        visit(cur, &object)?;
        at = next;
    }
    Ok(())
}

pub fn read(cur: &mut Cur, start: u64, out: &mut Tags) -> Res<()> {
    out.found.push("ASF");
    // The old number counts from 0.
    let mut old = None;
    let result = objects(cur, start, &mut |cur, o| match o.kind {
        DESCRIPTION => description(cur, o, out),
        EXTENDED => attributes(cur, o, false, out, &mut old),
        METADATA | LIBRARY => attributes(cur, o, true, out, &mut old),
        _ => Ok(()),
    });
    if let Some(n) = old.filter(|_| out.get(Field::Track).next().is_none()) {
        out.add(Field::Track, &n.saturating_add(1).to_string());
    }
    result
}

fn u16_le(cur: &mut Cur, at: u64) -> Res<u64> {
    Ok(u16::from_le_bytes(cur.get(at)?).into())
}

fn description(cur: &mut Cur, o: &Object, out: &mut Tags) -> Res<()> {
    let mut at = o.body + 10;
    let kinds = [
        Some(Field::Title),
        Some(Field::Artist),
        None,
        Some(Field::Comment),
        None,
    ];
    for (i, field) in kinds.into_iter().enumerate() {
        let len = u16_le(cur, o.body + 2 * i as u64)?;
        if at + len > o.end {
            return Err(Refused::Malformed("an ASF text runs past its object"));
        }
        if let Some(field) = field {
            let bytes = cur.text(at, len)?;
            out.add(field, &text::cut(text::utf16(&bytes, false)));
        }
        at += len;
    }
    Ok(())
}

/// A name and a value each. In the `library` they have a language and a stream, and longer values.
fn attributes(
    cur: &mut Cur,
    o: &Object,
    library: bool,
    out: &mut Tags,
    old: &mut Option<u64>,
) -> Res<()> {
    let count = u16_le(cur, o.body)?;
    let mut at = o.body + 2;
    for _ in 0..count {
        cur.step()?;
        let (name, name_len, kind, value, len);
        if library {
            name_len = u16_le(cur, at + 4)?;
            kind = u16_le(cur, at + 6)?;
            len = u64::from(cur.u32_le(at + 8)?);
            name = at + 12;
            value = name + name_len;
        } else {
            name_len = u16_le(cur, at)?;
            name = at + 2;
            kind = u16_le(cur, name + name_len)?;
            len = u16_le(cur, name + name_len + 2)?;
            value = name + name_len + 4;
        }
        if value + len > o.end {
            return Err(Refused::Malformed("an ASF attribute runs past its object"));
        }
        let title = text::utf16(cur.some(name, name_len.min(128) as usize)?, false);
        attribute(
            cur,
            title.trim_end_matches('\0'),
            kind,
            value,
            len,
            out,
            old,
        )?;
        at = value + len;
    }
    Ok(())
}

fn attribute(
    cur: &mut Cur,
    name: &str,
    kind: u64,
    at: u64,
    len: u64,
    out: &mut Tags,
    old: &mut Option<u64>,
) -> Res<()> {
    let field = match name {
        "WM/Picture" if kind == 1 => return picture(cur, at, len, out),
        "WM/Track" => None,
        "Title" => Some(Field::Title),
        "Author" => Some(Field::Artist),
        "Description" => Some(Field::Comment),
        "WM/AlbumTitle" => Some(Field::Album),
        "WM/AlbumArtist" => Some(Field::AlbumArtist),
        "WM/TrackNumber" => Some(Field::Track),
        "WM/PartOfSet" => Some(Field::Disc),
        // The second one is FFmpeg's.
        "WM/Year" | "date" => Some(Field::Date),
        "WM/Genre" => Some(Field::Genre),
        "WM/Composer" => Some(Field::Composer),
        "WM/Lyrics" => Some(Field::Lyrics),
        _ => match id3::gain(name) {
            Some(gain) => Some(gain),
            None => return Ok(()),
        },
    };
    let number = matches!(kind, 2..=5) && len <= 8;
    let value = if number {
        let b = cur.bytes(at, len)?;
        let n = b.iter().rev().fold(0u64, |n, &b| n << 8 | u64::from(b));
        if field.is_none() {
            *old = Some(n);
        }
        n.to_string()
    } else if kind == 0 {
        text::cut(text::utf16(&cur.text(at, len)?, false))
    } else {
        return Ok(());
    };
    if let Some(field) = field {
        out.add(field, &value);
    }
    Ok(())
}

/// Its kind, its size, a type and a description, then the picture.
fn picture(cur: &mut Cur, at: u64, len: u64, out: &mut Tags) -> Res<()> {
    let head = cur.some(at, len.min(2048) as usize)?;
    let Some(&kind) = head.first().filter(|_| head.len() > 5) else {
        return Ok(());
    };
    let size = u64::from(u32::from_le_bytes([head[1], head[2], head[3], head[4]]));
    let mut from = 5;
    for _ in 0..2 {
        let Some((_, next)) = text::end(1, &head[from..]) else {
            return Ok(()); // no picture has a description this long
        };
        from += next;
    }
    let size = size.min(len - from as u64);
    let bytes: Bytes = cur.stretch(at + from as u64, size)?;
    out.picture(kind, bytes);
    Ok(())
}
