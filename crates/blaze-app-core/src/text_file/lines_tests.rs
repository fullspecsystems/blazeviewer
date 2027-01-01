use super::super::rows::{Blocks, Rows};
use super::*;
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    /// The lines are the ones that the rows say, however the file is cut into parts, and from a mark on everybody comes to the
    /// same number.
    #[test]
    fn the_lines_are_those_of_the_rows(
        text in proptest::collection::vec(prop_oneof![
            4 => Just("x"), 2 => Just("\n"), 2 => Just("\r\n"), 1 => Just("\r"), 1 => Just("é"),
        ], 0..80),
        wide in 0usize..3, part in 1usize..9, apart in 1u64..12, most in 2usize..7,
    ) {
        let unit = [Unit::Byte, Unit::Utf16Le, Unit::Utf16Be][wide];
        let text = text.concat();
        let bytes: Vec<u8> = match unit {
            Unit::Byte | Unit::Mixed(_) => text.into_bytes(),
            Unit::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Unit::Utf16Be => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        };
        let mut lines = Lines::with(unit, 0, apart, most);
        for part in bytes.chunks(part) {
            prop_assert_eq!(lines.total(), None);
            lines.count(part);
        }
        lines.finish();

        let mut blocks = Blocks::default();
        let mut rows = Rows::new(&bytes[..], &mut blocks, unit, 0).unwrap();
        let (mut starts, mut next) = (Vec::new(), rows.row_at(0).unwrap());
        while let Some(row) = next {
            starts.push(row.start); // all lines here are short, so each is a row
            next = rows.next(row).unwrap();
        }
        prop_assert_eq!(lines.total(), Some(starts.len() as u64));
        prop_assert!(lines.marks.len() <= most);
        for (n, &start) in starts.iter().enumerate() {
            let mark = lines.mark(start).unwrap();
            prop_assert!(mark.at <= start && starts[mark.line as usize] == mark.at, "{:?}", mark);
            let of_line = lines.mark_of_line(n as u64).unwrap();
            prop_assert!(of_line.line <= n as u64 && starts[of_line.line as usize] == of_line.at);
        }
        prop_assert_eq!(lines.mark_of_line(starts.len() as u64), None);
    }
}

/// What isn't counted yet isn't known, and what is stays right while it goes on.
#[test]
fn a_number_is_known_once_the_count_is_past_it() {
    let mut lines = Lines::new(Unit::Byte, 0);
    lines.count(b"a\nb\n");
    assert_eq!(lines.mark(2).unwrap(), Mark { at: 0, line: 0 });
    assert_eq!((lines.mark(4), lines.total()), (None, None));
    assert_eq!(lines.next(), 4);
    lines.count(b"c");
    lines.finish();
    assert_eq!(lines.total(), Some(3));
    assert!(lines.mark(4).is_some());
}

/// Marks stay within their memory, and close enough together that counting on from one is quick.
#[test]
fn a_large_file_costs_no_more_memory() {
    let mut lines = Lines::new(Unit::Byte, 0);
    let part: Vec<u8> = (0..1 << 20)
        .map(|i| if i % 64 == 63 { b'\n' } else { b'x' })
        .collect();
    for _ in 0..1024 {
        lines.count(&part);
    }
    lines.finish();
    assert_eq!(lines.total(), Some((1 << 30) / 64));
    assert!(lines.marks.len() <= MOST && lines.marks.len() >= MOST / 2 - 1);
    let gap = lines
        .marks
        .windows(2)
        .map(|m| m[1].0 - m[0].0)
        .max()
        .unwrap();
    assert!(gap <= 1 << 20, "{gap}");
}
