//! Bursts in the open photo library (task #280): counting them, and what people see of it. The rules are
//! in [`crate::bursts`].

use super::*;
use blaze_source::library::{CollectionId, MediaKind};
use std::sync::mpsc::TryRecvError;

impl AppCore {
    /// How many photos a burst has, for the photo that's shown for it. `None` for any other, and as long
    /// as nobody has counted.
    pub fn burst_size(&self, item: usize) -> Option<usize> {
        let id = self.source.stable_id(item)?;
        self.library_view.as_ref()?.bursts.size(id)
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
