//! Names that a disk takes, whatever was in the tags. Tags come from strangers, so nothing in a name may be there without being seen, or turn the
//! rest of it around: `song\u{202e}3pm.exe` looks like `songexe.mp3`.

use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// How long a name can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// The Mac's and Windows' disks.
    Utf16(usize),
    /// Linux', and so most file servers'.
    Bytes(usize),
}

impl Limit {
    fn of(self, text: &str) -> usize {
        match self {
            Limit::Utf16(_) => text.encode_utf16().count(),
            Limit::Bytes(_) => text.len(),
        }
    }

    fn most(self) -> usize {
        match self {
            Limit::Utf16(most) | Limit::Bytes(most) => most,
        }
    }
}

/// What a name can't have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    pub signs: &'static str,
    /// Its names for devices, and nothing but a letter at the end.
    pub windows: bool,
    pub limit: Limit,
}

impl Rules {
    pub const MAC: Rules = Rules {
        signs: "/:",
        windows: false,
        limit: Limit::Utf16(255),
    };
    pub const LINUX: Rules = Rules {
        signs: "/",
        windows: false,
        limit: Limit::Bytes(255),
    };
    pub const WINDOWS: Rules = Rules {
        signs: "<>:\"/\\|?*",
        windows: true,
        limit: Limit::Utf16(255),
    };
    /// Names for all of them. Files end up on sticks and servers.
    pub const EVERYWHERE: Rules = Rules {
        limit: Limit::Bytes(255),
        ..Rules::WINDOWS
    };

    /// This computer's own.
    pub const fn here() -> Rules {
        if cfg!(windows) {
            Rules::WINDOWS
        } else if cfg!(target_os = "macos") {
            Rules::MAC
        } else {
            Rules::LINUX
        }
    }
}

/// `CON`, `com1` and the like, also with an ending.
fn is_a_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    let numbered = |of: &str| {
        let rest = stem.strip_prefix(of).unwrap_or_default();
        let mut signs = rest.chars();
        matches!(
            (signs.next(), signs.next()),
            (Some('1'..='9' | '¹' | '²' | '³'), None)
        )
    };
    ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT")
}

/// What a sign becomes: itself, a space, or nothing. `flag`: it belongs to a flag such as Scotland's, whose letters nobody sees.
fn seen(c: char, flag: bool) -> Option<char> {
    Some(match c {
        // Lines and tabs, and spaces that a search for a space wouldn't find. One that's as wide as a letter belongs to Japanese.
        '\t' | '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => ' ',
        '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' => ' ',
        // Letters that look like a space.
        '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}' | '\u{2800}' => ' ',
        // These turn the text after them around.
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => return None,
        // Nobody can see or type these.
        '\u{ad}' | '\u{180e}' | '\u{200b}' | '\u{2060}'..='\u{2065}' | '\u{206a}'..='\u{206f}' => {
            return None
        }
        '\u{feff}' | '\u{fff0}'..='\u{fffb}' => return None,
        '\u{e0000}'..='\u{e007f}' if !flag => return None,
        c if c.is_control() => return None,
        c => c,
    })
}

/// Marks for how text is joined or which way it goes. Persian, Hebrew and emoji need them. Alone they're nothing.
fn is_a_mark(c: char) -> bool {
    matches!(c, '\u{200c}'..='\u{200f}' | '\u{61c}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0000}'..='\u{e01ef}')
}

/// The letters as one sign each, as a keyboard types them. A Mac's old disks have them in two, an e and its accent, and then nobody finds them.
pub fn composed(text: &str) -> String {
    text.nfc().collect()
}

/// A name, or a folder's, from one part of a pattern that was filled in. `None`: there's nothing left of it, as of "..".
pub fn tidy(part: &str, rules: Rules) -> Option<String> {
    let mut flag = false;
    let signs = part.nfc().filter_map(|c| {
        flag = c == '\u{1f3f4}' || flag && matches!(c, '\u{e0000}'..='\u{e007f}');
        seen(c, flag)
    });
    let name: String = signs
        .map(|c| if rules.signs.contains(c) { '-' } else { c })
        .collect();
    if name.chars().all(is_a_mark) {
        return None;
    }
    // One that begins with a dot is hidden, and "." and ".." lead elsewhere.
    let begins = |c: char| c.is_whitespace() || c == '.';
    let name = name.trim_start_matches(begins).trim_end();
    let name = match rules.windows {
        true => name.trim_end_matches(begins),
        false => name,
    };
    let name = match rules.windows && is_a_device(name) {
        true => name.replacen('.', "-.", 1),
        false => name.to_string(),
    };
    let name = match rules.windows && is_a_device(&name) {
        true => name + "-",
        false => name,
    };
    (!name.is_empty()).then_some(name)
}

/// `stem` and `tail`, such as " 2.jpg", as one name. The stem is shortened at a word if both are too long together, and
/// whether it was is said. `None`: the tail alone is too long, or leaves no room worth having.
pub fn fit(stem: &str, tail: &str, rules: Rules) -> Option<(String, bool)> {
    let most = rules.limit.most();
    if rules.limit.of(stem) + rules.limit.of(tail) <= most {
        return Some((format!("{stem}{tail}"), false));
    }
    let room = most.checked_sub(rules.limit.of(tail))?;
    let up_to = |ends: &mut dyn Iterator<Item = usize>| {
        ends.take_while(|&end| rules.limit.of(&stem[..end]) <= room)
            .last()
            .unwrap_or(0)
    };
    // Never between a letter and its accent, or in the middle of an emoji. Unless it's one letter with a thousand accents.
    let letters = &mut stem.grapheme_indices(true).map(|(at, g)| at + g.len());
    let end = match up_to(letters) {
        0 => up_to(&mut stem.char_indices().map(|(at, c)| at + c.len_utf8())),
        end => end,
    };
    let cut = &stem[..end];
    // At a word, unless that would take most of it, as in a language that has no spaces.
    let word = cut.rfind(char::is_whitespace).filter(|&at| at * 2 > end);
    let whole = stem[end..].starts_with(char::is_whitespace);
    let cut = match word {
        Some(at) if !whole => &cut[..at],
        _ => cut,
    };
    let cut = tidy(cut, rules)?;
    // A device's name has got a sign more.
    let name = format!("{cut}{tail}");
    (rules.limit.of(&name) <= most).then_some((name, true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::tests::File;
    use crate::parse;
    use proptest::prelude::*;

    const ALL: [Rules; 4] = [Rules::MAC, Rules::LINUX, Rules::WINDOWS, Rules::EVERYWHERE];

    #[test]
    fn a_name_is_one_that_the_disk_takes() {
        for (part, rules, is) in [
            ("AC/DC: Live?", Rules::MAC, Some("AC-DC- Live?")),
            ("AC/DC: Live?", Rules::LINUX, Some("AC-DC: Live?")),
            ("AC/DC: Live?", Rules::EVERYWHERE, Some("AC-DC- Live-")),
            (" .hidden ", Rules::MAC, Some("hidden")),
            ("..", Rules::MAC, None),
            (" . ", Rules::LINUX, None),
            ("", Rules::MAC, None),
            ("The End...", Rules::MAC, Some("The End...")),
            ("The End. . ", Rules::WINDOWS, Some("The End")),
            ("Con", Rules::WINDOWS, Some("Con-")),
            ("nul.tar", Rules::EVERYWHERE, Some("nul-.tar")),
            ("COM7", Rules::WINDOWS, Some("COM7-")),
            ("COM77", Rules::WINDOWS, Some("COM77")),
            ("Con", Rules::MAC, Some("Con")),
        ] {
            assert_eq!(tidy(part, rules).as_deref(), is, "{part:?}");
        }
    }

    /// What people really have in their tags stays as it is, in every script and in either direction.
    #[test]
    fn every_script_is_fine() {
        for name in [
            "שלום עליכם",
            "שָׁלוֹם (Live) 2019",
            "أغنية الصباح",
            "نمی‌دانم",
            "AC\u{200f}שיר\u{200e} 3",
            "山の上で　春",
            "안녕하세요",
            "हिन्दी गाना",
            "ภาษาไทย",
            "Ωδὴ στὴ Χαρά",
            "Đường về nhà",
            "İstanbul ışıkları",
            "👩‍👩‍👧‍👦 🇨🇦 ❤️ 👍🏽",
            "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f} Loch",
            "Sigur Rós – ( )",
            "¿Qué? ¡Sí! “No” ‘Yes’ …",
            "½ × ∞ ♯♭ №5",
            "𝕱𝖗𝖆𝖐𝖙𝖚𝖗",
        ] {
            for rules in [Rules::MAC, Rules::LINUX] {
                assert_eq!(tidy(name, rules).as_deref(), Some(name));
            }
        }
        assert_eq!(tidy("¿Qué?", Rules::WINDOWS).as_deref(), Some("¿Qué-"));
        // The same letter, written in two ways.
        assert_eq!(tidy("Cafe\u{301}", Rules::MAC).as_deref(), Some("Café"));
        assert_eq!(
            tidy("\u{1112}\u{1161}\u{11ab}", Rules::MAC).as_deref(),
            Some("한")
        );
    }

    /// And what strangers put there to harm or to fool somebody.
    #[test]
    fn nothing_hostile_gets_into_a_name() {
        for (part, is) in [
            ("song\u{202e}3pm.exe", Some("song3pm.exe")),
            ("\u{2067}abc\u{2069}", Some("abc")),
            ("a\u{200b}b\u{feff}c\u{ad}d\u{2060}", Some("abcd")),
            ("x\u{e0041}\u{e0042}\u{e007f}", Some("x")),
            ("one\r\ntwo\tthree\u{2028}four", Some("one  two three four")),
            ("a\u{a0}b\u{202f}c", Some("a b c")),
            ("\x1b[31mred\x1b[0m\x07", Some("[31mred[0m")),
            ("a\0.jpg", Some("a.jpg")),
            // Names that look like nothing at all.
            ("\u{3164}", None),
            ("\u{2800}\u{200b} ", None),
            ("\u{200f}\u{200d}\u{fe0f}", None),
            ("\u{202e}..\u{202c}", None),
            ("\u{200b}.hidden", Some("hidden")),
            ("../../etc/passwd", Some("-..-etc-passwd")),
            ("..\\..\\Windows", Some("-..-Windows")),
            ("C:\\Windows\\System32", Some("C--Windows-System32")),
            ("~/Library", Some("~-Library")),
            ("con\u{200b}", Some("con-")),
            ("NUL .txt", Some("NUL -.txt")),
            ("a.jpg. . .", Some("a.jpg")),
            ("file.txt:hidden:$DATA", Some("file.txt-hidden-$DATA")),
        ] {
            assert_eq!(tidy(part, Rules::EVERYWHERE).as_deref(), is, "{part:?}");
        }
    }

    /// A cut never leaves half of something.
    #[test]
    fn a_cut_is_between_letters() {
        for (one, rules) in ALL
            .iter()
            .flat_map(|&r| ["👩‍👩‍👧‍👦", "🇨🇦", "👍🏽", "שָׁ", "नि", "e\u{323}\u{302}"].map(|t| (t, r)))
        {
            let one = composed(one);
            let (name, short) = fit(&one.repeat(400), ".jpg", rules).unwrap();
            let stem = name.strip_suffix(".jpg").unwrap();
            assert!(short && stem.len() % one.len() == 0, "{one} {rules:?}");
            assert!(
                rules.limit.of(&name) <= 255 && rules.limit.of(&name) > 215,
                "{one}"
            );
        }
        // One letter with more accents than a name has room for.
        let (name, _) = fit(&format!("a{}", "\u{33f}".repeat(5000)), ".jpg", Rules::MAC).unwrap();
        assert_eq!(name.encode_utf16().count(), 255);
    }

    #[test]
    fn a_long_name_is_cut_at_a_word() {
        let long = "word ".repeat(80);
        let (name, short) = fit(long.trim(), " 2.flac", Rules::MAC).unwrap();
        assert!(
            short && name.len() <= 255 && name.len() > 240,
            "{}",
            name.len()
        );
        assert!(name.ends_with("word 2.flac"));
        // No words, and more bytes than letters.
        let (name, _) = fit(&"山".repeat(300), ".jpg", Rules::LINUX).unwrap();
        assert_eq!(name.len(), 83 * 3 + 4);
        let (name, _) = fit(&"山".repeat(300), ".jpg", Rules::MAC).unwrap();
        assert_eq!(name.chars().count(), 255);
        assert_eq!(fit("a", &"x".repeat(300), Rules::MAC), None);
        assert_eq!(fit("a b", ".c", Rules::MAC), Some(("a b.c".into(), false)));
    }

    proptest! {
        /// Whatever is typed and whatever the tags say: every part is one name in one folder, and never leads anywhere else.
        #[test]
        fn a_name_never_leaves_its_folder(
            text in r#"(%(title|artist|year)%|\[|\]|/|\\|\.\.|\$(num|left|caps|replace|if2)\(|[(),'$ .:a-c1-3]|\PC){0,24}"#,
            title in r#"(\.|/|\\|:|~|\PC|[\x00-\x1f]|CON| ){0,300}"#,
            artist in r#"(\.\.|/|[A-Za-z ]){0,40}"#,
        ) {
            let Ok(pattern) = parse(&text) else { return Ok(()) };
            let file = File(vec![("title", title.clone()), ("artist", artist)], vec![title]);
            let filled = pattern.fill(&file);
            let typed = text.matches(['/', '\\']).count();
            prop_assert!(filled.parts.len() <= typed + 1);
            for rules in ALL {
                for part in &filled.parts {
                    let Some(name) = tidy(part, rules) else { continue };
                    let Some((name, _)) = fit(&name, ".jpg", rules) else { continue };
                    prop_assert!(!name.contains(['/', '\0']) && !name.starts_with('.'), "{name:?}");
                    prop_assert!(!name.contains(|c: char| rules.signs.contains(c) || c.is_control()));
                    prop_assert!(rules.limit.of(&name) <= 255);
                    prop_assert!(name.trim() == name && name != ".jpg");
                    let hidden = |c: char| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}' | '\u{feff}');
                    prop_assert!(!name.contains(hidden), "{name:?}");
                    prop_assert_eq!(composed(&name), name.clone());
                    prop_assert!(!rules.windows || !is_a_device(&name), "{name:?}");
                }
            }
        }

        /// Nothing that's typed makes it stop.
        #[test]
        fn anything_can_be_typed(text in r"\PC{0,80}") {
            match parse(&text) {
                Ok(pattern) => _ = pattern.fill(&File(vec![], vec![])),
                Err(e) => prop_assert!(e.at <= text.len() && text.is_char_boundary(e.at) && !e.to_string().is_empty()),
            }
        }
    }
}
