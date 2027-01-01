//! A text file that's open: somebody asks for the rows around a place, a worker reads them, and the answer comes with a later tick.
//!
//! Each look opens the file anew, with a budget and a deadline of its own, and first asks whether it's still the one it was. A log
//! that has only grown keeps its places. One that was replaced or got shorter begins a new [`Window::edition`], and whoever holds on to a
//! place in the old one has to let go of it.
//!
//! What's known of the file goes with the look and comes back with its answer. So there's only ever one look at a time, and of
//! all that are asked for meanwhile only the last one counts. A drive that has stopped answering keeps the look, and nobody waits.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use blaze_source::Revision;
use blaze_tags::ReadAt;

use super::rows::{Blocks, Row, Rows, Unit};
use crate::metered::{Budget, MeteredFile};
use crate::readers::{Place, Readers};

/// What one look may cost. A screen takes a block or two, and a screen of cut lines a few more.
const LOOK: Budget = Budget {
    bytes: 4 << 20,
    seeks: 64,
    deadline: Duration::from_secs(10),
};
/// The most rows that somebody can ask for above and below.
const MOST_ROWS: usize = 400;
/// As much of the file's beginning and of its end says whether it's still the same.
const SAMPLE: u64 = 4096;

/// A place in the file, and how many rows are wanted around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// A place past the end means the last row.
    pub at: u64,
    pub above: usize,
    pub below: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub row: Row,
    pub bytes: Vec<u8>,
}

/// The rows that somebody asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub look: Look,
    /// Another number means another file: places from before mean nothing in it.
    pub edition: u64,
    /// How large the file is.
    pub len: u64,
    /// From top to bottom, one after the other without a gap. Empty for a file without text.
    pub lines: Vec<Line>,
    /// The one with [`Look::at`] in it.
    pub wanted: usize,
}

/// Why there are no rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// It isn't there any more.
    Gone,
    /// The system doesn't let Blaze read it.
    Forbidden,
    /// The drive took too long, or doesn't answer.
    Slow,
    /// It was changed while it was read, more than once in a row.
    Changing,
    Failed,
}

impl Trouble {
    fn of(e: &io::Error) -> Trouble {
        match e.kind() {
            io::ErrorKind::NotFound => Trouble::Gone,
            io::ErrorKind::PermissionDenied => Trouble::Forbidden,
            io::ErrorKind::TimedOut => Trouble::Slow,
            io::ErrorKind::UnexpectedEof => Trouble::Changing,
            _ => Trouble::Failed,
        }
    }
}

/// What's known of the file.
#[derive(Default)]
struct Known {
    blocks: Blocks,
    edition: u64,
    /// The file as it was with the last look, and samples of it.
    seen: Option<(Revision, Sample)>,
}

/// The first and the last bytes of a file with this size.
#[derive(PartialEq, Eq)]
struct Sample {
    len: u64,
    first: Vec<u8>,
    last: Vec<u8>,
}

impl Sample {
    fn of(file: &mut impl ReadAt, len: u64) -> io::Result<Self> {
        let mut part = |from: u64, to: u64| -> io::Result<Vec<u8>> {
            let mut bytes = vec![0; (to - from) as usize];
            let mut have = 0;
            while have < bytes.len() {
                match file.read_at(from + have as u64, &mut bytes[have..])? {
                    0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                    n => have += n,
                }
            }
            Ok(bytes)
        };
        Ok(Sample {
            len,
            first: part(0, len.min(SAMPLE))?,
            last: part(len.saturating_sub(SAMPLE), len)?,
        })
    }
}

impl Known {
    /// Whether it's still the same file, and what of it still holds.
    fn check(&mut self, file: &mut impl ReadAt, now: Revision) -> io::Result<()> {
        let len = file.len();
        if let Some((before, sample)) = &self.seen {
            if before.holds(&now) {
                return Ok(());
            }
            // It may only have grown, as a log does, or not be changed at all: then what's kept holds, except for its end.
            if len >= sample.len && Sample::of(file, sample.len)? == *sample {
                self.blocks.grew_from(sample.len);
            } else {
                self.blocks = Blocks::default();
                self.edition += 1;
            }
        }
        self.seen = Some((now, Sample::of(file, len)?));
        Ok(())
    }

    fn look(&mut self, path: &Path, look: Look, off: &AtomicBool) -> io::Result<Window> {
        let file = File::open(path)?;
        let now = Revision::of(&file)?;
        let mut file = MeteredFile::over(file, LOOK, Some(off))?;
        self.check(&mut file, now)?;
        let len = file.len();
        let mut lines = Vec::new();
        let mut wanted = 0;
        let rows = Rows::new(file, &mut self.blocks, Unit::Byte, 0);
        let mut rows = rows.ok_or(io::ErrorKind::Unsupported)?;
        if let Some(middle) = rows.row_at(look.at)? {
            let mut all = vec![middle];
            while all.len() <= look.above.min(MOST_ROWS) {
                let Some(row) = rows.before(all[all.len() - 1])? else {
                    break;
                };
                all.push(row);
            }
            wanted = all.len() - 1;
            all.reverse();
            let mut row = middle;
            for _ in 0..look.below.min(MOST_ROWS) {
                let Some(next) = rows.next(row)? else {
                    break;
                };
                all.push(next);
                row = next;
            }
            for row in all {
                let bytes = rows.text(row)?;
                lines.push(Line { row, bytes });
            }
        }
        let edition = self.edition;
        Ok(Window {
            look,
            edition,
            len,
            lines,
            wanted,
        })
    }
}

type Answer = (Known, Result<Window, Trouble>);

struct Asking {
    off: Arc<AtomicBool>,
    answer: Receiver<Answer>,
}

/// A text file that's open. It belongs to the app's own thread, and nothing it does there waits for the disk.
pub struct Session {
    path: PathBuf,
    readers: Readers,
    /// `None` while it's with a worker.
    known: Option<Known>,
    asking: Option<Asking>,
    next: Option<Look>,
}

impl Session {
    pub fn new(path: PathBuf, readers: Readers) -> Self {
        Session {
            path,
            readers,
            known: Some(Known::default()),
            asking: None,
            next: None,
        }
    }

    /// Ask for the rows around a place. Of several that are asked for before the disk has answered, the last one counts.
    pub fn look(&mut self, look: Look) {
        self.next = Some(look);
        self.go();
    }

    fn go(&mut self) {
        let Some(look) = self.next else { return };
        let Some(mut known) = self.known.take() else {
            return;
        };
        self.next = None;
        let (tell, answer) = mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        let (path, stop) = (self.path.clone(), Arc::clone(&off));
        // Whoever goes on to the next item doesn't wait for this, so it isn't dropped with `off`: what's known would be gone.
        self.readers
            .run(Place::of(&self.path), Default::default(), move || {
                let mut window = known.look(&path, look, &stop);
                // Changed right while it was read: once more with the file as it is now.
                if matches!(&window, Err(e) if e.kind() == io::ErrorKind::UnexpectedEof) {
                    window = known.look(&path, look, &stop);
                }
                let _ = tell.send((known, window.map_err(|e| Trouble::of(&e))));
            });
        self.asking = Some(Asking { off, answer });
    }

    /// What has come since the last time. Call it with each tick while [`Self::waits`].
    pub fn poll(&mut self) -> Option<Result<Window, Trouble>> {
        let asking = self.asking.as_ref()?;
        let got = match asking.answer.try_recv() {
            Ok((known, window)) => {
                self.known = Some(known);
                window
            }
            Err(TryRecvError::Empty) => return None,
            // The worker is gone, and what was known with it.
            Err(TryRecvError::Disconnected) => {
                self.known = Some(Known::default());
                Err(Trouble::Failed)
            }
        };
        self.asking = None;
        self.go();
        Some(got)
    }

    /// Whether an answer is still to come.
    pub fn waits(&self) -> bool {
        self.asking.is_some()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(asking) = &self.asking {
            asking.off.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
