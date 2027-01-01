//! **SAUCE**: the 128-byte record at the end of many scene files, with title, artist, group,
//! size, font and flags, and the comment block before it. Both are kept out of the picture.
//! Either may be missing or wrong, so nothing here is trusted for a size without a check.
//!
//! The layout is ACiD's, <https://github.com/radman1/sauce>.

use crate::cp437;

/// A record's length.
const RECORD: usize = 128;
/// A comment line's length.
const LINE: usize = 64;

/// What a file says about itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sauce {
    pub title: String,
    pub author: String,
    pub group: String,
    /// When it was made, if the eight digits are a date.
    pub date: Option<Date>,
    /// 1 is text (ANSI and ASCII), 5 BinaryText, 6 XBIN.
    pub data_type: u8,
    pub file_type: u8,
    /// Four numbers whose meaning depends on the type. For text: columns and rows.
    pub tinfo: [u16; 4],
    /// Bit 0 iCE colours, bits 1 and 2 spacing, bits 3 and 4 aspect.
    pub flags: u8,
    /// The font's name, such as `IBM VGA` or `Amiga Topaz 2+`. Often empty.
    pub font: String,
    /// The comment block's lines.
    pub comments: Vec<String>,
}

/// A day, as written. Month and day are 0 where the file left them out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

/// Text, which ANSI and ASCII art are.
pub const CHARACTER: u8 = 1;
pub const BINARY_TEXT: u8 = 5;
pub const XBIN: u8 = 6;

impl Sauce {
    /// Whether the flags mean anything: they belong to text and BinaryText. Some XBIN files
    /// set them too, so those count.
    fn has_flags(&self) -> bool {
        match self.data_type {
            CHARACTER => self.file_type <= 2,
            BINARY_TEXT | XBIN => true,
            _ => false,
        }
    }

    /// The columns the file says it has, if it says.
    pub fn columns(&self) -> Option<u32> {
        let columns = match self.data_type {
            CHARACTER if self.file_type <= 2 => self.tinfo[0] as u32,
            // A BinaryText keeps half its width where others keep their kind.
            BINARY_TEXT => self.file_type as u32 * 2,
            XBIN => self.tinfo[0] as u32,
            _ => 0,
        };
        (columns > 0).then_some(columns)
    }

    /// The rows the file says it has. Often wrong, so only for Details.
    pub fn rows(&self) -> Option<u32> {
        let rows = match self.data_type {
            CHARACTER if self.file_type <= 2 => self.tinfo[1] as u32,
            XBIN => self.tinfo[1] as u32,
            _ => 0,
        };
        (rows > 0).then_some(rows)
    }

    /// iCE colours: the blink bit means a bright background.
    pub fn ice(&self) -> bool {
        self.has_flags() && self.flags & 1 != 0
    }

    /// Whether cells are 9 pixels wide (`true`) or 8, if the file says. Both bits set is invalid
    /// and counts as not said.
    pub fn nine(&self) -> Option<bool> {
        match (self.flags >> 1) & 3 {
            1 if self.has_flags() => Some(false),
            2 if self.has_flags() => Some(true),
            _ => None,
        }
    }

    /// Whether it's meant for a DOS screen's tall pixels (`true`) or for square ones, if the
    /// file says.
    pub fn dos_aspect(&self) -> Option<bool> {
        match (self.flags >> 3) & 3 {
            1 if self.has_flags() => Some(true),
            2 if self.has_flags() => Some(false),
            _ => None,
        }
    }
}

/// The record at the end of `bytes`, and where the artwork ends: at the comment block, at the
/// record, or at the end when there's none. The end-of-file byte before it isn't taken off,
/// because a BinaryText may end in that byte: each reader decides.
pub fn find(bytes: &[u8]) -> (Option<Sauce>, usize) {
    let Some(at) = bytes.len().checked_sub(RECORD) else {
        return (None, bytes.len());
    };
    let record = &bytes[at..];
    if &record[..5] != b"SAUCE" {
        return (None, bytes.len());
    }
    let word = |i: usize| u16::from_le_bytes([record[i], record[i + 1]]);
    let mut sauce = Sauce {
        title: text(&record[7..42]),
        author: text(&record[42..62]),
        group: text(&record[62..82]),
        date: date(&record[82..90]),
        data_type: record[94],
        file_type: record[95],
        tinfo: [word(96), word(98), word(100), word(102)],
        flags: record[105],
        font: text(record[106..128].split(|&b| b == 0).next().unwrap_or(&[])),
        comments: Vec::new(),
    };
    // The block is only believed when it's where the count says, under its own name.
    let lines = record[104] as usize;
    let mut end = at;
    if let Some(block) = at.checked_sub(5 + lines * LINE).filter(|_| lines > 0) {
        if &bytes[block..block + 5] == b"COMNT" {
            sauce.comments = bytes[block + 5..at].chunks(LINE).map(text).collect();
            end = block;
        }
    }
    (Some(sauce), end)
}

/// A field's text without the blanks and zeros that pad it.
fn text(field: &[u8]) -> String {
    let used = field
        .iter()
        .rposition(|&b| b != b' ' && b != 0)
        .map_or(0, |last| last + 1);
    field[..used].iter().map(|&b| cp437::to_char(b)).collect()
}

/// `CCYYMMDD`. A year is needed, month and day may be blank.
fn date(field: &[u8]) -> Option<Date> {
    let number = |digits: &[u8]| {
        digits.iter().try_fold(0u16, |n, &d| {
            d.is_ascii_digit().then(|| n * 10 + (d - b'0') as u16)
        })
    };
    let year = number(&field[..4]).filter(|&y| y > 0)?;
    let part = |digits: &[u8], most: u16| {
        number(digits)
            .filter(|n| (1..=most).contains(n))
            .unwrap_or(0) as u8
    };
    Some(Date {
        year,
        month: part(&field[4..6], 12),
        day: part(&field[6..8], 31),
    })
}

/// A record for tests, and for whoever needs a made-up file: everything else in this crate makes
/// its test files with it.
#[doc(hidden)]
pub fn record(data_type: u8, file_type: u8, tinfo: [u16; 2], flags: u8, font: &str) -> Vec<u8> {
    let mut r = vec![b' '; RECORD];
    r[..7].copy_from_slice(b"SAUCE00");
    r[82..90].copy_from_slice(b"20270101");
    r[90..106].fill(0);
    r[94] = data_type;
    r[95] = file_type;
    r[96..98].copy_from_slice(&tinfo[0].to_le_bytes());
    r[98..100].copy_from_slice(&tinfo[1].to_le_bytes());
    r[105] = flags;
    r[106..128].fill(0);
    r[106..106 + font.len()].copy_from_slice(font.as_bytes());
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(title: &str, author: &str, group: &str, date: &str) -> Vec<u8> {
        let mut r = record(CHARACTER, 1, [80, 25], 0, "IBM VGA");
        r[7..7 + title.len()].copy_from_slice(title.as_bytes());
        r[42..42 + author.len()].copy_from_slice(author.as_bytes());
        r[62..62 + group.len()].copy_from_slice(group.as_bytes());
        r[82..90].copy_from_slice(date.as_bytes());
        r
    }

    #[test]
    fn a_record_says_title_artist_group_size_and_font() {
        let mut file = b"art\x1a".to_vec();
        file.extend(named("Skull", "Someone", "A Group", "19960901"));
        let (sauce, end) = find(&file);
        let sauce = sauce.unwrap();
        assert_eq!(sauce.title, "Skull");
        assert_eq!(sauce.author, "Someone");
        assert_eq!(sauce.group, "A Group");
        assert_eq!(
            sauce.date,
            Some(Date {
                year: 1996,
                month: 9,
                day: 1
            })
        );
        assert_eq!((sauce.columns(), sauce.rows()), (Some(80), Some(25)));
        assert_eq!(sauce.font, "IBM VGA");
        // The end-of-file byte is the reader's to take off.
        assert_eq!(&file[..end], b"art\x1a");
    }

    #[test]
    fn the_comment_block_is_read_and_kept_out_of_the_picture() {
        let mut file = b"art\x1a".to_vec();
        file.extend(b"COMNT");
        for line in ["first line", "second"] {
            let mut l = [b' '; LINE];
            l[..line.len()].copy_from_slice(line.as_bytes());
            file.extend(l);
        }
        let mut r = named("", "", "", "20190724");
        r[104] = 2;
        file.extend(r);
        let (sauce, end) = find(&file);
        assert_eq!(sauce.unwrap().comments, ["first line", "second"]);
        assert_eq!(&file[..end], b"art\x1a");
    }

    /// A count of comments with no block where it should be: the count is wrong, and whatever
    /// is there stays part of the picture.
    #[test]
    fn a_comment_count_without_its_block_is_not_believed() {
        for body in [&b"x"[..], &[b'y'; 400][..]] {
            let mut file = body.to_vec();
            let mut r = named("", "", "", "20190724");
            r[104] = 4;
            file.extend(r);
            let (sauce, end) = find(&file);
            assert!(sauce.unwrap().comments.is_empty());
            assert_eq!(end, body.len());
        }
    }

    #[test]
    fn a_file_without_a_record_is_all_picture() {
        for file in [&b""[..], b"short", &[b'x'; 128], &[b'x'; 500]] {
            assert_eq!(find(file), (None, file.len()));
        }
    }

    #[test]
    fn the_flags_say_ice_spacing_and_aspect_each_by_itself() {
        let with = |flags: u8| {
            let file = record(CHARACTER, 1, [80, 25], flags, "");
            find(&file).0.unwrap()
        };
        assert!(!with(0).ice());
        assert!(with(1).ice());
        assert_eq!(with(0).nine(), None);
        assert_eq!(with(0b010).nine(), Some(false));
        assert_eq!(with(0b100).nine(), Some(true));
        assert_eq!(with(0b110).nine(), None);
        assert_eq!(with(0).dos_aspect(), None);
        assert_eq!(with(0b01000).dos_aspect(), Some(true));
        assert_eq!(with(0b10000).dos_aspect(), Some(false));
        assert_eq!(with(0b11000).dos_aspect(), None);
        // 8 pixels and a DOS screen: the two don't depend on each other.
        let both = with(0b01010);
        assert_eq!((both.nine(), both.dos_aspect()), (Some(false), Some(true)));
    }

    /// A picture's or a song's record has no columns and no flags to follow.
    #[test]
    fn other_kinds_of_record_say_nothing_about_text() {
        let file = record(2, 1, [640, 480], 0xFF, "");
        let sauce = find(&file).0.unwrap();
        assert_eq!((sauce.columns(), sauce.rows()), (None, None));
        assert!(!sauce.ice());
        assert_eq!((sauce.nine(), sauce.dos_aspect()), (None, None));
    }

    #[test]
    fn a_binary_text_keeps_half_its_width_in_the_kind() {
        let file = record(BINARY_TEXT, 40, [0, 0], 1, "");
        let sauce = find(&file).0.unwrap();
        assert_eq!(sauce.columns(), Some(80));
        assert!(sauce.ice());
    }

    #[test]
    fn a_date_needs_a_year_and_takes_blanks_for_the_rest() {
        assert_eq!(
            date(b"199609 1"),
            Some(Date {
                year: 1996,
                month: 9,
                day: 0
            })
        );
        assert_eq!(date(b"        "), None);
        assert_eq!(date(b"00000000"), None);
        assert_eq!(date(b"20271345").map(|d| (d.month, d.day)), Some((0, 0)));
    }
}
