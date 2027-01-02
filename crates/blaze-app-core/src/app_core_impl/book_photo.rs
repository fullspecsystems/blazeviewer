//! Pages of a book that are only a picture, as photos ([`crate::book::photo`]). The book stays open meanwhile, so the next part is as near as from any other page.

use std::path::PathBuf;

use super::*;
use crate::book::photo::{self, Photo};
use crate::text_file::markdown::Ways;

/// What stands for the arrows and the line below such a page, in points.
pub const BAR: f32 = 100.0;

/// Takes the picture away when the book does, whoever closes it.
pub(super) struct Shown(PathBuf);

impl Drop for Shown {
    fn drop(&mut self) {
        photo::set(&self.0, None);
    }
}

impl AppCore {
    /// The book on the screen shows a page that's only a picture, as a photo.
    pub fn book_shows_a_photo(&self) -> bool {
        self.reading().is_some_and(|r| r.shown.is_some())
    }

    /// The arrows and the line for the window's lower edge, where the page itself has no room for them.
    pub fn book_photo_ways(&self) -> Option<Ways> {
        let reading = self.reading().filter(|r| r.shown.is_some())?;
        (self.displayed_item == self.open_text().map(|o| o.item)).then(|| reading.ways())?
    }

    /// The page that has come is this picture, or it's an ordinary one again.
    pub(super) fn book_page_is(&mut self, photo: Option<Photo>) {
        let Some(item) = self.open_text().map(|o| o.item) else {
            return;
        };
        let was = self.book_shows_a_photo();
        let path = self.source.path(item).map(Path::to_path_buf);
        let shown = photo.zip(path).map(|(photo, path)| {
            photo::set(&path, Some(photo));
            Shown(path)
        });
        let now = shown.is_some();
        if let Some(reading) = self.reading_mut() {
            // The old one would take the new picture with it.
            if let Some(old) = std::mem::replace(&mut reading.shown, shown).filter(|_| now) {
                std::mem::forget(old);
            }
        }
        if !was && !now {
            return;
        }
        // The item is something else from now on. What's on the screen stays until that's there.
        self.text_view.turns = Some(item);
        self.read_again(item, None);
        let of = self.content_gen;
        if let Some(open) = &mut self.text_view.open {
            open.of = of;
        }
        self.text_view.places_of = of;
        self.follow_book_bar();
    }

    /// Whether the book that's open has to stay, although no text is on the screen right now: its page is a photo, or is just becoming one or the other.
    pub(super) fn book_stays_open(&mut self) -> bool {
        let Some(open) = self.open_text() else {
            return false;
        };
        let here = self.displayed_item == Some(open.item) && open.of == self.content_gen;
        if !here || open.reading.is_none() {
            self.text_view.turns = None;
            return false;
        }
        if self.text_presented() {
            self.text_view.turns = None;
        }
        self.book_shows_a_photo() || self.text_view.turns.is_some()
    }

    /// The picture leaves room for the bar.
    pub(super) fn follow_book_bar(&mut self) {
        let bar = match self.book_shows_a_photo() {
            true => (BAR * self.viewport.scale_factor).round() as u32,
            false => 0,
        };
        if bar != self.text_view.book_bar {
            let mut insets = self.content_insets;
            insets.bottom = insets.bottom.saturating_sub(self.text_view.book_bar) + bar;
            self.text_view.book_bar = bar;
            self.place_content(insets);
            self.push_view();
            self.draw();
        }
    }

    /// Page Up and Page Down go through the parts also where one is a photo. A photo that's zoomed in moves by a window first, as a PDF's page does.
    pub(super) fn book_photo_key(&mut self, key: BlazeKey, mods: contract::Modifiers) -> bool {
        let usual = match key {
            BlazeKey::PageUp => Action::PrevFolder,
            BlazeKey::PageDown => Action::NextFolder,
            _ => return false,
        };
        let means = self.keymap.action_for(&mods.chord_with(key));
        if means != Some(usual) || !self.book_shows_a_photo() {
            return false;
        }
        let on = key == BlazeKey::PageDown;
        let waits = self.text_view.turns.is_some() && !self.photo_is_presented();
        if !waits && !self.pans_a_window(on) {
            self.book_turn(on);
        }
        true
    }

    fn photo_is_presented(&self) -> bool {
        self.presented_epoch
            .is_some_and(|at| at >= self.content_epoch)
    }
}
