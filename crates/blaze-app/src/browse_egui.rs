//! Browse drawn with egui (task #260, `BLAZE_BROWSE=egui`): the other side of the comparison with Windows' own list
//! control, and what Linux would use either way.
//!
//! It's docked at the left of the window, beside the picture, and draws only what the core says: the buttons, the
//! filter, a header that sorts and the rows in view, each with its small picture once there is one. What somebody does
//! becomes a [`browse_pane::Event`] for the app to apply after the frame, like the native pane's.

use std::collections::HashMap;

use blaze_app_core::browse::{At, SortBy};
use blaze_app_core::AppCore;
use blaze_ui::icon::{self, Icon};
use blaze_ui::Palette;
use egui::{Align2, Color32, FontId, Rect, Sense, Stroke};

use crate::browse_pane::{self, Event};

const ROW_H: f32 = 24.0;
const HEADER_H: f32 = 26.0;
const PAD: f32 = 8.0;
const DATE_W: f32 = 128.0;
const SIZE_W: f32 = 72.0;
const KIND_W: f32 = 96.0;
const ICON: f32 = 16.0;
/// Explorer's Segoe UI at 9 points.
const TEXT: f32 = 12.0;

/// What the pane keeps between frames.
#[derive(Default)]
pub struct EguiBrowse {
    textures: HashMap<u64, egui::TextureHandle>,
    pub filter: String,
    /// Whether the filter has the keyboard, so that the window passes it what's typed.
    pub filter_focused: bool,
    /// Ctrl+F: the filter takes the keyboard on the next frame.
    pub focus_filter: bool,
    in_view: Option<(u64, usize, usize)>,
    /// The focus as it was last drawn, so that a new one is scrolled to.
    focus: Option<(u64, usize)>,
    /// The rows' dates, written once each.
    dates: HashMap<(u64, usize), String>,
    /// Where the rows were scrolled to.
    offset: f32,
    /// Type names by extension, asked of the system once each.
    kinds: HashMap<String, String>,
}

/// The pane, at the left of the window under its chrome.
pub fn pane(
    ctx: &egui::Context,
    core: &AppCore,
    state: &mut EguiBrowse,
    dark: bool,
    top: f32,
    width: f32,
    events: &mut Vec<Event>,
) {
    let p = Palette::new(dark);
    let back = if dark {
        Color32::from_gray(0x19)
    } else {
        Color32::WHITE
    };
    let screen = ctx.screen_rect();
    let rect = Rect::from_min_max(
        egui::pos2(0.0, top),
        egui::pos2(width.min(screen.width()), screen.bottom()),
    );
    let view = core.browse_view();
    if !state.filter_focused && state.filter != view.filter {
        state.filter = view.filter.clone();
    }
    egui::Area::new(egui::Id::new("blaze_browse"))
        .fixed_pos(rect.min)
        .order(egui::Order::Background)
        .show(ctx, |ui| {
            ui.set_clip_rect(rect);
            ui.painter().rect_filled(rect, 0.0, back);
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| {
                ui.set_width(rect.width());
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                bar(ui, &p, core, &view, events);
                filter(ui, &p, state, events);
                header(ui, &p, view.sort, events);
                rows(ui, &p, core, state, &view, events);
            });
            // A click anywhere in the pane gives Browse the keys.
            if ui.input(|i| i.pointer.primary_pressed())
                && ui
                    .input(|i| i.pointer.interact_pos())
                    .is_some_and(|at| rect.contains(at))
                && !state.filter_focused
            {
                events.push(Event::TakeKeys(true));
            }
        });
}

/// Back, Forward, Up and the folder.
fn bar(
    ui: &mut egui::Ui,
    p: &Palette,
    _core: &AppCore,
    view: &blaze_app_core::browse::View,
    events: &mut Vec<Event>,
) {
    ui.add_space(PAD);
    ui.horizontal(|ui| {
        ui.add_space(PAD);
        let buttons = [
            (
                Icon::ChevronLeft,
                "Back (Alt+Left)",
                view.can_go_back,
                Event::Back,
            ),
            (
                Icon::ChevronRight,
                "Forward (Alt+Right)",
                view.can_go_forward,
                Event::Forward,
            ),
            (Icon::ChevronUp, "Up (Alt+Up)", view.can_go_up, Event::Up),
        ];
        for (glyph, tip, on, event) in buttons {
            let (r, resp) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), Sense::click());
            let resp = resp.on_hover_text(tip);
            if on && resp.hovered() {
                ui.painter().rect_filled(r, 4.0, p.control_hover);
            }
            let tint = if on {
                p.text
            } else {
                p.text_secondary.gamma_multiply(0.5)
            };
            icon::paint_tinted(
                ui,
                Rect::from_center_size(r.center(), egui::Vec2::splat(14.0)),
                glyph,
                tint,
            );
            if on && resp.clicked() {
                events.push(event);
            }
            ui.add_space(2.0);
        }
        ui.add_space(6.0);
        let text = match &view.folder {
            Some(folder) => folder.display().to_string(),
            None => "Everything open".to_string(),
        };
        let width = ui.available_width() - PAD;
        ui.add_sized(
            egui::vec2(width, 32.0),
            egui::Label::new(egui::RichText::new(text).size(TEXT).color(p.text)).truncate(),
        );
    });
}

fn filter(ui: &mut egui::Ui, p: &Palette, state: &mut EguiBrowse, events: &mut Vec<Event>) {
    ui.add_space(PAD);
    ui.horizontal(|ui| {
        ui.add_space(PAD);
        let width = ui.available_width() - 2.0 * PAD - 16.0;
        let field =
            blaze_ui::text_field(ui, &mut state.filter, "Filter by name").desired_width(width);
        let resp = ui.add(field);
        if std::mem::take(&mut state.focus_filter) {
            resp.request_focus();
        }
        state.filter_focused = resp.has_focus();
        if resp.changed() {
            events.push(Event::Filter(state.filter.clone()));
        }
        // Return opens what was found, Down goes into the list, and Esc clears the field, then leaves it.
        if resp.has_focus() || resp.lost_focus() {
            let (enter, down, esc) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::Enter),
                    i.key_pressed(egui::Key::ArrowDown) || i.key_pressed(egui::Key::Tab),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            if enter {
                events.push(Event::OpenFocus);
                resp.surrender_focus();
                state.filter_focused = false;
            } else if down {
                events.push(Event::TakeKeys(true));
                resp.surrender_focus();
                state.filter_focused = false;
            } else if esc {
                if state.filter.is_empty() {
                    events.push(Event::TakeKeys(true));
                    resp.surrender_focus();
                    state.filter_focused = false;
                } else {
                    state.filter.clear();
                    events.push(Event::Filter(String::new()));
                }
            }
        }
        let _ = p;
    });
    ui.add_space(PAD);
}

fn header(
    ui: &mut egui::Ui,
    p: &Palette,
    sort: blaze_app_core::browse::Sort,
    events: &mut Vec<Event>,
) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), HEADER_H), Sense::hover());
    let line = Stroke::new(1.0_f32, p.card_stroke);
    let name_w = r.width() - DATE_W - KIND_W - SIZE_W - 12.0;
    let columns = [
        ("Name", SortBy::Name, r.left(), name_w, Align2::LEFT_CENTER),
        (
            "Date modified",
            SortBy::Modified,
            r.left() + name_w,
            DATE_W,
            Align2::LEFT_CENTER,
        ),
        (
            "Type",
            SortBy::Kind,
            r.left() + name_w + DATE_W,
            KIND_W,
            Align2::LEFT_CENTER,
        ),
        (
            "Size",
            SortBy::Size,
            r.left() + name_w + DATE_W + KIND_W,
            SIZE_W,
            Align2::RIGHT_CENTER,
        ),
    ];
    for (i, (title, by, x, w, align)) in columns.into_iter().enumerate() {
        let cell = Rect::from_min_size(egui::pos2(x, r.top()), egui::vec2(w, r.height()));
        let resp = ui.interact(cell, ui.id().with(("browse_column", i)), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(cell, 0.0, p.control_hover);
        }
        let text_at = match align {
            Align2::RIGHT_CENTER => egui::pos2(cell.right() - PAD, cell.center().y),
            _ => egui::pos2(cell.left() + PAD, cell.center().y),
        };
        ui.painter()
            .text(text_at, align, title, FontId::proportional(TEXT), p.text);
        let shown = sort.by == by || (by == SortBy::Name && sort.by == SortBy::Folder);
        if shown {
            let glyph = if sort.reversed {
                Icon::ChevronDown
            } else {
                Icon::ChevronUp
            };
            let at = egui::pos2(cell.center().x, cell.top() + 5.0);
            icon::paint_tinted(
                ui,
                Rect::from_center_size(at, egui::Vec2::splat(8.0)),
                glyph,
                p.text_secondary,
            );
        }
        if i > 0 {
            ui.painter()
                .vline(cell.left(), cell.y_range().shrink(6.0), line);
        }
        if resp.clicked() {
            events.push(Event::Sort(by));
            events.push(Event::TakeKeys(true));
        }
    }
    ui.painter().hline(r.x_range(), r.bottom(), line);
}

fn rows(
    ui: &mut egui::Ui,
    p: &Palette,
    core: &AppCore,
    state: &mut EguiBrowse,
    view: &blaze_app_core::browse::View,
    events: &mut Vec<Event>,
) {
    let count = view.rows;
    let version = view.version;
    let height = ui.available_height();
    let width = ui.available_width();
    let name_w = width - DATE_W - KIND_W - SIZE_W - 12.0;
    let mut area = egui::ScrollArea::vertical()
        .id_salt(("browse_rows", version))
        .auto_shrink([false, false])
        .max_height(height);
    // A focus that moved is scrolled to, as far as needed to see it.
    let focus = view.focus.map(|f| (version, f));
    if focus != state.focus {
        state.focus = focus;
        if let Some(row) = view.focus {
            // Only as far as needed to see it, as in Explorer.
            let top = row as f32 * ROW_H;
            if top < state.offset {
                area = area.vertical_scroll_offset(top);
            } else if top + ROW_H > state.offset + height {
                area = area.vertical_scroll_offset(top + ROW_H - height);
            }
        }
    }
    let mut keep = Vec::new();
    let mut range = None;
    let out = area.show_rows(ui, ROW_H, count, |ui, shown| {
        range = Some((shown.start, shown.end.saturating_sub(1)));
        for row in shown {
            let Some(r) = core.browse_row(row) else {
                continue;
            };
            let (cell, resp) = ui.allocate_exact_size(egui::vec2(width, ROW_H), Sense::click());
            let at = At { version, row };
            let selected = view.focus == Some(row);
            let painter = ui.painter();
            if selected {
                let fill = if view.has_keys {
                    p.accent.gamma_multiply(if p.dark { 0.45 } else { 0.25 })
                } else if p.dark {
                    Color32::from_gray(0x3a)
                } else {
                    Color32::from_gray(0xe5)
                };
                painter.rect_filled(cell.shrink2(egui::vec2(2.0, 1.0)), 4.0, fill);
            } else if resp.hovered() {
                painter.rect_filled(
                    cell.shrink2(egui::vec2(2.0, 1.0)),
                    4.0,
                    p.control.gamma_multiply(0.6),
                );
            }
            // Folders opened in the list: what's in them is indented, and a folder has its arrow in the room before it.
            let nests = view.folders > 0 && view.layout == blaze_app_core::browse::Layout::List;
            let indent = (r.depth + usize::from(nests)) as f32 * ICON;
            let icon_rect = Rect::from_center_size(
                egui::pos2(cell.left() + PAD + indent + ICON / 2.0, cell.center().y),
                egui::Vec2::splat(ICON),
            );
            let arrow_rect = icon_rect.translate(egui::vec2(-ICON, 0.0));
            if nests && r.is_folder {
                let glyph = if r.is_open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                let at = Rect::from_center_size(arrow_rect.center(), egui::Vec2::splat(ICON * 0.5));
                icon::paint_tinted(ui, at, glyph, p.text_secondary);
            }
            if r.is_folder {
                icon::paint_tinted(
                    ui,
                    icon_rect,
                    Icon::Folder,
                    Color32::from_rgb(0xF2, 0xB8, 0x3C),
                );
            } else if let Some(tile) = core.browse_tile(row) {
                let tex = state.textures.entry(tile.key).or_insert_with(|| {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [tile.width as usize, tile.height as usize],
                        tile.rgba,
                    );
                    ui.ctx().load_texture(
                        format!("browse{}", tile.key),
                        image,
                        egui::TextureOptions::LINEAR,
                    )
                });
                keep.push(tile.key);
                let size = tex.size_vec2();
                let fit = (ICON / size.x.max(size.y)).min(1.0);
                let r = Rect::from_center_size(icon_rect.center(), size * fit);
                ui.painter().image(
                    tex.id(),
                    r,
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                icon::paint_tinted(ui, icon_rect.shrink(2.0), Icon::File, p.text_secondary);
            }
            let painter = ui.painter();
            let font = FontId::proportional(TEXT);
            let name = if r.folder.is_empty() {
                r.name.clone()
            } else {
                format!("{}  ·  {}", r.name, r.folder)
            };
            let name_rect = Rect::from_min_max(
                egui::pos2(icon_rect.right() + 6.0, cell.top()),
                egui::pos2(cell.left() + name_w - 4.0, cell.bottom()),
            );
            let galley = painter.layout(name, font.clone(), p.text, f32::INFINITY);
            let clipped = painter.with_clip_rect(name_rect);
            clipped.galley(
                egui::pos2(name_rect.left(), cell.center().y - galley.size().y / 2.0),
                galley,
                p.text,
            );
            let key = if r.is_folder {
                "\\".to_string()
            } else {
                r.name
                    .rsplit_once('.')
                    .map_or(String::new(), |(_, e)| e.to_ascii_lowercase())
            };
            let kind = state
                .kinds
                .entry(key)
                .or_insert_with(|| browse_pane::kind_text(&r.name, r.is_folder));
            let kind_rect = Rect::from_min_max(
                egui::pos2(cell.left() + name_w + DATE_W + PAD, cell.top()),
                egui::pos2(cell.left() + name_w + DATE_W + KIND_W - 2.0, cell.bottom()),
            );
            painter.with_clip_rect(kind_rect).text(
                egui::pos2(kind_rect.left(), cell.center().y),
                Align2::LEFT_CENTER,
                kind.as_str(),
                font.clone(),
                p.text_secondary,
            );
            if let Some(f) = core.browse_facts(row) {
                if let Some(m) = f.modified {
                    let date = state
                        .dates
                        .entry((version, row))
                        .or_insert_with(|| browse_pane::date_text(m));
                    painter.text(
                        egui::pos2(cell.left() + name_w + PAD, cell.center().y),
                        Align2::LEFT_CENTER,
                        date.as_str(),
                        font.clone(),
                        p.text_secondary,
                    );
                }
                if let Some(size) = f.size {
                    painter.text(
                        egui::pos2(
                            cell.left() + name_w + DATE_W + KIND_W + SIZE_W - PAD,
                            cell.center().y,
                        ),
                        Align2::RIGHT_CENTER,
                        browse_pane::explorer_kb(size),
                        font,
                        p.text_secondary,
                    );
                }
            }
            let on_arrow = nests
                && r.is_folder
                && resp
                    .interact_pointer_pos()
                    .is_some_and(|p| arrow_rect.expand(2.0).contains(p));
            if on_arrow && resp.clicked() {
                events.push(Event::SetOpen {
                    at,
                    open: !r.is_open,
                });
            } else if resp.double_clicked() {
                events.push(Event::Open(at));
            } else if resp.clicked() {
                events.push(Event::Click(at));
            }
        }
    });
    state.offset = out.state.offset.y;
    if let Some((first, last)) = range.filter(|_| count > 0) {
        if state.in_view != Some((version, first, last)) {
            state.in_view = Some((version, first, last));
            events.push(Event::InView {
                first: At {
                    version,
                    row: first,
                },
                last: At { version, row: last },
                pixels: (ICON * ui.ctx().pixels_per_point()).round() as u32,
            });
        }
    }
    state.textures.retain(|k, _| keep.contains(k));
    if state.dates.len() > 4096 {
        state.dates.retain(|(v, _), _| *v == version);
    }
}
