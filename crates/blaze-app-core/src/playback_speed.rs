//! **How fast a film or a song plays** (task #201): the speeds on offer, and which one the next file
//! gets. The plan is `.taskmaster/docs/playback-speed-plan.md`.

/// The speeds on offer, slowest first.
pub const SPEEDS: [f32; 10] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0];

/// The next speed up or down, or the same one at the end of the list.
pub fn step(speed: f32, faster: bool) -> f32 {
    let mut all = SPEEDS.iter().copied();
    let next = if faster {
        all.find(|s| *s > speed)
    } else {
        all.rev().find(|s| *s < speed)
    };
    next.unwrap_or(speed)
}

/// `1.5×`
pub fn label(speed: f32) -> String {
    format!("{speed}×")
}

/// The speed stays from one film or podcast to the next until it's changed, and is never saved. Every
/// song starts at normal speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speeds {
    /// For films and everything spoken.
    pub kept: f32,
    /// For the song that's playing.
    pub song: f32,
}

impl Default for Speeds {
    fn default() -> Self {
        Self {
            kept: 1.0,
            song: 1.0,
        }
    }
}

/// Whether a genre is one for podcasts and audiobooks, not for songs.
pub fn spoken_genre(genre: &str) -> bool {
    const SPOKEN: [&str; 7] = [
        "podcast",
        "audiobook",
        "audio book",
        "audio theatre",
        "speech",
        "spoken",
        "lecture",
    ];
    let genre = genre.to_lowercase();
    SPOKEN.iter().any(|s| genre.contains(s))
}

/// Whether a file's name says that it's an audiobook.
pub fn is_book(name: &str) -> bool {
    name.to_lowercase().ends_with(".m4b")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_go_through_the_list_and_stop_at_its_ends() {
        let mut speed = 0.5;
        for want in &SPEEDS[1..] {
            speed = step(speed, true);
            assert_eq!(speed, *want);
        }
        assert_eq!(step(speed, true), 4.0);
        for want in SPEEDS[..9].iter().rev() {
            speed = step(speed, false);
            assert_eq!(speed, *want);
        }
        assert_eq!(step(speed, false), 0.5);
        assert_eq!(step(1.1, true), 1.25);
        assert_eq!(step(1.1, false), 1.0);
    }

    #[test]
    fn labels_have_no_zeros_to_spare() {
        let all: Vec<_> = SPEEDS.iter().map(|s| label(*s)).collect();
        let want = "0.5× 0.75× 1× 1.25× 1.5× 1.75× 2× 2.5× 3× 4×";
        assert_eq!(all.join(" "), want);
    }

    #[test]
    fn podcasts_and_audiobooks_are_spoken() {
        assert!(spoken_genre("Podcast"));
        assert!(spoken_genre("Fiction, Audiobook"));
        assert!(!spoken_genre("Rock"));
        assert!(!spoken_genre(""));
        assert!(is_book("Book.M4B"));
        assert!(!is_book("a.m4a"));
    }
}
