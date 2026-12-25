//! The library fetcher against a photo library that misbehaves (task #88): slow, stuck, silent,
//! answering twice, late, roughly, or before it was asked properly. The renderer remembers what is
//! really on screen, and the window sleeps between events like a real one.

use super::*;
use crate::app_core_impl::test_support::{five_photos, rgba_full, test_core};
use crate::decode_pool::DecodePool;
use crate::library_fetch::{
    Connection, DiskSpace, Downloads, PhotoProvider, Reach, Sink, MAX_NETWORK, MAX_QUICK,
    MAX_TILES, UNATTENDED,
};
use blaze_source::library::{HeldFile, HeldFiles, LibraryItem, LibraryKind, LibrarySource};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

pub(crate) const LAPTOP: (u32, u32) = (2560, 1664);
const BIG: (u32, u32) = (5120, 2880);
const SMALL: (u32, u32) = (900, 600);
const PHOTO: (u32, u32) = (4032, 3024);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Does {
    Answers,
    Never,
    Fails,
    Twice,
    /// A tiny picture at once, and then nothing.
    RoughOnly,
    RoughFirst,
    /// A tiny picture as the final answer.
    Tiny,
}

struct Started {
    token: u64,
    item: usize,
    want: Want,
    reach: Reach,
}

/// A made-up photo library.
struct Fake {
    quick: Does,
    middle: Does,
    full: Does,
    /// The photos' files are on this computer. Otherwise they're all in the cloud.
    on_mac: AtomicBool,
    /// Photos keeps what it downloads for us.
    kept: Mutex<std::collections::HashSet<usize>>,
    disk: Mutex<DiskSpace>,
    connection: Mutex<Connection>,
    /// Only this photo misbehaves; the others answer.
    only: Option<usize>,
    /// From now on everything answers.
    well: AtomicBool,
    started: Mutex<Vec<Started>>,
    cancelled: AtomicUsize,
    sink: Mutex<Option<Sink>>,
}

fn answer(want: Want) -> Event {
    let small = |w, h| {
        let mut picture = rgba_full(w, h, PHOTO.0, PHOTO.1);
        picture.codec = blaze_decode::LIBRARY_PICTURE;
        Box::new(picture)
    };
    match want {
        Want::Quick | Want::Tile => Event::Picture(small(256, 192)),
        Want::Middle | Want::Local => Event::Picture(small(2048, 1536)),
        Want::Full | Want::Here => Event::File(HeldFile {
            bytes: Arc::new(b"photo".to_vec()),
            ext: "heic".into(),
        }),
        Want::Format => Event::Format(crate::library_fetch::Known {
            ext: "heic".into(),
            name: Some("IMG_1234.DNG".into()),
        }),
    }
}

fn tiny() -> Box<blaze_decode::DecodedImage> {
    Box::new(rgba_full(64, 48, PHOTO.0, PHOTO.1))
}

impl PhotoProvider for Fake {
    fn start(&self, token: u64, id: &str, want: Want, reach: Reach, sink: &Sink) {
        let item = id.rsplit('-').next().unwrap().parse().unwrap();
        self.started.lock().unwrap().push(Started {
            token,
            item,
            want,
            reach,
        });
        *self.sink.lock().unwrap() = Some(sink.clone());
        let does = match want {
            Want::Here | Want::Local
                if !self.on_mac.load(Ordering::Relaxed)
                    && !self.kept.lock().unwrap().contains(&item) =>
            {
                Does::Fails
            }
            _ if self.only.is_some_and(|i| i != item) || self.well.load(Ordering::Relaxed) => {
                Does::Answers
            }
            Want::Quick | Want::Tile | Want::Format => self.quick,
            Want::Middle => self.middle,
            Want::Full | Want::Here => self.full,
            Want::Local => Does::Answers,
        };
        if want == Want::Full && does == Does::Answers {
            self.kept.lock().unwrap().insert(item);
        }
        // Before `start` returns, the way PhotoKit may.
        match does {
            Does::Never => {}
            Does::Fails => sink.send(token, Event::Failed),
            Does::Answers => sink.send(token, answer(want)),
            Does::RoughOnly => sink.send(token, Event::Rough(tiny())),
            Does::RoughFirst => {
                sink.send(token, Event::Rough(tiny()));
                sink.send(token, answer(want));
            }
            Does::Tiny => sink.send(token, Event::Picture(tiny())),
            Does::Twice => {
                sink.send(token, answer(want));
                sink.send(token, answer(want));
            }
        }
    }

    fn disk_space(&self) -> DiskSpace {
        *self.disk.lock().unwrap()
    }

    fn connection(&self) -> Connection {
        *self.connection.lock().unwrap()
    }

    fn cancel(&self, _token: u64) {
        self.cancelled.fetch_add(1, Ordering::Relaxed);
    }
}

fn album(n: usize, files: &Arc<HeldFiles>) -> Arc<dyn ItemSource> {
    static ALBUM: AtomicUsize = AtomicUsize::new(0);
    let a = ALBUM.fetch_add(1, Ordering::Relaxed);
    let items = (0..n)
        .map(|i| LibraryItem {
            id: format!("{a}-{i}").into(),
            width: PHOTO.0,
            height: PHOTO.1,
            // All alike on purpose: nothing may go by a photo's name.
            name: Some("IMG_0001.HEIC".into()),
            ..Default::default()
        })
        .collect();
    Arc::new(LibrarySource::new(items, files.clone()))
}

/// Remembers what is really on screen, and can refuse.
#[derive(Default)]
pub(crate) struct Seen {
    slots: std::collections::HashMap<usize, (blaze_core::SlotIdentity, u32, u32)>,
    pub(crate) bound: Option<(blaze_core::SlotIdentity, u32, u32)>,
    pub(crate) view: blaze_render::ViewTransform,
    refuse_uploads: bool,
    refuse_derives: bool,
}
pub(crate) struct Recorder(pub(crate) Arc<Mutex<Seen>>);

impl blaze_render::Renderer for Recorder {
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
    fn clear_image(&mut self) {
        self.0.lock().unwrap().bound = None;
    }
    fn set_view(&mut self, view: blaze_render::ViewTransform) {
        self.0.lock().unwrap().view = view;
    }
    fn set_overlay(&mut self, _: Option<(&[u8], u32, u32)>, _: u32, _: u32) {}
    fn set_info_line(&mut self, _: Option<(&[u8], u32, u32)>, _: u32, _: blaze_render::HAlign) {}
    fn reserve_ring(&mut self, _: usize, _: u32, _: u32) {
        self.0.lock().unwrap().slots.clear();
    }
    fn remap_ring(&mut self, _: usize, remaps: &[blaze_core::SlotRemap]) -> Vec<usize> {
        let mut s = self.0.lock().unwrap();
        let mut old = std::mem::take(&mut s.slots);
        remaps
            .iter()
            .filter_map(|m| {
                s.slots.insert(m.to, old.remove(&m.from)?);
                Some(m.to)
            })
            .collect()
    }
    #[allow(clippy::too_many_arguments)]
    fn upload_slot(
        &mut self,
        slot: usize,
        _: &[u8],
        w: u32,
        h: u32,
        _: blaze_render::ColorTransform,
        _: bool,
        _: f32,
        _: bool,
        id: blaze_core::SlotIdentity,
    ) -> bool {
        let mut s = self.0.lock().unwrap();
        if s.refuse_uploads {
            return false;
        }
        s.slots.insert(slot, (id, w, h));
        true
    }
    fn derive_fit(
        &mut self,
        _source: blaze_render::DeriveSource,
        dst: usize,
        fit_w: u32,
        fit_h: u32,
        _kernel: u32,
        _mip_bias: i32,
        id: blaze_core::SlotIdentity,
    ) -> Option<blaze_render::DerivedFit> {
        let mut s = self.0.lock().unwrap();
        if s.refuse_derives {
            return None;
        }
        s.slots.insert(dst, (id, fit_w, fit_h));
        Some(blaze_render::DerivedFit {
            w: fit_w,
            h: fit_h,
            bytes: fit_w as u64 * fit_h as u64 * 8,
        })
    }
    fn present_slot(&mut self, slot: usize, id: blaze_core::SlotIdentity) -> bool {
        let mut s = self.0.lock().unwrap();
        let Some(&(have, w, h)) = s.slots.get(&slot).filter(|x| x.0 == id) else {
            return false;
        };
        s.bound = Some((have, w, h));
        true
    }
    fn surface_size(&self) -> (u32, u32) {
        (0, 0)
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
        (0, 0)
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

pub(crate) struct Rig {
    pub(crate) core: AppCore,
    fake: Arc<Fake>,
    pub(crate) files: Arc<HeldFiles>,
    seen: Arc<Mutex<Seen>>,
    wakes: Arc<AtomicUsize>,
    noticed: usize,
    ticks: usize,
}

pub(crate) fn rig(n: usize, quick: Does, middle: Does, full: Does, fit: (u32, u32)) -> Rig {
    rig_with(n, quick, middle, full, fit, None, false)
}

fn rig_with(
    n: usize,
    quick: Does,
    middle: Does,
    full: Does,
    fit: (u32, u32),
    only: Option<usize>,
    on_mac: bool,
) -> Rig {
    let fake = Arc::new(Fake {
        quick,
        middle,
        full,
        on_mac: AtomicBool::new(on_mac),
        kept: Mutex::default(),
        disk: Mutex::new(DiskSpace::Fair),
        connection: Mutex::default(),
        only,
        well: AtomicBool::new(false),
        started: Mutex::default(),
        cancelled: AtomicUsize::new(0),
        sink: Mutex::default(),
    });
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    let files = Arc::new(HeldFiles::default());
    let mut core = test_core();
    // The real pool. A photo gets here only once its whole file is in memory.
    let (pool, results) = DecodePool::new(
        2,
        1 << 30,
        Arc::new(|src, item, fit, _, _, _| {
            assert_eq!(fit, None);
            assert!(src.decode_name(item).unwrap().starts_with("photo."));
            src.bytes(item).expect("a pool job without its file");
            Ok(rgba_full(PHOTO.0, PHOTO.1, PHOTO.0, PHOTO.1))
        }),
    );
    (core.pool, core.results) = (pool, results);
    core.source = album(n, &files);
    core.playlist = Playlist::new(n, 0).with_cursor(0);
    core.ring = ResidentRing::new(24);
    core.ahead = 12;
    core.behind = 4;
    core.fit = Some(FitBox {
        max_width: fit.0,
        max_height: fit.1,
    });
    let seen = Arc::new(Mutex::new(Seen::default()));
    core.renderer = Some(Box::new(Recorder(seen.clone())));
    core.library = Some(LibraryFetch::new(
        fake.clone(),
        files.clone(),
        Arc::new(move || {
            w.fetch_add(1, Ordering::Relaxed);
        }),
    ));
    // Most tests are about one picture replacing another, and the one in between comes sooner. What
    // people get is in `resting_brings_the_whole_photo_in_one_step` and after.
    core.library.as_mut().unwrap().downloads = Downloads::Conserve;
    core.target_item = Some(0);
    core.request_prefetch();
    Rig {
        core,
        fake,
        files,
        seen,
        wakes,
        noticed: 0,
        ticks: 0,
    }
}

impl Rig {
    /// Let time pass the way a window does: a frame at a time while the core asks for frames,
    /// otherwise asleep until its next deadline or an answer.
    pub(crate) fn pass(&mut self, ms: u64) {
        let end = self.core.now + Duration::from_millis(ms);
        loop {
            self.core.tick();
            self.ticks += 1;
            let wake = self.core.effects.iter().rev().find_map(|e| match e {
                contract::CoreEffect::SetWake(w) => Some(*w),
                _ => None,
            });
            self.core.effects.clear();
            let lib = self.core.library.as_ref().expect("the library stays open");
            // One more for a photo that someone wants described.
            let most = MAX_NETWORK + usize::from(lib.picture_wanted.is_some());
            assert!(lib.running_count(|w| w.uses_network()) <= most);
            assert!(lib.running_count(|w| w == Want::Quick) <= MAX_QUICK);
            assert!(lib.running_count(|w| w == Want::Tile) <= MAX_TILES);
            if self.core.pool.has_work() || self.core.thumbs.working() {
                // Real workers, made-up time: let them finish before it moves on.
                std::thread::sleep(Duration::from_micros(50));
                continue;
            }
            if self.core.now >= end {
                return;
            }
            let frame = self.core.now + Duration::from_millis(8);
            let woken = self.wakes.load(Ordering::Relaxed);
            let next = if woken != self.noticed {
                self.noticed = woken;
                frame
            } else {
                wake.flatten()
                    .unwrap_or(end)
                    .max(self.core.now + Duration::from_millis(1))
            };
            self.core.now = next.min(end);
        }
    }

    pub(crate) fn connect(&self, connection: Connection) {
        *self.fake.connection.lock().unwrap() = connection;
    }

    /// How far each of these requests was allowed to go.
    pub(crate) fn reaches(&self, want: Want) -> Vec<Reach> {
        let all = self.fake.started.lock().unwrap();
        let these = all.iter().filter(|s| s.want == want);
        these.map(|s| s.reach).collect()
    }

    /// Whether the photos' files are on this computer.
    pub(crate) fn on_mac(&self, on: bool) {
        self.fake.on_mac.store(on, Ordering::Relaxed);
    }

    pub(crate) fn started(&self, want: Want) -> Vec<usize> {
        let l = self.fake.started.lock().unwrap();
        l.iter()
            .filter(|s| s.want == want)
            .map(|s| s.item)
            .collect()
    }

    pub(crate) fn tokens(&self, want: Want) -> Vec<u64> {
        let l = self.fake.started.lock().unwrap();
        l.iter()
            .filter(|s| s.want == want)
            .map(|s| s.token)
            .collect()
    }

    pub(crate) fn send(&self, token: u64, event: Event) {
        let sink = self.fake.sink.lock().unwrap().clone().unwrap();
        sink.send(token, event);
    }

    /// Whose picture is on screen, and how wide it is.
    pub(crate) fn on_screen(&self) -> Option<(usize, u32)> {
        let s = self.seen.lock().unwrap();
        s.bound.map(|(id, w, _)| {
            assert_eq!(
                id.content_gen, self.core.content_gen,
                "another deck's picture"
            );
            (id.item, w)
        })
    }

    fn best(&self, i: usize) -> Option<Size> {
        self.core.library.as_ref().unwrap().best.get(&i).copied()
    }

    pub(crate) fn fetch(&mut self) -> &mut LibraryFetch {
        self.core.library.as_mut().unwrap()
    }

    /// Where everything stands, for a failure's message.
    fn state(&self) -> String {
        let c = &self.core;
        let l = c.library.as_ref().unwrap();
        let i = c.target_item.unwrap_or(0);
        format!(
            "photo {i}: on screen {:?} as {:?}, wants {:?}, best {:?}, staged {:?}, decoding {:?}, \
             fit slot {:?}, original slot {:?}, a preview {}, used {}, card {:?}, zoom {} {:?}, \
             may ask for middle {}, full {}, ring denies fit {}, full {}, room {}, running {}, \
             epoch {:?}/{}",
            self.seen.lock().unwrap().bound,
            c.presented_kind,
            c.present_kind(i),
            l.best.get(&i),
            l.staged,
            l.decoding,
            c.ring.slot_for(i),
            c.ring.original_slot(i),
            c.preview_resident.contains(&i),
            l.visit.used,
            l.visit.card,
            c.view.zoom,
            c.view.mode,
            l.may_ask(i, Want::Middle, c.now),
            l.may_ask(i, Want::Full, c.now),
            c.ring.denied(i, RepKind::Fit),
            c.ring.denied(i, RepKind::Original),
            c.library_has_room(i),
            l.running_count(|_| true),
            c.presented_epoch,
            c.epoch,
        )
    }

    fn hold(&mut self, action: Action) {
        self.core.initial_delay = Duration::ZERO;
        self.core.hold_start = Some(self.core.now);
        self.core.held.insert(BlazeKey::Space, action);
    }

    pub(crate) fn open_album(&mut self, n: usize, start: usize) {
        let deck = album(n, &self.files);
        self.core
            .install_playlist(deck, "x".into(), None, false, start, false);
    }

    /// Like a finished window resize.
    fn resize(&mut self, fit: (u32, u32)) {
        self.core.fit = Some(FitBox {
            max_width: fit.0,
            max_height: fit.1,
        });
        self.core.invalidate_geometry();
        self.core.request_prefetch();
    }
}

#[test]
fn stopping_brings_the_middle_picture_and_never_the_original() {
    for fit in [LAPTOP, BIG] {
        for ahead in [false, true] {
            let mut r = rig(50, Does::Answers, Does::Answers, Does::Answers, fit);
            r.fetch().look_ahead = ahead;
            r.pass(16);
            assert_eq!(r.on_screen(), Some((0, 256)));
            assert!(
                r.started(Want::Middle).is_empty(),
                "not before it's settled"
            );
            r.pass(400);
            assert_eq!(r.on_screen(), Some((0, 2048)));
            r.pass(20_000);
            assert!(r.started(Want::Full).is_empty(), "{fit:?}");
            assert_eq!(r.started(Want::Middle), vec![0], "{fit:?}");
        }
    }
}

/// The rig as people have it: resting on a photo brings its whole file.
fn whole(n: usize, middle: Does, full: Does, on_mac: bool) -> Rig {
    let mut r = rig_with(n, Does::Answers, middle, full, LAPTOP, None, on_mac);
    r.fetch().downloads = Downloads::Automatic;
    r
}

#[test]
fn resting_brings_the_whole_photo_in_one_step() {
    let mut r = whole(50, Does::Answers, Does::Answers, false);
    r.pass(480);
    assert_eq!(r.on_screen(), Some((0, 256)));
    assert!(r.started(Want::Full).is_empty(), "not for passing by");
    r.pass(60);
    let sharp = r.on_screen().unwrap();
    assert!(sharp.1 > 2048, "{sharp:?}");
    r.pass(20_000);
    assert!(r.started(Want::Middle).is_empty(), "no step in between");
    assert_eq!(r.started(Want::Full), vec![0], "this one and no other");
    // Quick steps bring nothing.
    for _ in 0..10 {
        r.core.advance(Nav::Forward);
        r.pass(400);
    }
    assert_eq!(r.started(Want::Full), vec![0]);
    // It's on this computer now, or still in memory.
    for _ in 0..10 {
        r.core.advance(Nav::Backward);
        r.pass(100);
    }
    r.pass(5000);
    assert_eq!(r.on_screen(), Some(sharp));
    assert_eq!(r.started(Want::Full), vec![0]);
}

#[test]
fn a_photo_thats_on_this_computer_is_sharp_sooner_and_downloads_nothing() {
    for (downloads, disk) in [
        (Downloads::Automatic, DiskSpace::Fair),
        (Downloads::Conserve, DiskSpace::Fair),
        (Downloads::Automatic, DiskSpace::Low),
    ] {
        let mut r = whole(50, Does::Answers, Does::Answers, true);
        r.fetch().downloads = downloads;
        *r.fake.disk.lock().unwrap() = disk;
        r.pass(450); // before the half second that a download waits for
        assert!(r.on_screen().unwrap().1 > 2048, "{downloads:?} {disk:?}");
        r.pass(5000);
        // The next one too, because that costs next to nothing.
        assert_eq!(r.started(Want::Here), vec![0, 1]);
        assert!(r.started(Want::Full).is_empty() && r.started(Want::Middle).is_empty());
    }
}

/// Opening an album isn't passing by, so there's nothing to wait for before looking on this computer.
/// The owner saw each album start out blurry.
#[test]
fn the_first_photo_of_an_album_is_sharp_at_once() {
    let mut r = whole(50, Does::Answers, Does::Answers, true);
    r.pass(100);
    assert!(r.on_screen().unwrap().1 > 2048);
    assert_eq!(r.started(Want::Here), vec![0], "and nothing ahead yet");
    // Stepping through waits as before.
    r.core.thumb_jump(20);
    r.pass(200);
    assert_eq!(r.on_screen(), Some((20, 256)));
    assert!(!r.started(Want::Here).contains(&20));
    r.pass(100);
    assert!(r.on_screen().unwrap().1 > 2048);
    // The next album, and coming back to the first.
    r.open_album(30, 7);
    r.pass(100);
    let (item, edge) = r.on_screen().unwrap();
    assert!(item == 7 && edge > 2048, "{item} {edge}");
    // What isn't here is downloaded no sooner.
    for downloads in [Downloads::Automatic, Downloads::Conserve] {
        let mut r = whole(50, Does::Answers, Does::Answers, false);
        r.fetch().downloads = downloads;
        r.pass(240);
        assert_eq!(r.started(Want::Here), vec![0]);
        assert!(r.started(Want::Middle).is_empty() && r.started(Want::Full).is_empty());
        r.pass(400);
        let more = r.started(Want::Middle).len() + r.started(Want::Full).len();
        assert_eq!(more, 1, "{downloads:?}");
    }
}

#[test]
fn a_whole_photo_thats_slow_to_come_gets_a_step_in_between() {
    let mut r = whole(3, Does::Answers, Does::Never, false);
    r.pass(1950);
    assert_eq!(r.on_screen(), Some((0, 256)));
    r.pass(100);
    assert_eq!(r.on_screen(), Some((0, 2048)));
    let token = r.tokens(Want::Full)[0];
    r.send(token, answer(Want::Full));
    r.pass(100);
    assert!(r.on_screen().unwrap().1 > 2048, "it was still wanted");
    // One that fails doesn't make anyone wait for that.
    let mut r = whole(3, Does::Answers, Does::Fails, false);
    r.pass(600);
    assert_eq!(r.on_screen(), Some((0, 2048)));
    r.pass(3600 * 1000);
    assert_eq!(r.started(Want::Full).len(), 3, "a few tries and no more");
    assert_eq!(r.started(Want::Middle).len(), 1);
}

#[test]
fn without_downloads_or_room_there_is_what_the_computer_has() {
    for low in [false, true] {
        let mut r = whole(50, Does::Answers, Does::Answers, false);
        match low {
            true => *r.fake.disk.lock().unwrap() = DiskSpace::Low,
            false => r.fetch().downloads = Downloads::Conserve,
        }
        r.pass(5000);
        assert_eq!(r.on_screen(), Some((0, 2048)), "{low}");
        assert!(r.started(Want::Full).is_empty(), "{low}");
        // Zooming in is asking for it.
        r.core.view.zoom = 2.0;
        r.pass(100);
        assert_eq!(r.started(Want::Full), vec![0], "{low}");
        assert_eq!(r.on_screen(), Some((0, 4032)), "{low}");
    }
}

#[test]
fn a_slideshow_downloads_no_whole_photos() {
    for on_mac in [false, true] {
        let mut r = whole(50, Does::Answers, Does::Answers, on_mac);
        r.core.slideshow.on = true;
        r.core.slideshow.interval = Duration::from_secs(2); // too fast for them
        r.pass(20_000);
        assert!(r.core.displayed_item.unwrap() >= 7);
        assert!(r.started(Want::Full).is_empty());
        let (here, middle) = (r.started(Want::Here), r.started(Want::Middle));
        assert_eq!(middle.is_empty(), on_mac, "{here:?} {middle:?}");
    }
}

/// Two looks in the last three photos, and the next one is sharp when someone gets there.
#[test]
fn someone_looking_carefully_never_waits_for_the_next_photo() {
    let mut r = whole(50, Does::Answers, Does::Answers, false);
    r.pass(3000);
    assert_eq!(r.started(Want::Full), vec![0], "one look says nothing yet");
    r.core.advance(Nav::Forward);
    r.pass(1900);
    assert_eq!(r.started(Want::Full), vec![0, 1]);
    r.pass(200);
    assert_eq!(r.started(Want::Full), vec![0, 1, 2]);
    r.pass(20_000);
    assert_eq!(r.started(Want::Full), vec![0, 1, 2], "one ahead, not more");
    let slot = r.core.ring.original_slot(2);
    assert!(slot.is_some(), "decoded and ready");
    r.core.advance(Nav::Forward);
    r.pass(16);
    let (item, width) = r.on_screen().unwrap();
    assert!(
        item == 2 && width > 2048,
        "sharp in its first frame: {width}"
    );
    // One that's skipped changes nothing, and neither do two apart.
    r.pass(3000);
    r.core.advance(Nav::Forward);
    r.pass(300);
    r.core.advance(Nav::Forward);
    r.pass(16);
    assert!(r.on_screen().unwrap().1 > 2048, "{:?}", r.on_screen());
    assert!(r.started(Want::Middle).is_empty());
    // Two in a row do.
    r.core.advance(Nav::Forward);
    r.pass(300);
    r.core.advance(Nav::Forward);
    let before = r.started(Want::Full).len();
    r.pass(400);
    r.core.advance(Nav::Forward);
    r.pass(400);
    assert_eq!(r.started(Want::Full).len(), before);
    assert_eq!(r.on_screen().unwrap().1, 256);
}

/// It's asked for once, and arriving in the middle of the download goes on with it.
#[test]
fn a_photo_on_its_way_ahead_is_the_one_someone_arrives_at() {
    let mut r = whole(50, Does::Answers, Does::Never, false);
    r.fetch().looks = 0b11;
    r.pass(100);
    assert!(r.started(Want::Full).is_empty(), "it could be a fast run");
    r.pass(200);
    r.send(r.tokens(Want::Full)[0], answer(Want::Full));
    r.pass(100);
    assert_eq!(r.started(Want::Full), vec![0, 1]);
    assert!(!r.core.library_loading(r.core.now), "nobody waits for it");
    r.core.advance(Nav::Forward);
    r.pass(100);
    assert_eq!(r.started(Want::Full), vec![0, 1]);
    r.send(r.tokens(Want::Full)[1], answer(Want::Full));
    r.pass(50);
    assert!(r.on_screen().unwrap().1 > 2048);
    assert!(r.files.has(1), "Export has its file too");
}

/// Tab puts Export away without ending it. Nobody is exporting then.
#[test]
fn export_brings_the_file_only_while_its_there() {
    let mut r = whole(50, Does::Answers, Does::Answers, false);
    r.fetch().downloads = Downloads::Conserve;
    r.core.dispatch_action(Action::ExportMode);
    r.pass(1000);
    assert_eq!(r.started(Want::Full), vec![0], "asked for");
    r.core.dispatch_action(Action::TogglePanels);
    for _ in 0..3 {
        r.core.advance(Nav::Forward);
        r.pass(3000);
    }
    assert_eq!(r.started(Want::Full), vec![0], "only looked at");
}

/// What browsing downloads has to stop when the disk is full by then. What someone asks for hasn't.
#[test]
fn only_what_someone_asks_for_may_fill_the_disk() {
    let reach = |r: &Rig| {
        let started = r.fake.started.lock().unwrap();
        let last = started.iter().rev().find(|s| s.want == Want::Full);
        last.map(|s| (s.item, s.reach))
    };
    let mut r = whole(50, Does::Answers, Does::Answers, false);
    r.pass(1000);
    assert_eq!(reach(&r), Some((0, Reach::IfRoom)));
    r.core.advance(Nav::Forward);
    r.pass(16);
    r.core.view.zoom = 2.0;
    r.pass(1000);
    assert_eq!(reach(&r), Some((1, Reach::Away)));
    let mut r = whole(50, Does::Answers, Does::Answers, false);
    r.fetch().downloads = Downloads::Conserve;
    r.core
        .run_errand(0, crate::library_fetch::Errand::Copy(Default::default()));
    r.pass(1000);
    assert_eq!(reach(&r), Some((0, Reach::Away)));
}

/// Going on to the first of three doesn't call off the other two.
#[test]
fn full_quality_keeps_three_photos_coming() {
    let mut r = whole(50, Does::Answers, Does::Never, false);
    r.fetch().downloads = Downloads::Full;
    r.pass(300);
    assert_eq!(r.started(Want::Full), vec![0], "the one on screen first");
    r.send(r.tokens(Want::Full)[0], answer(Want::Full));
    r.pass(50);
    assert_eq!(r.started(Want::Full), vec![0, 1, 2], "two at a time");
    r.core.advance(Nav::Forward);
    r.pass(16);
    // The second is here first.
    r.send(r.tokens(Want::Full)[2], answer(Want::Full));
    r.pass(1000);
    assert!(r.core.ring.original_slot(2).is_some());
    r.send(r.tokens(Want::Full)[1], answer(Want::Full));
    r.pass(100);
    assert!(r.on_screen().unwrap().1 > 2048);
    assert_eq!(r.started(Want::Full), vec![0, 1, 2, 3, 4]);
    assert_eq!(r.fake.cancelled.load(Ordering::Relaxed), 0);
    // A jump elsewhere does call them off.
    for _ in 0..20 {
        r.core.advance(Nav::Forward);
        r.pass(16);
    }
    assert!(r.fake.cancelled.load(Ordering::Relaxed) >= 2);
}

/// The pool decodes one at a time. Someone may move on while a file waits its turn.
#[test]
fn a_file_waiting_for_its_decode_isnt_downloaded_again() {
    let mut r = whole(50, Does::Answers, Does::Never, false);
    r.fetch().downloads = Downloads::Full;
    r.pass(300);
    r.send(r.tokens(Want::Full)[0], answer(Want::Full));
    r.pass(50);
    let tokens = r.tokens(Want::Full);
    r.send(tokens[1], answer(Want::Full));
    r.send(tokens[2], answer(Want::Full));
    r.core.tick();
    r.core.advance(Nav::Forward);
    r.pass(1000);
    assert!(r.core.ring.original_slot(2).is_some());
    let asked = r.started(Want::Full);
    assert_eq!(asked.iter().filter(|&&i| i == 2).count(), 1, "{asked:?}");
}

#[test]
fn a_photo_ahead_that_wont_come_gives_way() {
    let mut r = whole(50, Does::Answers, Does::Fails, false);
    r.fetch().downloads = Downloads::Full;
    r.pass(900);
    assert_eq!(r.started(Want::Middle), vec![0, 1, 2, 3]);
    r.core.advance(Nav::Forward);
    r.pass(16);
    assert_eq!(r.on_screen(), Some((1, 2048)));
}

/// Data someone pays for, or has asked every app to save.
#[test]
fn a_metered_connection_and_low_data_mode_are_spared() {
    let networked = |r: &Rig| {
        let l = r.fake.started.lock().unwrap();
        let on = l.iter().filter(|s| s.reach != Reach::Here);
        on.map(|s| (s.want, s.item)).collect::<Vec<_>>()
    };
    let visit = |r: &mut Rig| {
        for _ in 0..3 {
            r.pass(2500);
            r.core.advance(Nav::Forward);
        }
        r.pass(2500);
    };
    let on = |connection, downloads| {
        let mut r = whole(50, Does::Answers, Does::Answers, false);
        *r.fake.connection.lock().unwrap() = connection;
        *r.fake.disk.lock().unwrap() = DiskSpace::Plenty;
        r.fetch().downloads = downloads;
        r
    };
    // The step in between, and nothing ahead.
    let mut r = on(Connection::Metered, Downloads::Automatic);
    visit(&mut r);
    let middle = |i| (Want::Middle, i);
    assert_eq!(networked(&r), [0, 1, 2, 3].map(middle));
    // Someone has said they want it all.
    let mut r = on(Connection::Metered, Downloads::Full);
    r.pass(2500);
    assert_eq!(r.started(Want::Full), vec![0, 1, 2, 3]);
    // Low Data Mode is about every app, so it wins.
    for downloads in [Downloads::Conserve, Downloads::Automatic, Downloads::Full] {
        let mut r = on(Connection::LowData, downloads);
        visit(&mut r);
        assert_eq!(networked(&r), [], "{downloads:?}");
        r.core.view.zoom = 2.0;
        r.pass(100);
        assert_eq!(networked(&r), [(Want::Full, 3)], "using a photo is asking");
        // Back on a good connection, the photo on screen gets what it missed, without a key.
        r.core.advance(Nav::Forward);
        r.pass(2500);
        *r.fake.connection.lock().unwrap() = Connection::Free;
        r.wakes.fetch_add(1, Ordering::Relaxed);
        r.pass(1000);
        let better = match downloads {
            Downloads::Conserve => (Want::Middle, 4),
            _ => (Want::Full, 4),
        };
        assert!(networked(&r).contains(&better), "{:?}", networked(&r));
    }
}

#[test]
fn another_connection_is_worth_another_try() {
    let mut r = whole(1, Does::Fails, Does::Fails, false);
    *r.fake.connection.lock().unwrap() = Connection::Metered;
    r.fetch().downloads = Downloads::Full;
    r.pass(3600 * 1000);
    assert_eq!(r.started(Want::Full).len(), 3, "it has given up");
    *r.fake.connection.lock().unwrap() = Connection::Free;
    r.wakes.fetch_add(1, Ordering::Relaxed);
    r.pass(100);
    assert_eq!(r.started(Want::Full).len(), 4);
}

/// The same when they come in the middle of a quick run, where nothing else is fetched at once.
#[test]
fn arriving_doesnt_start_a_download_over() {
    let mut r = whole(50, Does::Answers, Does::Never, false);
    *r.fake.disk.lock().unwrap() = DiskSpace::Plenty;
    r.pass(300);
    r.send(r.tokens(Want::Full)[0], answer(Want::Full));
    r.pass(50);
    assert_eq!(r.started(Want::Full), vec![0, 1]);
    r.core.advance(Nav::Forward);
    r.pass(1000);
    assert_eq!(r.started(Want::Full), vec![0, 1]);
    assert_eq!(r.fake.cancelled.load(Ordering::Relaxed), 0);
}

/// With room to spare a wrong guess costs nothing, so there's no need to guess.
#[test]
fn with_plenty_of_room_the_next_photo_always_comes_ahead() {
    for always in [false, true] {
        let mut r = whole(50, Does::Answers, Does::Answers, false);
        match always {
            true => r.fetch().downloads = Downloads::Full,
            false => *r.fake.disk.lock().unwrap() = DiskSpace::Plenty,
        }
        r.pass(200);
        assert!(r.started(Want::Full).is_empty(), "not for passing by");
        r.pass(150);
        let most = if always { vec![0, 1, 2, 3] } else { vec![0, 1] };
        assert_eq!(r.started(Want::Full), most);
        for i in 1..8 {
            r.core.advance(Nav::Forward);
            r.pass(16);
            let (item, width) = r.on_screen().unwrap();
            assert!(item == i && width > 2048, "{item} at {width}");
            r.pass(384);
        }
        // Not on a disk that's nearly full, whatever the setting says.
        let mut r = whole(50, Does::Answers, Does::Answers, false);
        r.fetch().downloads = Downloads::Full;
        *r.fake.disk.lock().unwrap() = DiskSpace::Low;
        r.fetch().looks = 0b111;
        r.pass(5000);
        assert!(r.started(Want::Full).is_empty());
    }
}

#[test]
fn slides_to_look_at_are_whole_photos_until_nobody_is_there() {
    let mut r = whole(5000, Does::Answers, Does::Answers, false);
    r.core.slideshow.on = true;
    r.core.slideshow.interval = Duration::from_secs(4);
    r.pass(1000);
    assert_eq!(r.started(Want::Full), vec![0, 1]);
    r.pass(20_000);
    assert!(r.on_screen().unwrap().1 > 2048);
    assert!(r.started(Want::Middle).is_empty());
    // Every slide was sharp from the start, so each got its four seconds and no more.
    assert_eq!(r.core.displayed_item, Some(5));
    r.core.native_toast = true;
    r.core.toast_native = None;
    // 21 seconds have gone by. The message stays for a few more after the hour.
    r.pass(UNATTENDED.as_millis() as u64 - 20_000);
    // Whoever is still watching knows why, and what to do.
    let said = |r: &mut Rig| r.core.toast_native.take().map(|t| t.message);
    let why = "Saving disk space: move the mouse for full-quality photos";
    assert_eq!(said(&mut r).as_deref(), Some(why));
    r.pass(20_000);
    let (full, at) = (r.started(Want::Full).len(), r.core.displayed_item.unwrap());
    assert!((880..=902).contains(&full), "{full}");
    r.pass(60_000);
    assert_eq!(r.started(Want::Full).len(), full, "an empty room");
    assert_eq!(said(&mut r), None, "once");
    assert!(r.core.displayed_item.unwrap() >= at + 12, "it goes on");
    assert!(r.started(Want::Middle).len() >= 12);
    // Somebody moves the mouse.
    r.core
        .handle(contract::CoreEvent::PointerMoved { x: 5.0, y: 5.0 });
    r.pass(10_000);
    assert!(r.started(Want::Full).len() > full);
    // With plenty of room it needn't stop, and what someone looked at before says nothing now.
    let mut r = whole(5000, Does::Answers, Does::Answers, false);
    *r.fake.disk.lock().unwrap() = DiskSpace::Plenty;
    r.core.native_toast = true;
    r.core.slideshow.on = true;
    r.core.slideshow.interval = Duration::from_secs(4);
    r.pass(UNATTENDED.as_millis() as u64 + 1000);
    assert_eq!(said(&mut r), None);
    r.pass(99_000);
    assert!(r.started(Want::Full).len() > 920);
    assert_eq!(r.fetch().looks, 0);
}

/// Photos nearby matter more than one that may never be looked at.
#[test]
fn a_photo_ahead_doesnt_push_out_its_neighbours() {
    let mut r = whole(50, Does::Answers, Does::Answers, true);
    r.pass(3000);
    assert!(r.core.ring.original_slot(1).is_some());
    let near = r.core.targets.len().div_ceil(2);
    for &t in &r.core.targets[..near] {
        assert!(r.core.ring.slot_for_rep(t, RepKind::Fit).is_some(), "{t}");
    }
    // Room for one full picture, and not for two.
    let mut r = whole(50, Does::Answers, Does::Answers, true);
    r.core.ring = ResidentRing::new_with_budget(24, 150 << 20);
    r.pass(3000);
    assert_eq!(r.started(Want::Here), vec![0]);
    assert!(r.core.ring.original_slot(0).is_some());
}

/// Nobody knows how big it is.
#[test]
fn a_video_is_never_fetched_ahead() {
    let mut r = whole(50, Does::Answers, Does::Answers, true);
    let item = |i: usize| LibraryItem {
        id: format!("v-{i}").into(),
        width: PHOTO.0,
        height: PHOTO.1,
        kind: match i {
            1 => LibraryKind::Video { seconds: 9 },
            _ => LibraryKind::Photo,
        },
        ..Default::default()
    };
    let deck = LibrarySource::new((0..3).map(item).collect(), r.files.clone());
    r.core
        .install_playlist(Arc::new(deck), "x".into(), None, false, 0, false);
    r.fetch().downloads = Downloads::Full;
    r.pass(3000);
    assert!(r.core.library_video(1) && r.fetch().after.first() == Some(&1));
    let here = r.started(Want::Here);
    assert!(!here.contains(&1) && here.contains(&2), "{here:?}");
    assert!(!r.started(Want::Full).contains(&1));
}

/// The kind of file is known before the file is here, for the photos around this one too.
#[test]
fn the_line_at_the_foot_says_what_kind_of_file_it_is() {
    let mut r = whole(50, Does::Never, Does::Never, false);
    r.pass(50);
    assert_eq!(r.core.info_line_codec(), "HEIC");
    r.core.advance(Nav::Forward);
    r.pass(8);
    assert_eq!(r.core.info_line_codec(), "HEIC", "at once");
    r.pass(1000);
    let mut asked = r.started(Want::Format);
    let all = asked.len();
    asked.sort_unstable();
    asked.dedup();
    assert_eq!(asked.len(), all, "once each");
    r.fetch().formats.clear();
    r.core.held.insert(BlazeKey::Space, Action::Next);
    assert_eq!(r.core.info_line_codec(), "", "never \"Photo\"");
}

#[test]
fn a_stuck_library_never_holds_the_keys_up() {
    let mut r = rig(1000, Does::Answers, Does::Never, Does::Never, BIG);
    r.pass(16);
    for i in 1..1000 {
        r.core.advance(Nav::Forward);
        r.pass(16);
        assert_eq!(r.on_screen(), Some((i, 256)));
    }
    assert!(
        r.started(Want::Middle).is_empty(),
        "passing by doesn't download"
    );
    r.pass(400);
    assert_eq!(r.started(Want::Middle), vec![999]);
}

#[test]
fn holding_a_key_never_uses_the_internet_and_keeps_moving() {
    let mut r = rig(2000, Does::Answers, Does::Never, Does::Never, BIG);
    r.core.settings.ramp_secs = 0.0;
    r.core.settings.start_speed = 120.0;
    r.hold(Action::Next);
    r.pass(4000);
    let there = r.core.displayed_item.unwrap();
    assert!(there > 200, "only {there} photos in 4 s");
    let l = r.fake.started.lock().unwrap();
    // The first photo was looked for on this computer before the key went down.
    let small = |s: &Started| {
        let first = s.want == Want::Here && s.item == 0;
        (first || matches!(s.want, Want::Quick | Want::Format)) && s.reach == Reach::Here
    };
    assert!(l.iter().all(small));
    drop(l);
    // Slowly as well, with each photo up for longer than a stop takes.
    let mut r = rig(2000, Does::Answers, Does::Never, Does::Never, BIG);
    r.core.settings.ramp_secs = 1e6;
    r.core.settings.start_speed = 2.0;
    r.hold(Action::Next);
    r.pass(4000);
    assert!((4..12).contains(&r.core.displayed_item.unwrap()));
    assert!(r.started(Want::Middle).is_empty());
}

/// A window that can't keep up with the GPU's share of the work gets no more of it.
#[test]
fn nothing_is_asked_for_while_too_many_pictures_wait() {
    let mut r = rig(500, Does::Never, Does::Never, Does::Never, LAPTOP);
    let quicks = r.started(Want::Quick).len();
    let huge = rgba_full(6000, 6000, 6000, 6000);
    let (epoch, gen) = (r.core.epoch, r.core.content_gen);
    let waiting = Outcome::synthetic(400, epoch, gen, RepKind::Fit, Ok(huge));
    r.core.pending_uploads.push(waiting);
    r.core.playlist.jump_to(200);
    r.core.target_item = Some(200);
    r.core.request_prefetch();
    r.core.request_library();
    assert_eq!(r.started(Want::Quick).len(), quicks);
    r.core.pending_uploads.clear();
    r.core.request_library();
    assert!(r.started(Want::Quick).contains(&200));
}

#[test]
fn a_photo_nobody_can_show_is_passed_like_any_other() {
    // Everything stuck, and one stuck photo between good ones.
    for only in [None, Some(0)] {
        let mut r = rig_with(
            50,
            Does::Never,
            Does::Never,
            Does::Never,
            LAPTOP,
            only,
            false,
        );
        for nav in [Nav::Forward, Nav::Backward].repeat(4) {
            r.pass(120);
            let before = r.core.target_item;
            r.core.advance(nav);
            assert_ne!(r.core.target_item, before, "only {only:?}");
        }
    }
    // Also held, right after a resize took the card down.
    let mut r = rig(50, Does::Never, Does::Never, Does::Never, LAPTOP);
    r.pass(150);
    r.resize(SMALL);
    r.hold(Action::Next);
    r.pass(1500);
    assert!(r.core.target_item.unwrap() > 5);
}

#[test]
fn a_late_picture_replaces_the_card_on_its_own_photo_only() {
    let mut r = rig_with(
        50,
        Does::Never,
        Does::Never,
        Does::Never,
        LAPTOP,
        Some(0),
        false,
    );
    r.pass(120);
    assert!(r.core.target_caught_up(), "a card is up");
    assert_eq!(r.on_screen(), None);
    let late = r.tokens(Want::Quick)[0];
    r.send(late, answer(Want::Quick));
    r.pass(16);
    assert_eq!(r.on_screen(), Some((0, 256)));

    let mut r = rig_with(
        50,
        Does::Never,
        Does::Never,
        Does::Never,
        LAPTOP,
        Some(0),
        false,
    );
    r.pass(120);
    let late = r.tokens(Want::Quick)[0];
    r.core.advance(Nav::Forward);
    r.pass(120);
    r.send(late, answer(Want::Quick));
    r.core.poll_library(r.core.now);
    assert!(r.core.target_caught_up(), "photo 1 came down for photo 0");
    assert_eq!(r.on_screen(), Some((1, 256)));
}

#[test]
fn middle_doesnt_wait_for_quick() {
    let mut r = rig(3, Does::Fails, Does::Answers, Does::Never, LAPTOP);
    r.pass(600);
    assert_eq!(r.on_screen(), Some((0, 2048)));
}

#[test]
fn a_rough_answer_isnt_the_answer() {
    // Better than a card, and still open to a real one.
    let mut r = rig(3, Does::Never, Does::RoughOnly, Does::Never, LAPTOP);
    r.pass(400);
    assert_eq!(r.on_screen(), Some((0, 64)));
    r.pass(2500);
    let quick = *r.tokens(Want::Quick).last().unwrap();
    let whose = *r.started(Want::Quick).last().unwrap();
    r.send(quick, answer(Want::Quick));
    r.pass(16);
    if whose == 0 {
        assert_eq!(r.on_screen(), Some((0, 256)));
    }

    let mut r = rig(3, Does::Answers, Does::RoughFirst, Does::Never, LAPTOP);
    r.pass(400);
    assert_eq!(r.on_screen(), Some((0, 2048)));

    // A tiny picture as the last word is a failure, and never replaces a better one.
    let mut r = rig(3, Does::Answers, Does::Tiny, Does::Never, LAPTOP);
    r.pass(120_000);
    assert_eq!(r.on_screen(), Some((0, 256)));
    assert_eq!(r.started(Want::Middle).len(), 3, "a few tries");
}

#[test]
fn late_double_and_foreign_answers_change_nothing() {
    let mut r = rig(50, Does::Twice, Does::Never, Does::Never, LAPTOP);
    r.pass(400);
    let old = r.tokens(Want::Middle)[0];
    r.core.advance(Nav::Forward);
    r.pass(400);
    r.send(old, answer(Want::Middle));
    r.send(9999, answer(Want::Full));
    r.pass(16);
    assert_eq!(r.on_screen(), Some((1, 256)));
    assert!(r.core.pending_uploads.is_empty());
    assert!(!r.files.has(0) && !r.files.has(1));
}

#[test]
fn another_albums_answers_never_show_up() {
    let mut r = rig(50, Does::Never, Does::Never, Does::Never, LAPTOP);
    r.pass(50);
    let old = r.tokens(Want::Quick);
    r.open_album(50, 0);
    r.pass(16);
    for t in old {
        r.send(t, answer(Want::Quick));
    }
    r.pass(50);
    assert_eq!(r.on_screen(), None, "photo 0 of the old album");
    assert!(
        r.tokens(Want::Quick).len() > MAX_QUICK,
        "the new album asks for its own"
    );
}

#[test]
fn closing_the_library_ends_its_fetcher() {
    let mut r = rig(50, Does::Answers, Does::Never, Does::Never, LAPTOP);
    r.pass(400);
    assert_eq!(r.on_screen(), Some((0, 256)));
    let (asked, cancelled) = (
        r.fake.started.lock().unwrap().len(),
        r.fake.cancelled.load(Ordering::Relaxed),
    );
    r.core
        .install_playlist(five_photos(), "x".into(), None, false, 0, false);
    for _ in 0..50 {
        r.core.now += Duration::from_millis(8);
        r.core.tick();
    }
    assert!(r.core.library.is_none());
    assert_eq!(
        r.fake.started.lock().unwrap().len(),
        asked,
        "asked for a folder's photos"
    );
    assert!(r.fake.cancelled.load(Ordering::Relaxed) > cancelled);
}

#[test]
fn using_a_photo_brings_its_original_to_the_screen_and_no_other() {
    for (mode, zoom, refuse) in [
        (ScaleMode::Fit, 2.0, false),
        (ScaleMode::Fit, 2.0, true),
        (ScaleMode::Fill, 1.0, false),
        (ScaleMode::Original, 1.0, true),
    ] {
        // A window larger than the photo too: there a fitted picture isn't the photo either.
        for fit in [LAPTOP, (6000, 4000)] {
            let why = format!("{mode:?} {zoom} {refuse} {fit:?}");
            let mut r = rig(50, Does::Answers, Does::Answers, Does::Answers, fit);
            r.seen.lock().unwrap().refuse_derives = refuse;
            r.pass(400);
            assert_eq!(r.on_screen(), Some((0, 2048)), "{why}");
            r.core.view.mode = mode;
            r.core.view.zoom = zoom;
            r.pass(40);
            assert_eq!(r.on_screen(), Some((0, 4032)), "{why}");
            assert_eq!(r.started(Want::Full), vec![0], "{why}");
            assert!(r.files.has(0), "Copy and Details can read it now");
            r.core.advance(Nav::Forward);
            r.pass(40);
            assert!(!r.files.has(0), "let go of on the way out");
        }
    }
}

#[test]
fn a_zoomed_photo_seen_again_is_just_a_photo() {
    let mut r = rig(200, Does::Answers, Does::Answers, Does::Answers, LAPTOP);
    r.pass(400);
    r.core.view.zoom = 2.0;
    r.pass(40);
    for nav in [Nav::Forward, Nav::Backward] {
        for _ in 0..60 {
            r.core.advance(nav);
            r.pass(16);
        }
    }
    r.pass(1000);
    assert_eq!(r.started(Want::Full).len(), 1);
}

#[test]
fn the_last_photos_zoom_isnt_this_ones() {
    let mut r = rig_with(
        50,
        Does::Never,
        Does::Never,
        Does::Never,
        LAPTOP,
        Some(1),
        false,
    );
    r.pass(400);
    r.core.view.zoom = 3.0;
    r.pass(40);
    r.core.advance(Nav::Forward);
    r.pass(3000);
    assert!(!r.started(Want::Full).contains(&1));
}

/// The owner's rule: nothing better is fetched until the person pauses, however carefully they
/// looked before.
#[test]
fn a_fast_run_downloads_nothing() {
    for downloads in [Downloads::Automatic, Downloads::Full] {
        let mut r = whole(50, Does::Answers, Does::Answers, false);
        r.fetch().downloads = downloads;
        r.fetch().looks = 0b11;
        r.pass(3000);
        let before = r.started(Want::Full);
        assert!(before.len() >= 2, "the next one is here already");
        for _ in 0..8 {
            r.core.advance(Nav::Forward);
            r.pass(120);
        }
        assert_eq!(r.started(Want::Full), before, "{downloads:?}");
        assert!(r.started(Want::Middle).is_empty());
        r.pass(1000);
        assert!(r.started(Want::Full).contains(&8), "that was the pause");
    }
}

/// The rig with the app's own limits: every place in memory is taken, and there's 1.5 GB for all.
/// With a `share` of 4 there's a quarter of that, which is what 48-megapixel photos feel like.
fn as_in_the_app(n: usize, on_mac: bool, fit: (u32, u32), share: u64) -> Rig {
    use crate::engine::{ring_capacity, window_for_capacity, RING_BUDGET_BYTES};
    let all = Does::Answers;
    let mut r = rig_with(n, all, all, all, fit, None, on_mac);
    let cap = ring_capacity(u64::from(fit.0) * u64::from(fit.1) * 4);
    r.core.ring = ResidentRing::new_with_budget(cap, RING_BUDGET_BYTES / share);
    (r.core.ahead, r.core.behind) = window_for_capacity(cap);
    r.core.request_prefetch();
    r
}

/// Owner report (2026-12-23): black until the whole photo was there, most of all with X. The whole
/// photos that come ahead had pushed out the small ones, and the ring's "no" was remembered.
#[test]
fn there_is_always_a_small_picture_to_go_to() {
    let all = |on_mac, share| {
        for fit in [LAPTOP, BIG] {
            for downloads in [Downloads::Conserve, Downloads::Automatic, Downloads::Full] {
                go_everywhere(fit, downloads, on_mac, share);
            }
        }
    };
    std::thread::scope(|s| {
        for (on_mac, share) in [(false, 1), (true, 1), (false, 4), (true, 4)] {
            s.spawn(move || all(on_mac, share));
        }
    });
}

/// Owner report (2026-12-23), with Full quality: many photos had no camera data in Details, and some
/// stayed soft. Their files had come ahead of time and were let go of before anyone got there.
#[test]
fn a_photo_someone_rests_on_gets_sharp_and_has_its_details() {
    for downloads in [Downloads::Automatic, Downloads::Full] {
        for (on_mac, share) in [(false, 1), (true, 1), (false, 2), (true, 2), (false, 4)] {
            let story = format!("{downloads:?} on_mac={on_mac} share={share}");
            let mut r = as_in_the_app(5000, on_mac, LAPTOP, share);
            r.fetch().downloads = downloads;
            *r.fake.disk.lock().unwrap() = DiskSpace::Plenty;
            r.core.panels.hidden = false;
            r.core.panels.inspector = Some(InspectorTab::Details);
            let (mut soft, mut bare) = (Vec::new(), Vec::new());
            for i in 0..40 {
                r.pass([2500, 1200, 4000, 700, 3000][i % 5]);
                r.pass(1500);
                let c = r.core.target_item.unwrap();
                if r.on_screen().is_none_or(|s| s.0 != c || s.1 < 2218) {
                    soft.push((i, c, r.on_screen()));
                }
                if !r.core.exif_cache.contains_key(&c) {
                    bare.push((i, c));
                }
                let nav = [
                    Nav::Forward,
                    Nav::Forward,
                    Nav::Forward,
                    Nav::Random,
                    Nav::Backward,
                ];
                r.core.advance(nav[i * 7 % 5]);
            }
            assert!(
                soft.is_empty() && bare.is_empty(),
                "{story}: soft {soft:?}, bare {bare:?}"
            );
        }
    }
}

/// The ring had no room for it while it was far away. That says nothing any more once someone clicks
/// its thumbnail.
#[test]
fn a_photo_that_was_refused_before_still_gets_its_small_picture() {
    let mut r = as_in_the_app(5000, false, LAPTOP, 1);
    r.fetch().downloads = Downloads::Full;
    *r.fake.disk.lock().unwrap() = DiskSpace::Plenty;
    let mut tried = 0;
    for _ in 0..12 {
        r.pass(1200);
        let c = &r.core;
        let refused = |i: &&usize| c.ring.denied(**i, RepKind::Fit);
        let Some(&to) = c.targets.iter().find(refused) else {
            r.core.advance(Nav::Forward);
            continue;
        };
        tried += 1;
        r.core.thumb_jump(to);
        r.pass(8);
        assert_eq!(r.on_screen().map(|s| s.0), Some(to));
    }
    assert!(tried > 0, "nothing was refused, so this shows nothing");
}

fn go_everywhere(fit: (u32, u32), downloads: Downloads, on_mac: bool, share: u64) {
    let story = format!("{fit:?} {downloads:?} on_mac={on_mac} share={share}");
    let mut r = as_in_the_app(5000, on_mac, fit, share);
    r.fetch().downloads = downloads;
    *r.fake.disk.lock().unwrap() = DiskSpace::Plenty;
    for i in 0..24 {
        r.pass(1200);
        let c = &r.core;
        let none = |i: &usize| c.ring.slot_for_rep(*i, RepKind::Fit).is_none();
        let near: Vec<_> = c.one_press_away().filter(none).collect();
        assert!(near.is_empty(), "{story}, {i}: nothing for {near:?}");
        // A whole photo from before may still have the place of one far away.
        let nearby = &c.targets[..c.targets.len().div_ceil(2)];
        let missing = nearby.iter().filter(|i| none(i)).count();
        assert_eq!(missing, 0, "{story}, {i}: of {}", nearby.len());
        let nav = [Nav::Random, Nav::Forward, Nav::Random, Nav::Backward][i % 4];
        r.core.advance(nav);
        r.pass(8);
        let shown = r.on_screen().map(|s| s.0);
        assert_eq!(shown, r.core.target_item, "{story}, {i}: {nav:?}");
    }
}

/// How many slides went by in ten seconds, and how many of them were still small and soft.
fn ten_seconds_of_slides(r: &mut Rig, each: Duration) -> (usize, usize) {
    r.core.slideshow.on = true;
    r.core.slideshow.interval = each;
    r.pass(1000); // one second to get going
    let from = r.core.displayed_item.unwrap();
    let mut soft = std::collections::HashSet::new();
    for _ in 0..1000 {
        r.pass(10);
        if let Some((item, 256)) = r.on_screen() {
            soft.insert(item);
        }
    }
    (r.core.displayed_item.unwrap() - from, soft.len())
}

/// The owner's rule (2026-12-23): when its time is up, a slide goes, sharp or not.
#[test]
fn slides_keep_their_pace_whatever_the_library_does() {
    for each in [100, 500, 1000, 2500, 5000] {
        let expected = 10_000 / each as usize;
        for on_mac in [false, true] {
            for does in [Does::Answers, Does::Never, Does::Fails] {
                let mut r = whole(5000, does, does, on_mac);
                let (slides, _) = ten_seconds_of_slides(&mut r, Duration::from_millis(each));
                let slack = 1 + expected / 25; // each one may take a moment longer
                assert!(
                    slides <= expected + 1 && slides + slack >= expected,
                    "{slides} slides of {each} ms, {does:?} {on_mac}"
                );
            }
        }
    }
}

/// Everything is on this computer, so nobody should ever see a blur.
#[test]
fn slides_from_this_computer_are_sharp_from_the_start() {
    for each in [100, 300, 1000, 2000] {
        let mut r = whole(5000, Does::Answers, Does::Answers, true);
        let (_, soft) = ten_seconds_of_slides(&mut r, Duration::from_millis(each));
        assert_eq!(soft, 0, "{each} ms");
        assert!(r.started(Want::Full).is_empty() && r.started(Want::Middle).is_empty());
        // Decoding whole files ten times a second would be a waste.
        // The first was up before the slideshow began.
        let slides = r.started(Want::Here).iter().filter(|&&i| i > 0).count();
        assert_eq!(slides == 0, each < 1000, "{each} ms");
    }
}

/// It wouldn't come in time, and it would start over with every slide.
#[test]
fn nothing_is_downloaded_for_slides_that_are_gone_in_a_moment() {
    let mut r = whole(5000, Does::Answers, Does::Answers, false);
    r.fetch().downloads = Downloads::Full;
    ten_seconds_of_slides(&mut r, Duration::from_millis(200));
    let l = r.fake.started.lock().unwrap();
    assert!(!l.iter().any(|s| s.reach != Reach::Here));
}

/// The next one's picture in between comes ahead, so slides that don't get whole photos are good too.
#[test]
fn slides_of_a_second_or_two_get_the_picture_in_between() {
    let mut r = whole(5000, Does::Answers, Does::Answers, false);
    let (_, soft) = ten_seconds_of_slides(&mut r, Duration::from_secs(1));
    assert_eq!(soft, 0);
    assert!(r.started(Want::Full).is_empty() && !r.started(Want::Middle).is_empty());
}

#[test]
fn stuck_and_failed_requests_get_a_few_tries_and_no_more() {
    for middle in [Does::Never, Does::Fails] {
        let mut r = rig(3, Does::Answers, middle, Does::Never, LAPTOP);
        r.pass(130_000);
        assert_eq!(r.started(Want::Middle).len(), 3, "{middle:?}");
        r.pass(5 * 3600 * 1000);
        assert_eq!(r.started(Want::Middle).len(), 3, "hours later: {middle:?}");
        assert!(r.core.failed.is_empty(), "the photo isn't broken");
        assert_eq!(r.on_screen(), Some((0, 256)));
        // Coming back is a new visit.
        r.core.advance(Nav::Forward);
        r.pass(50);
        r.core.advance(Nav::Backward);
        r.pass(400);
        assert!(r.started(Want::Middle).len() > 3);
    }
}

/// The internet is gone and comes back, and nobody has touched anything.
#[test]
fn the_photo_on_screen_gets_sharp_when_the_internet_is_back() {
    let mut r = whole(3, Does::Fails, Does::Fails, false);
    *r.fake.connection.lock().unwrap() = Connection::Offline;
    r.pass(200_000);
    assert_eq!(r.on_screen(), Some((0, 256)));
    r.fake.well.store(true, Ordering::Relaxed);
    r.pass(200_000);
    assert_eq!(r.on_screen(), Some((0, 256)), "it's out of tries");
    *r.fake.connection.lock().unwrap() = Connection::Free;
    r.pass(3000);
    assert!(r.on_screen().unwrap().1 > 256);
}

#[test]
fn progress_keeps_a_slow_download_alive() {
    let mut r = rig(3, Does::Answers, Does::Never, Does::Never, LAPTOP);
    r.pass(400);
    for _ in 0..20 {
        let t = *r.tokens(Want::Middle).last().unwrap();
        r.send(t, Event::Progress);
        r.pass(15_000);
    }
    assert_eq!(r.started(Want::Middle).len(), 1);
    let t = r.tokens(Want::Middle)[0];
    r.send(t, answer(Want::Middle));
    r.pass(16);
    assert_eq!(r.on_screen(), Some((0, 2048)));
}

#[test]
fn what_the_ring_refuses_isnt_asked_for_over_and_over() {
    // No room for an original.
    let mut r = rig(50, Does::Answers, Does::Answers, Does::Answers, LAPTOP);
    r.core.ring = ResidentRing::new_with_budget(24, 20 << 20);
    r.pass(400);
    r.core.view.zoom = 2.0;
    r.pass(60_000);
    assert!(r.started(Want::Full).len() <= 1);
    // The GPU takes nothing.
    let mut r = rig(3, Does::Answers, Does::Answers, Does::Answers, LAPTOP);
    r.pass(400);
    r.seen.lock().unwrap().refuse_uploads = true;
    r.core.view.zoom = 2.0;
    r.pass(600_000);
    assert_eq!(r.started(Want::Full).len(), 3);
}

#[test]
fn a_refused_upload_isnt_counted_as_shown() {
    let mut r = rig(3, Does::Answers, Does::Answers, Does::Never, LAPTOP);
    r.pass(100);
    r.seen.lock().unwrap().refuse_uploads = true;
    r.pass(400);
    assert_eq!(r.best(0), Some(Size::Quick));
    r.seen.lock().unwrap().refuse_uploads = false;
    r.core.advance(Nav::Forward);
    r.pass(400);
    r.core.advance(Nav::Backward);
    r.pass(2000);
    assert_eq!(r.on_screen(), Some((0, 2048)));
}

#[test]
fn evicted_and_resized_pictures_come_back() {
    let mut r = rig(200, Does::Answers, Does::Answers, Does::Never, LAPTOP);
    r.pass(400);
    for _ in 0..60 {
        r.core.advance(Nav::Forward);
        r.pass(16);
    }
    assert_eq!(r.best(0), None, "evicted");
    for i in (0..60).rev() {
        r.core.advance(Nav::Backward);
        r.pass(16);
        assert_eq!(r.on_screen().unwrap().0, i);
    }
    r.pass(400);
    assert_eq!(r.on_screen(), Some((0, 2048)));
    r.resize(BIG);
    r.pass(400);
    assert!(r.core.target_caught_up());
    assert_eq!(r.on_screen(), Some((0, 2048)));
}

#[test]
fn the_compare_pin_isnt_the_next_photo() {
    let mut r = rig(50, Does::Answers, Does::Answers, Does::Never, LAPTOP);
    r.core.compare_pin = Some(9);
    r.core.request_prefetch();
    assert_eq!(r.core.targets[1], 9, "it sits second in the list");
    r.pass(400);
    assert_eq!(r.started(Want::Here), vec![0, 1]);
}

#[test]
fn conserving_disk_space_downloads_a_whole_photo_only_for_someone_who_uses_it() {
    let mut r = rig(50, Does::Answers, Does::Answers, Does::Answers, LAPTOP);
    r.fetch().looks = 0b111;
    for _ in 0..5 {
        r.pass(4000);
        r.core.advance(Nav::Forward);
    }
    r.pass(400);
    assert!(r.started(Want::Full).is_empty());
    assert_eq!(r.on_screen(), Some((5, 2048)));
    r.core.view.zoom = 2.0;
    r.pass(100);
    assert_eq!(r.started(Want::Full), vec![5]);
}

#[test]
fn a_tile_thats_being_made_isnt_asked_for_again() {
    let mut r = rig(500, Does::Answers, Does::Answers, Does::Never, LAPTOP);
    r.core.thumbs.enable();
    r.core.folder_tree_open = true;
    r.core.left_tab = crate::overlay::LeftTab::Thumbnails;
    r.core.thumbs.viewport = Some(((300, 310), (300, 310)));
    let gen = r.core.thumbs.cache.deck_gen();
    r.core.thumbs.pending.insert((gen, 305));
    r.pass(3000);
    let tiles = r.started(Want::Tile);
    assert!(tiles.contains(&304) && !tiles.contains(&305), "{tiles:?}");
}

/// The Thumbnails panel looks far beyond the photos in reach.
#[test]
fn thumbnails_get_their_tiles_and_never_an_original() {
    let mut r = rig(500, Does::Answers, Does::Answers, Does::Never, LAPTOP);
    r.core.thumbs.enable();
    r.core.folder_tree_open = true;
    r.core.left_tab = crate::overlay::LeftTab::Thumbnails;
    r.core.thumbs.viewport = Some(((300, 310), (290, 320)));
    assert!(r.core.thumbs_visible(), "the panel is open");
    r.pass(3000);
    let mut tiles = r.started(Want::Tile);
    assert!((300..310).all(|i| tiles.contains(&i)), "{tiles:?}");
    assert!(r.started(Want::Full).is_empty());
    let asked = tiles.len();
    tiles.sort_unstable();
    tiles.dedup();
    assert_eq!(tiles.len(), asked, "once each");
    // The panel opened on photos that were already here: they need tiles as well.
    let mut r = rig(50, Does::Answers, Does::Answers, Does::Never, LAPTOP);
    r.pass(3000);
    assert!(r.started(Want::Tile).is_empty(), "the panel is closed");
    r.core.thumbs.enable();
    r.core.folder_tree_open = true;
    r.core.left_tab = crate::overlay::LeftTab::Thumbnails;
    r.pass(3000);
    assert!(r.started(Want::Tile).contains(&0));
}

/// A library may send stopgaps as fast as it likes, and answers nobody waits for any more.
#[test]
fn answers_cant_pile_up_in_memory() {
    let mut r = rig(50, Does::Answers, Does::Never, Does::Never, LAPTOP);
    r.pass(400);
    let t = r.tokens(Want::Middle)[0];
    for _ in 0..1000 {
        r.send(t, Event::Rough(tiny()));
    }
    assert!(
        r.fetch().answers.try_iter().count() <= 1,
        "one stopgap waits, not all"
    );
    r.core.advance(Nav::Forward);
    r.pass(16);
    for _ in 0..1000 {
        r.send(t, answer(Want::Middle));
    }
    assert_eq!(
        r.fetch().answers.try_iter().count(),
        0,
        "nobody waits for it"
    );
}

#[test]
fn the_same_stopgap_again_isnt_a_sign_of_life() {
    let mut r = rig(3, Does::Answers, Does::Never, Does::Never, LAPTOP);
    r.pass(400);
    for _ in 0..30 {
        let t = *r.tokens(Want::Middle).last().unwrap();
        r.send(t, Event::Rough(tiny()));
        r.pass(4000);
    }
    assert_eq!(r.started(Want::Middle).len(), 3, "given up and asked again");
}

#[test]
fn a_stopgap_doesnt_hide_a_failure() {
    let mut r = rig(1, Does::Never, Does::Never, Does::Never, LAPTOP);
    let t = r.tokens(Want::Quick)[0];
    r.send(t, Event::Rough(tiny()));
    r.send(t, Event::Failed);
    r.pass(500);
    assert_eq!(r.on_screen(), Some((0, 64)));
    assert_eq!(r.started(Want::Quick).len(), 1, "the next try has its wait");
}

#[test]
fn broken_thumbnails_dont_keep_the_others_waiting() {
    let mut r = rig(500, Does::Answers, Does::Answers, Does::Never, LAPTOP);
    r.core.thumbs.enable();
    r.core.folder_tree_open = true;
    r.core.left_tab = crate::overlay::LeftTab::Thumbnails;
    r.core.thumbs.viewport = Some(((300, 340), (300, 340)));
    // More broken ones than are asked for at a time.
    r.core.thumbs.failed.extend(305..335);
    r.pass(3000);
    let tiles = r.started(Want::Tile);
    assert!(tiles.contains(&300) && tiles.contains(&339), "{tiles:?}");
    assert!(!tiles.contains(&320));
}

/// An HDR photo takes twice the memory, and nothing says it's one until it's here.
#[test]
fn an_original_that_might_not_fit_isnt_fetched() {
    let mut r = rig(50, Does::Answers, Does::Answers, Does::Answers, LAPTOP);
    r.core.ring = ResidentRing::new_with_budget(24, 100 << 20);
    r.pass(400);
    r.core.view.zoom = 2.0;
    r.pass(1000);
    assert!(r.started(Want::Full).is_empty());
}

#[test]
fn at_rest_the_window_sleeps() {
    let cases = [
        (Does::Answers, Does::Answers, 60),
        (Does::Answers, Does::Never, 2100),
        // Nothing at all to show for it, like a video that's only in iCloud.
        (Does::Never, Does::Never, 2100),
        (Does::Fails, Does::Fails, 2100),
    ];
    for (quick, middle, most) in cases {
        let mut r = rig(50, quick, middle, Does::Never, BIG);
        r.pass(400);
        let before = r.ticks;
        // Stuck: at most five seconds of the loading pie for each of three tries.
        r.pass(3600 * 1000);
        assert!(
            r.ticks - before < most,
            "{} ticks: {quick:?} {middle:?}",
            r.ticks - before
        );
    }
}

/// Made-up days: keys, holds, slideshows, zooms, resizes, other albums, refusals, and answers that are late,
/// rough, tiny, double, foreign or missing. The rules hold after every step, and once the library
/// is well again the next visit gets the picture it should.
#[test]
fn nothing_random_breaks_it() {
    let runs: u64 = std::env::var("BLAZE_LIBRARY_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8);
    let from: u64 = std::env::var("BLAZE_LIBRARY_FROM")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    for seed in from..from + runs {
        random_day(seed);
    }
}

fn random_day(seed: u64) {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut rnd = move |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        ((x >> 11) % n as u64) as usize
    };
    let fits = [LAPTOP, BIG, SMALL];
    let n = [1, 2, 7, 60][rnd(4)];
    let kinds = [
        Does::Never,
        Does::Never,
        Does::Answers,
        Does::Fails,
        Does::RoughOnly,
        Does::Tiny,
    ];
    let (q, m, f) = (kinds[rnd(6)], kinds[rnd(6)], kinds[rnd(6)]);
    let mut r = rig(n, q, m, f, fits[rnd(3)]);
    r.fetch().look_ahead = rnd(2) == 0;
    let on_mac = rnd(3) == 0;
    let disk = [DiskSpace::Low, DiskSpace::Fair, DiskSpace::Plenty][rnd(3)];
    r.fake.on_mac.store(on_mac, Ordering::Relaxed);
    *r.fake.disk.lock().unwrap() = disk;
    r.fetch().downloads = [Downloads::Conserve, Downloads::Automatic, Downloads::Full][rnd(3)];
    let connections = [Connection::Free, Connection::Metered, Connection::LowData];
    r.core.initial_delay = Duration::from_millis(250);
    let mut story = Vec::new();
    for _ in 0..60 {
        let event = rnd(17);
        story.push(event);
        match event {
            0..=2 => r.core.advance(Nav::Forward),
            3 => r.core.advance(Nav::Backward),
            4 => r.core.advance(Nav::Random),
            5 => {
                r.core.hold_start = Some(r.core.now);
                r.core.held.insert(BlazeKey::Space, Action::Next);
            }
            6 => r.core.held.clear(),
            7 => {
                r.core.view.zoom = [1.0, 2.0, 5.0][rnd(3)];
                r.core.reconcile_zoom_rep();
            }
            8 => {
                r.core.view.mode = [ScaleMode::Fit, ScaleMode::Fill, ScaleMode::Original][rnd(3)];
            }
            9 => r.resize(fits[rnd(3)]),
            10 if rnd(3) == 0 => {
                let start = rnd(n);
                r.open_album(n, start);
            }
            11 => r.seen.lock().unwrap().refuse_uploads = rnd(3) == 0,
            12 => r.seen.lock().unwrap().refuse_derives = rnd(2) == 0,
            13 => r.core.compare_pin = (rnd(2) == 0).then(|| rnd(n)),
            14 => *r.fake.connection.lock().unwrap() = connections[rnd(3)],
            15 => {
                r.core.slideshow.on = rnd(2) == 0;
                r.core.slideshow.interval = Duration::from_millis([100, 700, 1000, 4000][rnd(4)]);
            }
            _ => {
                // Any request ever made, running or not, may answer now.
                for _ in 0..3 {
                    let (token, want) = {
                        let l = r.fake.started.lock().unwrap();
                        let s = &l[rnd(l.len())];
                        (s.token, s.want)
                    };
                    let event = match rnd(5) {
                        0 => Event::Failed,
                        1 => Event::Progress,
                        2 => Event::Rough(tiny()),
                        _ => answer(want),
                    };
                    r.send(token, event);
                }
            }
        }
        r.pass([8, 16, 120, 300, 2000, 25_000][rnd(6)]);
        // What's bound is the photo it says it is, or nothing is.
        let bound = r.seen.lock().unwrap().bound;
        if let (Some((id, _, _)), true) = (bound, r.core.target_caught_up()) {
            let shown = (Some(id.item), id.content_gen);
            let expected = (r.core.displayed_item, r.core.content_gen);
            assert_eq!(shown, expected, "seed {seed}, {story:?}");
        }
    }
    let whole = on_mac || r.fetch().may_download();
    let story = format!("seed {seed}, {n} photos, {q:?} {m:?} {f:?}, whole {whole}, {story:?}");
    // A key always works after a moment.
    r.core.held.clear();
    r.core.slideshow.on = false;
    for nav in [Nav::Forward, Nav::Backward, Nav::Forward] {
        r.pass(200);
        let before = r.core.target_item;
        r.core.advance(nav);
        let at_an_end = !r.core.playlist.wraps();
        assert!(
            n == 1 || at_an_end || r.core.target_item != before,
            "the keys are stuck: {story}"
        );
    }
    // The library gets well, and someone visits a photo again.
    r.fake.well.store(true, Ordering::Relaxed);
    {
        let mut s = r.seen.lock().unwrap();
        (s.refuse_uploads, s.refuse_derives) = (false, false);
    }
    r.pass(200);
    if n > 1 {
        r.core.advance(Nav::Backward);
        r.pass(200);
        r.core.advance(Nav::Forward);
    } else {
        // There's no other to come from. A click on the album opens it again, and that also cancels
        // whatever never answered.
        r.open_album(n, 0);
    }
    r.pass(2500);
    let before = r.fake.started.lock().unwrap().len();
    r.pass(120_000);
    let story = format!("{story}\n{}", r.state());
    let (item, width) = r
        .on_screen()
        .unwrap_or_else(|| panic!("nothing on screen: {story}"));
    assert_eq!(Some(item), r.core.target_item, "{story}");
    assert!(width >= 900, "still {width} px: {story}");
    if whole && r.core.library_has_room(item) {
        let soft = r.core.preview_resident.contains(&item);
        assert!(!soft, "never got sharp: {story}");
    }
    if r.core.view.mode == ScaleMode::Original {
        assert_eq!(width, PHOTO.0, "100% without the original: {story}");
    }
    let mut asked = std::collections::HashMap::new();
    for s in &r.fake.started.lock().unwrap()[before..] {
        *asked.entry((s.item, s.want)).or_insert(0) += 1;
    }
    let worst = asked.iter().max_by_key(|a| a.1);
    assert!(
        worst.is_none_or(|w| *w.1 <= 2),
        "asks without end, {worst:?}: {story}"
    );
}
