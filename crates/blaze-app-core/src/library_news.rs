//! What changes in the open library while it's open: on another device, in Photos, or in another app
//! (task #88). The library says so by itself, so nothing here looks for it every so often.
//!
//! Photos that leave are [`library_view`](crate::library_view)'s business. This is about what's new:
//!
//! - **New photos join with the next step.** They're read ahead of time, on a worker. Putting them in
//!   starts the deck over, and the photo on screen would go soft for a moment, or a film would stop.
//! - **The list of albums** is brought up to date at once. Nothing on screen depends on it.
//! - **Not while a key is held**, and not more often than [`PACE`]. A phone that syncs a holiday
//!   has news several times a second, and listing a large library takes most of a second.

use blaze_source::library::{CollectionId, LibraryItem};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

pub(crate) const PACE: Duration = Duration::from_secs(2);

/// Something to read again, no sooner than a while after the last time.
#[derive(Default)]
pub(crate) struct Due {
    due: bool,
    not_before: Option<Instant>,
}

impl Due {
    pub fn set(&mut self) {
        self.due = true;
    }

    pub fn clear(&mut self) {
        self.due = false;
    }

    /// Whether to start now. That counts as started.
    pub fn take(&mut self, now: Instant) -> bool {
        let go = self.due && self.not_before.is_none_or(|t| now >= t);
        if go {
            (self.due, self.not_before) = (false, Some(now + PACE));
        }
        go
    }

    pub fn wake(&self) -> Option<Instant> {
        self.not_before.filter(|_| self.due)
    }
}

/// An album read again. Only for that album.
pub(crate) struct Fresh<T> {
    pub of: CollectionId,
    /// How many saved rotations it has ([`turns`](crate::library_view::LibraryView::turns)).
    pub turns: u64,
    pub what: T,
}

#[derive(Default)]
pub(crate) struct News {
    /// The library's count of changes when we last looked. `None` = look.
    pub seen: Option<u64>,
    pub albums_seen: u64,
    pub albums: Due,
    pub photos: Due,
    /// `None` comes when the deck shows it all already.
    pub reading: Option<Fresh<Receiver<Option<Vec<LibraryItem>>>>>,
    /// To join with the next step.
    pub here: Option<Fresh<Vec<LibraryItem>>>,
}

impl News {
    /// The album on screen is being read anyway, or is another one.
    /// New photos are being read, or are here and wait for the next step.
    pub fn waiting(&self) -> bool {
        self.reading.is_some() || self.here.is_some()
    }

    pub fn forget_photos(&mut self) {
        (self.reading, self.here, self.seen) = (None, None, None);
        self.photos.clear();
    }

    /// When to look again. Not while the photos are being read: that ends with a wake-up of its own,
    /// and a time that has gone by would keep the window awake until then.
    pub fn wake(&self) -> Option<Instant> {
        let photos = self.photos.wake().filter(|_| self.reading.is_none());
        self.albums.wake().into_iter().chain(photos).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_storm_of_news_is_read_now_and_then() {
        let start = Instant::now();
        let mut due = Due::default();
        assert!(!due.take(start), "nothing to do");
        let mut read = 0;
        for ms in (0..10_000).step_by(10) {
            due.set();
            read += usize::from(due.take(start + Duration::from_millis(ms)));
        }
        assert_eq!(read, 5);
        assert!(due.wake().is_some(), "and the last of it isn't forgotten");
        assert!(due.take(start + Duration::from_secs(20)));
        assert_eq!(due.wake(), None);
    }

    /// The reading wakes the window when it's done. A time that's gone by would do so all along.
    #[test]
    fn nobody_waits_for_more_while_reading() {
        let start = Instant::now();
        let mut news = News::default();
        news.photos.set();
        assert!(news.photos.take(start));
        news.photos.set();
        assert_eq!(news.wake(), Some(start + PACE));
        let (_tx, what) = std::sync::mpsc::channel();
        let of = CollectionId::All;
        news.reading = Some(Fresh { of, turns: 0, what });
        assert_eq!(news.wake(), None);
    }
}
