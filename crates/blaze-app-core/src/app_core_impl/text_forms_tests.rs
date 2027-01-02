use super::super::text_file::tests::files;
use super::*;
use crate::action::Action;
use crate::contract::CoreEvent;

const SMALL: &str = r#"{"b":1,"a":[2.50]}"#;

#[test]
fn json_has_a_line_for_each_value_and_its_source_again() {
    let mut b = files(&[("a.json", SMALL), ("b.json", SMALL), ("c.txt", "c")]);
    assert_eq!(b.texts(), [SMALL]);
    assert_eq!(b.core.text_shows_source(), Some(true));
    let source = b.details();
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert_eq!(
        b.texts(),
        ["{", r#"  "b": 1,"#, r#"  "a": ["#, "    2.50", "  ]", "}"]
    );
    assert_eq!(b.core.text_shows_source(), Some(false));
    assert_eq!(b.details(), source, "Details are about the file");
    // The next one opens in the same way.
    b.core.mark_resolved(1);
    b.settle();
    assert_eq!(b.texts().len(), 6);
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert_eq!(b.texts(), [SMALL]);
    b.core.mark_resolved(0);
    b.settle();
    assert_eq!(b.texts(), [SMALL]);
    b.core.mark_resolved(2);
    b.settle();
    assert_eq!(b.core.text_shows_source(), None);
    b.core.dispatch_action(Action::ShowSource);
    assert!(b.core.toast_native.is_some());
}

#[test]
fn what_isnt_json_says_where() {
    let mut b = files(&[("a.json", "{\n  \"a\": 1,\n  oops\n}")]);
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert_eq!(
        b.core.toast_native.as_ref().unwrap().message,
        "Line 3 isn't valid JSON"
    );
    assert_eq!(b.core.text_shows_source(), Some(true));
    let frame = b.core.text_frame().unwrap();
    assert_eq!(frame.lines[2].selected, Some((2, 3)), "and shows it");
}

/// Another encoding is about the file, and what was made from it goes.
#[test]
fn an_encoding_leads_back_to_the_source() {
    use crate::text_file::encoding::Encoding;
    let mut b = files(&[("a.json", r#"["é"]"#)]);
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert_eq!(b.texts().len(), 3);
    b.core.choose_text_encoding(Some(Encoding::Windows1252));
    b.settle();
    assert_eq!(b.texts(), [r#"["Ã©"]"#]);
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert_eq!(b.texts()[1], r#"  "Ã©""#);
}

#[test]
fn markdown_opens_as_a_page() {
    let mut b = files(&[("a.md", "# One\n\ntwo"), ("b.md", "three")]);
    let page = b.core.text_page().expect("a page").clone();
    assert_eq!(page.blocks.len(), 2);
    assert_eq!(b.core.text_shows_source(), Some(false));
    // The keys are for the host, and no folder changes.
    b.key(BlazeKey::PageDown);
    assert_eq!(b.core.take_page_moves(), [PageMove::Pages(1)]);
    // An arrow moves it for as long as it's down, and the host asks how far.
    b.key(BlazeKey::ArrowUp);
    assert!(b.core.page_glides() && b.core.take_page_moves().is_empty());
    let first = b.core.page_glide(Instant::now());
    assert!(first < 0.0);
    b.core.handle(CoreEvent::KeyUp {
        key: BlazeKey::ArrowUp,
    });
    let later = |n: u64| Instant::now() + std::time::Duration::from_millis(20 * n);
    let rest: f32 = (1..30).map(|n| b.core.page_glide(later(n))).sum();
    // Three lines in all, however long this computer has taken in between.
    assert!((first + rest + 3.0).abs() < 0.01 && !b.core.page_glides());
    // Somebody who wants less motion has the jump.
    b.core.set_reduce_motion(true);
    b.key(BlazeKey::ArrowUp);
    assert_eq!(b.core.take_page_moves(), [PageMove::Lines(-1)]);
    b.core.set_reduce_motion(false);
    b.key(BlazeKey::ArrowDown);
    b.core.handle(CoreEvent::FocusLost);
    assert!(!b.core.page_glides());
    b.key(BlazeKey::ArrowDown);
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert!(b.core.text_page().is_none());
    assert!(!b.core.page_glides(), "its source stands still");
    assert_eq!(b.texts(), ["# One", "", "two"]);
    // The next one shows its source as well, until somebody wants a page again.
    b.core.mark_resolved(1);
    b.settle();
    assert_eq!(
        (b.core.text_page().is_none(), b.texts()),
        (true, vec!["three".into()])
    );
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert!(b.core.text_page().is_some());
}

#[test]
fn a_link_in_a_page_opens_a_file_in_its_folder() {
    let mut b = files(&[("a.md", "[x](sub/../b%20c.md)"), ("b c.md", "")]);
    assert_eq!(
        b.core.follow_link("https://example.invalid/"),
        Leads::Out("https://example.invalid/".into())
    );
    assert_eq!(b.core.follow_link("#top"), Leads::Here("top".into()));
    b.core.effects.clear();
    b.core.follow_link("sub/../b%20c.md");
    let to = b.core.effects.iter().find_map(|e| match e {
        contract::CoreEffect::BeginDirScan { cursor, .. } => Some(cursor.clone()),
        _ => None,
    });
    let Some(blaze_core::open::Cursor::At(to)) = to else {
        panic!("nothing opens");
    };
    assert_eq!(to.file_name().unwrap(), "b c.md");
}

const DRAWING: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 4 4\">\n  <rect width=\"4\" height=\"4\"/>\n</svg>";

/// The picture comes first. Its source is a text like any other, and the next drawing opens as its source as well, in the viewer alone.
#[test]
fn a_drawing_has_its_source_too() {
    use crate::media::Media;
    use crate::video::{classify_library_file, file_kind, item_kind, LibraryItemKind};
    crate::text_file::drawing::tests::OPENSCAD.set(Some(true));
    let mut b = files(&[
        ("a.svg", DRAWING),
        ("b.SCAD", "// a box\ncube(3);"),
        ("c.txt", "words"),
    ]);
    let land = |b: &mut super::super::text_file::tests::Bench, item: usize| {
        b.core.playlist.jump_to(item);
        b.core.target_item = Some(item);
        b.core.mark_resolved(item);
        b.settle();
    };
    land(&mut b, 0);
    assert!(!b.core.text_presented());
    assert_eq!(b.core.text_shows_source(), Some(false));
    let before = b.core.content_gen;
    b.core.dispatch_action(Action::ShowSource);
    assert!(b.core.content_gen > before, "it's read anew");
    assert!(b.core.text_sides().unwrap().picture);
    assert_eq!(
        b.core.text_shows_source(),
        Some(true),
        "also before the text is there, so that a host's switch stays where it is"
    );
    land(&mut b, 0);
    assert!(b.core.text_presented());
    assert_eq!(b.texts()[1], "  <rect width=\"4\" height=\"4\"/>");
    assert_eq!(b.core.text_shows_source(), Some(true));
    assert!(b.core.text_margin() > 0, "code has line numbers");
    land(&mut b, 1);
    assert_eq!(b.texts(), ["// a box", "cube(3);"]);

    // For everybody but the viewer it's still a drawing.
    let source = Arc::clone(&b.core.source);
    assert!(matches!(
        item_kind(source.as_ref(), 0),
        LibraryItemKind::Text(_)
    ));
    assert_eq!(file_kind(source.as_ref(), 0), LibraryItemKind::Image);
    assert_eq!(Media::of(source.as_ref(), 0), Media::Drawing);
    let path = source.path(0).unwrap();
    assert_eq!(classify_library_file(path), Some(LibraryItemKind::Image));
    let go = std::sync::atomic::AtomicBool::new(false);
    let wide = |purpose| {
        let img = crate::engine::decode_item_for(source.as_ref(), 0, None, true, purpose, &go);
        img.unwrap().width
    };
    assert_eq!(wide(crate::decode_pool::Purpose::Display), 1);
    assert!(
        wide(crate::decode_pool::Purpose::Thumb) > 1,
        "its small picture"
    );

    // And back.
    b.core.dispatch_action(Action::ShowSource);
    land(&mut b, 1);
    assert!(!b.core.text_presented());
    assert_eq!(b.core.text_shows_source(), Some(false));
    land(&mut b, 2);
    assert_eq!(b.core.text_shows_source(), None);
}

/// It passes over texts, and a folder of drawings would have nothing to show.
#[test]
fn a_slideshow_shows_drawings_as_pictures() {
    let mut b = files(&[("a.svg", DRAWING), ("b.svg", DRAWING)]);
    b.core.target_item = Some(0);
    b.core.dispatch_action(Action::ShowSource);
    assert!(b.core.item_is_text(1));
    b.core.toggle_slideshow();
    assert!(!b.core.item_is_text(1));
}

fn land(b: &mut super::super::text_file::tests::Bench, item: usize) {
    b.core.playlist.jump_to(item);
    b.core.target_item = Some(item);
    b.core.mark_resolved(item);
    b.settle();
}

fn squeezed_json() -> String {
    let values: Vec<String> = (0..90)
        .map(|n| format!("{{\"id\":{n},\"on\":true}}"))
        .collect();
    format!("[{}]", values.join(","))
}

/// Nobody wants to read one endless line. So it opens with a line for each value, until somebody chooses the source.
#[test]
fn a_squeezed_file_opens_formatted() {
    let json = squeezed_json();
    let css = ".a{color:red;margin:0}".repeat(40);
    let xml = "<a><b/><c><d/></c></a>";
    let mut b = files(&[
        ("a.json", &json),
        ("b.css", &css),
        ("c.xml", xml),
        ("d.xml", "<a>\n  <b/>\n</a>"),
        ("e.json", &json),
        ("f.json", SMALL),
        ("g.xml", "<a><b/><c></a>"),
    ]);
    let sides = |b: &super::super::text_file::tests::Bench| {
        let all = b.core.text_sides()?;
        assert!(!all.preview && all.formatted && !all.picture);
        Some(all.now)
    };
    assert_eq!(b.texts()[..3], ["[", "  {", "    \"id\": 0,"]);
    assert_eq!(sides(&b), Some(Side::Formatted));
    land(&mut b, 1);
    assert_eq!(b.texts()[..2], [".a {", "  color: red;"]);
    land(&mut b, 2);
    assert_eq!(
        b.texts(),
        ["<a>", "  <b/>", "  <c>", "    <d/>", "  </c>", "</a>"]
    );
    land(&mut b, 3);
    assert_eq!(b.core.text_sides(), None, "a tidy one has nothing to gain");
    land(&mut b, 5);
    assert_eq!(
        (b.texts(), sides(&b)),
        (vec![SMALL.to_string()], Some(Side::Source))
    );

    // One that's broken stays as it is, without a word, and says where once somebody asks.
    land(&mut b, 6);
    assert_eq!(b.texts(), ["<a><b/><c></a>"]);
    assert!(b.core.toast_native.is_none());
    b.core.show_side(Side::Formatted);
    b.settle();
    let said = b.core.toast_native.as_ref().unwrap();
    assert_eq!(said.message, "Line 1 isn't valid XML");

    // The source, and for the next one, too.
    land(&mut b, 0);
    b.core.show_side(Side::Source);
    b.settle();
    assert_eq!((b.texts().len(), sides(&b)), (1, Some(Side::Source)));
    land(&mut b, 4);
    assert_eq!(sides(&b), Some(Side::Source));
    land(&mut b, 2);
    assert_eq!(sides(&b), Some(Side::Formatted), "each kind by itself");
}

/// A squeezed drawing has three sides. What's known about it comes from a look, so the switch has all three while the picture is there.
#[test]
fn a_squeezed_drawing_has_three_sides() {
    let tidy = DRAWING;
    let small = "<svg viewBox=\"0 0 4 4\"><g><rect width=\"4\" height=\"4\"/></g></svg>";
    let mut b = files(&[("a.svg", small), ("b.svg", small), ("c.svg", tidy)]);
    let look = |b: &mut super::super::text_file::tests::Bench| {
        let end = Instant::now() + Duration::from_secs(20);
        while b.core.tick_drawing_look(Instant::now(), false).is_some() {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let now = |b: &super::super::text_file::tests::Bench| {
        let s = b.core.text_sides().unwrap();
        assert!(s.preview && s.picture);
        (s.now, s.formatted)
    };
    land(&mut b, 0);
    assert_eq!(b.core.tick_drawing_look(Instant::now(), true), None);
    assert_eq!(
        now(&b),
        (Side::Preview, false),
        "nothing is read while going past"
    );
    look(&mut b);
    assert_eq!(now(&b), (Side::Preview, true));

    // The key leads to the text in the form that's easier to read, and the switch is there before the text is.
    b.core.dispatch_action(Action::ShowSource);
    assert_eq!(now(&b), (Side::Formatted, true), "as the picture knew it");
    land(&mut b, 0);
    assert_eq!((now(&b), b.texts().len()), ((Side::Formatted, true), 5));
    b.core.show_side(Side::Source);
    b.settle();
    assert_eq!((now(&b), b.texts().len()), ((Side::Source, true), 1));
    b.core.show_side(Side::Preview);
    land(&mut b, 0);
    look(&mut b);
    assert_eq!(now(&b), (Side::Preview, true));

    // Each by a click, from the picture, and the next one is the same.
    b.core.show_side(Side::Formatted);
    land(&mut b, 0);
    assert_eq!((now(&b), b.texts().len()), ((Side::Formatted, true), 5));
    land(&mut b, 1);
    assert_eq!(now(&b), (Side::Formatted, true));
    land(&mut b, 2);
    assert_eq!(now(&b), (Side::Source, false), "a tidy one has two sides");
    b.core.show_side(Side::Formatted);
    assert_eq!(now(&b), (Side::Source, false));
    b.core.show_side(Side::Preview);
    land(&mut b, 2);
    look(&mut b);
    assert_eq!(now(&b), (Side::Preview, false));
}

/// The switch has the same three sides in every frame while somebody goes to and fro. "Formatted" was missing for one, and the switch jumped.
#[test]
fn the_switch_of_a_drawing_never_loses_a_side() {
    let small = "<svg viewBox=\"0 0 4 4\"><g><rect width=\"4\" height=\"4\"/></g></svg>";
    let mut b = files(&[("a.svg", small)]);
    let steps = |b: &mut super::super::text_file::tests::Bench, to: Side| {
        for _ in 0..200 {
            let now = Instant::now();
            b.core.now = now;
            let busy = b.core.tick_drawing_look(now, false).is_some();
            let sides = b.core.text_sides().expect("three sides");
            assert!(sides.preview && sides.formatted, "to {to:?}: {sides:?}");
            assert_eq!(sides.now, to);
            let reads = b.core.tick_text_file(now).is_some();
            let sides = b.core.text_sides().expect("three sides");
            assert!(sides.formatted && sides.now == to, "to {to:?}: {sides:?}");
            if !busy && !reads {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    land(&mut b, 0);
    let end = Instant::now() + Duration::from_secs(20);
    while b.core.tick_drawing_look(Instant::now(), false).is_some() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
    for to in [
        Side::Formatted,
        Side::Preview,
        Side::Formatted,
        Side::Preview,
    ] {
        b.core.show_side(to);
        steps(&mut b, to);
        b.core.mark_resolved(0); // its other side has come
        steps(&mut b, to);
    }
}

/// Another encoding is read anew, from whichever side.
#[test]
fn a_squeezed_drawing_in_another_encoding_shows_its_source() {
    let small = "<svg viewBox=\"0 0 4 4\"><g id=\"é\"><rect width=\"4\" height=\"4\"/></g></svg>";
    let mut b = files(&[("a.svg", small)]);
    land(&mut b, 0);
    b.core.dispatch_action(Action::ShowSource);
    land(&mut b, 0);
    assert_eq!(b.texts().len(), 5);
    b.core
        .choose_text_encoding(Some(crate::text_file::encoding::Encoding::Windows1252));
    b.settle();
    assert!(b.texts()[0].contains("Ã©"), "{:?}", b.texts());
    assert_eq!(b.core.text_sides().unwrap().now, Side::Source);
}

/// A drawing is turned before anybody has seen its text. Nobody knows which file this is until its picture is there, so nothing is done to it.
#[test]
fn a_drawing_that_nobody_has_seen_isnt_deleted() {
    let mut b = files(&[("a.svg", DRAWING), ("b.svg", DRAWING)]);
    let presented = |b: &mut super::super::text_file::tests::Bench| {
        b.core.presented_epoch = Some(b.core.epoch);
        b.core.redraw_pending = false;
        b.core.target_item = b.core.displayed_item;
    };
    b.core.show_drawings(true);
    land(&mut b, 0);
    presented(&mut b);
    b.settle();
    assert!(!b.core.text_is_unseen(), "its text is there");
    // The next one's place is on the screen, and its text is still being read.
    b.core.playlist.jump_to(1);
    b.core.displayed_item = Some(1);
    presented(&mut b);
    assert!(b.core.text_is_unseen());
    b.core.dispatch_action(Action::ShowSource);
    b.core.redraw_pending = false;
    assert!(b.core.text_is_unseen(), "nor has anybody seen its picture");
    assert_eq!(b.core.displayed_item_for_file_action(), None);
    // They go on, and the next file takes a while. Until it's there, this one is what a command would be about.
    b.core.target_item = Some(0);
    assert!(b.core.text_is_unseen());
    assert_eq!(b.core.displayed_item_for_file_action(), None);
    b.core.target_item = Some(1);
    presented(&mut b);
    assert!(!b.core.text_is_unseen());
    assert_eq!(b.core.displayed_item_for_file_action(), Some(1));
}

/// A photo is on the screen and a drawing beside it, decoded as the clear pixel under its source. A slideshow would come to an empty picture.
#[test]
fn a_drawing_beside_the_photo_is_decoded_anew() {
    let mut b = files(&[("a.svg", DRAWING), ("b.txt", "words"), ("c.txt", "c")]);
    b.core.show_drawings(true);
    for (near, anew) in [(vec![1, 2], false), (vec![1, 0], true)] {
        b.core.show_drawings(true);
        land(&mut b, 1);
        b.core.targets = near;
        let before = b.core.content_gen;
        b.core.show_drawings(false);
        assert_eq!(b.core.content_gen > before, anew);
    }
}

/// With nothing selected, Copy means the file, as its menu says. It was a clear pixel.
#[test]
fn copy_in_a_text_without_a_selection_is_the_file() {
    let mut b = files(&[("a.svg", DRAWING), ("b.txt", "words")]);
    b.core.show_drawings(true);
    for item in [0, 1] {
        land(&mut b, item);
        b.core.redraw_pending = false;
        b.core.effects.clear();
        b.core.dispatch_action(Action::Copy);
        let copied = b.core.effects.iter().find_map(|e| match e {
            contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Files {
                files,
                cut: false,
                ..
            }) => Some(files.clone()),
            _ => None,
        });
        let path = b.core.source.path(item).unwrap().to_path_buf();
        assert_eq!(copied, Some(vec![path]));
        assert!(b.core.frame_capture.copy.is_none());
    }
}

/// Whoever reads the source of a design hasn't asked another program to draw it, not for its small picture either.
#[test]
fn a_design_has_no_small_picture_while_its_source_shows() {
    use crate::video::{small_kind, LibraryItemKind};
    crate::text_file::drawing::tests::OPENSCAD.set(Some(true));
    let mut b = files(&[("a.svg", DRAWING), ("b.scad", "cube(3);")]);
    let source = Arc::clone(&b.core.source);
    let picture = |i| small_kind(source.as_ref(), i) == LibraryItemKind::Image;
    assert!(picture(0) && picture(1));
    b.core.show_drawings(true);
    assert!(picture(0) && !picture(1));
    let go = std::sync::atomic::AtomicBool::new(false);
    let small = crate::decode_pool::Purpose::Thumb;
    let img = crate::engine::decode_item_for(source.as_ref(), 1, None, true, small, &go);
    assert_eq!(img.unwrap().width, 1, "OpenSCAD isn't started");
}

/// A text has its words on the screen, so there's no tab for them. Describe sums them up when somebody asks (task #450).
#[test]
fn a_text_has_details_and_describe() {
    use crate::overlay::InspectorTab;
    let mut b = files(&[("a.txt", "words"), ("b.svg", DRAWING)]);
    let tabs = [InspectorTab::Details, InspectorTab::Describe];
    assert_eq!(b.core.inspector_tabs(), tabs);
    land(&mut b, 1);
    assert!(b.core.inspector_tabs().contains(&InspectorTab::Text));
}

/// What's still being recognized or described is about the picture that was there before.
#[test]
fn an_answer_about_the_old_picture_is_for_nobody() {
    let mut b = files(&[("a.svg", DRAWING)]);
    land(&mut b, 0);
    let (_keep, rx) = std::sync::mpsc::channel();
    b.core.text_scan = Some(crate::image_text::TextScan {
        gen: b.core.text_gen,
        item: 0,
        frame: Default::default(),
        copy_when_done: false,
        rx,
    });
    b.core.dispatch_action(Action::ShowSource);
    assert!(b.core.text_scan.is_none());
}

/// It's still being formatted, and somebody clicks Source. That's what they get, and the next file opens like that, too.
#[test]
fn source_is_source_also_while_its_being_formatted() {
    let json = squeezed_json();
    let mut b = files(&[("a.json", &json)]);
    b.core.text_view.open = None;
    for _ in 0..20_000 {
        b.core.now = Instant::now();
        b.core.tick_text_file(b.core.now);
        if b.core.open_text().is_some_and(|o| o.making.is_some()) {
            break;
        }
    }
    assert_eq!(
        b.core.text_sides().unwrap().now,
        Side::Formatted,
        "on its way"
    );
    b.core.show_side(Side::Source);
    b.settle();
    assert_eq!(b.core.text_sides().unwrap().now, Side::Source);
    assert_eq!(b.core.text_shows_source(), Some(true));
    assert!(!b.core.text_view.opens.other(Form::Json, true));
}

/// Show Source is checked while the source is there, and not while the formatted one is. From that it leads to the source.
#[test]
fn show_source_leads_to_the_source_of_a_squeezed_drawing() {
    let shapes = "<circle cx=\"5\" cy=\"5\" r=\"3\"/>".repeat(60);
    let squeezed = format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{shapes}</svg>");
    let mut b = files(&[("a.svg", &squeezed)]);
    b.core.show_drawings(true);
    land(&mut b, 0);
    let now = |b: &super::super::text_file::tests::Bench| {
        (b.core.text_sides().unwrap().now, b.core.text_shows_source())
    };
    assert_eq!(now(&b), (Side::Formatted, Some(false)));
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert_eq!(now(&b), (Side::Source, Some(true)));
    b.core.dispatch_action(Action::ShowSource);
    assert_eq!(now(&b), (Side::Preview, Some(false)));
}

/// Nobody is near the drawing any more, and its clear pixel is still in memory. With pictures shown again, it would have been there as an empty one.
#[test]
fn a_drawing_further_away_is_decoded_anew_too() {
    let mut b = files(&[("a.svg", DRAWING), ("b.txt", "b"), ("c.txt", "c")]);
    b.core.show_drawings(true);
    land(&mut b, 1);
    let (deck, rep) = (b.core.content_gen, b.core.display_rep());
    b.core.ring = blaze_core::ResidentRing::new(4);
    for item in [0, 1] {
        let kept = b.core.ring.reserve(item, deck, rep, &[1, 0]).unwrap();
        assert!(b.core.ring.mark_resident(item, kept.slot, deck, rep));
    }
    b.core.targets = vec![1, 2];
    let there = |b: &super::super::text_file::tests::Bench, item| b.core.ring.is_tracked(item);
    assert!(there(&b, 0) && there(&b, 1));
    b.core.show_drawings(false);
    assert_eq!(
        b.core.content_gen, deck,
        "the text on the screen isn't read again"
    );
    assert!(!there(&b, 0) && there(&b, 1));
}

/// Another program writes to the file while its source is on the screen. The page is made anew, and isn't the one from before.
#[test]
fn a_page_from_the_old_file_isnt_shown_again() {
    let mut b = files(&[("a.md", "# Before\n\nwords\n")]);
    let title = |core: &AppCore| core.text_page().unwrap().blocks[0].words[0].text.clone();
    assert_eq!(title(&b.core), "Before");
    b.core.show_side(Side::Source);
    b.settle();
    std::fs::write(b.folder().join("a.md"), "# After that\n\nother words\n").unwrap();
    // It's noticed when more of it is read, before anybody has said that the file is another one.
    b.core.go_on_reading(true);
    b.settle();
    assert_eq!(b.texts()[0], "# After that");
    b.core.show_side(Side::Formatted);
    b.core.show_side(Side::Preview);
    b.settle();
    assert_eq!(title(&b.core), "After that");
}
