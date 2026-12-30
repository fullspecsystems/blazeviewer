//! What the dialog for renaming many files says (task #369), in one place and in whole sentences, so that somebody can translate it one day (task #374).
//! US English.

use crate::rename_many::Row;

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
    Pictures,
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
        field(All, "Date", "year", "Year", "taken released"),
        field(Pictures, "Date", "date", "Date", "taken day"),
        field(Pictures, "Date", "time", "Time", "taken clock hour"),
        field(Pictures, "Date", "month", "Month", "taken number"),
        field(Pictures, "Date", "month name", "Month name", "taken"),
        field(Pictures, "Date", "day", "Day", "taken number"),
        field(Pictures, "Place", "city", "City", "location town gps"),
        field(Pictures, "Place", "country", "Country", "location gps"),
        field(Pictures, "Camera", "camera", "Camera", "model make phone"),
        field(Pictures, "Camera", "lens", "Lens", "objective"),
        field(Pictures, "Camera", "iso", "ISO", "sensitivity"),
        field(Pictures, "Camera", "aperture", "Aperture", "f stop"),
        field(
            Pictures,
            "Camera",
            "exposure",
            "Exposure",
            "shutter speed time",
        ),
        field(
            Pictures,
            "Camera",
            "focal length",
            "Focal length",
            "mm zoom",
        ),
        field(Pictures, "Picture", "width", "Width", "pixels size"),
        field(Pictures, "Picture", "height", "Height", "pixels size"),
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
    pub pictures: bool,
}

impl Kinds {
    fn has(self, of: Of) -> bool {
        match of {
            Of::Songs => self.songs,
            Of::Pictures => self.pictures,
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

/// Patterns to begin with: what it's called, and the pattern.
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
    let pictures = [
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
    let mut all = Vec::new();
    all.extend(songs.into_iter().filter(|_| kinds.songs));
    all.extend(pictures.into_iter().filter(|_| kinds.pictures));
    if all.is_empty() {
        all.push(("Folder Counter", "%folder% $num(%counter%,3)"));
    }
    all
}

/// "1,200"
pub fn number(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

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

    /// "9 files get new names, in 3 new folders. 2 stay as they are."
    pub fn summary(&self) -> String {
        let folders = match self.new_folders {
            0 => String::new(),
            1 => ", in 1 new folder".into(),
            n => format!(", in {} new folders", number(n)),
        };
        let get = match self.renamed {
            0 => return "No file gets a new name.".into(),
            1 => format!("1 file gets a new name{folders}."),
            n => format!("{} files get new names{folders}.", number(n)),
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

/// What came of it, for the message afterwards.
pub fn finished(renamed: usize, all: usize, skipped: usize) -> String {
    let files = |n: usize| {
        if n == 1 {
            "1 file".to_string()
        } else {
            format!("{} files", number(n))
        }
    };
    match (renamed, skipped) {
        (n, 0) if n == all => format!("Renamed {}", files(n)),
        (n, 0) => format!("Renamed {} of {}", number(n), files(all)),
        (n, s) => format!(
            "Renamed {} of {}, skipped {}",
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
pub fn question(name: &str, why: &str, done: usize, all: usize) -> (String, String) {
    let title = format!("\u{201c}{name}\u{201d} can't be renamed");
    let undo = match done {
        0 => String::new(),
        1 => " If you stop, Undo gives that file its old name back.".into(),
        n => format!(
            " If you stop, one Undo gives those {} files their old names back.",
            number(n)
        ),
    };
    let have = if done == 1 {
        "has its new name"
    } else {
        "have their new names"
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
        let all = Kinds {
            songs: true,
            pictures: true,
        };
        for (_, pattern) in presets(all).into_iter().chain(presets(Kinds::default())) {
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

    #[test]
    fn a_field_is_found_by_other_words() {
        let songs = Kinds {
            songs: true,
            pictures: false,
        };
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
        assert_eq!(
            labels(
                "GPS",
                Kinds {
                    songs: false,
                    pictures: true
                }
            ),
            ["City", "Country"]
        );
        assert_eq!(labels("track n", songs), ["Track", "Tracks"]);
        assert_eq!(
            labels("", Kinds::default()),
            [
                "Year",
                "Name",
                "Folder",
                "Counter",
                "Date modified",
                "Ending"
            ]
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
            .summary()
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
        assert_eq!(
            (rename(1200, false), rename(1, true), rename(0, false)),
            (
                "Rename 1,200 Files".into(),
                "Rename 1 Item".into(),
                "Rename".into()
            )
        );
        assert_eq!(finished(1200, 1200, 0), "Renamed 1,200 files");
        assert_eq!(finished(7, 12, 2), "Renamed 7 of 12 files, skipped 2");
        assert_eq!(number(1_234_567), "1,234,567");
        let (_, text) = question("a.jpg", "Another program is using it.", 212, 1200);
        assert_eq!(
            text,
            "Another program is using it. 212 of 1,200 files have their new names so far. If you stop, one Undo gives those 212 files their old names back."
        );
        assert_eq!(
            question("a", "Why.", 0, 2).1,
            "Why. 0 of 2 files have their new names so far."
        );
        assert!(interrupted(1, 2)
            .1
            .starts_with("1 of 2 files has its new name. The others"));
    }
}
