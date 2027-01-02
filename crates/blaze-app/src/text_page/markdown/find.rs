//! Where words are in a Markdown page.

use blaze_app_core::text_file::pattern::{self, How};

use super::sheet::Sheet;
use super::Spot;

/// The most places that are kept of what somebody looks for.
pub const MOST: usize = 10_000;

/// The same with capitals that count, or for an expression. Nothing goes on from one paragraph to the next.
pub fn places_by(sheet: &Sheet, words: &str, how: How) -> Vec<(Spot, Spot)> {
    if how == How::default() {
        return places(sheet, words);
    }
    // All of it as one text, and where each piece begins in there.
    let (mut text, mut begins) = (String::new(), Vec::new());
    for piece in &sheet.pieces {
        if !piece.goes_on && !text.is_empty() {
            text.push('\n');
        }
        begins.push(text.len());
        text.push_str(&piece.text);
    }
    let spot = |at: usize, ends: bool| {
        // Where one piece ends and the next begins, a place begins in the one after and ends in the one before.
        let n = begins.partition_point(|b| if ends { *b < at } else { *b <= at });
        let n = n.saturating_sub(1);
        (n, (at - begins[n]) as u32)
    };
    let found = pattern::places(&text, words, how, MOST);
    let both = found
        .into_iter()
        .map(|p| (spot(p.start, false), spot(p.end, true)));
    both.collect()
}

fn small(c: char) -> char {
    match c.is_ascii() {
        true => c.to_ascii_lowercase(),
        false => c.to_lowercase().next().unwrap_or(c),
    }
}

/// Where these words are, from the first letter to after the last one. Large and small letters are the same. Each letter of the page is
/// looked at once, whatever somebody looks for (Knuth, Morris and Pratt): a page of one letter and words that only end differently would
/// otherwise take minutes. A long paragraph comes in pieces, and words can begin in one and end in the next.
pub fn places(sheet: &Sheet, words: &str) -> Vec<(Spot, Spot)> {
    let words: Vec<char> = words.chars().map(small).collect();
    let mut found = Vec::new();
    if words.is_empty() {
        return found;
    }
    let again = again(&words);
    // Where the last letters are, as many as the words have.
    let mut last: Vec<Spot> = vec![(0, 0); words.len()];
    let (mut count, mut same) = (0, 0);
    for (n, piece) in sheet.pieces.iter().enumerate() {
        if !piece.goes_on {
            same = 0;
        }
        for (at, c) in piece.text.char_indices() {
            last[count % words.len()] = (n, at as u32);
            count += 1;
            let letter = small(c);
            while same > 0 && words[same] != letter {
                same = again[same - 1];
            }
            if words[same] == letter {
                same += 1;
            }
            if same == words.len() {
                let end = (n, (at + c.len_utf8()) as u32);
                found.push((last[count % words.len()], end));
                if found.len() == MOST {
                    return found;
                }
                same = 0;
            }
        }
    }
    found
}

/// For each beginning of the words: how many letters at its end are those that the words begin with.
fn again(words: &[char]) -> Vec<usize> {
    let mut all = vec![0; words.len()];
    let mut same = 0;
    for n in 1..words.len() {
        while same > 0 && words[n] != words[same] {
            same = all[same - 1];
        }
        if words[n] == words[same] {
            same += 1;
        }
        all[n] = same;
    }
    all
}

#[cfg(test)]
mod tests {
    use blaze_app_core::text_file::markdown;

    use super::*;

    fn sheet(text: &str) -> Sheet {
        Sheet::of(&markdown::page(text).unwrap())
    }

    #[test]
    fn expressions_find_their_places_in_a_page() {
        let sheet = sheet("Ferry *12* and ferry 7\n\nferry 31");
        let by = |what, capitals, pattern| {
            let found = places_by(&sheet, what, How { capitals, pattern });
            let text = |((a, from), (b, to)): (Spot, Spot)| {
                assert_eq!(a, b);
                sheet.pieces[a].text[from as usize..to as usize].to_string()
            };
            found.into_iter().map(text).collect::<Vec<_>>()
        };
        assert_eq!(
            by(r"ferry \d+", false, true),
            ["Ferry 12", "ferry 7", "ferry 31"]
        );
        assert_eq!(by(r"ferry \d+", true, true), ["ferry 7", "ferry 31"]);
        assert_eq!(by("ferry", true, false), ["ferry", "ferry"]);
        assert_eq!(by(r"7\s*ferry", false, true), [""; 0], "another paragraph");
    }

    #[test]
    fn large_and_small_letters_are_the_same() {
        let places = places(&sheet("Über den \u{1F600} ÜBERN"), "über");
        assert_eq!(places, [((0, 0), (0, 5)), ((0, 15), (0, 20))]);
    }

    /// As somebody would look who begins again at each letter.
    #[test]
    fn it_finds_what_a_simple_search_finds() {
        let text = "aabaaabaaaabaab ababababa aaaa";
        let sheet = sheet(text);
        for words in ["a", "aa", "aab", "aaab", "abab", "ba", "b a", "aaaaa", "x"] {
            let (mut slow, mut from) = (Vec::new(), 0);
            while let Some(n) = text[from..].find(words) {
                let (a, b) = (from + n, from + n + words.len());
                slow.push(((0, a as u32), (0, b as u32)));
                from = b;
            }
            assert_eq!(places(&sheet, words), slow, "{words}");
        }
    }

    #[test]
    fn a_page_of_one_letter_takes_no_time() {
        let sheet = sheet(&"a".repeat(1 << 20));
        let words = format!("{}b", "a".repeat(4095));
        let started = std::time::Instant::now();
        assert!(places(&sheet, &words).is_empty());
        let took = started.elapsed();
        assert!(took.as_millis() < 1000, "{took:?}");
    }

    #[test]
    fn words_go_over_the_cut_of_a_long_paragraph() {
        let text = "one two three ".repeat(3000);
        let sheet = sheet(&format!("{text}\n\nthree one"));
        assert!(sheet.pieces.len() > 3);
        let found = places(&sheet, "three one two");
        assert_eq!(
            found.len(),
            2999,
            "each but the last, which nothing follows"
        );
        assert!(found.iter().any(|(from, to)| from.0 < to.0));
        // Two paragraphs aren't one text.
        let (last, _) = *places(&sheet, "three one").last().unwrap();
        assert_eq!(last, (sheet.pieces.len() - 1, 0));
        assert!(places(&sheet, "two three three").is_empty());
    }
}
