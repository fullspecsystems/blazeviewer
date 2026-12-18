//! Stream filters (ISO 32000-1 §7.4). Image codecs (DCT, JPX, CCITT, JBIG2) are left encoded: text
//! extraction never needs their pixels.

use miniz_oxide::inflate::{TINFLStatus, decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};

use crate::guard;
use crate::object::{Dictionary, Object};

/// Decoded output larger than this is refused: a stream that inflates past it is a bomb, not a page.
pub const MAX_DECODED: usize = 256 * 1024 * 1024;

/// Filters applied to one stream (Blaze patch).
const MAX_FILTERS: usize = 16;

/// Applies a stream's filters in order. Stops at an image codec and returns what it has.
///
/// Under a meter (Blaze patch), each stage may produce only what the meter has left and is charged
/// for what it does produce, so nothing is decoded first and refused after. A stage cut short by
/// that limit stops the read and returns nothing.
pub fn decode(raw: &[u8], dict: &Dictionary, resolve: &dyn Fn(&Object) -> Object) -> Vec<u8> {
    // No real stream chains more than a few filters: past [`MAX_FILTERS`] the read is refused,
    // rather than the stream half decoded. Only a filter's name is kept, as the filter it names,
    // and its parameters are resolved one at a time, each charged as it is kept (Blaze patch: they
    // were all resolved, copied twice, and charged after).
    let filters: Vec<Filter> = match dict.get(b"Filter").or_else(|| dict.get(b"F")).map(resolve) {
        Some(Object::Name(n)) => vec![Filter::of(n.as_bytes())],
        Some(Object::Array(a)) if a.len() > MAX_FILTERS => {
            guard::charge(u64::MAX, 0);
            return Vec::new();
        }
        Some(Object::Array(a)) => {
            // The resolved list is held while its names are read: charged, and given back.
            let held = Object::Array(Vec::new()).weight() + a.iter().map(Object::weight).sum::<u64>();
            if !guard::charge(held, 1) {
                return Vec::new();
            }
            let names = a.iter().filter_map(|o| resolve(o).as_name().map(Filter::of)).collect();
            guard::refund(held);
            names
        }
        _ => Vec::new(),
    };
    let mut params: Vec<Option<Dictionary>> = Vec::with_capacity(filters.len());
    let mut held = 0;
    match dict.get(b"DecodeParms").or_else(|| dict.get(b"DP")).map(resolve) {
        Some(Object::Dictionary(d)) => {
            held = d.weight();
            if !guard::charge(held, 1) {
                return Vec::new();
            }
            params.push(Some(d));
        }
        Some(Object::Array(a)) => {
            // The resolved list is held while its entries are: charged, and given back after.
            let list = a.iter().map(Object::weight).sum::<u64>();
            if !guard::charge(list, 1) {
                return Vec::new();
            }
            held += list;
            for o in a.iter().take(filters.len()) {
                let d = match resolve(o) {
                    Object::Dictionary(d) => Some(d),
                    Object::Stream(s) => Some(s.dict),
                    _ => None,
                };
                let w = d.as_ref().map_or(0, Dictionary::weight);
                if !guard::charge(w, 1) {
                    return Vec::new();
                }
                held += w;
                params.push(d);
            }
        }
        _ => {}
    }
    let decoded = decode_with(raw, &filters, &params);
    guard::refund(held);
    decoded
}

/// A stream filter, by the name it was given.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    Flate,
    Lzw,
    AsciiHex,
    Ascii85,
    RunLength,
    Crypt,
    /// An image codec or anything else: decoding stops there, keeping what it has.
    Other,
}

impl Filter {
    fn of(name: &[u8]) -> Self {
        match name {
            b"FlateDecode" | b"Fl" => Self::Flate,
            b"LZWDecode" | b"LZW" => Self::Lzw,
            b"ASCIIHexDecode" | b"AHx" => Self::AsciiHex,
            b"ASCII85Decode" | b"A85" => Self::Ascii85,
            b"RunLengthDecode" | b"RL" => Self::RunLength,
            b"Crypt" => Self::Crypt,
            _ => Self::Other,
        }
    }
}

fn decode_with(raw: &[u8], filters: &[Filter], params: &[Option<Dictionary>]) -> Vec<u8> {
    if !guard::charge(raw.len() as u64, 1) {
        return Vec::new();
    }
    let mut data = raw.to_vec();
    for (index, filter) in filters.iter().enumerate() {
        let params = params.get(index).and_then(Option::as_ref);
        let cap = guard::bytes_left(MAX_DECODED);
        let mut capped = false;
        data = match filter {
            Filter::Flate => predicted(inflate_capped(&data, cap, &mut capped), params),
            Filter::Lzw => {
                let early = params.and_then(|p| p.get(b"EarlyChange")).and_then(Object::as_i64).unwrap_or(1);
                predicted(lzw(&data, early != 0, cap, &mut capped), params)
            }
            Filter::AsciiHex => ascii_hex(&data, cap, &mut capped),
            Filter::Ascii85 => ascii85(&data, cap, &mut capped),
            Filter::RunLength => run_length(&data, cap, &mut capped),
            Filter::Crypt => data,
            Filter::Other => return data,
        };
        // Under a meter, a stage cut short by a limit is a refusal: what decoded is the start of a
        // bomb, not a page. With no meter the crate's own cap keeps it, as before.
        if capped && guard::active() {
            guard::charge(u64::MAX, 0);
        }
        if !guard::charge(data.len() as u64, 1) {
            return Vec::new();
        }
    }
    data
}

/// zlib, falling back to raw deflate, keeping whatever decoded before an error: plenty of writers
/// emit a damaged final block and every viewer shows the page anyway. At most `cap` bytes;
/// `capped` says whether it stopped there (Blaze patch).
fn inflate_capped(data: &[u8], cap: usize, capped: &mut bool) -> Vec<u8> {
    let keep = |r: Result<Vec<u8>, miniz_oxide::inflate::DecompressError>, capped: &mut bool| match r {
        Ok(v) => v,
        Err(e) => {
            *capped |= e.status == TINFLStatus::HasMoreOutput;
            e.output
        }
    };
    let zlib = keep(decompress_to_vec_zlib_with_limit(data, cap), capped);
    if !zlib.is_empty() || *capped {
        return zlib;
    }
    keep(decompress_to_vec_with_limit(data, cap), capped)
}

/// PNG and TIFF predictors (§7.4.4.4). Takes the decoded data, and hands it back untouched when
/// there is no predictor (Blaze patch: it was copied, two of up to 256 MiB at once).
/// [`predict`] under the meter: the inflated data is charged before the predictor reserves its
/// output beside it, and given back once the predictor is done with it (Blaze patch: it was
/// charged only after, so the two together could pass the budget before either was counted).
fn predicted(data: Vec<u8>, params: Option<&Dictionary>) -> Vec<u8> {
    let held = data.len() as u64;
    if !guard::charge(held, 1) {
        return Vec::new();
    }
    let out = predict(data, params);
    guard::refund(held);
    out
}

fn predict(data: Vec<u8>, params: Option<&Dictionary>) -> Vec<u8> {
    let Some(params) = params else { return data };
    let get = |key: &[u8], default: i64| params.get(key).and_then(Object::as_i64).unwrap_or(default);
    let predictor = get(b"Predictor", 1);
    if predictor < 2 {
        return data;
    }
    let colors = get(b"Colors", 1).clamp(1, 32) as usize;
    let bits = get(b"BitsPerComponent", 8).clamp(1, 16) as usize;
    let columns = get(b"Columns", 1).clamp(1, 1 << 20) as usize;
    let bpp = (colors * bits).div_ceil(8).max(1);
    let row = (colors * bits * columns).div_ceil(8);

    if predictor == 2 {
        let mut out = data;
        if bits == 8 {
            for line in out.chunks_mut(row) {
                for i in bpp..line.len() {
                    line[i] = line[i].wrapping_add(line[i - bpp]);
                }
            }
        }
        return out;
    }

    // Two rows are allocated whatever the data holds, each up to 64 MiB from a few bytes, and the
    // output is as large as the input, alongside it (Blaze patch).
    if !guard::charge(2 * row as u64 + data.len() as u64, 1) {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(data.len());
    let mut previous = vec![0u8; row];
    for chunk in data.chunks(row + 1) {
        if chunk.len() < 2 {
            break;
        }
        let kind = chunk[0];
        let mut line = chunk[1..].to_vec();
        line.resize(row, 0);
        for i in 0..row {
            let left = if i >= bpp { line[i - bpp] } else { 0 };
            let up = previous[i];
            let up_left = if i >= bpp { previous[i - bpp] } else { 0 };
            line[i] = match kind {
                1 => line[i].wrapping_add(left),
                2 => line[i].wrapping_add(up),
                3 => line[i].wrapping_add(((u16::from(left) + u16::from(up)) / 2) as u8),
                4 => line[i].wrapping_add(paeth(left, up, up_left)),
                _ => line[i],
            };
        }
        out.extend_from_slice(&line[..(chunk.len() - 1).min(row)]);
        previous = line;
    }
    out
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = ((p - i16::from(a)).abs(), (p - i16::from(b)).abs(), (p - i16::from(c)).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// LZW (§7.4.4). The table stops at the 4096 entries 12-bit codes can name; growing it past them
/// only held memory (Blaze patch).
fn lzw(data: &[u8], early: bool, cap: usize, capped: &mut bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut table: Vec<Vec<u8>> = (0..=255u8).map(|b| vec![b]).collect();
    table.push(Vec::new());
    table.push(Vec::new());
    let mut width = 9;
    let mut previous: Option<Vec<u8>> = None;
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &byte in data {
        buffer = buffer << 8 | u32::from(byte);
        bits += 8;
        while bits >= width {
            let code = ((buffer >> (bits - width)) & ((1 << width) - 1)) as usize;
            bits -= width;
            if code == 256 {
                table.truncate(258);
                width = 9;
                previous = None;
                continue;
            }
            if code == 257 {
                return out;
            }
            let entry = if code < table.len() {
                table[code].clone()
            } else if let Some(p) = &previous {
                let mut e = p.clone();
                e.push(p[0]);
                e
            } else {
                return out;
            };
            if out.len() + entry.len() > cap {
                *capped = true;
                return out;
            }
            out.extend_from_slice(&entry);
            if let Some(p) = previous
                && table.len() < 4096
            {
                let mut next = p;
                next.push(entry[0]);
                table.push(next);
            }
            previous = Some(entry);
            let limit = table.len() + usize::from(early);
            width = match limit {
                l if l >= 2048 => 12,
                l if l >= 1024 => 11,
                l if l >= 512 => 10,
                _ => 9,
            };
            if out.len() > MAX_DECODED {
                return out;
            }
        }
    }
    out
}

fn ascii_hex(data: &[u8], cap: usize, capped: &mut bool) -> Vec<u8> {
    let mut out = Vec::with_capacity((data.len() / 2).min(cap));
    let mut high = None;
    for &b in data {
        if b == b'>' {
            break;
        }
        // Room is checked only for a byte about to be written: whitespace never counts.
        if high.is_some() && crate::lexer::hex_value(b).is_some() && out.len() >= cap {
            *capped = true;
            break;
        }
        let Some(v) = crate::lexer::hex_value(b) else { continue };
        match high.take() {
            Some(h) => out.push(h << 4 | v),
            None => high = Some(v),
        }
    }
    if let Some(h) = high {
        if out.len() < cap {
            out.push(h << 4);
        } else {
            *capped = true;
        }
    }
    out
}

fn ascii85(data: &[u8], cap: usize, capped: &mut bool) -> Vec<u8> {
    let mut out = Vec::with_capacity((data.len() * 4 / 5).min(cap));
    let mut group = [0u8; 5];
    let mut n = 0;
    let body = data.strip_prefix(b"<~").unwrap_or(data);
    for &b in body {
        // Room is checked for what is about to be written, so an end marker never counts.
        let writes = match b {
            b'z' if n == 0 => 4,
            b'!'..=b'u' if n == 4 => 4,
            _ => 0,
        };
        if out.len() + writes > cap {
            *capped = true;
            break;
        }
        match b {
            b'~' => break,
            b'z' if n == 0 => out.extend_from_slice(&[0, 0, 0, 0]),
            b'!'..=b'u' => {
                group[n] = b - b'!';
                n += 1;
                if n == 5 {
                    let v = group.iter().fold(0u64, |acc, d| acc * 85 + u64::from(*d)) as u32;
                    out.extend_from_slice(&v.to_be_bytes());
                    n = 0;
                }
            }
            _ => {}
        }
    }
    if n > 1 && out.len() + n - 1 > cap {
        *capped = true;
    } else if n > 1 {
        for slot in group.iter_mut().skip(n) {
            *slot = 84;
        }
        let v = group.iter().fold(0u64, |acc, d| acc * 85 + u64::from(*d)) as u32;
        out.extend_from_slice(&v.to_be_bytes()[..n - 1]);
    }
    out
}

fn run_length(data: &[u8], cap: usize, capped: &mut bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let length = data[i];
        // Each run is at most 128 bytes, from as little as two of input: room is checked for the
        // run about to be written, so an end marker never counts (Blaze patch).
        let writes = match length {
            128 => 0,
            0..=127 => (usize::from(length) + 1).min(data.len() - i - 1),
            _ => 257 - usize::from(length),
        };
        if out.len() + writes > cap {
            *capped = true;
            break;
        }
        i += 1;
        match length {
            128 => break,
            0..=127 => {
                let n = usize::from(length) + 1;
                out.extend_from_slice(&data[i..(i + n).min(data.len())]);
                i += n;
            }
            _ => {
                if let Some(&b) = data.get(i) {
                    out.extend(std::iter::repeat_n(b, 257 - usize::from(length)));
                }
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_filters() {
        assert_eq!(ascii_hex(b"48 65 6c6c 6f>", MAX_DECODED, &mut false), b"Hello");
        assert_eq!(ascii85(b"<~87cURD]i,\"Ebo80~>", MAX_DECODED, &mut false), b"Hello World!");
        assert_eq!(run_length(&[2, b'a', b'b', b'c', 254, b'z', 128], MAX_DECODED, &mut false), b"abczzz");
    }

    #[test]
    fn inflates_zlib() {
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(b"BT /F1 12 Tf (Hi) Tj ET", 6);
        assert_eq!(inflate_capped(&compressed, MAX_DECODED, &mut false), b"BT /F1 12 Tf (Hi) Tj ET");
    }

    /// Under a meter, a stream that would decode past what is left is stopped at that point and
    /// the read refused: it is never decoded whole first.
    #[test]
    fn a_metered_bomb_is_refused_at_the_limit() {
        let bomb = miniz_oxide::deflate::compress_to_vec_zlib(&vec![0u8; 8 << 20], 6);
        let mut dict = Dictionary::default();
        dict.set(b"Filter", Object::Name(crate::object::Name(b"FlateDecode".to_vec().into_boxed_slice())));
        let budget = guard::Budget { bytes: 1 << 20, work: u64::MAX, ..Default::default() };
        let (out, spent) = guard::metered(budget, || decode(&bomb, &dict, &|o| o.clone()));
        assert!(out.is_empty());
        assert_eq!(spent.stop, Some(crate::page::Stop::Budget));
        assert!(spent.bytes <= 1 << 20);
    }

    /// ISO 32000-1 §7.4.4.2's example: `-----A---B`.
    #[test]
    fn lzw_decodes_the_spec_example() {
        let codes = [0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01];
        assert_eq!(lzw(&codes, true, MAX_DECODED, &mut false), b"-----A---B");
    }

    #[test]
    fn png_up_predictor() {
        let mut params = Dictionary::default();
        params.set(b"Predictor", Object::Integer(12));
        params.set(b"Columns", Object::Integer(2));
        let data = [2, 1, 2, 2, 1, 1];
        assert_eq!(predict(data.to_vec(), Some(&params)), vec![1, 2, 2, 3]);
    }
}
