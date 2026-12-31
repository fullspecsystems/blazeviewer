use super::*;

const TALL: egui::Vec2 = egui::vec2(900.0, 900.0);

/// The strip in a window without a screen.
struct Window {
    ctx: egui::Context,
    core: AppCore,
    strip: ThumbStripState,
    size: egui::Vec2,
    width: f32,
}

impl Window {
    fn new(core: AppCore, size: egui::Vec2, width: f32) -> Self {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        let strip = ThumbStripState::default();
        let mut window = Self {
            ctx,
            core,
            strip,
            size,
            width,
        };
        for _ in 0..3 {
            window.draw(Vec::new());
        }
        window
    }

    fn draw(&mut self, events: Vec<egui::Event>) -> Vec<PanelAction> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            events,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let (core, strip, width) = (&self.core, &mut self.strip, self.width);
        let _ = self.ctx.run(raw, |ctx| {
            thumbs_panel(
                ctx,
                core,
                strip,
                true,
                235,
                (0.0, 0.0),
                width,
                1.0,
                None,
                &mut actions,
            );
        });
        let layout = |a: &PanelAction| {
            !matches!(
                a,
                PanelAction::PaneResizeZone(_) | PanelAction::ThumbViewport { .. }
            )
        };
        actions.retain(layout);
        actions
    }

    /// Click and take over what that asks for, as the shell does.
    fn click(&mut self, x: f32, y: f32) -> Vec<PanelAction> {
        let pos = egui::pos2(x, y);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut actions = self.draw(vec![egui::Event::PointerMoved(pos)]);
        actions.extend(self.draw(vec![button(true)]));
        actions.extend(self.draw(vec![button(false)]));
        for action in &actions {
            match action {
                PanelAction::ThumbSelect(i) => self.core.click_selected(*i, false),
                PanelAction::ShowOnlySelected(only) => self.core.show_only_selected(*only),
                PanelAction::DispatchAction(Action::DeselectAll) => self.core.deselect_all(),
                _ => {}
            }
        }
        for _ in 0..2 {
            actions.extend(self.draw(Vec::new()));
        }
        actions
    }

    fn cell_height(&self) -> f32 {
        let box_w = self.width - 2.0 * STRIP_PAD - 2.0 * CELL_INNER_PAD;
        (box_w * 2.0 / 3.0).round() + CELL_INNER_PAD + LABEL_HEIGHT + 2.0 * LABEL_GAP + CELL_GAP
    }

    /// Where the first thumbnail starts. The strip is at its top.
    fn strip_top(&self) -> f32 {
        // These photos have no path bar: their folder isn't a full path.
        EDGE + HEADER_H + 1.0 + FILTER_H + 1.0
    }

    /// The circle of the `cell`th thumbnail from the top.
    fn circle(&self, cell: f32) -> (f32, f32) {
        let top = self.strip_top() + cell * self.cell_height();
        (EDGE + self.width - STRIP_PAD - 16.0, top + 16.0)
    }

    fn filter(&self, right: bool) -> (f32, f32) {
        let x = if right { 0.75 } else { 0.25 };
        (
            EDGE + self.width * x,
            self.strip_top() - 1.0 - FILTER_H / 2.0,
        )
    }
}

/// The first photo is on screen, so the strip is at its top.
fn window(some: bool, size: egui::Vec2, width: f32) -> Window {
    let mut core = sample(some, false);
    core.playlist.jump_to(0);
    Window::new(core, size, width)
}

#[test]
fn the_circle_selects_and_the_rest_of_the_cell_goes_to_the_photo() {
    let mut w = window(false, TALL, TREE_WIDTH);
    let (x, y) = w.circle(1.0);
    let done = w.click(x, y);
    assert!(
        matches!(done[..], [PanelAction::ThumbSelect(1)]),
        "{}",
        done.len()
    );
    assert_eq!(*w.core.selection.items(), [1]);
    let done = w.click(x - 100.0, y + 40.0);
    assert!(
        matches!(done[..], [PanelAction::ThumbClick(1)]),
        "{}",
        done.len()
    );
    // Its foot has come up. The thumbnails haven't moved.
    let done = w.click(x, y);
    assert!(
        matches!(done[..], [PanelAction::ThumbSelect(1)]),
        "{}",
        done.len()
    );
    assert!(w.core.selection.is_empty());
}

#[test]
fn the_selected_view_has_only_those_and_acts_on_the_right_ones() {
    let mut w = window(true, TALL, TREE_WIDTH); // 1, 2 and 5
    let (x, y) = w.filter(true);
    let done = w.click(x, y);
    assert!(
        matches!(done[..], [PanelAction::ShowOnlySelected(true)]),
        "{}",
        done.len()
    );
    let (x, y) = w.circle(2.0);
    let done = w.click(x - 100.0, y + 40.0);
    assert!(
        matches!(done[..], [PanelAction::ThumbClick(5)]),
        "{}",
        done.len()
    );
    let (x, y) = w.circle(0.0);
    let done = w.click(x, y);
    // The strip gets shorter by itself then, which isn't someone scrolling.
    assert!(
        matches!(done[..], [PanelAction::ThumbSelect(1)]),
        "{}",
        done.len()
    );
    assert_eq!(*w.core.selection.items(), [2, 5]);
    let (x, y) = w.filter(false);
    w.click(x, y);
    assert!(!w.core.selection.only);
}

/// Every layout of the foot has its buttons where they're drawn, and inside the panel.
#[test]
fn the_foot_deselects_and_trashes() {
    let low = egui::vec2(900.0, 420.0);
    for (size, width) in [
        (TALL, TREE_WIDTH),
        (TALL, PANE_WIDTH_MIN),
        (TALL, 170.0),
        (low, TREE_WIDTH),
        (low, PANE_WIDTH_MIN),
    ] {
        let mut w = window(true, size, width);
        let mut foot = Foot::Wide;
        let _ = w.ctx.run(egui::RawInput::default(), |ctx| {
            egui::Area::new(egui::Id::new("foot")).show(ctx, |ui| {
                foot = Foot::new(ui, width, size.y - 2.0 * EDGE);
            });
        });
        assert_eq!(foot == Foot::OneLine, size == low);
        assert!(width > 200.0 || foot == Foot::Narrow);
        w.draw(Vec::new());
        let trash = |w: &mut Window| {
            let bottom = w.size.y - EDGE;
            let right = EDGE + w.width - PAD;
            match foot {
                Foot::OneLine => w.click(right - 24.0 - GAP - 18.0, bottom - PAD - 15.0),
                _ => w.click(right - 30.0, bottom - PAD - 15.0),
            }
        };
        let deselect = |w: &mut Window| {
            let bottom = w.size.y - EDGE;
            let right = EDGE + w.width - PAD;
            let up = match foot {
                Foot::OneLine => 15.0,
                Foot::Narrow => 46.0 + GAP + HEAD_H / 2.0,
                Foot::Wide => BUTTON_H + GAP + HEAD_H / 2.0,
            };
            w.click(right - 12.0, bottom - PAD - up)
        };
        let done = trash(&mut w);
        let trashed = PanelAction::DispatchAction(Action::DeleteSelected);
        assert!(
            matches!((&done[..], &trashed), ([PanelAction::DispatchAction(a)], PanelAction::DispatchAction(b)) if a == b),
            "{size:?} {width} {}",
            done.len()
        );
        deselect(&mut w);
        assert!(w.core.selection.is_empty(), "{size:?} {width}");
    }
}

/// The count in the corner of a window 900 points wide, and what clicking it at `x` from the right asks
/// for. The pointer comes to rest there first. `selected`: the photo itself is.
fn count_clicked(count: &Count, selected: bool, x: f32) -> Vec<Action> {
    let ctx = egui::Context::default();
    blaze_ui::install_fonts(&ctx);
    let p = Palette::new(true);
    let pos = egui::pos2(TALL.x - EDGE - x, EDGE + 13.0);
    let mut actions = Vec::new();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let moved = egui::Event::PointerMoved(pos);
    for events in [
        vec![],
        vec![moved],
        vec![],
        vec![button(true)],
        vec![button(false)],
    ] {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, TALL)),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            let at = (ctx.screen_rect(), 0.0);
            selection::corner(ctx, &p, 235, at, selected, Some(count), &mut actions);
        });
    }
    let asked = |a: &PanelAction| match a {
        PanelAction::DispatchAction(action) => Some(*action),
        PanelAction::PointAtCount(_) => None,
        _ => panic!("nothing else"),
    };
    actions.iter().filter_map(asked).collect()
}

#[test]
fn the_count_leads_to_whats_selected_and_its_x_deselects() {
    let mut core = sample(true, false);
    let count = Count::snapshot(&core).unwrap();
    assert!(count.words.ends_with("photos"));
    for selected in [true, false] {
        // The number leads to them, and the circle is this photo's. Both are where they were before the
        // pointer came.
        for x in [3.0, 10.0, 22.0] {
            let asked = count_clicked(&count, selected, x);
            assert_eq!(asked, [Action::ShowSelected], "at {x}");
        }
        for x in [32.0, 40.0, 50.0] {
            let asked = count_clicked(&count, selected, x);
            assert_eq!(asked, [Action::ToggleSelected], "at {x}");
        }
        // The X only comes up beyond where that ends. Nobody hits it by coming straight from the photo:
        // the pointer has to be on the pill first.
        assert!(count_clicked(&count, selected, 75.0).is_empty());
    }
    // The last one was taken out: there's nothing to show, and the circle still works.
    let none = Count {
        number: "0".into(),
        none: true,
        ..count.clone()
    };
    assert!(count_clicked(&none, false, 10.0).is_empty());
    assert_eq!(count_clicked(&none, false, 40.0), [Action::ToggleSelected]);
    core.show_only_selected(true);
    core.deselect_all();
    assert!(Count::snapshot(&core).is_none());
}

/// One move onto the count, then the pointer stays still: the label still comes up. The window draws
/// only when egui asks it to, as the shell does, and Armin's ARM64 run found it asleep with no label
/// until the next pixel of movement.
#[test]
fn the_label_comes_up_when_the_pointer_rests_after_one_move() {
    let count = Count::snapshot(&sample(true, false)).unwrap();
    let ctx = egui::Context::default();
    blaze_ui::install_fonts(&ctx);
    let p = Palette::new(true);
    let pos = egui::pos2(TALL.x - EDGE - 10.0, EDGE + 13.0);
    fn has_label(shape: &egui::Shape, labels: &[String]) -> bool {
        match shape {
            egui::Shape::Text(t) => labels.iter().any(|l| l == t.galley.text()),
            egui::Shape::Vec(v) => v.iter().any(|s| has_label(s, labels)),
            _ => false,
        }
    }
    let mut time = 0.0;
    let mut actions = Vec::new();
    // A frame with the pointer away, then the move that brings it, then only what egui asks for.
    for (frame, events) in [vec![], vec![egui::Event::PointerMoved(pos)]]
        .into_iter()
        .chain(std::iter::repeat_with(Vec::new))
        .enumerate()
        .take(40)
    {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, TALL)),
            time: Some(time),
            events,
            ..Default::default()
        };
        let out = ctx.run(raw, |ctx| {
            selection::corner(
                ctx,
                &p,
                235,
                (ctx.screen_rect(), 0.0),
                false,
                Some(&count),
                &mut actions,
            );
        });
        if out
            .shapes
            .iter()
            .any(|c| has_label(&c.shape, &count.labels))
        {
            assert!(time >= LABEL_AFTER, "not before it has rested ({time}s)");
            return;
        }
        let delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        if frame == 0 {
            time += 1.0;
            continue;
        }
        assert!(
            delay < std::time::Duration::MAX,
            "asleep at {time}s with no label (frame {frame})"
        );
        time += delay.as_secs_f64().max(1.0 / 120.0);
    }
    panic!("no label after 40 frames");
}

#[test]
fn the_x_is_on_the_left() {
    let count = Count::snapshot(&sample(true, false)).unwrap();
    let ctx = egui::Context::default();
    blaze_ui::install_fonts(&ctx);
    let p = Palette::new(false);
    let mut actions = Vec::new();
    let mut go = |x: f32, events: &[bool]| {
        let pos = egui::pos2(TALL.x - EDGE - x, EDGE + 13.0);
        let mut events: Vec<_> = events
            .iter()
            .map(|&pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            })
            .collect();
        events.insert(0, egui::Event::PointerMoved(pos));
        for event in events {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, TALL)),
                events: vec![event],
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                let at = (ctx.screen_rect(), 0.0);
                selection::corner(ctx, &p, 235, at, false, Some(&count), &mut actions);
            });
        }
    };
    go(10.0, &[]);
    go(10.0, &[]);
    // Along the pill to its left end, as a hand would go.
    let ends = (20..200)
        .map(|x| x as f32)
        .take_while(|&x| {
            go(x, &[]);
            selection::pointed(&ctx)
        })
        .last()
        .unwrap();
    go(20.0, &[]);
    go(20.0, &[]);
    go(ends - 6.0, &[]);
    go(ends - 6.0, &[true, false]);
    assert!(ends > 70.0, "it stays open all the way: {ends}");
    let asked = actions.iter().filter_map(|a| match a {
        PanelAction::DispatchAction(action) => Some(*action),
        _ => None,
    });
    assert_eq!(asked.collect::<Vec<_>>(), [Action::DeselectAll]);
}

/// Every checked file is in another folder (Rowan, #414): the foot stays, says so, and its commands are about them.
#[test]
fn the_foot_stays_when_all_checked_files_are_in_another_folder() {
    // Three, and one alone (Armin: with a single checked file elsewhere the strip had no trash button).
    for checked in [&[1, 2, 5][..], &[2][..]] {
        foot_with_checks_elsewhere(checked);
    }
}

fn foot_with_checks_elsewhere(checked: &[usize]) {
    // Checks go along from folder to folder for files on a disk, which have whole paths. Nothing is read.
    let root = std::env::temp_dir().join("blaze-foot-elsewhere");
    let deck = |folder: &str, name: &str, n: usize| {
        let names = (1..=n).map(|i| root.join(folder).join(format!("{name} {i}.jpg")));
        std::sync::Arc::new(blaze_source::FsSource::new(names.collect()))
    };
    let mut core = AppCore::headless(blaze_app_core::Viewport {
        width: 1100,
        height: 900,
        scale_factor: 1.0,
    });
    core.rebuild_playlist(deck("Summer", "Puffin", 8), "Summer".into(), None, false, 1);
    for &item in checked {
        core.click_selected(item, false);
    }
    assert_eq!(core.checked_count(), checked.len());
    core.rebuild_playlist(deck("Winter", "Hare", 4), "Winter".into(), None, false, 1);
    core.playlist.jump_to(0);
    core.displayed_item = Some(0);
    assert!(
        core.selection.is_empty(),
        "nothing of this folder is checked"
    );
    assert_eq!(core.checked_count(), checked.len());
    let words = if checked.len() == 1 {
        "In another folder"
    } else {
        "In other folders"
    };
    assert_eq!(core.checked_elsewhere_words(), words);
    let mut w = Window::new(core, TALL, TREE_WIDTH);
    assert!(
        Foot::Wide.height(&w.core) > HEAD_H,
        "the foot has its commands"
    );
    let bottom = w.size.y - EDGE;
    let right = EDGE + w.width - PAD;
    let done = w.click(right - 30.0, bottom - PAD - 15.0);
    assert!(
        matches!(
            &done[..],
            [PanelAction::DispatchAction(Action::DeleteSelected)]
        ),
        "{} actions",
        done.len()
    );
}
