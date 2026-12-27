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

use crate::readers::{Place, Readers};

/// A press of P, and a slide, wait this long for the answer.
pub(crate) const PATIENCE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct LiveMovies {
    /// The movie of each photo that somebody stayed on, or that it has none.
    known: HashMap<usize, Option<PathBuf>>,
    looking: Option<Looking>,
}

struct Looking {
    item: usize,
    since: Instant,
    /// Somebody has pressed P meanwhile.
    play: bool,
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
        let (tell, answer) = std::sync::mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        self.looking = Some(Looking {
            item,
            since: now,
            play: false,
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

    /// P was pressed on `item`. `false`: nobody is looking, so whatever is known is all there is.
    pub(crate) fn play_when_known(&mut self, item: usize) -> bool {
        let looking = self.looking.as_mut().filter(|l| l.item == item);
        looking.is_some_and(|l| {
            l.play = true;
            true
        })
    }

    /// An answer that has come: its photo, and whether P was pressed not long before. A look that tripped found nothing.
    pub(crate) fn collect(&mut self, now: Instant) -> Option<(usize, bool)> {
        let looking = self.looking.as_ref()?;
        let movie = match looking.answer.try_recv() {
            Ok(movie) => movie,
            Err(TryRecvError::Disconnected) => None,
            Err(TryRecvError::Empty) => return None,
        };
        let (item, play) = (
            looking.item,
            looking.play && self.comes_soon(looking.item, now),
        );
        self.looking = None;
        self.known.insert(item, movie);
        Some((item, play))
    }

    /// When to look for the answer. It mostly comes at once, but a dead share can take minutes.
    pub(crate) fn wake(&self, now: Instant, frame: Duration) -> Option<Instant> {
        let waited = now.saturating_duration_since(self.looking.as_ref()?.since);
        Some(now + if waited < PATIENCE { frame } else { PATIENCE })
    }
}
