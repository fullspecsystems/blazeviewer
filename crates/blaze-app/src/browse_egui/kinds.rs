//! Browse's menu of kinds drawn with egui (task #290), as on Windows ([`crate::browse_native`]): below its button, closed by Esc, a click
//! elsewhere or another window. What's in it and what the keys do is [`crate::kinds_menu`]'s.

use std::time::Instant;

use blaze_ui::icon::{self, Icon};
use blaze_ui::Palette;
use egui::{Align2, Color32, FontId, Rect, Sense, Stroke, Vec2};

use super::{EguiBrowse, TEXT};
use crate::browse_pane::{group, Event};
use crate::kinds_menu::{self as model, Button, Key, Menu, Place, Row};

/// The button's height, and its width while it names no kind.
pub(super) const SIDE: f32 = 30.0;

/// The menu while it's open.
#[derive(Default)]
pub struct Open {
    menu: Menu,
    /// Its button's right lower corner.
    below: egui::Pos2,
    /// Where the mouse was: it's only followed when it moves, so that the keys keep their place.
    mouse: Option<egui::Pos2>,
    /// When it was last drawn: with Browse hidden in between it's closed.
    pass: u64,
}

pub(super) fn width(ui: &egui::Ui, button: Button) -> f32 {
    let font = FontId::proportional(TEXT);
    let words = button.only.map(|name| {
        let galley = ui
            .painter()
            .layout_no_wrap(name.into(), font, Color32::WHITE);
        galley.size().x + 12.0
    });
    SIDE + words.unwrap_or(0.0)
}

/// Three lines that get shorter, and the one kind that's listed.
pub(super) fn button(ui: &mut egui::Ui, p: &Palette, button: Button, state: &mut EguiBrowse) {
    let size = egui::vec2(width(ui, button), SIDE);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    state.kinds_at = Some(r);
    let spoken = button.spoken();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &spoken));
    let open = state.kinds_open.is_some();
    let ink = if button.marked { p.on_accent } else { p.text };
    if button.marked {
        ui.painter().rect_filled(r, 4.0, p.accent);
    } else if open || resp.hovered() {
        ui.painter().rect_filled(r, 4.0, p.control_hover);
    }
    let at = egui::pos2(r.left() + SIDE / 2.0, r.center().y);
    for (n, half) in [6.5_f32, 4.0, 1.5].into_iter().enumerate() {
        let y = at.y + (n as f32 - 1.0) * 4.0;
        let line = egui::Rangef::new(at.x - half, at.x + half);
        ui.painter().hline(line, y, Stroke::new(1.3_f32, ink));
    }
    if let Some(name) = button.only {
        let at = egui::pos2(r.left() + SIDE - 2.0, r.center().y);
        let font = FontId::proportional(TEXT);
        ui.painter().text(at, Align2::LEFT_CENTER, name, font, ink);
    }
    if resp.on_hover_text(button.tip()).clicked() {
        state.kinds_open = Some(Open {
            below: r.right_bottom(),
            pass: ui.ctx().cumulative_pass_nr(),
            ..Default::default()
        });
        ui.ctx().request_repaint();
    }
}

fn key_of(key: egui::Key, shift: bool) -> Option<Key> {
    Some(match key {
        egui::Key::ArrowUp => Key::Up,
        egui::Key::ArrowDown => Key::Down,
        egui::Key::ArrowLeft => Key::Left,
        egui::Key::ArrowRight => Key::Right,
        egui::Key::Home => Key::First,
        egui::Key::End => Key::Last,
        egui::Key::Tab => Key::Tab { back: shift },
        egui::Key::Space => Key::Space,
        egui::Key::Enter => Key::Return,
        egui::Key::Escape => Key::Escape,
        _ => return None,
    })
}

/// Every key is the menu's while it's open. Whether it stays open.
fn keys(ctx: &egui::Context, open: &mut Open, rows: &[Row], events: &mut Vec<Event>) -> bool {
    // Taken out, so that egui doesn't press the check that has its focus as well.
    let taken = ctx.input_mut(|i| {
        let (mine, other) = std::mem::take(&mut i.events)
            .into_iter()
            .partition::<Vec<_>, _>(|e| {
                matches!(
                    e,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::WindowFocused(false)
                )
            });
        i.events = other;
        mine
    });
    let mut stays = true;
    for event in taken {
        match event {
            egui::Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers: m,
                ..
            } => {
                let Some(key) = key_of(key, m.shift) else {
                    continue;
                };
                let pressed = open.menu.press(key, m.alt || m.ctrl, repeat, rows);
                events.extend(pressed.asked.map(Event::Kinds));
                stays &= !pressed.closes;
            }
            egui::Event::Text(letters) => open.menu.type_in(&letters, Instant::now(), rows),
            egui::Event::WindowFocused(false) => stays = false,
            _ => {}
        }
    }
    stays
}

/// The menu, over everything else. `rows` are asked for only while it's open.
pub(super) fn menu(
    ctx: &egui::Context,
    p: &Palette,
    rows: impl FnOnce() -> Vec<Row>,
    state: &mut EguiBrowse,
    events: &mut Vec<Event>,
) {
    let Some(mut open) = state.kinds_open.take() else {
        return;
    };
    let pass = ctx.cumulative_pass_nr();
    if pass > open.pass + 1 {
        return;
    }
    open.pass = pass;
    let rows = rows();
    open.menu.follow(&rows);
    if !keys(ctx, &mut open, &rows, events) {
        ctx.request_repaint();
        return;
    }
    let screen = ctx.screen_rect();
    let (tops, height) = model::tops(&rows);
    let size = egui::vec2(model::WIDTH as f32, height as f32);
    let least = screen.min + Vec2::splat(4.0);
    let most = (screen.max - size - Vec2::splat(4.0)).max(least);
    let corner = open.below + egui::vec2(-size.x, 4.0);
    let all = Rect::from_min_size(corner.clamp(least, most), size);
    let shown = egui::Area::new(egui::Id::new("blaze_browse_kinds"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            // Everywhere, so that a click elsewhere only closes it.
            let (_, elsewhere) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            if ui.is_sizing_pass() {
                ctx.request_discard("the menu of kinds opens");
            }
            let mouse = ui.input(|i| i.pointer.latest_pos());
            let moved = std::mem::replace(&mut open.mouse, mouse) != mouse;
            let under = mouse.and_then(|at| {
                let at = at - all.min;
                model::place_at(&rows, f64::from(at.x), f64::from(at.y))
            });
            if moved {
                open.menu.at = under;
            }
            draw(ui, p, all, &rows, &tops, open.menu.at);
            let (alt, pressed) = ui.input(|i| {
                let only = i.modifiers.alt || i.modifiers.ctrl;
                (only, i.pointer.any_pressed())
            });
            for place in Place::all(&rows) {
                let Some(n) = place.row(&rows) else {
                    continue;
                };
                let (row, r) = (rows[n], target(all, tops[n] as f32, place.eye));
                let id = ui.id().with(place);
                let resp = ui.interact(r, id, Sense::click());
                let on = if place.eye {
                    row.viewed == Some(true)
                } else {
                    row.listed
                };
                let words = row.spoken(place.eye);
                let kind = egui::WidgetType::Checkbox;
                resp.widget_info(|| egui::WidgetInfo::selected(kind, true, on, &words));
                // A screen reader hears where the keys are.
                if open.menu.at == Some(place) {
                    if !resp.has_focus() {
                        resp.request_focus();
                    }
                    let all_keys = egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    };
                    ui.memory_mut(|m| m.set_focus_lock_filter(id, all_keys));
                } else if resp.has_focus() {
                    resp.surrender_focus();
                }
                if resp.on_hover_text(row.tip(place.eye)).clicked() {
                    events.extend(place.act(&rows, alt).map(Event::Kinds));
                }
            }
            let outside = mouse.is_some_and(|at| !all.contains(at));
            !(outside && pressed && elsewhere.contains_pointer())
        });
    if shown.inner {
        state.kinds_open = Some(open);
    } else {
        ctx.request_repaint();
    }
}

/// A check or an eye, in the row that begins at `top`.
fn target(all: Rect, top: f32, eye: bool) -> Rect {
    let end = all.right() - model::ROOM as f32;
    let middle = end - model::EYE as f32;
    let across = match eye {
        true => middle + 1.0..=end,
        false => all.left() + model::ROOM as f32..=middle - 1.0,
    };
    let top = all.top() + top;
    Rect::from_x_y_ranges(across, top..=top + model::ROW as f32)
}

fn draw(ui: &egui::Ui, p: &Palette, all: Rect, rows: &[Row], tops: &[f64], at: Option<Place>) {
    let painter = ui.painter();
    painter.add(ui.visuals().popup_shadow.as_shape(all, 8.0));
    let edge = Stroke::new(1.0_f32, p.card_stroke);
    painter.rect(all, 8.0, p.page, edge);
    let (left, end) = (
        all.left() + model::ROOM as f32 + 9.0,
        all.right() - model::ROOM as f32 - 9.0,
    );
    let middle = end + 9.0 - model::EYE as f32;
    let (font, small) = (
        FontId::proportional(TEXT),
        FontId::proportional(TEXT * 0.89),
    );
    let head = all.top() + (model::ROOM + model::HEAD / 2.0) as f32;
    let say = |x: f32, y: f32, side: Align2, words: &str, font: &FontId, ink: Color32| {
        painter.text(egui::pos2(x, y), side, words, font.clone(), ink);
    };
    let (to_left, to_right) = (Align2::LEFT_CENTER, Align2::RIGHT_CENTER);
    let [browser, viewer] = model::HEADS;
    say(left, head, to_left, browser, &small, p.text_secondary);
    if rows.iter().any(|r| r.viewed.is_some()) {
        say(end, head, to_right, viewer, &small, p.text_secondary);
    }
    for (row, &top) in rows.iter().zip(tops) {
        if let Some(lit) = at.filter(|a| a.kind == row.kind) {
            painter.rect_filled(target(all, top as f32, lit.eye), 4.0, p.control_hover);
        }
        let y = all.top() + (top + model::ROW / 2.0) as f32;
        if row.listed {
            let r = Rect::from_center_size(egui::pos2(left + 6.0, y), Vec2::splat(12.0));
            icon::paint_tinted(ui, r, Icon::Check, p.text);
        }
        say(left + 22.0, y, to_left, row.name(), &font, p.text);
        let count = group(row.count);
        say(middle - 9.0, y, to_right, &count, &font, p.text_secondary);
        if let Some(on) = row.viewed {
            let at = egui::pos2(middle + model::EYE as f32 / 2.0, y);
            let r = Rect::from_center_size(at, Vec2::splat(16.0));
            let (icon, ink) = match on {
                true => (Icon::Eye, p.text),
                false => (Icon::EyeSlash, p.text_secondary.gamma_multiply(0.7)),
            };
            icon::paint_tinted(ui, r, icon, ink);
        }
        if row.kind.is_none() {
            let y = all.top() + (top + model::ROW + model::LINE / 2.0) as f32;
            painter.hline(left..=end, y, edge);
        }
    }
    if rows.iter().all(|r| r.kind.is_none()) {
        let y = all.bottom() - (model::ROOM + model::ROW / 2.0) as f32;
        say(left, y, to_left, model::NOTHING, &font, p.text_secondary);
    }
}
