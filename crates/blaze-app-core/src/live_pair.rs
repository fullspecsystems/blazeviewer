//! Which movie belongs to a Live Photo, for commands that change files.
//!
//! Showing a photo pairs it with a movie by name alone, which is fast and harmless. Deleting is
//! neither: `IMG_1234.JPG` from a camera can sit beside an unrelated `IMG_1234.MOV` from a phone.
//! So here the two must carry the same identifier, which an iPhone writes into both.

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

use crate::file_stamp::FileStamp;
use crate::video::companion_key;

/// A Live Photo's movie is about three seconds, a few megabytes. Don't read a film to find out.
const MAX_MOVIE_BYTES: u64 = 64 << 20;
const IDENTIFIER_KEY: &[u8] = b"com.apple.quicktime.content.identifier";
/// An identifier's length: `8-4-4-4-12` hexadecimal digits.
const IDENTIFIER_LEN: usize = 36;

/// A photo's identifier is among its camera details, which come first.
const STILL_HEAD: u64 = 512 << 10;
/// More than a phone's photo. Reading a larger file takes too long while someone waits.
const MAX_STILL_BYTES: u64 = 32 << 20;

/// The file that's deleted together with this one: a Live Photo's movie, or a song's karaoke graphics (JD, 2026-12-31). Deleting that one by itself leaves this one.
pub fn other_half(path: &Path) -> Option<(PathBuf, Option<FileStamp>)> {
    live_photo_movie(path).or_else(|| crate::karaoke::graphics_with(path))
}

/// The movie that is part of the Live Photo `still`, if the two files say they belong together,
/// stamped before it was read. This runs while the person waits, perhaps for a slow share, so it
/// reads the parts that hold the identifier and rarely more.
pub fn live_photo_movie(still: &Path) -> Option<(PathBuf, Option<FileStamp>)> {
    let movie = movie_beside(still)?;
    let stamp = FileStamp::of(&movie);
    let details = movie_details(&movie).ok()?;
    let id = movie_identifier(&details)?;
    // Another photo with the same claim, such as a JPEG made from the HEIC, still needs it.
    let ours = has_identifier(still, id).ok()? && !another_may_have_it(still, id);
    ours.then_some((movie, stamp))
}

fn has_identifier(still: &Path, id: &[u8]) -> std::io::Result<bool> {
    let mut file = std::fs::File::open(still)?;
    let mut bytes = Vec::new();
    file.by_ref().take(STILL_HEAD).read_to_end(&mut bytes)?;
    if find(&bytes, id).is_none() {
        file.take(MAX_STILL_BYTES).read_to_end(&mut bytes)?;
    }
    Ok(find(&bytes, id).is_some())
}

/// Whether another photo of the same name could carry `id` too, by the rule that pairs names
/// when a folder is scanned. Anything we can't look at, or not quickly, could.
fn another_may_have_it(still: &Path, id: &[u8]) -> bool {
    let folder = still.parent().map(std::fs::read_dir);
    let (Some(key), Some(Ok(mut entries))) = (companion_key(still), folder) else {
        return true;
    };
    entries.any(|entry| {
        let Ok(other) = entry.map(|e| e.path()) else {
            return true;
        };
        // A HEIC is one even in a build that can't open it.
        let a_photo = can_be_live(&other)
            || other
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(blaze_decode::is_supported_extension);
        if !a_photo
            || other.file_name() == still.file_name()
            || companion_key(&other).as_ref() != Some(&key)
        {
            return false;
        }
        // Not a link or a pipe, which could lead anywhere or never end.
        let readable = std::fs::symlink_metadata(&other)
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_STILL_BYTES);
        !readable || has_identifier(&other, id).unwrap_or(true)
    })
}

fn can_be_live(still: &Path) -> bool {
    still.extension().is_some_and(|ext| {
        ["heic", "heif", "jpg", "jpeg"]
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e))
    })
}

/// A movie's `moov` box, which holds everything but the pictures and the sound. The whole file
/// when it isn't built that way.
fn movie_details(movie: &Path) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(movie)?;
    let len = file.metadata()?.len();
    if len > MAX_MOVIE_BYTES {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    let mut at = 0;
    while at + 8 <= len {
        let mut head = [0; 16];
        file.seek(SeekFrom::Start(at))?;
        let got = file.by_ref().take(16).read(&mut head)?;
        let short = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let size = match short {
            0 => len - at, // to the end of the file
            1 if got == 16 => u64::from_be_bytes(head[8..].try_into().expect("8 bytes")),
            size => size.into(),
        };
        if size < 8 || size > len - at {
            break;
        }
        if &head[4..8] == b"moov" {
            let mut moov = vec![0; size as usize]; // no more than the file, so 64 MB
            file.seek(SeekFrom::Start(at))?;
            file.read_exact(&mut moov)?;
            return Ok(moov);
        }
        at += size;
    }
    std::fs::read(movie)
}

fn movie_beside(still: &Path) -> Option<PathBuf> {
    if !can_be_live(still) {
        return None;
    }
    let movie = ["MOV", "mov"]
        .map(|ext| still.with_extension(ext))
        .into_iter()
        .find(|movie| movie.is_file())?;
    // Mac and Windows disks find `IMG_1.mov` as `IMG_1.MOV`. Undo gives the file back the name
    // used here, so it has to be the real one.
    let real = std::fs::canonicalize(&movie).ok();
    let name = real.as_deref().and_then(Path::file_name);
    match name.filter(|name| {
        movie
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    }) {
        Some(name) => Some(still.with_file_name(name)),
        None => Some(movie),
    }
}

/// The identifier in a movie's metadata. The key's name comes first and its value later, both
/// near the end of the file or in the header, so look from the last mention on.
fn movie_identifier(movie: &[u8]) -> Option<&[u8]> {
    let mut found = None;
    let mut from = 0;
    while let Some(at) = find(&movie[from..], IDENTIFIER_KEY) {
        let key_end = from + at + IDENTIFIER_KEY.len();
        let mut after = movie[key_end..].windows(IDENTIFIER_LEN);
        // None after this mention means none after a later one. Otherwise go on from the one
        // found, so that each byte is looked at once however often the key is mentioned.
        let Some(skipped) = after.position(is_identifier) else {
            break;
        };
        let start = key_end + skipped;
        found = Some(&movie[start..start + IDENTIFIER_LEN]);
        from = start + IDENTIFIER_LEN;
    }
    found
}

fn is_identifier(text: &[u8]) -> bool {
    text.iter().enumerate().all(|(i, b)| match i {
        8 | 13 | 18 | 23 => *b == b'-',
        _ => b.is_ascii_digit() || (b'A'..=b'F').contains(b),
    })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let first = needle.first()?;
    let mut from = 0;
    loop {
        from += haystack.get(from..)?.iter().position(|b| b == first)?;
        if haystack[from..].starts_with(needle) {
            return Some(from);
        }
        from += 1;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const ID: &str = "01234567-89AB-CDEF-0123-456789ABCDEF";

    /// However often a movie mentions the key, each byte is read once.
    #[test]
    fn a_movie_full_of_the_key_takes_no_longer() {
        let many = IDENTIFIER_KEY.repeat(200_000);
        let started = std::time::Instant::now();
        assert_eq!(movie_identifier(&many), None);
        let last = [many.as_slice(), b" ", ID.as_bytes(), b" tail"].concat();
        assert_eq!(movie_identifier(&last), Some(ID.as_bytes()));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        // Of several, the last one after a mention counts, as before.
        let other = "FFFFFFFF-89AB-CDEF-0123-456789ABCDEF";
        let key = std::str::from_utf8(IDENTIFIER_KEY).unwrap();
        let two = format!("{key} {other} {key} {ID}");
        assert_eq!(movie_identifier(two.as_bytes()), Some(ID.as_bytes()));
    }

    /// The parts of a still and a movie that say they are one Live Photo.
    pub(crate) fn pair(id: &str) -> (Vec<u8>, Vec<u8>) {
        let still = [
            b"\xFF\xD8 Apple iOS\0 ".as_slice(),
            id.as_bytes(),
            b" pixels",
        ]
        .concat();
        let movie = [
            b"ftypqt  frames ",
            IDENTIFIER_KEY,
            b"\0\0data\0",
            id.as_bytes(),
            b"end",
        ];
        (still, movie.concat())
    }

    #[test]
    fn only_a_movie_with_the_stills_identifier_is_its_movie() {
        let dir = std::env::temp_dir().join(format!("blaze_live_pair_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (still, movie) = pair(ID);
        let (_, other) = pair("FFFFFFFF-89AB-CDEF-0123-456789ABCDEF");
        let photo = dir.join("IMG_1.JPG");
        let mov = dir.join("IMG_1.MOV");
        std::fs::write(&photo, &still).unwrap();
        assert_eq!(live_photo_movie(&photo), None, "no movie");
        for (bytes, is_its_movie) in [(movie, true), (other, false), (b"a film".to_vec(), false)] {
            std::fs::write(&mov, bytes).unwrap();
            assert_eq!(live_photo_movie(&photo).is_some(), is_its_movie);
        }
        // As a real one is built: pictures and sound first, and the details last. An identifier
        // among the pictures is not the movie's own.
        let boxed = |kind: &[u8; 4], body: &[u8]| {
            let size = (body.len() as u32 + 8).to_be_bytes();
            [&size, kind.as_slice(), body].concat()
        };
        let (_, details) = pair(ID);
        let film = |pictures: &[u8], details: &[u8]| {
            [boxed(b"mdat", pictures), boxed(b"moov", details)].concat()
        };
        std::fs::write(&mov, film(&[7; 100_000], &details)).unwrap();
        assert!(live_photo_movie(&photo).is_some());
        assert!(
            movie_details(&mov).unwrap().len() < 1000,
            "only the details"
        );
        std::fs::write(&mov, film(&details, b"nothing")).unwrap();
        assert_eq!(live_photo_movie(&photo), None);
        // Another photo made from the same one keeps the movie, whichever goes first. The last of
        // them takes it, and one that only shares the name doesn't count.
        std::fs::write(&mov, film(b"", &details)).unwrap();
        let heic = dir.join("img_1.HEIC");
        for (other, goes) in [(pair(ID).0, false), (b"another photo".to_vec(), true)] {
            std::fs::write(&heic, other).unwrap();
            assert_eq!(live_photo_movie(&photo).is_some(), goes);
        }
        std::fs::remove_file(&heic).unwrap();
        let claims = |name: &str| {
            let other = dir.join(name);
            std::fs::write(&other, pair(ID).0).unwrap();
            let kept = live_photo_movie(&photo).is_none();
            std::fs::remove_file(&other).unwrap();
            kept
        };
        assert!(claims("IMG_1.jfif") && claims("img_1.png"));
        assert!(!claims("IMG_1.xmp") && !claims("IMG_10.HEIC"));
        // Names pair as they do in a scan, whatever the alphabet.
        for ext in ["JPG", "MOV"] {
            let from = dir.join("IMG_1").with_extension(ext);
            std::fs::copy(from, dir.join("\u{c9}t\u{e9}").with_extension(ext)).unwrap();
        }
        let summer = dir.join("\u{c9}t\u{e9}.JPG");
        assert!(live_photo_movie(&summer).is_some());
        std::fs::write(dir.join("\u{e9}t\u{e9}.heic"), pair(ID).0).unwrap();
        assert_eq!(live_photo_movie(&summer), None);
        // What we can't read in a moment might need the movie: a file of 1 GB, and a pipe that
        // nobody writes to.
        let huge = std::fs::File::create(&heic).unwrap();
        huge.set_len(1 << 30).unwrap();
        assert_eq!(live_photo_movie(&photo), None);
        std::fs::remove_file(&heic).unwrap();
        #[cfg(unix)]
        {
            let made = std::process::Command::new("mkfifo").arg(&heic).status();
            assert!(made.unwrap().success());
            let (tx, rx) = std::sync::mpsc::channel();
            let photo = photo.clone();
            std::thread::spawn(move || tx.send(live_photo_movie(&photo)));
            let answer = rx.recv_timeout(std::time::Duration::from_secs(10));
            assert_eq!(answer.expect("doesn't wait"), None);
            std::fs::remove_file(&heic).unwrap();
        }
        // A photo with a lot in front of its camera details.
        std::fs::write(&mov, film(b"", &details)).unwrap();
        let padded = [vec![0; 600 << 10], pair(ID).0].concat();
        std::fs::write(&photo, padded).unwrap();
        assert!(live_photo_movie(&photo).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A disk that ignores case answers to either spelling. The real one has to come back.
    #[test]
    fn the_movie_keeps_its_own_spelling() {
        let dir = std::env::temp_dir().join(format!("blaze_live_case_{}", std::process::id()));
        for name in ["IMG_1.mov", "IMG_1.MOV"] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let photo = dir.join("IMG_1.JPG");
            std::fs::write(&photo, b"").unwrap();
            std::fs::write(dir.join(name), b"").unwrap();
            assert_eq!(movie_beside(&photo), Some(dir.join(name)));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `PB_LIVE_PAIRS=<folder of real Live Photos>`; read only.
    #[test]
    #[ignore = "set PB_LIVE_PAIRS to a folder of Live Photos"]
    fn real_pairs_are_recognized() {
        let dir = std::env::var_os("PB_LIVE_PAIRS").expect("PB_LIVE_PAIRS");
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if movie_beside(&path).is_some() {
                let t = std::time::Instant::now();
                let movie = live_photo_movie(&path);
                println!(
                    "{:?} {:?} in {:?}",
                    path.file_name(),
                    movie.is_some(),
                    t.elapsed()
                );
                assert!(movie.is_some());
            }
        }
    }
}
