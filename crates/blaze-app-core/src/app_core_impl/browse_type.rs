//! Typing letters in Browse's list goes to the file with that name, as in Finder and Explorer (task #384, the owner, 2026-12-30). Letters and digits belong to
//! whoever has the keys: in the list they're a name's, beside the photo they're shortcuts. The same key never does one thing in one folder and another in the next.

use std::time::{Duration, Instant};

use super::*;
use crate::browse::{file_name, fold, At};
use crate::browse_keys::{of_command, Meaning};

/// The next letter within this time belongs to the same name.
const ONE_NAME: Duration = Duration::from_secs(1);
/// So long it says that there's no such name.
const TROUBLE: Duration = Duration::from_secs(3);

/// What somebody is typing.
#[derive(Default)]
pub(crate) struct Typing {
    text: String,
    /// What was typed before that, if nothing else has been done since.
    before: String,
    /// When the last letter came.
    last: Option<Instant>,
    found: bool,
}

impl Typing {
    fn goes_on(&self, now: Instant) -> bool {
        let last = self.last.filter(|_| !self.text.is_empty());
        last.is_some_and(|last| now.saturating_duration_since(last) < ONE_NAME)
    }

    fn until(&self) -> Option<Instant> {
        Some(self.last? + if self.found { ONE_NAME } else { TROUBLE })
    }

    /// For the line below the list.
    pub(super) fn words(&self) -> String {
        match (self.last, self.found) {
            (None, _) => String::new(),
            (_, true) => format!("Go to “{}”", self.text),
            (_, false) => format!("No name begins with “{}”", self.text),
        }
    }
}

impl AppCore {
    /// A key was pressed, and this is what it prints. Whether the list has taken it: then it's no shortcut any more. A host asks before it hands on the key.
    pub fn browse_type(
        &mut self,
        key: BlazeKey,
        mods: contract::Modifiers,
        text: &str,
        repeat: bool,
    ) -> bool {
        let mut signs = text.chars();
        let (Some(sign), None) = (signs.next(), signs.next()) else {
            return false;
        };
        // Option writes signs on a Mac, and Ctrl with Alt is AltGr elsewhere.
        let writes = match cfg!(target_os = "macos") {
            true => !mods.logo && !mods.ctrl,
            false => !mods.logo && mods.ctrl == mods.alt,
        };
        // A Mac has arrows and function keys print something, too.
        let is_a_key = sign.is_control() || ('\u{e000}'..='\u{f8ff}').contains(&sign);
        if !self.browse.has_keys || !self.browse.visible || !writes || is_a_key {
            return false;
        }
        let goes_on = self.browse.typing.goes_on(self.now);
        let action = self.keymap.action_for(&mods.chord_with(key));
        if !goes_on {
            // Space goes to the next photo, + zooms, and Shift-V leads to the checked files (all as the owner wants them), unless it's in the middle of a name.
            let works_here = action.is_some_and(|a| of_command(a) == Meaning::Viewer);
            let shortcut = match sign.is_alphanumeric() {
                true => mods.shift && works_here,
                false => action.is_some(),
            };
            if sign.is_whitespace() || shortcut {
                return false;
            }
        }
        if repeat {
            return true;
        }
        self.type_a_letter(sign, goes_on);
        let first = self.browse.typing.text.chars().count() == 1;
        if let Some(action) = action.filter(|_| first && !self.browse.typing.found) {
            self.say_whose_key_it_is(sign, action);
        }
        self.emit_panels_changed();
        true
    }

    fn type_a_letter(&mut self, sign: char, goes_on: bool) {
        let typing = &mut self.browse.typing;
        if !goes_on && !typing.text.is_empty() {
            typing.before = std::mem::take(&mut typing.text);
        }
        typing.text.push(sign);
        typing.last = Some(self.now);
        let text = typing.text.clone();
        // R once more, after a pause, goes to the next one with R. A whole name that's typed once more stays where it is (Fabio, 2026-12-30).
        let next = !goes_on && typing.before == text;
        let mut row = self.row_that_begins(&text, !next);
        // The same letter again and again goes from one to the next, unless there's a name like that.
        if row.is_none() && goes_on && text.chars().all(|c| c == sign) {
            row = self.row_that_begins(&sign.to_string(), false);
            if row.is_some() {
                self.browse.typing.text = sign.into();
            }
        }
        self.browse.typing.found = row.is_some();
        let Some(row) = row else {
            return;
        };
        let went = self.browse.focus.clone();
        let version = self.browse.version;
        self.browse_focus(At { version, row });
        if self.browse.focus != went {
            match self.browse.rows_match() {
                true => self.browse_look(),
                false => self.browse.looks_soon = true,
            }
        }
    }

    /// The next row whose name begins like that, and from the end on to the first one. `here`: the selected one may be it.
    fn row_that_begins(&self, text: &str, here: bool) -> Option<usize> {
        let rows = self.browse_rows()?;
        let listing = rows.listing()?;
        let count = rows.entries.len();
        let mut begins = String::new();
        fold(text, &mut begins);
        let focus = self
            .browse
            .focus
            .as_ref()
            .and_then(|f| rows.row_of(f.entry));
        let from = focus.map_or(0, |f| if here { f } else { f + 1 });
        let mut name = String::new();
        (0..count).map(|n| (from + n) % count).find(|&row| {
            name.clear();
            fold(file_name(listing.name(rows.entries[row])), &mut name);
            name.starts_with(&begins)
        })
    }

    /// Nothing begins with that letter, and beside the photo it's a shortcut. So perhaps that's what was meant.
    fn say_whose_key_it_is(&mut self, sign: char, action: Action) {
        let key = sign.to_uppercase();
        let says = match action {
            Action::ToggleSelected => match self.browse_check_key() {
                Some(check) => format!("To check files here, press {check}"),
                None => return,
            },
            _ => format!(
                "The keys are in the file list. Click the photo to use {key} for “{}”.",
                action.label()
            ),
        };
        self.show_toast(&says);
    }

    /// The shortcut that checks files in the list, where a bare letter belongs to a name.
    pub fn browse_check_key(&self) -> Option<String> {
        let keys = self.keymap.bindings_for(Action::ToggleSelected);
        let chord = keys.iter().find(|k| k.ctrl || k.logo || k.alt);
        chord.map(|k| k.shortcut_label())
    }

    /// Something else was done, so the next letter begins another name.
    pub(super) fn browse_typed_it(&mut self) {
        self.browse.typing = Typing::default();
    }

    /// The line goes away again, but what was typed is known for the next letter. When to look the next time.
    pub(super) fn tick_browse_typing(&mut self) -> Option<Instant> {
        let until = self.browse.typing.until()?;
        if self.now < until {
            return Some(until);
        }
        let typing = &mut self.browse.typing;
        if !typing.text.is_empty() {
            typing.before = std::mem::take(&mut typing.text);
        }
        typing.last = None;
        self.emit_panels_changed();
        None
    }
}

#[cfg(test)]
#[path = "browse_type_tests.rs"]
mod tests;
