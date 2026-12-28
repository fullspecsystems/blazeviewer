//! Full EXIF metadata extraction for the "nerd mode" panel (tasks.json #5).
//!
//! Reads every EXIF field as `(tag, value)` display strings from in-memory bytes.
//! Privacy (task #2): on-demand from RAM only — nothing is cached to disk.

/// All EXIF fields as `(tag, display value)` pairs, in file order. Empty when the
/// bytes carry no EXIF (or aren't a container `exif` understands).
pub fn read_exif_fields(bytes: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(exif) = crate::common::read_exif(bytes) {
        for f in exif.fields() {
            out.push((field_name(f.tag), field_value(f, &exif)));
        }
    }
    out
}

/// What [`read_exif_fields`] and [`read_exif_user_comment`] say, from a single look at the EXIF. Left out are the fields
/// that nobody could read: these `tags`, and values of more than `longest` characters. A camera's own notes can be 60 KB,
/// and are never even written out.
pub fn read_exif_facts(
    bytes: &[u8],
    tags: &[&str],
    longest: usize,
) -> (Vec<(String, String)>, Option<String>) {
    let Some(exif) = crate::common::read_exif(bytes) else {
        return Default::default();
    };
    let mut fields = Vec::new();
    for f in exif.fields().filter(|f| count(&f.value) <= longest) {
        let tag = field_name(f.tag);
        if !tags.contains(&tag.as_str()) {
            let value = field_value(f, &exif);
            if value.len() <= longest {
                fields.push((tag, value));
            }
        }
    }
    (fields, user_comment(&exif))
}

/// How many numbers there are in a value. Each takes at least one character.
fn count(value: &exif::Value) -> usize {
    use exif::Value::*;
    match value {
        Byte(v) | Undefined(v, _) => v.len(),
        SByte(v) => v.len(),
        Short(v) => v.len(),
        SShort(v) => v.len(),
        Long(v) => v.len(),
        SLong(v) => v.len(),
        Rational(v) => v.len(),
        SRational(v) => v.len(),
        Float(v) => v.len(),
        Double(v) => v.len(),
        Ascii(_) | Unknown(..) => 0,
    }
}

/// A field's display string. ASCII fields are decoded as UTF-8 (lossy) so
/// multibyte text shows as real characters — e.g. a copyright "©" stored as the
/// UTF-8 bytes `0xC2 0xA9` renders as `©`, not `display_value`'s `\xc2\xa9`
/// escapes. The other types keep the crate's formatting, which carries units
/// (e.g. `f/2.8`, `50 mm`), with fractions rounded (task #269).
fn field_value(f: &exif::Field, exif: &exif::Exif) -> String {
    match &f.value {
        exif::Value::Ascii(parts) => parts
            .iter()
            .map(|b| {
                String::from_utf8_lossy(b)
                    .trim_end_matches('\0')
                    .trim()
                    .to_string()
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        exif::Value::Rational(v) if f.tag == exif::Tag::ExposureTime => v
            .first()
            .and_then(|&time| exposure(time))
            .unwrap_or_else(|| f.display_value().with_unit(exif).to_string()),
        exif::Value::Rational(v) if hemisphere_of(f.tag).is_some() => {
            let of = hemisphere_of(f.tag).and_then(|tag| exif.get_field(tag, f.ifd_num));
            let of = of.map(|r| field_value(r, exif)).unwrap_or_default();
            degrees(v, &of)
                .unwrap_or_else(|| rounded(&f.display_value().with_unit(exif).to_string()))
        }
        exif::Value::Rational(_)
        | exif::Value::SRational(_)
        | exif::Value::Float(_)
        | exif::Value::Double(_) => rounded(&f.display_value().with_unit(exif).to_string()),
        _ => f.display_value().with_unit(exif).to_string(),
    }
}

/// The field that says which side of the equator, or of Greenwich, a coordinate is on.
fn hemisphere_of(tag: exif::Tag) -> Option<exif::Tag> {
    use exif::Tag;
    match tag {
        Tag::GPSLatitude => Some(Tag::GPSLatitudeRef),
        Tag::GPSLongitude => Some(Tag::GPSLongitudeRef),
        Tag::GPSDestLatitude => Some(Tag::GPSDestLatitudeRef),
        Tag::GPSDestLongitude => Some(Tag::GPSDestLongitudeRef),
        _ => None,
    }
}

/// `1/700 s`, and from a third of a second on `0.6 s`, as cameras show it.
fn exposure(time: exif::Rational) -> Option<String> {
    let seconds = time.to_f64();
    if !seconds.is_finite() || seconds <= 0.0 {
        return None;
    }
    Some(if seconds < 0.3 {
        format!("1/{:.0} s", 1.0 / seconds)
    } else {
        rounded(&format!("{seconds:.1} s"))
    })
}

/// `43.65247° N`, whether it's written with minutes and seconds or, as phones do, with neither. Five decimals are a metre.
fn degrees(parts: &[exif::Rational], hemisphere: &str) -> Option<String> {
    let [d, m, s] = parts else {
        return None;
    };
    // The seconds may be 0/0, for an unknown.
    let part = |r: &exif::Rational| if r.denom == 0 { 0.0 } else { r.to_f64() };
    let degrees = part(d) + part(m) / 60.0 + part(s) / 3600.0;
    if d.denom == 0 || degrees > 180.0 {
        return None;
    }
    let degrees = format!("{degrees:.5}");
    let degrees = degrees.trim_end_matches('0').trim_end_matches('.');
    Some(format!("{degrees}\u{b0} {hemisphere}").trim_end().into())
}

/// `text` with its numbers cut to three decimals, and without zeros at the end: they're fractions, and show it. A number
/// that would be nothing keeps three digits.
fn rounded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
        let number = &rest[at..];
        let end = number.find(|c: char| !c.is_ascii_digit() && c != '.');
        let (number, after) = number.split_at(end.unwrap_or(number.len()));
        out.push_str(&rest[..at]);
        rest = after;
        let (Some((whole, _)), Ok(value)) = (number.split_once('.'), number.parse::<f64>()) else {
            out.push_str(number);
            continue;
        };
        let places = if value > 0.0 && value < 0.001 {
            (2.0 - value.log10().floor()).min(12.0) as usize
        } else {
            3
        };
        // `09:04:05.19` keeps its zero.
        let width = whole.len() + 1 + places;
        let short = format!("{value:0width$.places$}");
        out.push_str(short.trim_end_matches('0').trim_end_matches('.'));
    }
    out.push_str(rest);
    out
}

/// What a field is called. The library doesn't know all of them, and wrote `Tag(Tiff, 316)`.
fn field_name(tag: exif::Tag) -> String {
    match tag {
        exif::Tag(exif::Context::Tiff, 316) => "HostComputer".into(),
        exif::Tag(exif::Context::Tiff, 18246) => "Rating".into(),
        exif::Tag(exif::Context::Tiff, 18249) => "RatingPercent".into(),
        tag if tag.description().is_some() => tag.to_string(),
        exif::Tag(_, number) => format!("Tag {number}"),
    }
}

/// The EXIF `UserComment` as text, decoded from its **raw bytes** (task #137).
///
/// This exists because [`read_exif_fields`] cannot serve it. `UserComment` is an
/// `Undefined` value, and [`field_value`] only byte-decodes `Value::Ascii` —
/// everything else goes through `display_value()`, which renders the payload as
/// escapes. By the time a caller sees the flat `(tag, value)` list the text is
/// already mangled, so the decode has to happen here, while the raw field bytes
/// still exist.
///
/// The Automatic1111 family writes its whole `parameters` block here for JPEG
/// and WebP output, which is the only reason we care.
///
/// Per EXIF 2.3 the value opens with an 8-byte character-code designator:
/// `ASCII\0\0\0`, `UNICODE\0`, `JIS\0\0\0\0\0`, or eight NULs for "undefined".
/// `UNICODE` means UTF-16 in EXIF's world; endianness is taken from a BOM when
/// present and otherwise follows the TIFF byte order, for which little-endian is
/// the overwhelmingly common case. `JIS` is not decoded (no sample, and guessing
/// an encoding is exactly what this function exists to avoid).
pub fn read_exif_user_comment(bytes: &[u8]) -> Option<String> {
    user_comment(&crate::common::read_exif(bytes)?)
}

fn user_comment(exif: &exif::Exif) -> Option<String> {
    let field = exif.get_field(exif::Tag::UserComment, exif::In::PRIMARY)?;
    let exif::Value::Undefined(raw, _) = &field.value else {
        return None;
    };
    let (designator, body) = raw.split_at_checked(8)?;
    let text = match designator {
        b"ASCII\0\0\0" => String::from_utf8_lossy(body).into_owned(),
        b"UNICODE\0" => decode_utf16(body)?,
        // Eight NULs = "undefined" — the writer declined to say. Real files in
        // this state hold plain UTF-8, so read it as such rather than discard a
        // payload we can plainly see.
        [0, 0, 0, 0, 0, 0, 0, 0] => String::from_utf8_lossy(body).into_owned(),
        _ => return None,
    };
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// UTF-16 bytes to a `String`, honoring a leading BOM and defaulting to
/// little-endian without one. Odd-length input is rejected rather than padded.
fn decode_utf16(body: &[u8]) -> Option<String> {
    let (body, big_endian) = match body {
        [0xFE, 0xFF, rest @ ..] => (rest, true),
        [0xFF, 0xFE, rest @ ..] => (rest, false),
        _ => (body, false),
    };
    if body.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = body
        .chunks_exact(2)
        .map(|c| {
            if big_endian {
                u16::from_be_bytes([c[0], c[1]])
            } else {
                u16::from_le_bytes([c[0], c[1]])
            }
        })
        .collect();
    Some(String::from_utf16_lossy(&units))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_decodes_by_bom_and_defaults_little_endian() {
        // The BOM wins when present, in both directions...
        let be: Vec<u8> = [0xFE, 0xFF]
            .into_iter()
            .chain([0x00, b'h', 0x00, b'i'])
            .collect();
        assert_eq!(decode_utf16(&be).as_deref(), Some("hi"));
        let le: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain([b'h', 0x00, b'i', 0x00])
            .collect();
        assert_eq!(decode_utf16(&le).as_deref(), Some("hi"));
        // ...and bare payloads fall back to little-endian, the common case.
        assert_eq!(
            decode_utf16(&[b'h', 0x00, b'i', 0x00]).as_deref(),
            Some("hi")
        );
        // Odd length is rejected rather than padded into mojibake.
        assert_eq!(decode_utf16(&[b'h', 0x00, b'i']), None);
    }

    /// Task #269: a phone's f/1.78 is stored as 1244236/699009, and Details showed all of its decimals.
    #[test]
    fn camera_data_reads_as_a_photographer_writes_it() {
        use exif::{Field, In, Rational, SRational, Tag, Value};
        let rat = |num, denom| Rational { num, denom };
        let field = |tag, value| Field {
            tag,
            ifd_num: In::PRIMARY,
            value,
        };
        let one = |num, denom| Value::Rational(vec![rat(num, denom)]);
        let fields = [
            field(Tag::FNumber, one(1244236, 699009)),
            field(Tag::ExposureTime, one(1000, 699301)),
            field(Tag::FocalLength, one(6764999, 1000000)),
            field(
                Tag::ExposureBiasValue,
                Value::SRational(vec![SRational { num: -1, denom: 3 }]),
            ),
            field(
                Tag::LensSpecification,
                Value::Rational(vec![rat(807365, 524263), rat(9, 1), rat(3, 2), rat(14, 5)]),
            ),
            field(Tag::GPSLatitudeRef, Value::Ascii(vec![b"N".to_vec()])),
            field(
                Tag::GPSLatitude,
                Value::Rational(vec![rat(43652471, 1000000), rat(0, 1), rat(0, 1)]),
            ),
            field(Tag::GPSLongitudeRef, Value::Ascii(vec![b"W".to_vec()])),
            field(
                Tag::GPSLongitude,
                Value::Rational(vec![rat(79, 1), rat(22, 1), rat(5988, 100)]),
            ),
            field(
                Tag::GPSTimeStamp,
                Value::Rational(vec![rat(9, 1), rat(4, 1), rat(5190001, 1000000)]),
            ),
            field(
                Tag(exif::Context::Tiff, 316),
                Value::Ascii(vec![b"iPhone".to_vec()]),
            ),
            field(Tag(exif::Context::Tiff, 40000), Value::Short(vec![7])),
        ];
        let mut writer = exif::experimental::Writer::new();
        fields.iter().for_each(|f| writer.push_field(f));
        let mut tiff = std::io::Cursor::new(Vec::new());
        writer.write(&mut tiff, false).unwrap();
        let bytes = tiff.into_inner();
        let (told, _) = read_exif_facts(&bytes, &[], 256);
        let says = |tag: &str| {
            let of = told.iter().find(|(t, _)| t == tag);
            of.map_or("nothing", |(_, v)| v.as_str())
        };
        assert_eq!(says("FNumber"), "f/1.78");
        assert_eq!(says("ExposureTime"), "1/699 s");
        assert_eq!(says("FocalLength"), "6.765 mm");
        assert_eq!(says("ExposureBiasValue"), "-0.333 EV");
        assert_eq!(says("LensSpecification"), "1.54-9 mm, f/1.5-2.8");
        assert_eq!(says("GPSLatitude"), "43.65247\u{b0} N");
        assert_eq!(says("GPSLongitude"), "79.3833\u{b0} W");
        assert_eq!(says("GPSTimeStamp"), "09:04:05.19");
        assert_eq!(says("HostComputer"), "iPhone");
        assert_eq!(says("Tag 40000"), "7");
        assert_eq!(told, read_exif_fields(&bytes));
        for (seconds, text) in [
            ((3, 5), "0.6 s"),
            ((10, 25), "0.4 s"),
            ((1, 4), "1/4 s"),
            ((25, 10), "2.5 s"),
            ((30, 1), "30 s"),
            ((1, 8000), "1/8000 s"),
        ] {
            assert_eq!(exposure(rat(seconds.0, seconds.1)).unwrap(), text);
        }
        assert_eq!(exposure(rat(0, 1)), None);
        assert_eq!(exposure(rat(1, 0)), None);
        assert_eq!(rounded("0.0001234567 x"), "0.000123 x", "it isn't nothing");
        assert_eq!(rounded("0.0000000 and 72"), "0 and 72");
    }

    #[test]
    fn user_comment_needs_real_exif() {
        // The unit-level guard; the container-level path is exercised by the
        // blaze-app-core integration tests, which own real fixture bytes.
        assert_eq!(read_exif_user_comment(&[]), None);
        assert_eq!(read_exif_user_comment(&[0xFF, 0xD8, 0xFF, 0xD9]), None);
    }

    #[test]
    fn no_exif_is_empty() {
        // A minimal JPEG (SOI + EOI) carries no EXIF.
        assert!(read_exif_fields(&[0xFF, 0xD8, 0xFF, 0xD9]).is_empty());
        assert!(read_exif_fields(&[]).is_empty());
    }
}
