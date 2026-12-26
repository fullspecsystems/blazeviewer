//! **Play Folder** (task #179, audio plan §8.5): when a song or recording has played to its end, the
//! next one in the folder starts. Which one is next, as a pure rule.
//!
//! The next audio item after the one on screen, in the order the person is going through the folder:
//! the random walk if their last step was a random one, the folder's order otherwise. Photos, films
//! and anything hidden are passed over (hidden items aren't in the deck at all), and it stops at the
//! end of the folder, or of the walk, rather than starting over: it's a playlist, not a slideshow.

use blaze_core::{Direction, Playlist};

/// The next audio item after the current one, or `None` at the end.
pub fn next_track(playlist: &Playlist, is_audio: impl Fn(usize) -> bool) -> Option<usize> {
    let here = playlist.current()?;
    if playlist.last_direction() == Direction::Random {
        let walk = playlist.shuffle();
        return (playlist.shuffle_pos() + 1..walk.len())
            .filter_map(|p| walk.at(p))
            .map(|i| i as usize)
            .find(|&i| i != here && is_audio(i));
    }
    (here + 1..playlist.len()).find(|&i| is_audio(i))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Songs at the even places, photos at the odd ones.
    fn even(i: usize) -> bool {
        i.is_multiple_of(2)
    }

    #[test]
    fn the_next_song_in_the_folder_passing_over_photos() {
        let list = Playlist::new(7, 1).with_cursor(2);
        assert_eq!(next_track(&list, even), Some(4));
        let list = Playlist::new(7, 1).with_cursor(3);
        assert_eq!(next_track(&list, even), Some(4), "from a photo, too");
    }

    #[test]
    fn it_stops_at_the_end_of_the_folder_even_where_browsing_wraps() {
        let list = Playlist::new(7, 1).with_cursor(6);
        assert!(list.wraps());
        assert_eq!(next_track(&list, even), None);
        let list = Playlist::new(7, 1).with_cursor(5);
        assert_eq!(next_track(&list, |i| i < 3), None, "no song after this one");
    }

    #[test]
    fn after_a_random_step_it_follows_the_walk() {
        let mut list = Playlist::new(40, 7);
        list.random_next();
        let walk = list.shuffle().clone();
        let pos = list.shuffle_pos();
        let want = (pos + 1..walk.len())
            .filter_map(|p| walk.at(p))
            .map(|i| i as usize)
            .find(|&i| even(i));
        assert!(want.is_some());
        assert_eq!(next_track(&list, even), want);
        // And none past the walk's end.
        let mut list = Playlist::new(5, 7);
        list.random_next();
        while list.shuffle_pos() < 4 {
            list.random_next();
        }
        assert_eq!(next_track(&list, |_| true), None);
    }

    #[test]
    fn nothing_in_an_empty_folder() {
        assert_eq!(next_track(&Playlist::new(0, 1), |_| true), None);
    }
}
