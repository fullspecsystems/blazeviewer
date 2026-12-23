//! Selecting photos (task #259), the egui half of the Mac's `SelectionViews.swift`: the check on the
//! photo, a thumbnail's circle, All | Selected above the strip, and the commands at its foot.

use super::*;
use blaze_ui::mark;

/// The check on the photo.
const SIGN: f32 = 48.0;
pub(super) const FILTER_H: f32 = 35.0;
/// All | Selected itself, as tall as other controls of its kind.
const FILTER_CONTROL: f32 = 24.0;
const HEAD_H: f32 = 24.0;
const PAD: f32 = 8.0;
const GAP: f32 = 6.0;
/// Around a thumbnail's circle, so it's easy to hit.
const REACH: f32 = 6.0;

/// The check of the selected photo on screen, in the window's top right corner. `beside` is how much
/// of that corner a panel takes. It's painted only: clicks go to the photo.
pub(super) fn sign(ctx: &egui::Context, top: f32, beside: f32) {
    let screen = ctx.screen_rect();
    let mut right = screen.right() - EDGE - beside;
    if right - SIGN < screen.left() {
        right = screen.right() - EDGE; // too narrow for both
    }
    let center = egui::pos2(right - SIGN / 2.0, screen.top() + top + EDGE + SIGN / 2.0);
    egui::Area::new(egui::Id::new("blaze_selected"))
        .order(egui::Order::Background)
        .interactable(false)
        .fixed_pos(center)
        .show(ctx, |ui| {
            ui.set_clip_rect(screen);
            let shadow = egui::Shadow {
                offset: egui::vec2(0.0, 1.0),
                blur: 12.0,
                spread: 0.0,
                color: Color32::from_black_alpha(90),
            };
            let round = Rounding::same(SIGN / 2.0);
            ui.painter()
                .add(shadow.as_shape(sq(center.x, center.y, SIGN), round));
            mark::paint(ui, center, SIGN);
        });
}

/// A thumbnail's circle, inside the picture's corner. Comes after the cell itself, so a click on it
/// isn't one on the cell. Returns whether it was clicked.
///
/// The empty one is only there under the pointer. Once something is selected, the others show
/// faintly that they can be too.
pub(super) fn circle(
    ui: &mut egui::Ui,
    item: usize,
    card: egui::Rect,
    box_w: f32,
    on: bool,
    selecting: bool,
) -> bool {
    let size = (box_w * 0.11).clamp(18.0, 26.0);
    let at = REACH + size / 2.0;
    let center = egui::pos2(card.right() - at, card.top() + at);
    let id = ui.id().with(("thumbselect", item));
    let resp = ui.interact(
        sq(center.x, center.y, size + 2.0 * REACH),
        id,
        egui::Sense::click(),
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, "Selected")
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let grown = if resp.hovered() { size * 1.08 } else { size };
    let near = resp.hovered() || resp.has_focus() || ui.rect_contains_pointer(card);
    if on {
        mark::paint(ui, center, grown);
    } else if near || selecting {
        mark::paint_ring(ui, center, grown, if near { 1.0 } else { 0.4 });
    }
    resp.clicked()
}

/// All | Selected. It's always there, so that selecting the first photo doesn't push the thumbnails
/// away from under the pointer.
pub(super) fn filter_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    core: &AppCore,
    actions: &mut Vec<PanelAction>,
) -> f32 {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), FILTER_H),
        egui::Sense::hover(),
    );
    let track = rect.shrink2(egui::vec2(STRIP_PAD, (FILTER_H - FILTER_CONTROL) / 2.0));
    crate::sdf_rect::round_rect(ui, track, 6.0, quaternary(p), 0.0, Color32::TRANSPARENT);
    let (left, right) = track.split_left_right_at_fraction(0.5);
    let count = core.selection.len();
    let labels = match count {
        0 => ["All".to_string(), "Selected".to_string()],
        n => ["All".to_string(), format!("Selected {n}")],
    };
    for ((seg, label), only) in [left, right].into_iter().zip(&labels).zip([false, true]) {
        let resp = ui.interact(
            seg,
            ui.id().with(("strip_filter", only)),
            egui::Sense::click(),
        );
        let on = core.selection.only == only;
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, label)
        });
        if on {
            crate::sdf_rect::round_rect(ui, seg, 6.0, quaternary(p), 0.0, Color32::TRANSPARENT);
        } else if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let color = if on { p.text } else { panel_secondary(p) };
        let font = FontId::new(12.5, FontFamily::Proportional);
        let g = galley(ui, label, font, color, seg.width() - 8.0);
        paint_vtext(ui, seg.center().x - g.size().x / 2.0, seg.center().y, &g);
        if resp.clicked() && !on {
            actions.push(PanelAction::ShowOnlySelected(only));
        }
    }
    groove(ui, p);
    FILTER_H + 1.0
}

/// The Selected view without anything in it.
pub(super) fn nothing(ui: &mut egui::Ui, p: &Palette, core: &AppCore) {
    let key = core.shortcut_for(Action::ToggleSelected);
    let how = match key.is_empty() {
        true => "Click the circle on a thumbnail to select it.".to_string(),
        false => format!("Press {key}, or click the circle on a thumbnail, to select a photo."),
    };
    ui.add_space(22.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(ui.available_width() - 32.0);
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(26.0), egui::Sense::hover());
        mark::paint(ui, rect.center(), 26.0);
        ui.add_space(8.0);
        ui.label(RichText::new("Nothing Selected").size(14.0).color(p.text));
        ui.add_space(4.0);
        ui.label(RichText::new(how).size(12.5).color(panel_secondary(p)));
    });
    ui.add_space(22.0);
}

const COMMANDS: [(&str, Icon); 2] = [("Move to…", Icon::Folder), ("Delete", Icon::Trash)];

/// How the foot is laid out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Foot {
    /// In a low window: everything in one line, the commands as icons.
    OneLine,
    /// Icon and text side by side.
    Wide,
    /// The icon on top, where that doesn't fit.
    Narrow,
}

impl Foot {
    pub(super) fn new(ui: &egui::Ui, width: f32, max_h: f32) -> Self {
        if max_h < 430.0 {
            return Self::OneLine;
        }
        let room = (width - 2.0 * PAD - GAP) / 2.0;
        let font = FontId::new(13.0, FontFamily::Proportional);
        let fits = |(label, _): &(&str, Icon)| {
            let text = galley(ui, label, font.clone(), Color32::WHITE, f32::INFINITY);
            text.size().x + ICON + 6.0 + 16.0 <= room
        };
        match COMMANDS.iter().all(fits) {
            true => Self::Wide,
            false => Self::Narrow,
        }
    }

    /// How much of the panel it takes.
    pub(super) fn height(self, core: &AppCore) -> f32 {
        if core.selection.is_empty() {
            return 0.0;
        }
        let buttons = match self {
            Self::OneLine => BUTTON_H - HEAD_H,
            _ if !core.can_act_on_selected() => 0.0,
            Self::Wide => GAP + BUTTON_H,
            Self::Narrow => GAP + 46.0,
        };
        1.0 + 2.0 * PAD + HEAD_H + buttons
    }
}

const ICON: f32 = 14.0;
const BUTTON_H: f32 = 30.0;

/// How many are selected, and what can be done with them.
pub(super) fn foot(
    ui: &mut egui::Ui,
    p: &Palette,
    core: &AppCore,
    foot: Foot,
    width: f32,
    actions: &mut Vec<PanelAction>,
) {
    let height = foot.height(core);
    if height == 0.0 {
        return;
    }
    groove(ui, p);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height - 1.0), egui::Sense::hover());
    let inner = rect.shrink(PAD);
    let one_line = foot == Foot::OneLine;
    let head_h = if one_line { inner.height() } else { HEAD_H };
    let head = egui::Rect::from_min_size(inner.min, egui::vec2(inner.width(), head_h));
    let cy = head.center().y;

    // Deselect, at the right.
    let label = |color| {
        let font = FontId::new(12.5, FontFamily::Proportional);
        galley(ui, "Deselect", font, color, f32::INFINITY)
    };
    let quiet = label(panel_secondary(p));
    let w = if one_line {
        24.0
    } else {
        quiet.size().x + 12.0
    };
    let hit = egui::Rect::from_min_max(egui::pos2(head.right() - w, head.top()), head.max);
    let resp = ui.interact(hit, ui.id().with("deselect"), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Deselect All"));
    let hovered = resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if one_line {
        let color = if hovered { p.text } else { panel_secondary(p) };
        blaze_ui::icon::paint_tinted(ui, sq(hit.center().x, cy, 11.0), Icon::Xmark, color);
    } else {
        let g = if hovered { label(p.text) } else { quiet };
        paint_vtext(ui, hit.left() + 6.0, cy, &g);
    }
    if resp.clicked() {
        actions.push(PanelAction::DispatchAction(Action::DeselectAll));
    }

    // The commands. In one line they're left of that.
    let commands: Vec<egui::Rect> = if one_line {
        let left = hit.left() - 2.0 * (36.0 + GAP);
        (0..2)
            .map(|k| egui::pos2(left + k as f32 * (36.0 + GAP), head.top()))
            .map(|at| egui::Rect::from_min_size(at, egui::vec2(36.0, head_h)))
            .collect()
    } else {
        let top = head.bottom() + GAP;
        let half = (inner.width() - GAP) / 2.0;
        (0..2)
            .map(|k| egui::pos2(inner.left() + k as f32 * (half + GAP), top))
            .map(|at| egui::Rect::from_min_size(at, egui::vec2(half, inner.bottom() - top)))
            .collect()
    };
    let files = core.can_act_on_selected();

    mark::paint(ui, egui::pos2(head.left() + 13.0, cy), 18.0);
    let end = match one_line && files {
        true => commands[0].left(),
        false => hit.left(),
    };
    let font = FontId::new(13.0, FontFamily::Name(blaze_ui::SEMIBOLD.into()));
    let x = head.left() + 29.0;
    // As much as there's room for.
    let words = core.selection_words();
    let texts = [
        format!("{words} selected"),
        words,
        core.selection.len().to_string(),
    ];
    let room = end - x - 4.0;
    let wide = |text: &str| {
        galley(ui, text, font.clone(), p.text, f32::INFINITY)
            .size()
            .x
    };
    let text = texts.iter().find(|t| wide(t) <= room).unwrap_or(&texts[2]);
    let g = galley(ui, text, font.clone(), p.text, room);
    paint_vtext(ui, x, cy, &g);

    if !files {
        return;
    }
    let to = command(ui, p, commands[0], COMMANDS[0], foot, false);
    let popup = ui.id().with("move_selected");
    if to.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup));
    }
    move_list(ui, p, core, popup, &to, actions);
    if command(ui, p, commands[1], COMMANDS[1], foot, true).clicked() {
        actions.push(PanelAction::DispatchAction(Action::DeleteSelected));
    }
}

fn command(
    ui: &mut egui::Ui,
    p: &Palette,
    rect: egui::Rect,
    (label, icon): (&str, Icon),
    foot: Foot,
    danger: bool,
) -> egui::Response {
    let resp = ui.interact(
        rect,
        ui.id().with(("selected", label)),
        egui::Sense::click(),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let mut fill = quaternary(p);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        fill = separator(p).gamma_multiply(1.7);
    }
    crate::sdf_rect::round_rect(ui, rect, 7.0, fill, 0.0, Color32::TRANSPARENT);
    let color = match (danger, p.dark) {
        (false, _) => p.text,
        (true, false) => p.danger,
        // The palette's red is made for filling a button. As text on a dark one it disappears.
        (true, true) => Color32::from_rgb(0xff, 0xa5, 0x9b),
    };
    let center = rect.center();
    if foot == Foot::OneLine {
        blaze_ui::icon::paint_tinted(ui, sq(center.x, center.y, ICON), icon, color);
        return resp.on_hover_text(label);
    }
    let (size, room) = match foot {
        Foot::Narrow => (11.5, rect.width() - 4.0),
        _ => (13.0, rect.width() - 26.0),
    };
    let font = FontId::new(size, FontFamily::Proportional);
    let g = galley(ui, label, font, color, room);
    if foot == Foot::Narrow {
        blaze_ui::icon::paint_tinted(ui, sq(center.x, center.y - 9.0, ICON), icon, color);
        paint_vtext(ui, center.x - g.size().x / 2.0, center.y + 11.0, &g);
    } else {
        let x = center.x - (ICON + 6.0 + g.size().x) / 2.0;
        blaze_ui::icon::paint_with_label(ui, x, center.y, icon, ICON, color, 6.0, &g);
    }
    resp
}

/// The Quick Sort folders, above the button.
fn move_list(
    ui: &mut egui::Ui,
    p: &Palette,
    core: &AppCore,
    popup: egui::Id,
    button: &egui::Response,
    actions: &mut Vec<PanelAction>,
) {
    egui::popup_above_or_below_widget(
        ui,
        popup,
        button,
        egui::AboveOrBelow::Above,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            blaze_ui::apply_to_ui(ui, p.dark);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_min_width(200.0);
            ui.set_max_width(320.0);
            let rows = blaze_app_core::quick_sort::menu_rows(&core.settings.quick_sort, |_| None);
            if rows.is_empty() {
                let none = RichText::new("No Folders Configured").size(12.5);
                ui.label(none.color(p.text_secondary));
                ui.add_space(4.0);
            }
            let max_h = ui.ctx().screen_rect().height() * 0.6;
            egui::ScrollArea::vertical()
                .max_height(max_h)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for row in &rows {
                        let Action::QuickSort(slot) = row.action else {
                            continue;
                        };
                        if list_row(ui, p, &row.title) {
                            actions.push(PanelAction::SortSelected(slot));
                            ui.memory_mut(|m| m.close_popup());
                        }
                    }
                });
            groove(ui, p);
            if list_row(ui, p, "Configure Slots…") {
                actions.push(PanelAction::DispatchAction(Action::Settings));
                ui.memory_mut(|m| m.close_popup());
            }
        },
    );
}

fn list_row(ui: &mut egui::Ui, p: &Palette, text: &str) -> bool {
    let size = egui::vec2(ui.available_width(), 26.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_filled(rect, 5.0, quaternary(p));
    }
    let font = FontId::new(13.0, FontFamily::Proportional);
    let g = galley(ui, text, font, p.text, rect.width() - 16.0);
    paint_vtext(ui, rect.left() + 8.0, rect.center().y, &g);
    resp.clicked()
}

/// Eight photos in a strip, for pictures and tests.
pub(super) fn sample(some: bool, only: bool) -> AppCore {
    let mut core = AppCore::headless(blaze_app_core::Viewport {
        width: 1100,
        height: 900,
        scale_factor: 1.0,
    });
    let names = (1..=8).map(|i| PathBuf::from(format!("Summer/Puffin {i}.jpg")));
    let source = blaze_source::FsSource::new(names.collect());
    core.rebuild_playlist(std::sync::Arc::new(source), "Summer".into(), None, false, 1);
    core.displayed_item = Some(1);
    core.target_item = Some(1);
    core.presented_epoch = Some(core.epoch);
    core.redraw_pending = false;
    let (w, h) = (300u32, 200u32);
    for item in 0..8usize {
        let tile = blaze_app_core::thumbs::ThumbPixels {
            rgba: (0..w * h)
                .flat_map(|i| [(i / w) as u8, 90 + item as u8 * 18, (i % w / 2) as u8, 255])
                .collect(),
            pages: None,
            orig_w: w,
            orig_h: h,
            codec: "JPEG",
        };
        let demand = blaze_core::ThumbDemand::centered(1, 64);
        let bytes = u64::from(w * h * 4);
        let tier = blaze_core::ThumbTier::Full;
        core.thumbs
            .cache
            .insert(item, tier, w, h, bytes, tile, &demand);
    }
    if some {
        for item in [1, 2, 5] {
            core.click_selected(item, false);
        }
    }
    core.show_only_selected(only);
    core
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
