//! Where a row goes on in the next line on the screen. A text has letters of equal width, so that's a matter of counting columns, and
//! every system wraps at the same places. A letter that the font doesn't have comes from another one and can be a little narrower or
//! wider than its columns. That only makes a line a little shorter or longer.

use unicode_width::UnicodeWidthChar;

/// The places in `text`, as bytes of it, where another line begins. Empty: it fits into one. `columns`: 0 for no wrapping at all.
pub fn breaks(text: &str, columns: u32) -> Vec<u32> {
    let mut breaks = Vec::new();
    let columns = columns as usize;
    // Most lines are short, and a byte never takes more than one column.
    if columns == 0 || text.len() <= columns {
        return breaks;
    }
    let (mut column, mut begun) = (0, 0);
    // After the last space or between two Chinese letters: where the line can end, and the column there.
    let mut can = None;
    let (mut earlier, mut before) = (None, None);
    for (at, c) in text.char_indices() {
        let wide = c.width().unwrap_or(0);
        if at > begun && before.is_some_and(|b| may_end_between(earlier, b, c)) {
            can = Some((at, column));
        }
        // A space at the end of a line doesn't need room.
        while column + wide > columns && !c.is_whitespace() && at > begun {
            let (place, used) = can.take().unwrap_or((at, column));
            breaks.push(place as u32);
            (begun, column) = (place, column - used);
        }
        column += wide;
        (earlier, before) = (before, Some(c));
    }
    breaks
}

fn may_end_between(earlier: Option<char>, before: char, after: char) -> bool {
    let wide = |c: char| c.width() == Some(2);
    // Not before what closes, such as 。 and ）.
    let closes = |c: char| "、。，．）」』】〉》！？：；ー".contains(c);
    // Not in `-rf`.
    let hyphen = before == '-' && earlier.is_some_and(char::is_alphanumeric);
    !after.is_whitespace() && (before.is_whitespace() || hyphen && after.is_alphabetic())
        || (wide(before) || wide(after)) && !closes(after) && after.width() != Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn lines(text: &str, columns: u32) -> Vec<&str> {
        let breaks = breaks(text, columns);
        let from = std::iter::once(0).chain(breaks.iter().copied());
        let to = breaks.iter().copied().chain([text.len() as u32]);
        from.zip(to)
            .map(|(a, b)| &text[a as usize..b as usize])
            .collect()
    }

    #[test]
    fn a_line_ends_between_words() {
        assert_eq!(
            lines("the quick brown fox", 10),
            ["the quick ", "brown fox"]
        );
        assert_eq!(lines("the quick brown fox", 0), ["the quick brown fox"]);
        // A word that's longer than the line is cut.
        assert_eq!(
            lines("a abcdefghijkl b", 5),
            ["a ", "abcde", "fghij", "kl b"]
        );
        assert_eq!(lines("well-known", 6), ["well-", "known"]);
        assert_eq!(lines("rm -rf -v", 5), ["rm ", "-rf ", "-v"]);
    }

    #[test]
    fn chinese_has_no_spaces() {
        assert_eq!(lines("你好世界你好", 5), ["你好", "世界", "你好"]);
        assert_eq!(lines("你好世界。", 8), ["你好世", "界。"]);
    }

    #[test]
    fn an_accent_stays_with_its_letter() {
        assert_eq!(lines("aaaae\u{301}b", 5), ["aaaae\u{301}", "b"]);
    }

    proptest! {
        /// Nothing gets lost, each line begins where the last one ended, and none is wider than it may be, apart from spaces at its end.
        #[test]
        fn any_text_at_any_width(text in "[a-c \u{4f60}\u{301}é\t-]{0,80}", columns in 2u32..20) {
            let all = lines(&text, columns);
            prop_assert_eq!(all.concat(), text.clone());
            for (i, line) in all.iter().enumerate() {
                let wide: usize = line.trim_end().chars().filter_map(|c| c.width()).sum();
                prop_assert!(wide <= columns as usize, "{:?}", all);
                prop_assert!(i == 0 || !line.is_empty());
            }
        }
    }
}
