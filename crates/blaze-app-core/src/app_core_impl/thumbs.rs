//! **Thumbnail strip** — the `AppCore` half of [`crate::thumbs`]
//! (task #125; the two-halves rule in `docs/where-code-goes.md`).
//!
//! `thumbs.rs` owns the cache and layout; this file holds the `impl AppCore` methods that
//! show/hide the strip, jump from a click, and capture a decoded frame into the cache.
//!
//! ⚠ `thumbs_capture` is `pub(super)` because `drain_results` calls it from the middle of
//! the residency engine, which stays in the parent. That coupling is real, not an artefact
//! of the split.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;

impl AppCore {
    /// Whether the Thumbnails strip is the visible left-pane content (task #83).
    pub fn thumbs_visible(&self) -> bool {
        self.folder_tree_open
            && self.left_tab == crate::overlay::LeftTab::Thumbnails
            && !self.panels.hidden
    }

    /// The left pane's tab on screen, if the pane is.
    pub(super) fn left_pane_visible(&self) -> Option<crate::overlay::LeftTab> {
        let visible = self.panels.tree_visible(self.folder_tree_open);
        visible.then_some(self.left_tab)
    }

    /// `Shift+T` (task #83) — the Inspector's per-tab semantics for the left
    /// pane's Thumbnails tab: open the pane on it, switch to it if Folders is
    /// showing, close the pane if it's already showing. While Tab-hidden:
    /// reveal + show, never close (the reveal rule).
    pub fn toggle_thumbnails(&mut self) {
        self.pdf_pane_restore = None; // An explicit choice inside a PDF wins on exit.
        use crate::overlay::LeftTab;
        if !self.native_thumbs {
            return; // no strip presenter on this shell yet (winit: task #83 phase 7)
        }
        if self.panels.reveal() {
            self.folder_tree_open = true;
            self.left_tab = LeftTab::Thumbnails;
            self.on_thumbs_opened();
            return;
        }
        if self.folder_tree_open && self.left_tab == LeftTab::Thumbnails {
            self.folder_tree_open = false;
            self.hide_folder_tree();
            self.emit_panels_changed();
            return;
        }
        self.folder_tree_open = true;
        self.left_tab = LeftTab::Thumbnails;
        // The HUD/native tree yields the pane; its bitmaps clear here (the strip
        // is the pane's content now).
        self.hide_folder_tree_visuals_for_tab_switch();
        self.on_thumbs_opened();
    }

    /// Clear the drawn tree's visuals without closing the pane (a tab switch to
    /// Thumbnails): the CPU tree quad / panel state drops; `folder_tree_open`
    /// stays true because the pane is still open — on the Thumbnails tab.
    /// Go on filling the strip while a tile in view is missing. While someone moves through the
    /// photos, each step makes a plan anyway.
    pub(super) fn fill_the_strip(&mut self) {
        if !self.thumbs_visible() || self.held_nav().is_some() {
            return;
        }
        let failed = &self.failed;
        let len = self.playlist.len();
        let idle = !self.thumbs.working() && !self.pool.has_work();
        if self.thumbs.plan_again(len, idle, |i| failed.contains(&i)) {
            self.request_prefetch();
        }
    }

    pub(super) fn hide_folder_tree_visuals_for_tab_switch(&mut self) {
        let was_open = self.folder_tree_open;
        self.hide_folder_tree();
        self.folder_tree_open = was_open;
    }

    /// First-open / re-open bookkeeping for the strip (task #83): enable capture
    /// (the T0 byproduct hook costs nothing until this), land the follow scroll
    /// on the current item, and kick fills.
    pub(super) fn on_thumbs_opened(&mut self) {
        self.thumbs.enable();
        if let Some(cur) = self.playlist.current() {
            if let Some(cmd) = self.thumbs.follow.panel_opened(cur) {
                self.thumbs.pending_scroll = Some(cmd);
            }
        }
        self.request_prefetch();
        self.emit_panels_changed();
    }

    /// A strip click (task #83): absolute jump + the instant thumb-preview
    /// present for cold targets — preview-first applied to jumps. The cached
    /// thumb rides the normal synthetic-outcome upload path (the macOS
    /// archive-poster pattern): it lands as a resident *preview*, presents, and
    /// the real decode — queued at top priority by `request_prefetch` — upgrades
    /// it in place. No flash of black, no wait, and the ring is never evicted
    /// out-of-policy (the target legitimately owns a slot now).
    pub fn thumb_jump(&mut self, item: usize) {
        // A photo that was deleted a moment ago leaves the deck first, and the ones after it move up. The one that was
        // clicked is still the one that's meant.
        let meant =
            (self.pending_delete.is_some() && item < self.source.len()).then(|| self.item_id(item));
        self.flush_pending_delete();
        let item = match meant {
            Some(id) => (0..self.source.len()).find(|&i| self.item_id(i) == id),
            None => Some(item).filter(|&i| i < self.source.len()),
        };
        let Some(item) = item else {
            return;
        };
        let plays_on = self.folder_plays();
        // Also when it's on screen and another one was on its way.
        let left = self.target_item.is_some_and(|t| t != item);
        let moves = self.displayed_item != Some(item) || left;
        if moves {
            self.stop_playback();
            self.leave_the_end();
            self.playlist.jump_to(item);
            if self.join_new(None) || self.close_gaps(Nav::Forward) {
                return;
            }
            self.target_item = self.playlist.current();
            if !self.try_present_target() {
                if let Some(e) = self.thumbs.cache.get(item) {
                    let img = blaze_decode::DecodedImage {
                        width: e.w,
                        height: e.h,
                        orig_width: e.payload.orig_w,
                        orig_height: e.payload.orig_h,
                        codec: e.payload.codec,
                        format: blaze_decode::PixelFormat::Rgba8,
                        pixels: e.payload.rgba.clone(),
                        is_preview: true,
                        color: blaze_decode::ColorTransform::srgb(),
                        peak: 1.0,
                        animated: None,
                        pages: e.payload.pages,
                        model: None,
                        recovered: None,
                        taken: None,
                        facts: None,
                        song: None,
                        karaoke: false,
                    };
                    let rep_kind = self.display_kind();
                    self.pending_uploads
                        .push(crate::decode_pool::Outcome::synthetic(
                            item,
                            self.epoch,
                            self.content_gen,
                            rep_kind,
                            Ok(img),
                        ));
                    // A click is a discrete pointer action, not the keypress
                    // frame: a <=1 MiB upload lands now (plan §4).
                    self.drain_results();
                }
            }
            self.request_prefetch();
        }
        if let Some(cmd) = self.thumbs.follow.jump(item) {
            self.thumbs.pending_scroll = Some(cmd);
        }
        if moves && plays_on {
            self.play_song_here();
        }
        self.emit_panels_changed();
    }

    /// Whether the strip has the system's icon for it: a text, and a book until its cover is there.
    pub fn thumb_is_an_icon(&self, item: usize) -> bool {
        let source = self.source.as_ref();
        let text = matches!(
            crate::video::small_kind(source, item),
            crate::video::LibraryItemKind::Text(_)
        );
        text && !(crate::video::is_book(source, item) && self.thumbs.cache.get(item).is_some())
    }

    /// The pool has made a picture for the strip, or has none. `away`: because the file is only in the cloud.
    pub(super) fn small_picture_came(
        &mut self,
        item: usize,
        img: Option<blaze_decode::DecodedImage>,
        away: bool,
    ) {
        match img {
            Some(img) => {
                self.retry_recover(item);
                self.thumbs.offer_tile(item, img);
            }
            // A failed thumb fill gates the strip — with ONE bounded
            // demand-re-entry second chance (phase 4).
            None => {
                // One that's in the cloud is asked about again whenever it comes back into view. That reads nothing.
                if away {
                    self.retry.recover(item);
                    self.thumbs.away.insert(item);
                }
                self.retry_fail(item);
                self.thumbs.failed.insert(item);
            }
        }
    }

    /// T0 capture (task #83): the ring upload just finished with this outcome's
    /// CPU buffer — hand it to the derive thread instead of dropping it. O(1)
    /// (a bounded `try_send`); a no-op until the strip is first opened.
    pub(super) fn thumbs_capture(&mut self, o: crate::decode_pool::Outcome) {
        if o.key.purpose != crate::decode_pool::Purpose::Display {
            return;
        }
        let item = o.key.item;
        // Its source is on the screen, and its small picture is made from the file.
        if crate::text_file::drawing::source_of(self.source.name(item)).is_some() {
            return;
        }
        // A book's is its cover, and on the screen it's a clear pixel under the page.
        if crate::video::is_book(self.source.as_ref(), item) {
            return;
        }
        // A VIDEO's displayed image IS its poster — the product of a multi-second scored
        // walk (300–1600 ms over SMB). Retain it even when the strip has never been opened,
        // exactly like the Windows selection path does (`land_selection_tile`): the walk is
        // already paid for, so discarding the tile is pure waste, and refilling it later
        // costs another whole walk at the bottom of the priority list. That is the "open the
        // strip and wait" report, and on the platforms with no #114 selection pipeline
        // (macOS, Linux) this hook is the ONLY thing that can retain a poster tile.
        //
        // The asymmetry vs photos is deliberate and is the whole reason `enabled` exists:
        // a photo thumb is a cheap local re-decode, so paying a derive for every displayed
        // photo would put one on every frame of a blaze. A video thumb is a network walk.
        // `enable_capture()` (not `enable()`) keeps fill planning + the photo byproduct
        // derive gated on the panel actually being opened.
        let is_video = matches!(
            crate::video::item_kind(self.source.as_ref(), item),
            crate::video::LibraryItemKind::Video(_)
        );
        if is_video {
            self.thumbs.enable_capture();
        } else if !self.thumbs.enabled {
            return;
        }
        if let Some(img) = o.into_image() {
            self.thumbs.offer(item, img);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{
        five_photos, photos_named, poster_payload, test_core,
    };

    /// A thumbnail clicked in the moment after a delete, while the deleted photo is still shown on its way out: the
    /// photo that was clicked comes up, and not the one after it.
    #[test]
    fn a_click_right_after_a_delete_goes_to_the_photo_that_was_clicked() {
        for (clicked, comes) in [(3, "d.jpg"), (0, "a.jpg"), (1, "c.jpg")] {
            let mut core = test_core();
            core.persist_prefs = false;
            core.rebuild_playlist(five_photos(), PathBuf::from("photos"), None, false, 1);
            core.target_item = core.displayed_item;
            core.pending_delete = Some((core.now + Duration::from_secs(1), 1));
            core.thumb_jump(clicked);
            let at = core.playlist.current().unwrap();
            // The deleted one itself is gone: the next one is shown, as without the click.
            assert_eq!(core.source.name(at), comes, "clicked {clicked}");
            assert_eq!(core.source.len(), 4);
        }
    }

    /// A poster walk cuts its thumb whether or not the strip was ever opened, and
    /// that tile must be KEPT. Discarding it was the "open the thumbnail panel late
    /// and wait 30+ seconds" report: every tile thrown away before the first open
    /// came back as a replay decode (~273 ms over SMB) at the bottom of the priority
    /// list, when we had already decoded and paid for it.
    ///
    /// The other half is just as load-bearing: retaining must NOT unlock the strip's
    /// own scheduled work. `enabled` gates thumb-fill planning and the T0 photo
    /// byproduct derive — flipping that here would make every displayed photo in a
    /// folder containing one video pay a derive on every frame of a blaze, which is
    /// the cost the gate exists to avoid.
    #[test]
    fn a_selection_tile_is_retained_before_the_strip_is_ever_opened() {
        let mut core = test_core();
        core.source = photos_named(&["clip.mkv"]);
        core.playlist = Playlist::new(1, 0);
        core.fit = Some(FitBox {
            max_width: 800,
            max_height: 600,
        });
        core.targets = vec![0];
        core.ring = ResidentRing::new(4);
        core.poster_sel.reset(core.content_gen);
        core.poster_sel
            .want(0, crate::poster_select::Demand::Display);
        core.pending_uploads.push(Outcome::synthetic_selection(
            0,
            core.content_gen,
            core.epoch,
            core.decode_fit(),
            Ok(poster_payload(0, (800, 450))),
        ));
        // The strip has NEVER been opened — the state a fresh session is in while
        // the ring prefetches posters.
        assert!(!core.thumbs.enabled);
        assert!(!core.thumbs.capture);
        assert!(!core.thumbs_visible());

        core.drain_results();

        assert_eq!(
            core.thumbs.cache.tier(0),
            Some(blaze_core::ThumbTier::Full),
            "the tile the walk already cut is retained, not discarded — opening the \
             strip later must be a rebind, never a re-decode"
        );
        assert!(core.thumbs.capture, "retention is live");
        assert!(
            !core.thumbs.enabled,
            "retaining a free tile must NOT unlock the strip's scheduled work — \
             `enabled` still means 'the user opened the panel'"
        );
        assert!(!core.thumbs_visible(), "and the strip is still closed");
    }

    /// An HDR poster's tile arrives as 16-bit half floats. The strip's store is RGBA8 and
    /// both shells upload it as such, so storing the raw bytes crashed egui (`Shift+T` in a
    /// folder of HDR movies). Whatever the walk hands over, the store gets 4 bytes a pixel.
    #[test]
    fn an_hdr_selection_tile_is_tone_mapped_before_it_is_stored() {
        let mut core = test_core();
        core.source = photos_named(&["hdr.mkv"]);
        core.playlist = Playlist::new(1, 0);
        core.fit = Some(FitBox {
            max_width: 800,
            max_height: 600,
        });
        core.targets = vec![0];
        core.ring = ResidentRing::new(4);
        core.poster_sel.reset(core.content_gen);
        core.poster_sel
            .want(0, crate::poster_select::Demand::Display);
        let mut sel = poster_payload(0, (800, 450));
        let tile = sel.thumb_img.as_mut().unwrap();
        tile.format = blaze_decode::PixelFormat::Rgba16F;
        tile.pixels = half_grey(tile.width, tile.height);
        tile.peak = 4.0;
        core.pending_uploads.push(Outcome::synthetic_selection(
            0,
            core.content_gen,
            core.epoch,
            core.decode_fit(),
            Ok(sel),
        ));
        core.drain_results();
        let t0 = std::time::Instant::now();
        while core.thumbs.cache.get(0).is_none() {
            assert!(t0.elapsed() < Duration::from_secs(5), "the tile lands");
            std::thread::sleep(Duration::from_millis(5));
            core.thumbs.poll(0);
        }
        let e = core.thumbs.cache.get(0).unwrap();
        // The walk's own tile or one derived from the displayed poster, whichever lands.
        assert_eq!(e.payload.rgba.len(), (e.w * e.h * 4) as usize);
        assert_eq!(e.bytes, e.w as u64 * e.h as u64 * 4);
        assert_eq!(e.payload.orig_w, 3840, "true source size kept");
    }

    /// The worker half of the same fix: the tile leaves the walk as RGBA8, so it lands the
    /// same tick as its poster. The poster itself stays HDR.
    #[test]
    fn an_hdr_walks_tile_leaves_the_worker_as_rgba8() {
        let mut sel = poster_payload(0, (320, 180));
        for img in [&mut sel.fit_img, &mut sel.thumb_img] {
            let img = img.as_mut().unwrap();
            img.format = blaze_decode::PixelFormat::Rgba16F;
            img.pixels = half_grey(img.width, img.height);
            img.peak = 4.0;
        }
        let sel = crate::engine::bake_hdr_tile(sel);
        let tile = sel.thumb_img.expect("still has a tile");
        assert_eq!(tile.format, blaze_decode::PixelFormat::Rgba8);
        assert_eq!((tile.width, tile.height), (64, 36));
        assert_eq!(tile.pixels.len(), 64 * 36 * 4);
        assert!(tile.pixels[0] > 64 && tile.pixels[3] == 255, "tone-mapped");
        assert_eq!(tile.orig_width, 3840);
        assert_eq!(
            sel.fit_img.unwrap().format,
            blaze_decode::PixelFormat::Rgba16F
        );
    }

    /// `w`×`h` scene-linear mid-grey pixels, RGBA half floats.
    fn half_grey(w: u32, h: u32) -> Vec<u8> {
        // 0.5 and 1.0 as IEEE half floats, little-endian.
        [0x00, 0x38, 0x00, 0x38, 0x00, 0x38, 0x00, 0x3c].repeat((w * h) as usize)
    }

    /// A movie must never be walked TWICE in one pass — once for the display poster and
    /// again for its thumbnail tile.
    ///
    /// On Windows the #114 selection unions the two demands into one job. Off Windows there
    /// is no selection, and the only guard (`pending_items`) is built from `pending_uploads`
    /// — decodes that have already RETURNED. A display poster walk still *in flight* is
    /// invisible to it, so the thumb tier scheduled a second concurrent walk of the same
    /// film. Since `thumbs_capture` now retains a video's displayed image as its tile, that
    /// second walk produces nothing the first one wasn't already going to produce: it is
    /// pure duplicated network work, competing for the very workers the first walk needs.
    #[test]
    fn a_video_is_never_walked_twice_in_one_pass_for_display_and_thumb() {
        let mut core = thumb_test_core();
        core.source = photos_named(&["film0.mkv", "film1.mkv", "film2.mkv"]);
        core.playlist = Playlist::new(3, 0).with_cursor(0);
        core.fit = Some(FitBox {
            max_width: 100,
            max_height: 100,
        });
        // Viewport BEFORE the toggle: `toggle_thumbnails` itself calls `request_prefetch`,
        // and `pool.enqueued()` is cumulative — setting it afterward would mix two planning
        // passes into one assertion.
        core.thumbs.viewport = Some(((0, 2), (0, 2)));
        core.toggle_thumbnails();

        let log = core.pool.enqueued();
        for item in 0..3 {
            let display = log
                .iter()
                .any(|&(i, p, _)| i == item && p == crate::decode_pool::Purpose::Display);
            let thumb = log
                .iter()
                .any(|&(i, p, _)| i == item && p == crate::decode_pool::Purpose::Thumb);
            assert!(
                !(display && thumb),
                "item {item} got BOTH a display and a thumb walk in one pass — \
                 the display poster already becomes the tile; log: {log:?}"
            );
        }
    }

    /// …but a film with NO display want still gets its own thumb walk. The suppression above
    /// must key on "a display walk is coming", never on "it is a video" — otherwise films
    /// outside the display window (the strip's warm range is far wider) would never fill.
    #[test]
    fn a_video_outside_the_display_window_still_gets_its_own_thumb_walk() {
        let mut core = thumb_test_core();
        let names: Vec<String> = (0..40).map(|i| format!("film{i}.mkv")).collect();
        let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        core.source = photos_named(&refs);
        core.playlist = Playlist::new(40, 0).with_cursor(0);
        core.fit = Some(FitBox {
            max_width: 100,
            max_height: 100,
        });
        core.thumbs.viewport = Some(((0, 39), (0, 39)));
        core.toggle_thumbnails();

        let log = core.pool.enqueued();
        // Accept either purpose: off Windows a far film is a `Thumb` fill, while the
        // selection platform routes the same demand through `PosterSelect`. Asserting
        // `Thumb` alone would pass here and fail on Windows, where this crate also builds.
        let far_thumb_work = log
            .iter()
            .filter(|&&(i, p, _)| {
                i > 8
                    && matches!(
                        p,
                        crate::decode_pool::Purpose::Thumb
                            | crate::decode_pool::Purpose::PosterSelect
                    )
            })
            .count();
        assert!(
            far_thumb_work > 0,
            "films beyond the display window must still be walked for a tile; log: {log:?}"
        );
    }

    fn thumb_test_core() -> AppCore {
        let mut core = test_core();
        core.native_thumbs = true; // headless default is false (no presenter)
        core.source = five_photos();
        core.playlist = Playlist::new(5, 0);
        core.ring = ResidentRing::new(4);
        core
    }

    fn tiny_thumb(w: u32, h: u32) -> crate::thumbs::ThumbPixels {
        crate::thumbs::ThumbPixels {
            rgba: vec![200; (w * h * 4) as usize],
            pages: None,
            orig_w: 4000,
            orig_h: 3000,
            codec: "JPEG",
        }
    }

    #[test]
    fn shift_t_and_shift_f_share_the_left_pane_with_tab_semantics() {
        let mut core = thumb_test_core();
        assert!(!core.thumbs_visible());
        // Shift+T opens the pane on Thumbnails and enables capture.
        core.toggle_thumbnails();
        assert!(core.thumbs_visible());
        assert!(core.folder_tree_open);
        assert!(core.thumbs.enabled);
        assert_eq!(core.left_tab, crate::overlay::LeftTab::Thumbnails);
        // Shift+F switches tabs — the pane stays open.
        core.toggle_folder_tree();
        assert!(!core.thumbs_visible());
        assert!(core.folder_tree_open);
        assert_eq!(core.left_tab, crate::overlay::LeftTab::Folders);
        // Shift+T switches back.
        core.toggle_thumbnails();
        assert!(core.thumbs_visible());
        // Shift+T on the showing tab closes the pane.
        core.toggle_thumbnails();
        assert!(!core.folder_tree_open);
        assert!(!core.thumbs_visible());
        // Capture stays enabled after close (accumulates for the reopen).
        assert!(core.thumbs.enabled);
    }

    #[test]
    fn opening_thumbnails_lands_a_follow_scroll_on_current() {
        let mut core = thumb_test_core();
        core.playlist.jump_to(3);
        core.toggle_thumbnails();
        let cmd = core.thumbs.pending_scroll.expect("open scrolls to current");
        assert_eq!(cmd.item, 3);
    }

    #[test]
    fn thumb_jump_presents_the_cached_thumb_instantly_as_a_preview() {
        let mut core = thumb_test_core();
        core.toggle_thumbnails();
        // A cached thumb for a cold (non-resident) item…
        let demand = core.thumbs.demand(0);
        core.thumbs.cache.insert(
            3,
            blaze_core::ThumbTier::Full,
            12,
            8,
            12 * 8 * 4,
            tiny_thumb(12, 8),
            &demand,
        );
        core.thumb_jump(3);
        // …presents NOW as a resident preview (the synthetic-outcome path).
        assert_eq!(core.displayed_item, Some(3), "no wait, no black flash");
        assert!(
            core.preview_resident.contains(&3),
            "lands as a preview so the real decode upgrades in place"
        );
        // The info panel sees the TRUE source facts, not the thumb's size.
        assert_eq!(
            core.meta_cache.get(&3).map(|m| (m.w, m.h)),
            Some((4000, 3000))
        );
        // Follow re-engaged onto the click target.
        assert_eq!(core.thumbs.pending_scroll.map(|c| c.item), Some(3));
    }

    #[test]
    fn thumb_jump_without_a_cached_thumb_still_jumps() {
        let mut core = thumb_test_core();
        core.toggle_thumbnails();
        core.thumb_jump(2);
        assert_eq!(core.playlist.current(), Some(2));
        assert_eq!(core.target_item, Some(2));
        assert_eq!(core.displayed_item, None, "cold: waits for the decode");
    }

    #[test]
    fn display_capture_lands_in_the_thumb_cache_via_the_derive_thread() {
        let mut core = thumb_test_core();
        core.toggle_thumbnails();
        let img = blaze_decode::DecodedImage {
            width: 128,
            height: 64,
            orig_width: 128,
            orig_height: 64,
            codec: "PNG",
            format: blaze_decode::PixelFormat::Rgba8,
            pixels: vec![7; 128 * 64 * 4],
            is_preview: false,
            color: blaze_decode::ColorTransform::srgb(),
            peak: 1.0,
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            facts: None,
            song: None,
            karaoke: false,
        };
        core.thumbs_capture(Outcome::synthetic(
            2,
            core.epoch,
            core.content_gen,
            blaze_core::RepKind::Fit,
            Ok(img),
        ));
        assert!(
            core.thumbs.working(),
            "derive in flight keeps the pump awake"
        );
        for _ in 0..200 {
            if core.thumbs.poll(0) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let e = core.thumbs.cache.get(2).expect("captured");
        assert_eq!((e.w, e.h), (128, 64));
        assert_eq!(e.tier, blaze_core::ThumbTier::Full);
    }

    /// A displayed image, for the capture hook.
    fn captured_img(w: u32, h: u32) -> blaze_decode::DecodedImage {
        blaze_decode::DecodedImage {
            width: w,
            height: h,
            orig_width: w,
            orig_height: h,
            codec: "H.264",
            format: blaze_decode::PixelFormat::Rgba8,
            pixels: vec![7; (w * h * 4) as usize],
            is_preview: false,
            color: blaze_decode::ColorTransform::srgb(),
            peak: 1.0,
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            facts: None,
            song: None,
            karaoke: false,
        }
    }

    /// A video's poster is retained even though the strip was NEVER opened.
    ///
    /// On macOS/Linux there is no #114 selection pipeline, so this hook is the only thing
    /// that can keep a poster tile at all. Before this, browsing a movie folder with the
    /// strip closed threw away every poster it walked for, and opening the strip re-walked
    /// all of them from scratch at the bottom of the priority list.
    #[test]
    fn a_videos_poster_is_captured_even_with_the_strip_never_opened() {
        let mut core = thumb_test_core();
        core.source = photos_named(&["a.jpg", "film.mkv", "c.jpg"]);
        core.playlist = Playlist::new(3, 0);
        assert!(!core.thumbs.enabled, "the strip was never opened");
        assert!(!core.thumbs.capture);

        core.thumbs_capture(Outcome::synthetic(
            1, // the .mkv
            core.epoch,
            core.content_gen,
            blaze_core::RepKind::Fit,
            Ok(captured_img(128, 64)),
        ));

        assert!(
            core.thumbs.capture,
            "a poster walk we already paid for must turn retention on"
        );
        assert!(
            !core.thumbs.enabled,
            "but the strip's own scheduled work stays gated on an actual panel open"
        );
        for _ in 0..200 {
            if core.thumbs.poll(0) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            core.thumbs.cache.get(1).is_some(),
            "the poster tile is kept"
        );
    }

    /// …and the asymmetry holds: a PHOTO is not captured while the strip is closed.
    ///
    /// This is the guard that makes the video case affordable. A photo thumb is a cheap
    /// local re-decode, so capturing every displayed photo would put a derive on every
    /// frame of a blaze — which is precisely what `thumbs.enabled` exists to prevent.
    /// Deleting this test's guarantee is how a blaze regression gets in.
    #[test]
    fn a_photo_is_not_captured_while_the_strip_is_closed() {
        let mut core = thumb_test_core();
        core.source = photos_named(&["a.jpg", "film.mkv", "c.jpg"]);
        core.playlist = Playlist::new(3, 0);

        core.thumbs_capture(Outcome::synthetic(
            0, // a photo
            core.epoch,
            core.content_gen,
            blaze_core::RepKind::Fit,
            Ok(captured_img(128, 64)),
        ));

        assert!(
            !core.thumbs.capture,
            "a displayed photo must not switch retention on — that is a blaze cost"
        );
        assert!(core.thumbs.cache.get(0).is_none());
    }

    #[test]
    fn deck_rebuild_clears_thumbs_and_bumps_generation() {
        let mut core = thumb_test_core();
        core.toggle_thumbnails();
        let demand = core.thumbs.demand(0);
        core.thumbs.cache.insert(
            1,
            blaze_core::ThumbTier::Full,
            4,
            4,
            64,
            tiny_thumb(4, 4),
            &demand,
        );
        let g0 = core.thumbs.cache.deck_gen();
        core.rebuild_playlist(five_photos(), PathBuf::from("photos"), None, false, 0);
        assert_eq!(core.thumbs.cache.len(), 0, "index-keyed thumbs dropped");
        assert!(core.thumbs.cache.deck_gen() > g0);
    }

    /// Privacy (task #83 / ADR-018): the whole thumbnail machinery — capture,
    /// derive, T1 fill decodes (incl. the EXIF-IFD1 fast path), cache churn —
    /// is RAM-only. A thumbs-enabled session over a real sandbox must create
    /// or modify nothing on disk. (The winit no-trace tests cover the broader
    /// view session; this one exercises exactly the strip's new code paths.)
    #[test]
    fn thumbnail_session_writes_nothing_to_disk() {
        check_thumbnail_session("folder");
    }

    #[test]
    fn zip_thumbnail_session_writes_nothing_to_disk() {
        check_thumbnail_session("zip");
    }

    #[test]
    fn seven_z_thumbnail_session_writes_nothing_to_disk() {
        check_thumbnail_session("7z");
    }

    fn check_thumbnail_session(kind: &str) {
        use sevenz_rust2::{ArchiveEntry, ArchiveWriter};
        use std::fs;
        use std::io::Write;

        fn snapshot(dir: &std::path::Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
            let mut out = Vec::new();
            let mut stack = vec![dir.to_path_buf()];
            while let Some(d) = stack.pop() {
                for e in fs::read_dir(&d).expect("read_dir") {
                    let e = e.expect("entry");
                    let m = e.metadata().expect("meta");
                    if m.is_dir() {
                        stack.push(e.path());
                    } else {
                        out.push((e.path(), m.len(), m.modified().expect("mtime")));
                    }
                }
            }
            out.sort();
            out
        }

        let dir =
            std::env::temp_dir().join(format!("blaze_thumb_notrace_{kind}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir sandbox");
        const IMG: &[u8] = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../blaze-app/icons/blazeviewer.png"
        ));
        let names = ["a.png", "b.png", "sub/c.png"];
        let path = dir.join(format!("album.{kind}"));
        match kind {
            "zip" => {
                let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
                for name in names {
                    zip.start_file(name, zip::write::SimpleFileOptions::default())
                        .unwrap();
                    zip.write_all(IMG).unwrap();
                }
                zip.finish().unwrap();
            }
            "7z" => {
                let mut writer = ArchiveWriter::create(&path).unwrap();
                for name in names {
                    writer
                        .push_archive_entry(ArchiveEntry::new_file(name), Some(IMG))
                        .unwrap();
                }
                writer.finish().unwrap();
            }
            _ => {
                fs::create_dir(dir.join("sub")).unwrap();
                for name in names {
                    fs::write(dir.join(name), IMG).unwrap();
                }
            }
        }
        let before = snapshot(&dir);
        let source: Arc<dyn ItemSource> = match kind {
            "zip" => {
                Arc::new(blaze_source::ZipSource::open(&path, None, |ext| ext == "png").unwrap())
            }
            "7z" => {
                crate::scan::load_seven_z(&path, None, &blaze_source::OpenProgress::new(), 0)
                    .unwrap()
                    .source
            }
            _ => Arc::new(FsSource::new(
                names.iter().map(|name| dir.join(name)).collect(),
            )),
        };
        assert_eq!(source.len(), names.len());
        let mut core = test_core();
        core.native_thumbs = true;
        core.source = source.clone();
        core.playlist = Playlist::new(source.len(), 0);
        core.toggle_thumbnails();
        // T1 fill path — the Thumb-purpose decode entry (EXIF-IFD1 probe, then
        // the fitted decode of the read bytes).
        for i in 0..source.len() {
            let img = crate::engine::decode_item_for(
                source.as_ref(),
                i,
                Some(crate::thumbs::thumb_fit()),
                true,
                crate::decode_pool::Purpose::Thumb,
                &std::sync::atomic::AtomicBool::new(false),
            )
            .expect("thumb fill decode");
            // T0 capture + derive + cache insert.
            core.thumbs_capture(Outcome::synthetic(
                i,
                core.epoch,
                core.content_gen,
                blaze_core::RepKind::Fit,
                Ok(img),
            ));
            for _ in 0..200 {
                if core.thumbs.poll(0) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(core.thumbs.cache.get(i).is_some(), "thumb {i} cached (RAM)");
        }

        drop(core);
        drop(source);
        let after = snapshot(&dir);
        assert_eq!(before, after, "a thumbnail session must touch no files");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn shift_f_from_thumbnails_switches_tab_and_ffi_state() {
        let mut core = thumb_test_core();
        core.native_tree = true; // the mac shell's flags
        core.toggle_thumbnails();
        assert!(core.thumbs_visible());
        core.effects.clear();
        // ⇧F while Thumbnails shows: switch, don't close.
        core.dispatch_action(Action::FolderTree);
        assert_eq!(
            core.left_tab,
            crate::overlay::LeftTab::Folders,
            "tab switched"
        );
        assert!(core.folder_tree_open, "pane stays open");
        assert!(!core.thumbs_visible());
        assert!(core.tree_panel_visible(), "native tree now visible");
        assert!(
            core.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::PanelsChanged)),
            "the shell is re-signalled so both tab bars re-pull"
        );
        // And ⇧T switches back without closing.
        core.effects.clear();
        core.dispatch_action(Action::Thumbnails);
        assert_eq!(core.left_tab, crate::overlay::LeftTab::Thumbnails);
        assert!(core.thumbs_visible());
        assert!(!core.tree_panel_visible());
    }

    /// A screenful of broken photos kept every other cell in view empty: they filled the plan, and
    /// were only then left out.
    #[test]
    fn broken_photos_dont_keep_the_other_cells_empty() {
        let mut core = crate::app_core_impl::test_support::test_core();
        let names: Vec<String> = (0..500).map(|i| format!("p/{i}.jpg")).collect();
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(
            names.iter().map(std::path::PathBuf::from).collect(),
        ));
        core.playlist = blaze_core::Playlist::new(500, 0).with_cursor(0);
        core.thumbs.enable();
        core.folder_tree_open = true;
        core.left_tab = crate::overlay::LeftTab::Thumbnails;
        core.thumbs.viewport = Some(((300, 340), (300, 340)));
        core.thumbs.failed.extend(305..336);
        core.request_prefetch();
        let asked = core.pool.enqueued();
        let tile = |i| {
            asked
                .iter()
                .any(|k| k.0 == i && k.1 == crate::decode_pool::Purpose::Thumb)
        };
        assert!(tile(300) && tile(340), "{asked:?}");
        assert!(!tile(320));
    }

    /// A photo that's only in the cloud has a cloud in the strip and isn't broken. It's asked about again whenever it comes back into view, and has its picture once
    /// somebody has looked at it (task #451).
    #[test]
    fn whats_in_the_cloud_has_a_cloud_until_somebody_looks_at_it() {
        let mut core = thumb_test_core();
        let names = (0..500).map(|i| std::path::PathBuf::from(format!("p/{i}.jpg")));
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(names.collect()));
        core.playlist = blaze_core::Playlist::new(500, 0).with_cursor(499);
        core.thumbs.enable();
        core.folder_tree_open = true;
        core.left_tab = crate::overlay::LeftTab::Thumbnails;
        let away = |core: &AppCore| {
            let t = &core.thumbs;
            (t.away.contains(&1), t.failed.contains(&1))
        };
        for _ in 0..4 {
            // It comes into view, and the pool says where it is.
            core.thumbs.viewport = Some(((1, 1), (1, 1)));
            core.request_prefetch();
            assert_eq!(away(&core), (false, false), "asked about again");
            core.small_picture_came(1, None, true);
            assert_eq!(away(&core), (true, true));
            core.request_prefetch();
            assert_eq!(away(&core), (true, true), "not while it stays in view");
            core.thumbs.viewport = Some(((400, 400), (400, 400)));
            core.request_prefetch();
        }
        core.small_picture_came(1, Some(captured_img(64, 64)), false);
        assert_eq!(away(&core), (false, false));
    }

    /// A finished tile waits in line for the next drain, and a plan can be made before that. How
    /// often depends on the computer's timers: on Windows it was nearly every tile.
    #[test]
    fn a_finished_tile_that_waits_in_line_isnt_ordered_again() {
        let mut core = crate::app_core_impl::test_support::test_core();
        let names = (0..200).map(|i| std::path::PathBuf::from(format!("p/{i}.jpg")));
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(names.collect()));
        core.playlist = blaze_core::Playlist::new(200, 0).with_cursor(0);
        core.thumbs.enable();
        core.folder_tree_open = true;
        core.left_tab = crate::overlay::LeftTab::Thumbnails;
        core.thumbs.viewport = Some(((100, 110), (100, 110)));
        let tile = crate::app_core_impl::test_support::rgba_full(512, 384, 4032, 3024);
        let mut done = crate::decode_pool::Outcome::synthetic(
            105,
            core.epoch,
            core.content_gen,
            blaze_core::RepKind::Fit,
            Ok(tile),
        );
        done.key.purpose = crate::decode_pool::Purpose::Thumb;
        core.pending_uploads.push(done);
        core.request_prefetch();
        let ordered = core.pool.enqueued();
        let tile = |i| {
            ordered
                .iter()
                .any(|k| k.0 == i && k.1 == crate::decode_pool::Purpose::Thumb)
        };
        assert!(tile(104) && tile(106), "{ordered:?}");
        assert!(!tile(105), "{ordered:?}");
    }

    /// Pictures of the photos around the current one wait for the cache, too, and leave the strip less room. What's being decoded for it goes on.
    #[test]
    fn a_tile_thats_under_way_isnt_called_off_for_want_of_room() {
        let mut core = crate::app_core_impl::test_support::test_core();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Mutex::new(wait);
        let tile = crate::app_core_impl::test_support::rgba_full(8, 8, 4032, 3024);
        let its = tile.clone();
        let (pool, results) = crate::decode_pool::DecodePool::new(
            2,
            1 << 30,
            std::sync::Arc::new(move |_, _, _, _, _, _| {
                let _ = wait.lock().unwrap().recv(); // until the test is over
                Ok(its.clone())
            }),
        );
        (core.pool, core.results) = (pool, results);
        let names = (0..200).map(|i| std::path::PathBuf::from(format!("p/{i}.jpg")));
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(names.collect()));
        core.playlist = blaze_core::Playlist::new(200, 0).with_cursor(0);
        core.thumbs.enable();
        core.folder_tree_open = true;
        core.left_tab = crate::overlay::LeftTab::Thumbnails;
        core.thumbs.viewport = Some(((100, 160), (100, 160)));
        core.request_prefetch();
        let ordered = |core: &AppCore| {
            let tiles = |k: &&(usize, _, _)| k.1 == crate::decode_pool::Purpose::Thumb;
            core.pool.enqueued().iter().filter(tiles).count()
        };
        let (first, under_way) = (ordered(&core), core.pool.tiles_under_way());
        assert!(first > 0 && first == under_way);
        core.thumbs.others_wait(0..first - 1, &tile);
        core.request_prefetch();
        assert_eq!(core.pool.tiles_under_way(), under_way, "none is called off");
        assert_eq!(ordered(&core), first, "and no other is ordered");
        drop(go);
    }

    /// Decoding a photo for its tile is the expensive part, so it happens once,
    /// however slowly the strip takes the tiles.
    #[test]
    fn filling_the_strip_decodes_each_photo_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let decodes: std::sync::Arc<Vec<AtomicUsize>> =
            std::sync::Arc::new((0..200).map(|_| AtomicUsize::new(0)).collect());
        let mut core = crate::app_core_impl::test_support::test_core();
        let count = decodes.clone();
        let (pool, results) = crate::decode_pool::DecodePool::new(
            8,
            1 << 30,
            std::sync::Arc::new(move |_, item, _, _, _, _| {
                count[item].fetch_add(1, Ordering::Relaxed);
                Ok(crate::app_core_impl::test_support::rgba_full(
                    512, 384, 4032, 3024,
                ))
            }),
        );
        (core.pool, core.results) = (pool, results);
        let names = (0..200).map(|i| std::path::PathBuf::from(format!("p/{i}.jpg")));
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(names.collect()));
        core.playlist = blaze_core::Playlist::new(200, 0).with_cursor(0);
        core.fit = Some(crate::thumbs::thumb_fit());
        core.thumbs.enable();
        core.folder_tree_open = true;
        core.left_tab = crate::overlay::LeftTab::Thumbnails;
        core.thumbs.viewport = Some(((100, 160), (100, 160)));
        core.request_prefetch();
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while (100..160).any(|i| core.thumbs.cache.get(i).is_none()) {
            assert!(std::time::Instant::now() < end, "the tiles never came");
            core.now += Duration::from_millis(8);
            core.tick();
            // Neither app's panel asks again on its own: the core has to go on by itself.
            core.effects.clear();
            std::thread::sleep(Duration::from_millis(1));
        }
        let twice: Vec<_> = (100..160)
            .map(|i| (i, decodes[i].load(Ordering::Relaxed)))
            .filter(|x| x.1 != 1)
            .collect();
        assert!(twice.is_empty(), "{twice:?}");
    }

    /// A tap on a key gives the photos all the decoders, so the tiles that were ordered are called
    /// off. The strip shows the same photos as before, and nobody else asks for them again.
    #[test]
    fn a_quick_tap_doesnt_leave_the_strip_unfinished() {
        let mut core = crate::app_core_impl::test_support::test_core();
        let names = (0..200).map(|i| std::path::PathBuf::from(format!("p/{i}.jpg")));
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(names.collect()));
        core.playlist = blaze_core::Playlist::new(200, 0).with_cursor(0);
        // Nothing gets done until the end, however fast the computer is.
        let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
        let (inside, shut) = (gate.clone(), gate.lock().unwrap());
        let (pool, results) = crate::decode_pool::DecodePool::new(
            1,
            1 << 30,
            std::sync::Arc::new(move |_, _, _, _, _, _| {
                drop(inside.lock());
                Err(blaze_decode::DecodeError::Unsupported)
            }),
        );
        (core.pool, core.results) = (pool, results);
        core.thumbs.enable();
        core.folder_tree_open = true;
        core.left_tab = crate::overlay::LeftTab::Thumbnails;
        core.thumbs.viewport = Some(((100, 110), (100, 110)));
        core.fill_the_strip();
        let ordered = |core: &AppCore| {
            let all = core.pool.enqueued();
            all.iter().filter(|k| k.0 == 105).count()
        };
        assert_eq!(ordered(&core), 1);
        core.held.insert(crate::BlazeKey::Space, Action::Next);
        core.request_prefetch();
        core.held.clear();
        core.fill_the_strip();
        assert_eq!(ordered(&core), 2, "ordered again");
        drop(shut);
    }

    /// A film's poster is its tile too, so nobody orders another one. When the scaler had no room
    /// for it, someone has to.
    #[test]
    fn a_poster_the_scaler_had_no_room_for_is_ordered_again() {
        let mut core = thumb_test_core();
        core.source = photos_named(&["a.jpg", "film.mkv", "c.jpg", "d.jpg", "e.jpg", "f.jpg"]);
        core.playlist = Playlist::new(6, 0).with_cursor(0);
        core.thumbs.enable();
        core.folder_tree_open = true;
        core.left_tab = crate::overlay::LeftTab::Thumbnails;
        core.thumbs.viewport = Some(((0, 5), (0, 5)));
        core.fill_the_strip();
        // The scaler has begun the first and can't go on, its queue is full, and one more waits.
        let scaler = core.thumbs.scaler.clone();
        let busy = scaler.lock().unwrap();
        for i in [0, 2, 3, 4, 5] {
            core.thumbs.offer_tile(i, captured_img(60, 40));
        }
        while core.thumbs.room() < crate::thumbs::THUMB_MAX_FILL_JOBS - 1 {
            core.thumbs.poll(0);
        }
        core.thumbs_capture(Outcome::synthetic(
            1,
            core.epoch,
            core.content_gen,
            blaze_core::RepKind::Fit,
            Ok(captured_img(128, 64)),
        ));
        assert!(!core.thumbs.pending_now(1), "it was turned away");
        drop(busy);
        while core.thumbs.working() {
            core.thumbs.poll(0);
        }
        let plans = |core: &mut AppCore| core.thumbs.plan_again(6, true, |_| false);
        assert!(
            plans(&mut core),
            "one tile is missing, and nothing is on its way"
        );
        assert!(!plans(&mut core), "said once");
    }
}
