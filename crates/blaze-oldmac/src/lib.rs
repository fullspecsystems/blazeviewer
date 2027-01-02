//! **What an old Mac knew about a file**, for the readers of its formats: StuffIt archives (task #423), and disks and
//! other archives after them.
//!
//! A file on a classic Mac had no ending to say what it was. It had a *type* of four letters, `PICT` or `TEXT`, and the
//! four letters of the program that made it. Its name was up to 31 bytes of Mac Roman, in which `/` is a letter like any
//! other, and its dates were seconds since the first day of 1904. Archives and disks of that time carry all of it, so a
//! file in one of them can be shown as what it is without a look into it.
//!
//! Pure: no I/O, no unsafe code, no dependencies.

#![forbid(unsafe_code)]

/// What the bytes from 128 up are in Mac Roman.
const UPPER: [char; 128] = [
    'Ä', 'Å', 'Ç', 'É', 'Ñ', 'Ö', 'Ü', 'á', 'à', 'â', 'ä', 'ã', 'å', 'ç', 'é', 'è', //
    'ê', 'ë', 'í', 'ì', 'î', 'ï', 'ñ', 'ó', 'ò', 'ô', 'ö', 'õ', 'ú', 'ù', 'û', 'ü', //
    '†', '°', '¢', '£', '§', '•', '¶', 'ß', '®', '©', '™', '´', '¨', '≠', 'Æ', 'Ø', //
    '∞', '±', '≤', '≥', '¥', 'µ', '∂', '∑', '∏', 'π', '∫', 'ª', 'º', 'Ω', 'æ', 'ø', //
    '¿', '¡', '¬', '√', 'ƒ', '≈', '∆', '«', '»', '…', '\u{A0}', 'À', 'Ã', 'Õ', 'Œ', 'œ', //
    '–', '—', '“', '”', '‘', '’', '÷', '◊', 'ÿ', 'Ÿ', '⁄', '€', '‹', '›', 'ﬁ', 'ﬂ', //
    '‡', '·', '‚', '„', '‰', 'Â', 'Ê', 'Á', 'Ë', 'È', 'Í', 'Î', 'Ï', 'Ì', 'Ó', 'Ô', //
    '\u{F8FF}', 'Ò', 'Ú', 'Û', 'Ù', 'ı', 'ˆ', '˜', '¯', '˘', '˙', '˚', '¸', '˝', '˛', 'ˇ',
];

/// A file's name from Mac Roman, as it was. What can't be part of a name that's shown, a control character, becomes a
/// space. A `/` or a `:` in it stays: whoever makes a path of names has to mind that, and nobody here does.
pub fn name_from_mac_roman(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&byte| match byte {
            0..=31 | 127 => ' ',
            32..=126 => byte as char,
            _ => UPPER[usize::from(byte) - 128],
        })
        .collect()
}

/// The ending that files of a type have today, for the types of what Blaze shows or opens: `PICT` is `pict`, `MooV` is
/// `mov`. `None` for a type that isn't in the table, which is most of them: programs, fonts, a program's own documents.
///
/// The table is for a file whose name has no ending, or one that says nothing. A name that has a telling ending goes by
/// that, as the type was often left as it was when a file got a new use.
pub fn ending_of_type(kind: [u8; 4]) -> Option<&'static str> {
    Some(match &kind {
        // Pictures.
        b"PICT" => "pict",
        b"JPEG" | b"JFIF" | b"JPG " => "jpg",
        b"GIFf" | b"GIF " => "gif",
        b"PNGf" | b"PNG " => "png",
        b"TIFF" | b"TIF " => "tiff",
        b"BMPf" | b"BMP " | b"BMPp" => "bmp",
        b"8BPS" => "psd",
        b"TPIC" => "tga",
        b"PDF " => "pdf",
        // Texts: plain ones, and SimpleText's pages that can't be changed.
        b"TEXT" | b"ttro" => "txt",
        // Films.
        b"MooV" => "mov",
        b"MPEG" | b"MPG " | b"M1V " => "mpg",
        b"VfW " | b"AVI " => "avi",
        b"mpg4" | b"M4V " => "mp4",
        // Sound.
        b"AIFF" => "aiff",
        b"AIFC" => "aifc",
        b"WAVE" | b".WAV" => "wav",
        b"MPG3" | b"Mp3 " | b"MP3 " | b"SwaT" => "mp3",
        b"ULAW" => "au",
        // What opens like a folder.
        b"ZIP " => "zip",
        b"SIT!" | b"SITD" | b"SIT5" => "sit",
        b"TARF" => "tar",
        _ => return None,
    })
}

/// Seconds between the first day of 1904, from which a Mac counted, and the first day of 1970, from which Unix does.
pub const FROM_1904_TO_1970: i64 = 2_082_844_800;

/// A Mac's date as seconds since 1970. It was the time on the Mac's own clock, with no word on where in the world that
/// was. `None` for nought, which is "never set".
pub fn unix_time(mac_seconds: u32) -> Option<i64> {
    (mac_seconds != 0).then(|| i64::from(mac_seconds) - FROM_1904_TO_1970)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_from_mac_roman_as_they_were() {
        assert_eq!(name_from_mac_roman(b"Read Me"), "Read Me");
        assert_eq!(
            name_from_mac_roman(&[0x8E, b't', 0x8E, b' ', 0xD2, b'a', 0xD3]),
            "été “a”"
        );
        // A slash and a colon are letters here. A return isn't.
        assert_eq!(
            name_from_mac_roman(b"4/5 of it: notes\r"),
            "4/5 of it: notes "
        );
        // Every byte is some letter: nothing is dropped, and nothing panics.
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(name_from_mac_roman(&all).chars().count(), 256);
    }

    #[test]
    fn a_type_says_what_ending_the_file_would_have_today() {
        for (kind, ending) in [
            (b"PICT", "pict"),
            (b"TEXT", "txt"),
            (b"MooV", "mov"),
            (b"JPEG", "jpg"),
            (b"GIFf", "gif"),
        ] {
            assert_eq!(ending_of_type(*kind), Some(ending));
        }
        // Types are four bytes exactly, with their capitals and their spaces.
        assert_eq!(ending_of_type(*b"pict"), None);
        assert_eq!(ending_of_type(*b"PDF "), Some("pdf"));
        assert_eq!(ending_of_type(*b"APPL"), None);
        assert_eq!(ending_of_type([0; 4]), None);
    }

    #[test]
    fn dates_count_from_1904() {
        assert_eq!(unix_time(0), None);
        assert_eq!(unix_time(2_082_844_800), Some(0));
        // The first of January 1995, at midnight.
        assert_eq!(unix_time(2_871_763_200), Some(788_918_400));
    }
}
