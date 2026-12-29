//! Names that a disk takes, whatever was in the tags.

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

/// A name, or a folder's, from one part of a pattern that was filled in. `None`: there's nothing left of it, as of "..".
pub fn tidy(part: &str, rules: Rules) -> Option<String> {
    let signs = part.chars().filter(|c| !c.is_control());
    let name: String = signs
        .map(|c| if rules.signs.contains(c) { '-' } else { c })
        .collect();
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
    let mut end = 0;
    for (at, c) in stem.char_indices() {
        let next = at + c.len_utf8();
        if rules.limit.of(&stem[..next]) > room {
            break;
        }
        end = next;
    }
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
