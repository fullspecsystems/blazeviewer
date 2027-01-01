use super::*;
use proptest::prelude::*;

/// A file of any size that's made up as it's read, and counts what it's asked for.
struct Counting<F> {
    len: u64,
    byte: F,
    bytes: u64,
    calls: u64,
}

impl<F: Fn(u64) -> u8> Counting<F> {
    fn new(len: u64, byte: F) -> Self {
        Counting {
            len,
            byte,
            bytes: 0,
            calls: 0,
        }
    }
}

impl<F: Fn(u64) -> u8> ReadAt for &mut Counting<F> {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        let n = (self.len.saturating_sub(at)).min(buf.len() as u64) as usize;
        for (i, b) in buf[..n].iter_mut().enumerate() {
            *b = (self.byte)(at + i as u64);
        }
        self.bytes += n as u64;
        self.calls += 1;
        Ok(n)
    }
}

/// All rows from the start: one after the other.
fn down<R: ReadAt>(rows: &mut Rows<'_, R>) -> Vec<Row> {
    let mut all = Vec::new();
    let mut next = rows.row_at(0).unwrap();
    while let Some(row) = next {
        all.push(row);
        next = rows.next(row).unwrap();
    }
    all
}

fn texts(text: &str) -> Vec<String> {
    let mut blocks = Blocks::default();
    let mut rows = Rows::new(text.as_bytes(), &mut blocks, Unit::Byte, 0).unwrap();
    let all = down(&mut rows);
    let text = |row: &Row| String::from_utf8(rows.text(*row).unwrap()).unwrap();
    all.iter().map(text).collect()
}

#[test]
fn a_line_ends_with_any_of_the_three_line_breaks() {
    assert_eq!(texts("a\nb\r\nc\rd"), ["a", "b", "c", "d"]);
    assert_eq!(texts("a\n"), ["a"]);
    assert_eq!(texts("\n\r\n\r\n\n\r\rz"), ["", "", "", "", "", "", "z"]);
    assert_eq!(texts(""), [""; 0]);
}

/// The rule, said the slow way: from the start, with everything in memory.
fn by_the_rule(text: &[u8], cut: u64) -> Vec<Row> {
    let len = text.len() as u64;
    let at = |i: u64| text.get(i as usize).copied();
    let goes_on = |i: u64| at(i).is_some_and(|b| b & 0xC0 == 0x80);
    let pair = |i: u64| i > 0 && at(i - 1) == Some(b'\r') && at(i) == Some(b'\n');
    let (mut out, mut start, mut line) = (Vec::new(), 0, 0);
    while start < len {
        let end_of_text = (start..len).find(|&i| matches!(at(i), Some(b'\n' | b'\r')));
        let mut place = (line + cut).div_ceil(cut) * cut;
        let cut_at = loop {
            let mut c = place;
            for _ in 0..3 {
                c += u64::from(goes_on(c));
            }
            c += u64::from(pair(c));
            if c > start {
                break c;
            }
            place += cut;
        };
        let text_end = end_of_text.unwrap_or(len);
        let begins = start == line;
        if cut_at < text_end {
            out.push(Row {
                start,
                text_end: cut_at,
                end: cut_at,
                begins,
                ends: false,
            });
            start = cut_at;
            continue;
        }
        let width = u64::from(pair(text_end + 1)) + u64::from(end_of_text.is_some());
        let end = text_end + width;
        out.push(Row {
            start,
            text_end,
            end,
            begins,
            ends: true,
        });
        (start, line) = (end, end);
    }
    out
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(3000))]

    /// Down, up, or straight to any place: always the same rows, and the ones the rule says.
    #[test]
    fn every_way_leads_to_the_same_rows(
        text in proptest::collection::vec(prop_oneof![
            6 => Just("x".to_string()), 2 => Just("\n".into()), 1 => Just("\r\n".into()), 1 => Just("\r".into()),
            2 => Just("é".into()), 1 => Just("🔥".into()), 1 => Just("xxxxxxxxxxxxxxxxxxxx".into()),
        ], 0..60),
        block in 1u64..40,
    ) {
        let text = text.concat().into_bytes();
        let cut = 16;
        let want = by_the_rule(&text, cut);
        let mut blocks = Blocks::of(block);
        let mut rows = Rows::with(&text[..], &mut blocks, Unit::Byte, 0, cut, 4).unwrap();
        prop_assert_eq!(&down(&mut rows), &want);
        for row in &want {
            for at in row.start..row.end {
                prop_assert_eq!(rows.row_at(at).unwrap(), Some(*row), "at {}", at);
            }
        }
        for pair in want.windows(2) {
            prop_assert_eq!(rows.before(pair[1]).unwrap(), Some(pair[0]));
        }
        if let Some(first) = want.first() {
            prop_assert_eq!(rows.before(*first).unwrap(), None);
        }
    }

    /// Nothing that could be in a file makes it panic, lose a byte or make a row too long.
    #[test]
    fn any_bytes_at_all(text in proptest::collection::vec(any::<u8>(), 0..400), unit in 0usize..7, first in 0u64..4, block in 1u64..50) {
        let mixed = [Pairs::Jis, Pairs::EucJp, Pairs::Gb, Pairs::Two].map(Unit::Mixed);
        let unit = [Unit::Byte, Unit::Utf16Le, Unit::Utf16Be].into_iter().chain(mixed).nth(unit).unwrap();
        let mut blocks = Blocks::of(block);
        let mut rows = Rows::with(&text[..], &mut blocks, unit, first, 16, 4).unwrap();
        let all = down(&mut rows);
        let mut at = first;
        for row in &all {
            prop_assert_eq!(row.start, at);
            prop_assert!(row.end > row.start && row.text_end - row.start <= 2 * 16 + 4, "{:?}", row);
            at = row.end;
        }
        prop_assert!(at >= text.len() as u64 || all.is_empty());
        for row in &all {
            prop_assert_eq!(rows.row_at(row.start).unwrap(), Some(*row));
        }
    }
}

#[test]
fn utf16_finds_its_line_breaks_and_not_a_letter_that_looks_like_one() {
    // U+0A0D and U+0D0A have the bytes of a line break.
    let text = "a\r\n\u{0A0D}\u{0D0A}\nb";
    for (unit, bytes) in [
        (
            Unit::Utf16Le,
            text.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        ),
        (
            Unit::Utf16Be,
            text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        ),
    ] {
        let mut blocks = Blocks::default();
        let mut rows = Rows::new(&bytes[..], &mut blocks, unit, 0).unwrap();
        let sizes: Vec<_> = down(&mut rows)
            .iter()
            .map(|r| r.text_end - r.start)
            .collect();
        assert_eq!(sizes, [2, 4, 2], "{unit:?}");
    }
}

/// A log with a line of 80 bytes, over and over.
fn log(at: u64) -> u8 {
    match at % 80 {
        79 => b'\n',
        n => b'a' + (n % 26) as u8,
    }
}

const TB: u64 = 1 << 40;

/// The first screen, a jump to any place and the end cost the same in a note and in a file of terabytes.
#[test]
fn a_screen_costs_the_same_in_a_file_of_any_size() {
    for len in [2 << 10, 2 << 30, 5 * TB] {
        for part in [0.0, 0.31, 0.7, 1.0] {
            let mut file = Counting::new(len, log);
            let mut blocks = Blocks::default();
            let mut rows = Rows::new(&mut file, &mut blocks, Unit::Byte, 0).unwrap();
            let mut row = rows.row_at((len as f64 * part) as u64).unwrap().unwrap();
            assert!(row.begins && row.ends);
            for _ in 0..60 {
                row = rows.next(row).unwrap().unwrap_or(row);
            }
            for _ in 0..60 {
                row = rows.before(row).unwrap().unwrap_or(row);
            }
            assert!(
                file.bytes <= 2 * BLOCK,
                "{} bytes of {len} at {part}",
                file.bytes
            );
        }
    }
}

/// A file of gigabytes without a single line break, as a database export or a page of JSON can be.
#[test]
fn one_huge_line_is_cut_and_costs_no_more() {
    let len = 3 * TB + 12_345;
    let mut file = Counting::new(len, |_| b'x');
    let mut blocks = Blocks::default();
    let mut rows = Rows::new(&mut file, &mut blocks, Unit::Byte, 0).unwrap();
    let first = rows.row_at(0).unwrap().unwrap();
    assert_eq!(
        (first.start, first.end, first.begins, first.ends),
        (0, CUT, true, false)
    );
    let middle = rows.row_at(len / 2).unwrap().unwrap();
    assert_eq!(
        (middle.end - middle.start, middle.begins, middle.ends),
        (CUT, false, false)
    );
    let after = rows.next(middle).unwrap().unwrap();
    assert_eq!(
        rows.before(after).unwrap(),
        Some(middle),
        "the same rows upwards"
    );
    let last = rows.row_at(u64::MAX).unwrap().unwrap();
    assert_eq!((last.end, last.ends), (len, true));
    assert_eq!(rows.next(last).unwrap(), None);
    assert!(file.bytes <= 8 * BLOCK, "{}", file.bytes);
}

/// The file is cut short after it was opened. That's an error and not an empty row: whoever reads has to look at the file again.
#[test]
fn a_file_that_gets_shorter_while_its_open() {
    struct Shrunk(u64, Vec<u8>);
    impl ReadAt for Shrunk {
        fn len(&self) -> u64 {
            self.0
        }
        fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
            (&self.1[..]).read_at(at, buf)
        }
    }
    let mut blocks = Blocks::default();
    let file = || Shrunk(1_000_000, b"one\ntwo".to_vec());
    for at in [0, 900_000] {
        let mut rows = Rows::new(file(), &mut blocks, Unit::Byte, 0).unwrap();
        let error = rows.row_at(at).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }
    assert!(blocks.kept.is_empty(), "nothing of it is kept");
}

/// What a budget, a deadline or a disk says comes back as it is, and what was read before it is still there for the next look.
#[test]
fn an_error_from_the_disk_comes_back() {
    struct Breaks(u64);
    impl ReadAt for Breaks {
        fn len(&self) -> u64 {
            1 << 20
        }
        fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
            if at >= self.0 {
                return Err(io::ErrorKind::TimedOut.into());
            }
            buf.fill(b'\n');
            Ok(buf.len())
        }
    }
    let mut blocks = Blocks::default();
    let mut rows = Rows::new(Breaks(BLOCK), &mut blocks, Unit::Byte, 0).unwrap();
    assert!(rows.row_at(5).is_ok());
    let error = rows.row_at(3 * BLOCK).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    let mut rows = Rows::new(Breaks(0), &mut blocks, Unit::Byte, 0).unwrap();
    assert!(rows.row_at(5).is_ok(), "no second read");
}

/// An archive's entry may not say how long it is.
#[test]
fn a_file_of_unknown_size_has_no_rows_yet() {
    let mut file = Counting::new(u64::MAX, |_| b'x');
    assert!(Rows::new(&mut file, &mut Blocks::default(), Unit::Byte, 0).is_none());
}

/// A row's text is never longer than it says, and no letter is torn. The line begins right after a place for a cut, so its first row is
/// as long as one can be, and the emoji lies right over the next one.
#[test]
fn the_longest_row_there_is() {
    let mut text = b"\n".to_vec();
    text.resize(2 * CUT as usize - 1, b'x');
    text.extend("🔥".as_bytes());
    text.resize(4 * CUT as usize, b'y');
    let mut blocks = Blocks::default();
    let mut rows = Rows::new(&text[..], &mut blocks, Unit::Byte, 0).unwrap();
    let row = rows.row_at(CUT).unwrap().unwrap();
    assert_eq!((row.start, row.end), (1, 2 * CUT + 3));
    assert!(row.text_end - row.start <= MOST);
}

/// In Shift-JIS the second byte of a letter can look like an ASCII letter or like the first byte of another one: ア is 83 41.
#[test]
fn a_long_line_of_shift_jis_is_cut_between_letters() {
    for shift in 0..4 {
        let mut text = vec![b'x'; shift];
        while text.len() < 5 * CUT as usize {
            text.extend([0x83, 0x41].repeat(40));
            text.extend(b", "); // a sign that's always a whole one
        }
        let mut blocks = Blocks::default();
        let mut rows = Rows::new(&text[..], &mut blocks, Unit::Mixed(Pairs::Jis), 0).unwrap();
        let all = down(&mut rows);
        assert!(all.len() >= 4);
        for row in all {
            let bytes = rows.text(row).unwrap();
            let (_, _, torn) = encoding_rs::SHIFT_JIS.decode(&bytes);
            assert!(!torn && bytes.len() as u64 <= MOST, "{shift}: {row:?}");
            assert_eq!(rows.row_at(row.end - 1).unwrap(), Some(row));
        }
    }
}

/// Letters of two and more bytes with nothing else between them, for thousands of bytes. Each row still begins with a whole one, and wherever
/// somebody comes from, the rows are the same.
#[test]
fn no_letter_is_torn_where_theres_nothing_but_letters() {
    use crate::text_file::encoding::Encoding;
    for (encoding, letters) in [
        (Encoding::ShiftJis, "あるァ日本語"),
        (Encoding::EucJp, "日本語のあいだ"),
        (Encoding::Gb18030, "中文的字\u{1F600}漢"),
        (Encoding::Big5, "中文的字漢"),
        (Encoding::EucKr, "한글의글자"),
    ] {
        for begin in ["", "a"] {
            let text = begin.to_string() + &letters.repeat(6000);
            let bytes = encoding.encode(&text).unwrap();
            let mut blocks = Blocks::default();
            let mut rows = Rows::new(&bytes[..], &mut blocks, encoding.unit(), 0).unwrap();
            let all = down(&mut rows);
            assert!(all.len() > 3, "{encoding:?}");
            let mut read = String::new();
            for row in all {
                read.push_str(&encoding.decode(&rows.text(row).unwrap()));
                assert_eq!(rows.row_at(row.end - 1).unwrap(), Some(row));
            }
            assert!(read == text, "{encoding:?}, {begin:?}");
        }
    }
}
