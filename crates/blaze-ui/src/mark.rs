//! The round check of a selected photo (task #259): on a thumbnail, where it's a control, and on the
//! photo itself, where it's a sign.

use crate::icon::{paint_tinted, Icon};
use egui::{Color32, Pos2, Rect, Vec2};

/// Paint the mark, in the accent colour.
pub fn paint(ui: &egui::Ui, center: Pos2, size: f32) {
    let ring = (size / 15.0).max(1.5);
    let accent = crate::accent();
    let painter = ui.painter();
    painter.circle_filled(center, size / 2.0 - ring / 2.0, accent);
    painter.circle_stroke(center, size / 2.0 - ring / 2.0, (ring, Color32::WHITE));
    let check = Rect::from_center_size(center, Vec2::splat(size * 0.56));
    paint_tinted(ui, check, Icon::Check, crate::text_on_accent(accent));
}

/// The empty ring to click, thin enough not to compete with the picture. `strength` from 0 to 1.
pub fn paint_ring(ui: &egui::Ui, center: Pos2, size: f32, strength: f32) {
    const RING: f32 = 1.25;
    let painter = ui.painter();
    let radius = (size - RING) / 2.0;
    let dark = Color32::from_black_alpha(46).gamma_multiply(strength);
    let line = Color32::from_white_alpha(217).gamma_multiply(strength);
    painter.circle_filled(center, radius, dark);
    painter.circle_stroke(center, radius, (RING, line));
}
