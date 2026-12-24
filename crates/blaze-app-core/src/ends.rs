//! What happens at the ends of a list (task #291).
//!
//! Next after the last photo leads to the first. In a folder that's handy, and only has to be said. In
//! a photo library the other end is years away, so there the first press stops and says what the next
//! one does.

use crate::Nav;
use std::time::{Duration, Instant};

/// What makes a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Someone pressed a key or a button.
    Press,
    /// They're holding it.
    Held,
    Slideshow,
}

/// Which way time goes in the open list, when it's sorted by that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Time {
    NewestFirst,
    OldestFirst,
}

/// Someone was told that this is the end.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stopped {
    /// The deck and the photo that was.
    pub at: (u64, usize),
    pub since: Instant,
    /// The message is gone by then, and nobody remembers what it said.
    pub until: Instant,
    /// Which message it was.
    pub toast: u64,
}

/// Presses in quick succession aren't an answer to a message that has only just come up.
const NOTICED: Duration = Duration::from_millis(600);

#[derive(Default)]
pub struct Ends {
    pub(crate) stopped: Option<Stopped>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AtTheEnd {
    /// Stay, and say so.
    Stop,
    /// Stay. It has been said.
    Wait,
    GoRound,
}

impl Ends {
    /// A step that would leave a library's list at the end `at`.
    pub(crate) fn step(&self, at: (u64, usize), how: Step, now: Instant) -> AtTheEnd {
        let told = self.stopped.filter(|s| s.at == at);
        match (how, told) {
            (Step::Slideshow, _) => AtTheEnd::GoRound,
            (Step::Held, Some(_)) => AtTheEnd::Wait,
            (Step::Press, Some(told)) if now < told.since + NOTICED => AtTheEnd::Wait,
            (Step::Press, Some(told)) if now < told.until => AtTheEnd::GoRound,
            _ => AtTheEnd::Stop,
        }
    }
}

/// Fewer than this, and going round is all there is to do. Nobody wants to hear of it each time.
const FEW: usize = 3;

/// What to say after a step from one photo to another that went past the end, or `None` when it didn't.
/// `time`: in a library's list by date.
pub(crate) fn went_round(
    nav: Nav,
    (from, to): (usize, usize),
    len: usize,
    time: Option<Time>,
    how: Step,
) -> Option<&'static str> {
    let forward = match nav {
        Nav::Forward if to < from => true,
        Nav::Backward if to > from => false,
        _ => return None,
    };
    if len <= FEW {
        return None;
    }
    match (time, forward) {
        // Whoever pressed a key there has just been told.
        (Some(_), _) if how == Step::Press => None,
        (Some(Time::OldestFirst), true) | (Some(Time::NewestFirst), false) => {
            Some("Back to the oldest photo")
        }
        (Some(_), _) => Some("Back to the newest photo"),
        // A slideshow goes round for hours, with nobody there who wonders.
        (None, _) if how == Step::Slideshow => None,
        (None, true) => Some("Back to the beginning"),
        (None, false) => Some("Jumped to the end"),
    }
}

/// "This is the newest photo. ⌫ goes back, Space starts from the oldest." `back` and `on` are the keys: away
/// from this end, and past it.
pub(crate) fn this_is_the_end(newest: bool, what: &str, back: &str, on: &str) -> String {
    let (here, goes, there) = match newest {
        true => ("newest", "goes back", "starts from the oldest"),
        false => ("oldest", "goes on", "goes to the newest"),
    };
    if back.is_empty() || on.is_empty() {
        return format!("This is the {here} {what}.");
    }
    format!("This is the {here} {what}. {back} {goes}, {on} {there}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_press_stops_and_the_second_goes_round() {
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let mut ends = Ends::default();
        let at = (7, 99);
        assert_eq!(ends.step(at, Step::Press, start), AtTheEnd::Stop);
        assert_eq!(ends.step(at, Step::Held, start), AtTheEnd::Stop);
        assert_eq!(ends.step(at, Step::Slideshow, start), AtTheEnd::GoRound);
        ends.stopped = Some(Stopped {
            at,
            since: start,
            until: ms(4000),
            toast: 1,
        });
        // Someone taps their way along quickly, and hasn't read anything yet.
        assert_eq!(ends.step(at, Step::Press, ms(150)), AtTheEnd::Wait);
        assert_eq!(ends.step(at, Step::Held, ms(3000)), AtTheEnd::Wait);
        assert_eq!(ends.step(at, Step::Press, ms(900)), AtTheEnd::GoRound);
        // The message is gone, or it was about another photo.
        assert_eq!(ends.step(at, Step::Press, ms(4000)), AtTheEnd::Stop);
        assert_eq!(ends.step((7, 98), Step::Press, ms(900)), AtTheEnd::Stop);
        assert_eq!(ends.step((8, 99), Step::Press, ms(900)), AtTheEnd::Stop);
    }

    #[test]
    fn going_round_is_said() {
        let said = |nav, step, time, how| went_round(nav, step, 9, time, how);
        let folder = |nav, step| said(nav, step, None, Step::Press);
        assert_eq!(folder(Nav::Forward, (3, 4)), None);
        assert_eq!(folder(Nav::Backward, (4, 3)), None);
        assert_eq!(folder(Nav::Forward, (8, 0)), Some("Back to the beginning"));
        assert_eq!(folder(Nav::Backward, (0, 8)), Some("Jumped to the end"));
        assert_eq!(folder(Nav::Random, (8, 0)), None);
        assert_eq!(folder(Nav::Forward, (4, 4)), None, "it's the only one");
        let few = went_round(Nav::Forward, (2, 0), 3, None, Step::Press);
        assert_eq!(few, None, "comparing three photos");
        let slides = said(Nav::Forward, (8, 0), None, Step::Slideshow);
        assert_eq!(slides, None);

        let library = |nav, step, time| said(nav, step, Some(time), Step::Slideshow);
        use Time::*;
        for (time, on, back) in [
            (OldestFirst, "oldest", "newest"),
            (NewestFirst, "newest", "oldest"),
        ] {
            let to = |end| Some(format!("Back to the {end} photo"));
            let text = |t: Option<&str>| t.map(String::from);
            assert_eq!(text(library(Nav::Forward, (8, 0), time)), to(on));
            assert_eq!(text(library(Nav::Backward, (0, 8), time)), to(back));
            assert_eq!(said(Nav::Forward, (8, 0), Some(time), Step::Press), None);
        }
    }

    #[test]
    fn the_message_names_the_keys() {
        assert_eq!(
            this_is_the_end(true, "photo", "\u{232b}", "Space"),
            "This is the newest photo. \u{232b} goes back, Space starts from the oldest."
        );
        assert_eq!(
            this_is_the_end(false, "video", "Space", "\u{232b}"),
            "This is the oldest video. Space goes on, \u{232b} goes to the newest."
        );
        assert_eq!(
            this_is_the_end(true, "photo", "", "N"),
            "This is the newest photo."
        );
    }
}
