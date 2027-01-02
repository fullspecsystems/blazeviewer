//! Looking for words in a text file (task #173): what the field in the corner knows. The core does the looking, and `text_over.rs` draws
//! the field. What's typed here is kept nowhere. The Mac's is `TextFinder.swift`.

use blaze_app_core::app_core_impl::text_file::TextSearch;
use blaze_app_core::contract::Modifiers;
use blaze_app_core::text_file::pattern::{self, How};
use blaze_app_core::AppCore;
use winit::keyboard::KeyCode;

use super::fonts::Opened;
use super::markdown::Markdown;
use crate::search_keys::{self, SearchKey};

/// Where the words are looked for: in the lines of a text, which the core does, or in a Markdown page.
pub enum Looker<'a> {
    Text(&'a mut AppCore),
    Page(&'a mut Markdown, &'a mut Opened),
}

impl Looker<'_> {
    fn look_for(&mut self, words: &str, how: How) {
        match self {
            Looker::Text(core) if core.text_find_how() != how => core.set_text_find_how(how, words),
            Looker::Text(core) => core.text_find(words),
            Looker::Page(page, font) => page.look_for(font, words, how),
        }
    }

    pub fn next(&mut self, back: bool) {
        match self {
            Looker::Text(core) => core.text_find_next(back),
            Looker::Page(page, font) => page.find_next(font, back),
        }
    }

    fn search(&self) -> Option<TextSearch> {
        match self {
            Looker::Text(core) => core.text_search(),
            Looker::Page(page, _) => page.search(),
        }
    }
}

#[derive(Default)]
pub struct Finder {
    pub shown: bool,
    /// It has the keys.
    pub focused: bool,
    /// What somebody looks for. It stays for the next file, but nothing is looked for until the field is there again.
    pub words: String,
    /// The two buttons beside it. They stay as they are until Blaze closes.
    pub how: How,
    pub search: Option<TextSearch>,
    /// Ctrl+F again: all that's typed is selected, so that something else can be typed over it.
    pub anew: bool,
}

/// What a key does while the field is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Next,
    Previous,
    Close,
    /// It's typed.
    Field,
    /// It's the app's.
    App,
}

impl Finder {
    pub fn open(&mut self, mut text: Looker) {
        (self.shown, self.focused, self.anew) = (true, true, true);
        if !self.words.is_empty() {
            text.look_for(&self.words, self.how);
        }
    }

    pub fn close(&mut self, mut text: Looker) {
        (self.shown, self.focused, self.search) = (false, false, None);
        text.look_for("", self.how);
    }

    pub fn typed(&mut self, mut text: Looker, words: String) {
        self.words = words;
        text.look_for(&self.words, self.how);
    }

    /// One of the two buttons.
    pub fn looks(&mut self, mut text: Looker, how: How) {
        self.how = how;
        text.look_for(&self.words, how);
    }

    /// What's wrong with an expression that somebody is still typing.
    pub fn wrong(&self) -> Option<&'static str> {
        pattern::whats_wrong(&self.words, self.how)
    }

    /// The text has changed: the search may have come further, or this is another file, or its other side, which may still have what
    /// was looked for in it. Returns whether the field looks different now.
    pub fn follow(&mut self, mut text: Looker) -> bool {
        let words = if self.shown { &self.words } else { "" };
        // Nothing happens when it's looked for already.
        if !words.is_empty() || text.search().is_some() {
            text.look_for(words, self.how);
        }
        if !self.shown {
            return false;
        }
        let now = text.search();
        std::mem::replace(&mut self.search, now) != now
    }

    /// There's something to go to.
    pub fn finds(&self) -> bool {
        self.search.is_some_and(|s| s.count > 0)
    }

    /// "3 of 41", or how far it has come in a large file.
    /// `part`: only a part of a book is looked through.
    pub fn said(&self, part: bool) -> String {
        let Some(search) = self.search.filter(|_| !self.words.is_empty()) else {
            return String::new();
        };
        let words = blaze_app_core::words::number;
        let more = if search.more || !search.done { "+" } else { "" };
        match (search.count, search.at) {
            (0, _) if search.done && part => "Not in this part".into(),
            (0, _) if search.done => "Not found".into(),
            (0, _) => format!("{}%", (search.covered * 100.0) as u32),
            (count, 0) => format!("{}{more}", words(count)),
            (count, at) => format!("{} of {}{more}", words(at), words(count)),
        }
    }

    /// `alt_gr`: the key has typed a letter with AltGr.
    pub fn press(&self, code: KeyCode, mods: Modifiers, alt_gr: bool) -> Press {
        let on = if mods.shift {
            Press::Previous
        } else {
            Press::Next
        };
        // As in every program here, also while the keys are the text's.
        if self.shown && code == KeyCode::F3 && !mods.ctrl && !mods.alt {
            return on;
        }
        if !self.focused {
            return Press::App;
        }
        let mods = search_keys::chord_mods(mods, alt_gr);
        match search_keys::route(true, code, mods.ctrl, mods.alt, true) {
            SearchKey::App => Press::App,
            SearchKey::Field => Press::Field,
            SearchKey::Clear | SearchKey::Leave => Press::Close,
            SearchKey::Go => on,
            SearchKey::Next => Press::Next,
            SearchKey::Previous => Press::Previous,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers::NONE;
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };
    const CTRL: Modifiers = Modifiers {
        ctrl: true,
        ..Modifiers::NONE
    };

    /// Somebody looks for something in the source, turns to the page, looks for something else there, and turns back. Each side still
    /// has what was looked for in it.
    #[test]
    fn a_side_that_comes_back_is_searched_for_the_words_in_the_field() {
        let text = "an apple, an orange, an apple";
        let Some(mut b) = super::super::markdown::tests::bench(text, 900.0, 900.0) else {
            return;
        };
        b.page.look_for(&mut b.font, "apple", Default::default());
        let mut finder = Finder {
            shown: true,
            words: "Orange".into(),
            ..Finder::default()
        };
        assert!(finder.follow(Looker::Page(&mut b.page, &mut b.font)));
        assert_eq!(finder.said(false), "1 of 1");
        assert!(!finder.follow(Looker::Page(&mut b.page, &mut b.font)));
        // Nothing is in the field now, or it was closed on the other side.
        for (shown, words) in [(true, ""), (false, "Orange")] {
            b.page.look_for(&mut b.font, "apple", Default::default());
            (finder.shown, finder.words) = (shown, words.into());
            finder.follow(Looker::Page(&mut b.page, &mut b.font));
            assert_eq!(b.page.search(), None);
        }
    }

    #[test]
    fn it_says_how_many_there_are() {
        let said = |at, count, more, done, covered| {
            Finder {
                words: "x".into(),
                search: Some(TextSearch {
                    at,
                    count,
                    more,
                    done,
                    covered,
                }),
                ..Finder::default()
            }
            .said(false)
        };
        assert_eq!(said(3, 41, false, true, 1.0), "3 of 41");
        assert_eq!(said(0, 41, false, true, 1.0), "41");
        assert_eq!(said(2, 41, false, false, 0.5), "2 of 41+");
        assert_eq!(said(1, 10_000, true, true, 0.5), "1 of 10,000+");
        assert_eq!(said(0, 0, false, false, 0.419), "41%");
        assert_eq!(said(0, 0, false, true, 1.0), "Not found");
        assert_eq!(Finder::default().said(false), "");
    }

    #[test]
    fn keys_go_on_back_or_close_and_the_rest_is_typed() {
        let typing = Finder {
            shown: true,
            focused: true,
            ..Finder::default()
        };
        for (code, mods, press) in [
            (KeyCode::Enter, NONE, Press::Next),
            (KeyCode::Enter, SHIFT, Press::Previous),
            (KeyCode::ArrowDown, NONE, Press::Next),
            (KeyCode::ArrowUp, NONE, Press::Previous),
            (KeyCode::F3, NONE, Press::Next),
            (KeyCode::F3, SHIFT, Press::Previous),
            (KeyCode::Escape, NONE, Press::Close),
            (KeyCode::KeyR, NONE, Press::Field),
            (KeyCode::KeyV, CTRL, Press::Field),
            (KeyCode::KeyE, CTRL, Press::App),
        ] {
            assert_eq!(typing.press(code, mods, false), press, "{code:?}");
        }
        // The keys are the text's again: only F3 is still the field's.
        let beside = Finder {
            focused: false,
            ..typing
        };
        assert_eq!(beside.press(KeyCode::Escape, NONE, false), Press::App);
        assert_eq!(beside.press(KeyCode::F3, SHIFT, false), Press::Previous);
        assert_eq!(
            Finder::default().press(KeyCode::F3, NONE, false),
            Press::App
        );
    }
}
