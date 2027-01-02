//! What a `.bin` is (tasks #420 and #421). The ending says nothing: most are data of some program. Some are a disc with files, sector by sector. And some are one karaoke song as
//! a CD drive reads it, with the music and the graphics together:
//!
//! - 75 sectors a second, 2,448 bytes each.
//! - First the sound, 2,352 bytes: 16 bits, two channels, 44,100 a second.
//! - Then 96 bytes of graphics, which are four packets of a `.cdg` file.
//!
//! Such a song is served as two files, a WAV and a `.cdg`, as if they had been packed together. Nothing is written anywhere.
//!
//! Whoever lists a folder looks once, on a worker. The answer is kept in memory for all who mustn't touch a disk.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use crate::{out_of_range, ItemSource, Revision};

const SECTOR: u64 = 2448;
const SOUND: u64 = 2352;
const GRAPHICS: u64 = SECTOR - SOUND;
const A_SECOND: u64 = 75;
/// A longer one is a whole disc, and not a song.
const LONGEST: u64 = 30 * 60 * A_SECOND * SECTOR;
/// A WAV's own beginning.
const HEADER: u64 = 44;

/// What's in a `.bin` that Blaze can show.
#[derive(Clone)]
pub enum RawBin {
    /// A disc with files, for [`crate::DiscImage`].
    Disc,
    /// A StuffIt archive inside MacBinary, which is how the classic Mac's files travelled: for [`crate::SitSource`]
    /// (task #423).
    StuffIt,
    Song(Arc<RawSong>),
}

type Known = HashMap<PathBuf, (Option<Revision>, Option<RawBin>)>;
/// In memory only, never written anywhere.
static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
const KNOWN_MAX: usize = 1 << 16;

fn is_bin(path: &Path) -> bool {
    let ending = path.extension().and_then(|e| e.to_str());
    ending.is_some_and(|e| e.eq_ignore_ascii_case("bin"))
}

impl RawBin {
    /// What this file is, if somebody has looked. Touches no disk.
    pub fn known(path: &Path) -> Option<Self> {
        Self::answer(path).flatten()
    }

    /// The same, and `None` only when nobody has looked. `Some(None)`: there's nothing in it for Blaze.
    pub(crate) fn answer(path: &Path) -> Option<Option<Self>> {
        if !is_bin(path) {
            return None;
        }
        let known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        Some(known.get(path)?.1.clone())
    }

    /// Look into the file, if it's a `.bin` and that hasn't been done. `is_karaoke` says whether these are graphics: it gets a song's from its beginning. For a worker, as it
    /// reads the disk. Mostly 16 bytes, and more only of a file whose size fits exactly.
    pub fn look(path: &Path, is_karaoke: impl Fn(&[u8]) -> bool) {
        if !is_bin(path) {
            return;
        }
        let now = Revision::at(path).ok();
        let lock = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((Some(then), _)) = lock().get(path) {
            if now.is_some_and(|now| then.holds(&now)) {
                return;
            }
        }
        let found = find(path, is_karaoke).ok().flatten();
        let mut known = lock();
        if known.len() >= KNOWN_MAX {
            known.clear();
        }
        known.insert(path.to_path_buf(), (now, found));
    }
}

fn find(path: &Path, is_karaoke: impl Fn(&[u8]) -> bool) -> io::Result<Option<RawBin>> {
    if crate::is_raw_disc(path) {
        return Ok(Some(RawBin::Disc));
    }
    // A Mac's file with its two forks in one, and an archive's first bytes where its data fork begins. Neither a disc
    // nor a song begins like that.
    let mut head = [0u8; 160];
    if File::open(path)?.read_exact(&mut head).is_ok() && blaze_sit::begins_as_archive(&head) {
        return Ok(Some(RawBin::StuffIt));
    }
    let size = std::fs::metadata(path)?.len();
    if size == 0 || size % SECTOR != 0 || size > LONGEST {
        return Ok(None);
    }
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let song = RawSong {
        path: path.to_path_buf(),
        sectors: size / SECTOR,
        sound: format!("{name}.wav"),
        graphics: format!("{name}.cdg"),
    };
    // Some begin with silence and an empty screen.
    const PIECE: u64 = 12 * A_SECOND * GRAPHICS;
    for piece in 0..5 {
        let graphics = song.graphics(piece * PIECE, PIECE)?;
        if is_karaoke(&graphics) {
            return Ok(Some(RawBin::Song(Arc::new(song))));
        }
    }
    Ok(None)
}

/// One karaoke song in such a file, as a source with one item: the sound. The graphics are beside it.
#[derive(Debug)]
pub struct RawSong {
    path: PathBuf,
    sectors: u64,
    sound: String,
    graphics: String,
}

impl RawSong {
    /// One of the two in every sector, the bytes `from..from + len` of all of it. Whatever is beyond the end is missing.
    fn half(&self, begins: u64, each: u64, from: u64, len: u64) -> io::Result<Vec<u8>> {
        /// How many sectors are read at once.
        const MANY: u64 = 256;
        let len = len.min((self.sectors * each).saturating_sub(from));
        let mut out = Vec::new();
        out.try_reserve_exact(len as usize)
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        let mut file = File::open(&self.path)?;
        let mut raw = vec![0; (MANY * SECTOR) as usize];
        let (mut sector, mut skip) = (from / each, (from % each) as usize);
        while (out.len() as u64) < len {
            let count = MANY.min(self.sectors - sector);
            let raw = &mut raw[..(count * SECTOR) as usize];
            file.seek(SeekFrom::Start(sector * SECTOR))?;
            file.read_exact(raw)?;
            for one in raw.chunks_exact(SECTOR as usize) {
                let half = &one[begins as usize..][..each as usize][skip..];
                let left = len as usize - out.len();
                out.extend_from_slice(&half[..half.len().min(left)]);
                skip = 0;
            }
            sector += count;
        }
        Ok(out)
    }

    fn graphics(&self, from: u64, len: u64) -> io::Result<Vec<u8>> {
        self.half(SOUND, GRAPHICS, from, len)
    }

    fn wav(&self, most: u64) -> io::Result<Vec<u8>> {
        let mut wav = self.header();
        wav.extend(self.half(0, SOUND, 0, most.saturating_sub(HEADER))?);
        wav.truncate(usize::try_from(most).unwrap_or(usize::MAX));
        Ok(wav)
    }

    fn header(&self) -> Vec<u8> {
        let sound = (self.sectors * SOUND) as u32; // of half an hour at most
        let mut h = Vec::with_capacity(HEADER as usize);
        h.extend(b"RIFF");
        h.extend((sound + 36).to_le_bytes());
        h.extend(b"WAVEfmt ");
        h.extend(16u32.to_le_bytes());
        h.extend([1, 0, 2, 0]); // plain samples, two channels
        h.extend(44_100u32.to_le_bytes());
        h.extend((44_100u32 * 4).to_le_bytes());
        h.extend([4, 0, 16, 0]);
        h.extend(b"data");
        h.extend(sound.to_le_bytes());
        h
    }

    fn beside(&self, name: &str, most: u64) -> io::Result<()> {
        match name == self.graphics {
            true if self.sectors * GRAPHICS > most => Err(crate::sidecar_too_large()),
            true => Ok(()),
            false => Err(io::ErrorKind::NotFound.into()),
        }
    }
}

impl ItemSource for RawSong {
    fn len(&self) -> usize {
        1
    }

    fn name(&self, _: usize) -> &str {
        &self.sound
    }

    fn container(&self) -> Option<&Path> {
        Some(&self.path)
    }

    fn size_hint(&self, _: usize) -> Option<u64> {
        Some(HEADER + self.sectors * SOUND)
    }

    fn bytes(&self, i: usize) -> io::Result<Vec<u8>> {
        if i > 0 {
            return Err(out_of_range());
        }
        self.wav(u64::MAX)
    }

    fn bytes_prefix(&self, _: usize, max: usize) -> io::Result<Vec<u8>> {
        self.wav(max as u64)
    }

    fn sibling_names(&self, _: usize) -> Vec<String> {
        vec![self.sound.clone(), self.graphics.clone()]
    }

    fn sibling_bytes(&self, _: usize, name: &str, most: u64) -> io::Result<Vec<u8>> {
        self.beside(name, most)?;
        self.graphics(0, u64::MAX)
    }

    fn sibling_start(&self, _: usize, name: &str, first: usize, _: u64) -> io::Result<Vec<u8>> {
        self.beside(name, u64::MAX)?;
        self.graphics(0, first as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{archive_kind, ArchiveKind, FsSource};

    /// Sectors whose sound and graphics count on.
    fn rip(sectors: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let (mut all, mut sound, mut graphics) = (Vec::new(), Vec::new(), Vec::new());
        for s in 0..sectors {
            let a: Vec<u8> = (0..2352).map(|i| (s * 7 + i) as u8).collect();
            let b: Vec<u8> = (0..96).map(|i| (s + i * 3) as u8).collect();
            all.extend([a.clone(), b.clone()].concat());
            sound.extend(a);
            graphics.extend(b);
        }
        (all, sound, graphics)
    }

    /// One file is a song with its graphics, and stays one file for everything else.
    #[test]
    fn a_rip_is_a_song_and_its_graphics() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Song.BIN");
        let (all, sound, graphics) = rip(1000);
        std::fs::write(&path, &all).unwrap();
        let folder = FsSource::new(vec![path.clone()]);
        assert!(folder.song_inside(0).is_none() && RawBin::known(&path).is_none());
        RawBin::look(&path, |g| g == &graphics[..g.len()] && !g.is_empty());
        let song = folder.song_inside(0).unwrap();
        assert_eq!(folder.path(0), Some(&*path));
        assert_eq!(song.name(0), "Song.wav");
        let wav = song.bytes(0).unwrap();
        assert_eq!((&wav[..4], &wav[8..16]), (&b"RIFF"[..], &b"WAVEfmt "[..]));
        assert_eq!(wav[40..44], (sound.len() as u32).to_le_bytes());
        assert!(wav[44..] == sound);
        assert_eq!(song.size_hint(0), Some(wav.len() as u64));
        for n in [0, 10, 44, 45, 5000, 700_000, wav.len(), wav.len() + 9] {
            assert!(
                song.bytes_prefix(0, n).unwrap() == wav[..n.min(wav.len())],
                "{n}"
            );
        }
        assert_eq!(song.sibling_names(0), ["Song.wav", "Song.cdg"]);
        assert!(song.sibling_bytes(0, "Song.cdg", 1 << 20).unwrap() == graphics);
        assert!(song.sibling_start(0, "Song.cdg", 100, 0).unwrap() == graphics[..100]);
        assert!(song.sibling_bytes(0, "Song.cdg", 100).is_err());
        assert!(song.sibling_bytes(0, "other.cdg", 1 << 20).is_err());
    }

    /// Most of them are something else, and stay a file that Blaze doesn't know.
    #[test]
    fn any_other_bin_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let asked = std::cell::Cell::new(0);
        let look = |path: &Path, yes| {
            RawBin::look(path, |_| {
                asked.set(asked.get() + 1);
                yes
            });
            RawBin::known(path)
        };
        assert!(look(&file("size.bin", &[1; 5000]), true).is_none());
        assert!(look(&file("empty.bin", b""), true).is_none());
        assert!(look(&file("song.dat", &rip(9).0), true).is_none());
        assert_eq!(asked.get(), 0, "and nobody had to read it");
        assert!(look(&file("data.bin", &rip(9).0), false).is_none());
        // A disc is an archive, but only this one.
        let mut disc = vec![0; 2352 * 20];
        disc[1..11].fill(255);
        disc[15] = 1;
        let disc = file("disc.bin", &disc);
        assert_eq!(archive_kind(&disc), None);
        assert!(matches!(look(&disc, false), Some(RawBin::Disc)));
        assert_eq!(archive_kind(&disc), Some(ArchiveKind::Disc));
        // And a Mac's archive in MacBinary is one, once somebody has looked.
        const WRAPPED: &[u8] = include_bytes!("../tests/fixtures/stuffit/wrapped.sit.bin");
        let wrapped = file("Notebook.bin", WRAPPED);
        assert_eq!(archive_kind(&wrapped), None);
        let before = asked.get();
        assert!(matches!(look(&wrapped, false), Some(RawBin::StuffIt)));
        assert_eq!(archive_kind(&wrapped), Some(ArchiveKind::StuffIt));
        assert_eq!(asked.get(), before, "nobody had to read it for graphics");
        let opened =
            crate::SitSource::open(&wrapped, |ending: &str| ending == "txt", None, 1 << 20)
                .unwrap();
        assert_eq!(opened.len(), 3);
    }
}
