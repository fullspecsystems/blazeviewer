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

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::hash::Hash;
use std::path::Path;

use super::names::TextKind;
use crate::media::Media;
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

/// The names in a folder that a text file could be about, and what most of them are.
#[derive(Default)]
pub struct Beside {
    /// In small letters: the whole name of each picture, film, song, PDF and model.
    names: HashSet<String>,
    /// The names of pictures, films and songs without their endings.
    stems: HashSet<String>,
    texts: usize,
    others: usize,
}

impl Beside {
    /// `None` while nobody is interested in texts, or if the folder has none: then there's nothing to decide.
    pub fn of<'a>(names: impl Iterator<Item = &'a OsStr> + Clone) -> Option<Self> {
        let text = |name: &OsStr| name.to_str().and_then(super::kind_of);
        if !super::enabled() || !names.clone().any(|n| text(n).is_some()) {
            return None;
        }
        let mut here = Beside::default();
        let mut texts = Vec::new();
        for name in names.filter_map(OsStr::to_str) {
            // Those that the system hides say nothing about a folder: a home folder has dozens of them, and often nothing else.
            if name.starts_with('.') {
                continue;
            }
            match classify_library_file(Path::new(name)) {
                Some(LibraryItemKind::Text(_)) => texts.push(name),
                Some(LibraryItemKind::Archive(_) | LibraryItemKind::PhotoLibrary) | None => {}
                Some(kind) => {
                    here.others += 1;
                    let shares_its_stem = shares_its_stem(name, kind);
                    let name = name.to_ascii_lowercase();
                    if let Some((stem, _)) = name.rsplit_once('.').filter(|_| shares_its_stem) {
                        here.stems.insert(stem.to_string());
                    }
                    here.names.insert(name);
                }
            }
        }
        let alone = here.others == 0;
        let counts = |t: &&&str| alone || !is_subtitle(t);
        here.texts = texts
            .iter()
            .filter(|t| !here.is_sidecar(t))
            .filter(counts)
            .count();
        Some(here)
    }

    /// A text file with this name is about something beside it.
    fn is_sidecar(&self, name: &str) -> bool {
        if self.names.is_empty() || !may_be_one(name) {
            return false;
        }
        let name = name.to_ascii_lowercase();
        let Some((mut stem, _)) = name.rsplit_once('.') else {
            return false;
        };
        // `film.en.forced.srt` belongs to `film.mkv`. Any other file has exactly the name.
        while is_subtitle(&name) && !self.stems.contains(stem) {
            match stem.rsplit_once('.') {
                Some((shorter, _)) => stem = shorter,
                None => return false,
            }
        }
        self.stems.contains(stem) || self.names.contains(stem)
    }

    pub fn is(&self, name: &OsStr) -> Here {
        let Some(name) = name.to_str().filter(|n| super::kind_of(n).is_some()) else {
            return Here::Else;
        };
        if self.is_sidecar(name) {
            Here::Sidecar
        } else if self.texts > self.others {
            Here::Fits
        } else {
            Here::Aside
        }
    }
}

fn is_subtitle(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    crate::sidecar::sidecar_codec(ending).is_some()
}

/// Endings that say something about a file with the same name: notes of a camera's or an editor's, captions for training, subtitles
/// and lyrics. A `photo.html` beside `photo.jpg` is a page of its own.
fn may_be_one(name: &str) -> bool {
    const ABOUT: &[&str] = &[
        "txt", "json", "yaml", "yml", "xml", "srt", "vtt", "ass", "ssa", "lrc", "cue",
    ];
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    ABOUT.iter().any(|a| a.eq_ignore_ascii_case(ending))
}

/// `report.pdf` and `report.txt` are two documents. Only `report.pdf.txt` is about the PDF.
fn shares_its_stem(name: &str, kind: LibraryItemKind) -> bool {
    matches!(
        Media::of_name(name, kind),
        Media::Photo | Media::Video | Media::Audio
    )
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
        let Some(beside) = Beside::of(files.iter().map(|f| f.1)) else {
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
        let Some(beside) = Beside::of(all()) else {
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
