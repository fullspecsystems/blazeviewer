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
