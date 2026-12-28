//! `.cue` files (task #179): a CD ripped into one long file, and the list of its tracks beside it or in
//! its tags. The tracks become the file's chapters.

use std::time::Duration;

use blaze_decode::chapters::Chapter;

use crate::song_file::SongFile;

/// A list of tracks is a few kilobytes.
const LARGEST: u64 = 1024 * 1024;
/// So many lists that don't have the song's name are looked at.
const OTHERS: usize = 8;

#[derive(Default)]
struct Track {
    title: String,
    performer: String,
}

/// The part before the last dot, in small letters.
fn stem(name: &str) -> String {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    stem.to_lowercase()
}

/// What's in quotes, or all of it.
fn value(rest: &str) -> &str {
    let quoted = rest.split_once('"').map(|(_, r)| r);
    quoted.map_or(rest, |r| r.rsplit_once('"').map_or(r, |(v, _)| v))
}

/// Minutes, seconds and the 75ths of one that a CD counts in. An hour is 60 minutes and more.
fn time(text: &str) -> Option<Duration> {
    let mut parts = text.trim().split(':').map(|p| p.trim().parse::<u64>().ok());
    let (m, s, f) = (parts.next()??, parts.next()??, parts.next()??);
    let sane = m < 100_000 && s < 60 && f < 75 && parts.next().is_none();
    sane.then(|| Duration::from_secs(m * 60 + s) + Duration::from_nanos(f * 1_000_000_000 / 75))
}

/// The tracks that `text` lists for `song`. When it's the song's `own` list, the name in it doesn't
/// matter: it often still says "CDImage.wav", from before the file was compressed.
fn tracks(text: &str, song: &str, own: bool) -> Vec<Chapter> {
    let mut album = String::new();
    let mut files: Vec<(String, Vec<(Duration, Track)>)> = Vec::new();
    let mut track: Option<Track> = None;
    for line in text.lines().take(20_000) {
        let line = line.trim();
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match word.to_ascii_uppercase().as_str() {
            "FILE" => {
                // Without quotes, the last word is still the format.
                let name = match rest.contains('"') {
                    true => value(rest),
                    false => rest.rsplit_once(' ').map_or(rest, |(name, _)| name),
                };
                files.push((stem(name), Vec::new()));
            }
            "TRACK" => {
                let sound = rest.to_ascii_uppercase().ends_with("AUDIO");
                track = sound.then(Track::default);
            }
            "TITLE" => {
                if let Some(t) = track.as_mut() {
                    t.title = value(rest).into();
                }
            }
            "PERFORMER" => match track.as_mut() {
                Some(t) => t.performer = value(rest).into(),
                None if files.is_empty() => album = value(rest).into(),
                None => {}
            },
            // 00 is the gap before it. A track belongs to the file that it begins in.
            "INDEX" => {
                let start = rest.split_once(char::is_whitespace);
                let start = start.filter(|(n, _)| n.parse() == Ok(1));
                let start = start.and_then(|(_, at)| time(at));
                if let (Some(start), Some((_, list))) = (start, files.last_mut()) {
                    list.extend(track.take().map(|t| (start, t)));
                }
            }
            _ => {}
        }
    }
    let one = files.len() == 1;
    let named = files.iter().position(|(name, _)| *name == stem(song));
    let Some(i) = named.or((own && one).then_some(0)) else {
        return Vec::new();
    };
    let list = files.swap_remove(i).1;
    // One track is the whole file, which is no list.
    if list.len() < 2 {
        return Vec::new();
    }
    // On a sampler each track says who it's by.
    let same = |t: &Track| t.performer.is_empty() || t.performer == album;
    let mixed = !list.iter().all(|(_, t)| same(t))
        && list.iter().any(|(_, t)| t.performer != list[0].1.performer);
    let chapter = |(i, (start, t)): (usize, &(Duration, Track))| {
        let title = match t.title.trim() {
            "" => format!("Track {}", i + 1),
            title if mixed && !same(t) => format!("{} - {title}", t.performer),
            title => title.into(),
        };
        Chapter::new(*start, &title)
    };
    list.iter().enumerate().map(chapter).collect()
}

/// The programs that wrote these used Windows' own characters, if it isn't UTF-8.
fn text(bytes: &[u8]) -> String {
    let marked = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    if marked || std::str::from_utf8(bytes).is_ok() {
        return crate::sidecar::decode_sidecar_text(bytes);
    }
    const FROM_80: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8D}Ž\u{8F}\u{90}‘’“”•–—˜™š›œ\u{9D}žŸ";
    let special = |b: u8| FROM_80.chars().nth(usize::from(b) - 0x80);
    let one = |&b: &u8| match b {
        0x80..=0x9F => special(b).unwrap_or(' '),
        _ => char::from(b),
    };
    bytes.iter().map(one).collect()
}

/// From the song's own tags.
pub fn inside(text: &str) -> Vec<Chapter> {
    tracks(text, "", true)
}

/// From the list beside it: "Album.cue" for "Album.flac", or another one that names the file. Reads the
/// folder, so only on a worker.
pub fn beside(song: SongFile<'_>) -> Vec<Chapter> {
    let own = stem(song.name());
    let with_type = song.name().rsplit(['/', '\\']).next().unwrap_or_default();
    let with_type = with_type.to_lowercase();
    let mut lists: Vec<(bool, String)> = song
        .siblings()
        .into_iter()
        .filter(|name| name.to_lowercase().ends_with(".cue"))
        .map(|name| (stem(&name) == own || stem(&name) == with_type, name))
        .collect();
    lists.sort_by(|a, b| (!a.0, &a.1).cmp(&(!b.0, &b.1)));
    let read = |(own, name): (bool, String)| {
        let bytes = song.sibling(&name, LARGEST)?;
        let found = tracks(&text(&bytes), song.name(), own);
        (!found.is_empty()).then_some(found)
    };
    let mut near = lists.into_iter().take(OTHERS);
    near.find_map(read).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALBUM: &str = r#"REM GENRE Rock
REM COMMENT "ExactAudioCopy v0.95b4"
PERFORMER "Blaze Test Band"
TITLE "Night Drive"
FILE "Night Drive.wav" WAVE
  TRACK 01 AUDIO
    TITLE "City Lights"
    PERFORMER "Blaze Test Band"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE "Say "When""
    PERFORMER "Blaze Test Band"
    INDEX 00 04:10:50
    INDEX 01 04:12:37
  TRACK 03 AUDIO
    PERFORMER "Blaze Test Band"
    INDEX 01 71:02:00
  TRACK 04 MODE1/2352
    TITLE "The data"
    INDEX 01 73:00:00
"#;

    fn said(list: &[Chapter]) -> Vec<(u128, &str)> {
        let mut out = Vec::new();
        for c in list {
            out.push((c.start.as_millis(), c.title.as_str()));
        }
        out
    }

    #[test]
    fn a_cd_in_one_file() {
        let want = [
            (0, "City Lights"),
            (252_493, "Say \"When\""),
            (4_262_000, "Track 3"),
        ];
        // It names the WAV that the FLAC was made from.
        assert_eq!(said(&tracks(ALBUM, "x/night drive.flac", false)), want);
        assert!(tracks(ALBUM, "Another.flac", false).is_empty());
        assert_eq!(said(&tracks(ALBUM, "Renamed.flac", true)), want);
        assert_eq!(said(&inside(&ALBUM.replace('\n', "\r\n"))), want);
    }

    #[test]
    fn a_sampler_says_who_and_two_files_keep_apart() {
        let sheet = r#"PERFORMER "Various"
FILE CD1.wav WAVE
TRACK 01 AUDIO
TITLE "One"
PERFORMER "A"
INDEX 01 00:00:00
TRACK 02 AUDIO
TITLE "Two"
PERFORMER "B"
INDEX 01 01:00:00
TRACK 03 AUDIO
TITLE "Its gap is in the first file"
PERFORMER "B"
INDEX 00 02:00:00
FILE "CD2.wav" WAVE
INDEX 01 00:00:00
TRACK 04 AUDIO
INDEX 01 00:30:00
"#;
        let first = tracks(sheet, "cd1.flac", false);
        assert_eq!(said(&first), [(0, "A - One"), (60_000, "B - Two")]);
        let second = tracks(sheet, "CD2.ape", false);
        assert_eq!(
            said(&second),
            [(0, "B - Its gap is in the first file"), (30_000, "Track 2")]
        );
        assert!(tracks(sheet, "else.flac", true).is_empty(), "which one?");
    }

    #[test]
    fn one_file_for_each_track_is_no_list() {
        let sheet = "FILE \"01.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nFILE \"02.wav\" WAVE\nTRACK 02 AUDIO\nINDEX 01 00:00:00\n";
        assert!(tracks(sheet, "01.flac", true).is_empty());
    }

    #[test]
    fn nonsense_is_nothing() {
        for text in [
            "",
            "FILE",
            "INDEX 01 1:2:3",
            "FILE \"\nTRACK\nINDEX 01\nTITLE \"",
        ] {
            assert!(inside(text).is_empty());
        }
        let bad = ALBUM
            .replace("04:12:37", "04:99:37")
            .replace("71:02:00", "x");
        assert!(inside(&bad).is_empty(), "one track is left");
    }

    /// Beside a file, in another charset, and in an archive.
    #[test]
    fn beside_the_song() {
        let dir = tempfile::tempdir().unwrap();
        let song = dir.path().join("Night Drive.flac");
        std::fs::write(&song, b"fLaC").unwrap();
        let source = blaze_source::FsSource::new(vec![song]);
        let found = || beside(SongFile::new(&source, 0)).len();
        assert_eq!(found(), 0);
        let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        write("Other.cue", &ALBUM.replace("Night Drive.wav", "Other.wav"));
        assert_eq!(found(), 0);
        write("EAC.CUE", ALBUM);
        assert_eq!(found(), 3);
        let latin = ALBUM.replace("City Lights", "D\u{E9}j\u{E0} vu \u{85}");
        let latin: Vec<u8> = latin.chars().map(|c| c as u8).collect();
        std::fs::write(dir.path().join("Night Drive.flac.cue"), latin).unwrap();
        assert_eq!(beside(SongFile::new(&source, 0))[0].title, "Déjà vu …");
    }

    /// It's found by its name alone, so it can be anything.
    #[test]
    fn a_huge_list_isnt_read() {
        let dir = tempfile::tempdir().unwrap();
        let song = dir.path().join("album.wav");
        std::fs::write(&song, b"RIFF").unwrap();
        let list = "FILE \"album.wav\" WAVE\nTRACK 01 AUDIO\nTITLE \"One\"\nINDEX 01 00:00:00\n\
                    TRACK 02 AUDIO\nTITLE \"Two\"\nINDEX 01 03:00:00\n";
        let source = blaze_source::FsSource::new(vec![song]);
        let found = |padding: usize| {
            let text = format!("{list}{}", " ".repeat(padding));
            std::fs::write(dir.path().join("album.cue"), text).unwrap();
            beside(SongFile::new(&source, 0)).len()
        };
        assert_eq!((found(0), found(LARGEST as usize)), (2, 0));
        let song = SongFile::new(&source, 0);
        assert!(song.sibling("album.cue", LARGEST).is_none());
        assert!(song.sibling("album.cue", 2 * LARGEST).is_some());
    }
}
