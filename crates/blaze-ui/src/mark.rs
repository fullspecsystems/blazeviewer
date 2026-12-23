//! The round check of a selected photo (task #259): on a thumbnail, where it's a control, and on the
//! photo itself, where it's a sign.

use crate::icon::{paint_tinted, Icon};
use egui::{Color32, Pos2, Rect, Vec2};

/// Blaze's own orange, whatever the accent is.
pub const SELECTED: Color32 = crate::BRAND_ACCENT;

/// Paint the mark. Not `on` = a ring to click.
pub fn paint(ui: &egui::Ui, center: Pos2, size: f32, on: bool) {
    let fill = if on {
        SELECTED
    } else {
        Color32::from_black_alpha(77)
    };
    let ring = (size / 15.0).max(1.5);
    let painter = ui.painter();
    painter.circle_filled(center, size / 2.0 - ring / 2.0, fill);
    painter.circle_stroke(center, size / 2.0 - ring / 2.0, (ring, Color32::WHITE));
    if on {
        let check = Rect::from_center_size(center, Vec2::splat(size * 0.56));
        paint_tinted(ui, check, Icon::Check, Color32::WHITE);
    }
}
