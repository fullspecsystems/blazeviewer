//! **Scene art** — the `AppCore` half (task #173, phase 7). The subsystem is
//! [`crate::scene_art`]. Paired per the two-halves rule.

use super::*;

/// How much of the window a Page key moves a long piece by: a little less than all of it, so
/// that the last rows read are still there.
const PAGE: f32 = 0.9;

impl AppCore {
    /// The room a long piece gets: the window's width, instead of all of it fitted in (see
    /// [`crate::scene_art::long_room`]). Only with Fit, unturned, and until somebody asks to see
    /// the whole. Its size came with the picture, so nothing is read for this.
    pub(super) fn long_art_room(&self, item: usize) -> Option<blaze_render::Room> {
        let fits = self.view.mode == ScaleMode::Fit
            && self.view.rotation == Rotation::default()
            && self.scene_art.whole != Some(item)
            && crate::scene_art::long_pieces_scroll();
        if !fits || !self.item_is_scene_art(item) {
            return None;
        }
        let fit = self.fit?;
        let screen = self.content_insets.content(fit.max_width, fit.max_height);
        let facts = self.meta_cache.get(&item)?.model.as_ref()?;
        let piece = facts.scene.as_ref()?;
        crate::scene_art::long_room(piece.size, piece.columns, screen)
    }

    /// Whether the piece on screen is a long one at the window's width, which scrolls.
    pub(crate) fn long_art_on_screen(&self) -> bool {
        self.displayed_item
            .is_some_and(|item| self.view.room.is_some() && self.long_art_room(item).is_some())
    }

    /// Puts a long piece at its top, where reading starts. For a piece that just came on
    /// screen or went back to the window's width.
    pub(super) fn start_long_art_at_its_top(&mut self, item: usize) {
        if self.long_art_room(item).is_none() || self.view.room.is_none() {
            return;
        }
        let Some(fit) = self.fit else {
            return;
        };
        let (width, height) = self.content_insets.content(fit.max_width, fit.max_height);
        // The shape is what counts, and the picture in the window has the piece's.
        let Some(size) = self.meta_cache.get(&item).map(|m| (m.w.max(1), m.h.max(1))) else {
            return;
        };
        let most = self.view.max_pan(size.0, size.1, width, height);
        self.view.pan = [0.0, most[1]];
    }

    /// Fit was asked for while Fit is on: a long piece goes from the window's width to the
    /// whole of it, and back with the next press.
    pub(super) fn switch_long_art(&mut self) {
        let Some(item) = self.displayed_item else {
            return;
        };
        if self.scene_art.whole == Some(item) {
            self.scene_art.whole = None;
        } else if self.long_art_room(item).is_some() {
            self.scene_art.whole = Some(item);
            let fit = self.keymap_shortcut(Action::ScaleFit);
            if !fit.is_empty() {
                self.show_toast(&format!("{fit} again fits the width"));
            }
        }
    }

    /// Gives the piece on screen the room its mode asks for again, after zoom and pan were put
    /// back: a long piece's is the window's width from its top.
    pub(super) fn frame_long_art(&mut self) {
        let Some(item) = self.displayed_item.filter(|&i| self.item_is_scene_art(i)) else {
            return;
        };
        self.view.room = self.room_for(item);
        self.start_long_art_at_its_top(item);
    }

    /// A Page key with a long piece on screen moves it by a window, and is used up even at
    /// its end: a folder isn't left by reading on. `false` when there's no such piece.
    pub(super) fn page_long_art(&mut self, pages: f32) -> bool {
        if !self.long_art_on_screen() {
            return false;
        }
        let Some((_, _, _, height)) = self.screen_and_image() else {
            return false;
        };
        // Down the piece is up the screen.
        self.pan_by_pixels(0.0, -pages * PAGE * height as f32);
        true
    }

    /// Whether `item` is a piece of scene art: a picture with one of its endings. A `.bin` is a
    /// picture only after a look has said it's one, and an `.nfo` only with codes in it.
    pub(crate) fn item_is_scene_art(&self, item: usize) -> bool {
        item < self.source.len()
            && crate::scene_art::is_art_name(self.source.name(item))
            && matches!(
                crate::video::item_kind(self.source.as_ref(), item),
                crate::video::LibraryItemKind::Image
            )
    }
}

#[cfg(test)]
mod tests {
    use crate::app_core_impl::test_support::test_core;
    use crate::engine::meta_for;

    use super::*;

    /// Names only: what's asked here goes by them.
    struct Named(&'static [&'static str]);

    impl ItemSource for Named {
        fn len(&self) -> usize {
            self.0.len()
        }
        fn name(&self, i: usize) -> &str {
            self.0[i]
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }

    #[test]
    fn a_picture_with_a_scene_ending_is_scene_art() {
        let mut core = test_core();
        core.source = Arc::new(Named(&["a.ans", "b.XB", "c.jpg", "d.nfo", "e.svg"]));
        let art: Vec<bool> = (0..5).map(|i| core.item_is_scene_art(i)).collect();
        // An `.nfo` is text, so it's no picture at all.
        assert_eq!(art, [true, true, false, false, false]);
        assert!(!core.item_is_scene_art(99));
    }

    /// Like a vector picture, a piece has no original to keep: it's drawn again at the size on
    /// screen.
    #[test]
    fn scene_art_keeps_no_original() {
        let mut core = test_core();
        core.source = Arc::new(Named(&["a.ans", "c.jpg"]));
        assert!(!core.full_res_eligible(0));
        assert!(core.full_res_eligible(1));
    }

    const WINDOW: (u32, u32) = (2560, 1440);

    /// A piece of `rows` rows of 80 columns, with 8-pixel cells and square pixels: 640 pixels
    /// wide and 16 for each row.
    fn piece(rows: u32) -> Vec<u8> {
        use blaze_decode::blaze_ansi::sauce;
        let mut file = format!("\x1b[{rows};80Hx").into_bytes();
        file.push(0x1A);
        file.extend(sauce::record(
            sauce::CHARACTER,
            1,
            [80, rows as u16],
            0b10010,
            "",
        ));
        file
    }

    /// A core with a window of 2,560 by 1,440 and three pieces decoded as they would be for
    /// it: one of 200 rows, a screen of 25, and a photo's stand-in. The first is on screen.
    fn core_with_pieces() -> AppCore {
        let mut core = test_core();
        core.source = Arc::new(Named(&["long.ans", "screen.ans", "other.ans"]));
        core.fit = Some(blaze_decode::FitBox {
            max_width: WINDOW.0,
            max_height: WINDOW.1,
        });
        for (item, rows) in [(0, 200), (1, 25), (2, 400)] {
            let img = blaze_decode::decode_named_bytes("a.ans", &piece(rows), core.fit, false);
            let meta = meta_for(core.source.as_ref(), item, Path::new(""), &img.unwrap());
            core.meta_cache.insert(item, meta);
        }
        show(&mut core, 0);
        core
    }

    /// Puts an item on screen the way a present does.
    fn show(core: &mut AppCore, item: usize) {
        core.view_for(item);
        core.displayed_item = Some(item);
        let meta = &core.meta_cache[&item];
        core.nav_tip.image = Some((meta.w, meta.h));
    }

    /// Where the picture is in the window: left, top, width and height, in whole pixels.
    fn placed(core: &AppCore) -> [i32; 4] {
        let (w, h) = core.nav_tip.image.unwrap();
        let p = core.view.placement(w, h, WINDOW.0, WINDOW.1);
        [p.x, p.y, p.w, p.h].map(|v| v.round() as i32)
    }

    /// 200 rows at the window's width are 12,800 pixels, nine windows: it starts at its top,
    /// as wide as the window.
    #[test]
    fn a_long_piece_starts_at_its_top_as_wide_as_the_window() {
        let core = core_with_pieces();
        assert!(core.long_art_on_screen());
        assert_eq!(placed(&core), [0, 0, 2560, 12800]);
    }

    /// A screen of 25 rows is fitted whole, in the middle, like any picture.
    #[test]
    fn a_piece_that_isnt_long_is_fitted_whole() {
        let mut core = core_with_pieces();
        show(&mut core, 1);
        assert!(!core.long_art_on_screen());
        assert_eq!(core.view.room, None);
        assert_eq!(placed(&core), [128, 0, 2304, 1440]);
    }

    /// Page Down moves it up by nine tenths of the window, to its end and no further, and Page
    /// Up back. At either end the key is still used up: reading on doesn't leave the folder.
    #[test]
    fn the_page_keys_move_through_a_long_piece() {
        let mut core = core_with_pieces();
        core.dispatch_action(Action::NextFolder);
        assert_eq!(placed(&core)[1], -1296);
        core.dispatch_action(Action::NextFolder);
        assert_eq!(placed(&core)[1], -2592);
        core.dispatch_action(Action::PrevFolder);
        assert_eq!(placed(&core)[1], -1296);
        for _ in 0..20 {
            core.dispatch_action(Action::NextFolder);
        }
        // Its last row is at the window's bottom.
        assert_eq!(placed(&core)[1], 1440 - 12800);
        assert!(core.page_long_art(1.0), "used up at the end too");
        assert_eq!(placed(&core)[1], 1440 - 12800);
        for _ in 0..20 {
            core.dispatch_action(Action::PrevFolder);
        }
        assert_eq!(placed(&core)[1], 0);
        // With a piece that's shown whole, the keys are the folders' again.
        show(&mut core, 1);
        assert!(!core.page_long_art(1.0));
    }

    /// Fit shows the whole piece and says how to get back, and Fit again is the window's
    /// width from the top.
    #[test]
    fn fit_shows_the_whole_piece_and_fit_again_its_width() {
        let mut core = core_with_pieces();
        core.dispatch_action(Action::NextFolder);
        core.dispatch_action(Action::ScaleFit);
        assert!(!core.long_art_on_screen());
        assert_eq!(core.scene_art.whole, Some(0));
        // 640 by 3,200 in 1,440 of height: 288 wide, in the middle.
        assert_eq!(placed(&core), [1136, 0, 288, 1440]);
        core.dispatch_action(Action::ScaleFit);
        assert!(core.long_art_on_screen());
        assert_eq!(placed(&core), [0, 0, 2560, 12800]);
    }

    /// Seeing the whole was asked for one piece: the next long one is at the window's width.
    #[test]
    fn the_next_piece_is_at_its_width_again() {
        let mut core = core_with_pieces();
        core.dispatch_action(Action::ScaleFit);
        show(&mut core, 2);
        assert_eq!(core.scene_art.whole, None);
        assert!(core.long_art_on_screen());
        assert_eq!(placed(&core), [0, 0, 2560, 25600]);
        // And back on the first one, too.
        show(&mut core, 0);
        assert_eq!(placed(&core), [0, 0, 2560, 12800]);
    }

    /// The wheel moves a long piece even for somebody whose wheel zooms photos, and Ctrl
    /// still zooms.
    #[test]
    fn the_wheel_scrolls_a_long_piece() {
        let mut core = core_with_pieces();
        core.settings.scroll_action = settings::ScrollAction::Zoom;
        core.scroll(contract::ScrollDelta::Pixels { x: 0.0, y: -100.0 });
        assert_eq!(core.view.zoom, 1.0);
        assert!(placed(&core)[1] < 0, "moved up: {:?}", placed(&core));
        // A piece shown whole is zoomed by it, as a photo is.
        show(&mut core, 1);
        core.scroll(contract::ScrollDelta::Pixels { x: 0.0, y: -100.0 });
        assert_ne!(core.view.zoom, 1.0);
    }

    /// Turned, or with another mode than Fit, a piece is framed like any picture.
    #[test]
    fn only_an_unturned_piece_with_fit_gets_the_width() {
        let mut core = core_with_pieces();
        core.rotations.insert(0, Rotation::default().cw());
        show(&mut core, 0);
        assert_eq!(core.view.room, None);
        core.rotations.clear();
        show(&mut core, 0);
        assert!(core.view.room.is_some());
        core.set_scale_mode(ScaleMode::Original);
        assert_eq!(core.view.room, None);
        assert!(!core.long_art_on_screen());
        core.set_scale_mode(ScaleMode::Fit);
        assert!(core.long_art_on_screen());
        assert_eq!(placed(&core), [0, 0, 2560, 12800]);
    }

    /// `BLAZE_LONG_ART=0`: every piece is fitted whole, as before, and the keys are the
    /// folders'.
    #[test]
    fn switched_off_a_long_piece_is_fitted_whole() {
        let _off = crate::scene_art::long_pieces_off();
        let mut core = core_with_pieces();
        assert!(!core.long_art_on_screen());
        assert_eq!(placed(&core), [1136, 0, 288, 1440]);
        assert!(!core.page_long_art(1.0));
    }

    /// A photo is never touched by any of this.
    #[test]
    fn a_photo_is_framed_as_always() {
        let mut core = core_with_pieces();
        core.source = Arc::new(Named(&["tall.jpg", "screen.ans", "other.ans"]));
        show(&mut core, 0);
        assert_eq!(core.view.room, None);
        assert!(!core.page_long_art(1.0));
    }
}
