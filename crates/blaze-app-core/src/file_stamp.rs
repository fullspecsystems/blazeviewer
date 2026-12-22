//! Whether the file at a path is still the one we looked at.
//!
//! A question, an undo or a long copy names a file by its path, and another program can put a
//! different file there meanwhile. Anything that deletes, replaces or edits a file takes its stamp
//! first and checks it again right before acting.

use std::path::Path;

/// A file's size and modified time. Enough to notice an edit or a replacement, on network drives
/// too, where a file's number isn't reliable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    len: u64,
    modified: std::time::SystemTime,
}

impl FileStamp {
    /// `None` when there's no file, or none we can look at.
    pub fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok()?,
        })
    }

    /// Give a file of this size its modified time back. A failure only costs the time.
    pub fn give_time_to(self, path: &Path) {
        let file = std::fs::OpenOptions::new().write(true).open(path);
        if let Some(file) = file
            .ok()
            .filter(|f| f.metadata().is_ok_and(|m| m.len() == self.len))
        {
            let _ = file.set_modified(self.modified);
        }
    }

    /// Whether `path` now holds a different file from the one stamped `before`, or one that wasn't
    /// there then. No file at all is not a different one: acting on it fails by itself, and says so.
    pub fn changed(path: &Path, before: Option<Self>) -> bool {
        Self::of(path).is_some_and(|now| before != Some(now))
    }
}
