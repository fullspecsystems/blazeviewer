//! The date of the photo going by while someone moves fast (task #274), in the info line's place,
//! with the time under it. Every digit takes the room of the widest one, a month's name the room
//! of the widest name and AM or PM the room of the wider one, so the pill keeps its size and only
//! the digits seem to change. The Mac draws the same in `PassingDate.swift`.

use super::{panel_surface, separator, snap_rect, EDGE, INFO_RADIUS};
use blaze_app_core::passing_date::{Written, FIGURE_SPACE, HALVES, MONTHS};
use blaze_app_core::settings::InfoLineAlign;
use blaze_ui::Palette;
use egui::{Color32, FontFamily, FontId, Rounding};
use std::sync::Arc;

const DATE_SIZE: f32 = 18.0;
const TIME_SIZE: f32 = 12.5;
const PAD_X: f32 = 14.0;
const PAD_Y: f32 = 6.0;
const HALF_GAP: f32 = 3.0;

#[derive(Clone, Debug, PartialEq)]
pub struct DatePill {
    pub written: Written,
    /// This photo has a date. Otherwise the pill holds the place, empty.
    pub known: bool,
    /// Any date in the same format, for the pill's size, which is the same for all of them.
    pub example: Written,
    pub align: InfoLineAlign,
    pub fade: f32,
}

fn date_font() -> FontId {
    FontId::new(DATE_SIZE, FontFamily::Name(blaze_ui::SEMIBOLD.into()))
}

fn time_font() -> FontId {
    FontId::proportional(TIME_SIZE)
}

/// Text in which a digit, or a figure space, takes the room of the widest digit.
struct Fixed<'a> {
    ctx: &'a egui::Context,
    font: FontId,
    digit: f32,
}

impl<'a> Fixed<'a> {
    fn new(ctx: &'a egui::Context, font: FontId) -> Self {
        let mut fixed = Self {
            ctx,
            font,
            digit: 0.0,
        };
        fixed.digit = ('0'..='9')
            .map(|c| fixed.galley(&c.to_string(), Color32::PLACEHOLDER).size().x)
            .fold(0.0, f32::max);
        fixed
    }

    fn galley(&self, text: &str, color: Color32) -> Arc<egui::Galley> {
        self.ctx
            .fonts(|f| f.layout_no_wrap(text.to_owned(), self.font.clone(), color))
    }

    fn height(&self) -> f32 {
        self.ctx.fonts(|f| f.row_height(&self.font))
    }

    /// Digits one by one, and what's between them in runs.
    fn pieces(text: &str) -> Vec<(String, bool)> {
        let mut pieces: Vec<(String, bool)> = Vec::new();
        for c in text.chars() {
            let digit = c.is_ascii_digit() || c == FIGURE_SPACE;
            match pieces.last_mut() {
                Some((run, false)) if !digit => run.push(c),
                _ => pieces.push((c.to_string(), digit)),
            }
        }
        pieces
    }

    fn width(&self, text: &str) -> f32 {
        Self::pieces(text)
            .iter()
            .map(|(piece, digit)| match digit {
                true => self.digit,
                false => self.galley(piece, Color32::PLACEHOLDER).size().x,
            })
            .sum()
    }

    fn widest(&self, texts: &[&str]) -> f32 {
        texts
            .iter()
            .map(|t| self.galley(t, Color32::PLACEHOLDER).size().x)
            .fold(0.0, f32::max)
            .ceil()
    }

    /// Paint `text` from `x`, returning where it ends.
    fn paint(&self, painter: &egui::Painter, x: f32, top: f32, text: &str, color: Color32) -> f32 {
        let mut x = x;
        for (piece, digit) in Self::pieces(text) {
            if piece.starts_with(FIGURE_SPACE) {
                x += self.digit;
                continue;
            }
            let g = self.galley(&piece, color);
            let room = if digit { self.digit } else { g.size().x };
            painter.galley(
                egui::pos2(x + (room - g.size().x) / 2.0, top),
                g,
                Color32::PLACEHOLDER,
            );
            x += room;
        }
        x
    }
}

/// The widths of the date and time rows.
fn rows(date: &Fixed, time: &Fixed, w: &Written) -> (f32, f32) {
    let month = if w.month.is_empty() {
        0.0
    } else {
        date.widest(&MONTHS)
    };
    let half = if w.half.is_empty() {
        0.0
    } else {
        HALF_GAP + time.widest(&HALVES)
    };
    (
        date.width(&w.before) + month + date.width(&w.after),
        time.width(&w.time) + half,
    )
}

/// The pill's `(width, height)` in points, the same for every date in a format.
pub fn size(ctx: &egui::Context, example: &Written) -> (f32, f32) {
    let (date, time) = (Fixed::new(ctx, date_font()), Fixed::new(ctx, time_font()));
    let (dw, tw) = rows(&date, &time, example);
    (
        (dw.max(tw) + 2.0 * PAD_X).ceil(),
        date.height() + time.height() + 2.0 * PAD_Y,
    )
}

pub fn draw(ctx: &egui::Context, p: &Palette, alpha: u8, pill: &DatePill) {
    let (w, h) = size(ctx, &pill.example);
    let screen = ctx.screen_rect();
    let x0 = match pill.align {
        InfoLineAlign::Left => screen.left() + EDGE,
        InfoLineAlign::Center => (screen.center().x - w / 2.0).max(screen.left()),
        InfoLineAlign::Right => (screen.right() - EDGE - w).max(screen.left()),
    };
    let y0 = screen.bottom() - EDGE - h;
    egui::Area::new(egui::Id::new("blaze_date_passing"))
        .fixed_pos(egui::pos2(x0, y0))
        .constrain(false)
        .interactable(false)
        .movable(false)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            if pill.fade < 1.0 {
                ui.set_opacity(pill.fade.clamp(0.0, 1.0));
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(16));
            }
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
            let ppp = ui.ctx().pixels_per_point();
            let rect = snap_rect(rect, ppp);
            ui.painter().add(
                egui::epaint::Shadow {
                    offset: egui::vec2(0.0, 3.0),
                    blur: 12.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(60),
                }
                .as_shape(rect, Rounding::same(INFO_RADIUS)),
            );
            let fill = panel_surface(p);
            crate::sdf_rect::round_rect(
                ui,
                rect,
                INFO_RADIUS,
                Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), alpha),
                1.0,
                separator(p),
            );
            if !pill.known {
                return;
            }
            let snap = |v: f32| (v * ppp).round() / ppp;
            let painter = ui.painter();
            let (date, time) = (Fixed::new(ctx, date_font()), Fixed::new(ctx, time_font()));
            let w = &pill.written;
            let (dw, tw) = rows(&date, &time, w);
            let top = rect.top() + PAD_Y;
            let mut x = snap(rect.center().x - dw / 2.0);
            x = date.paint(painter, x, top, &w.before, p.text);
            if !w.month.is_empty() {
                let room = date.widest(&MONTHS);
                let g = date.galley(&w.month, p.text);
                // Against the day when it comes first, as in "Aug 24", else in the middle.
                let at = if w.before.is_empty() {
                    x + room - g.size().x
                } else {
                    x + (room - g.size().x) / 2.0
                };
                painter.galley(egui::pos2(at, top), g, Color32::PLACEHOLDER);
                x += room;
            }
            date.paint(painter, x, top, &w.after, p.text);
            let top = top + date.height();
            let x = snap(rect.center().x - tw / 2.0);
            // Quieter than the date, but readable over a bright photo, which the secondary text
            // colour of the panels isn't at this size.
            let soft = p.text.gamma_multiply(0.72);
            let x = time.paint(painter, x, top, &w.time, soft);
            if !w.half.is_empty() {
                time.paint(painter, x + HALF_GAP, top, &w.half, soft);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use blaze_app_core::passing_date::PassingFormat;
    use blaze_app_core::settings::PassingDate;

    /// What the eye sees: the pieces of every date in a format are as wide as the example's.
    #[test]
    fn every_date_takes_the_same_room() {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let (date, time) = (Fixed::new(&ctx, date_font()), Fixed::new(&ctx, time_font()));
        for style in [
            PassingDate::System,
            PassingDate::Iso,
            PassingDate::MonthFirst,
            PassingDate::DayFirst,
        ] {
            for (d, t) in [("M/d/yyyy", "h:mm tt"), ("dd.MM.yyyy", "HH:mm")] {
                let format = PassingFormat::new(style, d, t);
                let example = format.write("2019-08-24 14:05").unwrap();
                let want = rows(&date, &time, &example);
                for stamp in [
                    "2000-01-01 00:00",
                    "2011-11-11 11:11",
                    "2008-12-31 23:59",
                    "2019-05-09 09:41",
                ] {
                    let w = format.write(stamp).unwrap();
                    let got = rows(&date, &time, &w);
                    assert!(
                        (got.0 - want.0).abs() < 0.01 && (got.1 - want.1).abs() < 0.01,
                        "{style:?} {d} {stamp}: {got:?} vs {want:?}"
                    );
                }
            }
        }
    }
}
