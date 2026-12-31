//! Karaoke with graphics (task #418): the `.cdg` beside a song is its picture, and it moves with the music. The format is read, repaired and drawn by [`blaze_cdg`].
//!
//! The song is the item. What belongs to it is found by its name, as subtitles are, and read through the source, so it works the same in a folder and in an archive. Nothing here
//! touches a disk by itself or keeps anything on one.

use blaze_cdg::{Alpha, Command, Player, Song, PACKETS_PER_SECOND, RGBA_LEN};
use blaze_source::ItemSource;

/// A CD holds 80 minutes, which is 35 MB of graphics. Anything bigger is something else and isn't read.
const LARGEST: u64 = 40 << 20;

/// How far into a song its first picture may be, in seconds.
const OPENING: usize = 60;

/// The endings of the graphics. `.mcg` is CAVS's packed form of the same.
const ENDINGS: [&str; 2] = ["cdg", "mcg"];

/// Whether a file with this name holds karaoke graphics.
pub fn is_graphics(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    ENDINGS.iter().any(|e| ending.eq_ignore_ascii_case(e))
}

/// Which of these files has the graphics of the song `name`: the same name but for the ending, whatever the capitals. Exactly the same comes first.
fn graphics_of<'a>(name: &str, beside: &'a [String]) -> Option<&'a str> {
    let stem = |n: &str| n.rsplit_once('.').map(|(s, _)| s.to_string());
    let song = stem(name)?;
    let same = |n: &&String| {
        is_graphics(n) && stem(n).is_some_and(|s| s.to_lowercase() == song.to_lowercase())
    };
    let all = beside.iter().filter(same);
    all.min_by_key(|n| (stem(n).as_ref() != Some(&song), n.as_str()))
        .map(String::as_str)
}

/// The graphics that belong to a song, repaired where the disc's own parity allows it. For a worker: it reads the file. `None`: there are none, or it's something else that only has
/// such a name.
pub fn read(source: &dyn ItemSource, item: usize) -> Option<Song> {
    let name = source.name(item);
    let bytes = match source.path(item) {
        // In a folder the names are tried. Listing it for every song would cost far more, with ten thousand of them on a server.
        Some(_) => {
            let stem = name.rsplit_once('.')?.0;
            let endings = ENDINGS
                .iter()
                .flat_map(|e| [e.to_string(), e.to_uppercase()]);
            let names = endings.map(|e| format!("{stem}.{e}"));
            names
                .filter_map(|n| source.sibling_bytes(item, &n, LARGEST).ok())
                .next()?
        }
        None => {
            let beside = source.sibling_names(item);
            let graphics = graphics_of(name, &beside)?;
            source.sibling_bytes(item, graphics, LARGEST).ok()?
        }
    };
    song(&bytes)
}

/// `None` for bytes that aren't karaoke graphics. The crate takes any and skips what it can't read.
fn song(bytes: &[u8]) -> Option<Song> {
    let song = Song::from_bytes(bytes);
    let graphics = song.report().graphics;
    let commands = song
        .packets()
        .iter()
        .filter(|p| Command::parse(p).is_some());
    (graphics > 0 && commands.count() * 2 > graphics).then_some(song)
}

/// The picture at this moment, 300 by 216, with 4 bytes for each point.
pub fn draw(player: &Player) -> Vec<u8> {
    let mut rgba = vec![0; RGBA_LEN];
    player.screen().render(&mut rgba, Alpha::Opaque);
    rgba
}

/// Goes to the title, or whatever a song shows first, and stays there. At the very beginning the screen is empty.
///
/// Rach's rule, found with real songs: the fullest picture before most of it is wiped away for the words. The crate will have this itself, refined, and then it goes from here.
pub fn go_to_first_picture(player: &mut Player) {
    const LEAST: f32 = 0.03;
    const WIPED: f32 = 0.35;
    let (mut best, mut at) = (0.0, 0);
    for half in 1..=2 * OPENING {
        let here = half * PACKETS_PER_SECOND / 2;
        player.seek(here);
        let full = how_full(&draw(player));
        if best > LEAST && full < best * WIPED {
            break;
        }
        if full > best {
            (best, at) = (full, here);
        }
    }
    player.seek(at);
}

/// How much of the picture isn't in its commonest colour, from 0 to 1.
fn how_full(rgba: &[u8]) -> f32 {
    let mut colors = std::collections::HashMap::<&[u8], usize>::new();
    let points = rgba.chunks_exact(4);
    points.for_each(|p| *colors.entry(p).or_default() += 1);
    let commonest = colors.values().max().copied().unwrap_or_default();
    1.0 - commonest as f32 / (rgba.len() / 4) as f32
}

#[cfg(test)]
#[path = "karaoke_tests.rs"]
pub(crate) mod tests;
