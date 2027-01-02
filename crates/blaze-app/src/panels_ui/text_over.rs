//! What's over the page of a text file (task #173): why there's no text on it, and the field to look for words.

use blaze_app_core::rename_signs;
use blaze_app_core::text_file::pattern::How;
use blaze_app_core::text_file::theme;
use blaze_ui::icon::Icon;
use blaze_ui::Palette;
use egui::accesskit::Role;
use egui::{Align2, FontFamily, FontId, RichText};

use super::transcript::{field_keys, named};
use super::PanelAction;

/// What's said where the text would be. It's on the page itself, as everywhere a page has nothing to show.
pub(super) fn trouble(
    ctx: &egui::Context,
    dark: bool,
    content: egui::Rect,
    (title, more): (&str, &str),
) {
    const WIDTH: f32 = 420.0;
    let page = theme::page(dark);
    let width = WIDTH.min(content.width() - 2.0 * super::EDGE).max(120.0);
    let family = |name: &str| FontFamily::Name(name.into());
    let fonts = [
        (title, FontId::new(17.0, family(blaze_ui::SEMIBOLD)), 0xFF),
        (more, FontId::new(13.0, FontFamily::Proportional), 0xB3),
    ];
    // Placed from its own size, so that the first frame is in the middle already.
    let high: f32 = ctx.fonts(|f| {
        let high = |(text, font, _): &(&str, FontId, u32)| {
            let text = text.to_string();
            f.layout(text, font.clone(), egui::Color32::WHITE, width)
                .size()
                .y
        };
        fonts.iter().map(high).sum()
    });
    let at = content.center() - egui::vec2(width, high + 6.0) / 2.0;
    egui::Area::new(egui::Id::new("blaze_text_trouble"))
        .order(egui::Order::Background)
        .interactable(false)
        .fixed_pos(at)
        .show(ctx, |ui| {
            if ui.is_sizing_pass() {
                // The first time egui only measures, and the page would be empty for a frame.
                ctx.request_discard("the size of what's said");
            }
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.vertical_centered(|ui| {
                for (text, font, strength) in fonts {
                    let colour = page.foreground & !0xFF | strength;
                    let text = RichText::new(text)
                        .font(font)
                        .color(crate::text_page::over(page.background, colour));
                    ui.add(egui::Label::new(text).selectable(false).wrap());
                }
            });
        });
}

/// The field for words to look for, as the shell has it.
#[derive(Clone, Debug, PartialEq)]
pub struct FindField {
    pub words: String,
    /// "3 of 41"
    pub said: String,
    /// There's something to go to.
    pub finds: bool,
    /// It has the keys.
    pub focused: bool,
    /// All that's typed gets selected.
    pub anew: bool,
    pub how: How,
    /// What's wrong with an expression that somebody is still typing.
    pub wrong: Option<&'static str>,
    /// Only a part of a book is looked through.
    pub part: bool,
}

/// How high the panel with the field is.
pub(super) const FIND_HEIGHT: f32 = blaze_ui::CONTROL_H + 2.0 * PAD;
/// While there's the field or the switch between a file's sides, the text begins this much lower.
pub const HEAD: f32 = super::EDGE / 2.0 + FIND_HEIGHT;

const FIELD: f32 = 190.0;
const SAID: f32 = 92.0;
const BUTTON: f32 = 24.0;
const PAD: f32 = 6.0;
const GAP: f32 = 4.0;
/// The buttons for how it looks.
const WAYS: f32 = 2.0 * (BUTTON + GAP);
/// What's beside the field's words.
const REST: f32 = SAID + 5.0 * BUTTON + 6.0 * GAP + 2.0 * PAD;

/// What gets how much of the width.
#[derive(Clone, Copy)]
struct Parts {
    field: f32,
    /// "3 of 41". Nothing where there's no room for it, as beside Browse and Details in a small window.
    said: f32,
    /// Whether the two buttons for how it looks have their place. What was chosen counts also without them.
    ways: bool,
    right: f32,
}

impl Parts {
    /// Between `left` and `right`, where the photo's edges or the panels beside it are.
    fn between(left: f32, right: f32) -> Parts {
        const LEAST: f32 = 80.0;
        let left = left + super::EDGE / 2.0;
        let room = right - left - LEAST;
        let (said, ways, rest) = if room >= REST {
            (SAID, true, REST)
        } else if room >= REST - SAID - GAP {
            (0.0, true, REST - SAID - GAP)
        } else {
            (0.0, false, REST - SAID - GAP - WAYS)
        };
        let field = (right - left - rest).clamp(LEAST, FIELD);
        // What's at the left is a window of its own on Windows, and would hide the words. A panel at the right only loses its edge.
        let right = right.max(left + field + rest);
        Parts {
            field,
            said,
            ways,
            right,
        }
    }

    fn left(&self) -> f32 {
        let said = if self.said > 0.0 { 0.0 } else { SAID + GAP };
        let ways = if self.ways { 0.0 } else { WAYS };
        self.right - REST + said + ways - self.field
    }
}

/// Where the panel begins.
pub(super) fn find_begins(left: f32, right: f32) -> f32 {
    Parts::between(left, right).left()
}

/// In the corner of the text, `right_top`, as on the Mac. It stays right of `left`.
pub(super) fn find(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    (left, mut right_top): (f32, egui::Pos2),
    field: &FindField,
    actions: &mut Vec<PanelAction>,
) {
    let parts = Parts::between(left, right_top.x);
    right_top.x = parts.right;
    let screen = ctx.screen_rect();
    let offset = right_top - screen.right_top();
    if let Some(wrong) = field.wrong {
        let below = offset + egui::vec2(0.0, FIND_HEIGHT + 4.0);
        whats_wrong(ctx, p, alpha, below, wrong);
    }
    super::sdf_panel(
        ctx,
        p,
        alpha,
        "blaze_text_find",
        Align2::RIGHT_TOP,
        offset,
        f32::INFINITY,
        10.0,
        egui::Margin::same(PAD),
        1.0,
        |ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            ui.horizontal(|ui| {
                let mut words = field.words.clone();
                let id = egui::Id::new("blaze_text_find_field");
                // An expression has the colours that it has in Advanced Rename.
                let signs = field.how.pattern;
                let hint = match field.part {
                    true => "Find in this part",
                    false => "Find",
                };
                let mut layouter = crate::rename_dialog::signs_layouter(p, move |t: &str| {
                    rename_signs::find(t, signs)
                });
                let edit = blaze_ui::text_field(ui, &mut words, hint)
                    .id(id)
                    .layouter(&mut layouter)
                    .desired_width(parts.field - blaze_ui::FIELD_MARGIN.sum().x);
                let mut shown = edit.show(ui);
                let r = &shown.response;
                named(ui, r.id, None, "Find in this text", None);
                if field.anew {
                    let all = egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(words.chars().count()),
                    );
                    shown.state.cursor.set_char_range(Some(all));
                    shown.state.store(ui.ctx(), r.id);
                }
                if r.changed() {
                    actions.push(PanelAction::TextFind(words));
                }
                let r = shown.response;
                if parts.ways {
                    ways(ui, p, field.how, actions);
                }
                let said = if parts.said > 0.0 {
                    let size = egui::vec2(parts.said, BUTTON);
                    let (place, said) = ui.allocate_exact_size(size, egui::Sense::hover());
                    let small = FontId::new(12.0, FontFamily::Proportional);
                    // Nothing new is found until the expression is finished.
                    let dim = if field.wrong.is_some() { 0.45 } else { 1.0 };
                    let colour = p.text_secondary.gamma_multiply(dim);
                    let text = super::galley(ui, &field.said, small, colour, SAID);
                    let left = place.right() - GAP - text.size().x;
                    super::paint_vtext(ui, left, place.center().y, &text);
                    said
                } else {
                    // A screen reader still gets it.
                    ui.interact(r.rect, ui.id().with("said"), egui::Sense::hover())
                };
                let said_aloud = field.wrong.unwrap_or(&field.said);
                named(ui, said.id, Some(Role::Label), said_aloud, None);
                say_aloud(ui.ctx(), said.id, field);
                for (icon, label, finds, action) in [
                    (
                        Icon::ChevronUp,
                        "Previous (Shift+F3)",
                        field.finds,
                        PanelAction::TextFindNext { back: true },
                    ),
                    (
                        Icon::ChevronDown,
                        "Next (F3)",
                        field.finds,
                        PanelAction::TextFindNext { back: false },
                    ),
                    (Icon::Xmark, "Close (Esc)", true, PanelAction::TextFindClose),
                ] {
                    let sense = if finds {
                        egui::Sense::click()
                    } else {
                        egui::Sense::hover()
                    };
                    let (rect, r) = ui.allocate_exact_size(egui::vec2(BUTTON, BUTTON), sense);
                    named(ui, r.id, Some(Role::Button), label, None);
                    if !finds {
                        ui.ctx().accesskit_node_builder(r.id, |b| b.set_disabled());
                    }
                    let tint = match (finds, r.hovered()) {
                        (false, _) => p.text_secondary.gamma_multiply(0.45),
                        (true, true) => p.text,
                        (true, false) => p.text_secondary,
                    };
                    let centre = rect.center();
                    let size = super::sq(centre.x, centre.y, 11.0);
                    blaze_ui::icon::paint_tinted(ui, size, icon, tint);
                    if r.on_hover_text(label).clicked() {
                        actions.push(action);
                    }
                }
                // A click on a button leaves the keys with the field, as on the Mac. egui takes them from it with every press beside it.
                let panel = ui.min_rect().expand(PAD);
                let pressed_here = ui.input(|i| {
                    i.pointer.any_pressed()
                        && i.pointer
                            .interact_pos()
                            .is_some_and(|at| panel.contains(at))
                });
                if field.focused && pressed_here && !r.has_focus() {
                    r.request_focus();
                }
                if field.anew {
                    // Whatever came before doesn't count any more.
                    r.request_focus();
                }
                if let Some(has) = field_keys(ui, &r, field.focused) {
                    actions.push(PanelAction::TextFindFocus(has));
                }
            });
        },
    );
}

/// What's wrong with the expression, below the field. A mistake that's only underlined says nothing, and a tooltip comes late (the owner, 2027-01-02).
fn whats_wrong(ctx: &egui::Context, p: &Palette, alpha: u8, below: egui::Vec2, wrong: &str) {
    super::sdf_panel(
        ctx,
        p,
        alpha,
        "blaze_text_find_wrong",
        Align2::RIGHT_TOP,
        below,
        f32::INFINITY,
        8.0,
        egui::Margin::symmetric(10.0, 5.0),
        1.0,
        |ui| {
            let text = egui::RichText::new(wrong).size(12.5).color(p.text);
            ui.add(egui::Label::new(text).selectable(false).extend());
        },
    );
}

/// The two ways of looking. One that's on has the accent's colour and a ground, as on the Mac.
fn ways(ui: &mut egui::Ui, p: &Palette, how: How, actions: &mut Vec<PanelAction>) {
    let (mut capitals, mut pattern) = (how, how);
    capitals.capitals ^= true;
    pattern.pattern ^= true;
    let ways = [
        (
            "Aa",
            "Match case",
            "A and a are different",
            how.capitals,
            capitals,
        ),
        (
            ".*",
            "Regular expression",
            "\\d+ finds any number",
            how.pattern,
            pattern,
        ),
    ];
    for (sign, label, such, on, turned) in ways {
        let size = egui::vec2(BUTTON, BUTTON);
        let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
        named(ui, r.id, Some(Role::Button), label, None);
        use egui::accesskit::Toggled;
        let toggled = if on { Toggled::True } else { Toggled::False };
        ui.ctx()
            .accesskit_node_builder(r.id, |b| b.set_toggled(toggled));
        if on {
            ui.painter()
                .rect_filled(rect, 5.0, p.accent.gamma_multiply(0.18));
        }
        let colour = match (on, r.hovered()) {
            (true, _) => p.accent,
            (false, true) => p.text,
            (false, false) => p.text_secondary,
        };
        let family = match sign {
            "Aa" => FontFamily::Proportional,
            _ => FontFamily::Monospace,
        };
        let text = super::galley(ui, sign, FontId::new(12.5, family), colour, BUTTON);
        let left = rect.center().x - text.size().x / 2.0;
        super::paint_vtext(ui, left, rect.center().y, &text);
        if r.on_hover_text(format!("{label}: {such}")).clicked() {
            actions.push(PanelAction::TextFindHow(turned));
        }
    }
}

/// Narrator says how many were found whenever that's something else. It waits until nobody types for a moment, and doesn't say each step of a
/// long search.
fn say_aloud(ctx: &egui::Context, label: egui::Id, field: &FindField) {
    const PAUSE: f64 = 0.4;
    if ctx.accesskit_node_builder(label, |_| ()).is_none() {
        return; // nobody listens
    }
    let now = ctx.input(|i| i.time);
    let since = ctx.data_mut(|d| {
        let typed: &mut (String, f64) = d.get_temp_mut_or_insert_with(label, Default::default);
        if typed.0 != field.words {
            *typed = (field.words.clone(), now);
        }
        typed.1
    });
    let rest = since + PAUSE - now;
    if rest > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(rest));
    } else if !field.said.ends_with('%') {
        let live = egui::accesskit::Live::Polite;
        ctx.accesskit_node_builder(label, |b| b.set_live(live));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As on the Mac: in the middle of the page from its first frame on, and a click goes through it.
    #[test]
    fn a_page_without_text_says_why() {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        let content = egui::Rect::from_min_max(egui::pos2(300., 60.), egui::pos2(1000., 700.));
        for dark in [true, false] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 700.),
                )),
                ..Default::default()
            };
            let said = ("This isn't a text file", "Something else is in it.");
            let out = ctx.run(input, |ctx| trouble(ctx, dark, content, said));
            let drawn: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some((t.galley.text(), t.visual_bounding_rect())),
                    _ => None,
                })
                .collect();
            assert_eq!(
                [drawn[0].0, drawn[1].0],
                [said.0, said.1],
                "each once, in this order"
            );
            let both = drawn[0].1.union(drawn[1].1);
            let off = both.center() - content.center();
            assert!(off.length() < 3.0, "off by {off:?}");
            assert!(ctx
                .layer_id_at(content.center())
                .is_none_or(|l| l.order == egui::Order::Background));
        }
    }

    /// The two buttons: each press turns one of them, and the field's words stay.
    #[test]
    fn the_two_ways_of_looking_are_pressed() {
        let on = How {
            capitals: true,
            pattern: false,
        };
        for how in [How::default(), on] {
            let field = FindField {
                words: "a(b".into(),
                said: "3 of 41".into(),
                finds: true,
                focused: false,
                anew: false,
                how,
                wrong: None,
                part: false,
            };
            let parts = Parts::between(0., 1000. - 12.);
            let first = parts.right - PAD - 3. * (BUTTON + GAP) - SAID - GAP - 2. * (BUTTON + GAP);
            let mut heard = Vec::new();
            for n in 0..2 {
                let at = egui::pos2(
                    first + GAP + BUTTON / 2. + n as f32 * (BUTTON + GAP),
                    72. + FIND_HEIGHT / 2.,
                );
                let button = |pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                let moved = egui::Event::PointerMoved(at);
                let frames = vec![vec![], vec![moved], vec![button(true)], vec![button(false)]];
                heard.extend(run_find(&field, 1000., frames).1);
            }
            let hows = heard.iter().filter_map(|a| match a {
                PanelAction::TextFindHow(how) => Some((how.capitals, how.pattern)),
                _ => None,
            });
            let hows: Vec<_> = hows.collect();
            assert_eq!(hows, [(!how.capitals, false), (how.capitals, true)]);
        }
    }

    /// Runs the field through a frame for each batch of events.
    fn run_find(
        field: &FindField,
        wide: f32,
        frames: Vec<Vec<egui::Event>>,
    ) -> (egui::Context, Vec<PanelAction>) {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.0);
        blaze_ui::install_fonts(&ctx);
        let photo = egui::Rect::from_min_max(egui::pos2(0., 60.), egui::pos2(wide, 700.));
        let mut actions = Vec::new();
        for events in frames {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_max(egui::Pos2::ZERO, photo.max)),
                events,
                ..Default::default()
            };
            let corner = egui::pos2(photo.right() - 12., photo.top() + 12.);
            let p = Palette::new(true);
            let _ = ctx.run(input, |ctx| {
                find(ctx, &p, 230, (photo.left(), corner), field, &mut actions)
            });
        }
        (ctx, actions)
    }

    /// The text begins below it, and the switch between a file's sides is beside it.
    #[test]
    fn the_field_has_the_room_that_is_kept_for_it() {
        let field = FindField {
            words: "corner".into(),
            said: "3 of 41".into(),
            finds: true,
            focused: false,
            anew: false,
            how: How::default(),
            wrong: None,
            part: false,
        };
        for wide in [1000., 420., 280., 219., 200.] {
            let (ctx, _) = run_find(&field, wide, vec![vec![], vec![]]);
            let found = ctx.memory(|m| m.area_rect(egui::Id::new("blaze_text_find")));
            let found = found.expect("it's there");
            let photo = egui::Rect::from_min_max(egui::pos2(0., 60.), egui::pos2(wide, 700.));
            assert!((found.height() - FIND_HEIGHT).abs() < 0.6, "{found:?}");
            let begins = find_begins(photo.left(), photo.right() - 12.);
            assert!((found.left() - begins).abs() < 1.5, "{found:?}, {begins}");
            assert!(found.bottom() <= photo.top() + HEAD + 0.6, "{found:?}");
            assert!(
                found.left() >= 11.,
                "{wide}: beside what's at the left, {found:?}"
            );
        }
    }

    /// Ctrl+F and what's typed after it. The app draws the field up to three times before it lets a key through
    /// (`App::panels_catch_up`), since egui shows a new window only from its second frame on. So it must have the keys by then,
    /// with everything in it selected, also when it was open before and had the keys as it closed.
    #[test]
    fn the_field_is_ready_for_what_is_typed_after_ctrl_f() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.0);
        blaze_ui::install_fonts(&ctx);
        let frame = |field: Option<&FindField>, typed: &[&str]| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 700.),
                )),
                events: typed.iter().map(|&t| egui::Event::Text(t.into())).collect(),
                ..Default::default()
            };
            let mut actions = Vec::new();
            let _ = ctx.run(input, |ctx| {
                if let Some(field) = field {
                    let at = (0., egui::pos2(988., 72.));
                    find(ctx, &Palette::new(true), 230, at, field, &mut actions);
                }
            });
            actions
        };
        let mut field = FindField {
            words: "two".into(),
            said: "1 of 3".into(),
            finds: true,
            focused: true,
            anew: true,
            how: How::default(),
            wrong: None,
            part: false,
        };
        for again in [false, true] {
            for n in 0..3 {
                field.anew = n == 0;
                assert!(frame(Some(&field), &[]).is_empty(), "{n}, again: {again}");
            }
            let heard = frame(Some(&field), &["m", "a"]);
            assert!(
                matches!(&heard[..], [PanelAction::TextFind(words)] if words == "ma"),
                "again: {again}"
            );
            // It closes, and another frame is drawn without it.
            assert!(frame(None, &[]).is_empty());
        }
    }

    /// Edit > Select All and Copy, chosen with the mouse while somebody types in the field, are about its words and not about the
    /// page (Codex, 2027-01-01).
    #[test]
    fn the_edit_menu_is_about_the_field_while_it_has_the_keys() {
        use crate::search_keys::for_a_field;
        use blaze_app_core::action::Action;
        let field = FindField {
            words: "two".into(),
            said: "1 of 3".into(),
            finds: true,
            focused: true,
            anew: false,
            how: How::default(),
            wrong: None,
            part: false,
        };
        let all = for_a_field(Action::SelectAll).expect("it's the field's");
        let copy = for_a_field(Action::Copy).expect("it's the field's");
        assert!(
            for_a_field(Action::Undo).is_none(),
            "it names what it undoes"
        );
        let typed = vec![egui::Event::Text("x".into())];
        let (_, actions) = run_find(
            &field,
            1000.,
            vec![vec![], vec![], vec![all.clone()], typed],
        );
        let heard = |a: &PanelAction| matches!(a, PanelAction::TextFind(words) if words == "x");
        assert!(
            actions.iter().any(heard),
            "what's typed takes the place of all"
        );
        let (ctx, _) = run_find(&field, 1000., vec![vec![], vec![], vec![all]]);
        let input = egui::RawInput {
            screen_rect: Some(ctx.screen_rect()),
            events: vec![copy],
            ..Default::default()
        };
        let at = (0., egui::pos2(988., 72.));
        let out = ctx.run(input, |ctx| {
            find(ctx, &Palette::new(true), 230, at, &field, &mut Vec::new())
        });
        assert_eq!(out.platform_output.copied_text, "two");
    }

    #[test]
    fn what_is_typed_and_clicked_in_the_field_is_heard() {
        let field = FindField {
            words: "two".into(),
            said: "1 of 3".into(),
            finds: true,
            focused: true,
            anew: true,
            how: How::default(),
            wrong: None,
            part: false,
        };
        // Everything in it is selected, so what's typed takes its place.
        let typed = vec![vec![], vec![], vec![egui::Event::Text("x".into())]];
        let (ctx, actions) = run_find(&field, 1000., typed);
        let heard = |a: &PanelAction| matches!(a, PanelAction::TextFind(words) if words == "x");
        assert!(actions.iter().any(heard));
        let area = |ctx: &egui::Context| {
            ctx.memory(|m| m.area_rect(egui::Id::new("blaze_text_find")))
                .unwrap()
        };
        let place = area(&ctx);
        assert!((place.right() - 988.).abs() < 2. && (place.top() - 72.).abs() < 2.);
        // The three buttons, from the right.
        let click = |x: f32, finds: bool| {
            let pos = egui::pos2(x, place.center().y);
            let button = |pressed| {
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }]
            };
            let field = FindField {
                finds,
                anew: false,
                how: How::default(),
                wrong: None,
                part: false,
                ..field.clone()
            };
            let moved = vec![egui::Event::PointerMoved(pos)];
            run_find(
                &field,
                1000.,
                vec![vec![], vec![], moved, button(true), button(false)],
            )
            .1
        };
        let right = place.right() - 18.;
        assert!(matches!(
            click(right, false)[..],
            [PanelAction::TextFindClose]
        ));
        for (x, goes_back) in [(right - 28., false), (right - 56., true)] {
            let heard = click(x, true);
            assert!(matches!(heard[..], [PanelAction::TextFindNext { back }] if back == goes_back));
            assert!(click(x, false).is_empty(), "nothing to go to");
        }
        // A click beside it gives the keys back to the text.
        let pos = egui::pos2(200., 500.);
        let beside = |pressed| {
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }]
        };
        // Unless they're the field's again by now, as Ctrl+F came before the click was drawn. Esc would have closed Blaze otherwise.
        for (anew, leaves) in [(false, true), (true, false)] {
            let field = FindField {
                anew,
                ..field.clone()
            };
            let (_, heard) = run_find(&field, 1000., vec![vec![], vec![], beside(true)]);
            let left = matches!(heard[..], [PanelAction::TextFindFocus(false)]);
            assert_eq!((left, heard.is_empty()), (leaves, !leaves), "{anew}");
        }
        // In a narrow window it's still all there.
        let (ctx, _) = run_find(&field, 360., vec![vec![], vec![]]);
        assert!(area(&ctx).left() > 0.0, "{:?}", area(&ctx));
    }

    /// Somebody who can't see the count hears it: Narrator reads a live label whenever its words change. Not after each letter, and not each
    /// step of a long search.
    #[test]
    fn how_many_were_found_is_said_aloud() {
        use egui::accesskit::Live;
        let live = |said: &str, after: f64| {
            let ctx = egui::Context::default();
            blaze_ui::install_fonts(&ctx);
            ctx.enable_accesskit();
            let field = FindField {
                words: "two".into(),
                said: said.into(),
                finds: true,
                focused: true,
                anew: false,
                how: How::default(),
                wrong: None,
                part: false,
            };
            let photo = egui::Rect::from_min_max(egui::pos2(0., 60.), egui::pos2(1000., 700.));
            let mut update = None;
            for time in [0.0, 0.1, 0.1 + after] {
                let input = egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_max(egui::Pos2::ZERO, photo.max)),
                    ..Default::default()
                };
                let (p, corner) = (Palette::new(true), egui::pos2(988., 72.));
                let out = ctx.run(input, |ctx| {
                    find(
                        ctx,
                        &p,
                        230,
                        (photo.left(), corner),
                        &field,
                        &mut Vec::new(),
                    )
                });
                update = out.platform_output.accesskit_update.or(update);
            }
            let nodes = update.unwrap().nodes;
            let label = nodes.iter().find(|(_, n)| n.name() == Some(said));
            label.unwrap().1.live()
        };
        assert_eq!(live("3 of 41", 0.1), None, "somebody still types");
        assert_eq!(live("3 of 41", 0.5), Some(Live::Polite));
        assert_eq!(live("41%", 0.5), None);
    }
}
