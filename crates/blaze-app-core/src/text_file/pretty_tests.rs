use super::*;
use proptest::prelude::*;

/// All but the spaces: formatting adds only those.
fn bare(text: &str) -> String {
    text.split_whitespace().collect()
}

#[test]
fn a_squeezed_drawing_gets_a_line_for_each_tag() {
    let small = r##"<?xml version="1.0"?><!-- a boat --><svg viewBox="0 0 4 4"><defs><style>.a,.b{fill:#fff;stroke:red}.c{fill:url(#sky)}</style></defs><g id="x"><path d="M0 0h4"/><path d="M1 1"></path></g><text x="1">Two <tspan>words</tspan></text></svg>"##;
    let tidy = r##"<?xml version="1.0"?>
<!-- a boat -->
<svg viewBox="0 0 4 4">
  <defs>
    <style>
      .a,
      .b {
        fill: #fff;
        stroke: red
      }

      .c {
        fill: url(#sky)
      }
    </style>
  </defs>
  <g id="x">
    <path d="M0 0h4"/>
    <path d="M1 1"></path>
  </g>
  <text x="1">Two <tspan>words</tspan></text>
</svg>
"##;
    assert_eq!(markup(small).unwrap(), tidy);
    assert_eq!(markup(tidy).unwrap(), tidy, "once is enough");
    assert!(is_squeezed(Kind::Markup, small) && !is_squeezed(Kind::Markup, tidy));
}

#[test]
fn a_wide_tag_has_a_line_for_each_attribute() {
    let wide = format!(
        "<a><path fill='red  blue' d=\"{}\" id=\"x\" /></a>",
        "M0 0 ".repeat(40)
    );
    let made = markup(&wide).unwrap();
    let lines: Vec<&str> = made.lines().collect();
    assert_eq!(lines[..3], ["<a>", "  <path", "    fill='red  blue'"]);
    assert!(lines[3].starts_with("    d=\"M0 0 M0 0"));
    assert_eq!(lines[4..], ["    id=\"x\" />", "</a>"]);
}

/// Signs that end something only outside of quotes and comments, and what has to stay as it is.
#[test]
fn what_means_something_stays() {
    for (text, made) in [
        ("<a t=\"1 > 0\"><b/></a>", "<a t=\"1 > 0\">\n  <b/>\n</a>\n"),
        (
            "<a><!-- <b> --><b/></a>",
            "<a>\n  <!-- <b> -->\n  <b/>\n</a>\n",
        ),
        ("<a><![CDATA[<b> & ]]></a>", "<a><![CDATA[<b> & ]]></a>\n"),
        (
            "<a xml:space=\"preserve\"> <b/> </a>",
            "<a xml:space=\"preserve\"> <b/> </a>\n",
        ),
        (
            "<!DOCTYPE a [<!ENTITY x \"1>\">]><a>&x;</a>",
            "<!DOCTYPE a [<!ENTITY x \"1>\">]>\n<a>&x;</a>\n",
        ),
        (
            "\u{FEFF}<a>\u{e9} <i>b</i>, c</a>",
            "<a>\u{e9} <i>b</i>, c</a>\n",
        ),
        (
            "<a><b> </b><c></c></a>",
            "<a>\n  <b> </b>\n  <c></c>\n</a>\n",
        ),
    ] {
        assert_eq!(markup(text).unwrap(), made, "{text}");
    }
}

#[test]
fn what_isnt_well_formed_says_where() {
    for (text, at) in [
        ("<a><b></a>", 6),
        ("<a>", 0),
        ("</a>", 0),
        ("<a/> words", 4),
        ("<a b=\"1/>", 0),
        ("<a><!-- b</a>", 3),
        ("words", 0),
        ("", 0),
        ("< a/>", 0),
    ] {
        assert_eq!(markup(text), Err(Trouble::Broken(Broken(at))), "{text}");
    }
    // Nested without end: a small file, and a page of spaces for each line.
    let deep = "<a>".repeat(200_000) + &"</a>".repeat(200_000);
    assert_eq!(markup(&deep), Err(Trouble::TooLarge));
}

#[test]
fn css_has_a_line_for_each_value() {
    let small = "@charset \"utf-8\";/* a; b{ */a:hover,a[href=\"x,y\"]{color:red;background:url(data:image/png;base64,AA{}=);;margin:0}@media (min-width:1px) and (x:1){.b{content:\"}\";--c:}}.e{}";
    let tidy = "@charset \"utf-8\";\n/* a; b{ */\na:hover,\na[href=\"x,y\"] {\n  color: red;\n  background: url(data:image/png;base64,AA{}=);\n  margin: 0\n}\n\n@media (min-width:1px) and (x:1) {\n  .b {\n    content: \"}\";\n    --c:\n  }\n}\n\n.e {}\n";
    assert_eq!(css(small).unwrap(), tidy);
    assert_eq!(css(tidy).unwrap(), tidy, "once is enough");
    for odd in [
        "",
        "}}}",
        "a{b:c",
        "a{\"",
        "/*",
        "url(",
        "a{b:\\",
        "\u{e9}{\u{e9}:\u{e9}}",
        "@import url(x.css)",
    ] {
        assert_eq!(
            bare(&css(odd).unwrap()),
            bare(odd).replace(";;", ";"),
            "{odd}"
        );
    }
}

#[test]
fn only_what_a_program_squeezed_is_squeezed() {
    let values: Vec<String> = (0..90)
        .map(|n| format!("{{\"id\":{n},\"on\":true}}"))
        .collect();
    assert!(is_squeezed(Kind::Json, &format!("[{}]", values.join(","))));
    assert!(!is_squeezed(
        Kind::Json,
        &format!("[\n{}\n]", values.join(",\n"))
    ));
    assert!(
        !is_squeezed(Kind::Json, "{\"b\":1}"),
        "it's read at a glance"
    );
    let long = format!("{{\n  \"image\": \"{}\"\n}}", "A,\\\"{".repeat(3000));
    assert!(
        !is_squeezed(Kind::Json, &long),
        "one long value in a tidy file"
    );

    let rules = ".a{color:red;margin:0}".repeat(40);
    assert!(is_squeezed(Kind::Css, &rules));
    assert!(is_squeezed(
        Kind::Css,
        &format!("/* who made it */\n{rules}")
    ));
    assert!(!is_squeezed(Kind::Css, &css(&rules).unwrap()));

    // Written by hand, with a path of thousands of points.
    let path = format!(
        "<svg>\n  <path d=\"{}\"/>\n  <g><path/></g>\n  <a/>\n</svg>",
        "1 2 ".repeat(9000)
    );
    assert!(!is_squeezed(Kind::Markup, &path));
    assert!(is_squeezed(Kind::Markup, "<svg><path d=\"M0 0\"/></svg>"));
    assert!(!is_squeezed(Kind::Markup, "<svg/>") && !is_squeezed(Kind::Markup, ""));
}

proptest! {
    /// Whatever is in a file, only spaces come in or go, and nothing makes it stop.
    #[test]
    fn nothing_is_lost(text in "[<>/a-c \n\"'={};:,()*!\\[\\]\u{e9}-]{0,80}") {
        if let Ok(made) = markup(&text) {
            prop_assert_eq!(bare(&made), bare(text.trim_start_matches('\u{FEFF}')));
            prop_assert_eq!(markup(&made).unwrap(), made);
        }
        let all = |t: &str| bare(t).replace(';', "");
        prop_assert_eq!(all(&css(&text).unwrap()), all(&text));
    }

    #[test]
    fn a_tidy_file_stays_tidy(depth in 1usize..6, wide in 1usize..5) {
        let mut text = "<x y=\"1\"/>".repeat(wide);
        for n in 0..depth {
            text = format!("<n{n}>{text}</n{n}>");
        }
        let made = markup(&text).unwrap();
        prop_assert_eq!(made.lines().count(), 2 * depth + wide);
        prop_assert_eq!(markup(&made).unwrap(), made.clone());
        prop_assert!(!is_squeezed(Kind::Markup, &made));
    }
}

/// Each rule looked at all that comes after it, or at all the room before it. A megabyte took minutes.
#[test]
fn css_takes_as_long_as_its_long() {
    let begun = std::time::Instant::now();
    let room = " ".repeat(1_000_000);
    assert!(css(&format!("{}{room}", "{}".repeat(200_000))).is_ok());
    assert!(css(&format!("{room}a{}", "/**/".repeat(200_000))).is_ok());
    assert!(begun.elapsed().as_secs() < 10, "{:?}", begun.elapsed());
}

/// What stands between two tags can be all that somebody has written there.
#[test]
fn a_space_that_is_the_value_stays() {
    for (text, has) in [
        ("<a><b> </b><c>x</c></a>", "<b> </b>"),
        ("<a><b></b><c>x</c></a>", "<b></b>"),
        ("<a><b>\n  </b><c>x</c></a>", "<b>\n  </b>"),
        (
            "<svg><text><tspan>one</tspan> <tspan>two</tspan></text></svg>",
            "<text><tspan>one</tspan> <tspan>two</tspan></text>",
        ),
    ] {
        let made = markup(text).unwrap();
        assert!(made.contains(has), "{made}");
        assert_eq!(markup(&made).unwrap(), made);
    }
}
