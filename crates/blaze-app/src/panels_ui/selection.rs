//! Selecting photos (task #259), the egui half of the Mac's `SelectionViews.swift`: the check on the
//! photo, a thumbnail's circle, All | Selected above the strip, and the commands at its foot.

use super::*;
use blaze_ui::mark;

/// The check of the photo on screen, by itself.
const SIGN: f32 = 22.0;
/// And in the count.
const MARK: f32 = 16.0;
/// Less than this beside a panel is too narrow for either.
const CORNER_W: f32 = 48.0;
pub(super) const FILTER_H: f32 = 35.0;
/// All | Selected itself, as tall as other controls of its kind.
const FILTER_CONTROL: f32 = 24.0;
const HEAD_H: f32 = 24.0;
const PAD: f32 = 8.0;
const GAP: f32 = 6.0;
/// Around a thumbnail's circle, so it's easy to hit.
const REACH: f32 = 6.0;

const COUNT_H: f32 = 26.0;
/// What the corner takes.
pub(super) const HEIGHT: f32 = COUNT_H;
/// The room of its X.
const COUNT_X: f32 = 28.0;

/// Above and below it, so it's easy to hit.
const COUNT_REACH: f32 = 6.0;
/// How long the pointer rests on it before the label comes up. Not when it only passes over.
const LABEL_AFTER: f64 = 0.15;

/// What's selected, small in the window's top right corner.
#[derive(Clone, Debug, PartialEq)]
pub struct Count {
    /// "1,027"
    pub number: String,
    /// "1,027 photos"
    pub words: String,
    /// The last one was taken out just now, and the pointer is still there.
    pub none: bool,
    /// What a click does: on the X, the circle and the number.
    pub labels: [String; 3],
}

impl Count {
    pub fn snapshot(core: &AppCore) -> Option<Self> {
        let n = core.selection_count_here()?;
        let label = |text: String, action| match core.shortcut_for(action) {
            key if key.is_empty() => text,
            key => format!("{text} ({key})"),
        };
        let select = if core.selected_here() {
            "Uncheck"
        } else {
            "Check"
        };
        Some(Self {
            number: blaze_hud::hud::format_thousands(n as u64),
            words: core.selection_words(),
            none: n == 0,
            labels: [
                label("Uncheck All".into(), Action::DeselectAll),
                label(
                    format!("{select} This {}", core.kind_here()),
                    Action::ToggleSelected,
                ),
                label("Show Checked".into(), Action::ShowSelected),
            ],
        })
    }
}

/// The window's top right corner while photos are selected. One small sign does both (the owner,
/// 2026-12-24): the count's own circle is the photo on screen's. Where the count isn't there, a selected
/// one has a check that stands alone. In the photo's part of the window, `beside` what a panel at its right takes.
pub(super) fn corner(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    (photo, beside): (egui::Rect, f32),
    selected: bool,
    how_many: Option<&Count>,
    actions: &mut Vec<PanelAction>,
) {
    let mut right_top = egui::pos2(photo.right() - EDGE - beside, photo.top() + EDGE);
    if right_top.x - CORNER_W < photo.left() {
        right_top.x = photo.right() - EDGE; // too narrow for the panel and this
    }
    if let Some(how_many) = how_many {
        count(ctx, p, alpha, right_top, (how_many, selected), actions);
        return;
    }
    if pointed(ctx) {
        ctx.data_mut(|d| d.insert_temp(count_id(), None::<f64>));
        actions.push(PanelAction::PointAtCount(false));
    }
    if selected {
        sign(ctx, right_top);
    }
}

fn count_id() -> egui::Id {
    egui::Id::new("blaze_selected_count")
}

/// Whether the pointer was on the count when it was last drawn.
pub(super) fn pointed(ctx: &egui::Context) -> bool {
    since(ctx).is_some()
}

/// And since when.
fn since(ctx: &egui::Context) -> Option<f64> {
    ctx.data(|d| d.get_temp::<Option<f64>>(count_id()))
        .flatten()
}

/// The count, while the Selected view isn't open (task #283). The circle is the photo on screen's, as on
/// its thumbnail: a click selects it (`here`) or takes it out. A click on the number leads to all of them.
///
/// Nothing moves under the pointer (the owner, 2026-12-24). An X comes up to the left, to deselect them
/// all, and a label underneath says what a click does.
fn count(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    right_top: egui::Pos2,
    (count, here): (&Count, bool),
    actions: &mut Vec<PanelAction>,
) {
    let id = count_id();
    let font = FontId::new(13.0, FontFamily::Proportional);
    let text = |t: &str| ctx.fonts(|f| f.layout_no_wrap(t.into(), font.clone(), p.text));
    let number = text(&count.number);
    // Room for two digits, or the click that selects the tenth would move the circle.
    let digits = number.size().x.max(text("00").size().x);
    let show_w = (3.0 + digits + 9.0).ceil();
    let toggle_w = 6.0 + MARK + 5.0;
    let clear_w = COUNT_X + 1.0;
    let room = right_top.x - ctx.screen_rect().left();
    if toggle_w + show_w > room {
        return;
    }
    let near = pointed(ctx);
    let clear = near && !count.none && clear_w + toggle_w + show_w <= room;
    let w = toggle_w + show_w + if clear { clear_w } else { 0.0 };
    let tall = COUNT_H + 2.0 * COUNT_REACH;
    let mut over = None;
    let shown = egui::Area::new(id)
        .order(egui::Order::Background)
        .fixed_pos(egui::pos2(right_top.x - w, right_top.y - COUNT_REACH))
        .constrain(false)
        .show(ctx, |ui| {
            let (hit, _) = ui.allocate_exact_size(egui::vec2(w, tall), egui::Sense::hover());
            let rect = snap_rect(
                hit.shrink2(egui::vec2(0.0, COUNT_REACH)),
                ui.ctx().pixels_per_point(),
            );
            let radius = COUNT_H / 2.0;
            ui.painter().add(
                egui::Shadow {
                    offset: egui::vec2(0.0, 2.0),
                    blur: 8.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(60),
                }
                .as_shape(rect, Rounding::same(radius)),
            );
            let fill = panel_surface(p);
            let fill = Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), alpha);
            crate::sdf_rect::round_rect(ui, rect, radius, fill, 1.0, separator(p));

            let show_x = rect.right() - show_w;
            let toggle_x = show_x - toggle_w;
            let mut part = |n: usize, from: f32, to: f32, name: &str, action: Action| {
                let part = egui::Rect::from_x_y_ranges(from..=to, hit.y_range());
                let resp = ui.interact(part, id.with(n), egui::Sense::click());
                resp.widget_info(|| match n {
                    1 => egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, here, name),
                    _ => egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name),
                });
                if resp.clicked() {
                    actions.push(PanelAction::DispatchAction(action));
                }
                if !resp.hovered() {
                    return;
                }
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                over = Some(n);
                // The one a click would be for lights up, round where the pill is.
                let left = if from <= rect.left() { radius } else { 0.0 };
                let right = if to >= rect.right() { radius } else { 0.0 };
                let round = Rounding {
                    nw: left,
                    sw: left,
                    ne: right,
                    se: right,
                };
                let lit = egui::Rect::from_x_y_ranges(from..=to, rect.y_range());
                let fill = blaze_ui::breadcrumb::hover_fill(p);
                ui.painter().rect_filled(lit, round, fill);
            };
            if clear {
                part(0, rect.left(), toggle_x, "Uncheck All", Action::DeselectAll);
            }
            part(1, toggle_x, show_x, "Checked", Action::ToggleSelected);
            if !count.none {
                let name = format!("{} checked. Show", count.words);
                part(2, show_x, rect.right(), &name, Action::ShowSelected);
            }
            if clear {
                let x = egui::pos2(rect.left() + COUNT_X / 2.0, rect.center().y);
                let icon = egui::Rect::from_center_size(x, egui::Vec2::splat(10.0));
                blaze_ui::icon::paint_tinted(ui, icon, Icon::Xmark, panel_secondary(p));
                // Beside a lit part it would look like a step in its edge.
                if !matches!(over, Some(0 | 1)) {
                    ui.painter().vline(
                        toggle_x - 0.5,
                        egui::Rangef::point(rect.center().y).expand(7.0),
                        Stroke::new(1.0_f32, separator(p)),
                    );
                }
            }
            let circle = egui::pos2(toggle_x + 6.0 + MARK / 2.0, rect.center().y);
            if here {
                mark::paint(ui, circle, MARK);
            } else {
                // Not white as on a thumbnail: this is on a panel, and has to differ from the check at a
                // glance.
                let ring = p.text.gamma_multiply(0.75);
                ui.painter()
                    .circle_stroke(circle, MARK / 2.0 - 0.75, Stroke::new(1.25_f32, ring));
            }
            let x = show_x + 3.0 + (digits - number.size().x) / 2.0;
            paint_vtext(ui, x, rect.center().y, &number);

            let label = over.filter(|_| {
                let now = ui.input(|i| i.time);
                let Some(at) = since(ui.ctx()) else {
                    return false;
                };
                let left = LABEL_AFTER - (now - at);
                // Ask for the frame that shows it, from every frame until then. One request when the
                // pointer arrived isn't enough: the repaint egui does at once takes its place.
                if left > 0.0 {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs_f64(left));
                }
                left <= 0.0
            });
            if let Some(n) = label {
                let text = text(&count.labels[n]);
                let size = egui::vec2(text.size().x + 18.0, 24.0);
                let at = egui::pos2(
                    (rect.right() - size.x).max(ui.ctx().screen_rect().left()),
                    rect.bottom() + COUNT_REACH,
                );
                ui.set_clip_rect(ui.ctx().screen_rect());
                let rect = egui::Rect::from_min_size(at, size);
                crate::sdf_rect::round_rect(ui, rect, 6.0, panel_surface(p), 1.0, separator(p));
                paint_vtext(ui, rect.left() + 9.0, rect.center().y, &text);
            }
        });
    // By where it is now: a response goes by the last frame, when it was smaller, and moving to the X
    // would close it.
    let drawn = egui::Rect::from_min_size(shown.response.rect.min, egui::vec2(w, tall));
    let now = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|at| {
        drawn.contains(at) && ctx.layer_id_at(at) == Some(shown.response.layer_id)
    });
    if now != near {
        let since = now.then(|| ctx.input(|i| i.time));
        ctx.data_mut(|d| d.insert_temp(id, since));
        actions.push(PanelAction::PointAtCount(now));
        ctx.request_repaint();
    }
}

/// The check of the selected photo on screen, where the count isn't. It's painted only: clicks go to the
/// photo.
fn sign(ctx: &egui::Context, right_top: egui::Pos2) {
    let screen = ctx.screen_rect();
    let center = right_top + egui::vec2(-SIGN / 2.0, COUNT_H / 2.0);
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
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, "Checked")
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
        0 => ["All".to_string(), "Checked".to_string()],
        n => [
            "All".to_string(),
            format!("Checked {}", blaze_app_core::words::number(n)),
        ],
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
        true => "Click the circle on a thumbnail to check it.".to_string(),
        false => format!("Press {key}, or click the circle on a thumbnail, to check a photo."),
    };
    ui.add_space(22.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(ui.available_width() - 32.0);
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(26.0), egui::Sense::hover());
        mark::paint(ui, rect.center(), 26.0);
        ui.add_space(8.0);
        ui.label(RichText::new("Nothing Checked").size(14.0).color(p.text));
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
        // All checked files, also when every one is in another folder: then it says "In other folders", and its commands
        // are about them (Rowan, #414).
        if core.checked_count() == 0 {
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
        galley(ui, "Uncheck", font, color, f32::INFINITY)
    };
    let quiet = label(panel_secondary(p));
    let w = if one_line {
        24.0
    } else {
        quiet.size().x + 12.0
    };
    let hit = egui::Rect::from_min_max(egui::pos2(head.right() - w, head.top()), head.max);
    let resp = ui.interact(hit, ui.id().with("deselect"), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Uncheck All"));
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
    // All checked files, also in other folders (the owner, 2026-12-30: Rename, Move and Delete beside the photo mean them).
    let texts = [
        format!("{words} checked"),
        words,
        core.checked_count().to_string(),
    ];
    // And where the others are, small below it, when some are elsewhere and there are two lines' room.
    let elsewhere = core.checked_elsewhere_words();
    let (cy, below) = match one_line || elsewhere.is_empty() {
        true => (cy, None),
        false => (cy - 7.0, Some(elsewhere)),
    };
    let room = end - x - 4.0;
    let wide = |text: &str| {
        galley(ui, text, font.clone(), p.text, f32::INFINITY)
            .size()
            .x
    };
    let text = texts.iter().find(|t| wide(t) <= room).unwrap_or(&texts[2]);
    let g = galley(ui, text, font.clone(), p.text, room);
    paint_vtext(ui, x, cy, &g);
    if let Some(below) = below {
        let small = FontId::new(11.5, FontFamily::Proportional);
        let g = galley(ui, &below, small, panel_secondary(p), room);
        paint_vtext(ui, x, cy + 15.0, &g);
    }

    if !files {
        return;
    }
    // "Copy to…" when every Quick Sort slot that's set copies.
    let verb = blaze_app_core::quick_sort::selection_verb(&core.settings.quick_sort);
    let to = command(
        ui,
        p,
        commands[0],
        (verb.selection_button(), COMMANDS[0].1),
        foot,
        false,
    );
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
                actions.push(PanelAction::QuickSortSettings);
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
