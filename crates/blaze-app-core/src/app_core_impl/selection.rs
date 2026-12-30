//! Selecting photos (task #259): the `AppCore` half of [`crate::selection`].
//!
//! The checkmark on the photo is only a sign. `V` and the circles on the thumbnails do the
//! selecting. Commands for the photo on screen (`Del`, the Quick Sort keys, …) stay about that
//! one, however many are selected: nobody may trash photos they can't see. Acting on all of them is a
//! command of its own ([`super::batch`]).

use super::compare::item_id;
use super::*;
use crate::selection::Deck;
use blaze_core::Direction;

impl AppCore {
    /// `V`: the photo on screen.
    pub fn toggle_selected(&mut self) {
        // Not one that has left the deck, or another one than what's still on screen.
        if let Some(item) = self.displayed_item_for_file_action() {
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
        let id = self.ids_to_select();
        let items = range.filter(|&i| i < len);
        self.selection.set(items.map(|i| (i, id(i))), on);
        self.selection_changed();
        if none && !self.thumbs_visible() && !self.selection.pointed {
            // Nothing on screen says how to go on from here.
            let key = self.shortcut_for(Action::ShowSelected);
            if !key.is_empty() {
                let one = self.selection.len() == 1;
                self.show_toast(&format!(
                    "{} checked. {key} shows {}.",
                    self.selection_words(),
                    if one { "it" } else { "them" }
                ));
            }
        }
    }

    /// All there is in the open folder, archive or album. What's still being read joins them.
    pub fn select_all(&mut self) {
        // With a filter in Browse, that's all that match. Nobody has said anything about the others.
        if self.browse_filters() && !self.browse.strayed {
            if self.browse_check_all(self.browse.version) {
                self.say_all_selected();
            }
            return;
        }
        // In the Selected view they are already, and nobody would see the others.
        if !(self.selection.only && self.thumbs_visible()) {
            let id = self.ids_to_select();
            let all = (0..self.source.len()).map(|i| (i, id(i)));
            self.selection.set(all, true);
            self.selection.all = self.deck_grows().then(Default::default);
            self.selection_changed();
        }
        match self.selection.all {
            Some(_) => self.show_toast("Everything here will be checked"),
            None => self.say_all_selected(),
        }
    }

    /// The one moment to see how many that is, before anyone does something with them all.
    fn say_all_selected(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        let words = self.selection_words();
        let key = self.shortcut_for(Action::ShowSelected);
        self.show_toast(&match self.thumbs_visible() || key.is_empty() {
            true => format!("{words} checked"),
            false if self.selection.len() == 1 => format!("{words} checked. {key} shows it."),
            false => format!("{words} checked. {key} shows them."),
        });
    }

    /// More of this folder or album is on its way.
    fn deck_grows(&self) -> bool {
        let rest = self.library_view.as_ref().and_then(|v| v.rest.as_ref());
        self.scanning || rest.is_some_and(|r| r.items_due)
    }

    /// Someone has selected everything, and now it's all here.
    pub(super) fn all_is_here(&mut self) {
        if self.selection.all.is_some() && !self.deck_grows() {
            self.selection.all = None;
            self.say_all_selected();
        }
    }

    /// One click too many, and a long selection is gone. So it can be undone (the owner, 2026-12-24).
    ///
    /// Where the commands mean files in other folders, too, this one does as well.
    pub fn deselect_all(&mut self) {
        if !self.checked_elsewhere().is_empty() {
            return self.uncheck_all_files();
        }
        let (deck, place, ids) = self.selection.all_ids();
        let (place, ids) = ((deck, place.to_path_buf()), ids.clone());
        let words = match ids.len() == self.selection.len() {
            true => self.selection_words(),
            // Some are in other albums, and who knows what they are.
            false => blaze_hud::hud::format_thousands(ids.len() as u64),
        };
        self.selection.clear();
        self.selection_changed();
        if ids.is_empty() {
            return;
        }
        self.say_unchecked(place, ids, words);
    }

    pub(super) fn deselected_words(&self, words: &str, one: bool) -> String {
        let key = self.shortcut_for(Action::Undo);
        let them = if one { "it" } else { "them" };
        match key.is_empty() {
            true => format!("{words} unchecked"),
            false => format!("{words} unchecked. {key} brings {them} back."),
        }
    }

    /// The notice about it was clicked. Other commands may still be at work, and Undo itself would wait.
    pub(super) fn undo_deselect(&mut self) {
        let last = |a: &UndoAction| matches!(a, UndoAction::Deselected { .. });
        if let Some(UndoAction::Deselected { place, ids, words }) = self.undo_stack.take(last) {
            self.select_again(place, ids, &words);
        }
    }

    pub(super) fn select_again(
        &mut self,
        place: (crate::selection::Deck, PathBuf),
        ids: std::collections::HashSet<String>,
        words: &str,
    ) {
        let source = self.source.clone();
        let deck = || (0..source.len()).map(|i| item_id(source.as_ref(), i));
        self.selection.select_again(place, ids, deck);
        self.selection_changed();
        self.show_toast_icon(&format!("{words} checked again"), ToastIcon::Undo);
    }

    /// How many are selected, for the small count in the corner that leads to them (task #283). `None`
    /// = it isn't there: nothing is selected, the Thumbnails panel shows them already, or someone wants to
    /// see nothing but photos. It stays while photos race by, because it also says whether the one on
    /// screen is selected.
    pub fn selection_count_here(&self) -> Option<usize> {
        let open = self.selection.only && self.thumbs_visible();
        let away = open || self.slideshow.on || self.panels.hidden;
        // With the last photo taken out there, it stays as long as the pointer does: whoever slipped can
        // click again in the same spot.
        let count = self.checked_count();
        (!away && (count > 0 || self.selection.pointed)).then_some(count)
    }

    /// The pointer has come to the small count, or left it.
    pub fn point_at_count(&mut self, on: bool) {
        let on = on && self.selection_count_here().is_some();
        if std::mem::replace(&mut self.selection.pointed, on) != on && self.selection.is_empty() {
            self.emit_panels_changed();
        }
    }

    /// What to call the one on screen: "Photo", "Video", a "Page" of a PDF, or "Item".
    pub fn kind_here(&self) -> &'static str {
        match self.displayed_item {
            Some(i) if self.is_a_photo(i) => "Photo",
            Some(i) if self.item_is_video(i) => "Video",
            Some(i) if self.source.page(i).is_some() => "Page",
            _ => "Item",
        }
    }

    pub fn is_selected(&self, item: usize) -> bool {
        self.selection.contains(item)
    }

    pub fn selection_state(&self) -> contract::SelectionState {
        contract::SelectionState {
            count: self.checked_count(),
            here: self.selected_here(),
            only: self.selection.only && self.thumbs_visible()
                || self.browse_checked().here && self.browse_on_screen(),
            files: self.can_act_on_selected(),
        }
    }

    /// The checked files in folders that the viewer isn't in.
    pub(super) fn checked_elsewhere(&self) -> std::sync::Arc<[PathBuf]> {
        let changes = self.selection.changes();
        let mut known = self.selection.others.borrow_mut();
        match known.as_ref().filter(|(at, _)| *at == changes) {
            Some((_, others)) => others.clone(),
            None => {
                let id = |i| item_id(self.source.as_ref(), i);
                let others = self.selection.not_in_the_deck(id);
                let others: std::sync::Arc<[PathBuf]> = others
                    .into_iter()
                    .filter(|p| blaze_source::photo_library_of(p).is_none())
                    .collect();
                *known = Some((changes, others.clone()));
                others
            }
        }
    }

    /// How many files Rename, Move and Delete beside the photo mean: every checked one, in other folders, too (the owner, 2026-12-30). The Thumbnails panel
    /// can only show those of its own folder.
    pub fn checked_count(&self) -> usize {
        self.selection.len() + self.checked_elsewhere().len()
    }

    /// "2 in other folders", or "" when they're all here. For a line below the number, also in a narrow panel.
    pub fn checked_elsewhere_words(&self) -> String {
        let others = self.checked_elsewhere();
        let number = blaze_hud::hud::format_thousands(others.len() as u64);
        match (others.len(), self.selection.len()) {
            (0, _) => String::new(),
            (1, 0) => "In another folder".into(),
            (_, 0) => "In other folders".into(),
            (1, _) => "1 in another folder".into(),
            _ => format!("{number} in other folders"),
        }
    }

    /// How many are selected, in words: "4 photos", "1 video", "8 pages" of a PDF, or "3 items" when
    /// there's anything else among them.
    pub fn selection_words(&self) -> String {
        let changes = self.selection.changes();
        let mut known = self.selection.words.borrow_mut();
        if let Some((_, words)) = known.as_ref().filter(|(at, _)| *at == changes) {
            return words.clone();
        }
        let items = self.selection.items();
        let others = self.checked_elsewhere();
        // Of a file in another folder there's only its name to go by.
        let film = |p: &PathBuf| {
            let ending = p.extension().and_then(|e| e.to_str());
            ending
                .and_then(crate::video::VideoContainer::from_extension)
                .is_some()
        };
        let noun = if items.iter().all(|&i| self.is_a_photo(i))
            && others.iter().all(|p| crate::batch::is_picture(p))
        {
            "photo"
        } else if items.iter().all(|&i| self.item_is_video(i)) && others.iter().all(film) {
            "video"
        } else if items.iter().all(|&i| self.source.page(i).is_some()) && others.is_empty() {
            "page"
        } else {
            "item"
        };
        let count = items.len() + others.len();
        let s = if count == 1 { "" } else { "s" };
        let words = format!(
            "{} {noun}{s}",
            blaze_hud::hud::format_thousands(count as u64)
        );
        *known = Some((changes, words.clone()));
        words
    }

    /// Not a video, a page, a 3D model, a drawing or a container of other things.
    fn is_a_photo(&self, item: usize) -> bool {
        let name = self.source.name(item);
        let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
        !self.item_is_video(item)
            && matches!(
                crate::video::item_kind(self.source.as_ref(), item),
                crate::video::LibraryItemKind::Image
            )
            && self.source.page(item).is_none()
            && !blaze_decode::pdf::is_pdf(name)
            && !blaze_decode::is_model_extension(ext)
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
        // As in `can_act_on_selected`, the last one tells. An empty folder is still a folder.
        let last = source.len().checked_sub(1);
        let on_disk = last.is_some_and(|i| source.path(i).is_some());
        let recursive = self.recursive;
        let deck = match self.scan_root {
            _ if source.remote() => Deck::Packed,
            Some(_) => Deck::Folder { recursive },
            None if on_disk => Deck::Files,
            None => Deck::Packed,
        };
        self.selection.arrive(deck, &self.root, ids);
        let idle = !source.remote() && last.is_some() && !on_disk;
        self.selection.note_idle(idle);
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
        self.selection_learns(first..self.source.len());
    }

    /// Only now it's known which photos these are.
    pub(super) fn selection_learns(&mut self, new: std::ops::Range<usize>) {
        if new.is_empty() {
            return;
        }
        let (source, first) = (self.source.clone(), new.start);
        let ids = || new.map(|i| item_id(source.as_ref(), i));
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

    /// What a selection knows the photos of the deck by. One that has left the library has nothing, for as
    /// long as its place is still there.
    pub(super) fn ids_to_select(&self) -> impl Fn(usize) -> String {
        let source = self.source.clone();
        let view = self.library_view.as_ref();
        let gone = view.map_or_else(Default::default, |v| v.gone.clone());
        move |i| match gone.contains(&i) {
            true => String::new(),
            false => item_id(source.as_ref(), i),
        }
    }

    /// Photos have left the open library, or are back. Those that left don't count.
    pub(super) fn selection_looks_again(&mut self) {
        let (id, len) = (self.ids_to_select(), self.source.len());
        self.selection.look_again(|| (0..len).map(id));
        self.selection_changed();
    }

    /// The folder is read to its end.
    pub(super) fn selection_settles(&mut self) {
        let source = self.source.clone();
        self.selection.settle(|i| item_id(source.as_ref(), i));
    }

    /// Whether Next and Previous go through the selected photos only. While the panel shows that:
    /// otherwise photos would be skipped for no visible reason.
    pub(super) fn among_selected(&self) -> bool {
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
