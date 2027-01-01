//! **Scene art in the library** (task #173, phase 7): which files are ANSI, BinaryText and XBIN
//! pictures, what Details says about one, and how a piece much longer than the window is framed.
//! The `AppCore` half is `app_core_impl/scene_art.rs` (two-halves rule). Reading and drawing are
//! `blaze-ansi` and `blaze-decode`'s `scene.rs`.
//!
//! A piece is a picture to the library, a photo by [`crate::media::Media`]. `.ans`, `.ice` and
//! `.xb` are known by their names. A `.bin` is much else besides, so somebody looks into it, and
//! only after the looks for a karaoke song and a disc ([`look_into_bin`]). `.nfo`, `.diz` and
//! `.asc` are text, and the text view's.
//!
//! Until it's been seen, all of this is behind the same switch as text files.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::video::LibraryItemKind;

/// Whether scene art is part of the library: with text files, for now.
pub fn enabled() -> bool {
    crate::text_file::enabled()
}

/// Whether an ending (no dot, any case) is a picture of scene art by itself.
pub fn is_picture_ending(ext: &str) -> bool {
    enabled()
        && ["ans", "ice", "xb"]
            .iter()
            .any(|e| e.eq_ignore_ascii_case(ext))
}

/// Whether a picture with this name is scene art. Only for an item that's known to be a
/// picture: a `.bin` is one only after a look has said so, and an `.nfo` only with codes in it.
pub fn is_art_name(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    enabled() && blaze_decode::is_scene_extension(ending)
}

/// The largest file that's read whole to see whether it's a screen's memory: 4,000 rows of 160
/// columns, which is as far as `blaze_ansi::looks_like_binary_text` goes.
const WHOLE: u64 = 4000 * 320;
/// Past this a `.bin` isn't scene art, whatever its record says: no piece comes near it.
const LARGEST: u64 = 16 << 20;
/// So many files' answers are kept.
const MOST: usize = 4096;

/// What looks have said, also "no", so that a folder of other `.bin` files is read once.
static LOOKED: Mutex<Option<HashMap<PathBuf, bool>>> = Mutex::new(None);

/// Looks into a `.bin` that's neither a karaoke song nor a disc, whether it's scene art: its
/// record says so, it begins as an XBIN, or it's a screen's memory. If so it's a picture from
/// now on. Reads at most 1.3 MB, and of a larger file 133 bytes, so only on a worker.
pub fn look_into_bin(path: &Path) {
    if !enabled() {
        return;
    }
    let lock = || LOOKED.lock().unwrap_or_else(|e| e.into_inner());
    if lock()
        .as_ref()
        .is_some_and(|looked| looked.contains_key(path))
    {
        return;
    }
    let is_art = sample(path).is_some_and(|bytes| blaze_decode::is_scene_file("a.bin", &bytes));
    if is_art {
        crate::text_file::proven::say(path, LibraryItemKind::Image);
    }
    let mut looked = lock();
    let looked = looked.get_or_insert_default();
    if looked.len() >= MOST {
        looked.clear();
    }
    looked.insert(path.to_path_buf(), is_art);
}

/// What says whether a `.bin` is scene art: all of a file small enough to be a screen's memory,
/// and of a larger one its first bytes and its last 128, with nothing in between.
fn sample(path: &Path) -> Option<Vec<u8>> {
    let mut file = std::fs::File::open(path).ok()?;
    let about = file.metadata().ok()?;
    let len = about.len();
    if !about.is_file() || len == 0 || len > LARGEST {
        return None;
    }
    if len <= WHOLE {
        let mut all = Vec::with_capacity(len as usize);
        file.take(WHOLE).read_to_end(&mut all).ok()?;
        return Some(all);
    }
    // The start says whether it's an XBIN, and the end has the record.
    let mut ends = vec![0u8; 8 + 128];
    file.read_exact(&mut ends[..8]).ok()?;
    file.seek(SeekFrom::End(-128)).ok()?;
    file.read_exact(&mut ends[8..]).ok()?;
    Some(ends)
}

/// The rows Details shows for a piece, after its size in the window and before the file's.
pub fn fields(info: &blaze_decode::SceneInfo) -> Vec<(&'static str, String)> {
    let mut fields = Vec::new();
    let mut add = |name: &'static str, value: String| {
        if !value.trim().is_empty() {
            fields.push((name, value));
        }
    };
    add("Title", info.title.clone());
    add("Artist", info.artist.clone());
    add("Group", info.group.clone());
    if let Some((year, month, day)) = info.date {
        add(
            "Date",
            match (month, day) {
                (0, _) => format!("{year}"),
                (month, 0) => format!("{year}-{month:02}"),
                (month, day) => format!("{year}-{month:02}-{day:02}"),
            },
        );
    }
    add(
        "Font",
        match (info.own_font, info.font_missing, info.font.as_str()) {
            (true, ..) => "Its own".into(),
            (_, true, name) => format!("{name} (shown in IBM VGA)"),
            (_, false, "") => format!("IBM VGA, {} rows", info.cell.1),
            (_, false, name) => name.into(),
        },
    );
    let pixels = match info.dos_aspect {
        true => "DOS screen",
        false => "square pixels",
    };
    add("Cells", format!("{} px wide, {pixels}", info.cell.0));
    if info.ice {
        add("Colors", "iCE colors (bright backgrounds)".into());
    } else if info.blinks {
        add("Colors", "Some text blinks".into());
    }
    add(
        "Comment",
        info.comments
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    );
    if info.cut_short {
        add("Note", "Only part of it is shown".into());
    }
    fields
}

/// A piece's size as Details says it: what it's made of, and how large that is to look at.
pub fn dimensions(info: &blaze_decode::SceneInfo) -> String {
    format!(
        "{} × {} characters, {} × {} px",
        blaze_hud::hud::format_thousands(info.columns.into()),
        blaze_hud::hud::format_thousands(info.rows.into()),
        blaze_hud::hud::format_thousands(info.size.0.into()),
        blaze_hud::hud::format_thousands(info.size.1.into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::classify_library_file;

    fn info() -> blaze_decode::SceneInfo {
        blaze_decode::SceneInfo {
            kind: "ANSI",
            columns: 80,
            rows: 1205,
            size: (720, 26028),
            title: "A Title".into(),
            artist: "Somebody".into(),
            group: "A Group".into(),
            date: Some((1996, 9, 1)),
            comments: vec!["first  line".into(), "second".into()],
            font: String::new(),
            font_missing: false,
            own_font: false,
            cell: (9, 16),
            dos_aspect: true,
            ice: false,
            blinks: true,
            cut_short: false,
        }
    }

    #[test]
    fn the_three_endings_are_pictures_and_only_with_the_switch() {
        for name in ["a.ans", "A.ANS", "b.ice", "c.xb"] {
            assert_eq!(
                classify_library_file(Path::new(name)),
                Some(LibraryItemKind::Image),
                "{name}"
            );
        }
        // A `.bin` is nothing until somebody has looked, and text stays text.
        assert_eq!(classify_library_file(Path::new("d.bin")), None);
        for name in ["e.nfo", "file_id.diz", "f.asc"] {
            assert!(
                matches!(
                    classify_library_file(Path::new(name)),
                    Some(LibraryItemKind::Text(_))
                ),
                "{name}"
            );
        }
        let _off = crate::text_file::force(false);
        for name in ["a.ans", "b.ice", "c.xb"] {
            assert_eq!(classify_library_file(Path::new(name)), None, "{name}");
        }
        assert!(!is_art_name("a.ans"));
    }

    #[test]
    fn a_picture_with_one_of_the_endings_is_scene_art() {
        for name in ["a.ans", "b.ICE", "c.xb", "d.bin", "e.nfo", "dir/f.diz"] {
            assert!(is_art_name(name), "{name}");
        }
        for name in ["a.jpg", "b.txt", "noending", "c.svg"] {
            assert!(!is_art_name(name), "{name}");
        }
    }

    /// A `.bin` becomes a picture when a look says it's a screen's memory, an XBIN or a piece
    /// with a record, and stays nothing otherwise. Large ones are told by their two ends.
    #[test]
    fn a_look_into_a_bin_says_whether_its_art() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let screen = put("screen.bin", &[0xDB, 0x1F, b' ', 0x07].repeat(160));
        let mut xb = blaze_decode::blaze_ansi::xbin_header(2, 1, 16, 0);
        xb.extend(b"a\x07b\x07");
        let xbin = put("xbin.bin", &xb);
        let program: Vec<u8> = (0..6400u32).map(|i| (i * 7 % 251) as u8).collect();
        let other = put("program.bin", &program);
        let zeros = put("zeros.bin", &[0u8; 6400]);
        // Too large to be read whole: an XBIN by its start, and a piece by the record at its end.
        let mut long = blaze_decode::blaze_ansi::xbin_header(80, 25, 16, 0);
        long.resize(WHOLE as usize + 100, 0);
        let large_xbin = put("large.bin", &long);
        let mut recorded = vec![b' '; WHOLE as usize + 100];
        recorded.extend(blaze_decode::blaze_ansi::sauce::record(
            5,
            80,
            [0, 0],
            0,
            "",
        ));
        let large_record = put("recorded.bin", &recorded);
        let large_other = put("disc.bin", &vec![7u8; WHOLE as usize + 100]);
        let all = [
            &screen,
            &xbin,
            &other,
            &zeros,
            &large_xbin,
            &large_record,
            &large_other,
        ];
        for path in all {
            assert_eq!(classify_library_file(path), None, "{path:?} before a look");
            look_into_bin(path);
        }
        for path in [&screen, &xbin, &large_xbin, &large_record] {
            assert_eq!(
                classify_library_file(path),
                Some(LibraryItemKind::Image),
                "{path:?}"
            );
        }
        for path in [&other, &zeros, &large_other] {
            assert_eq!(classify_library_file(path), None, "{path:?}");
        }
    }

    /// The answer is kept, "no" too: a second look doesn't open the file again.
    #[test]
    fn a_file_is_looked_into_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("later.bin");
        std::fs::write(&path, [0u8; 640]).unwrap();
        look_into_bin(&path);
        // Now it would be art, but nobody looks again.
        std::fs::write(&path, [0xDB, 0x1F].repeat(320)).unwrap();
        look_into_bin(&path);
        assert_eq!(classify_library_file(&path), None);
    }

    #[test]
    fn without_the_switch_nobody_looks() {
        let _off = crate::text_file::force(false);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("screen.bin");
        std::fs::write(&path, [0xDB, 0x1F].repeat(320)).unwrap();
        look_into_bin(&path);
        assert!(crate::text_file::proven::known(&path).is_none());
    }

    #[test]
    fn details_say_who_made_it_and_how_its_drawn() {
        let rows = fields(&info());
        let row = |name: &str| {
            rows.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(row("Title"), Some("A Title"));
        assert_eq!(row("Artist"), Some("Somebody"));
        assert_eq!(row("Group"), Some("A Group"));
        assert_eq!(row("Date"), Some("1996-09-01"));
        assert_eq!(row("Font"), Some("IBM VGA, 16 rows"));
        assert_eq!(row("Cells"), Some("9 px wide, DOS screen"));
        assert_eq!(row("Colors"), Some("Some text blinks"));
        assert_eq!(row("Comment"), Some("first line second"));
        assert_eq!(row("Note"), None);
        assert_eq!(
            dimensions(&info()),
            "80 × 1,205 characters, 720 × 26,028 px"
        );
    }

    #[test]
    fn details_leave_out_what_the_file_doesnt_say() {
        let bare = blaze_decode::SceneInfo {
            title: String::new(),
            artist: "  ".into(),
            group: String::new(),
            date: Some((2019, 0, 0)),
            comments: Vec::new(),
            font: "Amiga Topaz 2+".into(),
            font_missing: true,
            cell: (8, 16),
            dos_aspect: false,
            ice: true,
            blinks: false,
            cut_short: true,
            ..info()
        };
        let rows = fields(&bare);
        let names: Vec<&str> = rows.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["Date", "Font", "Cells", "Colors", "Note"]);
        let row = |name: &str| {
            rows.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(row("Date"), Some("2019"));
        assert_eq!(row("Font"), Some("Amiga Topaz 2+ (shown in IBM VGA)"));
        assert_eq!(row("Cells"), Some("8 px wide, square pixels"));
        assert_eq!(row("Colors"), Some("iCE colors (bright backgrounds)"));
        let own = blaze_decode::SceneInfo {
            own_font: true,
            date: Some((2013, 11, 0)),
            ..bare
        };
        let rows = fields(&own);
        let row = |name: &str| {
            rows.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(
            (row("Font"), row("Date")),
            (Some("Its own"), Some("2013-11"))
        );
    }
}
