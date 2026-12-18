//! The **path bar** (task #185): a row of steps from a root down to where you are, each one a
//! click away when it may open, the steps that don't fit tucked into a leading overflow list. The
//! Thumbnails panel shows the current photo's folder with it (the Mac draws the same bar in
//! SwiftUI, `FolderBreadcrumb.swift`, and this follows its rules).
//!
//! It knows nothing of files: the caller hands it labelled [`Step`]s, each with an id of what it
//! names (its path), says which may open, and gets back the index of the one clicked. Laid out
//! right to left, so the last step, where you are, always shows (its label shortened in the
//! middle if it must) and the beginning is what overflows, as in Explorer's address bar and
//! Finder's path bar.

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
    /// What the step names (from its path): a press on one step can only be released as a
    /// click on the same one, so a folder changing under the pointer never opens the folder now
    /// in that place.
    pub id: egui::Id,
}

/// The bar's height: one control, like every row of the chrome.
pub const HEIGHT: f32 = CONTROL_H;
/// Label size, a step below the panel tab labels.
const FONT_SIZE: f32 = 12.0;
const ICON_SIZE: f32 = 12.0;
const ICON_GAP: f32 = 4.0;
/// A step's own side padding, the room its hover pill takes.
const PAD_X: f32 = 5.0;
/// A step's width before its label.
const CHROME: f32 = 2.0 * PAD_X + ICON_SIZE + ICON_GAP;
/// The least room a shortened label keeps: an ellipsis and a letter or two.
const MIN_LABEL: f32 = 18.0;
/// A chevron between two steps, with its spacing.
const SEP_W: f32 = 14.0;
/// The leading overflow button.
const OVERFLOW_W: f32 = 24.0;
/// The overflow list's rows, and the most of it shown before it scrolls.
const ROW_H: f32 = 26.0;
const LIST_MAX_H: f32 = 320.0;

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

/// The first step shown and the width each shown step gets. Steps that fit keep their natural
/// width. When the steps that must show don't fit (a long folder name, or a document and its
/// folder), they are shortened, the wider first, to share the room; each keeps at least its
/// icon and [`MIN_LABEL`], and the bar clips whatever still overruns a very narrow pane.
pub fn layout(widths: &[f32], available: f32, keep_parent: bool) -> (usize, Vec<f32>) {
    let first = first_shown(widths, available, keep_parent);
    let mut cells = widths[first..].to_vec();
    let fixed = if first > 0 { OVERFLOW_W + SEP_W } else { 0.0 }
        + SEP_W * cells.len().saturating_sub(1) as f32;
    // Only the steps that had to show can overrun: the last, and the parent kept for it.
    let flexible = if keep_parent && cells.len() >= 2 {
        2
    } else {
        1
    }
    .min(cells.len());
    let tail = cells.len() - flexible;
    let room = available - fixed - cells[..tail].iter().sum::<f32>();
    if cells[tail..].iter().sum::<f32>() > room {
        // Water-fill: the narrower keeps its width if it is under an even share, and the wider
        // takes the rest; each keeps at least its icon and a little label.
        let mut sorted: Vec<f32> = cells[tail..].to_vec();
        sorted.sort_by(f32::total_cmp);
        let mut left = room.max(0.0);
        let mut level = 0.0;
        for (k, w) in sorted.iter().enumerate() {
            let share = left / (sorted.len() - k) as f32;
            if *w <= share {
                left -= w;
            } else {
                level = share;
                break;
            }
        }
        let level = level.max(CHROME + MIN_LABEL);
        for c in &mut cells[tail..] {
            *c = c.min(level);
        }
    }
    (first, cells)
}

/// Draw the path bar into `rect` and return the index of the step clicked, in the bar or its
/// overflow list. `keep_parent` keeps the step before the last in view (see [`first_shown`]).
/// Nothing is drawn or clickable outside `rect`.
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
    // Ids from the caller's ui, not the clipping scope's: what a caller (or a test) computes
    // for the overflow list is what it is.
    let base = ui.id();
    ui.scope(|ui| {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        draw(ui, base, p, rect, steps, keep_parent)
    })
    .inner
}

fn draw(
    ui: &mut egui::Ui,
    base: egui::Id,
    p: &Palette,
    rect: Rect,
    steps: &[Step],
    keep_parent: bool,
) -> Option<usize> {
    let n = steps.len();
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
    let widths: Vec<f32> = steps
        .iter()
        .enumerate()
        .map(|(i, s)| CHROME + text_w(ui, s.label, font(i)))
        .collect();
    let (first, cells) = layout(&widths, rect.width(), keep_parent);
    // The whole path, so the overflow list belongs to it: a folder change closes it rather than
    // changing the rows under the pointer.
    let context = steps
        .iter()
        .fold(egui::Id::new("crumbs"), |id, s| id.with(s.id));

    // The list this bar opened for an earlier path (or when it overflowed) is closed, not left
    // open and unseen: Esc would close it instead of doing what it does, and returning to that
    // path would show it again.
    let popup = base.with(("crumbs_overflow_list", context));
    let owned = base.with("crumbs_overflow_owned");
    let shown = (first > 0).then_some(popup);
    let before: Option<egui::Id> = ui.data(|d| d.get_temp(owned)).flatten();
    if before.is_some()
        && before != shown
        && before.is_some_and(|b| ui.memory(|m| m.is_popup_open(b)))
    {
        ui.memory_mut(|m| m.close_popup());
    }
    ui.data_mut(|d| d.insert_temp(owned, shown));

    let cy = rect.center().y;
    // Where the labels' capitals land: the chevrons between them sit on it too.
    let line = crate::text_line(ui, &regular, cy);
    let secondary = p.text_secondary;
    let mut x = rect.left();
    let mut clicked = None;

    if first > 0 {
        let button = Rect::from_min_size(
            egui::pos2(x, cy - ROW_H / 2.0),
            egui::vec2(OVERFLOW_W, ROW_H),
        );
        let resp = ui
            .interact(
                button,
                base.with(("crumbs_overflow", context)),
                Sense::click(),
            )
            .on_hover_text("Go up");
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Parent folders")
        });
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
                // However deep the path: the list scrolls rather than running off the window.
                let max_h = LIST_MAX_H.min(ui.ctx().screen_rect().height() * 0.6);
                egui::ScrollArea::vertical()
                    .max_height(max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        // Nearest first, down to the root, as Explorer lists them.
                        for i in (0..first).rev() {
                            if overflow_row(ui, p, &steps[i], &regular) {
                                clicked = Some(i);
                                ui.memory_mut(|m| m.close_popup());
                            }
                        }
                    });
            },
        );
        x += OVERFLOW_W;
        x = separator(ui, x, line, secondary);
    }

    for (k, i) in (first..n).enumerate() {
        if i > first {
            x = separator(ui, x, line, secondary);
        }
        let step = &steps[i];
        let last = i == n - 1;
        let w = cells[k];
        let shortened = w + 0.5 < widths[i];
        let label = if shortened {
            middle_truncate(ui, step.label, &font(i), (w - CHROME).max(0.0))
        } else {
            step.label.to_owned()
        };
        let cell = Rect::from_min_size(egui::pos2(x, cy - ROW_H / 2.0), egui::vec2(w, ROW_H));
        let opens = step.opens && !last;
        let resp = ui.interact(
            cell,
            base.with(("crumb", step.id)),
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
        let color = if last { p.text } else { secondary };
        let galley = ui.fonts(|f| f.layout_no_wrap(label, font(i), color));
        icon::paint_with_label(
            ui,
            x + PAD_X,
            cy,
            step.icon,
            ICON_SIZE,
            tint,
            ICON_GAP,
            &galley,
        );
        let resp = if opens {
            resp.on_hover_text(format!("Open “{}”", step.label))
        } else if shortened {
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

/// A chevron between two steps, on the labels' `line`; returns where the next step starts.
fn separator(ui: &egui::Ui, x: f32, line: f32, color: Color32) -> f32 {
    let tint = color.gamma_multiply(0.6);
    icon::paint_on_line(ui, x + SEP_W / 2.0, line, 8.0, Icon::ChevronRight, tint);
    x + SEP_W
}

/// One row of the overflow list; returns whether it was clicked. A step that doesn't open is
/// listed, dimmed, so the list still shows the whole way up.
fn overflow_row(ui: &mut egui::Ui, p: &Palette, step: &Step, font: &FontId) -> bool {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_H), Sense::hover());
    let resp = ui.interact(
        rect,
        ui.id().with(("crumb_row", step.id)),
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
    let icon_x = rect.left() + 8.0;
    let text_x = icon_x + ICON_SIZE + 6.0;
    let room = (rect.right() - 8.0 - text_x).max(0.0);
    let label = middle_truncate(ui, step.label, font, room);
    let shortened = label != step.label;
    let galley = ui.fonts(|f| f.layout_no_wrap(label, font.clone(), color));
    let cy = rect.center().y;
    icon::paint_with_label(ui, icon_x, cy, step.icon, ICON_SIZE, color, 6.0, &galley);
    let resp = if shortened {
        resp.on_hover_text(step.label)
    } else {
        resp
    };
    step.opens && resp.clicked()
}

/// `s` shortened in the middle with an ellipsis to fit `max_w`, keeping its start and end (a
/// folder's name is told apart by both). An ellipsis alone when nothing more fits.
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

    /// The room every shown step takes, separators and the overflow button included.
    fn used(first: usize, cells: &[f32]) -> f32 {
        cells.iter().sum::<f32>()
            + SEP_W * cells.len().saturating_sub(1) as f32
            + if first > 0 { OVERFLOW_W + SEP_W } else { 0.0 }
    }

    #[test]
    fn a_long_folder_and_document_share_the_room() {
        // The pane at its narrowest (196 wide inside), a long folder and a long document.
        let widths = [40.0, 300.0, 400.0];
        let (first, cells) = layout(&widths, 196.0, true);
        assert_eq!(first, 1);
        assert!(used(first, &cells) <= 196.5, "{cells:?}");
        assert!(cells.iter().all(|w| *w >= CHROME + MIN_LABEL), "{cells:?}");
        // Nothing to shorten when it fits.
        let (first, cells) = layout(&[40.0, 50.0, 60.0], 1000.0, true);
        assert_eq!((first, cells), (0, vec![40.0, 50.0, 60.0]));
    }

    #[test]
    fn a_long_current_folder_alone_is_shortened_to_the_room() {
        let (first, cells) = layout(&[40.0, 50.0, 900.0], 300.0, false);
        assert_eq!(first, 2);
        assert!(used(first, &cells) <= 300.5, "{cells:?}");
    }

    /// Drive the bar headlessly the way a hand does: the pointer comes in, rests long enough
    /// for the tooltip to show, presses and releases at `x` (from its left). `during` replaces
    /// the steps between the press and the release when given. Returns what the bar reported.
    fn click_at(steps: &[Step], during: Option<&[Step]>, x: f32) -> Option<usize> {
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
            let shown = if time >= 0.9 {
                during.unwrap_or(steps)
            } else {
                steps
            };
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
                    if let Some(i) = breadcrumb(ui, &p, bar, shown, false) {
                        got = Some(i);
                    }
                });
            });
        }
        got
    }

    fn steps(names: [&'static str; 3]) -> [Step<'static>; 3] {
        let step = |label: &'static str, icon, opens| Step {
            label,
            icon,
            opens,
            id: egui::Id::new(label),
        };
        [
            step(names[0], Icon::Folder, false),
            step(names[1], Icon::Folder, true),
            step(names[2], Icon::FolderOpen, false),
        ]
    }

    /// Inside the second step: past "D:" (its chrome and two letters) and a separator.
    const SECOND: f32 = CHROME + 20.0 + SEP_W + PAD_X + 2.0;

    #[test]
    fn a_click_on_a_step_that_opens_reports_it() {
        let s = steps(["D:", "Media", "Pictures"]);
        assert_eq!(click_at(&s, None, SECOND), Some(1));
    }

    #[test]
    fn a_click_on_a_root_or_the_current_step_reports_nothing() {
        let s = steps(["D:", "Media", "Pictures"]);
        assert_eq!(
            click_at(&s, None, PAD_X + 2.0),
            None,
            "the drive root is context"
        );
        assert_eq!(click_at(&s, None, 580.0), None, "past the last step");
        let mut all = s;
        all[2].opens = true;
        // Wherever the last step sits, it is where you are, never opened.
        let x = 2.0 * CHROME + 70.0 + 2.0 * SEP_W + PAD_X + 4.0;
        assert_eq!(click_at(&all, None, x), None);
    }

    /// Blazing on while the button is down: the folder under the pointer changed, so the
    /// release opens nothing, rather than the new folder in the old one's place.
    #[test]
    fn a_folder_changing_under_a_press_opens_nothing() {
        let before = steps(["D:", "Media", "Pictures"]);
        let after = steps(["D:", "Music", "Albums"]);
        assert_eq!(click_at(&before, Some(&after), SECOND), None);
        assert_eq!(click_at(&before, Some(&before), SECOND), Some(1));
    }

    /// Every label's capitals and every icon's ink share one center line, within the half pixel
    /// the pixel grid leaves, at the display scales Windows offers and wherever the bar lands.
    /// Centering the boxes instead put the capitals 1.5 pt above the icons' middles at 100%.
    #[test]
    fn labels_center_their_capitals_on_the_icons() {
        // H has two flat stems. With some fonts (including SF), the single foot of
        // a P straddles two columns and neither pixel gives its full row coverage.
        // Keep the original Segoe sample on Windows as well.
        check_centers(["H:", "Home", "Holidays"]);
        #[cfg(windows)]
        check_centers(["D:", "Media", "Pictures"]);
    }

    fn check_centers(names: [&'static str; 3]) {
        fn collect(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
                other => out.push(other.clone()),
            }
        }
        let p = Palette::new(true);
        let s = steps(names);
        for ppp in [1.0f32, 1.25, 1.5, 2.0] {
            for top in [10.0f32, 10.3, 10.5, 10.8] {
                let ctx = egui::Context::default();
                crate::install_fonts(&ctx);
                ctx.set_pixels_per_point(ppp);
                let bar = Rect::from_min_size(egui::pos2(10.0, top), egui::vec2(600.0, HEIGHT));
                let mut shapes = Vec::new();
                for _ in 0..2 {
                    let input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(800.0, 200.0),
                        )),
                        ..Default::default()
                    };
                    let out = ctx.run(input, |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            breadcrumb(ui, &p, bar, &s, false);
                        });
                    });
                    shapes.clear();
                    out.shapes
                        .iter()
                        .for_each(|c| collect(&c.shape, &mut shapes));
                }
                let snap = |v: f32| (v * ppp).round() / ppp;
                // Left to right: a folder, a chevron, a folder, a chevron, the open folder.
                let drawn = [
                    Icon::Folder,
                    Icon::ChevronRight,
                    Icon::Folder,
                    Icon::ChevronRight,
                    Icon::FolderOpen,
                ];
                let mut sprites: Vec<Rect> = shapes
                    .iter()
                    .filter_map(|shape| match shape {
                        egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                            Some(m.calc_bounds())
                        }
                        _ => None,
                    })
                    .collect();
                sprites.sort_by(|a, b| a.left().total_cmp(&b.left()));
                let icons: Vec<f32> = sprites
                    .iter()
                    .zip(drawn)
                    .map(|(r, glyph)| {
                        let px = (r.height() * ppp).round() as u32;
                        r.top() + icon::ink_middle(&ctx, glyph, icon::ACTIVE_FAMILY, px) / ppp
                    })
                    .collect();
                // Where each initial capital's outline starts and ends: its quad as drawn, less
                // the uninked share of the quad's first and last rows.
                let atlas = ctx.fonts(|f| f.image());
                let capitals: Vec<f32> = shapes
                    .iter()
                    .filter_map(|shape| match shape {
                        egui::Shape::Text(t) => {
                            let row = t.galley.rows.first()?;
                            let uv = row.glyphs.first()?.uv_rect;
                            let quad = &row.visuals.mesh.vertices[..4];
                            let top = snap(t.pos.y)
                                + quad.iter().map(|v| v.pos.y).fold(f32::MAX, f32::min);
                            let coverage = |y: u16| {
                                (uv.min[0]..uv.max[0])
                                    .map(|x| atlas.pixels[y as usize * atlas.size[0] + x as usize])
                                    .fold(0.0f32, f32::max)
                            };
                            let rows = f32::from(uv.max[1] - uv.min[1]);
                            let first = 1.0 - coverage(uv.min[1]);
                            let last = rows - (1.0 - coverage(uv.max[1] - 1));
                            Some(top + (first + last) / 2.0 / ppp)
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(sprites.len(), 5, "at {ppp}x");
                assert_eq!(capitals.len(), 3, "at {ppp}x");
                // The pixel grid allows half a pixel; a tenth more for the coverage reading.
                let half_pixel = 0.6 / ppp;
                for c in &capitals {
                    for (k, i) in icons.iter().enumerate() {
                        assert!(
                            (c - i).abs() <= half_pixel,
                            "at {ppp}x, bar top {top}: capitals centered at {c}, icon {k}'s ink at {i}"
                        );
                    }
                }
            }
        }
    }
}
