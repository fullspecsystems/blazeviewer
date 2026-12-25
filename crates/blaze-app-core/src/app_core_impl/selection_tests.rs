use super::*;
use crate::app_core_impl::test_support::{five_photos, photos_named, test_core, FakeArchive};
use crate::overlay::LeftTab;

/// Five photos, the first one on screen, and every step lands at once.
fn five() -> AppCore {
    let mut core = test_core();
    core.native_thumbs = true;
    core.native_toast = true;
    core.rebuild_playlist(five_photos(), PathBuf::from("photos"), None, false, 0);
    shown(&mut core);
    core
}

/// As if the photo someone went to has been drawn.
fn shown(core: &mut AppCore) {
    core.displayed_item = core.playlist.current();
    core.target_item = core.displayed_item;
    core.presented_epoch = Some(core.epoch);
    core.redraw_pending = false;
    assert!(!core.next_not_shown_yet());
}

fn go(core: &mut AppCore, nav: Nav) -> usize {
    core.advance(nav);
    shown(core);
    core.displayed_item.unwrap()
}

fn said(core: &AppCore) -> Option<&str> {
    Some(core.toast_native.as_ref()?.message.as_str())
}

fn strip_ids(core: &AppCore) -> Vec<usize> {
    core.selection.items().to_vec()
}

fn strip(core: &AppCore) -> Vec<usize> {
    (0..core.strip_len())
        .map(|c| core.strip_item(c).unwrap())
        .collect()
}

#[test]
fn v_selects_the_photo_on_screen_and_takes_it_out_again() {
    let mut core = five();
    assert!(!core.selected_here());
    core.dispatch_action(Action::ToggleSelected);
    assert!(core.selected_here());
    assert!(
        said(&core).unwrap().starts_with("1 photo selected."),
        "where to go from here"
    );
    assert_eq!(go(&mut core, Nav::Forward), 1);
    assert!(!core.selected_here());
    core.toast_native = None;
    core.dispatch_action(Action::ToggleSelected);
    assert_eq!(said(&core), None, "said once");
    let state = core.selection_state();
    assert_eq!(
        (state.count, state.here, state.only, state.files),
        (2, true, false, true)
    );
    core.dispatch_action(Action::ToggleSelected);
    assert_eq!(*core.selection.items(), [0]);
    core.dispatch_action(Action::DeselectAll);
    assert_eq!(core.selection_state(), Default::default());
}

#[test]
fn select_all_says_how_many() {
    let mut core = five();
    core.dispatch_action(Action::SelectAll);
    assert_eq!(*core.selection.items(), [0, 1, 2, 3, 4]);
    let shown = said(&core).unwrap().to_string();
    assert!(shown.starts_with("5 photos selected. "), "{shown}");
    // With the panel open, its foot says how to go on.
    core.dispatch_action(Action::Thumbnails);
    core.dispatch_action(Action::SelectAll);
    assert_eq!(said(&core), Some("5 photos selected"));
    // In the Selected view, nobody sees the others.
    core.dispatch_action(Action::DeselectAll);
    core.click_selected(2, false);
    core.dispatch_action(Action::ShowSelected);
    core.dispatch_action(Action::SelectAll);
    assert_eq!(*core.selection.items(), [2]);
    assert_eq!(said(&core), Some("1 photo selected"));
    // With the panel closed, that view is as well.
    core.dispatch_action(Action::Thumbnails);
    core.dispatch_action(Action::SelectAll);
    assert_eq!(*core.selection.items(), [0, 1, 2, 3, 4]);
}

/// A large folder is still being read. Everything means what comes later as well, but nothing that
/// turns up once it has been read.
#[test]
fn select_all_goes_on_while_the_folder_is_read() {
    let names = |n: usize| {
        let names: Vec<_> = (0..n).map(|i| format!("{i:04}.jpg")).collect();
        photos_named(&names.iter().map(String::as_str).collect::<Vec<_>>())
    };
    let mut core = test_core();
    core.native_toast = true;
    core.scanning = true;
    core.rebuild_playlist(names(10), PathBuf::from("photos"), None, false, 0);
    core.dispatch_action(Action::SelectAll);
    assert_eq!(said(&core), Some("Selecting everything…"));
    core.extend_playlist(names(1200));
    assert_eq!(core.selection.len(), 1200);
    core.click_selected(3, false); // not that one
    core.deck_reordered = true;
    core.extend_playlist(names(1300)); // listed anew, in the final order
    assert_eq!(core.selection.len(), 1299);
    assert!(!core.is_selected(3), "still not that one");
    core.toast_native = None;
    core.tick();
    assert_eq!(said(&core), None, "it isn't read to its end");
    core.handle(contract::CoreEvent::ScanDone);
    core.tick();
    assert!(said(&core).unwrap().starts_with("1,299 photos selected"));
    core.extend_playlist(names(1301));
    assert_eq!(core.selection.len(), 1299);
}

/// Someone presses a key and V in one go: the check goes to the photo they see.
#[test]
fn a_photo_thats_on_its_way_isnt_selected_yet() {
    let mut core = five();
    core.advance(Nav::Forward);
    assert_eq!((core.displayed_item, core.target_item), (Some(0), Some(1)));
    core.toggle_selected();
    assert_eq!(*core.selection.items(), [0]);
}

#[test]
fn the_selected_view_shows_those_and_next_goes_through_them() {
    let mut core = five();
    for item in [3, 1, 4] {
        core.click_selected(item, false);
    }
    assert_eq!(strip(&core), [0, 1, 2, 3, 4]);
    core.dispatch_action(Action::ShowSelected);
    assert!(core.thumbs_visible(), "it opens the panel");
    assert_eq!(strip(&core), [1, 3, 4]);
    assert_eq!(core.strip_current(), None, "photo 0 isn't one of them");
    assert_eq!([(); 4].map(|_| go(&mut core, Nav::Forward)), [1, 3, 4, 1]);
    assert_eq!(core.strip_current(), Some(0));
    assert_eq!(go(&mut core, Nav::Backward), 4);
    assert_eq!(core.strip_current(), Some(2));
    assert_eq!(core.strip_scroll().map(|s| s.0), Some(2));
    // What's fetched ahead is what comes next.
    core.request_prefetch();
    assert_eq!(core.targets.first(), Some(&4));
    assert!(
        core.targets.iter().all(|t| [1, 3, 4].contains(t)),
        "{:?}",
        core.targets
    );
    for _ in 0..20 {
        assert!([1, 3, 4].contains(&go(&mut core, Nav::Random)));
        assert!([1, 3, 4].contains(&go(&mut core, Nav::RandomPrev)));
    }
    // One is taken out while it's on screen. It stays there, and the next is still the next.
    core.thumb_jump(3);
    shown(&mut core);
    core.toggle_selected();
    assert_eq!((strip(&core), core.displayed_item), (vec![1, 4], Some(3)));
    assert_eq!(go(&mut core, Nav::Forward), 4);
    // Back to all.
    core.dispatch_action(Action::ShowSelected);
    assert_eq!(strip(&core), [0, 1, 2, 3, 4]);
    assert_eq!(go(&mut core, Nav::Forward), 0);
}

/// With the panel closed or hidden, photos would be skipped for no visible reason.
#[test]
fn next_goes_through_all_photos_when_the_panel_isnt_there() {
    let mut core = five();
    core.click_selected(3, false);
    core.dispatch_action(Action::ShowSelected);
    core.dispatch_action(Action::TogglePanels);
    assert!(!core.thumbs_visible());
    assert_eq!(go(&mut core, Nav::Forward), 1);
    core.dispatch_action(Action::TogglePanels);
    assert_eq!(go(&mut core, Nav::Forward), 3);
    assert_eq!(go(&mut core, Nav::Forward), 3, "it's the only one");
    core.left_tab = LeftTab::Folders;
    assert_eq!(go(&mut core, Nav::Forward), 4);
}

#[test]
fn an_empty_selected_view_doesnt_stop_the_keys() {
    let mut core = five();
    core.dispatch_action(Action::ShowSelected);
    assert!(core.selection.only);
    assert_eq!((core.strip_len(), core.strip_scroll()), (0, None));
    assert_eq!(go(&mut core, Nav::Forward), 1);
    core.toggle_selected();
    assert_eq!(strip(&core), [1]);
    core.toggle_selected();
    assert!(core.selection.only, "it says how to select, and stays");
    core.toggle_selected();
    core.deselect_all();
    assert!(!core.selection.only, "this one means being done");
}

/// "xx selected", when the Selected view isn't open (the owner, 2026-12-24).
#[test]
fn a_small_count_leads_to_whats_selected() {
    let mut core = five();
    let shown_count = |core: &AppCore| core.selection_count_here();
    assert_eq!(shown_count(&core), None, "nothing to say");
    core.click_selected(1, false);
    core.click_selected(3, false);
    assert_eq!(shown_count(&core), Some(2));
    // The panel with all of them doesn't lead there by itself.
    core.dispatch_action(Action::Thumbnails);
    assert_eq!(shown_count(&core), Some(2));
    core.dispatch_action(Action::ShowSelected);
    assert!(core.selection.only);
    assert_eq!(shown_count(&core), None, "there they are");
    core.dispatch_action(Action::Thumbnails);
    assert!(!core.thumbs_visible());
    assert_eq!(shown_count(&core), Some(2), "closed again");

    core.slideshow.on = true;
    assert_eq!(shown_count(&core), None, "nobody there to click it");
    core.slideshow.on = false;
    core.dispatch_action(Action::FolderTree);
    core.dispatch_action(Action::TogglePanels);
    assert_eq!(shown_count(&core), None, "Tab means only the photo");
}

/// Its circle selects the photo on screen, and takes it out (the owner's idea, 2026-12-24).
#[test]
fn the_count_stays_under_the_pointer_when_the_last_one_is_taken_out() {
    let mut core = five();
    core.point_at_count(true);
    assert_eq!(
        core.selection_count_here(),
        None,
        "it isn't there to point at"
    );
    core.toggle_selected();
    let toasts = core.toast_seq;
    core.point_at_count(true);
    core.toggle_selected();
    assert_eq!(core.selection_count_here(), Some(0));
    // It was a slip, and the next click in the same spot puts it right.
    core.toggle_selected();
    assert_eq!(core.selection_count_here(), Some(1));
    assert_eq!(
        core.toast_seq, toasts,
        "nobody needs to hear how it works again"
    );
    core.toggle_selected();
    core.effects.clear();
    core.point_at_count(false);
    assert_eq!(core.selection_count_here(), None);
    let mark = |e: contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
    assert!(core.effects.drain(..).any(mark));
    assert_eq!(core.kind_here(), "Photo");
}

/// An X where the pointer already is gets clicked by mistake.
#[test]
fn deselecting_everything_can_be_undone() {
    let mut core = five();
    let notice = |core: &AppCore| core.export.notice.as_ref().map(|n| n.message.clone());
    core.deselect_all();
    assert!(core.undo_stack.is_empty() && notice(&core).is_none());
    core.click_selected(1, false);
    core.click_selected(3, false);
    core.dispatch_action(Action::DeselectAll);
    assert!(strip_ids(&core).is_empty());
    assert_eq!(notice(&core).as_deref(), Some("2 photos deselected"));
    // What was selected since stays.
    core.click_selected(4, false);
    core.notice_clicked();
    assert_eq!(strip_ids(&core), [1, 3, 4]);
    assert_eq!(said(&core), Some("2 photos selected again"));
    assert!(core.undo_stack.is_empty() && notice(&core).is_none());

    // Undo does the same, and any command takes the notice away.
    core.dispatch_action(Action::DeselectAll);
    core.dispatch_action(Action::ScaleFit);
    assert!(notice(&core).is_none());
    assert_eq!(
        core.undo_stack.last().unwrap().menu_label(),
        "Undo Deselect All"
    );
    core.undo();
    assert_eq!(strip_ids(&core), [1, 3, 4]);

    // It comes back where it was, when the deck has another order by then.
    core.deselect_all();
    let path = |i| core.source.path(i).unwrap().to_path_buf();
    let backwards = Arc::new(FsSource::new((0..5).rev().map(path).collect()));
    core.rebuild_playlist(backwards, PathBuf::from("photos"), None, false, 0);
    core.undo();
    assert_eq!(strip_ids(&core), [0, 1, 3]);
}

/// Windows and Linux have no notice to click yet, so the message names the key.
#[test]
fn deselecting_says_how_to_undo_it() {
    let mut core = five();
    core.native_toast = false;
    let undo = core.shortcut_for(Action::Undo);
    for (items, says) in [
        (
            &[2][..],
            format!("1 photo deselected. {undo} brings it back."),
        ),
        (
            &[0, 2],
            format!("2 photos deselected. {undo} brings them back."),
        ),
    ] {
        for &i in items {
            core.click_selected(i, false);
        }
        core.native_toast = true; // so that the test can read what's said
        let shown = core.deselected_words(&core.selection_words(), items.len() == 1);
        assert_eq!(shown, says);
        core.deselect_all();
    }
}

#[test]
fn shift_click_takes_everything_in_between() {
    let mut core = five();
    core.click_selected(1, false);
    core.click_selected(3, true);
    assert_eq!(*core.selection.items(), [1, 2, 3]);
    core.show_only_selected(true);
    core.click_selected(1, false);
    core.click_selected(3, true);
    assert_eq!(
        *core.selection.items(),
        [2],
        "only the ones that were clicked, there"
    );
    core.click_selected(99, true);
}

#[test]
fn it_follows_its_photos_through_the_deck_and_waits_for_them() {
    let deck = |names: &[&str]| photos_named(names);
    let mut core = test_core();
    let root = PathBuf::from("photos");
    core.rebuild_playlist(deck(&["a", "b", "c"]), root.clone(), None, false, 0);
    core.click_selected(1, false);
    core.click_selected(2, false);
    core.scanning = true;
    core.rebuild_playlist(deck(&["c", "x"]), root.clone(), None, false, 0);
    assert_eq!(*core.selection.items(), [0]);
    core.extend_playlist(deck(&["c", "x", "y", "b"]));
    assert_eq!(
        *core.selection.items(),
        [0, 3],
        "the folder was still loading"
    );
    // Read to its end without "x": should a file of that name turn up later, it's another one.
    core.click_selected(1, false);
    core.rebuild_playlist(deck(&["c", "b"]), root.clone(), None, false, 0);
    core.finish_scan();
    core.rebuild_playlist(deck(&["c", "x", "y", "b"]), root.clone(), None, false, 0);
    assert_eq!(*core.selection.items(), [0, 3]);
    // Another folder has its own, and coming back finds this one as it was.
    core.rebuild_playlist(deck(&["c", "b"]), PathBuf::from("other"), None, false, 0);
    assert!(core.selection.is_empty());
    core.rebuild_playlist(deck(&["b", "c", "x"]), root, None, false, 0);
    assert_eq!(*core.selection.items(), [0, 1]);
}

/// The panel asks for the pictures of the photos it shows, not of the ones with those numbers.
#[test]
fn the_selected_view_gets_its_own_tiles() {
    let names: Vec<String> = (0..500).map(|i| format!("{i}.jpg")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut core = test_core();
    core.native_thumbs = true;
    let root = PathBuf::from("photos");
    core.rebuild_playlist(photos_named(&names), root, None, false, 0);
    for item in [100, 200, 300, 400] {
        core.click_selected(item, false);
    }
    let plan = |core: &AppCore| {
        let demand = core.thumbs.demand(core.playlist.current().unwrap());
        let len = core.source.len();
        let mut plan = core.thumbs.cache.fill_plan(&demand, len, 24, |_| false);
        plan.sort_unstable();
        plan
    };
    core.dispatch_action(Action::ShowSelected);
    core.strip_in_view((0, 3), (0, 3));
    assert_eq!(plan(&core), [100, 200, 300, 400]);
    core.dispatch_action(Action::ShowSelected);
    core.strip_in_view((0, 3), (0, 3));
    assert_eq!(plan(&core)[..4], [0, 1, 2, 3]);
}

/// The pages of a PDF, without the PDF.
struct Pages(usize);

impl ItemSource for Pages {
    fn len(&self) -> usize {
        self.0
    }
    fn name(&self, _: usize) -> &str {
        "report.pdf"
    }
    fn page(&self, i: usize) -> Option<u32> {
        u32::try_from(i).ok()
    }
    fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
        Ok(Vec::new())
    }
}

#[test]
fn the_pages_of_a_pdf_are_called_pages() {
    let mut core = test_core();
    core.native_toast = true;
    core.rebuild_playlist(Arc::new(Pages(8)), "report.pdf".into(), None, false, 0);
    core.dispatch_action(Action::SelectAll);
    assert!(said(&core).unwrap().starts_with("8 pages selected"));
    core.click_selected(0, false);
    assert_eq!(core.selection_words(), "7 pages");
}

/// Photos in an archive can be selected. They just aren't files anything can be done with yet.
#[test]
fn things_without_a_file_stay_where_they_are() {
    let mut core = test_core();
    core.native_toast = true;
    let zip = Arc::new(FakeArchive {
        names: vec!["a.jpg".into(), "b.jpg".into()],
        container: PathBuf::from("x.zip"),
    });
    core.rebuild_playlist(zip, PathBuf::from("x.zip"), None, false, 0);
    core.click_selected(0, false);
    assert!(!core.selection_state().files);
    core.trash_selected();
    assert_eq!(said(&core), Some("Only files can be moved or deleted"));
    assert_eq!((core.source.len(), core.selection.len()), (2, 1));
}

#[test]
fn whats_selected_is_called_what_it_is() {
    let mut core = test_core();
    let names = [
        "a.jpg", "b.heic", "c.mov", "d.mp4", "e.stl", "f.pdf", "g.zip",
    ];
    let files = names.iter().map(|n| PathBuf::from("photos").join(n));
    core.source = Arc::new(FsSource::new(files.collect()));
    let mut words = |items: &[usize]| {
        core.selection.clear();
        let ids = items.iter().map(|&i| (i, names[i].to_string()));
        core.selection.set(ids, true);
        core.selection_words()
    };
    assert_eq!(words(&[0]), "1 photo");
    assert_eq!(words(&[0, 1]), "2 photos");
    assert_eq!(words(&[2]), "1 video");
    assert_eq!(words(&[2, 3]), "2 videos");
    for mixed in [[0, 2], [0, 4], [1, 5], [4, 6]] {
        assert_eq!(words(&mixed), "2 items", "{mixed:?}");
    }
}
