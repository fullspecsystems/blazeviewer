//! Where someone looks at a waveform, and how closely (task #326). Zoomed out it's the whole recording, with a line for the
//! place that moves along it. Zoomed in, the line stays in the middle and the recording goes by under it, like tape.
//!
//! All of it is in seconds of the recording, and in parts of the view's width from 0 to 1.

use std::time::{Duration, Instant};

/// As close as it gets, in seconds from edge to edge.
pub const CLOSEST: f64 = 10.0;
/// It gets nearly there in this time.
const EASE: f64 = 0.06;

/// What's in view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// What's at the left edge. Less than 0 before the beginning, where there's nothing.
    pub from: f64,
    /// From edge to edge.
    pub across: f64,
    /// Where the line is.
    pub line: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Zoom {
    /// How much should be in view. `None` for all of it.
    wanted: Option<f64>,
    /// While it's on its way there: how much is, and how far the line is on its way to the middle.
    moving: Option<(f64, f64)>,
    /// The view is this far from the place still, after a jump to somewhere near.
    behind: f64,
    last: Option<Instant>,
}

impl Zoom {
    pub fn is_in(&self) -> bool {
        self.wanted.is_some()
    }

    pub fn is_moving(&self) -> bool {
        self.moving.is_some() || self.behind != 0.0
    }

    /// The closest for a recording of `length`. A short one can be seen in halves.
    fn closest(length: f64) -> f64 {
        CLOSEST.min(length / 2.0)
    }

    pub fn can_go_closer(&self, length: f64) -> bool {
        self.wanted.unwrap_or(length) > Self::closest(length) * 1.001
    }

    /// Closer for more than 1, and further away for less. From all of it the first step is half of it, so that the line is
    /// in the middle right away and dragging means one thing.
    pub fn by(&mut self, factor: f64, length: f64) {
        if !(factor > 0.0 && length > 0.0) {
            return;
        }
        let half = length / 2.0;
        let now = self.view(0.0, length);
        let wanted = match self.wanted {
            None if factor > 1.0 => (length / factor).min(half),
            None => return,
            Some(across) => across / factor,
        };
        self.wanted = (wanted <= half * 1.001).then(|| wanted.max(Self::closest(length)));
        self.moving = Some((now.across, self.moving.map_or(now.line * 2.0, |m| m.1)));
    }

    /// All of it again.
    pub fn out(&mut self, length: f64) {
        if self.is_in() {
            self.moving
                .get_or_insert((self.wanted.unwrap_or(length), 1.0));
            self.wanted = None;
        }
    }

    /// The place has jumped by `seconds`. The view slides there, if it's near enough to see that.
    pub fn slide(&mut self, seconds: f64) {
        if let Some(across) = self.wanted {
            self.behind = if seconds.abs() <= across {
                -seconds
            } else {
                0.0
            };
        }
    }

    /// The view is where the place is, at once.
    pub fn stay(&mut self) {
        self.behind = 0.0;
    }

    /// Go on moving. Whether there's more to come.
    pub fn step(&mut self, now: Instant, length: f64) -> bool {
        if !self.is_moving() {
            self.last = None;
            return false;
        }
        // The first one only begins.
        let since = now.saturating_duration_since(self.last.unwrap_or(now));
        self.last = Some(now);
        let left = (-since.min(Duration::from_millis(100)).as_secs_f64() / EASE).exp();
        if let Some((across, middle)) = &mut self.moving {
            let (to, there) = self.wanted.map_or((length, 0.0), |w| (w, 1.0));
            // Evenly for the eye: each moment the same part of what's left.
            *across = to * (*across / to).powf(left);
            *middle = there + (*middle - there) * left;
            if (*across / to - 1.0).abs() < 0.003 && (*middle - there).abs() < 0.003 {
                self.moving = None;
            }
        }
        self.behind *= left;
        let across = self.view(0.0, length).across;
        if self.behind.abs() < across / 2000.0 {
            self.behind = 0.0;
        }
        if !self.is_moving() {
            self.last = None;
        }
        self.is_moving()
    }

    /// What's in view with the place at `at`.
    pub fn view(&self, at: f64, length: f64) -> View {
        let rest = (
            self.wanted.unwrap_or(length),
            f64::from(u8::from(self.is_in())),
        );
        let (across, middle) = self.moving.unwrap_or(rest);
        let at = at + self.behind;
        let part = if length > 0.0 { at / length } else { 0.0 };
        let line = part * (1.0 - middle) + 0.5 * middle;
        View {
            from: at - line * across,
            across,
            line,
        }
    }

    /// Where the place has to be for what was `grabbed` to be under the pointer, `along` the view. Only zoomed in.
    pub fn dragged(&self, grabbed: f64, along: f64, length: f64) -> f64 {
        let across = self.wanted.unwrap_or(length);
        (grabbed + (0.5 - along) * across).clamp(0.0, length)
    }
}

/// The times to write under a view of `across` seconds on `width` points: the first one, and how far they're apart.
pub fn times(from: f64, across: f64, width: f64) -> (u64, u64) {
    /// In points. An hour's times are the longest.
    const APART: f64 = 74.0;
    let least = across / width.max(1.0) * APART;
    let steps = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800];
    let step = steps.into_iter().find(|s| *s as f64 >= least);
    let step = step.unwrap_or_else(|| (least / 3600.0).ceil().max(1.0) as u64 * 3600);
    let first = (from.max(0.0) / step as f64).ceil() as u64 * step;
    (first, step)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: f64 = 3600.0;

    /// Wait until it's there, at 60 pictures a second.
    fn settle(zoom: &mut Zoom, length: f64) -> Vec<View> {
        let start = Instant::now();
        let mut seen = vec![zoom.view(900.0, length)];
        for i in 0..200 {
            let more = zoom.step(start + Duration::from_millis(16) * i, length);
            seen.push(zoom.view(900.0, length));
            if !more {
                return seen;
            }
        }
        panic!("it never settles: {zoom:?}");
    }

    #[test]
    fn all_of_it_is_as_it_was() {
        let zoom = Zoom::default();
        for at in [0.0, 900.0, HOUR] {
            let view = zoom.view(at, HOUR);
            assert_eq!((view.from, view.across, view.line), (0.0, HOUR, at / HOUR));
        }
        assert!(!zoom.is_in() && !zoom.is_moving());
    }

    /// The way there is one movement, with nothing that jumps at either end.
    #[test]
    fn it_goes_in_and_out_again() {
        let mut zoom = Zoom::default();
        zoom.by(1.4, HOUR);
        assert!(zoom.is_in() && zoom.is_moving());
        let seen = settle(&mut zoom, HOUR);
        assert_eq!(
            (seen[0].from, seen[0].across, seen[0].line),
            (0.0, HOUR, 0.25)
        );
        let last = seen[seen.len() - 1];
        // Half of it, with the place in the middle.
        assert_eq!((last.across, last.line, last.from), (HOUR / 2.0, 0.5, 0.0));
        assert!(seen
            .windows(2)
            .all(|w| w[1].across <= w[0].across && w[1].line >= w[0].line));
        assert!(seen.len() > 8 && seen.len() < 40, "{}", seen.len());
        for _ in 0..100 {
            zoom.by(1.4, HOUR);
        }
        assert!(!zoom.can_go_closer(HOUR));
        let closest = settle(&mut zoom, HOUR).pop().unwrap();
        assert_eq!((closest.across, closest.from), (CLOSEST, 895.0));
        zoom.out(HOUR);
        let seen = settle(&mut zoom, HOUR);
        assert_eq!(seen[0].across, CLOSEST);
        assert_eq!(seen.last(), Some(&Zoom::default().view(900.0, HOUR)));
        assert_eq!(zoom, Zoom::default());
        // By steps as well, and further than out there's nothing.
        zoom.by(0.5, HOUR);
        assert_eq!(zoom, Zoom::default());
        zoom.by(2.0, HOUR);
        zoom.by(0.9, HOUR);
        assert!(!zoom.is_in());
    }

    /// Turned around halfway, it goes on from where it is.
    #[test]
    fn it_can_be_turned_around() {
        let mut zoom = Zoom::default();
        zoom.by(8.0, HOUR);
        let start = Instant::now();
        for i in 0..4 {
            zoom.step(start + Duration::from_millis(16) * i, HOUR);
        }
        let before = zoom.view(900.0, HOUR);
        assert!(before.across < HOUR && before.line > 0.25, "{before:?}");
        zoom.out(HOUR);
        assert_eq!(zoom.view(900.0, HOUR), before);
        zoom.by(4.0, HOUR);
        assert_eq!(zoom.view(900.0, HOUR), before);
    }

    #[test]
    fn a_drag_keeps_what_was_grabbed_under_the_pointer() {
        let mut zoom = Zoom::default();
        zoom.by(36.0, HOUR);
        settle(&mut zoom, HOUR);
        let view = zoom.view(900.0, HOUR);
        let along = 0.8;
        let grabbed = view.from + along * view.across;
        assert_eq!(zoom.dragged(grabbed, along, HOUR), 900.0);
        for to in [0.1, 0.5, 0.95, -0.4] {
            let view = zoom.view(zoom.dragged(grabbed, to, HOUR), HOUR);
            assert!((view.from + to * view.across - grabbed).abs() < 1e-6);
        }
        // Not past the ends.
        assert_eq!(zoom.dragged(20.0, 0.9, HOUR), 0.0);
        assert_eq!(zoom.dragged(HOUR - 5.0, 0.0, HOUR), HOUR);
    }

    /// After a click the recording slides, and the line stays where it is.
    #[test]
    fn it_slides_to_a_place_nearby() {
        let mut zoom = Zoom::default();
        zoom.by(60.0, HOUR);
        settle(&mut zoom, HOUR);
        let before = zoom.view(880.0, HOUR);
        zoom.slide(20.0);
        assert_eq!(zoom.view(900.0, HOUR), before, "it hasn't moved yet");
        let seen = settle(&mut zoom, HOUR);
        assert!(seen
            .windows(2)
            .all(|w| w[1].from >= w[0].from && w[1].line == 0.5));
        assert_eq!(seen[seen.len() - 1].from, 870.0);
        // Far away there's nothing to see on the way.
        zoom.slide(500.0);
        assert!(!zoom.is_moving());
        zoom.slide(-20.0);
        zoom.stay();
        assert!(!zoom.is_moving());
    }

    #[test]
    fn a_short_one() {
        let mut zoom = Zoom::default();
        assert!(zoom.can_go_closer(4.0));
        zoom.by(100.0, 4.0);
        assert!(!zoom.can_go_closer(4.0));
        let view = settle(&mut zoom, 4.0).pop().unwrap();
        assert_eq!(view.across, 2.0);
        // Nobody knows how long it is.
        let mut zoom = Zoom::default();
        zoom.by(2.0, 0.0);
        assert!(!zoom.is_in());
        assert_eq!(zoom.view(5.0, 0.0).line, 0.0);
    }

    #[test]
    fn times_have_room() {
        assert_eq!(times(895.0, 10.0, 640.0), (896, 2));
        assert_eq!(times(-300.0, 1800.0, 640.0), (0, 300));
        assert_eq!(times(870.0, 60.0, 640.0), (870, 10));
        assert_eq!(times(0.0, 50_000.0, 640.0).1, 7200);
        for across in [10.0, 33.0, 180.0, 1000.0, 9000.0] {
            let (_, step) = times(0.0, across, 640.0);
            let apart = step as f64 / across * 640.0;
            assert!((74.0..260.0).contains(&apart), "{across}: {apart}");
        }
    }
}
