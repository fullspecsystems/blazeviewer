//! What the dialog for renaming many files says (task #369), in one place and in whole sentences, so that somebody can translate it one day (task #374).
//! US English.

use std::path::Path;

use crate::rename_many::Row;
use crate::video::{classify_library_file, LibraryItemKind};

/// A field, as Add Field lists it. Its label is what people type, so that nobody has to learn two names for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub group: &'static str,
    pub id: &'static str,
    pub label: &'static str,
    /// Words that somebody may look for instead.
    more: &'static str,
    of: Of,
}

/// Which files have it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    Songs,
    /// Photos and films: a phone says where and when for both.
    Shots,
    Photos,
    /// Songs, photos and films.
    Dated,
    All,
}

const fn field(
    of: Of,
    group: &'static str,
    id: &'static str,
    label: &'static str,
    more: &'static str,
) -> Field {
    Field {
        group,
        id,
        label,
        more,
        of,
    }
}

pub const FIELDS: [Field; 34] = {
    use Of::*;
    [
        field(Songs, "Music", "title", "Title", "name song"),
        field(Songs, "Music", "artist", "Artist", "band performer singer"),
        field(Songs, "Music", "album artist", "Album artist", "band"),
        field(Songs, "Music", "album", "Album", "record"),
        field(Songs, "Music", "track", "Track", "number"),
        field(Songs, "Music", "tracks", "Tracks", "number total all"),
        field(Songs, "Music", "disc", "Disc", "cd number"),
        field(Songs, "Music", "discs", "Discs", "cd number total all"),
        field(Songs, "Music", "genre", "Genre", "style"),
        field(Songs, "Music", "composer", "Composer", "writer"),
        field(Songs, "Sound", "format", "Format", "codec"),
        field(Songs, "Sound", "bitrate", "Bitrate", "quality kbps"),
        field(Songs, "Sound", "length", "Length", "duration time minutes"),
        field(Dated, "Date", "year", "Year", "taken released"),
        field(Shots, "Date", "date", "Date", "taken day"),
        field(Shots, "Date", "time", "Time", "taken clock hour"),
        field(Shots, "Date", "month", "Month", "taken number"),
        field(Shots, "Date", "month name", "Month name", "taken"),
        field(Shots, "Date", "day", "Day", "taken number"),
        field(Shots, "Place", "city", "City", "location town gps"),
        field(Shots, "Place", "country", "Country", "location gps"),
        field(Shots, "Camera", "camera", "Camera", "model make phone"),
        field(Photos, "Camera", "lens", "Lens", "objective"),
        field(Photos, "Camera", "iso", "ISO", "sensitivity"),
        field(Photos, "Camera", "aperture", "Aperture", "f stop"),
        field(
            Photos,
            "Camera",
            "exposure",
            "Exposure",
            "shutter speed time",
        ),
        field(Photos, "Camera", "focal length", "Focal length", "mm zoom"),
        field(Photos, "Picture", "width", "Width", "pixels size"),
        field(Photos, "Picture", "height", "Height", "pixels size"),
        field(All, "File", "name", "Name", "filename current old"),
        field(All, "File", "folder", "Folder", "directory"),
        field(All, "File", "counter", "Counter", "number index sequence"),
        field(All, "File", "date modified", "Date modified", "changed"),
        field(All, "File", "ending", "Ending", "extension type"),
    ]
};

/// What's among the files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kinds {
    pub songs: bool,
    pub photos: bool,
    pub films: bool,
    /// PDFs, labels, drawings, models, archives, and whatever Blaze doesn't know. Nothing in them says when or where.
    pub others: bool,
}

impl Kinds {
    pub fn add(&mut self, path: &Path) {
        let ending = path.extension().unwrap_or_default().to_string_lossy();
        match classify_library_file(path) {
            Some(LibraryItemKind::Audio(_)) => self.songs = true,
            Some(LibraryItemKind::Video(_)) => self.films = true,
            // A piece of scene art is a picture, but nothing in it says when or where either.
            Some(LibraryItemKind::Image)
                if !blaze_decode::is_drawn_to_fit(&ending)
                    && !crate::scene_art::is_art_name(&path.to_string_lossy()) =>
            {
                self.photos = true
            }
            _ => self.others = true,
        }
    }

    fn shots(self) -> bool {
        self.photos || self.films
    }

    fn has(self, of: Of) -> bool {
        match of {
            Of::Songs => self.songs,
            Of::Shots => self.shots(),
            Of::Photos => self.photos,
            Of::Dated => self.songs || self.shots(),
            Of::All => true,
        }
    }
}

/// The fields for these files that somebody may mean: all of the words are in the label, the group or the words for it.
pub fn find(text: &str, kinds: Kinds) -> Vec<&'static Field> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    let fits = |f: &&Field| {
        let all = format!("{} {} {} {}", f.label, f.id, f.group, f.more).to_lowercase();
        kinds.has(f.of)
            && words
                .iter()
                .all(|w| all.split(' ').any(|a| a.starts_with(w.as_str())))
    };
    let mut found: Vec<&Field> = FIELDS.iter().filter(fits).collect();
    // One that's called so comes before those that only have to do with it, but the groups stay together.
    let called = |f: &Field| {
        words
            .first()
            .is_some_and(|w| f.label.to_lowercase().starts_with(w.as_str()))
    };
    let best = |group: &str| FIELDS.iter().any(|f| f.group == group && called(f));
    found.sort_by_key(|f| !best(f.group));
    found
}

/// Patterns to begin with: what it's called, and the pattern. They go by what the files can have (the owner, 2026-12-29). For
/// files of several kinds those come first that every file has something for.
pub fn presets(kinds: Kinds) -> Vec<(&'static str, &'static str)> {
    let songs = [
        (
            "Artist / Album / 01 Title",
            "%artist%/[%year% - ][%album%/][%disc%-][$num(%track%,2) ]%title%",
        ),
        ("01 Title", "[$num(%track%,2) ]$if2(%title%,%name%)"),
        ("Artist - Title", "[%artist% - ]$if2(%title%,%name%)"),
        (
            "Genre / Artist - Title",
            "[%genre%/][%artist% - ]$if2(%title%,%name%)",
        ),
    ];
    let shots = [
        (
            "Year / Month / Date Time",
            "%year%/%month% %month name%/%date% [%time%]",
        ),
        (
            "Country / City / Date Time",
            "[%country%/][%city%/]%date% [%time%]",
        ),
        ("Date Time", "%date% [%time%]"),
        (
            "Camera / Date Counter",
            "[%camera%/]%date% $num(%counter%,3)",
        ),
    ];
    let any = [
        ("Date modified Name", "%date modified% %name%"),
        ("Folder Counter", "%folder% $num(%counter%,3)"),
        ("Folder - Name", "%folder% - %name%"),
    ];
    let one_kind = !kinds.others && kinds.songs != kinds.shots();
    let mut all = Vec::new();
    all.extend(any.into_iter().filter(|_| !one_kind));
    all.extend(songs.into_iter().filter(|_| kinds.songs));
    all.extend(shots.into_iter().filter(|_| kinds.shots()));
    all
}

/// "1,200"
pub use crate::words::number;

/// "1 File", "1,200 Files", or "12 Items" when there are folders among them.
fn things(n: usize, folders: bool) -> String {
    match (n, folders) {
        (1, false) => "1 File".into(),
        (1, true) => "1 Item".into(),
        (n, false) => format!("{} Files", number(n)),
        (n, true) => format!("{} Items", number(n)),
    }
}

/// The dialog's title, and its button.
pub fn rename(n: usize, folders: bool) -> String {
    match n {
        0 => "Rename".into(),
        n => format!("Rename {}", things(n, folders)),
    }
}

/// Where they are, after the title.
pub fn place(folders: usize, name: &str) -> String {
    match folders {
        0 | 1 if name.is_empty() => String::new(),
        0 | 1 => format!("in \u{201c}{name}\u{201d}"),
        n => format!("in {} folders", number(n)),
    }
}

/// How many of each there are in a plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub all: usize,
    /// Those that get another name or go into another folder.
    pub renamed: usize,
    pub marked: usize,
    pub new_folders: usize,
}

impl Counts {
    pub(crate) fn of(rows: &[Row], changes: impl Fn(usize) -> bool, new_folders: usize) -> Counts {
        Counts {
            all: rows.len(),
            renamed: (0..rows.len()).filter(|&n| changes(n)).count(),
            marked: rows.iter().filter(|r| r.mark.is_some()).count(),
            new_folders,
        }
    }

    /// "9 files get new names, in 3 new folders. 2 stay as they are." Or items, if there are folders among them.
    pub fn summary(&self, items: bool) -> String {
        let what = if items { "item" } else { "file" };
        let folders = match self.new_folders {
            0 => String::new(),
            1 => ", in 1 new folder".into(),
            n => format!(", in {} new folders", number(n)),
        };
        let get = match self.renamed {
            0 => return format!("No {what} gets a new name."),
            1 => format!("1 {what} gets a new name{folders}."),
            n => format!("{} {what}s get new names{folders}.", number(n)),
        };
        match self.all - self.renamed {
            0 => get,
            1 => format!("{get} 1 stays as it is."),
            n => format!("{get} {} stay as they are.", number(n)),
        }
    }
}

/// While the files are being read.
pub fn reading(left: usize) -> String {
    match left {
        1 => "Reading 1 more file…".into(),
        n => format!("Reading {} more files…", number(n)),
    }
}

/// The box that hides the ordinary ones.
pub fn only_marked(n: usize) -> String {
    match n {
        1 => "Show only the marked one".into(),
        n => format!("Show only the {} marked", number(n)),
    }
}

/// While it takes a while. Esc doesn't stop an Undo.
pub fn working(done: usize, all: usize, undoes: bool) -> String {
    match undoes {
        true => format!(
            "Putting back old names: {} of {}",
            number(done),
            number(all)
        ),
        false => format!("Renaming: {} of {}. Esc stops.", number(done), number(all)),
    }
}

/// What came of it, for the message afterwards. `items`: there are folders among them. `beside`: so many files that nobody had chosen have a new name as well.
pub fn finished(renamed: usize, all: usize, skipped: usize, items: bool, beside: usize) -> String {
    let theirs = crate::batch::with_theirs(beside, renamed == 1);
    let what = if items { "item" } else { "file" };
    let files = |n: usize| {
        if n == 1 {
            format!("1 {what}")
        } else {
            format!("{} {what}s", number(n))
        }
    };
    match (renamed, skipped) {
        (n, 0) if n == all => format!("Renamed {}{theirs}", files(n)),
        (n, 0) => format!("Renamed {} of {}{theirs}", number(n), files(all)),
        // A sentence, so that it also stays long enough to be read.
        (n, 1) => format!(
            "Renamed {} of {}{theirs}. One was skipped and has its old name.",
            number(n),
            files(all)
        ),
        (n, s) => format!(
            "Renamed {} of {}{theirs}. {} were skipped and have their old names.",
            number(n),
            files(all),
            number(s)
        ),
    }
}

/// After Undo.
pub fn put_back(done: usize, all: usize) -> String {
    match (done, all) {
        (0, _) => "The old names couldn't be put back".into(),
        (1, 1) => "Put the old name back".into(),
        (n, all) if n == all => format!("Put {} old names back", number(n)),
        (n, all) => format!("Put {} of {} old names back", number(n), number(all)),
    }
}

/// The question when one can't be renamed: a title, and what there is to say about it.
/// `undoes`: the old names are being put back.
pub fn question(name: &str, why: &str, done: usize, all: usize, undoes: bool) -> (String, String) {
    let title = format!("\u{201c}{name}\u{201d} can't be renamed");
    let undo = match done {
        0 => String::new(),
        _ if undoes => " If you stop, Undo tries the others once more.".into(),
        1 => " If you stop, Undo gives that file its old name back.".into(),
        n => format!(
            " If you stop, one Undo gives those {} files their old names back.",
            number(n)
        ),
    };
    let have = match (done, undoes) {
        (1, false) => "has its new name",
        (_, false) => "have their new names",
        (1, true) => "has its old name back",
        (_, true) => "have their old names back",
    };
    let text = format!(
        "{why} {} of {} files {have} so far.{undo}",
        number(done),
        number(all)
    );
    (title, text)
}

/// After Blaze or the computer has stopped in the middle.
pub fn interrupted(renamed: usize, all: usize) -> (String, String) {
    let have = if renamed == 1 {
        "has its new name"
    } else {
        "have their new names"
    };
    let title = "Renaming was interrupted".to_string();
    let text = format!(
        "{} of {} files {have}. The others still have the old ones, and nothing is lost. Blaze kept a list of the old and new names while renaming, so it can \
         put this right. The list is deleted once you choose.",
        number(renamed),
        number(all)
    );
    (title, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_field_is_one_that_a_pattern_can_have() {
        let mut ids: Vec<&str> = FIELDS.iter().map(|f| f.id).collect();
        let mut known = crate::rename_many::FIELDS.to_vec();
        ids.sort_unstable();
        known.sort_unstable();
        assert_eq!(ids, known);
        for f in &FIELDS {
            assert_eq!(f.label.to_lowercase(), f.id, "it's called what people type");
        }
        let all = kinds(&["a.mp3", "b.jpg", "c.mp4", "d.pdf"]);
        assert_eq!(presets(all).len(), 11);
        for (_, pattern) in presets(all) {
            // As capsules, each of them is one that people can read.
            let raw = |p: &blaze_pattern::Piece| matches!(p, blaze_pattern::Piece::Raw(_));
            assert!(!blaze_pattern::pieces(pattern).iter().any(raw), "{pattern}");
            let pattern = blaze_pattern::parse(pattern).unwrap();
            assert!(
                pattern.fields().iter().all(|id| known.contains(id)),
                "{pattern:?}"
            );
        }
    }

    fn kinds(names: &[&str]) -> Kinds {
        let mut kinds = Kinds::default();
        for name in names {
            match name.ends_with(".mp3") {
                true => kinds.songs = true, // a build without sound doesn't know them
                false => kinds.add(Path::new(name)),
            }
        }
        kinds
    }

    /// "Does it automatically populate the presets based on the media type?" (the owner, 2026-12-29)
    #[test]
    fn the_presets_go_by_the_files() {
        let first = |names: &[&str]| presets(kinds(names))[0].0;
        let has = |names: &[&str], word: &str| {
            let all = presets(kinds(names));
            all.iter().any(|(name, _)| name.contains(word))
        };
        assert_eq!(first(&["a.mp3"]), "Artist / Album / 01 Title");
        let mut song = Kinds::default();
        song.add(Path::new("a.flac"));
        assert_eq!(song.songs, crate::audio::container_of("a.flac").is_some());
        assert_eq!(first(&["a.jpg", "b.cr3"]), "Year / Month / Date Time");
        assert_eq!(first(&["a.mov"]), "Year / Month / Date Time");
        assert!(!has(&["a.jpg", "a.mov"], "Folder") && !has(&["a.mp3"], "Folder"));
        // Nothing of cameras or artists for what can't have them.
        for other in [
            "a.pdf", "a.lbx", "a.stl", "a.svg", "a.dxf", "a.zip", "a.txt", "a",
        ] {
            assert_eq!(first(&[other]), "Date modified Name", "{other}");
            assert!(
                !has(&[other], "Camera") && !has(&[other], "Artist"),
                "{other}"
            );
        }
        // Several kinds: first what every file has something for, and then the rest.
        for mix in [
            &["a.mp3", "b.jpg"][..],
            &["b.jpg", "c.pdf"],
            &["a.mp3", "c.pdf"],
        ] {
            assert_eq!(first(mix), "Date modified Name", "{mix:?}");
        }
        assert!(has(&["a.mp3", "b.jpg"], "Camera") && has(&["a.mp3", "b.jpg"], "Artist"));
        // Only folders.
        assert_eq!(first(&[]), "Date modified Name");
    }

    #[test]
    fn a_field_is_found_by_other_words() {
        let songs = kinds(&["a.mp3"]);
        let labels = |text: &str, kinds| {
            find(text, kinds)
                .iter()
                .map(|f| f.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(labels("band", songs), ["Artist", "Album artist"]);
        assert_eq!(
            labels("al", songs),
            ["Album artist", "Album", "Tracks", "Discs"]
        );
        assert_eq!(labels("lens", songs), [""; 0]);
        assert_eq!(labels("GPS", kinds(&["a.jpg"])), ["City", "Country"]);
        // A phone's films know where and when, and nothing of a lens.
        assert_eq!(labels("GPS", kinds(&["a.mov"])), ["City", "Country"]);
        assert_eq!(labels("camera", kinds(&["a.mov"])), ["Camera"]);
        assert_eq!(labels("track n", songs), ["Track", "Tracks"]);
        assert_eq!(
            labels(
                "",
                kinds(&["a.pdf", "b.lbx", "c.stl", "d.svg", "e.zip", "f.txt"])
            ),
            ["Name", "Folder", "Counter", "Date modified", "Ending"]
        );
    }

    #[test]
    fn it_speaks_in_whole_sentences() {
        let counts = |all, renamed, new_folders| {
            Counts {
                all,
                renamed,
                marked: 0,
                new_folders,
            }
            .summary(false)
        };
        assert_eq!(
            counts(11, 9, 3),
            "9 files get new names, in 3 new folders. 2 stay as they are."
        );
        assert_eq!(
            counts(1200, 1199, 0),
            "1,199 files get new names. 1 stays as it is."
        );
        assert_eq!(counts(1, 1, 1), "1 file gets a new name, in 1 new folder.");
        assert_eq!(counts(3, 0, 0), "No file gets a new name.");
        let two = Counts {
            all: 2,
            renamed: 2,
            ..Default::default()
        };
        assert_eq!(two.summary(true), "2 items get new names.");
        assert_eq!(finished(2, 2, 0, true, 0), "Renamed 2 items");
        assert_eq!(finished(1, 1, 0, true, 0), "Renamed 1 item");
        assert_eq!(
            finished(2, 2, 0, false, 2),
            "Renamed 2 files, with 2 files that belong to them"
        );
        assert_eq!(
            finished(1, 2, 1, false, 1),
            "Renamed 1 of 2 files, with 1 file that belongs to it. One was skipped and has its old name."
        );
        assert_eq!(
            (rename(1200, false), rename(1, true), rename(0, false)),
            (
                "Rename 1,200 Files".into(),
                "Rename 1 Item".into(),
                "Rename".into()
            )
        );
        assert_eq!(finished(1200, 1200, 0, false, 0), "Renamed 1,200 files");
        assert_eq!(
            finished(7, 12, 2, false, 0),
            "Renamed 7 of 12 files. 2 were skipped and have their old names."
        );
        assert_eq!(
            finished(2, 3, 1, false, 0),
            "Renamed 2 of 3 files. One was skipped and has its old name."
        );
        assert_eq!(number(1_234_567), "1,234,567");
        let (_, text) = question("a.jpg", "Another program is using it.", 212, 1200, false);
        assert_eq!(
            text,
            "Another program is using it. 212 of 1,200 files have their new names so far. If you stop, one Undo gives those 212 files their old names back."
        );
        assert_eq!(
            question("a", "Why.", 0, 2, false).1,
            "Why. 0 of 2 files have their new names so far."
        );
        assert!(interrupted(1, 2)
            .1
            .starts_with("1 of 2 files has its new name. The others"));
    }
}
