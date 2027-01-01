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
        // While it's played, its screen is the picture, which is fitted whole.
        let played = self.scene_art.play.as_ref().is_some_and(|p| p.showing);
        let fits = self.view.mode == ScaleMode::Fit
            && self.view.rotation == Rotation::default()
            && self.scene_art.whole != Some(item)
            && !played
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
        // A piece that's being played scrolls by itself. The keys are used up all the same:
        // they were this piece's a moment ago, and a folder isn't left by them now.
        if self.scene_art_playing() {
            return true;
        }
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

    /// Less motion was asked for in the system's settings, or no longer. A shell says so at
    /// its start and when it changes. Blinking text then stands still.
    pub fn set_reduce_motion(&mut self, reduce: bool) {
        self.scene_art.reduce_motion = reduce;
    }

    /// The piece whose text blinks now: scene art with blinking text, parked, and the whole of
    /// it at its fit. Zoomed or at the window's width it stands still, as the sharp redraw that
    /// lies over it then has only one of the halves.
    fn blinking_item(&self) -> Option<usize> {
        let item = self.displayed_item?;
        let parked = self.target_item.is_none_or(|target| target == item);
        let at_fit = self.view.zoom == 1.0 && self.view.room.is_none();
        // While it's played, the screen's picture has the text.
        let still = parked && at_fit && !self.scene_art_playing();
        if !still || self.scene_art.reduce_motion || !self.item_is_scene_art(item) {
            return None;
        }
        let facts = self.meta_cache.get(&item)?.model.as_ref()?;
        facts.scene.as_ref()?.blinks.then_some(item)
    }

    /// Blinking in time (task #173): changes the piece on screen over between the half with its
    /// blinking text and the one without. Returns when it wants to be called next.
    pub(super) fn tick_scene_blink(&mut self, now: Instant) -> Option<Instant> {
        use crate::scene_art::{Blink, BlinkKey};
        let half = blaze_decode::blaze_ansi::BLINK_HALF;
        let Some(item) = self.blinking_item() else {
            self.stop_scene_blink();
            return None;
        };
        let key = BlinkKey {
            item,
            content_gen: self.content_gen,
            epoch: self.epoch,
            look_gen: blaze_decode::look_generation(),
        };
        if self.scene_art.blink.as_ref().is_some_and(|b| b.key != key) {
            // Another piece, size or look: what was made is for nothing now, and what's on
            // screen is a new still picture.
            self.scene_art.blink = None;
        }
        let shown = self.last_present;
        let blink = self.scene_art.blink.get_or_insert_with(|| {
            // Made once, off the window's thread: the file is read and drawn twice. One of
            // the readers does it, so that pieces on a drive that has stopped answering don't
            // each leave a thread behind, and not at all if the piece is gone by then.
            let (tx, rx) = std::sync::mpsc::channel();
            let (source, fit) = (Arc::clone(&self.source), self.fit);
            let off = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let gone = Arc::clone(&off);
            let place = crate::readers::Place::of_item(&source, item);
            self.scene_art
                .readers
                .run(place, Arc::clone(&off), move || {
                    let made = crate::scene_art::halves_unless(source.as_ref(), item, fit, &gone);
                    let _ = tx.send(made);
                });
            Blink {
                key,
                halves: None,
                making: Some(rx),
                dark: false,
                change_at: now + half,
                over: shown,
                off,
            }
        });
        if let Some(rx) = &blink.making {
            match rx.try_recv() {
                Ok(made) => {
                    blink.halves = made;
                    blink.making = None;
                    // The text has been there since the piece came on screen.
                    blink.change_at = blink.change_at.max(now);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    return Some(now + self.frame_interval)
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => blink.making = None,
            }
        }
        // Without them it can't be drawn twice, and stands still.
        blink.halves.as_ref()?;
        // The still picture was put up again, as after a key: that's the half with the text.
        if blink.over != shown {
            blink.over = shown;
            blink.dark = false;
            blink.change_at = now + half;
        }
        if now < blink.change_at {
            return Some(blink.change_at);
        }
        blink.dark = !blink.dark;
        // Kept in step with the clock, not with how late this tick came.
        while blink.change_at <= now {
            blink.change_at += half;
        }
        let (next, dark) = (blink.change_at, blink.dark);
        // The half with the text is the still picture itself, which is in the ring: it's
        // bound again, so that the renderer and the core agree about what's on screen for half
        // the time and once the blinking ends. Only the half without it is a picture from
        // outside the ring.
        if dark || !self.rebind_still(item) {
            self.show_blink_half(dark);
        }
        self.draw();
        Some(next)
    }

    /// Puts one of blinking's halves on screen as a picture of its own.
    fn show_blink_half(&mut self, dark: bool) {
        let halves = self
            .scene_art
            .blink
            .as_ref()
            .and_then(|b| b.halves.as_ref());
        let Some(picture) = halves.map(|halves| &halves[dark as usize]) else {
            return;
        };
        let srgb = render_color(&blaze_decode::ColorTransform::srgb());
        if let Some(r) = self.renderer.as_mut() {
            r.set_image(
                &picture.rgba,
                picture.width,
                picture.height,
                srgb,
                false,
                1.0,
            );
        }
    }

    /// Binds the still picture of `item` again, from the slot of the ring it was presented
    /// from. The view and everything the core knows stay as they are: only the renderer goes
    /// back from a picture of its own to the ring's. `false` when the slot no longer holds it.
    fn rebind_still(&mut self, item: usize) -> bool {
        let Some(slot) = self.display_slot(item) else {
            return false;
        };
        let expected = self.slot_identity(item, self.display_kind());
        let renderer = self.renderer.as_mut();
        renderer.is_some_and(|r| r.present_slot(slot, expected))
    }

    /// Ends the blinking, and puts the half with the text back if the other one is on screen.
    pub(super) fn stop_scene_blink(&mut self) {
        let Some(blink) = self.scene_art.blink.take() else {
            return;
        };
        // Only over the still picture it was drawn over: a new one is already the right one.
        if !blink.dark || blink.over != self.last_present {
            return;
        }
        // The still picture from the ring, as it was before anything blinked. Should its slot
        // be gone, the half with the text is the same picture.
        if !self.rebind_still(blink.key.item) {
            if let Some([lit, _]) = &blink.halves {
                let srgb = render_color(&blaze_decode::ColorTransform::srgb());
                if let Some(r) = self.renderer.as_mut() {
                    r.set_image(&lit.rgba, lit.width, lit.height, srgb, false, 1.0);
                }
            }
        }
        self.draw();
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

    /// What was put on screen outside the ring: the first pixel of each picture, which is in
    /// the blinking cell.
    #[derive(Default)]
    struct Shown(
        std::sync::Mutex<Vec<[u8; 3]>>,
        /// The slots of the ring that were bound, and for which item.
        std::sync::Mutex<Vec<(usize, usize)>>,
    );

    /// Stands for the ring's own picture in what was put on screen.
    const RING: [u8; 3] = [1, 2, 3];

    struct Screen(Arc<Shown>);

    impl blaze_render::Renderer for Screen {
        fn resize(&mut self, _: u32, _: u32) {}
        fn set_image(
            &mut self,
            rgba: &[u8],
            w: u32,
            h: u32,
            _: blaze_render::ColorTransform,
            _: bool,
            _: f32,
        ) {
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            self.0 .0.lock().unwrap().push([rgba[0], rgba[1], rgba[2]]);
        }
        fn clear_image(&mut self) {}
        fn set_view(&mut self, _: blaze_render::ViewTransform) {}
        fn set_overlay(&mut self, _: Option<(&[u8], u32, u32)>, _: u32, _: u32) {}
        fn set_info_line(&mut self, _: Option<(&[u8], u32, u32)>, _: u32, _: blaze_render::HAlign) {
        }
        fn reserve_ring(&mut self, _: usize, _: u32, _: u32) {}
        #[allow(clippy::too_many_arguments)]
        fn upload_slot(
            &mut self,
            _: usize,
            _: &[u8],
            _: u32,
            _: u32,
            _: blaze_render::ColorTransform,
            _: bool,
            _: f32,
            _: bool,
            _: blaze_core::SlotIdentity,
        ) -> bool {
            true
        }
        fn present_slot(&mut self, slot: usize, is: blaze_core::SlotIdentity) -> bool {
            // The ring's picture is bound: noted as a picture of no colour, with its slot.
            self.0 .1.lock().unwrap().push((slot, is.item));
            self.0 .0.lock().unwrap().push(RING);
            true
        }
        fn surface_size(&self) -> (u32, u32) {
            (640, 400)
        }
        fn set_letterbox(&mut self, _: [u8; 3]) {}
        fn set_toast(&mut self, _: Option<(&[u8], u32, u32)>, _: u32) {}
        fn set_pie(&mut self, _: Option<(&[u8], u32, u32)>, _: u32) {}
        fn set_tree(&mut self, _: Option<(&[u8], u32, u32)>, _: u32) {}
        fn set_subtitle_overlay(&mut self, _: Option<(&[u8], u32, u32)>, _: [f32; 4]) {}
        fn device(&self) -> &blaze_render::wgpu::Device {
            unreachable!("headless test double")
        }
        fn queue(&self) -> &blaze_render::wgpu::Queue {
            unreachable!("headless test double")
        }
        fn set_egui_overlay(&mut self, _: Option<&blaze_render::wgpu::Texture>) {}
        fn image_size(&self) -> (u32, u32) {
            (640, 400)
        }
        fn set_edr_headroom(&mut self, _: f32) {}
        fn hdr_surface_wants_edr(&self) -> Option<bool> {
            None
        }
        fn poll(&self) {}
        fn render(&mut self) -> Result<bool, blaze_render::RenderError> {
            Ok(true)
        }
    }

    /// One file in memory, by name.
    struct One(&'static str, Vec<u8>);

    impl ItemSource for One {
        fn len(&self) -> usize {
            1
        }
        fn name(&self, _: usize) -> &str {
            self.0
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            Ok(self.1.clone())
        }
    }

    const WHITE: [u8; 3] = [255, 255, 255];
    const BLACK: [u8; 3] = [0, 0, 0];

    /// A screen of 80 by 25 whose first cell is a blinking white block, on screen in a window
    /// of its own size. `flags` are its record's: 1 is iCE colours.
    fn core_with_a_blinking_piece(flags: u8) -> (AppCore, Arc<Shown>) {
        use blaze_decode::blaze_ansi::sauce;
        let mut file = b"\x1b[5;1;37m\xdb\x1b[0m steady\x1b[25;80Hx".to_vec();
        file.push(0x1A);
        file.extend(sauce::record(
            sauce::CHARACTER,
            1,
            [80, 25],
            0b10010 | flags,
            "",
        ));
        let shown = Arc::new(Shown::default());
        let mut core = test_core();
        core.fit = Some(blaze_decode::FitBox {
            max_width: 640,
            max_height: 400,
        });
        let img = blaze_decode::decode_named_bytes("blink.ans", &file, core.fit, false).unwrap();
        core.source = Arc::new(One("blink.ans", file));
        let meta = meta_for(core.source.as_ref(), 0, Path::new(""), &img);
        core.meta_cache.insert(0, meta);
        core.renderer = Some(Box::new(Screen(Arc::clone(&shown))));
        core.view_for(0);
        core.displayed_item = Some(0);
        (core, shown)
    }

    /// Ticks until both halves are made (the worker is a real thread), without time passing.
    fn until_made(core: &mut AppCore, now: Instant) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while core
            .scene_art
            .blink
            .as_ref()
            .is_none_or(|b| b.halves.is_none())
        {
            assert!(Instant::now() < deadline, "the halves were never made");
            assert!(core.tick_scene_blink(now).is_some(), "it waits for them");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Blinking text is there for a little under a quarter of a second, then gone as long, and
    /// so on, in step with the clock.
    #[test]
    fn blinking_text_comes_and_goes_in_time() {
        let half = blaze_decode::blaze_ansi::BLINK_HALF;
        let (mut core, shown) = core_with_a_blinking_piece(0);
        let t0 = core.now;
        until_made(&mut core, t0);
        let seen = || shown.0.lock().unwrap().clone();
        assert!(
            seen().is_empty(),
            "the still picture has the text: nothing to change yet"
        );
        assert_eq!(core.tick_scene_blink(t0 + half / 2), Some(t0 + half));
        assert!(seen().is_empty());
        // Gone, there, gone: each time the next change is one half later.
        assert_eq!(core.tick_scene_blink(t0 + half), Some(t0 + half * 2));
        assert_eq!(seen(), [BLACK]);
        assert_eq!(core.tick_scene_blink(t0 + half * 2), Some(t0 + half * 3));
        assert_eq!(seen(), [BLACK, WHITE]);
        // A tick that comes late changes once, and stays in step.
        let late = t0 + half * 5 + half / 3;
        assert_eq!(core.tick_scene_blink(late), Some(t0 + half * 6));
        assert_eq!(seen(), [BLACK, WHITE, BLACK]);
    }

    /// Zoomed, the piece stands still with its text there, and blinks again at its fit.
    #[test]
    fn zoomed_it_stands_still_with_its_text() {
        let half = blaze_decode::blaze_ansi::BLINK_HALF;
        let (mut core, shown) = core_with_a_blinking_piece(0);
        let t0 = core.now;
        until_made(&mut core, t0);
        core.tick_scene_blink(t0 + half);
        assert_eq!(shown.0.lock().unwrap().last(), Some(&BLACK));
        core.view.zoom = 2.0;
        assert_eq!(core.tick_scene_blink(t0 + half + half / 2), None);
        assert_eq!(
            *shown.0.lock().unwrap(),
            [BLACK, WHITE],
            "the text is put back"
        );
        assert!(core.scene_art.blink.is_none());
        // Nothing more while it's zoomed.
        assert_eq!(core.tick_scene_blink(t0 + half * 4), None);
        assert_eq!(shown.0.lock().unwrap().len(), 2);
        core.view.zoom = 1.0;
        assert!(core.tick_scene_blink(t0 + half * 5).is_some());
    }

    /// The piece's still picture in the ring, as after it was presented from there.
    fn in_the_ring(core: &mut AppCore) -> usize {
        core.ring = blaze_core::ResidentRing::new(4);
        let rep = core.display_rep();
        let kept = core.ring.reserve(0, core.content_gen, rep, &[0]).unwrap();
        assert!(core.ring.mark_resident(0, kept.slot, core.content_gen, rep));
        core.ring.set_displayed(kept.slot);
        kept.slot
    }

    /// The half with the text is the still picture from the ring, bound again, and so is what
    /// stays when the blinking ends: the renderer and the core agree about what's on screen.
    /// (On Windows a stash for the next size of the window was refused after blinking, as the
    /// renderer had a picture of its own up. Armin, 2027-01-01.)
    #[test]
    fn the_text_comes_back_as_the_rings_own_picture() {
        let half = blaze_decode::blaze_ansi::BLINK_HALF;
        let (mut core, shown) = core_with_a_blinking_piece(0);
        let slot = in_the_ring(&mut core);
        let t0 = core.now;
        until_made(&mut core, t0);
        core.tick_scene_blink(t0 + half);
        core.tick_scene_blink(t0 + half * 2);
        core.tick_scene_blink(t0 + half * 3);
        // Gone as a picture of its own, back from the ring, gone again.
        assert_eq!(*shown.0.lock().unwrap(), [BLACK, RING, BLACK]);
        assert_eq!(*shown.1.lock().unwrap(), [(slot, 0)]);
        // Zoomed while the text is gone: the ring's picture is what stays.
        core.view.zoom = 2.0;
        assert_eq!(core.tick_scene_blink(t0 + half * 3 + half / 2), None);
        assert_eq!(*shown.0.lock().unwrap(), [BLACK, RING, BLACK, RING]);
        assert_eq!(*shown.1.lock().unwrap(), [(slot, 0), (slot, 0)]);
        // Nothing the core knows about what's presented has changed.
        assert_eq!(core.display_slot(0), Some(slot));
    }

    /// With less motion asked for in the system's settings, nothing blinks.
    #[test]
    fn with_less_motion_nothing_blinks() {
        let half = blaze_decode::blaze_ansi::BLINK_HALF;
        let (mut core, shown) = core_with_a_blinking_piece(0);
        core.set_reduce_motion(true);
        assert_eq!(core.tick_scene_blink(core.now), None);
        assert_eq!(core.tick_scene_blink(core.now + half * 3), None);
        assert!(core.scene_art.blink.is_none());
        assert!(shown.0.lock().unwrap().is_empty());
        core.set_reduce_motion(false);
        assert!(core.tick_scene_blink(core.now).is_some());
    }

    /// With iCE colours the blink bit is a bright background, and nothing blinks. Nor does a
    /// photo, or a piece on its way off the screen.
    #[test]
    fn only_blinking_text_that_stays_blinks() {
        let (mut core, shown) = core_with_a_blinking_piece(1);
        assert_eq!(core.tick_scene_blink(core.now), None);
        assert!(core.scene_art.blink.is_none());
        let (mut core, _) = core_with_a_blinking_piece(0);
        core.target_item = Some(5);
        assert_eq!(
            core.tick_scene_blink(core.now),
            None,
            "another item is coming"
        );
        core.target_item = Some(0);
        assert!(core.tick_scene_blink(core.now).is_some());
        assert!(shown.0.lock().unwrap().is_empty());
    }

    /// When the still picture is put up again, as after a change of the window, that's the
    /// half with the text, and the time starts anew.
    #[test]
    fn a_new_still_picture_has_the_text_again() {
        let half = blaze_decode::blaze_ansi::BLINK_HALF;
        let (mut core, shown) = core_with_a_blinking_piece(0);
        let t0 = core.now;
        until_made(&mut core, t0);
        core.tick_scene_blink(t0 + half);
        assert_eq!(*shown.0.lock().unwrap(), [BLACK]);
        core.last_present = Some(t0 + half + half / 2);
        let now = t0 + half + half / 2;
        assert_eq!(core.tick_scene_blink(now), Some(now + half));
        // Nothing was drawn: the still picture is there. Half a blink later the text goes.
        assert_eq!(*shown.0.lock().unwrap(), [BLACK]);
        core.tick_scene_blink(now + half);
        assert_eq!(*shown.0.lock().unwrap(), [BLACK, BLACK]);
    }

    /// A folder with one ZIP of these files, and the ZIP on screen as its card.
    fn core_at_a_zip(files: &[(&str, &[u8])]) -> (tempfile::TempDir, AppCore) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pack.zip");
        crate::app_core_impl::karaoke::tests::zip(&path, files);
        let mut core = test_core();
        core.playlist = blaze_core::Playlist::new(1, 1);
        core.source = Arc::new(blaze_source::FsSource::new(vec![path]));
        core.playlist.jump_to(0);
        (core.displayed_item, core.target_item) = (Some(0), Some(0));
        core.presented_epoch = Some(core.epoch);
        (dir, core)
    }

    /// Ticks until the look into the archive on screen has ended, and gives what its card has.
    fn looked_into(core: &mut AppCore) -> Arc<crate::archive_card::Inside> {
        let end = Instant::now() + Duration::from_secs(10);
        while core.tick_archive_look(core.now).is_some() {
            assert!(Instant::now() < end, "it never ends");
            std::thread::sleep(Duration::from_millis(1));
        }
        match core.door_card().unwrap().contents {
            crate::app_core_impl::archive_look::Contents::Known(inside) => inside,
            other => panic!("nothing is known: {other:?}"),
        }
    }

    /// A ZIP's FILE_ID.DIZ comes with what its card knows, once somebody has stopped at it.
    #[test]
    fn a_zips_diz_is_on_its_card() {
        let (_dir, mut core) = core_at_a_zip(&[
            ("piece.ans", b"art"),
            ("FILE_ID.DIZ", b"Blaze Art Pack #1\r\n12 pieces of mine"),
        ]);
        let inside = looked_into(&mut core);
        let diz = inside.diz.as_ref().expect("its DIZ");
        assert_eq!(diz.text, "Blaze Art Pack #1\n12 pieces of mine");
        assert_eq!((diz.width, diz.height), (17 * 8, 32));
        // The list of files is what it was: the DIZ is one of them, and a text.
        assert_eq!(inside.count, 2);
    }

    /// Without one, or with one that's too large to be one, the card is as it was.
    #[test]
    fn a_card_without_a_diz_is_as_it_was() {
        let (_dir, mut core) = core_at_a_zip(&[("piece.ans", b"art")]);
        assert_eq!(looked_into(&mut core).diz, None);
        let large = vec![b'x'; crate::scene_art::DIZ_BYTES as usize + 1];
        let (_dir, mut core) = core_at_a_zip(&[("piece.ans", b"art"), ("FILE_ID.DIZ", &large)]);
        assert_eq!(looked_into(&mut core).diz, None);
        // (That it's only read with the switch is tested where it's read: the switch of a
        // test is its thread's, and the look is on a worker.)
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
