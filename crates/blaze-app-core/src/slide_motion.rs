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
    /// It's on its way, or has to catch up.
    Waiting,
    /// `sign` changes for as long as it really moves. `through`: it has been seen in full.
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
    /// The one whose film was asked for ahead.
    pub(crate) ahead: Option<Key>,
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
    /// The last sign of life, and when that was.
    sign: Option<u64>,
    alive: Instant,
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
            sign: None,
            alive: now,
            still: None,
        }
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
            if matches!(sees, Sees::Nothing | Sees::Ended) {
                return over(since);
            }
            // Someone has pressed P.
            (self.still, self.alive) = (None, now);
        }
        match sees {
            Sees::Paused => {
                self.alive = now;
                Next::Wait
            }
            Sees::Waiting => self.stuck(now),
            Sees::Moving { sign, through } => {
                let since = *self.moving.get_or_insert(now);
                if self.sign.replace(sign) != Some(sign) {
                    self.alive = now;
                }
                let seen = through || now >= since + LONGEST;
                match self.stuck(now) {
                    Next::Wait if self.kind == Kind::Repeats && seen => over(since),
                    next => next,
                }
            }
            Sees::Ended => match (self.kind, self.moving) {
                (Kind::Video, _) => Next::GoOn,
                (Kind::Repeats, Some(since)) => over(since),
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

    fn stuck(&mut self, now: Instant) -> Next {
        if now < self.alive + PATIENCE {
            return Next::Wait;
        }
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
        let next = match (self.still, self.moving) {
            (Some(since), _) => after(since),
            (None, Some(since)) if self.kind == Kind::Repeats => {
                (self.alive + PATIENCE).min(after(since))
            }
            _ => self.alive + PATIENCE,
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
        assert_eq!(show.at(0, Sees::Waiting), Next::Wait);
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
            assert_eq!(show.at(5900, Sees::Waiting), Next::Wait);
            assert_eq!(show.at(6000, Sees::Waiting), Next::GiveUp);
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
            assert_eq!(show.at(6000, Sees::Waiting), Next::Wait);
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
        assert_eq!(show.at(6900, Sees::Waiting), Next::Wait);
        show.moves(7000, 10_000, false);
        assert_eq!(show.at(10_000, Sees::Nothing), Next::Wait);
        assert_eq!(show.at(14_000, Sees::Nothing), Next::GoOn);
    }

    #[test]
    fn the_wake_is_never_later_than_the_next_thing_to_do() {
        let mut show = Show::new(Kind::Video);
        let ms = |n| Duration::from_millis(n);
        assert_eq!(
            show.slide.wake(SLIDE, None, show.start),
            show.start + PATIENCE
        );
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
