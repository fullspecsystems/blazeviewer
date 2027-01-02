use std::sync::atomic::AtomicBool;
use std::time::Instant;

use proptest::prelude::*;

use super::super::find::{find, Found, Needle};
use super::*;

const SIGNS: How = How {
    capitals: false,
    pattern: true,
};
const STRICT: How = How {
    capitals: true,
    pattern: true,
};

fn all(text: &[u8], what: &str, how: How, encoding: Encoding, start: u64) -> Found {
    let needle = Needle::new(what, encoding, how).expect("something to look for");
    let found = Finding::default();
    find(
        &mut &text[..],
        0,
        start,
        &needle,
        &found,
        &AtomicBool::new(false),
    )
    .unwrap();
    let found = lock(&found).clone();
    assert!(found.done);
    found
}

fn words(text: &str, what: &str, how: How) -> Vec<String> {
    let found = all(text.as_bytes(), what, how, Encoding::Utf8, 0);
    let all = found.between(0, u64::MAX);
    all.map(|(a, b)| text[a as usize..b as usize].to_string())
        .collect()
}

#[test]
fn an_expression_finds_what_it_finds_in_advanced_rename() {
    let text = "Größe 12 x 34\r\ngröße 5\n\nEnde 6";
    assert_eq!(words(text, r"\d+", SIGNS), ["12", "34", "5", "6"]);
    assert_eq!(words(text, r"größe", SIGNS), ["Größe", "größe"]);
    assert_eq!(words(text, r"größe", STRICT), ["größe"]);
    assert_eq!(
        words(text, r"\w+$", SIGNS),
        ["34", "5", "6"],
        "before the \\r"
    );
    assert_eq!(words(text, r"^\w+", SIGNS), ["Größe", "größe", "Ende"]);
    assert_eq!(words(text, r"\bg\S+", STRICT), ["größe"]);
    assert_eq!(words(text, r"x|ende", SIGNS), ["x", "Ende"]);
    // Nothing goes on in the next line, whatever somebody types.
    assert_eq!(words("a  \n  b", r"\s+", SIGNS), ["  ", "  "]);
    assert_eq!(words("a\nb", r"a[^x]*b", SIGNS), [""; 0]);
    // What matches nothing has no places.
    assert_eq!(words("baab", "a*", SIGNS), ["aa"]);
    assert_eq!(words("abc", "^", SIGNS), [""; 0]);
}

#[test]
fn capitals_count_when_somebody_wants_it() {
    let how = How {
        capitals: true,
        pattern: false,
    };
    assert_eq!(words("Ferry ferry FERRY", "ferry", how), ["ferry"]);
    assert_eq!(words("a.b aXb", "a.b", how), ["a.b"], "a dot is a dot");
    let text = Encoding::Utf16Le.encode("Über über").unwrap();
    assert_eq!(all(&text, "über", how, Encoding::Utf16Le, 0).len(), 1);
}

/// Somebody is typing. What's wrong is said as in Advanced Rename, and nothing is looked for yet.
#[test]
fn an_unfinished_expression_says_so() {
    assert_eq!(whats_wrong("(a", SIGNS), Some("There's a ( without its )."));
    assert!(Needle::new("(a", Encoding::Utf8, SIGNS).is_none());
    assert!(Needle::new("[a", Encoding::Cp437, SIGNS).is_none());
    assert_eq!(whats_wrong("(a)", SIGNS), None);
    assert_eq!(whats_wrong("(a", How::default()), None, "it's only text");
}

/// In every encoding the same letters are found, at their own bytes.
#[test]
fn older_encodings_know_expressions_too() {
    let text = "one é Two 34\nÉ four 5";
    for encoding in Encoding::ALL {
        let Some(bytes) = encoding.encode(text) else {
            continue;
        };
        for start in [0, 6, bytes.len() as u64] {
            let found = all(&bytes, r"é \w+|\d+$", SIGNS, encoding, start);
            let found = found.between(0, u64::MAX);
            let found = found.map(|(a, b)| encoding.decode(&bytes[a as usize..b as usize]));
            let found: Vec<_> = found.collect();
            assert_eq!(
                found,
                ["é Two", "34", "É four", "5"],
                "{encoding:?}, {start}"
            );
        }
    }
    let text = Encoding::ShiftJis.encode("日本語のテキスト123").unwrap();
    let found = all(&text, r"[ァ-ヶ]+\d", SIGNS, Encoding::ShiftJis, 0);
    assert_eq!(found.between(0, 99).collect::<Vec<_>>(), [(8, 17)]);
}

/// A file with one endless line: whatever somebody types, it takes a moment and no longer.
#[test]
fn an_endless_line_takes_no_longer() {
    let text = "a b c d ".repeat(200_000) + "zz";
    let begun = Instant::now();
    for what in [r"a[^x]*zz", r".*", r"(a|b|c| )+d", r"[^x]*q", r"\w"] {
        let at = [0, 1_048_577];
        let found = at.map(|at| {
            let found = all(text.as_bytes(), what, SIGNS, Encoding::Utf8, at);
            let all: Vec<_> = found.between(0, u64::MAX).collect();
            all
        });
        if what == r"a[^x]*zz" {
            assert!(!found[0].is_empty(), "at its end");
            assert!(found[0].iter().all(|p| p.1 - p.0 <= 2 * FAR as u64));
        }
    }
    let took = begun.elapsed();
    assert!(took.as_secs() < 30, "{took:?}");
}

#[test]
fn a_page_is_searched_the_same_way() {
    let text = "Größe 12\nx 3";
    assert_eq!(places(text, r"\d+", SIGNS, 10), [8..10, 13..14]);
    assert_eq!(places(text, r"\d+", SIGNS, 1), vec![8..10; 1]);
    assert_eq!(places(text, "größe", How::default(), 10), vec![0..7; 1]);
    assert_eq!(places(text, ".", How::default(), 10), [0..0; 0]);
    assert_eq!(places(text, "(", SIGNS, 10), [0..0; 0]);
}

proptest! {
    /// From wherever it began and across the edges of the parts: the same as line by line in the whole text.
    #[test]
    fn nothing_is_missed_at_an_edge(
        lines in proptest::collection::vec("[ab1 é]{0,12}", 1..40),
        fill in 0usize..3000,
        start in 0u64..1_200_000,
        which in 0usize..6,
    ) {
        let what = [r"a\d", r"\bé+", r"[^a]+", r"^b.*1$", r"(a|é)b?", r"\s+\w"][which];
        // The edge of the first part lies among the lines.
        let filler = "-".repeat(99) + "\n";
        let text = filler.repeat(10_485) + &"-".repeat(fill % 80) + "\n" + &lines.join("\n");
        let found = all(text.as_bytes(), what, SIGNS, Encoding::Utf8, start);
        let found: Vec<_> = found.between(0, u64::MAX).map(|p| p.0 as usize..p.1 as usize).collect();
        prop_assert_eq!(found, places(&text, what, SIGNS, usize::MAX));
    }
}
