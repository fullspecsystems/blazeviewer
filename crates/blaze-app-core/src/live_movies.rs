//! Which photos have a movie beside them, which makes them Live Photos (tasks #38 and #39).
//!
//! That takes up to four questions to the disk for a photo that isn't one, and it's the app's own thread that wants to
//! know, for the hint, the toolbar and P. This computer's own disk answers at once. On a share each question is a trip,
//! and one that has stopped answering held the whole window (task #317). So there somebody else asks.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::animation::AnimWant;
use crate::readers::{Place, Readers};

/// A key, and a slide, wait this long for the answer.
pub(crate) const PATIENCE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct LiveMovies {
    /// The movie of each photo that somebody stayed on, or that it has none.
    known: HashMap<usize, Option<PathBuf>>,
    looking: Option<Looking>,
    /// What somebody has pressed a key for meanwhile, and until when that counts.
    wanted: Option<(AnimWant, Instant)>,
    /// The slideshow has taken this one for a photo that doesn't move, since nobody had said otherwise in time.
    still_slide: Option<usize>,
}

struct Looking {
    item: usize,
    since: Instant,
    off: Arc<AtomicBool>,
    answer: Receiver<Option<PathBuf>>,
}

impl Drop for Looking {
    fn drop(&mut self) {
        self.off.store(true, Ordering::Relaxed);
    }
}

impl LiveMovies {
    pub fn get(&self, item: &usize) -> Option<&Option<PathBuf>> {
        self.known.get(item)
    }

    pub fn insert(&mut self, item: usize, movie: Option<PathBuf>) {
        self.known.insert(item, movie);
    }

    /// The deck has changed.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The file of `item` is another one now.
    pub(crate) fn forget(&mut self, item: usize) {
        self.known.remove(&item);
        self.looking.take_if(|l| l.item == item);
    }

    /// Somebody has left the photo, and whatever they wanted there.
    pub(crate) fn moved_on(&mut self) {
        (self.wanted, self.still_slide) = (None, None);
    }

    /// Have somebody look for the movie of `item`, unless they're at it.
    pub(crate) fn look(
        &mut self,
        item: usize,
        now: Instant,
        (readers, place): (&Readers, Place),
        look: impl FnOnce() -> Option<PathBuf> + Send + 'static,
    ) {
        if self.looking.as_ref().is_some_and(|l| l.item == item) {
            return;
        }
        self.wanted = None; // that was for another photo
        let (tell, answer) = std::sync::mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        self.looking = Some(Looking {
            item,
            since: now,
            off: Arc::clone(&off),
            answer,
        });
        readers.run(place, off, move || {
            let _ = tell.send(look());
        });
    }

    /// Whether the answer for `item` is worth waiting for.
    pub(crate) fn comes_soon(&self, item: usize, now: Instant) -> bool {
        let soon =
            |l: &Looking| l.item == item && now.saturating_duration_since(l.since) < PATIENCE;
        self.looking.as_ref().is_some_and(soon)
    }

    /// The slideshow goes on as if nothing moved on `item`, whatever comes later.
    pub(crate) fn is_a_still_slide(&mut self, item: usize) {
        if self.looking.as_ref().is_some_and(|l| l.item == item) {
            self.still_slide = Some(item);
        }
    }

    pub(crate) fn no_slideshow(&mut self) {
        self.still_slide = None;
    }

    pub(crate) fn was_a_still_slide(&self, item: usize) -> bool {
        self.still_slide == Some(item)
    }

    /// A key was pressed on `item`. `false`: nobody is looking, so whatever is known is all there is. P once more takes
    /// it back.
    pub(crate) fn when_known(&mut self, item: usize, want: AnimWant, now: Instant) -> bool {
        if self.looking.as_ref().is_none_or(|l| l.item != item) {
            return false;
        }
        let again = want == AnimWant::Play && self.is_wanted(now) == Some(want);
        self.wanted = (!again).then_some((want, now + PATIENCE));
        true
    }

    fn is_wanted(&self, now: Instant) -> Option<AnimWant> {
        let (want, until) = self.wanted?;
        (now < until).then_some(want)
    }

    /// An answer that has come: its photo, and what a key was pressed for just before. A look that tripped found nothing.
    pub(crate) fn collect(&mut self, now: Instant) -> Option<(usize, Option<AnimWant>)> {
        let looking = self.looking.as_ref()?;
        let movie = match looking.answer.try_recv() {
            Ok(movie) => movie,
            Err(TryRecvError::Disconnected) => None,
            Err(TryRecvError::Empty) => return None,
        };
        let (item, want) = (looking.item, self.is_wanted(now));
        (self.looking, self.wanted) = (None, None);
        self.known.insert(item, movie);
        Some((item, want))
    }

    /// When to look for the answer. It mostly comes at once, but a dead share can take minutes.
    pub(crate) fn wake(&self, now: Instant, frame: Duration) -> Option<Instant> {
        let waited = now.saturating_duration_since(self.looking.as_ref()?.since);
        let soon = waited < PATIENCE || self.is_wanted(now).is_some();
        Some(now + if soon { frame } else { PATIENCE })
    }
}
