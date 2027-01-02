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
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use blaze_source::{ItemSource, Revision};
use blaze_tags::ReadAt;

use super::encoding::{sniff, Encoding, Known as Format, Sniffed};
use super::find::{self, Finding, Needle};
use super::grammar;
use super::lines::{Lines, Mark};
use super::paint::{self, Painted, Painter};
use super::pattern::How;
use super::rows::{Blocks, Row, Rows, Unit, BLOCK};
use super::shown::{plain, shown, Shown};
use super::wrap::breaks;
use crate::metered::{Budget, MeteredFile};
use crate::readers::{Place, Readers};

/// What one look may cost. A screen takes a block or two, and a screen of cut lines a few more.
const LOOK: Budget = Budget {
    bytes: 4 << 20,
    seeks: 64,
    deadline: Duration::from_secs(10),
};
/// The most lines on the screen that somebody can ask for above and below.
const MOST_LINES: usize = 1000;
/// So many bytes above the place somebody looks at, and twice as many below it.
const AROUND: u64 = 768 << 10;
/// As much of the file's beginning and of its end says whether it's still the same.
const SAMPLE: u64 = 4096;
/// A file up to this size has its lines counted with the first look. As far from a mark, or from the beginning, a look counts itself.
const COUNTED_AT_ONCE: u64 = 1 << 20;
/// Lines further into the file than this have no number. Nobody reads that far by lines, and the disk has better things to do.
const COUNTED: u64 = 1 << 30;
/// How much of the file the count reads at a time, and how long that may take. A drive that's slower, or busy, is left alone.
const PART: u64 = 1 << 20;
const PART_MAY_TAKE: Duration = Duration::from_millis(250);
/// The most of a file that's copied at once, and the largest file in an archive that's read.
pub const MOST_COPIED: u64 = 64 << 20;
pub(crate) const MOST_INSIDE: u64 = 64 << 20;

/// Where the text comes from.
#[derive(Clone)]
pub enum Input {
    File(PathBuf),
    /// A file in an archive that's open. Those can only be read from their beginning, so it's read whole, once, and kept.
    Inside(Arc<dyn ItemSource>, usize, Arc<OnceLock<Arc<Vec<u8>>>>),
    /// A file that somebody may only be passing with a key held down. One that's in the cloud isn't downloaded until they stay with it.
    Passing(PathBuf, Arc<AtomicBool>),
    /// A text that Blaze has made from a file, in UTF-8.
    Made(Arc<Vec<u8>>),
}

impl Input {
    pub fn of(source: &Arc<dyn ItemSource>, item: usize) -> Input {
        match source.path(item) {
            Some(path) => Input::File(path.to_path_buf()),
            None => Input::Inside(Arc::clone(source), item, Arc::default()),
        }
    }

    /// `stays`: whether somebody has stopped at it.
    pub fn until(self, stays: &Arc<AtomicBool>) -> Input {
        match self {
            Input::File(path) => Input::Passing(path, Arc::clone(stays)),
            other => other,
        }
    }

    pub(crate) fn place(&self) -> Place {
        match self {
            // What's in the cloud can take minutes, and the texts beside it on this disk have to come meanwhile.
            Input::File(path) | Input::Passing(path, _) => Place::to_list(path),
            Input::Inside(source, item, _) => Place::of_item(source, *item),
            Input::Made(bytes) => Place::Other(Arc::as_ptr(bytes) as usize),
        }
    }

    /// On a reader's thread, which has nothing else to do for this file. The drive is only asked while somebody goes past.
    pub(crate) fn wait_for_somebody(&self, off: &AtomicBool) -> io::Result<()> {
        let Input::Passing(path, stays) = self else {
            return Ok(());
        };
        if stays.load(Ordering::Relaxed) || !crate::browse_counts::only_in_the_cloud(path) {
            return Ok(());
        }
        while !stays.load(Ordering::Relaxed) {
            if off.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn open<'a>(&self, budget: Budget, off: &'a AtomicBool) -> io::Result<Open<'a>> {
        // Nobody wants it any more, and opening can take long on a slow drive.
        if off.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(match self {
            Input::File(path) | Input::Passing(path, _) => {
                self.wait_for_somebody(off)?;
                let file = File::open(path)?;
                let now = Revision::of(&file)?;
                Open::File(MeteredFile::over(file, budget, Some(off))?, now)
            }
            Input::Inside(source, item, kept) => {
                if let Some(bytes) = kept.get() {
                    return Ok(Open::Whole(Arc::clone(bytes)));
                }
                if source.size_hint(*item).is_some_and(|n| n > MOST_INSIDE) {
                    return Err(io::ErrorKind::FileTooLarge.into());
                }
                let bytes = source.shared_bytes(*item)?;
                Open::Whole(Arc::clone(kept.get_or_init(|| bytes)))
            }
            Input::Made(bytes) => Open::Whole(Arc::clone(bytes)),
        })
    }
}

enum Open<'a> {
    File(MeteredFile<'a>, Revision),
    Whole(Arc<Vec<u8>>),
}

impl ReadAt for Open<'_> {
    fn len(&self) -> u64 {
        match self {
            Open::File(file, _) => file.len(),
            Open::Whole(bytes) => bytes.len() as u64,
        }
    }
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Open::File(file, _) => file.read_at(at, buf),
            Open::Whole(bytes) => (&bytes[..]).read_at(at, buf),
        }
    }
}

/// A place in the file, and how many lines on the screen are wanted around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// A place past the end means the last row.
    pub at: u64,
    pub above: usize,
    pub below: usize,
    /// How many columns a line on the screen has. 0: rows aren't wrapped.
    pub columns: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub row: Row,
    /// From 0 on, for a row that begins a line. `None` for the others, and as long as it isn't known.
    pub number: Option<u64>,
    /// As it is in the file, without the line break.
    pub bytes: Vec<u8>,
    pub shown: Shown,
    /// Where in the shown text another line on the screen begins.
    pub breaks: Vec<u32>,
}

impl Line {
    /// How many lines on the screen it takes.
    pub fn tall(&self) -> usize {
        self.breaks.len() + 1
    }
}

/// The rows that somebody asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub look: Look,
    /// Another number means another file: places from before mean nothing in it.
    pub edition: u64,
    /// Which choice of an encoding it was read with ([`Session::is_of_now`]).
    pub reading: u64,
    /// How large the file is.
    pub len: u64,
    /// Where its text begins, after a byte order mark.
    pub first: u64,
    pub encoding: Encoding,
    /// From top to bottom, one after the other without a gap. Empty for a file without text.
    pub lines: Vec<Line>,
    /// The one with [`Look::at`] in it.
    pub wanted: usize,
    /// How many lines the file has, if that's known by now.
    pub total: Option<u64>,
    /// Which line breaks the file's beginning has.
    pub endings: Endings,
    /// It begins as XML or JSON do, whatever its name says.
    pub markup: bool,
}

impl Window {
    /// Its rows as they're in the file, and where.
    fn shown(&self) -> Vec<(u64, Vec<u8>)> {
        let row = |l: &Line| (l.row.start, l.bytes.clone());
        self.lines.iter().map(row).collect()
    }
}

/// Which systems' line breaks a text has. More than one is possible.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Endings {
    /// LF, as on the Mac and on Linux.
    pub lf: bool,
    /// CR and LF, as on Windows.
    pub crlf: bool,
    /// CR alone, as on a Mac before 2001.
    pub cr: bool,
}

impl Endings {
    fn of(sample: &[u8]) -> Self {
        // UTF-16 has zeros between them.
        let letters: Vec<u8> = sample.iter().copied().filter(|b| *b != 0).collect();
        let mut found = Endings::default();
        for (i, b) in letters.iter().enumerate() {
            let before = i.checked_sub(1).map(|i| letters[i]);
            match b {
                b'\n' if before == Some(b'\r') => found.crlf = true,
                b'\n' => found.lf = true,
                _ if before == Some(b'\r') => found.cr = true,
                _ => {}
            }
        }
        found.cr |= letters.len() > 1 && letters.ends_with(b"\r") && !found.crlf;
        found
    }

    /// Nothing for a text of a single line.
    pub fn words(self) -> Option<String> {
        let all = [(self.lf, "LF"), (self.crlf, "CRLF"), (self.cr, "CR")];
        let all: Vec<_> = all
            .iter()
            .filter(|(has, _)| *has)
            .map(|(_, w)| *w)
            .collect();
        (!all.is_empty()).then(|| all.join(", "))
    }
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
    /// It has the name of a text file, and something else in it.
    NotText(Option<Format>),
    /// In an archive, where it would have to be unpacked whole, or more than can be copied.
    TooLarge,
    /// Its archive says it's locked with a password, and has no way to be given one.
    Locked,
    /// Its archive says it's packed in a way that Blaze doesn't read.
    Packed,
    /// Its archive says it didn't come out whole: a sum doesn't match, or it breaks off.
    Damaged,
    Failed,
}

impl Trouble {
    fn of(e: &io::Error) -> Trouble {
        // What an archive says of one of its files comes with a sentence of its own. The system's errors have none, so a
        // file on a disk keeps its words: "locked" there would be wrong, and so would "the system" for an archive.
        let archive_says = e.get_ref().is_some();
        match e.kind() {
            io::ErrorKind::NotFound => Trouble::Gone,
            io::ErrorKind::PermissionDenied if archive_says => Trouble::Locked,
            io::ErrorKind::Unsupported if archive_says => Trouble::Packed,
            io::ErrorKind::InvalidData if archive_says => Trouble::Damaged,
            io::ErrorKind::PermissionDenied => Trouble::Forbidden,
            io::ErrorKind::TimedOut => Trouble::Slow,
            io::ErrorKind::UnexpectedEof => Trouble::Changing,
            io::ErrorKind::FileTooLarge => Trouble::TooLarge,
            _ => Trouble::Failed,
        }
    }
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
        Ok(Sample {
            len,
            first: read(file, 0, len.min(SAMPLE))?,
            last: read(file, len.saturating_sub(SAMPLE), len)?,
        })
    }
}

pub(super) fn read(file: &mut impl ReadAt, from: u64, to: u64) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; (to - from) as usize];
    let mut have = 0;
    while have < bytes.len() {
        match file.read_at(from + have as u64, &mut bytes[have..])? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => have += n,
        }
    }
    Ok(bytes)
}

/// The file as it was with the last look.
struct Seen {
    revision: Revision,
    sample: Sample,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Still {
    Same,
    /// It goes on after where it ended.
    Grown,
    Another,
}

impl Seen {
    fn still(&self, file: &mut impl ReadAt, now: &Revision) -> io::Result<Still> {
        if self.revision.holds(now) {
            return Ok(Still::Same);
        }
        // It may only have grown, as a log does, or not be changed at all. One that's as long as before and was written to has another
        // word somewhere, and the samples may not show it.
        let (before, len) = (self.sample.len, file.len());
        let written = len == before && self.revision.differs(now);
        if len < before || written || Sample::of(file, before)? != self.sample {
            return Ok(Still::Another);
        }
        Ok(if len > before {
            Still::Grown
        } else {
            Still::Same
        })
    }
}

/// The count of the lines, which a worker of its own goes on with.
struct Count {
    lines: Lines,
    /// Another number means that this is another count, and who goes on with the one from before has to stop.
    of: u64,
}

type Counts = Arc<Mutex<Count>>;

fn lock(counts: &Counts) -> MutexGuard<'_, Count> {
    counts.lock().unwrap_or_else(|e| e.into_inner())
}

/// What's known of the file.
struct Known {
    blocks: Blocks,
    edition: u64,
    seen: Option<Arc<Seen>>,
    /// What the look into the file's beginning said, or what somebody chose.
    text: Option<(Encoding, u64)>,
    endings: Endings,
    markup: bool,
    counts: Counts,
}

impl Known {
    fn new(counts: Counts) -> Self {
        Known {
            blocks: Blocks::default(),
            edition: 0,
            seen: None,
            text: None,
            endings: Endings::default(),
            markup: false,
            counts,
        }
    }

    /// Whether it's still the same file, and what of it still holds.
    fn check(&mut self, file: &mut Open) -> io::Result<()> {
        let now = match file {
            Open::File(_, now) => *now,
            Open::Whole(_) => return Ok(()),
        };
        let len = file.len();
        if let Some(seen) = self.seen.clone() {
            match seen.still(file, &now)? {
                Still::Same if seen.revision.holds(&now) => return Ok(()),
                Still::Same => {}
                Still::Grown => {
                    self.blocks.grew_from(seen.sample.len);
                    let mut counts = lock(&self.counts);
                    counts.lines.goes_on();
                    // Whoever counts up to the old end would say that it's the end.
                    counts.of += 1;
                    drop(counts);
                    if seen.sample.len == 0 {
                        self.text = None;
                    }
                }
                Still::Another => self.forget(),
            }
        }
        let sample = Sample::of(file, len)?;
        self.seen = Some(Arc::new(Seen {
            revision: now,
            sample,
        }));
        Ok(())
    }

    /// The file's encoding, and where its text begins.
    fn text(
        &mut self,
        file: &mut Open,
        chosen: Option<Encoding>,
    ) -> Result<(Encoding, u64), Trouble> {
        if let Some(known) = self.text {
            if chosen.is_none_or(|c| c == known.0) {
                return Ok(known);
            }
        }
        let len = file.len().min(BLOCK);
        let sample = read(file, 0, len).map_err(|e| Trouble::of(&e))?;
        let said = sniff(&sample, len == file.len());
        let text = match (chosen, said) {
            (None, Sniffed::Text(encoding, first)) => (encoding, first),
            (None, Sniffed::Known(format)) => return Err(Trouble::NotText(Some(format))),
            (None, Sniffed::Binary) => return Err(Trouble::NotText(None)),
            (Some(encoding), Sniffed::Text(guess, first)) if encoding == guess => (encoding, first),
            (Some(encoding), _) => (encoding, 0),
        };
        self.text = Some(text);
        self.endings = Endings::of(&sample);
        let begins = sample
            .iter()
            .skip(text.1 as usize)
            .filter(|b| !matches!(b, 0 | b' ' | b'\t' | b'\r' | b'\n'));
        self.markup = matches!(begins.copied().next(), Some(b'<' | b'{'));
        let mut counts = lock(&self.counts);
        counts.lines = Lines::new(text.0.unit(), text.1);
        counts.of += 1;
        Ok(text)
    }

    fn forget(&mut self) {
        self.blocks = Blocks::default();
        self.edition += 1;
        (self.text, self.seen) = (None, None);
    }

    fn look(
        &mut self,
        input: &Input,
        look: Look,
        chosen: Option<Encoding>,
        off: &AtomicBool,
    ) -> Result<Window, Trouble> {
        let trouble = |e: io::Error| Trouble::of(&e);
        let mut file = input.open(LOOK, off).map_err(trouble)?;
        self.check(&mut file).map_err(trouble)?;
        let (encoding, first) = self.text(&mut file, chosen)?;
        self.rows(file, look, encoding, first).map_err(trouble)
    }

    fn rows(
        &mut self,
        file: Open,
        look: Look,
        encoding: Encoding,
        first: u64,
    ) -> io::Result<Window> {
        let (len, unit) = (file.len(), encoding.unit());
        let rows = Rows::new(file, &mut self.blocks, unit, first);
        let mut rows = rows.ok_or(io::ErrorKind::Unsupported)?;
        if len <= COUNTED_AT_ONCE && lock(&self.counts).lines.total().is_none() {
            let mut lines = Lines::new(unit, first);
            rows.each_part(first.min(len), len, |part| lines.count(part))?;
            lines.finish();
            let mut counts = lock(&self.counts);
            counts.lines = lines;
            counts.of += 1;
        }
        let (mut lines, mut wanted) = (Vec::new(), 0);
        if let Some(middle) = rows.row_at(look.at)? {
            let line = |rows: &mut Rows<'_, Open<'_>>, row: Row| -> io::Result<Line> {
                let bytes = rows.text(row)?;
                let shown = shown(encoding, &bytes);
                let breaks = breaks(&shown.text, look.columns);
                Ok(Line {
                    row,
                    number: None,
                    bytes,
                    shown,
                    breaks,
                })
            };
            lines.push(line(&mut rows, middle)?);
            // Rows of a long line have kilobytes each. What's on the screen is enough then, and not as much around it as usual.
            let (mut row, mut have, mut bytes) = (middle, 0, 0);
            while have < look.above.min(MOST_LINES) && bytes < AROUND {
                let Some(before) = rows.before(row)? else {
                    break;
                };
                lines.push(line(&mut rows, before)?);
                have += lines[lines.len() - 1].tall();
                bytes += before.end - before.start;
                row = before;
            }
            wanted = lines.len() - 1;
            lines.reverse();
            (row, have, bytes) = (middle, 0, 0);
            while have < look.below.min(MOST_LINES) && bytes < 2 * AROUND {
                let Some(next) = rows.next(row)? else {
                    break;
                };
                lines.push(line(&mut rows, next)?);
                have += lines[lines.len() - 1].tall();
                bytes += next.end - next.start;
                row = next;
            }
            // From the first line that begins here on. Counting up to one that's far from a known line would take too long, and the next one may
            // be nearer: that's so after a very long line. Rows that go on from above have no number, so nothing is read for them.
            let (mut number, mut tries) = (None, 2);
            for line in lines.iter_mut().filter(|l| l.row.begins) {
                number = match number {
                    Some(n) => Some(n + 1),
                    None if tries > 0 => {
                        tries -= 1;
                        self::number_of(&mut rows, &self.counts, unit, first, line.row)?
                    }
                    None => None,
                };
                line.number = number;
            }
        }
        Ok(Window {
            look,
            edition: self.edition,
            reading: 0,
            len,
            first,
            encoding,
            lines,
            wanted,
            total: lock(&self.counts).lines.total(),
            endings: self.endings,
            markup: self.markup,
        })
    }
}

/// The number of the line that `row` is in, if it's known or can be counted from somewhere near.
fn number_of(
    rows: &mut Rows<'_, Open<'_>>,
    counts: &Counts,
    unit: Unit,
    first: u64,
    row: Row,
) -> io::Result<Option<u64>> {
    let near = Mark { at: first, line: 0 };
    let mark = lock(counts).lines.mark(row.start).unwrap_or(near);
    if row.start - mark.at > COUNTED_AT_ONCE {
        return Ok(None);
    }
    let mut from_there = Lines::new(unit, mark.at);
    rows.each_part(mark.at, row.start, |part| from_there.count(part))?;
    let begun = mark.line + from_there.begun();
    Ok(Some(if row.begins {
        begun
    } else {
        begun.saturating_sub(1)
    }))
}

/// Count on from where the count has come to, until it's done, somebody else counts, or the drive is too slow for that.
fn count_on(input: &Input, seen: &Seen, counts: &Counts, of: u64, off: &AtomicBool) {
    let budget = Budget {
        bytes: 2 * COUNTED,
        seeks: u32::MAX as _,
        deadline: Duration::from_secs(120),
    };
    let Ok(mut file) = input.open(budget, off) else {
        return;
    };
    if let Open::File(_, now) = &file {
        let now = *now;
        if !matches!(seen.still(&mut file, &now), Ok(Still::Same)) {
            return;
        }
    }
    let len = file.len();
    loop {
        let from = lock(counts).lines.next();
        let to = (from + PART).min(len);
        let begun = Instant::now();
        let Ok(part) = read(&mut file, from.min(to), to) else {
            return;
        };
        let slow = begun.elapsed() > PART_MAY_TAKE;
        let mut counts = lock(counts);
        if counts.of != of || off.load(Ordering::Relaxed) {
            return;
        }
        counts.lines.count(&part);
        if to == len {
            return counts.lines.finish();
        }
        if slow || to >= COUNTED {
            return;
        }
    }
}

type Answer = (Known, Result<Window, Trouble>);

/// Work on another thread. Dropped, nobody wants it any more.
pub struct Asking<T> {
    off: Arc<AtomicBool>,
    answer: Receiver<T>,
}

impl<T> Asking<T> {
    /// `None`: it isn't done. `lost` if it never will be.
    pub fn poll(&self, lost: T) -> Option<T> {
        match self.answer.try_recv() {
            Err(TryRecvError::Empty) => None,
            got => Some(got.unwrap_or(lost)),
        }
    }
}

impl<T> Drop for Asking<T> {
    fn drop(&mut self) {
        self.off.store(true, Ordering::Relaxed);
    }
}

/// A text file that's open. It belongs to the app's own thread, and nothing it does there waits for the disk.
pub struct Session {
    input: Input,
    readers: Readers,
    /// `None` while it's with a worker.
    known: Option<Known>,
    counts: Counts,
    /// The file as the last answer had it.
    seen: Option<Arc<Seen>>,
    chosen: Option<Encoding>,
    chosen_anew: bool,
    asking: Option<Asking<Answer>>,
    next: Option<Look>,
    counting: Option<(u64, Asking<()>)>,
    copying: Option<Asking<Result<String, Trouble>>>,
    painter: Painting,
    finding: Option<(Finding, Asking<Result<(), Trouble>>)>,
    /// Another number for each encoding that was chosen.
    reading: u64,
    /// Painting has failed. It's tried again once the file has been read anew, and not with every tick.
    paints_later: bool,
    /// Whoever wanted to paint found another file than the one that's known.
    changed: bool,
    /// Nothing that's known of the file holds any more.
    begins_anew: bool,
    /// Set when nobody has this file open any more. What still waits for a thread then is dropped. Not when only a newer look is wanted:
    /// what's known of the file goes along with each job, and has to come back.
    gone: Arc<AtomicBool>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::Relaxed);
    }
}

/// What a painter brings back: itself, with all it knows, and the colours. `None`: this file has none.
type Colours = (Painter, Option<Vec<Painted>>);

/// Who knows the file's colours. It's for one edition of the file in one encoding.
#[derive(Default)]
enum Painting {
    #[default]
    NotYet,
    Here(Painter, (u64, Encoding)),
    /// For a dark page, or a light one.
    Away(
        (u64, Encoding),
        bool,
        Asking<Result<Colours, io::ErrorKind>>,
    ),
    /// This file has no colours.
    Never,
}

impl Session {
    pub fn new(input: Input, readers: Readers) -> Self {
        let counts = Arc::new(Mutex::new(Count {
            lines: Lines::new(Unit::Byte, 0),
            of: 0,
        }));
        Session {
            input,
            readers,
            known: Some(Known::new(Arc::clone(&counts))),
            counts,
            seen: None,
            chosen: None,
            chosen_anew: false,
            asking: None,
            next: None,
            counting: None,
            copying: None,
            painter: Painting::NotYet,
            finding: None,
            reading: 0,
            paints_later: false,
            changed: false,
            begins_anew: false,
            gone: Arc::default(),
        }
    }

    /// Ask for the rows around a place. Of several that are asked for before the disk has answered, the last one counts.
    pub fn look(&mut self, look: Look) {
        self.next = Some(look);
        self.go();
    }

    /// Read the file in this encoding from the next look on, also if it doesn't look like text. `None`: as its beginning says.
    pub fn choose(&mut self, encoding: Option<Encoding>) {
        self.chosen = encoding;
        self.chosen_anew = true;
        self.reading += 1;
        self.finding = None;
    }

    /// Whether this was read in the encoding that's chosen now. Places and words from before mean nothing any more.
    pub fn is_of_now(&self, window: &Window) -> bool {
        window.reading == self.reading
    }

    pub fn chosen(&self) -> Option<Encoding> {
        self.chosen
    }

    fn go(&mut self) {
        let Some(look) = self.next else { return };
        let Some(mut known) = self.known.take() else {
            return;
        };
        self.next = None;
        if std::mem::take(&mut self.begins_anew) {
            known.forget();
        }
        // What was known may be somebody's choice, and not what the file says.
        if std::mem::take(&mut self.chosen_anew) {
            known.text = None;
        }
        let (tell, answer) = mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        let (input, chosen, stop) = (self.input.clone(), self.chosen, Arc::clone(&off));
        let reading = self.reading;
        self.readers
            .run(self.input.place(), Arc::clone(&self.gone), move || {
                let mut window = known.look(&input, look, chosen, &stop);
                // Changed right while it was read: once more with the file as it is now.
                if matches!(window, Err(Trouble::Changing)) {
                    window = known.look(&input, look, chosen, &stop);
                }
                if let Ok(window) = &mut window {
                    window.reading = reading;
                }
                let _ = tell.send((known, window));
            });
        self.asking = Some(Asking { off, answer });
    }

    /// What has come since the last time. Call it with each tick while [`Self::waits`].
    pub fn poll(&mut self) -> Option<Result<Window, Trouble>> {
        let asking = self.asking.as_ref()?;
        let got = match asking.answer.try_recv() {
            Ok((known, window)) => {
                self.seen.clone_from(&known.seen);
                self.known = Some(known);
                window
            }
            Err(TryRecvError::Empty) => return None,
            // The worker is gone, and what was known with it.
            Err(TryRecvError::Disconnected) => {
                self.known = Some(Known::new(Arc::clone(&self.counts)));
                Err(Trouble::Failed)
            }
        };
        self.asking = None;
        self.go();
        if got.is_ok() {
            self.paints_later = false;
            self.count();
        }
        Some(got)
    }

    /// Whether an answer is still to come.
    pub fn waits(&self) -> bool {
        self.asking.is_some()
            || self.copying.is_some()
            || matches!(self.painter, Painting::Away(..))
    }

    /// Go on counting lines, unless somebody does or nothing is left to count.
    fn count(&mut self) {
        let (of, done) = {
            let counts = lock(&self.counts);
            let far = counts.lines.next() >= COUNTED;
            (counts.of, far || counts.lines.total().is_some())
        };
        let same = self.counting.as_ref().is_some_and(|(n, asking)| {
            *n == of && matches!(asking.answer.try_recv(), Err(TryRecvError::Empty))
        });
        let Some(seen) = self.seen.clone().filter(|_| !done && !same) else {
            return;
        };
        let (tell, answer) = mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        let (input, counts, stop) = (self.input.clone(), Arc::clone(&self.counts), off.clone());
        self.readers
            .run(self.input.place(), Arc::clone(&off), move || {
                count_on(&input, &seen, &counts, of, &stop);
                let _ = tell.send(());
            });
        self.counting = Some((of, Asking { off, answer }));
    }

    /// Whether somebody is still counting lines.
    pub fn counts(&self) -> bool {
        let counting = self.counting.as_ref().filter(|_| self.total().is_none());
        counting.is_some_and(|(_, c)| matches!(c.answer.try_recv(), Err(TryRecvError::Empty)))
    }

    /// How many lines the file has, once that's known.
    pub fn total(&self) -> Option<u64> {
        lock(&self.counts).lines.total()
    }

    /// Whether a look at this place would give its lines numbers by now.
    pub fn knows_line_at(&self, at: u64) -> bool {
        let mark = lock(&self.counts).lines.mark(at);
        mark.is_some_and(|m| at - m.at <= COUNTED_AT_ONCE)
    }

    /// Where a line that somebody wants to go to begins, or a place shortly before it and how many lines are between. Counts from 0.
    pub fn mark_of_line(&self, line: u64) -> Option<Mark> {
        lock(&self.counts).lines.mark_of_line(line)
    }

    /// Ask for the colours of the rows in this part of the window. `name`: the file's, which says what language it is. Whoever asks again
    /// before they're here calls the first ones off.
    pub fn paint(&mut self, name: &str, window: &Window, range: (u64, u64), dark: bool) {
        let of = (window.edition, window.encoding);
        let painter = match std::mem::take(&mut self.painter) {
            Painting::Never => return self.painter = Painting::Never,
            Painting::Here(painter, was) => (was == of).then_some(painter),
            Painting::NotYet => None,
            // It has to come back first, with all it knows.
            Painting::Away(was, was_dark, asking) => {
                asking.off.store(true, Ordering::Relaxed);
                return self.painter = Painting::Away(was, was_dark, asking);
            }
        };
        let (tell, answer) = mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        let (input, seen, stop) = (self.input.clone(), self.seen.clone(), off.clone());
        let (name, text) = (name.to_string(), (window.encoding, window.first));
        self.readers
            .run(self.input.place(), Arc::clone(&self.gone), move || {
                let got = painted(
                    &input,
                    seen.as_deref(),
                    painter,
                    &name,
                    text,
                    range,
                    dark,
                    &stop,
                );
                let _ = tell.send(match got {
                    Ok((painter, painted)) => Ok((painter, painted)),
                    Err(e) => Err(e.kind()),
                });
            });
        self.painter = Painting::Away(of, dark, Asking { off, answer });
    }

    /// The colours that have come, or `None` if nothing has.
    pub fn poll_paint(&mut self, window: Option<&Window>, dark: bool) -> Option<Vec<Painted>> {
        let Painting::Away(of, was_dark, asking) = &self.painter else {
            return None;
        };
        let got = match asking.answer.try_recv() {
            Err(TryRecvError::Empty) => return None,
            got => got.unwrap_or(Err(io::ErrorKind::Interrupted)),
        };
        let (of, dark_as_now) = (*of, *was_dark == dark);
        let painted = match got {
            Ok((painter, painted)) => {
                self.painter = match painted {
                    Some(_) => Painting::Here(painter, of),
                    None => Painting::Never,
                };
                painted
            }
            Err(io::ErrorKind::Unsupported) => {
                self.painter = Painting::Never;
                None
            }
            // The file has changed, or its drive is slow.
            Err(why) => {
                self.painter = Painting::NotYet;
                self.paints_later = true;
                self.changed = why == io::ErrorKind::UnexpectedEof;
                None
            }
        };
        // Colours of the text as it was in another encoding would be in the middle of letters.
        let here = window.map(|w| (w.edition, w.encoding));
        painted.filter(|_| here == Some(of) && dark_as_now)
    }

    /// Whether the file has to be read anew, as it's another one by now. Says so once.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Whether asking for colours now would bring some.
    pub fn can_paint(&self) -> bool {
        !self.paints_later && matches!(self.painter, Painting::NotYet | Painting::Here(..))
    }

    /// Look for this text in the whole file, beginning at `at`. What's found is there at once, while the search goes on. `None`: the file's
    /// encoding doesn't even have its letters. Looking for something else ends the search before.
    pub fn find(&mut self, what: &str, how: How, window: &Window, at: u64) -> Option<Finding> {
        self.finding = None;
        let needle = Needle::new(what, window.encoding, how)?;
        let found = Finding::default();
        let (tell, answer) = mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        let (input, seen, stop) = (self.input.clone(), self.seen.clone(), off.clone());
        let (first, all) = (window.first, Arc::clone(&found));
        self.readers
            .run(self.input.place(), Arc::clone(&off), move || {
                let _ = tell.send(search(
                    &input,
                    seen.as_deref(),
                    first,
                    at,
                    &needle,
                    &all,
                    &stop,
                ));
            });
        self.finding = Some((Arc::clone(&found), Asking { off, answer }));
        Some(found)
    }

    /// Whether the search still goes on, or what has ended it.
    pub fn searches(&mut self) -> Result<bool, Trouble> {
        let Some((_, asking)) = &self.finding else {
            return Ok(false);
        };
        let said = match asking.answer.try_recv() {
            Err(TryRecvError::Empty) => return Ok(true),
            said => said.unwrap_or(Ok(())),
        };
        self.finding = None;
        said.map(|()| false)
    }

    /// Nobody looks for anything any more.
    pub fn stop_finding(&mut self) {
        self.finding = None;
    }

    /// Ask for the text from `from` to `to`, to copy it. It has to be the file that was on the screen: if it's another by now, that's
    /// [`Trouble::Changing`]. Whoever copies again only gets the newer one.
    pub fn copy(&mut self, from: u64, to: u64, encoding: Encoding, window: Option<&Window>) {
        let (tell, answer) = mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        let (input, seen, stop) = (self.input.clone(), self.seen.clone(), off.clone());
        let shown = window.map(Window::shown).unwrap_or_default();
        self.readers
            .run(self.input.place(), Arc::clone(&off), move || {
                let seen = seen.as_deref();
                let _ = tell.send(copied(&input, seen, (from, to), encoding, &shown, &stop));
            });
        self.copying = Some(Asking { off, answer });
    }

    /// Make something from the whole text, on a worker. Whoever asks has looked at how large the file is.
    pub fn make<T: Send + 'static>(
        &self,
        window: &Window,
        make: impl FnOnce(Result<String, Trouble>) -> T + Send + 'static,
    ) -> Asking<T> {
        self.make_from(window, window.len, make)
    }

    /// The text of its first bytes, if there are so many. And whether it goes on after them.
    pub fn beginning(&self, window: &Window, most: u64) -> (Asking<Option<String>>, bool) {
        let to = (window.first + most).min(window.len);
        let text = |text: Result<String, Trouble>| text.ok();
        (self.make_from(window, to, text), to < window.len)
    }

    fn make_from<T: Send + 'static>(
        &self,
        window: &Window,
        to: u64,
        make: impl FnOnce(Result<String, Trouble>) -> T + Send + 'static,
    ) -> Asking<T> {
        let (tell, answer) = mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        let (input, seen, stop) = (self.input.clone(), self.seen.clone(), off.clone());
        let (from, encoding) = (window.first, window.encoding);
        let shown = window.shown();
        self.readers
            .run(self.input.place(), Arc::clone(&off), move || {
                let seen = seen.as_deref();
                let text = copied(&input, seen, (from, to), encoding, &shown, &stop);
                let _ = tell.send(make(text));
            });
        Asking { off, answer }
    }

    /// The rows that are known aren't the file's any more, although it looked as if it had only grown. The next look begins anew.
    pub fn forget_all(&mut self) {
        self.begins_anew = true;
    }

    /// Somebody has copied something else meanwhile.
    pub fn forget_copy(&mut self) {
        self.copying = None;
    }

    pub fn poll_copy(&mut self) -> Option<Result<String, Trouble>> {
        let got = match self.copying.as_ref()?.answer.try_recv() {
            Err(TryRecvError::Empty) => return None,
            got => got.unwrap_or(Err(Trouble::Failed)),
        };
        self.copying = None;
        Some(got)
    }
}

/// Look through the file, on a worker.
fn search(
    input: &Input,
    seen: Option<&Seen>,
    first: u64,
    at: u64,
    needle: &Needle,
    found: &Finding,
    off: &AtomicBool,
) -> Result<(), Trouble> {
    // As long as it takes. Whoever closes the file or the search ends it.
    let budget = Budget {
        bytes: u64::MAX,
        seeks: u32::MAX,
        deadline: Duration::from_secs(24 * 3600),
    };
    let trouble = |e: io::Error| Trouble::of(&e);
    let mut file = input.open(budget, off).map_err(trouble)?;
    if let (Open::File(_, now), Some(seen)) = (&file, seen) {
        let now = *now;
        if seen.still(&mut file, &now).map_err(trouble)? == Still::Another {
            return Err(Trouble::Changing);
        }
    }
    find::find(&mut file, first, at, needle, found, off).map_err(trouble)
}

/// The colours of these rows, on a worker.
#[allow(clippy::too_many_arguments)] // it's the job's own list
fn painted(
    input: &Input,
    seen: Option<&Seen>,
    painter: Option<Painter>,
    name: &str,
    window: (Encoding, u64),
    range: (u64, u64),
    dark: bool,
    off: &AtomicBool,
) -> io::Result<(Painter, Option<Vec<Painted>>)> {
    let budget = Budget {
        bytes: 2 * paint::MOST,
        seeks: 64,
        deadline: Duration::from_secs(20),
    };
    let nothing = || io::Error::from(io::ErrorKind::Unsupported);
    let (encoding, first) = window;
    let mut file = input.open(budget, off)?;
    // A large one only has colours if its lines don't need each other, and most languages are known by the name already.
    let by_line = || grammar::of(name, "").is_none_or(paint::goes_by_line);
    if file.len() > paint::MOST && !by_line() {
        return Err(nothing());
    }
    if let (Open::File(_, now), Some(seen)) = (&file, seen) {
        let now = *now;
        if seen.still(&mut file, &now)? == Still::Another {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    }
    let mut blocks = Blocks::default();
    let rows = Rows::new(file, &mut blocks, encoding.unit(), first);
    let mut rows = rows.ok_or_else(nothing)?;
    let mut painter = match painter {
        Some(painter) => painter,
        None => {
            let top = match rows.row_at(first)? {
                Some(row) => encoding.decode(&rows.text(row)?),
                None => String::new(),
            };
            Painter::new(grammar::of(name, &top).ok_or_else(nothing)?, first)
        }
    };
    match painter.paint(&mut rows, encoding, range, dark, off) {
        // Somebody has gone on, and what was found out is good for the next time.
        Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok((painter, Some(Vec::new()))),
        painted => painted.map(|p| (painter, p)),
    }
}

fn copied(
    input: &Input,
    seen: Option<&Seen>,
    (from, to): (u64, u64),
    encoding: Encoding,
    shown: &[(u64, Vec<u8>)],
    off: &AtomicBool,
) -> Result<String, Trouble> {
    if to - from > MOST_COPIED {
        return Err(Trouble::TooLarge);
    }
    let budget = Budget {
        bytes: 2 * MOST_COPIED,
        seeks: 64,
        deadline: Duration::from_secs(60),
    };
    let trouble = |e: io::Error| Trouble::of(&e);
    let mut file = input.open(budget, off).map_err(trouble)?;
    if let (Open::File(_, now), Some(seen)) = (&file, seen) {
        let now = *now;
        if seen.still(&mut file, &now).map_err(trouble)? == Still::Another {
            return Err(Trouble::Changing);
        }
    }
    let bytes = read(&mut file, from, to).map_err(trouble)?;
    // Somebody can have changed a word and added a line. That looks as if the file had only grown.
    let same = |(at, row): &(u64, Vec<u8>)| {
        let (a, b) = ((*at).max(from), (at + row.len() as u64).min(to));
        a >= b
            || bytes[(a - from) as usize..(b - from) as usize]
                == row[(a - at) as usize..(b - at) as usize]
    };
    if !shown.iter().all(same) {
        return Err(Trouble::Changing);
    }
    // Somebody can have written to it while it was read.
    if let (Input::File(path) | Input::Passing(path, _), Some(seen)) = (input, seen) {
        let now = Revision::at(path).map_err(trouble)?;
        if seen.still(&mut file, &now).map_err(trouble)? == Still::Another {
            return Err(Trouble::Changing);
        }
    }
    Ok(plain(encoding, &bytes))
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
