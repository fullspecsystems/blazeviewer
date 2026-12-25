//! When to ask a photo library for what (task #88): the `AppCore` half of
//! [`crate::library_fetch`]. Called from the tick, before and after the drain, and wherever a file
//! deck would send its wants to the decode pool.

use super::library_file::one_frame;
use super::*;
use crate::describe::Arrived;
use crate::library_fetch::{
    Event, LibraryFetch, Reach, Size, Trouble, Want, CARD_AFTER, MAX_NETWORK, MAX_WAITING_BYTES,
    QUICK_EDGE, REST, SETTLE, SLIDE_LOOK, SLIDE_RUSH, SLOW,
};
use blaze_core::{Direction, RepKind};

/// How far ahead pictures are ready for slides in a rush.
const RUSH_AHEAD: Duration = Duration::from_secs(1);
const MOST_RUSHED: usize = 10;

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
            // Slides go by on their own, and say nothing about the person.
            if !self.slideshow.on {
                lib.leave(self.now);
            }
            let targets = &self.targets;
            lib.arrive(self.target_item, self.view.mode, self.now, |i| {
                targets.contains(&i)
            });
        }
        lib.touched.get_or_insert(self.now);
        lib.follow_connection();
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

    /// Someone is there.
    pub(super) fn touch_library(&mut self) {
        if let Some(lib) = &mut self.library {
            lib.touched = Some(self.now);
        }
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
                    let wanted = lib.picture_wanted.as_mut();
                    if let Some(w) = wanted.filter(|w| w.item == item) {
                        w.progress += 1;
                    }
                    continue;
                }
                Event::Rough(img) => (img, Size::Rough),
                Event::Picture(img) => {
                    lib.finish(token);
                    lib.reached |= want.uses_network();
                    let edge = img.width.max(img.height);
                    let whole = img.width >= img.orig_width && img.height >= img.orig_height;
                    let size = match want {
                        Want::Tile => {
                            lib.worked(item, want);
                            self.thumbs.offer_tile(item, *img);
                            continue;
                        }
                        Want::Quick => Size::Quick,
                        Want::Middle | Want::Local if edge > QUICK_EDGE || whole => {
                            // Not worth showing when there's something better already.
                            let sharp = self.ring.slot_for_rep(item, RepKind::Fit).is_some()
                                && !self.preview_resident.contains(&item);
                            let full = self.ring.original_slot(item).is_some()
                                || lib.staged.contains_key(&(item, RepKind::Original));
                            if lib.describes(item) {
                                lib.hand_over(item, || Arrived::Picture(img.clone()));
                                if sharp || full {
                                    lib.worked(item, want);
                                    continue;
                                }
                            }
                            Size::Middle
                        }
                        Want::Full | Want::Here if whole => Size::Full,
                        // Not what was asked for.
                        _ => {
                            // A video's picture may be no larger than that, and the film isn't
                            // downloaded for a better one.
                            if want == Want::Middle && self.library_video(item) {
                                lib.hand_over(item, || Arrived::Picture(img));
                            }
                            lib.failed(item, want, now);
                            continue;
                        }
                    };
                    (img, size)
                }
                Event::File(file) => {
                    lib.finish(token);
                    lib.reached |= want.uses_network();
                    if self.library_animation(item) {
                        lib.moves.insert(item, !one_frame(&file));
                    }
                    lib.hand_over(item, || Arrived::File(file.clone()));
                    for errand in lib.errands_for(item) {
                        ready.push((item, errand, file.clone()));
                    }
                    // Whether it came for the photo on screen or only for an errand, that one may as
                    // well be sharp now. The next photo's waits for them.
                    let ahead =
                        lib.visit.item != Some(item) && lib.visit.ahead.contains(&Some(item));
                    if ahead && self.library_room_ahead(item) {
                        lib.files.put(item, file);
                        lib.staged.insert((item, RepKind::Original), Size::Full);
                    } else if lib.visit.item == Some(item) {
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
        let Some(lib) = self.library.as_mut() else {
            return;
        };
        let size = lib.staged.remove(&(item, kind));
        match (kind, size) {
            (RepKind::Original, _) => {
                lib.worked(item, Want::Full);
            }
            (RepKind::Fit, Some(size)) => {
                match size {
                    // A stopgap says nothing about the real one, which may have failed since.
                    Size::Rough => {}
                    Size::Quick => lib.worked(item, Want::Quick),
                    Size::Middle | Size::Full => lib.worked(item, Want::Middle),
                }
                lib.best.insert(item, size);
            }
            (RepKind::Fit, None) => {}
        }
    }

    /// When the library needs a look, if nothing else happens first.
    pub(super) fn library_wake(&self, now: Instant) -> Option<Instant> {
        let lib = self.library.as_ref()?;
        lib.wake(now, lib.after.first().copied())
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

    /// Why the photo on screen isn't as good as it should be, when that's iCloud's doing.
    pub(super) fn library_trouble(&self, now: Instant) -> Option<Trouble> {
        let lib = self.library.as_ref()?;
        let item = lib.visit.item.filter(|&i| !self.library_video(i))?;
        if self.ring.original_slot(item).is_some() {
            return None;
        }
        // Browsing is served by the picture in between, whatever became of the original. Someone who
        // zooms in has asked for it.
        let wanted: &[Want] = match lib.visit.used {
            true => &[Want::Full],
            false if lib.fit(item) >= Some(Size::Middle) || !lib.online() => return None,
            false if lib.may_download() => &[Want::Full, Want::Middle],
            false => &[Want::Middle],
        };
        let failed = wanted.iter().all(|&want| lib.has_failed(item, want));
        match failed {
            true => Some(Trouble::Failed),
            false => lib.is_silent(item, now).then_some(Trouble::Silent),
        }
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
                // A refusal from when it ranked lower says nothing about the photo on screen.
                && (Some(t) == cur || !self.ring.denied(t, RepKind::Fit))
            {
                wants.push((t, Want::Quick));
            }
        }
        let parked = self.held_nav().is_none();
        lib.visit.wants_full = false;
        // How long before anything more than the quick picture is asked for, and then downloaded.
        let slide = self.slideshow.on.then_some(self.slideshow.interval);
        let (careful, generous) = (lib.careful(slide, now), lib.generous());
        let (settle, rest) = match slide {
            // Nobody is about to press a key.
            Some(_) => (Duration::ZERO, Duration::ZERO),
            None if careful => (Duration::ZERO, SETTLE),
            None if generous => (SETTLE, SETTLE),
            None => (SETTLE, REST),
        };
        let after = lib.after.clone();
        let rush = slide.filter(|&t| t < SLIDE_RUSH && parked);
        if let Some(slide) = rush {
            let ahead = RUSH_AHEAD.as_secs_f64() / slide.as_secs_f64().max(0.01);
            let near = cur.into_iter().chain(after.iter().copied());
            for t in near.take(1 + (ahead.ceil() as usize).min(MOST_RUSHED)) {
                let soft = lib.fit(t) < Some(Size::Middle) && !sharp(self, t);
                if soft && self.ring.original_slot(t).is_none() {
                    wants.push((t, Want::Local));
                }
            }
        }
        let parked_here = parked && rush.is_none();
        // It was on its way before someone came, and stopping it now would be a waste.
        let coming_already = cur.is_some_and(|c| lib.is_running(c, Want::Full));
        let settled = coming_already || lib.visit.lasted(now) >= settle;
        if let Some(c) = cur.filter(|_| parked_here && (settled || lib.visit.opened)) {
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
            // A slideshow can go on for hours with nobody there.
            let watched = slide.is_none_or(|t| t >= SLIDE_LOOK && (careful || generous));
            let may = lib.may_download() && watched;
            // Export takes the file itself, whatever is on screen. The Text and Details tabs do too,
            // but only look for it on this computer: they can be open for a whole evening of browsing.
            let reads = !lib.files.has(c) && !self.library_video(c);
            let export = reads && self.export_mode_active();
            // An animation's pictures are only in there, and P should play them right away.
            let moves = self.library_animation(c) && lib.moves.get(&c) != Some(&false);
            let tab = self.text_tab_open() || self.details_lack_the_file(c) || moves;
            let here = (could || export || (reads && tab))
                && !lib.has_failed(c, Want::Here)
                && !coming_already;
            lib.visit.wants_full = settled && (export || (could && (lib.visit.used || may)));
            let rested = lib.visit.lasted(now);
            if here {
                wants.push((c, Want::Here));
            }
            // Without a rest, not before it's clear that the file isn't here.
            let rested_enough = rested >= REST || (rested >= rest && !here) || coming_already;
            if lib.visit.wants_full && (lib.visit.used || export || rested_enough) {
                wants.push((c, Want::Full));
            }
            let coming = here || (lib.visit.wants_full && !lib.has_failed(c, Want::Full));
            // Until it's in the ring, nobody knows how much room is left for another.
            let done = !coming && !lib.staged.contains_key(&(c, RepKind::Original));
            if !settled {
                // Someone has just opened this album. Only what's on this computer is worth a look yet.
            } else if coming && rested < SLOW {
                // One step from the quick picture to the real one, unless that takes long.
            } else if soft(self, &lib, c) {
                wants.push((c, Want::Middle));
            } else if lib.look_ahead && done {
                // Nothing left to do for this one. The next can come before anyone gets there: from
                // this computer always, from the internet when that's likely to be of use.
                let may = may && (careful || generous) && rested >= rest;
                // Slides too short for whole photos look ahead for the picture in between.
                let middle = may || slide.is_some();
                let mut free = MAX_NETWORK;
                for next in after.iter().copied().take(lib.how_far()) {
                    let could = !self.library_video(next)
                        && !full(self, &lib, next)
                        && !sharp(self, next)
                        && self.library_room_ahead(next);
                    let here = could && !lib.has_failed(next, Want::Here);
                    let whole = could && may && !lib.has_failed(next, Want::Full);
                    if here {
                        wants.push((next, Want::Here));
                        break; // one at a time, and it takes milliseconds
                    } else if whole {
                        wants.push((next, Want::Full));
                    } else if middle && soft(self, &lib, next) {
                        wants.push((next, Want::Middle));
                    } else {
                        continue;
                    }
                    free -= 1;
                    if free == 0 {
                        break;
                    }
                }
            }
        }
        if parked_here {
            // What's coming for the next few goes on when someone gets to the first of them.
            for next in after.iter().copied().take(lib.how_far()) {
                let goes_on = lib.is_running(next, Want::Full) && lib.may_download();
                if goes_on && !wants.contains(&(next, Want::Full)) {
                    wants.push((next, Want::Full));
                }
            }
        }
        let mut ahead = wants
            .iter()
            .filter(|(i, want)| Some(*i) != cur && matches!(want, Want::Here | Want::Full))
            .map(|&(i, _)| i);
        lib.visit.ahead = std::array::from_fn(|_| ahead.next());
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
        lib.picture_wanted
            .take_if(|w| w.cancel.load(std::sync::atomic::Ordering::Relaxed));
        if let Some(item) = lib.picture_wanted.as_ref().map(|w| w.item) {
            if !wants.contains(&(item, Want::Middle)) {
                wants.insert(0, (item, Want::Middle));
            }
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
            lib.picture_wanted.take_if(|w| view.gone.contains(&w.item));
        }
        lib.cancel_unless(|r| wants.contains(&(r.item, r.want)));
        let waiting: usize = self
            .pending_uploads
            .iter()
            .filter_map(|o| Some(o.result.as_ref().ok()?.pixels.len()))
            .sum();
        if waiting <= MAX_WAITING_BYTES {
            // For these, someone does more than look.
            let used = cur.filter(|_| lib.visit.used || self.export_mode_active());
            let asked_for = used.into_iter().chain(lib.errands.first().map(|e| e.0));
            let asked_for: Vec<_> = asked_for.collect();
            for (item, want) in wants {
                let reach = match want {
                    Want::Full if asked_for.contains(&item) => Reach::Away,
                    _ if self.library_video(item) => Reach::Here,
                    Want::Middle if lib.describes(item) => Reach::Away,
                    _ => Reach::IfRoom,
                };
                if let Some(id) = self.source.stable_id(item) {
                    lib.start(item, id, want, reach, now);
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
            .filter(|&&(i, kind)| kind == RepKind::Original && lib.files.has(i))
            .map(|&(i, _)| i)
            .max_by_key(|&i| lib.visit.item == Some(i));
        if item == lib.decoding {
            return;
        }
        lib.decoding = item;
        let job = item.map(|i| crate::decode_pool::Want::display(i, None, false));
        self.pool
            .set_targets(self.epoch, self.content_gen, &self.source, job.as_slice());
    }

    /// The photos a single key press leads to, likeliest first.
    fn one_press_away(&self) -> impl Iterator<Item = usize> {
        let cur = self.playlist.current();
        let next = cur.map(|c| {
            let (len, gen) = (self.playlist.len(), self.content_gen);
            let (forward, back, random, random_back) = if self.among_selected() {
                let s = &self.selection;
                let random = |back| s.random(c, back, gen);
                (
                    s.step(c, false),
                    s.step(c, true),
                    random(false),
                    random(true),
                )
            } else {
                let wraps = self.playlist.wraps();
                (
                    (c + 1 < len).then_some(c + 1).or(wraps.then_some(0)),
                    c.checked_sub(1).or(wraps.then(|| len - 1)),
                    self.playlist.peek_random_next(),
                    self.playlist.peek_random_prev(),
                )
            };
            match self.playlist.last_direction() {
                Direction::Forward => [forward, random, back, random_back],
                Direction::Backward => [back, random, forward, random_back],
                Direction::Random => [random, forward, random_back, back],
            }
        });
        let next = next.into_iter().flatten().flatten();
        next.filter(move |&i| Some(i) != cur)
    }

    /// In a folder each photo nearby has one picture, and together they fill the ring. In a library a
    /// whole photo comes beside the small one, and pushes out whatever ranks last. After paging that
    /// was the photo X leads to, which stayed black until all of it was there. So while someone
    /// rests, whatever is one key press away ranks first.
    pub(super) fn rank_library_targets(&mut self) {
        let (cur, pin) = (self.playlist.current(), self.compare_pin);
        if let Some(lib) = &mut self.library {
            let others = self.targets.iter().copied();
            let others = others.filter(|&t| Some(t) != cur && Some(t) != pin);
            lib.after = others.take(MOST_RUSHED).collect();
        }
        if self.held_nav().is_none() {
            let first = 1 + usize::from(self.compare_pin.is_some());
            let mut at = first.min(self.targets.len());
            for i in self.one_press_away().collect::<Vec<_>>() {
                if self.targets[..at].contains(&i) {
                    continue;
                }
                self.targets.retain(|&t| t != i);
                self.targets.insert(at, i);
                at += 1;
            }
        }
    }

    /// Don't fetch a full picture the ring couldn't keep. Counted as if it were HDR, at twice the
    /// memory: nothing says so before the file is here.
    fn library_has_room(&self, item: usize) -> bool {
        self.library_room(item, &self.targets)
    }

    /// The same for a photo nobody is looking at yet. It may take the places of photos far away, but
    /// not of those nearby, or passing through them would stutter.
    fn library_room_ahead(&self, item: usize) -> bool {
        let mut near = self.targets.clone();
        near.retain(|&t| t != item);
        near.insert(near.len().div_ceil(2), item);
        self.library_room(item, &near)
    }

    fn library_room(&self, item: usize, keep: &[usize]) -> bool {
        !self.ring.denied(item, RepKind::Original)
            && self.source.logical_size(item).is_none_or(|(w, h)| {
                let bytes = crate::engine::mip_chain_bytes(w, h, 8);
                self.ring.admittable(item, RepKind::Original, bytes, keep)
            })
    }
}

#[cfg(test)]
#[path = "library_fetch_tests.rs"]
pub(super) mod tests;
