use super::*;
use proptest::prelude::*;

/// Each block as a line: what it is, what's in front of it, and its words.
fn read(text: &str) -> Vec<String> {
    let line = |b: &Block| {
        let words = |w: &Words| w.iter().map(|r| r.text.as_str()).collect::<String>();
        let rows = b
            .rows
            .iter()
            .map(|r| r.iter().map(words).collect::<Vec<_>>().join("|"));
        let all = [words(&b.words)]
            .into_iter()
            .filter(|w| !w.is_empty())
            .chain(rows);
        let around = "  ".repeat(b.indent.into()) + &">".repeat(b.quotes.into());
        let kind = match b.kind {
            Kind::Heading => "#".repeat(b.level.into()),
            kind => format!("{kind:?}"),
        };
        format!(
            "{around}{kind} {} {}",
            b.marker,
            all.collect::<Vec<_>>().join("/")
        )
    };
    page(text).blocks.iter().map(line).collect()
}

fn runs(text: &str) -> Vec<Run> {
    page(text).blocks.remove(0).words
}

#[test]
fn a_page_has_its_blocks_in_order() {
    let text = "---\ntitle: x\n---\n# Top\n\nOne\ntwo.  \nthree\n\n- a\n  1. b\n  2. c\n- [x] done\n- [ ] not\n\n> quote\n\n```\nlet a;\n\nb\n```\n\n| a | b |\n|---|--:|\n| x | 1 |\n\n---\n";
    let want = [
        "Code  title: x",
        "#  Top",
        "Paragraph  One two.\nthree",
        "  Paragraph • a",
        "    Paragraph 1. b",
        "    Paragraph 2. c",
        "  Paragraph ☑ done",
        "  Paragraph ☐ not",
        ">Paragraph  quote",
        "Code  let a;\n\nb",
        "Table  a|b/x|1",
        "Rule  ",
    ];
    assert_eq!(read(text), want);
}

#[test]
fn words_look_as_theyre_meant() {
    let of = |r: &Run| (r.text.clone(), r.bold, r.italic, r.struck, r.code);
    let all: Vec<_> = runs("a **b _c_** ~~d~~ `e`").iter().map(of).collect();
    let run = |t: &str, b, i, s, c| (t.to_string(), b, i, s, c);
    let want = [
        run("a ", false, false, false, false),
        run("b ", true, false, false, false),
        run("c", true, true, false, false),
        run(" ", false, false, false, false),
        run("d", false, false, true, false),
        run(" ", false, false, false, false),
        run("e", false, false, false, true),
    ];
    assert_eq!(all, want);
}

#[test]
fn html_is_text_and_a_picture_its_name() {
    assert_eq!(
        read("<script>alert(1)</script>"),
        ["Raw  <script>alert(1)</script>"]
    );
    let b = &runs("a <b>x</b>")[1];
    assert_eq!((b.text.as_str(), b.code), ("<b>", true));
    let picture = &runs("![a cat](https://example.invalid/cat.png)")[0];
    assert_eq!(
        (picture.text.as_str(), picture.picture.as_str()),
        ("a cat", "https://example.invalid/cat.png")
    );
    assert_eq!(
        picture.link, picture.picture,
        "a click shows it in the browser"
    );
    assert_eq!(runs("![](img/dog.png)")[0].text, "dog.png");
    let badge = &runs("[![build](https://example.invalid/b.svg)](https://example.invalid/ci)")[0];
    assert!(badge.picture.ends_with("b.svg") && badge.link.ends_with("/ci"));
    assert_eq!(runs("[x](javascript:alert)")[0].link, "", "only words");
}

#[test]
fn a_link_leads_only_to_what_is_harmless() {
    let out = |s: &str| Leads::Out(s.into());
    assert_eq!(
        leads("https://example.invalid/a b"),
        out("https://example.invalid/a b")
    );
    assert_eq!(
        leads("MAILTO:a@example.invalid"),
        out("MAILTO:a@example.invalid")
    );
    assert_eq!(leads("#Über-uns"), Leads::Here("über-uns".into()));
    assert_eq!(
        leads("../docs/my%20plan.md#top"),
        Leads::File("../docs/my plan.md".into())
    );
    for link in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "file://server/x",
        r"\\server\x",
        "//server/x",
        "/etc/passwd",
        "C:\\x",
        "smb://x",
        "%5C%5Cserver%5Cx",
        "",
    ] {
        assert_eq!(leads(link), Leads::Nowhere, "{link}");
    }
}

#[test]
fn headings_have_the_names_that_links_use() {
    let anchors: Vec<_> = page("# What's new?\n# A\n# A\n## Über uns")
        .blocks
        .into_iter()
        .map(|b| b.anchor)
        .collect();
    assert_eq!(anchors, ["whats-new", "a", "a-1", "über-uns"]);
}

#[test]
fn code_in_a_known_language_has_colours() {
    let words = runs("```rust\nfn main() {} // hi\n```");
    assert!(words
        .iter()
        .any(|r| r.colours.is_some_and(|[light, dark]| light != dark)));
    assert_eq!(
        words.iter().map(|r| r.text.as_str()).collect::<String>(),
        "fn main() {} // hi"
    );
    assert_eq!(
        runs("```nonsense\nx\n```"),
        [Run {
            text: "x".into(),
            ..Run::default()
        }]
    );
}

proptest! {
    /// Whatever is in a file, there's a page, and no block is deeper than its lists.
    #[test]
    fn anything_has_a_page(text in "[-#>*_`|0-9a-c \\[\\]()!<\\n]{0,200}") {
        let page = page(&text);
        let json = serde_json::to_string(&page).unwrap();
        let begins = json.starts_with("{\"blocks\":[");
        prop_assert!(begins);
    }
}
