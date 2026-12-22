//! Change a JPEG's EXIF Orientation and nothing else (the bytes half of
//! [`crate::save_rotation`]).
//!
//! Photo metadata is written by hundreds of cameras and programs, often a little wrongly, and it
//! holds things that can't be re-created: the date, the place, the maker's own notes. So this
//! never re-encodes it. An existing tag has its two bytes changed in place. A block without the
//! tag gets a second copy of its first directory, with the tag added, at its end: every offset
//! already in the block stays right. A JPEG without EXIF gets a small block of its own. Anything
//! this can't follow is an error, and the file is left alone.

use std::ops::Range;

/// The JPEG's metadata couldn't be followed, so changing it might damage it.
#[derive(Debug, PartialEq, Eq)]
pub struct Unreadable;

const ORIENTATION: u16 = 0x0112;
const SHORT: u16 = 3;
/// The most a JPEG segment can hold, past its two length bytes.
const SEGMENT_MAX: usize = 0xFFFF - 2;

/// `jpeg` with its EXIF Orientation set to `value` (1 to 8).
pub fn with_orientation(jpeg: &[u8], value: u8) -> Result<Vec<u8>, Unreadable> {
    let layout = Layout::of(jpeg)?;
    let Some(tiff_at) = layout.tiff else {
        return Ok(insert_exif(jpeg, layout.exif_goes_at, value));
    };
    let tiff = Tiff::new(&jpeg[tiff_at.clone()])?;
    let entry = (0..tiff.count).find(|&i| tiff.u16(tiff.entry(i)) == Some(ORIENTATION));
    if let Some(entry) = entry {
        let at = tiff.entry(entry);
        if tiff.u16(at + 2) != Some(SHORT) || tiff.u32(at + 4) != Some(1) {
            return Err(Unreadable);
        }
        let mut out = jpeg.to_vec();
        let at = tiff_at.start + at + 8;
        out[at..at + 2].copy_from_slice(&tiff.order.u16(value.into()));
        return Ok(out);
    }
    let block = tiff.with_added_orientation(value);
    let segment_len = 2 + EXIF_HEADER.len() + block.len();
    if segment_len > SEGMENT_MAX + 2 {
        return Err(Unreadable);
    }
    let length_at = tiff_at.start - EXIF_HEADER.len() - 2;
    let mut out = jpeg[..length_at].to_vec();
    out.extend_from_slice(&(segment_len as u16).to_be_bytes());
    out.extend_from_slice(EXIF_HEADER);
    out.extend_from_slice(&block);
    out.extend_from_slice(&jpeg[tiff_at.end..]);
    Ok(out)
}

const EXIF_HEADER: &[u8] = b"Exif\0\0";

/// Where the EXIF is in a JPEG, or where it would go.
struct Layout {
    /// The TIFF structure inside the EXIF segment.
    tiff: Option<Range<usize>>,
    /// After the JFIF header if there is one, else first.
    exif_goes_at: usize,
}

impl Layout {
    /// Walk the segments up to the image data. Other metadata, such as XMP, can come first.
    fn of(jpeg: &[u8]) -> Result<Self, Unreadable> {
        if !jpeg.starts_with(&[0xFF, 0xD8]) {
            return Err(Unreadable);
        }
        let mut layout = Self {
            tiff: None,
            exif_goes_at: 2,
        };
        let mut at = 2;
        loop {
            if jpeg.get(at) != Some(&0xFF) {
                return Err(Unreadable);
            }
            let marker = *jpeg.get(at + 1).ok_or(Unreadable)?;
            match marker {
                0xFF => at += 1, // padding between segments
                0xDA | 0xD9 => return Ok(layout),
                0x01 | 0xD0..=0xD7 => at += 2, // these carry no length
                _ => {
                    let len = jpeg.get(at + 2..at + 4).ok_or(Unreadable)?;
                    let len = usize::from(u16::from_be_bytes([len[0], len[1]]));
                    let end = at + 2 + len;
                    if len < 2 || end > jpeg.len() {
                        return Err(Unreadable);
                    }
                    if marker == 0xE0 && at == 2 {
                        layout.exif_goes_at = end;
                    }
                    let body = at + 4;
                    if marker == 0xE1 && jpeg[body..end].starts_with(EXIF_HEADER) {
                        layout.tiff = Some(body + EXIF_HEADER.len()..end);
                        return Ok(layout);
                    }
                    at = end;
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Order {
    Little,
    Big,
}

impl Order {
    fn u16(self, v: u16) -> [u8; 2] {
        match self {
            Self::Little => v.to_le_bytes(),
            Self::Big => v.to_be_bytes(),
        }
    }

    fn u32(self, v: u32) -> [u8; 4] {
        match self {
            Self::Little => v.to_le_bytes(),
            Self::Big => v.to_be_bytes(),
        }
    }

    /// An Orientation directory entry.
    fn entry(self, value: u8) -> Vec<u8> {
        let mut entry = [self.u16(ORIENTATION), self.u16(SHORT)].concat();
        entry.extend(self.u32(1));
        entry.extend(self.u16(value.into()));
        entry.extend([0, 0]);
        entry
    }
}

/// A TIFF structure and its first directory.
struct Tiff<'a> {
    bytes: &'a [u8],
    order: Order,
    directory: usize,
    count: usize,
}

impl<'a> Tiff<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self, Unreadable> {
        let order = match bytes.get(..4) {
            Some(b"II*\0") => Order::Little,
            Some(b"MM\0*") => Order::Big,
            _ => return Err(Unreadable),
        };
        let mut tiff = Self {
            bytes,
            order,
            directory: 0,
            count: 0,
        };
        tiff.directory = tiff.u32(4).ok_or(Unreadable)? as usize;
        tiff.count = usize::from(tiff.u16(tiff.directory).ok_or(Unreadable)?);
        // The whole directory, and the pointer to the next one, must be there.
        tiff.u32(tiff.entry(tiff.count)).ok_or(Unreadable)?;
        Ok(tiff)
    }

    fn entry(&self, i: usize) -> usize {
        self.directory.saturating_add(2 + 12 * i)
    }

    fn u16(&self, at: usize) -> Option<u16> {
        let b = self.bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(match self.order {
            Order::Little => u16::from_le_bytes(b),
            Order::Big => u16::from_be_bytes(b),
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let b = self.bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(match self.order {
            Order::Little => u32::from_le_bytes(b),
            Order::Big => u32::from_be_bytes(b),
        })
    }

    /// The structure with a new first directory at its end: the old entries plus Orientation, in
    /// tag order. The old directory's bytes stay where they are, unused.
    fn with_added_orientation(&self, value: u8) -> Vec<u8> {
        let mut out = self.bytes.to_vec();
        if out.len() % 2 == 1 {
            out.push(0); // a directory starts on an even offset
        }
        let at = out.len() as u32;
        out[4..8].copy_from_slice(&self.order.u32(at));
        out.extend(self.order.u16(self.count as u16 + 1));
        let before = (0..self.count)
            .take_while(|&i| self.u16(self.entry(i)).is_some_and(|tag| tag < ORIENTATION))
            .count();
        let split = self.entry(before);
        out.extend_from_slice(&self.bytes[self.entry(0)..split]);
        out.extend(self.order.entry(value));
        // The rest of the entries, and the pointer to the next directory.
        out.extend_from_slice(&self.bytes[split..self.entry(self.count) + 4]);
        out
    }
}

fn insert_exif(jpeg: &[u8], at: usize, value: u8) -> Vec<u8> {
    let order = Order::Big;
    let mut body = EXIF_HEADER.to_vec();
    body.extend_from_slice(b"MM\0*");
    body.extend(order.u32(8));
    body.extend(order.u16(1));
    body.extend(order.entry(value));
    body.extend(order.u32(0));
    let mut out = jpeg[..at].to_vec();
    out.extend([0xFF, 0xE1]);
    out.extend((body.len() as u16 + 2).to_be_bytes());
    out.extend(body);
    out.extend_from_slice(&jpeg[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHOTO: &[u8] = include_bytes!("../tests/fixtures/orient6.jpg");

    fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
        let mut v = vec![0xFF, marker];
        v.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        v.extend_from_slice(body);
        v
    }

    /// An EXIF block with a date and a maker's note, as a camera writes it.
    fn exif(order: Order, orientation: Option<u16>, odd_tag: bool) -> Vec<u8> {
        let sixteen = |v| order.u16(v).to_vec();
        let entry = |tag, kind, n, value: [u8; 4]| {
            [
                sixteen(tag),
                sixteen(kind),
                order.u32(n).to_vec(),
                value.to_vec(),
            ]
            .concat()
        };
        let mut t = match order {
            Order::Little => b"II*\0".to_vec(),
            Order::Big => b"MM\0*".to_vec(),
        };
        t.extend(order.u32(8));
        let first = 1 + u16::from(orientation.is_some());
        t.extend(sixteen(first));
        if let Some(o) = orientation {
            let [a, b] = order.u16(o);
            t.extend(entry(ORIENTATION, SHORT, 1, [a, b, 0, 0]));
        }
        let camera_at = 8 + 2 + 12 * u32::from(first) + 4;
        t.extend(entry(0x8769, 4, 1, order.u32(camera_at)));
        t.extend(order.u32(0));
        let second = 2 + u16::from(odd_tag);
        let data_at = camera_at + 2 + 12 * u32::from(second) + 4;
        t.extend(sixteen(second));
        t.extend(entry(0x9003, 2, 20, order.u32(data_at)));
        t.extend(entry(0x927C, 7, 9, order.u32(data_at + 20)));
        if odd_tag {
            t.extend(entry(0xEA1C, 0, 1, [0; 4])); // a type that doesn't exist
        }
        t.extend(order.u32(0));
        t.extend_from_slice(b"2019:07:04 12:00:00\0");
        t.extend_from_slice(b"MAKERNOTE");
        [EXIF_HEADER, &t].concat()
    }

    /// The test photo with `segments` in front of its image data.
    fn photo(segments: &[Vec<u8>]) -> Vec<u8> {
        let mut rest = PHOTO[2..].to_vec();
        while matches!(rest[1], 0xE0 | 0xE1) {
            let len = u16::from_be_bytes([rest[2], rest[3]]) as usize + 2;
            rest.drain(..len);
        }
        [&[0xFF, 0xD8], segments.concat().as_slice(), &rest].concat()
    }

    fn fields(jpeg: &[u8]) -> Vec<(String, String)> {
        blaze_decode::read_exif_fields(jpeg)
    }

    fn date(jpeg: &[u8]) -> Option<String> {
        let found = fields(jpeg)
            .into_iter()
            .find(|(t, _)| t == "DateTimeOriginal");
        found.map(|(_, v)| v)
    }

    const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x='adobe:ns:meta/'/>";

    /// Whatever the camera wrote, saving changes the orientation's two bytes and no others.
    #[test]
    fn an_existing_tag_changes_in_place() {
        for order in [Order::Little, Order::Big] {
            for odd_tag in [false, true] {
                for xmp_first in [false, true] {
                    let mut segments = vec![segment(0xE1, &exif(order, Some(6), odd_tag))];
                    segments.insert(usize::from(!xmp_first), segment(0xE1, XMP));
                    let before = photo(&segments);
                    let after = with_orientation(&before, 3).unwrap();
                    assert_eq!(after.len(), before.len());
                    let changed = (0..before.len()).filter(|&i| before[i] != after[i]);
                    assert_eq!(changed.count(), 1, "6 became 3");
                    assert_eq!(blaze_decode::exif_orientation(&before), 6);
                    assert_eq!(blaze_decode::exif_orientation(&after), 3);
                    assert_eq!(date(&after).as_deref(), Some("2019:07:04 12:00:00"));
                }
            }
        }
    }

    #[test]
    fn a_missing_tag_is_added_without_moving_anything() {
        for order in [Order::Little, Order::Big] {
            let before = photo(&[segment(0xE1, &exif(order, None, false)), segment(0xE1, XMP)]);
            let after = with_orientation(&before, 8).unwrap();
            assert_eq!(blaze_decode::exif_orientation(&after), 8);
            let mut kept = fields(&after);
            kept.retain(|(tag, _)| tag != "Orientation");
            assert_eq!(kept, fields(&before), "every other tag reads the same");
            assert!(after.windows(9).any(|w| w == b"MAKERNOTE"));
            assert_eq!(
                after.len(),
                before.len() + 2 + 12 * 2 + 4 + 1,
                "one more directory"
            );
            // A second save finds the tag it added.
            let again = with_orientation(&after, 1).unwrap();
            assert_eq!(again.len(), after.len());
            assert_eq!(blaze_decode::exif_orientation(&again), 1);
        }
    }

    #[test]
    fn a_photo_without_exif_gets_a_block_after_its_jfif_header() {
        let jfif = segment(0xE0, b"JFIF\0\x01\x02\0\0\x48\0\x48\0\0");
        for segments in [
            vec![],
            vec![jfif.clone()],
            vec![jfif.clone(), segment(0xE1, XMP)],
        ] {
            let before = photo(&segments);
            let after = with_orientation(&before, 6).unwrap();
            assert_eq!(blaze_decode::exif_orientation(&after), 6);
            let at = 2 + if segments.is_empty() { 0 } else { jfif.len() };
            assert_eq!(after[at..at + 2], [0xFF, 0xE1]);
            let added = after.len() - before.len();
            assert_eq!([&after[..at], &after[at + added..]].concat(), before);
        }
    }

    #[test]
    fn metadata_it_cannot_follow_is_refused() {
        let good = exif(Order::Little, Some(6), false);
        let cut = good[..20].to_vec();
        let mut far = good.clone();
        far[10..14].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes()); // the first directory
        let mut text = good.clone();
        text[18] = 2; // an orientation that claims to be text
        for bad in [cut, far, text, [EXIF_HEADER, b"nonsense"].concat()] {
            let jpeg = photo(&[segment(0xE1, &bad)]);
            assert_eq!(with_orientation(&jpeg, 3), Err(Unreadable));
        }
        assert_eq!(with_orientation(b"not a JPEG", 3), Err(Unreadable));
        assert_eq!(with_orientation(&PHOTO[..40], 3), Err(Unreadable));
    }

    /// Real photos, in memory only: `PB_JPEG_CORPUS=<folder> cargo test -p blaze-app-core --lib
    /// real_photos -- --ignored --nocapture`.
    #[test]
    #[ignore = "set PB_JPEG_CORPUS to a folder of JPEGs"]
    fn real_photos_keep_every_other_tag() {
        let mut folders = vec![std::path::PathBuf::from(
            std::env::var_os("PB_JPEG_CORPUS").expect("PB_JPEG_CORPUS"),
        )];
        let (mut in_place, mut added, mut inserted, mut refused) = (0, 0, 0, 0);
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                if !crate::save_rotation::is_orientation_writable(&path) {
                    continue;
                }
                let Ok(before) = std::fs::read(&path) else {
                    continue;
                };
                let had = blaze_decode::exif_orientation(&before);
                let value = if had == 3 { 8 } else { 3 };
                let Ok(after) = with_orientation(&before, value) else {
                    refused += 1;
                    println!("refused: {}", path.display());
                    continue;
                };
                assert_eq!(blaze_decode::exif_orientation(&after), u32::from(value));
                let others = |jpeg: &[u8]| {
                    let mut f = fields(jpeg);
                    f.retain(|(tag, _)| tag != "Orientation");
                    f
                };
                assert_eq!(others(&after), others(&before), "{}", path.display());
                let changed = after.len() - before.len();
                let kind = match (changed, fields(&before).is_empty()) {
                    (0, _) => &mut in_place,
                    (_, false) => &mut added,
                    (_, true) => &mut inserted,
                };
                *kind += 1;
            }
        }
        println!(
            "in place {in_place}, tag added {added}, block added {inserted}, refused {refused}"
        );
    }

    /// Damaged input is refused or handled, and never panics.
    #[test]
    fn damaged_photos_never_panic() {
        let whole = photo(&[segment(0xE1, &exif(Order::Big, None, true))]);
        for len in 0..200.min(whole.len()) {
            let _ = with_orientation(&whole[..len], 5);
            for byte in [0x00, 0x01, 0x7F, 0xD8, 0xFF] {
                let mut jpeg = whole.clone();
                jpeg[len] = byte;
                let _ = with_orientation(&jpeg, 5);
            }
        }
    }
}
