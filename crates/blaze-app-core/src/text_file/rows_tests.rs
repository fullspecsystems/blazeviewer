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
fn down<R: ReadAt>(rows: &mut Rows<R>) -> Vec<Row> {
    let mut all = Vec::new();
    let mut next = rows.row_at(0).unwrap();
    while let Some(row) = next {
        all.push(row);
        next = rows.next(row).unwrap();
    }
    all
}

fn texts(text: &str) -> Vec<String> {
    let mut rows = Rows::new(text.as_bytes(), Unit::Byte, 0);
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
        let mut rows = Rows::with(&text[..], Unit::Byte, 0, cut, block);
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
    fn any_bytes_at_all(text in proptest::collection::vec(any::<u8>(), 0..400), unit in 0usize..3, first in 0u64..4, block in 1u64..50) {
        let unit = [Unit::Byte, Unit::Utf16Le, Unit::Utf16Be][unit];
        let mut rows = Rows::with(&text[..], unit, first, 16, block);
        let all = down(&mut rows);
        let mut at = first;
        for row in &all {
            prop_assert_eq!(row.start, at);
            prop_assert!(row.end > row.start && row.text_end - row.start < 2 * 16 + 8, "{:?}", row);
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
        let mut rows = Rows::new(&bytes[..], unit, 0);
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
            let mut rows = Rows::new(&mut file, Unit::Byte, 0);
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
    let mut rows = Rows::new(&mut file, Unit::Byte, 0);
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

/// The file is cut short after it was opened: what's gone is empty, and nothing panics.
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
    let mut rows = Rows::new(Shrunk(1_000_000, b"one\ntwo".to_vec()), Unit::Byte, 0);
    let first = rows.row_at(0).unwrap().unwrap();
    assert_eq!(rows.text(first).unwrap(), b"one");
    let gone = rows.row_at(900_000).unwrap().unwrap();
    assert_eq!(rows.text(gone).unwrap(), b"");
}

/// What a budget, a deadline or a disk says comes back as it is.
#[test]
fn an_error_from_the_disk_comes_back() {
    struct Broken;
    impl ReadAt for Broken {
        fn len(&self) -> u64 {
            1 << 20
        }
        fn read_at(&mut self, _: u64, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::TimedOut.into())
        }
    }
    let error = Rows::new(Broken, Unit::Byte, 0).row_at(5).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
}
