//! Headings for books that have none. One in five sets its chapters' titles as plain paragraphs, and only its style sheet makes them large (Rachula's count of 352 books). The
//! contents know better: what they lead to, and what it's called. So a short paragraph at that place with those words becomes a heading.

use std::collections::HashMap;

use super::html::Chapter;
use super::Line;
use crate::text_file::markdown::{Block, Kind};

/// So many blocks after the place may be the title: a number, an ornament and the title itself.
const NEAR: usize = 4;
/// Nobody has a longer title.
const LONGEST: usize = 200;

/// Letters and digits alone, as the contents write a title with other signs and spaces than the page does.
fn letters(words: impl Iterator<Item = char>) -> String {
    let letters = words.filter(|c| c.is_alphanumeric());
    letters
        .flat_map(char::to_lowercase)
        .take(LONGEST + 1)
        .collect()
}

fn says(block: &Block) -> String {
    let words = block.words.iter().flat_map(|r| r.text.chars());
    letters(words.take(20 * LONGEST))
}

/// `contents`: all lines of the book. `part`: the one that this chapter is.
pub fn from_contents(chapter: &mut Chapter, contents: &[Line], part: usize) {
    let mut blocks = chapter.pages.iter().flat_map(|p| &p.blocks);
    if blocks.any(|b| b.kind == Kind::Heading) {
        return;
    }
    // Thousands of lines can lead to the same place.
    let mut read = HashMap::new();
    for line in contents.iter().filter(|l| l.part == Some(part)) {
        let title = letters(line.title.chars());
        if title.is_empty() || title.chars().count() > LONGEST {
            continue;
        }
        let (page, first) = match line.name.is_empty() {
            true => (0, 0),
            false => match chapter.places.get(&line.name) {
                Some(place) => *place,
                None => continue,
            },
        };
        let number = page;
        let Some(page) = chapter.pages.get_mut(page) else {
            continue;
        };
        // "Chapter 1" and its name can be two paragraphs, and one line of the contents.
        let mut found = false;
        for (n, block) in page.blocks.iter_mut().enumerate().skip(first).take(NEAR) {
            let words: &String = read.entry((number, n)).or_insert_with(|| says(block));
            let plain = block.kind == Kind::Paragraph && block.marker.is_empty();
            let same = *words == title
                || words.chars().count() >= 2 && title.contains(&**words)
                || words.contains(&title) && words.len() < 2 * title.len() + 8;
            if plain && !words.is_empty() && same {
                (block.kind, block.level) = (Kind::Heading, line.level.saturating_add(1).min(4));
                found = true;
            } else if found && !words.is_empty() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::html::{chapter, Links};
    use super::*;

    struct Nowhere;
    impl Links for Nowhere {
        fn link(&self, _: &str) -> String {
            String::new()
        }
        fn picture(&self, _: &str) -> String {
            String::new()
        }
    }

    fn headings(html: &str, lines: &[(&str, &str, u8)]) -> Vec<(u8, String)> {
        let mut chapter = chapter(html, true, Default::default(), &Nowhere);
        let lines = lines.iter().map(|(title, name, level)| Line {
            level: *level,
            title: title.to_string(),
            part: Some(3),
            name: name.to_string(),
        });
        from_contents(&mut chapter, &lines.collect::<Vec<_>>(), 3);
        let blocks = chapter.pages.iter().flat_map(|p| &p.blocks);
        let found = blocks.filter(|b| b.kind == Kind::Heading);
        found.map(|b| (b.level, says(b))).collect()
    }

    #[test]
    fn a_title_that_looks_like_a_paragraph_is_one() {
        let html = "<p>1</p><p class=\"t\">The  Harbour</p><p>It was a quiet morning in the harbour, and nobody was there.</p>
            <p id=\"b\">TWO</p><p>The lighthouse</p><p>More words.</p>";
        let lines = [("The Harbour", "", 0), ("Two: The Lighthouse", "b", 1)];
        let want = [(1, "theharbour"), (2, "two"), (2, "thelighthouse")];
        assert_eq!(
            headings(html, &lines),
            want.map(|(n, t)| (n, t.to_string()))
        );
    }

    #[test]
    fn nothing_else_becomes_one() {
        let words = "<p>It was a quiet morning.</p><p>And the harbour lay still, as it does in winter when nobody comes.</p>";
        // Words that only have the title among them, a title that isn't there, and a book with headings of its own.
        assert!(headings(words, &[("Harbour", "", 0)]).is_empty());
        assert!(headings(
            words,
            &[("Winter", "nowhere", 0), ("", "", 0), ("***", "", 0)]
        )
        .is_empty());
        let own = format!("<h2>One</h2>{words}<p>Harbour</p>");
        assert_eq!(
            headings(&own, &[("Harbour", "", 0)]).len(),
            1,
            "only its own"
        );
    }

    /// Names lead to where they stand, also the one of the block that begins another page of a long chapter.
    #[test]
    fn a_name_is_on_the_page_of_its_words() {
        let words = "words and more ".repeat(70);
        let blocks = (0..1500).map(|n| format!("<p id=\"n{n}\">{n} {words}</p>"));
        let html: String = blocks.collect();
        let chapter = chapter(&html, true, Default::default(), &Nowhere);
        assert!(chapter.pages.len() > 2, "{}", chapter.pages.len());
        for n in 0..1500 {
            let (page, block) = chapter.places[&format!("n{n}")];
            let text = &chapter.pages[page].blocks[block].words[0].text;
            assert!(
                text.starts_with(&format!("{n} ")),
                "n{n} leads to {:?}",
                &text[..8]
            );
        }
    }
}
