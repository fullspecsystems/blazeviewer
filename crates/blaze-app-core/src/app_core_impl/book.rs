//! The book on the screen (task #461). To the rest of Blaze it's a text file that only has its page: a chapter is the page (`text_forms.rs`), and its words are the text, so
//! that everything that works on a text works on them, too. A worker opens the book, reads one chapter at a time, and brings its pictures. All of it is in memory.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use super::text_file::Open;
use super::*;
use crate::book::html::Place as Spot;
use crate::book::photo::Photo;
use crate::book::shelf::{Came, Shelf};
use crate::book::{Book, Trouble, INSIDE};
use crate::text_file::markdown::{Block, Kind, Leads, Page, Ways};
use crate::text_file::session::{Input, Session};
use crate::text_file::view::View;

/// What a host asks for when somebody clicks one of the arrows at the end of a page. No file of a book is called that, as its name would come without `#`.
pub const NEXT: &str = "book:next";
pub const BACK: &str = "book:back";
/// All pictures of a page that are kept.
const MOST_IN_ALL: usize = 128 << 20;
/// Parts with nothing in them that are gone past for one press, and how long that may take.
const MOST_PASSED: usize = 100;
const LONGEST_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Where a page begins when it comes up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Begins {
    /// Where somebody was in it, or at its top.
    #[default]
    Own,
    Top,
    /// Somebody has gone back to it from the page after it.
    End,
    /// At this block.
    Block(usize),
}

/// Where somebody wants to go in the book.
#[derive(Clone, Debug)]
enum To {
    Top,
    End,
    Name(String),
    /// Where somebody was when they went on to another file: this page of the part.
    Back(usize),
}

/// Nobody waits for that work any more once this is dropped: a job that hasn't begun never does.
struct Off(Arc<AtomicBool>);

impl Drop for Off {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// It's being read.
struct Asks {
    _off: Off,
    answer: Receiver<Result<Came, Trouble>>,
    part: usize,
    to: To,
    /// Since when somebody waits, and how many parts with nothing in them were gone past.
    since: Instant,
    passed: usize,
}

/// A picture's link, and its bytes if it can be read.
type Fetched = (String, Option<Vec<u8>>);

pub(super) struct Reading {
    shelf: Arc<Shelf>,
    pub(super) book: Option<Arc<Book>>,
    trouble: Option<Trouble>,
    /// The chapter that's on the screen, and which of its pages.
    pub(super) part: usize,
    page: usize,
    pages: Vec<Arc<Page>>,
    places: HashMap<String, Spot>,
    begins: Begins,
    /// Nothing that can be read comes before this part, or after it.
    first: bool,
    last: bool,
    asks: Option<Asks>,
    /// `None`: there's none, or it can't be read.
    pictures: HashMap<String, Option<Arc<Vec<u8>>>>,
    wanted: Vec<String>,
    fetching: Option<(Off, Receiver<Fetched>)>,
    /// What the contents call each part.
    names: Arc<Vec<String>>,
    /// Its contents in the left pane.
    pub(super) folds: super::book_contents::Folds,
    /// This part is only a picture.
    photo: Option<Photo>,
    /// And that's on the screen as a photo.
    pub(super) shown: Option<super::book_photo::Shown>,
}

impl Reading {
    /// Somebody was at this page of this part when they left it.
    pub(super) fn at((part, page): (usize, usize)) -> Self {
        Reading {
            shelf: Arc::default(),
            book: None,
            trouble: None,
            part,
            page,
            pages: Vec::new(),
            places: HashMap::new(),
            begins: Begins::Own,
            first: false,
            last: false,
            asks: None,
            pictures: HashMap::new(),
            wanted: Vec::new(),
            fetching: None,
            names: Arc::default(),
            folds: Default::default(),
            photo: None,
            shown: None,
        }
    }
}

impl Reading {
    /// Once there's something on the screen.
    pub(super) fn place(&self) -> Option<(usize, usize)> {
        (!self.pages.is_empty()).then_some((self.part, self.page))
    }

    /// "Part 2 of 12".
    fn says(&self) -> Option<String> {
        let all = self.book.as_ref()?.parts.len();
        let number = crate::words::number;
        (all > 1).then(|| format!("Part {} of {}", number(self.part + 1), number(all)))
    }

    /// Whether there's more before this page, and after it.
    fn ways_on(&self) -> (bool, bool) {
        let parts = self.book.as_ref().map_or(0, |b| b.parts.len());
        let back = self.page > 0 || self.part > 0 && !self.first;
        let next = self.page + 1 < self.pages.len() || self.part + 1 < parts && !self.last;
        (back, next)
    }

    /// The name that the contents have for the part that's on the screen, and nothing for one that they leave out.
    fn title(&self) -> String {
        self.names.get(self.part).cloned().unwrap_or_default()
    }

    /// The page with the ways on at its end, for whoever reads with a mouse.
    /// `None`: it's all on this page.
    pub(super) fn ways(&self) -> Option<Ways> {
        let (back, next) = self.ways_on();
        (back || next).then(|| Ways {
            title: self.title(),
            part: self.part + 1,
            parts: self.book.as_ref().map_or(1, |b| b.parts.len()),
            back,
            next,
            names: Arc::clone(&self.names),
        })
    }

    fn with_ways_on(&self, page: &Arc<Page>) -> Arc<Page> {
        let Some(ways) = self.ways() else {
            return Arc::clone(page);
        };
        let mut page = Page::clone(page);
        page.blocks.push(Block {
            kind: Kind::Ways,
            ways: Some(ways),
            ..Block::default()
        });
        Arc::new(page)
    }
}

/// Whether the file is a book that Blaze reads, by its name.
pub(super) fn is_book(name: &str) -> bool {
    crate::text_file::names::is_book(name)
}

/// The first line of the contents that leads to each part.
fn names(book: &Book) -> Vec<String> {
    let mut all = vec![String::new(); book.parts.len()];
    for line in &book.contents {
        let name = line.part.and_then(|part| all.get_mut(part));
        if let Some(name) = name.filter(|n| n.is_empty()) {
            *name = line.title.trim().to_string();
        }
    }
    all
}

/// The words of a page as a text, a line for each of its blocks.
fn words(page: &Page) -> String {
    let mut all = String::new();
    for block in &page.blocks {
        if !block.marker.is_empty() {
            all.push_str(&block.marker);
            all.push(' ');
        }
        let runs = block.words.iter().filter(|r| r.picture.is_empty());
        runs.for_each(|r| all.push_str(&r.text));
        for row in &block.rows {
            for (n, run) in row
                .iter()
                .enumerate()
                .flat_map(|(n, c)| c.iter().map(move |r| (n, r)))
            {
                if n > 0 && !all.ends_with('\t') {
                    all.push('\t');
                }
                all.push_str(&run.text);
            }
            all.push('\n');
        }
        all.push('\n');
    }
    all
}

impl AppCore {
    pub(super) fn reading(&self) -> Option<&Reading> {
        self.open_text()?.reading.as_ref()
    }

    /// What's on the screen is a book, or will be one.
    pub fn text_is_book(&self) -> bool {
        self.reading().is_some()
    }

    /// The book on the screen, once it's open.
    pub fn book(&self) -> Option<&Arc<Book>> {
        self.reading()?.book.as_ref()
    }

    /// Why there's none, in the words of a card.
    pub(super) fn book_trouble(&self) -> Option<(&'static str, &'static str)> {
        Some(match self.reading()?.trouble? {
            Trouble::Locked => (
                "This book is locked",
                "The store it came from has locked it, and Blaze can't open it.",
            ),
            Trouble::NoBook => (
                "This isn't a book",
                "Its name says it's one, but something else is in it.",
            ),
            Trouble::Damaged => ("Blaze can't read this book", "The file is damaged."),
            Trouble::Unknown => (
                "Blaze can't read this book",
                "It's packed in a way that Blaze doesn't know.",
            ),
            Trouble::TooLarge => ("Blaze can't read this book", "The file is too large."),
        })
    }

    /// "Part 2 of 12". A part is a file of the book and not always a chapter.
    pub fn book_says(&self) -> Option<String> {
        self.reading()?.says()
    }

    /// Find looks only in a part of this book, and says so: "Not found" was taken for the whole of it (the owner, 2027-01-02).
    pub fn finds_in_a_part(&self) -> bool {
        let book = self.reading().and_then(|r| r.book.as_ref());
        book.is_some_and(|b| b.parts.len() > 1)
    }

    /// For Details.
    pub(super) fn book_rows(&self, item: usize) -> Vec<DetailRow> {
        let open = self.open_text().filter(|o| o.item == item);
        let Some(book) = open.and_then(|o| o.reading.as_ref()?.book.as_ref()) else {
            return Vec::new();
        };
        let language = match book.language.is_empty() {
            true => String::new(),
            false => super::transcription::language_name(&book.language),
        };
        let parts = crate::words::number(book.parts.len());
        let more = if book.more { "More than " } else { "" };
        let layout = if book.fixed { "Fixed pages" } else { "" };
        let all = [
            ("Title", book.title.clone()),
            ("Author", book.author.clone()),
            ("Language", language),
            ("Format", book.format.clone()),
            ("Layout", layout.to_string()),
            ("Parts", format!("{more}{parts}")),
        ];
        let all = all.into_iter().filter(|(_, value)| !value.is_empty());
        all.map(|(label, value)| DetailRow::Pair {
            label: label.into(),
            value,
        })
        .collect()
    }

    /// Where the page on the screen begins, for the host that draws it.
    pub fn page_begins(&self) -> Begins {
        self.reading().map_or(Begins::Own, |r| r.begins.clone())
    }

    /// A page's place in the book, for its key ([`AppCore::text_page_key`]).
    pub(super) fn book_place(&self) -> Option<(usize, usize)> {
        self.reading().map(|r| (r.part, r.page))
    }

    /// Nothing of the book is there yet.
    pub(super) fn book_is_coming(&self) -> bool {
        self.reading()
            .is_some_and(|r| r.pages.is_empty() && r.trouble.is_none())
    }

    /// The book on the screen is a comic, and P goes into it as into an archive of pictures. One that's in an archive itself stays a book.
    pub fn comic_openable(&self, item: usize) -> bool {
        let here = self.open_text().filter(|o| o.item == item);
        let book = here.and_then(|o| o.reading.as_ref()?.book.as_ref());
        book.is_some_and(|b| b.comic) && self.source.path(item).is_some()
    }

    /// Somebody goes on past the end of the page, or back past its beginning. Returns whether there's more of the book there.
    pub fn book_turn(&mut self, on: bool) -> bool {
        let Some(reading) = self.reading_mut() else {
            return false;
        };
        if reading.asks.is_some() {
            return true;
        }
        let (back, next) = reading.ways_on();
        if !(if on { next } else { back }) {
            return false;
        }
        let (part, page) = (reading.part, reading.page);
        match on {
            true if page + 1 < reading.pages.len() => self.show_book_page(page + 1, Begins::Top),
            false if page > 0 => self.show_book_page(page - 1, Begins::End),
            true => self.ask_for_part(part + 1, To::Top),
            false => self.ask_for_part(part - 1, To::End),
        }
        true
    }

    /// What a part is called, for the line at the end of a page. Counted from 0.
    pub fn book_part_says(&self, part: usize) -> String {
        let ways = self.reading().and_then(Reading::ways);
        ways.map_or(String::new(), |w| w.says(part))
    }

    /// Goes to a part of the book, and there to the place with this name, or to its beginning.
    pub fn book_go_to(&mut self, part: usize, name: &str) {
        let Some(reading) = self.reading_mut() else {
            return;
        };
        if part == reading.part && !reading.pages.is_empty() {
            let (page, begins) = match reading.places.get(name) {
                Some((page, block)) => (*page, Begins::Block(*block)),
                None => (0, Begins::Top),
            };
            return self.show_book_page(page, begins);
        }
        self.ask_for_part(part, To::Name(name.to_string()));
    }

    /// A link that leads to another place in the book. Returns where the host goes: a block of the page that it has already, or nowhere, as the
    /// other page comes by itself.
    pub(super) fn follow_in_book(&mut self, link: &str) -> Option<Leads> {
        if link == NEXT || link == BACK {
            self.book_turn(link == NEXT);
            return Some(Leads::Nowhere);
        }
        let (part, name) = link.strip_prefix(INSIDE)?.split_once('#')?;
        let part: usize = part.parse().ok()?;
        let reading = self.reading_mut()?;
        let parts = reading.book.as_ref()?.parts.len();
        if part == reading.part {
            let (page, block) = reading.places.get(name).copied().unwrap_or((0, 0));
            if page == reading.page {
                // A chapter that was asked for before this click would take the page away again.
                reading.asks = None;
                return Some(Leads::Block(block));
            }
        }
        if part < parts {
            let name = name.to_string();
            self.book_go_to(part, &name);
        }
        Some(Leads::Nowhere)
    }

    /// The bytes of a picture of the book. `None`: they're on their way, and [`AppCore::text_seq`] is another one once they're here.
    pub fn book_picture(&mut self, link: &str) -> Option<Option<Arc<Vec<u8>>>> {
        let reading = self.reading_mut()?;
        if !link.starts_with(INSIDE) {
            return Some(None);
        }
        if let Some(here) = reading.pictures.get(link) {
            return Some(here.clone());
        }
        if !reading.wanted.iter().any(|w| w == link) {
            reading.wanted.push(link.to_string());
            self.effects
                .push(contract::CoreEffect::SetWake(Some(self.now)));
        }
        None
    }

    pub(super) fn reading_mut(&mut self) -> Option<&mut Reading> {
        self.text_view.open.as_mut()?.reading.as_mut()
    }

    fn ask_for_part(&mut self, part: usize, to: To) {
        self.go_past_to(part, to, (self.now, 0));
    }

    fn go_past_to(&mut self, part: usize, to: To, (since, passed): (Instant, usize)) {
        let readers = self.text_view.readers.clone();
        let item = self.open_text().map(|o| o.item);
        let now = self.now;
        let Some(Open {
            reading: Some(reading),
            stays,
            ..
        }) = self.text_view.open.as_mut()
        else {
            return;
        };
        let Some(item) = item else { return };
        let input = Input::of(&self.source, item).until(stays);
        let (tell, answer) = std::sync::mpsc::channel();
        let (shelf, off) = (Arc::clone(&reading.shelf), Arc::<AtomicBool>::default());
        let (place, _off) = (input.place(), Off(Arc::clone(&off)));
        readers.run(place, Arc::clone(&off), move || {
            _ = tell.send(shelf.read(&input, part, &off));
        });
        reading.asks = Some(Asks {
            _off,
            answer,
            part,
            to,
            since,
            passed,
        });
        self.effects.push(contract::CoreEffect::SetWake(Some(now)));
    }

    /// Takes what has come. Returns whether something is still on its way.
    pub(super) fn tick_book(&mut self) -> bool {
        // A tap isn't a hold: its book is opened at once, with the key still down.
        let blazing = self.held_nav().is_some()
            && crate::timing::elapsed_since(self.hold_start, self.now, self.initial_delay);
        let Some(reading) = self.reading_mut() else {
            return false;
        };
        if reading.asks.is_none() && reading.pages.is_empty() && reading.trouble.is_none() {
            // Nobody opens the books that they only go past. The tick after the key is up does.
            if blazing {
                return false;
            }
            let (part, page) = (reading.part, reading.page);
            self.ask_for_part(part, To::Back(page));
            return true;
        }
        let asks = reading.asks.as_ref().map(|a| a.answer.try_recv());
        match asks {
            Some(Err(TryRecvError::Empty)) => return true,
            Some(Err(TryRecvError::Disconnected)) => {
                reading.asks = None;
                reading.trouble = reading.pages.is_empty().then_some(Trouble::Damaged);
                self.text_changed();
            }
            Some(Ok(came)) => self.book_came(came),
            None => {}
        }
        // An empty part has asked for the one after it.
        let asks = self.reading().is_some_and(|r| r.asks.is_some());
        self.fetch_pictures() || asks
    }

    fn book_came(&mut self, came: Result<Came, Trouble>) {
        let Some(reading) = self.reading_mut() else {
            return;
        };
        let Some(asked) = reading.asks.take() else {
            return;
        };
        let mut came = match came {
            Ok(came) => came,
            Err(why) => {
                reading.trouble = Some(why);
                self.text_changed();
                return self.emit_panels_changed();
            }
        };
        if let Some(book) = came.book.take() {
            reading.names = Arc::new(names(&book));
            reading.book = Some(Arc::new(book));
            // Now it's known what P does here.
            self.maybe_show_anim_hint(self.held_nav().is_some());
        }
        let Some(reading) = self.reading_mut() else {
            return;
        };
        let parts = reading.book.as_ref().map_or(0, |b| b.parts.len());
        // A part without a word or a picture in it is gone past, in the direction that somebody is going. But not for long: a book can have thousands of them.
        let waited = self.now.saturating_duration_since(asked.since);
        let enough = asked.passed >= MOST_PASSED || waited > LONGEST_WAIT;
        let Some(reading) = self.reading_mut() else {
            return;
        };
        if came.pages.is_empty() && enough {
            let note = crate::book::shelf::note("There's nothing to show in this part.");
            came.pages = note.pages.into_iter().map(Arc::new).collect();
        }
        if came.pages.is_empty() {
            let next = match asked.to {
                To::End => asked.part.checked_sub(1),
                _ => Some(asked.part + 1).filter(|n| *n < parts),
            };
            match next {
                Some(next) => {
                    let so_far = (asked.since, asked.passed + 1);
                    return self.go_past_to(next, asked.to, so_far);
                }
                None if reading.pages.is_empty() => reading.trouble = Some(Trouble::Damaged),
                // There was only nothing on that side, and the line at the page's end doesn't lead there any more.
                None => {
                    let (page, begins) = match asked.to {
                        To::Top => (reading.page, Begins::End),
                        To::End => (reading.page, Begins::Top),
                        _ => return self.text_changed(),
                    };
                    match asked.to {
                        To::Top => reading.last = true,
                        _ => reading.first = true,
                    }
                    return self.show_book_page(page, begins);
                }
            }
            return self.text_changed();
        }
        let (page, begins) = match &asked.to {
            To::Top => (0, Begins::Top),
            To::End => (came.pages.len() - 1, Begins::End),
            To::Back(page) => ((*page).min(came.pages.len() - 1), Begins::Own),
            To::Name(name) => match came.places.get(name) {
                Some((page, block)) => (*page, Begins::Block(*block)),
                None => (0, Begins::Top),
            },
        };
        (reading.part, reading.pages, reading.places) = (came.part, came.pages, came.places);
        (reading.first, reading.last) = (false, false);
        reading.photo = came.photo;
        self.show_book_page(page, begins);
    }

    fn show_book_page(&mut self, page: usize, begins: Begins) {
        let readers = self.text_view.readers.clone();
        let Some(open) = self.text_view.open.as_mut() else {
            return;
        };
        let Some(reading) = open.reading.as_mut() else {
            return;
        };
        let Some(now) = reading.pages.get(page).cloned() else {
            return;
        };
        (reading.page, reading.begins) = (page, begins);
        (reading.pictures, reading.wanted) = (HashMap::new(), Vec::new());
        (reading.fetching, reading.asks) = (None, None);
        let text = Input::Made(Arc::new(words(&now).into_bytes()));
        let now = reading.with_ways_on(&now);
        open.session = Session::new(text, readers);
        (open.view, open.told, open.search) = (View::new(0), None, None);
        (open.page, open.made) = (Some(now), true);
        self.text_view.pages += 1;
        self.text_view.page_selected = false;
        self.text_view.moves.clear();
        self.fit_text();
        self.text_changed();
        self.go_on_reading(false);
        self.emit_panels_changed();
        let photo = self.reading().and_then(|r| r.photo.clone());
        self.book_page_is(photo);
    }

    /// One picture after the other, as the host asks for them.
    fn fetch_pictures(&mut self) -> bool {
        let readers = self.text_view.readers.clone();
        let source = Arc::clone(&self.source);
        let Some(Open {
            reading: Some(reading),
            item,
            ..
        }) = self.text_view.open.as_mut()
        else {
            return false;
        };
        let mut changed = false;
        if let Some((_, fetching)) = &reading.fetching {
            match fetching.try_recv() {
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => reading.fetching = None,
                Ok((link, bytes)) => {
                    let kept: usize = reading.pictures.values().flatten().map(|b| b.len()).sum();
                    let fits = |b: &Vec<u8>| kept + b.len() <= MOST_IN_ALL;
                    reading.wanted.retain(|w| *w != link);
                    reading
                        .pictures
                        .insert(link, bytes.filter(fits).map(Arc::new));
                    (reading.fetching, changed) = (None, true);
                }
            }
        }
        if let Some(link) = reading.wanted.first().cloned() {
            let (tell, answer) = std::sync::mpsc::channel();
            let shelf = Arc::clone(&reading.shelf);
            let place = crate::readers::Place::of_item(&source, *item);
            let off = Arc::<AtomicBool>::default();
            let kept = Off(Arc::clone(&off));
            readers.run(place, Arc::clone(&off), move || {
                let bytes = shelf.picture(&link, &off);
                _ = tell.send((link, bytes));
            });
            reading.fetching = Some((kept, answer));
        }
        let waits = reading.fetching.is_some();
        if changed {
            self.text_changed();
        }
        waits
    }
}

#[cfg(test)]
#[path = "book_tests.rs"]
mod tests;
