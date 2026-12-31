//! **The words of a karaoke song as text** (task #425, JD's idea). On the disc they're only pictures. [`blaze_cdg`] finds each finished screen of words and knows when every column of it changes
//! colour, which is when it's sung. A text reader says what's written there, and here the two come together: lines with a time for every word.
//!
//! On the Mac the text reader is Apple's, which takes any lettering and about two seconds for a song. Elsewhere it's the crate's own, which knows the letters of karaoke discs by their
//! shapes and takes a tenth of a second. It says how much it could read, and too little isn't shown.
//!
//! It runs on a worker, one screen after the other, so the first lines are there long before the last. Nothing is kept on a disk.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use blaze_cdg::{Alpha, Page, Song, HEIGHT, RGBA_LEN, WIDTH};

/// A word, and when to start singing it.
#[derive(Clone, Debug, PartialEq)]
pub struct SungWord {
    pub at: Duration,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SungLine {
    /// Never empty.
    pub words: Vec<SungWord>,
    pub end: Duration,
    /// The screen it's on, counted from the beginning.
    pub screen: usize,
}

impl SungLine {
    pub fn start(&self) -> Duration {
        self.words[0].at
    }
}

/// A line of text that a reader found, and where: its left and top end, width and height as parts of the picture.
#[derive(Clone, Debug)]
pub struct Found {
    pub text: String,
    pub place: [f32; 4],
}

/// How much larger a screen is for the reader. With this Apple's got every word of the demo song, and at its own size it reads next to nothing.
const BIGGER: usize = 3;

/// How much of a song the crate's reader has to have read. Below that its words are too often wrong: of 154 songs it gets 144 this well, and with most of the others something is amiss
/// (Rach, 2026-12-31).
const ENOUGH: f64 = 0.95;

/// Read the words with the crate's own reader, all at once. No lines when it knows too little of the lettering.
pub fn read_shapes(song: &Song) -> Lyrics {
    let screens: Vec<f64> = song.pages().iter().map(Page::seconds).collect();
    shapes(song.lyrics(), &screens)
}

fn shapes(read: blaze_cdg::Lyrics, screens: &[f64]) -> Lyrics {
    let time = |seconds: f64| Duration::from_secs_f64(seconds.max(0.0));
    let enough = read.share_read >= ENOUGH;
    let whole = |l: &&blaze_cdg::LyricLine| {
        // A gap is better than a word with a hole in it.
        enough && !l.words.is_empty() && l.words.iter().all(|w| w.is_whole())
    };
    let lines = read.lines.iter().filter(whole).map(|line| SungLine {
        words: (line.words.iter())
            .map(|w| SungWord {
                at: time(w.start),
                text: w.text.clone(),
            })
            .collect(),
        end: time(line.end()),
        // It's written a moment before it's sung.
        screen: screens.partition_point(|&s| s <= line.start()),
    });
    Lyrics {
        lines: lines.collect(),
        all: true,
        timed: read.is_timed,
    }
}

/// Read the words of a song with a text reader, screen by screen. `tell` gets what there is so far, in the order it's sung, and says whether to go on.
pub fn read(
    song: &Song,
    read: impl Fn(&[u8], u32, u32) -> Vec<Found>,
    mut tell: impl FnMut(Lyrics) -> bool,
) {
    let so_far = |lines: Vec<SungLine>, timed: bool| Lyrics {
        lines: lines.into(),
        all: false,
        timed,
    };
    let pages = song.pages();
    let (mut sung, mut unsung): (Vec<SungLine>, Vec<SungLine>) = Default::default();
    for (screen, page) in pages.iter().enumerate() {
        let (rgba, width, height) = picture(page);
        for found in read(&rgba, width, height) {
            match line(&found, screen, page) {
                Some((line, true)) => sung.push(line),
                Some((line, false)) => unsung.push(line),
                None => {}
            }
        }
        // Screens overlap: a disc may replace the lines at the top while those below are still sung.
        sung.sort_by_key(SungLine::start);
        if !tell(so_far(sung.clone(), true)) {
            return;
        }
    }
    // A song in which nothing changes colour has no titles to tell apart from words, and only the time of each screen.
    if sung.is_empty() && !unsung.is_empty() {
        tell(so_far(unsung, false));
    }
}

fn picture(page: &Page) -> (Vec<u8>, u32, u32) {
    let mut small = vec![0; RGBA_LEN];
    page.screen().render(&mut small, Alpha::Opaque);
    let big = enlarged(&small, WIDTH, HEIGHT, BIGGER);
    (big, (WIDTH * BIGGER) as u32, (HEIGHT * BIGGER) as u32)
}

/// A picture `by` times as large, with soft edges in place of the squares: each point is a mix of the four around it.
fn enlarged(small: &[u8], w: usize, h: usize, by: usize) -> Vec<u8> {
    // Where a point of the large picture lies between two of the small one, and how near it is to the second.
    let between = |to: usize, all: usize| {
        let at = ((to as f32 + 0.5) / by as f32 - 0.5).clamp(0.0, (all - 1) as f32);
        (at as usize, (at as usize + 1).min(all - 1), at.fract())
    };
    let columns: Vec<_> = (0..w * by).map(|x| between(x, w)).collect();
    let mut big = Vec::with_capacity(small.len() * by * by);
    for y in 0..h * by {
        let (above, below, down) = between(y, h);
        for &(left, right, across) in &columns {
            for colour in 0..4 {
                let point = |x: usize, y: usize| f32::from(small[(y * w + x) * 4 + colour]);
                let mix = |a: f32, b: f32, part: f32| a + (b - a) * part;
                let top = mix(point(left, above), point(right, above), across);
                let bottom = mix(point(left, below), point(right, below), across);
                big.push(mix(top, bottom, down).round() as u8);
            }
        }
    }
    big
}

/// What the reader found, with its times. `None` for what an earlier screen had already, and for an empty line. `false`: nobody sings it, so it's a title, a credit or a break.
fn line(found: &Found, screen: usize, page: &Page) -> Option<(SungLine, bool)> {
    let part = |from: f32, long: f32, all: usize| {
        let at = |part: f32| (part.clamp(0.0, 1.0) * all as f32).round() as usize;
        at(from)..at(from + long).max(at(from) + 1)
    };
    let [x, y, wide, high] = found.place;
    let (across, down) = (part(x, wide, WIDTH), part(y, high, HEIGHT));
    if found.text.trim().is_empty() || !page.is_new(across.clone(), down.clone()) {
        return None;
    }
    let sung = |across: Range<usize>| page.sung_seconds(across, down.clone());
    let begins = sung(across.clone());
    let first = begins.unwrap_or_else(|| page.seconds());
    // The reader only says where the line is. The letters of a line are about as wide as each other, so that says where each word is, too.
    let letters = found.text.chars().count().max(1);
    let mut last = first;
    let mut words = Vec::new();
    let mut letter = 0;
    for piece in found.text.split(' ') {
        let long = piece.chars().count();
        let column = |n: usize| across.start + across.len() * n / letters;
        if long > 0 {
            let at = begins.and_then(|_| sung(column(letter)..column(letter + long)));
            // No word comes before the one in front of it.
            last = at.unwrap_or(last).max(last);
            words.push(SungWord {
                at: Duration::from_secs_f64(last),
                text: piece.into(),
            });
        }
        letter += long + 1;
    }
    let end = sung(across.end.saturating_sub(2)..across.end).unwrap_or(last);
    let end = Duration::from_secs_f64(end.max(last)) + Duration::from_millis(100);
    let line = SungLine { words, end, screen };
    Some((line, begins.is_some()))
}

/// What there is to read of a song.
#[derive(Clone, Default)]
pub struct Lyrics {
    pub lines: Arc<[SungLine]>,
    /// All of it has been read. With no lines, there are no words or they can't be read.
    pub all: bool,
    /// The times are when each word is sung. Otherwise nothing on this disc changes colour, and they're only when each screen was up.
    pub timed: bool,
}

struct Reading {
    of: (u64, usize),
    lines: Receiver<Lyrics>,
    left: Arc<AtomicBool>,
}

/// The words of the songs of this folder, for as long as it's open. They're a few KB each, and a song that somebody comes back to has them at once.
#[derive(Default)]
pub struct LyricsDesk {
    known: HashMap<(u64, usize), Lyrics>,
    reading: Option<Reading>,
}

impl LyricsDesk {
    pub fn of(&self, song: (u64, usize)) -> Option<&Lyrics> {
        self.known.get(&song)
    }

    /// Have them read, unless they have been or are being. `song` reads the file, on the worker.
    pub fn want(
        &mut self,
        which: (u64, usize),
        song: impl FnOnce() -> Option<Song> + Send + 'static,
    ) {
        if self.reading.as_ref().is_some_and(|r| r.of == which)
            || self.of(which).is_some_and(|l| l.all)
        {
            return;
        }
        self.leave();
        self.known.retain(|of, _| of.0 == which.0);
        let (tell, lines) = std::sync::mpsc::channel();
        let left = Arc::<AtomicBool>::default();
        let gone = left.clone();
        std::thread::spawn(move || {
            if let Some(song) = song() {
                let mut tell = |lyrics| !gone.load(Ordering::Relaxed) && tell.send(lyrics).is_ok();
                match cfg!(target_os = "macos") {
                    true => read(&song, crate::image_text::lines_in, tell),
                    false => _ = tell(read_shapes(&song)),
                }
            }
        });
        self.known.insert(which, Lyrics::default());
        self.reading = Some(Reading {
            of: which,
            lines,
            left,
        });
    }

    /// Nobody is looking any more. What has been read of a song so far isn't all of it, so it's read again the next time.
    pub fn leave(&mut self) {
        if let Some(r) = self.reading.take() {
            r.left.store(true, Ordering::Relaxed);
            self.known.remove(&r.of);
        }
    }

    #[cfg(test)]
    pub fn learn(&mut self, song: (u64, usize), lyrics: Lyrics) {
        self.known.insert(song, lyrics);
    }

    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    /// Take in what has come.
    pub fn poll(&mut self) {
        let Some(r) = &self.reading else {
            return;
        };
        let (mut new, mut all) = (None, false);
        loop {
            match r.lines.try_recv() {
                Ok(lyrics) => new = Some(lyrics),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    all = true;
                    break;
                }
            }
        }
        let known = self.known.entry(r.of).or_default();
        if let Some(lyrics) = new {
            *known = Lyrics {
                all: false,
                ..lyrics
            };
        }
        if all {
            known.all = true;
            self.reading = None;
        }
    }
}

impl Drop for LyricsDesk {
    fn drop(&mut self) {
        self.leave();
    }
}

#[cfg(test)]
#[path = "karaoke_lyrics_tests.rs"]
mod tests;
