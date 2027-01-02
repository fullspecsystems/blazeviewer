//! Is it text, and in which encoding? Its first block answers that: the one that the first screen needs anyway.
//!
//! An encoding is a guess, unless the file begins with a mark. So the answer is shown, and somebody who knows better can choose.

use encoding_rs as rs;

use super::rows::{Pairs, Unit};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Windows1252,
    MacRoman,
    /// The first IBM PC's letters, with the lines and blocks that DOS programs drew with.
    Cp437,
    Windows1250,
    Windows1251,
    Koi8R,
    Windows1253,
    Windows1254,
    Windows1255,
    Windows1256,
    ShiftJis,
    EucJp,
    Gb18030,
    Big5,
    EucKr,
}

/// CP437 from 0x80 on.
const DOS: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
/// What DOS drew for the characters below the space, from 1 on.
const DOS_LOW: &str = "☺☻♥♦♣♠•◘○◙♂♀♪♫☼►◄↕‼¶§▬↨↑↓→←∟↔▲▼";

impl Encoding {
    /// In the order a menu lists them.
    pub const ALL: [Encoding; 18] = [
        Encoding::Utf8,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
        Encoding::Windows1252,
        Encoding::MacRoman,
        Encoding::Cp437,
        Encoding::Windows1250,
        Encoding::Windows1251,
        Encoding::Koi8R,
        Encoding::Windows1253,
        Encoding::Windows1254,
        Encoding::Windows1255,
        Encoding::Windows1256,
        Encoding::ShiftJis,
        Encoding::EucJp,
        Encoding::Gb18030,
        Encoding::Big5,
        Encoding::EucKr,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf16Le => "UTF-16 LE",
            Encoding::Utf16Be => "UTF-16 BE",
            Encoding::Windows1252 => "Western (Windows)",
            Encoding::MacRoman => "Western (Mac OS Roman)",
            Encoding::Cp437 => "Western (DOS)",
            Encoding::Windows1250 => "Central European (Windows)",
            Encoding::Windows1251 => "Cyrillic (Windows)",
            Encoding::Koi8R => "Cyrillic (KOI8-R)",
            Encoding::Windows1253 => "Greek (Windows)",
            Encoding::Windows1254 => "Turkish (Windows)",
            Encoding::Windows1255 => "Hebrew (Windows)",
            Encoding::Windows1256 => "Arabic (Windows)",
            Encoding::ShiftJis => "Japanese (Shift JIS)",
            Encoding::EucJp => "Japanese (EUC)",
            Encoding::Gb18030 => "Simplified Chinese (GB 18030)",
            Encoding::Big5 => "Traditional Chinese (Big5)",
            Encoding::EucKr => "Korean (EUC)",
        }
    }

    pub fn unit(self) -> Unit {
        match self {
            Encoding::Utf16Le => Unit::Utf16Le,
            Encoding::Utf16Be => Unit::Utf16Be,
            Encoding::ShiftJis => Unit::Mixed(Pairs::Jis),
            Encoding::Gb18030 => Unit::Mixed(Pairs::Gb),
            Encoding::EucJp => Unit::Mixed(Pairs::EucJp),
            Encoding::Big5 | Encoding::EucKr => Unit::Mixed(Pairs::Two),
            _ => Unit::Byte,
        }
    }

    fn table(self) -> Option<&'static rs::Encoding> {
        Some(match self {
            Encoding::Utf8 | Encoding::Utf16Le | Encoding::Utf16Be | Encoding::Cp437 => {
                return None
            }
            Encoding::Windows1252 => rs::WINDOWS_1252,
            Encoding::MacRoman => rs::MACINTOSH,
            Encoding::Windows1250 => rs::WINDOWS_1250,
            Encoding::Windows1251 => rs::WINDOWS_1251,
            Encoding::Koi8R => rs::KOI8_U,
            Encoding::Windows1253 => rs::WINDOWS_1253,
            Encoding::Windows1254 => rs::WINDOWS_1254,
            Encoding::Windows1255 => rs::WINDOWS_1255,
            Encoding::Windows1256 => rs::WINDOWS_1256,
            Encoding::ShiftJis => rs::SHIFT_JIS,
            Encoding::EucJp => rs::EUC_JP,
            Encoding::Gb18030 => rs::GB18030,
            Encoding::Big5 => rs::BIG5,
            Encoding::EucKr => rs::EUC_KR,
        })
    }

    fn of_table(table: &'static rs::Encoding) -> Option<Encoding> {
        match table.name() {
            "GBK" => Some(Encoding::Gb18030),
            "windows-874" | "IBM866" => None,
            // The ISO ones are nearly the same as these, and far rarer.
            "ISO-8859-2" => Some(Encoding::Windows1250),
            "ISO-8859-5" => Some(Encoding::Windows1251),
            "ISO-8859-7" => Some(Encoding::Windows1253),
            "ISO-8859-8" | "ISO-8859-8-I" => Some(Encoding::Windows1255),
            "ISO-8859-6" => Some(Encoding::Windows1256),
            _ => Encoding::ALL.into_iter().find(|e| e.table() == Some(table)),
        }
    }

    /// How many bytes the sign at the beginning of `bytes` takes. At least 1, and never more than there are.
    fn width(self, bytes: &[u8]) -> usize {
        let first = bytes[0];
        let next = bytes.get(1).copied().unwrap_or(0);
        let wide = match self {
            Encoding::Utf8 => return utf8_width(bytes),
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let high = bytes.get(usize::from(self == Encoding::Utf16Le)).copied();
                let low = bytes
                    .get(2 + usize::from(self == Encoding::Utf16Le))
                    .copied();
                let pair = matches!(high, Some(0xD8..=0xDB)) && matches!(low, Some(0xDC..=0xDF));
                if pair {
                    4
                } else {
                    2
                }
            }
            Encoding::ShiftJis => match first {
                0x81..=0x9F | 0xE0..=0xFC if next >= 0x40 => 2,
                _ => 1,
            },
            Encoding::EucJp => match first {
                0x8F if next >= 0xA1 => 3,
                0x8E | 0xA1..=0xFE if next >= 0xA1 => 2,
                _ => 1,
            },
            Encoding::Gb18030 => match (first, next) {
                (0x81..=0xFE, 0x30..=0x39) => 4,
                (0x81..=0xFE, 0x40..) => 2,
                _ => 1,
            },
            Encoding::Big5 | Encoding::EucKr => match first {
                0x81..=0xFE if next >= 0x40 => 2,
                _ => 1,
            },
            _ => 1,
        };
        wide.min(bytes.len())
    }

    /// Every sign of `bytes` in turn: where it begins, how many bytes it takes, and what it is. One that can't be read comes as `\u{FFFD}`.
    pub fn each(self, bytes: &[u8], mut sign: impl FnMut(usize, usize, &str)) {
        let mut at = 0;
        let mut small = [0; 4];
        while at < bytes.len() {
            let rest = &bytes[at..];
            let wide = self.width(rest);
            let it = &rest[..wide];
            match self {
                Encoding::Utf8 => sign(at, wide, std::str::from_utf8(it).unwrap_or("\u{FFFD}")),
                Encoding::Utf16Le | Encoding::Utf16Be => {
                    let units = it.chunks_exact(2).map(|p| match self {
                        Encoding::Utf16Le => u16::from_le_bytes([p[0], p[1]]),
                        _ => u16::from_be_bytes([p[0], p[1]]),
                    });
                    let c = char::decode_utf16(units).next().and_then(Result::ok);
                    let c = c.unwrap_or('\u{FFFD}');
                    sign(at, wide, c.encode_utf8(&mut small));
                }
                _ if it[0] < 0x80 && wide == 1 => {
                    sign(at, 1, char::from(it[0]).encode_utf8(&mut small));
                }
                Encoding::Cp437 => {
                    let c = dos(it[0]);
                    sign(at, 1, c.encode_utf8(&mut small));
                }
                _ => {
                    let table = self.table().unwrap_or(rs::WINDOWS_1252);
                    let (text, _) = table.decode_without_bom_handling(it);
                    sign(at, wide, &text);
                }
            }
            at += wide;
        }
    }

    /// This text as its bytes. `None`: it has a letter that the encoding doesn't.
    pub fn encode(self, text: &str) -> Option<Vec<u8>> {
        match self {
            Encoding::Utf8 => Some(text.as_bytes().to_vec()),
            Encoding::Utf16Le => Some(text.encode_utf16().flat_map(u16::to_le_bytes).collect()),
            Encoding::Utf16Be => Some(text.encode_utf16().flat_map(u16::to_be_bytes).collect()),
            Encoding::Cp437 => text
                .chars()
                .map(|c| match c.is_ascii() {
                    true => Some(c as u8),
                    false => (0x80..=0xFF).find(|b| dos(*b) == c),
                })
                .collect(),
            _ => {
                let (bytes, _, lost) = self.table()?.encode(text);
                (!lost).then(|| bytes.into_owned())
            }
        }
    }

    /// All of it as text.
    pub fn decode(self, bytes: &[u8]) -> String {
        if self == Encoding::Utf8 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut all = String::with_capacity(bytes.len());
        self.each(bytes, |_, _, sign| all.push_str(sign));
        all
    }
}

fn dos(byte: u8) -> char {
    static HIGH: std::sync::OnceLock<Vec<char>> = std::sync::OnceLock::new();
    HIGH.get_or_init(|| DOS.chars().collect())[usize::from(byte - 0x80)]
}

/// What DOS drew for a control character. 0 and 32 to 126 aren't ones.
pub fn dos_low(byte: u8) -> Option<char> {
    match byte {
        1..=31 => DOS_LOW.chars().nth(usize::from(byte) - 1),
        127 => Some('⌂'),
        _ => None,
    }
}

/// A whole sign, or as much of a broken one as can't be another's beginning.
fn utf8_width(bytes: &[u8]) -> usize {
    let wide = match bytes[0] {
        0..=0x7F => return 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return 1,
    };
    let it = &bytes[..wide.min(bytes.len())];
    match std::str::from_utf8(it) {
        Ok(_) => it.len(),
        Err(e) => e.error_len().unwrap_or(it.len()).max(1),
    }
}

/// What a look into a file's beginning says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sniffed {
    /// Text, and where it begins: after the mark that some files have there.
    Text(Encoding, u64),
    /// Something else that Blaze may know.
    Known(Known),
    Binary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Known {
    Pdf,
    /// An MPEG transport stream, which shares `.ts` and `.mts` with TypeScript.
    TransportStream,
}

/// `whole`: this is all of the file, and not only its beginning.
pub fn sniff(sample: &[u8], whole: bool) -> Sniffed {
    for (mark, encoding) in [
        (&[0xEF, 0xBB, 0xBF][..], Encoding::Utf8),
        (&[0xFF, 0xFE], Encoding::Utf16Le),
        (&[0xFE, 0xFF], Encoding::Utf16Be),
    ] {
        if sample.starts_with(mark) {
            return Sniffed::Text(encoding, mark.len() as u64);
        }
    }
    if sample.starts_with(b"%PDF-") {
        return Sniffed::Known(Known::Pdf);
    }
    if is_transport_stream(sample) {
        return Sniffed::Known(Known::TransportStream);
    }
    if sample.contains(&0) {
        return match utf16_without_a_mark(sample) {
            Some(encoding) => Sniffed::Text(encoding, 0),
            None => Sniffed::Binary,
        };
    }
    // Those that a text may have: tab, line breaks, form feed, backspace, and ESC, which begins a colour. 1A is how CP/M and DOS ended a file.
    let odd = |b: &&u8| matches!(**b, 1..=7 | 11 | 14..=25 | 28..=31 | 127);
    let odd = sample.iter().filter(odd).count();
    let drawn = draws_boxes(sample);
    if odd * if drawn { 8 } else { 40 } > sample.len() {
        return Sniffed::Binary;
    }
    match std::str::from_utf8(sample) {
        Ok(_) => return Sniffed::Text(Encoding::Utf8, 0),
        // Only the last sign is cut off.
        Err(e) if e.error_len().is_none() && !whole => return Sniffed::Text(Encoding::Utf8, 0),
        Err(_) => {}
    }
    if mostly_utf8(sample) {
        return Sniffed::Text(Encoding::Utf8, 0);
    }
    if drawn {
        return Sniffed::Text(Encoding::Cp437, 0);
    }
    Sniffed::Text(old_encoding(sample, whole), 0)
}

/// 0x47 begins every packet. They're 188 bytes long, 192 with a time in front, or 204 with a checksum, and a recording can begin
/// inside one.
pub fn is_transport_stream(sample: &[u8]) -> bool {
    const PACKETS: usize = 5;
    [188, 192, 204].into_iter().any(|size| {
        sample.len() >= size * PACKETS
            && (0..size).any(|from| {
                let mut syncs = sample[from..].iter().step_by(size);
                syncs.len() >= PACKETS - 1
                    && syncs.all(|&b| b == 0x47)
                    && sample[from..]
                        .iter()
                        .take(size)
                        .any(|b| *b >= 0x80 || *b < 9)
            })
    })
}

/// In western text every other byte is 0.
fn utf16_without_a_mark(sample: &[u8]) -> Option<Encoding> {
    let pairs = sample.len() / 2;
    let zeros = |side: usize| {
        sample
            .iter()
            .skip(side)
            .step_by(2)
            .filter(|b| **b == 0)
            .count()
    };
    let (even, odd) = (zeros(0), zeros(1));
    let much = |n: usize| n * 10 >= pairs * 6;
    let none = |n: usize| n * 50 <= pairs;
    let encoding = match () {
        () if much(odd) && none(even) => Encoding::Utf16Le,
        () if much(even) && none(odd) => Encoding::Utf16Be,
        () => return None,
    };
    let mut wrong = 0;
    encoding.each(&sample[..pairs * 2], |_, _, sign| {
        let c = sign.chars().next().unwrap_or('\0');
        wrong += usize::from(c == '\u{FFFD}' || c < ' ' && !"\t\n\r\u{c}".contains(c));
    });
    (wrong * 50 <= pairs).then_some(encoding)
}

/// A few bytes are broken in a text that's UTF-8 otherwise.
fn mostly_utf8(sample: &[u8]) -> bool {
    let (mut good, mut bad) = (0, 0);
    for part in sample.utf8_chunks() {
        good += part.valid().chars().filter(|c| !c.is_ascii()).count();
        bad += usize::from(!part.invalid().is_empty());
    }
    good > bad * 4
}

/// Lines and blocks in rows, as in NFO files. Nobody writes four capital letters with an accent in a row out of these few, and in Chinese,
/// Japanese and Korean it happens now and then, but not with a fifth of all signs.
fn draws_boxes(sample: &[u8]) -> bool {
    let draws = |b: u8| matches!(b, 0xB0..=0xB3 | 0xBA | 0xC4 | 0xCD | 0xDB..=0xDF | 0xFE);
    let runs = sample.chunk_by(|a, b| draws(*a) && draws(*b));
    let drawn = runs.filter(|run| run.len() >= 4).map(<[u8]>::len);
    let high = sample.iter().filter(|b| **b >= 0x80).count();
    drawn.sum::<usize>() * 5 > high
}

/// Firefox's guess, except for the two old encodings that no web page ever had.
fn old_encoding(sample: &[u8], whole: bool) -> Encoding {
    let high = sample.iter().filter(|b| **b >= 0x80).count();
    let of_latin = [Encoding::Windows1252, Encoding::MacRoman, Encoding::Cp437];
    let scores = of_latin.map(|e| how_it_reads(e, sample));
    // The first of two that are equal.
    let best = (0..3).rev().max_by_key(|&i| scores[i]).unwrap_or(0);
    // Here and there a letter with an accent, and they all make sense: a western language.
    if high * 5 < sample.len() && scores[best] >= high as i64 {
        return of_latin[best];
    }
    let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    detector.feed(sample, whole);
    let guess = detector.guess(None, chardetng::Utf8Detection::Deny);
    match Encoding::of_table(guess) {
        Some(Encoding::Windows1252) => of_latin[best],
        Some(encoding) => encoding,
        None if high == 0 => Encoding::Utf8,
        None => of_latin[best],
    }
}

/// How much sense the signs above ASCII make where they are.
fn how_it_reads(encoding: Encoding, sample: &[u8]) -> i64 {
    let text: Vec<char> = sample.iter().map(|&b| sign(encoding, b)).collect();
    let mut score = 0;
    for (i, &c) in text.iter().enumerate().filter(|(_, c)| !c.is_ascii()) {
        let before = i.checked_sub(1).map_or(' ', |i| text[i]);
        let after = text.get(i + 1).copied().unwrap_or(' ');
        let (left, right) = (before.is_alphabetic(), after.is_alphabetic());
        score += match c {
            'é' | 'è' | 'à' | 'ä' | 'ö' | 'ü' | 'ß' | 'ñ' | 'ç' | 'á' | 'í' | 'ó' | 'ú' | 'ê'
            | 'â' | 'î' | 'ô' | 'û' | 'å' | 'ø' | 'æ' | 'ï' | 'ë' | 'ã' | 'õ' | 'ù' | 'ò' | 'ì'
                if left && !before.is_uppercase() || right && !after.is_uppercase() =>
            {
                3
            }
            'œ' | 'ý' | 'ÿ' | 'ð' | 'þ' | 'š' | 'ž' if left && right => 1,
            '’' if left => 3,
            '“' | '‘' | '„' if !left && (right || after.is_numeric()) => 3,
            '”' | '’' if !before.is_whitespace() && !right => 3,
            '–' | '—' | '…' if left == right || before.is_numeric() => 2,
            '€' | '£' | '¥' if after.is_numeric() || before.is_numeric() || before == ' ' => 3,
            '°' | '²' | '³' | '½' | '¼' if before.is_numeric() || before == ' ' => 2,
            '©' | '®' | '™' | '§' | '«' | '»' | '·' | '•' | '±' | '×' | 'µ' | '\u{a0}' => {
                1
            }
            '¿' | '¡' if !left && right => 2,
            c if c.is_uppercase() && !(left && before.is_lowercase()) && right => 2,
            c if c.is_alphabetic() => -1,
            _ => -2,
        };
    }
    score
}

fn sign(encoding: Encoding, byte: u8) -> char {
    match encoding {
        _ if byte < 0x80 => char::from(byte),
        Encoding::Cp437 => dos(byte),
        _ => {
            let table = encoding.table().unwrap_or(rs::WINDOWS_1252);
            let it = [byte];
            let (text, _) = table.decode_without_bom_handling(&it);
            text.chars().next().unwrap_or('\u{FFFD}')
        }
    }
}

#[cfg(test)]
#[path = "encoding_tests.rs"]
mod tests;
