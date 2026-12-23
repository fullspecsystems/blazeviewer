//! What has left the collections that were read (task #88). Photos tells an app about every change,
//! also those that came from another device. Most say nothing we need: a photo was fetched from
//! iCloud, a caption changed.
//!
//! Kept apart from PhotoKit so it can be tested: `T` is its list of photos.

use blaze_source::library::CollectionId;
use std::collections::HashSet;
use std::sync::Arc;

/// The collections we go on watching. The one on screen and the ones being read are always among
/// the last few.
const KEPT: usize = 6;

struct List<T> {
    of: CollectionId,
    now: Arc<T>,
    /// Left since this list was read.
    gone: HashSet<Arc<str>>,
    /// Left since an earlier reading. A deck from that one may still be on screen.
    before: HashSet<Arc<str>>,
}

pub(crate) struct Lists<T>(Vec<List<T>>);

impl<T> Default for Lists<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Lists<T> {
    /// `of` is being read, and this is what PhotoKit found. To be called before anything else can
    /// change, or a photo could leave unnoticed.
    pub fn reading(&mut self, of: &CollectionId, now: Arc<T>) {
        let old = self.0.iter().position(|l| l.of == *of);
        let mut before = HashSet::new();
        if let Some(old) = old.map(|i| self.0.remove(i)) {
            before = old.before;
            before.extend(old.gone);
        }
        let list = List {
            of: of.clone(),
            now,
            gone: HashSet::new(),
            before,
        };
        self.0.insert(0, list);
        self.0.truncate(KEPT);
    }

    /// `of` has been read, and holds these. Some may have been gone for a while and come back.
    pub fn read(&mut self, of: &CollectionId, holds: impl Fn(&str) -> bool) {
        if let Some(l) = self.0.iter_mut().find(|l| l.of == *of) {
            l.before.retain(|id| !holds(id));
        }
    }

    pub fn watched(&self) -> Vec<(CollectionId, Arc<T>)> {
        let each = self.0.iter();
        each.map(|l| (l.of.clone(), l.now.clone())).collect()
    }

    /// `of` is now `now`, without `left`. Returns whether that's news.
    pub fn changed(&mut self, of: &CollectionId, now: Arc<T>, left: Vec<Arc<str>>) -> bool {
        let Some(l) = self.0.iter_mut().find(|l| l.of == *of) else {
            return false;
        };
        l.now = now;
        let known = l.gone.len();
        l.gone.extend(left);
        l.gone.len() > known
    }

    pub fn gone(&self, of: &CollectionId) -> Vec<Arc<str>> {
        let list = self.0.iter().find(|l| l.of == *of);
        list.map_or_else(Vec::new, |l| l.gone.union(&l.before).cloned().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(n: usize) -> CollectionId {
        CollectionId::Album(n.to_string().into())
    }

    fn gone(l: &Lists<u32>, of: &CollectionId) -> String {
        let mut ids: Vec<_> = l.gone(of).iter().map(|i| i.to_string()).collect();
        ids.sort();
        ids.concat()
    }

    #[test]
    fn what_leaves_is_told_until_its_back() {
        let mut l = Lists::default();
        let all = CollectionId::All;
        l.reading(&all, Arc::new(1));
        l.read(&all, |_| true);
        assert!(l.changed(&all, Arc::new(2), vec!["b".into()]));
        assert!(!l.changed(&all, Arc::new(3), vec!["b".into()]), "old news");
        assert!(!l.changed(&all, Arc::new(4), vec![]));
        assert!(l.changed(&all, Arc::new(5), vec!["c".into()]));
        assert_eq!(gone(&l, &all), "bc");
        assert_eq!(
            *l.watched()[0].1,
            5,
            "the next change is against the latest"
        );
        assert_eq!(gone(&l, &album(1)), "", "nobody read that one");
        assert!(!l.changed(&album(1), Arc::new(1), vec!["b".into()]));
        // It's read again. Until that's done, the old deck is on screen.
        l.reading(&all, Arc::new(6));
        assert_eq!(gone(&l, &all), "bc");
        // While it was being read, "d" left as well. The reading still has it.
        assert!(l.changed(&all, Arc::new(7), vec!["d".into()]));
        l.read(&all, |id| "abd".contains(id));
        assert_eq!(gone(&l, &all), "cd", "b is back, and c isn't");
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
    }
}
