//! **Who speaks when**: from what was heard in overlapping windows to one voice at a time.

use std::time::Duration;

/// How many moments a window has, and how long it is.
pub const FRAMES: usize = 589;
pub const WINDOW: Duration = Duration::from_secs(10);
/// How far on the next window begins.
pub const STEP: Duration = Duration::from_secs(2);
/// Voices that can be told apart within a window.
pub const LOCAL: usize = 3;
/// Shorter ones are left out: a "yes" in between, or a mistake.
const SHORTEST: Duration = Duration::from_secs(1);
/// So long a silence doesn't end a turn.
const GAP: Duration = Duration::from_millis(100);

/// A time in which one voice speaks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turn {
    pub start: Duration,
    pub end: Duration,
    pub voice: usize,
}

/// A window: which of its up to three voices are heard at each moment, as bits, and who they are.
#[derive(Debug, Clone)]
pub struct Window {
    pub heard: Vec<u8>,
    pub whose: [Option<usize>; LOCAL],
}

/// The class that the network finds likeliest, as bits.
pub fn voices_of(class: u8) -> u8 {
    [0b000, 0b001, 0b010, 0b100, 0b011, 0b101, 0b110, 0b111][usize::from(class.min(7))]
}

pub fn turns(windows: &[Window], voices: usize) -> Vec<Turn> {
    let frame = WINDOW.as_secs_f64() / FRAMES as f64;
    let begins = |w: usize| (STEP.as_secs_f64() * w as f64 / frame).round() as usize;
    let long = begins(windows.len().saturating_sub(1)) + FRAMES + 1;
    // Several windows have heard each moment. How many heard each voice, how many voices they heard, and how many
    // windows there were.
    let mut votes = vec![0u8; long * voices];
    let (mut heard, mut looked) = (vec![0u8; long], vec![0u8; long]);
    for (w, window) in windows.iter().enumerate() {
        for (i, bits) in window.heard.iter().enumerate() {
            let at = begins(w) + i;
            looked[at] += 1;
            heard[at] += bits.count_ones() as u8;
            let mut said = [usize::MAX; LOCAL];
            for v in (0..LOCAL).filter(|v| bits & (1 << v) != 0) {
                if let Some(who) = window.whose[v].filter(|who| !said.contains(who)) {
                    said[v] = who;
                    votes[at * voices + who] += 1;
                }
            }
        }
    }
    let mut found: Vec<Turn> = Vec::new();
    let time = |f: usize| Duration::from_secs_f64(f as f64 * frame);
    for at in 0..long {
        // On average more than half a voice, or somebody only disturbed the others.
        if 2 * heard[at] <= looked[at] {
            continue;
        }
        let here = &votes[at * voices..(at + 1) * voices];
        let most = here.iter().copied().max().unwrap_or(0);
        let Some(voice) = here.iter().position(|v| *v == most && most > 0) else {
            continue;
        };
        let (start, end) = (time(at), time(at + 1));
        match found
            .last_mut()
            .filter(|t| t.voice == voice && start <= t.end + GAP)
        {
            Some(turn) => turn.end = end,
            None => found.push(Turn { start, end, voice }),
        }
    }
    // What's left out may have been all that was between two turns of the same voice.
    let mut kept: Vec<Turn> = Vec::new();
    for turn in found.into_iter().filter(|t| t.end - t.start >= SHORTEST) {
        match kept
            .last_mut()
            .filter(|t| t.voice == turn.voice && turn.start <= t.end + GAP)
        {
            Some(last) => last.end = turn.end,
            None => kept.push(turn),
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window in which local voices are heard from second to second.
    fn window(parts: &[(u64, u64, u8)], whose: [Option<usize>; LOCAL]) -> Window {
        let mut heard = vec![0; FRAMES];
        for (i, bits) in heard.iter_mut().enumerate() {
            let at = i as f64 * 10.0 / FRAMES as f64;
            for (from, to, voice) in parts {
                if (*from as f64..*to as f64).contains(&at) {
                    *bits |= voice;
                }
            }
        }
        Window { heard, whose }
    }

    fn seconds(turns: &[Turn]) -> Vec<(f64, f64, usize)> {
        let tenth = |d: Duration| (d.as_secs_f64() * 10.0).round() / 10.0;
        let one = |t: &Turn| (tenth(t.start), tenth(t.end), t.voice);
        turns.iter().map(one).collect()
    }

    #[test]
    fn windows_number_their_voices_differently() {
        let all = [
            window(&[(0, 4, 1), (4, 10, 2)], [Some(5), Some(7), None]),
            window(&[(0, 2, 2), (2, 10, 1)], [Some(7), Some(5), None]),
        ];
        assert_eq!(seconds(&turns(&all, 8)), [(0.0, 4.0, 5), (4.0, 12.0, 7)]);
    }

    #[test]
    fn a_yes_in_between_changes_nothing() {
        let who = [Some(0), Some(1), None];
        // Said into a pause, and while the other one talks.
        for yes in [
            &[(0, 4, 1), (4, 5, 2), (5, 10, 1)][..],
            &[(0, 10, 1), (4, 6, 2)],
        ] {
            let mut all = window(yes, who);
            if yes.len() == 3 {
                // A little less than a second.
                all.heard
                    .iter_mut()
                    .skip(290)
                    .filter(|b| **b == 2)
                    .for_each(|b| *b = 0);
            }
            let found = turns(&[all], 2);
            assert!(found.iter().all(|t| t.voice == 0), "{found:?}");
        }
    }

    #[test]
    fn most_of_the_windows_decide() {
        let one = |who| window(&[(0, 10, 1)], [Some(who), None, None]);
        // From 4 to 10 s all three have heard it.
        let found = turns(&[one(0), one(1), one(1)], 2);
        assert_eq!(seconds(&found), [(0.0, 4.0, 0), (4.0, 14.0, 1)]);
        // A voice that got no print is heard, but nobody knows whose it is.
        assert_eq!(turns(&[window(&[(0, 10, 1)], [None; LOCAL])], 1), []);
        assert_eq!(turns(&[], 0), []);
    }
}
