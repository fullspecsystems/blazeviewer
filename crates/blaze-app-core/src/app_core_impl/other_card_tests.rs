//! The card of a selected file that Blaze can't show (task #452).

use super::*;
use crate::app_core_impl::folders::tests::Steps;

const LIBRE: Usual = Usual {
    program: Some("LibreOffice"),
    starts: false,
};

/// Two photos and files of other kinds between them. The list shows all of them, and a photo is in the viewer.
fn drive() -> Steps {
    let s = Steps::new(&["1.jpg", "2 blob", "4.jpg"]);
    for (name, what) in [
        ("3 letter.wpd", &b"\xFFWPC\0\x01"[..]),
        ("3 recipes.dbf", &table()),
        ("3 thing.qzx", b"\0\x01\x02\0\xFF"),
        ("3 setup.exe", b"MZ\0\x01\0"),
    ] {
        std::fs::write(s.dir.path().join(name), what).unwrap();
    }
    let mut s = s;
    s.core.browse_refresh();
    settle_rows(&mut s);
    s.click("1.jpg");
    s.wait();
    s
}

fn settle_rows(s: &mut Steps) {
    let end = Instant::now() + Duration::from_secs(20);
    while s.core.browse_view().rows < 7 {
        assert!(Instant::now() < end);
        s.turn();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A dBASE table with 214 records of one column, last changed on March 3, 1998.
fn table() -> Vec<u8> {
    let mut all = vec![3, 98, 3, 3, 214, 0, 0, 0, 65, 0, 11, 0];
    all.resize(32, 0);
    all.extend(b"DISH\0\0\0\0\0\0\0C\0\0\0\0\x0A");
    all.resize(64, 0);
    all.push(0x0D);
    all.resize(65 + 214 * 11, b' ');
    all
}

/// Somebody goes to a file and stays until its card says all it will.
fn stays_at(s: &mut Steps, name: &str) {
    s.click(name);
    let end = Instant::now() + Duration::from_secs(20);
    let done = |core: &AppCore| {
        let card = core.other_card(LIBRE);
        card.is_some_and(|c| c.name == name && !c.about.is_empty())
    };
    while !done(&s.core) {
        assert!(Instant::now() < end, "{name}");
        s.turn();
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn it_says_what_the_file_is() {
    let _on = crate::text_file::force(true);
    let mut s = drive();
    assert!(s.core.other_card_path().is_none(), "a photo has none");
    stays_at(&mut s, "3 letter.wpd");
    let card = s.core.other_card(LIBRE).unwrap();
    assert_eq!(
        (&*card.name, &*card.kind),
        ("3 letter.wpd", "WordPerfect Document")
    );
    assert!(card.about.starts_with("6 B · "), "{}", card.about);
    assert_eq!(card.open.as_deref(), Some("Open in LibreOffice"));
    assert!(card
        .note
        .contains("LibreOffice may remember that you opened it"));
    assert!(s.core.toast_native.is_none(), "the card says it all");
    stays_at(&mut s, "3 recipes.dbf");
    let card = s.core.other_card(LIBRE).unwrap();
    assert!(
        card.rows.contains(&("Records", "214".to_string())),
        "{:?}",
        card.rows
    );
    // Without a program, and with an ending that nobody has a name for.
    stays_at(&mut s, "3 thing.qzx");
    let card = s.core.other_card(Usual::default()).unwrap();
    assert_eq!((&*card.kind, card.open), ("QZX File", None));
    assert!(card.note.contains("no other app is set to open it"));
}

/// Selecting a file never starts anything, and neither does a button that isn't there.
#[test]
fn a_program_gets_no_button() {
    let _on = crate::text_file::force(true);
    let mut s = drive();
    let opens = |core: &mut AppCore| {
        core.other_card_open(LIBRE);
        let all = std::mem::take(&mut core.effects);
        let is = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::OpenElsewhere(_));
        all.iter().filter(|e| is(e)).count()
    };
    for name in ["3 setup.exe", "2 blob"] {
        stays_at(&mut s, name);
        let card = s.core.other_card(LIBRE).unwrap();
        assert_eq!(card.open, None);
        assert!(card.note.contains("If you trust it"), "{}", card.note);
        assert_eq!(opens(&mut s.core), 0, "{name}");
    }
    stays_at(&mut s, "3 letter.wpd");
    assert_eq!(opens(&mut s.core), 1);
}

#[test]
fn it_goes_with_its_row_and_the_photo_is_there_again() {
    let _on = crate::text_file::force(true);
    let mut s = drive();
    stays_at(&mut s, "3 letter.wpd");
    let titles = |core: &mut AppCore| {
        let all = std::mem::take(&mut core.effects);
        let of = |e| match e {
            contract::CoreEffect::SetTitle(title) => Some(title),
            _ => None,
        };
        all.into_iter().filter_map(of).collect::<Vec<_>>()
    };
    assert_eq!(
        titles(&mut s.core).last().map(String::as_str),
        Some("3 letter.wpd")
    );
    let seq = s.core.other_card_seq();
    s.click("4.jpg");
    s.turn();
    let title = titles(&mut s.core).pop().unwrap();
    assert!(title.contains(".jpg"), "{title}");
    assert!(s.core.other_card_path().is_none() && s.core.other_card_seq() != seq);
    // A click on the viewer: its photo is what's there.
    stays_at(&mut s, "3 letter.wpd");
    s.core.browse_take_keys(false);
    s.turn();
    assert!(s.core.other_card_path().is_none());
    // Browse is closed.
    s.core.browse_take_keys(true);
    stays_at(&mut s, "3 thing.qzx");
    s.core.show_browse(false);
    s.turn();
    assert!(s.core.other_card_path().is_none());
}

/// Somebody goes down through such files. There's a card all the time, and it's of the file that's selected.
#[test]
fn the_photo_doesnt_flash_up_between_two_cards() {
    let _on = crate::text_file::force(true);
    let mut s = drive();
    stays_at(&mut s, "3 letter.wpd");
    s.click("3 thing.qzx");
    let card = s.core.other_card(LIBRE).unwrap();
    assert_eq!((&*card.name, &*card.about), ("3 thing.qzx", ""));
    assert!(card.rows.is_empty(), "nothing from the file before");
    let says = (&*card.kind, &*card.note, card.open);
    assert_eq!(says, ("File", "", None), "it can still be a text");
    for _ in 0..20 {
        s.turn();
        assert!(s.core.other_card_path().is_some());
    }
    stays_at(&mut s, "3 thing.qzx");
    s.click("1.jpg");
    s.turn();
    assert!(s.core.other_card_path().is_none());
}

/// From a card on to a text whose name says nothing: it opens, as it does without a card before it.
#[test]
fn a_text_opens_after_a_card() {
    let _on = crate::text_file::force(true);
    for card_first in [false, true] {
        let mut s = drive();
        std::fs::write(s.dir.path().join("3 words"), "Just words.\n").unwrap();
        s.core.browse_refresh();
        let end = Instant::now() + Duration::from_secs(20);
        while s.core.browse_view().rows < 8 {
            assert!(Instant::now() < end);
            s.turn();
            std::thread::sleep(Duration::from_millis(1));
        }
        if card_first {
            stays_at(&mut s, "3 letter.wpd");
        }
        s.core.effects.clear();
        s.click("3 words");
        let opens =
            |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::BeginDirScan { .. });
        while !s.core.effects.iter().any(opens) {
            assert!(Instant::now() < end, "with a card before it: {card_first}");
            s.turn();
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The list is sorted anew while somebody is at a file, as it is when its sizes and dates come in, or its folder is read again. Whenever that happens, they're still at that file, and its card comes or stays.
#[test]
fn a_list_thats_sorted_meanwhile_changes_nothing() {
    let _on = crate::text_file::force(true);
    let mut s = drive();
    for steps in 0..40 {
        s.click("1.jpg");
        s.turn();
        s.click("3 letter.wpd");
        let mut began = false;
        let end = Instant::now() + Duration::from_secs(10);
        for step in 0.. {
            // Each time at another moment: while they've only just stopped, while the file is looked into, and with the card up.
            if step == steps {
                let mut other = s.core.browse_view().sort;
                other.reversed = !other.reversed;
                match steps % 2 {
                    0 => s.core.browse_set_sort(other),
                    _ => s.core.browse_refresh(),
                }
                began = true;
            }
            let was = s.core.other_card_path().is_some();
            s.turn();
            let is = s.core.other_card_path().is_some();
            assert!(!was || is, "it was there, and is gone after {step} steps");
            if began && is && s.core.browse.rows_match() {
                break;
            }
            assert!(
                Instant::now() < end,
                "no card, with another order after {steps} steps"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// A button of the toolbar is about the photo, and that's behind the card. Nothing happens to a file that nobody sees.
#[test]
fn a_photo_behind_the_card_isnt_deleted() {
    let _on = crate::text_file::force(true);
    let mut s = drive();
    for action in [Action::Delete, Action::QuickSort(0), Action::SaveRotation] {
        s.core.browse_take_keys(true);
        s.click("4.jpg");
        s.turn();
        stays_at(&mut s, "3 letter.wpd");
        let there = s.core.source.len();
        s.core.browse_take_keys(false); // as a toolbar does before it
        s.core.toast_native = None;
        s.core.dispatch_action(action);
        assert!(
            s.core.other_card_path().is_none(),
            "the photo is there again"
        );
        assert_eq!(s.core.source.len(), there);
        assert!(!s.core.dialog_open, "nothing is asked either: {action:?}");
        let said = s
            .core
            .toast_native
            .take()
            .map(|t| t.message)
            .unwrap_or_default();
        assert!(said.contains("is in the viewer again"), "{said}");
    }
    // What does nothing to the file works at once.
    s.core.browse_take_keys(true);
    stays_at(&mut s, "3 thing.qzx");
    let turned = s.core.view.rotation;
    s.core.dispatch_action(Action::RotateCw);
    assert!(s.core.view.rotation != turned && s.core.other_card_path().is_none());
    // And a panel leaves the card where it is.
    s.core.browse_take_keys(true);
    stays_at(&mut s, "3 letter.wpd");
    s.core.dispatch_action(Action::Help);
    assert!(s.core.other_card_path().is_some());
}
