//! A line of text as screen readers take it: how long each letter and each word is, and where the letters are. AccessKit counts all of
//! these in numbers up to 255, so what's longer comes in parts.

use unicode_segmentation::UnicodeSegmentation;

use super::Line;

const MOST: usize = 255;

/// How many bytes each letter has, in what somebody takes for one letter.
pub fn letters_of(text: &str) -> Vec<u8> {
    if text.is_ascii() && !text.contains('\r') {
        return vec![1; text.len()];
    }
    let mut all = Vec::with_capacity(text.len());
    for letter in text.graphemes(true) {
        let mut part = 0;
        for c in letter.chars() {
            if part + c.len_utf8() > MOST {
                all.push(part as u8);
                part = 0;
            }
            part += c.len_utf8();
        }
        all.push(part as u8);
    }
    all
}

/// How many of these letters each word has, with the spaces and signs that follow it.
pub fn words_of(text: &str, letters: &[u8]) -> Vec<u8> {
    let begins = |(_, word): &(usize, &str)| word.starts_with(|c: char| c.is_alphanumeric());
    let mut begins = text
        .split_word_bound_indices()
        .filter(begins)
        .map(|(at, _)| at)
        .filter(|at| *at > 0)
        .peekable();
    let (mut all, mut word, mut at) = (Vec::new(), 0, 0);
    for letter in letters {
        let another = begins.next_if(|begin| *begin <= at).is_some();
        if word > 0 && (another || word == MOST) {
            all.push(word as u8);
            word = 0;
        }
        word += 1;
        at += usize::from(*letter);
    }
    if word > 0 {
        all.push(word as u8);
    }
    all
}

impl Line {
    /// Where each of these letters begins and how wide it is, from byte `from` of the text on. `None` for a line with words from right to
    /// left, which has no single order.
    pub fn places_of(&self, from: u32, letters: &[u8]) -> Option<Vec<(f32, f32)>> {
        if self.cells.iter().any(|c| c.rtl) {
            return None;
        }
        let (mut all, mut at, mut end) = (Vec::with_capacity(letters.len()), from, 0.0);
        let mut cells = self.cells.iter().peekable();
        while let Some(cell) = cells.next_if(|c| c.to <= from) {
            end = cell.x + cell.w;
        }
        for letter in letters {
            at += u32::from(*letter);
            let begin = cells.peek().map_or(end, |c| c.x);
            while let Some(cell) = cells.next_if(|c| c.from < at) {
                end = cell.x + cell.w;
            }
            let begin = begin.min(end);
            all.push((begin, end - begin));
        }
        Some(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        let letters = letters_of(text);
        assert_eq!(
            letters.iter().map(|l| *l as usize).sum::<usize>(),
            text.len()
        );
        let words = words_of(text, &letters);
        assert_eq!(
            words.iter().map(|w| *w as usize).sum::<usize>(),
            letters.len()
        );
        let mut left = (text, &letters[..]);
        let word = |n: &u8| {
            let (these, more) = left.1.split_at(usize::from(*n));
            let bytes = these.iter().map(|l| usize::from(*l)).sum();
            let (word, rest) = left.0.split_at(bytes);
            left = (rest, more);
            word.to_string()
        };
        words.iter().map(word).collect()
    }

    #[test]
    fn a_word_has_the_signs_after_it() {
        assert_eq!(words("let a = b_1;"), ["let ", "a = ", "b_1;"]);
        assert_eq!(words("  indented, yes"), ["  ", "indented, ", "yes"]);
        assert_eq!(words("caf\u{e9} na\u{ef}ve"), ["caf\u{e9} ", "na\u{ef}ve"]);
        assert_eq!(words("== =="), ["== =="]);
        assert!(words("").is_empty());
    }

    #[test]
    fn a_letter_is_what_somebody_takes_for_one() {
        // A flag, a family, and an e with its accent beside it.
        let text = "\u{1F1E8}\u{1F1E6}\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}e\u{301}x";
        assert_eq!(letters_of(text), [8, 18, 3, 1]);
        assert_eq!(letters_of("a\r\nb"), [1, 2, 1]);
    }

    #[test]
    fn what_is_too_long_comes_in_parts() {
        let accents = format!("e{}x", "\u{301}".repeat(300));
        let letters = letters_of(&accents);
        assert_eq!(letters, [255, 254, 92, 1]);
        let long = "a".repeat(600);
        assert_eq!(words_of(&long, &letters_of(&long)), [255, 255, 90]);
        words(&accents);
    }

    proptest::proptest! {
        #[test]
        fn nothing_is_left_out(text in "\\PC{0,80}") {
            let text: String = text.chars().filter(|c| !matches!(c, '\n' | '\r')).collect();
            assert_eq!(words(&text).concat(), text);
        }
    }
}
