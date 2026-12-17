//! Stream filters (ISO 32000-1 §7.4). Image codecs (DCT, JPX, CCITT, JBIG2) are left encoded: text
//! extraction never needs their pixels.

use miniz_oxide::inflate::{decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};

use crate::object::{Dictionary, Object};

/// Decoded output larger than this is refused: a stream that inflates past it is a bomb, not a page.
pub const MAX_DECODED: usize = 256 * 1024 * 1024;

/// Applies a stream's filters in order. Stops at an image codec and returns what it has.
pub fn decode(raw: &[u8], dict: &Dictionary, resolve: &dyn Fn(&Object) -> Object) -> Vec<u8> {
    let filters: Vec<Vec<u8>> = match dict.get(b"Filter").or_else(|| dict.get(b"F")).map(resolve) {
        Some(Object::Name(n)) => vec![n.as_bytes().to_vec()],
        Some(Object::Array(a)) => a.iter().filter_map(|o| resolve(o).as_name().map(<[u8]>::to_vec)).collect(),
        _ => Vec::new(),
    };
    let params: Vec<Option<Dictionary>> = match dict.get(b"DecodeParms").or_else(|| dict.get(b"DP")).map(resolve) {
        Some(Object::Dictionary(d)) => vec![Some(d)],
        Some(Object::Array(a)) => a.iter().map(|o| resolve(o).as_dict().cloned()).collect(),
        _ => Vec::new(),
    };

    let mut data = raw.to_vec();
    for (index, filter) in filters.iter().enumerate() {
        let params = params.get(index).cloned().flatten();
        data = match filter.as_slice() {
            b"FlateDecode" | b"Fl" => predict(&inflate(&data), params.as_ref()),
            b"LZWDecode" | b"LZW" => {
                let early = params.as_ref().and_then(|p| p.get(b"EarlyChange")).and_then(Object::as_i64).unwrap_or(1);
                predict(&lzw(&data, early != 0), params.as_ref())
            }
            b"ASCIIHexDecode" | b"AHx" => ascii_hex(&data),
            b"ASCII85Decode" | b"A85" => ascii85(&data),
            b"RunLengthDecode" | b"RL" => run_length(&data),
            b"Crypt" => data,
            _ => return data,
        };
    }
    data
}

/// zlib, falling back to raw deflate, keeping whatever decoded before an error: plenty of writers
/// emit a damaged final block and every viewer shows the page anyway.
pub fn inflate(data: &[u8]) -> Vec<u8> {
    let zlib = decompress_to_vec_zlib_with_limit(data, MAX_DECODED).unwrap_or_else(|e| e.output);
    if !zlib.is_empty() {
        return zlib;
    }
    decompress_to_vec_with_limit(data, MAX_DECODED).unwrap_or_else(|e| e.output)
}

/// PNG and TIFF predictors (§7.4.4.4).
fn predict(data: &[u8], params: Option<&Dictionary>) -> Vec<u8> {
    let Some(params) = params else { return data.to_vec() };
    let get = |key: &[u8], default: i64| params.get(key).and_then(Object::as_i64).unwrap_or(default);
    let predictor = get(b"Predictor", 1);
    if predictor < 2 {
        return data.to_vec();
    }
    let colors = get(b"Colors", 1).clamp(1, 32) as usize;
    let bits = get(b"BitsPerComponent", 8).clamp(1, 16) as usize;
    let columns = get(b"Columns", 1).clamp(1, 1 << 20) as usize;
    let bpp = (colors * bits).div_ceil(8).max(1);
    let row = (colors * bits * columns).div_ceil(8);

    if predictor == 2 {
        let mut out = data.to_vec();
        if bits == 8 {
            for line in out.chunks_mut(row) {
                for i in bpp..line.len() {
                    line[i] = line[i].wrapping_add(line[i - bpp]);
                }
            }
        }
        return out;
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

fn lzw(data: &[u8], early: bool) -> Vec<u8> {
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
            out.extend_from_slice(&entry);
            if let Some(p) = previous {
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

fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut high = None;
    for &b in data {
        if b == b'>' {
            break;
        }
        let Some(v) = crate::lexer::hex_value(b) else { continue };
        match high.take() {
            Some(h) => out.push(h << 4 | v),
            None => high = Some(v),
        }
    }
    if let Some(h) = high {
        out.push(h << 4);
    }
    out
}

fn ascii85(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 4 / 5);
    let mut group = [0u8; 5];
    let mut n = 0;
    let body = data.strip_prefix(b"<~").unwrap_or(data);
    for &b in body {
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
    if n > 1 {
        for slot in group.iter_mut().skip(n) {
            *slot = 84;
        }
        let v = group.iter().fold(0u64, |acc, d| acc * 85 + u64::from(*d)) as u32;
        out.extend_from_slice(&v.to_be_bytes()[..n - 1]);
    }
    out
}

fn run_length(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let length = data[i];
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
        assert_eq!(ascii_hex(b"48 65 6c6c 6f>"), b"Hello");
        assert_eq!(ascii85(b"<~87cURD]i,\"Ebo80~>"), b"Hello World!");
        assert_eq!(run_length(&[2, b'a', b'b', b'c', 254, b'z', 128]), b"abczzz");
    }

    #[test]
    fn inflates_zlib() {
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(b"BT /F1 12 Tf (Hi) Tj ET", 6);
        assert_eq!(inflate(&compressed), b"BT /F1 12 Tf (Hi) Tj ET");
    }

    #[test]
    fn png_up_predictor() {
        let mut params = Dictionary::default();
        params.set(b"Predictor", Object::Integer(12));
        params.set(b"Columns", Object::Integer(2));
        let data = [2, 1, 2, 2, 1, 1];
        assert_eq!(predict(&data, Some(&params)), vec![1, 2, 2, 3]);
    }
}
