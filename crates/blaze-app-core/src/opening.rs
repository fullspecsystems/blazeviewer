//! **What somebody handed over, and what to open for it** (task #322): paths from the command line, Finder or Explorer,
//! a drop or the Open dialog.
//!
//! Telling a folder from a file takes a look at the disk. The computer's own answers at once. A share that has stopped
//! answering takes minutes, so there a worker looks, and what was open stays on screen meanwhile. The `AppCore` half is
//! `app_core_impl/opening.rs`.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use blaze_core::open::{plan_with, Cursor, LaunchInput, OpenPlan, Source};

use crate::readers::{Place, Readers};
use crate::scan::{opens_as_folder, resolve_playlist, Resolved, Shown};

/// What to open, once somebody has looked.
pub enum Answer {
    Plan(OpenPlan),
    /// A list of files doesn't need a scan, so it's ready.
    List(Resolved),
    /// Nothing of it is there.
    Nothing,
}

/// What a drive had to say.
pub struct Found {
    pub(crate) answer: Answer,
    /// So many of what was handed over aren't there, or the drive has given up.
    pub(crate) missing: usize,
    pub(crate) of: usize,
}

/// A drive has been asked what's there.
pub struct Opening {
    /// The first of what was handed over, for the pill.
    pub(crate) name: String,
    pub(crate) asked: Instant,
    pub(crate) answer: Receiver<Found>,
    /// Whether the Open dialog may begin in this folder the next time (ADR-022).
    pub(crate) remember: bool,
}

/// Absolute, since a bare `a.jpg` from a terminal has no folder to browse (task #238). Asks nobody.
pub fn absolute(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let named = paths.into_iter().filter(|p| !p.as_os_str().is_empty());
    named
        .map(|p| std::path::absolute(&p).unwrap_or(p))
        .collect()
}

/// Whether all of them are on the computer's own disk. Goes by the paths, see [`Place::of`].
pub fn all_here(paths: &[PathBuf]) -> bool {
    paths.iter().all(|p| Place::of(p) == Place::Here)
}

/// Tell folders and archives from files, which asks the disk. Paths as [`absolute`] gives them.
pub fn classify(paths: Vec<PathBuf>) -> LaunchInput {
    let looked = paths.into_iter().map(|p| (opens_as_folder(&p), p));
    sort(looked.collect())
}

/// Each with whether it opens as a folder.
fn sort(looked: Vec<(bool, PathBuf)>) -> LaunchInput {
    let (folders, mut paths): (Vec<bool>, Vec<PathBuf>) = looked.into_iter().unzip();
    match &paths[..] {
        [] => return LaunchInput::Empty,
        [_] if folders[0] => return LaunchInput::Directory(paths.remove(0)),
        // Opens to what's inside, not to its folder.
        [one] if blaze_source::archive_kind(one).is_some() => {
            return LaunchInput::Archive(paths.remove(0))
        }
        [_] => return LaunchInput::Files(paths),
        _ => {}
    }
    // Only the first folder opened once, and folders among files were left out, though the button said "View 3 Folders" (the owner, 2026-12-30).
    match folders.contains(&true) {
        true => LaunchInput::Together(paths),
        false => LaunchInput::Files(paths),
    }
}

/// What to open for these paths, which asks the disk. `folder_recursive` is the setting, and it's about folders: one
/// file opens just its own folder (task #230). A `--recursive` or `--no-recursive` that was typed goes for both.
pub fn plan(paths: Vec<PathBuf>, folder_recursive: bool, typed: Option<bool>) -> OpenPlan {
    plan_for(classify(with_its_song(paths)), folder_recursive, typed)
}

/// Whoever opens a song's karaoke graphics wants the song. By themselves they're a file like any other.
fn with_its_song(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    if let [one] = &mut paths[..] {
        let graphics = one.to_str().is_some_and(crate::karaoke::is_graphics);
        if let Some(song) = graphics.then(|| crate::karaoke::song_with(one)).flatten() {
            *one = song;
        }
    }
    paths
}

fn plan_for(input: LaunchInput, folder_recursive: bool, typed: Option<bool>) -> OpenPlan {
    let mut plan = plan_with(input, typed.unwrap_or(folder_recursive));
    if let (Some(flag), Source::Scan { recursive, .. }) = (typed, &mut plan.source) {
        *recursive = flag;
    }
    plan
}

/// All that has to be asked before the window can go on by itself. A drive that has gone takes long to say so, and what was
/// open before is worth more than a deck of errors, so each is looked at, once, and only what's there opens.
pub(crate) fn find(
    paths: Vec<PathBuf>,
    folder_recursive: bool,
    typed: Option<bool>,
    shown: Shown,
) -> Found {
    let paths = with_its_song(paths);
    let of = paths.len();
    let look = |path: PathBuf| {
        let is_dir = path.metadata().ok()?.is_dir();
        Some((is_dir && !blaze_source::is_photo_library(&path), path))
    };
    let there: Vec<_> = paths.into_iter().filter_map(look).collect();
    let missing = of - there.len();
    let mut plan = plan_for(sort(there), folder_recursive, typed);
    // What's left of several files is still what somebody chose. One file alone would open its whole folder.
    if let (true, Cursor::At(file)) = (of > 1, &plan.cursor) {
        plan.source = Source::Explicit(vec![file.clone()]);
        plan.cursor = Cursor::First;
    }
    let answer = match plan.source {
        _ if missing == of => Answer::Nothing,
        // The size of each archive in the list is asked for, too.
        Source::Explicit(_) => Answer::List(resolve_playlist(&plan.source, &plan.cursor, shown)),
        _ => Answer::Plan(plan),
    };
    Found {
        answer,
        missing,
        of,
    }
}

/// The first of these that isn't there, for a typo on the command line. The window comes up after that, so other drives
/// get a moment between them, and whatever they haven't answered by then counts as being there.
pub fn first_missing(paths: &[PathBuf]) -> Option<PathBuf> {
    const LONG_ENOUGH: Duration = Duration::from_millis(300);
    let full = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let (here, away): (Vec<_>, Vec<_>) =
        (paths.iter().cloned()).partition(|p| Place::of(&full(p)) == Place::Here);
    let missing = |paths: Vec<PathBuf>| paths.into_iter().find(|p| !p.exists());
    missing(here).or_else(|| {
        let place = Place::of(&full(away.first()?));
        Readers::default().answer_within(place, LONG_ENOUGH, move || missing(away))?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(p: &str) -> PathBuf {
        std::path::absolute(p).unwrap()
    }

    fn given(paths: &[&str]) -> LaunchInput {
        classify(absolute(paths.iter().map(PathBuf::from).collect()))
    }

    #[test]
    fn files_archives_and_nothing_are_told_apart() {
        assert_eq!(given(&[]), LaunchInput::Empty);
        assert_eq!(given(&[""]), LaunchInput::Empty);
        let two = LaunchInput::Files(vec![full("a.jpg"), full("b.png")]);
        assert_eq!(given(&["a.jpg", "b.png"]), two, "nobody's there, so files");
        assert_eq!(
            given(&["/photos/trip.zip"]),
            LaunchInput::Archive(full("/photos/trip.zip"))
        );
        assert_eq!(given(&["A.ZIP"]), LaunchInput::Archive(full("A.ZIP")));
        let among = LaunchInput::Files(vec![full("a.jpg"), full("b.zip")]);
        assert_eq!(given(&["a.jpg", "b.zip"]), among, "just one of the files");
    }

    #[test]
    fn folders_are_told_from_files() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (dir.path().join("one"), dir.path().join("two.zip"));
        let photo = dir.path().join("a.jpg");
        std::fs::create_dir(&one).unwrap();
        std::fs::create_dir(&two).unwrap();
        std::fs::write(&photo, "").unwrap();
        let of = |paths: &[&PathBuf]| classify(paths.iter().map(|p| p.to_path_buf()).collect());
        assert_eq!(of(&[&two]), LaunchInput::Directory(two.clone()));
        let all = |paths: &[&PathBuf]| paths.iter().map(|p| p.to_path_buf()).collect();
        assert_eq!(of(&[&one, &two]), LaunchInput::Together(all(&[&one, &two])));
        let three = [&one, &photo, &two];
        assert_eq!(of(&three), LaunchInput::Together(all(&three)));
        assert_eq!(
            of(&[&photo, &photo]),
            LaunchInput::Files(all(&[&photo, &photo]))
        );
    }

    /// Task #256: it's a folder on disk, but opens like a file, alone or in a drop.
    #[test]
    fn a_photo_library_opens_like_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("Photos Library.photoslibrary");
        std::fs::create_dir_all(library.join("originals")).unwrap();
        let alone = plan(vec![library.clone()], true, None);
        assert_eq!(alone.cursor, Cursor::At(library.clone()));
        let roots = vec![dir.path().to_path_buf()];
        let recursive = false;
        assert_eq!(alone.source, Source::Scan { roots, recursive });
        let both = vec![dir.path().join("a.jpg"), library];
        assert_eq!(
            plan(both.clone(), true, None).source,
            Source::Explicit(both)
        );
    }

    /// Task #230: the setting reaches a folder, never one file's folder. What was typed reaches both.
    #[test]
    fn one_file_opens_just_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, file) = (dir.path().to_path_buf(), dir.path().join("a.jpg"));
        let deep = |path: &PathBuf, setting, typed| match plan(vec![path.clone()], setting, typed) {
            OpenPlan {
                source: Source::Scan { recursive, .. },
                ..
            } => recursive,
            other => panic!("expected a scan, got {other:?}"),
        };
        for setting in [true, false] {
            assert!(!deep(&file, setting, None), "one file, setting {setting}");
            assert_eq!(deep(&folder, setting, None), setting, "a folder");
            let both = plan(vec![folder.clone(), folder.clone()], setting, None);
            let as_set =
                matches!(both.source, Source::Scan { recursive, .. } if recursive == setting);
            assert!(as_set, "and several");
            for typed in [true, false] {
                assert_eq!(deep(&file, setting, Some(typed)), typed);
                assert_eq!(deep(&folder, setting, Some(typed)), typed);
            }
        }
    }

    /// Task #238.
    #[test]
    fn a_bare_file_name_opens_its_folder() {
        let bare = plan(absolute(vec!["a.jpg".into()]), true, None);
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(bare.cursor, Cursor::At(cwd.join("a.jpg")));
        let (roots, recursive) = (vec![cwd], false);
        assert_eq!(bare.source, Source::Scan { roots, recursive });
    }

    /// Two photos were chosen and one is gone: the other opened its whole folder, which nobody had chosen.
    #[test]
    fn what_is_left_of_a_selection_stays_one() {
        let dir = tempfile::tempdir().unwrap();
        let (chosen, private) = (dir.path().join("a.jpg"), dir.path().join("b.jpg"));
        for photo in [&chosen, &private] {
            std::fs::write(photo, "").unwrap();
        }
        let gone = dir.path().join("gone.jpg");
        let shown = crate::settings::Settings::default().shown();
        let open = |paths: &[&PathBuf]| {
            let paths = paths.iter().map(|p| p.to_path_buf()).collect();
            find(paths, true, None, shown)
        };
        let found = open(&[&gone, &chosen]);
        assert_eq!((found.missing, found.of), (1, 2));
        let Answer::List(list) = found.answer else {
            panic!("it opened the folder");
        };
        assert_eq!(list.source.len(), 1);
        assert_eq!(list.source.path(0), Some(chosen.as_path()));
        // One file by itself still opens its folder, and a folder is a folder.
        assert!(matches!(open(&[&chosen]).answer, Answer::Plan(_)));
        let folder = dir.path().to_path_buf();
        assert!(matches!(open(&[&gone, &folder]).answer, Answer::Plan(_)));
    }

    #[test]
    fn a_typo_is_found_here_and_on_another_drive() {
        let dir = tempfile::tempdir().unwrap();
        let there = dir.path().join("a.jpg");
        std::fs::write(&there, "").unwrap();
        let typo = dir.path().join("b.jpg");
        assert_eq!(first_missing(&[]), None);
        assert_eq!(first_missing(&[there.clone(), there.clone()]), None);
        assert_eq!(first_missing(&[there.clone(), typo.clone()]), Some(typo));
        let away = crate::readers::elsewhere("a.jpg");
        assert_eq!(first_missing(&[there, away.clone()]), Some(away));
    }
}
