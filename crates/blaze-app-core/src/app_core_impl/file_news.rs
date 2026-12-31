//! **Whether the photo on screen is still the one in its file** (Armin, 2026-12-31). Somebody edits it in another program and comes back, and Blaze went on showing the old one until F5:
//! what's decoded stays in memory for as long as the folder is open.
//!
//! So the file is looked at when its photo comes up, and again when Blaze's window comes to the front: its size and its date, on one of the readers' threads, never while photos fly by.
//! A host that notices more by itself says so with [`AppCore::shown_file_changed`].

use super::*;
use crate::file_stamp::FileStamp;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::SystemTime;

/// A program that's writing the file isn't done yet, so it has to look the same twice, this far apart.
const HOLDS_STILL: Duration = Duration::from_millis(500);
/// A picture landed this long after its file was read, at most. A new file may be read once more for that, which nobody sees.
const DECODES: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct FileNews {
    /// The deck that this is about.
    gen: u64,
    /// When each picture came, which is all that's known of a neighbour that nobody has looked at yet.
    came: HashMap<usize, SystemTime>,
    /// What each file was the last time.
    seen: HashMap<usize, FileStamp>,
    looking: Option<(usize, Receiver<Option<FileStamp>>)>,
    /// The one that has been looked at since it came up.
    looked: Option<usize>,
    /// It was another file, and it's looked at once more then.
    another: Option<(usize, FileStamp, Instant)>,
}

impl FileNews {
    fn follow(&mut self, gen: u64) {
        if self.gen != gen {
            *self = FileNews {
                gen,
                ..Default::default()
            };
        }
    }

    /// Its picture is here.
    pub(super) fn came(&mut self, item: usize, gen: u64) {
        self.follow(gen);
        self.came.entry(item).or_insert_with(SystemTime::now);
    }

    /// Look at it again, although it has been looked at.
    pub(super) fn look_again(&mut self) {
        self.looked = None;
    }

    /// Whether `now` says that the picture is an old one.
    fn is_another(&self, item: usize, now: FileStamp) -> bool {
        match self.seen.get(&item) {
            Some(was) => !was.looks_like(now),
            None => self.came.get(&item).is_some_and(|came| {
                let read = came.checked_sub(DECODES).unwrap_or(*came);
                now.modified() > read
            }),
        }
    }
}

/// It asks the drive, so only on a reader's thread.
fn stamp_of(path: &Path) -> Option<FileStamp> {
    FileStamp::of(path)
}

impl AppCore {
    /// The file on screen, if it's one of its own on a disk and nothing is playing from it: a film or a song goes on with what it has. Asked with every turn of the event loop.
    pub fn shown_file(&self) -> Option<&Path> {
        if self.video.is_some() || self.audio_play.is_some() || self.source.remote() {
            return None;
        }
        let path = self.source.path(self.displayed_item?)?;
        blaze_source::photo_library_of(path)
            .is_none()
            .then_some(path)
    }

    /// The host has seen that this file is another one now, and that nobody is writing it any more.
    pub fn shown_file_changed(&mut self, file: &Path) {
        if self.shown_file() == Some(file) {
            if let Some(item) = self.displayed_item {
                self.read_again(item);
            }
        }
    }

    /// Look at the file on screen when there's reason to, and take in what a look has found. When to come back.
    pub(super) fn tick_file_news(&mut self, now: Instant) -> Option<Instant> {
        const SOON: Duration = Duration::from_millis(50);
        self.still_there.news.follow(self.content_gen);
        // While photos go by, the drive is theirs.
        let on_its_way = self.target_item.is_some() && self.target_item != self.displayed_item;
        let stays = self.held_nav().is_none() && !on_its_way;
        let item = self.displayed_item.filter(|_| stays);
        let news = &mut self.still_there.news;
        if let Some((of, answer)) = &news.looking {
            let (of, stamp) = match answer.try_recv() {
                Err(TryRecvError::Empty) => return Some(now + SOON),
                answer => (*of, answer.ok().flatten()),
            };
            news.looking = None;
            // Whether it's gone altogether is for `still_there` to say.
            if let Some(stamp) = stamp.filter(|_| item == Some(of)) {
                let before = news.another.take().filter(|a| a.0 == of);
                let holds = before.is_some_and(|(_, was, _)| was.looks_like(stamp));
                if holds {
                    self.read_again(of);
                    return Some(now + SOON);
                }
                match news.is_another(of, stamp) {
                    true => news.another = Some((of, stamp, now + HOLDS_STILL)),
                    false => _ = news.seen.insert(of, stamp),
                }
            }
        }
        let item = item?;
        self.shown_file()?;
        let news = &mut self.still_there.news;
        match news.another.filter(|a| a.0 == item) {
            Some((.., at)) if now < at => return Some(at),
            Some(_) => {}
            None if news.looked == Some(item) => return None,
            None => news.another = None,
        }
        news.looked = Some(item);
        let path = self.shown_file()?.to_path_buf();
        let place = path.parent().map(crate::readers::Place::to_list);
        let place = place.unwrap_or(crate::readers::Place::Here);
        let (tell, answer) = std::sync::mpsc::channel();
        self.still_there.news.looking = Some((item, answer));
        self.tree_readers.run(place, Default::default(), move || {
            _ = tell.send(stamp_of(&path));
        });
        Some(now + SOON)
    }

    /// Read a file's picture anew, with all that's known about it. The old one stays on screen until the new one is there.
    fn read_again(&mut self, item: usize) {
        if let Some(path) = self.source.path(item) {
            self.archive_look.forget(path);
        }
        self.meta_cache.remove(&item);
        self.forget_details(item);
        self.recognized_text.remove(&item);
        self.descriptions.remove(&item);
        self.failed.remove(&item);
        self.failed_reason.remove(&item);
        self.preview_resident.remove(&item);
        self.upgrade_done.remove(&item);
        self.invalidate_content();
        self.target_item = self.playlist.current();
        self.request_prefetch();
    }
}

#[cfg(test)]
#[path = "file_news_tests.rs"]
mod tests;
