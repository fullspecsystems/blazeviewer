//! The notes of a tracker module while it plays (task #294): which rows of which pattern, how loud each
//! channel is, and how all of it fits between a small card and the waveform.
//!
//! The song that's heard is decoded ahead and somewhere else. So this has a player of its own, which
//! comes along silently to wherever the song is. That takes a fraction of a millisecond each time.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use blaze_modules::Opening;

/// In points, as in the approved mockup. The shells draw to these.
pub const ROW: f32 = 21.0;
/// The channels' numbers and how loud they are, above the rows.
pub const HEAD: f32 = 28.0;
pub const CARD: f32 = 80.0;
/// Between the card and the notes.
pub const GAP: f32 = 14.0;
/// The size of the letters, all equally wide.
pub const TEXT: f32 = 13.0;
/// How wide one of them is at most, in the fonts the shells use.
const LETTER: f32 = 8.0;
/// The row's number and the space after it, in letters.
pub const NUMBER: usize = 4;
/// Fewer rows than this don't show what's coming.
const FEWEST: usize = 5;
const MOST: usize = 41;

/// How it fits into a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// An odd number: the one that's heard is in the middle.
    pub rows: usize,
    /// How many channels there's room for.
    pub channels: usize,
    /// Letters for each channel: 13 for all of it, 6 for note and instrument, 3 for the note.
    pub cell: usize,
    /// Letters between two channels.
    pub gap: usize,
    /// Whether the card fits, too.
    pub card: bool,
}

impl Layout {
    /// For a song with `channels`, in `width` points and `height` above the waveform. `None` when
    /// there's no room.
    pub fn new(width: f32, height: f32, channels: usize) -> Option<Layout> {
        let rows = |height: f32| {
            let n = (((height - HEAD) / ROW).max(0.0) as usize).min(MOST);
            // The middle one needs as many on both sides.
            n.saturating_sub(1 - n % 2)
        };
        let with_card = rows(height - CARD - GAP);
        let card = with_card >= FEWEST;
        let rows = if card { with_card } else { rows(height) };
        let letters = ((width - 48.0) / LETTER).max(0.0) as usize;
        let room = letters.saturating_sub(NUMBER);
        let fits = |&(cell, gap): &(usize, usize)| channels * (cell + gap) <= room + gap;
        let (cell, gap) = [(13, 3), (6, 2), (3, 1)]
            .into_iter()
            .find(fits)
            .unwrap_or((3, 1));
        let channels = channels.min((room + gap) / (cell + gap));
        (rows >= FEWEST && channels > 0).then_some(Layout {
            rows,
            channels,
            cell,
            gap,
            card,
        })
    }

    /// How high all of it is, in points.
    pub fn height(&self) -> f32 {
        let card = if self.card { CARD + GAP } else { 0.0 };
        card + HEAD + self.rows as f32 * ROW
    }
}

/// What a shell draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub layout: Layout,
    /// The channels' numbers, from 1.
    pub channels: Vec<usize>,
    /// The middle one is being heard.
    pub rows: Vec<Row>,
    /// Another number whenever the rows are others.
    pub key: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// `None` before the pattern's beginning and after its end.
    pub number: Option<usize>,
    /// All its channels with the gaps between them, so a letter's place says what it is. Dots stand
    /// for what's empty: "C-5 01v64 A04   ... .. .. ...".
    pub text: String,
}

fn next_key() -> u64 {
    static KEY: AtomicU64 = AtomicU64::new(1);
    KEY.fetch_add(1, Ordering::Relaxed)
}

/// Those around `middle`. The first of `lines` is number `first`.
fn rows(lines: &[Vec<String>], first: usize, middle: usize, layout: Layout) -> Vec<Row> {
    let above = layout.rows / 2;
    let row = |i: usize| {
        let number = (middle + i).checked_sub(above)?;
        let cells = lines.get(number.checked_sub(first)?)?;
        Some(Row {
            number: Some(number),
            text: line(&cells[..layout.channels], layout),
        })
    };
    (0..layout.rows)
        .map(|i| row(i).unwrap_or_default())
        .collect()
}

fn line(cells: &[String], layout: Layout) -> String {
    let mut text = String::new();
    for (i, cell) in cells.iter().enumerate() {
        if i > 0 {
            text.extend(std::iter::repeat_n(' ', layout.gap));
        }
        let full = if cell.is_empty() {
            "... .. .. ..."
        } else {
            cell
        };
        let letters = full.chars().chain(std::iter::repeat(' '));
        text.extend(letters.take(layout.cell));
    }
    text
}

/// The first rows of the module on screen, which came with its card. They're there until its notes have
/// been read, in the same place, so nothing moves. While modules are going by, they're all there is.
#[derive(Debug, Default)]
pub struct Beginning {
    of: Option<(Arc<Opening>, Layout, bool)>,
    shown: Option<Shown>,
}

impl Beginning {
    /// `room` is the width and the height above the waveform. A song that was left partway has other rows
    /// than its first ones, so they're `blank` until they're known.
    pub fn show(&mut self, of: Option<(Arc<Opening>, (f32, f32))>, blank: bool) {
        let of = of.and_then(|(opening, (width, height))| {
            let layout = Layout::new(width, height, opening.used.len())?;
            Some((opening, layout, blank))
        });
        if of == self.of {
            return;
        }
        self.shown = of.as_ref().map(|(opening, layout, blank)| {
            let lines = if *blank { &[][..] } else { &opening.rows };
            Shown {
                layout: *layout,
                channels: names(&opening.used[..layout.channels]),
                rows: rows(lines, opening.first, opening.first, *layout),
                key: next_key(),
            }
        });
        self.of = of;
    }

    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }
}

/// Musicians count from 1.
fn names(used: &[usize]) -> Vec<usize> {
    used.iter().map(|c| c + 1).collect()
}

/// Where a shell draws them, in the middle, in points above the window's bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotesFrame {
    pub bottom: f32,
    /// The small card's, as wide as the waveform. `None` if there's no room for it.
    pub card_bottom: Option<f32>,
    pub card_width: f32,
}

#[cfg(feature = "ffprobe")]
pub use player::Notes;

#[cfg(feature = "ffprobe")]
mod player {
    use super::*;
    use blaze_modules::{Module, Place};
    use std::sync::mpsc::{Receiver, TryRecvError};

    /// One song's notes. Dropping it ends all of it.
    #[derive(Default)]
    pub struct Notes {
        opening: Option<Receiver<Score>>,
        score: Option<Score>,
        shown: Option<Shown>,
        levels: Vec<f32>,
    }

    struct Score {
        module: Module,
        /// The channels that aren't empty all the way.
        used: Vec<usize>,
        /// The pattern that was looked at last: every used channel of every row.
        pattern: Option<(usize, Vec<Vec<String>>)>,
        place: Option<(Place, Layout)>,
    }

    impl std::fmt::Debug for Notes {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Notes").field("shown", &self.shown).finish()
        }
    }

    impl Notes {
        /// For a song that isn't a module.
        pub fn none() -> Self {
            Self::default()
        }

        /// Read the song's notes on a thread. `bytes` gives the file.
        pub fn open(bytes: impl FnOnce() -> Option<Vec<u8>> + Send + 'static) -> Self {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let module = bytes().and_then(|b| Module::open(&b).ok());
                if let Some(module) = module {
                    let used = module.used_channels();
                    let _ = tx.send(Score {
                        module,
                        used,
                        pattern: None,
                        place: None,
                    });
                }
            });
            Notes {
                opening: Some(rx),
                ..Default::default()
            }
        }

        /// Come to where the song is. `width` and `height` are the room above the waveform. Whether
        /// there's something else to draw.
        pub fn follow(&mut self, at: Duration, width: f32, height: f32) -> bool {
            match self.opening.as_ref().map(Receiver::try_recv) {
                Some(Ok(score)) => (self.score, self.opening) = (Some(score), None),
                // It can't be read.
                Some(Err(TryRecvError::Disconnected)) => self.opening = None,
                Some(Err(TryRecvError::Empty)) | None => {}
            }
            let Some(score) = self.score.as_mut() else {
                return false;
            };
            score.module.follow(at);
            let Some(layout) = Layout::new(width, height, score.used.len()) else {
                return self.hide();
            };
            let levels = score.module.levels();
            let used = &score.used[..layout.channels];
            let levels: Vec<f32> = used.iter().map(|&c| levels[c]).collect();
            let moved = levels != self.levels;
            self.levels = levels;
            let place = score.module.place();
            if score.place != Some((place, layout)) || self.shown.is_none() {
                score.place = Some((place, layout));
                self.shown = Some(Shown {
                    layout,
                    channels: names(used),
                    rows: score.rows(place, layout),
                    key: next_key(),
                });
                return true;
            }
            moved
        }

        /// The song has ended, or it's a window without room. Whether that's news.
        pub fn hide(&mut self) -> bool {
            self.shown.take().is_some()
        }

        /// Whether they're still being read.
        pub fn is_opening(&self) -> bool {
            self.opening.is_some()
        }

        pub fn shown(&self) -> Option<&Shown> {
            self.shown.as_ref()
        }

        /// How loud each channel that's shown is, from 0 to 1.
        pub fn levels(&self) -> &[f32] {
            &self.levels
        }
    }

    impl Score {
        fn rows(&mut self, place: Place, layout: Layout) -> Vec<Row> {
            let Some((pattern, count)) = self.module.pattern(place.order) else {
                return vec![Row::default(); layout.rows];
            };
            if self.pattern.as_ref().is_none_or(|p| p.0 != pattern) {
                let row = |r| {
                    let mut all = self.module.row(pattern, r, 13);
                    let used = self.used.iter();
                    used.map(|&c| all.get_mut(c).map(std::mem::take).unwrap_or_default())
                        .collect()
                };
                self.pattern = Some((pattern, (0..count).map(row).collect()));
            }
            let lines = self.pattern.as_ref().map_or(&[][..], |p| &p.1[..]);
            rows(lines, 0, place.row, layout)
        }
    }
}

/// A build without FFmpeg has no songs.
#[cfg(not(feature = "ffprobe"))]
#[derive(Debug, Default)]
pub struct Notes;

#[cfg(not(feature = "ffprobe"))]
impl Notes {
    pub fn none() -> Self {
        Notes
    }

    pub fn open(_: impl FnOnce() -> Option<Vec<u8>> + Send + 'static) -> Self {
        Notes
    }

    pub fn follow(&mut self, _: Duration, _: f32, _: f32) -> bool {
        false
    }

    pub fn hide(&mut self) -> bool {
        false
    }

    pub fn is_opening(&self) -> bool {
        false
    }

    pub fn shown(&self) -> Option<&Shown> {
        None
    }

    pub fn levels(&self) -> &[f32] {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_fits() {
        let new = |w, h, c| Layout::new(w, h, c);
        // The window of the mockup, with 4, 16 and 32 channels.
        let four = new(1280.0, 470.0, 4).unwrap();
        assert_eq!(
            (four.rows, four.cell, four.channels, four.card),
            (15, 13, 4, true)
        );
        assert!(four.height() <= 470.0);
        assert_eq!(new(1280.0, 470.0, 16).unwrap().cell, 6);
        let many = new(1280.0, 470.0, 32).unwrap();
        assert_eq!((many.cell, many.channels), (3, 32));
        // As many as there's room for.
        let most = new(800.0, 470.0, 64).unwrap();
        assert_eq!((most.cell, most.channels), (3, 22));
        // In a low window the card goes first, and then the notes.
        let low = new(1280.0, 200.0, 4).unwrap();
        assert_eq!((low.rows, low.card), (7, false));
        assert_eq!(new(1280.0, 120.0, 4), None);
        assert_eq!(new(60.0, 470.0, 4), None);
        for h in 0..900 {
            if let Some(l) = new(1000.0, h as f32, 8) {
                assert!(l.rows % 2 == 1 && l.height() <= h as f32, "{h}: {l:?}");
            }
        }
    }

    #[cfg(feature = "ffprobe")]
    #[test]
    fn the_rows_around_the_one_thats_heard() {
        let mut notes = Notes::open(|| Some(blaze_modules::greetings()));
        let ms = Duration::from_millis;
        for _ in 0..500 {
            if notes.follow(ms(1930), 1280.0, 470.0) {
                break;
            }
            std::thread::sleep(ms(2));
        }
        // Only the first channel has anything in it, and row 16 is the second note.
        let shown = notes.shown().unwrap().clone();
        assert_eq!((shown.channels.clone(), shown.rows.len()), (vec![1], 15));
        let middle = &shown.rows[7];
        assert_eq!(middle.number, Some(16));
        assert!(
            middle.text.contains(" 01") && middle.text.len() == 13,
            "{middle:?}"
        );
        assert_eq!(shown.rows[8].text, "... .. .. ...");
        // Nothing changes within a row but how loud it is.
        notes.follow(ms(1990), 1280.0, 470.0);
        assert_eq!(notes.shown().unwrap(), &shown);
        assert!(notes.levels()[0] > 0.05);
        // The beginning has nothing above it.
        assert!(notes.follow(ms(10), 1280.0, 470.0));
        let start = notes.shown().unwrap();
        assert!(start.key > shown.key);
        assert_eq!(start.rows[6], Row::default());
        assert_eq!(start.rows[7].number, Some(0));
        assert!(notes.hide() && notes.shown().is_none() && !notes.hide());
        assert!(notes.follow(ms(10), 1280.0, 470.0), "and it can come back");
        assert!(notes.follow(ms(10), 1280.0, 100.0) && notes.shown().is_none());
    }
}
