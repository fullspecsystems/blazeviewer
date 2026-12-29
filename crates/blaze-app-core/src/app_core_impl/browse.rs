//! Browse (task #260): the `AppCore` half of [`crate::browse`].
//!
//! A host shows it, passes on what's typed and clicked, and draws [`browse_view`](AppCore::browse_view) and the rows in
//! view. Whatever is about a row names it by [`At`], as it was drawn, and goes by which file that is. So a click that
//! comes late never means another file.
//!
//! Only [`browse_open`](AppCore::browse_open) changes what's on screen.

use super::compare::item_id;
use super::*;
use crate::browse::{between, file_name, find, At, Layout, Place, Row, Rows, Sort, Spot, View};

impl AppCore {
    /// Open it, or put it away. The filter, the order, the focus and where it was scrolled to are still there on coming
    /// back, until another folder is opened. While it's away it does nothing at all.
    pub fn show_browse(&mut self, on: bool) {
        if std::mem::replace(&mut self.browse.visible, on) == on {
            return;
        }
        if on {
            self.browse.wake(&self.source);
            self.follow_deck_in_browse();
        } else {
            self.browse.rest();
        }
        self.emit_panels_changed();
    }

    pub fn browse_visible(&self) -> bool {
        self.browse.visible
    }

    /// Only the files with these words in their names. Nothing is opened by it, however few are left.
    pub fn browse_set_filter(&mut self, text: &str) {
        self.follow_deck_in_browse(); // so that it isn't cleared again a moment later
        if self.browse.filter != text {
            self.browse.filter = text.to_string();
            self.ask_browse();
        }
    }

    pub fn browse_set_sort(&mut self, sort: Sort) {
        if self.browse.sort != sort {
            self.browse.sort = sort;
            self.ask_browse();
        }
    }

    /// Whether the rows aren't all there is.
    pub(super) fn browse_filters(&self) -> bool {
        self.browse.visible && !self.browse.filter.trim().is_empty()
    }

    /// A grid or a list, of the same rows.
    pub fn browse_set_layout(&mut self, layout: Layout) {
        if self.browse.layout != layout {
            self.browse.layout = layout;
            self.emit_panels_changed();
        }
    }

    fn ask_browse(&mut self) {
        if self.browse.visible {
            self.browse.ask(&self.source, self.displayed_item);
            self.emit_panels_changed();
        } else {
            self.browse.outdated();
        }
    }

    /// Another deck may be up: more of the same folder, the folder read anew, or another one.
    fn follow_deck_in_browse(&mut self) {
        if !self.browse.is_new(&self.source) {
            return;
        }
        let place = self.browse_place();
        if place != self.browse.place {
            self.browse.start_over(place);
        }
        self.ask_browse();
    }

    fn browse_place(&self) -> Place {
        let archive = self.archive_scope.as_ref();
        let album = self.library_view.as_ref();
        Place {
            root: self.root.clone(),
            archive: archive.map(|a| {
                let file = a.full.container().unwrap_or(Path::new(""));
                (file.to_path_buf(), a.prefix.clone())
            }),
            album: album.and_then(|v| v.current.clone()),
        }
    }

    /// When to look again. Nothing to do and nobody to wake while Browse is closed, or its rows are up to date.
    pub(super) fn tick_browse(&mut self, now: Instant) -> Option<Instant> {
        if !self.browse.visible {
            return None;
        }
        self.follow_deck_in_browse();
        if self.browse.poll() {
            self.emit_panels_changed();
        }
        self.browse.pending().then(|| now + self.frame_interval)
    }

    /// The rows that can be drawn.
    fn browse_rows(&self) -> Option<&Rows> {
        self.browse.rows.as_ref().filter(|r| r.deck().is_some())
    }

    pub fn browse_view(&self) -> View {
        let (b, rows) = (&self.browse, self.browse_rows());
        let row = |spot: &Option<Spot>| rows?.row_of(spot.as_ref()?.item);
        let checked = rows.map_or(0, |r| self.checked_in_browse(r));
        View {
            version: b.version,
            filter: b.filter.clone(),
            sort: b.sort,
            layout: b.layout,
            rows: rows.map_or(0, |r| r.items.len()),
            of: rows.and_then(|r| r.deck()).map_or(0, |d| d.len()),
            pending: b.pending(),
            focus: row(&b.focus),
            top: row(&b.top),
            checked,
            checked_hidden: self.selection.len().saturating_sub(checked),
        }
    }

    /// How many of the rows are checked. Counted once for each change.
    fn checked_in_browse(&self, rows: &Rows) -> usize {
        let now = (self.browse.version, self.selection.changes());
        if let Some((_, count)) = self.browse.counted.get().filter(|(at, _)| *at == now) {
            return count;
        }
        let items = self.selection.items();
        let count = items.iter().filter(|&&i| rows.has(i)).count();
        self.browse.counted.set(Some((now, count)));
        count
    }

    pub fn browse_row(&self, row: usize) -> Option<Row> {
        let rows = self.browse_rows()?;
        let (deck, item) = (rows.deck()?, *rows.items.get(row)?);
        let name = deck.name(item);
        let folder = match deck.path(item) {
            Some(path) => {
                let folder = path.parent()?;
                let inside = folder.strip_prefix(&self.browse.place.root);
                inside.unwrap_or(folder).display().to_string()
            }
            None => name.rsplit_once('/').map_or("", |(f, _)| f).to_string(),
        };
        let now = self.same_item_now(deck, item);
        Some(Row {
            name: file_name(name).to_string(),
            folder,
            checked: now.is_some_and(|i| self.selection.contains(i)),
            here: now.is_some() && now == self.displayed_item,
        })
    }

    /// The place in the deck there is now of an item in the rows' deck, if it hasn't moved. That's cheap to say.
    fn same_item_now(&self, deck: &Arc<dyn ItemSource>, item: usize) -> Option<usize> {
        let same = Arc::ptr_eq(deck, &self.source)
            || item < self.source.len() && item_id(deck.as_ref(), item) == self.item_id(item);
        same.then_some(item)
    }

    /// The file a row was drawn for.
    fn browse_spot(&self, at: At) -> Option<Spot> {
        let rows = self
            .browse_rows()
            .filter(|_| at.version == self.browse.version)?;
        let item = *rows.items.get(at.row)?;
        let id = item_id(rows.deck()?.as_ref(), item);
        Some(Spot { item, id })
    }

    /// The arrow keys go on from this row. What's on screen stays.
    pub fn browse_focus(&mut self, at: At) -> bool {
        let spot = self.browse_spot(at);
        let there = spot.is_some();
        if there && spot != self.browse.focus {
            self.browse.focus = spot;
            self.emit_panels_changed();
        }
        there
    }

    /// The focus goes so many rows on, or back, and stops at the ends.
    pub fn browse_move_focus(&mut self, by: isize) {
        let view = self.browse_view();
        let Some(last) = view.rows.checked_sub(1) else {
            return;
        };
        let row = view.focus.map_or(0, |f| f.saturating_add_signed(by));
        let version = view.version;
        self.browse_focus(At {
            version,
            row: row.min(last),
        });
    }

    /// This row is at the top of the view now.
    pub fn browse_scrolled(&mut self, at: At) {
        if let Some(spot) = self.browse_spot(at) {
            self.browse.top = Some(spot);
        }
    }

    /// Return, or a double-click: show this file in the viewer. `false` when it's gone, or when the row was drawn before
    /// the rows changed.
    pub fn browse_open(&mut self, at: At) -> bool {
        let Some(spot) = self.browse_spot(at) else {
            return false;
        };
        // One that was deleted a moment ago leaves the deck first, and then the others have moved up.
        self.flush_pending_delete();
        let Some(item) = self.browse_item(&spot) else {
            return false;
        };
        self.browse_focus(at);
        self.thumb_jump(item);
        true
    }

    /// Return: show the file the focus is at. `false` when there's none, and in the moment after a letter was typed,
    /// while the rows are still those from before it.
    pub fn browse_open_focus(&mut self) -> bool {
        let view = self.browse_view();
        let focus = view.focus.filter(|_| self.browse.rows_match());
        let at = focus.map(|row| At {
            version: view.version,
            row,
        });
        at.is_some_and(|at| self.browse_open(at))
    }

    /// Where a file is in the deck there is now.
    fn browse_item(&self, spot: &Spot) -> Option<usize> {
        if self.browse_rows()?.from(&self.source) {
            return Some(spot.item);
        }
        find(self.source.as_ref(), spot)
    }

    /// Check a row, or take the check away. `through`: with Shift, all rows from the last one that was clicked to this one,
    /// as they're shown. Files the filter hides aren't among them.
    pub fn browse_check(&mut self, at: At, through: bool) -> bool {
        let Some(spot) = self.browse_spot(at) else {
            return false;
        };
        let Some(item) = self.browse_item(&spot) else {
            return false;
        };
        let from = self.browse.check_from.as_ref().filter(|_| through);
        let from =
            from.and_then(|f| Some((self.browse_rows()?.row_of(f.item)?, self.browse_item(f)?)));
        let (rows, on) = match from {
            Some((row, item)) => (between(row, at.row), self.selection.contains(item)),
            None => (at.row..at.row + 1, !self.selection.contains(item)),
        };
        self.browse.check_from = Some(spot);
        self.check_rows(rows, on);
        true
    }

    /// Check all rows there are at this moment. A file that turns up later doesn't join them.
    pub fn browse_check_all(&mut self, version: u64) -> bool {
        let these = version == self.browse.version && self.browse.rows_match();
        let Some(rows) = self.browse_rows().filter(|_| these) else {
            return false;
        };
        let all = 0..rows.items.len();
        self.check_rows(all, true);
        true
    }

    fn check_rows(&mut self, which: std::ops::Range<usize>, on: bool) {
        let Some(rows) = self.browse_rows() else {
            return;
        };
        let items = self.items_now(rows, &rows.items[which]);
        let id = self.ids_to_select();
        let items: Vec<_> = items.into_iter().map(|i| (i, id(i))).collect();
        self.selection.set(items.into_iter(), on);
        self.selection_changed();
    }

    /// Where these items of the rows' deck are in the deck there is now. Those that are gone aren't among them.
    fn items_now(&self, rows: &Rows, items: &[usize]) -> Vec<usize> {
        if rows.from(&self.source) {
            return items.to_vec();
        }
        let Some(deck) = rows.deck() else {
            return Vec::new();
        };
        let ids = items.iter().map(|&i| item_id(deck.as_ref(), i));
        let ids: HashSet<String> = ids.filter(|id| !id.is_empty()).collect();
        let all = 0..self.source.len();
        all.filter(|&i| ids.contains(&self.item_id(i))).collect()
    }
}

#[cfg(test)]
#[path = "browse_tests.rs"]
mod tests;
