//! Bursts in a photo library (task #280). A library shows one photo of a burst, and deleting that one
//! deletes them all, so people should see how many there are.
//!
//! Counting takes about a millisecond for each burst (measured 2026-12-24), so it waits until everything
//! else is on screen, and is only done again when the library has another number of bursts.

use crate::batch::count;
use crate::library_change::PhotoId;
use std::collections::HashMap;
use std::sync::mpsc::Receiver;

/// How many photos each burst has, by the photo that's shown for it.
pub type BurstSizes = HashMap<PhotoId, usize>;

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

    /// The message after these were deleted. `None`: none of them was a burst. `photos`: they all are.
    pub fn deleted(&self, ids: &[PhotoId], photos: bool) -> Option<String> {
        let sizes: Vec<_> = ids.iter().filter_map(|id| self.size(id)).collect();
        let (all, first) = (sizes.iter().sum::<usize>(), *sizes.first()?);
        if ids.len() == 1 {
            return Some(format!(
                "Deleted a burst of {first}. It's in Recently Deleted in Photos."
            ));
        }
        let which = match sizes.len() {
            1 => format!("a burst of {first}"),
            n => format!("{n} bursts"),
        };
        Some(format!(
            "Deleted {}, including {which}. They're in Recently Deleted in Photos.",
            count(ids.len() - sizes.len() + all, photos)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bursts(sizes: &[(&str, usize)]) -> Bursts {
        let mut b = Bursts::default();
        b.take(sizes.iter().map(|&(id, n)| (id.into(), n)).collect());
        b
    }

    #[test]
    fn deleting_says_how_many_really_went() {
        let b = bursts(&[("a", 30), ("b", 5), ("c", 1)]);
        let said = |ids: &[&str]| {
            let ids: Vec<PhotoId> = ids.iter().map(|&id| id.into()).collect();
            b.deleted(&ids, true).unwrap_or_default()
        };
        assert_eq!(
            said(&["a"]),
            "Deleted a burst of 30. It's in Recently Deleted in Photos."
        );
        assert_eq!(
            said(&["x", "a", "y"]),
            "Deleted 32 photos, including a burst of 30. They're in Recently Deleted in Photos."
        );
        assert_eq!(
            said(&["a", "b"]),
            "Deleted 35 photos, including 2 bursts. They're in Recently Deleted in Photos."
        );
        assert_eq!(
            said(&["x", "c"]),
            "",
            "the last one of a burst is just a photo"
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
