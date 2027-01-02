//! The contents of the book on the screen, in the left pane beside Folders and Thumbnails (task #461). P opens them, and P again brings back what was there. The tab is only
//! there for a book that has contents, and goes with it. A comic has its pages instead ([`AppCore::comic_openable`]).

use super::book::Reading;
use super::*;
use crate::book::Book;
use crate::overlay::LeftTab;

/// A line of them, as the pane shows it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ContentsRow {
    /// Which one it is for a click, among those that are folded away as well.
    pub line: usize,
    pub level: u8,
    pub title: String,
    /// It leads somewhere. The others are only headings for what's below them.
    pub leads: bool,
    /// There are lines below it, and whether they show.
    pub open: Option<bool>,
    /// Somebody is there in the book.
    pub here: bool,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct BookContents {
    pub title: String,
    pub author: String,
    /// Any of its lines can be folded, so all of them leave room for the sign.
    pub folds: bool,
    pub rows: Vec<ContentsRow>,
}

impl BookContents {
    /// For a host that isn't written in Rust.
    pub fn json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// Theirs in [`AppCore`].
#[derive(Default)]
pub struct ContentsPane {
    before: Option<PaneBefore>,
    /// What they said last, and another number for each change.
    last: Option<Said>,
    seq: u64,
}

/// Of which book, and where in it: if none of this changes, they say the same.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Said {
    of: u64,
    part: usize,
    line: Option<usize>,
    folds: u64,
}

/// The left pane as it was before somebody pressed P.
#[derive(Clone, Copy, Debug)]
struct PaneBefore {
    open: bool,
    tab: LeftTab,
}

/// Which lines below others show, and where somebody has gone by one.
#[derive(Default)]
pub(super) struct Folds {
    /// The lines that show what's below them.
    open: std::collections::HashSet<usize>,
    /// The part whose line was brought into view last.
    seen: Option<usize>,
    /// Somebody has clicked this one.
    line: Option<usize>,
    /// Another number whenever a fold has changed.
    version: u64,
}

fn has_more(book: &Book, line: usize) -> bool {
    let level = |n: usize| book.contents.get(n).map(|l| l.level);
    level(line + 1) > level(line)
}

/// The lines around this one, from the inside out.
fn around(book: &Book, line: usize) -> Vec<usize> {
    let mut level = book.contents.get(line).map_or(0, |l| l.level);
    let mut all = Vec::new();
    for n in (0..line.min(book.contents.len())).rev() {
        if level == 0 {
            break;
        }
        if book.contents[n].level < level {
            level = book.contents[n].level;
            all.push(n);
        }
    }
    all
}

impl Reading {
    /// The line of the part that's on the screen: the one that was clicked, or the first that leads there, or the last before it.
    fn line_here(&self, book: &Book) -> Option<usize> {
        let part = |n: usize| book.contents.get(n).and_then(|l| l.part);
        let clicked = self.folds.line.filter(|n| part(*n) == Some(self.part));
        let mut lines = book.contents.iter();
        clicked
            .or_else(|| lines.position(|l| l.part == Some(self.part)))
            .or_else(|| (book.contents.iter()).rposition(|l| l.part.is_some_and(|p| p < self.part)))
    }

    /// Whoever comes to another part sees its line, and what's folded around it opens.
    fn bring_line(&mut self) {
        let Some(book) = self.book.clone() else {
            return;
        };
        if self.folds.seen.is_none() {
            // At first, what's below the outer lines shows, and nothing deeper.
            let outer = (0..book.contents.len()).filter(|n| book.contents[*n].level == 0);
            self.folds.open.extend(outer);
        }
        if self.folds.seen != Some(self.part) {
            self.folds.seen = Some(self.part);
            let here = self.line_here(&book);
            (self.folds.open).extend(here.into_iter().flat_map(|n| around(&book, n)));
            self.folds.version += 1;
        }
    }
}

impl AppCore {
    fn book_with_contents(&self) -> Option<(&Reading, &Arc<Book>)> {
        let item = self.displayed_item.filter(|i| !self.comic_openable(*i))?;
        self.open_text().filter(|o| o.item == item)?;
        let reading = self.reading()?;
        let book = reading.book.as_ref()?;
        (book.contents.iter())
            .any(|l| l.part.is_some())
            .then_some((reading, book))
    }

    /// The book on the screen has contents, and so the left pane a tab for them.
    pub fn book_has_contents(&self) -> bool {
        self.book_with_contents().is_some()
    }

    /// They're on the screen.
    pub fn book_contents_shown(&self) -> bool {
        self.left_pane_visible() == Some(LeftTab::Contents) && self.book_has_contents()
    }

    /// P in a book, and a click on the tab. What was in the pane before comes back.
    pub fn toggle_book_contents(&mut self) {
        if !self.book_has_contents() {
            return;
        }
        if self.book_contents_shown() {
            return self.pane_as_before();
        }
        let before = PaneBefore {
            open: self.folder_tree_open,
            tab: self.left_tab,
        };
        // Hidden with Tab, all panels come back, as with the other two.
        self.panels.reveal();
        if self.left_tab != LeftTab::Contents {
            self.contents.before = Some(before);
        }
        self.hide_folder_tree_visuals_for_tab_switch();
        self.folder_tree_open = true;
        self.left_tab = LeftTab::Contents;
        if let Some(reading) = self.reading_mut() {
            reading.bring_line();
        }
        self.contents_changed();
        self.emit_panels_changed();
    }

    /// The pane that was there before the contents, or none.
    fn pane_as_before(&mut self) {
        let before = self.contents.before.take();
        let before = before.filter(|b| b.open && b.tab != LeftTab::Contents);
        self.folder_tree_open = false;
        self.left_tab = before.map_or(LeftTab::Folders, |b| b.tab);
        match before.map(|b| b.tab) {
            Some(LeftTab::Folders) => {
                self.folder_tree_open = true;
                self.show_folder_tree();
            }
            Some(LeftTab::Thumbnails) => {
                self.folder_tree_open = true;
                self.on_thumbs_opened();
            }
            _ => {}
        }
        self.emit_panels_changed();
    }

    /// Each tick: the contents go with their book, and follow it from part to part.
    pub(super) fn follow_contents(&mut self) {
        if self.left_tab != LeftTab::Contents || !self.folder_tree_open {
            return;
        }
        let coming = self.book_is_coming() || self.target_item != self.displayed_item;
        if !self.book_has_contents() {
            if !coming {
                self.pane_as_before();
            }
            return;
        }
        let of = self.content_gen;
        let Some(reading) = self.reading_mut() else {
            return;
        };
        reading.bring_line();
        let now = Some(Said {
            of,
            part: reading.part,
            line: reading.folds.line,
            folds: reading.folds.version,
        });
        if self.contents.last != now {
            self.contents.last = now;
            self.contents_changed();
        }
    }

    fn contents_changed(&mut self) {
        self.contents.seq = self.contents.seq.wrapping_add(1);
        self.draw();
    }

    /// Another number whenever [`book_contents`](Self::book_contents) says something else. 0: they aren't on the screen.
    pub fn book_contents_seq(&self) -> u64 {
        match self.book_contents_shown() {
            true => self.contents.seq.max(1),
            false => 0,
        }
    }

    pub fn book_contents(&self) -> Option<BookContents> {
        let (reading, book) = self.book_with_contents()?;
        let here = reading.line_here(book);
        // What's below a line that's folded isn't there.
        let mut folded: Option<u8> = None;
        let mut rows = Vec::new();
        let mut folds = false;
        for (n, line) in book.contents.iter().enumerate() {
            let more = has_more(book, n);
            folds |= more;
            if folded.is_some_and(|level| line.level > level) {
                continue;
            }
            let open = reading.folds.open.contains(&n);
            folded = (more && !open).then_some(line.level);
            rows.push(ContentsRow {
                line: n,
                level: line.level,
                title: line.title.trim().to_string(),
                leads: line.part.is_some(),
                open: more.then_some(open),
                here: here == Some(n),
            });
        }
        Some(BookContents {
            title: book.title.clone(),
            author: book.author.clone(),
            folds,
            rows,
        })
    }

    /// A click on a line goes there. One that leads nowhere only shows what's below it, or hides that.
    pub fn book_contents_go(&mut self, line: usize) {
        let Some((_, book)) = self.book_with_contents() else {
            return;
        };
        let Some(to) = book.contents.get(line).cloned() else {
            return;
        };
        let Some(part) = to.part else {
            return self.book_contents_fold(line);
        };
        if let Some(reading) = self.reading_mut() {
            reading.folds.line = Some(line);
        }
        self.book_go_to(part, &to.name);
    }

    /// Shows what's below a line, or hides it.
    pub fn book_contents_fold(&mut self, line: usize) {
        if let Some(reading) = self.reading_mut() {
            let folds = &mut reading.folds;
            if !folds.open.remove(&line) {
                folds.open.insert(line);
            }
            folds.version += 1;
        }
    }
}
