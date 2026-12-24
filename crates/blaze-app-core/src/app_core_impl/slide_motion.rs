//! The `AppCore` half of [`slide_motion`](crate::slide_motion): plays what moves on a slide, and goes on when
//! it's over (tasks #80 and #217).

use super::*;
use crate::ends::Step;
use crate::slide_motion::{Kind, Next, Sees, Slide};
use crate::video::VideoSessionState as State;

/// Photos makes one long film of a Live Photo that repeats. Its own film is never longer than this.
const LIVE_PHOTO_AT_MOST: Duration = Duration::from_secs(30);
/// Once through such a film, there and back.
const REPEATED_ONCE: Duration = Duration::from_secs(5);

/// What the slideshow's own clock has to know.
pub(super) enum SlideMotion {
    /// Nothing moves on this slide, so it's the slideshow's.
    No,
    /// Something does, and this looks after the slide. The time to look again.
    Yes(Option<Instant>),
}

impl AppCore {
    /// A slideshow is on that plays what moves by itself.
    pub(super) fn slides_move(&self) -> bool {
        self.slideshow.on && self.settings.slideshow_motion
    }

    /// The slideshow has started what plays here. Then Space goes on to the next slide, and when it can't
    /// be played, nobody is told.
    pub(super) fn slide_plays(&self) -> bool {
        self.slideshow.on && self.slide.is_some()
    }

    /// Whether a video may still come from iCloud: always for someone who asks for it. A slideshow may be
    /// running for an empty room, for days.
    #[cfg(target_os = "macos")]
    pub(super) fn video_may_download(&self) -> bool {
        use crate::library_fetch::UNATTENDED;
        if !self.slide_plays() {
            return true;
        }
        let there = |lib: &crate::library_fetch::LibraryFetch| {
            let touched = lib.touched.unwrap_or(self.now);
            lib.may_download() && self.now.saturating_duration_since(touched) < UNATTENDED
        };
        self.library.as_ref().is_none_or(there)
    }

    /// `busy` = the slideshow is waiting for something else.
    pub(super) fn tick_slide_motion(&mut self, busy: bool) -> SlideMotion {
        if !self.slides_move() {
            (self.slide, self.slide_looked) = (None, None);
            return SlideMotion::No;
        }
        let now = self.now;
        if busy {
            if let Some(slide) = &mut self.slide {
                slide.hold(now);
            }
            return match self.slide {
                Some(_) => SlideMotion::Yes(None),
                None => SlideMotion::No,
            };
        }
        let Some(item) = self.displayed_item.filter(|_| self.target_caught_up()) else {
            return SlideMotion::No; // the next slide is on its way
        };
        let key = (self.content_gen, item);
        if self.slide.is_none_or(|s| s.key != key) {
            self.slide = None;
            let Some(kind) = self.slide_kind(item) else {
                self.slide_looked = Some(key);
                return SlideMotion::No;
            };
            if self.slide_sees(item) == Sees::Nothing && !self.can_play_slide(item) {
                return SlideMotion::No;
            }
            let up = self.last_present.unwrap_or(now);
            self.slide = Some(Slide::new(key, kind, up, now));
            self.slide_looked = Some(key);
            if self.slide_sees(item) == Sees::Nothing {
                self.play_slide(item);
            }
        }
        let sees = self.slide_sees(item);
        let repeats = self.live_photo_repeats();
        let (time, from) = (self.slideshow.interval, self.slideshow.adjusted_at);
        let Some(slide) = &mut self.slide else {
            return SlideMotion::No;
        };
        if repeats {
            slide.kind = Kind::Repeats;
        }
        match slide.next(sees, time, from, now) {
            Next::Wait => {
                let wake = slide.wake(time, from, now);
                SlideMotion::Yes((sees != Sees::Paused).then_some(wake))
            }
            Next::GiveUp => {
                self.stop_slide(item);
                SlideMotion::Yes(Some(now + self.frame_interval))
            }
            Next::GoOn => {
                self.slide = None;
                self.take_step(self.last_nav, Step::Slideshow);
                SlideMotion::Yes(Some(now + self.frame_interval))
            }
        }
    }

    /// A slide that nobody has looked at yet: it may have come up after this tick's look, and the next
    /// thing to wait for would be its end.
    pub(super) fn slide_wake(&self) -> Option<Instant> {
        let busy = self.held_nav().is_some() || self.dialog_open;
        let item = self
            .displayed_item
            .filter(|_| self.slides_move() && !busy && self.target_caught_up())?;
        let looked = self.slide_looked == Some((self.content_gen, item));
        (!looked).then(|| self.now + self.frame_interval)
    }

    /// What moves on it, if anything does. Not a disc's titles: those are films someone picks.
    fn slide_kind(&mut self, item: usize) -> Option<Kind> {
        if self.source.feature(item).is_some() || self.burst_size(item).is_some() {
            return None;
        }
        if self.item_is_video(item) {
            return Some(Kind::Video);
        }
        if self.library_live_photo(item) {
            return Some(Kind::LivePhoto);
        }
        // In a burst, P leads back out. And a library's picture is played from its file, which comes by
        // the same rules as every original.
        if self.in_burst() || self.file_not_here(item) {
            return None;
        }
        if self.current_is_animated(item) || self.library_animation(item) {
            return Some(Kind::Repeats);
        }
        self.live_motion_path(item).map(|_| Kind::LivePhoto)
    }

    /// A Live Photo on disk can't start while something else is about to change what's on screen.
    fn can_play_slide(&mut self, item: usize) -> bool {
        self.item_is_video(item)
            || self.library_live_photo(item)
            || !self.live_session_route(item)
            || self.live_engagement_ok(item)
    }

    /// As P does.
    fn play_slide(&mut self, item: usize) {
        self.video_resume.remove(&item); // from the beginning
        if self.item_is_video(item) || self.library_live_photo(item) {
            self.video_play_pause(item);
        } else {
            self.toggle_play_pause();
        }
    }

    fn slide_sees(&self, item: usize) -> Sees {
        if let Some(pb) = &self.playback {
            return match (pb.is_finished(), pb.is_playing()) {
                (true, _) => Sees::Ended,
                (_, true) => Sees::Moving {
                    sign: pb.index() as u64,
                    through: pb.went_through(),
                },
                _ => Sees::Paused,
            };
        }
        if self.live_reland.is_some() || self.live_revert_at.is_some() {
            return Sees::Waiting;
        }
        if let Some(video) = self.video.as_ref().filter(|v| v.item() == item) {
            let at = video.position(self.now).unwrap_or_default();
            return match video.state() {
                State::Opening | State::Buffering | State::Seeking => Sees::Waiting,
                State::Playing => Sees::Moving {
                    sign: at.as_millis() as u64,
                    through: at >= REPEATED_ONCE,
                },
                State::Paused => Sees::Paused,
                State::Ended => Sees::Ended,
                State::Failed | State::Stopped => Sees::Nothing,
            };
        }
        let play = |want: &AnimWant| matches!(want, AnimWant::Play);
        let decoding = self.anim_decode.as_ref().is_some_and(|d| play(&d.want))
            || self.anim_stream.as_ref().is_some_and(|s| play(&s.want));
        match decoding {
            true => Sees::Waiting,
            false => Sees::Nothing,
        }
    }

    fn live_photo_repeats(&self) -> bool {
        self.video.as_ref().is_some_and(|v| {
            v.is_live_photo() && v.duration().is_some_and(|d| d > LIVE_PHOTO_AT_MOST)
        })
    }

    /// It never came, or got stuck.
    fn stop_slide(&mut self, item: usize) {
        if self.live_session_shown() {
            self.end_live_session(item);
        } else if self.video.is_some() {
            self.stop_video();
        }
        self.cancel_anim_decode();
        self.cancel_anim_stream();
        self.draw();
    }
}

#[cfg(test)]
#[path = "slide_motion_tests.rs"]
mod tests;
