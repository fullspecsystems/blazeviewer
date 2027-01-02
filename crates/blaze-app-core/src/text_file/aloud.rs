//! A text as VoiceOver has it on the Mac (task #173): one string of the lines on the screen and those that are loaded around them, with the
//! places AppKit asks for. Narrator gets the same lines one by one (`text_page/access.rs` in the winit shell).

use super::view::Drawn;

/// So many lines before and after the window, as on Windows.
pub const MORE: usize = 120;

/// All places are in UTF-16, as AppKit counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Aloud {
    pub text: String,
    /// Where each line of the screen or around it begins.
    pub starts: Vec<u32>,
    /// What each line is called, which stays the same when the text scrolls: its row in the file, and where in that it begins.
    pub names: Vec<(u64, u32)>,
    /// The first line on the screen, and how many are there.
    pub first: u32,
    pub shown: u32,
    /// From where to where it's selected.
    pub selected: Option<(u32, u32)>,
}

/// `before`: how many of the lines are above the window. `shown`: how many are in it.
pub fn of(lines: &[Drawn], before: usize, shown: usize) -> Aloud {
    let mut aloud = Aloud {
        first: before.min(lines.len()) as u32,
        shown: shown.min(lines.len().saturating_sub(before)) as u32,
        ..Aloud::default()
    };
    let mut at = 0;
    let utf16 = |text: &str| text.encode_utf16().count() as u32;
    for (n, line) in lines.iter().enumerate() {
        // A row that's wrapped is one line to whoever listens, and no sentence is torn in two.
        let goes_on = n > 0 && lines[n - 1].row == line.row && line.from > 0;
        if n > 0 && !goes_on {
            aloud.text.push('\n');
            at += 1;
        }
        aloud.starts.push(at);
        aloud.names.push((line.row, line.from));
        if let Some((from, to)) = line.selected {
            let place = |byte: u32| at + line.text.get(..byte as usize).map_or(0, utf16);
            let begins = aloud.selected.map_or(place(from), |(first, _)| first);
            aloud.selected = Some((begins, place(to)));
        }
        aloud.text.push_str(&line.text);
        at += utf16(&line.text);
    }
    aloud
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(row: u64, from: u32, text: &str) -> Drawn {
        Drawn {
            text: text.into(),
            row,
            from,
            ..Drawn::default()
        }
    }

    #[test]
    fn a_wrapped_row_is_one_line() {
        let lines = [
            line(0, 0, "One é"),
            line(7, 0, "two "),
            line(7, 4, "goes on"),
            line(19, 0, ""),
        ];
        let aloud = of(&lines, 1, 2);
        assert_eq!(aloud.text, "One é\ntwo goes on\n");
        assert_eq!(aloud.starts, [0, 6, 10, 18]);
        assert_eq!(aloud.names, [(0, 0), (7, 0), (7, 4), (19, 0)]);
        assert_eq!((aloud.first, aloud.shown, aloud.selected), (1, 2, None));
        assert_eq!(of(&[], 0, 0), Aloud::default());
        // More is said to be on the screen than there is.
        assert_eq!((of(&lines, 3, 40).first, of(&lines, 3, 40).shown), (3, 1));
    }

    #[test]
    fn a_selection_goes_from_its_first_line_to_its_last() {
        let mut lines = [line(0, 0, "é one"), line(7, 0, "two"), line(11, 0, "three")];
        lines[0].selected = Some((3, 6));
        lines[1].selected = Some((0, 3));
        lines[2].selected = Some((0, 2));
        assert_eq!(of(&lines, 0, 3).selected, Some((2, 12)));
        lines[0].selected = None;
        lines[2].selected = None;
        assert_eq!(of(&lines, 0, 3).selected, Some((6, 9)));
    }
}
