//! Commands that read a library photo's own file (task #88): Copy and Copy Text wait for it.
//!
//! The file is usually not here, and only browsing's rules bring it. So such a command keeps the
//! photo it was given, has its file fetched, and finishes for that photo even if someone has moved
//! on. What isn't built for libraries yet says so.

use super::*;
use crate::frame_capture::{CopyJob, FrameSource};
use crate::library_fetch::{Errand, LibraryFetch, Want, REST};
use crate::library_view::Written;
use blaze_source::library::{HeldFile, LibraryKind, LibrarySource};

const NO_FILE: &str = "Couldn't get the original photo";
pub(super) const NO_VIDEO_EXPORT: &str = "Exporting from a library's videos isn't supported yet";
const LOADING: &str = "Loading the original photo…";
const ONE_FRAME: &str = "This image has only one frame";
const NO_VIDEO_TEXT: &str = "Text can't be read from a library's videos yet.";
pub(super) const TEXT_NEEDS_FILE: &str =
    "Text is read from the original photo. Zoom in to load it.";

/// Whether a file that should be animated is a still after all. Animated JPEG XL isn't recognized by
/// its header, so nothing is said about those.
pub(super) fn one_frame(file: &HeldFile) -> bool {
    &*file.ext != "jxl" && blaze_decode::detect_animation(&file.bytes).is_none()
}

impl AppCore {
    /// Whether `item` is a library's photo whose file isn't in memory.
    pub(super) fn file_not_here(&self, item: usize) -> bool {
        self.source.remote() && self.source.size_hint(item).is_none()
    }

    pub(super) fn library_video(&self, item: usize) -> bool {
        let known = self.source.library_item(item);
        known.is_some_and(|i| matches!(i.kind, LibraryKind::Video { .. }))
    }

    pub(super) fn library_live_photo(&self, item: usize) -> bool {
        let known = self.source.library_item(item);
        known.is_some_and(|i| i.kind == LibraryKind::LivePhoto)
    }

    /// Whether it's animated, as far as anyone knows. The library's word counts until the file has been
    /// here: Photos says it of every GIF, also of one with a single frame.
    pub(super) fn library_animation(&self, item: usize) -> bool {
        let known = self.source.library_item(item);
        let still = |lib: &LibraryFetch| lib.moves.get(&item) == Some(&false);
        known.is_some_and(|i| i.kind == LibraryKind::Animated)
            && !self.library.as_ref().is_some_and(still)
    }

    /// Whether the file is about to say if it's really animated. When it's on this Mac, that takes a
    /// moment. Nobody should be told to press P and then find that it does nothing.
    pub(super) fn animation_unsure(&self, item: usize) -> bool {
        let Some(lib) = self.library.as_ref() else {
            return false;
        };
        self.library_animation(item)
            && !lib.moves.contains_key(&item)
            && !lib.has_failed(item, Want::Here)
            && lib.visit.lasted(self.now) < REST
    }

    /// What kind of file the photo on screen is, going by what the library says. Its own file may
    /// not be here.
    pub(super) fn library_format(&self) -> Option<std::borrow::Cow<'static, str>> {
        let lib = self.library.as_ref().filter(|_| self.source.remote())?;
        let known = lib.formats.get(&self.displayed_item?)?;
        Some(match &*known.ext {
            "heic" | "heif" => "HEIC".into(),
            "jpg" | "jpeg" => "JPEG".into(),
            "tif" | "tiff" => "TIFF".into(),
            "webp" => "WebP".into(),
            other => other.to_uppercase().into(),
        })
    }

    /// The time zone a photo was taken in, from the nearest place. `None` when that's not known: then
    /// this computer's has to do.
    ///
    /// Photos itself knows it from macOS 27.3 on (`PHAssetExtendedMetadata.timeZone`), also for photos
    /// without a location. That should come first, as soon as there's a Mac to try it on (task #270).
    fn library_zone(&self, item: usize) -> Option<&'static str> {
        let id = &self.source.library_item(item)?.id;
        let (view, places) = (self.library_view.as_ref()?, crate::places::ready()?);
        if let Some(zone) = view.zones.borrow().get(id) {
            return *zone;
        }
        let zone = view.library.taken_at(id).and_then(|(lat, lon)| {
            let spot = ((lat * 100.0).round() as i32, (lon * 100.0).round() as i32);
            let mut spots = view.spots.borrow_mut();
            *spots.entry(spot).or_insert_with(|| places.zone(lat, lon))
        });
        view.zones.borrow_mut().insert(id.clone(), zone);
        zone
    }

    /// When the photo was taken, in seconds since 1970 on the clock where that was.
    pub(super) fn library_local(&self, item: usize) -> Option<i64> {
        let taken = self.source.library_item(item)?.taken?;
        let library = &self.library_view.as_ref()?.library;
        Some(taken + library.utc_offset(taken, self.library_zone(item)))
    }

    /// The same, as people here write it.
    pub(super) fn library_date(&self, item: usize) -> Option<String> {
        let known = self.source.library_item(item)?;
        let (taken, zone) = (known.taken?, self.library_zone(item));
        let view = self.library_view.as_ref()?;
        let mut date = view.date.borrow_mut();
        let same = |d: &Written| (&d.id, d.zone, d.taken) == (&known.id, zone, taken);
        if !date.as_ref().is_some_and(same) {
            *date = Some(Written {
                id: known.id.clone(),
                zone,
                taken,
                text: view.library.date_text(taken, zone),
            });
        }
        date.as_ref()?.text.clone()
    }

    /// The clock a photo was taken by, when it said something else than this computer's, and when that
    /// was.
    fn other_clock(&self, item: usize) -> Option<(i64, &'static str)> {
        let taken = self.source.library_item(item)?.taken?;
        let zone = self.library_zone(item)?;
        let library = &self.library_view.as_ref()?.library;
        let differs = library.utc_offset(taken, Some(zone)) != library.utc_offset(taken, None);
        differs.then_some((taken, zone))
    }

    /// The date for Details, where there's room for the name of the clock: "(Edmonton time)".
    pub(super) fn library_date_in_full(&self, item: usize) -> Option<String> {
        let date = self.library_date(item)?;
        Some(match self.other_clock(item) {
            Some((_, zone)) => format!("{date} ({})", crate::dates::clock_name(zone)),
            None => date,
        })
    }

    /// The date for the info line, where there isn't: "MDT".
    pub(super) fn library_date_in_line(&self, item: usize) -> Option<String> {
        let date = self.library_date(item)?;
        let library = &self.library_view.as_ref()?.library;
        let clock = self.other_clock(item);
        Some(
            match clock.and_then(|(at, zone)| library.clock_code(at, zone)) {
                Some(code) => format!("{date} {code}"),
                None => date,
            },
        )
    }

    /// And in short, for its thumbnail.
    pub(super) fn library_stamp(&self, item: usize) -> Option<String> {
        self.library_local(item).map(crate::dates::stamp)
    }

    /// Only the day, for a thumbnail too narrow for [`thumbnail_name`](Self::thumbnail_name) when
    /// that's a date.
    pub fn thumbnail_day(&self, item: usize) -> Option<String> {
        let stamp = self.library_stamp(item)?;
        let day = stamp.split(' ').next()?;
        self.source.name(item).is_empty().then(|| day.to_string())
    }

    /// The name of the spot where the photo was taken. Looked up on this computer.
    pub(super) fn library_spot(&self, item: usize) -> Option<String> {
        let id = &self.source.library_item(item)?.id;
        let (view, places) = (self.library_view.as_ref()?, crate::places::ready()?);
        let mut spot = view.spot.borrow_mut();
        if spot.as_ref().is_none_or(|(of, _)| of != id) {
            let at = view.library.taken_at(id);
            *spot = Some((id.clone(), at.and_then(|(lat, lon)| places.name(lat, lon))));
        }
        spot.as_ref()?.1.clone()
    }

    /// Whether a library's photo is in its shared part (task #302).
    pub(super) fn library_shared(&self, item: usize) -> bool {
        let Some((known, view)) = self
            .source
            .library_item(item)
            .zip(self.library_view.as_ref())
        else {
            return false;
        };
        let mut shared = view.shared.borrow_mut();
        match shared.as_ref() {
            Some((of, yes)) if *of == known.id => *yes,
            _ => {
                let yes = view.library.is_shared(&known.id);
                *shared = Some((known.id.clone(), yes));
                yes
            }
        }
    }

    /// What the library itself says about the photo, for Details. Nothing here needs its file.
    pub(super) fn library_rows(&self, item: usize) -> Vec<DetailRow> {
        let Some(known) = self.source.library_item(item) else {
            return Vec::new();
        };
        let pair = |label: &str, value: String| DetailRow::Pair {
            label: label.into(),
            value,
        };
        let mut rows = Vec::new();
        let kind = match known.kind {
            LibraryKind::Photo => "Photo",
            LibraryKind::LivePhoto => "Live Photo",
            LibraryKind::Animated if self.library_animation(item) => "Animated Image",
            LibraryKind::Animated => "Photo",
            LibraryKind::Video { .. } => "Video",
        };
        let burst = self.burst_size(item).map(|n| format!("Burst of {n}"));
        rows.push(pair("Kind", burst.unwrap_or(kind.into())));
        let taken = self.library_date_in_full(item);
        rows.extend(taken.map(|when| pair("Taken", when)));
        rows.extend(self.library_spot(item).map(|name| pair("Place", name)));
        if self.library_shared(item) {
            rows.push(pair("Library", "Shared".into()));
        }
        if let LibraryKind::Video { seconds } = known.kind {
            let length = crate::export_panel::clock_label(seconds.into());
            rows.push(pair("Length", length));
        }
        if self.is_favorite(item) {
            rows.push(pair("Favorite", "Yes".into()));
        }
        rows
    }

    /// Why something that reads `item`'s own file has to wait, or can't. `None` = the file is here,
    /// or this isn't a library.
    pub(super) fn waits_for_file(&self, item: usize) -> Option<&'static str> {
        if !self.file_not_here(item) {
            return None;
        }
        let lib = self.library.as_ref();
        let failed = lib.is_none_or(|l| l.has_failed(item, Want::Full));
        Some(if failed { NO_FILE } else { LOADING })
    }

    /// What the Text tab says while there's no file to read.
    pub(super) fn no_text_yet(&self) -> &'static str {
        let lib = self.library.as_ref();
        let coming = lib
            .is_some_and(|l| l.visit.wants_full && Some(l.visit.item) == Some(self.displayed_item));
        match self.displayed_item.and_then(|i| self.waits_for_file(i)) {
            _ if self.displayed_item.is_some_and(|i| self.library_video(i)) => NO_VIDEO_TEXT,
            Some(why) if coming => why,
            _ => TEXT_NEEDS_FILE,
        }
    }

    /// Whether the Text tab is on screen.
    /// Details is open and couldn't read the photo's file yet. One that came ahead of time is let go
    /// of as soon as there's a picture of it.
    pub(super) fn details_lack_the_file(&self, item: usize) -> bool {
        !self.panels.hidden
            && self.panels.inspector == Some(InspectorTab::Details)
            && !self.exif_cache.contains_key(&item)
    }

    pub(super) fn text_tab_open(&self) -> bool {
        !self.panels.hidden && self.panels.inspector == Some(InspectorTab::Text)
    }

    /// What a library's photo is called as a file, as far as someone has looked.
    pub(super) fn library_file_name(&self, item: usize) -> Option<&str> {
        let lib = self.library.as_ref().filter(|_| self.source.remote())?;
        lib.formats.get(&item)?.name.as_deref()
    }

    /// The name an export of `item` goes by, with the extension its file is decoded as. A library's
    /// photo has one too, also while its file is still on its way.
    pub(super) fn export_name(&self, item: usize) -> String {
        let name = self.source.name(item);
        let Some(lib) = self.library.as_ref().filter(|_| self.source.remote()) else {
            return name.to_string();
        };
        let known = lib.formats.get(&item);
        let name = known.and_then(|k| k.name.as_deref()).unwrap_or(name);
        let stem = Path::new(name).file_stem().and_then(|s| s.to_str());
        let stem = stem.filter(|s| !s.is_empty()).unwrap_or("Photo");
        let file = lib.files.get(item).map(|f| f.ext);
        match file.or_else(|| known.map(|k| k.ext.clone())) {
            Some(ext) => format!("{stem}.{ext}"),
            None => stem.to_string(),
        }
    }

    /// What tells `item` from another photo of the same name, where there's no path that does: a
    /// camera calls thousands of them IMG_0001.
    pub(super) fn export_identity(&self, item: usize) -> Option<PathBuf> {
        let photo = self.source.stable_id(item).filter(|_| self.source.remote());
        photo
            .map(PathBuf::from)
            .or_else(|| self.source.container().map(Path::to_path_buf))
    }

    /// The deck a worker should read `item` from, and where in it. For a library that's one with just
    /// this photo: its file leaves the real deck as soon as someone moves on.
    pub(super) fn deck_to_read(&self, item: usize) -> (Arc<dyn ItemSource>, usize) {
        let held = self.library.as_ref().filter(|_| self.source.remote());
        match held.and_then(|l| l.files.get(item)) {
            Some(file) => (Arc::new(LibrarySource::just(file)), 0),
            None => (Arc::clone(&self.source), item),
        }
    }

    /// Whether a copy command will only say that it can't. It replaces nothing then.
    pub(super) fn copy_is_refused(&self, action: Action) -> bool {
        matches!(action, Action::Copy | Action::CopyImageText)
            && self.displayed_item.is_some_and(|i| self.library_video(i))
    }

    /// Someone copied something else: a copy that's still on its way must not replace it.
    pub(super) fn forget_other_copies(&mut self) {
        self.frame_capture.copy = None;
        if let Some(lib) = &mut self.library {
            lib.errands.clear();
        }
        // The same for what's still being read. It's worth finishing for the panel, not for the
        // clipboard.
        if let Some(scan) = &mut self.text_scan {
            scan.copy_when_done = false;
        }
        if let Some(scan) = &mut self.describe_scan {
            scan.copy_when_done = false;
        }
        self.details_desk.copy = None;
    }

    /// Do `errand` for the photo `item`, now if its file is here. Returns false outside a library.
    /// A newer one of the same kind takes the place of one that's still waiting.
    pub(super) fn run_errand(&mut self, item: usize, errand: Errand) -> bool {
        if !self.source.remote() {
            return false;
        }
        if self.library_video(item) {
            self.show_toast("Copying from a library's videos isn't supported yet");
            return true;
        }
        let Some(lib) = self.library.as_mut() else {
            self.show_toast(NO_FILE);
            return true;
        };
        lib.errands.retain(|(_, e)| !e.same_kind(&errand));
        match lib.files.get(item) {
            Some(file) => self.finish_errand(item, errand, file),
            None => {
                // Someone asked, so earlier failures don't count.
                lib.worked(item, Want::Full);
                lib.errands.push((item, errand));
                self.show_toast(LOADING);
            }
        }
        true
    }

    /// The file is here. The worker gets a deck of its own with just this photo, because the file
    /// leaves the real one as soon as someone moves on.
    pub(super) fn finish_errand(&mut self, item: usize, errand: Errand, file: HeldFile) {
        let deck: Arc<dyn ItemSource> = Arc::new(LibrarySource::just(file));
        match errand {
            Errand::Copy(rot) => {
                let job = CopyJob {
                    source: deck,
                    item: 0,
                    rot,
                    with_file: false,
                    seen: None,
                };
                self.start_copy(job, FrameSource::Still);
            }
            Errand::CopyText(rot) => {
                self.scan_text_in(deck, 0, item, FrameSource::Still, rot);
                if let Some(scan) = self.text_scan.as_mut() {
                    scan.copy_when_done = true;
                }
                self.show_toast("Reading text…");
            }
            // Whoever has moved on since doesn't want it any more.
            Errand::Animate(want) => {
                let here = self.displayed_item == Some(item) && self.target_item == Some(item);
                if here && self.playback.is_none() {
                    match self.has_motion(item) {
                        true => self.start_animation_decode(item, want),
                        false => self.show_toast(ONE_FRAME),
                    }
                }
            }
        }
    }

    /// Someone waits for these, and their file won't come.
    pub(super) fn give_up_errands(&mut self, lost: usize) {
        if lost > 0 {
            self.show_toast(NO_FILE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::library_fetch::tests::{rig, Does, Rig, LAPTOP};
    use crate::app_core_impl::test_support::{clipboard_text_effects, text_result};
    use crate::library_fetch::{Downloads, Event};
    use blaze_source::library::LibraryItem;

    fn file(width: u32) -> Event {
        let mut bytes = Vec::new();
        let mut e = png::Encoder::new(&mut bytes, width, 10);
        e.set_color(png::ColorType::Rgb);
        let pixels = vec![200; width as usize * 30];
        let mut w = e.write_header().unwrap();
        w.write_image_data(&pixels).unwrap();
        w.finish().unwrap();
        Event::File(HeldFile {
            bytes: Arc::new(bytes),
            ext: "png".into(),
        })
    }

    /// Browsing answers, originals only when a test sends one.
    fn browsing() -> Rig {
        let mut r = rig(50, Does::Answers, Does::Answers, Does::Never, LAPTOP);
        r.core.native_toast = true;
        r.pass(400);
        assert!(r.started(Want::Full).is_empty());
        r
    }

    fn toast(r: &Rig) -> String {
        let t = r.core.toast_native.as_ref();
        t.map_or(String::new(), |t| t.message.clone())
    }

    /// Let real workers finish, and say how wide the picture on the clipboard is. Up to 20 s: 2000 polls of a
    /// millisecond weren't enough on a busy computer (task #354).
    fn copied(r: &mut Rig) -> Option<u32> {
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            r.core.poll_frame_copy();
            for e in &r.core.effects {
                if let contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Image {
                    w,
                    ..
                }) = e
                {
                    return Some(*w);
                }
            }
            r.core.frame_capture.copy.as_ref()?;
            std::thread::sleep(Duration::from_millis(1));
        }
        None
    }

    #[test]
    fn a_copy_finishes_for_its_own_photo_however_far_someone_has_gone() {
        let mut r = browsing();
        r.core.copy_image();
        r.pass(50);
        assert_eq!(toast(&r), "Loading the original photo…");
        assert_eq!(r.started(Want::Full), vec![0]);
        for _ in 0..30 {
            r.core.advance(Nav::Forward);
            r.pass(50);
        }
        assert_eq!(
            r.started(Want::Full),
            vec![0],
            "asked once, and only for it"
        );
        let before = r.core.displayed_item;
        r.send(r.tokens(Want::Full)[0], file(30));
        r.core.tick();
        assert_eq!(copied(&mut r), Some(30));
        assert_eq!(r.core.displayed_item, before);
        assert!(!r.files.has(0), "it isn't kept for a photo that's gone");
        let decoded = r.core.pool.enqueued();
        assert!(
            decoded.is_empty(),
            "nor decoded for the screen: {decoded:?}"
        );
        r.pass(1000);
        assert_eq!(r.started(Want::Full), vec![0]);
    }

    /// Two pictures of one pixel each, half a second apart.
    fn gif() -> Event {
        gif_of(2)
    }

    fn gif_of(frames: usize) -> Event {
        let mut bytes = b"GIF89a\x01\0\x01\0\x80\0\0\xFF\0\0\0\0\xFF".to_vec();
        for color in [b"\x02\x02\x44\x01\0", b"\x02\x02\x4C\x01\0"]
            .iter()
            .take(frames)
        {
            bytes.extend(b"!\xF9\x04\0\x32\0\0\0,\0\0\0\0\x01\0\x01\0\0");
            bytes.extend(*color);
        }
        bytes.push(b';');
        Event::File(HeldFile {
            bytes: Arc::new(bytes),
            ext: "gif".into(),
        })
    }

    /// Three that the library calls animated. Their files come when a test sends them.
    fn animated(on_mac: bool) -> Rig {
        let mut r = just_opened(on_mac);
        r.pass(1450);
        r
    }

    fn just_opened(on_mac: bool) -> Rig {
        let mut r = rig(3, Does::Answers, Does::Answers, Does::Never, LAPTOP);
        r.core.native_toast = true;
        r.on_mac(on_mac);
        open_animated(&mut r);
        r
    }

    fn open_animated(r: &mut Rig) {
        let item = |i: usize| LibraryItem {
            id: format!("a-{i}").into(),
            width: 240,
            height: 180,
            kind: LibraryKind::Animated,
            ..Default::default()
        };
        let deck = LibrarySource::new((0..3).map(item).collect(), r.files.clone());
        let deck = Arc::new(deck);
        r.core
            .install_playlist(deck, "x".into(), None, false, 0, false);
        r.pass(50);
    }

    /// Until `there` says so. The worker with the pictures is a real one, and slow the first time.
    fn wait_for(r: &mut Rig, there: impl Fn(&AppCore) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !there(&r.core) {
            assert!(Instant::now() < end, "it never came");
            std::thread::sleep(Duration::from_millis(1));
            r.pass(1);
        }
    }

    fn plays(r: &mut Rig) -> (bool, usize) {
        wait_for(r, |core| core.playback.is_some());
        let playback = r.core.playback.as_ref().unwrap();
        (playback.is_playing(), playback.index())
    }

    #[test]
    fn p_plays_an_animation_from_icloud_once_its_file_is_here() {
        let mut r = animated(false);
        assert_eq!(
            r.core.play_hint_kind(),
            2,
            "it can be told without the file"
        );
        assert!(r.core.play_hint_seq > 0 && r.core.current_has_motion());
        assert!(r.started(Want::Full).is_empty() && r.core.info_line_is_animated());
        r.core.toggle_play_pause();
        r.pass(50);
        assert_eq!(toast(&r), "Loading the original photo…");
        assert_eq!(r.started(Want::Full), vec![0]);
        r.send(r.tokens(Want::Full)[0], gif());
        assert_eq!(plays(&mut r), (true, 0));
        assert_eq!(r.core.play_hint_kind(), 0);
    }

    #[test]
    fn an_animation_on_this_mac_is_ready_before_anyone_presses_p() {
        let mut r = animated(true);
        r.send(*r.tokens(Want::Here).last().unwrap(), gif());
        wait_for(&mut r, |core| core.prepared.is_some());
        assert!(r.core.playback.is_none(), "nothing starts by itself");
        r.core.toggle_play_pause();
        assert!(r.core.playback.as_ref().unwrap().is_playing(), "at once");
        assert_eq!(toast(&r), "");
        assert!(r.started(Want::Full).is_empty());
    }

    /// The library calls it a photo. Its file says otherwise, once it's here.
    #[test]
    fn a_file_can_turn_out_to_be_animated() {
        let mut r = browsing();
        assert!(!r.core.current_has_motion() && r.core.play_hint_kind() == 0);
        let mut image = crate::app_core_impl::test_support::rgba_full(480, 360, 480, 360);
        image.animated = Some(blaze_decode::AnimationKind::Webp);
        let (epoch, deck) = (r.core.epoch, r.core.content_gen);
        let whole = blaze_core::RepKind::Original;
        let landed = Outcome::synthetic(0, epoch, deck, whole, Ok(image));
        r.core.pending_uploads.push(landed);
        r.pass(50);
        assert!(r.core.current_has_motion() && r.core.play_hint_kind() == 2);
    }

    /// Its picture came ahead of time, so nothing else would fetch the file for it.
    #[test]
    fn the_next_animation_is_ready_soon_after_someone_gets_there() {
        let mut r = animated(true);
        let asked = |r: &Rig, i| r.started(Want::Here).iter().filter(|&&n| n == i).count();
        r.send(*r.tokens(Want::Here).last().unwrap(), gif());
        wait_for(&mut r, |core| core.prepared.is_some());
        r.pass(3000);
        assert_eq!(asked(&r, 1), 1, "ahead of time");
        r.send(*r.tokens(Want::Here).last().unwrap(), gif());
        r.pass(500);
        r.files.keep(|_| false);
        r.core.advance(Nav::Forward);
        r.pass(1000);
        assert_eq!((r.core.displayed_item, asked(&r, 1)), (Some(1), 2));
        r.send(*r.tokens(Want::Here).last().unwrap(), gif());
        wait_for(&mut r, |core| {
            core.prepared.as_ref().is_some_and(|p| p.item == 1)
        });
    }

    fn kind_in_details(r: &Rig) -> String {
        let rows = r.core.library_rows(r.core.displayed_item.unwrap());
        let kind = rows.into_iter().find_map(|row| match row {
            DetailRow::Pair { label, value } if label == "Kind" => Some(value),
            _ => None,
        });
        kind.unwrap()
    }

    /// Photos calls every GIF animated, also one with a single frame (the owner's, 2026-12-24).
    #[test]
    fn one_frame_isnt_an_animation_whatever_the_library_says() {
        let mut r = just_opened(true);
        assert_eq!(kind_in_details(&r), "Animated Image");
        assert_eq!(r.core.play_hint_seq, 0, "its file is about to say");
        r.send(*r.tokens(Want::Here).last().unwrap(), gif_of(1));
        r.pass(2000);
        assert_eq!(r.core.play_hint_seq, 0, "so nobody was told to press P");
        assert_eq!(r.core.play_hint_kind(), 0);
        assert!(!r.core.current_has_motion() && !r.core.info_line_is_animated());
        assert_eq!(kind_in_details(&r), "Photo");
        r.core.toggle_play_pause();
        r.core.frame_step(1);
        r.pass(1000);
        assert!(r.core.anim_decode.is_none() && r.core.playback.is_none());
        assert_eq!(toast(&r), "", "as on any photo");
        assert!(r.started(Want::Full).is_empty());
    }

    #[test]
    fn the_hint_comes_as_soon_as_the_file_has_two_frames() {
        let mut r = just_opened(true);
        r.send(*r.tokens(Want::Here).last().unwrap(), gif());
        r.pass(50);
        assert_eq!((r.core.play_hint_seq, r.core.play_hint_kind()), (1, 2));
        // The next one isn't known yet. Coming back, this one is, also without its file.
        r.core.advance(Nav::Forward);
        r.pass(50);
        assert_eq!(r.core.play_hint_seq, 1);
        r.files.keep(|_| false);
        r.core.advance(Nav::Backward);
        r.pass(50);
        assert_eq!((r.core.displayed_item, r.core.play_hint_seq), (Some(0), 2));
    }

    #[test]
    fn a_still_stays_one_until_another_album_opens() {
        let mut r = just_opened(true);
        let asked = |r: &Rig| r.started(Want::Here).iter().filter(|&&n| n == 0).count();
        let once = asked(&r);
        r.send(*r.tokens(Want::Here).last().unwrap(), gif_of(1));
        r.pass(1000);
        r.core.advance(Nav::Forward);
        r.pass(1000);
        r.files.keep(|_| false);
        r.core.advance(Nav::Backward);
        r.pass(1000);
        assert_eq!(
            (r.core.displayed_item, r.core.play_hint_kind()),
            (Some(0), 0)
        );
        assert_eq!(asked(&r), once, "there's nothing left to find out");
        // Its first photo is another one.
        open_animated(&mut r);
        assert_eq!((r.core.play_hint_kind(), asked(&r)), (2, once + 1));
    }

    #[test]
    fn nothing_is_said_about_a_format_that_cant_be_told() {
        let file = |ext: &str| HeldFile {
            bytes: Arc::new(b"\xFF\x0A something".to_vec()),
            ext: ext.into(),
        };
        assert!(one_frame(&file("gif")) && !one_frame(&file("jxl")));
    }

    /// Without an answer, the library's word is all there is.
    #[test]
    fn the_hint_doesnt_wait_long_for_a_file() {
        let mut r = just_opened(true);
        r.pass(400);
        assert_eq!(r.core.play_hint_seq, 0);
        r.pass(100);
        assert_eq!((r.core.play_hint_seq, r.core.play_hint_kind()), (1, 2));
        // And when it isn't on this Mac, there's nothing to wait for.
        assert_eq!(just_opened(false).core.play_hint_seq, 1);
    }

    #[test]
    fn one_frame_from_icloud_is_said_once() {
        let press: [fn(&mut AppCore); 2] = [|c| c.toggle_play_pause(), |c| c.frame_step(1)];
        for press in press {
            let mut r = animated(false);
            press(&mut r.core);
            r.pass(50);
            assert_eq!(toast(&r), "Loading the original photo…");
            r.send(r.tokens(Want::Full)[0], gif_of(1));
            r.pass(50);
            assert_eq!(toast(&r), ONE_FRAME);
            assert!(r.core.anim_decode.is_none() && r.core.play_hint_kind() == 0);
            r.core.show_toast("something else");
            press(&mut r.core);
            r.pass(1000);
            assert_eq!(toast(&r), "something else");
            assert_eq!(r.started(Want::Full).len(), 1);
        }
    }

    /// Its file came ahead of time, so it's known before anyone gets there.
    #[test]
    fn the_next_photo_with_one_frame_never_shows_a_hint() {
        let mut r = animated(true);
        r.send(*r.tokens(Want::Here).last().unwrap(), gif());
        r.pass(3000);
        let hints = r.core.play_hint_seq;
        assert_eq!(r.started(Want::Here).last(), Some(&1), "ahead of time");
        r.send(*r.tokens(Want::Here).last().unwrap(), gif_of(1));
        r.pass(500);
        r.core.advance(Nav::Forward);
        r.pass(3000);
        assert_eq!(r.core.displayed_item, Some(1));
        assert_eq!((r.core.play_hint_seq, r.core.play_hint_kind()), (hints, 0));
    }

    #[test]
    fn a_step_shows_the_next_picture_and_stays_there() {
        let mut r = animated(false);
        r.core.frame_step(1);
        r.pass(50);
        r.send(r.tokens(Want::Full)[0], gif());
        assert_eq!(plays(&mut r), (false, 1));
    }

    /// Also one that was only in iCloud. Its file has to come anyway.
    #[cfg(target_os = "macos")]
    #[test]
    fn copying_an_animation_takes_the_whole_file() {
        let mut r = animated(false);
        r.core.copy_image();
        r.pass(50);
        r.send(r.tokens(Want::Full)[0], gif());
        r.core.tick();
        assert!(copied(&mut r).is_some());
        let whole = r.core.effects.drain(..).find_map(|e| match e {
            contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Image {
                animation,
                ..
            }) => animation,
            _ => None,
        });
        let Event::File(file) = gif() else {
            unreachable!()
        };
        let gif = blaze_decode::AnimationKind::Gif;
        assert_eq!(whole, Some((gif, file.bytes.to_vec())));
    }

    #[test]
    fn an_animation_that_someone_has_left_doesnt_start() {
        let mut r = animated(false);
        r.core.toggle_play_pause();
        r.pass(50);
        r.core.advance(Nav::Forward);
        r.pass(400);
        r.send(r.tokens(Want::Full)[0], gif());
        r.pass(1000);
        assert!(r.core.playback.is_none() && r.core.anim_decode.is_none());
        assert_eq!(r.core.displayed_item, Some(1));
    }

    /// The photo on screen is being used, and an earlier one's file arrives for its copy.
    #[test]
    fn a_file_for_a_copy_never_takes_the_place_of_the_one_on_screen() {
        let mut r = browsing();
        r.core.copy_image();
        r.pass(50);
        r.core.advance(Nav::Forward);
        r.pass(400);
        r.core.view.zoom = 2.0;
        r.pass(100);
        assert_eq!(r.started(Want::Full), vec![0, 1]);
        r.send(r.tokens(Want::Full)[0], file(30));
        r.core.poll_library(r.core.now);
        assert!(!r.files.has(0));
        assert_eq!(copied(&mut r), Some(30));
        r.send(r.tokens(Want::Full)[1], file(40));
        r.pass(200);
        assert!(r.files.has(1));
        assert!(r.core.ring.original_slot(1).is_some());
    }

    #[test]
    fn a_copy_of_the_photo_on_screen_makes_it_sharp_as_well() {
        let mut r = browsing();
        r.core.copy_image();
        r.pass(50);
        r.send(r.tokens(Want::Full)[0], file(30));
        r.core.tick();
        assert_eq!(copied(&mut r), Some(30));
        r.pass(100);
        assert_eq!(r.on_screen(), Some((0, LAPTOP.0)), "cut from the original");
        // The next one needs no download.
        r.core.effects.clear();
        r.core.copy_image();
        assert_eq!(copied(&mut r), Some(30));
        assert_eq!(r.started(Want::Full), vec![0]);
    }

    #[test]
    fn a_file_that_wont_come_is_said_and_the_next_copy_tries_again() {
        let mut r = browsing();
        r.core.copy_image();
        r.pass(50);
        r.send(r.tokens(Want::Full)[0], Event::Failed);
        r.pass(50);
        assert_eq!(toast(&r), NO_FILE);
        r.pass(120_000);
        assert_eq!(r.started(Want::Full).len(), 1, "nobody asked again");
        // Asking again is asked at once, however often it failed.
        for n in 2..8 {
            r.core.copy_image();
            r.pass(50);
            assert_eq!(r.started(Want::Full).len(), n);
            r.send(*r.tokens(Want::Full).last().unwrap(), Event::Failed);
            r.pass(50);
        }
        // Silence is a failure too, also for a photo that's gone.
        r.core.copy_image();
        r.pass(50);
        assert_eq!(r.started(Want::Full).len(), 8);
        r.core.advance(Nav::Forward);
        let said = (0..30).any(|_| {
            r.pass(1000);
            toast(&r) == NO_FILE
        });
        assert!(said);
        assert!(r.fetch().errands.is_empty());
    }

    #[test]
    fn the_last_copy_wins() {
        let mut r = browsing();
        r.core.copy_image();
        r.pass(50);
        let first = r.tokens(Want::Full)[0];
        r.core.advance(Nav::Forward);
        r.pass(50);
        r.core.copy_image();
        r.pass(50);
        assert_eq!(r.started(Want::Full), vec![0, 1]);
        r.send(first, file(30));
        r.pass(50);
        assert_eq!(copied(&mut r), None);
        r.send(r.tokens(Want::Full)[1], file(40));
        r.core.tick();
        assert_eq!(copied(&mut r), Some(40));
    }

    #[test]
    fn another_album_calls_a_copy_off_and_says_so() {
        let mut r = browsing();
        r.core.copy_image();
        r.pass(50);
        r.open_album(50, 0);
        r.pass(50);
        assert_eq!(toast(&r), NO_FILE);
        r.send(r.tokens(Want::Full)[0], file(30));
        r.pass(50);
        assert_eq!(copied(&mut r), None);
        // Its photo 0 is another photo.
        assert_eq!(r.started(Want::Full).len(), 1);
    }

    /// Copying is asking for this one photo, so the setting for browsing doesn't matter.
    #[test]
    fn a_copy_may_use_the_internet_when_browsing_may_not() {
        let mut r = browsing();
        r.fetch().downloads = Downloads::Conserve;
        r.core.copy_image();
        r.pass(50);
        assert_eq!(r.started(Want::Full), vec![0]);
    }

    #[test]
    fn an_open_tab_downloads_nothing_and_says_what_it_needs() {
        let mut r = browsing();
        for _ in 0..5 {
            r.core.advance(Nav::Forward);
            r.pass(400);
            r.core.ensure_text_scan();
            assert!(r.core.text_scan.is_none());
        }
        assert!(r.started(Want::Full).is_empty());
        let TextBody::Ready { ocr_error, .. } = r.core.text_panel().body else {
            panic!("it would say \"Reading text…\" for good");
        };
        assert_eq!(ocr_error.as_deref(), Some(TEXT_NEEDS_FILE));
        let item = r.core.displayed_item.unwrap();
        assert!(r.core.export_blocked(item).is_some(), "nor for Export");
    }

    #[test]
    fn copying_text_reads_the_original() {
        let mut r = browsing();
        r.core.copy_image_text();
        r.pass(50);
        assert_eq!(r.started(Want::Full), vec![0]);
        r.core.advance(Nav::Forward);
        r.pass(50);
        r.send(r.tokens(Want::Full)[0], file(30));
        r.core.tick();
        let scan = r.core.text_scan.as_ref().expect("it's being read");
        assert!(scan.copy_when_done && scan.item == 0);
    }

    /// A library's photo has no path and often no name, and an empty clipboard helps nobody.
    #[test]
    fn there_is_no_path_to_copy() {
        let mut r = browsing();
        r.core.copy_path();
        assert_eq!(toast(&r), "Photos in a library don't have a file path");
        let wrote = |e: &_| matches!(e, contract::CoreEffect::WriteClipboard(_));
        assert!(!r.core.effects.iter().any(wrote));
    }

    /// Someone has copied something newer in the meantime.
    #[test]
    fn an_older_copy_never_replaces_a_newer_one() {
        let mut r = browsing();
        r.core.dispatch_action(Action::Copy);
        r.pass(50);
        r.core.advance(Nav::Forward);
        r.pass(50);
        r.core
            .recognized_text
            .insert(1, text_result(&[], &["newer"]));
        r.core.dispatch_action(Action::CopyImageText);
        assert_eq!(clipboard_text_effects(&r.core).len(), 1);
        r.send(r.tokens(Want::Full)[0], file(30));
        r.pass(50);
        assert_eq!(copied(&mut r), None);
    }

    /// The file leaves the deck as soon as someone moves on, and the worker may not have read it yet.
    #[test]
    fn text_is_read_from_a_file_that_stays() {
        let mut r = browsing();
        r.core.view.zoom = 2.0;
        r.pass(50);
        r.send(r.tokens(Want::Full)[0], file(30));
        r.pass(100);
        assert!(r.files.has(0));
        let (deck, at) = r.core.deck_to_read(0);
        r.core.advance(Nav::Forward);
        r.pass(100);
        assert!(!r.files.has(0));
        assert!(deck.bytes(at).is_ok());
    }

    /// Opening Export is asking for this one photo, and the export goes on without the deck.
    #[test]
    fn export_waits_for_the_photo_and_then_has_all_it_needs() {
        let mut r = browsing();
        r.fetch().downloads = Downloads::Conserve;
        let item = r.core.displayed_item.unwrap();
        assert!(r.core.can_export(), "it can be asked for");
        r.core.export_enter_or_commit();
        r.pass(50);
        assert_eq!(r.core.export_blocked(item).as_deref(), Some(LOADING));
        assert!(
            r.core.preview_tick_key().is_none(),
            "nothing to preview yet"
        );
        let named = r.core.export_panel().source.unwrap().name;
        assert_eq!(named, "IMG_1234.heic");
        r.fetch().formats.clear();
        assert!(!r.core.export_name(item).is_empty(), "it always has a name");
        r.pass(50);
        assert_eq!(r.started(Want::Full), vec![item]);
        r.send(r.tokens(Want::Full)[0], file(30));
        r.pass(100);
        assert_eq!(r.core.export_blocked(item), None);
        r.core.export_commit();
        let asked = &r
            .core
            .export
            .suggesting
            .last()
            .expect("a save dialog")
            .request;
        // The original's name, and the format that's really in the file.
        assert_eq!(asked.name, "IMG_1234.png");
        assert_eq!((&asked.source_path, &asked.container), (&None, &None));
        let (deck, at) = (asked.source.clone(), asked.item);
        let identity = r.core.export_identity(item);
        r.core.advance(Nav::Forward);
        r.pass(100);
        assert!(deck.bytes(at).is_ok(), "someone has moved on");
        // The next photo has the same name.
        assert_ne!(r.core.export_identity(item + 1), identity);
        r.pass(400);
        assert_eq!(
            r.started(Want::Full),
            vec![item, item + 1],
            "the panel is still open"
        );
    }

    /// Its picture is still in memory, but its file isn't.
    #[test]
    fn a_photo_seen_again_can_be_exported_too() {
        let mut r = browsing();
        r.core.view.zoom = 2.0;
        r.pass(50);
        r.send(r.tokens(Want::Full)[0], file(30));
        r.pass(100);
        r.core.advance(Nav::Forward);
        r.pass(100);
        r.core.advance(Nav::Backward);
        r.pass(400);
        assert!(r.core.ring.original_slot(0).is_some() && !r.files.has(0));
        r.core.view.zoom = 2.0;
        r.pass(50);
        let decoded = r.core.pool.enqueued().len();
        r.core.export_enter_or_commit();
        r.pass(50);
        r.send(*r.tokens(Want::Full).last().unwrap(), file(30));
        r.pass(100);
        assert_eq!(r.core.export_blocked(0), None);
        assert_eq!(
            r.core.pool.enqueued().len(),
            decoded,
            "it's on screen already"
        );
    }

    #[test]
    fn a_photo_that_wont_come_cant_be_exported_and_that_is_said() {
        let mut r = browsing();
        r.core.export_enter_or_commit();
        r.pass(50);
        r.send(r.tokens(Want::Full)[0], Event::Failed);
        r.pass(50);
        assert_eq!(r.core.export_blocked(0).as_deref(), Some(NO_FILE));
        r.core.export_commit();
        assert_eq!(toast(&r), NO_FILE);
        assert!(r.core.export.suggesting.is_empty());
    }

    /// With the picture still in memory nothing else would bring the file back. Looking for it on
    /// this computer costs nothing, so the tab does, and downloads nothing.
    #[test]
    fn the_text_tab_looks_for_a_photo_seen_before() {
        for open in [false, true] {
            let mut r = browsing();
            r.core.view.zoom = 2.0;
            r.pass(50);
            r.send(r.tokens(Want::Full)[0], file(30));
            r.pass(100);
            r.core.advance(Nav::Forward);
            r.pass(100);
            r.core.advance(Nav::Backward);
            r.pass(100);
            let looked = |r: &Rig| r.started(Want::Here).iter().filter(|&&i| i == 0).count();
            let before = looked(&r);
            r.core.panels.inspector = open.then_some(InspectorTab::Text);
            r.pass(3000);
            assert_eq!(looked(&r) - before, usize::from(open));
            assert_eq!(r.started(Want::Full).len(), 1);
        }
    }
}
