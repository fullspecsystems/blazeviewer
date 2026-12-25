//! What moves in a slideshow (tasks #80 and #217): with the setting on, a video, a Live Photo or an animated
//! picture plays when its slide comes up. The owner's rules of 2026-12-24:
//!
//! - A video plays to its end, and the next slide follows at once.
//! - A Live Photo plays, is a photo again, and then gets the usual slide time.
//! - An animated picture, or a Live Photo that repeats, gets the slide time, and at least once through.
//! - Only someone who pauses it holds the show. Whatever doesn't come or gets stuck gives way, without a
//!   word: nobody wants to explain an error message to the family.
//!
//! This is the clock and the rules. Who plays what is in `app_core_impl/slide_motion.rs`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a slide waits for a picture that doesn't move.
pub(crate) const PATIENCE: Duration = Duration::from_secs(6);
/// Some animated pictures go on for minutes.
pub(crate) const LONGEST: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Video,
    LivePhoto,
    /// It has no end of its own.
    Repeats,
}

/// What can be seen of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sees {
    /// It isn't playing, and won't.
    Nothing,
    /// It's on its way, or has to catch up. This is the same sign as below.
    Waiting(u64),
    /// The sign changes for as long as it really moves. `through`: it has been seen in full.
    Moving {
        sign: u64,
        through: bool,
    },
    /// By someone.
    Paused,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Wait,
    GoOn,
    /// Stop it, and ask again.
    GiveUp,
}

/// The deck and the item.
pub(crate) type Key = (u64, usize);

#[derive(Clone, Debug, Default)]
pub struct Slides {
    /// The slide on screen, when something moves on it.
    pub(crate) here: Option<Slide>,
    /// The last one that was looked at for something that moves.
    pub(crate) looked: Option<Key>,
    /// The one whose film was asked for ahead, and whether it may come from iCloud.
    pub(crate) ahead: Option<(Key, bool)>,
    /// The slideshow is starting a film, and not a person.
    pub(crate) by_itself: bool,
    /// How many films are being read out of an archive.
    pub(crate) reads: Arc<AtomicUsize>,
    /// What the toolbar's button was told, about which slide, and when.
    pub(crate) told: Option<(Key, Progress, Instant)>,
}

/// For as long as this is kept, a film is being read whole out of an archive. Nothing can stop that, so
/// a slideshow on a slow drive would begin one after the other, each with room for a whole film.
pub(crate) struct Reading(Arc<AtomicUsize>);

impl Reading {
    pub(crate) fn of(slides: &Slides) -> Self {
        slides.reads.fetch_add(1, Ordering::Relaxed);
        Self(slides.reads.clone())
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// How far the slide on screen is, for the slideshow's button (task #292).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    /// 0 to 1.
    pub part: f32,
    /// Seconds until it's 1. `None`: it stands still.
    pub left: Option<f32>,
}

/// A slide shorter than this has no progress. It would only flicker.
pub(crate) const WORTH_SHOWING: Duration = Duration::from_secs(2);
/// Until its film is here, nobody knows.
const LIVE_PHOTO: Duration = Duration::from_secs(3);

impl Progress {
    pub(crate) fn new(at: Duration, whole: Duration, runs: bool) -> Self {
        let (at, whole) = (at.as_secs_f32(), whole.as_secs_f32().max(0.001));
        Self {
            part: (at / whole).min(1.0),
            left: (runs && at < whole).then_some(whole - at),
        }
    }

    /// What someone who was told this some time ago can see by now.
    fn after(&self, time: Duration) -> f32 {
        self.left.map_or(self.part, |left| {
            let run = (time.as_secs_f32() / left).min(1.0);
            self.part + (1.0 - self.part) * run
        })
    }

    /// Whether that's no longer good enough.
    pub(crate) fn is_news(&self, told: &Progress, ago: Duration) -> bool {
        if self.left.is_some() != told.left.is_some() {
            // It has arrived by itself.
            return !(self.part >= 1.0 && told.after(ago) >= 0.99);
        }
        // A player says where it is a little early or late.
        (self.part - told.after(ago)).abs() > 0.03
    }
}

/// The slide on screen, when there's something that moves on it.
#[derive(Clone, Copy, Debug)]
pub struct Slide {
    pub(crate) key: Key,
    pub(crate) kind: Kind,
    /// When it came up.
    up: Instant,
    /// Since when it has been moving.
    moving: Option<Instant>,
    /// The last sign of life, and when that was. During a pause, when that was last seen.
    sign: u64,
    alive: Instant,
    paused: bool,
    /// It was stopped, because nothing came of it any more.
    gave_up: bool,
    /// It's a still picture again, or was one all along. The slide time counts from here.
    still: Option<Instant>,
}

impl Slide {
    pub(crate) fn new(key: Key, kind: Kind, up: Instant, now: Instant) -> Self {
        Self {
            key,
            kind,
            up,
            moving: None,
            sign: 0,
            alive: now,
            paused: false,
            gave_up: false,
            still: None,
        }
    }

    pub(crate) fn began(&self) -> bool {
        self.moving.is_some()
    }

    /// Someone is busy with something else, and that time doesn't count.
    pub(crate) fn hold(&mut self, now: Instant) {
        self.alive = now;
    }

    /// `slide` = the slide time, and `from` = since when at the earliest: someone may have changed it just now.
    pub(crate) fn next(
        &mut self,
        sees: Sees,
        slide: Duration,
        from: Option<Instant>,
        now: Instant,
    ) -> Next {
        let over = |since: Instant| match now >= since.max(from.unwrap_or(since)) + slide {
            true => Next::GoOn,
            false => Next::Wait,
        };
        if let Some(since) = self.still {
            match sees {
                Sees::Nothing | Sees::Ended => return over(since),
                // Its photo is on its way back.
                Sees::Waiting(_) if self.gave_up => return over(since),
                _ => {}
            }
            // Someone has pressed P.
            (self.still, self.alive, self.gave_up) = (None, now, false);
        }
        let pauses = sees == Sees::Paused;
        if std::mem::replace(&mut self.paused, pauses) {
            // Nobody may have looked in the meantime. That time belongs to whoever paused it.
            if let Some(since) = &mut self.moving {
                *since += now.saturating_duration_since(self.alive);
            }
            self.alive = now;
        }
        if let Sees::Waiting(sign) | Sees::Moving { sign, .. } = sees {
            if std::mem::replace(&mut self.sign, sign) != sign {
                self.alive = now;
            }
        }
        match sees {
            Sees::Paused => {
                self.alive = now;
                Next::Wait
            }
            Sees::Waiting(_) => self.stuck(now),
            Sees::Moving { through, .. } => {
                let since = *self.moving.get_or_insert_with(|| {
                    self.alive = now;
                    now
                });
                let seen = through || now >= since + LONGEST;
                match self.stuck(now) {
                    Next::Wait if self.kind == Kind::Repeats && seen => over(since),
                    next => next,
                }
            }
            Sees::Ended => match (self.kind, self.moving) {
                (Kind::Video, _) => Next::GoOn,
                (Kind::Repeats, Some(since)) => {
                    self.alive = now; // nothing can get stuck any more
                    over(since)
                }
                // It's about to be a photo again.
                _ => self.stuck(now),
            },
            Sees::Nothing => match (self.kind, self.moving) {
                (Kind::Video | Kind::Repeats, Some(_)) => Next::GoOn, // it broke off
                (Kind::LivePhoto, Some(_)) => {
                    self.still = Some(now);
                    Next::Wait
                }
                (_, None) => {
                    self.still = Some(self.up);
                    over(self.up)
                }
            },
        }
    }

    /// `film` = where it is, and how long it is, as far as anyone knows.
    pub(crate) fn progress(
        &self,
        sees: Sees,
        film: (Duration, Option<Duration>),
        slide: Duration,
        from: Option<Instant>,
        now: Instant,
    ) -> Progress {
        let runs = matches!(sees, Sees::Moving { .. });
        let live = self.kind == Kind::LivePhoto;
        if let Some(since) = self.still {
            // The film was the first part of it.
            let film = match self.moving.filter(|_| live) {
                Some(moving) => since.saturating_duration_since(moving),
                None => Duration::ZERO,
            };
            let up = now.saturating_duration_since(since.max(from.unwrap_or(since)));
            return Progress::new(film + up, film + slide, true);
        }
        match (self.kind, film) {
            (Kind::Video, (at, Some(lasts))) => Progress::new(at, lasts, runs),
            (Kind::Video, _) => Progress::new(Duration::ZERO, slide, false),
            (Kind::LivePhoto, (at, lasts)) => {
                Progress::new(at, lasts.unwrap_or(LIVE_PHOTO) + slide, runs)
            }
            (Kind::Repeats, (_, once)) => {
                let now = if self.paused { self.alive } else { now };
                let up = |since| now.saturating_duration_since(since);
                let up = self.moving.map_or(Duration::ZERO, up);
                Progress::new(up, once.unwrap_or(slide).min(LONGEST).max(slide), runs)
            }
        }
    }

    fn stuck(&mut self, now: Instant) -> Next {
        if now < self.alive + PATIENCE {
            return Next::Wait;
        }
        self.gave_up = true;
        // One that has never moved goes by as its picture, and has been up for a while already. One that
        // got stuck halfway has had its turn.
        self.still = Some(match self.moving {
            None => self.up,
            Some(_) => now
                .checked_sub(Duration::from_secs(3600))
                .unwrap_or(self.up),
        });
        Next::GiveUp
    }

    /// When to look again at the latest.
    pub(crate) fn wake(&self, slide: Duration, from: Option<Instant>, now: Instant) -> Instant {
        let after = |since: Instant| since.max(from.unwrap_or(since)) + slide;
        // A player that hangs without saying so is found out halfway.
        let look = match self.alive + PATIENCE / 2 {
            soon if now < soon => soon,
            _ => self.alive + PATIENCE,
        };
        let next = match (self.still, self.moving) {
            (Some(since), _) => after(since),
            // Its time is up, but it hasn't been seen in full.
            (None, Some(since)) if self.kind == Kind::Repeats && after(since) <= now => {
                look.min(now + Duration::from_millis(100))
            }
            (None, Some(since)) if self.kind == Kind::Repeats => look.min(after(since)),
            _ => look,
        };
        next.max(now + Duration::from_millis(16))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLIDE: Duration = Duration::from_secs(4);

    struct Show {
        slide: Slide,
        start: Instant,
    }

    impl Show {
        fn new(kind: Kind) -> Self {
            let start = Instant::now();
            Self {
                slide: Slide::new((1, 7), kind, start, start),
                start,
            }
        }

        fn at(&mut self, ms: u64, sees: Sees) -> Next {
            let now = self.start + Duration::from_millis(ms);
            self.slide.next(sees, SLIDE, None, now)
        }

        /// It moves from `from` to `to`, seen ten times a second.
        fn moves(&mut self, from: u64, to: u64, through: bool) {
            for ms in (from..to).step_by(100) {
                let sees = Sees::Moving { sign: ms, through };
                assert_eq!(self.at(ms, sees), Next::Wait, "at {ms}");
            }
        }
    }

    #[test]
    fn a_video_plays_to_its_end_and_the_next_slide_follows() {
        let mut show = Show::new(Kind::Video);
        assert_eq!(show.at(0, Sees::Waiting(0)), Next::Wait);
        show.moves(300, 90_000, false); // however long
        assert_eq!(show.at(90_000, Sees::Ended), Next::GoOn);
    }

    #[test]
    fn a_live_photo_is_a_photo_again_for_the_usual_time() {
        let mut show = Show::new(Kind::LivePhoto);
        show.moves(100, 3000, false);
        assert_eq!(show.at(3000, Sees::Ended), Next::Wait, "on its way back");
        assert_eq!(show.at(3300, Sees::Nothing), Next::Wait);
        assert_eq!(show.at(7200, Sees::Nothing), Next::Wait);
        assert_eq!(show.at(7300, Sees::Nothing), Next::GoOn);
    }

    #[test]
    fn an_animated_picture_is_seen_once_through() {
        // A short one, over and over.
        let mut show = Show::new(Kind::Repeats);
        show.moves(0, 4000, true);
        let sees = |sign, through| Sees::Moving { sign, through };
        assert_eq!(show.at(4000, sees(1, true)), Next::GoOn);
        // A long one.
        let mut show = Show::new(Kind::Repeats);
        show.moves(0, 20_000, false);
        assert_eq!(show.at(20_000, sees(1, true)), Next::GoOn);
        // One that never ends.
        let mut show = Show::new(Kind::Repeats);
        show.moves(0, 60_000, false);
        assert_eq!(show.at(60_000, sees(1, false)), Next::GoOn);
        // One that's played a set number of times and then stops.
        let mut show = Show::new(Kind::Repeats);
        show.moves(0, 1000, true);
        assert_eq!(show.at(1000, Sees::Ended), Next::Wait);
        assert_eq!(show.at(4000, Sees::Ended), Next::GoOn);
    }

    #[test]
    fn what_never_comes_goes_by_as_its_picture() {
        for kind in [Kind::Video, Kind::LivePhoto, Kind::Repeats] {
            let mut show = Show::new(kind);
            assert_eq!(show.at(5900, Sees::Waiting(0)), Next::Wait);
            assert_eq!(show.at(6000, Sees::Waiting(0)), Next::GiveUp);
            assert_eq!(show.at(6016, Sees::Nothing), Next::GoOn, "its time is up");
            // It can't be played at all: the usual slide time.
            let mut show = Show::new(kind);
            assert_eq!(show.at(50, Sees::Nothing), Next::Wait);
            assert_eq!(show.at(3900, Sees::Nothing), Next::Wait);
            assert_eq!(show.at(4000, Sees::Nothing), Next::GoOn);
        }
    }

    #[test]
    fn what_gets_stuck_halfway_gives_way() {
        for kind in [Kind::Video, Kind::LivePhoto, Kind::Repeats] {
            let mut show = Show::new(kind);
            show.moves(0, 2000, false);
            // It says it's playing, and nothing moves.
            let same = Sees::Moving {
                sign: 1900,
                through: false,
            };
            assert_eq!(show.at(7800, same), Next::Wait);
            assert_eq!(show.at(7900, same), Next::GiveUp);
            assert_eq!(show.at(7916, Sees::Nothing), Next::GoOn);
            // It catches up in time.
            let mut show = Show::new(kind);
            show.moves(0, 2000, false);
            assert_eq!(show.at(6000, Sees::Waiting(1900)), Next::Wait);
            show.moves(6100, 8000, false);
        }
        let mut show = Show::new(Kind::Video);
        show.moves(0, 2000, false);
        assert_eq!(show.at(2000, Sees::Nothing), Next::GoOn, "it broke off");
    }

    #[test]
    fn only_someone_who_pauses_it_holds_the_show() {
        let mut show = Show::new(Kind::Video);
        show.moves(0, 2000, false);
        for hour in 1..4 {
            assert_eq!(show.at(hour * 3_600_000, Sees::Paused), Next::Wait);
        }
        show.moves(3 * 3_600_000 + 100, 3 * 3_600_000 + 2000, false);
        assert_eq!(show.at(3 * 3_600_000 + 2000, Sees::Ended), Next::GoOn);
        // Someone plays the Live Photo once more.
        let mut show = Show::new(Kind::LivePhoto);
        show.moves(0, 3000, false);
        assert_eq!(show.at(3000, Sees::Nothing), Next::Wait);
        assert_eq!(show.at(6900, Sees::Waiting(0)), Next::Wait);
        show.moves(7000, 10_000, false);
        assert_eq!(show.at(10_000, Sees::Nothing), Next::Wait);
        assert_eq!(show.at(14_000, Sees::Nothing), Next::GoOn);
    }

    #[test]
    fn the_progress_goes_once_from_start_to_end() {
        let ms = Duration::from_millis;
        let whole = |p: Progress| (p.part * 1000.0).round() as u32;
        // A Live Photo: 3 s of film and 4 s of photo are one slide.
        let mut show = Show::new(Kind::LivePhoto);
        let film = |at| (ms(at), Some(ms(3000)));
        let far = |show: &Show, sees, at| {
            let now = show.start + ms(at);
            show.slide
                .progress(sees, film(at.min(3000)), SLIDE, None, now)
        };
        assert_eq!(
            far(&show, Sees::Waiting(0), 0),
            Progress {
                part: 0.0,
                left: None
            }
        );
        show.moves(0, 3000, false);
        let sees = Sees::Moving {
            sign: 1,
            through: false,
        };
        let halfway = far(&show, sees, 1500);
        assert_eq!((whole(halfway), halfway.left), (214, Some(5.5)));
        show.at(3000, Sees::Nothing);
        assert_eq!(whole(far(&show, Sees::Nothing, 3000)), 429);
        assert_eq!(whole(far(&show, Sees::Nothing, 5000)), 714);
        assert_eq!(whole(far(&show, Sees::Nothing, 7000)), 1000);
        // A video shows where it is, and stands still when it's paused.
        let show = Show::new(Kind::Video);
        let video = (ms(15_000), Some(ms(60_000)));
        let far = |sees| show.slide.progress(sees, video, SLIDE, None, show.start);
        assert_eq!(
            far(sees),
            Progress {
                part: 0.25,
                left: Some(45.0)
            }
        );
        assert_eq!(
            far(Sees::Paused),
            Progress {
                part: 0.25,
                left: None
            }
        );
        // An animated picture that takes longer than the slide.
        let mut show = Show::new(Kind::Repeats);
        show.moves(0, 5000, false);
        let once = (ms(0), Some(ms(10_000)));
        let now = show.start + ms(5000);
        assert_eq!(
            whole(show.slide.progress(sees, once, SLIDE, None, now)),
            500
        );
    }

    #[test]
    fn the_button_only_hears_of_it_when_its_guess_is_off() {
        let ms = Duration::from_millis;
        let told = Progress {
            part: 0.0,
            left: Some(4.0),
        };
        let at = |part, left| Progress { part, left };
        assert!(!at(0.5, Some(2.0)).is_news(&told, ms(2000)));
        assert!(!at(0.52, Some(1.9)).is_news(&told, ms(2000)));
        assert!(
            at(0.25, Some(3.0)).is_news(&told, ms(2000)),
            "it was slower"
        );
        assert!(at(0.5, None).is_news(&told, ms(2000)), "paused");
        assert!(
            !at(1.0, None).is_news(&told, ms(4000)),
            "it got there by itself"
        );
        assert!(at(0.0, Some(4.0)).is_news(&told, ms(4000)), "the next one");
        let paused = at(0.5, None);
        assert!(!at(0.5, None).is_news(&paused, ms(9000)));
        assert!(at(0.5, Some(2.0)).is_news(&paused, ms(9000)));
        assert!(at(0.8, None).is_news(&paused, ms(9000)), "moved by hand");
    }

    /// Nobody looks while it's paused: the app sleeps.
    #[test]
    fn the_time_stands_still_while_someone_pauses_it() {
        let hour = 3_600_000;
        for kind in [Kind::Video, Kind::LivePhoto, Kind::Repeats] {
            let mut show = Show::new(kind);
            show.moves(0, 2000, false);
            assert_eq!(show.at(2000, Sees::Paused), Next::Wait);
            // It goes on from where it was, which is no sign of life yet.
            let same = Sees::Moving {
                sign: 1900,
                through: true,
            };
            assert_eq!(show.at(hour, same), Next::Wait, "{kind:?}");
            assert_eq!(show.at(hour + 1900, same), Next::Wait, "{kind:?}");
        }
        // An animated picture still has the rest of its time.
        let mut show = Show::new(Kind::Repeats);
        show.moves(0, 2000, true);
        show.at(2000, Sees::Paused);
        let once = (Duration::ZERO, None);
        let part = |show: &Show, at| {
            let now = show.start + Duration::from_millis(at);
            let p = show.slide.progress(Sees::Paused, once, SLIDE, None, now);
            (p.part * 100.0).round() as i32
        };
        assert_eq!((part(&show, 2000), part(&show, hour)), (50, 50));
        let on = |sign| Sees::Moving {
            sign,
            through: true,
        };
        assert_eq!(show.at(hour, on(5)), Next::Wait);
        assert_eq!(show.at(hour + 1900, on(6)), Next::Wait);
        assert_eq!(show.at(hour + 2000, on(7)), Next::GoOn);
    }

    /// The app only looks now and then while a player runs by itself.
    #[test]
    fn a_film_that_has_run_unseen_gets_its_patience_when_it_waits() {
        let mut show = Show::new(Kind::Video);
        show.moves(0, 200, false);
        assert_eq!(show.at(5900, Sees::Waiting(5800)), Next::Wait);
        assert_eq!(show.at(11_800, Sees::Waiting(5800)), Next::Wait);
        assert_eq!(show.at(11_900, Sees::Waiting(5800)), Next::GiveUp);
    }

    #[test]
    fn the_wake_is_never_later_than_the_next_thing_to_do() {
        let mut show = Show::new(Kind::Video);
        let ms = |n| Duration::from_millis(n);
        assert_eq!(
            show.slide.wake(SLIDE, None, show.start),
            show.start + PATIENCE / 2
        );
        let halfway = show.start + PATIENCE / 2;
        assert_eq!(show.slide.wake(SLIDE, None, halfway), show.start + PATIENCE);
        show.at(50, Sees::Nothing);
        let now = show.start + ms(50);
        assert_eq!(show.slide.wake(SLIDE, None, now), show.start + SLIDE);
        // The speed was changed a second ago.
        let from = Some(show.start + ms(1000));
        assert_eq!(
            show.slide.wake(SLIDE, from, now),
            show.start + ms(1000) + SLIDE
        );
    }
}
