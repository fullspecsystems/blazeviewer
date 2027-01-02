use accesskit_consumer::{Node, Tree, TreeChangeHandler};
use egui::accesskit::{Point, TreeUpdate};
use egui::vec2;

use super::*;
use blaze_app_core::text_file::view::Frame;

/// The tree for a frame with nothing else in it.
fn tree_of(spoken: &Spoken) -> TreeUpdate {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut update = None;
    // The first frame finds out that a reader listens.
    for _ in 0..2 {
        let out = ctx.run(egui::RawInput::default(), |ctx| spoken.add(ctx));
        update = out.platform_output.accesskit_update.or(update);
    }
    update.expect("a tree")
}

fn id(id: Id) -> NodeId {
    NodeId(id.value())
}

fn drawn(row: u64, from: u32, text: &str) -> Drawn {
    Drawn {
        text: text.into(),
        row,
        from,
        ..Drawn::default()
    }
}

fn of(name: &str, file: u64) -> Of {
    Of {
        name: name.into(),
        file,
        page: 0,
    }
}

/// Every letter is ten pixels wide, and every line twenty high.
fn spoken(frame: &Frame) -> Spoken {
    let shown = 0..frame.lines.len();
    let (parts, chosen) = lines(&frame.lines, shown, frame.off, |n, line| {
        let letters = letters_of(&line.text).len();
        let places = (0..letters).map(|n| (n as f32 * 10.0, 10.0)).collect();
        let wide = letters as f32 * 10.0;
        (area(100.0, n as f32 * 20.0, wide, 20.0), Some(places))
    });
    Spoken {
        of: of("notes.txt", 1),
        page: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
        parts,
        chosen,
        left: None,
    }
}

/// "let a = 1;", and a longer line that the window breaks.
fn three_lines() -> Frame {
    let mut frame = Frame::default();
    frame.lines.push(drawn(0, 0, "let a = 1;"));
    frame.lines.push(drawn(11, 0, "caf\u{e9} and "));
    frame.lines.push(drawn(11, 10, "more"));
    frame
}

#[test]
fn a_reader_finds_lines_words_and_letters() {
    let spoken = spoken(&three_lines());
    let tree = Tree::new(tree_of(&spoken), true);
    let state = tree.state();
    let all = state.node_by_id(id(spoken.id())).unwrap();
    assert!(all.supports_text_ranges());
    assert_eq!(all.name().as_deref(), Some("notes.txt"));
    let whole = all.document_range();
    assert_eq!(whole.text(), "let a = 1;\ncaf\u{e9} and more\n");
    // The reader is at the top, and goes on from there by words and by lines.
    let here = all.text_selection_focus().unwrap();
    assert!(here.is_document_start());
    let mut word = here.to_degenerate_range();
    word.set_end(here.forward_to_word_start());
    assert_eq!(word.text(), "let ");
    let mut line = here.to_degenerate_range();
    line.set_start(here.forward_to_line_start());
    line.set_end(line.start().forward_to_line_end());
    assert_eq!(line.text(), "caf\u{e9} and ");
    let mut paragraph = here.to_degenerate_range();
    paragraph.set_start(here.forward_to_paragraph_start());
    paragraph.set_end(paragraph.start().forward_to_paragraph_end());
    assert_eq!(paragraph.text().trim_end(), "caf\u{e9} and more");
    // Under the mouse is the "n" of "and".
    let there = all.text_position_at_point(Point::new(165.0, 30.0));
    let mut letter = there.to_degenerate_range();
    letter.set_end(there.forward_to_character_end());
    assert_eq!(letter.text(), "n");
}

#[test]
fn what_is_selected_is_selected_for_a_reader() {
    let mut frame = three_lines();
    frame.lines[1].selected = Some((3, 5)); // the accented letter has two bytes
    frame.lines[2].selected = Some((0, 2));
    let spoken = spoken(&frame);
    let tree = Tree::new(tree_of(&spoken), true);
    let state = tree.state();
    let all = state.node_by_id(id(spoken.id())).unwrap();
    assert!(all.has_text_selection());
    assert_eq!(all.text_selection().unwrap().text(), "\u{e9} and mo");
}

/// Half of the first line is off the screen, so the reader is at the second one.
#[test]
fn the_reader_is_at_the_first_whole_line() {
    let mut frame = three_lines();
    frame.off = 0.5;
    assert_eq!(spoken(&frame).chosen, Some((((11, 0), 0), ((11, 0), 0))));
    frame.off = 0.0;
    assert_eq!(spoken(&frame).chosen, Some((((0, 0), 0), ((0, 0), 0))));
    assert_eq!(spoken(&Frame::default()).chosen, None);
}

#[test]
fn a_reader_can_scroll_and_select() {
    let spoken = spoken(&three_lines());
    let last = spoken.parts[0].lines[2].clone();
    let ask = |action, target, data| {
        spoken.asked(&ActionRequest {
            action,
            target,
            data,
        })
    };
    let (all, line) = (id(spoken.id()), id(spoken.id_of(&last)));
    let show = ask(Action::ScrollIntoView, line, None);
    assert_eq!(show, Some(Asked::Show((11, 10))));
    assert_eq!(ask(Action::Focus, all, None), Some(Asked::Keys));
    let position = |spot| spoken.position(spot).unwrap();
    let chosen = TextSelection {
        anchor: position(((11, 0), 5)),
        focus: position(((11, 10), 4)),
    };
    assert_eq!(chosen.anchor.character_index, 4, "letters, and not bytes");
    let data = Some(ActionData::SetTextSelection(chosen));
    let select = ask(Action::SetTextSelection, all, data);
    let want = Asked::Select(((11, 0), 5), ((11, 10), 4));
    assert_eq!(select, Some(want));
    // A button somewhere else.
    assert_eq!(ask(Action::Default, NodeId(7), None), None);
}

/// The words of the line that this place is in.
fn line_at(at: accesskit_consumer::TextPosition) -> String {
    let mut line = at.to_degenerate_range();
    line.set_end(at.forward_to_line_end());
    line.text().trim_end().into()
}

/// A heading, and a paragraph with a link in the middle of a line.
fn page_with_link() -> Spoken {
    let line = |key, text: &str, ends| Line {
        key,
        text: text.into(),
        ends,
        ..Line::default()
    };
    let heading = Part {
        shape: Shape::Heading(2),
        lines: vec![line((0, 0), "Garden", true)],
    };
    let link = Line {
        beside: true,
        what: What::Link(3),
        ..line((1, 4), "the plan", false)
    };
    let rest = Line {
        beside: true,
        ..line((1, 12), " first.", true)
    };
    let words = Part {
        lines: vec![line((1, 0), "See ", false), link, rest],
        ..Part::default()
    };
    Spoken {
        of: of("guide.md", 2),
        parts: vec![heading, words],
        ..Spoken::default()
    }
}

#[test]
fn a_page_has_headings_and_links() {
    let spoken = page_with_link();
    let tree = Tree::new(tree_of(&spoken), true);
    let state = tree.state();
    let all = state.node_by_id(id(spoken.id())).unwrap();
    let whole = all.document_range();
    assert_eq!(whole.text(), "Garden\nSee the plan first.\n");
    // A link doesn't end the line.
    let begin = whole.start().forward_to_line_start();
    let mut line = begin.to_degenerate_range();
    line.set_end(begin.forward_to_line_end());
    assert_eq!(line.text().trim_end(), "See the plan first.");
    let kinds: Vec<_> = all.children().map(|n: Node| (n.role(), n.name())).collect();
    assert!(kinds.contains(&(Role::Heading, Some("Garden".into()))));
    assert!(kinds.contains(&(Role::Link, Some("the plan".into()))));
    let link = NodeId(spoken.id_around(&spoken.parts[1].lines[1]).value());
    let press = ActionRequest {
        action: Action::Default,
        target: link,
        data: None,
    };
    assert_eq!(spoken.asked(&press), Some(Asked::Follow(3)));
    // A picture that isn't here comes first, whatever its link.
    let mut spoken = spoken;
    spoken.parts[1].lines[1].what = What::Waits(7);
    assert_eq!(spoken.asked(&press), Some(Asked::Fetch(7)));
    let tree = Tree::new(tree_of(&spoken), true);
    let node = tree.state().node_by_id(link).unwrap();
    assert_eq!(
        (node.role(), node.name()),
        (Role::Link, Some("the plan".into()))
    );
}

struct Counts(Vec<&'static str>);

impl TreeChangeHandler for Counts {
    fn node_added(&mut self, _: &Node) {}
    fn node_updated(&mut self, old: &Node, new: &Node) {
        if old.raw_text_selection() != new.raw_text_selection() {
            self.0.push("moved");
        }
    }
    fn focus_moved(&mut self, _: Option<&Node>, _: Option<&Node>) {}
    fn node_removed(&mut self, _: &Node) {}
}

/// Down, and another line is the first one: that's what a reader says then. The lines that stay are the same ones as before.
#[test]
fn going_on_moves_the_reader() {
    let mut frame = three_lines();
    let before = spoken(&frame);
    let mut tree = Tree::new(tree_of(&before), true);
    frame.lines.remove(0);
    frame.lines.push(drawn(21, 0, "the next one"));
    let after = spoken(&frame);
    let mut counts = Counts(Vec::new());
    tree.update_and_process_changes(tree_of(&after), &mut counts);
    assert_eq!(counts.0, ["moved"]);
    let same = (&before.parts[0].lines[1], &after.parts[0].lines[0]);
    assert_eq!(before.id_of(same.0), after.id_of(same.1));
}

/// While somebody scrolls, a reader hears of it now and then, and at the end of the last place.
#[test]
fn scrolling_does_not_keep_the_reader_busy() {
    let (mut reader, t) = (Reader::default(), Instant::now());
    let ms = Duration::from_millis;
    assert_eq!(reader.is_due(true, t), Ok(true));
    assert_eq!(reader.is_due(true, t + ms(10)), Err(t + PAUSE));
    assert_eq!(reader.is_due(false, t + ms(20)), Err(t + PAUSE));
    assert_eq!(reader.is_due(false, t + PAUSE), Ok(true));
    assert_eq!(reader.is_due(false, t + ms(900)), Ok(false));
    assert_eq!(reader.is_due(true, t + ms(901)), Ok(true));
    assert!(!reader.stop(), "there was nothing to read");
    assert!(
        reader.is_due(false, t + ms(1200)).unwrap(),
        "somebody reads again"
    );
    assert!(reader.has(Some(spoken(&three_lines()))));
    assert!(!reader.has(Some(spoken(&three_lines()))), "nothing new");
    let [now, source] = [1, 2].map(|side| of("notes.txt", side));
    assert!(reader.is_of(&now) && !reader.is_of(&source));
    assert!(reader.stop() && !reader.stop());
    assert!(!reader.is_of(&now));
}

/// What's before and after the window can be read too, but not a whole log.
#[test]
fn a_reader_can_go_on_past_the_window() {
    let all: Vec<Drawn> = (0..1000).map(|n| drawn(n * 10, 0, "a line")).collect();
    let (parts, chosen) = lines(&all, 500..530, 0.0, |n, _| {
        (area(0.0, n as f32, 1.0, 1.0), None)
    });
    let lines = &parts[0].lines;
    assert_eq!(lines.len(), 30 + 2 * MORE);
    assert_eq!(lines.iter().filter(|l| l.area.is_some()).count(), 30);
    assert_eq!(chosen.unwrap().0, ((5000, 0), 0), "where the window begins");
    // With lines as long as these there are fewer.
    assert_eq!(with_more(10..20, 1000, |_| 5000), 7..23);
    assert_eq!(with_more(10..20, 20, |_| 1 << 20), 10..20);
    assert_eq!(with_more(1..2, 3, |_| 1), 0..3);
}

/// The frame after so many lines.
fn scrolled(by: usize) -> Spoken {
    let all: Vec<Drawn> = (0..100).map(|n| drawn(n * 10, 0, "a line")).collect();
    let place = |n: usize, _: &Drawn| (area(0.0, n as f32, 1.0, 1.0), None);
    let (parts, chosen) = lines(&all, by..by + 10, 0.0, place);
    Spoken {
        of: of("a.txt", 1),
        parts,
        chosen,
        ..Spoken::default()
    }
}

/// A reader that has gone somewhere by itself stays there, also while it scrolls. When somebody else scrolls, it's at the top again.
#[test]
fn a_reader_keeps_its_own_place_until_somebody_scrolls() {
    let mut reader = Reader::default();
    let at = |r: &Reader| r.now().unwrap().chosen.unwrap().1;
    reader.has(Some(scrolled(0)));
    assert_eq!(at(&reader), ((0, 0), 0));
    reader.goes(((40, 0), 2));
    reader.has(Some(scrolled(0)));
    assert_eq!(at(&reader), ((40, 0), 2));
    reader.scrolls();
    reader.has(Some(scrolled(30)));
    assert_eq!(
        at(&reader),
        ((40, 0), 2),
        "though it's above the window now"
    );
    reader.has(Some(scrolled(30)));
    assert_eq!(at(&reader), ((40, 0), 2));
    reader.has(Some(scrolled(31)));
    assert_eq!(at(&reader), ((310, 0), 0), "somebody has pressed Down");
    // Reading on past the window without ever having gone anywhere.
    reader.scrolls();
    reader.has(Some(scrolled(40)));
    assert_eq!(at(&reader), ((310, 0), 0));
    // It wanted to scroll to where the window is already. Whoever presses Down after that takes it along.
    let (t, ms) = (Instant::now(), Duration::from_millis);
    assert!(reader.is_due(true, t).unwrap());
    reader.scrolls();
    assert!(reader.is_due(false, t + ms(200)).unwrap());
    reader.has(Some(scrolled(40)));
    reader.has(Some(scrolled(41)));
    assert_eq!(at(&reader), ((410, 0), 0));
    // From a word that was selected, such as one that was found.
    let found = Some((((420, 0), 0), ((420, 0), 4)));
    reader.has(Some(Spoken {
        chosen: found,
        ..scrolled(40)
    }));
    assert_eq!(at(&reader), ((420, 0), 4));
    reader.goes(((430, 0), 0));
    reader.has(Some(scrolled(40)));
    assert_eq!(at(&reader), ((430, 0), 0), "not back at the top");
    let other = Spoken {
        of: of("b.txt", 2),
        ..scrolled(40)
    };
    reader.has(Some(other));
    assert_eq!(at(&reader), ((400, 0), 0), "another file");
}

/// The next page of a book begins with the first line, too. Narrator said nothing after Page Down, as it was at the first line before.
#[test]
fn a_reader_hears_that_a_page_is_turned() {
    let on = |page| Spoken {
        of: Of {
            page,
            ..of("a.epub", 1)
        },
        ..scrolled(0)
    };
    let (one, two) = (on(1), on(2));
    let (from, _) = one.chosen.unwrap();
    assert_eq!(two.chosen.unwrap().0, from);
    assert_ne!(one.position(from), two.position(from));
    assert_eq!(one.id(), two.id(), "it's still the same book");
    // Where the reader was on the last page is nowhere on this one, though a line there is counted the same.
    let mut reader = Reader::default();
    reader.has(Some(one));
    reader.goes(((40, 0), 2));
    reader.has(Some(two));
    assert_eq!(reader.now().unwrap().chosen.unwrap().1, from);
    // And what it asks of the last page isn't done on this one.
    let first = on(1).position(from).unwrap().node;
    let press = ActionRequest {
        action: Action::ScrollIntoView,
        target: first,
        data: None,
    };
    assert_eq!(on(1).asked(&press), Some(Asked::Show(from.0)));
    assert_eq!(on(2).asked(&press), None);
}

/// For a moment both pages are there, one after the other, so that a reader can tell where it was. Then only the new one is.
#[test]
fn the_last_page_stays_for_a_moment() {
    let on = |page| {
        let mut spoken = page_with_link();
        spoken.of.page = page;
        spoken.parts[0].lines[0].text = format!("Page {page}");
        spoken.chosen = Some((((0, 0), 0), ((0, 0), 0)));
        spoken
    };
    let words = |reader: &Reader| {
        let now = reader.now().unwrap();
        let tree = Tree::new(tree_of(now), true);
        let all = tree.state().node_by_id(id(now.id())).unwrap();
        // The place is in the new page.
        let at = all.text_selection().unwrap();
        (line_at(at.start()), all.document_range().text())
    };
    let (t, ms) = (Instant::now(), Duration::from_millis);
    let mut reader = Reader::default();
    assert_eq!(reader.is_due(true, t), Ok(true));
    reader.has(Some(on(1)));
    assert_eq!(reader.is_due(true, t + ms(500)), Ok(true));
    reader.has(Some(on(2)));
    let rest = "See the plan first.\n";
    assert_eq!(
        words(&reader),
        ("Page 2".into(), format!("Page 1\n{rest}Page 2\n{rest}"))
    );
    let link = |page: &Spoken| ActionRequest {
        action: Action::Default,
        target: NodeId(page.id_around(&page.parts[1].lines[1]).value()),
        data: None,
    };
    let now = reader.now().unwrap();
    assert_eq!(now.asked(&link(&on(1))), None, "that page is gone");
    assert_eq!(now.asked(&link(&on(2))), Some(Asked::Follow(3)));
    // Somebody scrolls meanwhile.
    assert_eq!(reader.is_due(true, t + ms(1000)), Ok(true));
    reader.has(Some(on(2)));
    assert!(reader.now().unwrap().left.is_some());
    // Nobody does anything any more, and it goes by itself.
    let over = t + ms(500) + STAYS;
    assert_eq!(reader.is_due(false, t + ms(1100)), Err(over));
    assert_eq!(reader.is_due(false, over), Ok(true));
    assert!(reader.has(Some(on(2))));
    assert_eq!(words(&reader).1, format!("Page 2\n{rest}"));
    assert_eq!(reader.is_due(false, over + ms(500)), Ok(false));
    // Two pages quickly one after the other: only the last one stays. And nothing does of another file.
    for (page, at) in [(3, 1000), (4, 1200)] {
        assert_eq!(reader.is_due(true, over + ms(at)), Ok(true));
        reader.has(Some(on(page)));
    }
    assert_eq!(words(&reader).1, format!("Page 3\n{rest}Page 4\n{rest}"));
    assert_eq!(reader.is_due(true, over + ms(1400)), Ok(true));
    reader.has(Some(scrolled(0)));
    assert!(reader.now().unwrap().left.is_none());
}

/// A reader draws a frame around what it reads, and that has to stay in the window when a line goes on past its edge.
#[test]
fn a_long_line_ends_at_the_edge_for_a_reader() {
    let mut frame = Frame::default();
    frame.lines.push(drawn(0, 0, &"word ".repeat(40)));
    let mut spoken = spoken(&frame);
    spoken.page = Some(Rect::from_min_size(pos2(120.0, 5.0), vec2(675.0, 600.0)));
    let tree = Tree::new(tree_of(&spoken), true);
    let state = tree.state();
    let all = state.node_by_id(id(spoken.id())).unwrap();
    let whole = all.document_range();
    assert_eq!(whole.text().trim_end().len(), 199, "all of it can be read");
    let boxes = whole.bounding_boxes();
    assert_eq!(boxes.len(), 1);
    let (left, right) = (boxes[0].x0, boxes[0].x1);
    assert!(left == 120.0 && right == 795.0, "{left} to {right}");
    assert_eq!((boxes[0].y0, boxes[0].y1), (5.0, 20.0));
    // The third letter is the first one that can be seen.
    let there = all.text_position_at_point(Point::new(121.0, 10.0));
    let mut letter = there.to_degenerate_range();
    letter.set_end(there.forward_to_character_end());
    assert_eq!(letter.text(), "r");
}

#[test]
#[ignore = "it measures"]
fn how_long_a_reader_takes() {
    let text = "    let words = line.split(' ').map(|w| w.len()).sum::<usize>();   // what's left of it, in all";
    let all: Vec<Drawn> = (0..300).map(|n| drawn(n * 100, 0, text)).collect();
    let place = |n: usize, l: &Drawn| {
        let places = (0..l.text.len()).map(|n| (n as f32 * 10.0, 10.0));
        (
            area(0.0, n as f32 * 20.0, 950.0, 20.0),
            Some(places.collect()),
        )
    };
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut took = Vec::new();
    for _ in 0..50 {
        let begin = Instant::now();
        let (parts, chosen) = lines(&all, 120..170, 0.0, place);
        let spoken = Spoken {
            of: of("notes.txt", 1),
            page: None,
            parts,
            chosen,
            left: None,
        };
        let made = begin.elapsed();
        let _ = ctx.run(egui::RawInput::default(), |ctx| spoken.add(ctx));
        took.push((begin.elapsed(), made));
    }
    took.sort();
    let of = |n: usize| took[n * took.len() / 100];
    println!(
        "all, and making it: p50 {:?}, p95 {:?}, p99 {:?}",
        of(50),
        of(95),
        of(99)
    );
}
