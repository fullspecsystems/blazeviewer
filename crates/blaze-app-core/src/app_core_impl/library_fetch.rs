//! When to ask a photo library for what (task #88): the `AppCore` half of
//! [`crate::library_fetch`]. Called from the tick, before and after the drain, and wherever a file
//! deck would send its wants to the decode pool.

use super::*;
use crate::library_fetch::{
    Event, LibraryFetch, Size, Want, CARD_AFTER, MAX_WAITING_BYTES, QUICK_EDGE, REST, SETTLE, SLOW,
};
use blaze_core::RepKind;

/// How long a slide waits for a sharper picture before it counts as shown.
const SLIDE_WAITS: Duration = Duration::from_secs(3);

impl AppCore {
    /// The open library's fetcher, brought up to date with the deck and the photo on screen.
    /// `None` (and the fetcher gone) once the deck isn't a library's any more: a folder's photo 3
    /// is none of its business. The caller puts it back.
    fn take_library(&mut self) -> Option<LibraryFetch> {
        let mut lib = self.library.take()?;
        if !self.source.remote() {
            self.give_up_errands(lib.errands.len());
            return None;
        }
        if lib.deck != Some(self.content_gen) {
            self.give_up_errands(lib.errands.len());
            lib.reset(self.content_gen);
        }
        if lib.visit.item != self.target_item || lib.visit.since.is_none() {
            let targets = &self.targets;
            lib.arrive(self.target_item, self.view.mode, self.now, |i| {
                targets.contains(&i)
            });
            // Someone may come back to a photo that's as sharp as it gets.
            let here = self.target_item.is_some_and(|i| {
                self.ring.slot_for_rep(i, RepKind::Fit).is_some()
                    && (lib.fit(i) >= Some(Size::Middle) || !self.preview_resident.contains(&i))
            });
            lib.visit.sharp_at = lib.visit.since.filter(|_| here);
            // A full picture still being decoded was for the photo before.
            let now_on = self.target_item;
            lib.staged
                .retain(|&(i, kind), _| kind == RepKind::Fit || Some(i) == now_on);
        }
        let v = &mut lib.visit;
        if v.mode != Some(self.view.mode) {
            (v.mode, v.used) = (Some(self.view.mode), true);
        }
        // Under a plain card, the zoom is still the last photo's.
        let zoomed = self.view.zoom > 1.0 + Self::ZOOM_REP_EPS && v.card.is_none();
        v.used |= self.target_caught_up() && (zoomed || self.view.mode == ScaleMode::Original);
        // Slides go by on their own. Nobody uses them.
        v.used &= !self.slideshow.on;
        Some(lib)
    }

    /// Whether a picture that was handed over is still on its way into the ring.
    fn library_pending(&self, lib: &LibraryFetch, item: usize, kind: RepKind) -> bool {
        let staged = self
            .pending_uploads
            .iter()
            .any(|o| o.key.item == item && o.key.rep_kind == kind);
        // A full file has to be decoded first, and that's all the pool ever does for a library.
        let decoding = kind == RepKind::Original
            && match lib.decoding {
                Some(i) if i == item => self.pool.has_work(),
                _ => lib.files.has(item),
            };
        staged || decoding
    }

    /// Read what has arrived and give up on what's stuck. Before the drain, which takes the
    /// pictures from here.
    pub(super) fn poll_library(&mut self, now: Instant) {
        let Some(mut lib) = self.take_library() else {
            return;
        };
        let (mut ready, mut lost) = (Vec::new(), 0);
        while let Ok((token, event)) = lib.answers.try_recv() {
            let Some((item, want)) = lib.asked(token) else {
                continue;
            };
            let (img, size) = match event {
                Event::Progress => {
                    lib.alive(token, now);
                    continue;
                }
                Event::Rough(img) => (img, Size::Rough),
                Event::Picture(img) => {
                    lib.finish(token);
                    let edge = img.width.max(img.height);
                    let whole = img.width >= img.orig_width && img.height >= img.orig_height;
                    let size = match want {
                        Want::Tile => {
                            lib.worked(item, want);
                            self.thumbs.offer_tile(item, *img);
                            continue;
                        }
                        Want::Quick => Size::Quick,
                        Want::Middle if edge > QUICK_EDGE || whole => Size::Middle,
                        Want::Full | Want::Here if whole => Size::Full,
                        // Not what was asked for.
                        _ => {
                            lib.failed(item, want, now);
                            continue;
                        }
                    };
                    (img, size)
                }
                Event::File(file) => {
                    lib.finish(token);
                    for errand in lib.errands_for(item) {
                        ready.push((item, errand, file.clone()));
                    }
                    // It came for the photo on screen, or only for an errand. Either way that one
                    // may as well be sharp now.
                    if lib.visit.item == Some(item) {
                        lib.files.put(item, file);
                        // It may have come for a panel, with the picture here already.
                        if self.ring.original_slot(item).is_none()
                            && (lib.visit.used || self.library_has_room(item))
                        {
                            lib.staged.insert((item, RepKind::Original), Size::Full);
                        }
                        self.emit_panels_changed();
                    }
                    continue;
                }
                Event::Format(known) => {
                    lib.finish(token);
                    lib.formats.insert(item, known);
                    if self.displayed_item == Some(item) {
                        self.emit_panels_changed();
                    }
                    continue;
                }
                Event::Failed => {
                    lib.finish(token);
                    lib.failed(item, want, now);
                    match want {
                        Want::Tile => {
                            self.retry_fail(item);
                            self.thumbs.failed.insert(item);
                        }
                        Want::Full => lost += lib.errands_for(item).len(),
                        _ => {}
                    }
                    continue;
                }
            };
            if want == Want::Tile {
                continue; // a rough tile isn't worth showing
            }
            let kind = match size {
                Size::Full => RepKind::Original,
                _ => RepKind::Fit,
            };
            if kind == RepKind::Fit {
                if lib.fit(item) >= Some(size) {
                    continue; // never a worse one, whatever order they come in
                }
                self.pending_uploads
                    .retain(|o| o.key.item != item || o.key.rep_kind != RepKind::Fit);
            }
            lib.alive(token, now);
            lib.staged.insert((item, kind), size);
            self.stage_library_picture(item, kind, size, *img);
        }
        for (item, want) in lib.drop_stuck(now) {
            match want {
                Want::Tile => {
                    self.retry_fail(item);
                    self.thumbs.failed.insert(item);
                }
                Want::Full => lost += lib.errands_for(item).len(),
                _ => {}
            }
        }
        self.library = Some(lib);
        for (item, errand, file) in ready {
            self.finish_errand(item, errand, file);
        }
        self.give_up_errands(lost);
        self.decode_library_files();
    }

    /// Hand a picture to the drain the way a decode worker would.
    fn stage_library_picture(
        &mut self,
        item: usize,
        kind: RepKind,
        size: Size,
        mut img: blaze_decode::DecodedImage,
    ) {
        if let Some((w, h)) = self.source.logical_size(item) {
            (img.orig_width, img.orig_height) = (w, h);
        }
        // A small first picture is a preview. Over another one it must count as better, or the
        // drain takes it for a double. Either way the drain keeps the photo open to a sharper one
        // for as long as the picture is smaller than both the window and the photo.
        let first = self.ring.slot_for_rep(item, RepKind::Fit).is_none();
        img.is_preview = size <= Size::Quick && first;
        let preview = img.is_preview;
        let o = Outcome::synthetic(item, self.epoch, self.content_gen, kind, Ok(img));
        self.pending_uploads
            .push(if preview { o.from_preview_request() } else { o });
    }

    /// The drain put a picture in the ring for real.
    pub(super) fn library_landed(&mut self, item: usize, kind: RepKind) {
        let now = self.now;
        let Some(lib) = self.library.as_mut() else {
            return;
        };
        let size = lib.staged.remove(&(item, kind));
        match (kind, size) {
            (RepKind::Original, _) => {
                lib.worked(item, Want::Full);
                if lib.visit.item == Some(item) {
                    lib.visit.sharp_at.get_or_insert(now);
                }
            }
            (RepKind::Fit, Some(size)) => {
                match size {
                    // A stopgap says nothing about the real one, which may have failed since.
                    Size::Rough => {}
                    Size::Quick => lib.worked(item, Want::Quick),
                    Size::Middle | Size::Full => lib.worked(item, Want::Middle),
                }
                lib.best.insert(item, size);
                if size >= Size::Middle && lib.visit.item == Some(item) {
                    lib.visit.sharp_at.get_or_insert(now);
                }
            }
            (RepKind::Fit, None) => {}
        }
    }

    /// The photo likely to come after this one. The compare pin sits second in the list of
    /// targets, but isn't it.
    fn library_next(&self) -> Option<usize> {
        self.targets
            .iter()
            .copied()
            .find(|&t| Some(t) != self.target_item && Some(t) != self.compare_pin)
    }

    /// When the library needs a look, if nothing else happens first.
    pub(super) fn library_wake(&self, now: Instant) -> Option<Instant> {
        let lib = self.library.as_ref()?;
        let slide = (self.slideshow.on && lib.visit.sharp_at.is_none())
            .then(|| lib.visit.since.map(|t| t + SLIDE_WAITS))
            .flatten()
            .filter(|&t| t > now);
        lib.wake(now, self.library_next())
            .into_iter()
            .chain(slide)
            .min()
    }

    /// Whether the photo on screen is waiting for something better that's really on its way.
    pub(super) fn library_loading(&self, now: Instant) -> bool {
        let film = self.video.as_ref().and_then(|v| v.as_native());
        let opening = crate::video::VideoSessionState::Opening;
        if self.source.remote() && film.is_some_and(|f| f.state() == opening) {
            return true; // the player gives up by itself when nothing comes
        }
        self.displayed_item.is_some_and(|item| {
            self.library
                .as_ref()
                .is_some_and(|lib| lib.is_loading(item, now))
        })
    }

    /// When a slide's time starts to count: when it's as sharp as slides get, or after a fair
    /// wait. `None` = not yet, or not a library.
    pub(super) fn library_slide_ready(&self, now: Instant) -> Option<Instant> {
        let v = &self.library.as_ref()?.visit;
        let long_enough = v.since? + SLIDE_WAITS;
        let ready = v.sharp_at.map_or(long_enough, |t| t.min(long_enough));
        (ready <= now).then_some(ready)
    }

    /// What the slide on screen's time counts from. `None` = it hasn't started.
    pub(super) fn slide_anchor(&self, now: Instant) -> Option<Instant> {
        let shown = self.slideshow.dwell_anchor(self.last_present);
        if self.source.remote() {
            return shown.max(Some(self.library_slide_ready(now)?));
        }
        shown
    }

    /// Ask for what's missing, and stop what isn't wanted any more. After the drain, because it
    /// goes by what is really in the ring.
    pub(super) fn request_library(&mut self) {
        let now = self.now;
        let Some(mut lib) = self.take_library() else {
            return;
        };
        let fit = |core: &AppCore, i| core.ring.slot_for_rep(i, RepKind::Fit).is_some();
        lib.best.retain(|&i, _| fit(self, i));
        // Handed over but not in the ring: refused, or it didn't decode. That's a failure like any
        // other, with a wait. Asking again at once could go on forever.
        let refused: Vec<_> = lib
            .staged
            .iter()
            .filter(|((i, kind), _)| !self.library_pending(&lib, *i, *kind))
            .map(|(&k, &size)| (k, size))
            .collect();
        for ((item, kind), size) in refused {
            lib.staged.remove(&(item, kind));
            if self.targets.contains(&item) {
                let want = match size {
                    Size::Rough | Size::Quick => Want::Quick,
                    Size::Middle => Want::Middle,
                    Size::Full => Want::Full,
                };
                if want == Want::Full {
                    lib.failed(item, Want::Here, now); // the same file again
                }
                lib.failed(item, want, now);
            }
        }
        let cur = self.target_item;
        if let Some(c) = cur.filter(|_| self.target_pending() || lib.visit.card.is_some()) {
            let kind = self.present_kind(c);
            if let Some(slot) = self.ring.slot_for_rep(c, kind) {
                // Whatever there is beats a card, also an original left from before a resize that
                // the GPU won't make a fitted picture from.
                if lib.visit.card.take().is_some() || kind == RepKind::Original {
                    self.present_item_as(c, slot, kind);
                }
            } else if lib.visit.lasted(now) >= CARD_AFTER
                && lib.visit.card != Some(self.epoch)
                && !self.library_pending(&lib, c, RepKind::Fit)
            {
                // Nothing at all to show for it. Navigation waits for the target to be shown, so
                // without this one lost answer would stop the keys.
                lib.visit.card = Some(self.epoch);
                self.present_failed(c);
                self.presented_kind = None;
            }
        }

        let sharp = |core: &AppCore, i| fit(core, i) && !core.preview_resident.contains(&i);
        let mut wants: Vec<(usize, Want)> = Vec::new();
        for &t in &self.targets {
            if !sharp(self, t)
                && lib.fit(t) < Some(Size::Quick)
                && !self.ring.denied(t, RepKind::Fit)
            {
                wants.push((t, Want::Quick));
            }
        }
        let parked = self.held_nav().is_none();
        lib.visit.wants_full = false;
        if let Some(c) = cur.filter(|_| parked && lib.visit.lasted(now) >= SETTLE) {
            let full = |core: &AppCore, lib: &LibraryFetch, i| {
                core.ring.original_slot(i).is_some()
                    || lib.staged.contains_key(&(i, RepKind::Original))
            };
            let soft = |core: &AppCore, lib: &LibraryFetch, i| {
                lib.fit(i) < Some(Size::Middle) && !sharp(core, i) && !full(core, lib, i)
            };
            // A video's file is no picture, and it can be huge.
            let could = !self.library_video(c)
                && !full(self, &lib, c)
                && (lib.visit.used || !sharp(self, c))
                && self.library_has_room(c);
            // A slideshow goes on for hours with nobody there, so it downloads no whole files.
            let may = lib.downloads && lib.originals && !lib.low_space() && !self.slideshow.on;
            // Export takes the file itself, whatever is on screen. The Text tab does too, but only
            // looks for it on this computer: it can be open for a whole evening of browsing.
            let reads = !lib.files.has(c) && !self.library_video(c);
            let export = reads && self.panels.export;
            let here = (could || export || (reads && self.text_tab_open()))
                && !lib.has_failed(c, Want::Here);
            lib.visit.wants_full = export || (could && (lib.visit.used || may));
            let rested = lib.visit.lasted(now);
            if here {
                wants.push((c, Want::Here));
            }
            if lib.visit.wants_full && (lib.visit.used || export || rested >= REST) {
                wants.push((c, Want::Full));
            }
            let coming = here || (lib.visit.wants_full && !lib.has_failed(c, Want::Full));
            if coming && rested < SLOW {
                // One step from the quick picture to the real one, unless that takes long.
            } else if soft(self, &lib, c) {
                wants.push((c, Want::Middle));
            } else if let Some(next) = self.library_next().filter(|_| lib.look_ahead) {
                if soft(self, &lib, next) {
                    wants.push((next, Want::Middle));
                }
            }
        }
        if parked {
            // Ahead of time, so that the line at the foot of the window doesn't change as someone
            // steps through.
            let unknown = |t: &&usize| !lib.formats.contains_key(t);
            let unknown = self.targets.iter().filter(unknown);
            wants.extend(unknown.map(|&t| (t, Want::Format)));
        }
        // One at a time, so the photo on screen always has a place of its own.
        if let Some(&(item, _)) = lib.errands.first() {
            wants.push((item, Want::Full));
        }
        if parked && self.thumbs.enabled && self.thumbs_visible() {
            if let Some(cur) = self.playlist.current() {
                let demand = self.thumbs.demand(cur);
                wants.extend(
                    self.thumbs
                        .cache
                        .fill_plan(
                            &demand,
                            self.playlist.len(),
                            self.thumbs.room(),
                            // A picture on its way brings its own tile.
                            |t| {
                                self.thumbs.failed.contains(&t)
                                    || self.thumbs.pending_now(t)
                                    || (self.targets.contains(&t) && !fit(self, t))
                            },
                        )
                        .into_iter()
                        .map(|t| (t, Want::Tile)),
                );
            }
        }
        if !(parked && self.thumbs.enabled && self.thumbs_visible()) {
            self.thumbs.forget_plan();
        }
        if let Some(view) = &self.library_view {
            wants.retain(|(i, _)| !view.gone.contains(i));
        }
        lib.cancel_unless(|r| wants.contains(&(r.item, r.want)));
        let waiting: usize = self
            .pending_uploads
            .iter()
            .filter_map(|o| Some(o.result.as_ref().ok()?.pixels.len()))
            .sum();
        if waiting <= MAX_WAITING_BYTES {
            for (item, want) in wants {
                if let Some(id) = self.source.stable_id(item) {
                    lib.start(item, id, want, !self.library_video(item), now);
                }
            }
        }
        self.library = Some(lib);
        self.decode_library_files();
        // The full picture may have come, or gone, since the last zoom.
        self.reconcile_zoom_rep();
    }

    /// Send the full files that have arrived to the ordinary decoders. The only work the pool ever
    /// gets for a library, and none of it can wait on anything.
    fn decode_library_files(&mut self) {
        let Some(lib) = self.library.as_mut() else {
            return;
        };
        let item = lib
            .staged
            .keys()
            .find(|&&(i, kind)| kind == RepKind::Original && lib.files.has(i))
            .map(|&(i, _)| i);
        if item == lib.decoding {
            return;
        }
        lib.decoding = item;
        let job = item.map(|i| crate::decode_pool::Want::display(i, None, false));
        self.pool
            .set_targets(self.epoch, self.content_gen, &self.source, job.as_slice());
    }

    /// Don't fetch a full picture the ring couldn't keep. Counted as if it were HDR, at twice the
    /// memory: nothing says so before the file is here.
    fn library_has_room(&self, item: usize) -> bool {
        !self.ring.denied(item, RepKind::Original)
            && self.source.logical_size(item).is_none_or(|(w, h)| {
                let bytes = crate::engine::mip_chain_bytes(w, h, 8);
                self.ring
                    .admittable(item, RepKind::Original, bytes, &self.targets)
            })
    }
}

#[cfg(test)]
#[path = "library_fetch_tests.rs"]
pub(super) mod tests;
