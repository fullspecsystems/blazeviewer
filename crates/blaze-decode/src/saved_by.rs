//! Which program saved a picture last (task #358).
//!
//! Editors such as Photoshop, Affinity and GIMP keep a history in the picture's XMP, with a line for each save, and the
//! last line is the answer. That's worth knowing when something is missing: exporting from an editor leaves out what the
//! editor doesn't know, such as the workflow of an AI image. `CreatorTool` isn't the answer, because that's the program
//! the picture was begun with. A PNG without a history may name its program in a `Software` text.
//!
//! It reads whatever is in a file, on the thread that decodes it, so it has to get along with anything: every length is
//! checked, and nothing is copied before it's known to be short.

/// The program and its version as the file says it, and whether that comes from a history of saves (`true`) or is only
/// the name of a program (`false`).
pub fn saved_by(bytes: &[u8]) -> Option<(String, bool)> {
    const PACKET: &str = "XML:com.adobe.xmp";
    if bytes.starts_with(b"\xff\xd8") {
        let xmp = String::from_utf8_lossy(jpeg_xmp(bytes)?);
        return Some((last_agent(&xmp)?, true));
    }
    let texts = crate::png_text::texts(bytes, &[PACKET, "Software"]);
    let text = |key| texts.iter().find(|(k, _)| k == key).map(|(_, text)| text);
    let last = text(PACKET).and_then(|xmp| last_agent(xmp));
    let other = || Some((tidy(text("Software")?)?, false));
    last.map(|program| (program, true)).or_else(other)
}

/// The XMP of a JPEG, which comes before the picture itself.
fn jpeg_xmp(bytes: &[u8]) -> Option<&[u8]> {
    const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    let mut rest = bytes.get(2..)?;
    loop {
        let marker = match rest {
            [0xff, 0xff, ..] => {
                rest = &rest[1..]; // filled up
                continue;
            }
            // The picture begins, or the file ends.
            [0xff, 0xd9 | 0xda, ..] => return None,
            [0xff, marker, ..] => *marker,
            _ => return None,
        };
        let long = u16::from_be_bytes([*rest.get(2)?, *rest.get(3)?]);
        let end = 2 + usize::from(long);
        let segment = rest.get(4..end)?;
        if let (0xe1, Some(xmp)) = (marker, segment.strip_prefix(XMP)) {
            return Some(xmp);
        }
        rest = &rest[end..];
    }
}

/// The program in the last line of the history that has one.
fn last_agent(xmp: &str) -> Option<String> {
    const AGENT: &str = "stEvt:softwareAgent";
    let (_, history) = xmp.split_once("<xmpMM:History")?;
    let (history, _) = history.split_once("</xmpMM:History>")?;
    let opens = |&(at, _): &(usize, &str)| !history[..at].ends_with('/');
    let (at, _) = history.rmatch_indices(AGENT).find(opens)?;
    let rest = history[at + AGENT.len()..].trim_start();
    // Either `stEvt:softwareAgent="…"` or `<stEvt:softwareAgent>…</stEvt:softwareAgent>`.
    let value = if let Some(text) = rest.strip_prefix('>') {
        text.split_once('<')?.0
    } else {
        let quoted = rest.strip_prefix('=')?.trim_start();
        let quote = quoted.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        quoted[1..].split_once(quote)?.0
    };
    tidy(value)
}

/// `None` for what can't be the name of a program.
fn tidy(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 200 || value.contains(char::is_control) {
        return None;
    }
    let mut value = value.to_string();
    for (code, letter) in [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&apos;", "'"),
        ("&amp;", "&"),
    ] {
        value = value.replace(code, letter);
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xmp(history: &str) -> String {
        format!(
            "<?xpacket begin='\u{feff}'?><x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF><rdf:Description \
             xmp:CreatorTool=\"Begun With This 1.0\"><xmpMM:History><rdf:Seq>{history}</rdf:Seq></xmpMM:History>\
             </rdf:Description></rdf:RDF></x:xmpmeta>"
        )
    }

    fn png(keyword: &str, text: &str) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut push = |kind: &[u8], data: &[u8]| {
            png.extend((data.len() as u32).to_be_bytes());
            png.extend([kind, data].concat());
            png.extend(crate::png_text::crc32(kind, data).to_be_bytes());
        };
        push(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
        push(
            b"iTXt",
            &[keyword.as_bytes(), b"\0\0\0\0\0", text.as_bytes()].concat(),
        );
        push(b"IEND", &[]);
        png
    }

    fn jpeg(xmp: &str) -> Vec<u8> {
        let segment = |marker: u8, body: &[u8]| {
            let mut s = vec![0xff, marker];
            s.extend((body.len() as u16 + 2).to_be_bytes());
            s.extend(body);
            s
        };
        let xmp = [&b"http://ns.adobe.com/xap/1.0/\0"[..], xmp.as_bytes()].concat();
        let exif = segment(0xe1, b"Exif\0\0nothing much");
        [
            vec![0xff, 0xd8],
            segment(0xe0, b"JFIF\0"),
            exif,
            vec![0xff],
            segment(0xe1, &xmp),
            vec![0xff, 0xda, 0, 2],
        ]
        .concat()
    }

    /// The way Affinity writes it, and the way Photoshop may.
    #[test]
    fn the_last_line_of_the_history_counts() {
        let affinity = "<rdf:li\n  stEvt:action=\"produced\"\n  stEvt:softwareAgent=\"Affinity Photo 2 2.6.5\"\n  \
             stEvt:when=\"2026-03-08T21:36:24-06:00\"/>";
        let photoshop = "<rdf:li rdf:parseType='Resource'><stEvt:action>saved</stEvt:action>\
             <stEvt:softwareAgent>Adobe Photoshop 25.0 (Macintosh) &amp; more</stEvt:softwareAgent></rdf:li>";
        let nobody = "<rdf:li stEvt:action=\"converted\"/>";
        for (history, last) in [
            (affinity.to_string(), "Affinity Photo 2 2.6.5"),
            (
                photoshop.to_string(),
                "Adobe Photoshop 25.0 (Macintosh) & more",
            ),
            (
                [affinity, photoshop].concat(),
                "Adobe Photoshop 25.0 (Macintosh) & more",
            ),
            (
                [photoshop, affinity, nobody].concat(),
                "Affinity Photo 2 2.6.5",
            ),
        ] {
            let packet = xmp(&history);
            let found = Some((last.to_string(), true));
            assert_eq!(saved_by(&png("XML:com.adobe.xmp", &packet)), found);
            assert_eq!(saved_by(&jpeg(&packet)), found);
        }
    }

    /// The program it was begun with isn't the one that saved it.
    #[test]
    fn without_a_history_nothing_is_claimed() {
        assert_eq!(saved_by(&png("XML:com.adobe.xmp", &xmp(""))), None);
        assert_eq!(saved_by(&jpeg(&xmp(""))), None);
        assert_eq!(saved_by(&png("Comment", "Affinity")), None);
        let software = saved_by(&png("Software", " Matplotlib version 3.9 "));
        assert_eq!(software, Some(("Matplotlib version 3.9".into(), false)));
        for odd in ["", "  ", "two\nlines", &"x".repeat(201)] {
            assert_eq!(saved_by(&png("Software", odd)), None, "{odd:?}");
        }
        for other in [
            &b""[..],
            b"\xff\xd8",
            b"\xff\xd8\xff",
            b"\xff\xd8\xff\xe1\0",
            b"GIF89a",
        ] {
            assert_eq!(saved_by(other), None);
        }
    }

    /// Cut off anywhere, or with any byte changed: an answer or none, and no crash.
    #[test]
    fn a_broken_file_is_only_a_file_that_says_nothing() {
        let line = "<rdf:li stEvt:softwareAgent='Caf\u{e9} 1'/><rdf:li><stEvt:softwareAgent>\u{304b}</stEvt:softwareAgent>";
        for whole in [png("XML:com.adobe.xmp", &xmp(line)), jpeg(&xmp(line))] {
            assert!(saved_by(&whole).is_some());
            for at in 0..whole.len() {
                let _ = saved_by(&whole[..at]);
                for byte in [0, b'<', b'"', b'=', 0xff] {
                    let mut odd = whole.clone();
                    odd[at] = byte;
                    let _ = saved_by(&odd);
                }
            }
        }
    }
}
