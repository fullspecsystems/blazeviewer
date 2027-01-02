//! The arrow keys in a page that somebody reads: a book, Markdown or RTF (the owner, 2027-01-01: "yeah, do smooth scrolling for books, not code"). While a key is down
//! the page moves at one speed, from the first picture on, and it stops as the key comes up. A short press moves it by three lines, as before, and the rest of them
//! comes in about a tenth of a second. Each host asks for every picture how far to go. With less motion it jumps, as source and code always do.

use std::time::Instant;

use super::text_forms::PageMove;
use crate::app_core::AppCore;
use crate::blaze_key::BlazeKey;

/// Lines for one press.
pub const STEP: f32 = 3.0;
/// Lines in a second, which is a window in about one.
const SPEED: f32 = 36.0;
/// How quickly the rest of a short press comes, in seconds.
const EASE: f32 = 0.035;
/// After a pause as long as this, the page doesn't jump to where it would have been.
const LONGEST: f32 = 0.05;

#[derive(Debug, Default)]
pub struct PageGlide {
    /// The key that's down, and which way it goes.
    held: Option<(BlazeKey, f32)>,
    /// Lines that somebody gets even if the key is up already.
    owed: f32,
    last: Option<Instant>,
    /// The page that it began on.
    of: u64,
}

impl PageGlide {
    fn press(&mut self, key: BlazeKey, way: f32, repeat: bool, now: Instant) {
        if self.held.is_some_and(|(k, _)| k == key) {
            return;
        }
        // Another way than before: what was left of that is off.
        if self.owed * way < 0.0 {
            self.owed = 0.0;
        }
        if !repeat {
            self.owed += way * STEP;
        }
        self.held = Some((key, way));
        // The first picture after the press shows already that something moves.
        if self.last.is_none() {
            self.last = now.checked_sub(std::time::Duration::from_millis(8));
        }
    }

    fn release(&mut self, key: BlazeKey) {
        self.held = self.held.filter(|(k, _)| *k != key);
    }

    fn stop(&mut self) {
        *self = PageGlide::default();
    }

    fn goes(&self) -> bool {
        self.held.is_some() || self.owed != 0.0
    }

    /// How many lines down since the last time.
    fn step(&mut self, now: Instant) -> f32 {
        if !self.goes() {
            self.last = None;
            return 0.0;
        }
        let past = self.last.map_or(0.0, |last| {
            now.saturating_duration_since(last).as_secs_f32()
        });
        self.last = Some(now);
        let past = past.min(LONGEST);
        let (way, far) = match self.held {
            Some((_, way)) => (way, SPEED * past),
            None => {
                let left = self.owed.abs();
                let eased = left * (1.0 - (-past / EASE).exp());
                (self.owed.signum(), eased.max(SPEED * past).min(left))
            }
        };
        self.owed = way * (self.owed.abs() - far).max(0.0);
        if self.owed.abs() < 0.02 && self.held.is_none() {
            let rest = self.owed;
            (self.owed, self.last) = (0.0, None);
            return way * far + rest;
        }
        way * far
    }
}

impl AppCore {
    /// An arrow key over a page.
    pub(super) fn glide_press(&mut self, key: BlazeKey, down: bool, repeat: bool) {
        let way = if down { 1.0 } else { -1.0 };
        if self.scene_art.reduce_motion {
            return self.move_page(PageMove::Lines(way as i32));
        }
        let (of, now) = (self.text_page_number(), self.now);
        let glide = &mut self.text_view.glide;
        if glide.of != of {
            glide.stop();
        }
        glide.of = of;
        glide.press(key, way, repeat, now);
        self.text_changed();
    }

    pub(super) fn glide_release(&mut self, key: BlazeKey) {
        self.text_view.glide.release(key);
    }

    pub(super) fn glide_stop(&mut self) {
        self.text_view.glide.stop();
    }

    /// Whether the page moves by itself, and a host has to ask [`Self::page_glide`] for its next picture.
    pub fn page_glides(&self) -> bool {
        let glide = &self.text_view.glide;
        glide.goes() && glide.of == self.text_page_number() && self.text_presented()
    }

    /// How many lines down the page goes now, or up.
    pub fn page_glide(&mut self, now: Instant) -> f32 {
        if !self.page_glides() {
            self.text_view.glide.stop();
            return 0.0;
        }
        self.text_view.glide.step(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const UP: BlazeKey = BlazeKey::ArrowUp;
    const DOWN: BlazeKey = BlazeKey::ArrowDown;

    /// A key that's down for so many milliseconds: how far it goes in that time and after it, at 120 pictures a second.
    fn held(glide: &mut PageGlide, now: &mut Instant, key: BlazeKey, ms: u64) -> (f32, f32, u32) {
        let picture = Duration::from_micros(8333);
        glide.press(key, if key == DOWN { 1.0 } else { -1.0 }, false, *now);
        let (up, mut with, mut after, mut pictures) =
            (*now + Duration::from_millis(ms), glide.step(*now), 0.0, 0);
        while *now + picture <= up {
            *now += picture;
            with += glide.step(*now);
        }
        glide.release(key);
        while glide.goes() {
            *now += picture;
            (after, pictures) = (after + glide.step(*now), pictures + 1);
            assert!(pictures < 1000);
        }
        (with, after, pictures)
    }

    #[test]
    fn a_short_press_is_three_lines_and_a_long_one_stops_at_once() {
        let (mut glide, mut now) = (PageGlide::default(), Instant::now());
        for key in [DOWN, UP] {
            let way = if key == DOWN { 1.0 } else { -1.0 };
            let (with, after, pictures) = held(&mut glide, &mut now, key, 30);
            assert!((with + after - way * STEP).abs() < 0.001, "{with} {after}");
            assert!(with * way > 0.2, "something moves at once: {with}");
            assert!(pictures as f32 / 120.0 < 0.13, "{pictures} pictures");
            let (with, after, pictures) = held(&mut glide, &mut now, key, 1000);
            assert!((with * way - SPEED).abs() < 1.0, "{with}");
            assert_eq!((after, pictures), (0.0, 0));
        }
    }

    /// Someone who taps quickly gets three lines for each.
    #[test]
    fn taps_add_up_and_another_way_ends_what_was_left() {
        let (mut glide, now) = (PageGlide::default(), Instant::now());
        let at = |ms: u64| now + Duration::from_millis(ms);
        let mut all = 0.0;
        for tap in 0..4 {
            glide.press(DOWN, 1.0, false, at(tap * 20));
            all += glide.step(at(tap * 20 + 8));
            glide.release(DOWN);
        }
        for n in 0..100 {
            all += glide.step(at(80 + n * 8));
        }
        assert!((all - 4.0 * STEP).abs() < 0.001 && !glide.goes(), "{all}");
        glide.press(DOWN, 1.0, false, at(2000));
        glide.release(DOWN);
        glide.press(UP, -1.0, false, at(2001));
        glide.release(UP);
        let all: f32 = (0..100).map(|n| glide.step(at(2002 + n * 8))).sum();
        assert!((all + STEP).abs() < 0.3, "{all}");
    }

    #[test]
    fn a_pause_is_no_jump_and_repeats_add_nothing() {
        let (mut glide, now) = (PageGlide::default(), Instant::now());
        glide.press(DOWN, 1.0, false, now);
        glide.step(now);
        for _ in 0..30 {
            glide.press(DOWN, 1.0, true, now);
        }
        assert!(glide.step(now + Duration::from_secs(3)) <= SPEED * LONGEST + 0.01);
        glide.release(DOWN);
        assert!(glide.owed.abs() <= STEP);
    }
}
