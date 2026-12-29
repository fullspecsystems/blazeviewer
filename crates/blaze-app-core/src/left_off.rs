//! Where films and long recordings were left (tasks #94.2 and #179), so that they go on from there.
//!
//! They're kept until Blaze quits, whatever else is opened in between (the owner, 2026-12-25), and in RAM
//! only: where somebody stopped watching is nobody's business.

use std::collections::HashMap;
use std::time::Duration;

use blaze_source::ItemSource;

/// By file, not by its position in a folder: files come and go, and so do folders.
#[derive(Debug, Default)]
pub struct LeftOff(HashMap<String, Duration>);

impl LeftOff {
    pub fn get(&self, source: &dyn ItemSource, item: usize) -> Option<Duration> {
        if self.0.is_empty() {
            return None; // most of the time
        }
        self.0.get(&key(source, item)?).copied()
    }

    pub fn keep(&mut self, source: &dyn ItemSource, item: usize, place: Duration) {
        if let Some(key) = key(source, item) {
            self.0.insert(key, place);
        }
    }

    pub fn forget(&mut self, source: &dyn ItemSource, item: usize) {
        if let Some(key) = key(source, item).filter(|_| !self.0.is_empty()) {
            self.0.remove(&key);
        }
    }

    /// Files have another name, or their folder has. `new`: what one is known by now, if it's one of them.
    pub fn follow(&mut self, new: impl Fn(&str) -> Option<String>) {
        let places = self.0.drain();
        self.0 = places
            .map(|(key, at)| (new(&key).unwrap_or(key), at))
            .collect();
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// `None` for what can't be told apart yet.
fn key(source: &dyn ItemSource, item: usize) -> Option<String> {
    if item >= source.len() {
        return None;
    }
    let id = crate::app_core_impl::item_id(source, item);
    if id.is_empty() {
        return None;
    }
    // Many albums have a "01.mp3" in them.
    let inside = source.path(item).is_none();
    Some(match source.container().filter(|_| inside) {
        Some(archive) => format!("{}\0{id}", archive.display()),
        None => id,
    })
}
