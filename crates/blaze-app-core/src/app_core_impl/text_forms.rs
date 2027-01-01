//! A text file as it's meant to be read, and its source: JSON with a line for each value (task #173). The made one is a text of its own, in
//! memory, so that it scrolls, wraps, selects and is searched like any other.

use super::text_file::{Open, Pages};
use super::*;
use crate::text_file::json::{self, Broken};
use crate::text_file::session::{Asking, Input, Session, Trouble, Window};
use crate::text_file::view::View;

/// Larger files show as they are. Somebody who waits for a second wonders what's going on.
const MOST: u64 = 16 << 20;
/// A file that opens in its other form shows its source only if that one takes longer than this.
const SOON: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Form {
    Json,
    /// One value after the other.
    JsonLines,
}

impl Form {
    fn of(name: &str) -> Option<Form> {
        let ending = name.rsplit_once('.')?.1.to_ascii_lowercase();
        Some(match ending.as_str() {
            "json" | "geojson" | "topojson" | "webmanifest" | "har" | "ipynb" => Form::Json,
            "jsonl" | "ndjson" => Form::JsonLines,
            _ => return None,
        })
    }
}

/// Why there's no other form.
enum Not {
    /// The line where it's wrong, and the byte of the text.
    Broken(u64, usize),
    TooLarge,
    Unread,
}

/// It's being made.
pub(super) struct Making {
    asking: Asking<Result<Vec<u8>, Not>>,
    /// The file has only just opened, and would show its source for a moment.
    hides: bool,
    since: Instant,
}

fn make(form: Form, text: Result<String, Trouble>) -> Result<Vec<u8>, Not> {
    let text = text.map_err(|_| Not::Unread)?;
    let made = json::formatted(&text, form == Form::JsonLines);
    made.map(String::into_bytes).map_err(|e| match e {
        json::Trouble::TooLarge => Not::TooLarge,
        json::Trouble::Broken(Broken(at)) => {
            let line = text.as_bytes()[..at]
                .iter()
                .filter(|b| **b == b'\n')
                .count();
            Not::Broken(line as u64 + 1, at)
        }
    })
}

impl AppCore {
    /// Whether the source is on the screen. `None`: the file has nothing else.
    pub fn text_shows_source(&self) -> Option<bool> {
        let open = self.open_text()?;
        Form::of(self.source.name(open.item)).map(|_| !open.made)
    }

    /// View > Text > Show Source. The next file of this kind opens in the same way, until Blaze quits.
    pub(super) fn toggle_text_source(&mut self) {
        let Some(source) = self.text_shows_source() else {
            if self.text_presented() {
                self.show_toast("This file only has its source");
            }
            return;
        };
        self.text_view.formats = source;
        if source {
            self.make_text(false);
        } else {
            self.turn_text();
        }
    }

    /// A file has just opened. If the last one of its kind was formatted, so is this one.
    pub(super) fn open_in_its_form(&mut self) {
        let open = self
            .open_text()
            .filter(|o| !o.asked_form && o.view.window().is_some());
        if open.is_none() {
            return;
        }
        if let Some(open) = &mut self.text_view.open {
            open.asked_form = true;
        }
        if self.text_view.formats && self.text_shows_source() == Some(true) {
            self.make_text(true);
        }
    }

    fn make_text(&mut self, hides: bool) {
        let now = self.now;
        let Some(open) = &mut self.text_view.open else {
            return;
        };
        if open.other.is_some() {
            return self.turn_text();
        }
        let form = Form::of(self.source.name(open.item));
        let (Some(window), Some(form)) = (open.view.window(), form) else {
            return;
        };
        if window.len > MOST {
            // Nobody has asked about this one.
            if !hides {
                self.show_toast("Only files of up to 16 MB can be formatted");
            }
            return;
        }
        let asking = open.session.make(window, move |text| make(form, text));
        open.making = Some(Making {
            asking,
            hides,
            since: now,
        });
        self.effects.push(contract::CoreEffect::SetWake(Some(now)));
    }

    /// Whether nothing is to be drawn yet: the form that's wanted is nearly there.
    pub(super) fn text_waits_for_its_form(&self) -> bool {
        let making = self.open_text().and_then(|o| o.making.as_ref());
        making.is_some_and(|m| m.hides && self.now < m.since + SOON)
    }

    /// Take the other form when it's done. Returns whether it's still being made.
    pub(super) fn follow_making(&mut self) -> bool {
        let Some(open) = &mut self.text_view.open else {
            return false;
        };
        let Some(making) = &open.making else {
            return false;
        };
        let Some(made) = making.asking.poll(Err(Not::Unread)) else {
            return true;
        };
        let by_itself = making.hides;
        open.making = None;
        match made {
            Ok(bytes) => {
                let input = Input::Made(Arc::new(bytes));
                let session = Session::new(input, self.text_view.readers.clone());
                open.other = Some(Pages::new(session, View::new(0)));
                self.turn_text();
            }
            Err(why) => {
                self.text_changed();
                if !by_itself {
                    self.say_why_not(why);
                }
            }
        }
        false
    }

    fn say_why_not(&mut self, why: Not) {
        match why {
            Not::Broken(line, at) => {
                let line = hud::format_thousands(line);
                self.show_toast(&format!("Line {line} isn't valid JSON"));
                let Some(open) = &mut self.text_view.open else {
                    return;
                };
                // Somebody sees where. Only in UTF-8 is a byte of the text one of the file.
                let utf8 = |w: &&Window| w.encoding == crate::text_file::encoding::Encoding::Utf8;
                if let Some(window) = open.view.window().filter(utf8) {
                    let (from, end) = (window.first + at as u64, window.len);
                    open.view.select(from, (from + 1).min(end));
                    open.view.reveal(from);
                    self.go_on_reading(false);
                }
            }
            Not::TooLarge => self.show_toast("This file is too deeply nested to be formatted"),
            Not::Unread => self.show_toast("Blaze couldn't read all of this file"),
        }
    }

    /// The other form comes to the front, with its own place and selection.
    fn turn_text(&mut self) {
        let Some(open) = &mut self.text_view.open else {
            return;
        };
        if let Some(other) = &mut open.other {
            std::mem::swap(&mut open.session, &mut other.session);
            std::mem::swap(&mut open.view, &mut other.view);
            std::mem::swap(&mut open.told, &mut other.told);
            std::mem::swap(&mut open.search, &mut other.search);
            open.made = !open.made;
            // Its colours may be from another theme.
            open.view.wash();
        }
        self.fit_text();
        self.text_changed();
        self.go_on_reading(false);
        self.emit_panels_changed();
    }
}

impl Open {
    /// The file itself, whatever is on the screen: for Details, and for its place when somebody comes back.
    pub(super) fn of_the_file(&self) -> (&Session, &View) {
        match &self.other {
            Some(other) if self.made => (&other.session, &other.view),
            _ => (&self.session, &self.view),
        }
    }
}

#[cfg(test)]
#[path = "text_forms_tests.rs"]
mod tests;
