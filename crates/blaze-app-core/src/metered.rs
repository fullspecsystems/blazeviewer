//! A file read with a budget (task #179, audio plan §5.3): the reader the cover, the tags,
//! Details and identification use for an audio item. Counted at the source, beneath any
//! buffering: every byte that comes off the disk, every read that doesn't continue the one
//! before (a seek), one absolute deadline per job, and the job's cancel flag. Whichever runs
//! out first ends the job with an [`io::Error`] that says which ([`Stop::of`]), so a reader
//! such as `blaze_tags` hands it back unchanged and the caller can tell a cancelled job from
//! a slow disk or a file that asked for too much.
//!
//! No FFmpeg: the decode worker uses it for the picture and tags of a track.

use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// What one job may read of one item (plan §5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub bytes: u64,
    /// Reads that don't continue the previous one. The first read counts unless it starts at 0.
    pub seeks: u32,
    pub deadline: Duration,
}

impl Budget {
    /// The cover and the tags, read when the deck is still: over it, the card.
    pub const COVER_AND_TAGS: Budget = Budget {
        bytes: 32 << 20,
        seeks: 8,
        deadline: Duration::from_secs(2),
    };
    /// Identifying an ambiguous container: over it, *inconclusive*. (The plan's extra 8 MB for
    /// a `moov` at the end is the identification's to ask for, as a second budget.)
    pub const IDENTIFY: Budget = Budget {
        bytes: 2 << 20,
        seeks: 4,
        deadline: Duration::from_secs(1),
    };
    /// Details: over it, the rows so far and "more not read".
    pub const DETAILS: Budget = Budget {
        bytes: 32 << 20,
        seeks: 16,
        deadline: Duration::from_secs(2),
    };
}

/// Why a metered read stopped. Carried inside the [`io::Error`] it returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The job was cancelled ([`io::ErrorKind::Interrupted`]).
    Cancelled,
    /// The deadline passed ([`io::ErrorKind::TimedOut`]).
    Deadline,
    /// The bytes or seeks ran out ([`io::ErrorKind::QuotaExceeded`]).
    Budget,
}

impl Stop {
    /// The stop inside an error from a [`MeteredFile`], or `None` for any other error (the disk's).
    pub fn of(e: &io::Error) -> Option<Stop> {
        e.get_ref()?.downcast_ref::<Stop>().copied()
    }

    fn error(self) -> io::Error {
        let kind = match self {
            Stop::Cancelled => io::ErrorKind::Interrupted,
            Stop::Deadline => io::ErrorKind::TimedOut,
            Stop::Budget => io::ErrorKind::QuotaExceeded,
        };
        io::Error::new(kind, self)
    }
}

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Stop::Cancelled => "cancelled",
            Stop::Deadline => "took too long",
            Stop::Budget => "read more than its budget",
        })
    }
}

impl std::error::Error for Stop {}

/// A file on disk behind a [`Budget`], a deadline and a cancel flag.
pub struct MeteredFile<'a> {
    file: File,
    len: u64,
    budget: Budget,
    until: Instant,
    cancel: Option<&'a AtomicBool>,
    /// Where the last read ended, to tell a continuing read from a seek.
    next: u64,
    read: u64,
    seeks: u32,
}

impl<'a> MeteredFile<'a> {
    /// Open `path` for reading. The deadline starts now.
    pub fn open(path: &Path, budget: Budget, cancel: Option<&'a AtomicBool>) -> io::Result<Self> {
        Self::over(File::open(path)?, budget, cancel)
    }

    /// The same with a file that's open. The deadline starts now.
    pub fn over(file: File, budget: Budget, cancel: Option<&'a AtomicBool>) -> io::Result<Self> {
        let len = file.metadata()?.len();
        Ok(MeteredFile {
            file,
            len,
            budget,
            until: Instant::now() + budget.deadline,
            cancel,
            next: 0,
            read: 0,
            seeks: 0,
        })
    }

    /// Bytes read so far.
    pub fn bytes_read(&self) -> u64 {
        self.read
    }

    /// Seeks counted so far.
    pub fn seeks(&self) -> u32 {
        self.seeks
    }

    fn check(&self) -> Result<(), Stop> {
        if self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(Stop::Cancelled);
        }
        if Instant::now() >= self.until {
            return Err(Stop::Deadline);
        }
        Ok(())
    }
}

impl blaze_tags::ReadAt for MeteredFile<'_> {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.check().map_err(Stop::error)?;
        if buf.is_empty() || at >= self.len {
            return Ok(0);
        }
        let left = self.budget.bytes - self.read;
        if left == 0 {
            return Err(Stop::Budget.error());
        }
        if at != self.next {
            if self.seeks >= self.budget.seeks {
                return Err(Stop::Budget.error());
            }
            self.seeks += 1;
        }
        // Never past the budget, and never past the file's end as it was when opened.
        let want = (buf.len() as u64).min(left).min(self.len - at) as usize;
        let n = read_at(&self.file, &mut buf[..want], at)?;
        self.read += n as u64;
        self.next = at + n as u64;
        // A read blocked in the file system can't be interrupted; say so once it returns.
        self.check().map_err(Stop::error)?;
        Ok(n)
    }
}

/// The first part of an archive's entry is unpacked, and more when it's asked for.
const ENTRY_START: u64 = 256 * 1024;
/// Every tile of a folder of songs costs this much at most.
const ENTRY_MOST: u64 = 8 * 1024 * 1024;

/// An entry of an archive behind the same budget. It can only be unpacked from its start, so what's
/// far into it costs all that comes before, and there are no seeks to count.
pub struct MeteredEntry<'a> {
    source: &'a dyn blaze_source::ItemSource,
    item: usize,
    len: u64,
    most: u64,
    until: Instant,
    cancel: Option<&'a AtomicBool>,
    have: Vec<u8>,
}

impl<'a> MeteredEntry<'a> {
    pub fn open(
        source: &'a dyn blaze_source::ItemSource,
        item: usize,
        budget: Budget,
        cancel: Option<&'a AtomicBool>,
    ) -> Self {
        MeteredEntry {
            source,
            item,
            len: source.size_hint(item).unwrap_or(u64::MAX),
            most: budget.bytes.min(ENTRY_MOST),
            until: Instant::now() + budget.deadline,
            cancel,
            have: Vec::new(),
        }
    }

    fn check(&self) -> io::Result<()> {
        let cancelled = self.cancel.is_some_and(|c| c.load(Ordering::Relaxed));
        let stop = match cancelled {
            true => Stop::Cancelled,
            false if Instant::now() >= self.until => Stop::Deadline,
            false => return Ok(()),
        };
        Err(stop.error())
    }
}

impl blaze_tags::ReadAt for MeteredEntry<'_> {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.check()?;
        let end = at.saturating_add(buf.len() as u64).min(self.len);
        if at >= end {
            return Ok(0);
        }
        let have = self.have.len() as u64;
        if end > have {
            if end > self.most {
                return Err(Stop::Budget.error());
            }
            let to = end.max(have * 4).max(ENTRY_START).min(self.most);
            self.have = self.source.bytes_prefix(self.item, to as usize)?;
            self.check()?;
            if (self.have.len() as u64) < to {
                self.len = self.have.len() as u64; // that's all of it
            }
        }
        let from = self.have.get(at as usize..).unwrap_or_default();
        let n = from.len().min(buf.len());
        buf[..n].copy_from_slice(&from[..n]);
        Ok(n)
    }
}

#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, at)
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blaze_tags::ReadAt;

    fn sample(name: &str, len: usize) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("blaze-metered-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let bytes: Vec<u8> = (0..len).map(|i| i as u8).collect();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn reads_what_is_there_and_counts_it() {
        let path = sample("plain", 1000);
        let mut f = MeteredFile::open(&path, Budget::COVER_AND_TAGS, None).unwrap();
        assert_eq!(f.len(), 1000);
        let mut buf = [0u8; 10];
        assert_eq!(f.read_at(0, &mut buf).unwrap(), 10);
        assert_eq!(buf[9], 9);
        // Continuing where the last read ended is not a seek.
        assert_eq!(f.read_at(10, &mut buf).unwrap(), 10);
        assert_eq!(f.seeks(), 0);
        assert_eq!(f.read_at(995, &mut buf).unwrap(), 5);
        assert_eq!(f.read_at(1000, &mut buf).unwrap(), 0, "the end");
        assert_eq!((f.bytes_read(), f.seeks()), (25, 1));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn the_budget_ends_the_job_and_says_so() {
        let path = sample("bytes", 1000);
        let budget = Budget {
            bytes: 15,
            seeks: 1,
            deadline: Duration::from_secs(60),
        };
        let mut f = MeteredFile::open(&path, budget, None).unwrap();
        let mut buf = [0u8; 10];
        assert_eq!(f.read_at(0, &mut buf).unwrap(), 10);
        assert_eq!(f.read_at(10, &mut buf).unwrap(), 5, "cut to what's left");
        let e = f.read_at(15, &mut buf).unwrap_err();
        assert_eq!(
            (Stop::of(&e), e.kind()),
            (Some(Stop::Budget), io::ErrorKind::QuotaExceeded)
        );
        assert_eq!(
            f.bytes_read(),
            15,
            "nothing past the budget came off the disk"
        );

        let mut f = MeteredFile::open(&path, budget, None).unwrap();
        f.read_at(100, &mut buf).unwrap();
        let e = f.read_at(500, &mut buf).unwrap_err();
        assert_eq!(
            Stop::of(&e),
            Some(Stop::Budget),
            "the second seek is one too many"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_cancel_or_the_deadline_stops_the_next_read() {
        let path = sample("stop", 100);
        let cancel = AtomicBool::new(false);
        let mut f = MeteredFile::open(&path, Budget::DETAILS, Some(&cancel)).unwrap();
        let mut buf = [0u8; 4];
        f.read_at(0, &mut buf).unwrap();
        cancel.store(true, Ordering::Relaxed);
        let e = f.read_at(4, &mut buf).unwrap_err();
        assert_eq!(
            (Stop::of(&e), e.kind()),
            (Some(Stop::Cancelled), io::ErrorKind::Interrupted)
        );

        let gone = Budget {
            deadline: Duration::ZERO,
            ..Budget::DETAILS
        };
        let mut f = MeteredFile::open(&path, gone, None).unwrap();
        let e = f.read_at(0, &mut buf).unwrap_err();
        assert_eq!(
            (Stop::of(&e), e.kind()),
            (Some(Stop::Deadline), io::ErrorKind::TimedOut)
        );
        assert_eq!(f.bytes_read(), 0);
        let _ = std::fs::remove_file(path);
    }

    /// blaze_tags hands the reader's error back unchanged, so the stop survives the walk.
    #[test]
    fn the_stop_comes_back_through_blaze_tags() {
        let path = sample("tags", 4096);
        let cancel = AtomicBool::new(true);
        let mut f = MeteredFile::open(&path, Budget::COVER_AND_TAGS, Some(&cancel)).unwrap();
        match blaze_tags::view(&mut f) {
            Err(blaze_tags::Refused::Source(e)) => assert_eq!(Stop::of(&e), Some(Stop::Cancelled)),
            other => panic!("expected the reader's own error, got {other:?}"),
        }
        let _ = std::fs::remove_file(path);
    }
}
