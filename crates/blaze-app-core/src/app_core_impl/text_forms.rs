//! A text file as it's meant to be read, and its source (task #173).
//!
//! - **JSON** with a line for each value. That's a text of its own, in memory, so that it scrolls, wraps, selects and is searched like any
//!   other. The source comes first, and for a file that a program has squeezed into a few endless lines the formatted one.
//! - **XML, SVG and CSS** in the same way, and only where they're squeezed: a tidy file has nothing to gain (`text_file/pretty.rs`).
//! - **Markdown** as a page. The host draws it with its system's own letters, and the page comes first.
//! - **RTF** in the same way (`text_file/rtf.rs`, task #448).
//! - **Drawings**, an `.svg` or a `.scad`: the picture, and the source that somebody wrote. The picture comes first, and for the viewer the
//!   file is one or the other (`text_file/drawing.rs`).
//! - **Art** (task #173): an `.nfo`, `.diz` or `.asc` with colour codes, or with a record that says it's a picture for a text screen. Its other
//!   form isn't made here: the file becomes a picture to the whole of Blaze, and a text again (`app_core_impl/scene_form.rs`). The picture
//!   comes first.

use super::text_file::{Open, Pages};
use super::*;
use crate::text_file::json::{self, Broken};
use crate::text_file::markdown::{self, Leads, Page};
use crate::text_file::pretty;
use crate::text_file::rtf;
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
    /// XML and SVG.
    Markup,
    Css,
    Markdown,
    Rtf,
    /// A picture for a text screen that has a text's ending.
    Art,
}

/// What somebody did with the last file of each kind: whether it showed as its other form. It isn't kept, and until somebody chooses, each
/// file shows in the form that's easier to read.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Opens {
    json: Option<bool>,
    markup: Option<bool>,
    css: Option<bool>,
    markdown: Option<bool>,
    rtf: Option<bool>,
    art: Option<bool>,
}

impl Opens {
    fn of(&mut self, form: Form) -> &mut Option<bool> {
        match form {
            Form::Json | Form::JsonLines => &mut self.json,
            Form::Markup => &mut self.markup,
            Form::Css => &mut self.css,
            Form::Markdown => &mut self.markdown,
            Form::Rtf => &mut self.rtf,
            Form::Art => &mut self.art,
        }
    }

    /// Whether a file opens in its other form. `squeezed`: a program has put it into a few endless lines.
    fn other(mut self, form: Form, squeezed: bool) -> bool {
        self.of(form).unwrap_or(match form {
            Form::Json | Form::Markup | Form::Css => squeezed,
            Form::JsonLines => false,
            Form::Markdown | Form::Rtf | Form::Art => true,
        })
    }

    /// Whether a text that's art opens as its picture.
    pub(super) fn art(&self) -> bool {
        self.other(Form::Art, false)
    }
}

/// How a file can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The picture it draws, or Markdown's page.
    Preview,
    /// Its text with a line for each value, tag or rule.
    Formatted,
    /// Its text as it's written.
    Source,
}

/// The sides that a file has, for a host's switch. It always has its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sides {
    pub preview: bool,
    pub formatted: bool,
    /// The one that's on the screen, or on its way there.
    pub now: Side,
    /// Its preview is a picture, and not a page.
    pub picture: bool,
    /// It's a RAW photo (task #459): the preview is the camera's picture, and the source is the one that Blaze develops.
    pub raw: bool,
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
    /// Asked with every tick, so it makes no copy of the name.
    fn of(name: &str) -> Option<Form> {
        let ending = name.rsplit_once('.')?.1;
        let is = |all: &[&str]| all.iter().any(|e| e.eq_ignore_ascii_case(ending));
        if is(&["md", "markdown", "mdown", "mkd", "mkdn"]) {
            Some(Form::Markdown)
        } else if is(&["rtf"]) {
            Some(Form::Rtf)
        } else if is(&["json", "geojson", "topojson", "webmanifest", "har", "ipynb"]) {
            Some(Form::Json)
        } else if is(&["jsonl", "ndjson"]) {
            Some(Form::JsonLines)
        } else if is(MARKUP) {
            Some(Form::Markup)
        } else if is(&["css"]) {
            Some(Form::Css)
        } else {
            is(&["nfo", "diz", "asc"]).then_some(Form::Art)
        }
    }

    /// How it's written, if its other form is a text that Blaze puts in order.
    fn kind(self) -> Option<pretty::Kind> {
        match self {
            Form::Json => Some(pretty::Kind::Json),
            Form::Markup => Some(pretty::Kind::Markup),
            Form::Css => Some(pretty::Kind::Css),
            Form::JsonLines | Form::Markdown | Form::Rtf | Form::Art => None,
        }
    }
}

/// What's written in tags and is no page for a browser.
const MARKUP: &[&str] = &[
    "svg",
    "xml",
    "plist",
    "xaml",
    "gpx",
    "kml",
    "rss",
    "atom",
    "xsl",
    "xslt",
    "xsd",
    "wsdl",
    "resx",
    "csproj",
    "vbproj",
    "vcxproj",
    "storyboard",
    "xib",
    "entitlements",
    "opf",
    "ncx",
    "dae",
    "x3d",
    "fodt",
    "mathml",
];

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
    pub(super) hides: bool,
    since: Instant,
}

fn make(form: Form, text: Result<String, Trouble>) -> Result<Made, Not> {
    let text = text.map_err(|_| Not::Unread)?;
    if form == Form::Markdown {
        return markdown::page(&text).map(Made::Page).ok_or(Not::TooMuch);
    }
    if form == Form::Rtf {
        return rtf::page(&text).map(Made::Page).ok_or(Not::TooMuch);
    }
    if form == Form::Art {
        return Err(Not::Unread); // never asked for: its picture isn't made from the text
    }
    let made = match form {
        Form::Markup => pretty::markup(&text),
        Form::Css => pretty::css(&text),
        _ => json::formatted(&text, form == Form::JsonLines),
    };
    made.map(|t| Made::Text(t.into_bytes()))
        .map_err(|e| match e {
            json::Trouble::TooLarge => Not::TooLarge,
            json::Trouble::Broken(Broken(at)) => {
                let before = &text.as_bytes()[..at];
                let line = before.iter().filter(|b| **b == b'\n').count();
                Not::Broken(line as u64 + 1, at)
            }
        })
}

/// The lines that are loaded, as far as that goes. A line that's too long for one row goes on in the next.
fn beginning(window: &Window) -> String {
    let mut text = String::new();
    for (n, line) in window.lines.iter().enumerate() {
        if n > 0 && line.row.begins {
            text.push('\n');
        }
        text.push_str(&line.shown.text);
        if text.len() > pretty::BEGINNING {
            break;
        }
    }
    text
}

impl AppCore {
    /// Whether the source is on the screen. `None`: the file has nothing else to show here.
    pub fn text_shows_source(&self) -> Option<bool> {
        // A picture that's a text with colour codes has its source too, and it isn't on the screen.
        if self.art_picture_on_screen() {
            return Some(false);
        }
        if self.drawing_on_screen().is_some() {
            let now = self.text_sides().map(|s| s.now);
            return Some(now == Some(Side::Source));
        }
        let open = self.open_text()?;
        self.text_form().map(|_| !open.made)
    }

    fn text_form(&self) -> Option<Form> {
        let form = Form::of(self.source.name(self.open_text()?.item));
        form.filter(|f| match f {
            Form::Markdown | Form::Rtf => self.text_view.draws_pages,
            // Only one that a look has found to be art. Most files with these endings are plain text.
            Form::Art => self.text_on_screen_is_art(),
            // A tidy one would look nearly the same.
            Form::Markup | Form::Css => self.open_text().is_some_and(|o| o.squeezed),
            _ => true,
        })
    }

    /// The sides of the file on the screen, and which one it shows. `None`: it only has one.
    pub fn text_sides(&self) -> Option<Sides> {
        let sides = |preview, formatted, now, picture| {
            Some(Sides {
                preview,
                formatted,
                now,
                picture,
                raw: false,
            })
        };
        if let Some(raw) = self.raw_sides() {
            return Some(raw);
        }
        if self.art_picture_on_screen() {
            return sides(true, false, Side::Preview, true);
        }
        let open = self.open_text();
        // Also while it's being made, so that a host's switch doesn't jump to and fro.
        let other = open.is_some_and(|o| o.made || o.making.is_some());
        if let Some(item) = self.drawing_on_screen() {
            // Each side finds out for itself, and until it has, the other one's answer counts. Without that the switch lost one of
            // its buttons for a frame whenever somebody changed the side (the owner, 2027-01-01).
            let squeezed = match open.filter(|o| o.asked_form) {
                Some(open) => open.squeezed,
                None if self.text_view.drawing.has_looked(self.content_gen, item) => {
                    self.text_view.drawing.squeezed
                }
                None => self.was_squeezed(item),
            };
            if !crate::text_file::drawing::as_source() {
                return sides(true, squeezed, Side::Preview, true);
            }
            // Before the text is there, as it will open.
            let formatted = match open {
                Some(open) if open.asked_form => other,
                _ => squeezed && self.text_view.opens.other(Form::Markup, squeezed),
            };
            let now = if formatted {
                Side::Formatted
            } else {
                Side::Source
            };
            return sides(true, squeezed, now, true);
        }
        let page = match self.text_form()? {
            Form::Markdown | Form::Rtf => true,
            Form::Art => return sides(true, false, Side::Source, true),
            _ => false,
        };
        let now = match (other, page) {
            (false, _) => Side::Source,
            (true, true) => Side::Preview,
            (true, false) => Side::Formatted,
        };
        sides(page, !page, now, false)
    }

    /// A click on a host's switch. The next file of this kind opens in the same way, until Blaze quits.
    pub fn show_side(&mut self, side: Side) {
        let Some(sides) = self.text_sides().filter(|s| s.now != side) else {
            return;
        };
        if sides.raw {
            return self.show_raw_as(match side {
                Side::Preview => crate::settings::RawLook::Preview,
                _ => crate::settings::RawLook::Developed,
            });
        }
        if self.drawing_on_screen().is_none() {
            // The other one is still being made, and somebody wants the source after all.
            let making = self.open_text().is_some_and(|o| o.making.is_some());
            if let (Side::Source, true, Some(form)) = (side, making, self.text_form()) {
                *self.text_view.opens.of(form) = Some(false);
                return self.show_the_source();
            }
            return self.toggle_text_source(); // it has two
        }
        let formatted = match side {
            Side::Preview => return self.show_drawings(false),
            Side::Formatted if !sides.formatted => return,
            side => side == Side::Formatted,
        };
        self.text_view.opens.markup = Some(formatted);
        match (sides.now, formatted) {
            (Side::Preview, _) => self.show_drawings(true), // and it opens as it was chosen
            (_, true) => self.make_text(false),
            (_, false) => self.show_the_source(),
        }
    }

    /// What's on the screen is the text as it's written from now on, and not what was made from it.
    pub(super) fn show_the_source(&mut self) {
        let Some(open) = &mut self.text_view.open else {
            return;
        };
        open.making = None;
        if open.made {
            self.turn_text();
        } else {
            self.text_changed();
        }
    }

    /// The page that's on the screen instead of the source. The same one again has the same address.
    pub fn text_page(&self) -> Option<&Arc<Page>> {
        let open = self.open_text().filter(|o| o.made)?;
        open.page.as_ref().filter(|_| !self.book_shows_a_photo())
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
        let place = self.book_place();
        let place = place.map_or(String::new(), |(part, page)| format!(":{part}:{page}"));
        open.map_or(String::new(), |o| {
            format!("{}:{}{place}", self.content_gen, o.item)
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
        if let Some(leads) = self.follow_in_book(link) {
            return leads;
        }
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
        if let Some(raw) = self.raw_sides() {
            return self.show_side(match raw.now {
                Side::Preview => Side::Source,
                _ => Side::Preview,
            });
        }
        // The picture of a text with colour codes goes back to its text, and the next one opens as text.
        if self.art_picture_on_screen() {
            self.text_view.opens.art = Some(false);
            return self.show_art_as(false);
        }
        if self.drawing_on_screen().is_some() {
            // From the picture to its text, and from a formatted one on to what's really in the file.
            return match self.text_sides().map(|s| s.now) {
                Some(Side::Formatted) => self.show_side(Side::Source),
                now => self.show_drawings(now == Some(Side::Preview)),
            };
        }
        // The switch says Formatted while that's still being made, and then this leads to the source, as a click there does.
        if self
            .open_text()
            .is_some_and(|o| o.making.is_some() && !o.made)
        {
            if let Some(form) = self.text_form() {
                *self.text_view.opens.of(form) = Some(false);
            }
            return self.show_the_source();
        }
        let Some(source) = self.text_shows_source() else {
            if self.text_presented() {
                self.show_toast(match self.reading() {
                    Some(_) => "A book has no source to show",
                    None => "This file only has its source",
                });
            }
            return;
        };
        if let Some(form) = self.text_form() {
            *self.text_view.opens.of(form) = Some(source);
        }
        if self.text_form() == Some(Form::Art) {
            return self.show_art_as(true);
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
        let name = self.open_text().map(|o| self.source.name(o.item));
        let kind = name.and_then(Form::of).and_then(Form::kind);
        if let Some(open) = &mut self.text_view.open {
            open.asked_form = true;
            let window = open.view.window();
            open.squeezed = kind
                .zip(window)
                .is_some_and(|(kind, window)| pretty::is_squeezed(kind, &beginning(window)));
        }
        self.keep_whether_squeezed();
        // Whether a text with one of scene art's endings is a picture, only a look into it says. Its answer turns it.
        self.look_for_art();
        let form = self.text_form().filter(|f| *f != Form::Art);
        let squeezed = self.open_text().is_some_and(|o| o.squeezed);
        if form.is_some_and(|f| self.text_view.opens.other(f, squeezed)) {
            self.make_text(true);
        }
    }

    /// What the last look into this file said, from whichever side it was taken.
    fn was_squeezed(&self, item: usize) -> bool {
        let known = self.text_view.was_squeezed.as_ref();
        known.is_some_and(|(path, was)| *was && self.source.path(item) == Some(path))
    }

    fn keep_whether_squeezed(&mut self) {
        let open = self.text_view.open.as_ref();
        let one = open.and_then(|o| Some((self.source.path(o.item)?.to_path_buf(), o.squeezed)));
        if one.is_some() {
            self.text_view.was_squeezed = one;
        }
    }

    /// The item on the screen, if it's a drawing with a source to show, whichever of the two it shows. Also one that couldn't be drawn.
    fn drawing_on_screen(&self) -> Option<usize> {
        let item = self.displayed_item?;
        let parked = self.target_item.is_none_or(|target| target == item);
        let one = crate::text_file::drawing::is_drawing(self.source.name(item));
        (parked && one).then_some(item)
    }

    /// An `.svg` is on the screen as its picture, and somebody has stopped there: a worker reads its beginning, which says whether the switch
    /// has a formatted side for it. Only a file on a drive, and nothing is downloaded.
    pub(super) fn tick_drawing_look(&mut self, now: Instant, blazing: bool) -> Option<Instant> {
        let at = self.content_gen;
        let here = self.drawing_on_screen();
        // Somebody has left the one that was to be looked into.
        let look = &mut self.text_view.drawing;
        if look.coming.is_some() && look.of != here.map(|item| (at, item)) {
            (look.coming, look.of) = (None, None);
        }
        let item = here.filter(|_| !blazing)?;
        if !crate::text_file::drawing::as_source() && !self.text_view.drawing.knows(at, item) {
            let path = self.source.path(item).filter(|_| {
                Form::of(self.source.name(item)) == Some(Form::Markup) && !self.file_not_here(item)
            });
            let look = path.map(|path| {
                let (tell, answer) = std::sync::mpsc::channel();
                let (place, path) = (crate::readers::Place::of(path), path.to_path_buf());
                let readers = &self.text_view.readers;
                let off = Arc::<std::sync::atomic::AtomicBool>::default();
                readers.run(place, off.clone(), move || {
                    let _ = tell.send(crate::text_file::drawing::is_squeezed(&path));
                });
                (answer, Off(off))
            });
            self.text_view.drawing = DrawingLook {
                of: Some((at, item)),
                coming: look,
                squeezed: false,
            };
        }
        let look = &mut self.text_view.drawing;
        let answer = look.coming.as_ref()?.0.try_recv();
        if answer == Err(std::sync::mpsc::TryRecvError::Empty) {
            return Some(now + self.frame_interval);
        }
        (look.coming, look.squeezed) = (None, answer == Ok(true));
        let squeezed = look.squeezed;
        if let Some(path) = self.source.path(item) {
            self.text_view.was_squeezed = Some((path.to_path_buf(), squeezed));
        }
        if squeezed {
            self.emit_panels_changed(); // the switch has one side more
        }
        None
    }

    /// It changes its side, and hasn't been shown with the new one yet. If nobody had seen the old one either, nobody knows which file this is, and
    /// Delete or Quick Sort have to wait.
    pub(super) fn drawing_is_on_its_way(&self) -> bool {
        let shown = self
            .presented_epoch
            .is_some_and(|at| at >= self.content_epoch);
        // Also when somebody goes on meanwhile: until the next one is there, this is the one that a command would be about.
        let here = self.displayed_item;
        here.is_some() && here == self.text_view.turning && !shown
    }

    /// From now on, all drawings show as their source, or as pictures again. The file on the screen is read anew if it's one, or if there's one
    /// near it: what was decoded ahead is the other side.
    pub(super) fn show_drawings(&mut self, source: bool) {
        use crate::text_file::drawing;
        if drawing::as_source() == source {
            return;
        }
        let unseen = self.text_is_unseen();
        drawing::show_source(source);
        let is_one = |core: &Self, item: usize| {
            item < core.source.len() && drawing::is_drawing(core.source.name(item))
        };
        let known = self.meta_cache.keys().chain(self.failed.iter()).copied();
        for item in known.collect::<Vec<_>>() {
            if is_one(self, item) {
                self.meta_cache.remove(&item);
                self.failed.remove(&item);
                self.failed_reason.remove(&item);
                self.forget_details(item);
            }
        }
        let Some(here) = self.displayed_item else {
            return;
        };
        let one = is_one(self, here);
        if one {
            self.leave_live_model();
            self.text_view.turning = unseen.then_some(here);
        }
        let near = self.targets.iter().chain(&self.target_item);
        if one || near.copied().any(|i| is_one(self, i)) {
            return self.read_again(here, None);
        }
        // One that's further away can still have its old side in memory, which is a clear pixel for a source.
        let source = Arc::clone(&self.source);
        let is_one = |item: usize| item < source.len() && drawing::is_drawing(source.name(item));
        self.pool.cancel_where(is_one);
        self.pending_uploads.retain(|o| !is_one(o.key.item));
        self.ring.evict_where(is_one, None);
    }

    pub(super) fn make_text(&mut self, hides: bool) {
        let now = self.now;
        let Some(open) = &mut self.text_view.open else {
            return;
        };
        if open.other.is_some() || open.page.is_some() {
            return self.turn_text();
        }
        let form = Form::of(self.source.name(open.item)).filter(|f| *f != Form::Art);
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
            || self.book_is_coming()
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
                let name = self.open_text().map(|o| self.source.name(o.item));
                let what = match name.and_then(Form::of) {
                    Some(Form::Markup) => "XML",
                    _ => "JSON",
                };
                self.show_toast(&format!("Line {line} isn't valid {what}"));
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

/// Whether the `.svg` on the screen is squeezed, while only its picture is there.
#[derive(Default)]
pub(super) struct DrawingLook {
    of: Option<(u64, usize)>,
    coming: Option<(std::sync::mpsc::Receiver<bool>, Off)>,
    squeezed: bool,
}

/// Once it's dropped, nobody waits for that look any more, and one that hasn't begun never does.
struct Off(Arc<std::sync::atomic::AtomicBool>);

impl Drop for Off {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl DrawingLook {
    fn knows(&self, deck: u64, item: usize) -> bool {
        self.of == Some((deck, item))
    }

    /// Its answer is there.
    fn has_looked(&self, deck: u64, item: usize) -> bool {
        self.knows(deck, item) && self.coming.is_none()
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
