use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::settle;
use super::*;

const FILES: [&str; 6] = [
    "Trips/2024/a.jpg",
    "Trips/2025/b.jpg",
    "Trips/2026/Iceland/c.jpg",
    "Trips/2026/Iceland/d.jpg",
    "Trips/2026/notes.docx",
    "Trips/.hidden/e.jpg",
];

/// Browse in Trips/2026/Iceland. The folder as it's really called: a Mac's temporary folder is a link.
fn iceland() -> (tempfile::TempDir, PathBuf, AppCore) {
    let (dir, root) = tree(&FILES);
    let root = root.canonicalize().unwrap();
    let mut core = viewing(&root, "Trips/2026/Iceland", 0);
    core.browse_to(root.join("Trips/2026/Iceland"));
    settle(&mut core);
    (dir, root, core)
}

fn until(core: &mut AppCore, what: &str, so: impl Fn(&AppCore) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !so(core) {
        assert!(Instant::now() < end, "{what}: {:?}", core.browse_address());
        core.now = Instant::now();
        core.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn typed(core: &mut AppCore, text: &str) {
    core.browse_address_typed(text);
    until(core, text, |c| c.browse.address.asking.is_none());
}

fn go(core: &mut AppCore, text: &str) {
    core.browse_open_address();
    core.browse_address_typed(text);
    core.browse_address_go();
    until(core, text, |c| c.browse.address.going.is_none());
    settle(core);
}

fn folder(core: &AppCore) -> PathBuf {
    core.browse_view().folder.unwrap_or_default()
}

#[test]
fn the_path_is_a_row_of_folders() {
    let (_dir, root, mut core) = iceland();
    let steps = core.browse_crumbs();
    let names: Vec<_> = steps.iter().map(|s| &*s.name).collect();
    assert!(names.ends_with(&["Trips", "2026", "Iceland"]), "{names:?}");
    assert!(!steps.last().unwrap().opens && steps[..steps.len() - 1].iter().all(|s| s.opens));
    // A click on one goes there, and the focus is on where somebody comes from.
    let trips = steps[steps.len() - 3].path.clone();
    core.browse_to_above(trips);
    settle(&mut core);
    assert_eq!(folder(&core), root.join("Trips"));
    let at = core.browse_view().focus.expect("a focus");
    assert_eq!(core.browse_row(at).unwrap().name, "2026");
    assert!(core.browse_back());
    settle(&mut core);
    assert_eq!(folder(&core), root.join("Trips/2026/Iceland"));
    // The checked files have no path.
    core.browse_to_checked();
    assert!(core.browse_crumbs().is_empty());
}

#[test]
fn it_offers_the_folders_that_fit() {
    let (_dir, root, mut core) = iceland();
    core.dispatch_action(Action::GoToFolder);
    let field = core.browse_address();
    assert!(field.open && field.offers.is_empty());
    assert_eq!(
        field.text,
        root.join("Trips/2026/Iceland").display().to_string()
    );
    let trips = format!("{}/", root.join("Trips").display());
    typed(&mut core, &trips);
    let field = core.browse_address();
    assert_eq!(
        field.offers,
        ["2024", "2025", "2026"],
        "without the hidden one"
    );
    assert_eq!(field.chosen, None, "Return goes to Trips");
    typed(&mut core, &format!("{trips}20"));
    assert_eq!(core.browse_address().chosen, Some(0));
    core.browse_address_move(true);
    assert_eq!(core.browse_address().chosen, Some(2));
    let text = core.browse_address_complete().unwrap();
    assert_eq!(text, format!("{trips}2026/"));
    until(&mut core, "what's in there", |c| {
        !c.browse_address().offers.is_empty()
    });
    assert_eq!(core.browse_address().offers, ["Iceland"]);
    typed(&mut core, &format!("{trips}."));
    assert_eq!(core.browse_address().offers, [".hidden"]);
    typed(&mut core, &format!("{trips}x"));
    assert!(core.browse_address().offers.is_empty());
    assert_eq!(core.browse_address_complete(), None);
    core.browse_close_address();
    let bar = &core.browse.address;
    assert!(
        !bar.open && bar.text.is_empty() && bar.listed.is_none(),
        "nothing is kept"
    );
    assert_eq!(folder(&core), root.join("Trips/2026/Iceland"));
}

/// Whoever goes to another folder isn't typing any more. But with Go to Folder Browse opens, and only then finds out where it begins: that would have closed the
/// field in the middle of a word.
#[test]
fn a_step_elsewhere_ends_the_typing_and_browses_own_doesnt() {
    let (_dir, root, mut core) = iceland();
    core.browse_open_address();
    core.browse_address_typed("/some");
    core.begin_browse_in(vec![root.join("Trips")]);
    settle(&mut core);
    assert_eq!(folder(&core), root.join("Trips"));
    let field = core.browse_address();
    assert!(field.open && field.text == "/some", "{field:?}");
    core.browse_to(root.join("Trips/2025"));
    assert!(!core.browse_address().open);
    core.browse_open_address();
    assert!(core.browse_back() && !core.browse_address().open);
}

#[test]
fn return_goes_there() {
    let (_dir, root, mut core) = iceland();
    let trips = root.join("Trips");
    for (text, there) in [
        (trips.display().to_string(), "Trips"),
        ("2025".into(), "Trips/2025"),
        ("..".into(), "Trips"),
        (
            format!("\"{}\"", trips.join("2026").display()),
            "Trips/2026",
        ),
        ("Ice".into(), "Trips/2026/Iceland"), // as quick as nobody can type, and the offer isn't there yet
        (format!("{}/", trips.join("2024").display()), "Trips/2024"),
    ] {
        go(&mut core, &text);
        assert!(!core.browse_address().open, "{text}");
        assert_eq!(folder(&core), root.join(there), "{text}");
    }
    // An offer that somebody has gone to is the one they mean.
    core.browse_open_address();
    typed(&mut core, &format!("{}/202", trips.display()));
    core.browse_address_move(false);
    core.browse_address_go();
    until(&mut core, "the second one", |c| !c.browse_address().open);
    assert_eq!(folder(&core), trips.join("2025"));
    // Nothing there: it says so, and what was typed stays.
    go(&mut core, "/nowhere/at/all");
    let field = core.browse_address();
    assert!(field.open && !field.trouble.is_empty() && field.text == "/nowhere/at/all");
    core.browse_address_typed("/nowhere");
    assert!(core.browse_address().trouble.is_empty());
    assert_eq!(folder(&core), trips.join("2025"));
}

/// The path to a photo leads to its folder with that photo on screen.
#[test]
fn the_path_to_a_file() {
    let (_dir, root, mut core) = iceland();
    let photo = root.join("Trips/2025/b.jpg");
    core.effects.clear();
    go(&mut core, &photo.display().to_string());
    let opened = super::super::browse_picks::tests::opened(&mut core);
    let there = photo.parent().map(Path::to_path_buf);
    assert_eq!(
        opened,
        there.map(|f| vec![f]),
        "the viewer opens its folder, at that photo"
    );
    assert_eq!(folder(&core), root.join("Trips/2025"));
    let at = core.browse_view().focus.expect("its row");
    assert_eq!(core.browse_row(at).unwrap().name, "b.jpg");
    assert!(core.settings.last_folder.is_none(), "somebody looks around");
    // One that Blaze can't show: its folder at least.
    core.native_toast = true;
    go(
        &mut core,
        &root.join("Trips/2026/notes.docx").display().to_string(),
    );
    assert_eq!(folder(&core), root.join("Trips/2026"));
    let said = core
        .toast_native
        .as_ref()
        .map_or("", |t| t.message.as_str());
    assert!(said.contains("notes.docx"), "{said}");
}

/// Capitals don't matter to a Mac or to Windows, and Blaze still calls the folder what it's called.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn it_has_the_capitals_of_the_disk() {
    let (_dir, root, mut core) = iceland();
    go(
        &mut core,
        &root.join("trips/2026/ICELAND").display().to_string(),
    );
    assert_eq!(folder(&core), root.join("Trips/2026/Iceland"));
}

/// Nobody is asked for permission in the middle of a word. With Return somebody wants to go there.
#[cfg(target_os = "macos")]
#[test]
fn typing_looks_into_no_guarded_folder() {
    let (_dir, _root, mut core) = iceland();
    core.browse_open_address();
    for text in [
        "~/Desktop/",
        "~/Documents/x",
        "~/Library/Mail/",
        "/Volumes/Somebody/",
    ] {
        core.browse_address_typed(text);
        assert!(core.browse.address.asking.is_none(), "{text}");
    }
    core.browse_address_typed("~/");
    assert!(core.browse.address.asking.is_some());
}

/// Three seconds of nothing look like a key that wasn't heard (Armin, with a server that isn't there, 2026-12-30).
#[test]
fn it_says_that_its_still_looking() {
    let (_dir, _root, mut core) = iceland();
    core.browse_open_address();
    let (tell, answer) = std::sync::mpsc::channel();
    core.browse.address.going = Some(crate::address::Asking {
        off: Default::default(),
        answer,
        asked: core.now,
    });
    let after = |core: &mut AppCore, millis: u64| {
        core.now += std::time::Duration::from_millis(millis);
        let now = core.now;
        core.effects.clear();
        let next = core.tick_browse(now);
        assert!(next.is_some(), "it looks again by itself");
        let news = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        (core.browse_address().looking, core.effects.iter().any(news))
    };
    assert_eq!(after(&mut core, 300), (false, false), "most answer by then");
    assert_eq!(after(&mut core, 300), (true, true));
    assert_eq!(after(&mut core, 3000), (true, false), "it's said once");
    tell.send(crate::address::There::Nothing).unwrap();
    let now = core.now;
    core.tick_browse(now);
    let field = core.browse_address();
    assert!(!field.looking && !field.trouble.is_empty());
    // Another letter, and nobody waits for that any more.
    core.browse.address.looking = true;
    core.browse_address_typed("/x");
    assert!(!core.browse_address().looking);
}

/// Who signs in, and with what, is the system's business (task #432): all the core does is ask for it, and nothing is opened or listed before there's a drive.
#[test]
fn connecting_to_a_server_is_left_to_the_system() {
    let (_dir, _root, mut core) = iceland();
    let before = folder(&core);
    core.effects.clear();
    core.dispatch_action(Action::ConnectToServer);
    let asks = |e: &&contract::CoreEffect| matches!(e, contract::CoreEffect::ConnectToServer);
    assert_eq!(core.effects.iter().filter(asks).count(), 1);
    assert_eq!(folder(&core), before);
    assert!(!core.browse_address().open);
    assert_eq!(
        Action::from_id("connect_server"),
        Some(Action::ConnectToServer)
    );
    let keys = core.keymap.bindings_for(Action::ConnectToServer);
    assert!(keys.is_empty(), "nobody is given a key for it");
}
