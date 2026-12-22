//! Which movie belongs to a Live Photo, for commands that change files.
//!
//! Showing a photo pairs it with a movie by name alone, which is fast and harmless. Deleting is
//! neither: `IMG_1234.JPG` from a camera can sit beside an unrelated `IMG_1234.MOV` from a phone.
//! So here the two must carry the same identifier, which an iPhone writes into both.

use std::path::{Path, PathBuf};

/// A Live Photo's movie is about three seconds, a few megabytes. Don't read a film to find out.
const MAX_MOVIE_BYTES: u64 = 64 << 20;
const IDENTIFIER_KEY: &[u8] = b"com.apple.quicktime.content.identifier";
/// An identifier's length: `8-4-4-4-12` hexadecimal digits.
const IDENTIFIER_LEN: usize = 36;

/// The movie that is part of the Live Photo `still`, if the two files say they belong together.
pub fn live_photo_movie(still: &Path) -> Option<PathBuf> {
    let movie = movie_beside(still)?;
    if std::fs::metadata(&movie).ok()?.len() > MAX_MOVIE_BYTES {
        return None;
    }
    let bytes = std::fs::read(&movie).ok()?;
    let id = movie_identifier(&bytes)?;
    let still = std::fs::read(still).ok()?;
    find(&still, id).is_some().then_some(movie)
}

fn movie_beside(still: &Path) -> Option<PathBuf> {
    let ext = still.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(ext.as_str(), "heic" | "heif" | "jpg" | "jpeg") {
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
        from += at + IDENTIFIER_KEY.len();
        let after = &movie[from..];
        found = after
            .windows(IDENTIFIER_LEN)
            .find(|w| is_identifier(w))
            .or(found);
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
