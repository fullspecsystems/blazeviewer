//! Bursts in a photo library (task #280). A library shows one photo of a burst, and deleting that one
//! deletes them all, so people should see how many there are.
//!
//! Someone can go into a burst and look through all of its photos, as into an archive. In there each of
//! them is a photo of its own, also for the library: a favorite, in an album, turned or deleted without
//! the others (tried 2026-12-24). Only deleting the one that's shown for the burst takes them all.
//!
//! Counting takes about a millisecond for each burst (measured 2026-12-24), so it waits until everything
//! else is on screen, and is only done again when the library has another number of bursts.

use crate::batch::count;
use crate::library_change::{Changed, PhotoId};
use crate::words::number;
use blaze_source::library::{CollectionId, LibraryItem, LibraryOrder};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;

/// How many photos each burst has, by the photo that's shown for it.
pub type BurstSizes = HashMap<PhotoId, usize>;

/// The album that someone went into a burst from.
pub(crate) struct Before {
    pub album: CollectionId,
    /// Its photos, so that going back is at once. `None`: not all of them were there yet.
    pub items: Option<Vec<LibraryItem>>,
    pub order: LibraryOrder,
    /// How many rotations had been saved, and the library's count of changes.
    pub turns: u64,
    pub changes: u64,
}

impl Before {
    /// Where to go back to: the photo of the burst, or what's nearest when that has gone, after it if
    /// there is one.
    pub fn landing(&self, burst: &PhotoId, gone: &HashSet<PhotoId>) -> Option<PhotoId> {
        let items = self.items.as_deref().unwrap_or_default();
        let at = items.iter().position(|i| i.id == *burst)?;
        let near = items[at..].iter().chain(items[..at].iter().rev());
        let left = near.map(|i| &i.id).find(|id| !gone.contains(*id));
        left.cloned()
    }
}

#[derive(Default)]
pub(crate) struct Bursts {
    sizes: BurstSizes,
    /// How many bursts there were when they were last counted.
    counted: Option<usize>,
    /// On its way from a worker.
    pub answer: Option<Receiver<BurstSizes>>,
    /// Goes up when there's something new to show.
    pub news: u64,
}

impl Bursts {
    /// One that has lost all its other photos is an ordinary photo to people.
    pub fn size(&self, id: &str) -> Option<usize> {
        self.sizes.get(id).copied().filter(|&n| n > 1)
    }

    /// The library has this many bursts now. Whether to count what's in them. One counting at a time.
    pub fn should_count(&mut self, there: usize) -> bool {
        if self.answer.is_some() || self.counted == Some(there) {
            return false;
        }
        self.counted = Some(there);
        if there == 0 {
            self.take(BurstSizes::new());
        }
        there > 0
    }

    pub fn take(&mut self, sizes: BurstSizes) {
        self.answer = None;
        if sizes != self.sizes {
            self.sizes = sizes;
            self.news += 1;
        }
    }

    /// Someone has asked for everything to be read again.
    pub fn forget(&mut self) {
        self.counted = None;
    }
}

/// The message after a deletion that wasn't only about ordinary photos, by what's really gone. Photos
/// surprises people twice (measured 2026-12-24): one that somebody has picked in a burst only loses that
/// mark at first, and only goes when it's deleted again. And with the photo that stands for a burst goes
/// all of it but the picked ones.
///
/// `size` = of the burst, when it was one photo that stands for one. `photos`: they all are.
pub(crate) fn deleted(did: &Changed, size: Option<usize>, photos: bool) -> Option<String> {
    let gone = did.photos.len() + did.with_it.len();
    let asked = did.photos.len() + did.stayed.len();
    let there = "in Recently Deleted in Photos";
    if did.with_it.is_empty() && did.stayed.is_empty() {
        return None;
    }
    if asked == 1 {
        return Some(match size {
            _ if gone == 0 => "Photos kept it in its burst. Delete it again to remove it.".into(),
            Some(size) if size == gone => {
                format!("Deleted a burst of {}. It's {there}.", number(gone))
            }
            Some(size) if size > gone => format!(
                "Deleted {} of the {} photos in this burst. They're {there}.",
                number(gone),
                number(size)
            ),
            _ => format!(
                "Deleted {} photos from a burst. They're {there}.",
                number(gone)
            ),
        });
    }
    let kept = match did.stayed.len() {
        0 => String::new(),
        1 => " 1 is still in its burst.".into(),
        n => format!(" {} are still in their bursts.", number(n)),
    };
    let them = if gone == 1 { "It's" } else { "They're" };
    Some(match (gone, did.with_it.is_empty()) {
        (0, _) => "Photos kept them in their bursts. Delete them again to remove them.".into(),
        (_, true) => format!("Deleted {}. {them} {there}.{kept}", count(gone, photos)),
        (_, false) => format!(
            "Deleted {}, with all in bursts. {them} {there}.{kept}",
            count(gone, photos)
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_says_how_many_really_went() {
        let ids = |n: usize| (0..n).map(|i| i.to_string().into()).collect();
        let said = |photos, with_it, stayed, size| {
            let did = Changed {
                photos: ids(photos),
                with_it: ids(with_it),
                stayed: ids(stayed),
                ..Changed::default()
            };
            deleted(&did, size, true).unwrap_or_default()
        };
        assert_eq!(said(3, 0, 0, None), "", "nothing special");
        // Large ones have commas.
        assert_eq!(
            said(1, 1_199, 0, Some(1_200)),
            "Deleted a burst of 1,200. It's in Recently Deleted in Photos."
        );
        assert_eq!(
            said(1, 1_199, 0, Some(2_000)),
            "Deleted 1,200 of the 2,000 photos in this burst. They're in Recently Deleted in Photos."
        );
        assert_eq!(
            said(1, 1_199, 0, None),
            "Deleted 1,200 photos from a burst. They're in Recently Deleted in Photos."
        );
        assert_eq!(
            said(2_000, 1_000, 1_500, None),
            "Deleted 3,000 photos, with all in bursts. They're in Recently Deleted in Photos. \
             1,500 are still in their bursts."
        );
        assert_eq!(
            said(1, 29, 0, Some(30)),
            "Deleted a burst of 30. It's in Recently Deleted in Photos."
        );
        assert_eq!(
            said(1, 4, 0, Some(6)),
            "Deleted 5 of the 6 photos in this burst. They're in Recently Deleted in Photos."
        );
        assert_eq!(
            said(1, 4, 0, None),
            "Deleted 5 photos from a burst. They're in Recently Deleted in Photos."
        );
        assert_eq!(
            said(0, 0, 1, None),
            "Photos kept it in its burst. Delete it again to remove it."
        );
        assert_eq!(
            said(0, 0, 2, None),
            "Photos kept them in their bursts. Delete them again to remove them."
        );
        assert_eq!(
            said(1, 0, 1, None),
            "Deleted 1 photo. It's in Recently Deleted in Photos. 1 is still in its burst."
        );
        assert_eq!(
            said(3, 29, 2, None),
            "Deleted 32 photos, with all in bursts. They're in Recently Deleted in Photos. \
             2 are still in their bursts."
        );
    }

    #[test]
    fn they_are_only_counted_when_their_number_changes() {
        let mut b = Bursts::default();
        assert!(!b.should_count(0), "nothing to count");
        assert!(b.should_count(2));
        b.take([("a".into(), 30)].into());
        assert_eq!((b.should_count(2), b.news), (false, 1));
        b.forget();
        assert!(b.should_count(2), "asked for");
        b.take([("a".into(), 30)].into());
        assert_eq!(b.news, 1, "nothing is different");
        // The last one goes.
        assert!(!b.should_count(0));
        assert_eq!((b.size("a"), b.news), (None, 2));
    }

    #[test]
    fn a_change_during_the_counting_isnt_lost() {
        let mut b = Bursts::default();
        assert!(b.should_count(2));
        b.answer = Some(std::sync::mpsc::channel().1);
        assert!(!b.should_count(3), "one at a time");
        b.take([("a".into(), 30)].into());
        assert!(b.should_count(3));
    }
}
