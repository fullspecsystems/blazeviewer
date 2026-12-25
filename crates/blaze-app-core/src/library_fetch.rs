//! Pictures from a photo library, which come later, in steps, or never (task #88).
//!
//! **Nothing here waits.** The deck of a library ([`LibrarySource`]) can't be read on demand, so its
//! photos never go to the decode pool the way files do. This asks the library's own service
//! ([`PhotoProvider`]) and reads the answers from a channel. A lost answer costs a picture its
//! sharpness, and nothing else: the keys keep working, and every other photo keeps loading.
//!
//! Three sizes, and the rule for each is the owner's (2026-12-23, after a first look around):
//! - [`Size::Quick`], a small picture that's on the computer already, for every photo in reach.
//! - [`Size::Full`], the photo's whole file, once someone rests on a photo. From this computer at
//!   once, from the internet after half a second, so that passing by costs nothing.
//! - [`Size::Middle`], only while the whole file is slow to come, or when it can't: a fast slideshow,
//!   no downloads, or hardly any room on the disk.
//!
//! The next photo's whole file comes ahead of time when it's on this computer already, when there's
//! [plenty](DiskSpace::Plenty) of room for downloads, or when someone is looking
//! [carefully](LibraryFetch::careful). Then nobody waits for it at all.
//!
//! This file is the state and the rules about one request. When to ask for what is
//! `app_core_impl/library_fetch.rs`. The plan is `.taskmaster/docs/photos-library-plan.md`.
//!
//! [`LibrarySource`]: blaze_source::library::LibrarySource

use crate::describe::Arrived;
use blaze_core::RepKind;
use blaze_decode::DecodedImage;
use blaze_render::{Rotation, ScaleMode};
use blaze_source::library::{HeldFile, HeldFiles};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long someone rests on a photo before anything more than its quick picture is asked for.
pub const SETTLE: Duration = Duration::from_millis(250);
/// And before its whole file is downloaded (the owner's "maybe half a second").
pub const REST: Duration = Duration::from_millis(500);
/// The whole file isn't here by now: something in between is better than a blur. Measured
/// (2026-12-22, one good connection): 2 to 3 MB take 0.6 to 1.2 s, 28 MB take 2.7 s, and the one in
/// between about half a second.
pub const SLOW: Duration = Duration::from_millis(2000);
/// Someone who stays this long on [two of three photos](LibraryFetch::careful) is looking at them,
/// not for one (the owner's rule). One photo skipped in between changes nothing.
pub const LOOK: Duration = Duration::from_secs(2);
/// Slides that stay at least this long are to be looked at too (the owner's "about 3 seconds").
pub const SLIDE_LOOK: Duration = Duration::from_secs(3);
/// Slides that go faster than this get nothing from the internet, because it would come too late (the
/// owner's rule: nothing better is fetched while someone moves fast). Decoding whole files would hold
/// them up as well, so they get pictures of about the window's size from this computer.
pub const SLIDE_RUSH: Duration = Duration::from_secs(1);
/// A slideshow nobody has touched for this long may be running for an empty room. At 4 s a slide it
/// downloads some 4 GB an hour, and Photos keeps it all.
pub const UNATTENDED: Duration = Duration::from_secs(60 * 60);
/// Without even a quick picture by now, a plain card goes up, so the next key works.
pub const CARD_AFTER: Duration = Duration::from_millis(100);
/// The loading pie stops after this long without a word. The request itself goes on.
pub const PIE_FOR: Duration = Duration::from_secs(5);
/// A request without a word for this long is given up. Progress starts it over, so a slow
/// connection isn't cut off.
pub const STUCK_AFTER: Duration = Duration::from_secs(20);
const QUICK_STUCK_AFTER: Duration = Duration::from_secs(1);
/// The waits before the second and third try. Then not until the next visit.
pub const RETRY_AFTER: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(60)];
/// Requests at a time, each kind on its own, so none can use up another's places.
pub const MAX_QUICK: usize = 8;
pub const MAX_TILES: usize = 4;
pub const MAX_NETWORK: usize = 2;
/// Half of what a library's service does at once, so that the small pictures never wait for these.
pub const MAX_LOCAL: usize = 4;
pub const MAX_FORMATS: usize = 4;
/// Decoded pictures waiting for the GPU. Above this nothing new is asked for.
pub const MAX_WAITING_BYTES: usize = 128 << 20;
/// A middle picture no larger than this is a refusal: libraries hand out a tiny one when they
/// don't have the right one.
pub const QUICK_EDGE: u32 = 256;

/// How good a picture is. Ordered: a photo only ever gets a better one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Size {
    /// A stopgap the library hands out before its real answer. Never asked for.
    Rough,
    Quick,
    Middle,
    Full,
}

/// Something to do with a photo's whole file once it's here, even if someone has moved on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Errand {
    /// Copy the picture, turned the way it was when they asked.
    Copy(Rotation),
    CopyText(Rotation),
    /// Play the animation, or go to its next picture.
    Animate(crate::animation::AnimWant),
}

impl Errand {
    pub fn same_kind(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// Someone wants `item` described. Dropping this tells the worker that there won't be a picture.
pub(crate) struct PictureWanted {
    pub item: usize,
    pub to: Sender<Arrived>,
    /// Set once nobody waits for the description any more.
    pub cancel: Arc<AtomicBool>,
    pub since: Instant,
    /// How often the library has said that it's downloading.
    pub progress: usize,
}

/// What a request is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Want {
    Quick,
    Middle,
    Full,
    /// The same file as [`Full`](Want::Full), if it's on this computer. Fails at once if not.
    Here,
    /// The same picture as [`Middle`](Want::Middle), or the best there is, from this computer only.
    /// For slides that are gone before anything could come from the internet.
    Local,
    /// A [`Quick`](Want::Quick) for the Thumbnails panel, which looks far beyond the photo on
    /// screen.
    Tile,
    /// Not a picture: what kind of file it is ([`Event::Format`]).
    Format,
}

impl Want {
    fn stuck_after(self) -> Duration {
        match self {
            Want::Quick | Want::Tile | Want::Format => QUICK_STUCK_AFTER,
            Want::Middle | Want::Full | Want::Here | Want::Local => STUCK_AFTER,
        }
    }

    pub fn uses_network(self) -> bool {
        matches!(self, Want::Middle | Want::Full)
    }

    fn most(self) -> usize {
        match self {
            Want::Quick => MAX_QUICK,
            Want::Tile => MAX_TILES,
            Want::Middle | Want::Full => MAX_NETWORK,
            Want::Here => 1,
            Want::Local => MAX_LOCAL,
            Want::Format => MAX_FORMATS,
        }
    }
}

/// How far a request may go.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reach {
    /// Only what's on this computer.
    Here,
    /// To the internet as well, unless the disk is nearly full by the time it's this one's turn.
    /// Others that came before it may have used up the room, and calling a download off doesn't give
    /// it back.
    IfRoom,
    /// Someone asked for this very photo.
    Away,
}

/// A photo library's service. Neither call may wait, and `start` may answer before it returns:
/// that's why the token is ours.
pub trait PhotoProvider: Send + Sync {
    /// Get a picture of the photo called `id`. Answers go to `sink` under `token`: any number of
    /// [`Event::Progress`] and [`Event::Rough`], then one of the others.
    ///
    /// No two requests ever get the same token, whichever album or fetcher they're from.
    fn start(&self, token: u64, id: &str, want: Want, reach: Reach, sink: &Sink);
    /// Nobody wants this one any more. An answer that still comes is ignored.
    fn cancel(&self, token: u64);
    /// How much room there is for what gets downloaded, as of the last picture someone browsed past.
    /// Asked on every tick.
    fn disk_space(&self) -> DiskSpace {
        DiskSpace::Fair
    }
    /// What kind of connection there is. Asked on every tick.
    fn connection(&self) -> Connection {
        Connection::Free
    }
}

/// What keeps the photo on screen from getting sharp. Ordered: worse news comes later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Trouble {
    /// Nothing heard for as long as the loading pie turns.
    Silent,
    Failed,
}

impl Trouble {
    /// US English.
    pub fn text(self) -> &'static str {
        match self {
            Trouble::Silent => "Waiting for iCloud…",
            Trouble::Failed => "Couldn't load the full photo from iCloud",
        }
    }
}

/// What a download costs the person. It's about their money and their data, so it counts for more
/// than the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Connection {
    #[default]
    Free,
    /// A phone's hotspot, for one.
    Metered,
    /// Someone has turned on Low Data Mode, so nothing comes that they didn't ask for.
    LowData,
    /// None at all, as far as the system knows. Asking is still worth a try, and what failed gets
    /// new tries once there's one again.
    Offline,
}

/// Room on the disk the library is on. Whatever it downloads for us stays there for as long as it
/// likes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskSpace {
    /// Too little for anything nobody asked for.
    Low,
    Fair,
    /// So much that a guess that turns out wrong costs nothing worth mentioning.
    Plenty,
}

/// How much browsing downloads (Settings, the owner's three). Using a photo always brings its whole
/// file, and a disk that's nearly full never gets one nobody asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Downloads {
    /// Only pictures in between, which take a tenth of the space.
    Conserve,
    /// The whole photo someone rests on, and the next one when it's likely to be looked at.
    #[default]
    Automatic,
    /// The whole photo and the next few, always.
    Full,
}

/// How many photos come ahead of time at most.
pub const MOST_AHEAD: usize = 3;

/// An answer from the library.
pub enum Event {
    /// Still coming.
    Progress,
    /// Something to look at while the real answer is on its way.
    Rough(Box<DecodedImage>),
    Picture(Box<DecodedImage>),
    /// The whole file ([`Want::Full`]), for the ordinary decoders.
    File(HeldFile),
    /// For [`Want::Format`].
    Format(Known),
    Failed,
}

/// What a library says about a photo's file without fetching it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    /// The extension its format goes by, as edited.
    pub ext: Arc<str>,
    /// What the file was called when it came into the library.
    pub name: Option<Arc<str>>,
}

/// Where a provider leaves its answers, from any thread.
#[derive(Clone)]
pub struct Sink {
    tx: Sender<(u64, Event)>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// The requests someone still waits for, and whether each has a stopgap on its way already.
    open: Arc<Mutex<HashMap<u64, bool>>>,
}

impl Sink {
    /// A sink with no window behind it that waits for these tokens, and what comes out of it. For
    /// trying a provider by hand.
    pub fn listening(tokens: std::ops::Range<u64>) -> (Self, Receiver<(u64, Event)>) {
        let (tx, answers) = channel();
        let open = Arc::new(Mutex::new(tokens.map(|t| (t, false)).collect()));
        let wake = Arc::new(|| {});
        (Self { tx, wake, open }, answers)
    }

    /// Never waits. Wakes the window: it may be asleep, with nothing else to wake it.
    ///
    /// What nobody waits for any more is dropped here, and so is a second stopgap for one request.
    /// Pictures are large, and the window may not be looking: at most two wait for each request.
    pub fn send(&self, token: u64, event: Event) {
        {
            let mut open = self.open.lock().unwrap();
            match (&event, open.get_mut(&token)) {
                (_, None) => return,
                (Event::Progress, _) => {}
                (Event::Rough(_), Some(sent)) if *sent => return,
                (Event::Rough(_), Some(sent)) => *sent = true,
                _ => {
                    open.remove(&token);
                }
            }
        }
        if self.tx.send((token, event)).is_ok() {
            (self.wake)();
        }
    }
}

pub(crate) struct Request {
    pub item: usize,
    pub want: Want,
    /// When we last heard anything.
    pub heard: Instant,
}

/// One stay on one photo. Coming back later is another.
#[derive(Default, Clone, Copy)]
pub(crate) struct Visit {
    pub item: Option<usize>,
    pub since: Option<Instant>,
    /// The first photo of an album that was opened. Nobody is passing by, so what's on this computer is
    /// looked for at once.
    pub opened: bool,
    /// Zoomed in, or its fit changed. That brings a [`Want::Full`] whatever the settings say.
    pub used: bool,
    /// Its whole file is still to come.
    pub wants_full: bool,
    /// The photos after it whose whole files have been asked for ahead of time.
    pub ahead: [Option<usize>; MOST_AHEAD],
    /// The geometry a plain card is up for, when not even the quick picture came.
    pub card: Option<u64>,
    pub mode: Option<ScaleMode>,
}

impl Visit {
    pub fn lasted(&self, now: Instant) -> Duration {
        self.since
            .map_or(Duration::ZERO, |t| now.saturating_duration_since(t))
    }
}

/// One count for every fetcher: albums share a provider, and an old album's request may still be
/// with it when the next one starts asking.
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

/// An open library's requests, and what they've brought.
pub struct LibraryFetch {
    provider: Arc<dyn PhotoProvider>,
    pub(crate) sink: Sink,
    pub(crate) answers: Receiver<(u64, Event)>,
    pub(crate) files: Arc<HeldFiles>,
    running: HashMap<u64, Request>,
    /// The best fitted picture in the ring, per photo.
    pub(crate) best: HashMap<usize, Size>,
    /// On its way into the ring: handed to the drain, or (a full file) to the decode pool.
    pub(crate) staged: HashMap<(usize, RepKind), Size>,
    /// What kind of file each photo is, as far as someone has looked.
    pub(crate) formats: HashMap<usize, Known>,
    /// Whether a photo that the library calls animated has more than one frame, for each whose file has
    /// been here.
    pub(crate) moves: HashMap<usize, bool>,
    /// The photo whose full file is with the decode pool.
    pub(crate) decoding: Option<usize>,
    /// Waiting for their photo's file, first come, first served.
    pub(crate) errands: Vec<(usize, Errand)>,
    /// A description waits for this photo's picture.
    pub(crate) picture_wanted: Option<PictureWanted>,
    /// A description waits for a frame of the video on screen. The number tells it from the ones
    /// before.
    pub(crate) frame_wanted: Option<(u64, Sender<Arrived>)>,
    /// Failed or stuck: how often, and when to ask again.
    waits: HashMap<(usize, Want), (usize, Instant)>,
    /// The deck all of this is about ([`content_gen`](crate::AppCore::content_gen)).
    pub(crate) deck: Option<u64>,
    pub(crate) visit: Visit,
    /// The photos that come after the one on screen, in the direction someone is going.
    pub(crate) after: Vec<usize>,
    pub downloads: Downloads,
    /// Whether anything of the next photo but its quick picture comes ahead of time.
    pub look_ahead: bool,
    /// Whether each of the last three photos got a [`LOOK`], the latest in the lowest bit.
    pub(crate) looks: u8,
    /// The connection when we last looked.
    connection: Connection,
    /// Something has come from the internet since this was last asked.
    pub(crate) reached: bool,
    /// The last key, click or movement.
    pub(crate) touched: Option<Instant>,
    /// It's been said that a slideshow nobody touches is saving space.
    pub(crate) said_saving: bool,
}

impl LibraryFetch {
    /// `wake` gets the window's attention from any thread. `files` is the one the deck reads.
    pub fn new(
        provider: Arc<dyn PhotoProvider>,
        files: Arc<HeldFiles>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let (tx, answers) = channel();
        Self {
            provider,
            sink: Sink {
                tx,
                wake,
                open: Arc::default(),
            },
            answers,
            files,
            running: HashMap::new(),
            best: HashMap::new(),
            staged: HashMap::new(),
            formats: HashMap::new(),
            moves: HashMap::new(),
            decoding: None,
            errands: Vec::new(),
            picture_wanted: None,
            frame_wanted: None,
            waits: HashMap::new(),
            deck: None,
            visit: Visit::default(),
            after: Vec::new(),
            downloads: Downloads::default(),
            look_ahead: true,
            looks: 0,
            connection: Connection::default(),
            reached: false,
            touched: None,
            said_saving: false,
        }
    }

    /// `reach` = how far it may go, if this kind of request does and browsing may use the internet
    /// at all.
    pub(crate) fn start(&mut self, item: usize, id: &str, want: Want, reach: Reach, now: Instant) {
        let running = self
            .running
            .values()
            .filter(|r| r.want == want || (r.want.uses_network() && want.uses_network()));
        // Someone waits for this one, whatever else is being downloaded.
        let asked = want == Want::Middle && self.describes(item);
        if running.count() >= want.most() + usize::from(asked)
            || self.is_running(item, want)
            || !self.may_ask(item, want, now)
        {
            return;
        }
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        self.running.insert(
            token,
            Request {
                item,
                want,
                heard: now,
            },
        );
        self.sink.open.lock().unwrap().insert(token, false);
        let may = self.provider.connection() != Connection::LowData;
        let reach = match want {
            Want::Full => reach,
            Want::Middle if may || reach == Reach::Away => reach,
            _ => Reach::Here,
        };
        self.provider.start(token, id, want, reach, &self.sink);
    }

    /// The request an answer belongs to. `None` for one that's late, double, or cancelled.
    pub(crate) fn asked(&self, token: u64) -> Option<(usize, Want)> {
        self.running.get(&token).map(|r| (r.item, r.want))
    }

    /// A sign of life: the clock for giving up starts over. Only for what really gets a photo
    /// further. The same stopgap once more doesn't.
    pub(crate) fn alive(&mut self, token: u64, now: Instant) {
        if let Some(r) = self.running.get_mut(&token) {
            r.heard = now;
        }
    }

    /// Whether browsing may download whole files at all.
    pub(crate) fn may_download(&self) -> bool {
        let enough = match self.provider.connection() {
            Connection::Free | Connection::Offline => self.downloads != Downloads::Conserve,
            // Only for someone who has chosen it over everything else.
            Connection::Metered => self.downloads == Downloads::Full,
            Connection::LowData => false,
        };
        enough && self.provider.disk_space() != DiskSpace::Low
    }

    /// Whether it may do so for a photo nobody may ever look at.
    pub(crate) fn generous(&self) -> bool {
        self.may_download()
            && (self.downloads == Downloads::Full
                || self.provider.disk_space() == DiskSpace::Plenty)
    }

    /// A slideshow has gone on for so long without anyone touching anything that it no longer downloads
    /// whole photos, because the disk isn't roomy.
    pub(crate) fn saving_space(&self, slide: Option<Duration>, now: Instant) -> bool {
        slide.is_some_and(|slide| slide >= SLIDE_LOOK)
            && !self.careful(slide, now)
            && self.may_download()
            && !self.generous()
    }

    /// Whether someone is really looking at these photos, so that the next one is worth having
    /// before they get there. `slide` = how long a running slideshow shows each.
    pub(crate) fn careful(&self, slide: Option<Duration>, now: Instant) -> bool {
        if let Some(slide) = slide {
            let touched = self.touched.unwrap_or(now);
            return slide >= SLIDE_LOOK && now.saturating_duration_since(touched) < UNATTENDED;
        }
        // The photo on screen counts as soon as it has had its look. Until then it says nothing.
        let looks = match self.visit.lasted(now) >= LOOK {
            true => self.looks << 1 | 1,
            false => self.looks,
        };
        (looks & 0b111).count_ones() >= 2
    }

    /// Someone is about to move on from this photo.
    pub(crate) fn leave(&mut self, now: Instant) {
        if self.visit.item.is_some() && self.visit.since.is_some() {
            let looked = self.visit.lasted(now) >= LOOK;
            self.looks = (self.looks << 1 | u8::from(looked)) & 0b111;
        }
    }

    pub(crate) fn finish(&mut self, token: u64) {
        self.running.remove(&token);
    }

    /// Stop every request `keep` doesn't want. Its place is free at once, whatever the library
    /// does with the news.
    pub(crate) fn cancel_unless(&mut self, keep: impl Fn(&Request) -> bool) {
        let (provider, open) = (&self.provider, &self.sink.open);
        self.running.retain(|&token, r| {
            let stays = keep(r);
            if !stays {
                open.lock().unwrap().remove(&token);
                provider.cancel(token);
            }
            stays
        });
    }

    /// The requests that have gone quiet, given up.
    pub(crate) fn drop_stuck(&mut self, now: Instant) -> Vec<(usize, Want)> {
        let quiet = |r: &Request| now.saturating_duration_since(r.heard) >= r.want.stuck_after();
        let stuck: Vec<_> = self
            .running
            .values()
            .filter(|r| quiet(r))
            .map(|r| (r.item, r.want))
            .collect();
        self.cancel_unless(|r| !quiet(r));
        for &(item, want) in &stuck {
            self.failed(item, want, now);
        }
        stuck
    }

    /// The connection has changed. What couldn't come before may come now.
    pub(crate) fn follow_connection(&mut self) {
        let is = self.provider.connection();
        if std::mem::replace(&mut self.connection, is) != is {
            self.waits.retain(|(_, want), _| !want.uses_network());
            // One that's under way was asked for with the old answer.
            self.cancel_unless(|r| r.want != Want::Middle);
            // What this computer had to offer may have been much smaller than it should be.
            for size in self.best.values_mut().filter(|s| **s == Size::Middle) {
                *size = Size::Quick;
            }
        }
    }

    /// How many photos to look at ahead of time.
    pub(crate) fn how_far(&self) -> usize {
        match self.downloads {
            Downloads::Full => MOST_AHEAD,
            _ => 1,
        }
    }

    /// Take out the errands for one photo.
    pub(crate) fn errands_for(&mut self, item: usize) -> Vec<Errand> {
        let mine = |e: &(usize, Errand)| (e.0 == item).then_some(e.1);
        let found = self.errands.iter().filter_map(mine).collect();
        self.errands.retain(|e| e.0 != item);
        found
    }

    /// Whether a description waits for the picture of `item`.
    pub(crate) fn describes(&self, item: usize) -> bool {
        self.picture_wanted.as_ref().is_some_and(|w| w.item == item)
    }

    /// Give a description what it waits for.
    pub(crate) fn hand_over(&mut self, item: usize, arrived: impl FnOnce() -> Arrived) {
        if let Some(wanted) = self.picture_wanted.take_if(|w| w.item == item) {
            if crate::perf::env_enabled() {
                let ms = wanted.since.elapsed().as_millis();
                let how = match wanted.progress {
                    0 => "without a word of a download".into(),
                    n => format!("with {n} words of a download"),
                };
                eprintln!("[perf] describe: the library's picture after {ms} ms, {how}");
            }
            let _ = wanted.to.send(arrived());
        }
    }

    pub(crate) fn failed(&mut self, item: usize, want: Want, now: Instant) {
        if want == Want::Middle {
            self.picture_wanted.take_if(|w| w.item == item);
        }
        let n = self.waits.get(&(item, want)).map_or(0, |w| w.0);
        let wait = RETRY_AFTER.get(n).copied().unwrap_or_default();
        self.waits.insert((item, want), (n + 1, now + wait));
    }

    pub(crate) fn worked(&mut self, item: usize, want: Want) {
        self.waits.remove(&(item, want));
    }

    /// Out of tries is out of tries, however long ago that was, until the next visit.
    pub(crate) fn may_ask(&self, item: usize, want: Want, now: Instant) -> bool {
        self.waits.get(&(item, want)).is_none_or(|w| {
            // What isn't on this computer now won't be in a second.
            !matches!(want, Want::Here | Want::Local) && w.0 <= RETRY_AFTER.len() && now >= w.1
        })
    }

    /// Whether asking for this has failed since someone came to the photo.
    pub(crate) fn has_failed(&self, item: usize, want: Want) -> bool {
        self.waits.contains_key(&(item, want))
    }

    /// The best fitted picture there is, or that's on its way into the ring.
    pub(crate) fn fit(&self, item: usize) -> Option<Size> {
        self.best
            .get(&item)
            .max(self.staged.get(&(item, RepKind::Fit)))
            .copied()
    }

    pub(crate) fn is_running(&self, item: usize, want: Want) -> bool {
        self.running
            .values()
            .any(|r| r.item == item && r.want == want)
    }

    /// The library answers, to the newest request for that.
    #[cfg(test)]
    pub(crate) fn answers(&self, item: usize, want: Want, event: Event) {
        let mine = |(_, r): &(&u64, &Request)| r.item == item && r.want == want;
        let token = self.running.iter().filter(mine).map(|(t, _)| *t).max();
        self.sink.send(token.expect("nobody asked"), event);
    }

    #[cfg(test)]
    pub(crate) fn running_count(&self, of: impl Fn(Want) -> bool) -> usize {
        self.running.values().filter(|r| of(r.want)).count()
    }

    /// Whether something better is really coming for `item`: a request that has said something
    /// lately.
    pub fn is_loading(&self, item: usize, now: Instant) -> bool {
        self.running.values().any(|r| {
            r.item == item
                && r.want.uses_network()
                && now.saturating_duration_since(r.heard) < PIE_FOR
        })
    }

    /// Whether a download for `item` has gone quiet.
    pub(crate) fn is_silent(&self, item: usize, now: Instant) -> bool {
        self.running.values().any(|r| {
            r.item == item
                && r.want.uses_network()
                && now.saturating_duration_since(r.heard) >= PIE_FOR
        })
    }

    /// Whether browsing gets anything from the internet at all right now.
    pub(crate) fn online(&self) -> bool {
        self.provider.connection() != Connection::LowData
            && self.provider.disk_space() != DiskSpace::Low
    }

    /// Forget everything: another deck, whose photo 3 is another photo.
    pub(crate) fn reset(&mut self, deck: u64) {
        self.cancel_unless(|_| false);
        self.best.clear();
        self.staged.clear();
        self.formats.clear();
        self.moves.clear();
        self.errands.clear();
        self.picture_wanted = None;
        self.decoding = None;
        self.waits.clear();
        self.visit = Visit::default();
        self.files.keep(|_| false);
        self.deck = Some(deck);
    }

    /// Someone came to `item`. Every photo gets new tries on a new visit, and the list of waits
    /// stays as short as the window.
    pub(crate) fn arrive(
        &mut self,
        item: Option<usize>,
        mode: ScaleMode,
        now: Instant,
        near: impl Fn(usize) -> bool,
    ) {
        // What's on its way for the photos after this one is as useful as before.
        let ahead = self.visit.ahead.map(|i| i.filter(|&i| near(i)));
        self.visit = Visit {
            item,
            since: Some(now),
            opened: self.visit.item.is_none(),
            mode: Some(mode),
            ahead,
            ..Visit::default()
        };
        self.waits.retain(|&(i, _), _| Some(i) != item && near(i));
        let staged = &self.staged;
        let coming = |i| near(i) && staged.contains_key(&(i, RepKind::Original));
        self.files.keep(|i| Some(i) == item || coming(i));
        // A full picture still being decoded was for the photo before.
        let files = &self.files;
        self.staged.retain(|&(i, kind), _| {
            kind == RepKind::Fit || Some(i) == item || (near(i) && files.has(i))
        });
    }

    /// When to look again if nothing happens by itself: a request that may be stuck, a retry, the
    /// end of the settle, the plain card. `next` is the photo likely to come after this one.
    pub fn wake(&self, now: Instant, next: Option<usize>) -> Option<Instant> {
        let stuck = self
            .running
            .values()
            .map(|r| r.heard + r.want.stuck_after());
        let quiet = self
            .running
            .values()
            .filter(|r| Some(r.item) == self.visit.item && r.want.uses_network())
            .map(|r| r.heard + PIE_FOR);
        let retries = self
            .waits
            .iter()
            .filter(|((item, want), (n, _))| {
                *n <= RETRY_AFTER.len()
                    && (Some(*item) == self.visit.item || Some(*item) == next)
                    && !matches!(want, Want::Here | Want::Local)
                    && (*want != Want::Full || self.visit.wants_full)
            })
            .map(|(_, w)| w.1);
        let visit = self
            .visit
            .since
            .into_iter()
            .flat_map(|t| [CARD_AFTER, SETTLE, REST, SLOW, LOOK].map(|after| t + after));
        let all = stuck.chain(quiet).chain(retries).chain(visit);
        all.filter(|&t| t > now).min()
    }
}

/// Closing the library leaves nothing running.
impl Drop for LibraryFetch {
    fn drop(&mut self) {
        self.cancel_unless(|_| false);
        self.files.keep(|_| false);
    }
}
