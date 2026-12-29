//! When, where and with what a film was made (task #369), as phones and cameras write it into MP4 and QuickTime files. A film's date is the
//! only thing that puts it beside the photos of the same day.
use crate::mp4::{self, Atom};
use crate::{leading, text, view, Cur, ReadAt, Res};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shot {
    /// By the clock of that place, such as "2026-06-14T18:40:11+0200".
    pub taken: Option<String>,
    /// In seconds since 1970, in UTC, from the file's index. It's all that many cameras leave, and a converted film has the day of that.
    pub made: Option<i64>,
    /// Latitude and longitude.
    pub place: Option<(f64, f64)>,
    pub make: Option<String>,
    pub model: Option<String>,
}

/// What a film says. Nothing for any other file, and what was found so far for a broken one.
pub fn shot(src: &mut dyn ReadAt) -> Shot {
    let mut cur = Cur::new(src);
    let mut out = Shot::default();
    let _ = read(&mut cur, &mut out);
    out
}

fn read(cur: &mut Cur, out: &mut Shot) -> Res<()> {
    let start = leading(cur, &mut Default::default())?;
    if !matches!(view::format_at(cur, start)?, crate::Format::Mp4) {
        return Ok(());
    }
    let moov = mp4::moov(cur, start)?;
    if let Some(mvhd) = mp4::child(cur, &moov, 0, b"mvhd")? {
        let [version] = cur.get(mvhd.body)?;
        let since_1904 = match version {
            1 => u64::from_be_bytes(cur.get(mvhd.body + 4)?),
            _ => cur.u32(mvhd.body + 4)?.into(),
        };
        // Before there were such films, nobody had set the clock.
        let since_1970 = i64::try_from(since_1904).unwrap_or(0) - 2_082_844_800;
        const IN_1991: i64 = 662_688_000;
        const IN_2200: i64 = 7_258_118_400;
        out.made = (IN_1991..IN_2200)
            .contains(&since_1970)
            .then_some(since_1970);
    }
    if let Some(meta) = mp4::child(cur, &moov, 0, b"meta")? {
        named(cur, &meta, out)?;
    }
    if let Some(udta) = mp4::child(cur, &moov, 0, b"udta")? {
        old_style(cur, &udta, out)?;
    }
    Ok(())
}

/// Apple's way: a list of names, and values that say which name they're for.
fn named(cur: &mut Cur, meta: &Atom, out: &mut Shot) -> Res<()> {
    let skip = mp4::meta_skip(cur, meta)?;
    let (keys, list) = (
        mp4::child(cur, meta, skip, b"keys")?,
        mp4::child(cur, meta, skip, b"ilst")?,
    );
    let (Some(keys), Some(list)) = (keys, list) else {
        return Ok(());
    };
    let mut names = Vec::new();
    let mut at = keys.body + 8;
    while at + 8 <= keys.end && names.len() < 256 {
        cur.step()?;
        let size = u64::from(cur.u32(at)?);
        if size < 8 || at + size > keys.end {
            break;
        }
        let name = cur.text(at + 8, size - 8)?;
        names.push(text::utf8(&name).to_string());
        at += size;
    }
    let mut at = list.body;
    while let Some(item) = mp4::atom(cur, at, list.end)? {
        at = item.end;
        let n = u32::from_be_bytes(item.kind) as usize;
        let Some(name) = n.checked_sub(1).and_then(|n| names.get(n)) else {
            continue;
        };
        let to = match name.as_str() {
            "com.apple.quicktime.creationdate" => &mut out.taken,
            "com.apple.quicktime.make" | "com.android.manufacturer" => &mut out.make,
            "com.apple.quicktime.model" | "com.android.model" => &mut out.model,
            "com.apple.quicktime.location.ISO6709" => {
                let place = value(cur, &item)?;
                out.place = place.as_deref().and_then(degrees).or(out.place);
                continue;
            }
            _ => continue,
        };
        *to = value(cur, &item)?.or(to.take());
    }
    Ok(())
}

fn value(cur: &mut Cur, item: &Atom) -> Res<Option<String>> {
    let Some(data) = mp4::child(cur, item, 0, b"data")? else {
        return Ok(None);
    };
    let from = data.body + 8;
    if from >= data.end {
        return Ok(None);
    }
    let value = cur.text(from, data.end - from)?;
    said(&value)
}

/// QuickTime's own way before that, which Android and many cameras still use: a length, a language and the text.
fn old_style(cur: &mut Cur, udta: &Atom, out: &mut Shot) -> Res<()> {
    let mut at = udta.body;
    while let Some(item) = mp4::atom(cur, at, udta.end)? {
        at = item.end;
        if item.kind[0] != 0xa9 || item.end - item.body < 4 {
            continue;
        }
        let [a, b] = cur.get(item.body)?;
        let len = u64::from(u16::from_be_bytes([a, b])).min(item.end - item.body - 4);
        let value = cur.text(item.body + 4, len)?;
        let Some(value) = said(&value)? else {
            continue;
        };
        match &item.kind {
            b"\xa9xyz" => out.place = out.place.or_else(|| degrees(&value)),
            // Also only a year, for a film that somebody sells.
            b"\xa9day" if value.len() >= 10 => _ = out.taken.get_or_insert(value),
            b"\xa9mak" => _ = out.make.get_or_insert(value),
            b"\xa9mod" => _ = out.model.get_or_insert(value),
            _ => {}
        }
    }
    Ok(())
}

fn said(value: &[u8]) -> Res<Option<String>> {
    let value = text::utf8(value);
    let value = value.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    Ok((!value.is_empty()).then(|| value.into()))
}

/// ISO 6709, such as "+64.1466-021.9426+042.000/".
fn degrees(text: &str) -> Option<(f64, f64)> {
    let mut signs = text.char_indices().filter(|(_, c)| matches!(c, '+' | '-'));
    let (lat, lon) = (signs.next()?.0, signs.next()?.0);
    let end = signs.next().map_or(text.len(), |(at, _)| at);
    let number = |t: &str| t.trim_end_matches('/').parse::<f64>().ok();
    let (lat, lon) = (number(&text[lat..lon])?, number(&text[lon..end])?);
    (lat.abs() <= 90.0 && lon.abs() <= 180.0).then_some((lat, lon))
}
