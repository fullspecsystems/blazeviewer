//! **Sharp zoom for vector pictures** — the `AppCore` half (task #169.5). The subsystem is
//! [`crate::vector_detail`] (the region rule and the worker). Paired per the two-halves rule.
//!
//! Each tick works out the screen's [`ViewKey`] (cheap, no allocation). Once it has held still
//! for [`SETTLE`] the core asks the worker for the visible part of the picture at screen
//! resolution, latest wins; a finished redraw goes to the renderer's detail layer, which draws
//! it over the picture until anything else is presented. A picture back at its fit (or a
//! non-vector item on screen) frees it.

use super::*;
use crate::vector_detail::{
    wanted_with, PictureKey, Request, Shown, ViewKey, Worker, MARGIN, MARGIN_ALONG, POLL, SETTLE,
};

impl AppCore {
    /// The vector picture on screen and how it is viewed, or `None` when nothing on screen
    /// could be redrawn sharp: no item, navigating, not an image, not SVG/DXF/DWG, a stand-in
    /// picture (a large DWG's saved preview, until it is drawn), or no renderer.
    fn vector_view_key(&self) -> Option<ViewKey> {
        let item = self.displayed_item?;
        if self.target_item.is_some_and(|t| t != item) {
            return None; // the screen is about to change
        }
        if self.preview_resident.contains(&item) {
            return None; // not drawn from the drawing yet: a redraw wouldn't line up with it
        }
        if self.scene_art_playing() {
            return None; // the screen of a piece that's being played isn't the piece's picture
        }
        if !matches!(
            crate::video::item_kind(self.source.as_ref(), item),
            crate::video::LibraryItemKind::Image
        ) {
            return None;
        }
        let vector = Path::new(self.source.name(item))
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(blaze_decode::is_vector_extension);
        // Scene art has no vectors, but it's drawn from its cells at any size, so a zoomed
        // view of it is redrawn sharp the same way (task #173).
        if !vector && !self.item_is_scene_art(item) {
            return None;
        }
        let fit = self.fit?;
        let base = self.renderer.as_ref()?.image_size();
        Some(ViewKey {
            item,
            content_gen: self.content_gen,
            base,
            screen: self.content_insets.content(fit.max_width, fit.max_height),
            insets: self.content_insets,
            view: self.view,
        })
    }

    /// Run sharp zoom for this tick: land finished redraws, notice one the renderer dropped,
    /// and ask for a new one once the view has settled.
    pub(super) fn pump_vector_detail(&mut self) {
        let now = self.now;
        let key = self.vector_view_key();
        self.land_vector_details(key);
        // Another present replaced the picture the detail was drawn over: it's gone.
        if let Some(s) = self.vector_detail.shown {
            let still = self
                .renderer
                .as_ref()
                .and_then(|r| r.detail_shown())
                .is_some_and(|uv| uv == s.region.uv);
            if !still {
                self.vector_detail.shown = None;
                self.vector_detail.asked = None; // ask again for the same view
            }
        }
        let Some(key) = key else {
            self.vector_detail.seen = None;
            // Something else is on screen. When the picture comes back, even with the view it
            // had, it's redrawn again: what was asked for is gone with what was shown.
            self.vector_detail.asked = None;
            self.drop_vector_detail();
            return;
        };
        let since = match self.vector_detail.seen {
            Some((k, since)) if k == key => since,
            _ => {
                self.vector_detail.seen = Some((key, now));
                now
            }
        };
        // A long piece of scene art comes on screen many times magnified, so its first redraw
        // is asked for at once, and reaches further up and down, where it's scrolled to.
        let long = self.long_art_on_screen();
        // Any other piece shows blurred shades while it waits, and then other ones (the owner, 2027-01-01). Its redraw takes a few
        // milliseconds, so it's asked for whenever the one before is there.
        let detail = &self.vector_detail;
        let at_once = match long {
            true => detail.shown.is_none(),
            false => self.art_on_screen() && detail.in_flight.is_none(),
        };
        if (now < since + SETTLE && !at_once) || self.vector_detail.asked == Some(key) {
            return;
        }
        self.vector_detail.asked = Some(key);
        let margin = [MARGIN, if long { MARGIN_ALONG } else { MARGIN }];
        let Some(region) = wanted_with(&key.view, key.base, key.screen, key.insets, margin) else {
            self.drop_vector_detail(); // back at (or near) its fit: the picture is sharp
            return;
        };
        let current = self
            .vector_detail
            .shown
            .is_some_and(|s| s.item == key.item && s.base == key.base && s.region == region);
        if current {
            return;
        }
        let st = &mut self.vector_detail;
        st.gen += 1;
        let gen = st.gen;
        let worker = st.worker.get_or_insert_with(Worker::new);
        let submitted = worker.submit(Request {
            gen,
            source: Arc::clone(&self.source),
            key: PictureKey {
                item: key.item,
                content_gen: key.content_gen,
                name: self.source.name(key.item).to_string(),
            },
            base: key.base,
            region,
        });
        st.in_flight = submitted.then_some(gen);
        if !submitted {
            st.worker = None; // the thread died: start a new one next time
            st.asked = None;
        }
    }

    /// Show finished redraws that still belong on screen: the same item, still decoded at the
    /// size it was drawn against, and newer than what's shown.
    fn land_vector_details(&mut self, key: Option<ViewKey>) {
        let Some(worker) = self.vector_detail.worker.as_ref() else {
            return;
        };
        let Some(done) = worker.drain() else {
            let st = &mut self.vector_detail;
            st.worker = None;
            st.in_flight = None;
            st.asked = None;
            return;
        };
        for d in done {
            if self.vector_detail.in_flight == Some(d.gen) {
                self.vector_detail.in_flight = None;
            }
            if self.perf.enabled() {
                // Durations and sizes only — never a path (privacy #2). How long after the
                // picture it lies under came on screen says how long a magnified picture was
                // soft: that's what somebody sees of a long piece of scene art on landing.
                let after = self.last_present.map_or(0.0, |shown| {
                    Instant::now()
                        .saturating_duration_since(shown)
                        .as_secs_f64()
                        * 1e3
                });
                eprintln!(
                    "[perf] vector redraw: {}x{} in {:.1}ms{}, {after:.0}ms after its picture",
                    d.region.out.0,
                    d.region.out.1,
                    d.took.as_secs_f64() * 1e3,
                    if d.result.is_ok() { "" } else { " (failed)" },
                );
            }
            let Ok(img) = d.result else {
                continue; // the decoded picture stays; nothing to show
            };
            let belongs = key.is_some_and(|k| k.item == d.item && k.base == d.base);
            let newer = self.vector_detail.shown.is_none_or(|s| d.gen > s.gen);
            if !belongs || !newer {
                continue;
            }
            let set = self.renderer.as_mut().is_some_and(|r| {
                r.set_detail(&img.pixels, img.width, img.height, d.region.uv, d.base)
            });
            if set {
                self.vector_detail.shown = Some(Shown {
                    item: d.item,
                    base: d.base,
                    region: d.region,
                    gen: d.gen,
                });
                self.effects.push(contract::CoreEffect::RequestRender);
            }
        }
    }

    /// Free the detail on screen, if any.
    fn drop_vector_detail(&mut self) {
        if self.vector_detail.shown.take().is_some() {
            if let Some(r) = self.renderer.as_mut() {
                r.clear_detail();
            }
            self.effects.push(contract::CoreEffect::RequestRender);
        }
    }

    /// The loop's next wake for sharp zoom: the settle's end, or a short poll while a redraw
    /// is being made.
    pub(super) fn vector_detail_wake(&self, now: Instant) -> Option<Instant> {
        let st = &self.vector_detail;
        if st.in_flight.is_some() {
            return Some(now + POLL);
        }
        match st.seen {
            Some((k, since)) if st.asked != Some(k) => {
                Some((since + SETTLE).max(now + Duration::from_millis(1)))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use crate::app_core_impl::test_support::test_core;

    use super::*;

    /// What the renderer double saw of the detail layer.
    #[derive(Default)]
    struct Seen {
        detail: Option<([f32; 4], (u32, u32))>,
        sets: usize,
        /// The picture's size, when it isn't 400 by 215.
        image: Option<(u32, u32)>,
    }

    /// A renderer double presenting a 400 x 215 picture, recording the detail layer.
    struct DetailRecorder(Arc<Mutex<Seen>>);

    impl blaze_render::Renderer for DetailRecorder {
        fn resize(&mut self, _: u32, _: u32) {}
        fn set_image(
            &mut self,
            _: &[u8],
            _: u32,
            _: u32,
            _: blaze_render::ColorTransform,
            _: bool,
            _: f32,
        ) {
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
            self.0.lock().unwrap().detail = None; // like the real renderer
            true
        }
        fn surface_size(&self) -> (u32, u32) {
            (400, 400)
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
            self.0.lock().unwrap().image.unwrap_or((400, 215))
        }
        fn set_edr_headroom(&mut self, _: f32) {}
        fn hdr_surface_wants_edr(&self) -> Option<bool> {
            None
        }
        fn poll(&self) {}
        fn render(&mut self) -> Result<bool, blaze_render::RenderError> {
            Ok(true)
        }
        fn set_detail(
            &mut self,
            rgba: &[u8],
            w: u32,
            h: u32,
            uv: [f32; 4],
            base: (u32, u32),
        ) -> bool {
            let mut s = self.0.lock().unwrap();
            assert_eq!(base, s.image.unwrap_or((400, 215)));
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            s.detail = Some((uv, (w, h)));
            s.sets += 1;
            true
        }
        fn clear_detail(&mut self) {
            self.0.lock().unwrap().detail = None;
        }
        fn detail_shown(&self) -> Option<[f32; 4]> {
            self.0.lock().unwrap().detail.map(|d| d.0)
        }
    }

    /// An in-memory folder: a DXF plate (40 x 20, a hole) and a photo.
    struct Mem;

    const NAMES: [&str; 3] = ["plate.dxf", "photo.jpg", "piece.ans"];

    fn plate() -> Vec<u8> {
        let pairs = [
            (0, "SECTION"),
            (2, "ENTITIES"),
            (0, "LWPOLYLINE"),
            (90, "4"),
            (70, "1"),
            (10, "0"),
            (20, "0"),
            (10, "40"),
            (20, "0"),
            (10, "40"),
            (20, "20"),
            (10, "0"),
            (20, "20"),
            (0, "CIRCLE"),
            (10, "20"),
            (20, "10"),
            (40, "5"),
            (0, "ENDSEC"),
            (0, "EOF"),
        ];
        pairs
            .iter()
            .map(|(c, v)| format!("{c}\n{v}\n"))
            .collect::<String>()
            .into_bytes()
    }

    /// A piece of scene art of 200 rows: long in any window.
    fn piece() -> Vec<u8> {
        let mut file = b"\x1b[1;33;44m scene \x1b[0m\r\n\xdb\xb0\xb1\xb2\x1b[200;80Hx".to_vec();
        file.push(0x1A);
        let record = blaze_decode::blaze_ansi::sauce::record(1, 1, [80, 200], 0b10010, "");
        file.extend(record);
        file
    }

    impl ItemSource for Mem {
        fn len(&self) -> usize {
            NAMES.len()
        }
        fn name(&self, i: usize) -> &str {
            NAMES.get(i).copied().unwrap_or("")
        }
        fn bytes(&self, i: usize) -> std::io::Result<Vec<u8>> {
            match i {
                0 => Ok(plate()),
                1 => Ok(vec![0xFF, 0xD8]),
                2 => Ok(piece()),
                _ => Err(std::io::Error::new(std::io::ErrorKind::NotFound, "oob")),
            }
        }
    }

    fn core_on(item: usize) -> (AppCore, Arc<Mutex<Seen>>) {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let mut core = test_core();
        core.source = Arc::new(Mem);
        core.renderer = Some(Box::new(DetailRecorder(Arc::clone(&seen))));
        core.displayed_item = Some(item);
        core.fit = Some(blaze_decode::FitBox {
            max_width: 400,
            max_height: 400,
        });
        (core, seen)
    }

    /// Pump until a redraw lands (the worker is a real thread).
    fn until_shown(core: &mut AppCore, seen: &Arc<Mutex<Seen>>, sets: usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while seen.lock().unwrap().sets < sets {
            assert!(Instant::now() < deadline, "no redraw landed");
            std::thread::sleep(Duration::from_millis(2));
            core.pump_vector_detail();
        }
    }

    /// When something else has been on screen in between and the picture comes back with the
    /// same view, it's redrawn sharp again. After a long piece of scene art was played, its
    /// still picture came back as wide as the window and stayed soft: the view was the one
    /// that had been asked for before, so nobody asked again (seen in the test Mac,
    /// 2027-01-01).
    #[test]
    fn a_view_that_comes_back_is_redrawn_again() {
        let (mut core, seen) = core_on(0);
        core.view.zoom = 4.0;
        core.pump_vector_detail();
        core.now += SETTLE;
        core.pump_vector_detail();
        until_shown(&mut core, &seen, 1);
        // Something else is up: another item on its way stands for it here.
        core.target_item = Some(1);
        core.pump_vector_detail();
        assert!(core.vector_detail.shown.is_none());
        assert!(seen.lock().unwrap().detail.is_none());
        // Back, with the very same view.
        core.target_item = Some(0);
        core.pump_vector_detail();
        core.now += SETTLE;
        core.pump_vector_detail();
        assert!(core.vector_detail.in_flight.is_some(), "asked again");
        until_shown(&mut core, &seen, 2);
        assert!(core.vector_detail.shown.is_some());
    }

    /// Scene art has no vectors, but it's drawn from its cells at any size, so a zoomed piece is
    /// redrawn sharp the same way (task #173).
    #[test]
    fn a_zoomed_piece_of_scene_art_is_redrawn_sharp_too() {
        let (mut core, seen) = core_on(2);
        let t0 = core.now;
        core.pump_vector_detail();
        assert!(core.vector_detail.in_flight.is_none(), "at its fit");
        core.view.zoom = 4.0;
        core.now = t0 + Duration::from_millis(10);
        core.pump_vector_detail();
        core.now += SETTLE;
        core.pump_vector_detail();
        assert!(core.vector_detail.in_flight.is_some(), "settled: asked");
        until_shown(&mut core, &seen, 1);
        let (uv, out) = seen.lock().unwrap().detail.expect("shown");
        assert!(uv[2] - uv[0] < 0.4, "{uv:?}");
        assert!(out.0 >= 400, "screen resolution: {out:?}");
        // Without the switch it's no piece of scene art, and nothing is asked for.
        let _off = crate::text_file::force(false);
        let (mut core, _seen) = core_on(2);
        core.view.zoom = 4.0;
        core.pump_vector_detail();
        core.now += SETTLE;
        core.pump_vector_detail();
        assert!(core.vector_detail.in_flight.is_none());
    }

    /// A long piece comes on screen many times magnified, at the window's width. Its sharp
    /// redraw is asked for at once, without waiting for the view to hold still, and reaches
    /// well past the window up and down.
    #[test]
    fn a_long_piece_is_redrawn_sharp_at_once() {
        let (mut core, seen) = core_on(2);
        let img = blaze_decode::decode_named_bytes("piece.ans", &piece(), core.fit, false).unwrap();
        // 640 by 3,200 fitted into 400 by 400: a strip of 80 by 400.
        assert_eq!((img.width, img.height), (80, 400));
        seen.lock().unwrap().image = Some((img.width, img.height));
        let meta = crate::engine::meta_for(core.source.as_ref(), 2, Path::new(""), &img);
        core.meta_cache.insert(2, meta);
        core.view_for(2);
        assert!(core.long_art_on_screen());
        core.pump_vector_detail();
        assert!(core.vector_detail.in_flight.is_some(), "asked at once");
        until_shown(&mut core, &seen, 1);
        let (uv, out) = seen.lock().unwrap().detail.expect("shown");
        // From its top: the window is an eighth of it, and three quarters of one more below.
        assert_eq!(uv[1], 0.0);
        assert!((uv[3] - 1.75 / 5.0).abs() < 0.01, "{uv:?}");
        assert_eq!(out.0, 400, "at the window's width: {out:?}");
        // Scrolled, it waits for the view to hold still like any other.
        core.view.pan[1] -= 200.0;
        core.pump_vector_detail();
        assert!(core.vector_detail.in_flight.is_none(), "settling");
    }

    #[test]
    fn a_zoomed_drawing_is_redrawn_sharp_once_the_view_settles() {
        let (mut core, seen) = core_on(0);
        let t0 = core.now;
        core.pump_vector_detail();
        assert!(
            core.vector_detail.in_flight.is_none(),
            "at its fit: nothing to redraw"
        );

        core.view.zoom = 4.0;
        core.now = t0 + Duration::from_millis(10);
        core.pump_vector_detail();
        core.now = t0 + Duration::from_millis(60);
        core.pump_vector_detail();
        assert!(core.vector_detail.in_flight.is_none(), "still settling");
        let wake = core
            .vector_detail_wake(core.now)
            .expect("wakes for the settle");
        assert_eq!(wake, t0 + Duration::from_millis(10) + SETTLE);

        core.now = wake;
        core.pump_vector_detail();
        assert!(core.vector_detail.in_flight.is_some(), "settled: asked");
        until_shown(&mut core, &seen, 1);
        let (uv, out) = seen.lock().unwrap().detail.expect("shown");
        // Centred and four times magnified: about a quarter of the width, at screen size.
        assert!(((uv[0] + uv[2]) / 2.0 - 0.5).abs() < 0.01, "{uv:?}");
        assert!(uv[2] - uv[0] < 0.4, "{uv:?}");
        assert!(out.0 >= 400, "screen resolution: {out:?}");
        assert!(core.vector_detail.shown.is_some());

        // Holding still asks nothing more.
        core.now += Duration::from_secs(1);
        core.pump_vector_detail();
        assert!(core.vector_detail.in_flight.is_none());

        // Back to the fit: the redraw is freed.
        core.view.zoom = 1.0;
        core.now += Duration::from_millis(10);
        core.pump_vector_detail();
        core.now += SETTLE;
        core.pump_vector_detail();
        assert!(seen.lock().unwrap().detail.is_none());
        assert!(core.vector_detail.shown.is_none());
    }

    #[test]
    fn a_redraw_the_renderer_dropped_is_asked_for_again() {
        let (mut core, seen) = core_on(0);
        core.view.zoom = 3.0;
        core.pump_vector_detail();
        core.now += SETTLE;
        core.pump_vector_detail();
        until_shown(&mut core, &seen, 1);
        // Another present (a re-decode landing) replaced the picture under it.
        seen.lock().unwrap().detail = None;
        core.pump_vector_detail();
        assert!(core.vector_detail.shown.is_none());
        core.now += SETTLE;
        core.pump_vector_detail();
        until_shown(&mut core, &seen, 2);
    }

    #[test]
    fn only_vector_pictures_are_redrawn() {
        let (mut core, _seen) = core_on(1);
        core.view.zoom = 4.0;
        core.pump_vector_detail();
        core.now += SETTLE * 2;
        core.pump_vector_detail();
        assert!(core.vector_detail.in_flight.is_none());
        assert!(core.vector_detail.worker.is_none(), "no thread for a photo");
    }

    #[test]
    fn navigating_away_frees_the_redraw() {
        let (mut core, seen) = core_on(0);
        core.view.zoom = 4.0;
        core.pump_vector_detail();
        core.now += SETTLE;
        core.pump_vector_detail();
        until_shown(&mut core, &seen, 1);
        core.displayed_item = Some(1);
        core.pump_vector_detail();
        assert!(seen.lock().unwrap().detail.is_none());
        assert!(core.vector_detail.shown.is_none());
    }
}
