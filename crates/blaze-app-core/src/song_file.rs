//! Where a song's bytes are (task #179): in a file of its own, or in an archive.
//!
//! An entry of an archive can only be read from its start. For its tags and cover that's done as far
//! as they need, and only the decoder gets all of it, in memory and never on disk.

use std::io;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use blaze_decode::AudioInput;
use blaze_source::ItemSource;
use blaze_tags::ReadAt;

use crate::metered::{Budget, MeteredEntry, MeteredFile};

#[derive(Clone, Copy)]
pub struct SongFile<'a> {
    source: &'a dyn ItemSource,
    item: usize,
}

impl<'a> SongFile<'a> {
    pub fn new(source: &'a dyn ItemSource, item: usize) -> Self {
        // For everything about the music, a karaoke song in a ZIP of its own is what's in there.
        match source.song_inside(item) {
            Some(source) => SongFile { source, item: 0 },
            None => SongFile { source, item },
        }
    }

    /// `None` in an archive, and for karaoke graphics, which aren't sound that somebody could open.
    pub fn path(&self) -> Option<&'a Path> {
        let path = self.source.path(self.item);
        path.filter(|_| !self.is_graphics())
    }

    /// Whether it's only a song's karaoke graphics.
    pub fn is_graphics(&self) -> bool {
        crate::karaoke::is_graphics(self.name())
    }

    /// All of the file, or its beginning. Nothing with more than `most` bytes.
    pub fn read(&self, first: Option<usize>, most: u64) -> Option<Vec<u8>> {
        if let Some(first) = first {
            return self.source.bytes_prefix(self.item, first).ok();
        }
        let room = usize::try_from(most).unwrap_or(usize::MAX);
        let bytes = self.source.bytes_prefix(self.item, room.saturating_add(1));
        bytes.ok().filter(|b| b.len() <= room)
    }

    /// The folder a cover may be taken from.
    pub fn folder(&self) -> Option<&'a Path> {
        self.source.beside(self.item)
    }

    pub fn name(&self) -> &'a str {
        self.source.name(self.item)
    }

    /// To look for tags and pictures.
    pub fn open(
        &self,
        budget: Budget,
        cancel: Option<&'a AtomicBool>,
    ) -> io::Result<Box<dyn ReadAt + 'a>> {
        Ok(match self.path() {
            Some(path) => Box::new(MeteredFile::open(path, budget, cancel)?),
            None => Box::new(MeteredEntry::open(self.source, self.item, budget, cancel)),
        })
    }

    /// For the decoder. This unpacks an entry, so only on a worker.
    pub fn input(&self) -> io::Result<AudioInput> {
        if self.is_graphics() {
            let song = crate::karaoke::read(*self, None);
            let song = song.ok_or(io::ErrorKind::InvalidData)?;
            return Ok(AudioInput::memory(
                crate::karaoke::silence(&song).into(),
                "silence.wav",
            ));
        }
        match self.path() {
            Some(path) => Ok(AudioInput::file(path)),
            None => Ok(AudioInput::memory(
                self.source.shared_bytes(self.item)?,
                self.name(),
            )),
        }
    }

    /// The names of the files in its folder.
    pub fn siblings(&self) -> Vec<String> {
        self.source.sibling_names(self.item)
    }

    /// `None` also for one that has more than `most` bytes.
    pub fn sibling(&self, name: &str, most: u64) -> Option<Vec<u8>> {
        self.source.sibling_bytes(self.item, name, most).ok()
    }

    /// The first part of one. `most`: how much may be read where a source can't stop halfway.
    pub fn sibling_start(&self, name: &str, first: usize, most: u64) -> Option<Vec<u8>> {
        let start = self.source.sibling_start(self.item, name, first, most);
        start.ok()
    }

    pub fn is_module(&self) -> bool {
        matches!(
            crate::video::item_kind(self.source, self.item),
            crate::video::LibraryItemKind::Audio(crate::audio::AudioContainer::Module)
        )
    }

    /// Whether it's on a disk of this computer. Asks the system, so only on a worker.
    pub fn is_local(&self) -> bool {
        let file = self.source.path(self.item).or(self.source.container());
        file.is_some_and(crate::waveform::is_local)
    }
}
