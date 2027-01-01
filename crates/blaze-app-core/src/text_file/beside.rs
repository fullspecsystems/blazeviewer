//! Whether a text file shows in its folder, which depends on what's beside it (the owner, 2027-01-01):
//!
//! - **Documents** always do.
//! - **Code and data** do when the folder has more text files than pictures, films, songs and PDFs together. So a project with a
//!   screenshot in it shows everything, and a photo folder skips its metadata.
//! - **A sidecar** never does: a text file that has the name of a picture, film or song beside it is about that one. A folder for
//!   training an image model has thousands of pairs like `0001.png` and `0001.txt`.
//! - **Subtitles** without their film don't make a folder one of text, unless there's nothing else in it.
//!
//! All of it goes by names alone. Listing a folder must not open what's in it.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::hash::Hash;
use std::path::{Path, PathBuf};

use super::names::TextKind;
use crate::video::{classify_library_file, LibraryItemKind};

/// What a text file is in its folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Here {
    /// No text file at all, or one whose folder nobody has looked at.
    #[default]
    Else,
    /// It's about the picture, film or song with its name.
    Sidecar,
    /// The folder is mostly text.
    Fits,
    /// The folder is mostly something else.
    Aside,
}

/// The names in a folder that a text file could be about, and what most of them are. Who owns what is the rule of
/// `quick_sort::companions_at`, or a file with a row of its own would go along with another one.
#[derive(Default)]
pub struct Beside {
    /// The whole name of each picture, film, song, PDF and model, in small letters, and whether it's a song.
    names: HashMap<String, bool>,
    /// The names of pictures, films and songs without their endings.
    stems: HashMap<String, Stem>,
    texts: usize,
    others: usize,
}

#[derive(Clone, Copy)]
struct Stem {
    songs: u32,
    /// All of them are `.mts` that nobody has looked into, and may be TypeScript.
    unsure: bool,
}

impl Beside {
    /// `folder`: where they are, if that's on a disk. `None` while nobody is interested in texts, or if the folder has none: then there's
    /// nothing to decide.
    pub fn of<'a>(
        folder: Option<&Path>,
        names: impl Iterator<Item = &'a OsStr> + Clone,
    ) -> Option<Self> {
        let text = |name: &OsStr| name.to_str().and_then(super::kind_of);
        // One whose name says nothing can be known as a text, because somebody has opened it.
        let known = || folder.is_some_and(super::proven::knows_texts_in);
        if !super::enabled() || !(names.clone().any(|n| text(n).is_some()) || known()) {
            return None;
        }
        let mut here = Beside::default();
        let mut texts = Vec::new();
        for name in names.filter_map(OsStr::to_str) {
            // Those that the system hides say nothing about a folder: a home folder has dozens of them, and often nothing else.
            if name.starts_with('.') {
                continue;
            }
            let at = folder.map_or(PathBuf::from(name), |f| f.join(name));
            match classify_library_file(&at) {
                Some(LibraryItemKind::Text(_)) => texts.push(name),
                Some(LibraryItemKind::Archive(_) | LibraryItemKind::PhotoLibrary) | None => {}
                Some(_) => {
                    here.others += 1;
                    here.own(name, &at);
                }
            }
        }
        let alone = here.others == 0;
        let counts = |t: &&&str| alone || !is_subtitle(t);
        here.texts = (texts.iter().filter(|t| !here.is_sidecar(t)).filter(counts)).count();
        Some(here)
    }

    fn own(&mut self, name: &str, at: &Path) {
        let song = crate::quick_sort::is_song_name(name);
        let lower = name.to_ascii_lowercase();
        // `report.pdf` and `report.txt` are two documents. Only `report.pdf.txt` is about the PDF.
        let shares_its_stem = crate::quick_sort::shares_its_stem(at);
        if let Some((stem, _)) = lower.rsplit_once('.').filter(|_| shares_its_stem) {
            let new = Stem {
                songs: 0,
                unsure: true,
            };
            let stem = self.stems.entry(stem.to_string()).or_insert(new);
            stem.songs += u32::from(song);
            stem.unsure &= super::proven::is_unsure(at);
        }
        self.names.insert(lower, song);
    }

    /// A text file with this name is about something beside it: notes of a camera's or an editor's, captions for training, subtitles
    /// and lyrics. A `photo.html` beside `photo.jpg` is a page of its own.
    fn is_sidecar(&self, name: &str) -> bool {
        if self.names.is_empty() {
            return false;
        }
        let name = name.to_ascii_lowercase();
        let Some((mut stem, ending)) = name.rsplit_once('.') else {
            return false;
        };
        if matches!(ending, "lrc" | "cue") {
            // Two songs with one name: it's just as much the other one's, so it has a row of its own.
            let only = self.stems.get(stem).is_some_and(|s| s.songs == 1);
            return only || self.names.get(stem) == Some(&true);
        }
        if crate::quick_sort::SIDECAR_EXTS.contains(&ending) {
            let sure = self.stems.get(stem).is_some_and(|s| !s.unsure);
            return sure || self.names.contains_key(stem);
        }
        if !is_subtitle(&name) {
            return false;
        }
        // `film.en.forced.srt` belongs to `film.mkv`. Any other file has exactly the name. Each step reads the whole name, so there are
        // only so many: a name can have tens of thousands of dots, in an archive.
        let mut tags = 0;
        while !self.stems.contains_key(stem) {
            match stem.rsplit_once('.').filter(|_| tags < MOST_TAGS) {
                Some((shorter, _)) => (stem, tags) = (shorter, tags + 1),
                None => return false,
            }
        }
        true
    }

    pub fn is(&self, name: &OsStr) -> Here {
        let Some(name) = name.to_str() else {
            return Here::Else;
        };
        // A photo's `.xmp` is that, also when somebody has opened it once and Blaze knows it's a text.
        if self.is_sidecar(name) {
            Here::Sidecar
        } else if super::kind_of(name).is_none() {
            Here::Else
        } else if self.texts > self.others {
            Here::Fits
        } else {
            Here::Aside
        }
    }
}

/// The most tags between a film's name and its subtitle's ending that anybody looks through: a language, `forced`, `sdh` and the like are
/// two or three.
const MOST_TAGS: usize = 8;

fn is_subtitle(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    crate::sidecar::sidecar_codec(ending).is_some()
}

/// The texts among these files, and what each of them is in its own folder. A file is its number, something that only its folder has,
/// and its name. Empty while nobody is interested in texts.
pub fn in_their_folders<'a, F: Hash + Eq>(
    files: impl Iterator<Item = (usize, F, &'a str)>,
) -> HashMap<usize, Here> {
    let mut all = HashMap::new();
    if !super::enabled() {
        return all;
    }
    let mut folders: HashMap<F, Vec<(usize, &OsStr)>> = HashMap::new();
    for (i, folder, name) in files {
        let name = OsStr::new(crate::browse::file_name(name));
        folders.entry(folder).or_default().push((i, name));
    }
    for files in folders.values() {
        let Some(beside) = Beside::of(None, files.iter().map(|f| f.1)) else {
            continue;
        };
        let here = files.iter().map(|(i, name)| (*i, beside.is(name)));
        all.extend(here.filter(|(_, here)| *here != Here::Else));
    }
    all
}

/// Whether a text file shows where it's `here`. `code`: what was chosen for code and data.
pub fn shows(kind: TextKind, here: Here, documents: bool, code: crate::settings::AsFits) -> bool {
    match (kind, here) {
        (_, Here::Sidecar) => false,
        (TextKind::Document, _) => documents,
        (_, here) => code.or(here != Here::Aside),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Shown;
    use crate::settings::{AsFits, Settings};

    fn here(names: &[&str]) -> Vec<(String, Here)> {
        let _on = super::super::force(true);
        let all = || names.iter().map(|n| OsStr::new(*n));
        let Some(beside) = Beside::of(None, all()) else {
            return Vec::new();
        };
        all()
            .map(|n| (n.to_str().unwrap().to_string(), beside.is(n)))
            .filter(|(_, h)| *h != Here::Else)
            .collect()
    }

    fn of(all: &[(String, Here)], name: &str) -> Here {
        all.iter()
            .find(|(n, _)| n == name)
            .map_or(Here::Else, |(_, h)| *h)
    }

    /// Somebody has opened a photo's `.xmp` once, so Blaze knows that it's a text. It still belongs to the photo, goes along with it, and so has no
    /// place of its own in the viewer.
    #[test]
    fn a_photos_edits_stay_its_own_after_somebody_has_read_them() {
        let _on = super::super::force(true);
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        for name in ["p.jpg", "p.xmp", "q.xmp"] {
            std::fs::write(at(name), "<x:xmpmeta/>").unwrap();
        }
        let deck = || {
            let source = blaze_core::open::Source::Scan {
                roots: vec![dir.path().into()],
                recursive: false,
            };
            let (first, all) = (blaze_core::open::Cursor::First, crate::scan::Shown::ALL);
            let found = crate::scan::resolve_scan(&source, &first, all, None).source;
            let name = |i| found.path(i).unwrap().file_name().unwrap().to_owned();
            let mut names: Vec<_> = (0..found.len()).map(name).collect();
            names.sort();
            names
        };
        assert_eq!(deck(), ["p.jpg"]);
        for name in ["p.xmp", "q.xmp"] {
            super::super::proven::look(&at(name));
        }
        assert_eq!(
            deck(),
            ["p.jpg", "q.xmp"],
            "the other one belongs to nothing"
        );
    }

    /// A subtitle belongs to the film whose name it begins with, whatever tags follow:
    /// `film.en.forced.srt` is `film.mkv`'s. Looking for the film takes one step for each
    /// tag, and each step reads the whole name, so a name of tens of thousands of tags cost
    /// hundreds of megabytes of work for each subtitle, and a ZIP may have such names (the
    /// review of 2027-01-01: two minutes on the window's thread for a ZIP of a few megabytes).
    /// No subtitle has more than a handful of tags, so that's as far as anybody looks.
    #[test]
    fn a_subtitles_film_is_looked_for_a_few_tags_back_and_no_further() {
        let film = here(&["film.mkv", "film.en.forced.srt", "film.srt", "other.srt"]);
        assert_eq!(of(&film, "film.en.forced.srt"), Here::Sidecar);
        assert_eq!(of(&film, "film.srt"), Here::Sidecar);
        assert_ne!(of(&film, "other.srt"), Here::Sidecar);
        // As many tags as any subtitle has, and one more than anybody looks through.
        let tags = |count: usize| format!("film{}.srt", ".a".repeat(count));
        let (most, over) = (tags(MOST_TAGS), tags(MOST_TAGS + 1));
        let tagged = here(&["film.mkv", &most, &over]);
        assert_eq!(of(&tagged, &most), Here::Sidecar);
        assert_ne!(of(&tagged, &over), Here::Sidecar);

        // The ZIP of the review, a tenth of it: ten names of 60,000 letters each.
        let long: Vec<String> = (0..10)
            .map(|i| format!("{i}{}.srt", ".a".repeat(30_000)))
            .collect();
        let mut names: Vec<&str> = long.iter().map(String::as_str).collect();
        names.push("photo.jpg");
        let began = std::time::Instant::now();
        let all = here(&names);
        let took = began.elapsed();
        assert!(all.iter().all(|(_, here)| *here != Here::Sidecar));
        // It was 9 GB of hashing, which took over three seconds here (two such names: 0.64 s). Now it's a few megabytes.
        assert!(took < std::time::Duration::from_secs(1), "{took:?}");
    }

    #[test]
    fn code_shows_where_its_most_of_whats_there() {
        let project = here(&["main.rs", "lib.rs", "Cargo.toml", "logo.png", "shot.jpg"]);
        assert!(project.iter().all(|(_, h)| *h == Here::Fits));
        let trip = here(&[
            "a.jpg",
            "b.jpg",
            "c.jpg",
            "how-we-got-here.txt",
            "index.json",
        ]);
        assert!(trip.iter().all(|(_, h)| *h == Here::Aside));
        // Archives are neither.
        assert_eq!(of(&here(&["a.zip", "b.zip", "c.py"]), "c.py"), Here::Fits);
        // What the system hides doesn't make a folder one of text.
        let home = here(&[".zshrc", ".gitconfig", ".profile"]);
        assert!(home.iter().all(|(_, h)| *h == Here::Aside));
        assert_eq!(
            of(&here(&["main.rs", ".gitignore"]), ".gitignore"),
            Here::Fits
        );
    }

    /// Thousands of pictures with their captions: none of those is a document of its own, and they don't make the folder one of text.
    #[test]
    fn a_caption_belongs_to_its_picture() {
        let _songs = crate::audio::force(true);
        let mut names = Vec::new();
        for n in 0..300 {
            names.extend([format!("{n:04}.png"), format!("{n:04}.txt")]);
        }
        names.extend(
            [
                "notes.txt",
                "train.py",
                "IMG_1.HEIC",
                "img_1.heic.json",
                "film.mkv",
                "film.srt",
                "song.mp3",
                "song.lrc",
            ]
            .map(String::from),
        );
        let all = here(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let sidecars = all.iter().filter(|(_, h)| *h == Here::Sidecar).count();
        assert_eq!(sidecars, 303);
        assert_eq!(of(&all, "notes.txt"), Here::Aside);
        assert_eq!(of(&all, "train.py"), Here::Aside);
    }

    #[test]
    fn subtitles_belong_to_their_film_or_say_nothing() {
        let all = here(&["Film.mkv", "film.en.srt", "film.de.forced.srt", "film2.srt"]);
        assert_eq!(of(&all, "film.en.srt"), Here::Sidecar);
        assert_eq!(of(&all, "film.de.forced.srt"), Here::Sidecar);
        assert_eq!(of(&all, "film2.srt"), Here::Aside);
        // Without their film they don't make a folder one of text.
        let all = here(&["cover.jpg", "00011.eng.srt", "00011.fra.srt"]);
        assert!(all.iter().all(|(_, h)| *h == Here::Aside), "{all:?}");
        let all = here(&["a.srt", "b.srt"]);
        assert!(
            all.iter().all(|(_, h)| *h == Here::Fits),
            "there's nothing else to see"
        );
    }

    #[test]
    fn two_documents_with_one_name_are_two_documents() {
        let all = here(&["report.pdf", "report.txt", "a.jpg", "a.html", "readme.md"]);
        assert!(all.iter().all(|(_, h)| *h != Here::Sidecar), "{all:?}");
    }

    /// Whatever goes along with a picture when it's moved has no row of its own, and the other way around, for the endings that are text.
    #[test]
    fn its_the_same_as_what_goes_along_with_a_picture() {
        let _songs = crate::audio::force(true);
        let _on = super::super::force(true);
        for picture in [
            "IMG_1.jpg",
            "IMG_1.HEIC",
            "film.mp4",
            "song.flac",
            "report.pdf",
            "part.stl",
        ] {
            let stem = picture.rsplit_once('.').unwrap().0;
            for ending in [
                "txt",
                "json",
                "yaml",
                "yml",
                "TXT",
                "srt",
                "en.srt",
                "fr.forced.ass",
            ] {
                for name in [format!("{stem}.{ending}"), format!("{picture}.{ending}")] {
                    let siblings = [picture.to_string(), name.clone()];
                    let goes = crate::quick_sort::companions_in(picture, &siblings)
                        .iter()
                        .any(|c| c.name == name);
                    let all = here(&[picture, &name]);
                    assert_eq!(of(&all, &name) == Here::Sidecar, goes, "{picture} {name}");
                }
            }
        }
    }

    /// `module.mts` is TypeScript as often as a recording, and `module.json` a file of its own. A look into it settles that.
    #[test]
    fn a_recording_that_may_be_typescript_owns_no_texts() {
        let _on = super::super::force(true);
        let dir = tempfile::tempdir().unwrap();
        let sidecar = |names: [&str; 2]| {
            let names = names.map(OsStr::new);
            Beside::of(Some(dir.path()), names.into_iter())
                .unwrap()
                .is(names[1])
                == Here::Sidecar
        };
        let goes = |names: [&str; 2]| {
            let all = names.map(String::from);
            !crate::quick_sort::companions_at(Some(dir.path()), names[0], &all).is_empty()
        };
        for both in [&sidecar as &dyn Fn([&str; 2]) -> bool, &goes] {
            assert!(!both(["module.mts", "module.json"]));
            assert!(
                both(["module.mts", "module.en.srt"]),
                "subtitles are a film's"
            );
        }
        let say = |name: &str, kind| super::super::proven::say(&dir.path().join(name), kind);
        say(
            "film.mts",
            LibraryItemKind::Video(crate::video::VideoContainer::Avchd),
        );
        say("code.mts", LibraryItemKind::Text(TextKind::Code));
        for both in [&sidecar as &dyn Fn([&str; 2]) -> bool, &goes] {
            assert!(both(["film.mts", "film.json"]));
            assert!(!both(["code.mts", "code.json"]) && !both(["code.mts", "code.srt"]));
        }
    }

    proptest::proptest! {
        /// A text has no row of its own exactly when it goes along with something, whatever else is in the folder.
        #[test]
        fn what_has_no_row_goes_along(
            names in proptest::collection::btree_set("(a|b|ab)(\\.(en|jpg|mp3))?\\.(jpg|HEIC|dng|mp4|mts|mp3|flac|cdg|pdf|stl|ans|svg|txt|JSON|yml|xml|srt|ass|lrc|cue|md|rs|zip)", 2..9),
        ) {
            let _songs = crate::audio::force(true);
            let _on = super::super::force(true);
            let names: Vec<String> = names.into_iter().collect();
            let all = || names.iter().map(|n| OsStr::new(n.as_str()));
            let goes: std::collections::HashSet<String> = names
                .iter()
                .flat_map(|n| crate::quick_sort::companions_in(n, &names))
                .map(|c| c.name)
                .collect();
            if let Some(beside) = Beside::of(None, all()) {
                for name in names.iter().filter(|n| super::super::kind_of(n).is_some()) {
                    let alone = beside.is(OsStr::new(name)) != Here::Sidecar;
                    proptest::prop_assert_eq!(alone, !goes.contains(name), "{} in {:?}", name, &names);
                }
            }
        }
    }

    #[test]
    fn whats_chosen_counts_more_than_the_folder() {
        use TextKind::*;
        let shows = |kind, here, code| shows(kind, here, true, code);
        assert!(shows(Document, Here::Aside, AsFits::Never));
        assert!(!shows(Document, Here::Sidecar, AsFits::Always));
        assert!(
            shows(Code, Here::Fits, AsFits::Automatic)
                && !shows(Code, Here::Aside, AsFits::Automatic)
        );
        assert!(
            shows(Data, Here::Aside, AsFits::Always) && !shows(Code, Here::Fits, AsFits::Never)
        );
    }

    #[test]
    fn an_archive_lists_what_a_folder_would() {
        let _on = super::super::force(true);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("all.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for name in [
            "trip/a.jpg",
            "trip/a.txt",
            "trip/b.jpg",
            "trip/data.json",
            "trip/story.txt",
            "src/main.rs",
            "src/lib.rs",
            "src/logo.png",
        ] {
            use std::io::Write;
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"fn main() {}").unwrap();
        }
        zip.finish().unwrap();
        let all = crate::scan::open_archive(&path, None).unwrap().source;
        let names: Vec<_> = (0..all.len()).map(|i| all.name(i).to_string()).collect();
        let want = [
            "src/lib.rs",
            "src/logo.png",
            "src/main.rs",
            "trip/a.jpg",
            "trip/b.jpg",
            "trip/story.txt",
        ];
        assert_eq!(names, want);
        // And one of them can be read.
        let item = names.iter().position(|n| n == "src/main.rs").unwrap();
        assert!(matches!(
            crate::video::item_kind(all.as_ref(), item),
            LibraryItemKind::Text(TextKind::Code)
        ));
        assert_eq!(all.bytes(item).unwrap(), b"fn main() {}");
    }

    /// In the viewer and in Browse, in one go and a part at a time.
    #[test]
    fn a_folder_lists_what_it_should() {
        let _on = super::super::force(true);
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "a.jpg",
            "b.jpg",
            "c.jpg",
            "a.txt",
            "story.txt",
            "data.json",
            "run.py",
        ] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        let names = |paths: Vec<std::path::PathBuf>| {
            let name =
                |p: &std::path::PathBuf| p.file_name().unwrap().to_str().unwrap().to_string();
            paths.iter().map(name).collect::<Vec<_>>()
        };
        let viewer = |shown: Shown, at: Option<&str>| {
            let cursor = at.map_or(blaze_core::open::Cursor::First, |n| {
                blaze_core::open::Cursor::At(dir.path().join(n))
            });
            let (tx, rx) = std::sync::mpsc::channel();
            let root = dir.path().to_path_buf();
            crate::scan::stream_scan(
                vec![root.clone()],
                false,
                shown,
                cursor,
                root,
                None,
                1,
                Default::default(),
                tx,
            );
            let mut last = Vec::new();
            for (_, update) in rx {
                if let crate::scan::ScanUpdate::Batch(all) = update {
                    last = (0..all.source.len())
                        .map(|i| all.source.path(i).unwrap().to_path_buf())
                        .collect();
                }
            }
            names(last)
        };
        let settings = Settings::default();
        assert_eq!(
            viewer(settings.shown(), None),
            ["a.jpg", "b.jpg", "c.jpg", "story.txt"]
        );
        // Whoever opens a file sees it, and the others of its kind.
        assert_eq!(
            viewer(settings.shown(), Some("run.py")),
            [
                "a.jpg",
                "b.jpg",
                "c.jpg",
                "data.json",
                "run.py",
                "story.txt"
            ]
        );
        assert_eq!(
            viewer(settings.shown(), Some("a.txt")),
            ["a.jpg", "a.txt", "b.jpg", "c.jpg", "story.txt"]
        );
        let browse = |settings: &Settings| {
            let listed = crate::browse_folder::read(
                dir.path(),
                settings.browse_shown(),
                &Default::default(),
            )
            .ok()
            .unwrap();
            names(
                (0..listed.files.len())
                    .map(|i| listed.files.path(i).unwrap().to_path_buf())
                    .collect(),
            )
        };
        assert_eq!(browse(&settings), ["a.jpg", "b.jpg", "c.jpg", "story.txt"]);
        let all = Settings {
            browse_all_files: true,
            ..Settings::default()
        };
        assert_eq!(browse(&all).len(), 7);
        assert_eq!(
            viewer(all.shown(), None).len(),
            4,
            "All Files is Browse's alone"
        );
    }
}
