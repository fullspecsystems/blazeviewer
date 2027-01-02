use super::super::rows::Blocks;
use super::*;

fn paint(painter: &mut Painter, text: &str, from: u64, to: u64) -> Vec<Painted> {
    paint_or_not(painter, text, from, to).expect("colours")
}

fn paint_or_not(painter: &mut Painter, text: &str, from: u64, to: u64) -> Option<Vec<Painted>> {
    let mut blocks = Blocks::default();
    let mut rows = Rows::new(text.as_bytes(), &mut blocks, Encoding::Utf8.unit(), 0).unwrap();
    painter
        .paint(
            &mut rows,
            Encoding::Utf8,
            (from, to),
            true,
            &AtomicBool::new(false),
        )
        .unwrap()
}

fn painter(name: &str) -> Painter {
    Painter::new(grammar::of(name, "").unwrap(), 0)
}

/// A word and its colour.
fn words(text: &str, painted: &[Painted]) -> Vec<(String, u32)> {
    let mut words = Vec::new();
    for (at, spans) in painted {
        let line = text[*at as usize..].lines().next().unwrap();
        let line = super::super::shown::shown(Encoding::Utf8, line.as_bytes()).text;
        words.extend(
            spans
                .iter()
                .map(|s| (line[s.from as usize..s.to as usize].to_string(), s.colour)),
        );
    }
    words
}

const KEYWORD: u32 = 0xDF54_A2FF;
const COMMENT: u32 = 0x838A_A2FF;
const STRING: u32 = 0xEDF3_ACFF;

#[test]
fn words_have_the_themes_colours() {
    let text = "// größer\n\tif x { \"yes\" }\n";
    let painted = paint(&mut painter("a.rs"), text, 0, 100);
    let words = words(text, &painted);
    assert_eq!(words[0], ("// größer".to_string(), COMMENT));
    assert!(words.contains(&("if".to_string(), KEYWORD)), "{words:?}");
    assert!(words.contains(&("yes".to_string(), STRING)), "{words:?}");
    // The tab is four spaces on the screen.
    assert_eq!(painted[1].1[0].from, 4);
}

/// A file's name may have spaces in Markdown, between `<` and `>`. The grammar takes them for a mistake, and they had a red line under them.
#[test]
fn a_space_in_a_name_is_no_mistake() {
    let text = "![a picture](<on the beach.jpg>) and [notes](<my notes.md>)\n";
    let painted = paint(&mut painter("a.md"), text, 0, 100);
    let of = |at: usize| {
        let spans = painted[0].1.iter();
        spans
            .clone()
            .find(|s| (s.from as usize..s.to as usize).contains(&at))
            .copied()
    };
    for name in ["on the beach", "my notes"] {
        let at = text.find(name).unwrap();
        for (n, _) in name.match_indices(' ') {
            let space = of(at + n);
            assert!(space.is_none_or(|s| !s.underlined), "{name}: {space:?}");
        }
    }
}

/// From the middle of a comment that began long before, and it's the same as from the beginning.
#[test]
fn the_middle_of_a_file_is_painted_as_if_from_its_beginning() {
    let inside = "  let x = 1;\n".repeat(1000);
    let text = format!("/*\n{inside}*/\n{inside}");
    let all = paint(&mut painter("a.rs"), &text, 0, text.len() as u64);
    assert_eq!(all.len(), 2002);
    let mut one = painter("a.rs");
    for from in [20_003u64, 5_000, 12_000, 25_000] {
        let to = from + 600;
        let part = paint(&mut one, &text, from, to);
        let want: Vec<_> = all
            .iter()
            .filter(|(at, _)| (from..to).contains(at))
            .cloned()
            .collect();
        assert_eq!(part, want);
    }
    let middle = words(&text, &paint(&mut one, &text, 9000, 9100));
    assert!(middle.iter().all(|(_, c)| *c == COMMENT));
    assert!((20..40).contains(&one.marks.len()), "{}", one.marks.len());
}

#[test]
fn long_lines_and_large_files_stay_as_they_are() {
    let text = format!("let a = \"{}\";\nlet b = 1;\n", "x".repeat(5000));
    let painted = paint(&mut painter("a.js"), &text, 0, text.len() as u64);
    assert_eq!(
        (painted.len(), painted[0].1.len()),
        (2, 0),
        "only the short one"
    );
    assert!(words(&text, &painted).iter().any(|(w, _)| w == "1"));
    let large = "let b = 1;\n".repeat(MOST as usize / 11 + 1);
    assert!(paint_or_not(&mut painter("a.js"), &large, 0, 100).is_none());
}

#[test]
fn an_interrupted_job_keeps_what_it_has() {
    let text = "let b = 1;\n".repeat(500);
    let mut one = painter("a.rs");
    let mut blocks = Blocks::default();
    let mut rows = Rows::new(text.as_bytes(), &mut blocks, Encoding::Utf8.unit(), 0).unwrap();
    let got = one.paint(
        &mut rows,
        Encoding::Utf8,
        (0, 9),
        true,
        &AtomicBool::new(true),
    );
    assert_eq!(got.unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert_eq!(paint(&mut one, &text, 0, 100).len(), 10);
}

/// Any grammar on any text: no panic, and every colour is inside its row.
#[test]
fn every_grammar_survives_odd_text() {
    let odd =
        "{{{[((\"'`<?php /* -- # <!-- \\ \u{202e}\t$(é日本\n\n}}}])) EOF\n---\n\u{1b}[31m`~#\n";
    for grammar in grammar::all().syntaxes() {
        let mut painter = Painter::new(grammar, 0);
        for (at, spans) in paint(&mut painter, odd, 0, odd.len() as u64) {
            let line = odd[at as usize..].lines().next().unwrap();
            let line = super::super::shown::shown(Encoding::Utf8, line.as_bytes()).text;
            let mut last = 0;
            for span in spans {
                assert!(span.from >= last && span.to > span.from, "{}", grammar.name);
                assert!(
                    line.get(span.from as usize..span.to as usize).is_some(),
                    "{}",
                    grammar.name
                );
                last = span.to;
            }
        }
    }
}

/// Everything that's open is kept at every mark. The grammars stop counting at about a hundred, so a file of brackets that are never closed doesn't
/// fill the memory with it.
#[test]
fn a_file_that_goes_deeper_and_deeper_stays_small() {
    for (name, one) in [
        ("a.json", "[\n"),
        ("a.js", "(\n"),
        ("a.c", "{\n"),
        ("a.xml", "<a>\n"),
    ] {
        let text = one.repeat(3000);
        let (mut painter, all) = (painter(name), text.len() as u64);
        paint(&mut painter, &text, all - 9, all);
        let last = painter.marks.last().unwrap();
        assert!(last.scopes.len() < 300, "{name}: {}", last.scopes.len());
        assert!(format!("{:?}", last.parse).len() < 40_000, "{name}");
    }
}
