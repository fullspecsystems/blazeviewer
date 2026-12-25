//! What has left the collections that were read, and whether something came (task #88). Photos tells an app about every change,
//! also those that came from another device. Most say nothing we need: a photo was fetched from
//! iCloud, a caption changed.
//!
//! Kept apart from PhotoKit so it can be tested: `T` is its list of photos.

use blaze_source::library::CollectionId;
use std::collections::HashSet;
use std::sync::Arc;

/// The collections we go on watching: the last few that were read, and the one on screen.
const KEPT: usize = 6;

struct List<T> {
    of: CollectionId,
    /// Which reading this is from.
    number: u64,
    now: Arc<T>,
    /// There's more in it than this list has, or in another order.
    came: bool,
    /// Left since this list was read.
    gone: HashSet<Arc<str>>,
    /// Left since an earlier reading. A deck from that one may still be on screen.
    before: HashSet<Arc<str>>,
}

pub(crate) struct Lists<T> {
    /// The latest reading first.
    lists: Vec<List<T>>,
    on_screen: Option<CollectionId>,
    readings: u64,
}

impl<T> Default for Lists<T> {
    fn default() -> Self {
        Self {
            lists: Vec::new(),
            on_screen: None,
            readings: 0,
        }
    }
}

impl<T> Lists<T> {
    /// `of` is being read, and this is what PhotoKit found. To be called before anything else can
    /// change, or a photo could leave unnoticed. Returns the number of this reading.
    pub fn reading(&mut self, of: &CollectionId, now: Arc<T>) -> u64 {
        let old = self.lists.iter().position(|l| l.of == *of);
        let mut before = HashSet::new();
        if let Some(old) = old.map(|i| self.lists.remove(i)) {
            before = old.before;
            before.extend(old.gone);
        }
        // One burst at a time, or looking into a few would push out the album they're in. The one on
        // screen stays, and any while an album is read: that may be a late reading nobody wants any more.
        let burst = |of: &CollectionId| matches!(of, CollectionId::Burst(_));
        if burst(of) {
            let on_screen = &self.on_screen;
            self.lists
                .retain(|l| !burst(&l.of) || Some(&l.of) == on_screen.as_ref());
        }
        self.readings += 1;
        let list = List {
            of: of.clone(),
            number: self.readings,
            now,
            came: false,
            gone: HashSet::new(),
            before,
        };
        self.lists.insert(0, list);
        let mut n = 0;
        let on_screen = &self.on_screen;
        self.lists.retain(|l| {
            n += 1;
            n <= KEPT || Some(&l.of) == on_screen.as_ref()
        });
        self.readings
    }

    /// That reading is done, and holds these. Some may have been gone for a while and come back. A
    /// reading that another one has overtaken knows nothing about that.
    pub fn read(&mut self, number: u64, holds: impl Fn(&str) -> bool) {
        if let Some(l) = self.lists.iter_mut().find(|l| l.number == number) {
            l.before.retain(|id| !holds(id));
        }
    }

    pub fn watched(&self) -> Vec<(CollectionId, Arc<T>)> {
        let each = self.lists.iter();
        each.map(|l| (l.of.clone(), l.now.clone())).collect()
    }

    /// `of` is now `now`, without `left`, and with something new if any `came`. Returns whether that's
    /// news.
    pub fn changed(
        &mut self,
        of: &CollectionId,
        now: Arc<T>,
        left: Vec<Arc<str>>,
        came: bool,
    ) -> bool {
        let Some(l) = self.lists.iter_mut().find(|l| l.of == *of) else {
            return false;
        };
        l.now = now;
        let known = l.gone.len();
        l.gone.extend(left);
        let more = came && !l.came;
        l.came |= came;
        l.gone.len() > known || more
    }

    /// Whether something has come to `of` since it was last read.
    pub fn came(&self, of: &CollectionId) -> bool {
        self.lists.iter().any(|l| l.of == *of && l.came)
    }

    /// What has left `of`, which is on screen now.
    pub fn gone(&mut self, of: &CollectionId) -> Vec<Arc<str>> {
        if self.on_screen.as_ref() != Some(of) {
            self.on_screen = Some(of.clone());
        }
        let list = self.lists.iter().find(|l| l.of == *of);
        list.map_or_else(Vec::new, |l| l.gone.union(&l.before).cloned().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(n: usize) -> CollectionId {
        CollectionId::Album(n.to_string().into())
    }

    fn gone(l: &mut Lists<u32>, of: &CollectionId) -> String {
        let mut ids: Vec<_> = l.gone(of).iter().map(|i| i.to_string()).collect();
        ids.sort();
        ids.concat()
    }

    #[test]
    fn what_leaves_is_told_until_its_back() {
        let mut l = Lists::default();
        let all = CollectionId::All;
        let n = l.reading(&all, Arc::new(1));
        l.read(n, |_| true);
        assert!(l.changed(&all, Arc::new(2), vec!["b".into()], false));
        assert!(
            !l.changed(&all, Arc::new(3), vec!["b".into()], false),
            "old news"
        );
        assert!(!l.changed(&all, Arc::new(4), vec![], false));
        assert!(l.changed(&all, Arc::new(5), vec!["c".into()], false));
        assert_eq!(gone(&mut l, &all), "bc");
        assert_eq!(
            *l.watched()[0].1,
            5,
            "the next change is against the latest"
        );
        assert_eq!(gone(&mut l, &album(1)), "", "nobody read that one");
        assert!(!l.changed(&album(1), Arc::new(1), vec!["b".into()], false));
        // It's read again. Until that's done, the old deck is on screen.
        let n = l.reading(&all, Arc::new(6));
        assert_eq!(gone(&mut l, &all), "bc");
        // While it was being read, "d" left as well. The reading still has it.
        assert!(l.changed(&all, Arc::new(7), vec!["d".into()], false));
        l.read(n, |id| "abd".contains(id));
        assert_eq!(gone(&mut l, &all), "cd", "b is back, and c isn't");
        // Two readings at once. The first one has an old list, and is done last.
        let old = l.reading(&all, Arc::new(8));
        l.changed(&all, Arc::new(9), vec!["x".into()], false);
        let new = l.reading(&all, Arc::new(10));
        l.read(new, |id| "ab".contains(id));
        l.read(old, |id| "abxcd".contains(id));
        assert_eq!(gone(&mut l, &all), "cdx");
    }

    #[test]
    fn what_comes_is_told_until_its_read() {
        let mut l = Lists::default();
        let all = CollectionId::All;
        l.reading(&all, Arc::new(1));
        assert!(!l.came(&all));
        assert!(l.changed(&all, Arc::new(2), vec![], true));
        assert!(!l.changed(&all, Arc::new(3), vec![], true), "old news");
        assert!(!l.changed(&all, Arc::new(4), vec![], false));
        assert!(l.came(&all) && !l.came(&album(1)));
        l.reading(&all, Arc::new(5));
        assert!(!l.came(&all), "that reading has it");
        // And once more, while that one is still being gone through.
        assert!(l.changed(&all, Arc::new(6), vec![], true));
        assert!(l.came(&all));
    }

    #[test]
    fn the_last_few_collections_are_watched() {
        let mut l = Lists::default();
        for n in 0..20 {
            l.reading(&album(n), Arc::new(n as u32));
            l.reading(&album(n), Arc::new(n as u32));
        }
        let watched: Vec<_> = l.watched().into_iter().map(|w| w.0).collect();
        assert_eq!(watched, (14..20).rev().map(album).collect::<Vec<_>>());
        // The one on screen stays, however many are opened and left again before they come.
        l.changed(&album(17), Arc::new(0), vec!["b".into()], false);
        assert_eq!(gone(&mut l, &album(17)), "b");
        for n in 30..50 {
            l.reading(&album(n), Arc::new(n as u32));
        }
        assert_eq!(gone(&mut l, &album(17)), "b");
        assert_eq!(l.watched().len(), KEPT + 1);
        assert!(l.changed(&album(17), Arc::new(0), vec!["c".into()], false));
        // Until another one is.
        gone(&mut l, &album(49));
        l.reading(&album(50), Arc::new(50));
        assert_eq!(l.watched().len(), KEPT);
    }

    /// The way out of a burst doesn't read the album again, so that has to stay watched.
    #[test]
    fn looking_into_bursts_pushes_nothing_out() {
        let mut l = Lists::default();
        l.reading(&album(0), Arc::new(0));
        for n in 0..3 * KEPT as u32 {
            let burst = CollectionId::Burst(n.to_string().into());
            l.reading(&burst, Arc::new(n));
            gone(&mut l, &burst);
            l.reading(&burst, Arc::new(n)); // refreshed in there
        }
        assert_eq!(l.watched().len(), 2);
        assert!(l.changed(&album(0), Arc::new(1), vec!["b".into()], true));
        assert!(l.came(&album(0)));
    }

    /// Someone clicked an album, went into a burst before it came, and the album is read after all.
    #[test]
    fn a_late_reading_doesnt_end_watching_the_burst() {
        let mut l = Lists::default();
        let burst = CollectionId::Burst("b".into());
        l.reading(&album(0), Arc::new(0));
        l.reading(&burst, Arc::new(1));
        l.reading(&album(1), Arc::new(2)); // even before it's on screen
        gone(&mut l, &burst);
        l.reading(&album(2), Arc::new(3));
        assert!(l.changed(&burst, Arc::new(4), vec!["x".into()], false));
        assert_eq!(gone(&mut l, &burst), "x");
    }
}
