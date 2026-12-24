//! Bursts in the open photo library (task #280): counting them, and what people see of it. The rules are
//! in [`crate::bursts`].

use super::*;
use crate::bursts::Before;
use blaze_source::library::{CollectionId, LibraryItem, MediaKind};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::TryRecvError;

/// These photos, with what someone has done to them since they were read.
fn with_favorites(
    items: impl Iterator<Item = LibraryItem>,
    changed: &HashMap<Arc<str>, bool>,
) -> Vec<LibraryItem> {
    let now = |mut item: LibraryItem| {
        if let Some(&on) = changed.get(&item.id) {
            item.favorite = on;
        }
        item
    };
    items.map(now).collect()
}

impl AppCore {
    /// How many photos a burst has, for the photo that's shown for it. `None` for any other, as long as
    /// nobody has counted, and inside a burst: there it's one photo of many.
    pub fn burst_size(&self, item: usize) -> Option<usize> {
        let id = self.source.stable_id(item)?;
        let view = self.library_view.as_ref().filter(|v| !v.in_burst())?;
        view.bursts.size(id)
    }

    /// What's on screen are the photos of a burst.
    pub fn in_burst(&self) -> bool {
        self.library_view.as_ref().is_some_and(|v| v.in_burst())
    }

    /// The album that the way out of a burst leads to. Empty when no burst is open.
    pub fn burst_parent(&self) -> String {
        let view = self.library_view.as_ref().filter(|v| v.in_burst());
        let before = view.and_then(|v| v.before_burst.as_ref());
        before.map_or(String::new(), |b| self.album_name(&b.album))
    }

    /// Go into the burst that `item` stands for, at that photo, so the picture on screen stays. Returns
    /// false when it's no burst.
    pub(super) fn open_burst(&mut self, item: usize) -> bool {
        if self.burst_size(item).is_none() {
            return false;
        }
        let Some(mut view) = self.library_view.take_if(|v| v.loading.is_none()) else {
            return true; // another album is on its way
        };
        let Some((album, id)) = view.current.clone().zip(self.source.stable_id(item)) else {
            self.library_view = Some(view);
            return true;
        };
        let id: Arc<str> = id.into();
        self.remember_place(&mut view);
        let whole = view.rest.as_ref().is_none_or(|r| !r.items_due) && !view.news.waiting();
        let items = whole.then(|| {
            let there = (0..self.source.len()).filter(|i| !view.gone.contains(i));
            let items = there.filter_map(|i| self.source.library_item(i).cloned());
            with_favorites(items, &view.favorites)
        });
        view.before_burst = Some(Before {
            album,
            items,
            order: view.read_as,
            turns: view.turns,
            changes: view.library.changes(),
        });
        self.load_collection(view, CollectionId::Burst(id.clone()), Some(id));
        true
    }

    /// Back to the album, at the photo of the burst. Returns false when no burst is open.
    pub(super) fn leave_burst(&mut self) -> bool {
        let burst = self.library_view.as_ref().and_then(|v| v.heading_for());
        let Some(CollectionId::Burst(id)) = burst.cloned() else {
            return false;
        };
        let Some(mut view) = self.library_view.take() else {
            return false;
        };
        let Some(before) = view.before_burst.take() else {
            self.load_collection(view, CollectionId::All, Some(id));
            return true;
        };
        let gone: HashSet<_> = view.library.gone(&before.album).into_iter().collect();
        let at = before.landing(&id, &gone).unwrap_or(id);
        // As it was, unless anything there has changed. Then it's read again.
        let same = before.order == view.options.order
            && before.turns == view.turns
            && before.changes == view.library.changes()
            && !view.library.came(&before.album);
        let items = before.items.filter(|_| same);
        let items = items.filter(|items| !items.iter().any(|i| gone.contains(&i.id)));
        let items = items.map(|items| with_favorites(items.into_iter(), &view.favorites));
        self.load_collection_with(view, before.album, Some(at), items);
        true
    }

    /// Nothing else on screen says it.
    pub(super) fn say_how_to_leave_the_burst(&mut self) {
        let of = format!("Burst of {}", self.source.len());
        let key = self.shortcut_for(Action::PlayPause);
        self.show_toast(&match key.is_empty() {
            true => of,
            false => format!("{of}. Press {key} to go back."),
        });
    }

    /// Goes up when a thumbnail may have another number.
    pub fn burst_news(&self) -> u64 {
        self.library_view.as_ref().map_or(0, |v| v.bursts.news)
    }

    /// The list of albums is new. It says how many bursts there are.
    pub(super) fn count_bursts(&mut self) {
        let Some(view) = &mut self.library_view else {
            return;
        };
        let album = view.tree.get(&CollectionId::Media(MediaKind::Bursts));
        let there = album.and_then(|c| c.count).unwrap_or_default();
        if !view.bursts.should_count(there) {
            return;
        }
        let (tx, answer) = std::sync::mpsc::channel();
        view.bursts.answer = Some(answer);
        let (library, wake) = (view.library.clone(), view.wake.clone());
        std::thread::spawn(move || {
            if tx.send(library.bursts()).is_ok() {
                wake();
            }
        });
    }

    pub(super) fn poll_bursts(&mut self) {
        // All of it was deleted.
        if self.in_burst() && self.source.is_empty() {
            self.leave_burst();
        }
        let Some(view) = &mut self.library_view else {
            return;
        };
        match view.bursts.answer.as_ref().map(|a| a.try_recv()) {
            Some(Ok(sizes)) => {
                let before = view.bursts.news;
                view.bursts.take(sizes);
                if view.bursts.news != before {
                    self.emit_panels_changed(); // Details, and the thumbnails
                }
                self.count_bursts(); // there may be more by now
            }
            Some(Err(TryRecvError::Disconnected)) => view.bursts.answer = None,
            Some(Err(TryRecvError::Empty)) | None => {}
        }
    }
}
