//! The `AppCore` half of [`slide_motion`](crate::slide_motion): plays what moves on a slide, and goes on when
//! it's over (tasks #80 and #217).

use super::*;
use crate::ends::Step;
use crate::library_fetch::UNATTENDED;
use crate::slide_motion::{Kind, Next, Progress, Sees, Slide, WORTH_SHOWING};
use crate::video::VideoSessionState as State;
use std::sync::atomic::Ordering;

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

    /// A slideshow goes on without a word.
    pub(super) fn say_it_wont_play(&mut self, why: &str) {
        if !self.slides_move() {
            self.show_toast(why);
        }
    }

    /// The slideshow has started what plays here. Then Space goes on to the next slide, and when it can't
    /// be played, nobody is told.
    pub fn slide_plays(&self) -> bool {
        self.slideshow.on && self.slides.here.is_some()
    }

    /// Whether a video may still come from iCloud: always for someone who asks for it, also by pressing P
    /// on one that a slideshow couldn't play.
    pub(super) fn video_may_download(&self) -> bool {
        !self.slides.by_itself || self.slide_may_download()
    }

    /// A slideshow may be running for an empty room, for days.
    fn slide_may_download(&self) -> bool {
        let there = |lib: &crate::library_fetch::LibraryFetch| {
            let touched = lib.touched.unwrap_or(self.now);
            lib.may_download() && self.now.saturating_duration_since(touched) < UNATTENDED
        };
        self.library.as_ref().is_none_or(there)
    }

    /// `busy` = the slideshow is waiting for something else.
    pub(super) fn tick_slide_motion(&mut self, busy: bool) -> SlideMotion {
        if !self.slides_move() {
            (self.slides.here, self.slides.looked) = (None, None);
            self.live_motion_cache.no_slideshow();
            self.prepare_film(None);
            return SlideMotion::No;
        }
        let now = self.now;
        let shown = self.displayed_item.map(|item| (self.content_gen, item));
        // A deleted photo is on screen until the next one is ready, and the deck goes there by itself.
        let leaving = self.pending_delete.is_some() || self.pending_delete_retry.is_some();
        if leaving || self.slides.here.is_some_and(|s| Some(s.key) != shown) {
            self.slides.here = None;
        }
        if leaving {
            return SlideMotion::Yes(None);
        }
        if busy {
            if let Some(slide) = &mut self.slides.here {
                slide.hold(now);
            }
            return match self.slides.here {
                Some(_) => SlideMotion::Yes(None),
                None => SlideMotion::No,
            };
        }
        let Some(item) = self.displayed_item.filter(|_| self.target_caught_up()) else {
            return SlideMotion::No; // the next slide is on its way
        };
        let key = (self.content_gen, item);
        if self.slides.here.is_none_or(|s| s.key != key) {
            self.slides.here = None;
            let Some(kind) = self.slide_kind(item) else {
                if self.live_motion_cache.comes_soon(item, now) {
                    // It may be a Live Photo on another drive.
                    return SlideMotion::Yes(Some(now + self.frame_interval));
                }
                self.live_motion_cache.is_a_still_slide(item);
                self.slides.looked = Some(key);
                self.prepare_next_slide();
                return SlideMotion::No;
            };
            if self.slide_sees(item) == Sees::Nothing && !self.can_play_slide(item) {
                return SlideMotion::No;
            }
            // In a deck of one, this is the next slide as well.
            let again = self.slides.looked == Some(key);
            let up = self.last_present.filter(|_| !again).unwrap_or(now);
            self.slides.here = Some(Slide::new(key, kind, up, now));
            self.slides.looked = Some(key);
            if self.slide_sees(item) == Sees::Nothing {
                self.play_slide(item);
            }
        }
        let sees = self.slide_sees(item);
        if !matches!(sees, Sees::Waiting(_)) {
            self.prepare_next_slide(); // not while this one needs the connection
        }
        let repeats = self.live_photo_repeats();
        let (time, from) = (self.slideshow.interval, self.slideshow.adjusted_at);
        let Some(slide) = &mut self.slides.here else {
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
                if self.perf.enabled() {
                    let what = match sees {
                        Sees::Waiting(_) if slide.began() => "stalled halfway: the next slide",
                        Sees::Moving { .. } => "stands still: the next slide",
                        _ => "never came: its picture instead",
                    };
                    eprintln!("[perf] slideshow: a film {what}");
                }
                self.stop_slide(item);
                SlideMotion::Yes(Some(now + self.frame_interval))
            }
            Next::GoOn => {
                self.slides.here = None;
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
        let looked = self.slides.looked == Some((self.content_gen, item));
        (!looked).then(|| self.now + self.frame_interval)
    }

    /// A film from iCloud takes a while to begin, so it's asked for while the slide before it is up.
    fn prepare_next_slide(&mut self) {
        let library = self.library.as_ref().filter(|_| self.source.remote());
        let next = library.and_then(|lib| lib.after.first().copied());
        let film = |kind| matches!(kind, Kind::Video | Kind::LivePhoto);
        let next = next.filter(|&i| self.slide_kind(i).is_some_and(film));
        self.prepare_film(next);
    }

    fn prepare_film(&mut self, item: Option<usize>) {
        let may_download = self.slide_may_download();
        let key = item.map(|i| ((self.content_gen, i), may_download));
        if self.slides.ahead == key {
            return;
        }
        self.slides.ahead = key;
        let film = item.and_then(|i| {
            Some(contract::FilmAhead {
                id: self.source.stable_id(i)?.to_owned(),
                motion: self.library_live_photo(i),
                may_download,
            })
        });
        self.effects
            .push(contract::CoreEffect::PrepareLibraryVideo(film));
    }

    /// What moves on it, if anything does. Not a disc's titles: those are films someone picks.
    fn slide_kind(&mut self, item: usize) -> Option<Kind> {
        if self.source.feature(item).is_some() || self.burst_size(item).is_some() {
            return None;
        }
        if self.item_is_video(item) {
            let packed = !self.source.remote() && self.source.media_path(item).is_none();
            let busy = packed && self.slides.reads.load(Ordering::Relaxed) > 0;
            return (!busy).then_some(Kind::Video);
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
        if self.live_motion_cache.was_a_still_slide(item) {
            return None;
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
        self.forget_place(item); // from the beginning
        self.slides.by_itself = true;
        if self.item_is_video(item) || self.library_live_photo(item) {
            self.video_play_pause(item);
        } else {
            self.toggle_play_pause();
        }
        self.slides.by_itself = false;
    }

    fn slide_sees(&self, item: usize) -> Sees {
        if let Some(pb) = &self.playback {
            return match (pb.is_finished(), pb.is_playing()) {
                (true, _) => Sees::Ended,
                (_, true) => {
                    // A picture that's meant to stay for long isn't stuck. One that's up because the next
                    // hasn't been decoded may be.
                    let shown = self.anim_frame_shown_at.filter(|_| !pb.waits_for_more());
                    let shown = shown.unwrap_or(self.now);
                    let shown = self.now.saturating_duration_since(shown);
                    let still_due = shown.min(pb.current_delay()).as_millis() as u64;
                    Sees::Moving {
                        sign: (pb.index() as u64) << 32 | still_due,
                        through: pb.went_through(),
                    }
                }
                _ => Sees::Paused,
            };
        }
        if self.live_reland.is_some() || self.live_revert_at.is_some() {
            return Sees::Waiting(0);
        }
        if let Some(video) = self.video.as_ref().filter(|v| v.item() == item) {
            let at = video.position(self.now).unwrap_or_default();
            // Paused while it's looking for its place: it will stand still once it's there.
            let will_play = match video {
                ActiveVideoBackend::Session(v) => v.play_intent(),
                ActiveVideoBackend::Native(_) => true,
            };
            return match video.state() {
                State::Buffering | State::Seeking if !will_play => Sees::Paused,
                State::Opening | State::Buffering | State::Seeking => {
                    Sees::Waiting(at.as_millis() as u64)
                }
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
            true => Sees::Waiting(0),
            false => Sees::Nothing,
        }
    }

    /// Someone has paused what moves on this slide, so the slideshow waits.
    pub(super) fn slide_is_paused(&self) -> bool {
        let here = self.slides.here.filter(|_| self.slides_move());
        here.is_some_and(|s| self.slide_sees(s.key.1) == Sees::Paused)
    }

    fn live_photo_repeats(&self) -> bool {
        self.video.as_ref().is_some_and(|v| {
            v.is_live_photo() && v.duration().is_some_and(|d| d > LIVE_PHOTO_AT_MOST)
        })
    }

    /// How far the slide on screen is. Nothing without a slideshow, or when the slides go by too fast for it.
    pub fn slide_progress(&self) -> Option<Progress> {
        let time = self.slideshow.interval;
        let (now, from) = (self.now, self.slideshow.adjusted_at);
        let item = self
            .displayed_item
            .filter(|_| self.slideshow.on && time >= WORTH_SHOWING)?;
        Some(match &self.slides.here {
            Some(slide) => {
                let film = match (&self.playback, &self.video) {
                    (Some(pb), _) => (pb.elapsed(), Some(pb.total_duration())),
                    (_, Some(v)) => {
                        let lasts = match self.live_photo_repeats() {
                            true => Some(REPEATED_ONCE),
                            false => v.duration(),
                        };
                        (v.position(now).unwrap_or_default(), lasts)
                    }
                    _ => (Duration::ZERO, None),
                };
                slide.progress(self.slide_sees(item), film, time, from, now)
            }
            // It may be a film's.
            None if self.slide_wake().is_some() => Progress::new(Duration::ZERO, time, false),
            None => {
                let up = self.slideshow.dwell_anchor(self.last_present);
                let up = up.map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
                Progress::new(up, time, true)
            }
        })
    }

    /// The button fills up by itself, and only has to know when that's no longer true.
    pub(super) fn tell_slide_progress(&mut self) {
        let key = (self.content_gen, self.displayed_item.unwrap_or_default());
        let progress = self.slide_progress();
        let news = match (&self.slides.told, &progress) {
            (None, None) => false,
            (Some((slide, told, at)), Some(p)) => {
                let ago = self.now.saturating_duration_since(*at);
                *slide != key || p.is_news(told, ago)
            }
            _ => true,
        };
        if news {
            self.slides.told = progress.map(|p| (key, p, self.now));
            self.effects
                .push(contract::CoreEffect::SlideProgress(progress));
        }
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
        if self.playback.is_some() {
            // Its last frames won't come any more.
            self.stop_playback();
            self.restore_still();
        }
        self.draw();
    }
}

#[cfg(test)]
#[path = "slide_motion_tests.rs"]
mod tests;
