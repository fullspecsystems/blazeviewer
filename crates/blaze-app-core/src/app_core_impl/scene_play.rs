//! The `AppCore` half of `crate::scene_play` (two-halves rule): P plays the piece on screen at a
//! modem's speed, the speed keys choose the modem, and the tick puts up the worker's pictures.

use super::*;
use crate::scene_play::{name, Modem, Playing, Stage, BAUDS, USUAL};

impl AppCore {
    /// The piece on screen, if it's one that can be played: scene art made of codes in the
    /// order they were sent, with nothing else on its way to the screen. That came with the
    /// picture, so nothing is read for this.
    fn playable_scene_art(&self) -> Option<usize> {
        let item = self.displayed_item?;
        let parked = self.target_item.is_none_or(|target| target == item);
        if !parked || !self.item_is_scene_art(item) {
            return None;
        }
        let facts = self.meta_cache.get(&item)?.model.as_ref()?;
        facts.scene.as_ref()?.plays.then_some(item)
    }

    /// Whether P plays the piece on screen: for the menus and the hint that says so.
    pub(crate) fn scene_art_plays(&self) -> bool {
        self.playable_scene_art().is_some()
    }

    /// Whether a piece is being played, paused or at its end: its screen is what's shown.
    pub(crate) fn scene_art_playing(&self) -> bool {
        self.scene_art.play.is_some()
    }

    /// Whether the screen of a piece that's being played is what's on screen, in place of its
    /// still picture. Whoever comes back to the same item has to put the still back.
    pub(crate) fn scene_art_screen_is_up(&self) -> bool {
        self.scene_art
            .play
            .as_ref()
            .is_some_and(|play| play.showing)
    }

    /// Whether bytes are arriving right now: the toolbar shows Pause then.
    pub(crate) fn scene_art_play_runs(&self) -> bool {
        let play = self.scene_art.play.as_ref();
        play.is_some_and(|play| !play.paused && !play.done)
    }

    /// The speed chosen in this sitting, as a place in [`BAUDS`].
    fn scene_baud(&self) -> usize {
        self.scene_art.baud.unwrap_or(USUAL).min(BAUDS.len() - 1)
    }

    /// What a playing was started for. When it's another, the screen no longer fits. The
    /// look is the one that's chosen, and not the generation of all that changes decoded
    /// pixels: a model's new colour is nothing to a piece.
    fn scene_play_key(&self) -> crate::scene_play::Key {
        (self.content_gen, self.epoch, blaze_decode::scene_look())
    }

    /// P on a piece of scene art: plays it at a modem's speed, pauses it, goes on, and at its
    /// end plays it once more. `false` when what's on screen isn't a piece that plays, and the
    /// key is somebody else's.
    pub(super) fn scene_play_pause(&mut self) -> bool {
        let Some(item) = self.playable_scene_art() else {
            return false;
        };
        if let Some(play) = self.scene_art.play.as_mut().filter(|p| p.item == item) {
            if play.done {
                (play.done, play.paused) = (false, false);
                play.modem.restart();
            } else {
                play.paused = !play.paused;
                play.modem.set_paused(play.paused);
            }
            self.draw(); // the tick takes it from here
            return true;
        }
        let Some(fit) = self.fit else {
            return false;
        };
        // The screen is drawn for the view the piece is in: a turned piece's screen is turned
        // with it, so it's made for the window's other way round, and with Original it has the
        // piece's own size.
        let (width, height) = self.content_insets.content(fit.max_width, fit.max_height);
        let stage = Stage {
            window: match self.view.rotation.swaps_axes() {
                true => (height, width),
                false => (width, height),
            },
            own_size: self.view.mode == ScaleMode::Original,
            // Whoever has fitted a long piece whole has chosen to see it whole, so it's played in that view.
            whole: self.scene_art.whole == Some(item),
        };
        let baud = BAUDS[self.scene_baud()];
        let source = Arc::clone(&self.source);
        // Blinking text blinks on the screen as it does in the still picture, unless less motion was asked for.
        let blinking = (!self.scene_art.reduce_motion).then(Instant::now);
        let readers = &self.scene_art.readers;
        self.scene_art.play = Some(Playing {
            item,
            modem: Modem::start(readers, source, item, stage, baud, blinking),
            blinking,
            blinks: false,
            came: Instant::now(),
            paused: false,
            done: false,
            showing: false,
            view: self.view,
            before: self.view,
            key: self.scene_play_key(),
            over: self.last_present,
        });
        self.anim_hint_shown_for = Some(item); // the hint has done its work
        self.show_toast(&format!("Playing at {}", name(baud)));
        self.draw();
        true
    }

    /// The speed keys while a piece is played: a slower or faster modem, or the usual one.
    /// `false` when nothing is played, and the keys are somebody else's.
    pub(super) fn scene_play_speed(&mut self, step: Option<i32>) -> bool {
        if self.scene_art.play.is_none() {
            return false;
        }
        let last = BAUDS.len() as i32 - 1;
        let baud = match step {
            Some(by) => (self.scene_baud() as i32 + by).clamp(0, last) as usize,
            None => USUAL,
        };
        self.scene_art.baud = Some(baud);
        if let Some(play) = &self.scene_art.play {
            play.modem.set_baud(BAUDS[baud]);
        }
        self.show_toast(&name(BAUDS[baud]));
        true
    }

    /// Puts up the newest picture of the screen a piece is played on. Returns when it wants to
    /// be called next: at the next picture while bytes arrive, and not at all while it's
    /// paused or at its end.
    ///
    /// The playing ends when what it was started for is no longer so: another item is on its
    /// way, the window has another size, the look was changed, another still picture was put
    /// up, or somebody zoomed or moved the view.
    pub(super) fn tick_scene_play(&mut self, now: Instant) -> Option<Instant> {
        let play = self.scene_art.play.as_ref()?;
        let item = play.item;
        // Once its screen is up, the view is the one that was set for it. Until then the still
        // picture is there, and may be looked at as anybody likes.
        let untouched = !play.showing || self.view == play.view;
        let as_started = self.displayed_item == Some(item)
            && self.target_item.is_none_or(|target| target == item)
            && play.key == self.scene_play_key()
            && play.over == self.last_present
            && untouched;
        if !as_started {
            self.stop_scene_play();
            return None;
        }
        if play.modem.failed() {
            self.scene_art.play = None;
            return None;
        }
        if let Some(frame) = play.modem.take() {
            let play = self.scene_art.play.as_mut()?;
            let first = !play.showing;
            (play.showing, play.done, play.blinks) = (true, frame.done, frame.blinks);
            play.came = Instant::now();
            if first {
                // The screen's picture has a shape of its own: nothing is zoomed or moved, and
                // a long piece's room and place no longer apply. The scale and the turn stay
                // as they were chosen, as the screen was made for them. What the view was
                // comes back with the still picture.
                self.stop_scene_blink();
                let before = self.view;
                self.view.room = None;
                (self.view.zoom, self.view.pan) = (1.0, [0.0, 0.0]);
                let view = self.view;
                if let Some(play) = self.scene_art.play.as_mut() {
                    (play.before, play.view) = (before, view);
                }
                self.push_view();
            }
            let srgb = render_color(&blaze_decode::ColorTransform::srgb());
            if let Some(r) = self.renderer.as_mut() {
                r.set_image(&frame.rgba, frame.width, frame.height, srgb, false, 1.0);
            }
            self.draw();
        }
        let play = self.scene_art.play.as_ref()?;
        if !play.paused && !play.done {
            return Some(now + self.frame_interval);
        }
        // Paused or at its end, a piece with blinking text gets a new picture when that goes or comes. The worker draws it right then, and
        // a large one takes it a few frames. So the tick comes a moment after each change, and with every frame until the picture is there.
        // It came back only for the next change once, and then the blinking began unsteadily (the owner, 2027-01-01).
        let since = play.blinking.filter(|_| play.blinks)?;
        let (clock, frame) = (Instant::now(), self.frame_interval);
        let looks_again = crate::scene_play::looks_again(since, play.came, clock, frame);
        Some(looks_again)
    }

    /// Ends the playing. The still picture comes back when the screen's picture is up and
    /// nothing else is coming: another item brings its own, and so did another still picture.
    pub(super) fn stop_scene_play(&mut self) {
        let Some(play) = self.scene_art.play.take() else {
            return;
        };
        let stays = self.displayed_item == Some(play.item)
            && self.target_item.is_none_or(|target| target == play.item)
            && play.over == self.last_present;
        if play.showing && stays {
            self.put_the_still_back(&play);
        }
    }

    /// A long piece that was played to its end shows its last rows, and no others. Whoever scrolls up from there reads on in the whole piece:
    /// its still picture comes back at the same place, its end (the owner, 2027-01-01). Returns whether it did.
    pub(super) fn reads_on_after_the_end(&mut self) -> bool {
        let Some(play) = self.scene_art.play.as_mut() else {
            return false;
        };
        let size = self.meta_cache.get(&play.item).map(|m| (m.w, m.h));
        let (Some(fit), Some(size)) = (self.fit, size) else {
            return false;
        };
        if !(play.showing && play.done) || play.before.room.is_none() {
            return false;
        }
        let (width, height) = self.content_insets.content(fit.max_width, fit.max_height);
        play.before.zoom = 1.0;
        let most = play
            .before
            .max_pan(size.0.max(1), size.1.max(1), width, height);
        play.before.pan = [0.0, -most[1]];
        self.stop_scene_play();
        true
    }

    /// Puts the still picture of a piece back where its screen was, with the view it had
    /// before. With another scale or turn by now, that view no longer fits, and the still is
    /// framed afresh.
    fn put_the_still_back(&mut self, play: &Playing) {
        let same_frame =
            self.view.mode == play.view.mode && self.view.rotation == play.view.rotation;
        if same_frame {
            self.compare_carry = Some((play.before.zoom, play.before.pan));
        }
        self.reland_current_still();
        // If the still wasn't at hand, it's framed when it comes, and not by what's left here.
        self.compare_carry = None;
    }
}

#[cfg(test)]
mod tests {
    use crate::app_core_impl::test_support::test_core;
    use crate::engine::meta_for;
    use std::sync::Mutex;

    use super::*;

    const WINDOW: (u32, u32) = (640, 400);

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

    /// A picture's size, and whether its first and its last row have anything in them.
    type Picture = ((u32, u32), [bool; 2]);

    /// What was put on screen outside the ring, and how often the ring's own picture was bound.
    #[derive(Default)]
    struct Shown(Mutex<Vec<Picture>>, Mutex<usize>);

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
            let row = (w * 16 * 4) as usize;
            let lit = |row: &[u8]| row.chunks_exact(4).any(|p| p[..3] != [0, 0, 0]);
            let rows = [lit(&rgba[..row]), lit(&rgba[rgba.len() - row..])];
            self.0 .0.lock().unwrap().push(((w, h), rows));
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
        fn present_slot(&mut self, _: usize, _: blaze_core::SlotIdentity) -> bool {
            *self.0 .1.lock().unwrap() += 1;
            true
        }
        fn surface_size(&self) -> (u32, u32) {
            WINDOW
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
            let shown = self.0 .0.lock().unwrap();
            shown.last().map_or(WINDOW, |(size, _)| *size)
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

    /// A piece of `rows` rows of 80 columns, a letter in each: three bytes a row. 8-pixel
    /// cells and square pixels.
    fn piece(rows: u32) -> Vec<u8> {
        use blaze_decode::blaze_ansi::sauce;
        let mut file = Vec::new();
        for row in 0..rows {
            file.push(b'a' + (row % 26) as u8);
            if row + 1 < rows {
                file.extend(b"\r\n");
            }
        }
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

    /// A core with `file` on screen in a window of 640 by 400, decoded as it would be.
    fn core_showing(name: &'static str, file: Vec<u8>) -> (AppCore, Arc<Shown>) {
        let shown = Arc::new(Shown::default());
        let mut core = test_core();
        core.fit = Some(blaze_decode::FitBox {
            max_width: WINDOW.0,
            max_height: WINDOW.1,
        });
        let img = blaze_decode::decode_named_bytes(name, &file, core.fit, false).unwrap();
        core.source = Arc::new(One(name, file));
        let meta = meta_for(core.source.as_ref(), 0, Path::new(""), &img);
        core.meta_cache.insert(0, meta);
        core.renderer = Some(Box::new(Screen(Arc::clone(&shown))));
        core.native_toast = true; // a message is kept as its words
        core.view_for(0);
        core.displayed_item = Some(0);
        (core, shown)
    }

    /// The last message on screen.
    fn said(core: &AppCore) -> Option<&str> {
        core.toast_native
            .as_ref()
            .map(|toast| toast.message.as_str())
    }

    /// Ticks until `done` says so. The worker is a real thread with a real clock.
    fn until(core: &mut AppCore, mut done: impl FnMut(&AppCore) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(core) {
            assert!(Instant::now() < deadline, "it never got there");
            let now = core.now;
            core.tick_scene_play(now);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn played_out(core: &AppCore) -> bool {
        core.scene_art.play.as_ref().is_some_and(|play| play.done)
    }

    /// P plays a piece from an empty screen to its end, and says at what speed. At the end
    /// the whole piece is there, and the tick asks for nothing more.
    #[test]
    fn p_plays_a_piece_at_a_modems_speed() {
        let (mut core, shown) = core_showing("a.ans", piece(25));
        core.scene_art.baud = Some(2); // 73 bytes at 28,800 baud: a fortieth of a second
                                       // The menus and the toolbar offer Play, and the hint says that P does something.
        assert!(core.scene_art_plays() && core.current_has_motion() && !core.motion_playing());
        assert_eq!(core.play_hint_kind(), 2);
        core.dispatch_action(Action::PlayPause);
        assert!(core.scene_art_playing() && core.motion_playing());
        assert_eq!(core.play_hint_kind(), 0, "no hint while it plays");
        assert_eq!(said(&core), Some("Playing at 28,800 baud"));
        until(&mut core, played_out);
        let pictures = shown.0.lock().unwrap().clone();
        // Every picture is the screen's, 640 by 400, and the last one has the first row.
        assert!(
            pictures.iter().all(|(size, _)| *size == WINDOW),
            "{pictures:?}"
        );
        assert_eq!(pictures.last().map(|(_, lit)| lit[0]), Some(true));
        assert_eq!(
            core.tick_scene_play(core.now),
            None,
            "nothing more to wait for"
        );
        assert!(core.scene_art_playing(), "its end stays on screen");
        assert!(!core.motion_playing(), "and the toolbar offers Play again");
    }

    /// A piece with blinking text goes on blinking on its screen: while it's played, while it's paused, and at its end
    /// until Esc. The tick comes back for each change, and the pictures it puts up have the text and don't, in turn. With
    /// less motion asked for, the end is one picture and the tick asks for nothing more.
    #[test]
    fn a_played_piece_blinks_to_its_end_and_after() {
        use blaze_decode::blaze_ansi::sauce;
        let blinking = || {
            let mut file = b"\x1b[5;1;37m\xdb\x1b[0m\x1b[25;80Hx".to_vec();
            file.push(0x1A);
            file.extend(sauce::record(sauce::CHARACTER, 1, [80, 25], 0b10010, ""));
            file
        };
        let (mut core, shown) = core_showing("b.ans", blinking());
        core.scene_art.baud = Some(2);
        core.dispatch_action(Action::PlayPause);
        until(&mut core, played_out);
        let at_the_end = shown.0.lock().unwrap().len();
        let next = core.tick_scene_play(core.now);
        assert!(next.is_some(), "it comes back for the next change");
        // Both kinds of picture come up: the first row with the block, and without it.
        let both = |shown: &Shown, from: usize| {
            let pictures = shown.0.lock().unwrap();
            let rows: Vec<bool> = pictures[from..].iter().map(|(_, lit)| lit[0]).collect();
            rows.contains(&true) && rows.contains(&false)
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        while !both(&shown, at_the_end.saturating_sub(1)) {
            assert!(Instant::now() < deadline, "it never blinked");
            core.now = Instant::now();
            let now = core.now;
            core.tick_scene_play(now);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(core.scene_art_playing() && !core.motion_playing());

        let (mut core, _shown) = core_showing("b.ans", blinking());
        core.set_reduce_motion(true);
        core.scene_art.baud = Some(2);
        core.dispatch_action(Action::PlayPause);
        until(&mut core, played_out);
        assert_eq!(core.tick_scene_play(core.now), None, "it stands still");
    }

    /// A long piece that's fitted whole stays whole while it's played: every picture of its screen has the whole piece's shape.
    #[test]
    fn a_long_piece_fitted_whole_is_played_in_that_view() {
        let (mut core, shown) = core_showing("a.ans", piece(200));
        core.scene_art.baud = Some(3);
        core.scene_art.whole = Some(0);
        core.dispatch_action(Action::PlayPause);
        until(&mut core, played_out);
        let pictures = shown.0.lock().unwrap().clone();
        // 640 by 3,200 in a window of 640 by 400: 80 by 400.
        assert!(
            pictures.iter().all(|(size, _)| *size == (80, 400)),
            "{pictures:?}"
        );
    }

    /// The speed keys go up to 56,000 and no further.
    #[test]
    fn the_speed_keys_reach_the_fastest_modem() {
        let (mut core, _shown) = core_showing("a.ans", piece(25));
        core.scene_art.baud = Some(2);
        core.dispatch_action(Action::PlayPause);
        core.dispatch_action(Action::SpeedFaster);
        assert_eq!(said(&core), Some("56,000 baud"));
        core.dispatch_action(Action::SpeedFaster);
        assert_eq!(said(&core), Some("56,000 baud"));
    }

    /// P again at the end plays it once more, from an empty screen.
    #[test]
    fn p_at_the_end_plays_it_once_more() {
        let (mut core, shown) = core_showing("a.ans", piece(25));
        core.scene_art.baud = Some(2);
        core.dispatch_action(Action::PlayPause);
        until(&mut core, played_out);
        let before = shown.0.lock().unwrap().len();
        // A third of a second at the slowest, so that a busy computer sees some of it, too.
        core.dispatch_action(Action::SpeedSlower);
        core.dispatch_action(Action::SpeedSlower);
        core.dispatch_action(Action::PlayPause);
        assert!(!played_out(&core));
        until(&mut core, played_out);
        let pictures = shown.0.lock().unwrap().clone();
        assert!(pictures.len() > before);
        // It began again, with the end not there yet.
        let again = &pictures[before..];
        assert!(again.iter().any(|(_, lit)| !lit[1]), "{again:?}");
        assert_eq!(pictures.last().map(|(_, lit)| *lit), Some([true; 2]));
    }

    /// P while it plays holds the line, and P again lets it go on. The speed keys choose the
    /// modem, say which, and stop at the slowest and the fastest.
    #[test]
    fn p_pauses_and_the_speed_keys_choose_the_modem() {
        // 2,000 rows are 6,000 bytes: 25 seconds at 2,400 baud.
        let (mut core, _) = core_showing("a.ans", piece(2000));
        core.scene_art.baud = Some(0);
        core.dispatch_action(Action::PlayPause);
        assert_eq!(said(&core), Some("Playing at 2,400 baud"));
        until(&mut core, |core| {
            core.scene_art.play.as_ref().is_some_and(|p| p.showing)
        });
        assert!(
            core.tick_scene_play(core.now).is_some(),
            "bytes are arriving"
        );
        core.dispatch_action(Action::PlayPause);
        assert!(core.scene_art.play.as_ref().unwrap().paused);
        assert_eq!(
            core.tick_scene_play(core.now),
            None,
            "paused: nothing to wait for"
        );
        core.dispatch_action(Action::PlayPause);
        assert!(!core.scene_art.play.as_ref().unwrap().paused);
        assert!(core.tick_scene_play(core.now).is_some());

        core.dispatch_action(Action::SpeedFaster);
        assert_eq!(
            (core.scene_art.baud, said(&core)),
            (Some(1), Some("14,400 baud"))
        );
        core.dispatch_action(Action::SpeedFaster);
        assert_eq!(
            (core.scene_art.baud, said(&core)),
            (Some(2), Some("28,800 baud"))
        );
        // The fastest one, and no further.
        core.dispatch_action(Action::SpeedFaster);
        core.dispatch_action(Action::SpeedFaster);
        assert_eq!(
            (core.scene_art.baud, said(&core)),
            (Some(3), Some("56,000 baud"))
        );
        core.dispatch_action(Action::SpeedSlower);
        core.dispatch_action(Action::SpeedSlower);
        core.dispatch_action(Action::SpeedSlower);
        core.dispatch_action(Action::SpeedSlower);
        assert_eq!(
            (core.scene_art.baud, said(&core)),
            (Some(0), Some("2,400 baud"))
        );
        core.dispatch_action(Action::SpeedNormal);
        assert_eq!(
            (core.scene_art.baud, said(&core)),
            (Some(1), Some("14,400 baud"))
        );
        assert!(!played_out(&core));
    }

    /// A long piece is played on the rows the window holds, fitted whole, and not at the
    /// place and width its still picture has. The Page keys don't leave the folder meanwhile.
    #[test]
    fn a_long_piece_is_played_on_a_screen_of_its_own() {
        let (mut core, shown) = core_showing("a.ans", piece(200));
        assert!(
            core.long_art_on_screen(),
            "as wide as the window, standing still"
        );
        core.scene_art.baud = Some(2);
        core.dispatch_action(Action::PlayPause);
        until(&mut core, played_out);
        // 200 rows of 16 pixels in a window of 400: 25 rows at a time, 640 by 400.
        let pictures = shown.0.lock().unwrap().clone();
        assert!(
            pictures.iter().all(|(size, _)| *size == WINDOW),
            "{pictures:?}"
        );
        assert_eq!(core.view.room, None);
        assert!(!core.long_art_on_screen());
        assert!(core.page_long_art(1.0), "the key is used up");
        assert!(core.scene_art_playing());
    }

    /// At its end, a long piece can be scrolled back, by the wheel whatever that does to photos, by a swipe and by the keys. It goes on from the
    /// rows that were on the screen, which are its last ones. Down there's nothing more, and the screen stays.
    #[test]
    fn whoever_scrolls_up_at_the_end_reads_on_from_there() {
        use crate::contract::{CoreEvent, Modifiers, ScrollDelta};
        let ways: [fn(&mut AppCore); 5] = [
            |core| core.handle(CoreEvent::Scroll(ScrollDelta::Lines { x: 0.0, y: 1.0 })),
            |core| core.handle(CoreEvent::Scroll(ScrollDelta::Pixels { x: 0.0, y: 20.0 })),
            |core| assert!(core.page_long_art(-1.0)),
            |core| core.pan_by_pixels(0.0, 20.0),
            |core| {
                let (key, mods, repeat) =
                    (crate::blaze_key::BlazeKey::ArrowUp, Modifiers::NONE, false);
                core.handle(CoreEvent::KeyDown { key, mods, repeat });
                core.apply_view_holds(core.now + Duration::from_millis(50));
            },
        ];
        for (n, way) in ways.iter().enumerate() {
            let (mut core, _) = core_showing("a.ans", piece(200));
            alone_in_its_deck(&mut core);
            core.nav_tip.image = Some((80, 400));
            core.settings.scroll_action = crate::settings::ScrollAction::Zoom;
            core.scene_art.baud = Some(2);
            core.dispatch_action(Action::PlayPause);
            until(&mut core, played_out);
            assert!(
                core.page_long_art(1.0) && core.scene_art_playing(),
                "{n}: down"
            );
            way(&mut core);
            assert!(
                !core.scene_art_playing() && core.long_art_on_screen(),
                "{n}"
            );
            // 3,200 pixels in a window of 400: it begins at 1,400 and ends at -1,400.
            let at = core.view.pan[1];
            assert!((-1400.0..-900.0).contains(&at), "{n}: near its end, {at}");
            assert_eq!(core.view.zoom, 1.0, "{n}");
        }
    }

    /// Whoever zooms, or goes to another item, ends the playing.
    #[test]
    fn zooming_or_leaving_ends_the_playing() {
        let (mut core, _) = core_showing("a.ans", piece(2000));
        core.dispatch_action(Action::PlayPause);
        until(&mut core, |core| {
            core.scene_art.play.as_ref().is_some_and(|p| p.showing)
        });
        core.view.zoom = 2.0;
        assert_eq!(core.tick_scene_play(core.now), None);
        assert!(!core.scene_art_playing());

        let (mut core, _) = core_showing("a.ans", piece(2000));
        core.dispatch_action(Action::PlayPause);
        until(&mut core, |core| {
            core.scene_art.play.as_ref().is_some_and(|p| p.showing)
        });
        core.target_item = Some(7);
        assert_eq!(core.tick_scene_play(core.now), None);
        assert!(!core.scene_art_playing());
        assert_eq!(core.target_item, Some(7), "the other item is still coming");

        // Another still picture, as after a change of the window, ends it as well.
        let (mut core, _) = core_showing("a.ans", piece(2000));
        core.dispatch_action(Action::PlayPause);
        core.last_present = Some(core.now + Duration::from_secs(1));
        assert_eq!(core.tick_scene_play(core.now), None);
        assert!(!core.scene_art_playing());
    }

    /// The piece's still picture in the ring, as after it was presented from there, in a deck
    /// of this one item.
    fn alone_in_its_deck(core: &mut AppCore) {
        core.playlist = blaze_core::Playlist::new(1, 0).with_cursor(0);
        core.ring = blaze_core::ResidentRing::new(4);
        let rep = core.display_rep();
        let kept = core.ring.reserve(0, core.content_gen, rep, &[0]).unwrap();
        assert!(core.ring.mark_resident(0, kept.slot, core.content_gen, rep));
        core.ring.set_displayed(kept.slot);
        core.target_item = Some(0);
        core.presented_epoch = Some(core.epoch);
        core.presented_kind = Some(core.display_kind());
    }

    /// In a deck of one piece, Next comes back to it. The half-played screen mustn't stay
    /// there with nobody playing it: the still picture is put back. (Codex, 2027-01-01.)
    #[test]
    fn next_in_a_deck_of_one_puts_the_still_picture_back() {
        let (mut core, shown) = core_showing("a.ans", piece(2000));
        alone_in_its_deck(&mut core);
        core.scene_art.baud = Some(0);
        core.dispatch_action(Action::PlayPause);
        until(&mut core, |core| {
            core.scene_art.play.as_ref().is_some_and(|p| p.showing)
        });
        assert_eq!(*shown.1.lock().unwrap(), 0);
        core.dispatch_action(Action::Next);
        assert!(!core.scene_art_playing());
        assert_eq!(
            *shown.1.lock().unwrap(),
            1,
            "the ring's picture is bound again"
        );
    }

    /// With Original or Fill chosen, or a piece that's turned, it plays as well: the view it
    /// plays in is the one it compares with, not Fit. (Codex, 2027-01-01.)
    #[test]
    fn it_plays_with_any_scale_and_when_turned() {
        for (mode, turned) in [
            (ScaleMode::Original, false),
            (ScaleMode::Fill, false),
            (ScaleMode::Fit, true),
        ] {
            let (mut core, _) = core_showing("a.ans", piece(2000));
            core.view.mode = mode;
            if turned {
                core.rotations.insert(0, Rotation::default().cw());
                core.view_for(0);
            }
            core.scene_art.baud = Some(0);
            core.dispatch_action(Action::PlayPause);
            until(&mut core, |core| {
                core.scene_art.play.as_ref().is_some_and(|p| p.showing)
            });
            for _ in 0..5 {
                assert!(
                    core.tick_scene_play(core.now).is_some(),
                    "{mode:?}, turned {turned}: it goes on"
                );
            }
            assert!(core.scene_art_playing());
            assert_eq!(core.view.mode, mode, "the scale chosen is still chosen");
            // And a change of the view ends it, whatever the view was.
            core.view.zoom = 1.5;
            assert_eq!(core.tick_scene_play(core.now), None);
            assert!(!core.scene_art_playing());
        }
    }

    /// The view from before comes back with the still picture: a piece that was read half way
    /// down is there again after it was played.
    #[test]
    fn the_view_from_before_comes_back() {
        let (mut core, _) = core_showing("a.ans", piece(200));
        alone_in_its_deck(&mut core);
        core.nav_tip.image = Some((80, 400));
        core.pan_by_pixels(0.0, -300.0);
        let before = core.view;
        assert!(before.room.is_some() && before.pan[1] != 0.0);
        core.scene_art.baud = Some(2);
        core.dispatch_action(Action::PlayPause);
        until(&mut core, played_out);
        assert_ne!(core.view, before, "the screen has a view of its own");
        // Anything that ends it: here, the look of the window's contents changes.
        core.last_present = Some(core.now + Duration::from_secs(1));
        core.scene_art.play.as_mut().unwrap().over = core.last_present;
        core.epoch += 1;
        assert_eq!(core.tick_scene_play(core.now), None);
        assert!(!core.scene_art_playing());
        assert_eq!((core.view.pan, core.view.zoom), (before.pan, before.zoom));
        assert_eq!(core.view.room, before.room);
    }

    /// A screen's memory has no order in time: P isn't taken, and the speed keys neither.
    #[test]
    fn what_has_no_order_in_time_isnt_played() {
        let mut xbin = blaze_decode::blaze_ansi::xbin_header(2, 1, 16, 0);
        xbin.extend(b"a\x07b\x07");
        let (mut core, _) = core_showing("a.xb", xbin);
        assert!(!core.scene_art_plays() && !core.current_has_motion());
        assert!(!core.scene_play_pause());
        assert!(!core.scene_play_speed(Some(1)));
        assert!(!core.scene_art_playing());
        // And a piece on its way off the screen isn't started.
        let (mut core, _) = core_showing("a.ans", piece(25));
        core.target_item = Some(3);
        assert!(!core.scene_play_pause());
    }

    /// Blinking text stands still while its piece is played: the screen's picture has it.
    #[test]
    fn nothing_blinks_while_a_piece_is_played() {
        let mut file = b"\x1b[5;1;37m\xdb\x1b[0m steady\x1b[25;80Hx".to_vec();
        file.push(0x1A);
        file.extend(blaze_decode::blaze_ansi::sauce::record(
            1,
            1,
            [80, 25],
            0b10010,
            "",
        ));
        let (mut core, _) = core_showing("blink.ans", file);
        assert!(
            core.tick_scene_blink(core.now).is_some(),
            "it blinks standing still"
        );
        core.dispatch_action(Action::PlayPause);
        assert_eq!(core.tick_scene_blink(core.now), None);
        assert!(core.scene_art.blink.is_none());
    }
}
