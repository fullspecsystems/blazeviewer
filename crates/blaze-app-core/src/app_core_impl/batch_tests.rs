//! With real files in a folder of their own. The Trash is a folder too (`delete::test_trash`).

use super::*;
use crate::app_core_impl::test_support::test_core;
use crate::file_stamp::FileStamp;
use crate::quick_sort::QuickSortSlot;
use std::collections::BTreeMap;

pub(in crate::app_core_impl) struct Folder(pub PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(in crate::app_core_impl) struct Rig {
    pub core: AppCore,
    pub dir: Folder,
}

/// `names` open as a deck, the first one on screen. Slot 1 moves to "keepers", slot 2 copies to
/// "prints".
pub(in crate::app_core_impl) fn rig(test: &str, names: &[&str]) -> Rig {
    // Two tests with one name ran side by side, and one took the other's files away (2027-01-01).
    static RIGS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = RIGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("blaze_batch_{test}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let photos = dir.join("photos");
    std::fs::create_dir_all(&photos).unwrap();
    let paths: Vec<_> = names.iter().map(|n| photos.join(n)).collect();
    for path in &paths {
        std::fs::write(path, path.file_name().unwrap().as_encoded_bytes()).unwrap();
    }
    let mut core = test_core();
    core.native_toast = true;
    core.persist_prefs = false;
    for (i, (to, mode)) in [("keepers", SortMode::Move), ("prints", SortMode::Copy)]
        .into_iter()
        .enumerate()
    {
        core.settings.quick_sort[i] = QuickSortSlot {
            folder: Some(dir.join(to)),
            label: String::new(),
            mode,
        };
    }
    core.rebuild_playlist(Arc::new(FsSource::new(paths)), photos, None, false, 0);
    let mut rig = Rig {
        core,
        dir: Folder(dir),
    };
    rig.shown();
    rig
}

impl Rig {
    pub(in crate::app_core_impl) fn shown(&mut self) {
        self.core.displayed_item = self.core.playlist.current();
        self.core.target_item = self.core.displayed_item;
        self.core.presented_epoch = Some(self.core.epoch);
        self.core.redraw_pending = false;
    }

    /// Open another folder. If it isn't there yet, it's made, with these files in it.
    fn open(&mut self, folder: &str, names: &[&str]) {
        let root = self.dir.0.join(folder);
        if !root.exists() {
            std::fs::create_dir_all(&root).unwrap();
            for name in names {
                std::fs::write(root.join(name), name).unwrap();
            }
        }
        let paths = self.files(folder).iter().map(|n| root.join(n)).collect();
        let deck = Arc::new(FsSource::new(paths));
        (self.core).rebuild_playlist(deck, root.clone(), Some(root), false, 0);
        self.shown();
    }

    /// Read the open folder again, if Blaze has asked for it.
    fn rescan(&mut self) {
        if rescans(&mut self.core) {
            let folder = self.core.root.file_name().unwrap().to_os_string();
            self.open(folder.to_str().unwrap(), &[]);
        }
    }

    /// Delete one as Del does, with the tests' own Trash, and let it leave the deck.
    #[cfg(target_os = "macos")]
    pub(in crate::app_core_impl) fn trash_one(&mut self, name: &str) {
        let index = self.deck().iter().position(|n| n == name).unwrap();
        let path = self.core.source.path(index).unwrap().to_path_buf();
        let handle = crate::delete::test_trash(&path).unwrap().unwrap();
        self.core.undo_stack.push(UndoAction::Deletion {
            index: Some(index),
            name: name.into(),
            path,
            handle,
            movie: None,
            checked: false,
        });
        self.core.leave_deck(&HashSet::from([index]), Some(0));
        self.shown();
    }

    pub(in crate::app_core_impl) fn select(&mut self, names: &[&str]) {
        for name in names {
            let item = self.deck().iter().position(|n| n == name).unwrap();
            if !self.core.is_selected(item) {
                self.core.click_selected(item, false);
            }
        }
    }

    /// Until every file is done.
    pub(in crate::app_core_impl) fn settle(&mut self) {
        let end = Instant::now() + Duration::from_secs(20);
        while self.core.batch_running() {
            self.core.poll_quick_sort();
            assert!(Instant::now() < end, "a batch never ended");
            std::thread::sleep(Duration::from_micros(200));
        }
        self.shown();
    }

    /// Until one that's sorted by itself is done.
    fn finish_sorting(&mut self) {
        let end = Instant::now() + Duration::from_secs(20);
        while self
            .core
            .quick_sort_queue
            .as_ref()
            .is_some_and(|q| q.busy())
        {
            self.core.poll_quick_sort();
            assert!(Instant::now() < end, "it never ended");
            std::thread::sleep(Duration::from_micros(200));
        }
        self.core.flush_pending_delete();
        self.shown();
    }

    pub(in crate::app_core_impl) fn deck(&self) -> Vec<String> {
        let s = &self.core.source;
        let name = |i| {
            s.path(i)
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .to_string()
        };
        (0..s.len()).map(name).collect()
    }

    fn selected(&self) -> Vec<String> {
        let deck = self.deck();
        self.core
            .selection
            .items()
            .iter()
            .map(|&i| deck[i].clone())
            .collect()
    }

    fn here(&self) -> Option<String> {
        self.core.playlist.current().map(|i| self.deck()[i].clone())
    }

    /// What's in a folder, sorted. Every file still holds its first name.
    pub(in crate::app_core_impl) fn files(&self, folder: &str) -> Vec<String> {
        let Ok(dir) = std::fs::read_dir(self.dir.0.join(folder)) else {
            return Vec::new();
        };
        let files = dir.filter_map(|e| e.ok()).filter(|e| e.path().is_file());
        let mut names: Vec<_> = files
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    pub(in crate::app_core_impl) fn said(&self) -> &str {
        self.core
            .toast_native
            .as_ref()
            .map_or("", |t| t.message.as_str())
    }

    pub(in crate::app_core_impl) fn undo_title(&self) -> Option<String> {
        self.core.undo_stack.last().map(UndoAction::menu_label)
    }

    fn asked(&mut self) -> Option<String> {
        let effects = std::mem::take(&mut self.core.effects);
        effects.into_iter().find_map(|e| match e {
            contract::CoreEffect::ShowDeleteConfirm { name, .. } => Some(name),
            _ => None,
        })
    }

    /// Every checked file goes to the Trash, and somebody says yes if it's asked whether they should.
    pub(in crate::app_core_impl) fn trash_checked(&mut self) {
        self.core.dispatch_action(Action::DeleteSelected);
        if self.core.dialog_open && self.core.selection.to_trash.is_some() {
            let first = |e: &contract::CoreEffect| {
                matches!(
                    e,
                    contract::CoreEffect::ShowDeleteConfirm { to_trash: true, .. }
                )
            };
            self.core.effects.retain(|e| !first(e));
            self.answer(true);
        }
    }

    fn answer(&mut self, yes: bool) {
        self.core.dialog_open = false;
        self.core.handle(contract::CoreEvent::DialogResolved(
            contract::DialogResult::ConfirmAnswered(yes),
        ));
    }
}

const ABCDE: [&str; 5] = ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"];

#[test]
fn many_photos_move_with_one_command_and_come_back_with_one_undo() {
    let mut r = rig("move", &ABCDE);
    r.core.playlist.jump_to(2);
    r.shown();
    r.select(&["b.jpg", "d.jpg", "e.jpg"]);
    r.core.show_only_selected(true);
    r.core.sort_selected(0);
    assert_eq!(r.deck(), ["a.jpg", "c.jpg"], "they leave at once");
    assert_eq!(r.here().unwrap(), "c.jpg", "the photo on screen stays");
    assert!(r.selected().is_empty() && !r.core.selection.only);
    r.core.undo();
    assert_eq!(r.said(), "Still working on the last command");
    r.settle();
    assert_eq!(r.said(), "3 photos moved to keepers");
    assert_eq!(r.files("keepers"), ["b.jpg", "d.jpg", "e.jpg"]);
    assert_eq!(r.files("photos"), ["a.jpg", "c.jpg"]);
    assert_eq!(r.undo_title().unwrap(), "Undo Move 3 Photos");
    r.core.undo();
    r.settle();
    assert_eq!(r.said(), "3 photos back where they were");
    assert_eq!(r.deck(), ABCDE, "each in its old place");
    assert_eq!(
        r.selected(),
        ["b.jpg", "d.jpg", "e.jpg"],
        "and still selected"
    );
    assert_eq!(r.files("photos"), ABCDE);
    assert!(r.files("keepers").is_empty());
    assert_eq!(r.undo_title(), None);
}

#[test]
fn a_copy_leaves_the_photos_where_they_are() {
    let mut r = rig("copy", &ABCDE);
    r.select(&["a.jpg", "b.jpg"]);
    r.core.sort_selected(1);
    assert_eq!(r.deck(), ABCDE);
    r.settle();
    assert_eq!(r.said(), "2 photos copied to prints");
    assert_eq!((r.files("prints").len(), r.files("photos").len()), (2, 5));
    let still = "somebody may want them for something else as well (the owner, 2026-12-30)";
    assert_eq!(r.selected(), ["a.jpg", "b.jpg"], "{still}");
    r.core.undo();
    r.settle();
    assert_eq!((r.files("prints").len(), r.files("photos").len()), (0, 5));
    assert_eq!(r.deck(), ABCDE);
}

/// The Mac's sound for the Trash: once for a command, however many files it's about. Undoing it has another one.
#[test]
fn the_trash_sounds_once_for_a_command() {
    let sounds = |r: &mut Rig| {
        let sound = |e| match e {
            contract::CoreEffect::TrashSound { undone } => Some(undone),
            _ => None,
        };
        r.core
            .effects
            .drain(..)
            .filter_map(sound)
            .collect::<Vec<_>>()
    };
    let mut r = rig("sound", &ABCDE);
    r.select(&["a.jpg", "b.jpg", "e.jpg"]);
    r.trash_checked();
    assert!(sounds(&mut r).is_empty(), "not before it's done");
    r.settle();
    // Elsewhere nothing says where the file is in the tests' own bin, so there's nothing to undo, and Blaze can't tell.
    if cfg!(target_os = "macos") {
        assert_eq!(sounds(&mut r), [false]);
        r.core.undo();
        r.settle();
        assert_eq!(sounds(&mut r), [true]);
        // Renaming one and taking that back is none.
        let a = r.core.source.path(0).unwrap().to_path_buf();
        r.core.rename_file(&a, "z.jpg").unwrap();
        r.settle();
        r.core.undo();
        r.settle();
        assert!(sounds(&mut r).is_empty());
        // Whoever has muted Blaze hears nothing.
        r.core.settings.mute_live_audio = true;
        r.select(&["b.jpg"]);
        r.trash_checked();
        r.settle();
        assert!(sounds(&mut r).is_empty());
    }
}

#[test]
fn everything_selected_goes_to_the_trash() {
    let mut r = rig("trash", &ABCDE);
    r.select(&["a.jpg", "b.jpg", "e.jpg"]);
    r.trash_checked();
    assert_eq!(
        (r.deck(), r.here().unwrap()),
        (vec!["c.jpg".into(), "d.jpg".into()], "c.jpg".into())
    );
    r.settle();
    assert_eq!(
        r.said(),
        format!("3 photos moved to the {}", crate::batch::TRASH)
    );
    assert_eq!(r.files("photos"), ["c.jpg", "d.jpg"]);
    assert_eq!(r.files("photos/.test-trash").len(), 3);
    // Only the Mac's Trash can be stood in for here.
    if cfg!(target_os = "macos") {
        assert_eq!(r.undo_title().unwrap(), "Undo Delete 3 Photos");
        r.core.undo();
        r.settle();
        assert_eq!(
            (r.deck(), r.files("photos")),
            (r.files("photos"), ABCDE.map(String::from).to_vec())
        );
        assert_eq!(
            r.here().unwrap(),
            "a.jpg",
            "it goes to the first one that's back"
        );
    }
}

#[test]
fn trashing_all_of_them_leaves_an_empty_window_that_undo_fills_again() {
    let mut r = rig("all", &ABCDE);
    r.select(&ABCDE);
    r.core.sort_selected(0);
    assert!(r.core.source.is_empty());
    r.settle();
    r.core.undo();
    r.settle();
    assert_eq!(
        (r.deck(), r.selected()),
        (r.files("photos"), ABCDE.map(String::from).to_vec())
    );
}

/// One of them can't go. It keeps its place, whatever left around it.
#[test]
fn a_photo_that_stays_comes_back_selected() {
    let names = ["a.jpg", "b.jpg", "c-stuck.jpg", "d.jpg", "e.jpg"];
    let mut r = rig("stays", &names);
    r.select(&["b.jpg", "c-stuck.jpg"]);
    r.trash_checked();
    r.core.dialog_open = true; // so that it only says so
    assert_eq!(r.deck(), ["a.jpg", "d.jpg", "e.jpg"]);
    r.settle();
    let said = format!(
        "1 of 2 photos couldn't be moved to the {}",
        crate::batch::TRASH
    );
    assert!(r.said().starts_with(&said), "{}", r.said());
    assert_eq!(r.deck(), ["a.jpg", "c-stuck.jpg", "d.jpg", "e.jpg"]);
    assert_eq!(r.selected(), ["c-stuck.jpg"]);
    if cfg!(target_os = "macos") {
        assert_eq!(r.undo_title().unwrap(), "Undo Delete 1 Photo");
        r.core.undo();
        r.settle();
        assert_eq!(
            r.deck(),
            names,
            "the others find their places around it again"
        );
    }
    // A copy that fails changes nothing, and they stay selected.
    let mut r = rig("nocopy", &ABCDE);
    std::fs::write(r.dir.0.join("prints"), "a file where the folder should be").unwrap();
    r.select(&["b.jpg", "c.jpg"]);
    let deck = r.core.content_gen;
    r.core.sort_selected(1);
    r.settle();
    assert!(
        r.said().starts_with("2 photos couldn't be copied"),
        "{}",
        r.said()
    );
    assert_eq!(
        (r.deck().len(), r.selected()),
        (5, vec!["b.jpg".into(), "c.jpg".into()])
    );
    assert_eq!(r.core.content_gen, deck, "nothing on screen starts over");
    // One that's simply gone doesn't come back, nor does a folder that took its place.
    let mut r = rig("gone", &ABCDE);
    r.select(&["b.jpg", "c.jpg", "d.jpg"]);
    for name in ["c.jpg", "d.jpg"] {
        std::fs::remove_file(r.dir.0.join("photos").join(name)).unwrap();
    }
    std::fs::create_dir(r.dir.0.join("photos/d.jpg")).unwrap();
    r.trash_checked();
    r.settle();
    let said = format!(
        "2 of 3 photos couldn't be moved to the {}",
        crate::batch::TRASH
    );
    assert_eq!(r.asked(), None);
    assert!(r.said().starts_with(&said), "{}", r.said());
    assert_eq!(r.deck(), ["a.jpg", "e.jpg"]);
}

/// A single Delete doesn't take a folder either that has the photo's name by now.
#[test]
fn delete_doesnt_take_a_folder() {
    let mut r = rig("folder", &["a.jpg", "b.jpg"]);
    let path = r.dir.0.join("photos/a.jpg");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    r.core.delete_photo(0, &path, false, None);
    r.finish_sorting();
    assert_eq!(r.said(), "That file has changed. Nothing was deleted.");
    assert!(path.is_dir());
}

/// A photo's edits can't go along: the message says so.
#[cfg(unix)]
#[test]
fn it_says_when_a_companion_stays() {
    let mut r = rig("companion", &["a.jpg", "b.jpg"]);
    std::fs::write(r.dir.0.join("photos/a.xmp"), "edits").unwrap();
    r.select(&["a.jpg", "b.jpg"]);
    r.core.sort_selected(0);
    r.settle();
    assert_eq!(r.files("keepers"), ["a.jpg", "a.xmp", "b.jpg"]);
    let what = What::File {
        to: "keepers".into(),
        mode: SortMode::Move,
        shown: false,
    };
    r.core.open_batch(99, what, 2, true);
    let mut b = r.core.selection.batches.pop().unwrap();
    b.companions_left = 1;
    let said = "2 photos moved to keepers. 1 file that belongs with them stayed behind";
    assert_eq!(b.problem().unwrap(), said);
}

/// Taking copies back leaves the photos selected, as before the command.
#[test]
fn undoing_a_copy_selects_them_again() {
    let mut r = rig("copyback", &ABCDE);
    r.select(&["a.jpg", "d.jpg"]);
    r.core.sort_selected(1);
    r.settle();
    r.core.deselect_all();
    let deck = r.core.content_gen;
    r.core.undo();
    r.settle();
    assert_eq!(r.selected(), ["a.jpg", "d.jpg"]);
    assert_eq!(r.core.content_gen, deck);
}

/// The folder is read again while the files are still on their way out of it.
#[test]
fn a_rescan_doesnt_bring_back_what_is_leaving() {
    let mut r = rig("rescan", &ABCDE);
    r.select(&["b.jpg", "c.jpg"]);
    r.core.sort_selected(0);
    let (_tx, rx) = std::sync::mpsc::channel();
    r.core
        .arm_dir_scan(1, rx, Default::default(), "photos".into());
    let leaving = |r: &Rig| r.core.deleted.len();
    assert_eq!(leaving(&r), 2);
    r.settle();
    r.core.arm_dir_scan(
        2,
        std::sync::mpsc::channel().1,
        Default::default(),
        "photos".into(),
    );
    assert_eq!(leaving(&r), 0, "they're gone now, and the names are free");
}

/// A network drive often has no Trash.
#[test]
fn without_a_trash_it_asks_before_deleting_for_good() {
    let names = ["a.jpg", "stuck1.jpg", "stuck2.jpg", "d.jpg"];
    let mut r = rig("refused", &names);
    r.select(&names[..3]);
    r.trash_checked();
    r.settle();
    assert_eq!(
        r.asked().as_deref(),
        Some("2 photos"),
        "the third one could go"
    );
    assert_eq!(
        (r.deck(), r.selected()),
        (
            names[1..].iter().map(|n| n.to_string()).collect(),
            vec!["stuck1.jpg".into(), "stuck2.jpg".into()]
        )
    );
    r.answer(false);
    assert_eq!(r.files("photos").len(), 3, "no means no");
    r.answer(true);
    assert_eq!(r.files("photos").len(), 3, "and that question is over");
    // Asked again. Meanwhile one is edited, and another one selected.
    r.trash_checked();
    r.settle();
    assert!(r.asked().is_some());
    r.select(&["d.jpg"]);
    std::fs::write(r.dir.0.join("photos/stuck2.jpg"), "edited since").unwrap();
    r.answer(true);
    r.settle();
    let said = "1 of 2 photos couldn't be deleted. Another program has changed it.";
    assert_eq!(r.said(), said);
    assert_eq!(r.files("photos"), ["d.jpg", "stuck2.jpg"]);
    assert_eq!(
        r.selected(),
        ["stuck2.jpg", "d.jpg"],
        "they weren't asked about"
    );
}

/// The question can come seconds after the command. It never lands on top of another one.
#[test]
fn the_question_doesnt_come_on_top_of_another() {
    let mut r = rig("busy", &["a.jpg", "stuck.jpg"]);
    r.select(&["stuck.jpg"]);
    r.trash_checked();
    r.core.dialog_open = true;
    r.settle();
    assert_eq!(r.asked(), None);
    assert!(
        r.said().starts_with("1 photo couldn't be moved"),
        "{}",
        r.said()
    );
    assert_eq!(
        (r.deck().len(), r.selected()),
        (2, vec!["stuck.jpg".into()])
    );
    // The same from another folder: nobody can see anymore what it's about.
    r.core.dialog_open = false;
    r.trash_checked();
    let other = r.dir.0.join("other");
    let paths = vec![other.join("x.jpg")];
    r.core
        .rebuild_playlist(Arc::new(FsSource::new(paths)), other, None, false, 0);
    r.settle();
    assert_eq!(r.asked(), None);
    assert!(r.files("photos").contains(&"stuck.jpg".to_string()));
}

#[test]
fn it_says_what_it_cant_do() {
    let mut r = rig("cant", &["a.jpg", "b.pdf"]);
    r.trash_checked();
    assert_eq!(r.said(), "Nothing is checked");
    r.select(&["a.jpg", "b.pdf"]);
    r.core.sort_selected(5);
    assert_eq!(r.said(), "No folder set for Quick Sort 6");
    r.core.settings.quick_sort[0].folder = Some(r.dir.0.join("photos"));
    r.core.sort_selected(0);
    assert_eq!(r.said(), "Already in “photos”");
    assert_eq!(r.deck().len(), 2);
    r.trash_checked();
    r.settle();
    assert_eq!(
        r.said(),
        format!("2 items moved to the {}", crate::batch::TRASH),
        "one isn't a photo"
    );
}

/// Someone has gone to another folder before it was done. It can still be undone there, as in Finder.
#[test]
fn another_folder_isnt_touched_by_what_ends_late() {
    let mut r = rig("late", &ABCDE);
    r.select(&["a.jpg", "b.jpg"]);
    r.core.sort_selected(0);
    r.open("other", &["x.jpg", "y.jpg"]);
    r.settle();
    assert_eq!(r.deck(), ["x.jpg", "y.jpg"]);
    assert_eq!(r.files("keepers"), ["a.jpg", "b.jpg"]);
    assert_eq!(r.undo_title().as_deref(), Some("Undo Move 2 Photos"));
    r.core.undo();
    r.settle();
    assert_eq!(r.deck(), ["x.jpg", "y.jpg"], "none of these came back here");
    assert_eq!(r.here().as_deref(), Some("x.jpg"));
    assert_eq!(r.files("photos"), ABCDE);
    assert_eq!(r.said(), "2 photos back where they were");
    assert_eq!(r.undo_title(), None);
}

/// Whether the open folder was asked to be read again, since the last time somebody wondered.
fn rescans(core: &mut AppCore) -> bool {
    let effects = std::mem::take(&mut core.effects);
    let scan = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::BeginDirScan { .. });
    effects.iter().any(scan)
}

/// The owner, 2026-12-29: Undo brings back a deleted file after another folder was opened, as in Finder. It comes
/// back to its folder, and the one that's open stays as it is.
#[cfg(target_os = "macos")]
#[test]
fn a_deleted_file_comes_back_after_another_folder_was_opened() {
    let mut r = rig("elsewhere", &ABCDE);
    r.trash_one("b.jpg");
    r.select(&["c.jpg", "d.jpg"]);
    r.trash_checked();
    r.settle();
    r.open("other", &["x.jpg", "y.jpg"]);
    r.core.playlist.jump_to(1);
    r.shown();
    r.core.undo();
    r.settle();
    assert_eq!(r.files("photos"), ["a.jpg", "c.jpg", "d.jpg", "e.jpg"]);
    assert_eq!(r.undo_title().as_deref(), Some("Undo Delete b.jpg"));
    rescans(&mut r.core);
    r.core.undo();
    r.settle();
    assert_eq!(r.files("photos"), ABCDE);
    assert_eq!(r.said(), "Restored b.jpg to “photos”");
    assert_eq!(r.deck(), ["x.jpg", "y.jpg"]);
    assert_eq!(r.here().as_deref(), Some("y.jpg"));
    assert!(!rescans(&mut r.core), "it isn't in there");
    r.core.undo();
    assert_eq!(r.said(), "Nothing to undo");
}

/// Back in the first folder, or in the one around it, the file belongs to what's open. Its old place may be another
/// photo's by now, so the folder is read again.
#[cfg(target_os = "macos")]
#[test]
fn a_file_that_belongs_to_the_open_folder_is_found_again() {
    for (folder, recursive, finds) in [
        ("photos", false, true),
        ("photos", true, true),
        ("", true, true),
        ("", false, false),
        ("photos/deeper", true, false),
    ] {
        let mut r = rig("found_again", &ABCDE);
        r.trash_one("b.jpg");
        r.open("other", &["x.jpg"]);
        let root = r.dir.0.join(folder);
        let paths = vec![r.dir.0.join("photos/a.jpg"), r.dir.0.join("photos/c.jpg")];
        r.core.rebuild_playlist(
            Arc::new(FsSource::new(paths)),
            root.clone(),
            Some(root),
            recursive,
            0,
        );
        r.shown();
        rescans(&mut r.core);
        r.core.undo();
        r.settle();
        assert_eq!(rescans(&mut r.core), finds, "{folder:?} {recursive}");
        assert_eq!(r.here().as_deref(), Some("a.jpg"), "nobody is moved");
        assert_eq!(r.files("photos"), ABCDE);
    }
}

/// An archive has no paths. Putting a file back into its deck would leave nothing but that file.
#[cfg(target_os = "macos")]
#[test]
fn a_file_doesnt_come_back_into_an_archive() {
    let mut r = rig("into_archive", &ABCDE);
    r.trash_one("b.jpg");
    r.core.rebuild_playlist(
        crate::app_core_impl::test_support::five_photos(),
        r.dir.0.join("photos/all.zip"),
        None,
        false,
        2,
    );
    r.shown();
    r.core.undo();
    r.settle();
    assert_eq!(r.files("photos"), ABCDE);
    let deck = &r.core;
    assert_eq!((deck.source.len(), deck.playlist.current()), (5, Some(2)));
    assert!(!rescans(&mut r.core));
}

/// What couldn't be moved is still in its folder. If that's around again, or a part of what's open, it's shown again.
#[test]
fn what_stayed_behind_is_found_again_from_another_folder() {
    let mut r = rig("stayed_behind", &ABCDE);
    let keepers = r.dir.0.join("keepers");
    std::fs::write(&keepers, "not a folder").unwrap();
    r.select(&["a.jpg", "b.jpg"]);
    r.core.sort_selected(0);
    let root = r.dir.0.clone();
    let paths = vec![root.join("photos/c.jpg")];
    let deck = Arc::new(FsSource::new(paths));
    (r.core).rebuild_playlist(deck, root.clone(), Some(root), true, 0);
    rescans(&mut r.core);
    r.settle();
    assert_eq!(r.files("photos"), ABCDE);
    assert_eq!(r.undo_title(), None);
    assert!(rescans(&mut r.core));
}

/// Photos were sorted into a folder, which is the open one by now. Undo takes them out of it, and it doesn't go on showing
/// files that aren't there.
#[test]
fn undo_takes_files_out_of_the_open_folder_too() {
    for (slot, folder) in [(0, "keepers"), (1, "prints")] {
        for one in [false, true] {
            let mut r = rig(&format!("phantom{slot}{one}"), &ABCDE);
            if one {
                r.core.mark_resolved(0);
                r.core.quick_sort_to_slot(slot);
                r.finish_sorting();
            } else {
                r.select(&["a.jpg", "b.jpg"]);
                r.core.sort_selected(slot);
                r.settle();
            }
            let sorted = if one {
                vec!["a.jpg"]
            } else {
                vec!["a.jpg", "b.jpg"]
            };
            // With another file in there, and with nothing left at all.
            let mine = r.dir.0.join(folder).join("mine.jpg");
            if slot == 0 {
                std::fs::write(mine, "mine").unwrap();
            }
            r.open(folder, &[]);
            assert_eq!(r.deck().len(), sorted.len() + 1 - slot as usize, "{folder}");
            r.core.undo();
            r.finish_sorting();
            r.settle();
            let left = if slot == 0 { vec!["mine.jpg"] } else { vec![] };
            assert_eq!(r.deck(), left, "{folder}, one: {one}");
            assert_eq!(r.files("photos"), ABCDE);
        }
    }
}

/// The same when the photos were sorted into a folder below the open one, and that has been read again since.
#[test]
fn undo_takes_files_out_of_a_folder_below_too() {
    for (slot, folder) in [(0, "keepers"), (1, "prints")] {
        for one in [false, true] {
            let mut r = rig(&format!("below{slot}{one}"), &ABCDE);
            let all = |r: &mut Rig| {
                let found = |folder: &str| {
                    let at = r.dir.0.join(folder);
                    let files = if at.exists() {
                        r.files(folder)
                    } else {
                        Vec::new()
                    };
                    files
                        .into_iter()
                        .map(move |f| at.join(f))
                        .collect::<Vec<_>>()
                };
                let paths = found("photos").into_iter().chain(found(folder)).collect();
                let root = r.dir.0.clone();
                let deck = Arc::new(FsSource::new(paths));
                (r.core).rebuild_playlist(deck, root.clone(), Some(root), true, 0);
                r.shown();
            };
            all(&mut r);
            if one {
                r.core.mark_resolved(0);
                r.core.quick_sort_to_slot(slot);
                r.finish_sorting();
            } else {
                r.select(&["a.jpg", "b.jpg"]);
                r.core.sort_selected(slot);
                r.settle();
            }
            all(&mut r);
            let more = if slot == 0 {
                0
            } else if one {
                1
            } else {
                2
            };
            assert_eq!(r.deck().len(), 5 + more);
            rescans(&mut r.core);
            r.core.undo();
            r.finish_sorting();
            r.settle();
            if rescans(&mut r.core) {
                all(&mut r);
            }
            let mut deck = r.deck();
            deck.sort();
            assert_eq!(deck, ABCDE, "{folder}, one: {one}");
        }
    }
}

/// The drive was pulled out before Undo. The file is still in its Trash, so once the drive is back, Undo brings it back after
/// all. It's only tried twice, or nobody could undo anything older any more.
#[cfg(target_os = "macos")]
#[test]
fn undo_waits_for_a_drive_that_was_pulled_out() {
    for (comes_back, elsewhere) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut r = rig(&format!("drive{comes_back}{elsewhere}"), &ABCDE);
        r.trash_one("d.jpg");
        r.trash_one("b.jpg");
        if elsewhere {
            r.open("other", &["x.jpg"]);
        }
        let (here, away) = (r.dir.0.join("photos"), r.dir.0.join("away"));
        std::fs::rename(&here, &away).unwrap();
        r.core.undo();
        r.settle();
        assert_eq!(
            r.said(),
"Couldn't bring back b.jpg. The folder isn't there right now, so Undo will try once more"
        );
        assert_eq!(r.undo_title().as_deref(), Some("Undo Delete b.jpg"));
        if comes_back {
            std::fs::rename(&away, &here).unwrap();
        }
        r.core.undo();
        r.settle();
        assert_eq!(r.undo_title().as_deref(), Some("Undo Delete d.jpg"));
        assert_eq!(r.selected(), [""; 0], "it wasn't before, either");
        if comes_back {
            assert!(r.said().starts_with("Restored b.jpg"), "{}", r.said());
            assert_eq!(r.files("photos"), ["a.jpg", "b.jpg", "c.jpg", "e.jpg"]);
            r.core.undo();
            r.settle();
            assert_eq!(r.files("photos"), ABCDE);
        }
    }
}

/// The same for one command with many files, and for sorted ones.
#[cfg(target_os = "macos")]
#[test]
fn undo_of_many_waits_for_the_drive_too() {
    let mut r = rig("drive_many", &ABCDE);
    r.select(&["a.jpg", "b.jpg", "c.jpg"]);
    r.trash_checked();
    r.settle();
    r.select(&["d.jpg"]);
    r.core.sort_selected(0);
    r.settle();
    r.open("other", &["x.jpg"]);
    let (here, away) = (r.dir.0.join("photos"), r.dir.0.join("away"));
    std::fs::rename(&here, &away).unwrap();
    r.core.undo();
    r.settle();
    assert_eq!(r.files("keepers"), ["d.jpg"], "it stays where it is");
    std::fs::rename(&away, &here).unwrap();
    r.core.undo();
    r.settle();
    assert_eq!(r.files("photos"), ["d.jpg", "e.jpg"]);
    std::fs::rename(&here, &away).unwrap();
    r.core.undo();
    r.settle();
    assert_eq!(r.undo_title().as_deref(), Some("Undo Delete 3 Photos"));
    std::fs::rename(&away, &here).unwrap();
    r.core.undo();
    r.settle();
    assert_eq!(r.files("photos"), ABCDE);
    assert_eq!(r.undo_title(), None);
}

/// A saved rotation can be undone from anywhere, and says whose it was.
#[test]
fn a_rotation_is_undone_from_another_folder() {
    const FIXTURE: &[u8] = include_bytes!("../../tests/fixtures/orient6.jpg");
    let mut r = rig("turned", &ABCDE);
    let photo = r.dir.0.join("photos/a.jpg");
    std::fs::write(&photo, FIXTURE).unwrap();
    let up = |p: &Path| blaze_decode::exif_orientation(&std::fs::read(p).unwrap());
    let before = up(&photo);
    r.core.rotations.insert(0, Rotation::R90);
    r.core.mark_resolved(0);
    r.core.save_rotation();
    r.finish_sorting();
    assert_ne!(up(&photo), before);
    r.open("other", &["x.jpg"]);
    r.core.undo();
    r.finish_sorting();
    assert_eq!(up(&photo), before);
    assert_eq!(r.said(), "Rotation of a.jpg undone");
}

/// A Live Photo and its movie, under these names in the folder.
fn live(r: &Rig, still: &str, movie: &str) {
    let (s, m) = crate::live_pair::tests::pair("01234567-89AB-CDEF-0123-456789ABCDEF");
    let photos = r.dir.0.join("photos");
    std::fs::write(photos.join(still), s).unwrap();
    std::fs::write(photos.join(movie), m).unwrap();
}

#[test]
fn a_live_photos_movie_goes_along_and_comes_back() {
    let mut r = rig("live", &["a.jpg", "b.jpg"]);
    live(&r, "a.jpg", "a.mov");
    r.select(&["a.jpg", "b.jpg"]);
    r.trash_checked();
    r.settle();
    assert_eq!(r.files("photos/.test-trash"), ["a.jpg", "a.mov", "b.jpg"]);
    if cfg!(not(target_os = "macos")) {
        return; // only the Mac's Trash can be stood in for
    }
    r.core.undo();
    r.settle();
    assert_eq!(r.files("photos"), ["a.jpg", "a.mov", "b.jpg"]);
    // Another movie has taken its place: the photo is back, and it says what isn't.
    r.trash_checked();
    r.settle();
    std::fs::write(r.dir.0.join("photos/a.mov"), "another film").unwrap();
    r.core.undo();
    r.settle();
    let trash = crate::batch::TRASH;
    let said = format!("2 photos back where they were. 1 Live Photo video is still in the {trash}");
    assert_eq!(r.said(), said);
    assert_eq!(r.files("photos/.test-trash"), ["a.mov"]);
}

/// What the question didn't mention isn't deleted for good, even if it belongs to the photo.
#[test]
fn a_movie_that_comes_after_the_question_stays() {
    let mut r = rig("late_movie", &["stuck.jpg", "stuck2.jpg"]);
    live(&r, "stuck.jpg", "later");
    live(&r, "stuck2.jpg", "stuck2.mov");
    r.select(&["stuck.jpg"]);
    r.trash_checked();
    r.settle();
    assert_eq!(r.asked().as_deref(), Some("stuck.jpg"));
    let photos = r.dir.0.join("photos");
    std::fs::rename(photos.join("later"), photos.join("stuck.mov")).unwrap();
    r.answer(true);
    r.settle();
    assert_eq!(r.files("photos"), ["stuck.mov", "stuck2.jpg", "stuck2.mov"]);
    // The other one was there when it asked, and it said so.
    r.select(&["stuck2.jpg"]);
    r.trash_checked();
    r.settle();
    assert_eq!(r.asked().as_deref(), Some("stuck2.jpg + stuck2.mov"));
    r.answer(true);
    r.settle();
    assert_eq!(r.files("photos"), ["stuck.mov"]);
}

/// Between the command and the moment its turn comes, something else has taken the file's place.
#[test]
fn what_took_a_files_place_stays() {
    let r = rig("swapped", &["a.jpg", "b.jpg"]);
    let path = r.dir.0.join("photos/a.jpg");
    let stamp = FileStamp::of(&path);
    let run = |permanent, seen: Option<Option<FileStamp>>| {
        let mut queue = crate::quick_sort::SortQueue::new();
        assert!(queue.submit(SortWork::Trash(TrashJob {
            along: Default::default(),
            index: Some(0),
            path: path.clone(),
            permanent,
            held: false,
            seen: None,
            movie: None,
            asked: seen.map(|seen| {
                let was = crate::file_stamp::Was {
                    seen,
                    ..Default::default()
                };
                crate::file_stamp::Asked::known([(path.clone(), was)])
            }),
            batch: 1,
        })));
        loop {
            match queue.poll() {
                Some((_, SortDone::Trashed(_, result))) => return result.map(|_| ()),
                Some(_) => panic!("that wasn't it"),
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    };
    let changed = |r: Result<(), String>| r.unwrap_err().starts_with("Another program");
    std::fs::write(&path, "another photo").unwrap();
    assert!(
        changed(run(true, Some(stamp))),
        "the question was about the first one"
    );
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("inside.jpg"), "x").unwrap();
    assert!(changed(run(false, None)), "a folder isn't a photo");
    assert!(changed(run(true, Some(FileStamp::of(&path)))));
    assert!(path.join("inside.jpg").exists());
    assert!(run(false, None).is_err());
    let gone = r.dir.0.join("photos/b.jpg");
    assert!(gone.exists());
}

/// A photo in a photo library is never touched, selected or not.
#[test]
fn a_photo_librarys_files_arent_among_them() {
    let mut r = rig("library", &["a.jpg"]);
    let inside = r.dir.0.join("photos/My.photoslibrary/originals");
    std::fs::create_dir_all(&inside).unwrap();
    let kept = inside.join("k.jpg");
    std::fs::write(&kept, "k").unwrap();
    let paths = vec![r.dir.0.join("photos/a.jpg"), kept.clone()];
    let root = r.dir.0.join("photos");
    r.core
        .rebuild_playlist(Arc::new(FsSource::new(paths)), root, None, false, 0);
    r.shown();
    r.select(&["a.jpg", "k.jpg"]);
    r.trash_checked();
    r.settle();
    assert!(kept.exists());
    assert!(r.said().starts_with("1 photo moved"), "{}", r.said());
    assert_eq!(
        (r.deck(), r.selected()),
        (vec!["k.jpg".into()], vec!["k.jpg".into()])
    );
}

/// The one on screen is deleted while many are still being copied. Undo brings that one back first.
#[test]
fn undo_goes_by_when_commands_were_given() {
    let mut r = rig("order", &ABCDE);
    let undo = |name: &str| UndoAction::SaveRotation {
        path: PathBuf::from(name),
        prev: 1,
        was: None,
        saved: None,
    };
    r.core.undo_stack.push(undo("before.jpg"));
    let waited = r.core.undo_stack.reserve(); // given before the copies, and done before them
    r.select(&["a.jpg", "b.jpg"]);
    r.core.sort_selected(1);
    r.core.undo_stack.push(undo("after.jpg"));
    r.core.undo_stack.settle(waited, Some(undo("waited.jpg")));
    r.settle();
    let titles: Vec<_> = r
        .core
        .undo_stack
        .iter()
        .map(UndoAction::menu_label)
        .collect();
    let names = ["before.jpg", "waited.jpg", "Copy 2 Photos", "after.jpg"];
    for (title, name) in titles.iter().zip(names) {
        assert!(title.contains(name), "{titles:?}");
    }
}

/// Files come back in any order, and one may be there already.
#[test]
fn whatever_comes_back_finds_its_place_once() {
    let mut r = rig("back", &ABCDE);
    let at = |i: usize| (i, r.dir.0.join("photos").join(ABCDE[i]));
    let (b, d, a) = (at(1), at(3), at(0));
    r.core.leave_deck(&[1, 3].into(), Some(0));
    assert_eq!(r.deck(), ["a.jpg", "c.jpg", "e.jpg"]);
    r.core.reinsert(vec![d, a, b], None);
    assert_eq!(r.deck(), ABCDE);
}

/// Deleting the one on screen takes it out of the selection. Its undo brings it back selected, but
/// another file of that name isn't.
#[test]
fn a_deleted_photo_is_selected_again_only_by_undo() {
    let mut r = rig("again", &ABCDE);
    r.select(&["b.jpg", "c.jpg"]);
    let b = r.dir.0.join("photos").join("b.jpg"); // as the deck spells it, on Windows too
    r.core.leave_deck(&[1].into(), Some(0));
    assert_eq!(r.selected(), ["c.jpg"]);
    r.core.reinsert(vec![(1, b)], None);
    assert_eq!(r.selected(), ["b.jpg", "c.jpg"]);
    r.core.leave_deck(&[1].into(), Some(0));
    let all: Vec<_> = ABCDE
        .iter()
        .map(|n| r.dir.0.join("photos").join(n))
        .collect();
    let root = r.dir.0.join("photos");
    r.core
        .rebuild_playlist(Arc::new(FsSource::new(all)), root, None, false, 0);
    assert_eq!(r.selected(), ["c.jpg"]);
}

/// A folder that Browse lists, and the viewer doesn't have.
fn beside(r: &Rig, folder: &str, names: &[&str]) -> Vec<PathBuf> {
    let root = r.dir.0.join(folder);
    std::fs::create_dir_all(&root).unwrap();
    let paths = names.iter().map(|n| root.join(n));
    paths
        .inspect(|p| std::fs::write(p, p.file_name().unwrap().as_encoded_bytes()).unwrap())
        .collect()
}

/// Browse is in another folder than the viewer. A command there has nothing to do with what's on screen.
#[test]
fn files_beside_the_viewer_go_and_come_back() {
    let mut r = rig("beside", &ABCDE);
    r.core.playlist.jump_to(2);
    r.shown();
    r.select(&["b.jpg"]);
    let files = beside(&r, "album", &["x.jpg", "y.jpg", "z.jpg"]);
    let deck = r.core.content_gen;
    r.core.trash_files(files[..2].to_vec());
    r.settle();
    assert_eq!(
        r.said(),
        format!("2 photos moved to the {}", crate::batch::TRASH)
    );
    assert_eq!(r.files("album"), ["z.jpg"]);
    assert_eq!(
        (r.deck(), r.here().unwrap()),
        (ABCDE.map(String::from).to_vec(), "c.jpg".into())
    );
    assert_eq!(r.core.content_gen, deck, "nothing on screen starts over");
    assert_eq!(r.selected(), ["b.jpg"], "another folder's check stays");
    if cfg!(target_os = "macos") {
        assert_eq!(r.undo_title().unwrap(), "Undo Delete 2 Photos");
        r.core.undo();
        r.settle();
        assert_eq!(r.said(), "2 photos back where they were");
        assert_eq!(r.files("album"), ["x.jpg", "y.jpg", "z.jpg"]);
    }
    assert_eq!((r.deck().len(), r.core.content_gen), (5, deck));
    // Moved and copied, by the same rules. Where the Trash can't be stood in for, they're made anew.
    let files = beside(&r, "album", &["x.jpg", "y.jpg", "z.jpg"]);
    let to = r.dir.0.join("chosen");
    std::fs::create_dir(&to).unwrap();
    r.core
        .sort_files(files[1..].to_vec(), to.clone(), SortMode::Move);
    r.settle();
    assert_eq!(r.said(), "2 photos moved to chosen");
    assert_eq!((r.files("album").len(), r.files("chosen").len()), (1, 2));
    r.core.undo();
    r.settle();
    assert_eq!((r.files("album").len(), r.files("chosen").len()), (3, 0));
    r.core
        .sort_files(vec![files[0].clone(), files[0].clone()], to, SortMode::Copy);
    r.settle();
    assert_eq!(
        r.said(),
        "1 photo copied to chosen",
        "named twice, it goes once"
    );
    assert_eq!((r.files("album").len(), r.files("chosen").len()), (3, 1));
    r.core.undo();
    r.settle();
    assert_eq!((r.files("album").len(), r.files("chosen").len()), (3, 0));
    assert_eq!(
        (r.deck().len(), r.core.content_gen, r.selected()),
        (5, deck, vec!["b.jpg".into()])
    );
}

/// Some of them are in the viewer, and others aren't.
#[test]
#[cfg(target_os = "macos")]
fn files_here_and_beside_go_with_one_command() {
    let mut r = rig("mixed", &ABCDE);
    let mut files = beside(&r, "album", &["x.jpg", "y.jpg"]);
    files.insert(1, r.dir.0.join("photos/d.jpg"));
    files.push(r.dir.0.join("photos/b.jpg"));
    r.core.trash_files(files);
    assert_eq!(r.deck(), ["a.jpg", "c.jpg", "e.jpg"], "they leave at once");
    r.settle();
    assert_eq!(r.deck(), ["a.jpg", "c.jpg", "e.jpg"]);
    assert!(r.files("album").is_empty());
    r.core.undo();
    r.settle();
    assert_eq!(r.said(), "4 photos back where they were");
    assert_eq!(r.deck(), ABCDE, "each in its old place");
    assert_eq!(r.files("album"), ["x.jpg", "y.jpg"]);
    assert!(r.selected().is_empty(), "none of them was checked");
}

/// Somebody deletes other files in Browse and brings them back: the photo on screen stays (Fabio, 2026-12-29). Only if that one had
/// been among them, the viewer goes back to it.
#[test]
#[cfg(target_os = "macos")]
fn an_undo_from_browse_leaves_the_photo_on_screen() {
    let mut r = rig("undo_quietly", &ABCDE);
    r.core.playlist.jump_to(2);
    r.shown();
    let path = |r: &Rig, name: &str| r.dir.0.join("photos").join(name);
    for files in [&["d.jpg", "e.jpg"][..], &["a.jpg"], &["a.jpg", "e.jpg"]] {
        r.core
            .trash_files(files.iter().map(|f| path(&r, f)).collect());
        r.settle();
        assert_eq!(r.here().unwrap(), "c.jpg");
        r.core.undo();
        r.settle();
        assert_eq!(
            (r.here().unwrap(), r.deck()),
            ("c.jpg".into(), ABCDE.map(String::from).to_vec())
        );
    }
    r.core
        .trash_files(vec![path(&r, "a.jpg"), path(&r, "c.jpg")]);
    r.settle();
    assert_eq!(r.here().unwrap(), "d.jpg");
    r.core.undo();
    r.settle();
    assert_eq!(r.here().unwrap(), "c.jpg", "not the first of them");
    // From the viewer it's as it was.
    r.select(&["a.jpg", "e.jpg"]);
    r.trash_checked();
    r.settle();
    r.core.undo();
    r.settle();
    assert_eq!(r.here().unwrap(), "a.jpg");
}

/// A check goes with its file, and is there again with it. Files that had none don't get one.
#[test]
#[cfg(target_os = "macos")]
fn only_checked_files_come_back_checked() {
    let mut r = rig("checks", &ABCDE);
    let mut files = beside(&r, "album", &["x.jpg", "y.jpg", "z-stuck.jpg"]);
    r.select(&["b.jpg"]);
    for file in [&files[0], &files[2]] {
        r.core.check_file(file, true);
    }
    files.push(r.dir.0.join("photos/b.jpg"));
    files.push(r.dir.0.join("photos/c.jpg"));
    let checked = |r: &Rig| -> Vec<bool> { files.iter().map(|f| r.core.is_checked(f)).collect() };
    assert_eq!(checked(&r), [true, false, true, true, false]);
    r.core.dialog_open = true; // so that it only says what stayed
    r.core.trash_files(files.clone());
    assert_eq!(checked(&r), [false; 5]);
    r.settle();
    assert_eq!(
        checked(&r),
        [false, false, true, false, false],
        "the one that stayed"
    );
    r.core.undo();
    r.settle();
    assert_eq!(checked(&r), [true, false, true, true, false]);
    assert_eq!(r.selected(), ["b.jpg"]);
    // The viewer goes there, and finds them.
    r.open("album", &[]);
    assert_eq!(r.selected(), ["x.jpg", "z-stuck.jpg"]);
}

/// The viewer comes to the folder while its files are still on their way out. They were there when it read it.
#[test]
#[cfg(target_os = "macos")]
fn the_viewer_comes_to_the_folder_in_the_meantime() {
    let mut r = rig("meantime", &ABCDE);
    let files = beside(&r, "album", &["x.jpg", "y.jpg", "z.jpg"]);
    r.core.trash_files(files[..2].to_vec());
    // Read while they were all there.
    let deck = Arc::new(FsSource::new(files.clone()));
    let root = r.dir.0.join("album");
    (r.core).rebuild_playlist(deck, root.clone(), Some(root), false, 0);
    r.shown();
    r.core.effects.clear();
    r.settle();
    assert_eq!(
        (r.deck(), r.files("album")),
        (vec!["z.jpg".into()], vec!["z.jpg".into()])
    );
    r.core.undo();
    r.settle();
    r.rescan();
    assert_eq!(r.deck(), ["x.jpg", "y.jpg", "z.jpg"]);
}

/// What's moved into the folder that the viewer shows turns up there, and an undo takes it out again.
#[test]
fn a_file_moved_into_the_open_folder_is_shown() {
    let mut r = rig("into", &ABCDE);
    r.open("photos", &[]);
    r.core.effects.clear();
    let files = beside(&r, "album", &["x.jpg"]);
    let photos = r.dir.0.join("photos");
    r.core.sort_files(files, photos, SortMode::Move);
    r.settle();
    r.rescan();
    assert_eq!(r.deck().len(), 6);
    r.core.undo();
    r.settle();
    assert_eq!(r.said(), "Restored x.jpg to “album”");
    assert_eq!((r.deck().len(), r.files("album").len()), (5, 1));
}

/// A Quick Sort is for being done with a photo. If the viewer shows the folders below its own, too, it doesn't come up again.
#[test]
fn a_sorted_photo_doesnt_turn_up_again() {
    let mut r = rig("done_with", &ABCDE);
    let root = r.dir.0.clone();
    let photos = (0..5).map(|i| r.core.source.path(i).unwrap().to_path_buf());
    let deck = Arc::new(FsSource::new(photos.collect()));
    (r.core).rebuild_playlist(deck, root.clone(), Some(root), true, 0);
    r.shown();
    r.core.effects.clear();
    r.select(&["b.jpg", "c.jpg"]);
    r.core.sort_selected(0);
    r.settle();
    assert!(!rescans(&mut r.core));
    // From Browse it's only in another place now.
    let (from, to) = (r.dir.0.join("photos/d.jpg"), r.dir.0.join("keepers"));
    r.core.sort_files(vec![from], to, SortMode::Move);
    r.settle();
    assert!(rescans(&mut r.core));
}

/// The files in a photo library are its own.
#[test]
fn files_in_a_photo_library_stay_there() {
    let mut r = rig("library_kept", &ABCDE);
    let files = beside(&r, "Old.photoslibrary/originals", &["x.jpg"]);
    r.core.trash_files(files.clone());
    r.core
        .sort_files(files.clone(), r.dir.0.join("keepers"), SortMode::Copy);
    assert!(!r.core.batch_running());
    assert!(files[0].is_file() && r.files("keepers").is_empty());
}

/// The question about files that can't go to the Trash is about those beside the viewer, too.
#[test]
fn files_beside_the_viewer_are_asked_about() {
    let mut r = rig("beside_asked", &ABCDE);
    let names = ["w-nobin.jpg", "x-nobin.jpg", "y-stuck.jpg", "z.jpg"];
    let files = beside(&r, "album", &names);
    r.core.trash_files(files.clone());
    assert_eq!(r.asked().as_deref(), Some("2 photos"));
    assert_eq!(r.files("album"), names, "nothing leaves before the answer");
    r.answer(false);
    r.settle();
    assert_eq!(r.files("album"), names);
    r.core.trash_files(files[..2].to_vec());
    std::fs::write(&files[0], "edited since").unwrap();
    r.answer(true);
    r.settle();
    assert_eq!(r.files("album"), [names[0], names[2], names[3]]);
    assert_eq!(r.deck(), ABCDE);
}

/// While the viewer is still finding what's in its folder, it may come upon one that's on its way out.
#[test]
fn a_folder_still_being_read_doesnt_bring_them_in() {
    let mut r = rig("reading", &ABCDE);
    let files = beside(&r, "album", &["x.jpg", "y-stuck.jpg"]);
    r.core.scanning = true;
    r.core.dialog_open = true;
    r.core.trash_files(files.clone());
    assert!(files.iter().all(|f| r.core.deleted.contains(f)));
    r.settle();
    let left: Vec<_> = r.core.deleted.iter().collect();
    assert_eq!(left, [&files[0]], "the one that stayed may be found");
}

/// What a command calls the files it's about.
#[test]
fn only_pictures_are_called_photos() {
    for (name, picture) in [
        ("a.JPG", true),
        ("a.cr2", true),
        ("film.mkv", false),
        ("song.flac", false),
        ("mod.axel f", false),
        ("report.docx", false),
        ("book.cbz", false),
        ("Old.photoslibrary", false),
        ("notes.txt", false),
        ("main.rs", false),
        ("logo.svg", true),
    ] {
        assert_eq!(
            is_picture(&Path::new("/mod/some").join(name)),
            picture,
            "{name}"
        );
    }
}

impl Rig {
    fn rename(&mut self, name: &str, to: &str) -> Result<(), String> {
        let path = self.dir.0.join(name);
        self.core.rename_file(&path, to)
    }
}

/// The photo on screen gets another name and stays there, in its place, with its check. One Undo gives the old name back.
#[test]
fn a_renamed_photo_stays_where_it_is() {
    let mut r = rig("rename", &ABCDE);
    std::fs::write(r.dir.0.join("photos/c.xmp"), "edits").unwrap();
    std::fs::write(r.dir.0.join("photos/c.mov"), "live").unwrap();
    r.core.playlist.jump_to(2);
    r.shown();
    r.select(&["c.jpg", "d.jpg"]);
    r.rename("photos/c.jpg", "Beach.jpg").unwrap();
    r.settle();
    assert_eq!(r.said(), "Renamed to Beach.jpg");
    assert_eq!(r.deck(), ["a.jpg", "b.jpg", "Beach.jpg", "d.jpg", "e.jpg"]);
    assert_eq!(r.here().unwrap(), "Beach.jpg");
    assert_eq!(r.selected(), ["Beach.jpg", "d.jpg"]);
    let there = [
        "Beach.jpg",
        "Beach.mov",
        "Beach.xmp",
        "a.jpg",
        "b.jpg",
        "d.jpg",
        "e.jpg",
    ];
    assert_eq!(r.files("photos"), there, "what belongs to it goes along");
    assert_eq!(r.undo_title().unwrap(), "Undo Rename");
    r.core.undo();
    r.settle();
    assert_eq!(r.said(), "Renamed to c.jpg");
    assert_eq!(
        (r.deck(), r.here().unwrap()),
        (ABCDE.map(String::from).to_vec(), "c.jpg".into())
    );
    assert_eq!(r.selected(), ["c.jpg", "d.jpg"]);
    assert_eq!(
        r.files("photos"),
        ["a.jpg", "b.jpg", "c.jpg", "c.mov", "c.xmp", "d.jpg", "e.jpg"]
    );
    assert_eq!(r.undo_title(), None);
}

/// No other file is ever replaced, not even one that only belongs to a photo. Then nothing happens at all.
#[test]
fn a_name_that_is_taken_stays_whose_it_is() {
    let mut r = rig("taken", &ABCDE);
    std::fs::write(r.dir.0.join("photos/a.xmp"), "a's").unwrap();
    std::fs::write(r.dir.0.join("photos/free.xmp"), "another's").unwrap();
    let before = r.files("photos");
    for name in ["b.jpg", "free.jpg"] {
        r.rename("photos/a.jpg", name).unwrap();
        r.settle();
        assert_eq!(r.said(), "1 photo couldn't be renamed. That name is taken.");
        assert_eq!(
            (r.files("photos"), r.deck()),
            (before.clone(), ABCDE.map(String::from).to_vec())
        );
    }
    assert_eq!(
        std::fs::read(r.dir.0.join("photos/free.xmp")).unwrap(),
        b"another's"
    );
    assert_eq!(
        std::fs::read(r.dir.0.join("photos/b.jpg")).unwrap(),
        b"b.jpg"
    );
    assert_eq!(r.undo_title(), None, "there's nothing to undo");
}

/// Only other letters: on most disks that name is there already, and it's the file itself.
#[test]
fn a_name_can_change_its_letters() {
    let mut r = rig("letters", &ABCDE);
    std::fs::write(r.dir.0.join("photos/a.xmp"), "edits").unwrap();
    r.rename("photos/a.jpg", "A.JPG").unwrap();
    r.settle();
    assert_eq!(r.said(), "Renamed to A.JPG");
    assert_eq!(
        r.files("photos"),
        ["A.JPG", "A.xmp", "b.jpg", "c.jpg", "d.jpg", "e.jpg"]
    );
    assert_eq!(r.deck()[0], "A.JPG");
    r.core.undo();
    r.settle();
    assert_eq!(
        r.files("photos"),
        ["a.jpg", "a.xmp", "b.jpg", "c.jpg", "d.jpg", "e.jpg"]
    );
    // The same name is no change, and nothing to undo.
    r.rename("photos/a.jpg", "a.jpg").unwrap();
    assert!(!r.core.batch_running() && r.undo_title().is_none());
}

/// In a folder that the viewer doesn't have: nothing on screen notices, and its check goes along.
#[test]
fn a_file_beside_the_viewer_gets_another_name() {
    let mut r = rig("rename_beside", &ABCDE);
    let files = beside(&r, "album", &["x.jpg", "y.jpg"]);
    r.core.check_file(&files[0], true);
    let deck = r.core.content_gen;
    r.rename("album/x.jpg", "z.jpg").unwrap();
    r.settle();
    assert_eq!(r.files("album"), ["y.jpg", "z.jpg"]);
    assert_eq!((r.deck().len(), r.core.content_gen), (5, deck));
    assert!(r.core.is_checked(&r.dir.0.join("album/z.jpg")) && !r.core.is_checked(&files[0]));
    r.core.undo();
    r.settle();
    assert_eq!(r.files("album"), ["x.jpg", "y.jpg"]);
    assert!(r.core.is_checked(&files[0]));
    assert_eq!(r.core.content_gen, deck);
}

#[test]
fn some_names_are_refused_before_anything_happens() {
    let mut r = rig("refused_names", &ABCDE);
    for name in [
        "",
        "  ",
        "a/b.jpg",
        ".hidden.jpg",
        "x\u{7}.jpg",
        &"x".repeat(300),
    ] {
        let why = r.rename("photos/a.jpg", name).unwrap_err();
        assert_eq!(
            Some(why.as_str()),
            crate::rename::name_trouble(name),
            "{name:?}"
        );
    }
    if cfg!(target_os = "windows") {
        for name in ["CON.jpg", "lpt1", "a?.jpg", "a:b.jpg"] {
            r.rename("photos/a.jpg", name).unwrap_err();
        }
        assert!(crate::rename::name_trouble("trailing. ").is_some()); // a folder's, say
    }
    let library = beside(&r, "Old.photoslibrary/originals", &["x.jpg"]);
    assert!(r.core.rename_file(&library[0], "y.jpg").is_err());
    assert!(!r.core.batch_running() && r.files("photos") == ABCDE);
    for name in [
        "写真 1.jpg",
        "a…b (1).jpg",
        "no ending",
        "COM10.jpg",
        "console.jpg",
    ] {
        assert_eq!(crate::rename::name_trouble(name), None, "{name}");
    }
}

/// Another command in the moment before the new name is there would go by the old one, which most disks still take if only the
/// letters are others. The viewer was left with a photo that's gone.
#[test]
fn nothing_else_happens_while_a_file_gets_its_name() {
    let mut r = rig("meanwhile", &ABCDE);
    let file = r.dir.0.join("photos/a.jpg");
    for undo in [false, true] {
        match undo {
            false => r.rename("photos/a.jpg", "A.JPG").unwrap(),
            true => r.core.undo(),
        }
        assert!(r.core.renaming());
        r.core
            .sort_files(vec![file.clone()], r.dir.0.join("keepers"), SortMode::Move);
        assert_eq!(r.said(), "Still working on the last command");
        r.core.quick_sort_to_slot(0);
        r.core.delete_to_trash();
        assert!(r.rename("photos/a.jpg", "b2.jpg").is_err());
        r.settle();
        assert_eq!(
            (
                r.files("photos").len(),
                r.files("keepers").len(),
                r.deck().len()
            ),
            (5, 0, 5)
        );
    }
    assert_eq!(r.files("photos"), ABCDE);
}

/// The folder is still being read, and the next batch of files has the old name in it.
#[test]
fn a_folder_still_being_read_has_the_new_name_only() {
    let mut r = rig("rename_reading", &ABCDE);
    r.core.scanning = true;
    r.rename("photos/a.jpg", "z.jpg").unwrap();
    r.settle();
    assert!(r.core.deleted.contains(&r.dir.0.join("photos/a.jpg")));
    r.core.undo();
    r.settle();
    assert!(!r.core.deleted.contains(&r.dir.0.join("photos/a.jpg")));
}

impl Rig {
    fn rename_folder(&mut self, folder: &str, to: &str) -> Result<(), String> {
        let path = self.dir.0.join(folder);
        self.core.rename_folder(&path, to)
    }
}

/// The viewer's own folder gets another name: the same photos, the same one on screen, the same checks. And an undo from before that
/// still finds the way back.
#[test]
fn a_renamed_folder_takes_everything_along() {
    let mut r = rig("folder_along", &ABCDE);
    r.open("photos", &[]);
    r.core.effects.clear();
    r.core.playlist.jump_to(2);
    r.shown();
    r.select(&["b.jpg", "e.jpg"]);
    std::fs::create_dir(r.dir.0.join("prints")).unwrap();
    r.core.sort_files(
        vec![r.dir.0.join("photos/d.jpg")],
        r.dir.0.join("prints"),
        SortMode::Move,
    );
    r.settle();
    r.core.effects.clear();
    r.core.settings.pinned_folders = vec![r.dir.0.join("photos/in"), r.dir.0.join("photos 2")];
    r.rename_folder("photos", "Trip").unwrap();
    r.settle();
    assert_eq!(r.said(), "Renamed to Trip");
    assert_eq!(
        (r.deck(), r.here().unwrap()),
        (
            ["a.jpg", "b.jpg", "c.jpg", "e.jpg"]
                .map(String::from)
                .to_vec(),
            "c.jpg".into()
        )
    );
    let trip = r.dir.0.join("Trip");
    assert_eq!(r.core.source.path(0).unwrap(), trip.join("a.jpg"));
    assert_eq!(
        (&r.core.root, r.core.scan_root.as_ref()),
        (&trip, Some(&trip))
    );
    assert_eq!(r.selected(), ["b.jpg", "e.jpg"]);
    assert_eq!(
        r.core.settings.pinned_folders,
        [trip.join("in"), r.dir.0.join("photos 2")]
    );
    assert!(rescans(&mut r.core), "read again under its new name");
    // Out of order would be wrong, in order everything goes back.
    assert_eq!(r.undo_title().unwrap(), "Undo Rename");
    r.core.undo();
    r.settle();
    assert_eq!(r.core.root, r.dir.0.join("photos"));
    r.core.undo();
    r.settle();
    r.rescan();
    assert_eq!(
        (r.deck(), r.files("photos")),
        (
            ABCDE.map(String::from).to_vec(),
            ABCDE.map(String::from).to_vec()
        )
    );
}

/// What was deleted or sorted before the folder got its name comes back into it, also when the rename itself can't be undone
/// any more.
#[test]
#[cfg(target_os = "macos")]
fn what_was_undoable_still_is() {
    let mut r = rig("folder_undo", &ABCDE);
    r.select(&["a.jpg", "b.jpg"]);
    r.trash_checked();
    r.settle();
    r.select(&["c.jpg"]);
    r.core.sort_selected(0);
    r.settle();
    for (folder, to) in [("photos", "Trip"), ("keepers", "Best")] {
        r.rename_folder(folder, to).unwrap();
        r.settle();
        r.core.undo_stack.pop(); // as if that had failed
    }
    r.core.undo();
    r.settle();
    assert_eq!(
        (r.files("Trip"), r.files("Best").len()),
        (vec!["c.jpg".into(), "d.jpg".into(), "e.jpg".into()], 0)
    );
    r.core.undo();
    r.settle();
    assert_eq!(r.files("Trip"), ABCDE);
    assert!(!r.dir.0.join("photos").exists());
}

/// A film goes on where it was left, whatever it's called by then, or its folder.
#[test]
fn a_renamed_film_goes_on_where_it_was() {
    let mut r = rig("film", &["a.mp4", "b.mp4"]);
    let (deck, at) = (r.core.source.clone(), Duration::from_secs(90));
    r.core.video_resume.keep(deck.as_ref(), 1, at);
    r.rename("photos/b.mp4", "holiday.mp4").unwrap();
    r.settle();
    let left = |r: &Rig, i: usize| r.core.video_resume.get(r.core.source.as_ref(), i);
    assert_eq!((left(&r, 0), left(&r, 1)), (None, Some(at)));
    r.rename_folder("photos", "films").unwrap();
    r.settle();
    assert_eq!((left(&r, 0), left(&r, 1)), (None, Some(at)));
}

/// Another name, and by a second rename the first one again. Undo goes back step by step.
#[test]
fn a_folder_renamed_there_and_back_is_undone_step_by_step() {
    let mut r = rig("folder_twice", &ABCDE);
    for (from, to) in [("photos", "Trip"), ("Trip", "Rome"), ("Rome", "photos")] {
        r.rename_folder(from, to).unwrap();
        r.settle();
    }
    for name in ["Rome", "Trip", "photos"] {
        r.core.undo();
        r.settle();
        assert_eq!(r.said(), format!("Renamed to {name}"));
        assert_eq!(r.files(name), ABCDE);
        assert_eq!(
            r.core.source.path(0).unwrap(),
            r.dir.0.join(name).join("a.jpg")
        );
    }
    assert_eq!(r.undo_title(), None);
    // The folder above it as well: the inner one still gets its old name back, in there.
    std::fs::create_dir_all(r.dir.0.join("photos/in")).unwrap();
    r.rename_folder("photos/in", "inner").unwrap();
    r.settle();
    r.rename_folder("photos", "Trip").unwrap();
    r.settle();
    r.core.undo_stack.pop();
    r.core.undo();
    r.settle();
    assert!(r.dir.0.join("Trip/in").is_dir());
}

/// The folder that a Quick Sort goes to gets another name. The next one goes there, too, and doesn't make the old one again.
#[test]
fn a_quick_sort_follows_its_folder() {
    let mut r = rig("folder_slot", &ABCDE);
    r.select(&["a.jpg"]);
    r.core.sort_selected(0);
    r.settle();
    r.rename_folder("keepers", "Best").unwrap();
    r.settle();
    r.select(&["b.jpg"]);
    r.core.sort_selected(0);
    r.settle();
    assert_eq!(r.files("Best"), ["a.jpg", "b.jpg"]);
    assert!(!r.dir.0.join("keepers").exists());
}

#[test]
fn some_folders_cant_be_renamed() {
    let mut r = rig("folder_no", &ABCDE);
    beside(&r, "album", &["x.jpg"]);
    r.rename_folder("photos", "album").unwrap();
    r.settle();
    assert_eq!(r.said(), "Couldn't rename photos. That name is taken.");
    assert_eq!(
        (
            r.files("photos").len(),
            r.files("album").len(),
            r.undo_title()
        ),
        (5, 1, None)
    );
    assert_eq!(
        r.rename_folder("album", "a/b").unwrap_err(),
        crate::rename::name_trouble("a/b").unwrap()
    );
    let library = beside(&r, "Old.photoslibrary/originals", &["x.jpg"]);
    assert!(r
        .core
        .rename_folder(library[0].parent().unwrap(), "y")
        .is_err());
    let drive = Path::new(if cfg!(windows) { "C:\\" } else { "/" });
    assert!(r.core.rename_folder(drive, "y").is_err());
    // Read by its path again and again, so it would be gone.
    let zip = r.dir.0.join("album/all.zip");
    let deck = crate::app_core_impl::test_support::FakeArchive {
        names: vec!["1.jpg".into()],
        container: zip.clone(),
    };
    r.core.rebuild_playlist(Arc::new(deck), zip, None, false, 0);
    assert!(r
        .rename_folder("album", "other")
        .unwrap_err()
        .starts_with("Something in that folder is open"));
    assert!(r.files("album").contains(&"x.jpg".to_string()));
}

#[test]
fn a_new_folder_can_be_taken_back_while_its_empty() {
    let mut r = rig("new_folder", &ABCDE);
    let photos = r.dir.0.join("photos");
    let name = crate::folder_work::UNTITLED;
    r.core.new_folder(&photos).unwrap();
    assert!(r.core.new_folder(&photos).is_err(), "one after the other");
    r.settle();
    assert_eq!(r.said(), format!("New folder {name}"));
    assert_eq!(r.undo_title().unwrap(), "Undo New Folder");
    assert!(photos.join(name).is_dir() && r.deck().len() == 5);
    r.core.undo();
    r.settle();
    assert_eq!(r.said(), format!("Folder {name} is gone again"));
    assert!(!photos.join(name).exists());
    // With another name, and then with something in it.
    r.core.new_folder(&photos).unwrap();
    r.settle();
    r.core.rename_folder(&photos.join(name), "Best").unwrap();
    r.settle();
    r.core.undo_stack.pop();
    std::fs::write(photos.join("Best/z.jpg"), "z").unwrap();
    r.core.undo();
    r.settle();
    assert_eq!(
        r.said(),
        "Couldn't remove Best. There's something in that folder now, so it stays."
    );
    assert!(photos.join("Best/z.jpg").is_file());
}

/// Random commands on real files. Whatever happens, no file is ever lost or changed, the deck is
/// what's in the folder, and undoing everything brings it all back.
#[test]
fn nothing_random_loses_a_file() {
    let number = |name: &str| std::env::var(name).ok().map(|n| n.parse::<u64>().unwrap());
    let from = number("BLAZE_BATCH_FROM").unwrap_or(0);
    for seed in from..from + number("BLAZE_BATCH_RUNS").unwrap_or(12) {
        random_day(seed);
    }
}

fn random_day(seed: u64) {
    let names: Vec<String> = (0..12).map(|i| format!("p{i:02}.jpg")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut r = rig(&format!("day{seed}"), &names);
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut roll = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    // Copies and what's trashed on a system whose Trash can't be stood in for don't come back.
    let trash = cfg!(target_os = "macos");
    let mut log = Vec::new();
    r.open("photos", &[]);
    r.core.effects.clear();
    let mut others = 0;
    for _ in 0..60 {
        let what = roll(19);
        log.push(what);
        match what {
            0..=3 if !r.core.source.is_empty() => {
                let item = roll(r.core.source.len());
                r.core.click_selected(item, roll(4) == 0);
            }
            4 => r.core.sort_selected(0),
            5 if trash => r.trash_checked(),
            6 => {
                let renames = r.undo_title().is_some_and(|t| t == "Undo Rename");
                r.core.undo();
                // That may have been half of there and back (17), and the rest of the day goes by the first names.
                for folder in ["photos", "other", "keepers"].iter().filter(|_| renames) {
                    r.settle();
                    let changed = format!("{folder}-x");
                    if r.dir.0.join(&changed).is_dir() {
                        r.rename_folder(&changed, folder).unwrap();
                        r.settle();
                    }
                }
            }
            7 => r.core.show_only_selected(roll(2) == 0),
            8 => {
                r.core
                    .advance([Nav::Forward, Nav::Backward, Nav::Random][roll(3)]);
                r.shown();
            }
            // To the other folder or back, maybe while files are still on their way. A scan leaves those out, so
            // here it waits for them.
            // As from Browse: files of any folder, checked or not, in the viewer or beside it.
            12..=14 => {
                let from = ["photos", "other", "keepers"][roll(3)];
                let root = r.dir.0.join(from);
                let some = r.files(from).into_iter().filter(|_| roll(3) == 0);
                let some: Vec<PathBuf> = some.map(|n| root.join(n)).collect();
                match what {
                    12 if trash => r.core.trash_files(some),
                    13 => {
                        let to = ["photos", "other", "keepers"][roll(3)];
                        let there = r.dir.0.join(to).is_dir() || to == "keepers";
                        if there {
                            r.core.sort_files(some, r.dir.0.join(to), SortMode::Move);
                        }
                    }
                    _ => some.iter().for_each(|p| r.core.check_file(p, roll(2) == 0)),
                }
            }
            // Another name for a whole folder, and back: by an undo, or by another rename.
            17 => {
                r.settle();
                let folder = ["photos", "other", "keepers"][roll(3)];
                let changed = format!("{folder}-x");
                if r.dir.0.join(folder).is_dir() && r.rename_folder(folder, &changed).is_ok() {
                    r.settle();
                    r.rescan();
                    assert!(!r.dir.0.join(folder).exists(), "{seed}: {log:?}");
                    check(
                        &r,
                        names.len() + others,
                        &format!("{seed} renamed: {log:?}"),
                    );
                    match roll(2) {
                        0 => r.core.undo(),
                        _ => r.rename_folder(&changed, folder).unwrap(),
                    }
                    r.settle();
                }
            }
            // A whole folder goes into another one, or to the Trash, and comes back.
            18 => {
                r.settle();
                let (from, to) = (roll(3), roll(3));
                let place = |i: usize| ["photos", "other", "keepers"][i];
                let (src, dst) = (r.dir.0.join(place(from)), r.dir.0.join(place(to)));
                if from != to && src.is_dir() && dst.is_dir() {
                    let trashed = trash && roll(2) == 0;
                    match trashed {
                        true => r.core.trash_all(Vec::new(), vec![src.clone()]),
                        false => {
                            (r.core).sort_all(Vec::new(), vec![src.clone()], dst, SortMode::Move)
                        }
                    }
                    r.settle();
                    let about = format!("{seed} away: {log:?}");
                    assert!(!src.exists(), "{about}");
                    all_there(&r, names.len() + others, &about);
                    r.core.undo();
                    r.settle();
                    r.rescan();
                    let about = format!("{seed} back again: {log:?}");
                    assert!(src.is_dir(), "{about}");
                    check(&r, names.len() + others, &about);
                }
            }
            // Another name for any file: a new one, one that's there already, or its own in other letters.
            15 | 16 => {
                let from = ["photos", "other", "keepers"][roll(3)];
                let files = r.files(from);
                if !files.is_empty() {
                    let file = &files[roll(files.len())];
                    let to = match roll(4) {
                        0 => files[roll(files.len())].clone(),
                        1 => file.to_uppercase(),
                        _ => format!("n{:02}.jpg", roll(30)),
                    };
                    let path = r.dir.0.join(from).join(file);
                    let _ = r.core.rename_file(&path, &to);
                }
            }
            10 if r.core.root.ends_with("photos") => {
                others = 2;
                r.open("other", &["x.jpg", "y.jpg"]);
            }
            10 => {
                r.settle();
                r.open("photos", &[]);
            }
            _ => r.settle(),
        }
        r.core.poll_quick_sort();
        r.rescan();
        r.shown();
        let selected = r.core.selection.items();
        assert!(
            selected.iter().all(|&i| i < r.core.source.len()),
            "{seed}: {log:?}"
        );
        if !r.core.batch_running() {
            check(&r, names.len() + others, &format!("{seed}: {log:?}"));
        }
    }
    r.settle();
    r.rescan();
    while r.undo_title().is_some() {
        r.core.undo();
        r.settle();
        r.rescan();
        check(
            &r,
            names.len() + others,
            &format!("{seed} undoing: {log:?}"),
        );
    }
    // One that comes back takes its old number. If others have arrived or got other names since, that's a place or two away from
    // where it belongs, until the folder is read again.
    let mut deck = r.deck();
    if log.iter().any(|&what| matches!(what, 13 | 15 | 16)) {
        deck.sort();
    }
    match r.core.root.ends_with("photos") {
        true => assert_eq!(deck, names, "{seed}: {log:?}"),
        false => assert_eq!(deck, ["x.jpg", "y.jpg"], "{seed}: {log:?}"),
    }
    assert_eq!(r.files("photos"), names, "{seed}: {log:?}");
}

/// The deck is what's in its folder, and `count` files are there, each once, in one folder or another.
fn check(r: &Rig, count: usize, about: &str) {
    let mut deck = r.deck();
    deck.sort();
    let folder = r.core.root.file_name().unwrap().to_str().unwrap();
    assert_eq!(deck, r.files(folder), "{about}");
    all_there(r, count, about);
}

/// `count` files are somewhere in there, each once, and each holds the name it had at first. It may have got another one since.
fn all_there(r: &Rig, count: usize, about: &str) {
    fn go(folder: &Path, all: &mut BTreeMap<String, usize>, about: &str) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                go(&path, all, about);
                continue;
            }
            let first = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
            assert!(first.ends_with(".jpg"), "{about}: {path:?} holds {first:?}");
            *all.entry(first).or_default() += 1;
        }
    }
    let mut all = BTreeMap::new();
    go(&r.dir.0, &mut all, about);
    assert_eq!(all.len(), count, "{about}: {all:?}");
    assert!(all.values().all(|&n| n == 1), "{about}: {all:?}");
}

/// On a drive that deletes for good instead of using the Recycle Bin (Windows can tell beforehand,
/// as `Del` does), Delete asks first, and nothing leaves the deck or moves until the answer is yes.
/// It used to take them out at once and ask only when the bin refused them.
#[test]
fn a_drive_without_a_bin_asks_before_anything_leaves() {
    let names = ["a.jpg", "b-nobin.jpg", "c-nobin.jpg", "d.jpg", "e.jpg"];
    let mut r = rig("asks_first", &names);
    r.core.playlist.jump_to(1);
    r.shown();
    r.select(&["b-nobin.jpg", "c-nobin.jpg", "d.jpg"]);
    r.trash_checked();
    assert_eq!(r.asked().as_deref(), Some("2 photos"));
    assert_eq!(r.deck(), names, "nothing leaves before the answer");
    assert_eq!(r.here().as_deref(), Some("b-nobin.jpg"), "nor moves");
    assert!(!r.core.batch_running());
    // No: nothing happened, and they're still selected.
    r.answer(false);
    r.settle();
    assert_eq!(
        (r.deck(), r.files("photos")),
        (
            names.map(String::from).to_vec(),
            names.map(String::from).to_vec()
        )
    );
    assert_eq!(r.selected(), ["b-nobin.jpg", "c-nobin.jpg", "d.jpg"]);
    assert_eq!(r.here().as_deref(), Some("b-nobin.jpg"));
    // Yes: the two go for good, and the one the bin can take goes there.
    r.trash_checked();
    assert_eq!(r.asked().as_deref(), Some("2 photos"));
    r.answer(true);
    r.settle();
    assert_eq!(r.deck(), ["a.jpg", "e.jpg"]);
    assert_eq!(r.files("photos"), ["a.jpg", "e.jpg"]);
    assert_eq!(r.files("photos/.test-trash"), ["d.jpg"]);
    // One alone names itself.
    let mut r = rig("asks_first_one", &["a.jpg", "b-nobin.jpg"]);
    r.select(&["b-nobin.jpg"]);
    r.trash_checked();
    assert_eq!(r.asked().as_deref(), Some("b-nobin.jpg"));
    assert_eq!(r.deck(), ["a.jpg", "b-nobin.jpg"]);
}

/// Many files take long: the message says how far it is and that Esc stops it (the owner, 2026-12-29). What has arrived stays there and can be undone,
/// everything else is where it was, and nothing is lost or there twice, wherever the worker was at that moment.
#[test]
fn esc_stops_a_long_command() {
    let names: Vec<String> = (0..60).map(|i| format!("{i:02}.jpg")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    for wait in [0, 1, 3, 8] {
        let mut r = rig(&format!("stopped{wait}"), &names);
        r.core.select_all();
        let began = r.core.now;
        r.core.sort_selected(0);
        let esc = contract::CoreEvent::KeyDown {
            key: BlazeKey::Escape,
            mods: Default::default(),
            repeat: false,
        };
        assert!(!r.core.esc_stops_files(), "nobody has been told");
        r.core.now = began + Duration::from_secs(1);
        r.core.batch_takes_long();
        let said = r.said().to_string();
        assert_eq!(said, "Moving to keepers: 0 of 60. Esc stops.");
        std::thread::sleep(Duration::from_millis(wait));
        r.core.effects.clear();
        r.core.handle(esc);
        let quits = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::Quit);
        assert!(!r.core.effects.iter().any(quits));
        assert_eq!(r.said(), "Stopping…");
        // Another Esc doesn't quit, either, and the count doesn't go on.
        r.core.handle(contract::CoreEvent::KeyDown {
            key: BlazeKey::Escape,
            mods: Default::default(),
            repeat: false,
        });
        assert!(!r.core.effects.iter().any(quits));
        r.core.now += Duration::from_secs(2);
        r.core.batch_takes_long();
        assert_eq!(r.said(), "Stopping…");
        r.settle();
        let (here, there) = (r.files("photos"), r.files("keepers"));
        let mut all = [here.clone(), there.clone()].concat();
        all.sort();
        assert_eq!(all, names, "each of them once");
        assert_eq!(r.deck(), here, "the viewer has those that stayed");
        let said = r.said().to_string();
        match there.len() {
            60 => assert_eq!(said, "60 photos moved to keepers"),
            0 => assert_eq!(said, "Stopped. Nothing was moved to keepers"),
            1 => assert_eq!(said, "Stopped. 1 of 60 photos was moved to keepers"),
            n => assert_eq!(
                said,
                format!("Stopped. {n} of 60 photos were moved to keepers")
            ),
        }
        if !there.is_empty() {
            r.core.undo();
            r.settle();
        }
        assert_eq!((r.files("photos"), r.files("keepers").len()), (all, 0));
        // The next command goes on as ever.
        r.core.sort_selected(1);
        r.settle();
        assert_eq!(r.files("prints").len(), 60, "{}", r.said());
    }
}

/// Quick Sort in the viewer means the photo with all that belongs to it, also while Browse lists every file beside it (the owner, 2027-01-01).
#[test]
fn quick_sort_takes_along_what_belongs_to_the_photo() {
    for (slot, folder) in [(0, "keepers"), (1, "prints")] {
        for all in [false, true] {
            let mut r = rig(&format!("exactly{slot}{all}"), &ABCDE);
            std::fs::write(r.dir.0.join("photos/a.txt"), "about a").unwrap();
            if all {
                r.core.toggle_browse();
                r.core.browse_to(r.dir.0.join("photos"));
                r.core.browse_set_all_files(true);
                assert!(r.core.sees_all_files());
            }
            r.core.mark_resolved(0);
            r.core.quick_sort_to_slot(slot);
            r.finish_sorting();
            let along = r.dir.0.join(folder).join("a.txt").exists();
            assert!(r.dir.0.join(folder).join("a.jpg").exists());
            assert!(along, "{folder}, all files: {all}");
            r.core.undo();
            r.finish_sorting();
            r.settle();
            assert!(r.dir.0.join("photos/a.txt").exists() && r.dir.0.join("photos/a.jpg").exists());
            assert!(!r.dir.0.join(folder).join("a.txt").exists());
        }
    }
}

/// **Nothing goes along that has a row of its own.** Somebody views a photo and its notes as two files, and files or renames the photo. Its
/// edits, which aren't in the viewer, do go along.
#[test]
fn what_the_viewer_lists_stays_when_the_photo_goes() {
    let names = ["a.jpg", "a.txt", "b.jpg", "b.txt"];
    let there = |r: &Rig, folder: &str| {
        let all = std::fs::read_dir(r.dir.0.join(folder))
            .into_iter()
            .flatten();
        let mut all: Vec<String> = all
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        all.sort();
        all
    };
    let begin = |test: &str| {
        let r = rig(test, &names);
        for edits in ["a.xmp", "b.xmp"] {
            std::fs::write(r.dir.0.join("photos").join(edits), edits).unwrap();
        }
        r
    };
    for (slot, folder) in [(0, "keepers"), (1, "prints")] {
        let mut r = begin(&format!("apart{slot}"));
        r.core.mark_resolved(0);
        r.core.quick_sort_to_slot(slot);
        r.finish_sorting();
        assert_eq!(there(&r, folder), ["a.jpg", "a.xmp"]);
        r.core.undo();
        r.finish_sorting();
        r.settle();
        assert_eq!(there(&r, "photos").len(), 6);
    }
    // With a command for what's checked. If the notes are checked as well, they go, too, and once.
    for (checked, arrive) in [
        (
            &["a.jpg", "b.jpg"][..],
            &["a.jpg", "a.xmp", "b.jpg", "b.xmp"][..],
        ),
        (&["a.jpg", "a.txt"], &["a.jpg", "a.txt", "a.xmp"]),
    ] {
        let mut r = begin(&format!("apart{}", arrive.len()));
        r.select(checked);
        r.core.sort_selected(0);
        r.settle();
        assert_eq!(there(&r, "keepers"), arrive);
    }
    // And a new name.
    let mut r = begin("apart_name");
    r.core.mark_resolved(0);
    r.core.dispatch_action(crate::action::Action::Rename);
    r.core.name_file("c.jpg").unwrap();
    r.settle();
    assert_eq!(
        there(&r, "photos"),
        ["a.txt", "b.jpg", "b.txt", "b.xmp", "c.jpg", "c.xmp"]
    );
}

/// It's asked on the window's thread, for each Quick Sort.
#[test]
fn what_goes_along_is_found_at_once_among_a_hundred_thousand() {
    let mut core = crate::app_core_impl::test_support::test_core();
    let names = (0..50_000).flat_map(|n| {
        [
            format!("/trip/IMG_{n:05}.jpg"),
            format!("/trip/IMG_{n:05}.txt"),
        ]
    });
    core.source = Arc::new(FsSource::new(names.map(PathBuf::from).collect()));
    let photo = Path::new("/trip/IMG_00077.jpg");
    let begun = std::time::Instant::now();
    let along = core.along(&[photo.to_path_buf()]);
    let took = begun.elapsed();
    assert!(
        !along.takes(Path::new("/trip/IMG_00077.txt"))
            && along.takes(Path::new("/trip/IMG_00077.xmp"))
    );
    println!("took {took:?}");
    assert!(took < std::time::Duration::from_millis(500), "{took:?}");
}

/// The notes of a photo are data that somebody has checked as well. Filed first, they were found once more beside the photo, and there were three files.
#[test]
fn what_was_checked_with_its_photo_is_copied_once() {
    let names = ["sample.json", "sample.png", "z.jpg"];
    for slot in [0, 1] {
        let mut r = rig(&format!("once{slot}"), &names);
        r.select(&["sample.json", "sample.png"]);
        r.core.sort_selected(slot);
        r.settle();
        let to = r.dir.0.join(["keepers", "prints"][slot as usize]);
        let all = std::fs::read_dir(to)
            .unwrap()
            .map(|e| e.unwrap().file_name());
        let mut all: Vec<_> = all.map(|n| n.into_string().unwrap()).collect();
        all.sort();
        assert_eq!(all, ["sample.json", "sample.png"], "{slot}");
    }
}

/// Two files that somebody views side by side are moved together and come back. Each has its place in the viewer again, so the next command is about
/// the same as the first one would have been.
#[test]
fn both_are_in_their_places_again_after_undo() {
    let names = ["a.jpg", "a.txt", "b.jpg"];
    let mut r = rig("rows_back", &names);
    let deck = |r: &Rig| -> Vec<String> {
        let source = &r.core.source;
        let name = |i| {
            source
                .path(i)
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        };
        (0..source.len()).map(name).collect()
    };
    assert_eq!(deck(&r), names);
    r.select(&["a.jpg", "a.txt"]);
    r.core.sort_selected(0);
    r.settle();
    assert_eq!(deck(&r), ["b.jpg"]);
    r.core.undo();
    r.finish_sorting();
    r.settle();
    assert_eq!(deck(&r), names);
    assert!(r.dir.0.join("photos/a.txt").exists());
}

/// Quick Sort of the photo on screen takes along what belongs to it, whatever Browse lists, also right beside it (the owner, 2027-01-01).
#[test]
fn what_browse_lists_splits_no_photo_in_the_viewer() {
    for (here, hidden) in [(false, false), (true, false), (true, true)] {
        let mut r = rig(&format!("elsewhere{here}{hidden}"), &ABCDE);
        std::fs::write(r.dir.0.join("photos/a.xmp"), "edits").unwrap();
        std::fs::create_dir_all(r.dir.0.join("other")).unwrap();
        r.core.toggle_browse();
        r.core
            .browse_to(r.dir.0.join(if here { "photos" } else { "other" }));
        r.core.browse_set_all_files(true);
        if hidden {
            r.core.toggle_panels();
        }
        r.core.mark_resolved(0);
        r.core.quick_sort_to_slot(0);
        r.finish_sorting();
        let along = r.dir.0.join("keepers/a.xmp").exists();
        assert!(along, "here: {here}, behind Tab: {hidden}");
    }
}

/// What goes along with checked photos. With All Files on, 0.12.0 left an `.xmp` and a Live Photo's film behind whatever was listed, and nothing said so (Codex,
/// Giz and Fabio, 2027-01-01). Now only what somebody sees in a row of its own stays, if it isn't checked as well.
#[test]
fn what_nobody_sees_goes_along() {
    use crate::app_core_impl::browse::tests::{at, rows, settle as listed};
    use crate::browse::Layout;
    use crate::media::{Media, Types};
    let set = |tag: &str, place: &str| {
        let mut r = rig(tag, &["a.jpg", "b.jpg", "c.jpg"]);
        live(&r, "b.jpg", "b.mov");
        std::fs::write(r.dir.0.join("photos/a.xmp"), "edits").unwrap();
        std::fs::create_dir_all(r.dir.0.join("other")).unwrap();
        std::fs::write(r.dir.0.join("other/z.jpg"), "z").unwrap();
        std::fs::write(r.dir.0.join("other/z.xmp"), "z edits").unwrap();
        r.core.toggle_browse();
        r.core.browse_to(r.dir.0.join(place));
        r.core.browse_set_all_files(true);
        listed(&mut r.core);
        r
    };
    let has = |r: &Rig, file: &str| r.dir.0.join(file).exists();
    // Where somebody is when they give the command, and whether what belongs to the photos goes along.
    for moves in [true, false] {
        for (n, (how, goes)) in [
            ("their folder", false), // all of it is in sight, and exactly these are checked
            ("another folder", true),
            ("behind Tab", true),
            ("closed", true),
            ("the checked ones", true),
            ("a filter", true),
            ("only photos", true),
            ("the grid above", true),
            ("the list above", false),
            ("a closed folder above", true),
            ("a moment before they're listed", true),
        ]
        .into_iter()
        .enumerate()
        {
            let place = match how {
                "another folder" | "a moment before they're listed" => "other",
                h if h.ends_with("above") => "",
                _ => "photos",
            };
            let mut r = set(&format!("along{moves}{n}"), place);
            if place.is_empty() {
                let row = at(&r.core, "photos", 0);
                assert!(r.core.browse_set_open(row, true));
                listed(&mut r.core);
                assert!(rows(&r.core).contains(&"b.mov".to_string()));
            }
            r.select(&["a.jpg", "b.jpg"]);
            match how {
                "behind Tab" => r.core.toggle_panels(),
                "closed" => r.core.toggle_browse(),
                "the checked ones" => r.core.browse_to_checked(),
                "a filter" => r.core.browse_set_filter("jpg"),
                "only photos" => {
                    let only = Types::default().with(Media::Photo, true);
                    r.core.browse_set_types(only);
                }
                "the grid above" => r.core.browse_set_layout(Layout::Grid),
                "a closed folder above" => {
                    let row = at(&r.core, "photos", 0);
                    assert!(r.core.browse_set_open(row, false));
                }
                "a moment before they're listed" => r.core.browse_to(r.dir.0.join("photos")),
                _ => {}
            }
            if how != "a moment before they're listed" {
                listed(&mut r.core);
            }
            if moves {
                r.core.sort_selected(0);
                r.finish_sorting();
                r.settle();
                let there = ["a.jpg", "b.jpg", "a.xmp", "b.mov"];
                let there = there.map(|f| has(&r, &format!("keepers/{f}")));
                assert_eq!(there, [true, true, goes, goes], "{how}");
                // And the message says so (#462).
                let theirs = if goes {
                    ", with 2 files that belong to them"
                } else {
                    ""
                };
                assert_eq!(r.said(), format!("2 photos moved to keepers{theirs}"));
                // And all of it comes back.
                r.core.undo();
                r.finish_sorting();
                r.settle();
                let back = ["a.jpg", "b.jpg", "a.xmp", "b.mov"];
                assert!(
                    back.iter().all(|f| has(&r, &format!("photos/{f}"))),
                    "{how}"
                );
            } else {
                r.trash_checked();
                r.settle();
                let gone = ["a.jpg", "b.jpg", "b.mov"].map(|f| !has(&r, &format!("photos/{f}")));
                assert_eq!(gone, [true, true, goes], "the Trash, {how}");
            }
        }
    }
    // One checked photo is in the folder that's listed, and one isn't: each is asked by itself.
    for moves in [true, false] {
        let mut r = set(&format!("both{moves}"), "photos");
        r.select(&["a.jpg", "b.jpg"]);
        r.core.check_file(&r.dir.0.join("other/z.jpg"), true);
        if moves {
            r.core.sort_selected(0);
            r.finish_sorting();
            r.settle();
            let there = ["a.xmp", "b.mov", "z.xmp"].map(|f| has(&r, &format!("keepers/{f}")));
            assert_eq!(there, [false, false, true]);
        } else {
            r.trash_checked();
            r.settle();
            assert!(!has(&r, "photos/b.jpg") && has(&r, "photos/b.mov"));
        }
    }
    // What belongs to a photo is checked as well: they arrive once, and with one name.
    for (copy, place) in [
        (false, "photos"),
        (false, "other"),
        (true, "photos"),
        (true, "other"),
    ] {
        let mut r = set(&format!("as well{copy}{place}"), place);
        r.select(&["a.jpg"]);
        r.core.check_file(&r.dir.0.join("photos/a.xmp"), true);
        let to = if copy { "prints" } else { "keepers" };
        std::fs::create_dir_all(r.dir.0.join(to)).unwrap();
        std::fs::write(r.dir.0.join(to).join("a.jpg"), "another a").unwrap();
        r.core.sort_selected(copy as u8);
        r.finish_sorting();
        r.settle();
        assert_eq!(
            r.files(to),
            ["a-1.jpg", "a-1.xmp", "a.jpg"],
            "{copy} {place}"
        );
        assert!(
            !r.said().contains("belong"),
            "both were chosen: {}",
            r.said()
        );
    }
    // Among the checked files both have a row, and Delete is for one of them.
    let mut r = set("one of both", "photos");
    r.select(&["b.jpg"]);
    r.core.check_file(&r.dir.0.join("photos/b.mov"), true);
    r.core.browse_to_checked();
    listed(&mut r.core);
    r.core.trash_files(vec![r.dir.0.join("photos/b.jpg")]);
    r.settle();
    assert!(!has(&r, "photos/b.jpg") && has(&r, "photos/b.mov"));
}

/// The same for rows that are selected, for Copy and Paste, and for new names: under a filter somebody sees the photos only.
#[test]
fn what_a_filter_hides_goes_along_with_a_row() {
    use crate::app_core_impl::browse::tests::settle as listed;
    for filter in ["", "jpg"] {
        let goes = !filter.is_empty();
        let set = |tag: &str| {
            let mut r = rig(&format!("row{tag}{goes}"), &["a.jpg", "b.jpg"]);
            live(&r, "b.jpg", "b.mov");
            std::fs::write(r.dir.0.join("photos/a.xmp"), "edits").unwrap();
            std::fs::create_dir_all(r.dir.0.join("other")).unwrap();
            r.core.toggle_browse();
            r.core.browse_to(r.dir.0.join("photos"));
            r.core.browse_set_all_files(true);
            r.core.browse_set_filter(filter);
            listed(&mut r.core);
            r
        };
        let has = |r: &Rig, file: &str| r.dir.0.join(file).exists();
        let mut r = set("trash");
        r.core.trash_files(vec![r.dir.0.join("photos/b.jpg")]);
        r.settle();
        assert_eq!(
            !has(&r, "photos/b.mov"),
            goes,
            "the Trash, filter {filter:?}"
        );
        let mut r = set("name");
        r.core
            .rename_many(vec![r.dir.0.join("photos/a.jpg")], Vec::new());
        let edits = r.dir.0.join("photos/a.xmp");
        assert_eq!(r.core.rename_many.along.takes(&edits), goes, "a new name");
    }
}

/// A photo and what belongs to it, both checked, and the destination has another photo of that name. They get a new name together, whatever the list shows: an
/// iPhone's edits would sit beside a stranger's photo otherwise (Fabio, 2027-01-01).
#[test]
fn both_get_one_new_name_wherever_somebody_is() {
    use crate::app_core_impl::browse::tests::settle as listed;
    for (photo, its, new) in [
        (
            "IMG_1.png",
            "IMG_1.json",
            ["IMG_1-1.json", "IMG_1-1.png", "IMG_1.png"],
        ),
        (
            "IMG_1.jpg",
            "IMG_1.aae",
            ["IMG_1-1.aae", "IMG_1-1.jpg", "IMG_1.jpg"],
        ),
        (
            "IMG_1.jpg",
            "IMG_1.xmp",
            ["IMG_1-1.jpg", "IMG_1-1.xmp", "IMG_1.jpg"],
        ),
    ] {
        for how in ["their folder", "closed", "the checked ones"] {
            let mut r = rig(&format!("one name{its}{how}"), &["a.jpg", "b.jpg"]);
            let other = r.dir.0.join("other");
            std::fs::create_dir_all(&other).unwrap();
            std::fs::write(other.join(photo), "the photo").unwrap();
            std::fs::write(other.join(its), "its edits").unwrap();
            std::fs::create_dir_all(r.dir.0.join("keepers")).unwrap();
            std::fs::write(r.dir.0.join("keepers").join(photo), "a stranger").unwrap();
            r.core.toggle_browse();
            r.core.browse_to(other.clone());
            r.core.browse_set_all_files(true);
            listed(&mut r.core);
            r.core.check_file(&other.join(its), true);
            r.core.check_file(&other.join(photo), true);
            match how {
                "closed" => r.core.toggle_browse(),
                "the checked ones" => r.core.browse_to_checked(),
                _ => {}
            }
            listed(&mut r.core);
            r.core.sort_selected(0);
            r.finish_sorting();
            r.settle();
            assert_eq!(r.files("keepers"), new, "{how}");
        }
    }
}

/// The names that only some know: subtitles with a language, and both ways to name an `.xmp`. What's listed stays, and under a filter all of it goes along.
#[test]
fn whatever_belongs_to_a_file_goes_by_one_rule() {
    use crate::app_core_impl::browse::tests::settle as listed;
    let names = [
        "film.mp4",
        "film.en.forced.srt",
        "photo.jpg",
        "photo.jpg.xmp",
    ];
    for (filter, goes) in [("", false), ("film.mp4", true)] {
        let mut r = rig(&format!("one rule{goes}"), &["a.jpg"]);
        let other = r.dir.0.join("other");
        std::fs::create_dir_all(&other).unwrap();
        names
            .iter()
            .for_each(|n| std::fs::write(other.join(n), "x").unwrap());
        r.core.toggle_browse();
        r.core.browse_to(other.clone());
        r.core.browse_set_all_files(true);
        r.core.browse_set_filter(filter);
        listed(&mut r.core);
        for name in ["film.mp4", "photo.jpg"] {
            r.core.check_file(&other.join(name), true);
        }
        r.core.sort_selected(0);
        r.finish_sorting();
        r.settle();
        let there = names.map(|n| r.dir.0.join("keepers").join(n).exists());
        assert_eq!(there, [true, goes, true, goes], "filter {filter:?}");
    }
}

/// Cut under a filter, then Paste somewhere else: what was hidden at the Cut comes along, and what was in sight and not chosen stays.
#[test]
fn a_cut_remembers_what_was_in_sight() {
    use crate::app_core_impl::browse::tests::{at, settle as listed};
    for (filter, goes) in [("", false), ("jpg", true)] {
        let mut r = rig(&format!("cut{goes}"), &["a.jpg", "b.jpg"]);
        live(&r, "b.jpg", "b.mov");
        std::fs::create_dir_all(r.dir.0.join("other")).unwrap();
        r.core.toggle_browse();
        r.core.browse_to(r.dir.0.join("photos"));
        r.core.browse_set_all_files(true);
        r.core.browse_set_filter(filter);
        listed(&mut r.core);
        r.core.browse_take_keys(true);
        let row = at(&r.core, "b.jpg", 0);
        r.core.browse_click(row);
        r.core.browse_copy_picked(true);
        r.core.browse_set_filter("");
        r.core.browse_to(r.dir.0.join("other"));
        listed(&mut r.core);
        let cut = vec![r.dir.0.join("photos/b.jpg")];
        assert!(r.core.browse_paste(cut, true));
        r.finish_sorting();
        r.settle();
        let there = ["b.jpg", "b.mov"].map(|n| r.dir.0.join("other").join(n).exists());
        assert_eq!(there, [true, goes], "filter {filter:?}");
    }
}

/// "Move 2 Checked Files Here" and the same for Copy: the list shows where they go, and not where they are (Fabio, 2027-01-01). And from the list of their own
/// folder to another one, as with a drag.
#[test]
fn what_belongs_to_checked_files_comes_here_as_well() {
    use crate::app_core_impl::browse::tests::settle as listed;
    for moves in [true, false] {
        let mut r = rig(&format!("here{moves}"), &["a.jpg", "b.jpg", "c.jpg"]);
        live(&r, "b.jpg", "b.mov");
        std::fs::write(r.dir.0.join("photos/a.xmp"), "edits").unwrap();
        std::fs::create_dir_all(r.dir.0.join("other")).unwrap();
        r.core.toggle_browse();
        r.core.browse_to(r.dir.0.join("photos"));
        r.core.browse_set_all_files(true);
        listed(&mut r.core);
        r.select(&["a.jpg", "b.jpg"]);
        r.core.browse_to(r.dir.0.join("other"));
        listed(&mut r.core);
        r.core.browse_put_checked(None, moves);
        r.finish_sorting();
        r.settle();
        assert_eq!(r.files("other"), ["a.jpg", "a.xmp", "b.jpg", "b.mov"]);
        let stays = ["a.xmp", "b.mov"].map(|f| r.dir.0.join("photos").join(f).exists());
        assert_eq!(stays, [!moves; 2], "moves: {moves}");
    }
}

/// A photo and its notes were moved with one command. Meanwhile other notes got the old name. Undo leaves the first ones where they are, and those that are
/// there now are neither in the viewer nor checked (the review of 2027-01-01).
#[test]
fn undo_takes_no_other_file_for_the_one_that_stayed() {
    let mut r = rig("partly", &["a.jpg", "a.txt", "b.jpg"]);
    r.select(&["a.jpg", "a.txt"]);
    r.core.sort_selected(0);
    r.settle();
    std::fs::write(r.dir.0.join("photos/a.txt"), "other notes").unwrap();
    r.core.undo();
    r.finish_sorting();
    r.settle();
    assert_eq!(r.deck(), ["a.jpg", "b.jpg"]);
    let other = r.dir.0.join("photos/a.txt");
    assert!(!r.core.files_checked().iter().any(|(_, p)| *p == other));
    assert_eq!(std::fs::read_to_string(other).unwrap(), "other notes");
}

/// The drive with the moved files was away for the first Undo. The second one brings both back to their places.
#[test]
fn a_second_undo_still_knows_the_places() {
    let names = ["a.jpg", "a.txt", "b.jpg"];
    let mut r = rig("again", &names);
    r.select(&["a.jpg", "a.txt"]);
    r.core.sort_selected(0);
    r.settle();
    let (there, away) = (r.dir.0.join("keepers"), r.dir.0.join("away"));
    std::fs::rename(&there, &away).unwrap();
    r.core.undo();
    r.finish_sorting();
    r.settle();
    assert_eq!(r.deck(), ["b.jpg"]);
    std::fs::rename(&away, &there).unwrap();
    r.core.undo();
    r.finish_sorting();
    r.settle();
    assert_eq!(r.deck(), names);
    assert_eq!(r.core.files_checked().len(), 2);
}

/// A film with data of its own, and two photos that share a caption. Nothing is copied twice, and nothing gets another name for it.
#[test]
fn a_copy_has_each_file_once() {
    for (n, (deck, chosen, there)) in [
        (
            &["clip.json", "clip.mov", "other.jpg"][..],
            &["clip.json", "clip.mov"][..],
            &["clip.json", "clip.mov"][..],
        ),
        (
            &["a.jpg", "a.png", "a.txt", "other.jpg"],
            &["a.jpg", "a.png", "a.txt"],
            &["a.jpg", "a.png", "a.txt"],
        ),
        // Here the caption isn't in the viewer, and goes along with the first of its photos.
        (
            &["a.jpg", "a.png", "other.jpg"],
            &["a.jpg", "a.png"],
            &["a.jpg", "a.png", "a.txt"],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut r = rig(&format!("once{n}"), deck);
        if n > 0 {
            std::fs::write(r.dir.0.join("photos/a.txt"), "a caption").unwrap();
        }
        r.select(chosen);
        r.core.sort_selected(1);
        r.settle();
        assert_eq!(r.files("prints"), there, "{n}");
    }
}

/// Somebody had opened a Live Photo's film by itself, so it has a place in the viewer. It goes along when its photo is renamed or moved, and that place
/// doesn't keep the old name.
#[test]
fn a_film_that_went_along_leaves_no_old_name_in_the_viewer() {
    for how in ["renamed", "moved", "moved with others"] {
        let mut r = rig(
            &format!("film {how}"),
            &["a.jpg", "b.jpg", "p.jpg", "p.mov"],
        );
        live(&r, "p.jpg", "p.mov");
        // As when its folder was read.
        let (source, root) = (r.core.source.clone(), r.dir.0.join("photos"));
        (r.core).install_playlist(source, root.clone(), Some(root.clone()), false, 2, false);
        r.shown();
        match how {
            "renamed" => {
                r.core
                    .rename_the_file(&root.join("p.jpg"), "q.jpg", None)
                    .unwrap();
            }
            "moved" => r.core.quick_sort_to_slot(0),
            _ => {
                r.select(&["b.jpg", "p.jpg"]);
                r.core.sort_selected(0);
            }
        }
        r.finish_sorting();
        r.settle();
        let deck = r.deck();
        assert!(!deck.iter().any(|n| n == "p.mov"), "{how}: {deck:?}");
        if how == "renamed" {
            assert_eq!(deck, ["a.jpg", "b.jpg", "q.jpg", "q.mov"]);
        }
        r.core.undo();
        r.finish_sorting();
        r.settle();
        assert!(root.join("p.mov").exists() && root.join("p.jpg").exists());
    }
}
