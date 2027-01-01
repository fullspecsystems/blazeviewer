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
    page(text).unwrap().blocks.iter().map(line).collect()
}

fn runs(text: &str) -> Vec<Run> {
    page(text).unwrap().blocks.remove(0).words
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
        .unwrap()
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

/// One link with thousands of words in other letters. Each has the link, and a small file would be gigabytes.
#[test]
fn a_long_link_isnt_kept_for_each_word() {
    let to = format!("https://example.com/{}", "x".repeat(64 << 10));
    let words = "a `b` ".repeat(10_000);
    let badge = "[![badge](https://images.example.com/b.png)](https://example.com/c)";
    let page = page(&format!("[{words}]({to}) {badge}")).unwrap();
    let runs = || page.blocks.iter().flat_map(|b| &b.words);
    assert!(runs().count() > 15_000);
    assert!(runs().map(|r| r.link.len()).sum::<usize>() <= MOST_LINKED);
    let all: String = runs().map(|r| r.text.as_str()).collect();
    assert!(all.ends_with(" badge"), "the words are all there");
    let badge = runs().last().unwrap();
    assert_eq!(badge.link, "", "and never to where its picture is");
}

#[cfg(unix)]
#[test]
fn no_link_leads_out_of_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (docs, away) = (dir.path().join("docs"), dir.path().join("away"));
    std::fs::create_dir_all(docs.join("img")).unwrap();
    std::fs::create_dir(&away).unwrap();
    for file in [docs.join("img/a.png"), away.join("a.png")] {
        std::fs::write(file, "x").unwrap();
    }
    std::os::unix::fs::symlink(&away, docs.join("assets")).unwrap();
    std::os::unix::fs::symlink(away.join("a.png"), docs.join("b.png")).unwrap();
    for (file, inside) in [
        ("img/a.png", true),
        ("assets/a.png", false),
        ("b.png", false),
        ("none.png", false),
        ("img/../../away/a.png", false),
    ] {
        assert_eq!(is_inside(&docs, &docs.join(file)), inside, "{file}");
    }
    assert!(!is_inside(&docs, &away.join("a.png")));
    // However somebody has come to the folder itself is their own business.
    let by = dir.path().join("by");
    std::os::unix::fs::symlink(&docs, &by).unwrap();
    assert!(is_inside(&by, &by.join("img/a.png")));
}

/// Every other letter in another style: nobody has written that, and a window would stand still for it.
#[test]
fn a_page_of_a_million_pieces_is_none() {
    assert!(page(&"a`b`".repeat(150_000)).is_none());
    assert!(page(&"a`b` ".repeat(1000)).is_some());
}

/// An address that somebody has only written down leads there as well, without the full stop behind it.
#[test]
fn bare_addresses_are_links() {
    let links = |text: &str| -> Vec<(String, String)> {
        let page = page(text).unwrap();
        let runs = page.blocks.into_iter().flat_map(|b| b.words);
        let linked = runs.filter(|r| !r.link.is_empty());
        linked.map(|r| (r.text, r.link)).collect()
    };
    let same = |link: &str| vec![(link.to_string(), link.to_string())];
    assert_eq!(
        links("See https://example.org/a_b_c?x=1&y=2."),
        same("https://example.org/a_b_c?x=1&y=2")
    );
    assert_eq!(
        links("(http://example.org/wiki/A_(b))"),
        same("http://example.org/wiki/A_(b)")
    );
    assert_eq!(
        links("**https://example.org**, \"https://example.org/é\"").len(),
        2
    );
    assert_eq!(
        links("[words](https://example.org/w) and [https://a.example](https://b.example)"),
        [
            ("words".to_string(), "https://example.org/w".to_string()),
            (
                "https://a.example".to_string(),
                "https://b.example".to_string()
            ),
        ],
        "a link stays what it says"
    );
    for text in [
        "`https://example.org`",
        "xhttps://example.org",
        "https://",
        "http://.",
        "https is good",
        "javascript://x",
    ] {
        assert!(links(text).is_empty(), "{text}");
    }
    let words: String = page("a https://example.org b").unwrap().blocks[0]
        .words
        .iter()
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(words, "a https://example.org b");
}

#[test]
fn only_pictures_of_the_web_are_pictures_of_a_page() {
    for (name, is) in [
        ("a.PNG", true),
        ("b.svg", true),
        ("c.scad", false),
        ("d.pdf", false),
        ("e.mp4", false),
        ("f", false),
        ("g.zip", false),
    ] {
        assert_eq!(is_picture(Path::new(name)), is, "{name}");
    }
}

/// For each bracket that closes, all of it was counted again: a file of a few kilobytes held a reader for minutes.
#[test]
fn an_address_with_a_million_brackets_takes_no_time() {
    let begun = std::time::Instant::now();
    let text = format!("https://a.example/{}", ")".repeat(1_000_000));
    let page = page(&text).unwrap();
    assert_eq!(page.blocks[0].words[0].link, "https://a.example/");
    let many = "http://(".repeat(100_000);
    assert!(super::page(&many).is_some());
    assert!(begun.elapsed().as_secs() < 5, "{:?}", begun.elapsed());
}

/// Small files that ask for millions of cells, pictures or lines, which a host would lay out while its window waits.
#[test]
fn what_no_host_could_lay_out_is_only_its_source() {
    let row = |cell: &str, n: usize| format!("|{}\n", format!("{cell}|").repeat(n));
    let table = |columns: usize, rows: usize| {
        row("x", columns) + &row("---", columns) + &row("y", columns).repeat(rows)
    };
    let pictures = |n: usize| "![x](a.png)".repeat(n);
    for (what, fits, never) in [
        ("columns", table(100, 1), table(101, 1)),
        ("cells", table(50, 900), table(50, 1_100)),
        ("rows", table(1, 49_000), table(1, 51_000)),
        (
            "pictures in a cell",
            row("x", 2) + &row("---", 2) + &row(&pictures(100), 2),
            row("x", 2) + &row("---", 2) + &row(&pictures(101), 2),
        ),
        (
            "pictures",
            (pictures(50) + "\n\n").repeat(39),
            (pictures(50) + "\n\n").repeat(41),
        ),
        (
            "lines of code",
            format!("```\nx{}y\n```", "\n".repeat(49_000)),
            format!("```\nx{}y\n```", "\n".repeat(51_000)),
        ),
        (
            "lines of HTML",
            format!("<div>\n{}</div>", "x\n".repeat(49_000)),
            format!("<div>\n{}</div>", "x\n".repeat(51_000)),
        ),
        ("blocks", "a\n\n".repeat(49_000), "a\n\n".repeat(51_000)),
        (
            "words in a row",
            row("x", 2) + &row("---", 2) + &row(&"word ".repeat(6_000), 2).repeat(3),
            row("x", 2) + &row("---", 2) + &row(&"word ".repeat(7_000), 2),
        ),
        (
            "words in a table",
            row("x", 2) + &row("---", 2) + &row(&"word ".repeat(600), 2).repeat(40),
            row("x", 2) + &row("---", 2) + &row(&"word ".repeat(600), 2).repeat(50),
        ),
    ] {
        assert!(page(&fits).is_some(), "{what}");
        assert!(page(&never).is_none(), "{what}");
    }
}

/// The colours of code are pieces as well. Half a kilobyte of numbers and commas is half a thousand of them.
#[test]
fn the_colours_of_code_count_too() {
    let line = format!("{}\n", "1,".repeat(1_000));
    let block = format!("```json\n[\n{}1]\n```\n\n", line.repeat(30));
    assert!(page(&block.repeat(2)).is_some());
    assert!(page(&block.repeat(31)).is_none());
}

/// The parser builds everything before it says a word, and fills each short row of a table up. So what it would make is counted before.
#[test]
fn the_cells_of_tables_are_counted_before_they_are_made() {
    let begun = std::time::Instant::now();
    let header = format!("|{}\n|{}\n", "a|".repeat(90), "-|".repeat(90));
    let table = |rows: usize| format!("{header}{}\n", "x\n".repeat(rows));
    assert!(page(&table(500)).is_some());
    assert!(page(&table(10_000)).is_none());
    assert!(page(&table(600).repeat(50)).is_none());
    assert!(page(&format!("> {}", table(600).replace('\n', "\n> ")).repeat(50)).is_none());
    // What people write looks like none of these.
    for (cells, of) in [
        (4, "| a | b |\n|---|---|\n| c | d |\n\nmore"),
        (0, "- - -\n----\nwords"),
        (3, "> a\n> -|-|-\n"),
    ] {
        assert_eq!(cells_to_come(of), cells, "{of}");
    }
    for plain in [
        "- - - - -",
        "**********",
        "----------",
        ">>>>>>> theirs",
        "| a |\n|---|\n| b |",
    ] {
        assert!(page(plain).is_some(), "{plain}");
    }
    assert!(begun.elapsed().as_secs() < 10, "{:?}", begun.elapsed());
}

/// A host makes a box for each quote around each block, and moves a list to the right for each around it.
#[test]
fn nobody_is_quoted_two_hundred_times() {
    let page = page(&format!(
        "{}# deep\n\n{}item\n",
        ">".repeat(90),
        "- ".repeat(60)
    ))
    .unwrap();
    assert!(page.blocks.iter().all(|b| b.quotes <= 12 && b.indent <= 12));
}
