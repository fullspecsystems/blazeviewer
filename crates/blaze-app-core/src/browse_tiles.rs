//! The small pictures in Browse, and the sizes and dates beside the names (task #260). The `AppCore` half is
//! `app_core_impl/browse_tiles.rs`.
//!
//! The strip's tiles go by an item's number in the viewer's deck. Browse has files of its own, in any order, so here a
//! file keeps a number of its own for as long as Blaze runs. Going to another folder and back, sorting and filtering
//! don't make a tile twice.
//!
//! **Only what's in view is asked for**, and a little around it. In a folder with 100,000 files the others may as well
//! not be there. The tiles are made by a few threads that aren't the viewer's, and the memory is shared with the strip.
//! All of it is in memory only.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Weak};
use std::time::SystemTime;

use blaze_core::{Cells, Near, ThumbCache, ThumbDemand};
use blaze_source::ItemSource;

use crate::browse::Rows;
use crate::decode_pool::{DecodePool, Outcome};
use crate::thumbs::THUMB_BUDGET_BYTES;

/// The largest side a tile can be made for. The host says how large it draws them.
pub const EDGES: [u32; 3] = [128, 256, crate::thumbs::THUMB_EDGE];

/// How much of the memory for tiles is Browse's: half of it on screen, and enough to come back to while it's closed.
const OPEN: u64 = THUMB_BUDGET_BYTES / 2;
const CLOSED: u64 = THUMB_BUDGET_BYTES / 8;

/// Tiles being made at once. The viewer's own threads are others, and a film may be playing.
pub(crate) fn workers() -> usize {
    (crate::decode_pool::recommended_workers() / 2).max(2)
}

/// Films that are looked into at once, where looking for a film's best picture takes a decoder of the system and up to a few seconds. The others wait, and photos go past them.
pub(crate) const FILMS_AT_ONCE: usize = 2;

pub(crate) fn is_film(source: &dyn blaze_source::ItemSource, item: usize) -> bool {
    use crate::video::{item_kind, LibraryItemKind};
    matches!(item_kind(source, item), LibraryItemKind::Video(_))
}

/// Decoded and not taken in yet, at most.
pub(crate) const IN_FLIGHT: usize = 32 << 20;

/// A tile, for a host to draw.
pub struct Tile<'a> {
    /// Another number for every picture there ever was, so a host can keep its textures by it.
    pub key: u64,
    pub width: u32,
    pub height: u32,
    /// Plain sRGB, 4 bytes a pixel.
    pub rgba: &'a [u8],
}

pub(crate) struct Pixels {
    pub rgba: Vec<u8>,
    /// The size that was asked for. The picture may be smaller, when the file has no larger one.
    pub edge: u32,
}

/// What a drive says about a file or a folder without anybody opening it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Facts {
    /// `None` for a folder: that would mean looking through all of it.
    pub size: Option<u64>,
    /// Some of a folder couldn't be read, so it's larger than that. Written as "9 KB+".
    pub more: bool,
    pub modified: Option<SystemTime>,
    /// The drive's own number for it, so that a command is about the very one that somebody saw in the list. `None`: the listing didn't say.
    pub number: Option<u64>,
}

impl Facts {
    /// It asks the drive, so never on the app's own thread.
    pub(crate) fn of(path: &std::path::Path) -> Self {
        let facts = std::fs::metadata(path).map_or(Facts::default(), |m| Facts::from(&m));
        // Windows says a file's number only once it's opened, as the listing does in its own go (`folder_list`).
        #[cfg(windows)]
        let facts = Facts {
            number: crate::file_stamp::number(path),
            ..facts
        };
        facts
    }
}

impl From<&std::fs::Metadata> for Facts {
    fn from(about: &std::fs::Metadata) -> Self {
        // A photo library is a folder, whatever it looks like.
        let size = about.is_file().then_some(about.len());
        let modified = about.modified().ok();
        #[cfg(unix)]
        let number = Some(std::os::unix::fs::MetadataExt::ino(about));
        #[cfg(not(unix))]
        let number = None;
        Facts {
            size,
            more: false,
            modified,
            number,
        }
    }
}

/// Which rows a host shows, and how large.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct InView {
    pub first: usize,
    pub last: usize,
    pub edge: u32,
    /// Which rows the host was talking about.
    pub rows: u64,
}

impl InView {
    /// The rows to have ready: as many again on either side.
    pub fn around(&self, rows: usize) -> (usize, usize) {
        let screen = self.last - self.first + 1;
        let last = (self.last + screen).min(rows.saturating_sub(1));
        (self.first.saturating_sub(screen), last)
    }
}

/// Facts on their way: about whom, for which listing, and how they come.
pub(crate) struct Asking {
    pub about: Vec<usize>,
    pub listing: u64,
    pub off: Arc<AtomicBool>,
    pub answer: Receiver<Vec<Facts>>,
    pub asked: std::time::Instant,
}

impl Drop for Asking {
    fn drop(&mut self) {
        self.off.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(crate) struct Tiles {
    pub cache: ThumbCache<Pixels>,
    pub in_view: Option<InView>,
    /// The threads that make them. There from the first time that a tile is needed.
    pub pool: Option<(DecodePool, Receiver<Outcome>)>,
    /// A number for each file that was ever near a view, by what it's found by.
    numbers: HashMap<String, usize>,
    /// The files the threads work on, and a number for them.
    files: Option<Weak<dyn ItemSource>>,
    pub listing: u64,
    /// Whose tile a finished picture is, by its number in those files.
    pub whose: HashMap<usize, usize>,
    /// Those that can't be made. They're tried again when the file has changed.
    pub failed: HashSet<usize>,
    /// Those there was no room for, for as long as the view is the same. Without this they'd be made over and over.
    pub no_room: HashSet<usize>,
    /// What's known about a file, and for which listing that was asked.
    pub facts: HashMap<usize, (u64, Facts)>,
    pub asking: Option<Asking>,
    /// What the last plan was made for. The same again needs none.
    pub planned: Option<Plan>,
    /// The first order for the threads, by the files' names. Which one they finish first is up to the machine.
    #[cfg(test)]
    pub first_order: Vec<String>,
    /// Something is ordered, and may be called off.
    pub ordered: bool,
    /// How often sizes and dates have come.
    pub told: u64,
    /// Pictures of ANSI art that were begun before this are in a look that's no longer chosen (`blaze_decode::look_generation`).
    pub art_look: u64,
}

/// Everything a plan depends on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Plan {
    pub rows: u64,
    pub in_view: InView,
    pub tiles: u64,
    pub failed: usize,
    pub told: u64,
}

impl Tiles {
    /// The pictures of the files whose names `are` such have changed without the files changing: another look for ANSI art is another
    /// shape for every piece. Their tiles stay on show and are made anew, and one that couldn't be made is tried again.
    pub fn refresh_where(&mut self, are: impl Fn(&str) -> bool) {
        let such = self.numbers.iter().filter(|(id, _)| are(id));
        let such: Vec<usize> = such.map(|(_, &number)| number).collect();
        for number in such {
            self.cache.mark_stale(number);
            self.failed.remove(&number);
        }
        self.planned = None;
    }
}

impl Default for Tiles {
    fn default() -> Self {
        Tiles {
            cache: ThumbCache::new(CLOSED),
            in_view: None,
            pool: None,
            numbers: HashMap::new(),
            files: None,
            listing: 0,
            whose: HashMap::new(),
            failed: HashSet::new(),
            no_room: HashSet::new(),
            facts: HashMap::new(),
            asking: None,
            planned: None,
            #[cfg(test)]
            first_order: Vec::new(),
            ordered: false,
            told: 0,
            art_look: 0,
        }
    }
}

impl Tiles {
    /// The number of the file that's found by `id`.
    pub fn number(&mut self, id: String) -> usize {
        let next = self.numbers.len();
        *self.numbers.entry(id).or_insert(next)
    }

    pub fn known(&self, id: &str) -> Option<usize> {
        self.numbers.get(id).copied()
    }

    /// The threads work on these files from now on. What's under way for others is called off with the next plan.
    pub fn work_on(&mut self, files: &Arc<dyn ItemSource>) {
        let old = self.files.as_ref();
        let same = old.is_some_and(|f| std::ptr::addr_eq(f.as_ptr(), Arc::as_ptr(files)));
        if !same {
            self.files = Some(Arc::downgrade(files));
            self.listing += 1;
            self.whose.clear();
            self.asking = None;
        }
    }

    /// What the threads have finished since the last time.
    pub fn landed(&mut self) -> Vec<Outcome> {
        let Some((pool, done)) = &self.pool else {
            return Vec::new();
        };
        let done: Vec<_> = done.try_iter().collect();
        done.iter().for_each(|o| pool.received(o));
        done
    }

    /// The cells around the view, and what's in them.
    pub fn demand(&mut self, rows: &Rows, view: InView) -> Option<ThumbDemand> {
        let listing = rows.listing()?.clone();
        let count = rows.entries.len();
        let last = view.last.min(count.checked_sub(1)?);
        let view = InView {
            first: view.first.min(last),
            last,
            ..view
        };
        let (from, to) = view.around(count);
        let tile = |&entry: &usize| {
            let some = listing.may_have_picture(entry); // a folder has none
            let id = some.then(|| listing.tile_id(entry))?;
            Some(id).filter(|id| !id.is_empty())
        };
        let ids: Vec<_> = rows.entries[from..=to].iter().map(tile).collect();
        let items = ids.into_iter().map(|id| Some(self.number(id?))).collect();
        Some(ThumbDemand {
            visible: (view.first, view.last),
            overscan: (from, to),
            current: view.first + (view.last - view.first) / 2,
            warm: 0,
            cells: Cells::Near(Near::new(from, items, count)),
        })
    }

    /// What's true about a file now, as far as the folder was read last.
    pub fn learn(&mut self, number: usize, facts: Facts) {
        let before = self.facts.insert(number, (self.listing, facts));
        // The file has been changed since: another picture, and perhaps one that can be read now.
        if before.is_some_and(|(_, before)| before != facts) {
            self.cache.mark_stale(number);
            self.failed.remove(&number);
        }
    }

    /// How much memory the strip may have beside this. Nothing is set aside before Browse has been open.
    pub fn strips_share(&self, visible: bool) -> u64 {
        let used = self.cache.used_bytes() > 0;
        THUMB_BUDGET_BYTES
            - match (visible, used) {
                (true, _) => OPEN,
                (false, true) => CLOSED,
                (false, false) => 0,
            }
    }

    /// Take more memory, or give some back.
    pub fn take_share(&mut self, visible: bool) {
        let nothing = ThumbDemand {
            cells: Cells::Near(Near::new(0, Vec::new(), 0)),
            ..ThumbDemand::centered(0, 0)
        };
        let share = if visible { OPEN } else { CLOSED };
        self.cache.set_budget(share, &nothing);
    }

    /// Whether tiles are being made.
    pub fn working(&self) -> bool {
        (self.pool.as_ref()).is_some_and(|(pool, _)| pool.has_work())
    }
}
