use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{at, rows, settle};
use super::super::browse_put::Put;
use super::*;

const FILES: [&str; 7] = [
    "trip/a.jpg",
    "trip/b.jpg",
    "trip/in/x.jpg",
    "trip/in/deep/y.jpg",
    "trip/out/w.jpg",
    "other/z.jpg",
    "other/in/q.jpg",
];

fn done(core: &mut AppCore) {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while core.batch_running() || core.quick_sort_queue().busy() {
        core.poll_quick_sort();
        assert!(std::time::Instant::now() < end);
    }
    settle(core);
}

fn start(folder: &str) -> (tempfile::TempDir, PathBuf, AppCore) {
    let (dir, root) = tree(&FILES);
    let mut core = viewing(&root, folder, 0);
    core.persist_prefs = false;
    core.native_toast = true;
    (dir, root, core)
}

fn said(core: &AppCore) -> &str {
    core.toast_native
        .as_ref()
        .map_or("", |t| t.message.as_str())
}

fn deck(core: &AppCore) -> Vec<String> {
    let all = 0..core.source.len();
    all.map(|i| core.source.name(i).to_string()).collect()
}

#[cfg(target_os = "macos")] // only its Trash can be stood in for
fn rescans(core: &mut AppCore) -> bool {
    let effects = std::mem::take(&mut core.effects);
    let scan = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::BeginDirScan { .. });
    effects.iter().any(scan)
}

/// Selected in Browse and deleted: one at once, and more after the question. The tree loses it, and its checks go and come with it.
#[test]
fn a_folder_goes_to_the_trash_and_comes_back() {
    let (_dir, root, mut core) = start("trip");
    let inside = root.join("trip/in/x.jpg");
    core.check_file(&inside, true);
    core.browse_focus(at(&core, "in", 0));
    core.browse_trash_picked();
    assert!(!core.dialog_open, "one goes at once");
    done(&mut core);
    assert_eq!(
        said(&core),
        format!("in moved to the {}", crate::batch::TRASH)
    );
    assert!(!root.join("trip/in").exists());
    assert_eq!(rows(&core), ["out", "a.jpg", "b.jpg"]);
    let tree = |core: &AppCore| -> Vec<String> {
        let rows = core.browse_tree_rows();
        rows.iter().map(|r| r.name.to_string()).collect()
    };
    assert!(!tree(&core).contains(&"in".into()), "{:?}", tree(&core));
    assert!(!core.is_checked(&inside));
    assert_eq!(
        deck(&core),
        ["a.jpg", "b.jpg"],
        "the viewer has nothing to do with it"
    );
    #[cfg(target_os = "macos")]
    {
        core.undo();
        done(&mut core);
        assert_eq!(said(&core), "Restored in");
        assert!(root.join("trip/in/deep/y.jpg").is_file());
        assert_eq!(rows(&core), ["in", "out", "a.jpg", "b.jpg"]);
        assert!(core.is_checked(&inside));
    }
}

/// With more than one it asks, and what's in a selected folder isn't counted: it goes along.
#[test]
fn several_are_counted_once() {
    let (_dir, root, mut core) = start("trip");
    assert!(core.browse_set_open(at(&core, "in", 0), true));
    settle(&mut core);
    core.browse_pick_all();
    core.effects.clear();
    // A menu that names the number says the one the question will: fewer than there are selected rows.
    assert_eq!(core.browse_trash_count(), 4);
    assert!(core.browse_view().selected > 4);
    core.browse_trash_picked();
    let asked = core.effects.iter().find_map(|e| match e {
        contract::CoreEffect::ShowDeleteConfirm { name, many, .. } => Some((name.clone(), *many)),
        _ => None,
    });
    assert_eq!(asked, Some(("4 items".into(), true)));
    let no = contract::DialogResult::ConfirmAnswered(false);
    core.handle(contract::CoreEvent::DialogResolved(no));
    assert!(root.join("trip/in/x.jpg").is_file() && root.join("trip/a.jpg").is_file());
    core.trash_all(
        vec![root.join("trip/a.jpg"), root.join("trip/in/x.jpg")],
        vec![root.join("trip/in"), root.join("trip/in/deep")],
    );
    done(&mut core);
    assert_eq!(
        said(&core),
        format!("2 items moved to the {}", crate::batch::TRASH)
    );
    assert_eq!(rows(&core), ["out", "b.jpg"]);
    #[cfg(target_os = "macos")]
    {
        core.undo();
        done(&mut core);
        assert_eq!(said(&core), "2 items back where they were");
        for f in FILES {
            assert!(root.join(f).is_file(), "{f}");
        }
    }
}

/// The folder that the viewer shows: its photos are gone with it, Browse is in the one above, and Undo opens it again.
#[test]
fn the_viewers_own_folder_can_go() {
    let (_dir, root, mut core) = start("trip/in");
    core.browse_to(root.join("trip/in/deep"));
    settle(&mut core);
    core.trash_all(Vec::new(), vec![root.join("trip/in")]);
    done(&mut core);
    assert_eq!(deck(&core), [""; 0]);
    assert_eq!(core.browse_view().folder, Some(root.join("trip")));
    assert_eq!(rows(&core), ["out", "a.jpg", "b.jpg"]);
    #[cfg(target_os = "macos")]
    {
        core.effects.clear();
        core.undo();
        done(&mut core);
        assert!(rescans(&mut core), "the viewer reads it again");
        assert!(root.join("trip/in/x.jpg").is_file());
    }
}

/// Into another folder. The viewer and Browse go along, and so does everything else that knows it by its path.
#[test]
fn a_folder_moves_with_everybody_in_it() {
    let (_dir, root, mut core) = start("trip/in");
    core.browse_to(root.join("trip/in"));
    settle(&mut core);
    core.settings.pinned_folders = vec![root.join("trip/in/deep")];
    let to = root.join("other");
    // With a slash at its end, which a join with one in it doesn't always leave there on Windows.
    let folder = root.join("trip/in").join("");
    assert!(core.browse_put(vec![folder], &to, Put::Usual));
    assert!(core.renaming(), "nothing else starts meanwhile");
    done(&mut core);
    // There's another "in" over there, and it stays as it is.
    assert!(to.join("in/q.jpg").is_file() && !to.join("in/x.jpg").exists());
    let new = core.browse_view().folder.unwrap();
    assert_eq!(new.parent(), Some(to.as_path()));
    assert!(new.join("x.jpg").is_file() && new.join("deep/y.jpg").is_file());
    assert_eq!(core.source.path(0), Some(new.join("x.jpg").as_path()));
    assert_eq!(core.settings.pinned_folders, [new.join("deep")]);
    core.undo();
    done(&mut core);
    let back = root.join("trip/in");
    assert_eq!(core.source.path(0), Some(back.join("x.jpg").as_path()));
    assert_eq!(core.browse_view().folder, Some(back.clone()));
    assert!(back.join("deep/y.jpg").is_file() && !new.exists());
}

#[test]
fn a_folder_is_copied_and_the_copy_goes_again() {
    let (_dir, root, mut core) = start("trip");
    let both = vec![root.join("trip/in"), root.join("trip/a.jpg")];
    assert!(core.browse_put(both, &root.join("other"), Put::Copy));
    done(&mut core);
    assert_eq!(said(&core), "2 items copied to other");
    let there = |f: &str| root.join("other").join(f).is_file();
    assert!(there("a.jpg") && there("in/q.jpg") && !there("in/x.jpg"));
    assert!(FILES.iter().all(|f| root.join(f).is_file()));
    assert_eq!(std::fs::read_dir(root.join("other")).unwrap().count(), 4);
    #[cfg(target_os = "macos")]
    {
        core.undo();
        done(&mut core);
        assert!(FILES.iter().all(|f| root.join(f).is_file()));
        assert!(!there("a.jpg"));
    }
}

/// Each of them says why, and nothing has happened. A file that was selected with it stays, too.
#[test]
fn some_folders_stay() {
    let (_dir, root, mut core) = start("trip");
    let file = root.join("trip/a.jpg");
    std::fs::create_dir(root.join("trip/stuck")).unwrap();
    core.trash_all(Vec::new(), vec![root.join("trip/stuck")]);
    done(&mut core);
    let stays = crate::folder_work::STAYS;
    let trash = crate::batch::TRASH;
    assert_eq!(
        said(&core),
        format!("Couldn't move stuck to the {trash}. {stays}")
    );
    assert!(
        !core.dialog_open,
        "nobody is asked to delete a folder for good"
    );
    std::fs::create_dir_all(root.join("trip/out/Old.photoslibrary")).unwrap();
    core.trash_all(Vec::new(), vec![root.join("trip/out")]);
    done(&mut core);
    assert!(
        said(&core).ends_with(crate::folder_work::LIBRARY),
        "{}",
        said(&core)
    );
    let top = Path::new(if cfg!(windows) { "C:\\" } else { "/" }).to_path_buf();
    core.trash_all(vec![file.clone()], vec![top]);
    assert!(said(&core).contains("needs"), "{}", said(&core));
    // The archive in there is read again and again.
    let zip = root.join("trip/in/all.zip");
    let deck = crate::app_core_impl::test_support::FakeArchive {
        names: vec!["1.jpg".into()],
        container: zip.clone(),
    };
    core.rebuild_playlist(Arc::new(deck), zip, None, false, 0);
    core.trash_all(vec![file.clone()], vec![root.join("trip/in")]);
    assert_eq!(said(&core), OPEN_IN_THERE);
    done(&mut core);
    assert!(file.is_file() && root.join("trip/in/x.jpg").is_file() && core.undo_stack.is_empty());
}

// ── What a command is about, when files change while somebody decides (a review, 2026-12-30) ──

/// Another program takes the selected file away. Then nothing is selected, and Delete isn't about the folder beside it.
#[test]
fn a_file_that_another_program_took_leaves_nothing_selected() {
    let (_dir, root, mut core) = start("trip");
    core.browse_to(root.join("other"));
    settle(&mut core);
    core.browse_focus(at(&core, "z.jpg", 0));
    std::fs::rename(root.join("other/z.jpg"), root.join("kept.jpg")).unwrap();
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(core.browse_view().selected, 0);
    core.browse_trash_picked();
    done(&mut core);
    assert!(root.join("other/in/q.jpg").exists(), "{}", said(&core));
    // Down goes on from where it was, and when it's back, it's selected again if nobody has chosen another.
    std::fs::rename(root.join("kept.jpg"), root.join("other/z.jpg")).unwrap();
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(core.browse_view().selected, 1);
}

/// Another program was quicker, and Delete was pressed before the list knew. That Delete does nothing, and the next one mustn't be about the folder beside
/// it. A whole folder went like that (Armin, 2026-12-30).
#[test]
fn a_delete_that_came_too_late_selects_nothing() {
    let (_dir, root, mut core) = start("trip");
    core.browse_to(root.join("other"));
    settle(&mut core);
    core.browse_focus(at(&core, "z.jpg", 0));
    std::fs::rename(root.join("other/z.jpg"), root.join("kept.jpg")).unwrap();
    for _ in 0..2 {
        core.browse_trash_picked();
        done(&mut core);
        core.browse_refresh();
        settle(&mut core);
        assert_eq!(core.browse_view().selected, 0, "{}", said(&core));
    }
    assert!(root.join("other/in/q.jpg").exists());
}

/// Blaze has deleted it and brought it back. When another program deletes it after that, it isn't Blaze's doing any more.
#[test]
#[cfg(target_os = "macos")] // only its Trash can be stood in for
fn what_happens_after_an_undo_isnt_ours() {
    let (_dir, root, mut core) = start("trip");
    core.browse_to(root.join("other"));
    settle(&mut core);
    core.browse_focus(at(&core, "z.jpg", 0));
    core.browse_trash_picked();
    done(&mut core);
    core.undo();
    done(&mut core);
    core.browse_focus(at(&core, "z.jpg", 0));
    std::fs::rename(root.join("other/z.jpg"), root.join("kept.jpg")).unwrap();
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(core.browse_view().selected, 0);
}

/// Several are selected, and the last click took one of them out again. The arrows go on from that one, but it isn't selected, not even when the others are gone.
#[test]
fn a_row_that_was_clicked_off_stays_off() {
    let (_dir, root, mut core) = start("trip");
    let toggle = |core: &mut AppCore, name: &str| {
        core.browse_pick(at(core, name, 0), crate::browse_picks::Pick::Toggle);
    };
    core.browse_focus(at(&core, "a.jpg", 0));
    for name in ["b.jpg", "out", "out"] {
        toggle(&mut core, name);
    }
    assert_eq!(core.browse_view().selected, 2);
    for name in ["a.jpg", "b.jpg"] {
        std::fs::rename(root.join("trip").join(name), root.join(name)).unwrap();
    }
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(core.browse_view().selected, 0, "{:?}", rows(&core));
    core.browse_trash_picked();
    done(&mut core);
    assert!(root.join("trip/out/w.jpg").exists());
}

/// Another program has the copy open, so it can't go. It can once that's closed.
#[test]
#[cfg(unix)]
fn undoing_a_copy_can_be_tried_again() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, root, mut core) = start("trip");
    let copy = root.join("other/a.jpg");
    assert!(core.browse_put(
        vec![root.join("trip/a.jpg")],
        &root.join("other"),
        Put::Copy
    ));
    done(&mut core);
    assert!(copy.is_file());
    let may = |mode| {
        let rights = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(root.join("other"), rights).unwrap();
    };
    may(0o555);
    if std::fs::write(root.join("other/probe"), "").is_ok() {
        return may(0o755); // as root nothing is locked, and there's nothing to see
    }
    core.undo();
    done(&mut core);
    may(0o755);
    assert!(copy.is_file() && !core.undo_stack.is_empty());
    assert_eq!(
        said(&core),
        "Couldn't remove the copy of a.jpg. Undo will try once more"
    );
    core.undo();
    done(&mut core);
    assert!(
        !copy.exists() && core.undo_stack.is_empty(),
        "{}",
        said(&core)
    );
}

/// The same for several at once: one of the copies is open in another program, or its folder is locked.
#[cfg(unix)]
#[test]
fn undoing_several_copies_says_how_many_stay() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, root, mut core) = start("trip");
    let other = root.join("other");
    let may = |mode| {
        let rights = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&other, rights).unwrap();
    };
    let files = ["a.jpg", "b.jpg"].map(|n| root.join("trip").join(n));
    assert!(core.browse_put(files.to_vec(), &other, Put::Copy));
    done(&mut core);
    may(0o555);
    if std::fs::write(other.join("probe"), "").is_ok() {
        return may(0o755); // as root nothing is locked
    }
    core.undo();
    done(&mut core);
    assert_eq!(
        said(&core),
        "2 copies couldn't be removed. Undo will try once more"
    );
    core.undo();
    done(&mut core);
    may(0o755);
    assert_eq!(said(&core), "2 copies couldn't be removed");
    assert!(other.join("a.jpg").is_file() && core.undo_stack.is_empty());
}

/// Blaze's own Delete goes on with the next one, so that somebody can press it again.
#[test]
fn after_a_delete_of_its_own_the_next_one_is_selected() {
    let (_dir, root, mut core) = start("trip");
    core.browse_focus(at(&core, "a.jpg", 0));
    core.browse_trash_picked();
    done(&mut core);
    settle(&mut core);
    assert!(!root.join("trip/a.jpg").exists());
    let row = core.browse_view().focus.expect("something is selected");
    assert_eq!(core.browse_row(row).unwrap().name, "b.jpg");
}

/// A filter that hides the selected file selects nothing instead: the only row that's left may be a whole folder.
#[test]
fn a_filter_selects_nothing_that_nobody_chose() {
    let (_dir, root, mut core) = start("trip");
    core.browse_focus(at(&core, "a.jpg", 0));
    core.browse_set_filter("out");
    settle(&mut core);
    assert_eq!(rows(&core), ["out"]);
    core.browse_trash_picked();
    done(&mut core);
    assert!(root.join("trip/out/w.jpg").exists(), "{}", said(&core));
}

/// The menu's word and the command are about the same files, with a folder open in the list, too.
#[test]
fn check_says_what_it_does_with_a_folder_open() {
    let (_dir, root, mut core) = start("trip");
    assert!(core.browse_set_open(at(&core, "in", 0), true));
    settle(&mut core);
    core.browse_focus(at(&core, "x.jpg", 0));
    core.browse_pick(at(&core, "a.jpg", 0), crate::browse_picks::Pick::Toggle);
    assert_eq!(core.browse_view().selected, 2);
    core.browse_check(at(&core, "a.jpg", 0), false);
    assert!(core.is_checked(&root.join("trip/a.jpg")));
    let count = core.browse_check_count();
    core.browse_check_picked();
    assert!(core.is_checked(&root.join("trip/in/x.jpg")));
    assert_eq!(count, (2, false), "{:?}", rows(&core));
}

/// A Live Photo's movie or a sidecar goes along with a photo that's moved in Browse, which doesn't list them. In another program somebody has seen them all and
/// has chosen one, so it's that one (the owner, 2026-12-30).
#[test]
fn from_another_program_its_exactly_the_chosen_files() {
    for how in [
        "paste",
        "drop",
        "copied in both",
        "drag from here",
        "copied here",
    ] {
        let (_dir, root) = tree(&["other/a.jpg", "other/a.xmp", "trip/b.jpg"]);
        let mut core = viewing(&root, "trip", 0);
        core.persist_prefs = false;
        let (file, trip) = (root.join("other/a.jpg"), root.join("trip"));
        if how.starts_with("copied") {
            core.browse_to(root.join("other"));
            settle(&mut core);
            core.browse_focus(at(&core, "a.jpg", 0));
            core.browse_copy_picked(true);
        }
        core.browse_to(trip.clone());
        settle(&mut core);
        let files = vec![file.clone()];
        assert!(match how {
            "drop" => core.browse_put_from_outside(files, &trip, Put::Move),
            "drag from here" => core.browse_put(files, &trip, Put::Move),
            "copied in both" => core.browse_paste_from(files, true, false),
            _ => core.browse_paste(files, true),
        });
        done(&mut core);
        assert!(trip.join("a.jpg").is_file() && !file.exists(), "{how}");
        let ours = how.ends_with("here");
        assert_eq!(trip.join("a.xmp").exists(), ours, "{how}");
        assert_eq!(root.join("other/a.xmp").exists(), !ours, "{how}");
    }
}

#[test]
fn pasting_a_document_leaves_the_one_beside_it() {
    let (_dir, root, mut core) = start("trip");
    let file = root.join("other/report.docx");
    let sibling = root.join("other/report.txt");
    std::fs::write(&file, b"document").unwrap();
    std::fs::write(&sibling, b"separate document").unwrap();
    assert!(core.browse_paste(vec![file], true));
    done(&mut core);
    assert!(root.join("trip/report.docx").exists());
    assert!(sibling.exists(), "{}", said(&core));
}

/// Somebody has put a file into the copy since. Taking the copy back would take that along.
#[test]
fn undoing_a_copied_folder_keeps_new_work_in_it() {
    let (_dir, root, mut core) = start("trip");
    assert!(core.browse_put(vec![root.join("trip/out")], &root.join("other"), Put::Copy));
    done(&mut core);
    let copy = root.join("other/out");
    let new = copy.join("new-work.docx");
    std::fs::write(&new, b"only copy").unwrap();
    core.undo();
    done(&mut core);
    assert!(new.is_file());
    assert!(
        said(&core).contains("Something in it has changed since"),
        "{}",
        said(&core)
    );
}

/// The folder was moved, and another one has its name there by now. That one was never moved, so it isn't moved back.
#[test]
fn undoing_a_moved_folder_leaves_another_one_alone() {
    let (_dir, root, mut core) = start("trip");
    let old = root.join("trip/out");
    assert!(core.browse_put(vec![old.clone()], &root.join("other"), Put::Move));
    done(&mut core);
    let now = root.join("other/out");
    std::fs::rename(&now, root.join("kept")).unwrap();
    std::fs::create_dir(&now).unwrap();
    std::fs::write(now.join("other.docx"), b"different folder").unwrap();
    core.undo();
    done(&mut core);
    assert!(now.join("other.docx").is_file() && !old.exists());
    assert_eq!(
        said(&core),
        "Couldn't move out back. Another folder is in its place now."
    );
}

/// Another folder has its old place. Once that's free again, Undo works.
#[test]
fn a_moved_folder_goes_back_once_its_name_is_free() {
    let (_dir, root, mut core) = start("trip");
    let old = root.join("trip/out");
    assert!(core.browse_put(vec![old.clone()], &root.join("other"), Put::Move));
    done(&mut core);
    let now = root.join("other/out");
    std::fs::create_dir(&old).unwrap();
    std::fs::write(old.join("other.docx"), b"different folder").unwrap();
    core.undo();
    done(&mut core);
    assert_eq!(said(&core), "Couldn't move out back. That name is taken.");
    assert!(now.is_dir() && old.join("other.docx").is_file());
    let undo = core.undo_stack.last().map(|a| a.menu_label());
    assert_eq!(undo.as_deref(), Some("Undo Move out"));
    std::fs::rename(&old, root.join("kept")).unwrap();
    core.undo();
    done(&mut core);
    assert!(!now.exists() && old.is_dir());
    assert_eq!(said(&core), "out is back where it was");
}

/// While the question is on screen another file takes the place of one of them. Yes was about the first one.
#[test]
fn a_yes_is_about_what_was_there_when_it_was_asked() {
    let (_dir, root, mut core) = start("trip");
    core.browse_focus(at(&core, "a.jpg", 0));
    core.browse_pick(at(&core, "out", 0), crate::browse_picks::Pick::Toggle);
    core.browse_pick(at(&core, "b.jpg", 0), crate::browse_picks::Pick::Toggle);
    core.browse_trash_picked();
    assert!(core.dialog_open);
    let (a, out) = (root.join("trip/a.jpg"), root.join("trip/out"));
    std::fs::rename(&a, root.join("kept.jpg")).unwrap();
    std::fs::write(&a, b"unrelated").unwrap();
    std::fs::rename(&out, root.join("kept")).unwrap();
    std::fs::create_dir(&out).unwrap();
    yes(&mut core);
    assert!(a.exists() && out.exists(), "{}", said(&core));
    assert!(
        !root.join("trip/b.jpg").exists(),
        "that one was meant: {}",
        said(&core)
    );
}

/// On a busy computer nobody has looked yet which files these are. The question waits for that: another file that comes after it isn't what the Yes is about.
#[test]
fn no_question_before_somebody_has_looked() {
    use crate::file_stamp::late;
    // One file on a drive without a Trash, several of them, and several that go to the Trash.
    for (folder, names) in [("nobin", 1), ("nobin", 2), ("trip", 2)] {
        let (_dir, root) = tree(&["nobin/a.jpg", "nobin/b.jpg", "trip/a.jpg", "trip/b.jpg"]);
        let mut core = viewing(&root, folder, 0);
        core.browse_focus(at(&core, "a.jpg", 0));
        if names > 1 {
            core.browse_pick(at(&core, "b.jpg", 0), crate::browse_picks::Pick::Toggle);
        }
        late::hold();
        core.effects.clear();
        core.browse_trash_picked();
        let asks = |core: &AppCore| {
            let asks = |e: &contract::CoreEffect| {
                matches!(e, contract::CoreEffect::ShowDeleteConfirm { .. })
            };
            core.effects.iter().filter(|e| asks(e)).count()
        };
        for _ in 0..5 {
            core.now += Duration::from_millis(100);
            core.tick();
        }
        assert!(asks(&core) == 0 && !core.dialog_open, "{folder}, {names}");
        assert!(core.work_pending(), "the host comes back");
        late::let_go();
        core.tick();
        assert!(asks(&core) == 1 && core.dialog_open, "{folder}, {names}");
        // From here on it's another one, and stays.
        let a = root.join(folder).join("a.jpg");
        std::fs::rename(&a, root.join("kept.jpg")).unwrap();
        std::fs::write(&a, "somebody else's").unwrap();
        yes(&mut core);
        if core.dialog_open {
            yes(&mut core); // and for good, where there's no Trash
        }
        assert_eq!(
            std::fs::read_to_string(&a).unwrap_or_default(),
            "somebody else's",
            "{folder}, {names}"
        );
    }
}

/// The drive never answers. Nothing comes up any more after a while, and nobody has to wait for it.
#[test]
fn a_drive_that_doesnt_answer_gets_no_question() {
    use crate::file_stamp::late;
    let (_dir, root, mut core) = start("trip");
    core.browse_focus(at(&core, "a.jpg", 0));
    core.browse_pick(at(&core, "b.jpg", 0), crate::browse_picks::Pick::Toggle);
    late::hold();
    core.browse_trash_picked();
    let question = core.selection.question.as_ref().unwrap();
    question.asked.one_more();
    core.tick();
    assert_eq!(said(&core), "", "for a moment there's nothing to say");
    core.now += Duration::from_secs(1);
    core.tick();
    assert_eq!(said(&core), "Checking 1 of 2…");
    // It's slow, and it does answer: that's not too long, however long it takes.
    for _ in 0..5 {
        core.now += Duration::from_secs(9);
        let question = core.selection.question.as_ref().expect("still waiting");
        question.asked.one_more();
        core.tick();
    }
    core.now += Duration::from_secs(11);
    core.tick();
    assert_eq!(
        said(&core),
        "That drive isn't answering. Nothing was deleted."
    );
    late::let_go();
    core.tick();
    assert!(!core.dialog_open && !core.work_pending());
    assert!(root.join("trip/a.jpg").is_file());
}

/// A menu is open on a folder, and another one takes its place. Delete in there is about the first.
#[test]
fn a_menu_is_about_what_was_there_when_it_opened() {
    let (_dir, root, mut core) = start("trip");
    for name in ["out", "a.jpg"] {
        let it = root.join("trip").join(name);
        let menu = core.browse_to_trash(at(&core, name, 0)).unwrap();
        std::fs::rename(&it, root.join("kept")).unwrap();
        match name {
            "out" => {
                std::fs::create_dir(&it).unwrap();
                std::fs::write(it.join("new.docx"), "somebody else's").unwrap();
            }
            _ => std::fs::write(&it, "somebody else's").unwrap(),
        }
        core.browse_trash_these(menu);
        done(&mut core);
        settle(&mut core);
        assert!(it.exists(), "{name}: {}", said(&core));
        if name == "out" {
            std::fs::remove_dir_all(root.join("kept")).unwrap();
        }
    }
}

/// A folder takes the place of a selected file. Nobody has selected that, alone or among others, and Delete would take all that's in it.
#[test]
fn a_selected_file_doesnt_become_a_folder() {
    for several in [false, true] {
        let (_dir, root, mut core) = start("trip");
        core.browse_focus(at(&core, "a.jpg", 0));
        if several {
            core.browse_pick(at(&core, "b.jpg", 0), crate::browse_picks::Pick::Toggle);
        }
        let a = root.join("trip/a.jpg");
        std::fs::rename(&a, root.join("kept.jpg")).unwrap();
        std::fs::create_dir(&a).unwrap();
        std::fs::write(a.join("work.docx"), "somebody else's").unwrap();
        core.browse_refresh();
        settle(&mut core);
        let row = core.browse_row(at(&core, "a.jpg", 0).row).unwrap();
        assert!(!row.selected, "several: {several}");
        core.browse_trash_picked();
        done(&mut core);
        assert!(a.join("work.docx").is_file(), "{}", said(&core));
    }
}

/// Blaze takes a file away, and another program puts one there at once. Later that one goes, too, and that's not Blaze's doing: nothing else is selected for it, or the
/// next Delete would take whatever is beside it, such as a whole folder.
#[test]
fn what_blaze_took_away_counts_once() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "other", 0);
    core.browse_to(root.join("trip"));
    settle(&mut core);
    let a = root.join("trip/a.jpg");
    core.browse_focus(at(&core, "a.jpg", 0));
    core.browse_trash_picked();
    // It's done, and before the folder is read again there's another file of that name.
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while a.exists() && std::time::Instant::now() < end {
        std::thread::sleep(Duration::from_millis(1));
    }
    std::fs::write(&a, "somebody else's").unwrap();
    done(&mut core);
    settle(&mut core);
    let focus = |core: &AppCore| {
        let row = core.browse_view().focus?;
        core.browse_row(row).map(|r| r.name)
    };
    assert_eq!(focus(&core).as_deref(), Some("a.jpg"));
    std::fs::remove_file(&a).unwrap();
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(focus(&core), None, "nobody has chosen another one");
}

fn yes(core: &mut AppCore) {
    core.handle(contract::CoreEvent::DialogResolved(
        contract::DialogResult::ConfirmAnswered(true),
    ));
    done(core);
}

/// The same for good, where nothing brings it back: a file just as large and just as old isn't the one from the question.
#[test]
fn for_good_goes_only_the_very_file_that_was_asked_about() {
    let (_dir, root) = tree(&["nobin/a.jpg", "nobin/b.jpg"]);
    let mut core = viewing(&root, "nobin", 0);
    core.browse_focus(at(&core, "a.jpg", 0));
    core.browse_trash_picked();
    assert!(core.dialog_open && core.selection.refused.len() == 1);
    let a = root.join("nobin/a.jpg");
    let before = crate::file_stamp::FileStamp::of(&a).unwrap();
    let len = std::fs::metadata(&a).unwrap().len() as usize;
    std::fs::rename(&a, root.join("kept.jpg")).unwrap();
    std::fs::write(&a, vec![b'y'; len]).unwrap();
    before.give_time_to(&a);
    yes(&mut core);
    assert!(a.is_file(), "{}", said(&core));
}

/// Somebody types a name, and another file takes the place of that one. It keeps its own name.
#[test]
fn a_typed_name_isnt_for_a_file_that_came_later() {
    let (_dir, root, mut core) = start("trip");
    let a = root.join("trip/a.jpg");
    let named = core.browse_named(at(&core, "a.jpg", 0)).unwrap();
    // An edit of the same file is another matter.
    std::fs::write(&a, b"still coming down").unwrap();
    core.browse_rename_it(&named, "edited.jpg").unwrap();
    done(&mut core);
    let edited = root.join("trip/edited.jpg");
    assert!(edited.is_file() && !a.exists(), "{}", said(&core));
    settle(&mut core);
    let named = core.browse_named(at(&core, "edited.jpg", 0)).unwrap();
    std::fs::rename(&edited, root.join("kept.jpg")).unwrap();
    std::fs::write(&edited, b"unrelated, different length").unwrap();
    core.browse_refresh();
    settle(&mut core);
    let _ = core.browse_rename_it(&named, "again.jpg");
    done(&mut core);
    assert!(
        edited.exists() && !root.join("trip/again.jpg").exists(),
        "{}",
        said(&core)
    );
    let named = core.browse_named(at(&core, "out", 0)).unwrap();
    std::fs::rename(root.join("trip/out"), root.join("kept")).unwrap();
    std::fs::create_dir(root.join("trip/out")).unwrap();
    let _ = core.browse_rename_it(&named, "in too");
    done(&mut core);
    assert!(root.join("trip/out").exists(), "{}", said(&core));
}

/// A drive that turns out to have no Trash once the file is gone. Nobody hears that it's in there.
#[test]
fn whats_gone_for_good_is_said() {
    let (_dir, root) = tree(&["forgood/a.jpg", "forgood/b.jpg", "forgood/in/c.jpg"]);
    let mut core = viewing(&root, "forgood", 0);
    core.native_toast = true;
    core.trash_files(vec![root.join("forgood/a.jpg")]);
    done(&mut core);
    let of = "so this can't be undone";
    assert!(
        said(&core).contains("deleted") && said(&core).contains(of),
        "{}",
        said(&core)
    );
    assert!(core.undo_stack.is_empty());
    core.trash_all(Vec::new(), vec![root.join("forgood/in")]);
    done(&mut core);
    assert!(said(&core).contains(of), "{}", said(&core));
}

/// A menu is open while files come, and while something else is selected. Its Delete is about the row it was opened on, and about nothing at all if that row was
/// drawn before the rows changed.
#[test]
fn delete_in_a_menu_is_about_the_row_it_was_opened_on() {
    let (_dir, root, mut core) = start("trip");
    core.browse_focus(at(&core, "out", 0));
    let row = at(&core, "b.jpg", 0);
    let menu = core.browse_to_trash(row).expect("a file");
    assert_eq!(menu.count(), 1);
    std::fs::write(root.join("trip/aa.jpg"), b"added").unwrap();
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(
        core.browse_to_trash(row),
        None,
        "a row from before is nobody's"
    );
    core.browse_trash_these(menu);
    done(&mut core);
    let there = |p: &str| root.join("trip").join(p).exists();
    assert!(
        !there("b.jpg") && there("aa.jpg") && there("out/w.jpg"),
        "{}",
        said(&core)
    );

    // One of several that are selected means all of them, with a question.
    core.browse_focus(at(&core, "out", 0));
    core.browse_pick(at(&core, "a.jpg", 0), crate::browse_picks::Pick::Toggle);
    let menu = core.browse_to_trash(at(&core, "a.jpg", 0)).unwrap();
    assert_eq!((menu.count(), core.browse_trash_count()), (2, 2));
    core.browse_focus(at(&core, "aa.jpg", 0));
    core.browse_trash_these(menu);
    assert!(core.dialog_open);
    core.handle(contract::CoreEvent::DialogResolved(
        contract::DialogResult::ConfirmAnswered(true),
    ));
    done(&mut core);
    assert!(
        !there("a.jpg") && !there("out") && there("aa.jpg"),
        "{}",
        said(&core)
    );
}

// ── All files (task #411) ──

/// A folder with documents, with and without photos, and what the system hides.
fn with_others(folder: &str) -> (tempfile::TempDir, PathBuf, AppCore) {
    let (dir, root) = tree(&[
        "trip/a.jpg",
        "trip/live.heic",
        "trip/live.mov",
        "trip/notes.docx",
        "trip/plan.docx",
        "trip/.hidden",
        "papers/one.docx",
        "papers/two.xlsx",
        "papers/.hidden",
        "one/only.docx",
        "none/.hidden",
    ]);
    let mut core = viewing(&root, "trip", 0);
    core.native_toast = true;
    core.browse_to(root.join(folder));
    settle(&mut core);
    (dir, root, core)
}

fn names(core: &AppCore) -> Vec<String> {
    let rows = 0..core.browse_view().rows;
    rows.filter_map(|r| core.browse_row(r))
        .map(|r| r.name)
        .collect()
}

/// Only what Blaze can show is listed until somebody wants all of it. A folder without any of that says so, and what else is in there.
#[test]
fn all_files_are_listed_when_somebody_wants_them() {
    let (_dir, _root, mut core) = with_others("trip");
    assert_eq!(names(&core), ["a.jpg", "live.heic"]);
    assert_eq!(core.browse_view().all_files, Some(false));
    core.browse_set_all_files(true);
    settle(&mut core);
    let all = ["a.jpg", "live.heic", "live.mov", "notes.docx", "plan.docx"];
    assert_eq!(names(&core), all);
    let other =
        |core: &AppCore, name: &str| core.browse_row(at(core, name, 0).row).unwrap().is_other;
    assert!(other(&core, "notes.docx") && !other(&core, "a.jpg") && !other(&core, "live.mov"));
    let view = core.browse_view();
    let count = |m: crate::media::Media| view.counts[m as usize];
    assert_eq!(
        (
            count(crate::media::Media::Other),
            count(crate::media::Media::Photo)
        ),
        (2, 2)
    );
    // Only those of a kind.
    core.browse_set_types(crate::media::Types::default().with(crate::media::Media::Other, true));
    settle(&mut core);
    assert_eq!(names(&core), ["notes.docx", "plan.docx"]);
    core.browse_set_types(Default::default());
    core.browse_set_all_files(false);
    settle(&mut core);
    assert_eq!(names(&core), ["a.jpg", "live.heic"]);
}

#[test]
fn a_folder_without_anything_to_show_says_what_else_is_in_it() {
    let says = [
        (
            "papers",
            "No viewable files. There are 2 other files in here.",
            true,
        ),
        (
            "one",
            "No viewable files. There’s one other file in here.",
            true,
        ),
        ("none", "This folder is empty", false),
    ];
    for (folder, words, button) in says {
        let (_dir, _root, mut core) = with_others(folder);
        let view = core.browse_view();
        assert_eq!(
            (view.empty.as_str(), view.offers_all_files),
            (words, button)
        );
        core.browse_set_all_files(true);
        settle(&mut core);
        let view = core.browse_view();
        assert_eq!(view.empty.is_empty(), button, "{folder}: {}", view.empty);
        assert!(!view.offers_all_files);
    }
}

/// The viewer leaves them out: a click or an arrow only selects one, and the photo stays. View has only the others in it.
#[test]
fn the_viewer_leaves_other_files_out() {
    let (_dir, root, mut core) = with_others("trip");
    core.browse_set_all_files(true);
    settle(&mut core);
    let on_screen = |core: &AppCore| {
        core.source
            .name(core.playlist.current().unwrap())
            .to_string()
    };
    let before = on_screen(&core);
    let notes = at(&core, "notes.docx", 0);
    assert!(core.browse_click(notes));
    settle(&mut core);
    assert_eq!(on_screen(&core), before);
    let view = core.browse_view();
    assert_eq!(view.focus, Some(notes.row));
    let txt = |i| core.source.name(i).ends_with(".docx");
    assert!(!(0..core.source.len()).any(txt));
    core.effects.clear();
    core.browse_open(notes);
    assert_eq!(elsewhere(&mut core), ["ask notes.docx"]);
    core.elsewhere_answer(crate::elsewhere::Answer::Cancel, false);
    assert!(elsewhere(&mut core).is_empty() && !core.dialog_open);
    // Several of them, and one that can be shown.
    core.browse_pick(at(&core, "plan.docx", 0), crate::browse_picks::Pick::Toggle);
    assert!(!core.browse_view().can_view, "{}", core.browse_view().opens);
    core.browse_pick(at(&core, "a.jpg", 0), crate::browse_picks::Pick::Toggle);
    assert_eq!(core.browse_view().opens, "View 1 File");
    core.browse_view_picked();
    settle(&mut core);
    assert!(on_screen(&core).ends_with("a.jpg"));
    let txt = |i| core.source.name(i).ends_with(".docx");
    assert!(!(0..core.source.len()).any(txt));
    assert!(root.join("trip/notes.docx").is_file());
}

/// They're files like the others for everything that's done with files.
#[test]
fn other_files_can_be_checked_and_deleted() {
    let (_dir, root, mut core) = with_others("trip");
    core.browse_set_all_files(true);
    settle(&mut core);
    assert!(core.browse_check(at(&core, "notes.docx", 0), false));
    assert!(
        core.browse_row(at(&core, "notes.docx", 0).row)
            .unwrap()
            .checked
    );
    core.browse_check(at(&core, "notes.docx", 0), false);
    core.browse_focus(at(&core, "plan.docx", 0));
    core.browse_trash_picked();
    done(&mut core);
    settle(&mut core);
    assert!(!root.join("trip/plan.docx").exists(), "{}", said(&core));
    // A Live Photo with its film, both selected: the photo takes the film along, and nothing failed.
    core.browse_focus(at(&core, "live.heic", 0));
    core.browse_pick(at(&core, "live.mov", 0), crate::browse_picks::Pick::Toggle);
    core.browse_trash_picked();
    if core.dialog_open {
        yes(&mut core);
    }
    done(&mut core);
    settle(&mut core);
    assert_eq!(names(&core), ["a.jpg", "notes.docx"], "{}", said(&core));
    let said = said(&core);
    assert!(!said.is_empty() && !said.contains("ouldn"), "{said}");
}

/// Back leads to where somebody was, whatever they've done: names in the path, Up, folders with nothing in them, photos clicked in between, and without waiting for a
/// folder to be read (the owner, 2026-12-30: the arrow did nothing after a click in the path, once).
#[test]
fn back_leads_back_from_everywhere() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut any = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as usize % n
    };
    let (_dir, root) = tree(&[
        "trip/a.jpg",
        "trip/in/x.jpg",
        "trip/in/deep/y.jpg",
        "trip/papers/notes.docx",
        "trip/papers/none/.hidden",
        "other/z.jpg",
    ]);
    let folders = [
        "",
        "trip",
        "trip/in",
        "trip/in/deep",
        "trip/papers",
        "trip/papers/none",
        "other",
    ];
    let (rounds, steps) = (60, 40);
    for round in 0..rounds {
        let mut core = viewing(&root, folders[any(4)], 0);
        core.persist_prefs = false;
        let place = |core: &AppCore| core.browse.place.on_disk().map(Path::to_path_buf);
        let (mut back, mut forward) = (Vec::new(), Vec::new());
        let mut did = Vec::new();
        for _ in 0..steps {
            let before = place(&core);
            let step = any(8);
            match step {
                0 | 1 => core.browse_to(root.join(folders[any(folders.len())])),
                2 | 3 => {
                    // Not above the made-up folders.
                    let steps = core.browse_crumbs();
                    let inside: Vec<_> =
                        steps.iter().filter(|s| s.path.starts_with(&root)).collect();
                    if !inside.is_empty() {
                        let to = inside[any(inside.len())].path.clone();
                        core.browse_to_above(to);
                    }
                }
                4 if before.as_ref().is_some_and(|p| *p != root) => _ = core.browse_up(),
                5 => {
                    let view = core.browse_view();
                    if view.rows > 0 {
                        let row = any(view.rows);
                        core.browse_click(crate::browse::At {
                            version: view.version,
                            row,
                        });
                    }
                }
                6 | 7 => {
                    let there = core.browse_view().can_go_back;
                    assert_eq!(there, !back.is_empty(), "round {round}: {did:?}");
                    if core.browse_back() {
                        let to: Option<PathBuf> = back.pop().unwrap();
                        forward.push(before.clone());
                        did.push((step, place(&core)));
                        assert_eq!(place(&core), to, "round {round}: {did:?}");
                        if any(2) == 0 {
                            settle(&mut core);
                            assert_eq!(place(&core), to, "round {round}, later: {did:?}");
                        }
                    }
                    continue;
                }
                _ => {}
            }
            let now = place(&core);
            did.push((step, now.clone()));
            if now != before {
                back.push(before);
                forward.clear();
            }
            if any(3) == 0 {
                settle(&mut core);
                assert_eq!(place(&core), now, "round {round}: it stays: {did:?}");
            } else {
                core.tick();
            }
        }
    }
}

/// What the host is told about a file that another program would open.
/// A file that somebody opens is looked into first: it may be a text.
fn look(core: &mut AppCore) {
    while core.browse.looking.is_some() {
        core.now = Instant::now();
        core.tick_browse(core.now);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn elsewhere(core: &mut AppCore) -> Vec<String> {
    let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
    let told = |e| match e {
        contract::CoreEffect::AskOpenElsewhere(p) => Some(format!("ask {}", name(&p))),
        contract::CoreEffect::OpenElsewhere(p) => Some(format!("open {}", name(&p))),
        contract::CoreEffect::RevealPath(p) => Some(format!("show {}", name(&p))),
        _ => None,
    };
    look(core);
    core.effects.drain(..).filter_map(told).collect()
}

/// Somebody goes through the list, with All Files on. A text shows whatever its name is, as soon as they stop at it. What isn't one says so, and no
/// other program ever gets it by that (the owner, 2027-01-01).
#[test]
fn whoever_stops_at_an_unknown_file_sees_it_if_its_a_text() {
    let _on = crate::text_file::force(true);
    let (_dir, root, mut core) = with_others("trip");
    let at_trip = |name: &str| root.join("trip").join(name);
    std::fs::write(at_trip("without an ending"), "words").unwrap();
    std::fs::write(at_trip("old.qqq"), "more words").unwrap();
    std::fs::write(at_trip("blob.zzz"), b"\0\x01\x02\0\xFF\0").unwrap();
    core.browse_set_all_files(true);
    core.browse_refresh();
    settle(&mut core);
    core.native_toast = true;
    // What the click, the arrows and Space all end in.
    let stop_at = |core: &mut AppCore, name: &str| {
        (core.toast_native, core.now) = (None, Instant::now());
        core.effects.clear();
        let row = at(core, name, 0);
        core.browse_click(row);
        core.tick_browse(core.now);
        assert!(core.browse.looking.is_none(), "they may only go past it");
        core.now += Duration::from_millis(200);
        core.tick_browse(core.now);
        look(core);
        let told: Vec<_> = core.effects.drain(..).collect();
        assert!(!told.iter().any(|e| matches!(
            e,
            contract::CoreEffect::AskOpenElsewhere(_) | contract::CoreEffect::OpenElsewhere(_)
        )));
        let opens = told.into_iter().find_map(|e| match e {
            contract::CoreEffect::BeginDirScan { cursor, .. } => Some(cursor),
            _ => None,
        });
        (opens, core.toast_native.is_some())
    };
    for name in ["without an ending", "old.qqq"] {
        let (opens, said) = stop_at(&mut core, name);
        let here = blaze_core::open::Cursor::At(at_trip(name));
        assert_eq!((opens, said), (Some(here), false), "{name}");
    }
    // They click it and go on before the look has begun, or before its answer is there.
    std::fs::write(at_trip("third"), "still more words").unwrap();
    core.browse_refresh();
    settle(&mut core);
    for waits in [0, 200] {
        for how in ["nothing selected", "a filter", "another folder"] {
            core.effects.clear();
            core.now = Instant::now();
            core.browse_click(at(&core, "third", 0));
            core.now += Duration::from_millis(waits);
            core.tick_browse(core.now);
            core.effects.clear(); // it may have been quick
            match how {
                "a filter" => core.browse_set_filter("jpg"),
                "nothing selected" => core.browse_pick_none(),
                _ => core.browse_to(root.clone()),
            }
            settle(&mut core);
            core.now += Duration::from_millis(200);
            core.tick_browse(core.now);
            look(&mut core);
            let file = blaze_core::open::Cursor::At(at_trip("third"));
            let opens = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::BeginDirScan { cursor, .. } if *cursor == file);
            assert!(!core.effects.iter().any(opens), "{how}, after {waits} ms");
            core.browse_set_filter("");
            core.browse_to(root.join("trip"));
            settle(&mut core);
        }
    }
    let (opens, said) = stop_at(&mut core, "blob.zzz");
    assert!(opens.is_none() && !said);
    assert_eq!(
        core.other_card_path(),
        Some(&*root.join("trip").join("blob.zzz")),
        "its card says it"
    );
}

/// A folder with photos, texts whose names say nothing, and files that Blaze can't show. The viewer has the photos, and everything is listed.
pub(crate) struct Steps {
    pub(crate) dir: tempfile::TempDir,
    pub(crate) core: AppCore,
}

impl Steps {
    pub(crate) fn new(names: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for name in names {
            let what: &[u8] = match name.ends_with("blob") {
                true => b"\0\x01\x02\0\xFF\0",
                false => b"words",
            };
            std::fs::write(dir.path().join(name), what).unwrap();
        }
        let core = crate::app_core_impl::test_support::test_core();
        let mut steps = Steps { dir, core };
        let photos = names.iter().filter(|n| n.ends_with(".jpg"));
        steps.view(&photos.copied().collect::<Vec<_>>(), 0);
        let core = &mut steps.core;
        core.native_toast = true;
        core.show_browse(true);
        core.browse_to(steps.dir.path().into());
        core.browse_set_all_files(true);
        settle(core);
        core.browse_take_keys(true);
        steps
    }

    /// The viewer has these files now.
    pub(crate) fn view(&mut self, names: &[&str], start: usize) {
        let root = self.dir.path().to_path_buf();
        let deck = names.iter().map(|n| root.join(n)).collect();
        self.core.scan_root = Some(root.clone());
        let source = Arc::new(FsSource::new(deck));
        (self.core).install_playlist(source, root.clone(), Some(root), false, start, false);
        self.core.displayed_item = Some(start);
    }

    pub(crate) fn focus(&self) -> String {
        let row = self.core.browse_view().focus.unwrap();
        self.core.browse_row(row).unwrap().name
    }

    pub(crate) fn click(&mut self, name: &str) {
        self.core.browse_click(at(&self.core, name, 0));
    }

    /// The photo that's on its way is there.
    pub(crate) fn turn(&mut self) {
        let core = &mut self.core;
        core.displayed_item = core.playlist.current();
        core.target_item = core.displayed_item;
        core.now = Instant::now();
        core.tick_browse(core.now);
    }

    pub(crate) fn wait(&mut self) {
        for _ in 0..2000 {
            self.turn();
            let ahead = self.core.browse.ahead.as_ref();
            if ahead.is_none_or(|a| a.waits().is_none()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub(crate) fn down(&mut self, key: BlazeKey, repeat: bool) {
        let mods = contract::Modifiers::NONE;
        self.core.now = Instant::now();
        (self.core).handle(crate::CoreEvent::KeyDown { key, mods, repeat });
    }

    pub(crate) fn press(&mut self, key: BlazeKey) {
        self.down(key, false);
        self.core.handle(crate::CoreEvent::KeyUp { key });
    }

    /// The names it comes to. The viewer gets a text that's opened, as it does when its folder is read again.
    pub(crate) fn goes(&mut self, key: BlazeKey, times: usize) -> Vec<String> {
        let mut went = Vec::new();
        for _ in 0..times {
            self.press(key);
            self.wait();
            settle(&mut self.core);
            let name = self.focus();
            let deck = |core: &AppCore| -> Vec<String> {
                let name = |i| core.source.name(i).rsplit('/').next().unwrap().to_string();
                (0..core.source.len()).map(name).collect()
            };
            let mut names = deck(&self.core);
            if self.core.browse.looking.take().is_some() && !names.contains(&name) {
                names.push(name.clone());
                names.sort();
                let start = names.iter().position(|n| *n == name).unwrap();
                self.view(&names.iter().map(String::as_str).collect::<Vec<_>>(), start);
                self.turn();
                settle(&mut self.core);
            }
            went.push(name);
        }
        went
    }
}

/// Space goes through the viewer's files. With All Files on it stops at a text whose name says nothing, and goes past what Blaze can't show. Backspace goes
/// back the same way.
#[test]
fn space_stops_at_an_unknown_file_if_its_a_text() {
    let _on = crate::text_file::force(true);
    let names = [
        "1.jpg", "2.jpg", "3 blob", "4 words", "5 blob", "6.jpg", "7 blob", "8 words", "9 blob",
    ];
    // Somebody waits at each row until what's next is known, or presses the key at once.
    for waits in [true, false] {
        for (all, on, back) in [
            (
                true,
                &["2.jpg", "4 words", "6.jpg", "8 words"][..],
                &["6.jpg", "4 words", "2.jpg", "1.jpg"][..],
            ),
            (false, &["2.jpg", "6.jpg"], &["2.jpg", "1.jpg"]),
        ] {
            let mut s = Steps::new(&names);
            s.core.browse_set_all_files(all);
            s.core.browse_refresh();
            settle(&mut s.core);
            s.click("1.jpg");
            if waits {
                s.wait();
            }
            let way = format!("all files: {all}, waits: {waits}");
            assert_eq!(s.goes(BlazeKey::Space, on.len()), on, "{way}");
            assert_eq!(s.goes(BlazeKey::Backspace, back.len()), back, "{way}");
            assert!(s.core.toast_native.is_none(), "it says nothing about those");
        }
    }
}

/// The list can be sorted another way than the viewer, and the viewer can go through the checked files only. Space goes the viewer's way then, and never
/// back and forth between two files.
#[test]
fn space_goes_the_viewers_way_when_the_list_has_another() {
    let _on = crate::text_file::force(true);
    let names = ["1.jpg", "2 words", "3.jpg", "4.jpg"];
    let mut s = Steps::new(&names);
    s.view(&names, 0); // somebody was at the text before
    let mut down = s.core.browse_view().sort;
    down.reversed = true;
    s.core.browse_set_sort(down);
    settle(&mut s.core);
    s.click("1.jpg");
    s.wait();
    assert_eq!(
        s.goes(BlazeKey::Space, 4),
        ["2 words", "3.jpg", "4.jpg", "1.jpg"]
    );
    // The text isn't the viewer's yet, and two others are checked.
    let mut s = Steps::new(&["1.jpg", "2 words", "3.jpg", "4 words", "5.jpg"]);
    for item in [0, 2] {
        let id = s.core.item_id(item);
        s.core.selection.set([(item, id)].into_iter(), true);
    }
    s.core.native_thumbs = true;
    s.core.show_selected_cmd();
    assert!(s.core.among_selected());
    s.core.browse_take_keys(true);
    s.click("1.jpg");
    s.wait();
    assert_eq!(s.goes(BlazeKey::Space, 2), ["5.jpg", "1.jpg"]);
}

/// Whoever holds Space goes from photo to photo, also when the list had taken the press.
#[test]
fn a_held_space_is_the_viewers() {
    let _on = crate::text_file::force(true);
    for waits in [true, false] {
        let mut s = Steps::new(&["1.jpg", "2 words", "3.jpg", "4.jpg"]);
        s.click("1.jpg");
        if waits {
            s.wait();
        }
        s.down(BlazeKey::Space, false);
        assert_eq!(s.core.held_nav(), None);
        s.down(BlazeKey::Space, true);
        assert_eq!(s.core.held_nav(), Some(Nav::Forward), "waits: {waits}");
        s.core.handle(crate::CoreEvent::KeyUp {
            key: BlazeKey::Space,
        });
        assert_eq!(s.core.held_nav(), None);
    }
}

/// A step that waits for a slow drive. A second press doesn't push the first one past a text, and whoever selects something else meanwhile keeps that.
#[test]
fn a_step_that_waits_is_taken_once_or_not_at_all() {
    let _on = crate::text_file::force(true);
    // Where the answer came between the two presses already, they were two steps, and that's another case.
    let waited = (0..50).find_map(|_| {
        let mut s = Steps::new(&["1.jpg", "2 words", "3.jpg", "4.jpg"]);
        s.click("1.jpg");
        s.turn();
        s.press(BlazeKey::Space);
        s.press(BlazeKey::Space);
        (s.focus() == "1.jpg").then_some(s)
    });
    let mut s = waited.expect("the second press came before the answer");
    s.wait();
    assert_eq!(s.focus(), "2 words");
    let mut s = Steps::new(&["1.jpg", "2 words", "3.jpg", "4.jpg"]);
    s.click("1.jpg");
    s.turn();
    s.press(BlazeKey::Space);
    s.core.browse_pick_all();
    let all = s.core.browse_view().selected;
    assert_eq!(all, 4);
    s.wait();
    std::thread::sleep(Duration::from_millis(300));
    s.turn();
    assert_eq!(
        (s.core.browse_view().selected, s.core.playlist.current()),
        (4, Some(0))
    );
}

/// Another program gets a file only after somebody has said yes to that very question, and never one that could start something, whatever the answer is.
#[test]
fn another_program_gets_a_file_only_after_a_yes() {
    use crate::elsewhere::{Answer, Usual};
    let (_dir, root, mut core) = with_others("trip");
    std::fs::write(root.join("trip/setup.pkg"), b"xar!\0\x1c\0\x01").unwrap();
    core.browse_set_all_files(true);
    core.browse_refresh();
    settle(&mut core);
    let word = Usual {
        program: Some("Word"),
        starts: false,
    };
    core.effects.clear();
    let row = at(&core, "plan.docx", 0);
    core.browse_open(row);
    look(&mut core);
    assert!(core.dialog_open);
    assert_eq!(
        core.elsewhere_question(word).unwrap().title,
        "Open “plan.docx” in Word?"
    );
    core.browse_open(row); // Return is held down
    core.elsewhere_answer(Answer::Open, false);
    assert_eq!(elsewhere(&mut core), ["ask plan.docx", "open plan.docx"]);
    core.elsewhere_answer(Answer::Open, false);
    assert!(elsewhere(&mut core).is_empty(), "one yes is for one file");
    assert_eq!(core.elsewhere_question(word), None);
    for (name, starts) in [("setup.pkg", false), ("plan.docx", true)] {
        let row = at(&core, name, 0);
        core.browse_open(row);
        look(&mut core);
        core.elsewhere_answer(Answer::Open, starts);
        assert_eq!(
            elsewhere(&mut core),
            [format!("ask {name}")],
            "it isn't started"
        );
        core.browse_open(row);
        look(&mut core);
        core.elsewhere_answer(Answer::Show, starts);
        assert_eq!(
            elsewhere(&mut core),
            [format!("ask {name}"), format!("show {name}")]
        );
    }
}

#[test]
#[cfg_attr(
    target_os = "linux",
    ignore = "a list there only says which file it is once it knows sizes and dates"
)]
fn flint3_menu_during_initial_look() {
    use crate::file_stamp::late;
    let (_dir, root, mut core) = start("trip");
    let out = root.join("trip/out");
    late::hold();
    let menu = core.browse_to_trash(at(&core, "out", 0)).unwrap();
    std::fs::rename(&out, root.join("kept")).unwrap();
    std::fs::create_dir(&out).unwrap();
    let new = out.join("only-copy.docx");
    std::fs::write(&new, b"new work").unwrap();
    late::let_go();
    core.browse_trash_these(menu);
    done(&mut core);
    assert!(
        new.exists(),
        "menu, dialog={}, {}",
        core.dialog_open,
        said(&core)
    );
}

#[test]
#[cfg_attr(
    target_os = "linux",
    ignore = "a list there only says which file it is once it knows sizes and dates"
)]
fn flint3_single_delete_before_initial_look() {
    use crate::file_stamp::late;
    let (_dir, root, mut core) = start("trip");
    core.browse_focus(at(&core, "a.jpg", 0));
    let a = root.join("trip/a.jpg");
    late::hold();
    core.browse_trash_picked();
    std::fs::rename(&a, root.join("kept.jpg")).unwrap();
    std::fs::write(&a, b"different size, different identity").unwrap();
    late::let_go();
    core.tick();
    done(&mut core);
    assert!(
        a.exists(),
        "single Delete, dialog={}, {}",
        core.dialog_open,
        said(&core)
    );
}

#[test]
fn flint3_single_kind_change_between_refreshes() {
    let (_dir, root, mut core) = start("trip");
    core.browse_focus(at(&core, "a.jpg", 0));
    let a = root.join("trip/a.jpg");
    std::fs::rename(&a, root.join("kept.jpg")).unwrap();
    std::fs::create_dir(&a).unwrap();
    let child = a.join("only-copy.docx");
    std::fs::write(&child, b"only here").unwrap();
    core.browse_trash_picked();
    done(&mut core);
    assert!(child.exists(), "file became a folder, {}", said(&core));
}

#[test]
fn flint3_all_files_changed_movie_stays_after_question() {
    let (_dir, root, mut core) = with_others("trip");
    let (still, movie) = crate::live_pair::tests::pair("01234567-89AB-CDEF-0123-456789ABCDEF");
    let photo = root.join("trip/live.heic");
    let film = root.join("trip/live.mov");
    std::fs::write(&photo, still).unwrap();
    std::fs::write(&film, &movie).unwrap();
    assert!(crate::live_pair::live_photo_movie(&photo).is_some());
    core.browse_set_all_files(true);
    settle(&mut core);
    core.browse_focus(at(&core, "live.heic", 0));
    core.browse_pick(at(&core, "live.mov", 0), crate::browse_picks::Pick::Toggle);
    assert_eq!(core.browse_picked().len(), 2);
    core.browse_trash_picked();
    assert!(core.dialog_open);
    let before = crate::file_stamp::FileStamp::of(&film).unwrap();
    std::fs::rename(&film, root.join("kept.mov")).unwrap();
    let mut other = movie;
    other.extend_from_slice(b"new edit");
    std::fs::write(&film, &other).unwrap();
    assert!(crate::file_stamp::FileStamp::changed(&film, Some(before)));
    assert!(crate::live_pair::live_photo_movie(&photo).is_some());
    yes(&mut core);
    assert!(
        film.exists(),
        "movie changed after the question but was still trashed: {}",
        said(&core)
    );
}

#[test]
fn flint3_all_files_independent_film_delete_control() {
    let (_dir, root, mut core) = with_others("trip");
    let (still, movie) = crate::live_pair::tests::pair("01234567-89AB-CDEF-0123-456789ABCDEF");
    let photo = root.join("trip/live.heic");
    let film = root.join("trip/live.mov");
    std::fs::write(&photo, &still).unwrap();
    std::fs::write(&film, &movie).unwrap();
    core.browse_set_all_files(true);
    settle(&mut core);
    core.browse_focus(at(&core, "live.mov", 0));
    assert_eq!(core.browse_picked().len(), 1);
    core.browse_trash_picked();
    done(&mut core);
    assert!(!film.exists(), "{}", said(&core));
    assert_eq!(std::fs::read(&photo).unwrap(), still);
    core.undo();
    done(&mut core);
    assert_eq!(std::fs::read(&photo).unwrap(), still);
    assert_eq!(std::fs::read(&film).unwrap(), movie);
}

#[test]
fn flint3_all_files_document_move_undo_control() {
    let (_dir, root, mut core) = with_others("trip");
    let doc = root.join("trip/plan.docx");
    let other = root.join("trip/plan.txt");
    std::fs::write(&other, "don't move this").unwrap();
    core.browse_set_all_files(true);
    settle(&mut core);
    core.browse_focus(at(&core, "plan.docx", 0));
    let selected = core.browse_picked();
    assert!(core.browse_put(selected, &root.join("papers"), Put::Move));
    done(&mut core);
    assert!(root.join("papers/plan.docx").is_file() && !doc.exists());
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "don't move this");
    core.undo();
    done(&mut core);
    assert!(doc.is_file() && !root.join("papers/plan.docx").exists());
    assert!(other.is_file());
}

#[test]
fn flint3_all_files_film_move_keeps_unselected_document() {
    let (_dir, root, mut core) = with_others("trip");
    let (still, movie) = crate::live_pair::tests::pair("01234567-89AB-CDEF-0123-456789ABCDEF");
    let photo = root.join("trip/live.heic");
    let film = root.join("trip/live.mov");
    let text = root.join("trip/live.docx");
    std::fs::write(&photo, &still).unwrap();
    std::fs::write(&film, &movie).unwrap();
    std::fs::write(&text, "unrelated notes").unwrap();
    core.browse_set_all_files(true);
    settle(&mut core);
    core.browse_focus(at(&core, "live.mov", 0));
    let selected = core.browse_picked();
    assert_eq!(selected.len(), 1);
    assert!(core.browse_put(selected, &root.join("papers"), Put::Move));
    done(&mut core);
    assert!(root.join("papers/live.mov").exists() && photo.exists());
    assert!(
        text.exists(),
        "an unselected visible text file moved: {}",
        said(&core)
    );
}

#[test]
fn flint3_all_files_film_rename_keeps_unselected_document() {
    let (_dir, root, mut core) = with_others("trip");
    let notes = root.join("trip/live.docx");
    std::fs::write(&notes, "unrelated notes").unwrap();
    core.browse_set_all_files(true);
    settle(&mut core);
    let named = core.browse_named(at(&core, "live.mov", 0)).unwrap();
    core.browse_rename_it(&named, "clip.mov").unwrap();
    done(&mut core);
    assert!(root.join("trip/clip.mov").exists() && root.join("trip/live.heic").is_file());
    assert!(
        notes.exists(),
        "unselected document renamed: {}",
        said(&core)
    );
}

/// A program saved it by putting a new file in its place, and the list is from before that. The first Delete says so, and the next one is about the new file, which is in
/// the list by then.
#[test]
fn a_command_that_was_refused_works_the_next_time() {
    let (_dir, root, mut core) = start("trip");
    core.native_toast = true;
    core.browse_focus(at(&core, "a.jpg", 0));
    let a = root.join("trip/a.jpg");
    std::fs::rename(&a, root.join("kept.jpg")).unwrap();
    std::fs::write(&a, "a newer version of it").unwrap();
    core.browse_trash_picked();
    done(&mut core);
    if !cfg!(target_os = "macos") {
        return; // the list there doesn't say which file it is
    }
    assert!(a.exists(), "{}", said(&core));
    assert!(
        said(&core).contains("Another program has changed it"),
        "{}",
        said(&core)
    );
    settle(&mut core);
    core.browse_focus(at(&core, "a.jpg", 0));
    core.browse_trash_picked();
    done(&mut core);
    assert!(!a.exists(), "{}", said(&core));
}

/// On a drive without a Recycle Bin nothing can be moved to one, and Undo brings nothing back. So the first question is the honest one, and if some of them do have one,
/// only those are in it (Armin, 2026-12-31).
#[test]
fn nobody_is_promised_a_bin_that_isnt_there() {
    let asks = |core: &mut AppCore| {
        done(core);
        core.effects.drain(..).find_map(|e| match e {
            contract::CoreEffect::ShowDeleteConfirm { name, to_trash, .. } => {
                Some((name, to_trash))
            }
            _ => None,
        })
    };
    let (_dir, root, mut core) = start("trip");
    let trip = root.join("trip");
    for name in [
        "x-nobin.jpg",
        "y-nobin.jpg",
        "z-nobin.jpg",
        "k.jpg",
        "l.jpg",
    ] {
        std::fs::write(trip.join(name), name).unwrap();
    }
    core.browse_refresh();
    settle(&mut core);
    core.browse_focus(at(&core, "x-nobin.jpg", 0));
    for name in ["y-nobin.jpg", "z-nobin.jpg"] {
        core.browse_pick(at(&core, name, 0), crate::browse_picks::Pick::Toggle);
    }
    core.effects.clear();
    core.browse_trash_picked();
    assert_eq!(asks(&mut core), Some(("3 photos".into(), false)));
    core.dialog_open = false;
    core.answer_delete_confirm(false);
    done(&mut core);
    assert!(trip.join("x-nobin.jpg").exists());

    for name in ["k.jpg", "l.jpg"] {
        core.browse_pick(at(&core, name, 0), crate::browse_picks::Pick::Toggle);
    }
    core.effects.clear();
    core.browse_trash_picked();
    assert_eq!(
        asks(&mut core),
        Some(("2 photos".into(), true)),
        "those that Undo can bring back"
    );
    core.dialog_open = false;
    core.answer_delete_confirm(true);
    assert_eq!(asks(&mut core), Some(("3 photos".into(), false)));
    core.dialog_open = false;
    core.answer_delete_confirm(true);
    done(&mut core);
    let left = |name: &str| trip.join(name).exists();
    assert!(![
        "x-nobin.jpg",
        "y-nobin.jpg",
        "z-nobin.jpg",
        "k.jpg",
        "l.jpg"
    ]
    .into_iter()
    .any(left));
}

/// A copy that somebody has worked on stays, and the message is about the copy.
#[test]
fn undoing_a_copy_that_was_edited_says_that_it_stays() {
    let (_dir, root, mut core) = start("trip");
    core.native_toast = true;
    let out = root.join("trip/out");
    for name in ["b.jpg", "c.jpg"] {
        std::fs::write(root.join("trip").join(name), name).unwrap();
    }
    for (names, says) in [
        (
            vec!["a.jpg"],
            "1 copy stays. It or its original has changed since",
        ),
        (
            vec!["b.jpg", "c.jpg"],
            "2 copies stay. They or their originals have changed since",
        ),
    ] {
        let files: Vec<_> = names.iter().map(|n| root.join("trip").join(n)).collect();
        assert!(files.iter().all(|f| f.is_file()));
        assert!(core.browse_put(files, &out, Put::Copy));
        done(&mut core);
        for name in &names {
            std::fs::write(out.join(name), "somebody works on it").unwrap();
        }
        core.undo();
        done(&mut core);
        assert!(names.iter().all(|n| out.join(n).is_file()));
        assert_eq!(said(&core), says);
    }
}

/// Nothing goes along that has a row of its own (the owner, 2026-12-31): with All Files on that's everything, so a command takes what's selected. In the usual list a photo
/// still takes along what somebody can't see there.
#[test]
fn what_somebody_sees_goes_only_when_its_selected() {
    let (still, movie) = crate::live_pair::tests::pair("01234567-89AB-CDEF-0123-456789ABCDEF");
    for all in [false, true] {
        let (_dir, root, mut core) = with_others("trip");
        let trip = root.join("trip");
        for photo in ["live", "gone"] {
            std::fs::write(trip.join(format!("{photo}.heic")), &still).unwrap();
            std::fs::write(trip.join(format!("{photo}.mov")), &movie).unwrap();
            std::fs::write(trip.join(format!("{photo}.xmp")), "edits").unwrap();
        }
        core.browse_set_all_files(all);
        core.browse_refresh();
        settle(&mut core);
        core.browse_focus(at(&core, "live.heic", 0));
        let picked = core.browse_picked();
        assert!(core.browse_put(picked, &root.join("papers"), Put::Move));
        done(&mut core);
        let moved = |name: &str| root.join("papers").join(name).exists();
        assert!(moved("live.heic"));
        assert_eq!(
            (moved("live.mov"), moved("live.xmp")),
            (!all, !all),
            "all files: {all}"
        );
        settle(&mut core);
        core.browse_focus(at(&core, "gone.heic", 0));
        core.browse_trash_picked();
        done(&mut core);
        let there = |name: &str| trip.join(name).exists();
        assert_eq!(
            (there("gone.heic"), there("gone.mov")),
            (false, all),
            "all files: {all}"
        );
    }
}

/// A file whose name says nothing opens in Blaze when it's a text, and the other texts stay with it.
#[test]
fn a_text_without_an_ending_opens_in_blaze() {
    let (_dir, root, mut core) = with_others("trip");
    std::fs::write(root.join("trip/minutes of today"), "We met at nine.").unwrap();
    core.browse_set_all_files(true);
    core.browse_refresh();
    settle(&mut core);
    core.effects.clear();
    core.browse_open(at(&core, "minutes of today", 0));
    look(&mut core);
    let to = core.effects.iter().find_map(|e| match e {
        contract::CoreEffect::BeginDirScan { cursor, .. } => Some(cursor.clone()),
        _ => None,
    });
    let file = root.join("trip/minutes of today");
    assert_eq!(to, Some(blaze_core::open::Cursor::At(file)));
    assert!(elsewhere(&mut core).is_empty() && !core.dialog_open);
}

/// And when it's an old Mac's picture, which has no ending more often than it has one (task #457).
#[test]
fn an_old_macs_picture_without_an_ending_opens_in_blaze() {
    let (_dir, root, mut core) = with_others("trip");
    let file = root.join("trip/Summer Drawing");
    std::fs::write(&file, crate::text_file::proven::old_mac_picture()).unwrap();
    core.browse_set_all_files(true);
    core.browse_refresh();
    settle(&mut core);
    core.effects.clear();
    core.browse_open(at(&core, "Summer Drawing", 0));
    look(&mut core);
    let to = core.effects.iter().find_map(|e| match e {
        contract::CoreEffect::BeginDirScan { cursor, .. } => Some(cursor.clone()),
        _ => None,
    });
    assert_eq!(to, Some(blaze_core::open::Cursor::At(file.clone())));
    assert!(elsewhere(&mut core).is_empty() && !core.dialog_open);
    // It's one of the folder's pictures from now on, for whoever lists it.
    assert_eq!(
        crate::video::classify_library_file(&file),
        Some(crate::video::LibraryItemKind::Image)
    );
    let shown = crate::scan::Shown::ALL;
    let chosen = blaze_core::open::Source::Explicit(vec![file]);
    let deck = crate::scan::resolve_scan(&chosen, &blaze_core::open::Cursor::First, shown, None);
    assert_eq!(
        (deck.source.len(), deck.source.name(0)),
        (1, "Summer Drawing")
    );
    // And it's drawn, large and small, though its name says nothing.
    use crate::decode_pool::Purpose;
    for (purpose, fit) in [(Purpose::Display, 800), (Purpose::Thumb, 128)] {
        let fit = Some(blaze_decode::FitBox {
            max_width: fit,
            max_height: fit,
        });
        let off = std::sync::atomic::AtomicBool::new(false);
        let drawn = crate::engine::decode_item_for(&*deck.source, 0, fit, false, purpose, &off);
        assert!(drawn.is_ok(), "{purpose:?}: {:?}", drawn.err());
    }
}

/// And when it's an old Mac's archive (task #423): "Summer Pictures", with no ending, as the Mac knew a file by its type.
/// From its row in the list to the picture inside, nothing on the way may go by its name, which says nothing.
#[test]
fn an_old_macs_archive_without_an_ending_opens_to_its_picture() {
    const A_DOT: &[u8] = include_bytes!("../../../blaze-source/tests/fixtures/stuffit/a-dot.sit");
    use crate::video::LibraryItemKind;
    let stuffit = blaze_source::ArchiveKind::StuffIt;
    let (_dir, root, mut core) = with_others("trip");
    let file = root.join("trip/Summer Pictures");
    std::fs::write(&file, A_DOT).unwrap();
    assert_eq!(blaze_source::archive_kind(&file), None);
    core.browse_set_all_files(true);
    core.browse_refresh();
    settle(&mut core);
    core.effects.clear();
    core.browse_open(at(&core, "Summer Pictures", 0));
    look(&mut core);
    let to = core.effects.iter().find_map(|e| match e {
        contract::CoreEffect::BeginDirScan { cursor, .. } => Some(cursor.clone()),
        _ => None,
    });
    // Its folder, with the archive's card on the screen, as for one that's called `.sit`.
    assert_eq!(to, Some(blaze_core::open::Cursor::At(file.clone())));
    assert!(elsewhere(&mut core).is_empty() && !core.dialog_open);
    // It's an archive from now on: for whoever lists the folder,
    let archive = Some(LibraryItemKind::Archive(stuffit));
    assert_eq!(crate::video::classify_library_file(&file), archive);
    let chosen = blaze_core::open::Source::Explicit(vec![file.clone()]);
    let first = blaze_core::open::Cursor::First;
    let deck = crate::scan::resolve_scan(&chosen, &first, crate::scan::Shown::ALL, None);
    assert_eq!(
        (deck.source.len(), deck.source.name(0)),
        (1, "Summer Pictures")
    );
    assert_eq!(Some(crate::video::item_kind(&*deck.source, 0)), archive);
    // and for everybody who asks by the path what kind of archive to open, which is how the viewer opens one: the
    // Open dialog, a drop, the list of folders, Return on its card.
    assert_eq!(blaze_source::archive_kind(&file), Some(stuffit));
    let one = crate::opening::plan(vec![file.clone()], false, None);
    assert!(
        matches!(&one.source, blaze_core::open::Source::Archive(path) if path == &file),
        "{:?}",
        one.source
    );
    let inside = crate::scan::open_archive(&file, None).expect("it opens as what it is");
    assert_eq!((inside.source.len(), inside.source.name(0)), (1, "Dot.gif"));
    // The picture inside is drawn.
    let fit = Some(blaze_decode::FitBox {
        max_width: 800,
        max_height: 800,
    });
    let off = std::sync::atomic::AtomicBool::new(false);
    let purpose = crate::decode_pool::Purpose::Display;
    let drawn = crate::engine::decode_item_for(&*inside.source, 0, fit, false, purpose, &off);
    assert!(drawn.is_ok(), "{:?}", drawn.err());
    // Once it's another file, it's no archive any more: what was said of it was said of the file that was there.
    std::fs::write(&file, b"Now it's a letter, and a good deal longer than the archive was, so nobody takes it for the same file.").unwrap();
    crate::text_file::proven::look(&file);
    assert_eq!(blaze_source::archive_kind(&file), None);
    assert!(matches!(
        crate::video::classify_library_file(&file),
        Some(LibraryItemKind::Text(_))
    ));
}

/// Blaze still looks into a file without an ending, on a slow share, and somebody clicks a photo meanwhile. The file doesn't come after all.
#[test]
fn a_late_look_into_a_file_brings_nothing_back() {
    let (_dir, root, mut core) = with_others("trip");
    // Each its own file: what a look has found is remembered.
    let words: [&[u8]; 2] = [b"We met at nine.", &[0, 1, 2, 0, 0, 7]];
    let tries: Vec<_> = (0..6).map(|n| (format!("try {n}"), n % 3)).collect();
    for (n, (name, _)) in tries.iter().enumerate() {
        std::fs::write(root.join("trip").join(name), words[n / 3]).unwrap();
    }
    core.browse_set_all_files(true);
    core.browse_refresh();
    settle(&mut core);
    let photo = rows(&core)
        .into_iter()
        .find(|n| n.ends_with(".jpg"))
        .unwrap();
    for (name, leaves) in &tries {
        core.show_browse(true);
        core.browse_to(root.join("trip"));
        settle(&mut core);
        core.browse_open(at(&core, name, 0));
        assert!(core.browse.looking.is_some());
        match leaves {
            0 => _ = core.browse_click(at(&core, &photo, 0)),
            1 => core.browse_to(root.clone()),
            _ => core.show_browse(false),
        }
        core.effects.clear();
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            core.now = std::time::Instant::now();
            core.tick_browse(core.now);
        }
        assert!(core.browse.looking.is_none());
        // The photo may bring its folder with it.
        let file = blaze_core::open::Cursor::At(root.join("trip").join(name));
        let scans = core.effects.iter().any(
            |e| matches!(e, contract::CoreEffect::BeginDirScan { cursor, .. } if *cursor == file),
        );
        let seen = (scans, core.dialog_open, elsewhere(&mut core));
        assert_eq!(seen, (false, false, vec![]), "{name}, {leaves}");
    }
}
