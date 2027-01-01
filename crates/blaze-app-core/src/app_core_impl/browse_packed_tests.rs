//! Folders inside the archive that's open (task #422). With a real ZIP, as its names come from there.

use super::tests::{filter, rows, settle, shown};
use super::*;
use crate::app_core_impl::browse_put::Put;
use crate::app_core_impl::karaoke::tests::zip;
use crate::app_core_impl::test_support::{photos_named, test_core};
use crate::browse::{At, Layout};

const TRIP: [&str; 7] = [
    "Trip/Rome/a.jpg",
    "Trip/Rome/b.jpg",
    "Trip/c.jpg",
    "Fonts/x.ttf",
    "Zoo/d.jpg",
    "cover.jpg",
    "read me.docx",
];

struct Open {
    core: AppCore,
    dir: tempfile::TempDir,
    at: PathBuf,
}

/// `trip.zip` in a folder with another photo, open in the viewer and in Browse.
fn open(names: &[&str]) -> Open {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("trip.zip");
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (*n, &b"no picture"[..])).collect();
    zip(&at, &files);
    std::fs::write(dir.path().join("beside.jpg"), b"no picture").unwrap();
    let mut core = test_core();
    core.persist_prefs = false;
    core.native_toast = true;
    core.apply_archive(crate::scan::open_archive(&at, None).unwrap());
    shown(&mut core);
    core.toggle_browse();
    settle(&mut core);
    core.effects.clear();
    Open { core, dir, at }
}

impl Open {
    fn row(&self, name: &str) -> At {
        let version = self.core.browse_view().version;
        let row = rows(&self.core).iter().position(|r| r == name);
        let row = row.unwrap_or_else(|| panic!("no {name} in {:?}", rows(&self.core)));
        At { version, row }
    }

    fn go(&mut self, folder: &str) {
        self.core.browse_to(self.at.join(folder));
        settle(&mut self.core);
    }

    /// Space, for a moment.
    fn next(&mut self) {
        let item = self.core.playlist.current().unwrap() + 1;
        self.core.thumb_jump(item);
        shown(&mut self.core);
        settle(&mut self.core);
    }

    fn on_screen(&self) -> &str {
        self.core.source.name(self.core.displayed_item.unwrap())
    }

    fn here(&self) -> Vec<String> {
        let rows = 0..self.core.browse_view().rows;
        let rows = rows.map(|r| self.core.browse_row(r).unwrap());
        rows.filter(|r| r.here).map(|r| r.name).collect()
    }
}

/// An archive is like a folder on a disk: Browse is where the photo is, and Up, Back, the path and the triangles lead through it.
#[test]
fn an_archive_has_folders() {
    let mut o = open(&TRIP);
    // The first photo is in the archive's own folder or in one of its folders, and that's what's listed.
    let folder = crate::folder_tree::folder_of(o.on_screen()).to_string();
    assert_eq!(
        o.core.browse.place,
        Place::Packed(match folder.is_empty() {
            true => o.at.clone(),
            false => o.at.join(&folder),
        })
    );
    o.core.browse_to(o.at.clone());
    settle(&mut o.core);
    assert_eq!(rows(&o.core), ["Fonts", "Trip", "Zoo", "cover.jpg"]);
    let view = o.core.browse_view();
    assert_eq!((view.title.as_str(), view.folder), ("trip.zip", None));
    // The gray numbers are there at once, as nobody has to look into anything.
    let count = |name: &str| o.core.browse_count(o.row(name).row);
    assert_eq!(
        [count("Fonts"), count("Trip"), count("Zoo")],
        [Some(0), Some(2), Some(1)]
    );
    // And how large they are: each file here has ten bytes.
    let size = |name: &str| o.core.browse_facts(o.row(name).row).and_then(|f| f.size);
    assert_eq!([size("Fonts"), size("Trip")], [Some(10), Some(30)]);
    // In with a double-click, up again, and the row is the one somebody comes from.
    let trip = o.row("Trip");
    assert!(o.core.browse_open(trip));
    settle(&mut o.core);
    assert_eq!(rows(&o.core), ["Rome", "c.jpg"]);
    assert_eq!(o.core.browse_view().title, "Trip");
    let steps = o.core.browse_crumbs();
    let names: Vec<&str> = steps.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names[names.len() - 2..], ["trip.zip", "Trip"]);
    let kinds: Vec<_> = steps
        .iter()
        .map(|s| s.kind == crate::fs_tree::CrumbKind::Archive)
        .collect();
    assert_eq!(kinds.iter().filter(|k| **k).count(), 1);
    assert!(steps[steps.len() - 2].opens && !steps[steps.len() - 1].opens);
    assert!(o.core.browse_up());
    settle(&mut o.core);
    let view = o.core.browse_view();
    assert_eq!(view.focus, Some(o.row("Trip").row));
    // From the archive's own folder up is the folder on the disk.
    assert!(o.core.browse_up());
    settle(&mut o.core);
    assert_eq!(o.core.browse.place, Place::Folder(o.dir.path().into()));
    assert_eq!(rows(&o.core), ["beside.jpg", "trip.zip"]);
    assert_eq!(o.core.browse_view().focus, Some(o.row("trip.zip").row));
    // Back, and forward.
    assert!(o.core.browse_back());
    settle(&mut o.core);
    assert_eq!(rows(&o.core), ["Fonts", "Trip", "Zoo", "cover.jpg"]);
    assert!(o.core.browse_back());
    settle(&mut o.core);
    assert_eq!(rows(&o.core), ["Rome", "c.jpg"]);
    // By a name in the path.
    o.core.browse_to_above(o.at.clone());
    settle(&mut o.core);
    assert_eq!(o.core.browse.place, Place::Packed(o.at.clone()));
    assert_eq!(o.core.browse_view().focus, Some(o.row("Trip").row));
}

/// What Blaze can't show is known a moment later, from the table of contents. The list doesn't wait for that, and the app wakes up by itself when it's there.
#[test]
fn the_rest_of_the_names_come_by_themselves() {
    let mut o = open(&TRIP);
    o.core.settings.browse_all_files = true;
    // Whoever looks into it for the first time.
    o.core.browse.names = None;
    o.core.browse_to(o.at.clone());
    let end = std::time::Instant::now() + Duration::from_secs(30);
    while let Some(wake) = o.core.tick_browse(std::time::Instant::now()) {
        assert!(std::time::Instant::now() < end);
        std::thread::sleep(wake.saturating_duration_since(std::time::Instant::now()));
        o.core.now = std::time::Instant::now();
    }
    let all = ["Fonts", "Trip", "Zoo", "cover.jpg", "read me.docx"];
    assert_eq!(rows(&o.core), all);
    let other = o.core.browse_row(o.row("read me.docx").row).unwrap();
    assert!(other.is_other && !other.here && !other.checked);
    // Opening it says that Blaze can't, and doesn't look for a file on the disk.
    let at = o.row("read me.docx");
    assert!(o.core.browse_open(at));
    assert!(!o.core.dialog_open && o.core.source.len() == 5);
}

/// The triangles, and what's selected in a folder that's closed.
#[test]
fn folders_open_in_the_list_of_an_archive() {
    let mut o = open(&TRIP);
    o.go("");
    for name in ["Trip", "Rome"] {
        let at = o.row(name);
        assert!(o.core.browse_set_open(at, true), "{name}");
        settle(&mut o.core);
    }
    assert_eq!(
        rows(&o.core),
        [
            "Fonts",
            "Trip",
            "Rome",
            "a.jpg",
            "b.jpg",
            "c.jpg",
            "Zoo",
            "cover.jpg"
        ]
    );
    let depth = |row| o.core.browse_row(row).unwrap().depth;
    assert_eq!(
        [depth(1), depth(2), depth(3), depth(5), depth(6)],
        [0, 1, 2, 1, 0]
    );
    let b = o.row("b.jpg");
    assert!(o.core.browse_click(b));
    shown(&mut o.core);
    settle(&mut o.core);
    assert_eq!(o.on_screen(), "Trip/Rome/b.jpg");
    assert_eq!(o.here(), ["b.jpg"]);
    // Closed, the photo isn't listed, and nothing in there stays selected.
    let trip = o.row("Trip");
    assert!(o.core.browse_set_open(trip, false));
    settle(&mut o.core);
    assert_eq!(rows(&o.core), ["Fonts", "Trip", "Zoo", "cover.jpg"]);
    assert_eq!(o.core.browse_view().focus, None);
    // Side by side there's only what's in the folder itself.
    o.core.browse_set_layout(Layout::Grid);
    settle(&mut o.core);
    assert_eq!(rows(&o.core), ["Fonts", "Trip", "Zoo", "cover.jpg"]);
}

/// The viewer and the list belong together, as on a disk.
#[test]
fn the_list_goes_along_in_an_archive() {
    let mut o = open(&TRIP);
    o.go("Trip/Rome");
    let a = o.row("a.jpg");
    assert!(o.core.browse_click(a));
    shown(&mut o.core);
    settle(&mut o.core);
    assert_eq!(
        (o.on_screen(), o.here()),
        ("Trip/Rome/a.jpg", vec!["a.jpg".to_string()])
    );
    o.next();
    assert_eq!(
        (o.on_screen(), o.here()),
        ("Trip/Rome/b.jpg", vec!["b.jpg".to_string()])
    );
    // The next one is in another folder, and Browse goes there.
    o.next();
    assert_eq!(o.on_screen(), "Zoo/d.jpg");
    assert_eq!(o.core.browse.place, Place::Packed(o.at.join("Zoo")));
    assert_eq!(o.here(), ["d.jpg"]);
    // Checks are the viewer's, and each folder counts its own.
    o.go("Trip");
    let c = o.row("c.jpg");
    assert!(o.core.browse_check(c, false));
    let count = |core: &AppCore| core.browse_view().checked;
    assert_eq!((count(&o.core), o.core.selection.len()), (1, 1));
    assert!(o.core.browse_row(o.row("c.jpg").row).unwrap().checked);
    filter(&mut o.core, "Rome");
    assert_eq!(o.core.browse_view().checked_hidden, 1);
    filter(&mut o.core, "");
    o.go("Trip/Rome");
    assert_eq!((count(&o.core), o.core.selection.len()), (0, 1));
}

/// "View Folder" has only that folder in the viewer. A click on a photo in another one goes there.
#[test]
fn one_folder_of_an_archive_in_the_viewer() {
    let mut o = open(&TRIP);
    o.go("Trip");
    assert_eq!(o.core.browse_opens_words(), ("View Folder".into(), true));
    let rome = o.row("Rome");
    assert!(o.core.browse_focus(rome));
    assert!(o.core.browse_view_picked());
    shown(&mut o.core);
    settle(&mut o.core);
    let names: Vec<_> = (0..o.core.source.len())
        .map(|i| o.core.source.name(i))
        .collect();
    assert_eq!(names, ["Trip/Rome/a.jpg", "Trip/Rome/b.jpg"]);
    o.go("Zoo");
    let d = o.row("d.jpg");
    assert!(o.core.browse_click(d));
    shown(&mut o.core);
    settle(&mut o.core);
    assert_eq!(
        (o.on_screen(), o.here()),
        ("Zoo/d.jpg", vec!["d.jpg".to_string()])
    );
}

/// Another file is opened: the archive isn't there any more to look into, wherever somebody has gone in it. And nothing of it stays in memory.
#[test]
fn an_archive_that_is_closed_is_left() {
    for hidden in [false, true] {
        let mut o = open(&TRIP);
        o.go("Zoo");
        let archive = Arc::downgrade(&o.core.archive_scope.as_ref().unwrap().full);
        if hidden {
            o.core.toggle_browse();
        }
        let names = photos_named(&["x.jpg", "y.jpg"]);
        o.core
            .rebuild_playlist(names, PathBuf::from("p"), None, false, 0);
        shown(&mut o.core);
        settle(&mut o.core);
        assert!(
            archive.upgrade().is_none(),
            "hidden {hidden}: it's still held"
        );
        if hidden {
            o.core.toggle_browse();
            settle(&mut o.core);
        }
        assert_eq!(rows(&o.core), ["x.jpg", "y.jpg"], "hidden {hidden}");
        // Back leads to a folder of an archive that isn't open. That's the folder the archive is in.
        while o.core.browse_back() {
            settle(&mut o.core);
            assert!(o.core.browse.packed().is_none(), "hidden {hidden}");
        }
    }
}

/// **No command changes files by a made-up path.** Everything that's done with files is tried on what's in an archive, and the folder on the disk is the same after it.
#[test]
fn nothing_in_an_archive_is_a_file_on_a_disk() {
    let mut o = open(&TRIP);
    o.go("Trip");
    let before = std::fs::read(&o.at).unwrap();
    let beside = o.dir.path().join("beside.jpg");
    let made_up = o.at.join("Trip").join("Rome");
    for name in ["Rome", "c.jpg"] {
        let at = o.row(name);
        assert!(o.core.browse_focus(at));
        assert!(o.core.browse_picked().is_empty(), "{name}");
        assert!(o.core.browse_to_trash(at).is_none(), "{name}");
        assert_eq!(o.core.browse_trash_count(), 0, "{name}");
        o.core.browse_trash_picked();
        o.core.browse_copy_picked(true);
        o.core.browse_copy_picked(false);
        assert!(o.core.browse_rename(at, "new").is_err(), "{name}");
        o.core.browse_rename_picked();
        assert!(o.core.rename_view().is_none(), "{name}");
        assert!(o.core.browse_put_checked_to().is_none(), "{name}");
    }
    assert!(o.core.browse_new_folder().is_err());
    let files = || vec![beside.clone()];
    for how in [Put::Usual, Put::Move, Put::Copy] {
        for folder in [&made_up, &o.at] {
            assert!(o.core.browse_put_does(&files(), folder, how).is_none());
            assert!(!o.core.browse_put(files(), folder, how));
            assert!(!o.core.browse_put_from_outside(files(), folder, how));
        }
        // Nor out of it.
        let out = vec![made_up.join("a.jpg")];
        assert!(!o.core.browse_put(out, o.dir.path(), how));
    }
    for moving in [false, true] {
        assert!(!o.core.browse_paste(files(), moving));
        assert!(!o.core.browse_paste_to(made_up.clone(), files(), moving));
    }
    assert!(!o.core.browse_pin(&made_up, None));
    assert!(
        o.core.browse_watched().is_empty(),
        "the system is asked about it"
    );
    settle(&mut o.core);
    assert!(!o.core.batch_running() && !o.core.dialog_open);
    assert_eq!(std::fs::read(&o.at).unwrap(), before);
    let mut left: Vec<_> = std::fs::read_dir(o.dir.path()).unwrap().collect();
    left.retain(|f| f.is_ok());
    assert_eq!(left.len(), 2, "nothing has come or gone");
}

/// Up leads out of the archive, and there's a way back in: a double-click, Return, and its address. It was open already, so nothing happened (Armin, 2026-12-31).
#[test]
fn back_into_the_archive_thats_open() {
    let mut o = open(&TRIP);
    for way in ["click", "address"] {
        o.go("");
        assert!(o.core.browse_up());
        settle(&mut o.core);
        assert_eq!(o.core.browse.place, Place::Folder(o.dir.path().into()));
        let gen = o.core.content_gen;
        if way == "click" {
            let row = o.row("trip.zip");
            assert!(o.core.browse_open(row));
        } else {
            o.core.browse_open_address();
            o.core.browse_address_typed(&o.at.display().to_string());
            o.core.browse_address_go();
        }
        settle(&mut o.core);
        assert_eq!(o.core.browse.place, Place::Packed(o.at.clone()), "{way}");
        assert_eq!(o.core.content_gen, gen, "{way}: nothing is opened again");
    }
}

/// A folder called `C:` is a folder in the archive like any other, and on Windows it was the drive itself: New Folder and Paste worked there, on real folders.
#[test]
fn a_drive_letter_leads_to_no_drive() {
    let mut o = open(&["cover.jpg", "C:/one.jpg", "C:/Users/two.jpg"]);
    o.go("");
    assert_eq!(rows(&o.core), ["C:", "cover.jpg"]);
    let c = o.row("C:");
    assert!(o.core.browse_open(c));
    settle(&mut o.core);
    assert!(o.core.browse.packed().is_some_and(|f| f.starts_with(&o.at)));
    assert_eq!(rows(&o.core), ["Users", "one.jpg"]);
    let view = o.core.browse_view();
    assert_eq!((view.title.as_str(), view.folder), ("C:", None));
    let last = o.core.browse_crumbs().pop().unwrap();
    assert_eq!(last.name, "C:");
    assert!(o.core.browse_new_folder().is_err());
    let beside = o.dir.path().join("beside.jpg");
    assert!(!o.core.browse_paste(vec![beside], false));
    // The photo in there, and back out.
    let one = o.row("one.jpg");
    assert!(o.core.browse_click(one));
    shown(&mut o.core);
    settle(&mut o.core);
    assert_eq!(
        (o.on_screen(), o.here()),
        ("C:/one.jpg", vec!["one.jpg".to_string()])
    );
    assert!(o.core.browse_up());
    settle(&mut o.core);
    assert_eq!(rows(&o.core), ["C:", "cover.jpg"]);
}

/// The path of a folder in it can be typed, and leaving the field as it was goes nowhere else.
#[test]
fn the_address_bar_knows_the_archive() {
    let mut o = open(&TRIP);
    o.go("Trip");
    o.core.browse_open_address();
    let text = o.core.browse_address().text;
    assert_eq!(Path::new(&text), o.at.join("Trip"));
    o.core
        .browse_address_typed(&o.at.join("Trip/Rome").display().to_string());
    o.core.browse_address_go();
    settle(&mut o.core);
    assert_eq!(rows(&o.core), ["a.jpg", "b.jpg"]);
}

/// Typed, it's the same folder as when somebody goes there with the mouse, whatever it's called. On Windows `trip.zip\C:` led to the real drive.
#[test]
fn a_typed_path_stays_in_the_archive() {
    let mut o = open(&[
        "cover.jpg",
        "C:/one.jpg",
        "C:/Users/two.jpg",
        "C:name/x.jpg",
        "Trip/a.jpg",
    ]);
    let slash = std::path::MAIN_SEPARATOR;
    let text = |inside: &str| {
        format!(
            "{}{slash}{}",
            o.at.display(),
            inside.replace('/', &slash.to_string())
        )
    };
    let ways = [
        ("C:", "C:", "Users"),
        ("C:/Users", "C:/Users", "two.jpg"),
        ("C:/Users/..", "C:", "Users"),
        ("C:name/", "C:name", "x.jpg"),
        // The first folder that begins like that, as on a disk.
        ("Tr", "Trip", "a.jpg"),
    ];
    let texts: Vec<_> = ways.iter().map(|w| (text(w.0), w.1, w.2)).collect();
    let nowhere = text("C:/Windows/x");
    let offered = text("C");
    for (typed, folder, first) in texts {
        o.go("");
        o.core.browse_open_address();
        o.core.browse_address_typed(&typed);
        o.core.browse_address_go();
        settle(&mut o.core);
        let names = o.core.open_archive_names().unwrap();
        let here = o.core.browse.packed().and_then(|f| names.name_of(f));
        assert_eq!(here.as_deref(), Some(folder), "{typed}");
        assert_eq!(rows(&o.core)[0], first, "{typed}");
        // The field has the real name, and leads back to where one is.
        o.core.browse_open_address();
        assert!(
            Path::new(&o.core.browse_address().text).ends_with(folder.rsplit('/').next().unwrap())
                || cfg!(windows)
        );
        assert!(!o.core.browse_address().text.contains('\u{F03A}'));
        o.core.browse_address_go();
        settle(&mut o.core);
        let here = o.core.browse.packed().and_then(|f| names.name_of(f));
        assert_eq!(here.as_deref(), Some(folder), "{typed}, once more");
    }
    // What isn't in there is nowhere, and the field stays open.
    o.go("");
    o.core.browse_open_address();
    o.core.browse_address_typed(&nowhere);
    o.core.browse_address_go();
    settle(&mut o.core);
    assert!(o.core.browse_address().open && !o.core.browse_address().trouble.is_empty());
    assert_eq!(o.core.browse.place, Place::Packed(o.at.clone()));
    // The offers are the archive's own folders.
    o.core.browse_address_typed(&offered);
    assert_eq!(o.core.browse_address().offers, ["C:", "C:name"]);
    o.core.browse_address_move(false);
    o.core.browse_address_go();
    settle(&mut o.core);
    assert!(o.core.browse.packed().is_some_and(|f| f != o.at));
}

/// The archive is closed, and Back has three places in it. All of them are the folder that the archive is in now, so somebody who's there goes past them at once: every press shows
/// something.
#[test]
fn back_past_an_archive_thats_closed() {
    // Into the archive from the folder that it's in, which is how most people get there, and from another one.
    for from_its_folder in [true, false] {
        back_past(from_its_folder);
    }
}

fn back_past(from_its_folder: bool) {
    let mut o = open(&TRIP);
    let folder = o.dir.path().to_path_buf();
    let above = folder.parent().unwrap().to_path_buf();
    o.core.browse_to(above.clone());
    settle(&mut o.core);
    if from_its_folder {
        o.core.browse_to(folder.clone());
        settle(&mut o.core);
    }
    for inside in ["", "Trip", "Trip/Rome"] {
        o.go(inside);
    }
    let names = photos_named(&["x.jpg", "y.jpg"]);
    o.core
        .rebuild_playlist(names, PathBuf::from("p"), None, false, 0);
    shown(&mut o.core);
    settle(&mut o.core);
    o.core.browse_to(folder.clone());
    settle(&mut o.core);
    let mut walk = |step: fn(&mut AppCore) -> bool, can: fn(&AppCore) -> bool| {
        let mut places = vec![o.core.browse.place.clone()];
        while can(&o.core) {
            assert!(step(&mut o.core), "it said that there's a way");
            settle(&mut o.core);
            assert_ne!(places.last(), Some(&o.core.browse.place), "{places:?}");
            places.push(o.core.browse.place.clone());
        }
        assert!(!step(&mut o.core), "it said that there's none");
        places
    };
    let back = walk(AppCore::browse_back, |c| c.browse_view().can_go_back);
    assert!(back.contains(&Place::Folder(above.clone())), "{back:?}");
    let on = walk(AppCore::browse_forward, |c| c.browse_view().can_go_forward);
    assert!(on.contains(&Place::Folder(above)), "{on:?}");
    assert_eq!(on.last(), Some(&Place::Folder(folder)));
}

/// In other capitals, as on most disks.
#[test]
fn a_typed_path_in_other_capitals() {
    let mut o = open(&["cover.jpg", "C:/Users/two.jpg", "Trip/a.jpg", "trip/b.jpg"]);
    let slash = std::path::MAIN_SEPARATOR;
    for (typed, folder) in [
        (format!("c:{slash}users"), "C:/Users"),
        // Two that differ only in that are two folders.
        ("trip".into(), "trip"),
        ("Trip".into(), "Trip"),
    ] {
        o.core.browse_open_address();
        let text = format!("{}{slash}{typed}", o.at.display());
        o.core.browse_address_typed(&text);
        o.core.browse_address_go();
        settle(&mut o.core);
        let names = o.core.open_archive_names().unwrap();
        let here = o.core.browse.packed().and_then(|f| names.name_of(f));
        assert_eq!(here.as_deref(), Some(folder), "{typed}");
    }
}

/// Linux in Windows writes U+F03A for a colon on a disk, and a ZIP of that folder has it as well. Its folder was empty in the list, and with a real `12:30` beside it the list showed that one
/// and lost the photos for good (Armin, 2026-12-31).
#[test]
fn a_folder_that_really_has_the_sign() {
    let mut o = open(&["12\u{F03A}30/a.jpg", "12:30/b.jpg", "cover.jpg"]);
    for (item, folder, file) in [(0, "12:30", "b.jpg"), (1, "12\u{F03A}30", "a.jpg")] {
        let found = (0..o.core.source.len()).find(|&i| o.core.source.name(i).ends_with(file));
        o.core.thumb_jump(found.unwrap_or(item));
        shown(&mut o.core);
        settle(&mut o.core);
        assert_eq!(rows(&o.core), [file], "{folder:?}");
        assert_eq!(o.here(), [file]);
        assert_eq!(o.core.browse_view().title, folder);
    }
}

/// Ticks until `done`.
fn until(core: &mut AppCore, what: &str, done: impl Fn(&AppCore) -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while !done(core) {
        assert!(std::time::Instant::now() < end, "never: {what}");
        core.now = std::time::Instant::now();
        core.tick();
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Another program puts an archive with other files in its place.
fn replaced(o: &Open) {
    let new = ["Other/r.jpg", "cover.jpg", "new.docx"];
    let files: Vec<(&str, &[u8])> = new.iter().map(|n| (*n, &b"another picture"[..])).collect();
    std::fs::remove_file(&o.at).unwrap();
    zip(&o.at, &files);
}

/// The host opens what the core wants opened.
fn opened_anew(o: &mut Open) {
    let name = |e: &contract::CoreEffect| format!("{e:?}").contains("trip.zip");
    assert!(o.core.effects.iter().any(name), "{:?}", o.core.effects);
    o.core.effects.clear();
    let new = crate::scan::open_archive(&o.at, None).unwrap();
    o.core.apply_archive(new);
    shown(&mut o.core);
    settle(&mut o.core);
}

/// Another program has put another archive in its place. What's on screen stays, a message says so once, and going into it again shows the new one, and never some of both (Fabio, 2026-12-31).
#[test]
fn an_archive_that_was_replaced_is_opened_anew() {
    let mut o = open(&TRIP);
    until(&mut o.core, "looked", |c| c.still_there.archive.is_known());
    o.core.toast_native = None;
    replaced(&o);
    o.core.came_to_front();
    until(&mut o.core, "said", |c| c.toast_native.is_some());
    let said = o.core.toast_native.take().unwrap().message;
    assert!(said.starts_with("trip.zip has changed."), "{said}");
    assert!(o.core.source.len() > 3, "the photos stay");
    // Told once.
    o.core.came_to_front();
    for _ in 0..30 {
        o.core.now = std::time::Instant::now();
        o.core.tick();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(o.core.toast_native.is_none());
    // Out of it and into it again.
    let folder = o.dir.path().to_path_buf();
    o.core.browse_to(folder);
    settle(&mut o.core);
    o.core.effects.clear();
    let row = o.row("trip.zip");
    assert!(o.core.browse_open(row));
    opened_anew(&mut o);
    assert_eq!(rows(&o.core), ["Other", "cover.jpg"], "Browse is in it");
}

/// Blaze has been in front all the time, as with a download. Refresh looks, and opens the new one without a message: whoever refreshes has asked (Armin, 2026-12-31).
#[test]
fn refresh_opens_an_archive_that_was_replaced() {
    let mut o = open(&TRIP);
    until(&mut o.core, "looked", |c| c.still_there.archive.is_known());
    o.core.toast_native = None;
    // The same one: nothing is opened.
    o.core.effects.clear();
    o.core.browse_refresh();
    settle(&mut o.core);
    for _ in 0..30 {
        o.core.now = std::time::Instant::now();
        o.core.tick();
        std::thread::sleep(Duration::from_millis(2));
    }
    let name = |e: &contract::CoreEffect| format!("{e:?}").contains("trip.zip");
    assert!(!o.core.effects.iter().any(name));
    replaced(&o);
    o.core.browse_refresh();
    until(&mut o.core, "opened", |c| c.effects.iter().any(name));
    opened_anew(&mut o);
    assert!(o.core.toast_native.is_none());
    assert_eq!(rows(&o.core), ["Other", "cover.jpg"]);
}

/// The message says to open it again, and View Folder is the button that's there for it. It went to the folder's old place in the new file, and showed an error (Fabio,
/// 2026-12-31).
#[test]
fn view_folder_opens_an_archive_that_was_replaced() {
    let mut o = open(&TRIP);
    until(&mut o.core, "looked", |c| c.still_there.archive.is_known());
    replaced(&o);
    o.core.toast_native = None;
    o.core.came_to_front();
    until(&mut o.core, "said", |c| c.toast_native.is_some());
    o.core.effects.clear();
    assert!(o.core.browse_view_folder(None));
    opened_anew(&mut o);
    assert_eq!(rows(&o.core), ["Other", "cover.jpg"], "Browse is in it");
}

/// Without Browse as well. Somebody holds Space from the start, another program replaces the archive, and a photo isn't there any more: that's when it's looked at. Refresh
/// opens the new one, and says so when there's none.
#[test]
fn the_viewer_notices_an_archive_that_was_replaced() {
    let mut o = open(&TRIP);
    o.core.show_browse(false);
    o.core.pointer_nav = Some(Action::Next);
    until(&mut o.core, "looked", |c| c.still_there.archive.is_known());
    o.core.pointer_nav = None;
    o.core.toast_native = None;
    let refresh = |o: &mut Open| o.core.dispatch_action(Action::Refresh);
    refresh(&mut o);
    until(&mut o.core, "the same", |c| c.toast_native.is_some());
    let said = o.core.toast_native.take().unwrap().message;
    assert_eq!(said, "trip.zip hasn't changed");
    replaced(&o);
    o.core.present_failed(0);
    until(&mut o.core, "said", |c| c.toast_native.is_some());
    let said = o.core.toast_native.take().unwrap().message;
    assert!(said.starts_with("trip.zip has changed."), "{said}");
    o.core.effects.clear();
    refresh(&mut o);
    opened_anew(&mut o);
    assert!(o.core.toast_native.is_none());
    let name = |i| crate::engine::file_name_of(o.core.source.name(i));
    let there: Vec<String> = (0..o.core.source.len()).map(name).collect();
    assert_eq!(there, ["cover.jpg", "r.jpg"]);
}

/// What's left out of an archive's deck is of two kinds. Data among photos is only left aside for now, and all of it comes when somebody opens one such file.
/// A photo's caption is part of its photo: it brought every other caption with it, too, and from then on each was a stop of its own between the photos (the
/// review of 2027-01-01). Now data brings data, and a caption that somebody opens comes alone.
#[test]
fn opening_data_in_an_archive_brings_no_captions() {
    let names = ["a.jpg", "a.txt", "b.jpg", "b.txt", "data.json", "log.csv"];
    let mut o = open(&names);
    assert_eq!(rows(&o.core), ["a.jpg", "b.jpg"]);
    o.core.settings.browse_all_files = true;
    o.core.browse.names = None;
    o.core.browse_refresh();
    settle(&mut o.core);
    while rows(&o.core).len() < names.len() {
        o.core.now = std::time::Instant::now();
        o.core.tick_browse(o.core.now);
        std::thread::sleep(Duration::from_millis(1));
    }
    let deck = |o: &Open| -> Vec<String> {
        let name = |i| crate::engine::file_name_of(o.core.source.name(i)).to_string();
        (0..o.core.source.len()).map(name).collect()
    };
    let at = o.row("data.json");
    assert!(o.core.browse_click(at));
    shown(&mut o.core);
    settle(&mut o.core);
    assert_eq!(o.on_screen(), "data.json");
    assert_eq!(deck(&o), ["a.jpg", "b.jpg", "data.json", "log.csv"]);
    // A caption can be opened, too: it's a text. It comes alone.
    let at = o.row("a.txt");
    assert!(o.core.browse_click(at));
    shown(&mut o.core);
    settle(&mut o.core);
    assert_eq!(o.on_screen(), "a.txt");
    assert_eq!(
        deck(&o),
        ["a.jpg", "a.txt", "b.jpg", "data.json", "log.csv"]
    );
}

/// An archive's data among its photos isn't listed. With all files it is, and then it opens like any text and brings the others with it.
#[test]
fn data_thats_left_aside_opens_from_an_archive() {
    let names = [
        "a.jpg",
        "b.jpg",
        "c.jpg",
        "data.json",
        "log.csv",
        "note.txt",
        "plan.docx",
        // A text by its name, which an archive doesn't know: only with an ending is a file in one.
        "README",
    ];
    let mut o = open(&names);
    assert_eq!(rows(&o.core), ["a.jpg", "b.jpg", "c.jpg", "note.txt"]);
    o.core.settings.browse_all_files = true;
    o.core.browse.names = None;
    o.core.browse_refresh();
    settle(&mut o.core);
    while rows(&o.core).len() < names.len() {
        o.core.now = std::time::Instant::now();
        o.core.tick_browse(o.core.now);
        std::thread::sleep(Duration::from_millis(1));
    }
    let other = |o: &Open, name| o.core.browse_row(o.row(name).row).unwrap().is_other;
    assert!(!other(&o, "data.json") && other(&o, "plan.docx") && other(&o, "README"));
    // Clicking that one shows no other file in its place.
    let before = o.on_screen().to_string();
    o.core.browse_click(o.row("README"));
    settle(&mut o.core);
    assert_eq!((o.on_screen(), o.core.source.len()), (&*before, 4));
    let at = o.row("data.json");
    assert!(o.core.browse_click(at));
    shown(&mut o.core);
    settle(&mut o.core);
    assert_eq!(o.on_screen(), "data.json");
    assert_eq!(
        o.core.source.len(),
        6,
        "the other data comes along, and the document doesn't"
    );
    assert_eq!(o.core.source.bytes(3).unwrap(), b"no picture");
}
