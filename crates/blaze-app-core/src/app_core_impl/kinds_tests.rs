use super::super::test_support::test_core;
use super::*;
use crate::text_file::force;

/// A folder with these files, in the viewer and in Browse.
fn folder(names: &[&str]) -> (AppCore, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    for name in names {
        std::fs::write(dir.path().join(name), b"x").unwrap();
    }
    let mut core = test_core();
    core.native_toast = true;
    core.scan_root = Some(dir.path().into());
    let paths = names.iter().map(|n| dir.path().join(n)).collect();
    core.source = Arc::new(FsSource::new(paths));
    core.displayed_item = Some(0);
    core.toggle_browse();
    core.browse_to(dir.path().to_path_buf());
    settle(&mut core);
    (core, dir)
}

fn settle(core: &mut AppCore) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        core.now = Instant::now();
        core.tick_browse(core.now);
        if !core.browse.pending() && core.browse.listing.is_some() {
            return;
        }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn listed(core: &AppCore) -> Vec<String> {
    let rows = core.browse_view().rows;
    (0..rows)
        .filter_map(|i| core.browse_row(i))
        .map(|r| r.name)
        .collect()
}

fn kind(core: &AppCore, media: Media) -> Option<(usize, bool, Option<bool>)> {
    let kinds = core.browse_kinds();
    let one = kinds.iter().find(|k| k.media == media);
    one.map(|k| (k.count, k.listed, k.viewed))
}

#[test]
fn a_photo_folder_offers_what_it_has() {
    let _on = force(true);
    let (core, _dir) = folder(&[
        "a.jpg",
        "a.txt",
        "b.jpg",
        "lake.mp4",
        "notes.txt",
        "data.json",
        "old.zip",
        "x.xyz",
    ]);
    assert_eq!(
        listed(&core),
        ["a.jpg", "b.jpg", "lake.mp4", "notes.txt", "old.zip"]
    );
    let all: Vec<_> = core.browse_kinds().iter().map(|k| k.media).collect();
    let want = [
        Media::Photo,
        Media::Video,
        Media::Document,
        Media::Code,
        Media::Archive,
        Media::Other,
    ];
    assert_eq!(all, want);
    assert_eq!(kind(&core, Media::Photo), Some((2, true, Some(true))));
    assert_eq!(
        kind(&core, Media::Code),
        Some((1, false, Some(false))),
        "it's a photo folder"
    );
    assert_eq!(
        kind(&core, Media::Other),
        Some((2, false, None)),
        "x.xyz, and the text about a.jpg"
    );
}

#[test]
fn a_check_lists_a_kind_and_an_eye_lets_the_viewer_stop_on_it() {
    let _on = force(true);
    let (mut core, _dir) = folder(&["a.jpg", "lake.mp4", "data.json"]);
    core.list_kind(Media::Code, true);
    settle(&mut core);
    assert_eq!(listed(&core), ["a.jpg", "data.json", "lake.mp4"]);
    assert_eq!(
        kind(&core, Media::Code),
        Some((1, true, Some(false))),
        "the eye still goes by the folder"
    );
    core.view_kind(Media::Code, true);
    settle(&mut core);
    assert_eq!(kind(&core, Media::Code), Some((1, true, Some(true))));
    core.view_kind(Media::Video, false);
    settle(&mut core);
    assert_eq!(listed(&core).len(), 3, "it's still listed");
    assert_eq!(kind(&core, Media::Video), Some((1, true, Some(false))));
    core.list_kind(Media::Photo, false);
    settle(&mut core);
    assert_eq!(kind(&core, Media::Photo), Some((1, false, Some(false))));
    assert_eq!(listed(&core), ["data.json", "lake.mp4"]);
}

#[test]
fn all_files_gives_way_to_a_choice() {
    let _on = force(true);
    let (mut core, _dir) = folder(&["a.jpg", "lake.mp4", "data.json", "x.xyz"]);
    core.browse_set_all_files(true);
    settle(&mut core);
    assert!(core.browse_kinds().iter().all(|k| k.listed));
    assert_eq!(listed(&core).len(), 4);
    // Everything but films.
    core.list_kind(Media::Video, false);
    settle(&mut core);
    assert!(!core.settings.browse_all_files);
    assert_eq!(listed(&core), ["a.jpg", "data.json", "x.xyz"]);
    // And all of it once more, and back to that.
    core.browse_set_all_files(true);
    settle(&mut core);
    core.browse_set_all_files(false);
    settle(&mut core);
    assert_eq!(listed(&core), ["a.jpg", "data.json", "x.xyz"]);
}

/// The photo on the screen is of a kind that goes: the nearest other one comes.
#[test]
fn what_goes_makes_room_for_its_neighbour() {
    use blaze_core::open::Cursor;
    let _on = force(true);
    let (mut core, dir) = folder(&["a.jpg", "b.pdf", "c.mp4"]);
    core.effects.clear();
    core.view_kind(Media::Photo, false);
    let to = core.effects.iter().find_map(|e| match e {
        contract::CoreEffect::BeginDirScan { cursor, .. } => Some(cursor.clone()),
        _ => None,
    });
    assert_eq!(to, Some(Cursor::At(dir.path().join("b.pdf"))));
    assert_eq!(
        core.toast_native.as_ref().unwrap().message,
        "Show photos: off"
    );
    // What only changes the list leaves the viewer alone.
    core.effects.clear();
    core.list_kind(Media::Other, true);
    assert!(!core
        .effects
        .iter()
        .any(|e| matches!(e, contract::CoreEffect::BeginDirScan { .. })));
}

/// A photo's caption is one of the other files, and stays one when the photos aren't listed: whose it is was decided
/// with the whole folder in view. The rows decided it again, from what was left in the list, and there the caption had
/// lost its photo and was a document (the second look at the repairs, 2027-01-01).
#[test]
fn a_caption_is_its_photos_also_while_photos_arent_listed() {
    let _on = force(true);
    let (mut core, _dir) = folder(&["a.jpg", "a.txt", "story.txt", "x.xyz"]);
    core.list_kind(Media::Photo, false);
    settle(&mut core);
    core.list_only(Media::Other);
    settle(&mut core);
    assert_eq!(listed(&core), ["a.txt", "x.xyz"]);
    core.list_only(Media::Document);
    settle(&mut core);
    assert_eq!(listed(&core), ["story.txt"]);
}

/// Option-click: this kind and nothing else, also when it isn't checked. Nothing of it is kept.
#[test]
fn one_kind_by_itself_for_now() {
    let _on = force(true);
    let (mut core, _dir) = folder(&["a.jpg", "a.txt", "lake.mp4", "data.json", "x.xyz"]);
    let before = core.settings.clone();
    core.list_only(Media::Code);
    settle(&mut core);
    assert_eq!(listed(&core), ["data.json"]);
    assert_eq!(core.browse_only(), Some(Media::Code));
    assert_eq!(kind(&core, Media::Photo), Some((1, false, Some(true))));
    assert!(!core.browse_hides_some(), "the button says what's listed");
    core.list_only(Media::Other);
    settle(&mut core);
    assert_eq!(
        listed(&core),
        ["a.txt", "x.xyz"],
        "a caption is one of them"
    );
    assert!(core.sees_all_files(), "they have rows of their own");
    // Any other click leads back first.
    core.list_kind(Media::Photo, false);
    settle(&mut core);
    assert_eq!(
        (listed(&core), core.browse_only()),
        (vec!["a.jpg".into(), "lake.mp4".into()], None)
    );
    core.list_only(Media::Video);
    core.list_only(Media::Video);
    settle(&mut core);
    assert_eq!(listed(&core), ["a.jpg", "lake.mp4"]);
    core.list_only(Media::Video);
    core.list_all(true);
    settle(&mut core);
    assert_eq!(listed(&core), ["a.jpg", "lake.mp4"]);
    assert!(core.settings == before);
}

#[test]
fn a_folder_says_when_its_files_arent_listed() {
    let _on = force(true);
    let (mut core, _dir) = folder(&["a.jpg", "b.jpg"]);
    core.list_kind(Media::Photo, false);
    settle(&mut core);
    let view = core.browse_view();
    assert_eq!(view.empty, "This folder has 2 files that aren’t listed.");
    assert!(view.offers_all_files && core.browse_hides_some());
    core.list_kind(Media::Photo, true);
    settle(&mut core);
    assert!(!core.browse_hides_some());
}

/// Nothing but photos was left, so they stayed on the screen although their eye was closed. Once the films are back, the photos go.
#[test]
fn what_was_only_left_over_goes_when_another_kind_is_back() {
    let _on = force(true);
    let (mut core, dir) = folder(&["a.jpg", "b.jpg", "c.mp4"]);
    let places = |core: &mut AppCore| {
        let asked = core.effects.drain(..).filter_map(|e| match e {
            contract::CoreEffect::BeginDirScan { source, cursor, .. } => Some((source, cursor)),
            _ => None,
        });
        asked.collect::<Vec<_>>().pop()
    };
    core.view_kind(Media::Video, false);
    let paths = ["a.jpg", "b.jpg"].map(|n| dir.path().join(n)).to_vec();
    core.source = Arc::new(FsSource::new(paths));
    core.view_kind(Media::Photo, false);
    places(&mut core);
    core.view_kind(Media::Video, true);
    let (source, cursor) = places(&mut core).expect("the folder is read again");
    let found = crate::scan::resolve_scan(&source, &cursor, core.settings.shown(), None);
    let names: Vec<_> = (0..found.source.len())
        .map(|i| found.source.name(i).to_string())
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(names[0].ends_with("c.mp4"), "{names:?}");
}

/// Somebody has chosen each of these files, whatever a folder shows.
#[test]
fn files_that_somebody_has_chosen_show_with_their_eye_closed() {
    let _on = force(true);
    let (mut core, dir) = folder(&["a.jpg", "b.jpg", "c.mp4"]);
    core.view_kind(Media::Photo, false);
    let files = ["a.jpg", "b.jpg"].map(|n| dir.path().join(n)).to_vec();
    let source = blaze_core::open::Source::Explicit(files);
    let first = blaze_core::open::Cursor::First;
    let found = crate::scan::resolve_scan(&source, &first, core.settings.shown(), None);
    assert_eq!(found.source.len(), 2);
}

/// "View 1 File" is one file. The caption beside the photo has a row among the other files, and isn't counted.
#[test]
fn viewing_what_was_found_leaves_its_captions_out() {
    let _on = force(true);
    let (mut core, _dir) = folder(&["cat.jpg", "dog.jpg", "dog.txt"]);
    core.list_kind(Media::Other, true);
    settle(&mut core);
    core.browse_set_filter("dog");
    settle(&mut core);
    assert_eq!(listed(&core), ["dog.jpg", "dog.txt"]);
    let found = core.found_to_view();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].ends_with("dog.jpg"));
}
