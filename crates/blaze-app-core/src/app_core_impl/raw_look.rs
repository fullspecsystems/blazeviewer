//! A RAW photo has two pictures: the one that the camera made, and the one that Blaze develops (task #459). Which one is shown is a choice for all of them, and it's
//! kept. It's the same switch as the one between a drawing and its source, and its keys do the same here.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::text_forms::{Side, Sides};
use super::*;
use crate::engine::is_raw_name as is_raw;
use crate::settings::RawLook;
use crate::video::LibraryItemKind;
use blaze_decode::DecodedImage;

/// Both pictures of the photo on the screen, as large as it is there. Somebody compares them, going back and forth, and each of them is there at once (the owner,
/// 2027-01-02). They take about 20 MB. At full size, a picture is made when somebody wants it, from the file that's in memory ([`crate::raw_files`]).
pub(crate) struct Both {
    item: usize,
    of: u64,
    fit: FitBox,
    since: Instant,
    /// The camera's, and ours.
    pictures: [Option<Arc<DecodedImage>>; 2],
    job: Option<Job>,
}

struct Job {
    answer: std::sync::mpsc::Receiver<(usize, Option<DecodedImage>)>,
    stop: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Counts a worker for as long as it runs, whatever happens in there.
struct Maker(Arc<AtomicUsize>);

impl Maker {
    fn begins(all: &Arc<AtomicUsize>) -> Maker {
        all.fetch_add(1, Ordering::AcqRel);
        Maker(Arc::clone(all))
    }
}

impl Drop for Maker {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Where a look's picture is among the two.
fn place(look: RawLook) -> usize {
    match look {
        RawLook::Preview => 0,
        RawLook::Developed => 1,
    }
}

fn of_decoder(look: RawLook) -> blaze_decode::RawLook {
    match look {
        RawLook::Preview => blaze_decode::RawLook::Preview,
        RawLook::Developed => blaze_decode::RawLook::Developed,
    }
}

impl AppCore {
    /// Tell the decoder, when Blaze starts and whenever it's another one.
    pub(crate) fn tell_raw_look(&self) {
        blaze_decode::set_raw_look(of_decoder(self.settings.raw_look));
    }

    pub(crate) fn apply_raw_look(&mut self, old: &crate::settings::Settings) {
        self.tell_raw_look();
        if old.raw_look != self.settings.raw_look {
            self.swap_raw();
        }
    }

    /// The photos are the same files as before, and only another picture of them is wanted. So nothing that's known about them is thrown away: a description, the text in
    /// them and the thumbnails stay. What's in the viewer's memory shows until the other picture is there, as a preview does, and a photo beside this one is only
    /// made anew once somebody gets there.
    fn swap_raw(&mut self) {
        let source = Arc::clone(&self.source);
        let is_one = |item: usize| {
            item < source.len()
                && is_raw(source.name(item))
                && crate::video::item_kind(source.as_ref(), item) == LibraryItemKind::Image
        };
        let known = self.targets.iter().chain(&self.displayed_item).copied();
        let mut near: Vec<usize> = known.filter(|&item| is_one(item)).collect();
        near.sort_unstable();
        near.dedup();
        if near.is_empty() && !(0..source.len()).any(is_one) {
            return;
        }
        self.raw.stills = blaze_decode::look_generation();
        self.pool.cancel_where(is_one);
        self.pending_uploads.retain(|o| !is_one(o.key.item));
        let shows = self.display_kind();
        self.raw.zoomed = None;
        for &item in &near {
            self.failed.remove(&item);
            self.failed_reason.remove(&item);
            if self.ring.slot_for_rep(item, shows).is_some() {
                self.preview_resident.insert(item);
                self.upgrade_done.remove(&item);
            }
            if shows == blaze_core::RepKind::Original {
                continue;
            }
            // The full size that's there beside the picture for the window.
            if let Some(slot) = self.ring.original_slot(item) {
                let on_screen = self.displayed_item == Some(item)
                    && self.presented_kind == Some(blaze_core::RepKind::Original);
                match on_screen {
                    true => self.raw.zoomed = Some(item),
                    false => _ = self.ring.evict_slot(slot),
                }
            }
        }
        if self.fit_stash.iter().flatten().any(|s| is_one(s.item)) {
            self.clear_fit_stash();
        }
        let here = self.displayed_item.filter(|item| near.contains(item));
        if here.is_some_and(|item| self.display_slot(item).is_none()) {
            return self.read_again(here.unwrap_or(0), None); // it had failed
        }
        self.raw.swapped = here;
        let ready = here.and_then(|item| self.raw_picture(item));
        if let (Some(item), Some(picture)) = (here, &ready) {
            let fit = blaze_core::RepKind::Fit;
            let (epoch, of) = (self.epoch, self.content_gen);
            let picture = Ok(DecodedImage::clone(picture));
            let it = crate::decode_pool::Outcome::synthetic(item, epoch, of, fit, picture);
            self.pending_uploads.push(it);
        }
        self.request_prefetch();
        if ready.is_some() {
            self.drain_results(); // in this very step
        }
        self.draw();
    }

    /// The picture that's wanted now, if it has been made already, for the window as it is.
    fn raw_picture(&self, item: usize) -> Option<Arc<DecodedImage>> {
        let both = self.raw.both.as_ref()?;
        let fits =
            (both.item, both.of) == (item, self.content_gen) && self.decode_fit() == Some(both.fit);
        let picture = both.pictures[place(self.settings.raw_look)].as_ref();
        picture.filter(|_| fits).cloned()
    }

    /// Another picture of this photo is in the viewer's memory, and it has its own size and its own words.
    pub(super) fn adopt_raw(&mut self, item: usize, img: &DecodedImage) {
        let Some(was) = self.meta_cache.get(&item).cloned() else {
            return;
        };
        let mut now = crate::engine::meta_for(self.source.as_ref(), item, &self.root, img);
        now.taken = now.taken.or(was.taken);
        now.animated = now.animated.or(was.animated);
        if self.displayed_item == Some(item) {
            // At 100%, a picture with more pixels would be larger, and another part of it in the window. It stays as large as it was, to compare the two.
            let swapped = self.raw.swapped.take() == Some(item);
            if swapped && self.view.mode == ScaleMode::Original && now.w > 0 && was.w != now.w {
                let zoom = self.view.zoom * was.w as f32 / now.w as f32;
                self.view.zoom = if (zoom - 1.0).abs() < 0.002 {
                    1.0
                } else {
                    zoom
                };
                self.push_view();
            }
            self.current = Some(now.clone());
        }
        self.meta_cache.insert(item, now);
    }

    /// Each tick: makes both pictures of a RAW photo that somebody has stopped at.
    pub(super) fn tick_raw(&mut self, now: Instant) -> Option<Instant> {
        /// Whoever goes from photo to photo doesn't compare the two.
        const STAYS: Duration = Duration::from_millis(250);
        let on_its_way = self.target_item != self.displayed_item;
        if let Some(item) = self.target_item.filter(|&i| self.is_raw_item(i)) {
            crate::raw_files::at(self.source.as_ref(), item);
            self.raw.files = true;
        } else if self.raw.files && !on_its_way {
            self.raw.files = false;
            crate::raw_files::forget();
        }
        let here = self.raw_sides().and(self.displayed_item);
        let (Some(item), Some(fit)) = (here, self.decode_fit()) else {
            self.raw.both = None;
            return None;
        };
        self.finish_zoomed_raw(item);
        let of = self.content_gen;
        let is = |b: &Both| (b.item, b.of, b.fit) == (item, of, fit);
        if !self.raw.both.as_ref().is_some_and(is) {
            self.raw.both = Some(Both {
                item,
                of,
                fit,
                since: now,
                pictures: [None, None],
                job: None,
            });
        }
        let free = self.raw.makers.load(Ordering::Acquire) == 0;
        // First its own picture, which has the file read.
        let sharp = !self.preview_resident.contains(&item) || self.upgrade_done.contains(&item);
        let rests = !on_its_way && self.held_nav().is_none() && sharp;
        let both = self.raw.both.as_mut()?;
        if let Some(job) = &both.job {
            loop {
                match job.answer.try_recv() {
                    Ok((n, picture)) => both.pictures[n] = picture.map(Arc::new),
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        return Some(now + Duration::from_millis(16));
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return None,
                }
            }
        }
        let due = both.since + STAYS;
        if !rests || now < due || !free {
            return Some(due.max(now + Duration::from_millis(50)));
        }
        let (tell, answer) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        both.job = Some(Job {
            answer,
            stop: Arc::clone(&stop),
        });
        let source = Arc::clone(&self.source);
        let maker = Maker::begins(&self.raw.makers);
        // The one that isn't on the screen first.
        let mut looks = [RawLook::Preview, RawLook::Developed];
        if self.settings.raw_look == RawLook::Preview {
            looks.reverse();
        }
        std::thread::spawn(move || {
            let _maker = maker;
            for look in looks {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let _look = blaze_decode::force_raw_look(of_decoder(look));
                let made = crate::engine::decode_item_cancellable(
                    source.as_ref(),
                    item,
                    Some(fit),
                    false,
                    &stop,
                );
                // A camera that Blaze can't develop has only its own.
                let made = made.ok().filter(|img| !img.is_preview);
                if tell.send((place(look), made)).is_err() {
                    return;
                }
            }
        });
        Some(now + Duration::from_millis(16))
    }

    /// Somebody has zoomed in, and the other picture is there for the window's size. It takes the place of the full size, which is made anew.
    fn finish_zoomed_raw(&mut self, item: usize) {
        if self.raw.zoomed != Some(item) || self.preview_resident.contains(&item) {
            return;
        }
        self.raw.zoomed = None;
        let (full, fit) = (self.ring.original_slot(item), self.display_slot(item));
        if let (Some(full), Some(fit)) = (full, fit.filter(|&fit| Some(fit) != full)) {
            if self.rebind_same_item(item, fit, blaze_core::RepKind::Fit) {
                self.ring.evict_slot(full);
                self.request_prefetch();
            }
        }
    }

    /// The other picture of the RAW photos, from now on. The one on the screen stays until the new one is there.
    pub(super) fn show_raw_as(&mut self, look: RawLook) {
        if self.settings.raw_look == look {
            return;
        }
        let old = self.settings.clone();
        self.settings.raw_look = look;
        self.raw.told = false;
        self.apply_raw_look(&old);
        self.save_settings_soon();
    }

    /// A RAW photo is on the screen, so there's something to choose.
    pub(super) fn raw_sides(&self) -> Option<Sides> {
        let item = self.displayed_item.filter(|&i| self.is_raw_item(i))?;
        if self.current_nothing_to_show() || self.video.is_some() {
            return None;
        }
        // A library's photo is a file of Photos' own, and what comes of it is its choice.
        let kind = crate::video::item_kind(self.source.as_ref(), item);
        let here = kind == crate::video::LibraryItemKind::Image && !self.source.remote();
        here.then_some(Sides {
            preview: true,
            formatted: false,
            now: match self.settings.raw_look {
                RawLook::Preview => Side::Preview,
                RawLook::Developed => Side::Source,
            },
            picture: true,
            raw: true,
        })
    }

    /// The switch says RAW, and nothing else changes: our library doesn't know this camera. Say so, or somebody clicks again and again.
    pub(super) fn tell_if_it_cant_be_developed(&mut self) {
        if self.raw.told || self.settings.raw_look != RawLook::Developed {
            return;
        }
        let Some(item) = self.displayed_item.filter(|&i| self.is_raw_item(i)) else {
            return;
        };
        let meta = self.meta_cache.get(&item);
        let camera = meta.is_some_and(|m| m.codec == blaze_decode::RAW_PREVIEW);
        if camera && self.upgrade_done.contains(&item) && self.target_caught_up() {
            self.raw.told = true;
            self.show_toast("Blaze can't develop this camera's photos yet. This is the preview");
        }
    }

    /// One that was decoded before the choice. It would put the other picture on the screen.
    pub(super) fn raw_outdated(&self, o: &crate::decode_pool::Outcome) -> bool {
        o.look_gen < self.raw.stills && self.is_raw_item(o.key.item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{rgba_full, test_core};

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

    fn on_screen(item: usize) -> AppCore {
        let mut core = test_core();
        core.source = Arc::new(Named(&["a.ARW", "b.jpg", "c.nef"]));
        core.playlist = Playlist::new(3, 0).with_cursor(item);
        core.displayed_item = Some(item);
        core
    }

    /// It begins with the camera's picture, and the last choice holds for the next photo.
    #[test]
    fn a_raw_photo_has_two_pictures() {
        let _look = blaze_decode::force_raw_look(blaze_decode::RawLook::Preview);
        let mut core = on_screen(0);
        let now = |core: &AppCore| core.text_sides().map(|s| (s.now, s.raw, s.formatted));
        assert_eq!(now(&core), Some((Side::Preview, true, false)));
        core.show_side(Side::Source);
        assert_eq!(core.settings.raw_look, RawLook::Developed);
        assert_eq!(blaze_decode::raw_look(), blaze_decode::RawLook::Developed);
        core.displayed_item = Some(2);
        assert_eq!(now(&core), Some((Side::Source, true, false)));
        // The keys go back and forth.
        core.dispatch_action(Action::ShowSource);
        assert_eq!(now(&core), Some((Side::Preview, true, false)));
        core.displayed_item = Some(1);
        assert_eq!(now(&core), None, "a JPEG has one");
    }

    /// Our library doesn't know every camera. Then the picture stays as it was, and a message says why, once.
    #[test]
    fn a_camera_that_nobody_knows_is_said_once() {
        let _look = blaze_decode::force_raw_look(blaze_decode::RawLook::Preview);
        let mut core = on_screen(0);
        core.native_toast = true;
        (core.target_item, core.presented_epoch) = (Some(0), Some(core.epoch));
        let mut img = rgba_full(1616, 1080, 1616, 1080);
        img.codec = blaze_decode::RAW_PREVIEW;
        let root = Path::new("/");
        let meta = crate::engine::meta_for(core.source.as_ref(), 0, root, &img);
        core.meta_cache.insert(0, meta);
        core.upgrade_done.insert(0);
        let said = |core: &mut AppCore| {
            core.tell_if_it_cant_be_developed();
            core.toast_native.take().is_some()
        };
        assert!(!said(&mut core), "the preview is what was wanted");
        core.settings.raw_look = RawLook::Developed;
        assert!(said(&mut core));
        assert!(!said(&mut core), "once");
    }

    /// Only RAW photos are decoded again, and one that's on its way from before is dropped.
    #[test]
    fn a_choice_is_for_raw_photos_only() {
        let _look = blaze_decode::force_raw_look(blaze_decode::RawLook::Preview);
        let mut core = on_screen(1);
        let landed = |core: &AppCore, item: usize| {
            let fit = blaze_core::RepKind::Fit;
            let img = Ok(rgba_full(100, 100, 100, 100));
            crate::decode_pool::Outcome::synthetic(item, core.epoch, core.content_gen, fit, img)
        };
        let (raw, photo) = (landed(&core, 0), landed(&core, 1));
        core.show_side(Side::Source);
        assert_eq!(
            core.settings.raw_look,
            RawLook::Preview,
            "a JPEG has no switch"
        );
        core.displayed_item = Some(0);
        core.show_side(Side::Source);
        assert!(core.raw_outdated(&raw) && !core.raw_outdated(&photo));
        assert!(!core.raw_outdated(&landed(&core, 0)));
    }

    fn picture(w: u32, h: u32, codec: &'static str) -> DecodedImage {
        let mut img = rgba_full(w, h, w, h);
        img.codec = codec;
        img
    }

    fn lands(core: &mut AppCore, item: usize, img: DecodedImage) {
        let kind = core.display_kind();
        let (epoch, of) = (core.epoch, core.content_gen);
        let it = crate::decode_pool::Outcome::synthetic(item, epoch, of, kind, Ok(img));
        core.pending_uploads.push(it);
        core.drain_results();
    }

    /// Two RAW photos and a JPEG between them, all in memory, and the first one on the screen with all that's known about it.
    fn parked() -> AppCore {
        let mut core = on_screen(0);
        core.fit = Some(FitBox {
            max_width: 200,
            max_height: 200,
        });
        core.ring = ResidentRing::new(6);
        core.target_item = Some(0);
        core.targets = vec![0, 1, 2];
        for (item, codec) in [
            (0, blaze_decode::RAW_PREVIEW),
            (1, "JPEG"),
            (2, "RAW preview"),
        ] {
            lands(&mut core, item, picture(160, 100, codec));
        }
        core.recognized_text.insert(0, Default::default());
        core.descriptions.insert(0, Ok("A lake".into()));
        assert!([0, 1, 2].iter().all(|i| core.display_slot(*i).is_some()));
        core
    }

    /// The file hasn't changed, so what somebody has waited for stays. What's in memory shows until the other picture is there, and a JPEG isn't touched at all.
    #[test]
    fn a_switch_throws_nothing_away() {
        let _look = blaze_decode::force_raw_look(blaze_decode::RawLook::Preview);
        let mut core = parked();
        let of = core.content_gen;
        core.show_side(Side::Source);
        assert_eq!(
            core.content_gen, of,
            "it's the same folder with the same files"
        );
        assert!(core.recognized_text.contains_key(&0) && core.descriptions.contains_key(&0));
        assert!([0, 1, 2].iter().all(|i| core.display_slot(*i).is_some()));
        let old: Vec<bool> = (0..3).map(|i| core.preview_resident.contains(&i)).collect();
        assert_eq!(old, [true, false, true], "only those are made anew");
        // The other picture comes, with its own size and words.
        lands(&mut core, 0, picture(180, 120, "RAW"));
        assert!(!core.preview_resident.contains(&0));
        let meta = core.current.as_ref().unwrap();
        assert_eq!((meta.w, meta.h, meta.codec), (180, 120, "RAW"));
        assert!(core.recognized_text.contains_key(&0) && core.descriptions.contains_key(&0));
    }

    /// Both are ready, so each of them is there in the same step, and as large as the other one.
    #[test]
    fn a_picture_thats_ready_is_there_at_once() {
        let _look = blaze_decode::force_raw_look(blaze_decode::RawLook::Preview);
        let mut core = parked();
        let both = |core: &AppCore| Both {
            item: 0,
            of: core.content_gen,
            fit: core.fit.unwrap(),
            since: core.now,
            pictures: [
                Some(Arc::new(picture(160, 100, blaze_decode::RAW_PREVIEW))),
                Some(Arc::new(picture(180, 120, "RAW"))),
            ],
            job: None,
        };
        core.raw.both = Some(both(&core));
        for (side, codec) in [
            (Side::Source, "RAW"),
            (Side::Preview, blaze_decode::RAW_PREVIEW),
            (Side::Source, "RAW"),
        ] {
            core.show_side(side);
            assert_eq!(core.current.as_ref().unwrap().codec, codec);
            assert!(!core.preview_resident.contains(&0), "nothing is waited for");
        }
        // Made for another window, they're of no use.
        core.fit = Some(FitBox {
            max_width: 300,
            max_height: 300,
        });
        core.show_side(Side::Preview);
        assert_eq!(core.current.as_ref().unwrap().codec, "RAW");
        assert!(core.preview_resident.contains(&0));
    }

    /// At 100%, both have another number of pixels. The same part of the photo stays in the window, and the first one is at 100% again.
    #[test]
    fn a_switch_at_100_percent_shows_the_same_part() {
        let _look = blaze_decode::force_raw_look(blaze_decode::RawLook::Preview);
        let mut core = parked();
        core.view.mode = ScaleMode::Original;
        (core.view.zoom, core.view.pan) = (1.0, [30.0, -12.0]);
        lands(&mut core, 0, picture(1600, 1000, blaze_decode::RAW_PREVIEW));
        core.show_side(Side::Source);
        lands(&mut core, 0, picture(6400, 4000, "RAW"));
        assert_eq!((core.view.zoom, core.view.pan), (0.25, [30.0, -12.0]));
        core.show_side(Side::Preview);
        lands(&mut core, 0, picture(1600, 1000, blaze_decode::RAW_PREVIEW));
        assert_eq!((core.view.zoom, core.view.pan), (1.0, [30.0, -12.0]));
    }

    /// A file with the camera's picture in it, and how often somebody has read all of it.
    struct Counts(Vec<u8>, AtomicUsize, &'static str);

    impl ItemSource for Counts {
        fn len(&self) -> usize {
            2
        }
        fn name(&self, i: usize) -> &str {
            match (self.2, i) {
                ("a", 0) => "counted/a.ARW",
                ("a", _) => "counted/b.ARW",
                _ => "counted too/c.ARW",
            }
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            self.1.fetch_add(1, Ordering::Relaxed);
            Ok(self.0.clone())
        }
        fn bytes_prefix(&self, _: usize, max: usize) -> std::io::Result<Vec<u8>> {
            Ok(self.0[..max.min(self.0.len())].to_vec())
        }
    }

    fn counts(folder: &'static str) -> Counts {
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(1200, 800, image::Rgb([90, 120, 30]))
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let begins = b"II*\0\x08\0\0\0\0\0\0\0\0\0";
        let file = [&begins[..], jpeg.get_ref()].concat();
        Counts(file, AtomicUsize::new(0), folder)
    }

    /// Somebody stops at a photo, and both are made from one read. This file has only the camera's in it, so that's the one there is.
    #[test]
    fn whoever_stops_has_both_soon() {
        let _look = blaze_decode::force_raw_look(blaze_decode::RawLook::Preview);
        let mut core = parked();
        let source = Arc::new(counts("b"));
        core.source = Arc::clone(&source) as Arc<dyn ItemSource>;
        core.presented_epoch = Some(core.epoch);
        let end = Instant::now() + Duration::from_secs(20);
        let done = |core: &AppCore| {
            let both = core.raw.both.as_ref();
            both.is_some_and(|b| b.pictures[0].is_some() && b.job.is_some())
        };
        let begun = Instant::now();
        core.now = begun;
        core.tick_raw(begun);
        assert!(
            core.raw.both.as_ref().unwrap().job.is_none(),
            "not for a photo that somebody goes past"
        );
        while !done(&core) {
            let now = Instant::now();
            assert!(now < end);
            core.now = now;
            core.tick_raw(now);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(source.1.load(Ordering::Relaxed), 1);
        // Somebody goes on, and nothing of it stays.
        core.source = Arc::new(Named(&["a.jpg", "b.jpg", "c.jpg"]));
        core.tick_raw(core.now);
        assert!(core.raw.both.is_none() && !core.raw.files);
    }

    /// From a network drive, each time takes seconds (the owner, 2027-01-02).
    #[test]
    fn the_file_is_read_once_for_both() {
        let source = counts("a");
        crate::raw_files::at(&source, 0);
        let read = || source.1.load(Ordering::Relaxed);
        for look in [RawLook::Preview, RawLook::Developed, RawLook::Preview] {
            let _look = blaze_decode::force_raw_look(of_decoder(look));
            for passing in [true, false] {
                let img = crate::engine::decode_item(&source, 0, None, passing).unwrap();
                assert_eq!((img.width, img.height), (1200, 800));
            }
        }
        assert_eq!(read(), 1);
        // A photo that's only gone past pushes nothing out, and isn't kept.
        for _ in 0..2 {
            crate::engine::decode_item(&source, 1, None, true).unwrap();
        }
        assert_eq!(read(), 3);
        crate::engine::decode_item(&source, 0, None, false).unwrap();
        assert_eq!(read(), 3);
    }
}
