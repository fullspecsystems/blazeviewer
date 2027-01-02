//! **View transform** — fit/fill/1:1, zoom, pan, rotate (task #125).
//!
//! The *parked* half of the performance model: once the user settles on an item, every one of
//! these has the same budget as a blaze frame — interaction → photon within one refresh — and
//! quality is maximum. That is why they are cheap state changes here and why the pixels they
//! need are pre-arranged by the residency engine in the parent, not fetched on demand.
//!
//! ⚠ House rule from #124, worth re-reading before touching any of this: background work may
//! change residency or quality, **never the presented representation**. `rotate` also
//! invalidates the item's cached OCR text and AI description, because the rotated pixels are
//! a different image.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;

impl AppCore {
    /// The saved windowed geometry to restore, but only when enough of it still lands
    /// on one of `monitors` — else `None`, so a window saved on a now-disconnected or
    /// rearranged monitor opens at the default spot instead of off-screen (#1).
    pub fn windowed_restore(
        &self,
        monitors: &[(i32, i32, u32, u32)],
    ) -> Option<settings::WindowGeometry> {
        let g = self.settings.window?;
        settings::geometry_on_screen(
            g,
            monitors,
            settings::MIN_VISIBLE_W,
            settings::MIN_VISIBLE_H,
        )
        .then_some(g)
    }

    /// Step the zoom by `factor` (menu Zoom In/Out — the keyboard zoom is the
    /// continuous hold-to-zoom). Multiplies the current zoom, clamps to the allowed
    /// range, and re-frames. `factor` > 1 zooms in, < 1 zooms out.
    pub fn zoom_step(&mut self, factor: f32) {
        if self.live_model_zoom_quiet(factor) {
            self.draw(); // menu / toolbar zoom on a ready 3D model (task #153)
            return;
        }
        self.view.zoom = (self.view.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        // #124: past 1:1 the fit-sized texture no longer has the pixels; bind the resident
        // full-res Original. After the zoom math, never before (see `reconcile_zoom_rep`).
        self.reconcile_zoom_rep();
        self.push_view();
        self.draw();
    }

    /// A monitor/DPI change re-scaled the window (e.g. dragging from a 1× display to a 2×
    /// Retina one): every CPU-rasterized overlay was baked at the old [`scale_factor`] and is
    /// cached by *content* (which didn't change), so force each to rebuild at the new DPI —
    /// otherwise the overlay text looks soft / wrong-sized on the new monitor. The photo and
    /// the info/EXIF panel are re-decoded / re-shown by the `Resized` → settle path that
    /// follows this event (using the now-updated scale); here we invalidate the per-tick
    /// overlays (the loading pie and the scan card) and the empty-state hint.
    ///
    /// [`scale_factor`]: App::scale_factor
    pub fn rescale_overlays(&mut self) {
        self.pie_pushed = None; // re-rasterize the loading pie at the new scale next tick
        self.chip_sig = None; // re-rasterize the scan card next tick
        if self.overlay_shown {
            self.overlay_item = None; // force the info/EXIF/help panel to re-show next tick
        }
        if self.folder_tree_open {
            self.folder_tree_sig = None; // re-rasterize the folder tree next tick
        }
        if self.source.is_empty() {
            self.show_open_hint(); // re-rasterize the "Press O to open" hint
        }
        self.effects.push(contract::CoreEffect::RequestRender);
    }

    /// A shell can also consume input itself, e.g. over the playback bar.
    pub fn pointer_activity(&mut self) {
        self.cursor_hide_at = None;
        if self.cursor_hidden {
            self.cursor_hidden = false;
            self.refresh_cursor();
        }
    }

    /// One scheduled wake, even for native playback or a long slide. Panels
    /// and the window boundary are hit-tested by the native cursor writer.
    pub(super) fn tick_cursor(&mut self, slideshow_running: bool) -> Option<Instant> {
        let enabled = match self.settings.cursor_auto_hide {
            settings::CursorAutoHide::Always => true,
            // A movie, not a Live Photo's motion (task #216).
            settings::CursorAutoHide::Playback => {
                slideshow_running || (self.video_playing() && !self.live_session_shown())
            }
            settings::CursorAutoHide::Never => false,
        };
        if !enabled
            || self.displayed_item.is_none()
            || self.dragging
            || self.pdf_text.selecting
            || self.waveform_is_held()
            || self.dialog_open
            || self.help_panel_visible()
            || self.export_mode_active()
        {
            self.pointer_activity();
            return None;
        }
        if self.cursor_hidden {
            return None;
        }
        let at = *self
            .cursor_hide_at
            .get_or_insert(self.now + Duration::from_secs(3));
        if self.now < at {
            return Some(at);
        }
        self.cursor_hide_at = None;
        self.cursor_hidden = true;
        self.refresh_cursor();
        None
    }

    /// Reflect the pan affordance in the pointer: a pointing hand over the folder-tree,
    /// a closed hand while dragging, an open hand when the image is pannable, the default arrow
    /// otherwise.
    pub fn refresh_cursor(&mut self) {
        let over_button = self
            .last_cursor
            .is_some_and(|[x, y]| self.folder_tree_hit(x, y).is_some());
        let kind = if self.dragging {
            contract::CursorKind::Grabbing
        } else if let Some(over_waveform) = self.waveform_cursor() {
            over_waveform
        } else if over_button {
            contract::CursorKind::Pointer
        } else if self.cursor_hidden {
            contract::CursorKind::Hidden
        } else if self.pdf_text_cursor() {
            contract::CursorKind::Text
        } else if self.pannable() || self.live_model_ready() {
            contract::CursorKind::Grab
        } else {
            contract::CursorKind::Default
        };
        self.effects.push(contract::CoreEffect::SetCursor(kind));
    }

    /// Zoom by `factor` (>1 in, <1 out) about the cursor — the shared effect for
    /// trackpad pinch and mouse-wheel zoom. Anchors on the last cursor position,
    /// falling back to the screen center before the pointer has moved.
    pub fn zoom_about_cursor(&mut self, factor: f32) {
        if self.live_model_zoom(factor) {
            return; // pinch / wheel over a ready 3D model zooms the model (task #153)
        }
        let Some((iw, ih, sw, sh)) = self.screen_and_image() else {
            return;
        };
        let anchor = self.zoom_anchor();
        self.view.zoom_about(factor, anchor, iw, ih, sw, sh);
        // #124: AFTER `zoom_about` -- it reads the currently bound texture's dims to keep the
        // cursor anchor pinned, so a rebind first would anchor against the wrong dims.
        self.reconcile_zoom_rep();
        self.push_view();
        self.draw();
        // Zooming changes whether the image overflows — update the grab affordance
        // immediately (the pointer may not move after a wheel notch / pinch).
        self.refresh_cursor();
    }

    /// The height of a bar above the picture, in physical pixels, and nothing at the other edges.
    pub fn set_content_top_inset(&mut self, px: u32) {
        self.set_content_insets(Insets::top(px));
    }

    /// What the picture leaves free at the window's edges ([`Insets`]). The next change of the view places it anew. A
    /// no-op before the renderer stands up.
    pub fn set_content_insets(&mut self, mut insets: Insets) {
        insets.bottom += self.text_view.book_bar;
        self.place_content(insets);
    }

    /// What the host has said, without the room for a book's bar.
    pub fn host_insets(&self) -> Insets {
        let mut insets = self.content_insets;
        insets.bottom = insets.bottom.saturating_sub(self.text_view.book_bar);
        insets
    }

    pub(super) fn place_content(&mut self, insets: Insets) {
        self.content_insets = insets;
        if let Some(r) = self.renderer.as_mut() {
            r.set_content_insets(insets);
        }
    }

    /// Where the pointer is in the area that the picture has, or else its middle: what zooming goes about.
    pub(super) fn zoom_anchor(&self) -> [f32; 2] {
        let middle = || {
            let (_, _, w, h) = self.screen_and_image()?;
            Some([w as f32 / 2.0, h as f32 / 2.0])
        };
        let pointer = self.last_cursor.map(|at| self.in_content(at));
        pointer.or_else(middle).unwrap_or_default()
    }

    /// The size of the area that the picture has, with or without one.
    pub(super) fn content_size(&self) -> (f32, f32) {
        let window = (self.viewport.width, self.viewport.height);
        let (w, h) = self.content_insets.content(window.0, window.1);
        (w as f32, h as f32)
    }

    /// A spot of the window in the area that the picture has.
    pub(super) fn in_content(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [left, top] = self.content_insets.origin();
        [x - left, y - top]
    }

    /// Apply a scaling mode (8 = fit, 9 = fill, 0 toggles original ↔ fill). Always
    /// resets zoom/pan back to the mode's natural framing — so tapping a mode key
    /// is also "reset my zoom." Only an actual mode *change* bumps the geometry
    /// epoch and re-buffers neighbors (the decode resolution can change); pressing
    /// the current mode's key just re-frames, no re-decode.
    pub fn set_scale_mode(&mut self, mode: ScaleMode) {
        // Fit / Fill / 100% while a 3D model is being turned: put its still back (task #153).
        if self.live_model_reset() {
            return;
        }
        let changed = self.view.mode != mode;
        if changed {
            // A prepared Live Photo was made for the old fit; the instant rebind below
            // returns before the invalidation that would drop it (task #216).
            self.drop_prepared_live();
        } else if mode == ScaleMode::Fit {
            // Fit once more: a long piece of scene art shows whole, or goes back to its width.
            self.switch_long_art();
        }
        self.view.mode = mode;
        self.view.zoom = 1.0;
        self.view.pan = [0.0, 0.0];
        self.frame_long_art();
        if let Some(item) = self.displayed_item {
            self.start_pdf_page(item);
        }
        self.push_view();
        if !changed {
            self.draw();
            return;
        }
        // #106.7 — the instant Fit↔1:1: if the current photo is already resident in the NEW
        // mode's display representation (the parked full-res tier pre-decoded its Original), a
        // mode toggle is a pure REBIND — no epoch bump, no re-decode, no ring rebuild. Both
        // reps stay resident (the ring is untouched), so toggling straight back is instant too.
        // `display_slot` reads the just-updated mode. Falls through to the async re-decode only
        // when the other rep isn't held (radius 0, a just-blazed-to photo, an excluded item).
        if let Some(item) = self.displayed_item {
            if self.target_item == Some(item) && self.may_present_still(item) {
                if let Some(slot) = self.display_slot(item) {
                    self.present_item(item, slot);
                    // Re-warm: the parked tier now wants the *previous* display rep held for
                    // this window (so toggling back stays instant), plus fulls in the new mode.
                    self.request_prefetch();
                    return;
                }
            }
        }
        self.invalidate_geometry();
        self.refresh_after_geometry_change();
    }

    /// Load the per-photo view state for `item`: rotation from the RAM override
    /// map (upright if absent), zoom/pan reset to a fresh framing — unless a compare
    /// flip staged a carry (`compare_carry`), consumed here so the flip's first
    /// frame lands already positioned (no reset-then-snap flicker). Returns the
    /// view to push to the renderer. (Scaling mode is global and left unchanged.)
    pub fn view_for(&mut self, item: usize) -> ViewTransform {
        self.view.rotation = self.rotations.get(&item).copied().unwrap_or_default();
        // Seeing the whole of a long piece was asked for that piece only.
        if self.scene_art.whole.is_some_and(|whole| whole != item) {
            self.scene_art.whole = None;
        }
        let carried = self.compare_carry.take();
        if let Some((zoom, pan)) = carried {
            self.view.zoom = zoom;
            self.view.pan = pan;
        } else {
            self.view.zoom = 1.0;
            self.view.pan = [0.0, 0.0];
        }
        self.view.logical = self.source.logical_size(item);
        self.view.room = self.room_for(item);
        // A long piece of scene art starts at its top (task #173), like every fresh framing.
        if carried.is_none() {
            self.start_long_art_at_its_top(item);
            self.start_pdf_page(item);
        }
        self.view
    }

    /// Rotate the on-screen photo 90° clockwise (counter-clockwise on `Shift+R`).
    /// Per-image and RAM-only; returning to upright drops the override entry.
    pub fn rotate(&mut self, ccw: bool) {
        let Some(item) = self.displayed_item else {
            return;
        };
        self.turn_item(item, if ccw { 3 } else { 1 });
        self.get_ready_to_turn(item);
        // Flash a directional rotate icon (icon-only pill) as feedback.
        let ico = if ccw {
            ToastIcon::RotateLeft
        } else {
            ToastIcon::RotateRight
        };
        self.show_toast_icon("", ico);
    }

    /// Turn a photo clockwise by so many quarters, in RAM only. It needn't be the one on screen.
    pub(super) fn turn_item(&mut self, item: usize, turns: u8) {
        let turned = |was: Rotation| (0..turns % 4).fold(was, |r, _| r.cw());
        let new = turned(self.rotations.get(&item).copied().unwrap_or_default());
        if new == Rotation::default() {
            self.rotations.remove(&item);
        } else {
            self.rotations.insert(item, new);
        }
        // The text scan reads the pixels as displayed — a rotation changes them, so
        // drop this item's cached result (and any in-flight scan); an open `T` panel
        // rebuilds (and re-kicks the scan) on the next settled tick.
        self.recognized_text.remove(&item);
        if self.text_scan.as_ref().is_some_and(|s| s.item == item) {
            self.text_scan = None;
        }
        // Same for the AI description — the rotated pixels are a different image.
        self.descriptions.remove(&item);
        if self.describe_scan.as_ref().is_some_and(|s| s.item == item) {
            self.describe_scan = None;
        }
        if self.displayed_item == Some(item) {
            if matches!(
                self.slot_content(),
                Some(SlotContent::Text) | Some(SlotContent::Describe)
            ) {
                self.overlay_shown = false;
            }
            // Not `new`: after a save it can still be the old picture, turned further than that.
            self.view.rotation = turned(self.view.rotation);
            self.push_view();
        }
        // The strip draws session rotation per cell (task #83) — re-signal it.
        if self.thumbs_visible() {
            self.emit_panels_changed();
        }
    }

    /// Push the current view transform to the renderer (re-places the quad).
    pub fn push_view(&mut self) {
        let view = self.view;
        if let Some(a) = self.renderer.as_mut() {
            a.set_view(view);
        }
    }

    /// A toolbar nav/random button was pressed and **held**: begin hold-to-blaze for `action`,
    /// reusing the exact keyboard path — the initial tap advance (or pie-glow while catching
    /// up) plus the self-paced blaze timer. `end_pointer_nav` (mouse-up) stops it. A quick click
    /// is just begin→end with no blaze, i.e. a single advance, matching a Space tap.
    pub fn begin_pointer_nav(&mut self, action: Action) {
        self.pointer_nav = Some(action);
        self.hold_start = Some(self.now);
        let Some(nav) = nav_of(action) else { return };
        if self.target_item.is_some() && self.displayed_item != self.target_item {
            self.pie_glow_started = Some(self.now);
        } else {
            self.advance(nav);
        }
    }

    /// The held toolbar nav/random button was released — stop blazing.
    pub fn end_pointer_nav(&mut self) {
        self.pointer_nav = None;
    }

    /// Zoom direction from the held actions: `+1` in ([`Action::ZoomIn`]), `-1` out
    /// ([`Action::ZoomOut`]), `None` if neither or both.
    pub fn zoom_held(&self) -> Option<f32> {
        let mut zin = false;
        let mut zout = false;
        for &action in self.held.values() {
            match action {
                Action::ZoomIn => zin = true,
                Action::ZoomOut => zout = true,
                _ => {}
            }
        }
        match (zin, zout) {
            (true, false) => Some(1.0),
            (false, true) => Some(-1.0),
            _ => None,
        }
    }

    /// Pan velocity direction from the held pan actions (image-space; positive pan
    /// reveals the right/bottom). Diagonals combine. `(0, 0)` if none held.
    pub fn pan_held(&self) -> (f32, f32) {
        let mut x = 0.0;
        let mut y = 0.0;
        for &action in self.held.values() {
            match action {
                Action::PanLeft => x += 1.0,
                Action::PanRight => x -= 1.0,
                Action::PanUp => y += 1.0,
                Action::PanDown => y -= 1.0,
                _ => {}
            }
        }
        (x, y)
    }

    /// The size of the picture's texture, and of the area it has in the window: the whole window but for the insets.
    /// Everything about the view is reckoned in that area.
    pub fn screen_and_image(&self) -> Option<(u32, u32, u32, u32)> {
        let fit = self.fit?;
        let (w, h) = self.content_insets.content(fit.max_width, fit.max_height);
        #[cfg(test)]
        if let Some((iw, ih)) = self.nav_tip.image {
            return Some((iw, ih, w, h));
        }
        let (iw, ih) = self.renderer.as_ref()?.image_size();
        Some((iw, ih, w, h))
    }

    /// Whether the image overflows the viewport **horizontally** — the condition
    /// under which the horizontal pan keys keep panning during video playback
    /// instead of seeking (task #79 phase 6: pan wins when zoomed).
    pub fn pannable_horizontally(&self) -> bool {
        self.screen_and_image()
            .map(|(iw, ih, sw, sh)| self.view.pannable_axes(iw, ih, sw, sh)[0])
            .unwrap_or(false)
    }

    /// Whether the image currently overflows the viewport (so panning does
    /// something). Drives the grab-hand cursor affordance. Uses the same
    /// rounding deadzone as the seek-vs-pan choice, so a sub-pixel fit overflow
    /// doesn't show a misleading grab hand on an image that effectively fits.
    pub fn pannable(&self) -> bool {
        self.screen_and_image()
            .map(|(iw, ih, sw, sh)| {
                let p = self.view.pannable_axes(iw, ih, sw, sh);
                p[0] || p[1]
            })
            .unwrap_or(false)
    }

    /// Pan by a raw pixel delta (trackpad two-finger swipe), clamped to the image
    /// bounds. No effect when the image fits within the screen (nothing to pan).
    pub fn pan_by_pixels(&mut self, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        if dy > 0.0 {
            self.reads_on_after_the_end();
        }
        // A drag or two-finger swipe over a ready 3D model turns it (task #153, owner D1); with
        // Shift held it slides the model instead, as in most 3D apps, and with Option (Alt) held
        // a sideways drag rolls it (the twist for a mouse) and up and down tips the model itself.
        let took = if self.mods.alt {
            self.live_model_option_drag(dx, dy)
        } else if self.mods.shift {
            self.live_model_pan(dx, dy)
        } else {
            self.live_model_orbit(dx, dy)
        };
        if took {
            return;
        }
        self.view.pan[0] += dx;
        self.view.pan[1] += dy;
        if let Some((iw, ih, sw, sh)) = self.screen_and_image() {
            let mp = self.view.max_pan(iw, ih, sw, sh);
            self.view.pan[0] = self.view.pan[0].clamp(-mp[0], mp[0]);
            self.view.pan[1] = self.view.pan[1].clamp(-mp[1], mp[1]);
        }
        self.push_view();
        self.draw();
    }

    /// Apply continuous zoom/pan while their keys are held, with a time-based
    /// acceleration ramp (gentle start for fine tuning, faster the longer held).
    /// Returns whether anything changed (so the loop keeps polling + redrawing).
    pub fn apply_view_holds(&mut self, now: Instant) -> bool {
        let mut changed = false;

        match self.zoom_held() {
            Some(dir) => {
                let start = *self.zoom_started.get_or_insert(now);
                let last = self.zoom_last.replace(now).unwrap_or(start);
                let dt = (now - last).as_secs_f32().min(0.1);
                let t = (now - start).as_secs_f32();
                let rate = ZOOM_MIN_RATE
                    + (ZOOM_MAX_RATE - ZOOM_MIN_RATE) * crate::engine::hold_ramp(t, ZOOM_RAMP_SECS);
                // Exponential (multiplicative) zoom about the screen center. A ready 3D model
                // zooms its camera instead (task #153).
                let factor = (rate * dir * dt).exp();
                if !self.live_model_zoom_quiet(factor) {
                    self.view.zoom = (self.view.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
                    // #124: cheap -- `reconcile_zoom_rep` returns immediately unless the
                    // representation decision actually flips, so a held ramp rebinds once on
                    // the way past 1:1 rather than every tick.
                    self.reconcile_zoom_rep();
                }
                changed = true;
            }
            None => {
                self.zoom_started = None;
                self.zoom_last = None;
            }
        }

        // Contextual seek (task #79 phase 6): while a video plays and the image has
        // no horizontal overflow to pan, the horizontal pan actions seek instead
        // (±2 s, Shift ±10 s, self-timed repeat — OS key-repeat stays ignored).
        // Pan wins when zoomed with horizontal overflow; vertical pan is untouched. Off a
        // video, a press with nothing to pan changes photos instead (`arrows.rs`).
        let (raw_px, py) = self.pan_held();
        if py > 0.0 {
            self.reads_on_after_the_end();
        }
        let mut px = raw_px;
        if raw_px != 0.0
            && (self
                .video
                .as_ref()
                .is_some_and(|v| !v.is_live_photo() && !v.parked())
                || self.audio_engaged())
            && !self.pannable_horizontally()
        {
            let due = self
                .video_seek_last
                .is_none_or(|t| now.saturating_duration_since(t) >= VIDEO_SEEK_REPEAT);
            if due {
                self.video_seek_last = Some(now);
                self.video_seek(raw_px > 0.0); // PanLeft (+1) = seek backward
            }
            px = 0.0; // consumed — never also pans
            changed = true; // keep ticking so the held repeat fires
        } else {
            self.video_seek_last = None;
        }
        if px != 0.0 || py != 0.0 {
            let start = *self.pan_started.get_or_insert(now);
            let last = self.pan_last.replace(now).unwrap_or(start);
            let dt = (now - last).as_secs_f32().min(0.1);
            let t = (now - start).as_secs_f32();
            let speed = PAN_MIN_SPEED
                + (PAN_MAX_SPEED - PAN_MIN_SPEED) * crate::engine::hold_ramp(t, PAN_RAMP_SECS);
            // The arrows turn a ready 3D model (task #153); otherwise they pan.
            if self.live_model_orbit_quiet(px * speed * dt, py * speed * dt) {
                // turned; drawn below
            } else {
                self.view.pan[0] += px * speed * dt;
                self.view.pan[1] += py * speed * dt;
            }
            if let Some((iw, ih, sw, sh)) = self.screen_and_image() {
                let mp = self.view.max_pan(iw, ih, sw, sh);
                self.view.pan[0] = self.view.pan[0].clamp(-mp[0], mp[0]);
                self.view.pan[1] = self.view.pan[1].clamp(-mp[1], mp[1]);
            }
            changed = true;
        } else {
            self.pan_started = None;
            self.pan_last = None;
        }

        if changed {
            self.push_view();
            self.draw();
        }
        changed
    }

    /// Drive the eased scroll-zoom set up by `queue_zoom_ease`. Each tick closes an exponential
    /// fraction of the remaining gap between
    /// the live zoom and the target (`ZOOM_EASE_TAU`), applying the step **about the stored
    /// anchor** so the pixel under the cursor stays pinned across the whole glide — turning a
    /// wheel's coarse ±10% zoom notches (or an older touchpad's Ctrl+wheel pinch) into a ramp. Snaps to the target and
    /// clears the ease once within `ZOOM_EASE_EPS`. Returns whether it advanced (so the tick
    /// keeps polling + redrawing, exactly like a held zoom ramp). A held zoom key wins — it owns
    /// `view.zoom`, so any in-flight ease is dropped rather than fighting it.
    pub fn apply_zoom_ease(&mut self, now: Instant) -> bool {
        let Some(mut ease) = self.zoom_ease else {
            return false;
        };
        if self.zoom_held().is_some() {
            self.zoom_ease = None;
            return false;
        }
        let Some((iw, ih, sw, sh)) = self.screen_and_image() else {
            self.zoom_ease = None;
            return false;
        };

        let last = ease.last.unwrap_or(now);
        let dt = (now - last).as_secs_f32().min(0.1);
        ease.last = Some(now);

        let ratio = ease.target / self.view.zoom;
        let alpha = if (ratio - 1.0).abs() <= ZOOM_EASE_EPS {
            // Close enough: snap exactly onto the target and finish (no asymptotic tail).
            1.0
        } else {
            // Otherwise close an exponential fraction of the gap; `dt == 0` (first tick) latches
            // the clock and moves nothing — the glide starts next tick.
            crate::engine::zoom_ease_alpha(dt)
        };
        // `ratio^alpha` is the fraction of the multiplicative gap to close this tick; `alpha == 1`
        // applies the whole remaining `ratio`, landing exactly on the target.
        let step = ratio.powf(alpha);
        // #124: reconcile AFTER `zoom_about` (it reads the bound texture dims to pin the anchor).
        self.view.zoom_about(step, ease.anchor, iw, ih, sw, sh);
        self.reconcile_zoom_rep();
        self.push_view();
        self.draw();
        // A pinch that crosses whether the image overflows flips the grab affordance.
        self.refresh_cursor();

        if alpha >= 1.0 {
            self.zoom_ease = None;
        } else {
            self.zoom_ease = Some(ease);
        }
        true
    }

    /// Throw the photo: start a pan glide from the velocity a touch contact had when it
    /// lifted. Replaces any glide in flight, so a second flick re-throws rather than
    /// compounding into something uncontrollable. Below
    /// [`PAN_FLING_MIN_SPEED`](crate::engine::PAN_FLING_MIN_SPEED) the lift was placing the
    /// photo rather than throwing it, and nothing starts.
    pub fn fling_pan(&mut self, vx: f32, vy: f32) {
        if !super::pan_inertia_on() || vx.hypot(vy) < crate::engine::PAN_FLING_MIN_SPEED {
            self.pan_inertia = None;
            return;
        }
        self.pan_inertia = Some(crate::PanInertia { vx, vy, last: None });
    }

    /// The primary button went down or up over the canvas: the mouse half of drag-to-pan, for
    /// both shells. Down grabs, which stops any glide. Up over a 3D model that was still moving
    /// throws it (task #153): it keeps turning and slows to a stop, like a flicked globe, at the
    /// same rate as a touch flick or the trackpad's own momentum. A photo stops dead, the Mac
    /// convention for a mouse drag.
    pub fn set_dragging(&mut self, pressed: bool) {
        // `Instant::now()`, not `self.now`: the winit shell stamps that once per tick, so it
        // can be seconds stale by the time a button event arrives.
        self.set_dragging_at(pressed, Instant::now());
    }

    pub fn set_dragging_at(&mut self, pressed: bool, now: Instant) {
        // A press on a PDF page's text selects it instead of panning (#182).
        if pressed && self.pdf_text_press() {
            self.refresh_cursor();
            return;
        }
        // One on a song's waveform goes there (#179).
        if (pressed && self.waveform_press()) || (!pressed && self.waveform_release()) {
            self.refresh_cursor();
            return;
        }
        if !pressed && self.pdf_text.selecting {
            self.pdf_text_release();
            self.refresh_cursor();
            return;
        }
        let released = self.dragging && !pressed;
        self.dragging = pressed;
        if pressed {
            self.cancel_pan_inertia();
            self.live_model.drag.clear();
        } else if released {
            if let Some([vx, vy]) = self.live_model_throw(now) {
                self.fling_pan(vx, vy);
            }
        }
        self.refresh_cursor();
    }

    /// Stop any glide dead — the user grabbed the photo again, or focus was lost. A new
    /// contact must take control instantly; a photo still drifting under a resting finger
    /// is the single worst way this can feel.
    pub fn cancel_pan_inertia(&mut self) {
        self.pan_inertia = None;
    }

    /// Drive the touch pan glide set up by [`fling_pan`](Self::fling_pan). Each tick moves
    /// by `v · dt` and then decays `v` by
    /// [`pan_inertia_decay`](crate::engine::pan_inertia_decay) — the UIKit rate, so a flick
    /// here decays like the momentum macOS produces for a trackpad. Returns whether it
    /// advanced, so the tick keeps polling + redrawing exactly like a held pan ramp.
    ///
    /// Two behaviours worth keeping: a live drag always wins (it owns `view.pan`, so an
    /// in-flight glide is dropped rather than fighting it), and **hitting the pan clamp
    /// zeroes that axis** — otherwise the glide grinds invisibly against the edge for the
    /// rest of its decay and the next flick feels dead. The axes are killed independently,
    /// so a diagonal throw that reaches the left edge keeps sliding down.
    pub fn apply_pan_inertia(&mut self, now: Instant) -> bool {
        let Some(mut glide) = self.pan_inertia else {
            return false;
        };
        if self.dragging {
            self.pan_inertia = None;
            return false;
        }

        let last = glide.last.unwrap_or(now);
        let dt = (now - last).as_secs_f32().min(0.1);
        glide.last = Some(now);

        if dt > 0.0 {
            // A ready 3D model turns instead of panning (task #153), and `view.pan` never moves,
            // so the photo's edge test would kill the glide on its first tick. Turning has no
            // edge sideways; the push past a pole is taken out (whichever way the model is
            // rolled, that may be any direction on screen). Only a turn is ever thrown, so a
            // model's glide turns it even if Shift or Option goes down mid-coast.
            if self.live_model_ready() {
                self.live_model_orbit(glide.vx * dt, glide.vy * dt);
                if let Some([vx, vy]) = self.live_model_stop_at_poles([glide.vx, glide.vy]) {
                    glide.vx = vx;
                    glide.vy = vy;
                }
            } else {
                let before = self.view.pan;
                self.pan_by_pixels(glide.vx * dt, glide.vy * dt);
                let after = self.view.pan;
                if glide.vx != 0.0 && (after[0] - before[0]).abs() < f32::EPSILON {
                    glide.vx = 0.0;
                }
                if glide.vy != 0.0 && (after[1] - before[1]).abs() < f32::EPSILON {
                    glide.vy = 0.0;
                }
            }
            let decay = crate::engine::pan_inertia_decay(dt);
            glide.vx *= decay;
            glide.vy *= decay;
        }

        if glide.vx.hypot(glide.vy) < crate::engine::PAN_INERTIA_MIN_SPEED {
            self.pan_inertia = None;
        } else {
            self.pan_inertia = Some(glide);
        }
        true
    }

    /// Throw the zoom: start a glide from the log-space scale velocity a pinch had when it
    /// was released. Replaces any glide in flight.
    ///
    /// Unlike [`fling_pan`](Self::fling_pan) this matches no platform convention — iOS and
    /// macOS both stop a pinch dead — so it is gated behind `PB_ZOOM_INERTIA` and meant to
    /// be judged by feel.
    pub fn fling_zoom(&mut self, v_log: f32) {
        if !super::zoom_inertia_on() || v_log.abs() < crate::engine::ZOOM_FLING_MIN_SPEED {
            self.zoom_inertia = None;
            return;
        }
        if self.screen_and_image().is_none() {
            self.zoom_inertia = None;
            return;
        }
        // Anchor exactly where `zoom_about_cursor` would: each pinch sample fed
        // `last_cursor` the finger midpoint, so this is the point between them at release.
        let anchor = self.zoom_anchor();
        self.zoom_inertia = Some(crate::ZoomInertia {
            // Capped: total travel is roughly `v₀ · τ`, so an uncapped fast pinch keeps
            // zooming for several more e-folds after release — a second gesture.
            v_log: v_log.clamp(
                -crate::engine::ZOOM_FLING_MAX_SPEED,
                crate::engine::ZOOM_FLING_MAX_SPEED,
            ),
            anchor,
            last: None,
        });
    }

    /// Stop any zoom glide dead — a new contact, a wheel notch, or lost focus.
    pub fn cancel_zoom_inertia(&mut self) {
        self.zoom_inertia = None;
    }

    /// Drive the zoom glide set up by [`fling_zoom`](Self::fling_zoom). Each tick applies
    /// `e^(v_log · dt)` about the stored anchor, then decays `v_log` by
    /// [`zoom_inertia_decay`](crate::engine::zoom_inertia_decay) — log space throughout,
    /// because zoom is multiplicative and a linear velocity would tear away at high zoom
    /// and crawl at low. Returns whether it advanced, so the tick keeps redrawing.
    ///
    /// A held zoom key or an in-flight eased scroll-zoom wins (both own `view.zoom`), and
    /// reaching `MIN_ZOOM`/`MAX_ZOOM` ends the glide rather than grinding at the limit.
    pub fn apply_zoom_inertia(&mut self, now: Instant) -> bool {
        let Some(mut glide) = self.zoom_inertia else {
            return false;
        };
        if self.zoom_held().is_some() || self.zoom_ease.is_some() {
            self.zoom_inertia = None;
            return false;
        }
        let Some((iw, ih, sw, sh)) = self.screen_and_image() else {
            self.zoom_inertia = None;
            return false;
        };

        let last = glide.last.unwrap_or(now);
        let dt = (now - last).as_secs_f32().min(0.1);
        glide.last = Some(now);

        if dt > 0.0 {
            let before = self.view.zoom;
            self.view
                .zoom_about((glide.v_log * dt).exp(), glide.anchor, iw, ih, sw, sh);
            // #124: reconcile AFTER `zoom_about` — it reads the bound texture's dims.
            self.reconcile_zoom_rep();
            self.push_view();
            self.draw();
            self.refresh_cursor();
            if (self.view.zoom - before).abs() < f32::EPSILON {
                glide.v_log = 0.0; // pinned at MIN_ZOOM / MAX_ZOOM
            }
            glide.v_log = crate::engine::zoom_inertia_step(glide.v_log, dt);
        }

        if glide.v_log.abs() < crate::engine::ZOOM_INERTIA_MIN_SPEED {
            self.zoom_inertia = None;
        } else {
            self.zoom_inertia = Some(glide);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{make_resident, photos_named, test_core, StashOk};
    use crate::contract::{CoreEffect, CoreEvent};

    /// A photo of 4000 x 3000 in a window of 2000 x 1500, with `insets` around it.
    fn zooming(insets: impl Fn(&mut AppCore)) -> AppCore {
        let mut core = test_core();
        core.fit = Some(FitBox {
            max_width: 2000,
            max_height: 1500,
        });
        core.nav_tip.image = Some((4000, 3000));
        insets(&mut core);
        core
    }

    /// Which spot of the photo is under the pointer.
    fn under(core: &AppCore, [x, y]: [f32; 2]) -> [f32; 2] {
        let (px, py, w, h, _) = core.video_placement().unwrap();
        [(x - px) / w, (y - py) / h]
    }

    const PANE: Insets = Insets {
        left: 700,
        top: 104,
        right: 40,
        bottom: 60,
    };

    /// With a bar above the photo, the spot under the pointer slid away while zooming, by half the bar's height for every
    /// doubling.
    #[test]
    fn zooming_keeps_the_spot_under_the_pointer() {
        for insets in [Insets::default(), Insets::top(104), PANE] {
            for at in [[900.0, 400.0], [1900.0, 1200.0], [1000.0, 750.0]] {
                let mut core = zooming(|c| c.set_content_insets(insets));
                core.last_cursor = Some(at);
                core.view.zoom = 2.0; // larger than its area, so it can be anywhere
                let spot = under(&core, at);
                for _ in 0..3 {
                    core.zoom_about_cursor(1.5);
                    let now = under(&core, at);
                    let off = [(now[0] - spot[0]).abs(), (now[1] - spot[1]).abs()];
                    assert!(
                        off[0] < 1e-3 && off[1] < 1e-3,
                        "{insets:?}, {at:?}: {spot:?} is at {now:?}"
                    );
                }
            }
        }
    }

    /// Beside a pane, the photo is as large as the rest of the window allows, and in the middle of that. It's panned until
    /// its edge is at the area's, and not at the window's.
    #[test]
    fn a_photo_beside_a_pane_goes_by_whats_left() {
        let mut core = zooming(|c| c.set_content_insets(PANE));
        let (x, y, w, h, _) = core.video_placement().unwrap();
        assert_eq!((x, w, h), (700.0, 1260.0, 945.0));
        assert_eq!(y, 104.0 + (1336.0 - 945.0) / 2.0);
        core.view.zoom = 3.0;
        core.pan_by_pixels(1e6, 1e6);
        let (x, y, ..) = core.video_placement().unwrap();
        assert_eq!((x, y), (700.0, 104.0));
        core.pan_by_pixels(-1e6, -1e6);
        let (x, y, w, h, _) = core.video_placement().unwrap();
        assert_eq!((x + w, y + h), (1960.0, 1440.0));
    }

    #[test]
    fn cursor_modes_apply_to_stills_and_restore_when_switched_off() {
        let mut core = test_core();
        core.settings.cursor_auto_hide = settings::CursorAutoHide::Always;
        assert_eq!(core.tick_cursor(false), None, "empty viewer");
        core.source = crate::app_core_impl::test_support::five_photos();
        core.displayed_item = Some(0);
        core.dialog_open = true;
        assert_eq!(core.tick_cursor(false), None, "modal dialog");
        core.dialog_open = false;
        let due = core.now + Duration::from_secs(3);
        assert_eq!(core.tick_cursor(false), Some(due));
        core.now = due;
        assert_eq!(core.tick_cursor(false), None, "no polling while hidden");
        assert!(core.cursor_hidden);
        core.settings.cursor_auto_hide = settings::CursorAutoHide::Never;
        assert_eq!(core.tick_cursor(true), None, "even during a slideshow");
        assert!(!core.cursor_hidden);
        assert!(matches!(
            core.effects.last(),
            Some(CoreEffect::SetCursor(kind)) if *kind != contract::CursorKind::Hidden
        ));
    }

    #[test]
    fn playback_cursor_waits_for_idle_and_survives_slide_changes() {
        let mut core = test_core();
        core.source = crate::app_core_impl::test_support::five_photos();
        core.displayed_item = Some(0);
        assert_eq!(
            core.settings.cursor_auto_hide,
            settings::CursorAutoHide::Playback
        );
        assert_eq!(core.tick_cursor(false), None);
        let start = core.now;
        assert_eq!(core.tick_cursor(true), Some(start + Duration::from_secs(3)));
        core.now += Duration::from_secs(2);
        core.handle(CoreEvent::PointerMoved { x: 50., y: 50. });
        let due = core.now + Duration::from_secs(3);
        assert_eq!(core.tick_cursor(true), Some(due));
        core.now = due - Duration::from_millis(1);
        core.displayed_item = Some(1);
        assert_eq!(core.tick_cursor(true), Some(due));
        assert!(!core.cursor_hidden);
        core.now = due;
        assert_eq!(core.tick_cursor(true), None);
        assert!(core.cursor_hidden);
        core.refresh_cursor();
        assert!(matches!(
            core.effects.last(),
            Some(CoreEffect::SetCursor(contract::CursorKind::Hidden))
        ));
        core.handle(CoreEvent::FocusLost);
        assert!(!core.cursor_hidden);
        core.dragging = true;
        assert_eq!(core.tick_cursor(true), None);
        core.dragging = false;
        core.settings.cursor_auto_hide = settings::CursorAutoHide::Never;
        assert_eq!(core.tick_cursor(true), None);
    }

    #[test]
    fn playback_cursor_returns_on_pause_or_pointer_input() {
        let mut core = crate::app_core_impl::test_support::core_with_a_native_video();
        let id = core.native_video_session_id();
        for pause in [false, true] {
            core.native_video_state_changed(id, 2);
            core.now = core.tick_cursor(false).unwrap();
            core.tick_cursor(false);
            assert!(core.cursor_hidden);
            if pause {
                core.native_video_state_changed(id, 3);
                assert_eq!(core.tick_cursor(false), None);
            } else {
                core.pointer_activity();
            }
            assert!(!core.cursor_hidden);
            assert!(
                matches!(core.effects.last(), Some(CoreEffect::SetCursor(kind)) if *kind != contract::CursorKind::Hidden)
            );
        }
    }

    #[test]
    fn scale_mode_change_is_geometry_only_not_content() {
        // Fit↔1:1 is the central #106.7 toggle: it must NOT purge retained Originals.
        let mut core = test_core();
        let c0 = core.content_gen;
        let e0 = core.epoch;
        core.set_scale_mode(ScaleMode::Original);
        assert_eq!(core.content_gen, c0, "a scale-mode change is geometry-only");
        assert_eq!(
            core.epoch,
            e0.wrapping_add(1),
            "…but still bumps the geometry epoch"
        );
    }

    /// A parked core with item 0's definitive Fit resident and presented via `StashOk`.
    fn stash_test_core(fit: FitBox) -> AppCore {
        let mut core = test_core();
        core.source = photos_named(&["a.jpg", "b.jpg"]);
        core.playlist = Playlist::new(2, 0).with_cursor(0);
        core.ring = ResidentRing::new(4);
        core.fit = Some(fit);
        core.view.mode = ScaleMode::Fit;
        core.targets = vec![0];
        core.target_item = Some(0);
        core.renderer = Some(Box::new(StashOk::default()));
        let fit_rep = core.rep_of(blaze_core::RepKind::Fit);
        make_resident(&mut core, 0, fit_rep, &[0]);
        let slot = core.ring.slot_for(0).expect("resident");
        core.present_item(0, slot); // displayed + the mock records the presented slot
        core
    }

    /// A core parked on item 0 with BOTH representations resident and a fit box that really
    /// downscales, so `Fit` and `Original` are genuinely different pixels.
    fn zoom_test_core() -> AppCore {
        let mut core = test_core();
        core.source = photos_named(&["a.jpg", "b.jpg"]);
        core.playlist = Playlist::new(2, 0).with_cursor(0);
        core.ring = ResidentRing::new(4);
        core.fit = Some(FitBox {
            max_width: 100,
            max_height: 100,
        });
        core.view.mode = ScaleMode::Fit;
        core.targets = vec![0];
        core.target_item = Some(0);
        core.renderer = Some(Box::new(StashOk::default()));
        let fit_rep = core.rep_of(blaze_core::RepKind::Fit);
        make_resident(&mut core, 0, fit_rep, &[0]);
        let slot = core.ring.slot_for(0).expect("resident");
        core.present_item(0, slot);
        make_resident(&mut core, 0, blaze_core::Representation::Original, &[0]);
        core
    }

    /// The core selector: only Fit mode + a real zoom + a resident, genuinely-larger
    /// Original picks `Original`. Every other combination stays on `Fit`.
    #[test]
    fn present_kind_picks_the_original_only_when_zoom_needs_it_and_it_is_resident() {
        let mut core = zoom_test_core();

        // Rule 2: at or below 1:1 the fit texture is exactly right.
        core.view.zoom = 1.0;
        assert_eq!(
            core.present_kind(0),
            blaze_core::RepKind::Fit,
            "1.0 stays Fit"
        );
        core.view.zoom = 0.5;
        assert_eq!(
            core.present_kind(0),
            blaze_core::RepKind::Fit,
            "zoom out stays Fit"
        );

        // The win case.
        core.view.zoom = 3.0;
        assert_eq!(
            core.present_kind(0),
            blaze_core::RepKind::Original,
            "past 1:1 with a resident Original, bind it"
        );

        // Rule 1: Fill/Original modes already display the Original; nothing to switch.
        core.view.mode = ScaleMode::Original;
        assert_eq!(
            core.present_kind(0),
            core.display_kind(),
            "mode wins in 1:1"
        );
        core.view.mode = ScaleMode::Fit;

        // Rule 3: nothing resident to switch to; graceful, today's behaviour.
        let mut bare = test_core();
        bare.source = photos_named(&["a.jpg"]);
        bare.playlist = Playlist::new(1, 0).with_cursor(0);
        bare.ring = ResidentRing::new(4);
        bare.fit = Some(FitBox {
            max_width: 100,
            max_height: 100,
        });
        bare.view.mode = ScaleMode::Fit;
        let fit_rep = bare.rep_of(blaze_core::RepKind::Fit);
        make_resident(&mut bare, 0, fit_rep, &[0]);
        bare.view.zoom = 3.0;
        assert_eq!(
            bare.present_kind(0),
            blaze_core::RepKind::Fit,
            "no resident Original, stay on Fit rather than fail"
        );
    }

    /// The whole point: zooming past 1:1 rebinds to the Original **without disturbing the
    /// zoom**. `present_item` would have reset it to 1.0 via `view_for` - the trap this
    /// feature would have died on.
    #[test]
    fn zooming_past_one_to_one_rebinds_to_the_original_and_keeps_the_zoom() {
        let mut core = zoom_test_core();
        assert_eq!(core.presented_kind, Some(blaze_core::RepKind::Fit));

        core.zoom_step(3.0);

        assert_eq!(
            core.presented_kind,
            Some(blaze_core::RepKind::Original),
            "the zoom bound the full-res Original"
        );
        assert!(
            (core.view.zoom - 3.0).abs() < 1e-6,
            "the rebind must not reset the zoom (got {})",
            core.view.zoom
        );

        // And zooming back out returns to the cheaper fit texture.
        core.zoom_step(1.0 / 3.0);
        assert_eq!(core.presented_kind, Some(blaze_core::RepKind::Fit));
        assert!((core.view.zoom - 1.0).abs() < 1e-6);
    }

    /// A hold-to-zoom ramp calls `reconcile_zoom_rep` every tick; it must rebind ONCE on the
    /// way past 1:1, not on every tick.
    #[test]
    fn a_zoom_ramp_rebinds_once_not_every_tick() {
        let mut core = zoom_test_core();
        let before = core.rebind_count;
        for _ in 0..20 {
            core.view.zoom *= 1.1; // the ramp's own mutation
            core.reconcile_zoom_rep();
        }
        assert_eq!(core.presented_kind, Some(blaze_core::RepKind::Original));
        assert_eq!(
            core.rebind_count - before,
            1,
            "20 ramp ticks past the threshold must produce exactly one rebind"
        );
    }

    /// #124 clobber path 2, the worst one: a GPU derive landing while the user is zoomed
    /// must not run `present_item` (which resets zoom to 1.0 via `view_for`) nor bind its
    /// Fit over the zoom-selected Original. Asserts the guard's own predicate, which is what
    /// both derive sites branch on.
    #[test]
    fn a_gpu_derive_declines_to_bind_over_a_zoomed_original() {
        let mut core = zoom_test_core();
        core.zoom_step(3.0);
        let bound = core.ring.original_slot(0);

        let declines = core.keep_original_on_screen(0);

        assert!(declines, "the derive must decline to bind while zoomed");
        assert!((core.view.zoom - 3.0).abs() < 1e-6, "zoom survives");
        assert_eq!(core.ring.original_slot(0), bound, "still the Original");
    }

    /// #124 clobber paths 1 and 3: `try_gpu_sharpen` and the `drain_results` CPU sharpen
    /// landing both rebind the Fit slot for the displayed item. Neither may fire while a
    /// zoom has selected the Original - but both are wanted again once it zooms back out.
    #[test]
    fn a_landing_sharpen_declines_over_a_zoomed_original_but_returns_on_zoom_out() {
        let mut core = zoom_test_core();
        core.zoom_step(3.0);
        let calls = core.rebind_count;

        // Both sites share this guard shape.
        let would_bind = core.displayed_item == Some(0)
            && core.presented_kind != Some(blaze_core::RepKind::Original);
        assert!(
            !would_bind,
            "a landed Fit must not bind over the zoomed Original"
        );

        core.zoom_step(1.0 / 3.0);
        assert_eq!(core.presented_kind, Some(blaze_core::RepKind::Fit));
        assert!(core.rebind_count > calls, "zoom-out rebinds the banked Fit");
    }

    /// The decode path must not notice the zoom at all: `decode_fit` / `display_rep` /
    /// `display_kind` stay mode-derived, so the ring, the sharpen loop and the thumbnail
    /// strip keep decoding exactly what they did before.
    #[test]
    fn a_zoom_rebind_does_not_disturb_the_decode_targets() {
        let mut core = zoom_test_core();
        let (fit, rep, kind) = (core.decode_fit(), core.display_rep(), core.display_kind());

        core.zoom_step(8.0);

        assert_eq!(core.presented_kind, Some(blaze_core::RepKind::Original));
        assert_eq!(core.decode_fit(), fit, "decode target changed");
        assert_eq!(core.display_rep(), rep, "display rep changed");
        assert_eq!(core.display_kind(), kind, "display kind changed");
    }

    /// A zoom must not rebind while a nav to another item is in flight - the target's own
    /// present picks the right representation when it lands.
    #[test]
    fn zoom_does_not_rebind_mid_nav() {
        let mut core = zoom_test_core();
        core.target_item = Some(1); // nav in flight
        core.view.zoom = 3.0;
        core.reconcile_zoom_rep();
        assert_eq!(
            core.presented_kind,
            Some(blaze_core::RepKind::Fit),
            "mid-nav zoom must not fight the pending present"
        );
    }

    /// A geometry change rebuilds the ring, so the representation we were bound to may not
    /// survive it. A stale `presented_kind` would make the background-rebind guards lie.
    #[test]
    fn invalidating_geometry_clears_the_presented_kind() {
        let mut core = zoom_test_core();
        core.zoom_step(3.0);
        assert_eq!(core.presented_kind, Some(blaze_core::RepKind::Original));
        core.invalidate_geometry();
        assert_eq!(
            core.presented_kind, None,
            "stale rep must not survive a rebuild"
        );
    }

    /// The owner's "I literally just had these pixels" pin: capture at A, move to B,
    /// return to A — the stash re-presents with ZERO decode, and the want stays
    /// suppressed while covered.
    #[test]
    fn toggle_back_re_presents_the_stashed_fit_with_zero_decode() {
        let a = FitBox {
            max_width: 100,
            max_height: 100,
        };
        let b = FitBox {
            max_width: 200,
            max_height: 150,
        };
        let mut core = stash_test_core(a);
        core.capture_fit_stash(b); // the resize hook, first event of the A→B burst
        assert!(
            core.fit_stash
                .iter()
                .flatten()
                .any(|s| s.item == 0 && s.fit == a),
            "the outgoing A-side texture is stashed with its exact identity"
        );

        core.fit = Some(b);
        core.invalidate_geometry(); // the settle at B (epoch bump, Fit slots dropped)
        assert!(
            !core.try_present_fit_stash(),
            "at B the A-stash does not match — no false hit"
        );

        core.fit = Some(a); // toggle back
        core.invalidate_geometry();
        assert!(
            core.try_present_fit_stash(),
            "back at A: the exact pixels re-present — a rebind, not a decode"
        );
        assert_eq!(core.displayed_item, Some(0));
        assert!(core.target_caught_up(), "resolved via the stash present");

        core.request_prefetch();
        assert!(
            !core.pool.enqueued().contains(&(
                0,
                crate::decode_pool::Purpose::Display,
                blaze_core::RepKind::Fit
            )),
            "a covered photo emits no display-Fit want"
        );
    }

    /// Only definitive fulls stash (Codex Q3): a preview on screen records nothing.
    #[test]
    fn a_preview_is_never_stashed() {
        let a = FitBox {
            max_width: 100,
            max_height: 100,
        };
        let b = FitBox {
            max_width: 200,
            max_height: 150,
        };
        let mut core = stash_test_core(a);
        core.preview_resident.insert(0);
        core.capture_fit_stash(b);
        assert!(
            core.fit_stash.iter().all(Option::is_none),
            "a preview must not be re-presentable as a definitive Fit"
        );
    }

    /// #109.4 discipline: a mirror entry the renderer can't honour is dropped loudly and
    /// the settle falls through to the decode ladder.
    #[test]
    fn a_stash_mirror_without_a_texture_is_dropped() {
        let a = FitBox {
            max_width: 100,
            max_height: 100,
        };
        let mut core = stash_test_core(a);
        core.renderer = None; // headless: present_stash refuses via the default
        core.fit_stash[0] = Some(FitStash {
            item: 0,
            content_gen: core.content_gen,
            fit: a,
            insets: core.content_insets,
            quarter_turned: false,
            bytes: 64,
        });
        assert!(!core.try_present_fit_stash());
        assert!(
            core.fit_stash.iter().all(Option::is_none),
            "the orphan mirror entry is dropped, not retried forever"
        );
    }

    /// The stash is current-photo-scoped: a DIFFERENT photo successfully presented
    /// retires it; content changes kill it outright.
    #[test]
    fn nav_and_content_changes_retire_the_stash() {
        let a = FitBox {
            max_width: 100,
            max_height: 100,
        };
        let b = FitBox {
            max_width: 200,
            max_height: 150,
        };
        let mut core = stash_test_core(a);
        core.capture_fit_stash(b);
        assert!(core.fit_stash.iter().flatten().count() == 1);

        // Present a DIFFERENT photo (its own resident Fit) → the stash retires.
        let fit_rep = core.rep_of(blaze_core::RepKind::Fit);
        make_resident(&mut core, 1, fit_rep, &[0, 1]);
        let slot1 = core.ring.slot_for(1).expect("resident");
        core.present_item(1, slot1);
        assert!(
            core.fit_stash.iter().all(Option::is_none),
            "landing on another photo retires the pair"
        );

        // And a content change clears whatever exists at the time.
        let mut core = stash_test_core(a);
        core.capture_fit_stash(b);
        core.invalidate_content();
        assert!(core.fit_stash.iter().all(Option::is_none));
    }

    #[test]
    fn scale_toggle_rebinds_a_held_original_without_a_re_decode() {
        let mut core = test_core();
        core.source = photos_named(&["a.jpg"]);
        core.playlist = Playlist::new(1, 0);
        core.ring = ResidentRing::new(4);
        core.fit = Some(FitBox {
            max_width: 100,
            max_height: 100,
        });
        core.view.mode = ScaleMode::Fit; // display rep = Fit (fit is Some)
                                         // The current photo is resident as BOTH its Fit (on screen) and its Original (the
                                         // parked tier pre-decoded it) — the state a Fit↔1:1 toggle must exploit.
        let fit_rep = core.rep_of(blaze_core::RepKind::Fit);
        make_resident(&mut core, 0, fit_rep, &[0]);
        make_resident(&mut core, 0, blaze_core::Representation::Original, &[0]);
        core.target_item = Some(0);
        core.mark_resolved(0);
        assert!(core.target_caught_up());
        let e0 = core.epoch;

        core.set_scale_mode(ScaleMode::Original);

        assert_eq!(
            core.epoch, e0,
            "toggling to a HELD representation must NOT bump the geometry epoch (no re-decode)"
        );
        assert_eq!(core.display_kind(), blaze_core::RepKind::Original);
        assert!(
            core.target_caught_up(),
            "the held Original was rebound — nothing is pending, no re-decode"
        );
        // The Fit is still resident, so toggling straight back is instant too.
        assert!(
            core.ring.slot_for(0).is_some(),
            "the Fit slot survived the toggle"
        );
    }

    #[test]
    fn scale_toggle_falls_back_to_re_decode_when_the_other_rep_is_not_held() {
        let mut core = test_core();
        core.source = photos_named(&["a.jpg"]);
        core.playlist = Playlist::new(1, 0);
        core.ring = ResidentRing::new(4);
        core.fit = Some(FitBox {
            max_width: 100,
            max_height: 100,
        });
        core.view.mode = ScaleMode::Fit;
        // Only the Fit is resident — no parked Original for the toggle to rebind.
        let fit_rep = core.rep_of(blaze_core::RepKind::Fit);
        make_resident(&mut core, 0, fit_rep, &[0]);
        core.target_item = Some(0);
        core.mark_resolved(0);
        let e0 = core.epoch;

        core.set_scale_mode(ScaleMode::Original);

        assert_eq!(
            core.epoch,
            e0.wrapping_add(1),
            "no held Original → fall back to the async re-decode (epoch bumps)"
        );
        assert!(core.target_pending(), "the re-decode is pending");
    }

    #[test]
    fn scale_mode_change_does_not_decode_on_the_event_loop() {
        // The synchronous decode is gone (finding #5): switching scale mode must not attempt
        // a decode on the loop. With a non-existent file a sync decode would fail and mark the
        // item failed; instead the async prefetch owns the (re)decode, and the epoch bump
        // leaves the current item pending a re-present.
        let mut core = test_core();
        let root = PathBuf::from("photos");
        core.source = Arc::new(FsSource::new(vec![root.join("a.jpg")]));
        core.playlist = Playlist::new(1, 0);
        core.target_item = Some(0);
        core.mark_resolved(0);
        assert!(core.target_caught_up());

        core.set_scale_mode(ScaleMode::Fill);

        assert!(
            !core.failed.contains(&0),
            "a scale-mode change must not synchronously decode (and fail) the item"
        );
        assert_eq!(core.view.mode, ScaleMode::Fill);
        assert!(
            core.target_pending(),
            "the item is pending an async re-present at the new fit"
        );
    }

    // ----- Eased scroll-zoom (`apply_zoom_ease` / `queue_zoom_ease`) -----------------------------

    /// The first tick only latches the clock (dt = 0) and must NOT snap to the target — the
    /// glide happens on the ticks that have real elapsed time.
    #[test]
    fn eased_zoom_first_tick_latches_without_snapping() {
        let mut core = zoom_test_core();
        let t0 = core.now;
        core.zoom_ease = Some(crate::ZoomEase {
            target: 2.0,
            anchor: [0.5, 0.5],
            last: None,
        });

        let advanced = core.apply_zoom_ease(t0);
        assert!(advanced, "an active ease keeps the loop ticking");
        assert!(
            (core.view.zoom - 1.0).abs() < 1e-6,
            "the first (dt=0) tick must not move the zoom (got {})",
            core.view.zoom
        );
        assert!(core.zoom_ease.is_some(), "the ease is still in flight");
    }

    /// A flurry of scroll notches compounds onto a single eased target (so fast pinching
    /// accumulates rather than resetting), clamped to the view's zoom range, with the anchor
    /// tracking the live cursor. (Convergence of the glide itself is proved hermetically in
    /// `engine::tests::zoom_ease_alpha_*`, since the headless mock reports a zero image size.)
    #[test]
    fn queued_notches_compound_onto_one_target() {
        let mut core = zoom_test_core();
        core.view.zoom = 1.0;
        core.last_cursor = Some([12.0, 34.0]);

        core.queue_zoom_ease(1.1);
        core.queue_zoom_ease(1.1);
        let ease = core.zoom_ease.expect("an ease is in flight");
        assert!(
            (ease.target - 1.1 * 1.1).abs() < 1e-5,
            "two notches compound multiplicatively (got {})",
            ease.target
        );
        assert_eq!(ease.anchor, [12.0, 34.0], "the anchor tracks the cursor");

        // Zoom-out notches below the floor clamp to MIN_ZOOM, never past it.
        core.zoom_ease = None;
        core.view.zoom = MIN_ZOOM;
        core.queue_zoom_ease(0.5);
        assert!(
            (core.zoom_ease.unwrap().target - MIN_ZOOM).abs() < 1e-6,
            "the target is clamped to the zoom floor"
        );
    }

    /// A held zoom key owns `view.zoom`; an in-flight ease must yield to it rather than fight,
    /// dropping itself on the next tick.
    #[test]
    fn eased_zoom_yields_to_a_held_zoom_key() {
        let mut core = zoom_test_core();
        core.zoom_ease = Some(crate::ZoomEase {
            target: 4.0,
            anchor: [0.5, 0.5],
            last: None,
        });
        // Simulate a held zoom-in key (the mechanism `zoom_held` reads).
        core.held.insert(BlazeKey::Equal, Action::ZoomIn);

        let advanced = core.apply_zoom_ease(core.now);
        assert!(!advanced, "the ease defers to the held key");
        assert!(core.zoom_ease.is_none(), "and drops itself");
    }
}
