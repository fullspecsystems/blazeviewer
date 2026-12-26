//! **Which piece next** (task #305): the job stays a minute ahead of what's heard.
//!
//! It starts with a short piece, so the first words come quickly, and goes on in longer ones until
//! it's [`Plan::lead`] ahead of the place being heard, playing or paused. A jump to a place already
//! transcribed costs nothing; elsewhere it starts a little before the new place, so the first
//! sentence is whole. What was skipped behind stays a gap until it's played.

use std::time::Duration;

/// Spans of the recording, sorted and apart: what has been transcribed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spans(Vec<(Duration, Duration)>);

impl Spans {
    /// Add `[from, to)`, joining it to the spans it touches.
    pub fn add(&mut self, from: Duration, to: Duration) {
        if to <= from {
            return;
        }
        let (mut from, mut to) = (from, to);
        self.0.retain(|&(a, b)| {
            let apart = b < from || a > to;
            if !apart {
                from = from.min(a);
                to = to.max(b);
            }
            apart
        });
        let at = self.0.partition_point(|&(a, _)| a < from);
        self.0.insert(at, (from, to));
    }

    /// The span that holds `at`, if one does.
    pub fn holding(&self, at: Duration) -> Option<(Duration, Duration)> {
        self.0.iter().copied().find(|&(a, b)| a <= at && at < b)
    }

    /// Where the first span after `at` begins.
    pub fn next_after(&self, at: Duration) -> Option<Duration> {
        self.0.iter().map(|&(a, _)| a).find(|&a| a > at)
    }

    /// Whether `[from, to)` is all transcribed.
    pub fn covers(&self, from: Duration, to: Duration) -> bool {
        self.0.iter().any(|&(a, b)| a <= from && to <= b)
    }

    pub fn as_slice(&self) -> &[(Duration, Duration)] {
        &self.0
    }
}

/// How far ahead, and in what pieces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// How far ahead of what's heard it keeps.
    pub lead: Duration,
    /// The first piece at a new place: short, for quick first words.
    pub first: Duration,
    /// The pieces after it, at most: Whisper's window, and Parakeet's memory.
    pub piece: Duration,
    /// How far before a new place it starts.
    pub back: Duration,
}

impl Default for Plan {
    fn default() -> Self {
        Plan {
            lead: Duration::from_secs(60),
            first: Duration::from_secs(8),
            piece: Duration::from_secs(30),
            back: Duration::from_millis(1500),
        }
    }
}

/// The next piece to transcribe, `[from, to)`, or `None` when it's far enough ahead (or at the end).
pub fn next_piece(
    done: &Spans,
    heard: Duration,
    length: Option<Duration>,
    plan: &Plan,
) -> Option<(Duration, Duration)> {
    let end = length.unwrap_or(Duration::MAX);
    let ahead = (heard + plan.lead).min(end);
    let (from, fresh) = match done.holding(heard) {
        // Go on from the end of what's done.
        Some((_, done_to)) => (done_to, false),
        None => {
            let back = heard.saturating_sub(plan.back);
            // Not over what's done just behind.
            let after = done
                .as_slice()
                .iter()
                .filter(|&&(a, b)| a <= heard && b > back)
                .map(|&(_, b)| b)
                .max();
            (after.unwrap_or(back), after.is_none())
        }
    };
    if from >= ahead || from >= end {
        return None;
    }
    let size = if fresh { plan.first } else { plan.piece };
    let to = (from + size).min(end);
    let to = done.next_after(from).map_or(to, |next| to.min(next));
    (to > from).then_some((from, to))
}

/// With the whole file wanted (the Transcript tab, #293): the minute ahead first, as always; then on
/// to the end; then the gaps before the place heard, from the start. `None` once it's all done. A
/// film that doesn't say how long it is goes on until its sound ends, and then the length is known.
pub fn next_piece_whole(
    done: &Spans,
    heard: Duration,
    length: Option<Duration>,
    plan: &Plan,
) -> Option<(Duration, Duration)> {
    if let Some(piece) = next_piece(done, heard, length, plan) {
        return Some(piece);
    }
    let end = length.unwrap_or(Duration::MAX);
    let gap_from = |at: Duration| -> Option<(Duration, Duration)> {
        let from = done.holding(at).map_or(at, |(_, b)| b);
        if from >= end {
            return None;
        }
        let to = (from + plan.piece).min(end);
        let to = done.next_after(from).map_or(to, |next| to.min(next));
        (to > from).then_some((from, to))
    };
    let mut at = heard.min(end);
    while at < end {
        match gap_from(at) {
            Some(piece) => return Some(piece),
            None => {
                at = done
                    .holding(at)
                    .map_or(end, |(_, b)| b.max(at + Duration::from_millis(1)))
            }
        }
    }
    let mut at = Duration::ZERO;
    while at < heard.min(end) {
        match gap_from(at) {
            Some(piece) => return Some(piece),
            None => {
                at = done
                    .holding(at)
                    .map_or(end, |(_, b)| b.max(at + Duration::from_millis(1)))
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn the_whole_file_goes_ahead_first_then_to_the_end_then_from_the_start() {
        let plan = Plan::default();
        let mut done = Spans::default();
        let mut pieces = Vec::new();
        while let Some((a, b)) = next_piece_whole(&done, s(100), Some(s(200)), &plan) {
            pieces.push((a.as_secs_f64(), b.as_secs_f64()));
            done.add(a, b);
            assert!(pieces.len() < 50);
        }
        assert_eq!(pieces[0], (98.5, 106.5), "the place heard first, as always");
        let ahead = pieces.iter().position(|&(_, b)| b >= 160.0).unwrap();
        assert!(
            pieces[..=ahead].iter().all(|&(a, _)| a >= 98.5),
            "a minute ahead before anything else"
        );
        let to_end = pieces.iter().position(|&(_, b)| b == 200.0).unwrap();
        assert!(
            pieces[ahead..=to_end].windows(2).all(|w| w[0].1 == w[1].0),
            "then on to the end"
        );
        assert_eq!(pieces[to_end + 1].0, 0.0, "then from the start");
        assert!(
            done.covers(s(0), s(200)),
            "all of it: {:?}",
            done.as_slice()
        );
        // Nobody knows how long it is: on from the end of what's done, until the sound ends.
        let (from, to) = next_piece_whole(&done, s(100), None, &plan).unwrap();
        assert_eq!(Some(from), done.holding(s(100)).map(|(_, end)| end));
        assert_eq!(to, from + plan.piece);
    }

    fn run(done: &mut Spans, heard: Duration, length: Option<Duration>) -> Vec<(u64, u64)> {
        let plan = Plan::default();
        let mut pieces = Vec::new();
        while let Some((a, b)) = next_piece(done, heard, length, &plan) {
            pieces.push((a.as_secs(), b.as_secs()));
            done.add(a, b);
            assert!(pieces.len() < 100);
        }
        pieces
    }

    #[test]
    fn a_short_piece_first_then_long_ones_until_a_minute_ahead() {
        let mut done = Spans::default();
        let pieces = run(&mut done, s(0), Some(s(3600)));
        // Pieces stay whole: a short one at the edge would cost as much (Whisper pads to 30 s).
        assert_eq!(pieces, vec![(0, 8), (8, 38), (38, 68)]);
    }

    #[test]
    fn it_keeps_a_minute_ahead_as_it_plays() {
        let mut done = Spans::default();
        run(&mut done, s(0), None);
        assert_eq!(run(&mut done, s(20), None), vec![(68, 98)]);
    }

    #[test]
    fn a_jump_to_a_place_already_done_costs_nothing_and_elsewhere_starts_just_before() {
        let mut done = Spans::default();
        run(&mut done, s(0), None);
        assert_eq!(
            run(&mut done, s(10), None),
            vec![(68, 98)],
            "only to keep ahead"
        );
        let pieces = run(&mut done, s(300), None);
        assert_eq!(pieces[0], (298, 306), "a short piece, a moment before");
        assert!(done.covers(s(299), s(360)));
        assert!(!done.covers(s(98), s(298)), "what was skipped stays a gap");
    }

    #[test]
    fn it_stops_at_the_end_and_never_redoes_what_is_done() {
        let mut done = Spans::default();
        assert_eq!(run(&mut done, s(0), Some(s(20))), vec![(0, 8), (8, 20)]);
        assert_eq!(run(&mut done, s(15), Some(s(20))), vec![]);
        // Back into a place just after a gap: it fills up to what's done, not over it.
        let mut done = Spans::default();
        done.add(s(100), s(200));
        assert_eq!(
            next_piece(&done, s(95), None, &Plan::default()),
            Some((s(93) + Duration::from_millis(500), s(100)))
        );
    }

    #[test]
    fn spans_join_where_they_touch() {
        let mut spans = Spans::default();
        spans.add(s(10), s(20));
        spans.add(s(30), s(40));
        spans.add(s(20), s(30));
        assert_eq!(spans.as_slice(), &[(s(10), s(40))]);
        spans.add(s(0), s(5));
        assert_eq!(spans.as_slice(), &[(s(0), s(5)), (s(10), s(40))]);
        assert!(spans.covers(s(12), s(39)));
        assert!(!spans.covers(s(4), s(11)));
    }
}
