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

/// Each line of a JSON file alone has the colours that it has after all the lines above it, however the file is written.
#[test]
fn a_line_of_json_needs_no_other() {
    struct Dice(u64);
    impl Dice {
        fn of(&mut self, sides: u64) -> usize {
            self.0 = (self.0.wrapping_mul(6_364_136_223_846_793_005))
                .wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 33) % sides) as usize
        }
    }
    let mut random = Dice(7);
    let words = [
        "ferry",
        r#"a \"quay\""#,
        "{",
        "]",
        "a: b",
        "",
        "Größe",
        r"\\",
    ];
    fn value(random: &mut Dice, deep: u32, words: &[&str], gap: &dyn Fn(u32) -> String) -> String {
        let text = |random: &mut Dice| format!("\"{}\"", words[random.of(words.len() as u64)]);
        match random.of(if deep < 5 { 9 } else { 5 }) {
            0 => "true".into(),
            1 => "null".into(),
            2 => "-12.5e3".into(),
            3 | 4 => text(random),
            kind => {
                let count = random.of(4);
                let all: Vec<_> = (0..count)
                    .map(|_| {
                        let key = text(random);
                        let inside = value(random, deep + 1, words, gap);
                        match kind {
                            5 | 6 => format!("{}{inside}", gap(deep + 1)),
                            _ => format!("{}{key}: {inside}", gap(deep + 1)),
                        }
                    })
                    .collect();
                let (open, close) = if kind < 7 { ("[", "]") } else { ("{", "}") };
                format!("{open}{}{}{close}", all.join(","), gap(deep))
            }
        }
    }
    let usual = |deep: u32| format!("\n{}", "  ".repeat(deep as usize));
    // Several brackets close in one line, as some programs write it.
    let tight = |deep: u32| {
        if deep % 2 == 1 {
            "\n".into()
        } else {
            String::new()
        }
    };
    for round in 0..60 {
        let gap: &dyn Fn(u32) -> String = if round % 2 == 0 { &usual } else { &tight };
        let all: Vec<_> = (0..8).map(|_| value(&mut random, 1, &words, gap)).collect();
        let text = format!("[\n{}\n]\n", all.join(",\n"));
        let whole = paint(&mut painter("a.json"), &text, 0, text.len() as u64);
        let json = painter("a.json").by_line.unwrap();
        let mut blocks = Blocks::default();
        let mut rows = Rows::new(text.as_bytes(), &mut blocks, Encoding::Utf8.unit(), 0).unwrap();
        let alone = painter("a.json")
            .paint_by_line(
                &json,
                &mut rows,
                Encoding::Utf8,
                (0, u64::MAX),
                true,
                &AtomicBool::new(false),
            )
            .unwrap()
            .unwrap();
        for (a, b) in whole.iter().zip(&alone) {
            let line = text[a.0 as usize..].lines().next().unwrap();
            assert_eq!(a, b, "{line}, after {}", before_json(line));
        }
        assert_eq!(whole.len(), alone.len());
    }
}

/// A large file is painted where somebody looks, also right at its end, and nothing above is read for it.
#[test]
fn a_large_json_file_has_its_colours_at_once() {
    let one = "  {\n    \"name\": \"ferry\",\n    \"seats\": 120\n  },\n";
    let text = format!("[\n{}  null\n]\n", one.repeat(5 << 20 >> 5));
    assert!(text.len() as u64 > MOST);
    let from = text.len() as u64 - one.len() as u64 - 9;
    let begun = Instant::now();
    let painted = paint(&mut painter("a.json"), &text, from, text.len() as u64);
    assert!(
        begun.elapsed() < Duration::from_secs(1),
        "{:?}",
        begun.elapsed()
    );
    let words = words(&text, &painted);
    assert!(words.contains(&("ferry".to_string(), STRING)), "{words:?}");
    let key = words
        .iter()
        .find(|(w, _)| w.contains("name"))
        .expect("the key");
    assert_ne!(key.1, STRING, "a key isn't a text");
    // Program code of that size still has none: a comment can begin anywhere.
    let code = "let x = 1;\n".repeat(500_000);
    assert!(paint_or_not(&mut painter("a.rs"), &code, 0, 100).is_none());
}
