//! When a photo was taken (task #274), from the bytes that are being decoded anyway. Only the date
//! is looked for, and nothing is copied: a raw file is one big TIFF of 50 MB and more.

use chrono::{Local, NaiveDate};
use std::time::SystemTime;

const DATE_TIME: u16 = 0x0132;
const EXIF_IFD: u16 = 0x8769;
const DATE_TIME_ORIGINAL: u16 = 0x9003;
const DATE_TIME_DIGITIZED: u16 = 0x9004;

/// The time on the camera's clock, in seconds since 1970 as if that clock were at UTC. `None`: the
/// photo doesn't say. The first part of a file is enough when its EXIF block is in it.
pub fn date_taken(bytes: &[u8]) -> Option<i64> {
    // The readers of others may trip over a broken file, as with every decoder.
    std::panic::catch_unwind(|| match bytes.get(..4)? {
        b"II*\0" | b"MM\0*" | b"IIRO" | b"IIRS" | b"IIU\0" | b"MMOR" => from_tiff(bytes),
        b"FUJI" => {
            // A raw file of Fuji's keeps its EXIF in the JPEG inside.
            let at = |i: usize| Some(u32::from_be_bytes(bytes.get(i..i + 4)?.try_into().ok()?));
            let (from, len) = (at(84)? as usize, at(88)? as usize);
            in_container(bytes.get(from..from.checked_add(len)?)?)
        }
        _ => match crate::export_meta::jxl_exif(bytes) {
            Some(block) => from_tiff(block),
            None => in_container(bytes),
        },
    })
    .ok()
    .flatten()
}

fn in_container(bytes: &[u8]) -> Option<i64> {
    from_tiff(crate::common::read_exif(bytes)?.buf())
}

/// A file's own time on this computer's clock, counted in the same way.
pub fn local_time(time: SystemTime) -> i64 {
    let local = chrono::DateTime::<Local>::from(time);
    local.naive_local().and_utc().timestamp()
}

fn from_tiff(tiff: &[u8]) -> Option<i64> {
    let little = tiff.first()? == &b'I';
    let short = |at: usize| {
        let b = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let long = |at: usize| {
        let b = tiff.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        } as usize)
    };
    // Where the value of `tag` is, or is pointed to, in the directory at `dir`.
    let find = |dir: usize, tag: u16| {
        let count = usize::from(short(dir)?);
        (0..count)
            .map(|i| dir + 2 + 12 * i)
            .find(|&e| short(e) == Some(tag))
    };
    let date = |dir: usize, tag: u16| {
        let at = long(find(dir, tag)? + 8)?;
        read(tiff.get(at..at.checked_add(19)?)?)
    };
    let first = long(4)?;
    let exif = find(first, EXIF_IFD).and_then(|e| long(e + 8));
    // The last one is when the file was written, by the camera or by whatever edited it. That's still
    // closer than the date of the file.
    exif.and_then(|dir| date(dir, DATE_TIME_ORIGINAL).or_else(|| date(dir, DATE_TIME_DIGITIZED)))
        .or_else(|| date(first, DATE_TIME))
}

/// `2019:08:24 14:05:09`. A clock that was never set writes zeros or spaces.
fn read(text: &[u8]) -> Option<i64> {
    let number = |from: usize, len: usize| {
        let digits = text.get(from..from + len)?;
        let value = |n: u32, d: &u8| d.is_ascii_digit().then(|| 10 * n + u32::from(d - b'0'));
        digits.iter().try_fold(0, value)
    };
    let year = i32::try_from(number(0, 4)?).ok().filter(|y| *y >= 1800)?;
    let day = NaiveDate::from_ymd_opt(year, number(5, 2)?, number(8, 2)?)?;
    let time = day.and_hms_opt(number(11, 2)?, number(14, 2)?, number(17, 2)?.min(59))?;
    Some(time.and_utc().timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use exif::experimental::Writer;
    use exif::{Field, In, Tag, Value};
    use std::io::Cursor;

    fn block(tags: &[(Tag, &str)], little: bool) -> Vec<u8> {
        let fields = tags.iter().map(|&(tag, text)| Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![text.as_bytes().to_vec()]),
        });
        let fields = fields.collect::<Vec<_>>();
        let mut writer = Writer::new();
        fields.iter().for_each(|f| writer.push_field(f));
        let mut out = Cursor::new(Vec::new());
        writer.write(&mut out, little).unwrap();
        out.into_inner()
    }

    fn jpeg(block: &[u8]) -> Vec<u8> {
        let mut out = b"\xFF\xD8\xFF\xE1".to_vec();
        out.extend((block.len() as u16 + 8).to_be_bytes());
        out.extend(b"Exif\0\0");
        out.extend(block);
        out.extend(b"\xFF\xDA\0\x02");
        out
    }

    const TAKEN: (Tag, &str) = (Tag::DateTimeOriginal, "2019:08:24 14:05:09");
    const WRITTEN: (Tag, &str) = (Tag::DateTime, "2024:01:02 03:04:05");
    const AT: i64 = 1_566_655_509;

    #[test]
    fn the_date_is_found_in_every_kind_of_file() {
        for little in [true, false] {
            let tiff = block(&[WRITTEN, TAKEN], little);
            assert_eq!(date_taken(&tiff), Some(AT), "a TIFF or a raw file");
            assert_eq!(date_taken(&jpeg(&tiff)), Some(AT), "a JPEG");
            let mut fuji = b"FUJIFILMCCD-RAW ".to_vec();
            fuji.resize(84, 0);
            fuji.extend(100u32.to_be_bytes());
            fuji.extend((jpeg(&tiff).len() as u32).to_be_bytes());
            fuji.resize(100, 0);
            fuji.extend(jpeg(&tiff));
            assert_eq!(date_taken(&fuji), Some(AT), "Fuji's raw file");
        }
        let mut olympus = block(&[TAKEN], true);
        olympus[..4].copy_from_slice(b"IIRO");
        assert_eq!(date_taken(&olympus), Some(AT));
    }

    #[test]
    fn when_it_was_taken_comes_before_when_it_was_written() {
        let digitized = (Tag::DateTimeDigitized, "2019:08:24 14:05:09");
        assert_eq!(date_taken(&block(&[WRITTEN, digitized], true)), Some(AT));
        assert_eq!(date_taken(&block(&[WRITTEN], true)), Some(1_704_164_645));
        // A clock that was never set.
        for unset in [
            "0000:00:00 00:00:00",
            "    :  :     :  :  ",
            "2019:13:41 99:99:99",
        ] {
            let tiff = block(&[(Tag::DateTimeOriginal, unset)], true);
            assert_eq!(date_taken(&tiff), None, "{unset}");
        }
        assert_eq!(date_taken(b"GIF89a and so on"), None);
        assert_eq!(date_taken(b""), None);
    }

    /// Whatever a file claims, nothing but `None` comes of it.
    #[test]
    fn a_broken_file_does_no_harm() {
        let whole = jpeg(&block(&[WRITTEN, TAKEN], true));
        let tiff = block(&[WRITTEN, TAKEN], false);
        for file in [&whole, &tiff] {
            for end in 0..file.len() {
                date_taken(&file[..end]);
            }
            for at in 0..file.len() {
                for value in [0, 1, 0x7F, 0xFF] {
                    let mut broken = file.clone();
                    broken[at] = value;
                    date_taken(&broken);
                }
            }
        }
    }

    #[test]
    fn a_files_own_time_is_told_on_the_clock_here() {
        let here = |at: i64| {
            let offset = chrono::DateTime::from_timestamp(at, 0)
                .unwrap()
                .with_timezone(&Local);
            at + i64::from(chrono::Offset::fix(offset.offset()).local_minus_utc())
        };
        for at in [1_566_655_509, 1_577_835_000, 0] {
            let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(at as u64);
            assert_eq!(local_time(time), here(at));
        }
    }

    /// `BLAZE_PHOTOS=<folder> cargo test --release -p blaze-decode how_long_the_date -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement on a folder of real photos"]
    fn how_long_the_date_takes() {
        let folder = std::env::var("BLAZE_PHOTOS").unwrap();
        let mut kinds = std::collections::BTreeMap::<String, (Vec<u128>, usize)>::new();
        let files = std::fs::read_dir(folder)
            .unwrap()
            .flatten()
            .map(|f| f.path());
        for file in files.filter(|f| f.is_file()).take(400) {
            let kind = file
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            if !matches!(
                &*kind,
                "jpg"
                    | "jpeg"
                    | "heic"
                    | "png"
                    | "webp"
                    | "avif"
                    | "tif"
                    | "tiff"
                    | "dng"
                    | "arw"
                    | "cr2"
                    | "nef"
                    | "raf"
                    | "jxl"
                    | "gif"
            ) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&file) else {
                continue;
            };
            let start = std::time::Instant::now();
            let found = date_taken(&bytes).is_some();
            let of_kind = kinds.entry(kind).or_default();
            of_kind.0.push(start.elapsed().as_micros());
            of_kind.1 += usize::from(found);
        }
        for (kind, (mut took, found)) in kinds {
            took.sort();
            let (half, most) = (took[took.len() / 2], took[took.len() - 1]);
            println!("{kind}: {} files, {found} with a date, half within {half} µs, all within {most} µs", took.len());
        }
    }
}
