//! The picture of the chapter being played, in place of the song's cover (task #179). The
//! orchestration is in `app_core_impl/chapter_art.rs`.

use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use blaze_decode::{DecodedImage, FitBox};
use blaze_source::ItemSource;

use crate::song_file::SongFile;

/// A picture, for a place on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The deck's generation and the item.
    pub song: (u64, usize),
    /// When its chapter begins.
    pub start: Duration,
    /// `None` for all of its pixels.
    pub fit: Option<FitBox>,
}

/// What's up, and what's coming. One picture is read at a time.
#[derive(Default)]
pub struct ChapterArt {
    up: Option<Place>,
    coming: Option<(Place, Receiver<Option<DecodedImage>>)>,
    /// It couldn't be read, so the cover stays.
    bad: Option<Place>,
}

impl ChapterArt {
    /// Whether it's on screen in place of this item's cover.
    pub fn is_up(&self, item: usize) -> bool {
        self.up.is_some_and(|p| p.song.1 == item)
    }

    pub fn up(&self) -> Option<Place> {
        self.up
    }

    pub fn is_coming(&self) -> bool {
        self.coming.is_some()
    }

    /// Something else is on screen now.
    pub fn gone(&mut self) {
        self.up = None;
    }

    /// Read it, unless that's being done, or it's no use.
    pub fn ask(&mut self, place: Place, source: Arc<dyn ItemSource>) {
        if self.coming.is_some() || self.up == Some(place) || self.bad == Some(place) {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let read = move || {
            let song = SongFile::new(source.as_ref(), place.song.1);
            let image = crate::track_picture::of_chapter(song, place.start, place.fit);
            let _ = tx.send(image);
        };
        let thread = std::thread::Builder::new().name("chapter picture".into());
        if thread.spawn(read).is_ok() {
            self.coming = Some((place, rx));
        }
    }

    /// The picture for `want`, once it's there. Then it's up.
    pub fn take(&mut self, want: Option<Place>) -> Option<DecodedImage> {
        let (place, rx) = self.coming.as_ref()?;
        let (place, image) = match rx.try_recv() {
            Ok(image) => (*place, image),
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => (*place, None),
        };
        self.coming = None;
        if image.is_none() {
            self.bad = Some(place);
        }
        let image = image.filter(|_| want == Some(place))?;
        self.up = Some(place);
        Some(image)
    }
}
