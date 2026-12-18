//! The **path bar** (task #185): a row of steps from a root down to where you are, each one a
//! click away when it may open, the steps that don't fit tucked into a leading overflow list. The
//! Thumbnails panel shows the current photo's folder with it (the Mac draws the same bar in
//! SwiftUI, `FolderBreadcrumb.swift`, and this follows its rules).
//!
//! It knows nothing of files: the caller hands it labelled [`Step`]s, says which may open, and
//! gets back the index of the one clicked. Laid out right to left, so the last step, where you
//! are, always shows (its label shortened in the middle if it must) and the beginning is what
//! overflows, as in Explorer's address bar and Finder's path bar.

use crate::icon::{self, Icon};
use crate::{Palette, CONTROL_H, SEMIBOLD};
use egui::{Color32, FontFamily, FontId, Rect, Sense};

/// One step of a path bar.
#[derive(Clone, Copy)]
pub struct Step<'a> {
    pub label: &'a str,
    pub icon: Icon,
    /// Whether a click opens it. The last step is where you are and is drawn as such whatever
    /// this says; a step that doesn't open shows as context.
    pub opens: bool,
}

/// The bar's height: one control, like every row of the chrome.
pub const HEIGHT: f32 = CONTROL_H;
/// Label size, a step below the panel tab labels.
const FONT_SIZE: f32 = 12.0;
const ICON_SIZE: f32 = 12.0;
const ICON_GAP: f32 = 4.0;
/// A step's own side padding, the room its hover pill takes.
const PAD_X: f32 = 5.0;
/// A chevron between two steps, with its spacing.
const SEP_W: f32 = 14.0;
/// The leading overflow button.
const OVERFLOW_W: f32 = 24.0;
/// The overflow list's rows.
const ROW_H: f32 = 26.0;

/// The index of the first step that shows, given each step's natural width and the room there
/// is. From the end: the last step always shows, then each step before it while it fits,
/// keeping room for the overflow button while any are left over. With `keep_parent` the step
/// before the last shows too, whatever its width: a document's folder, the way back.
pub fn first_shown(widths: &[f32], available: f32, keep_parent: bool) -> usize {
    let n = widths.len();
    let mut first = n;
    let mut used = 0.0;
    for i in (0..n).rev() {
        let w = widths[i] + if first == n { 0.0 } else { SEP_W };
        let reserve = if i > 0 { OVERFLOW_W + SEP_W } else { 0.0 };
        let must = first == n || (keep_parent && first == n - 1);
        if must || used + w + reserve <= available {
            used += w;
            first = i;
        } else {
            break;
        }
    }
    first.min(n)
}

/// Draw the path bar into `rect` and return the index of the step clicked, in the bar or its
/// overflow list. `keep_parent` keeps the step before the last in view (see [`first_shown`]).
pub fn breadcrumb(
    ui: &mut egui::Ui,
    p: &Palette,
    rect: Rect,
    steps: &[Step],
    keep_parent: bool,
) -> Option<usize> {
    let n = steps.len();
    if n == 0 || !ui.is_rect_visible(rect) {
        return None;
    }
    let regular = FontId::new(FONT_SIZE, FontFamily::Proportional);
    let current = FontId::new(FONT_SIZE, FontFamily::Name(SEMIBOLD.into()));
    let font = |i: usize| {
        if i == n - 1 {
            current.clone()
        } else {
            regular.clone()
        }
    };
    let text_w = |ui: &egui::Ui, s: &str, f: FontId| {
        ui.fonts(|fonts| fonts.layout_no_wrap(s.to_owned(), f, Color32::PLACEHOLDER))
            .size()
            .x
    };
    let chrome = 2.0 * PAD_X + ICON_SIZE + ICON_GAP;
    let widths: Vec<f32> = steps
        .iter()
        .enumerate()
        .map(|(i, s)| chrome + text_w(ui, s.label, font(i)))
        .collect();
    let first = first_shown(&widths, rect.width(), keep_parent);

    let cy = rect.center().y;
    let secondary = p.text_secondary;
    let mut x = rect.left();
    let mut clicked = None;

    if first > 0 {
        let button = Rect::from_min_size(
            egui::pos2(x, cy - ROW_H / 2.0),
            egui::vec2(OVERFLOW_W, ROW_H),
        );
        let resp = ui
            .interact(button, ui.id().with("crumbs_overflow"), Sense::click())
            .on_hover_text("Go up");
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Parent folders")
        });
        let popup = ui.id().with("crumbs_overflow_list");
        paint_pill(ui, p, button, &resp, ui.memory(|m| m.is_popup_open(popup)));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let glyph = Rect::from_center_size(button.center(), egui::Vec2::splat(ICON_SIZE));
        icon::paint_tinted(ui, glyph, Icon::AnglesLeft, secondary);
        if resp.clicked() {
            ui.memory_mut(|m| m.toggle_popup(popup));
        }
        egui::popup_below_widget(
            ui,
            popup,
            &resp,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                crate::apply_to_ui(ui, p.dark);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_min_width(180.0);
                ui.set_max_width(320.0);
                // Nearest first, down to the root, as Explorer lists them.
                for i in (0..first).rev() {
                    if overflow_row(ui, p, &steps[i], &regular) {
                        clicked = Some(i);
                        ui.memory_mut(|m| m.close_popup());
                    }
                }
            },
        );
        x += OVERFLOW_W;
        x = separator(ui, x, cy, secondary);
    }

    for i in first..n {
        if i > first {
            x = separator(ui, x, cy, secondary);
        }
        let step = &steps[i];
        let last = i == n - 1;
        // The last step takes what's left, its label shortened in the middle if it must.
        let room = (rect.right() - x).max(chrome);
        let w = widths[i].min(room);
        let label_room = (w - chrome).max(0.0);
        let label = if widths[i] > room {
            middle_truncate(ui, step.label, &font(i), label_room)
        } else {
            step.label.to_owned()
        };
        let cell = Rect::from_min_size(egui::pos2(x, cy - ROW_H / 2.0), egui::vec2(w, ROW_H));
        let opens = step.opens && !last;
        let resp = ui.interact(
            cell,
            ui.id().with(("crumb", i)),
            if opens {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        resp.widget_info(|| {
            let kind = if opens {
                egui::WidgetType::Button
            } else {
                egui::WidgetType::Label
            };
            egui::WidgetInfo::labeled(kind, true, step.label)
        });
        if opens {
            paint_pill(ui, p, cell, &resp, false);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        let tint = if last { p.accent } else { secondary };
        let icon_rect = Rect::from_center_size(
            egui::pos2(x + PAD_X + ICON_SIZE / 2.0, cy),
            egui::Vec2::splat(ICON_SIZE),
        );
        icon::paint_tinted(ui, icon_rect, step.icon, tint);
        let color = if last { p.text } else { secondary };
        let galley = ui.fonts(|f| f.layout_no_wrap(label, font(i), color));
        let text_x = x + PAD_X + ICON_SIZE + ICON_GAP;
        ui.painter().galley(
            egui::pos2(text_x, cy - galley.size().y / 2.0),
            galley,
            color,
        );
        let resp = if opens {
            resp.on_hover_text(format!("Open “{}”", step.label))
        } else if widths[i] > room {
            resp.on_hover_text(step.label)
        } else {
            resp
        };
        if opens && resp.clicked() {
            clicked = Some(i);
        }
        x += w;
    }
    clicked
}

/// A step's hover and press feedback: nothing at rest, a faint pill on hover, an accent one
/// while pressed or while its list is open.
fn paint_pill(ui: &egui::Ui, p: &Palette, rect: Rect, resp: &egui::Response, open: bool) {
    let fill = if resp.is_pointer_button_down_on() || open {
        p.accent.gamma_multiply(0.35)
    } else if resp.hovered() {
        hover_fill(p)
    } else {
        return;
    };
    ui.painter().rect_filled(rect, 5.0, fill);
}

fn hover_fill(p: &Palette) -> Color32 {
    if p.dark {
        Color32::from_white_alpha(18)
    } else {
        Color32::from_black_alpha(14)
    }
}

/// A chevron between two steps; returns where the next step starts.
fn separator(ui: &egui::Ui, x: f32, cy: f32, color: Color32) -> f32 {
    let glyph = Rect::from_center_size(egui::pos2(x + SEP_W / 2.0, cy), egui::Vec2::splat(8.0));
    icon::paint_tinted(ui, glyph, Icon::ChevronRight, color.gamma_multiply(0.6));
    x + SEP_W
}

/// One row of the overflow list; returns whether it was clicked. A step that doesn't open is
/// listed, dimmed, so the list still shows the whole way up.
fn overflow_row(ui: &mut egui::Ui, p: &Palette, step: &Step, font: &FontId) -> bool {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_H),
        if step.opens {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, step.opens, step.label)
    });
    if step.opens && resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, hover_fill(p));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let color = if step.opens {
        p.text
    } else {
        p.text_secondary.gamma_multiply(0.6)
    };
    let cy = rect.center().y;
    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.left() + 8.0 + ICON_SIZE / 2.0, cy),
        egui::Vec2::splat(ICON_SIZE),
    );
    icon::paint_tinted(ui, icon_rect, step.icon, color);
    let text_x = icon_rect.right() + 6.0;
    let label = middle_truncate(ui, step.label, font, (rect.right() - 8.0 - text_x).max(0.0));
    let galley = ui.fonts(|f| f.layout_no_wrap(label, font.clone(), color));
    ui.painter().galley(
        egui::pos2(text_x, cy - galley.size().y / 2.0),
        galley,
        color,
    );
    step.opens && resp.clicked()
}

/// `s` shortened in the middle with an ellipsis to fit `max_w`, keeping its start and end (a
/// folder's name is told apart by both).
fn middle_truncate(ui: &egui::Ui, s: &str, font: &FontId, max_w: f32) -> String {
    let width = |t: &str| {
        ui.fonts(|f| f.layout_no_wrap(t.to_owned(), font.clone(), Color32::PLACEHOLDER))
            .size()
            .x
    };
    if width(s) <= max_w {
        return s.to_owned();
    }
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    // Binary search on how many characters to keep.
    let (mut lo, mut hi) = (0usize, n);
    let cut = |keep: usize| -> String {
        let head = keep.div_ceil(2);
        let tail = keep / 2;
        chars[..head]
            .iter()
            .chain(std::iter::once(&'…'))
            .chain(chars[n - tail..].iter())
            .collect()
    };
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if width(&cut(mid)) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    cut(lo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_shows_when_it_fits() {
        assert_eq!(first_shown(&[40.0, 50.0, 60.0], 1000.0, false), 0);
    }

    #[test]
    fn the_beginning_overflows_and_the_end_stays() {
        // 60 + 14 + 50 = 124 fits with the overflow's 38 reserved; adding 40 + 14 doesn't.
        assert_eq!(first_shown(&[40.0, 50.0, 60.0], 170.0, false), 1);
        // Only the last fits.
        assert_eq!(first_shown(&[40.0, 50.0, 60.0], 100.0, false), 2);
    }

    #[test]
    fn the_last_step_shows_however_narrow_the_bar() {
        assert_eq!(first_shown(&[40.0, 500.0], 10.0, false), 1);
        assert_eq!(first_shown(&[500.0], 10.0, false), 0);
    }

    #[test]
    fn a_documents_folder_stays_in_view() {
        // A long document name would push its folder into the overflow; keep_parent keeps it.
        assert_eq!(first_shown(&[40.0, 50.0, 400.0], 300.0, false), 2);
        assert_eq!(first_shown(&[40.0, 50.0, 400.0], 300.0, true), 1);
    }

    #[test]
    fn the_first_step_needs_no_room_for_the_overflow() {
        // 40 + 14 + 60 = 114: exactly the room, with nothing left over to list.
        assert_eq!(first_shown(&[40.0, 60.0], 114.0, false), 0);
    }

    #[test]
    fn no_steps_show_nothing() {
        assert_eq!(first_shown(&[], 100.0, false), 0);
    }

    /// Click the bar headlessly at `x` (from its left) the way a hand does: the pointer comes in,
    /// rests long enough for the tooltip to show, then presses and releases. Returns what the
    /// bar reported.
    fn click_at(steps: &[Step], x: f32) -> Option<usize> {
        let ctx = egui::Context::default();
        crate::install_fonts(&ctx);
        let p = Palette::new(true);
        let bar = Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(600.0, HEIGHT));
        let at = egui::pos2(bar.left() + x, bar.center().y);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut got = None;
        let frames = [
            (
                0.0,
                vec![egui::Event::PointerMoved(egui::pos2(300.0, 150.0))],
            ),
            (0.02, vec![egui::Event::PointerMoved(at)]),
            (0.04, vec![]),
            (0.8, vec![]),
            (0.82, vec![]),
            (0.84, vec![button(true)]),
            (0.9, vec![button(false)]),
            (0.92, vec![]),
        ];
        for (time, events) in frames {
            let input = egui::RawInput {
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 200.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if let Some(i) = breadcrumb(ui, &p, bar, steps, false) {
                        got = Some(i);
                    }
                });
            });
        }
        got
    }

    fn steps() -> [Step<'static>; 3] {
        [
            Step {
                label: "D:",
                icon: Icon::Folder,
                opens: false,
            },
            Step {
                label: "Media",
                icon: Icon::Folder,
                opens: true,
            },
            Step {
                label: "Pictures",
                icon: Icon::FolderOpen,
                opens: false,
            },
        ]
    }

    #[test]
    fn a_click_on_a_step_that_opens_reports_it() {
        // Past "D:" (its chrome and two letters) and a separator, inside "Media".
        let x = 2.0 * PAD_X + ICON_SIZE + ICON_GAP + 20.0 + SEP_W + PAD_X + 2.0;
        assert_eq!(click_at(&steps(), x), Some(1));
    }

    #[test]
    fn a_click_on_a_root_or_the_current_step_reports_nothing() {
        assert_eq!(
            click_at(&steps(), PAD_X + 2.0),
            None,
            "the drive root is context"
        );
        assert_eq!(click_at(&steps(), 580.0), None, "past the last step");
        let mut all = steps();
        all[2].opens = true;
        // Wherever the last step sits, it is where you are, never opened.
        let x = 2.0 * (2.0 * PAD_X + ICON_SIZE + ICON_GAP) + 70.0 + 2.0 * SEP_W + PAD_X + 4.0;
        assert_eq!(click_at(&all, x), None);
    }
}
