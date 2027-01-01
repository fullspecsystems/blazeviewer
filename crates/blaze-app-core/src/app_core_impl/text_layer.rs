//! The page of a text file as a layer over everything the renderer shows (task #173): Windows and Linux draw it themselves. The Mac has a
//! view for it.
//!
//! The layer belongs to one item. When another one is presented, the old page mustn't cover it, or somebody files a photo that they've never
//! seen. So the core takes it away before it draws, and a text counts as seen only when its own page was on the screen.

use super::*;
use crate::pdf_text::OVERLAY_WAIT;

/// Which file a page is of: an item, and the source that it's in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextOf {
    item: usize,
    source: u64,
}

#[derive(Default)]
pub(super) struct TextLayer {
    /// This host draws the pages of texts.
    lays: bool,
    /// Whose page is there.
    of: Option<TextOf>,
    /// There's something to read on it, or the reason why not.
    legible: bool,
    /// And that was on the screen.
    seen: bool,
    /// Since when a new text waits for its page.
    waits: Option<Instant>,
}

impl AppCore {
    /// A host that draws the pages of texts says so once, at the start.
    pub fn lays_text_pages(&mut self) {
        self.text_view.layer.lays = true;
    }

    /// The file whose text [`Self::text_frame`] has. `None` between two texts: the one on the screen is another already, and opens with the
    /// next turn of the host's loop. Until then there's nothing to draw.
    pub fn text_page_of(&self) -> Option<TextOf> {
        let open = self.open_text()?;
        let of = TextOf {
            item: open.item,
            source: open.of,
        };
        (self.text_on_the_screen() == Some(of)).then_some(of)
    }

    /// The page that the host has drawn of this file. `legible`: there's something to read on it, or the reason why not. Returns whether it's
    /// there now. It's refused when another file is on the screen, as it would count as that one's.
    pub fn lay_text_page(
        &mut self,
        page: &blaze_render::wgpu::Texture,
        of: TextOf,
        legible: bool,
    ) -> bool {
        let fits = self.text_page_is_laid(of, legible);
        if let Some(renderer) = self.renderer.as_mut().filter(|_| fits) {
            renderer.set_page_layer(Some(page));
        }
        fits
    }

    /// There's no text on the screen, or nothing to draw it with.
    pub fn take_text_page_away(&mut self) {
        let layer = &mut self.text_view.layer;
        (layer.of, layer.legible, layer.seen) = (None, false, false);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_page_layer(None);
        }
    }

    /// The page that lies there is the one of the text on the screen.
    pub fn text_page_lies(&self) -> bool {
        let of = self.text_view.layer.of;
        of.is_some() && of == self.text_on_the_screen()
    }

    fn text_page_is_laid(&mut self, of: TextOf, legible: bool) -> bool {
        if self.text_on_the_screen() != Some(of) {
            return false;
        }
        let layer = &mut self.text_view.layer;
        if layer.of != Some(of) {
            (layer.of, layer.seen) = (Some(of), false);
        }
        (layer.legible, layer.waits) = (legible, None);
        true
    }

    fn text_on_the_screen(&self) -> Option<TextOf> {
        let item = self.displayed_item.filter(|_| self.text_presented())?;
        let source = self.content_gen;
        Some(TextOf { item, source })
    }

    /// Asked before every draw. Another item's page goes at once. A text whose own page isn't there yet waits for it, so that nothing
    /// flashes up in between: the host lays it in the same turn of its loop. `true`: don't draw now, and try again.
    pub(super) fn text_page_holds_present(&mut self, now: Instant) -> bool {
        if !self.text_view.layer.lays {
            return false;
        }
        let here = self.text_on_the_screen();
        let layer = &mut self.text_view.layer;
        if here.is_none() {
            layer.waits = None;
        }
        if layer.of == here {
            return false;
        }
        if here.is_some() {
            let since = *layer.waits.get_or_insert(now);
            if now.saturating_duration_since(since) < OVERLAY_WAIT {
                return true;
            }
        }
        if layer.of.is_some() {
            self.take_text_page_away();
        }
        false
    }

    /// What was drawn is on the screen.
    pub(super) fn text_page_was_presented(&mut self) {
        let layer = &mut self.text_view.layer;
        layer.seen |= layer.of.is_some() && layer.legible;
    }

    /// The item on the screen is a text that nobody can have read yet.
    pub(super) fn text_is_unseen(&self) -> bool {
        if self.art_is_on_its_way() || self.drawing_is_on_its_way() {
            return true;
        }
        if self.text_on_the_screen().is_none() {
            return false;
        }
        match self.text_view.layer.lays {
            true => !(self.text_page_lies() && self.text_view.layer.seen),
            // A host with a view of its own shows it as soon as there's something to read, or the reason why not. Until the next tick, the
            // text before this one is still the open one.
            false => {
                let here = |open: &&text_file::Open| {
                    Some(open.item) == self.displayed_item && open.of == self.content_gen
                };
                let legible = |open: &text_file::Open| {
                    open.view.window().is_some() || open.view.trouble().is_some()
                };
                // Held back for its page or its picture, it isn't on the screen either.
                !self.open_text().filter(here).is_some_and(legible)
                    || self.text_waits_for_its_form()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::DeriveOk;
    use super::super::text_file::tests::{files, Bench};
    use super::*;

    /// The host lays the page of the text that's open.
    fn lay(b: &mut Bench, legible: bool) {
        let of = b.core.text_page_of().expect("it's the one on the screen");
        assert!(b.core.text_page_is_laid(of, legible));
    }

    /// Two texts and a photo, with the first text on the screen and read.
    fn read() -> Bench {
        let mut b = files(&[("a.txt", "one"), ("b.txt", "two"), ("c.jpg", "")]);
        b.core.renderer = Some(Box::new(DeriveOk));
        b.core.lays_text_pages();
        b.core.draw();
        assert!(
            b.core.redraw_pending && b.core.text_is_unseen(),
            "its page comes first"
        );
        lay(&mut b, true);
        assert!(b.core.text_is_unseen(), "laid, but not drawn");
        b.core.draw();
        assert!(!b.core.redraw_pending && !b.core.text_is_unseen());
        b
    }

    /// From a text to a photo that's in memory, and Quick Sort at once: the photo was filed with the text still lying over it.
    #[test]
    fn a_photo_is_never_drawn_under_the_page_before_it() {
        let mut b = read();
        b.core.mark_resolved(2);
        b.core.draw();
        assert_eq!(b.core.text_view.layer.of, None, "the page is gone");
        assert!(!b.core.redraw_pending, "and the photo didn't wait");
        assert_eq!(b.core.displayed_item_for_file_action(), Some(2));
    }

    /// The page before stays until the new one is there, and until then nothing happens to the new file.
    #[test]
    fn nothing_is_done_with_a_text_that_nobody_has_seen() {
        let mut b = read();
        assert_eq!(b.core.displayed_item_for_file_action(), Some(0));
        b.core.mark_resolved(1);
        b.core.draw();
        assert!(b.core.redraw_pending, "nothing flashes up in between");
        assert_eq!(b.core.displayed_item_for_file_action(), None);
        // An empty page, while the file is read.
        b.settle();
        lay(&mut b, false);
        b.core.draw();
        assert!(!b.core.redraw_pending);
        assert_eq!(b.core.displayed_item_for_file_action(), None);
        lay(&mut b, true);
        assert_eq!(b.core.displayed_item_for_file_action(), None);
        b.core.draw();
        assert_eq!(b.core.displayed_item_for_file_action(), Some(1));
    }

    /// From one text to the next, a resize came before the turn of the loop that opens the new one. The host drew what was open, and the old
    /// page counted as the new file's, so that Quick Sort filed a text that nobody had seen (Codex, 2027-01-01).
    #[test]
    fn a_page_never_counts_as_another_files() {
        let mut b = read();
        let first = b.core.text_page_of().unwrap();
        b.core.mark_resolved(1);
        assert_eq!(b.core.text_page_of(), None, "the new one isn't open yet");
        assert!(!b.core.text_page_is_laid(first, true));
        b.core.draw();
        assert!(!b.core.text_page_lies() && b.core.text_is_unseen());
        assert_eq!(b.core.displayed_item_for_file_action(), None);
        // The same when the files behind the numbers are others.
        let mut b = read();
        b.core.content_gen += 1;
        assert_eq!(b.core.text_page_of(), None);
        assert!(!b.core.text_page_is_laid(first, true) && b.core.text_is_unseen());
    }

    /// A host that doesn't get to its page mustn't freeze the window, and the old page mustn't stay.
    #[test]
    fn nobody_waits_for_a_page_forever() {
        let mut b = read();
        b.core.mark_resolved(1);
        let now = Instant::now();
        assert!(b.core.text_page_holds_present(now));
        assert!(b.core.text_page_holds_present(now + OVERLAY_WAIT / 2));
        assert!(!b.core.text_page_holds_present(now + OVERLAY_WAIT));
        assert!(!b.core.text_page_lies() && b.core.text_view.layer.of.is_none());
        assert!(!b.core.text_page_holds_present(now + OVERLAY_WAIT * 2));
        assert_eq!(b.core.displayed_item_for_file_action(), None);
    }

    /// The same number in another folder is another file.
    #[test]
    fn a_page_belongs_to_its_folder() {
        let mut b = read();
        b.core.invalidate_content();
        b.core.mark_resolved(0);
        assert!(!b.core.text_page_lies() && b.core.text_is_unseen());
    }

    /// The Mac's view isn't a layer, and a photo has nothing to wait for.
    #[test]
    fn a_host_with_a_view_of_its_own_waits_for_nothing() {
        let mut b = files(&[("a.txt", "one")]);
        b.core.renderer = Some(Box::new(DeriveOk));
        b.core.draw();
        assert!(!b.core.redraw_pending && !b.core.text_is_unseen());
        assert_eq!(b.core.displayed_item_for_file_action(), Some(0));
    }

    /// There, too, a text can take a while on a slow drive, and nothing happens to it before.
    #[test]
    fn nothing_is_done_with_a_text_that_is_still_read() {
        let mut b = files(&[("a.txt", "one"), ("b.txt", "two")]);
        b.core.renderer = Some(Box::new(DeriveOk));
        b.core.mark_resolved(1);
        b.core.draw();
        assert!(!b.core.redraw_pending, "the window doesn't wait for it");
        assert_eq!(b.core.displayed_item_for_file_action(), None);
        b.settle();
        assert_eq!(b.core.displayed_item_for_file_action(), Some(1));
        // One that can't be read says so, and can be moved or deleted.
        std::fs::remove_file(b.core.source.path(0).unwrap()).unwrap();
        b.core.mark_resolved(0);
        b.settle();
        assert!(b.core.text_trouble().is_some());
        assert_eq!(b.core.displayed_item_for_file_action(), Some(0));
    }
}
