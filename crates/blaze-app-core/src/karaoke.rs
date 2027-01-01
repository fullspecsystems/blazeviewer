//! Karaoke with graphics (task #418): the `.cdg` beside a song is its picture, and it moves with the music. The format is read, repaired and drawn by [`blaze_cdg`].
//!
//! The song is the item. What belongs to it is found by its name, as subtitles are, and read through the source, so it works the same in a folder and in an archive. Nothing here
//! touches a disk by itself or keeps anything on one.

use blaze_cdg::{
    Alpha, Command, Player, Song, HEIGHT, PACKETS_PER_SECOND, PACKET_LEN, RGBA_LEN, WIDTH,
};
use blaze_decode::{ColorTransform, DecodedImage, PixelFormat};
use blaze_source::Listed;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use crate::file_stamp::FileStamp;
use crate::panels::DetailRow;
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

/// Which of these files has the graphics of the song `name`: the same name but for the ending, whatever the capitals. Exactly the same comes first. One song and one
/// file with graphics belong together whatever they're called.
pub fn graphics_of<'a>(name: &str, beside: &'a [String]) -> Option<&'a str> {
    let stem = |n: &str| n.rsplit_once('.').map(|(s, _)| s.to_string());
    let song = stem(name)?;
    let same = |n: &&String| {
        is_graphics(n) && stem(n).is_some_and(|s| s.to_lowercase() == song.to_lowercase())
    };
    let all = beside.iter().filter(same);
    let named = all.min_by_key(|n| (stem(n).as_ref() != Some(&song), n.as_str()));
    let only = || {
        let mut graphics = beside.iter().filter(|n| is_graphics(n));
        let one = graphics.next().filter(|_| graphics.next().is_none())?;
        let another = beside.iter().any(|n| is_song(n) && n != name);
        (!another).then_some(one)
    };
    named.or_else(only).map(String::as_str)
}

/// Whether a file with this name is a song, and not only its graphics.
pub fn is_song(name: &str) -> bool {
    crate::audio::container_of(name).is_some() && !is_graphics(name)
}

/// What plays with graphics that have no song: a WAV as long as they are, with nothing to hear. The player's clock moves them, as with any other.
pub fn silence(song: &Song) -> Vec<u8> {
    const A_SECOND: usize = 8000; // one byte each
    let count = song.packets().len() * A_SECOND / PACKETS_PER_SECOND;
    let mut wav = Vec::with_capacity(44 + count);
    wav.extend(b"RIFF");
    wav.extend((count as u32 + 36).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]); // plain samples, one channel
    wav.extend((A_SECOND as u32).to_le_bytes());
    wav.extend((A_SECOND as u32).to_le_bytes());
    wav.extend([1, 0, 8, 0]);
    wav.extend(b"data");
    wav.extend((count as u32).to_le_bytes());
    wav.resize(44 + count, 128); // the middle, for bytes
    wav
}

/// How long the graphics are.
pub fn length(song: &Song) -> Duration {
    Duration::from_secs_f64(song.packets().len() as f64 / PACKETS_PER_SECOND as f64)
}

/// What Details say about a song's graphics: whether the disc they were read from was damaged, and what became of that. It counts packets, which are small pieces of the picture
/// and no places on the disc: one scratch damages many (Rach, who wrote the reader). What takes longer to put right is counted as well, as that's what's on screen while it plays.
pub fn details(song: &Song) -> Vec<DetailRow> {
    /// The worst one there was took 2.6 s.
    const LONGEST: Duration = Duration::from_secs(5);
    let began = std::time::Instant::now();
    let better = song.restored(|| began.elapsed() > LONGEST);
    let report = better.as_ref().unwrap_or(song).report();
    let repaired = report.repaired + report.restored;
    let damaged = repaired + report.lost;
    let number = crate::words::number;
    let condition = match (damaged, report.lost) {
        _ if report.parity != blaze_cdg::Parity::Present => "Can't be checked for damage".into(),
        (0, _) => "No damage found".into(),
        (1, 0) => "1 damaged piece, repaired".into(),
        (n, 0) => format!("{} damaged pieces, all repaired", number(n)),
        (1, _) => "1 damaged piece, not repaired".into(),
        (n, _) => format!(
            "{} of {} damaged pieces repaired",
            number(repaired),
            number(n)
        ),
    };
    let pair = |label: &str, value: String| DetailRow::Pair {
        label: label.into(),
        value,
    };
    vec![
        DetailRow::Span {
            text: "Karaoke".into(),
            bold: true,
        },
        pair("Graphics", "CD+G".into()),
        pair("Condition", condition),
    ]
}

/// The song that these graphics on disk belong to: a file beside them with the same name. Asks the disk.
pub fn song_with(graphics: &Path) -> Option<PathBuf> {
    let ending = |e: &str| graphics.with_extension(e);
    let all = crate::audio::extensions().filter(|e| !is_graphics(&format!(".{e}")));
    all.flat_map(|e| [ending(e), ending(&e.to_uppercase())])
        .find(|p| p.is_file())
}

/// The graphics on disk that only this song has. They go with it when it's deleted, as a Live Photo's movie does. Not when another song has the same name, as it needs them, too,
/// and not a file that's only called like that. Reads the disk.
pub fn graphics_with(song: &Path) -> Option<(PathBuf, Option<FileStamp>)> {
    let name = song.file_name()?.to_str()?;
    if !is_song(name) {
        return None;
    }
    let endings = ENDINGS.iter();
    let endings = endings.flat_map(|e| [e.to_string(), e.to_uppercase()]);
    let mut there = endings
        .map(|e| song.with_extension(e))
        .filter(|p| p.is_file());
    let graphics = there.next()?;
    let stamp = FileStamp::of(&graphics);
    let source = blaze_source::FsSource::new(vec![graphics.clone()]);
    read(SongFile::new(&source, 0), Some(OPENING))?;
    let key = crate::video::companion_key(song)?;
    let mut beside = std::fs::read_dir(song.parent()?).ok()?;
    let needed = beside.any(|other| {
        let Ok(other) = other.map(|o| o.path()) else {
            return true; // it can't be told
        };
        let is_one = other
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(is_song);
        is_one
            && other.file_name() != song.file_name()
            && crate::video::companion_key(&other).as_ref() == Some(&key)
    });
    (!needed).then_some((graphics, stamp))
}

/// Looks into a `.bin` whether it's a raw karaoke song, a disc with files, or scene art. For whoever lists a folder, on a worker. Nothing is downloaded for it.
pub fn look_into_bin(path: &Path) {
    let bin = path.extension().and_then(|e| e.to_str());
    if !bin.is_some_and(|e| e.eq_ignore_ascii_case("bin"))
        || crate::browse_counts::only_in_the_cloud(path)
    {
        return;
    }
    // The disc's own parity tells graphics from anything else.
    blaze_source::RawBin::look(path, |bytes| {
        let present = |s: &Song| s.report().parity == blaze_cdg::Parity::Present;
        crate::audio::enabled() && song(bytes).as_ref().is_some_and(present)
    });
    // Neither a song nor a disc: it may be a picture for a text screen (task #173).
    if blaze_source::RawBin::known(path).is_none() {
        crate::scene_art::look_into_bin(path);
    }
}

/// Whether a file with this name may be a karaoke song in a ZIP of its own. Comics are ZIPs as well (`.cbz`), but not of songs.
pub fn may_be_packed(name: &str) -> bool {
    crate::audio::enabled() && is_zip(name)
}

pub(crate) fn is_zip(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    ending.eq_ignore_ascii_case("zip")
}

/// Which of the files in a ZIP is the song, if the ZIP is one karaoke song and nothing else that plays: one file with graphics and its song, whatever else is in there.
/// With two or more it's a collection.
pub fn packed(files: &[Listed]) -> Option<usize> {
    let mut graphics = files.iter().filter(|f| is_graphics(&f.name));
    let graphics = graphics.next().filter(|_| graphics.next().is_none())?;
    let dir = |f: &Listed| f.name.rsplit_once('/').map(|(d, _)| d.to_string());
    let beside: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
    let its = |f: &&(usize, &Listed)| {
        let same = graphics_of(&f.1.name, &beside) == Some(&graphics.name);
        same && dir(f.1) == dir(graphics) && !f.1.encrypted && !graphics.encrypted
    };
    let songs: Vec<(usize, &Listed)> = files
        .iter()
        .enumerate()
        .filter(|f| is_song(&f.1.name))
        .collect();
    let mut its = songs.iter().filter(its);
    let one = its.next().filter(|_| its.next().is_none())?;
    Some(one.0)
}

/// The graphics that belong to a song, repaired where the disc's own parity allows it: all of them, or only so many seconds from the beginning. For a worker, as it reads the file.
/// `None`: there are none, or it's something else that only has such a name.
pub fn read(file: SongFile<'_>, seconds: Option<usize>) -> Option<Song> {
    let get = |name: &str| match seconds {
        Some(s) => file.sibling_start(name, s * PACKETS_PER_SECOND * PACKET_LEN, LARGEST),
        None => file.sibling(name, LARGEST),
    };
    let name = file.name();
    let bytes = if file.is_graphics() {
        file.read(
            seconds.map(|s| s * PACKETS_PER_SECOND * PACKET_LEN),
            LARGEST,
        )?
    } else if file.path().is_some() {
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
    let song = read(file, Some(OPENING))?;
    let title = song.title_seconds();
    let mut player = Player::new(song);
    player.seek_seconds(title);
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
    /// First the song as it is, and then a better one, if there was damage that takes longer to put right.
    coming: Option<Receiver<Player>>,
    player: Option<Player>,
    /// Something has been drawn. Until then the title stays up instead of the empty screen that a song begins with.
    begun: bool,
    /// Somebody has gone on, so nobody needs the better one.
    left: Arc<AtomicBool>,
}

impl Drop for Karaoke {
    fn drop(&mut self) {
        self.left.store(true, Ordering::Relaxed);
    }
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
        let left = Arc::<AtomicBool>::default();
        let gone = left.clone();
        std::thread::spawn(move || {
            let Some(song) = song() else {
                return;
            };
            if tx.send(Player::new(song.clone())).is_err() {
                return;
            }
            if let Some(better) = song.restored(|| gone.load(Ordering::Relaxed)) {
                let _ = tx.send(Player::new(better));
            }
        });
        Karaoke {
            coming: Some(rx),
            player: None,
            begun: false,
            left,
        }
    }

    /// Whether there's nothing yet.
    pub fn is_opening(&self) -> bool {
        self.coming.is_some() && self.player.is_none()
    }

    /// Whether a better one may still come.
    pub fn may_get_better(&self) -> bool {
        self.coming.is_some()
    }

    /// Come to where the song is. The picture for the window, if it's another one. `again`: whatever was drawn is gone.
    pub fn follow(&mut self, at: Duration, again: bool) -> Option<Vec<u8>> {
        let mut again = again;
        match self.coming.as_ref().map(Receiver::try_recv) {
            Some(Ok(player)) => (self.player, again) = (Some(player), true),
            Some(Err(TryRecvError::Disconnected)) => self.coming = None,
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        let player = self.player.as_mut()?;
        let changed = player.seek_seconds(at.as_secs_f64());
        if !changed && !again {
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
