//! What's over the page of a text file (task #173): why there's no text on it, and the field to look for words.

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
}

/// In the corner of the text, `right_top`, as on the Mac.
pub(super) fn find(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    (photo, right_top): (egui::Rect, egui::Pos2),
    field: &FindField,
    actions: &mut Vec<PanelAction>,
) {
    const FIELD: f32 = 190.0;
    const SAID: f32 = 74.0;
    const BUTTON: f32 = 24.0;
    const PAD: f32 = 6.0;
    const GAP: f32 = 4.0;
    let rest = SAID + 3.0 * BUTTON + 4.0 * GAP + 2.0 * PAD;
    let wide = FIELD
        .min(right_top.x - photo.left() - rest - super::EDGE)
        .max(80.0);
    let screen = ctx.screen_rect();
    let offset = right_top - screen.right_top();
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
                let edit = blaze_ui::text_field(ui, &mut words, "Find")
                    .id(id)
                    .desired_width(wide - blaze_ui::FIELD_MARGIN.sum().x);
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
                let (place, said) =
                    ui.allocate_exact_size(egui::vec2(SAID, BUTTON), egui::Sense::hover());
                let small = FontId::new(12.0, FontFamily::Proportional);
                let text = super::galley(ui, &field.said, small, p.text_secondary, SAID);
                let left = place.right() - GAP - text.size().x;
                super::paint_vtext(ui, left, place.center().y, &text);
                named(ui, said.id, Some(Role::Label), &field.said, None);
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
                if let Some(has) = field_keys(ui, &r, field.focused) {
                    actions.push(PanelAction::TextFindFocus(has));
                }
            });
        },
    );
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
                find(ctx, &p, 230, (photo, corner), field, &mut actions)
            });
        }
        (ctx, actions)
    }

    #[test]
    fn what_is_typed_and_clicked_in_the_field_is_heard() {
        let field = FindField {
            words: "two".into(),
            said: "1 of 3".into(),
            finds: true,
            focused: true,
            anew: true,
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
        let (_, heard) = run_find(&field, 1000., vec![vec![], vec![], beside(true)]);
        assert!(matches!(heard[..], [PanelAction::TextFindFocus(false)]));
        // In a narrow window it's still all there.
        let (ctx, _) = run_find(&field, 360., vec![vec![], vec![]]);
        assert!(area(&ctx).left() > 0.0, "{:?}", area(&ctx));
    }
}
