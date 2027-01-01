use super::*;
use proptest::prelude::*;
use std::cell::RefCell;

thread_local! {
    static FONT: RefCell<Option<TextFont>> = RefCell::new(TextFont::open(""));
}

/// `None` on a PC without a monospace font, which Windows never is.
fn with<R>(f: impl FnOnce(&mut TextFont) -> R) -> Option<R> {
    let got = FONT.with(|font| font.borrow_mut().as_mut().map(f));
    assert!(got.is_some() || cfg!(not(windows)));
    if got.is_none() {
        eprintln!("no monospace font here: skipped");
    }
    got
}

fn line(text: &str) -> Option<Line> {
    with(|f| f.line(text, &[], 26.0, true))
}

#[test]
fn every_letter_has_its_column() {
    let Some(sizes) = with(|f| f.sizes(26.0)) else {
        return;
    };
    assert!(sizes.ascent > sizes.descent && sizes.descent > 0.0);
    let text = "if x { WiWi.. } // 0O 1lI";
    let line = line(text).unwrap();
    for at in 0..text.len() as u32 {
        let [(x, end)] = line.parts(at, at + 1)[..] else {
            panic!("{at}");
        };
        assert!((x - at as f32 * sizes.advance).abs() < 0.1, "{at}: {x}");
        assert!((end - x - sizes.advance).abs() < 0.1);
        // The left half of a letter is the place before it, the right one the place after it.
        assert_eq!(line.place_at(x + 0.3 * sizes.advance), at as usize);
        assert_eq!(line.place_at(x + 0.7 * sizes.advance), at as usize + 1);
    }
    assert_eq!(line.place_at(-50.0), 0);
    assert_eq!(line.place_at(1e6), text.len());
    assert_eq!(line.parts(3, 7), line.parts(3, 7));
    assert_eq!(line.parts(3, 7).len(), 1, "one piece");
    assert!(line.parts(4, 4).is_empty());
}

/// A comma after a bold word is an ordinary comma. The text library overlooks a change back to the line's own font in the middle of
/// a word.
#[test]
fn a_word_s_kind_ends_with_it() {
    let slanted = Styled {
        from: 0,
        to: 3,
        bold: true,
        italic: true,
    };
    // One with a file of its own for bold, where there is one.
    let Some(mut font) = TextFont::open("Consolas") else {
        return;
    };
    let mut letters = |styles: &[Styled]| {
        let line = font.line("u64,", styles, 26.0, true);
        line.glyphs.iter().map(|g| g.key).collect::<Vec<_>>()
    };
    let both = (letters(&[]), letters(&[slanted]));
    assert_ne!(
        both.0[0].font_weight, both.1[0].font_weight,
        "the word is bold"
    );
    assert_eq!(both.0[3].font_id, both.1[3].font_id);
    assert_eq!(both.0[3].font_weight, both.1[3].font_weight);
}

/// Many matches are found in one go, and each is where it would be by itself.
#[test]
fn many_places_are_where_each_of_them_is() {
    let text = "ab \u{5D0}\u{5D1} ae\u{301}b aaaa";
    let Some(line) = line(text) else { return };
    let places = [
        (0, 1),
        (1, 5),
        (6, 8),
        (8, 9),
        (9, 12),
        (13, 14),
        (14, 15),
        (16, 17),
    ];
    let mut each = Vec::new();
    for (n, (from, to)) in places.iter().enumerate() {
        each.extend(line.parts(*from, *to).into_iter().map(|(a, b)| (n, a, b)));
    }
    let mut all = line.each_part(&places);
    all.sort_by_key(|p| p.0);
    assert_eq!(all, each);
    assert!(line.each_part(&[]).is_empty() && line.each_part(&[(8, 8)]).is_empty());
}

/// A row without line breaks can have thousands of matches, and they're drawn with each frame.
#[test]
fn thousands_of_matches_take_no_time() {
    let text = "a".repeat(8190) + "\u{E9}";
    let Some(line) = line(&text) else { return };
    let places: Vec<(u32, u32)> = (0..8190).map(|n| (n, n + 1)).collect();
    let begun = std::time::Instant::now();
    assert_eq!(line.each_part(&places).len(), places.len());
    // One by one it took over a second in a build like this one.
    assert!(begun.elapsed() < std::time::Duration::from_millis(200));
}

/// A font that stays on the drive would be read by the window's thread.
#[test]
fn a_font_is_in_memory_or_isnt_used() {
    let dir = std::env::temp_dir().join(format!("blaze_text_font_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str, bytes: u64| {
        let path = dir.join(name);
        std::fs::File::create(&path)
            .unwrap()
            .set_len(bytes)
            .unwrap();
        Source::File(path)
    };
    assert!(matches!(
        in_memory(file("a.ttf", 9)),
        Some(Source::Binary(_))
    ));
    assert!(in_memory(file("large.ttf", MAX_READ + 1)).is_none());
    assert!(in_memory(Source::File(dir.join("missing.ttf"))).is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_line_without_letters_is_empty() {
    let Some(line) = line("") else { return };
    assert_eq!(line, Line::default());
    assert_eq!((line.place_at(5.0), line.parts(0, 1).len()), (0, 0));
}

#[test]
fn hebrew_runs_from_right_to_left() {
    // Each letter takes two bytes. The first one is on the right.
    let Some(line) = line("\u{5D0}\u{5D1}\u{5D2}") else {
        return;
    };
    let x = |at| line.parts(at, at + 2)[0].0;
    assert!(x(0) > x(2) && x(2) > x(4));
    assert_eq!(
        (line.place_at(0.5), line.place_at(line.width - 0.5)),
        (6, 0)
    );
    // What's selected in a line with both can be in two places.
    let text = "ab \u{5D0}\u{5D1} cd";
    let both = with(|f| f.line(text, &[], 26.0, true)).unwrap();
    assert_eq!(
        both.parts(0, text.len() as u32).len(),
        1,
        "all of it is one"
    );
    assert_eq!(
        both.parts(1, 5).len(),
        2,
        "from the b to the first Hebrew one"
    );
}

#[test]
fn an_accent_is_never_apart_from_its_letter() {
    let text = "ae\u{301}b";
    let Some(line) = line(text) else { return };
    assert_eq!(line.parts(1, 2), line.parts(1, 4));
    for x in 0..line.width as usize {
        assert_ne!(line.place_at(x as f32), 2);
    }
}

#[test]
fn bold_and_italic_words_have_letters_of_their_own() {
    let text = "one two six";
    let style = |from, to, bold, italic| Styled {
        from,
        to,
        bold,
        italic,
    };
    let styles = [style(0, 3, true, false), style(4, 7, false, true)];
    let Some((plain, styled)) =
        with(|f| [&[][..], &styles].map(|s| f.line(text, s, 26.0, true))).map(|[a, b]| (a, b))
    else {
        return;
    };
    assert_eq!(plain.width, styled.width);
    let same = |n: usize| plain.glyphs[n].key == styled.glyphs[n].key;
    assert!(!same(0) && !same(4) && same(8));
    let ink = |line: &Line, n: usize| {
        let picture = with(|f| f.picture(line.glyphs[n].key)).flatten().unwrap();
        match picture.ink {
            Ink::Coverage(c) => c.iter().map(|c| u32::from(*c)).sum::<u32>(),
            Ink::Own(_) => panic!("letters have no colour of their own"),
        }
    };
    assert!(ink(&styled, 0) > ink(&plain, 0) * 11 / 10, "a bold o");
}

/// Opening a font is work for a thread of its own. Drawing is the window's, and a bold word mustn't send it to the drive: that may have
/// gone to sleep, and a file can be gone.
#[test]
fn a_bold_word_doesnt_wait_for_a_file() {
    let windows = std::env::var_os("WINDIR").unwrap_or_default();
    let consolas = ["consola.ttf", "consolab.ttf"].map(|f| {
        std::fs::read(std::path::Path::new(&windows).join("Fonts").join(f)).unwrap_or_default()
    });
    let bytes: Vec<Vec<u8>> = match cfg!(windows) {
        true => consolas.into(),
        false => blaze_fonts::monospace()
            .iter()
            .map(|f| f.data.to_vec())
            .collect(),
    };
    if bytes.len() < 2 {
        return eprintln!("no bold monospace font here: skipped");
    }
    let dir = std::env::temp_dir().join(format!("blaze_bold_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |n: usize| dir.join(format!("{n}.ttf"));
    for (n, bytes) in bytes.iter().enumerate() {
        std::fs::write(path(n), bytes).unwrap();
    }
    let files = (0..bytes.len()).map(|n| Source::File(path(n))).collect();
    let mut font = TextFont::of(files).unwrap();
    std::fs::remove_dir_all(&dir).expect("no file is open any longer");
    let bold = Styled {
        from: 0,
        to: 4,
        bold: true,
        italic: false,
    };
    let [plain, bold] = [&[][..], &[bold]].map(|styles| {
        let line = font.line("oooo", styles, 60.0, true);
        match font.picture(line.glyphs[0].key).unwrap().ink {
            Ink::Coverage(c) => c.iter().map(|c| u32::from(*c)).sum::<u32>(),
            Ink::Own(_) => panic!("letters have no colour of their own"),
        }
    });
    assert!(bold > plain * 11 / 10, "{bold} {plain}");
}

#[test]
fn a_space_has_no_picture_and_an_emoji_has_its_own_colours() {
    let Some(line) = line("a \u{1F600}") else {
        return;
    };
    let pictures: Vec<_> = line
        .glyphs
        .iter()
        .map(|g| with(|f| f.picture(g.key)).flatten())
        .collect();
    assert!(matches!(
        pictures[0].as_ref().map(|p| &p.ink),
        Some(Ink::Coverage(_))
    ));
    assert_eq!(pictures[1], None);
    if cfg!(windows) {
        let emoji = pictures[2].as_ref().expect("a picture");
        assert!(
            matches!(&emoji.ink, Ink::Own(rgba) if rgba.len() == emoji.width * emoji.height * 4)
        );
    }
}

/// Every letter that Blaze's fonts have gets drawn, whichever language it's from.
#[test]
fn other_languages_have_letters() {
    if !cfg!(windows) {
        return;
    }
    for text in [
        "\u{65E5}\u{672C}\u{8A9E}",
        "\u{D55C}\u{AD6D}\u{C5B4}",
        "\u{645}\u{631}\u{62D}\u{628}\u{627}",
        "\u{939}\u{93F}\u{928}\u{94D}\u{926}\u{940}",
        "\u{E44}\u{E17}\u{E22}",
        "\u{440}\u{443}\u{441}",
        "\u{2500}\u{2588}\u{2591}\u{251C}",
    ] {
        let line = line(text).unwrap();
        assert!(line.glyphs.iter().all(|g| g.key.glyph_id != 0), "{text}");
    }
}

#[test]
fn a_font_that_is_not_here_is_the_systems() {
    let Some(family) = with(|f| f.family().to_string()) else {
        return;
    };
    assert_eq!(
        TextFont::open("No Such Font").unwrap().family(),
        family.as_str()
    );
}

#[cfg(windows)]
#[test]
fn a_font_is_found_by_its_name_and_draws_ligatures() {
    let even = even_families();
    assert!(even.iter().any(|f| f == "Consolas"), "{even:?}");
    assert!(!even.iter().any(|f| f == "Segoe UI" || f == "Arial"));
    let mut consolas = TextFont::open("Consolas").unwrap();
    assert_eq!(consolas.family(), "Consolas");
    assert_ne!(
        consolas.sizes(20.0).advance,
        TextFont::open("Courier New").unwrap().sizes(20.0).advance
    );
    if !even.iter().any(|f| f == "Cascadia Code") {
        return eprintln!("no Cascadia Code here: the rest is skipped");
    }
    let mut code = TextFont::open("Cascadia Code").unwrap();
    let text = "a -> b != c";
    let [with, without] = [true, false].map(|on| code.line(text, &[], 26.0, on));
    let ids = |l: &Line| l.glyphs.iter().map(|g| g.key.glyph_id).collect::<Vec<_>>();
    assert_ne!(ids(&with), ids(&without));
    assert_eq!(with.width, without.width);
    // Half of an arrow can be selected.
    assert_eq!(with.parts(2, 3), without.parts(2, 3));
}

proptest! {
    /// Nothing that can be in a file stops the program, and each place in the line is one between two letters.
    #[test]
    fn any_text_can_be_drawn(text in "[a \u{5D0}\u{627}\u{301}\u{1F468}\u{200D}\u{1F469}\u{85}\u{2029}\u{1C}\r\n\u{915}\u{93F}-]{0,24}|\\PC{0,24}|(?s:.){0,24}", x in -10.0f32..600.0) {
        if let Some(line) = line(&text) {
            let at = line.place_at(x);
            prop_assert!(text.is_char_boundary(at));
            let all = line.parts(0, text.len() as u32);
            prop_assert!(all.iter().all(|(a, b)| a <= b));
        }
    }
}

/// What a page costs: `cargo test -p blaze-hud --release -- --ignored --nocapture times`.
#[test]
#[ignore = "a measurement"]
fn times() {
    let t = std::time::Instant::now();
    let mut font = TextFont::open("").unwrap();
    println!("open: {:?}", t.elapsed());
    let text = "    let Some(window) = self.window.clone() else { return }; // 0123456789";
    let t = std::time::Instant::now();
    let first = font.line(text, &[], 26.0, true);
    println!("the first line: {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let pictures = first
        .glyphs
        .iter()
        .filter_map(|g| font.picture(g.key))
        .count();
    println!("{pictures} pictures: {:?}", t.elapsed());
    for (what, text) in [
        ("code", text.to_string()),
        ("Chinese", "\u{4F60}\u{597D}\u{4E16}\u{754C}".repeat(10)),
        ("Arabic", "\u{645}\u{631}\u{62D}\u{628}\u{627} ".repeat(8)),
        ("code, 8 KB", text.repeat(110)),
    ] {
        let t = std::time::Instant::now();
        for _ in 0..50 {
            font.line(&text, &[], 26.0, true);
        }
        println!("{what}: {:?} a line", t.elapsed() / 50);
    }
    let t = std::time::Instant::now();
    println!("{} fonts: {:?}", even_families().len(), t.elapsed());
    let t = std::time::Instant::now();
    TextFont::open("Consolas").unwrap();
    println!("by its name: {:?}", t.elapsed());
}

/// A screen reader gets the place of each letter, where a line has a single order.
#[test]
fn each_letter_has_its_place_for_a_screen_reader() {
    let Some(sizes) = with(|f| f.sizes(26.0)) else {
        return;
    };
    let text = "let a => b;";
    let places = line(text).unwrap().places_of(0, &letters_of(text)).unwrap();
    assert_eq!(places.len(), text.len());
    // A part of the line, such as a link.
    let part = line(text).unwrap().places_of(4, &letters_of("a =>"));
    assert_eq!(part.unwrap(), places[4..8]);
    for (n, (x, wide)) in places.into_iter().enumerate() {
        assert!((x - n as f32 * sizes.advance).abs() < 0.1, "{n}: {x}");
        assert!((wide - sizes.advance).abs() < 0.1, "{n}: {wide}");
    }
    let hebrew = "a \u{5e9}\u{5dc}\u{5d5}\u{5dd} b";
    let places = line(hebrew).unwrap().places_of(0, &letters_of(hebrew));
    assert_eq!(places, None);
}
