//! The text file on the screen (task #173): it's opened once its item is there, its rows are asked for as somebody scrolls, and the
//! commands that mean its text go here. What's on the screen and what's selected is [`View`]'s business, and reading is [`Session`]'s.
//!
//! An item's picture is a single clear pixel, as an archive's is. The host draws [`AppCore::text_frame`] over all of the window.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use super::text_forms::PageMove;
use super::*;
use crate::settings::AsFits;
use crate::text_file::encoding::{Encoding, Known};
use crate::text_file::find::{self, Finding};
use crate::text_file::names::TextKind;
use crate::text_file::pattern::{self, How};
use crate::text_file::session::{Input, Session, Trouble};
use crate::text_file::view::{Drawn, Frame, View};
use crate::text_file::{size_near, SIZE};

/// A document is set in lines of this length, at most. Longer ones are hard to read.
pub const MEASURE: u32 = 84;
/// And of a DOS screen.
const DOS: u32 = 80;
/// A document with fewer lines has no line numbers by itself (the owner, 2027-01-01).
const SHORT: u64 = 100;
/// So many files' places are kept.
const PLACES: usize = 10_000;

/// The Text tab of the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct TextSettings {
    /// Nothing: the system's own.
    pub font: String,
    pub size: f32,
    pub line_numbers: AsFits,
    pub wrap: AsFits,
    pub ligatures: bool,
}

#[derive(Default)]
pub struct TextViewing {
    pub(super) open: Option<Open>,
    /// How somebody looks for something.
    how: How,
    pub(super) readers: crate::readers::Readers,
    /// The row on top of each file that somebody has left, for as long as the folder is open. Never written anywhere.
    places: HashMap<usize, u64>,
    /// The same for a book: which of its parts, and which page of that.
    book_places: HashMap<usize, (usize, usize)>,
    pub(super) places_of: u64,
    /// Another number whenever there's something else to draw.
    seq: u64,
    /// Room in the window: lines, and columns without the one for line numbers.
    room: (f32, u32),
    /// What somebody has switched in the menu, for documents and for code. It goes on until the settings change or Blaze quits.
    wraps: [Option<bool>; 2],
    numbers: [Option<bool>; 2],
    /// Which files open as they're meant to be read.
    pub(super) opens: super::text_forms::Opens,
    pub(super) drawing: super::text_forms::DrawingLook,
    /// The file that was looked into last, and whether a program has squeezed it.
    pub(super) was_squeezed: Option<(PathBuf, bool)>,
    /// The texts that somebody has picked in this folder, and whether each is only about the photo beside it, once that's asked.
    pub(super) picked: std::collections::HashMap<String, Option<bool>>,
    /// The texts whose summary is only about their beginning.
    pub(super) partly: std::collections::HashSet<usize>,
    /// A drawing that nobody had seen when it changed its side.
    pub(super) turning: Option<usize>,
    pub(super) moves: Vec<super::text_forms::PageMove>,
    pub(super) glide: super::page_glide::PageGlide,
    /// The item of a book whose page is becoming a photo, or an ordinary one again.
    pub(super) turns: Option<usize>,
    /// How high the bar with a book's arrows is below its photo, in pixels.
    pub(super) book_bar: u32,
    /// How many pages were made.
    pub(super) pages: u64,
    pub(super) page_selected: bool,
    pub(super) draws_pages: bool,
    pub(super) layer: super::text_layer::TextLayer,
}

pub(super) struct Open {
    pub(super) item: usize,
    pub(super) of: u64,
    pub(super) session: Session,
    pub(super) view: View,
    /// How many lines the file had when that was told last.
    pub(super) told: Option<u64>,
    /// The theme that its colours are from.
    dark: bool,
    pub(super) search: Option<Search>,
    /// Its source while the formatted one is on the screen, and the other way around.
    pub(super) other: Option<Pages>,
    /// The page that was made from it, which the host draws.
    pub(super) page: Option<Arc<crate::text_file::markdown::Page>>,
    /// What's on the screen was made from the file.
    pub(super) made: bool,
    pub(super) making: Option<super::text_forms::Making>,
    /// What somebody was looking for when they chose another encoding.
    looks_again: Option<String>,
    /// Nobody is holding a key down to go past it.
    pub(super) stays: Arc<AtomicBool>,
    /// Whether it should open formatted has been looked at.
    pub(super) asked_form: bool,
    /// A program has put it into a few endless lines.
    pub(super) squeezed: bool,
    /// It's a book, and its page is a chapter of it.
    pub(super) reading: Option<super::book::Reading>,
}

/// A text with its place, its selection and what was looked for in it.
pub(super) struct Pages {
    pub(super) session: Session,
    pub(super) view: View,
    pub(super) told: Option<u64>,
    pub(super) search: Option<Search>,
}

impl Pages {
    pub(super) fn new(session: Session, view: View) -> Self {
        Pages {
            session,
            view,
            told: None,
            search: None,
        }
    }
}

/// Somebody looks for something in the text.
pub(super) struct Search {
    what: String,
    how: How,
    /// `None`: it can't be in there.
    found: Option<Finding>,
    /// Where the search began: the top of the screen, or what was selected. The first one after it is shown by itself.
    from: u64,
    /// The one that's selected, by its number.
    at: Option<usize>,
    /// How many there were and how much was covered when that was drawn last.
    told: (usize, u64, bool),
}

/// For the field where somebody types what they look for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextSearch {
    /// From 1 on, or 0 if none is selected.
    pub at: usize,
    pub count: usize,
    /// There are more than that.
    pub more: bool,
    pub done: bool,
    /// How much of the file has been looked through, from 0 to 1.
    pub covered: f64,
}

impl AppCore {
    /// A text file's item is on the screen, so the host shows the text view.
    pub fn text_presented(&self) -> bool {
        self.presented_epoch
            .is_some_and(|at| at >= self.content_epoch)
            && self.displayed_item.is_some_and(|i| self.item_is_text(i))
    }

    fn text_kind(&self, item: usize) -> Option<TextKind> {
        match crate::video::item_kind(self.source.as_ref(), item) {
            crate::video::LibraryItemKind::Text(kind) => Some(kind),
            _ => None,
        }
    }

    /// Which text is on the screen, and which side of it. 0: none.
    pub fn text_number(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let Some(open) = self.open_text() else {
            return 0;
        };
        let mut all = std::collections::hash_map::DefaultHasher::new();
        (open.of, open.item, open.made).hash(&mut all);
        all.finish()
    }

    /// Another number whenever what's drawn is something else.
    pub fn text_seq(&self) -> u64 {
        self.text_view.seq
    }

    pub(super) fn text_changed(&mut self) {
        self.text_view.seq += 1;
    }

    pub(super) fn open_text(&self) -> Option<&Open> {
        self.text_view.open.as_ref()
    }

    /// The window has room for so many lines, and for so many columns with the line numbers.
    pub fn text_resize(&mut self, lines: f32, columns: u32) {
        if self.text_view.room != (lines, columns) {
            self.text_view.room = (lines, columns);
            self.fit_text();
            self.go_on_reading(false);
        }
    }

    /// Wrap the text as its room, its kind and the settings want it.
    pub(super) fn fit_text(&mut self) {
        let (lines, columns) = self.text_view.room;
        let Some(item) = self.open_text().map(|o| o.item) else {
            return;
        };
        let document = self.text_kind(item).is_some_and(TextKind::is_document);
        let columns = match self.text_wraps() {
            true => {
                let room = columns.saturating_sub(self.text_margin()).max(8);
                if document {
                    room.min(MEASURE)
                } else {
                    room
                }
            }
            false => 0,
        };
        if let Some(open) = &mut self.text_view.open {
            if open.view.resize(lines, columns) {
                self.text_changed();
            }
        }
    }

    /// Columns that the line numbers take, with the space beside them. 0: there are none.
    pub fn text_margin(&self) -> u32 {
        let Some(open) = self.open_text() else {
            return 0;
        };
        match self.text_has_numbers() {
            true => open.view.digits() + 3,
            false => 0,
        }
    }

    fn text_is_document(&self) -> bool {
        let kind = self.open_text().and_then(|o| self.text_kind(o.item));
        kind.is_some_and(TextKind::is_document)
    }

    /// It's from the days of DOS, and looks as it did then: code page 437, or one of the files that came with what people shared. Kodi and others
    /// write XML into an `.nfo`, which is none of them.
    pub fn text_is_dos(&self) -> bool {
        let Some(open) = self.open_text().filter(|o| !o.made) else {
            return false;
        };
        let Some(window) = open.view.window() else {
            return false;
        };
        let name = self.source.name(open.item);
        let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
        let shared = ["nfo", "diz"]
            .iter()
            .any(|e| e.eq_ignore_ascii_case(ending));
        window.encoding == Encoding::Cp437 || shared && !window.markup
    }

    /// The width of a DOS screen, which is in the middle of the window, in columns. 0: the text begins at the left edge, as in an editor, also where it's wrapped
    /// before the right one (the owner, 2027-01-01).
    pub fn text_measure(&self) -> u32 {
        match self.text_is_dos() {
            true => DOS,
            false => 0,
        }
    }

    pub fn text_wraps(&self) -> bool {
        let now = self.text_view.wraps[self.wraps_as()];
        now.unwrap_or_else(|| self.settings.text_wrap.or(self.wraps_as() == 1))
    }

    /// 1: as documents do. A text from the days of DOS has its own line breaks.
    fn wraps_as(&self) -> usize {
        usize::from(self.text_is_document() && !self.text_is_dos())
    }

    pub fn text_has_numbers(&self) -> bool {
        let document = self.text_is_document();
        let total = || self.open_text()?.view.window()?.total;
        let short = || document && (self.text_is_dos() || total().is_some_and(|n| n < SHORT));
        let now = self.text_view.numbers[usize::from(document)];
        now.unwrap_or_else(|| self.settings.text_line_numbers.or(!short()))
    }

    /// View > Text > Wrap Lines. It's for this kind of text, and only for now: the settings say what's usual.
    pub fn toggle_text_wrap(&mut self) {
        let (wraps, kind) = (self.text_wraps(), self.wraps_as());
        self.text_view.wraps[kind] = Some(!wraps);
        self.text_settings_changed();
    }

    /// View > Text > Line Numbers, in the same way.
    pub fn toggle_text_numbers(&mut self) {
        let (numbers, document) = (self.text_has_numbers(), self.text_is_document());
        self.text_view.numbers[usize::from(document)] = Some(!numbers);
        self.text_settings_changed();
    }

    /// The HTML file on the screen, for the browser when somebody asks for it. None from an archive: a page in there can't have its pictures, and
    /// nothing is unpacked for it.
    pub fn text_for_a_browser(&self) -> Option<PathBuf> {
        let path = self.source.path(self.open_text()?.item)?;
        let ending = path.extension()?.to_ascii_lowercase();
        let page = ["html", "htm", "xhtml"].iter().any(|e| ending == *e);
        page.then(|| path.to_path_buf())
    }

    /// For a screen reader: the lines on the screen, with up to `most` of those that are loaded before and after them, and how many come before.
    /// Nothing is read for it.
    pub fn text_lines_around(&self, most: usize) -> Option<(Vec<Drawn>, usize)> {
        let open = self
            .open_text()
            .filter(|_| !self.text_waits_for_its_form())?;
        let (mut lines, before) = open.view.lines_around(most);
        if self.text_margin() == 0 {
            lines.iter_mut().for_each(|l| l.number = None);
        }
        Some((lines, before))
    }

    /// The same for VoiceOver, as one string.
    pub fn text_aloud(&self) -> crate::text_file::aloud::Aloud {
        use crate::text_file::aloud::{of, MORE};
        let shown = self.text_frame().map_or(0, |f| f.lines.len());
        let around = self.text_lines_around(MORE);
        around.map_or_else(Default::default, |(lines, before)| {
            of(&lines, before, shown)
        })
    }

    /// What to draw. Nothing until the first rows have come.
    pub fn text_frame(&self) -> Option<Frame> {
        let open = self.open_text()?;
        if self.text_waits_for_its_form() {
            return None;
        }
        let mut frame = open.view.window().is_some().then(|| open.view.frame())?;
        if self.text_margin() == 0 {
            frame.lines.iter_mut().for_each(|l| l.number = None);
        }
        Some(frame)
    }

    /// Why there's no text, in the words of a card.
    pub fn text_trouble(&self) -> Option<(&'static str, &'static str)> {
        if self.reading().is_some() {
            return self.book_trouble();
        }
        Some(match self.open_text()?.view.trouble()? {
            Trouble::Gone => (
                "This file isn't there anymore",
                "It was moved, renamed or deleted.",
            ),
            Trouble::Forbidden => ("Blaze can't read this file", "The system doesn't allow it."),
            Trouble::Slow => (
                "This file takes too long to read",
                "The drive may be slow or disconnected.",
            ),
            Trouble::Changing => (
                "This file keeps changing",
                "Blaze tries again when you come back to it.",
            ),
            Trouble::NotText(Some(Known::Pdf)) => (
                "This is a PDF",
                "Give it a name that ends in .pdf to see it in Blaze.",
            ),
            Trouble::NotText(Some(Known::TransportStream)) => {
                ("This is a video", "Its name says it's a text file.")
            }
            Trouble::NotText(None) => (
                "This isn't a text file",
                "Its name says it's one, but something else is in it.",
            ),
            Trouble::TooLarge => (
                "This file is too large to show from an archive",
                "Unpack it first.",
            ),
            Trouble::Locked => (
                "This file is locked with a password",
                "Blaze can't open locked files in this kind of archive.",
            ),
            Trouble::Packed => (
                "This file is packed in a way that Blaze doesn't read",
                "Other files in its archive may still open.",
            ),
            Trouble::Damaged => (
                "This file is damaged in its archive",
                "It didn't come out of the archive whole.",
            ),
            Trouble::Failed => ("Blaze can't read this file", "The drive reported an error."),
        })
    }

    pub(super) fn tick_text_file(&mut self, now: Instant) -> Option<Instant> {
        let of = self.content_gen;
        let item = self.displayed_item.filter(|_| self.text_presented());
        let stays = self.book_stays_open();
        if !stays && self.open_text().map(|o| (o.item, o.of)) != item.map(|i| (i, of)) {
            self.close_text();
            if let Some(item) = item {
                self.open_text_file(item);
            }
            self.text_changed();
            self.emit_panels_changed();
            self.follow_book_bar();
        }
        self.follow_contents();
        if self.book_shows_a_photo() {
            return self.tick_book().then(|| now + Duration::from_millis(2));
        }
        if self.held_nav().is_none() {
            let open = self.text_view.open.as_ref()?;
            open.stays.store(true, Ordering::Relaxed);
        }
        self.text_view.open.as_ref()?;
        self.take_copied_text();
        let open = self.text_view.open.as_mut()?;
        if let Some(got) = open.session.poll() {
            let of = |view: &View| view.window().map(|w| (w.edition, w.len));
            let was = of(&open.view);
            let took = open.view.take(got);
            // Another program has written to the file, and nobody has said so yet: a page that was made from the old one isn't its page.
            let another = was.is_some() && of(&open.view).is_some_and(|now| Some(now) != was);
            if another && !open.made && open.reading.is_none() {
                (open.page, open.other) = (None, None);
                if let Some(making) = open.making.take() {
                    self.make_text(making.hides);
                }
            }
            if took {
                self.fit_text();
                self.text_changed();
                self.emit_panels_changed();
            }
            self.go_on_reading(false);
        }
        let open = self.text_view.open.as_mut()?;
        let fresh = open
            .view
            .window()
            .is_some_and(|w| open.session.is_of_now(w));
        if let Some(what) = open.looks_again.take_if(|_| fresh) {
            self.text_find(&what);
        }
        let open = self.text_view.open.as_mut()?;
        // The count is done, or has come past what's on the screen: its lines can have their numbers.
        let (total, window) = (open.session.total(), open.view.window());
        let missing = window.is_some_and(|w| {
            let first = w.lines.iter().find(|l| l.row.begins);
            first.is_some_and(|l| l.number.is_none() && open.session.knows_line_at(l.row.start))
        });
        if missing || total.is_some() && total != open.told {
            open.told = total;
            self.go_on_reading(true);
            self.emit_panels_changed();
        }
        self.open_in_its_form();
        let makes = self.follow_making() | self.tick_book();
        self.paint_text();
        // Whoever wanted to paint it found that the file is another one by now.
        if (self.text_view.open.as_mut()).is_some_and(|o| o.session.take_changed()) {
            self.go_on_reading(true);
        }
        let searches = self.follow_search();
        let open = self.text_view.open.as_ref()?;
        if makes {
            return Some(now + Duration::from_millis(2));
        }
        if searches {
            return Some(now + Duration::from_millis(16));
        }
        if open.session.waits() {
            return Some(now + Duration::from_millis(2));
        }
        // Somebody else counts, and nobody waits for it.
        open.session
            .counts()
            .then(|| now + Duration::from_millis(100))
    }

    /// Give the words near the screen their colours, and take those that have come.
    fn paint_text(&mut self) {
        let dark = self.hud_dark;
        let Some(open) = &mut self.text_view.open else {
            return;
        };
        let mut changed = false;
        // What was painted of the text as it was before is dropped there.
        if let Some(painted) = open.session.poll_paint(open.view.window(), dark) {
            changed = open.view.paint(painted);
        }
        if open.dark != dark {
            open.dark = dark;
            open.view.wash();
            changed = true;
        }
        if open.session.can_paint() {
            if let Some((range, window)) = open.view.unpainted().zip(open.view.window()) {
                let name = self.source.name(open.item);
                open.session.paint(name, window, range, dark);
            }
        }
        if changed {
            self.text_changed();
        }
    }

    fn open_text_file(&mut self, item: usize) {
        if self.text_view.places_of != self.content_gen {
            self.text_view.places.clear();
            self.text_view.book_places.clear();
            self.text_view.places_of = self.content_gen;
            self.text_view.partly.clear();
        }
        let top = self.text_view.places.get(&item).copied().unwrap_or(0);
        let stays = Arc::new(AtomicBool::new(self.held_nav().is_none()));
        let book = super::book::is_book(self.source.name(item));
        self.text_view.open = Some(Open {
            item,
            of: self.content_gen,
            session: Session::new(
                match book {
                    // Its words come with its first chapter.
                    true => Input::Made(Arc::default()),
                    false => Input::of(&self.source, item).until(&stays),
                },
                self.text_view.readers.clone(),
            ),
            view: View::new(top),
            told: None,
            dark: self.hud_dark,
            search: None,
            other: None,
            page: None,
            made: false,
            making: None,
            looks_again: None,
            stays,
            asked_form: false,
            squeezed: false,
            reading: book.then(|| {
                let place = self.text_view.book_places.get(&item);
                super::book::Reading::at(place.copied().unwrap_or_default())
            }),
        });
        self.fit_text();
        self.go_on_reading(false);
    }

    fn close_text(&mut self) {
        let Some(open) = self.text_view.open.take() else {
            return;
        };
        if let Some(place) = open.reading.as_ref().and_then(|r| r.place()) {
            if open.of == self.text_view.places_of {
                self.text_view.book_places.insert(open.item, place);
            }
            return;
        }
        if open.of == self.text_view.places_of {
            if self.text_view.places.len() >= PLACES {
                self.text_view.places.clear();
            }
            let top = open.of_the_file().1.top();
            self.text_view.places.insert(open.item, top);
        }
    }

    /// Ask for the rows that are needed next.
    pub(super) fn go_on_reading(&mut self, force: bool) {
        if let Some(open) = &mut self.text_view.open {
            if let Some(look) = open.view.wants(force) {
                open.session.look(look);
                self.effects
                    .push(contract::CoreEffect::SetWake(Some(self.now)));
            }
        }
    }

    fn move_text(&mut self, how: impl FnOnce(&mut View) -> bool) {
        if let Some(open) = &mut self.text_view.open {
            how(&mut open.view);
            // Whoever goes on tries again, too.
            let again = open.view.trouble().is_some();
            self.text_changed();
            self.go_on_reading(again);
        }
    }

    /// Down by so many lines, or up. Parts of a line, too.
    pub fn text_scroll(&mut self, lines: f32) {
        self.move_text(|v| v.scroll(lines));
    }

    /// The same for a host whose texts spring at their ends: how many of the lines were too many.
    pub fn text_scroll_and_rest(&mut self, lines: f32) -> f32 {
        let mut rest = 0.0;
        self.move_text(|v| {
            rest = v.scroll_and_rest(lines);
            true
        });
        rest
    }

    /// The scroll bar was dragged to this part of it.
    pub fn text_scroll_to(&mut self, part: f64) {
        self.move_text(|v| v.go_to_part(part));
    }

    /// A click at byte `at` of a drawn line's text. `clicks`: 2 for the word, 3 for the line.
    pub fn text_press(&mut self, line: &Drawn, at: usize, clicks: u32, extend: bool) {
        self.move_text(|v| {
            v.press(line, at, clicks, extend);
            true
        });
    }

    pub fn text_drag(&mut self, line: &Drawn, at: usize) {
        self.move_text(|v| {
            v.drag(line, at);
            true
        });
    }

    pub fn text_has_selection(&self) -> bool {
        if self.text_page().is_some() {
            return self.text_view.page_selected;
        }
        self.open_text()
            .is_some_and(|o| o.view.selected().is_some())
    }

    /// The keys that move through a text. Up, Down and Page Up and Down would pan a photo or change the folder, and Home and End go to
    /// the first and last photo.
    pub(super) fn text_key(
        &mut self,
        key: BlazeKey,
        mods: contract::Modifiers,
        repeat: bool,
    ) -> bool {
        // Ctrl with Home and End is what most programs have for the ends of a text. Home and End alone do the same here.
        let ends = matches!(key, BlazeKey::Home | BlazeKey::End);
        let plain = mods == contract::Modifiers::NONE || ends && mods == contract::Modifiers::CTRL;
        if !plain || !self.text_presented() || self.open_text().is_none() {
            return false;
        }
        if self.text_page().is_some() {
            let to = match key {
                BlazeKey::ArrowUp | BlazeKey::ArrowDown => {
                    self.glide_press(key, key == BlazeKey::ArrowDown, repeat);
                    return true;
                }
                BlazeKey::PageUp => PageMove::Pages(-1),
                BlazeKey::PageDown => PageMove::Pages(1),
                BlazeKey::Home => PageMove::Top,
                BlazeKey::End => PageMove::End,
                _ => return false,
            };
            self.glide_stop();
            self.move_page(to);
            return true;
        }
        match key {
            BlazeKey::ArrowUp => self.text_scroll(-1.0),
            BlazeKey::ArrowDown => self.text_scroll(1.0),
            BlazeKey::PageUp => self.move_text(|v| v.page(false)),
            BlazeKey::PageDown => self.move_text(|v| v.page(true)),
            BlazeKey::Home => self.text_scroll_to(0.0),
            BlazeKey::End => self.text_scroll_to(1.0),
            _ => return false,
        }
        true
    }

    /// Copy with nothing selected in a text means the file. There's no picture of it, and a clear pixel went to the clipboard as one.
    pub(super) fn copy_text_as_file(&mut self) -> bool {
        let Some(item) = self.displayed_item.filter(|&i| self.item_is_text(i)) else {
            return false;
        };
        if self.displayed_item_for_file_action().is_none() {
            return true; // nobody has seen it yet
        }
        match self.source.path(item).map(Path::to_path_buf) {
            Some(path) => self.copy_files(vec![path], false),
            None => self.show_toast("Select some text to copy it"), // it's in an archive
        }
        true
    }

    /// A command that means the text while there's one. Returns whether it was for the text.
    pub(super) fn text_command(&mut self, action: Action) -> bool {
        if !self.text_presented() || self.open_text().is_none() {
            return false;
        }
        // What's selected in a page is the host's.
        if self.text_page().is_some() {
            match action {
                Action::SelectAll => {
                    self.move_page(PageMove::SelectAll);
                    return true;
                }
                Action::Copy if self.text_view.page_selected => {
                    self.move_page(PageMove::Copy);
                    return true;
                }
                Action::Copy | Action::DeselectAll => return false,
                _ => {}
            }
        }
        match action {
            Action::Copy => return self.copy_selected_text(),
            Action::SelectAll => self.move_text(|v| {
                v.select_all();
                true
            }),
            Action::DeselectAll => {
                let had = self.text_has_selection();
                self.move_text(View::deselect);
                return had;
            }
            Action::ZoomIn => self.text_resized(1.0),
            Action::ZoomOut => self.text_resized(-1.0),
            Action::ScaleFit | Action::ScaleOriginal | Action::ToggleOriginal => {
                self.text_resized(SIZE - self.settings.text_size);
            }
            Action::RotateCw | Action::RotateCcw | Action::SaveRotation => {
                self.show_toast("Text files can't be rotated");
            }
            Action::ScaleFill => {}
            _ => return false,
        }
        true
    }

    /// Larger or smaller letters, by so many points. It's a setting, as the next file should have them, too.
    fn text_resized(&mut self, points: f32) {
        let size = size_near(self.settings.text_size + points);
        if size != self.settings.text_size {
            self.settings.text_size = size;
            self.save_settings_soon();
        }
        self.text_changed();
        self.show_toast(&format!("Text size {size}"));
    }

    /// Somebody has chosen how texts look.
    pub fn set_text_settings(&mut self, chosen: TextSettings) {
        let TextSettings {
            font,
            size,
            line_numbers,
            wrap,
            ligatures,
        } = chosen;
        // What the menu has switched for now gives way to what's chosen here, and only to that. Another size leaves the lines as they are.
        if wrap != self.settings.text_wrap {
            self.text_view.wraps = Default::default();
        }
        if line_numbers != self.settings.text_line_numbers {
            self.text_view.numbers = Default::default();
        }
        let settings = &mut self.settings;
        settings.text_font = font;
        settings.text_size = size_near(size);
        settings.text_line_numbers = line_numbers;
        settings.text_wrap = wrap;
        settings.text_ligatures = ligatures;
        self.save_settings_soon();
        self.text_settings_changed();
    }

    /// The settings are others now.
    pub fn text_settings_changed(&mut self) {
        self.fit_text();
        self.text_changed();
        self.go_on_reading(false);
    }

    /// Returns whether there was something to copy. If not, Copy means the file, as it does for a photo.
    fn copy_selected_text(&mut self) -> bool {
        let Some(open) = &mut self.text_view.open else {
            return false;
        };
        let (Some((from, to)), Some(encoding)) = (open.view.selected(), open.view.encoding())
        else {
            return false;
        };
        open.session.copy(from, to, encoding, open.view.window());
        self.effects
            .push(contract::CoreEffect::SetWake(Some(self.now)));
        true
    }

    /// Somebody has copied something else. What's still being read for the clipboard mustn't take its place.
    pub(super) fn forget_text_copy(&mut self) {
        if let Some(open) = &mut self.text_view.open {
            open.session.forget_copy();
            if let Some(other) = &mut open.other {
                other.session.forget_copy();
            }
        }
    }

    fn take_copied_text(&mut self) {
        let got = self
            .text_view
            .open
            .as_mut()
            .and_then(|o| o.session.poll_copy());
        match got {
            None => {}
            Some(Ok(text)) => {
                self.effects.push(contract::CoreEffect::WriteClipboard(
                    contract::ClipboardPayload::Text {
                        text,
                        toast: Some("Copied text".to_string()),
                    },
                ));
            }
            Some(Err(Trouble::TooLarge)) => {
                self.show_toast("Too much to copy at once. 64 MB is the most.")
            }
            Some(Err(Trouble::Changing)) => {
                if let Some(open) = &mut self.text_view.open {
                    open.session.forget_all();
                }
                self.go_on_reading(true); // so that it's on the screen as it is now
                self.show_toast("Nothing copied. The file has changed.")
            }
            Some(Err(_)) => self.show_toast("Nothing copied. The file can't be read now."),
        }
    }

    /// Look for this text, from what's on the screen on. Nothing ends the search.
    pub fn text_find(&mut self, what: &str) {
        let Some(open) = &mut self.text_view.open else {
            return;
        };
        open.looks_again = None;
        if what.is_empty() {
            open.search = None;
            open.session.stop_finding();
            open.view.show_found(None);
            return self.text_changed();
        }
        let how = self.text_view.how;
        // Somebody is still typing it, and what was found before stays meanwhile.
        if pattern::whats_wrong(what, how).is_some() {
            return;
        }
        if (open.search.as_ref()).is_some_and(|s| (&*s.what, s.how) == (what, how)) {
            return;
        }
        let Some(window) = open.view.window() else {
            return;
        };
        // The file is being read in another encoding, and only then can it be looked for.
        if !open.session.is_of_now(window) {
            open.looks_again = Some(what.to_string());
            return;
        }
        // While somebody goes on typing, it stays at the place where they began.
        let from = match &open.search {
            Some(before) => before.from,
            None => open.view.selected().map_or(open.view.top(), |s| s.0),
        };
        let found = open.session.find(what, how, window, from);
        open.view.show_found(found.clone());
        open.search = Some(Search {
            what: what.to_string(),
            how,
            found,
            from,
            at: None,
            told: Default::default(),
        });
        self.text_changed();
        self.effects
            .push(contract::CoreEffect::SetWake(Some(self.now)));
    }

    /// How somebody looks for something, here and in a page. It stays so until Blaze closes.
    pub fn text_find_how(&self) -> How {
        self.text_view.how
    }

    /// What's wrong with an expression that somebody is still typing.
    pub fn text_find_wrong(&self, what: &str) -> Option<&'static str> {
        pattern::whats_wrong(what, self.text_view.how)
    }

    /// What's looked for now is looked for again that way.
    pub fn set_text_find_how(&mut self, how: How, what: &str) {
        self.text_view.how = how;
        self.text_find(what);
    }

    /// Go to the next one, or back to the one before, around the end of the file.
    pub fn text_find_next(&mut self, back: bool) {
        let Some(open) = &mut self.text_view.open else {
            return;
        };
        let Some(search) = &mut open.search else {
            return;
        };
        let here = open.view.selected();
        let Some(found) = &search.found else { return };
        let next = {
            let found = find::lock(found);
            match back {
                false => found.from(here.map_or(search.from, |s| s.1)),
                true => found.back_from(here.map_or(search.from, |s| s.0)),
            }
        };
        if let Some((n, (from, to))) = next {
            search.at = Some(n);
            open.view.select(from, to);
            open.view.reveal(from);
            self.text_changed();
            self.go_on_reading(false);
        }
    }

    /// `None`: nobody looks for anything.
    pub fn text_search(&self) -> Option<TextSearch> {
        let open = self.open_text()?;
        let search = open.search.as_ref()?;
        let Some(found) = &search.found else {
            return Some(TextSearch {
                done: true,
                covered: 1.0,
                ..Default::default()
            });
        };
        let found = find::lock(found);
        let long = open.view.window().map_or(1, |w| (w.len - w.first).max(1));
        Some(TextSearch {
            at: search.at.map_or(0, |n| n + 1),
            count: found.len(),
            more: found.more,
            done: found.done,
            covered: (found.covered as f64 / long as f64).min(1.0),
        })
    }

    /// Show what has been found meanwhile, and the first one by itself. Returns whether the search goes on.
    fn follow_search(&mut self) -> bool {
        let Some(open) = &mut self.text_view.open else {
            return false;
        };
        let Some(search) = &mut open.search else {
            return false;
        };
        let goes_on = open.session.searches().unwrap_or(false);
        let Some(found) = &search.found else {
            return false;
        };
        let (now, first) = {
            let found = find::lock(found);
            (
                (found.len(), found.covered, found.done),
                found.from(search.from),
            )
        };
        if now == search.told {
            return goes_on;
        }
        search.told = now;
        // The nearest one comes first, as the search begins there.
        let go = search.at.is_none() && first.is_some();
        if let (true, Some((n, (from, to)))) = (go, first) {
            search.at = Some(n);
            open.view.select(from, to);
            open.view.reveal(from);
        } else if let Some((selected, _)) = open.view.selected() {
            // Those found before it since then move its number on.
            let found = find::lock(found);
            search.at = found
                .from(selected)
                .filter(|(_, p)| p.0 == selected)
                .map(|(n, _)| n)
                .or(search.at);
        }
        self.text_changed();
        self.go_on_reading(false);
        goes_on
    }

    /// The encoding that's used, and whether somebody has chosen it. A book says for itself what each of its parts is in.
    pub fn text_encoding(&self) -> Option<(Encoding, bool)> {
        if self.reading().is_some() {
            return None;
        }
        let (session, view) = self.open_text()?.of_the_file();
        let chosen = session.chosen();
        Some((chosen.or(view.encoding())?, chosen.is_some()))
    }

    /// Read the file in this encoding. `None`: as its beginning says.
    pub fn choose_text_encoding(&mut self, encoding: Option<Encoding>) {
        if self.reading().is_some() {
            return;
        }
        // It's about the file, so that's what's shown. What was made from it was made in the old one.
        self.show_the_source();
        if let Some(open) = &mut self.text_view.open {
            (open.other, open.page, open.making) = (None, None, None);
            // Its places were in the old encoding. It looks for the same words again once the file is read anew.
            open.looks_again = open
                .search
                .take()
                .map(|s| s.what)
                .or(open.looks_again.take());
            open.view.show_found(None);
            open.session.choose(encoding);
            self.go_on_reading(true);
        }
    }

    /// In Details: what the file is as a text. Its size comes from the disk, as every file's.
    pub(super) fn text_rows(&self, item: usize) -> Vec<DetailRow> {
        let pair = |label: &str, value: String| DetailRow::Pair {
            label: label.to_string(),
            value,
        };
        let mut rows = Vec::new();
        let size = self.exif_cache.get(&item).and_then(|d| d.file_size());
        if super::book::is_book(self.source.name(item)) {
            rows = self.book_rows(item);
            rows.extend(size.map(|n| {
                let size = format!("{} bytes", hud::format_thousands(n));
                pair("File Size", size)
            }));
            return rows;
        }
        let open = self.open_text().filter(|o| o.item == item);
        let window = open.and_then(|o| o.of_the_file().1.window());
        if let Some(size) = window.map(|w| w.len).or(size) {
            rows.push(pair(
                "File Size",
                format!("{} bytes", hud::format_thousands(size)),
            ));
        }
        if let Some(window) = window {
            rows.push(pair("Encoding", window.encoding.name().to_string()));
            if let Some(total) = window.total {
                rows.push(pair("Lines", hud::format_thousands(total)));
            }
            if let Some(endings) = window.endings.words() {
                rows.push(pair("Line Endings", endings));
            }
        }
        rows
    }

    pub(super) fn text_size_in_line(&self) -> Option<String> {
        if self.reading().is_some() {
            return self.book_says();
        }
        let window = self.open_text()?.of_the_file().1.window()?;
        Some(crate::meta::human_bytes(window.len))
    }
}

#[cfg(test)]
#[path = "text_file_tests.rs"]
pub(super) mod tests;
