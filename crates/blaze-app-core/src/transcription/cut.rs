//! **Where a piece ends** (task #305). An engine takes the end of its sound for the end of a sentence: cut at a fixed
//! time, "We left it in, because …" became "We left it." So a piece ends where nobody is speaking.

use super::RATE;

/// A pause between sentences is at least about this long, in samples.
const PAUSE: usize = RATE as usize * 2 / 5;
/// How finely places are compared.
const STEP: usize = RATE as usize / 50;
/// A shorter piece is left whole. It may be the last bit of a gap, and would never be done otherwise.
const WHOLE: usize = RATE as usize * 8;

/// How much of `sound` to transcribe now, in samples: up to the quietest place in its last third, or all of it
/// when it's quiet at its end already.
pub fn end(sound: &[f32]) -> usize {
    if sound.len() < WHOLE {
        return sound.len();
    }
    // How loud each step is, and from that each stretch as long as a pause.
    let steps = sound[sound.len() * 2 / 3..].rchunks_exact(STEP).rev();
    let loud: Vec<f64> = steps
        .map(|s| s.iter().map(|x| f64::from(*x).powi(2)).sum())
        .collect();
    let long = PAUSE / STEP;
    let pauses: Vec<f64> = loud.windows(long).map(|w| w.iter().sum()).collect();
    let quietest = pauses.iter().copied().fold(f64::INFINITY, f64::min);
    // The last of those that are about as quiet.
    let quiet = |p: &f64| *p <= quietest * 2.0 + 1e-6;
    let Some(last) = pauses.iter().rposition(quiet) else {
        return sound.len();
    };
    if last + 1 == pauses.len() {
        return sound.len();
    }
    sound.len() - (loud.len() - last - long / 2) * STEP
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noise as loud as speech, with silence between the given seconds.
    fn speech(seconds: f64, pauses: &[(f64, f64)], floor: f32) -> Vec<f32> {
        let mut seed = 1_u32;
        let count = (seconds * f64::from(RATE)) as usize;
        let sample = |i: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 16) as f32 / 32_768.0 - 1.0;
            let at = i as f64 / f64::from(RATE);
            let quiet = pauses.iter().any(|(a, b)| (*a..*b).contains(&at));
            noise * if quiet { floor } else { 0.3 }
        };
        (0..count).map(sample).collect()
    }

    fn cut(seconds: f64, pauses: &[(f64, f64)], floor: f32) -> f64 {
        end(&speech(seconds, pauses, floor)) as f64 / f64::from(RATE)
    }

    #[test]
    fn it_ends_in_the_pause_between_two_sentences() {
        // The one at 12 s is too early, and the one at 22 s only a comma.
        let pauses = [(12.0, 13.0), (22.0, 22.15), (25.0, 25.6)];
        for floor in [0.0, 0.002, 0.02] {
            let at = cut(30.0, &pauses, floor);
            assert!((25.0..=25.6).contains(&at), "{at} with {floor}");
        }
        // Of two, the later one.
        let at = cut(30.0, &[(21.0, 22.0), (27.0, 27.6)], 0.002);
        assert!((27.0..=27.6).contains(&at), "{at}");
        // Without any, a comma is better than nothing.
        let at = cut(30.0, &[(22.0, 22.3)], 0.002);
        assert!((21.9..=22.4).contains(&at), "{at}");
    }

    #[test]
    fn what_ends_quietly_or_is_short_stays_whole() {
        assert_eq!(cut(30.0, &[(29.5, 30.0)], 0.002), 30.0);
        assert_eq!(cut(30.0, &[(0.0, 30.0)], 0.0), 30.0);
        assert_eq!(cut(7.9, &[(6.0, 6.6)], 0.0), 7.9);
        assert_eq!(end(&[]), 0);
    }

    #[test]
    fn a_piece_never_gets_much_shorter() {
        for seconds in [8.0, 17.3, 30.0] {
            assert!(cut(seconds, &[], 0.0) >= seconds * 2.0 / 3.0 - 0.01);
        }
    }
}
