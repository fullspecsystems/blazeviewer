//! **Scene art at a modem's speed** (task #173, phase 7): an ANSI file played as it arrived
//! over the telephone, a few hundred bytes a second, on a screen that scrolls like a
//! terminal's. The `AppCore` half is `app_core_impl/scene_play.rs` (two-halves rule).
//!
//! [`Screening`] has no clock and no thread: it's told the time, plays the bytes that have
//! arrived by then and draws the screen. [`Modem`] runs one on a worker, which reads the file
//! and draws, and keeps the newest picture for whoever shows it. Nothing is written anywhere.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use blaze_decode::blaze_ansi::{Look, Playback};
use blaze_source::ItemSource;

use crate::readers::{Place, Readers};

/// The speeds, in bits a second, slowest first: the modems of 1987, 1991, 1994 and 1998. The last one never reached its number on a
/// telephone line, but it's the one people remember (the owner, 2027-01-01).
pub const BAUDS: [u32; 4] = [2_400, 14_400, 28_800, 56_000];

/// Which of [`BAUDS`] it starts with: 14,400, at which a screen takes about three seconds.
pub const USUAL: usize = 1;

/// How many bytes a modem delivers in `time`. Ten bits make a byte on the line: one to start
/// it, its eight, and one to stop.
pub fn bytes_in(time: Duration, baud: u32) -> f64 {
    time.as_secs_f64() * baud as f64 / 10.0
}

/// Whether blinking text is gone at `now`, on a screen whose blinking began at `since`: there for one
/// [`BLINK_HALF`](blaze_decode::blaze_ansi::BLINK_HALF), gone for the next. The worker that draws and the core that shows go by the same two.
pub fn dark_at(since: Instant, now: Instant) -> bool {
    let half = blaze_decode::blaze_ansi::BLINK_HALF.as_micros().max(1);
    (now.saturating_duration_since(since).as_micros() / half) % 2 == 1
}

/// When it changes next after `now`.
pub fn next_change(since: Instant, now: Instant) -> Instant {
    let half = blaze_decode::blaze_ansi::BLINK_HALF;
    let done = now.saturating_duration_since(since).as_micros() / half.as_micros().max(1);
    since + half * (done as u32 + 1)
}

/// When somebody who shows the screen looks for its next picture. The worker draws one right after each change, and a large one takes it a
/// few frames: so a moment after the change, and then with every `frame` until it's there. `came`: when the last picture came.
pub fn looks_again(since: Instant, came: Instant, now: Instant, frame: Duration) -> Instant {
    let next = next_change(since, now);
    let changed = next - blaze_decode::blaze_ansi::BLINK_HALF;
    match changed > since && came < changed {
        true => now + frame,
        false => next + Duration::from_millis(4),
    }
}

/// What a speed is called, as in "14,400 baud".
pub fn name(baud: u32) -> String {
    format!("{} baud", blaze_hud::hud::format_thousands(baud as u64))
}

/// The screen a piece is played on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Screen {
    /// How many of the piece's rows it shows at a time.
    pub rows: u32,
    /// The size of its picture in pixels.
    pub size: (u32, u32),
}

/// The screen for a piece that's `size` pixels to look at and `columns` by `rows` characters,
/// in a window of `window` pixels.
///
/// A piece that's shown whole is played whole, at the size its still picture has. A long one
/// ([`crate::scene_art::long_room`]) is played as wide as its still picture is, on as many
/// rows as the window holds, and the screen scrolls as a terminal's did.
pub fn screen(size: (u32, u32), columns: u32, rows: u32, window: (u32, u32)) -> Option<Screen> {
    screen_at(size, columns, rows, window, false)
}

/// [`screen`], or with `own_size` the screen for a piece that's shown at its own size
/// (Original): as wide as the piece is, and as many of its rows as the window holds.
pub fn screen_at(
    size: (u32, u32),
    columns: u32,
    rows: u32,
    window: (u32, u32),
    own_size: bool,
) -> Option<Screen> {
    let (width, height) = (size.0 as f64, size.1 as f64);
    let (window_width, window_height) = (window.0 as f64, window.1 as f64);
    if size.0 == 0 || size.1 == 0 || window.0 == 0 || window.1 == 0 || rows == 0 {
        return None;
    }
    let pixels = |side: f64, most: u32| (side.round() as u32).clamp(1, most);
    if own_size {
        let row = height / rows as f64;
        let shown = ((window_height / row).floor() as u32).clamp(1, rows);
        let size = (size.0, pixels(shown as f64 * row, size.1));
        return Some(Screen { rows: shown, size });
    }
    let Some(room) = crate::scene_art::long_room(size, columns, window) else {
        let scale = (window_width / width).min(window_height / height);
        let size = (
            pixels(width * scale, window.0),
            pixels(height * scale, window.1),
        );
        return Some(Screen { rows, size });
    };
    let wide = window_width * room.width as f64;
    // A row's height at that width.
    let row = height / rows as f64 * (wide / width);
    let shown = ((window_height / row).floor() as u32).clamp(1, rows);
    Some(Screen {
        rows: shown,
        size: (pixels(wide, window.0), pixels(shown as f64 * row, window.1)),
    })
}

/// Where a piece is played: the window's room for pictures, in pixels, and whether pictures
/// are shown at their own size there (Original) and not fitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stage {
    pub window: (u32, u32),
    pub own_size: bool,
    /// The piece is shown whole, though it's long: somebody asked for the fit. Then it's played whole as well.
    pub whole: bool,
}

/// The screen for a piece on a stage ([`screen_at`], and whole if that's how it's shown).
pub fn screen_on(size: (u32, u32), columns: u32, rows: u32, stage: Stage) -> Option<Screen> {
    if stage.whole && !stage.own_size {
        // Without columns nothing is long ([`crate::scene_art::long_room`]): it's fitted into the window like any picture.
        return screen_at(size, 0, rows, stage.window, false);
    }
    screen_at(size, columns, rows, stage.window, stage.own_size)
}

/// One picture of the screen: RGBA, opaque.
pub struct Frame {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Everything has arrived: this is the last picture until it's played again.
    pub done: bool,
    /// The piece has blinking text: another picture follows when that goes or comes, also with nothing arriving.
    pub blinks: bool,
}

/// A piece on its screen, by the time it's told.
pub struct Screening {
    playback: Playback,
    look: Look,
    screen: Screen,
    /// The first of the piece's rows on the screen.
    top: u32,
    /// The bytes that have arrived, with the part of one that's on its way.
    arrived: f64,
    /// Up to when they're counted.
    at: Duration,
    baud: u32,
    paused: bool,
    /// Nothing is left to play.
    ended: bool,
    /// The screen hasn't changed since its last picture.
    drawn: bool,
    /// Blinking text is gone right now ([`Screening::set_dark`]).
    dark: bool,
}

impl Screening {
    /// `None` when the window has no room at all.
    pub fn new(playback: Playback, look: Look, window: (u32, u32), baud: u32) -> Option<Self> {
        Self::on(
            playback,
            look,
            Stage {
                window,
                own_size: false,
                whole: false,
            },
            baud,
        )
    }

    /// The same, on a stage that may ask for the piece's own size.
    pub fn on(playback: Playback, look: Look, stage: Stage, baud: u32) -> Option<Self> {
        let whole = playback.whole();
        let grid = &whole.grid;
        let size = whole.size(look);
        let screen = screen_on(size, grid.width(), grid.height(), stage)?;
        Some(Screening {
            playback,
            look,
            screen,
            top: 0,
            arrived: 0.0,
            at: Duration::ZERO,
            baud,
            paused: false,
            ended: false,
            drawn: false,
            dark: false,
        })
    }

    /// Whether the piece has text that blinks in the look it's drawn in. With iCE colours nothing does.
    pub fn blinks(&self) -> bool {
        self.playback.whole().has_blink && !self.look.ice
    }

    /// Blinking text goes, or comes back. The screen is drawn again for it if the piece has any.
    pub fn set_dark(&mut self, dark: bool) {
        if self.dark != dark && self.blinks() {
            self.drawn = false;
        }
        self.dark = dark;
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    /// Whether time passes for it: not while it's paused or at its end.
    pub fn runs(&self) -> bool {
        !self.paused && !self.ended
    }

    /// Counts what has arrived up to `now`, at the speed that held until now.
    fn settle(&mut self, now: Duration) {
        if self.runs() {
            self.arrived += bytes_in(now.saturating_sub(self.at), self.baud);
        }
        self.at = self.at.max(now);
    }

    /// Another speed from `now` on. What arrived before came at the old one.
    pub fn set_baud(&mut self, now: Duration, baud: u32) {
        self.settle(now);
        self.baud = baud;
    }

    pub fn set_paused(&mut self, now: Duration, paused: bool) {
        self.settle(now);
        self.paused = paused;
    }

    /// Once more from an empty screen, starting at `now`.
    pub fn restart(&mut self, now: Duration) {
        self.playback.rewind();
        (self.arrived, self.top, self.at) = (0.0, 0, now);
        (self.paused, self.ended, self.drawn) = (false, false, false);
    }

    /// The screen has to be drawn again although nothing arrived: its picture was lost.
    pub fn again(&mut self) {
        self.drawn = false;
    }

    /// Plays what has arrived by `now` and draws the screen. `None` when it's the picture
    /// that was drawn last.
    pub fn frame(&mut self, now: Duration) -> Option<Frame> {
        self.settle(now);
        let due = self.arrived.min(self.playback.len() as f64) as usize;
        let more = due.saturating_sub(self.playback.position());
        if more > 0 && !self.ended {
            self.ended = !self.playback.advance(more);
            self.follow();
            self.drawn = false;
        }
        if self.drawn {
            return None;
        }
        self.drawn = true;
        let (width, height) = self.screen.size;
        let on_screen = self.playback.so_far().window(self.top, self.screen.rows);
        let look = Look {
            blink_off: self.dark,
            ..self.look
        };
        let rgba = on_screen
            .draw(look, [0.0, 0.0, 1.0, 1.0], (width, height))
            .ok()?;
        Some(Frame {
            rgba,
            width,
            height,
            done: self.ended,
            blinks: self.blinks(),
        })
    }

    /// Scrolls like a terminal: the row the cursor is in is on the screen. Past the piece's
    /// last row there's nothing to scroll to, so the end of a piece fills the screen.
    fn follow(&mut self) {
        let (_, row) = self.playback.cursor();
        let rows = self.screen.rows;
        if row >= self.top.saturating_add(rows) {
            self.top = row + 1 - rows;
        } else if row < self.top {
            self.top = row;
        }
        let last = self.playback.whole().grid.height().saturating_sub(rows);
        self.top = self.top.min(last);
    }

    #[cfg(test)]
    pub(crate) fn top(&self) -> u32 {
        self.top
    }
}

/// What a playing was started for: the folder's contents, the window's size, and the look
/// that's chosen for scene art.
pub type Key = (u64, u64, (blaze_decode::SceneLook, blaze_decode::SceneIce));

/// The piece that's being played, as the core keeps it.
pub struct Playing {
    pub item: usize,
    pub modem: Modem,
    pub paused: bool,
    /// Everything has arrived. P plays it once more.
    pub done: bool,
    /// A picture of its screen is up, in place of the still one.
    pub showing: bool,
    /// The view its screen is shown in, once it's up: the scale and the turn as they were
    /// chosen, with nothing zoomed or moved. Any other view ends the playing.
    pub view: blaze_render::ViewTransform,
    /// The view the still picture had, which comes back with it.
    pub before: blaze_render::ViewTransform,
    /// What it was started for: the folder's contents, the window's size and the look. When
    /// one of them changes, the playing ends.
    pub key: Key,
    /// The still picture it was put over. Another one ends it too.
    pub over: Option<Instant>,
    /// Since when blinking text blinks on its screen, if it does: the worker draws by this clock, and the core comes back by it.
    pub blinking: Option<Instant>,
    /// The last picture said that the piece has blinking text.
    pub blinks: bool,
    /// When the last picture came.
    pub came: Instant,
}

/// What the one who shows it asks of the worker.
enum Ask {
    Baud(u32),
    Paused(bool),
    Restart,
    Again,
}

/// How often the screen is drawn while bytes arrive: sixty times a second at most.
const PICTURE: Duration = Duration::from_micros(16_667);
/// A piece being played on a worker. Dropping it ends the worker, and calls off the reading
/// if that hasn't begun or is still under way.
pub struct Modem {
    asks: Sender<Ask>,
    newest: Arc<Mutex<Option<Frame>>>,
    failed: Arc<AtomicBool>,
    /// Nobody wants it any more.
    off: Arc<AtomicBool>,
}

impl Drop for Modem {
    fn drop(&mut self) {
        self.off.store(true, Ordering::Release);
    }
}

impl Modem {
    /// Reads item `item` and plays it from an empty screen at `baud`, on `stage`. Never more
    /// of the file is read than a piece has.
    ///
    /// The reading and the first playing through are one of `readers`' jobs: there are only a
    /// few of those threads, a drive that has stopped answering holds on to no more than its
    /// share of them, and a job whose modem is gone by the time a thread is free isn't begun.
    /// One that has begun looks whether it's still wanted after reading and after playing
    /// through. Only a piece that's ready gets a thread of its own, which draws until the
    /// modem is dropped.
    ///
    /// `blinking`: since when blinking text blinks on its screen ([`dark_at`]). `None`: it stands still, as less motion was asked for.
    pub fn start(
        readers: &Readers,
        source: Arc<dyn ItemSource>,
        item: usize,
        stage: Stage,
        baud: u32,
        blinking: Option<Instant>,
    ) -> Modem {
        let (asks, asked) = channel();
        let newest = Arc::new(Mutex::new(None));
        let failed = Arc::new(AtomicBool::new(false));
        let off = Arc::new(AtomicBool::new(false));
        let (slot, flag, gone) = (Arc::clone(&newest), Arc::clone(&failed), Arc::clone(&off));
        let place = Place::of_item(&source, item);
        readers.run(place, Arc::clone(&off), move || {
            let wanted = || !gone.load(Ordering::Acquire);
            let open = || {
                let bytes = crate::scene_art::bytes(source.as_ref(), item).ok()?;
                let (playback, look) = wanted()
                    .then(|| blaze_decode::scene_playback(source.name(item), &bytes))
                    .flatten()?;
                Screening::on(playback, look, stage, baud)
            };
            let Some(screening) = wanted().then(open).flatten() else {
                // Called off, it has failed for nobody.
                flag.store(wanted(), Ordering::Release);
                return;
            };
            if !wanted() {
                return;
            }
            // Playing takes as long as somebody watches, so it isn't a reader's job.
            let playing = std::thread::Builder::new().name("blaze-modem".into());
            let run = move || run(screening, asked, slot, blinking);
            if playing.spawn(run).is_err() {
                flag.store(true, Ordering::Release);
            }
        });
        Modem {
            asks,
            newest,
            failed,
            off,
        }
    }

    pub fn set_baud(&self, baud: u32) {
        let _ = self.asks.send(Ask::Baud(baud));
    }

    pub fn set_paused(&self, paused: bool) {
        let _ = self.asks.send(Ask::Paused(paused));
    }

    pub fn restart(&self) {
        let _ = self.asks.send(Ask::Restart);
    }

    /// The screen's picture once more, as it is now.
    pub fn again(&self) {
        let _ = self.asks.send(Ask::Again);
    }

    /// The newest picture, if there's one since the last that was taken.
    pub fn take(&self) -> Option<Frame> {
        self.newest.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// The file couldn't be read or isn't one that plays.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

/// The worker: draws the screen as bytes arrive, and does what it's asked, until nobody asks
/// any more.
fn run(
    mut screening: Screening,
    asked: Receiver<Ask>,
    newest: Arc<Mutex<Option<Frame>>>,
    blinking: Option<Instant>,
) {
    let started = Instant::now();
    // Only a piece with blinking text is woken for it.
    let blinking = blinking.filter(|_| screening.blinks());
    let does = |screening: &mut Screening, ask: Ask| {
        let now = started.elapsed();
        match ask {
            Ask::Baud(baud) => screening.set_baud(now, baud),
            Ask::Paused(paused) => screening.set_paused(now, paused),
            Ask::Restart => screening.restart(now),
            Ask::Again => screening.again(),
        }
    };
    loop {
        loop {
            match asked.try_recv() {
                Ok(ask) => does(&mut screening, ask),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let drawing = Instant::now();
        if let Some(since) = blinking {
            screening.set_dark(dark_at(since, drawing));
        }
        if let Some(frame) = screening.frame(started.elapsed()) {
            *newest.lock().unwrap_or_else(|e| e.into_inner()) = Some(frame);
        }
        // While bytes arrive, until the next picture. Paused or at its end there's nothing to
        // wake up for but being asked, however long that takes, and blinking text that goes or comes.
        let asked_for = match (screening.runs(), blinking) {
            (true, _) => {
                let wait = PICTURE.saturating_sub(drawing.elapsed());
                asked.recv_timeout(wait.max(Duration::from_millis(1)))
            }
            (false, Some(since)) => {
                let now = Instant::now();
                let wait = next_change(since, now).saturating_duration_since(now);
                asked.recv_timeout(wait.max(Duration::from_millis(1)))
            }
            (false, None) => asked.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match asked_for {
            Ok(ask) => does(&mut screening, ask),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);
    const STAGE: Stage = Stage {
        window: (640, 400),
        own_size: false,
        whole: false,
    };

    /// A piece of `rows` rows of 80 columns, each a letter and a line break: three bytes a
    /// row. 8-pixel cells and square pixels, so a row is 16 pixels of 640.
    fn piece(rows: u32) -> Vec<u8> {
        use blaze_decode::blaze_ansi::sauce;
        let mut file = Vec::new();
        for row in 0..rows {
            file.push(b'a' + (row % 26) as u8);
            if row + 1 < rows {
                file.extend(b"\r\n");
            }
        }
        file.push(0x1A);
        file.extend(sauce::record(
            sauce::CHARACTER,
            1,
            [80, rows as u16],
            0b10010,
            "",
        ));
        file
    }

    fn screening(rows: u32, window: (u32, u32), baud: u32) -> Screening {
        let (playback, look) = blaze_decode::scene_playback("a.ans", &piece(rows)).unwrap();
        Screening::new(playback, look, window, baud).unwrap()
    }

    /// The letters that are on the screen, row by row, from a frame: a row with a letter has
    /// a pixel that isn't black.
    fn lit_rows(frame: &Frame, rows: u32) -> Vec<bool> {
        let row_height = frame.height as usize / rows as usize;
        let stride = frame.width as usize * 4;
        (0..rows as usize)
            .map(|row| {
                let from = row * row_height * stride;
                let pixels = &frame.rgba[from..from + row_height * stride];
                pixels.chunks_exact(4).any(|p| p[..3] != [0, 0, 0])
            })
            .collect()
    }

    #[test]
    fn a_modem_sends_a_byte_for_every_ten_bits() {
        assert_eq!(bytes_in(SECOND, 2_400), 240.0);
        assert_eq!(bytes_in(SECOND, 14_400), 1440.0);
        assert_eq!(bytes_in(SECOND / 2, 28_800), 1440.0);
        assert_eq!(bytes_in(Duration::ZERO, 28_800), 0.0);
        assert_eq!(name(14_400), "14,400 baud");
        assert_eq!(BAUDS[USUAL], 14_400);
    }

    /// A piece that's shown whole is played on a screen of all its rows, at the size its
    /// still picture has in the window.
    #[test]
    fn a_screen_of_25_rows_is_played_whole() {
        // 640 by 400 in 2,560 by 1,440: the height decides, 3.6 times.
        let whole = screen((640, 400), 80, 25, (2560, 1440)).unwrap();
        assert_eq!(
            whole,
            Screen {
                rows: 25,
                size: (2304, 1440)
            }
        );
        let wide = screen((640, 400), 80, 25, (1280, 1440)).unwrap();
        assert_eq!(
            wide,
            Screen {
                rows: 25,
                size: (1280, 800)
            }
        );
        for nothing in [
            ((0, 400), 25, (100, 100)),
            ((640, 400), 0, (100, 100)),
            ((640, 400), 25, (0, 9)),
        ] {
            assert_eq!(screen(nothing.0, 80, nothing.1, nothing.2), None);
        }
    }

    /// A long piece is as wide as the window, as its still picture is, and the screen has as
    /// many rows as fit: at four times, a row of 16 is 64 pixels, and 1,440 hold 22 of them.
    #[test]
    fn a_long_piece_is_played_on_the_rows_the_window_holds() {
        let long = screen((640, 3200), 80, 200, (2560, 1440)).unwrap();
        assert_eq!(
            long,
            Screen {
                rows: 22,
                size: (2560, 1408)
            }
        );
        // 40 columns get half the window, as when it stands still: 22 rows again.
        let narrow = screen((320, 3200), 40, 200, (2560, 1440)).unwrap();
        assert_eq!(
            narrow,
            Screen {
                rows: 22,
                size: (1280, 1408)
            }
        );
    }

    /// With Original, pictures are shown at their own size: the screen is as wide as the piece
    /// is, and has as many of its rows as the window holds.
    #[test]
    fn at_its_own_size_the_screen_is_the_pieces_width() {
        // 25 rows of 16 pixels fit in 1,440: the whole screen of 640 by 400.
        let whole = screen_at((640, 400), 80, 25, (2560, 1440), true).unwrap();
        assert_eq!(
            whole,
            Screen {
                rows: 25,
                size: (640, 400)
            }
        );
        // Of 200 rows, 90 fit.
        let long = screen_at((640, 3200), 80, 200, (2560, 1440), true).unwrap();
        assert_eq!(
            long,
            Screen {
                rows: 90,
                size: (640, 1440)
            }
        );
        // A DOS screen's taller pixels: 25 rows are 540, so a row is 21.6, and 400 hold 18.
        let dos = screen_at((720, 540), 80, 25, (2560, 400), true).unwrap();
        assert_eq!(
            dos,
            Screen {
                rows: 18,
                size: (720, 389)
            }
        );
        assert_eq!(screen_at((640, 400), 80, 25, (0, 0), true), None);
    }

    /// At 2,400 baud, 240 bytes arrive in a second: 80 rows of three bytes each.
    #[test]
    fn bytes_arrive_at_the_modems_speed() {
        let mut play = screening(25, (640, 400), 2_400);
        // Before anything has arrived the screen is there, and black.
        let first = play.frame(Duration::ZERO).unwrap();
        assert_eq!((first.width, first.height, first.done), (640, 400, false));
        assert_eq!(lit_rows(&first, 25), [false; 25]);
        assert!(play.frame(Duration::ZERO).is_none(), "nothing new to draw");
        // A tenth of a second: 24 bytes, eight rows.
        let frame = play.frame(SECOND / 10).unwrap();
        let lit = lit_rows(&frame, 25);
        assert_eq!(lit.iter().filter(|&&lit| lit).count(), 8, "{lit:?}");
        assert!(lit[..8].iter().all(|&lit| lit));
        // 25 rows are 73 bytes: all there after a third of a second, and that's the end.
        let frame = play.frame(SECOND / 3).unwrap();
        assert!(frame.done);
        assert_eq!(lit_rows(&frame, 25), [true; 25]);
        assert!(!play.runs());
        assert!(play.frame(SECOND * 9).is_none());
    }

    /// Twelve times the speed brings twelve times the bytes.
    #[test]
    fn a_faster_modem_brings_more() {
        let count = |baud: u32| {
            let mut play = screening(200, (640, 3200), baud);
            let frame = play.frame(SECOND / 100).unwrap();
            lit_rows(&frame, 200).iter().filter(|&&lit| lit).count()
        };
        // A hundredth of a second: 2.4 bytes and 28.8 bytes, so one row and ten.
        assert_eq!((count(2_400), count(28_800)), (1, 10));
    }

    /// A pause stops the bytes, and another speed counts from when it was set.
    #[test]
    fn a_pause_holds_the_line_and_a_speed_counts_from_its_moment() {
        let mut play = screening(200, (640, 3200), 2_400);
        let rows = |play: &mut Screening, at: Duration| {
            play.frame(at)
                .map(|frame| lit_rows(&frame, 200).iter().filter(|&&lit| lit).count())
        };
        assert_eq!(rows(&mut play, SECOND / 10), Some(8));
        play.set_paused(SECOND / 10, true);
        assert!(!play.runs());
        assert_eq!(
            rows(&mut play, SECOND * 5),
            None,
            "nothing arrives while it's paused"
        );
        play.set_paused(SECOND * 5, false);
        // A tenth of a second after it goes on: eight rows more.
        assert_eq!(rows(&mut play, SECOND * 5 + SECOND / 10), Some(16));
        // Then at 28,800 for a hundredth: 28.8 bytes, so 76.8 in all, which is 26 rows.
        play.set_baud(SECOND * 5 + SECOND / 10, 28_800);
        assert_eq!(
            rows(&mut play, SECOND * 5 + SECOND / 10 + SECOND / 100),
            Some(26)
        );
    }

    /// A long piece scrolls like a terminal: the newest row is the screen's last, and at the
    /// end the piece's last rows fill the screen.
    #[test]
    fn the_screen_follows_the_cursor() {
        // 100 rows on a screen of 640 by 160: ten rows.
        let mut play = screening(100, (640, 160), 2_400);
        assert_eq!(
            play.screen(),
            Screen {
                rows: 10,
                size: (640, 160)
            }
        );
        // Eight rows: all on the screen, from the top.
        let frame = play.frame(SECOND / 10).unwrap();
        assert_eq!(play.top(), 0);
        assert_eq!(lit_rows(&frame, 10)[..8], [true; 8]);
        // 48 bytes are 16 rows with their line breaks: the cursor is in the seventeenth, which
        // is the screen's last row and still empty, as on a terminal.
        let frame = play.frame(SECOND / 5).unwrap();
        assert_eq!(play.top(), 7);
        let lit = lit_rows(&frame, 10);
        assert_eq!((&lit[..9], lit[9]), (&[true; 9][..], false));
        // At the end the last ten rows are there.
        let frame = play.frame(SECOND * 60).unwrap();
        assert!(frame.done);
        assert_eq!(play.top(), 90);
        assert_eq!(lit_rows(&frame, 10), [true; 10]);
    }

    /// Played again, it starts from an empty screen at the top.
    #[test]
    fn once_more_starts_from_an_empty_screen() {
        let mut play = screening(100, (640, 160), 28_800);
        assert!(play.frame(SECOND * 60).unwrap().done);
        play.restart(SECOND * 70);
        assert!(play.runs());
        let frame = play.frame(SECOND * 70).unwrap();
        assert_eq!((play.top(), frame.done), (0, false));
        assert_eq!(lit_rows(&frame, 10), [false; 10]);
        // 28.8 bytes in a hundredth of a second: ten rows.
        let frame = play.frame(SECOND * 70 + SECOND / 100).unwrap();
        assert_eq!(lit_rows(&frame, 10), [true; 10]);
        // The same picture can be asked for again.
        assert!(play.frame(SECOND * 70 + SECOND / 100).is_none());
        play.again();
        assert!(play.frame(SECOND * 70 + SECOND / 100).is_some());
    }

    /// One file in memory, by name. It counts how often all of it was read.
    struct One(&'static str, Vec<u8>);

    impl ItemSource for One {
        fn len(&self) -> usize {
            1
        }
        fn name(&self, _: usize) -> &str {
            self.0
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            Ok(self.1.clone())
        }
    }

    fn until<T>(mut what: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(got) = what() {
                return got;
            }
            assert!(Instant::now() < deadline, "it never came");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A screen whose first cell is a blinking white block.
    fn blinking_piece() -> Vec<u8> {
        use blaze_decode::blaze_ansi::sauce;
        let mut file = b"\x1b[5;1;37m\xdb\x1b[0m steady\x1b[25;80Hx".to_vec();
        file.push(0x1A);
        file.extend(sauce::record(sauce::CHARACTER, 1, [80, 25], 0b10010, ""));
        file
    }

    fn first_pixel(frame: &Frame) -> [u8; 3] {
        [frame.rgba[0], frame.rgba[1], frame.rgba[2]]
    }

    /// A long piece that somebody has fitted whole is played whole, in the view they chose. It went to the window's width for the
    /// playing and back after it (seen in the real app, 2027-01-01).
    #[test]
    fn a_long_piece_thats_shown_whole_is_played_whole() {
        let stage = |whole| Stage {
            window: (2560, 1440),
            own_size: false,
            whole,
        };
        // 200 rows: nine windows tall at the window's width, where a row is 64 pixels and 22 of them fit.
        let wide = screen_on((640, 3200), 80, 200, stage(false)).unwrap();
        assert_eq!((wide.rows, wide.size), (22, (2560, 1408)));
        let whole = screen_on((640, 3200), 80, 200, stage(true)).unwrap();
        assert_eq!((whole.rows, whole.size), (200, (288, 1440)));
        // A piece that isn't long is whole either way.
        assert_eq!(
            screen_on((640, 400), 80, 25, stage(false)),
            screen_on((640, 400), 80, 25, stage(true))
        );
    }

    /// 56,000 comes after 28,800. A real one was slower on the line, but it's the number people remember (the owner, 2027-01-01).
    #[test]
    fn the_fastest_modem_is_the_one_of_1998() {
        assert_eq!(BAUDS, [2_400, 14_400, 28_800, 56_000]);
        assert_eq!(name(BAUDS[3]), "56,000 baud");
        assert_eq!(BAUDS[USUAL], 14_400, "and it starts as before");
    }

    /// On a DOS screen blinking text blinks while a piece arrives and after. It stood still for as long as the piece was
    /// played, and after its end until Esc (the owner, 2027-01-01: "when I'm playing it it isn't blinking"). The screen is drawn
    /// again when the text goes and when it comes, and only then.
    #[test]
    fn the_screen_is_drawn_again_when_blinking_text_goes_and_comes() {
        let (playback, look) = blaze_decode::scene_playback("b.ans", &blinking_piece()).unwrap();
        let mut play = Screening::new(playback, look, (640, 400), 28_800).unwrap();
        let end = play.frame(SECOND).unwrap();
        assert!(end.done && end.blinks);
        assert_eq!(first_pixel(&end), [255, 255, 255]);
        assert!(play.frame(SECOND).is_none());
        play.set_dark(true);
        let dark = play.frame(SECOND).unwrap();
        assert!(dark.done && dark.blinks);
        assert_eq!(first_pixel(&dark), [0, 0, 0]);
        play.set_dark(true);
        assert!(play.frame(SECOND).is_none(), "once for each change");
        play.set_dark(false);
        assert_eq!(first_pixel(&play.frame(SECOND).unwrap()), [255, 255, 255]);
        // A piece without blinking text has nothing to draw again.
        let mut plain = screening(25, (640, 400), 28_800);
        assert!(!plain.frame(SECOND).unwrap().blinks);
        plain.set_dark(true);
        assert!(plain.frame(SECOND).is_none());
    }

    /// A picture that takes the worker a while is shown as soon as it's there, and not half a period late.
    #[test]
    fn a_picture_that_takes_a_while_is_waited_for() {
        let (since, half) = (Instant::now(), blaze_decode::blaze_ansi::BLINK_HALF);
        let (ms, frame) = (Duration::from_millis, Duration::from_millis(8));
        let change = since + half * 3;
        // Just after the change its picture isn't there, and the one from before the change doesn't count.
        let now = change + ms(4);
        assert_eq!(
            looks_again(since, change - ms(200), now, frame),
            now + frame
        );
        // Once it has come, the next change is what counts. In the first half there was none yet.
        let next = change + half + ms(4);
        assert_eq!(
            looks_again(since, change + ms(20), change + ms(24), frame),
            next
        );
        assert_eq!(
            looks_again(since, since, since + ms(5), frame),
            since + half + ms(4)
        );
    }

    /// The text is gone in every second half of the blinking, counted from when the playing began.
    #[test]
    fn blinking_goes_by_the_clock_it_was_given() {
        let half = blaze_decode::blaze_ansi::BLINK_HALF;
        let since = Instant::now();
        assert!(!dark_at(since, since) && !dark_at(since, since + half / 2));
        assert!(dark_at(since, since + half) && dark_at(since, since + half * 2 - half / 9));
        assert!(!dark_at(since, since + half * 2));
        assert_eq!(next_change(since, since + half / 2), since + half);
        assert_eq!(next_change(since, since + half), since + half * 2);
    }

    /// The worker goes on blinking after the end, with nothing arriving and nobody asking. Without a clock (less motion is
    /// asked for) the end is one picture, as before.
    #[test]
    fn the_worker_blinks_a_piece_after_its_end() {
        let source: Arc<dyn ItemSource> = Arc::new(One("b.ans", blinking_piece()));
        let since = Some(Instant::now());
        let modem = Modem::start(
            &Readers::default(),
            Arc::clone(&source),
            0,
            STAGE,
            28_800,
            since,
        );
        until(|| modem.take().filter(|frame| frame.done));
        let mut seen = std::collections::HashSet::new();
        while seen.len() < 2 {
            seen.insert(first_pixel(&until(|| modem.take())));
        }
        assert!(seen.contains(&[255, 255, 255]) && seen.contains(&[0, 0, 0]));
        let still = Modem::start(&Readers::default(), source, 0, STAGE, 28_800, None);
        let end = until(|| still.take().filter(|frame| frame.done));
        assert_eq!(first_pixel(&end), [255, 255, 255]);
        std::thread::sleep(blaze_decode::blaze_ansi::BLINK_HALF * 3);
        assert!(still.take().is_none(), "it stands still");
    }

    /// The worker plays a piece to its end, draws it once more when asked, and starts over.
    #[test]
    fn the_worker_plays_a_piece_to_its_end() {
        let source: Arc<dyn ItemSource> = Arc::new(One("a.ans", piece(25)));
        let modem = Modem::start(&Readers::default(), source, 0, STAGE, 28_800, None);
        // 73 bytes take a fortieth of a second.
        let last = until(|| modem.take().filter(|frame| frame.done));
        assert_eq!((last.width, last.height), (640, 400));
        assert_eq!(lit_rows(&last, 25), [true; 25]);
        assert!(!modem.failed());
        assert!(modem.take().is_none(), "one picture of the end");
        modem.again();
        assert!(until(|| modem.take()).done);
        modem.restart();
        let again = until(|| modem.take().filter(|frame| frame.done));
        assert_eq!(lit_rows(&again, 25), [true; 25]);
    }

    /// A source whose reads wait until they're let through, and count.
    struct Slow {
        file: Vec<u8>,
        reads: std::sync::atomic::AtomicUsize,
        open: (Mutex<bool>, std::sync::Condvar),
    }

    impl ItemSource for Slow {
        fn len(&self) -> usize {
            9
        }
        fn name(&self, _: usize) -> &str {
            "a.ans"
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            let mut open = self.open.0.lock().unwrap();
            while !*open {
                open = self.open.1.wait(open).unwrap();
            }
            Ok(self.file.clone())
        }
    }

    /// On a drive that takes its time, P and Next over and over mustn't leave a thread behind
    /// for each piece. The readers have a few threads, and no more than two for one place: a
    /// piece that's left before its turn is never read, and one that's left while it's read
    /// isn't played through. (Codex's finding, 2027-01-01.)
    #[test]
    fn pieces_that_are_left_dont_pile_up() {
        let slow = Arc::new(Slow {
            file: piece(25),
            reads: Default::default(),
            open: Default::default(),
        });
        let source: Arc<dyn ItemSource> = slow.clone();
        let readers = Readers::default();
        let play = |item| Modem::start(&readers, Arc::clone(&source), item, STAGE, 28_800, None);
        // Two are being read, and that's all this place gets. Six more wait.
        let modems: Vec<Modem> = (0..8).map(play).collect();
        until(|| (slow.reads.load(Ordering::SeqCst) == 2).then_some(()));
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(slow.reads.load(Ordering::SeqCst), 2);
        // All are left but the last one, and then the drive answers.
        let mut modems = modems;
        let kept = modems.pop().unwrap();
        drop(modems);
        *slow.open.0.lock().unwrap() = true;
        slow.open.1.notify_all();
        // The last one plays. The two that were being read give nothing, and the five that
        // waited were never read.
        assert!(until(|| kept.take().filter(|frame| frame.done)).done);
        assert_eq!(slow.reads.load(Ordering::SeqCst), 3);
        assert!(!kept.failed());
    }

    /// Paused, nothing arrives, however long it takes. A screen's memory has no order in
    /// time, and a file that isn't there can't be played.
    #[test]
    fn the_worker_pauses_and_says_what_it_cant_play() {
        let source: Arc<dyn ItemSource> = Arc::new(One("a.ans", piece(25)));
        let modem = Modem::start(&Readers::default(), source, 0, STAGE, 2_400, None);
        modem.set_paused(true);
        let first = until(|| modem.take());
        assert!(!first.done);
        std::thread::sleep(Duration::from_millis(400));
        // 73 bytes take 0.3 seconds at this speed, and it hasn't ended.
        assert!(modem.take().is_none_or(|frame| !frame.done));
        modem.set_baud(28_800);
        modem.set_paused(false);
        assert!(until(|| modem.take().filter(|frame| frame.done)).done);

        let mut xbin = blaze_decode::blaze_ansi::xbin_header(2, 1, 16, 0);
        xbin.extend(b"a\x07b\x07");
        let memory: Arc<dyn ItemSource> = Arc::new(One("a.xb", xbin));
        let modem = Modem::start(&Readers::default(), memory, 0, STAGE, 2_400, None);
        until(|| modem.failed().then_some(()));
        assert!(modem.take().is_none());
        let nowhere: Arc<dyn ItemSource> = Arc::new(One("a.ans", Vec::new()));
        let modem = Modem::start(&Readers::default(), nowhere, 0, STAGE, 2_400, None);
        until(|| modem.failed().then_some(()));
    }
}
