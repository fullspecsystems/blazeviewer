//! A text file as it's meant to be read, and its source (task #173).
//!
//! - **JSON** with a line for each value. That's a text of its own, in memory, so that it scrolls, wraps, selects and is searched like any
//!   other. The source comes first, as the plan says.
//! - **Markdown** as a page. The host draws it with its system's own letters, and the page comes first.
//! - **Drawings**, an `.svg` or a `.scad`: the picture, and the source that somebody wrote. The picture comes first, and for the viewer the
//!   file is one or the other (`text_file/drawing.rs`).
//! - **Art** (task #173): an `.nfo`, `.diz` or `.asc` with colour codes, or with a record that says it's a picture for a text screen. Its other
//!   form isn't made here: the file becomes a picture to the whole of Blaze, and a text again (`app_core_impl/scene_form.rs`). The picture
//!   comes first.

use super::text_file::{Open, Pages};
use super::*;
use crate::text_file::json::{self, Broken};
use crate::text_file::markdown::{self, Leads, Page};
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
    Markdown,
    /// A picture for a text screen that has a text's ending.
    Art,
    /// The source of an `.svg` or a `.scad`.
    Drawing,
}

/// What somebody did with the last file of each kind. It isn't kept.
#[derive(Clone, Copy, Debug)]
pub(super) struct Opens {
    json: bool,
    markdown: bool,
    art: bool,
}

impl Default for Opens {
    fn default() -> Self {
        Opens {
            json: false,
            markdown: true,
            art: true,
        }
    }
}

impl Opens {
    /// `None`: for drawings, `text_file::drawing` knows it.
    fn of(&mut self, form: Form) -> Option<&mut bool> {
        Some(match form {
            Form::Json | Form::JsonLines => &mut self.json,
            Form::Markdown => &mut self.markdown,
            Form::Art => &mut self.art,
            Form::Drawing => return None,
        })
    }

    /// Whether a text that's art opens as its picture.
    pub(super) fn art(&self) -> bool {
        self.art
    }
}

/// Where the keys go in a page, which the host scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageMove {
    Lines(i32),
    Pages(i32),
    Top,
    End,
    SelectAll,
    Copy,
}

/// A page that was made from the file.
enum Made {
    Text(Vec<u8>),
    Page(Page),
}

impl Form {
    fn of(name: &str) -> Option<Form> {
        let ending = name.rsplit_once('.')?.1.to_ascii_lowercase();
        Some(match ending.as_str() {
            "json" | "geojson" | "topojson" | "webmanifest" | "har" | "ipynb" => Form::Json,
            "jsonl" | "ndjson" => Form::JsonLines,
            "md" | "markdown" | "mdown" | "mkd" | "mkdn" => Form::Markdown,
            "nfo" | "diz" | "asc" => Form::Art,
            "svg" | "scad" => Form::Drawing,
            _ => return None,
        })
    }

    /// It's made from the text, and isn't a picture that Blaze draws from the file.
    fn is_made(&self) -> bool {
        !matches!(self, Form::Art | Form::Drawing)
    }
}

/// Why there's no other form.
enum Not {
    /// The line where it's wrong, and the byte of the text.
    Broken(u64, usize),
    TooLarge,
    TooMuch,
    Unread,
}

/// It's being made.
pub(super) struct Making {
    asking: Asking<Result<Made, Not>>,
    /// The file has only just opened, and would show its source for a moment.
    hides: bool,
    since: Instant,
}

fn make(form: Form, text: Result<String, Trouble>) -> Result<Made, Not> {
    let text = text.map_err(|_| Not::Unread)?;
    if form == Form::Markdown {
        return markdown::page(&text).map(Made::Page).ok_or(Not::TooMuch);
    }
    if !form.is_made() {
        return Err(Not::Unread); // never asked for: its picture isn't made from the text
    }
    let made = json::formatted(&text, form == Form::JsonLines);
    made.map(|t| Made::Text(t.into_bytes()))
        .map_err(|e| match e {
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
    /// Whether the source is on the screen. `None`: the file has nothing else to show here.
    pub fn text_shows_source(&self) -> Option<bool> {
        // A picture that's a text with colour codes has its source too, and it isn't on the screen.
        if self.art_picture_on_screen() || self.drawing_on_screen().is_some() {
            return Some(false);
        }
        let open = self.open_text()?;
        self.text_form().map(|_| !open.made)
    }

    fn text_form(&self) -> Option<Form> {
        let form = Form::of(self.source.name(self.open_text()?.item));
        form.filter(|f| match f {
            Form::Markdown => self.text_view.draws_pages,
            // Only one that a look has found to be art. Most files with these endings are plain text.
            Form::Art => self.text_on_screen_is_art(),
            _ => true,
        })
    }

    /// The page that's on the screen instead of the source. The same one again has the same address.
    pub fn text_page(&self) -> Option<&Arc<Page>> {
        let open = self.open_text().filter(|o| o.made)?;
        open.page.as_ref()
    }

    /// This host can draw a page. Without that, Markdown only has its source.
    pub fn draws_text_pages(&mut self) {
        self.text_view.draws_pages = true;
    }

    /// Another one for each page that was made. 0: none is on the screen.
    pub fn text_page_number(&self) -> u64 {
        match self.text_page() {
            Some(_) => self.text_view.pages,
            None => 0,
        }
    }

    /// The same for a file whenever it's opened again in this folder, so that the host finds its place in it.
    pub fn text_page_key(&self) -> String {
        let open = self.open_text();
        open.map_or(String::new(), |o| {
            format!("{}:{}", self.content_gen, o.item)
        })
    }

    /// The host says whether something is selected in the page. Copy means that, or the file.
    pub fn page_selected(&mut self, something: bool) {
        self.text_view.page_selected = something;
    }

    pub fn page_folder(&self) -> Option<&Path> {
        self.source.beside(self.open_text()?.item)
    }

    /// The file on a disk that a picture in the page is. Only from the file's folder or one in it, and never from anywhere else: a page
    /// that's looked at fetches nothing. Before it's read, a worker asks [`markdown::is_inside`].
    pub fn page_picture(&self, link: &str) -> Option<PathBuf> {
        let Leads::File(to) = markdown::leads(link) else {
            return None;
        };
        let inside = !to
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir));
        (inside && markdown::is_picture(&to)).then_some(self.page_folder()?.join(to))
    }

    /// Where the keys have gone in it since the host last asked.
    pub fn take_page_moves(&mut self) -> Vec<PageMove> {
        std::mem::take(&mut self.text_view.moves)
    }

    pub(super) fn move_page(&mut self, to: PageMove) {
        self.text_view.moves.push(to);
        self.text_changed();
    }

    /// Somebody has clicked a link in the page. Returns where the host goes: out, or to a heading. A file opens here.
    pub fn follow_link(&mut self, link: &str) -> Leads {
        let leads = markdown::leads(link);
        let Leads::File(to) = &leads else {
            return leads;
        };
        let item = self.open_text().map(|o| o.item);
        // From an archive there's no way to another file yet, and an album or a list may not say what's beside its files.
        let folder = item.and_then(|i| self.source.beside(i));
        match folder.map(|f| crate::address::tidy(&f.join(to))) {
            Some(file) => self.open_to_look(vec![file]),
            None => self.show_toast("Links to other files only work in folders"),
        }
        leads
    }

    /// View > Text > Show Source. The next file of this kind opens in the same way, until Blaze quits.
    pub(super) fn toggle_text_source(&mut self) {
        // The picture of a text with colour codes goes back to its text, and the next one opens as text.
        if self.art_picture_on_screen() {
            self.text_view.opens.art = false;
            return self.show_art_as(false);
        }
        if self.drawing_on_screen().is_some() {
            return self.show_drawings(true);
        }
        let Some(source) = self.text_shows_source() else {
            if self.text_presented() {
                self.show_toast("This file only has its source");
            }
            return;
        };
        let form = self.text_form();
        if let Some(opens) = form.and_then(|f| self.text_view.opens.of(f)) {
            *opens = source;
        }
        match form {
            Some(Form::Art) => return self.show_art_as(true),
            Some(Form::Drawing) => return self.show_drawings(false),
            _ => {}
        }
        if source {
            self.make_text(false);
        } else {
            self.turn_text();
        }
    }

    /// A file has just opened. If the last one of its kind was formatted, so is this one.
    pub(super) fn open_in_its_form(&mut self) {
        let fresh = |o: &&Open| o.view.window().is_some_and(|w| o.session.is_of_now(w));
        let open = self.open_text().filter(|o| !o.asked_form && fresh(o));
        if open.is_none() {
            return;
        }
        if let Some(open) = &mut self.text_view.open {
            open.asked_form = true;
        }
        // Whether a text with one of scene art's endings is a picture, only a look into it says. Its answer turns it.
        self.look_for_art();
        let form = self.text_form().filter(Form::is_made);
        let opens = form.and_then(|f| self.text_view.opens.of(f));
        if opens.is_some_and(|o| *o) {
            self.make_text(true);
        }
    }

    /// The item on the screen, if it's the picture of a drawing that has a source to show, also if it couldn't be drawn.
    fn drawing_on_screen(&self) -> Option<usize> {
        let item = self.displayed_item?;
        let parked = self.target_item.is_none_or(|target| target == item);
        let drawing = crate::text_file::drawing::is_drawing(self.source.name(item));
        let picture = || {
            let kind = crate::video::item_kind(self.source.as_ref(), item);
            kind == crate::video::LibraryItemKind::Image
        };
        (parked && drawing && picture()).then_some(item)
    }

    /// From now on, all drawings show as their source, or as pictures again. The one on the screen is read anew, and what was decoded ahead of it
    /// goes with that.
    pub(super) fn show_drawings(&mut self, source: bool) {
        use crate::text_file::drawing;
        if drawing::as_source() == source {
            return;
        }
        drawing::show_source(source);
        let is_one = |core: &Self, item: usize| drawing::is_drawing(core.source.name(item));
        let known = self.meta_cache.keys().chain(self.failed.iter()).copied();
        for item in known.collect::<Vec<_>>() {
            if is_one(self, item) {
                self.meta_cache.remove(&item);
                self.failed.remove(&item);
                self.failed_reason.remove(&item);
                self.forget_details(item);
            }
        }
        if let Some(item) = self.displayed_item.filter(|&i| is_one(self, i)) {
            self.leave_live_model();
            self.read_again(item, None);
        }
    }

    fn make_text(&mut self, hides: bool) {
        let now = self.now;
        let Some(open) = &mut self.text_view.open else {
            return;
        };
        if open.other.is_some() || open.page.is_some() {
            return self.turn_text();
        }
        let form = Form::of(self.source.name(open.item)).filter(Form::is_made);
        let (Some(window), Some(form)) = (open.view.window(), form) else {
            return;
        };
        // It's being read in another encoding. This one is made from what comes then.
        if !open.session.is_of_now(window) {
            open.asked_form = false;
            return;
        }
        let most = match form {
            Form::Markdown => markdown::MOST,
            _ => MOST,
        };
        if window.len > most {
            // Nobody has asked about this one.
            if !hides {
                let most = most >> 20;
                self.show_toast(&format!("Only files of up to {most} MB can be formatted"));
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
            || self.text_waits_for_its_picture()
    }

    /// Take the other form when it's done. Returns whether it's still being made.
    pub(super) fn follow_making(&mut self) -> bool {
        // A text that may be a picture for a text screen isn't drawn until a look has said, so this comes back for the answer.
        let waits = self.follow_art_look();
        let Some(open) = &mut self.text_view.open else {
            return false;
        };
        let Some(making) = &open.making else {
            return waits;
        };
        let Some(made) = making.asking.poll(Err(Not::Unread)) else {
            return true;
        };
        let by_itself = making.hides;
        open.making = None;
        match made {
            Ok(Made::Page(page)) => {
                open.page = Some(Arc::new(page));
                self.text_view.pages += 1;
                self.text_view.page_selected = false;
                self.turn_text();
            }
            Ok(Made::Text(bytes)) => {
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
        waits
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
            Not::TooMuch => self.show_toast("This file is too complex to be shown as a page"),
            Not::TooLarge => self.show_toast("This file is too deeply nested to be formatted"),
            Not::Unread => self.show_toast("Blaze couldn't read all of this file"),
        }
    }

    /// The other form comes to the front, with its own place and selection.
    fn turn_text(&mut self) {
        let Some(open) = &mut self.text_view.open else {
            return;
        };
        if open.page.is_some() {
            open.made = !open.made;
            self.text_view.moves.clear();
        } else if let Some(other) = &mut open.other {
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
