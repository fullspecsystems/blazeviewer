//! Karaoke with graphics (task #418): the `.cdg` beside a song is its picture, and it moves with the music. The format is read, repaired and drawn by [`blaze_cdg`].
//!
//! The song is the item. What belongs to it is found by its name, as subtitles are, and read through the source, so it works the same in a folder and in an archive. Nothing here
//! touches a disk by itself or keeps anything on one.

use blaze_cdg::{
    Alpha, Command, Player, Song, HEIGHT, PACKETS_PER_SECOND, PACKET_LEN, RGBA_LEN, WIDTH,
};
use blaze_decode::{ColorTransform, DecodedImage, PixelFormat};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use crate::song_file::SongFile;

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

/// The graphics that belong to a song, repaired where the disc's own parity allows it: all of them, or only so many seconds from the beginning. For a worker, as it reads the file.
/// `None`: there are none, or it's something else that only has such a name.
pub fn read(file: SongFile<'_>, seconds: Option<usize>) -> Option<Song> {
    let get = |name: &str| match seconds {
        Some(s) => file.sibling_start(name, s * PACKETS_PER_SECOND * PACKET_LEN, LARGEST),
        None => file.sibling(name, LARGEST),
    };
    let name = file.name();
    let bytes = if file.path().is_some() {
        // In a folder the names are tried. Listing it for every song would cost far more, with ten thousand of them on a server.
        let stem = name.rsplit_once('.')?.0;
        let endings = ENDINGS.iter();
        let endings = endings.flat_map(|e| [e.to_string(), e.to_uppercase()]);
        endings
            .map(|e| format!("{stem}.{e}"))
            .find_map(|n| get(&n))?
    } else {
        get(graphics_of(name, &file.siblings())?)?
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

/// How much bigger it's drawn for the window. The renderer smooths what it enlarges, and these are square points that should stay sharp.
const BIGGER: usize = 4;

/// The size for the window.
pub const SIZE: (u32, u32) = ((WIDTH * BIGGER) as u32, (HEIGHT * BIGGER) as u32);

/// The picture for the window, each point as a square of [`BIGGER`].
pub fn draw_for_window(player: &Player) -> Vec<u8> {
    let small = draw(player);
    let mut big = Vec::with_capacity(small.len() * BIGGER * BIGGER);
    for line in small.chunks_exact(WIDTH * 4) {
        let from = big.len();
        for point in line.chunks_exact(4) {
            (0..BIGGER).for_each(|_| big.extend_from_slice(point));
        }
        let to = big.len();
        (1..BIGGER).for_each(|_| big.extend_from_within(from..to));
    }
    big
}

/// What a song with graphics shows before it plays, and in thumbnails. It only reads the beginning.
pub fn still(file: SongFile<'_>, codec: &'static str, for_window: bool) -> Option<DecodedImage> {
    let mut player = Player::new(read(file, Some(OPENING))?);
    go_to_first_picture(&mut player);
    let (pixels, (width, height)) = match for_window {
        true => (draw_for_window(&player), SIZE),
        false => (draw(&player), (WIDTH as u32, HEIGHT as u32)),
    };
    Some(DecodedImage {
        width,
        height,
        orig_width: WIDTH as u32,
        orig_height: HEIGHT as u32,
        codec,
        format: PixelFormat::Rgba8,
        pixels,
        is_preview: false,
        color: ColorTransform::srgb(),
        peak: 1.0,
        animated: None,
        pages: None,
        model: None,
        recovered: None,
        taken: None,
        facts: None,
        song: None,
        karaoke: true,
    })
}

/// The graphics while their song plays. They come along to wherever it is.
#[derive(Default)]
pub struct Karaoke {
    opening: Option<Receiver<Player>>,
    player: Option<Player>,
    /// Something has been drawn. Until then the title stays up instead of the empty screen that a song begins with.
    begun: bool,
}

impl std::fmt::Debug for Karaoke {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Karaoke")
    }
}

impl Karaoke {
    /// Read them on a thread. `song` gives them.
    pub fn open(song: impl FnOnce() -> Option<Song> + Send + 'static) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Some(song) = song() {
                let _ = tx.send(Player::new(song));
            }
        });
        Karaoke {
            opening: Some(rx),
            ..Default::default()
        }
    }

    pub fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    /// Come to where the song is. The picture for the window, if it's another one. `again`: whatever was drawn is gone.
    pub fn follow(&mut self, at: Duration, again: bool) -> Option<Vec<u8>> {
        match self.opening.as_ref().map(Receiver::try_recv) {
            Some(Ok(player)) => (self.player, self.opening) = (Some(player), None),
            Some(Err(TryRecvError::Disconnected)) => self.opening = None,
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        let player = self.player.as_mut()?;
        let first = !self.begun;
        let changed = player.seek_seconds(at.as_secs_f64());
        if !changed && !again && !first {
            return None;
        }
        self.begun |= how_full(&draw(player)) > 0.0;
        self.begun.then(|| draw_for_window(player))
    }

    /// How long nothing changes from there on, in the song's own time. `None`: not before it ends.
    pub fn next_change(&self, at: Duration) -> Option<Duration> {
        let packets = self.player.as_ref()?.song().packets();
        let from = (at.as_secs_f64() * PACKETS_PER_SECOND as f64) as usize;
        let ahead = packets.get(from..)?.iter();
        let next = ahead.take_while(|p| Command::parse(p).is_none()).count();
        (from + next < packets.len())
            .then(|| Duration::from_secs_f64((next + 1) as f64 / PACKETS_PER_SECOND as f64))
    }
}

#[cfg(test)]
#[path = "karaoke_tests.rs"]
pub(crate) mod tests;
