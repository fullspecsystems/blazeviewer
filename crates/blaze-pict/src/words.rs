//! Text as the old Mac stored it: a byte a letter, in Mac Roman, and fonts by number.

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

/// A run of text's bytes as words. What isn't a letter, such as the end of a line, becomes a space.
pub(crate) fn from_mac_roman(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&byte| match byte {
            0..=31 | 127 => ' ',
            32..=126 => byte as char,
            _ => UPPER[usize::from(byte) - 128],
        })
        .collect()
}

/// The name of a font by the number the first Macs gave it. Newer pictures say the name themselves.
pub(crate) fn font_by_number(number: i16) -> &'static str {
    match number {
        0 => "Chicago",
        1 | 3 => "Geneva",
        2 => "New York",
        4 => "Monaco",
        5 => "Venice",
        6 => "London",
        7 => "Athens",
        8 => "San Francisco",
        9 => "Toronto",
        11 => "Cairo",
        12 => "Los Angeles",
        13 => "Zapf Dingbats",
        14 => "Bookman",
        15 => "Helvetica Narrow",
        16 => "Palatino",
        18 => "Zapf Chancery",
        20 => "Times",
        21 => "Helvetica",
        22 => "Courier",
        23 => "Symbol",
        33 => "Avant Garde",
        34 => "New Century Schoolbook",
        _ => "",
    }
}
