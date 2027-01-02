//! A book's contents in the left pane, beside Folders and Thumbnails (task #461). P opens them. The Mac's are `BookContentsPanel.swift`.

use blaze_app_core::app_core_impl::book_contents::{BookContents, ContentsRow};
use blaze_ui::icon::{self, Icon};
use blaze_ui::Palette;
use egui::{vec2, Align2, FontFamily, FontId, Rect, Sense};

use super::{
    galley, groove, header_bar, in_photo, left_pane_tabs, paint_vtext, panel_max_height,
    resize_handle, sdf_panel, sq, PanelAction, ResizeEdge, EDGE, PANEL_RADIUS, PANE_WIDTH_MAX,
    PANE_WIDTH_MIN,
};

const ROW: f32 = 26.0;
const STEP: f32 = 16.0;
const SIDE: f32 = 10.0;
/// For the sign of a line that can be folded.
const SIGN: f32 = 18.0;

pub(super) fn panel(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    (photo, duck): (Rect, f32),
    it: &BookContents,
    (pane_width, fade): (f32, f32),
    actions: &mut Vec<PanelAction>,
) {
    let max_h = panel_max_height(photo, 200.0, duck);
    sdf_panel(
        ctx,
        p,
        alpha,
        "blaze_contents",
        Align2::LEFT_TOP,
        in_photo(ctx, photo, Align2::LEFT_TOP, vec2(EDGE, EDGE)),
        max_h,
        PANEL_RADIUS,
        egui::Margin::ZERO,
        fade,
        |ui| {
            ui.set_width(pane_width);
            ui.set_max_width(pane_width);
            ui.spacing_mut().item_spacing.y = 0.0;
            let (rect, cy, controls_left, _copy, close) = header_bar(ui, p, None);
            let here = (blaze_app_core::LeftTab::Contents, true);
            left_pane_tabs(ui, p, rect, cy, controls_left, here, actions);
            if close {
                actions.push(PanelAction::SelectLeftTab(here.0));
            }
            groove(ui, p);
            head(ui, p, it, pane_width);
            let rest = (max_h - ui.min_rect().height()).max(ROW * 3.0);
            let now = it.rows.iter().position(|r| r.here);
            let seen = ui.id().with("contents seen");
            let moved = ui.data_mut(|d| {
                let line = now.map(|n| it.rows[n].line);
                let was: Option<Option<usize>> = d.get_temp(seen);
                d.insert_temp(seen, line);
                was != Some(line)
            });
            let mut area = egui::ScrollArea::vertical()
                .max_height(rest)
                .auto_shrink([false, true]);
            if let Some(n) = now.filter(|_| moved) {
                let all = (it.rows.len() as f32 * ROW - rest).max(0.0);
                let off = (n as f32 * ROW - (rest - ROW) / 2.0).clamp(0.0, all);
                area = area.vertical_scroll_offset(off);
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            area.show_rows(ui, ROW, it.rows.len(), |ui, rows| {
                ui.set_clip_rect(
                    ui.clip_rect()
                        .intersect(ui.max_rect().expand2(vec2(0.0, 1e4))),
                );
                for row in &it.rows[rows] {
                    line(ui, p, it.folds, row, pane_width, actions);
                }
            });
            let (w, zone) = resize_handle(
                ui,
                p,
                pane_width,
                ResizeEdge::Right,
                PANE_WIDTH_MIN,
                PANE_WIDTH_MAX,
            );
            actions.extend(w.map(PanelAction::SetPaneWidth));
            actions.push(PanelAction::PaneResizeZone(zone));
        },
    );
}

/// The book's title and who has written it.
fn head(ui: &mut egui::Ui, p: &Palette, it: &BookContents, width: f32) {
    let semibold = FontFamily::Name(blaze_ui::SEMIBOLD.into());
    let lines = [
        (&it.title, FontId::new(13.5, semibold), p.text),
        (
            &it.author,
            FontId::new(12.5, FontFamily::Proportional),
            p.text_secondary,
        ),
    ];
    let room = width - 2.0 * (SIDE + 4.0);
    let lines: Vec<_> = (lines.into_iter())
        .filter(|(text, ..)| !text.is_empty())
        .map(|(text, font, colour)| galley(ui, text, font, colour, room))
        .collect();
    if lines.is_empty() {
        return;
    }
    let high = 16.0 + lines.len() as f32 * 18.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, high), Sense::hover());
    for (n, text) in lines.iter().enumerate() {
        let y = rect.top() + 8.0 + 9.0 + n as f32 * 18.0;
        paint_vtext(ui, rect.left() + SIDE + 4.0, y, text);
    }
    groove(ui, p);
}

fn line(
    ui: &mut egui::Ui,
    p: &Palette,
    folds: bool,
    row: &ContentsRow,
    width: f32,
    actions: &mut Vec<PanelAction>,
) {
    let (rect, r) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
    let inside = rect.shrink2(vec2(6.0, 1.0));
    if row.here {
        ui.painter()
            .rect_filled(inside, 6.0, p.accent.gamma_multiply(0.2));
    } else if r.hovered() {
        ui.painter()
            .rect_filled(inside, 6.0, p.text.gamma_multiply(0.07));
    }
    let mut x = rect.left() + SIDE + f32::from(row.level.min(8)) * STEP;
    if folds {
        if let Some(open) = row.open {
            let sign = if open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            icon::paint_tinted(
                ui,
                sq(x + SIGN / 2.0, rect.center().y, 9.0),
                sign,
                p.text_secondary,
            );
        }
        x += SIGN;
    }
    let weight = match row.here {
        true => FontFamily::Name(blaze_ui::SEMIBOLD.into()),
        false => FontFamily::Proportional,
    };
    let colour = if row.leads { p.text } else { p.text_secondary };
    let room = rect.right() - SIDE - x;
    let font = FontId::new(13.0, weight);
    let text = galley(ui, &row.title, font.clone(), colour, room);
    let cut = text.elided;
    paint_vtext(ui, x, rect.center().y, &text);
    r.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &row.title);
        info.selected = Some(row.here);
        info
    });
    let clicked = r.clicked();
    let at = r.interact_pointer_pos();
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if cut {
        r.on_hover_text(&row.title);
    }
    if clicked {
        // The sign folds, and the words lead there.
        let fold = row.open.is_some() && at.is_some_and(|at: egui::Pos2| at.x < x);
        actions.push(match fold {
            true => PanelAction::ContentsFold(row.line),
            false => PanelAction::ContentsGo(row.line),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    #[test]
    fn a_click_on_the_sign_folds_and_one_on_the_words_goes_there() {
        let row = |line, level, open, here| ContentsRow {
            line,
            level,
            title: format!("Line {line}"),
            leads: true,
            open,
            here,
        };
        let it = BookContents {
            title: "A book".into(),
            author: String::new(),
            folds: true,
            rows: vec![
                row(0, 0, None, true),
                row(1, 0, Some(true), false),
                row(2, 1, None, false),
            ],
        };
        let p = Palette::new(true);
        // A title of one line, and the header above it.
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0));
        let mut all = Vec::new();
        for (x, y) in [(15.0, 1.5), (80.0, 1.5), (80.0, 2.5), (80.0, 0.5)] {
            let ctx = egui::Context::default();
            blaze_ui::install_fonts(&ctx);
            let mut actions = Vec::new();
            let mut top = 0.0;
            for press in [None, None, Some(true), Some(false)] {
                let at = pos2(EDGE + x, top + y * ROW);
                let mut events = vec![egui::Event::PointerMoved(at)];
                events.extend(press.map(|pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }));
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                };
                _ = ctx.run(input, |ctx| {
                    panel(ctx, &p, 230, (screen, 0.0), &it, (280.0, 1.0), &mut actions)
                });
                let area = ctx.memory(|m| m.area_rect("blaze_contents")).unwrap();
                top = area.bottom() - 3.0 * ROW;
            }
            all.extend(actions.into_iter().filter_map(|a| match a {
                PanelAction::ContentsGo(n) => Some(format!("go {n}")),
                PanelAction::ContentsFold(n) => Some(format!("fold {n}")),
                _ => None,
            }));
        }
        assert_eq!(all, ["fold 1", "go 1", "go 2", "go 0"]);
    }
}
