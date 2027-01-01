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

    /// How large the file was when it was last looked at. The folder's own answer is from when it was opened.
    pub(super) fn size_of(&self, item: usize, gen: u64) -> Option<u64> {
        let seen = self.seen.get(&item).filter(|_| self.gen == gen);
        seen.map(|stamp| stamp.size())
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
pub(super) fn stamp_of(path: &Path) -> Option<FileStamp> {
    FileStamp::of(path)
}

impl AppCore {
    /// The file on screen, if it's one of its own on a disk and nothing is playing from it: a film or a song goes on with what it has. A song that nobody has started yet is only shown.
    /// Asked with every turn of the event loop.
    pub fn shown_file(&self) -> Option<&Path> {
        let plays = self.audio_play.as_ref().is_some_and(|a| !a.parked);
        if self.video.is_some() || plays || self.source.remote() {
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
                // A ZIP that was a song has to be looked into first, and not here.
                if self.source.song_inside(item).is_some() {
                    return self.still_there.news.look_again();
                }
                self.read_again(item, None);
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
                    self.read_again(of, Some(stamp));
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
        let changed = news.another.is_some();
        news.looked = Some(item);
        let path = self.shown_file()?.to_path_buf();
        let place = path.parent().map(crate::readers::Place::to_list);
        let place = place.unwrap_or(crate::readers::Place::Here);
        let (tell, answer) = std::sync::mpsc::channel();
        self.still_there.news.looking = Some((item, answer));
        let source = self.source.clone();
        self.tree_readers.run(place, Default::default(), move || {
            let stamp = stamp_of(&path);
            // What was a song can be an ordinary ZIP now, and the other way round. That's known before its picture is made.
            if changed && source.song_inside(item).is_some() {
                crate::engine::is_packed_song(source.as_ref(), item);
            }
            // And code can be a recording now, or a text with no ending something else: what a look once said is asked again.
            if changed {
                crate::text_file::proven::look_again(&path);
            }
            _ = tell.send(stamp);
        });
        Some(now + SOON)
    }

    /// Read a file's picture anew, with all that's known about it. The old one stays on screen until the new one is there. `now`: what the file is, if somebody has just looked.
    pub(super) fn read_again(&mut self, item: usize, now: Option<FileStamp>) {
        if self.is_parked() {
            self.stop_playback(); // it's parked again with the new picture, if it's still a song
        }
        if let Some(path) = self.source.path(item) {
            self.archive_look.forget(path);
        }
        self.meta_cache.remove(&item);
        self.forget_details(item);
        self.recognized_text.remove(&item);
        self.descriptions.remove(&item);
        // And what's still at work on the old one: its answer would be shown, or even spoken, for the new one.
        if self.text_scan.as_ref().is_some_and(|s| s.item == item) {
            self.text_scan = None;
        }
        if self.describe_scan.as_ref().is_some_and(|s| s.item == item) {
            self.describe_scan = None;
        }
        self.failed.remove(&item);
        self.failed_reason.remove(&item);
        self.preview_resident.remove(&item);
        self.upgrade_done.remove(&item);
        self.invalidate_content();
        if let Some(now) = now {
            let news = &mut self.still_there.news;
            news.follow(self.content_gen);
            news.seen.insert(item, now);
        }
        if self.item_is_audio(item) {
            self.poster_probe = Some(item); // how long it is, for the bar
        }
        self.target_item = self.playlist.current();
        self.request_prefetch();
    }
}

#[cfg(test)]
#[path = "file_news_tests.rs"]
mod tests;
