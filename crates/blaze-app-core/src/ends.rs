//! What's said at the ends of a list (task #291).
//!
//! Next after the last photo leads to the first, everywhere and at once: a key always does its job (the
//! owner, 2026-12-24). In a photo library's list by date the other end is years away, so there the message
//! also says how to get back.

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

/// Where a step led that went past the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Round {
    ToTheBeginning,
    ToTheEnd,
}

/// The way back is only right on the photo it was said at. It stays up at least this long: someone who
/// taps along quickly is on the next photo before they've read anything.
const READ: Duration = Duration::from_millis(1500);

/// The message about an end that's up.
#[derive(Default)]
pub struct Ends {
    /// Since when, and which message it was.
    pub(crate) told: Option<(Instant, u64)>,
}

impl Ends {
    /// Someone moves on. Returns the message to take down.
    pub(crate) fn leave(&mut self, now: Instant) -> Option<u64> {
        let read = |&mut (since, _): &mut (Instant, u64)| now >= since + READ;
        self.told.take_if(read).map(|(_, toast)| toast)
    }
}

/// Fewer than this, and going round is all there is to do. Nobody wants to hear of it each time.
const FEW: usize = 3;

/// Whether a step from one photo to another went past the end of a list of `len`.
pub(crate) fn went_round(nav: Nav, (from, to): (usize, usize), len: usize) -> Option<Round> {
    match nav {
        _ if len <= FEW => None,
        Nav::Forward if to < from => Some(Round::ToTheBeginning),
        Nav::Backward if to > from => Some(Round::ToTheEnd),
        _ => None,
    }
}

/// What to say then. `time`: in a library's list by date. `back` is the key for the way back, if there's
/// one, and `what` they are: photos or videos.
pub(crate) fn say(round: Round, time: Option<Time>, what: &str, back: &str) -> String {
    let Some(time) = time else {
        return match round {
            Round::ToTheBeginning => "Back to the beginning".into(),
            Round::ToTheEnd => "Jumped to the end".into(),
        };
    };
    let oldest = (round == Round::ToTheBeginning) == (time == Time::OldestFirst);
    let (here, there) = match oldest {
        true => ("oldest", "newest"),
        false => ("newest", "oldest"),
    };
    match back.is_empty() {
        true => format!("Now at the {here} {what}"),
        false => format!("Now at the {here} {what}. {back} goes back to the {there}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_past_the_end_is_noticed() {
        assert_eq!(went_round(Nav::Forward, (3, 4), 9), None);
        assert_eq!(went_round(Nav::Backward, (4, 3), 9), None);
        let on = went_round(Nav::Forward, (8, 0), 9);
        assert_eq!(on, Some(Round::ToTheBeginning));
        let back = went_round(Nav::Backward, (0, 8), 9);
        assert_eq!(back, Some(Round::ToTheEnd));
        assert_eq!(went_round(Nav::Random, (8, 0), 9), None);
        assert_eq!(went_round(Nav::Forward, (4, 4), 9), None, "the only one");
        let few = went_round(Nav::Forward, (2, 0), 3);
        assert_eq!(few, None, "comparing three photos");
    }

    #[test]
    fn the_message_says_where_and_how_to_get_back() {
        use Round::*;
        use Time::*;
        assert_eq!(
            say(ToTheBeginning, None, "photo", "X"),
            "Back to the beginning"
        );
        assert_eq!(say(ToTheEnd, None, "photo", "X"), "Jumped to the end");
        let oldest = "Now at the oldest photo. \u{232b} goes back to the newest.";
        let said = say(ToTheBeginning, Some(OldestFirst), "photo", "\u{232b}");
        assert_eq!(said, oldest);
        assert_eq!(
            say(ToTheEnd, Some(NewestFirst), "photo", "\u{232b}"),
            oldest
        );
        let newest = "Now at the newest video. Space goes back to the oldest.";
        assert_eq!(say(ToTheEnd, Some(OldestFirst), "video", "Space"), newest);
        assert_eq!(
            say(ToTheBeginning, Some(NewestFirst), "video", "Space"),
            newest
        );
        let unset = say(ToTheEnd, Some(OldestFirst), "photo", "");
        assert_eq!(unset, "Now at the newest photo");
    }

    #[test]
    fn it_stays_long_enough_to_read() {
        let start = Instant::now();
        let mut ends = Ends {
            told: Some((start, 7)),
        };
        assert_eq!(ends.leave(start + Duration::from_millis(200)), None);
        assert_eq!(ends.leave(start + READ), Some(7));
        assert_eq!(ends.leave(start + READ), None, "once");
    }
}
