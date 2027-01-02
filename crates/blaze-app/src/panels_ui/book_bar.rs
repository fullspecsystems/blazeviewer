//! The arrows, the chapter's name and the line with how far into the book it is, below a page that's only a picture and so is a photo (task #461). On every other page
//! they're at the end of the page itself (`text_page/markdown/ways.rs`). The Mac's is `BookBar` in `BookWays.swift`.

use blaze_app_core::text_file::markdown::Ways;
use blaze_app_core::AppCore;
use blaze_ui::icon::{self, Icon};
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Rounding, Sense, Stroke};

use super::PanelAction;
use crate::text_page::{piece_under, way_at, ways_line};

#[derive(Clone, Debug, PartialEq)]
pub struct BookBar {
    pub ways: Ways,
    /// What's around the picture, and so behind this.
    pub background: [u8; 3],
}

const AREA: &str = "blaze_book_bar";

/// Its area, for whoever asks what the pointer is on.
pub fn area() -> egui::Id {
    egui::Id::new(AREA)
}

/// In points, as on the Mac.
const WIDE: f32 = 520.0;
const HIGH: f32 = 76.0;
const ARROW: f32 = 44.0;
const BESIDE: f32 = 18.0;
const BELOW: f32 = 12.0;
const SIDES: f32 = 28.0;

impl BookBar {
    pub fn of(core: &AppCore) -> Option<BookBar> {
        Some(BookBar {
            ways: core.book_photo_ways()?,
            background: core.effective_letterbox(),
        })
    }

    /// White or black, whichever can be read there, and as strong as this.
    fn ink(&self, part: f32) -> Color32 {
        let [r, g, b] = self.background.map(f32::from);
        let light = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
        let (ink, most) = if light < 0.55 { (255, 0.92) } else { (0, 0.86) };
        let alpha = (part * most * 255.0).round() as u8;
        Color32::from_rgba_unmultiplied(ink, ink, ink, alpha)
    }
}

fn semibold() -> egui::FontFamily {
    egui::FontFamily::Name(blaze_ui::SEMIBOLD.into())
}

pub(super) fn bar(ctx: &egui::Context, photo: Rect, it: &BookBar, actions: &mut Vec<PanelAction>) {
    let wide = WIDE.min(photo.width() - 2.0 * SIDES);
    if wide < 2.0 * ARROW {
        return;
    }
    let corner = pos2(photo.center().x - wide / 2.0, photo.bottom() - BELOW - HIGH);
    egui::Area::new(egui::Id::new(AREA))
        .fixed_pos(corner)
        .order(egui::Order::Background)
        .constrain(false)
        .show(ctx, |ui| {
            let (all, _) = ui.allocate_exact_size(vec2(wide, HIGH), Sense::hover());
            let middle = all.center().y;
            let sides = [
                (
                    false,
                    it.ways.back,
                    all.left() + ARROW / 2.0,
                    Icon::ChevronLeft,
                    "Previous Part",
                ),
                (
                    true,
                    it.ways.next,
                    all.right() - ARROW / 2.0,
                    Icon::ChevronRight,
                    "Next Part",
                ),
            ];
            for (on, leads, x, icon, says) in sides {
                let place = Rect::from_center_size(pos2(x, middle), vec2(ARROW, ARROW));
                let id = ui.id().with(says);
                let sense = if leads {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                let mut arrow = ui.interact(place, id, sense);
                if leads {
                    arrow = arrow
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(says);
                    arrow.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, says)
                    });
                }
                let strong = if leads { 1.0 } else { 0.3 };
                let fill = match leads && arrow.hovered() {
                    true => it.ink(0.1),
                    false => Color32::TRANSPARENT,
                };
                let ring = Stroke::new(1.0_f32, it.ink(0.32 * strong));
                ui.painter()
                    .circle(place.center(), ARROW / 2.0 - 0.5, fill, ring);
                let at = place.center() + vec2(if on { 1.0 } else { -1.0 }, 0.0);
                let sign = Rect::from_center_size(at, vec2(14.0, 14.0));
                icon::paint_tinted(ui, sign, icon, it.ink(0.9 * strong));
                if arrow.clicked() {
                    actions.push(PanelAction::TurnBook(on));
                }
            }
            let line = Rect::from_min_max(
                pos2(all.left() + ARROW + BESIDE, middle - 2.0),
                pos2(all.right() - ARROW - BESIDE, middle + 2.0),
            );
            for (n, place) in ways_line(&it.ways, line, 1.0) {
                let part = match n {
                    0 => 1.0,
                    1 => 0.16,
                    _ => 0.45,
                };
                let corner = Rounding::same(place.height() / 2.0);
                ui.painter().rect_filled(place, corner, it.ink(part));
            }
            let reach = line.expand2(vec2(4.0, 10.0));
            let on_line = ui
                .interact(reach, ui.id().with("line"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let there = on_line.hover_pos().filter(|_| on_line.hovered());
            let near = there.and_then(|at| way_at(&it.ways, line, 1.0, at));
            if let Some(place) = near.and_then(|n| piece_under(&it.ways, line, 1.0, n)) {
                let corner = Rounding::same(place.height() / 2.0);
                ui.painter().rect_filled(place, corner, it.ink(0.7));
            }
            if let Some(part) = near.filter(|_| on_line.clicked()) {
                actions.push(PanelAction::BookPart(part));
            }
            // While the mouse is on a piece, its part's name stands here.
            let name = near.map_or(it.ways.title.clone(), |n| it.ways.says(n));
            let mut name = egui::text::LayoutJob::simple_singleline(
                name,
                FontId::new(14.0, semibold()),
                it.ink(1.0),
            );
            name.wrap = egui::text::TextWrapping::truncate_at_width(line.width());
            let name = ui.painter().layout_job(name);
            let at = pos2(line.center().x - name.size().x / 2.0, line.top() - 27.0);
            ui.painter().galley(at, name, it.ink(1.0));
            let (part, parts) = (it.ways.part.to_string(), it.ways.parts);
            let mut count = egui::text::LayoutJob::default();
            let plain = |part| egui::TextFormat::simple(FontId::proportional(12.5), it.ink(part));
            let bold = FontId::new(12.5, semibold());
            count.append(&part, 0.0, egui::TextFormat::simple(bold, it.ink(1.0)));
            count.append(&format!(" of {parts}"), 0.0, plain(0.6));
            let count = ui.painter().layout_job(count);
            let at = pos2(line.center().x, line.bottom() + 9.0);
            let at = Align2::CENTER_TOP.anchor_size(at, count.size()).min;
            ui.painter().galley(at, count, it.ink(1.0));
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_bar(background: u8, part: usize) -> BookBar {
        BookBar {
            ways: Ways {
                title: "The long way home".into(),
                part,
                parts: 3,
                back: part > 1,
                next: part < 3,
                ..Ways::default()
            },
            background: [background; 3],
        }
    }

    #[test]
    fn it_can_be_read_on_any_background() {
        for (background, white) in [(0, true), (40, true), (255, false), (220, false)] {
            assert_eq!(
                a_bar(background, 1).ink(1.0).r() > 128,
                white,
                "{background}"
            );
        }
    }

    #[test]
    fn a_click_on_an_arrow_turns_the_page() {
        let photo = Rect::from_min_size(pos2(0.0, 40.0), vec2(900.0, 700.0));
        let y = photo.bottom() - BELOW - HIGH / 2.0;
        let (left, right) = (450.0 - WIDE / 2.0 + 22.0, 450.0 + WIDE / 2.0 - 22.0);
        for (part, x, turns) in [
            (2, left, Some(false)),
            (2, right, Some(true)),
            (1, left, None),
            (3, right, None),
            (2, 450.0, None),
            (2, 450.0 + 190.0, None),
        ] {
            let ctx = egui::Context::default();
            blaze_ui::install_fonts(&ctx);
            let mut actions = Vec::new();
            let mut frame = |events: Vec<egui::Event>| {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 740.0))),
                    events,
                    ..Default::default()
                };
                _ = ctx.run(input, |ctx| bar(ctx, photo, &a_bar(0, part), &mut actions));
            };
            let button = |pressed| egui::Event::PointerButton {
                pos: pos2(x, y),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(vec![]);
            frame(vec![egui::Event::PointerMoved(pos2(x, y))]);
            frame(vec![button(true)]);
            frame(vec![button(false)]);
            let got = actions.iter().find_map(|a| match a {
                PanelAction::TurnBook(on) => Some(*on),
                _ => None,
            });
            assert_eq!(got, turns, "part {part} at {x}");
            let went = actions.iter().find_map(|a| match a {
                PanelAction::BookPart(part) => Some(*part),
                _ => None,
            });
            let want = match x {
                450.0 => Some(1),
                640.0 => Some(2),
                _ => None,
            };
            assert_eq!(went, want, "the line at {x}");
        }
    }
}
