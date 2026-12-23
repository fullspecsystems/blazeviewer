//! Selecting photos (task #259): the `AppCore` half of [`crate::selection`].
//!
//! The checkmark on the photo is only a sign. `V` and the circles on the thumbnails do the
//! selecting. Commands for the photo on screen (`Del`, the Quick Sort keys, …) stay about that
//! one, however many are selected: nobody may trash photos they can't see. Acting on all of them is a
//! command of its own ([`super::batch`]).

use super::compare::item_id;
use super::*;
use blaze_core::Direction;

impl AppCore {
    /// `V`: the photo on screen.
    pub fn toggle_selected(&mut self) {
        if self.next_not_shown_yet() {
            return; // what's on screen has already left the deck
        }
        if let Some(item) = self.displayed_item {
            self.click_selected(item, false);
        }
    }

    /// A click on a thumbnail's circle. `through` = with Shift: everything from the last click to
    /// this one.
    pub fn click_selected(&mut self, item: usize, through: bool) {
        let len = self.source.len();
        if item >= len {
            return;
        }
        // Between two rows of the Selected view there may be hundreds nobody sees.
        let through = through && !self.selection.only;
        let none = self.selection.is_empty();
        let (range, on) = self.selection.click(item, through);
        let source = self.source.clone();
        let items = range.filter(|&i| i < len);
        self.selection
            .set(items.map(|i| (i, item_id(source.as_ref(), i))), on);
        self.selection_changed();
        if none && !self.thumbs_visible() {
            // Nothing on screen says how to go on from here.
            let key = self.shortcut_for(Action::ShowSelected);
            if !key.is_empty() {
                self.show_toast(&format!("1 selected. {key} shows what's selected."));
            }
        }
    }

    pub fn deselect_all(&mut self) {
        self.selection.clear();
        self.selection_changed();
    }

    pub fn is_selected(&self, item: usize) -> bool {
        self.selection.contains(item)
    }

    pub fn selection_state(&self) -> contract::SelectionState {
        contract::SelectionState {
            count: self.selection.len(),
            here: self.selected_here(),
            only: self.selection.only && self.thumbs_visible(),
            files: self.can_act_on_selected(),
        }
    }

    /// Whether the photo on screen has the checkmark.
    pub fn selected_here(&self) -> bool {
        !self.next_not_shown_yet() && self.displayed_item.is_some_and(|i| self.is_selected(i))
    }

    /// The Thumbnails panel's All | Selected.
    pub fn show_only_selected(&mut self, only: bool) {
        if self.selection.only != only {
            self.selection.only = only;
            self.selection_changed();
            self.scroll_strip_here();
        }
    }

    /// `Shift+V`: to what's selected, and back to all photos.
    pub fn show_selected_cmd(&mut self) {
        let open = self.thumbs_visible();
        if !open {
            self.toggle_thumbnails();
            if !self.thumbs_visible() {
                return; // this shell has no such panel
            }
        }
        self.show_only_selected(!open || !self.selection.only);
    }

    /// What the Thumbnails panel shows, in cells. In the Selected view that's not every item.
    pub fn strip_len(&self) -> usize {
        if self.selection.only {
            self.selection.len()
        } else {
            self.source.len()
        }
    }

    pub fn strip_item(&self, cell: usize) -> Option<usize> {
        self.thumbs
            .item_at(cell)
            .filter(|&item| item < self.source.len())
    }

    /// The cell of the photo on screen. `None` when the panel doesn't show it.
    pub fn strip_current(&self) -> Option<usize> {
        let item = self.playlist.current()?;
        let cell = self.thumbs.cell_of(item);
        (self.strip_item(cell) == Some(item)).then_some(cell)
    }

    /// Where the panel should scroll, if it should: a cell, and the number of the command.
    pub fn strip_scroll(&self) -> Option<(usize, u64)> {
        let to = self.thumbs.pending_scroll?;
        let last = self.strip_len().checked_sub(1)?;
        Some((self.thumbs.cell_of(to.item).min(last), to.gen))
    }

    /// The host reports the cells in view, and those around them.
    pub fn strip_in_view(&mut self, visible: (usize, usize), overscan: (usize, usize)) {
        self.thumbs.viewport = Some((visible, overscan));
        if let Some(cur) = self.playlist.current() {
            let demand = self.thumbs.demand(cur);
            self.thumbs.cache.rebalance(&demand);
        }
        self.request_prefetch();
    }

    fn scroll_strip_here(&mut self) {
        if !self.thumbs_visible() {
            return;
        }
        let here = self.playlist.current();
        if let Some(cmd) = here.and_then(|i| self.thumbs.follow.panel_opened(i)) {
            self.thumbs.pending_scroll = Some(cmd);
        }
    }

    /// Something was selected or taken out, or the view of it changed.
    pub(super) fn selection_changed(&mut self) {
        let only = self.selection.only;
        self.thumbs.show_only(only.then(|| self.selection.items()));
        if only {
            self.request_prefetch(); // what comes next is another photo now
        }
        self.emit_panels_changed();
        self.effects.push(contract::CoreEffect::RequestRender);
    }

    /// Another deck is in place.
    pub(super) fn selection_arrives(&mut self) {
        let source = self.source.clone();
        let ids = || (0..source.len()).map(|i| item_id(source.as_ref(), i));
        self.selection.arrive(&self.root, ids);
        // While it's still being read, the rest comes later. An album of a photo library is never
        // all there is.
        if !self.scanning && !self.source.remote() {
            self.selection_settles();
        }
        let only = self.selection.only;
        self.thumbs.show_only(only.then(|| self.selection.items()));
    }

    /// The deck has grown at its end, from `first` on.
    pub(super) fn selection_grows(&mut self, first: usize) {
        let source = self.source.clone();
        let ids = || (first..source.len()).map(|i| item_id(source.as_ref(), i));
        let before = self.selection.len();
        self.selection.grow(first, ids);
        if self.selection.len() != before {
            self.selection_changed();
        }
    }

    /// These photos leave the deck by a command.
    pub(super) fn selection_leaves(&mut self, gone: &std::collections::HashSet<usize>) {
        let ids: Vec<_> = gone
            .iter()
            .filter(|&&i| self.selection.contains(i))
            .map(|&i| item_id(self.source.as_ref(), i))
            .collect();
        self.selection.leave(ids.into_iter());
    }

    /// The folder is read to its end.
    pub(super) fn selection_settles(&mut self) {
        let source = self.source.clone();
        self.selection.settle(|i| item_id(source.as_ref(), i));
    }

    /// Whether Next and Previous go through the selected photos only. While the panel shows that:
    /// otherwise photos would be skipped for no visible reason.
    fn among_selected(&self) -> bool {
        self.selection.only && !self.selection.is_empty() && self.thumbs_visible()
    }

    /// Take a step among the selected photos. Returns false when all photos count.
    pub(super) fn step_to_selected(&mut self, nav: Nav) -> bool {
        if !self.among_selected() {
            return false;
        }
        let Some(at) = self.playlist.current() else {
            return false;
        };
        let back = matches!(nav, Nav::Backward | Nav::RandomPrev);
        let to = match nav {
            Nav::Forward | Nav::Backward => self.selection.step(at, back),
            Nav::Random | Nav::RandomPrev => self.selection.random(at, back, self.content_gen),
        };
        let Some(to) = to else {
            return true; // it's the only one
        };
        match nav {
            Nav::Forward => self.playlist.step_to(to, Direction::Forward),
            Nav::Backward => self.playlist.step_to(to, Direction::Backward),
            Nav::Random | Nav::RandomPrev => self.playlist.step_to(to, Direction::Random),
        }
        true
    }

    /// The photos to have ready while going through the selected ones only.
    pub(super) fn selected_window(&self) -> Option<Vec<usize>> {
        let at = self.playlist.current().filter(|_| self.among_selected())?;
        let dir = self.playlist.last_direction();
        let step = |i: usize, back: bool| match dir {
            Direction::Forward => self.selection.step(i, back),
            Direction::Backward => self.selection.step(i, !back),
            Direction::Random => self.selection.random(i, back, self.content_gen),
        };
        Some(self.selection.window(at, self.ahead, self.behind, step))
    }
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
