//! Browse drawn with egui (task #260, `BLAZE_BROWSE=egui`): the other side of the comparison with Windows' own list
//! control, and what Linux would use either way.
//!
//! It's docked at the left of the window, beside the picture, and draws only what the core says: the buttons, the
//! filter, a header that sorts and the rows in view, each with its small picture once there is one. What somebody does
//! becomes a [`browse_pane::Event`] for the app to apply after the frame, like the native pane's.

use std::collections::HashMap;

use blaze_app_core::browse::{At, Named, SortBy};
use blaze_app_core::AppCore;
use blaze_ui::icon::{self, Icon};
use blaze_ui::Palette;
use egui::{Align2, Color32, FontId, Rect, Sense, Stroke};

use crate::browse_pane::{self, Event, EDGE_IN, EDGE_OUT};
use crate::browse_places;
use blaze_app_core::browse_picks::Pick;

mod kinds;

const ROW_H: f32 = 24.0;
/// The line at the foot: the count and the size.
const FOOT_H: f32 = 30.0;
const HEADER_H: f32 = 26.0;
const PAD: f32 = 8.0;
const DATE_W: f32 = 128.0;
const SIZE_W: f32 = 72.0;
const KIND_W: f32 = 96.0;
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
    /// A row being renamed, its field open (task #360).
    pub renaming: Option<Renaming>,
    in_view: Option<(u64, usize, usize)>,
    /// The focus as it was last drawn, so that a new one is scrolled to.
    focus: Option<(u64, usize)>,
    /// The rows' dates, written once each.
    dates: HashMap<(u64, usize), String>,
    /// Where the rows were scrolled to.
    offset: f32,
    /// Type names by extension, asked of the system once each.
    kinds: HashMap<String, String>,
    /// The rows' version last drawn, so that a new list starts where the core says it was scrolled to.
    shown: Option<u64>,
    /// Whether the rows of this version each say their own folder ("Viewing", from several folders).
    many_folders: Option<(u64, bool)>,
    /// What the selection's commands are about, for the context menu: asked once for each version of the rows and selection.
    picked: Option<((u64, usize), (usize, bool))>,
    /// And for its Check: how many of the selected rows are files, and whether all of them are checked, asked again when
    /// the rows, the selection or the checks change.
    check_picked: Option<(CheckKey, (usize, bool))>,
    /// What the Delete of a row's menu is about, asked when the menu opened, and the row it's the menu of.
    trash_menu: Option<(
        blaze_app_core::browse::At,
        Option<blaze_app_core::browse_picks::ToTrash>,
    )>,
    /// The address field's text from the core, for the next frame: after Tab.
    address_text: Option<String>,
    /// The address field (task #380): what's typed, the core's openings it was set up for, whether it has the keyboard,
    /// and its offers' place and version as last drawn.
    address: String,
    address_openings: Option<u64>,
    address_focused: bool,
    offers_rect: Option<Rect>,
    offers_version: Option<u64>,
    /// What only scrolls or changes a size when it's pressed, as last drawn: the scroll bars, the line beside the sidebar, the pane's edge and the slider. Such a
    /// press says nothing about a name that's being typed.
    handles: Vec<Rect>,
    /// The sidebar's width once somebody has dragged its edge, in points.
    side_w: Option<f32>,
    /// The places above the folders, and when they were read.
    places: (Vec<browse_places::Place>, Vec<browse_places::Place>),
    places_at: Option<std::time::Instant>,
    /// The rows' height as last drawn, so that the row somebody is at stays in sight when it changes.
    row_h: Option<f32>,
    /// The row clicked last, and when: a double-click is two clicks on the same one, close together.
    last_click: Option<(u64, usize, std::time::Instant)>,
    /// The menu of kinds, while it's open.
    kinds_open: Option<kinds::Open>,
    /// Where its button was last drawn.
    kinds_at: Option<Rect>,
}

/// The rows' version, how many are selected and how many checked: when those change, the row menu's Check is asked again.
type CheckKey = (u64, usize, usize);

/// How the photo on screen is marked, as in the Windows pane: an eye where a folder has its arrow (the owner, 2026-12-29,
/// as a try), or the outline round the row it replaced, kept to go back to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Eye,
    #[allow(dead_code)]
    Outline,
}
const MARK: Mark = Mark::Eye;

/// A row's file or folder being renamed: what's in its field, and why the core refused the last try, if it did.
pub struct Renaming {
    /// The file or folder itself: its field is drawn on the row it has now ([`AppCore::browse_row_of`], asked each frame),
    /// and the name goes to it wherever that is.
    pub what: Named,
    /// Its row in the last frame.
    pub at: Option<At>,
    pub text: String,
    pub folder: bool,
    pub why: Option<String>,
    /// The field has just opened: it takes the keyboard, with the part before the ending selected.
    pub fresh: bool,
    /// It has the keyboard, so the window passes it what's typed.
    pub focused: bool,
}

impl Renaming {
    pub fn new(what: Named, text: String, why: Option<String>) -> Self {
        Renaming {
            folder: what.is_folder(),
            what,
            at: None,
            text,
            why,
            fresh: true,
            focused: false,
        }
    }
}

impl EguiBrowse {
    /// Another drive or share: the sidebar reads them with the next frame.
    pub fn places_changed(&mut self) {
        self.places_at = None;
    }

    /// Tab in the address field: the chosen offer went in, and this is the field's text now.
    pub fn set_address_text(&mut self, text: String) {
        self.address_text = Some(text);
    }

    /// A field of the pane has the keyboard: the filter, or a row's name. Or the menu of kinds.
    pub fn typing(&self) -> bool {
        self.filter_focused
            || self.address_focused
            || self.kinds_open.is_some()
            || self.renaming.as_ref().is_some_and(|r| r.focused)
    }
}

/// The widths of the columns after the name, those that fit beside it: Type goes first when there isn't room, then
/// Size, then the date, as the name always keeps enough to be read.
fn columns(width: f32, picture: f32) -> (f32, f32, f32) {
    const NAME_LEAST: f32 = 150.0;
    let room = width - 12.0 - NAME_LEAST - (picture - 16.0).max(0.0);
    let (mut date, mut kind, mut size) = (DATE_W, KIND_W, SIZE_W);
    if room < date + kind + size {
        kind = 0.0;
    }
    if room < date + size {
        size = 0.0;
    }
    if room < date {
        date = 0.0;
    }
    (date, kind, size)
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
    let mut handles = Vec::new();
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
    // A press that closes it does nothing else.
    let menu_was_open = state.kinds_open.is_some();
    let of_menu = || crate::kinds_menu::rows(core, view.all_files);
    kinds::menu(ctx, &p, of_menu, state, events);
    // A name's field goes with its file when the rows change, and ends when the file isn't listed any more. Not while the
    // folder is being read, when there may be no rows for a moment.
    if let Some(n) = state.renaming.as_mut() {
        n.at = core.browse_row_of(&n.what);
        if n.at.is_none() && !view.reading && !view.pending {
            state.renaming = None;
            events.push(Event::TakeKeys(true));
        }
    }
    if !state.filter_focused && state.filter != view.filter {
        state.filter = view.filter.clone();
    }
    egui::Area::new(egui::Id::new("blaze_browse"))
        .fixed_pos(rect.min)
        .order(egui::Order::Background)
        .show(ctx, |ui| {
            let mut checked_bar_rect: Option<Rect> = None;
            ui.set_clip_rect(rect);
            ui.painter().rect_filled(rect, 0.0, back);
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| {
                ui.set_width(rect.width());
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                bar(ui, &p, core, &view, state, events);
                filter(ui, &p, core, &view, state, events);
                // The sidebar beside the rows, while there's room for both; the line between them can be dragged.
                let body_h = (ui.available_height() - FOOT_H).max(0.0);
                let total = ui.available_width();
                // Hidden as in Finder, with View ▸ Show Sidebar.
                let side_w = if core.browse_sidebar() && total >= SIDE_LEAST + SPLIT + ROWS_LEAST {
                    state
                        .side_w
                        .or(core.settings.browse_sidebar_width)
                        .unwrap_or(SIDE_W)
                        .clamp(SIDE_LEAST, total - SPLIT - ROWS_LEAST)
                } else {
                    0.0
                };
                let top = ui.cursor().min;
                if side_w > 0.0 {
                    let side = Rect::from_min_size(top, egui::vec2(side_w, body_h));
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(side), |ui| {
                        ui.set_clip_rect(side.intersect(rect));
                        handles.extend(sidebar(ui, &p, core, state, &view, events));
                    });
                    let split = Rect::from_min_size(
                        egui::pos2(side.right(), side.top()),
                        egui::vec2(SPLIT, body_h),
                    );
                    let drag = ui.interact(split, ui.id().with("browse_split"), Sense::drag());
                    handles.push(split);
                    if drag.hovered() || drag.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    }
                    if drag.dragged() {
                        state.side_w = Some(side_w + drag.drag_delta().x);
                    }
                    // The width it's left at is kept, once the drag is over.
                    if drag.drag_stopped() {
                        events.push(Event::KeepWidths {
                            pane: None,
                            sidebar: Some(side_w),
                        });
                    }
                    ui.painter().vline(
                        split.center().x,
                        split.y_range(),
                        Stroke::new(1.0_f32, p.card_stroke),
                    );
                }
                let column = Rect::from_min_max(
                    egui::pos2(
                        top.x + side_w + if side_w > 0.0 { SPLIT } else { 0.0 },
                        top.y,
                    ),
                    egui::pos2(top.x + total, top.y + body_h),
                );
                // The bar for checked files under the list (task #396), which gives up its bottom for it: the rows at the
                // top stay where they are.
                let checked = core.browse_checked_bar();
                let bar_h = checked
                    .as_ref()
                    .map_or(0.0, |b| checked_bar_height(column.width(), b.here));
                let list =
                    Rect::from_min_max(column.min, egui::pos2(column.max.x, column.max.y - bar_h));
                if let Some(bar) = &checked {
                    let strip =
                        Rect::from_min_max(egui::pos2(column.min.x, list.max.y), column.max);
                    checked_bar_rect = Some(strip);
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(strip), |ui| {
                        checked_bar(ui, &p, strip, bar, events);
                    });
                }
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(list), |ui| {
                    ui.set_clip_rect(list.intersect(rect));
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    header(ui, &p, view.sort, view.list_size.clamp(16.0, 64.0), events);
                    handles.extend(rows(ui, &p, core, state, &view, events));
                });
                ui.allocate_new_ui(
                    egui::UiBuilder::new().max_rect(Rect::from_min_max(
                        egui::pos2(rect.left(), top.y + body_h),
                        rect.max,
                    )),
                    |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                        let viewing = core.browse_viewing().filter(|v| v.here);
                        let slider = foot(
                            ui,
                            &p,
                            &view,
                            viewing.as_ref().map(|v| v.says.as_str()),
                            events,
                        );
                        handles.push(slider);
                    },
                );
            });
            // A click anywhere in the pane gives Browse the keys, but on the bar for checked files: its buttons leave the keys
            // where they are, as the toolbar's do.
            if ui.input(|i| i.pointer.primary_pressed())
                && ui.input(|i| i.pointer.interact_pos()).is_some_and(|at| {
                    rect.contains(at) && !checked_bar_rect.is_some_and(|b| b.contains(at))
                })
                && !state.filter_focused
                && !menu_was_open
            {
                events.push(Event::TakeKeys(true));
            }
        });
    // The pane's own edge, which is the window's to drag ([`crate::browse_pane::Edge`]), a little to both sides.
    let edge = Rect::from_x_y_ranges(
        rect.right() - EDGE_IN..=rect.right() + EDGE_OUT,
        rect.y_range(),
    );
    handles.push(edge);
    state.handles = handles;
}

/// Back, Forward, Up and the folder.
fn bar(
    ui: &mut egui::Ui,
    p: &Palette,
    core: &AppCore,
    view: &blaze_app_core::browse::View,
    state: &mut EguiBrowse,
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
        // The address bar in all the width there is (task #380).
        address(ui, p, core, state, events);
    });
}

/// How wide Go to Viewed is with its words, which are never cut: the eye, the words and the edges.
fn viewed_w(ui: &egui::Ui) -> f32 {
    let words = ui.painter().layout_no_wrap(
        AppCore::GO_TO_VIEWED.to_string(),
        FontId::proportional(TEXT),
        Color32::WHITE,
    );
    words.size().x + 40.0
}

/// The widths of Go to Viewed and the room after it (none without one), and of View. `eye_alone`: it's the eye by itself.
fn view_widths(
    ui: &egui::Ui,
    core: &AppCore,
    view: &blaze_app_core::browse::View,
    eye_alone: bool,
) -> (f32, f32) {
    let opens = if view.opens.is_empty() {
        "View folder".to_string()
    } else {
        view.opens.clone()
    };
    let wide = |t: String| {
        ui.painter()
            .layout_no_wrap(t, FontId::proportional(TEXT), Color32::WHITE)
            .size()
            .x
    };
    // Never narrower than "View 12 Folders", so that Go to Viewed beside it stays where it is (Fabio).
    let least = wide("View 12 Folders".to_string()) + 24.0;
    let view_w = (wide(opens) + 24.0).clamp(least.min(220.0), 220.0);
    let current_w = match (core.browse_viewed_tip().is_some(), eye_alone) {
        (false, _) => 0.0,
        (true, false) => viewed_w(ui) + 6.0,
        (true, true) => 30.0 + 6.0,
    };
    (current_w, view_w)
}

/// Where the viewer is, and View, beside the filter or on a line of their own (task #380).
fn view_buttons(
    ui: &mut egui::Ui,
    p: &Palette,
    core: &AppCore,
    view: &blaze_app_core::browse::View,
    eye_alone: bool,
    events: &mut Vec<Event>,
) {
    // View, at the right: what the button says it opens (the selected folder or files, or the folder listed).
    let opens = if view.opens.is_empty() {
        "View Folder".to_string()
    } else {
        view.opens.clone()
    };
    let galley = ui
        .painter()
        .layout_no_wrap(opens.clone(), FontId::proportional(TEXT), p.text);
    let least = ui
        .painter()
        .layout_no_wrap("View 12 Folders".into(), FontId::proportional(TEXT), p.text)
        .size()
        .x
        + 24.0;
    let view_w = (galley.size().x + 24.0).clamp(least.min(220.0), 220.0);
    // Go to Viewed, beside View: its words never change and are never cut, and its tooltip names what's in the viewer (the
    // owner, 2026-12-30). Only where the two can't stand side by side is it the eye alone.
    if let Some(tip) = core.browse_viewed_tip() {
        let w = if eye_alone { 30.0 } else { viewed_w(ui) };
        let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 30.0), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r, 4.0, p.control_hover);
        }
        let eye_x = if eye_alone {
            r.center().x
        } else {
            r.left() + 16.0
        };
        let eye = Rect::from_center_size(egui::pos2(eye_x, r.center().y), egui::Vec2::splat(14.0));
        icon::paint_tinted(ui, eye, Icon::Eye, p.accent);
        if !eye_alone {
            let galley = ui.painter().layout_no_wrap(
                AppCore::GO_TO_VIEWED.to_string(),
                FontId::proportional(TEXT),
                p.accent,
            );
            ui.painter().galley(
                egui::pos2(eye.right() + 6.0, r.center().y - galley.size().y / 2.0),
                galley,
                p.accent,
            );
        }
        if resp.on_hover_text(tip).clicked() {
            events.push(Event::ShowCurrent);
        }
        ui.add_space(6.0);
    }
    let (r, resp) = ui.allocate_exact_size(egui::vec2(view_w, 30.0), Sense::click());
    let on = view.can_view;
    if on && resp.hovered() {
        ui.painter().rect_filled(r, 4.0, p.control_hover);
    }
    let tint = if on {
        p.text
    } else {
        p.text_secondary.gamma_multiply(0.5)
    };
    let label = ui
        .painter()
        .layout(opens, FontId::proportional(TEXT), tint, view_w - 12.0);
    let at = egui::pos2(
        r.center().x - label.size().x.min(view_w - 12.0) / 2.0,
        r.center().y - label.size().y / 2.0,
    );
    ui.painter()
        .with_clip_rect(r.shrink(6.0))
        .galley(at, label, tint);
    if on && resp.on_hover_text(core.browse_opens_tip()).clicked() {
        events.push(Event::ViewPicked);
    }
}

fn filter(
    ui: &mut egui::Ui,
    p: &Palette,
    core: &AppCore,
    view: &blaze_app_core::browse::View,
    state: &mut EguiBrowse,
    events: &mut Vec<Event>,
) {
    ui.add_space(PAD);
    // Go to Viewed and View get a line of their own when the filter would be too narrow beside them, as far as the pane's
    // width says, whether Go to Viewed is there or not: the bar's height mustn't change under a click.
    let (_, view_w) = view_widths(ui, core, view, false);
    // By the width alone, not what View says ("View 2 Folders" moved the list two rows down, Armin): as on the Mac, by
    // how wide "View 12 Folders" is.
    let usual = ui
        .painter()
        .layout_no_wrap(
            "View 12 Folders".into(),
            FontId::proportional(TEXT),
            Color32::WHITE,
        )
        .size()
        .x;
    let view_w = view_w.max((usual + 24.0).clamp(80.0, 220.0));
    let words_w = viewed_w(ui) + 6.0;
    let kinds = 6.0 + kinds::SIDE;
    let own_line = ui.available_width() - 2.0 * PAD - view_w - words_w - 12.0 - kinds < 140.0;
    let eye_alone = own_line && ui.available_width() - 2.0 * PAD < words_w + view_w;
    ui.horizontal(|ui| {
        ui.add_space(PAD);
        let (current_w, view_w) = view_widths(ui, core, view, eye_alone);
        let beside = if own_line {
            0.0
        } else {
            current_w + view_w + 8.0
        };
        let kinds = crate::kinds_menu::Button::of(core);
        let beside = beside + 6.0 + kinds::width(ui, kinds);
        let width = ui.available_width() - 2.0 * PAD - 16.0 - beside;
        let field =
            blaze_ui::text_field(ui, &mut state.filter, "Filter by name").desired_width(width);
        let mut shown = field.show(ui);
        if std::mem::take(&mut state.focus_filter) {
            shown.response.request_focus();
            // All of it selected, as in the native pane.
            let all = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(state.filter.chars().count()),
            );
            shown.state.cursor.set_char_range(Some(all));
            shown.state.store(ui.ctx(), shown.response.id);
        }
        let resp = shown.response;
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
            let ctrl = ui.input(|i| i.modifiers.command);
            if enter {
                // Ctrl+Enter is View, as everywhere in Browse; Return opens what was found.
                events.push(if ctrl {
                    Event::ViewPicked
                } else {
                    Event::OpenFound
                });
                resp.surrender_focus();
                state.filter_focused = false;
            } else if down {
                events.push(Event::EnterRows);
                resp.surrender_focus();
                state.filter_focused = false;
            } else if esc {
                // The field empties without saying so, the keys go back, and the core clears its filter or quits.
                state.filter.clear();
                resp.surrender_focus();
                state.filter_focused = false;
                events.push(Event::Escape);
            }
        }
        ui.add_space(6.0);
        kinds::button(ui, p, kinds, state);
        if !own_line {
            ui.add_space(8.0);
            view_buttons(ui, p, core, view, eye_alone, events);
        }
    });
    if own_line {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let (current_w, view_w) = view_widths(ui, core, view, eye_alone);
            ui.add_space((ui.available_width() - PAD - current_w - view_w).max(0.0));
            view_buttons(ui, p, core, view, eye_alone, events);
        });
    }
    ui.add_space(PAD);
}

/// Browse's address bar (task #380): the path's folders in a light rounded field, each leading there, and a click beside
/// them or on the current one makes it a field, with the folders that fit offered below it.
/// The address bar's measures, in points, as the Mac has them: room at the edges, the folder in front (17) and the room
/// after it (6), and 10 between two names, with the chevron in the middle.
const ADDRESS_EDGE: f32 = 8.0;
const ADDRESS_TEXT: f32 = ADDRESS_EDGE + 17.0 + 6.0;
const ADDRESS_BETWEEN: f32 = 10.0;

/// The folder in front, in both: the field has it in the same place.
fn address_folder(ui: &egui::Ui, bar: Rect) {
    let at = Rect::from_center_size(
        egui::pos2(bar.left() + ADDRESS_EDGE + 8.5, bar.center().y),
        egui::Vec2::splat(17.0),
    );
    icon::paint_tinted(ui, at, Icon::Folder, Color32::from_rgb(0xE8, 0xB3, 0x3C));
}

/// The room on each side of a separator, so that it has as much as a chevron.
fn separator_room(ui: &egui::Ui, font: &FontId) -> f32 {
    let slash = ui.fonts(|f| {
        f.layout_no_wrap("/".into(), font.clone(), Color32::WHITE)
            .rect
            .width()
    });
    ((ADDRESS_BETWEEN - slash) / 2.0).max(0.0)
}

/// The path laid out as the field and the names share it: before each separator (but a leading one, the root) and before
/// the letter after it, `room` more. Measured the same way in both, the names stay where they are.
fn spaced_job(text: &str, font: &FontId, color: Color32, room: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let format = egui::TextFormat {
        font_id: font.clone(),
        color,
        ..Default::default()
    };
    let (mut start, mut lead) = (0, 0.0);
    for (i, ch) in text.char_indices() {
        if i > 0 && (ch == '/' || ch == '\\') {
            if start < i {
                job.append(&text[start..i], lead, format.clone());
            }
            let end = i + ch.len_utf8();
            job.append(&text[i..end], room, format.clone());
            (start, lead) = (end, room);
        }
    }
    if start < text.len() || text.is_empty() {
        job.append(&text[start..], lead, format);
    }
    job
}

fn address(
    ui: &mut egui::Ui,
    p: &Palette,
    core: &AppCore,
    state: &mut EguiBrowse,
    events: &mut Vec<Event>,
) {
    let width = (ui.available_width() - PAD).max(40.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 32.0), Sense::hover());
    ui.painter()
        .rect(rect, 16.0, p.card, Stroke::new(1.0_f32, p.card_stroke));
    let a = core.browse_address();
    let id = egui::Id::new("browse_address_field");
    if !a.open {
        state.address_focused = false;
        state.offers_rect = None;
        let crumbs = core.browse_crumbs();
        // Under the names, so that a name gets its own click and the room beside them this one.
        let beside = ui.interact(rect, id.with("bar"), Sense::click());
        address_folder(ui, rect);
        let (x0, x1) = (rect.left() + ADDRESS_TEXT, rect.right() - ADDRESS_EDGE);
        let font = FontId::proportional(TEXT);
        let pieces = browse_pane::path_pieces(crumbs.iter().map(|c| c.path.as_path()));
        let Some((text, ranges)) = pieces.filter(|_| !crumbs.is_empty()) else {
            // An album, Viewing, the checked files: their title. Or an archive's inside, one name after another.
            let words = match crumbs.is_empty() {
                true => core.browse_view().title,
                false => crumbs
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(" \u{203A} "),
            };
            let room =
                Rect::from_min_max(egui::pos2(x0, rect.top()), egui::pos2(x1, rect.bottom()));
            ui.painter().with_clip_rect(room).text(
                egui::pos2(x0, rect.center().y),
                Align2::LEFT_CENTER,
                words,
                font,
                p.text,
            );
            if beside.clicked() {
                events.push(Event::OpenAddress);
            }
            return;
        };
        // Every name where the field has it: measured by the width of the text up to it, in the field's own layout
        // (Rowan, on the Mac: caret places lie in the middle of the room between two letters).
        let room = separator_room(ui, &font);
        let width_to = |i: usize| -> f32 {
            let job = spaced_job(&text[..i], &font, p.text, room);
            ui.fonts(|f| f.layout_job(job)).rect.width()
        };
        let long = width_to(text.len());
        let dots = 20.0;
        let shift = (long - (x1 - x0)).max(0.0);
        let from = x0 + if shift > 0.0 { dots } else { 0.0 };
        let clip = Rect::from_min_max(egui::pos2(from, rect.top()), egui::pos2(x1, rect.bottom()));
        let last = ranges.len() - 1;
        let mut first_whole = None;
        let mut clicked = None;
        for (i, r) in ranges.iter().enumerate() {
            // Right after the root's slash there's no separator, so the field has no room there, either.
            let after_root = i > 0 && ranges[i - 1].end == r.start;
            let lead = if r.start > 0 && !after_root {
                room
            } else {
                0.0
            };
            let left = x0 + width_to(r.start) + lead - shift;
            let right = x0 + width_to(r.end) - shift;
            let button = Rect::from_min_max(
                egui::pos2((left - 3.0).max(from), rect.top() + 4.0),
                egui::pos2(right + 3.0, rect.bottom() - 4.0),
            );
            if button.right() <= from {
                continue;
            }
            if left >= from && first_whole.is_none() {
                first_whole = Some(i);
            }
            let resp = ui.interact(button, id.with(("name", i)), Sense::click());
            if resp.hovered() && (crumbs[i].opens || i == last) {
                ui.painter()
                    .with_clip_rect(clip)
                    .rect_filled(button, 6.0, p.control_hover);
            }
            let color = if i == last { p.text } else { p.text_secondary };
            ui.painter().with_clip_rect(clip).text(
                egui::pos2(left, rect.center().y),
                Align2::LEFT_CENTER,
                &text[r.clone()],
                font.clone(),
                color,
            );
            if resp.clicked() {
                clicked = Some(i);
            }
            // The separator after it: a chevron in the room the field gives its slash.
            if let Some(next) = ranges.get(i + 1).filter(|next| next.start > r.end) {
                let a = x0 + width_to(r.end) - shift;
                let b = x0 + width_to(next.start) + room - shift;
                let chevron = Rect::from_center_size(
                    egui::pos2((a + b) / 2.0, rect.center().y),
                    egui::Vec2::splat(8.0),
                );
                if chevron.left() >= from {
                    icon::paint_tinted(
                        ui,
                        chevron,
                        Icon::ChevronRight,
                        p.text_secondary.gamma_multiply(0.6),
                    );
                }
            }
        }
        // The folders that can't be seen whole: a menu behind the "…", nearest first.
        if shift > 0.0 {
            let more = Rect::from_min_max(
                egui::pos2(x0 - 3.0, rect.top() + 4.0),
                egui::pos2(x0 + dots - 2.0, rect.bottom() - 4.0),
            );
            let resp = ui.interact(more, id.with("more"), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(more, 6.0, p.control_hover);
            }
            ui.painter().text(
                more.center(),
                Align2::CENTER_CENTER,
                "\u{2026}",
                font.clone(),
                p.text_secondary,
            );
            let popup = id.with("more_menu");
            if resp.clicked() {
                ui.memory_mut(|m| m.toggle_popup(popup));
            }
            let hidden = first_whole.unwrap_or(last);
            egui::popup::popup_below_widget(
                ui,
                popup,
                &resp,
                egui::popup::PopupCloseBehavior::CloseOnClick,
                |ui| {
                    ui.set_min_width(160.0);
                    for i in (0..hidden).rev() {
                        if ui.button(&crumbs[i].name).clicked() {
                            clicked = Some(i);
                        }
                    }
                },
            );
        }
        match clicked {
            Some(i) if crumbs[i].opens => events.push(Event::ToAbove(crumbs[i].path.clone())),
            Some(_) => events.push(Event::OpenAddress),
            None if beside.clicked() => events.push(Event::OpenAddress),
            None => {}
        }
        return;
    }
    // The field: the core's text when it opens, all of it selected; and after Tab.
    let opened = state.address_openings != Some(a.openings);
    if opened {
        state.address_openings = Some(a.openings);
        state.address = a.text.clone();
    }
    let caret_to_end = match state.address_text.take() {
        Some(text) => {
            state.address = text;
            true
        }
        None => false,
    };
    // Its keys, before the field sees them: Tab takes the chosen offer (and never moves on), Up and Down go through the
    // offers, Return goes, also with Ctrl, which is never Export here, and Esc closes it.
    let mut went = false;
    if ui.memory(|m| m.has_focus(id)) {
        use egui::{Key, Modifiers};
        let (tab, up, down, enter, esc) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::Tab),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter)
                    || i.consume_key(Modifiers::COMMAND, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if tab {
            events.push(Event::AddressComplete);
        }
        if up || down {
            events.push(Event::AddressMove(up));
        }
        if enter {
            events.push(Event::AddressGo);
            went = true;
        }
        if esc {
            events.push(Event::CloseAddress);
            went = true;
        }
    }
    // Where the names were, with the folder in front: each separator has a chevron's room in it, so that the names
    // don't move (the owner, 2026-12-30).
    address_folder(ui, rect);
    let inner = Rect::from_min_max(
        egui::pos2(rect.left() + ADDRESS_TEXT, rect.top()),
        egui::pos2(rect.right() - ADDRESS_EDGE, rect.bottom()),
    );
    let font = FontId::proportional(TEXT);
    let room = separator_room(ui, &font);
    let ink = p.text;
    // Keep one line at its full width, as for the crumbs. TextEdit scrolls to the caret.
    let mut layouter = move |ui: &egui::Ui, text: &str, _: f32| {
        let job = spaced_job(text, &font, ink, room);
        ui.fonts(|f| f.layout_job(job))
    };
    let edit = egui::TextEdit::singleline(&mut state.address)
        .id(id)
        .frame(false)
        .margin(egui::Margin::ZERO)
        .layouter(&mut layouter)
        .desired_width(inner.width())
        .vertical_align(egui::Align::Center);
    let resp = ui.put(inner, edit);
    if opened || caret_to_end {
        let mut s = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        let n = state.address.chars().count();
        let from = if opened { 0 } else { n };
        s.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(from),
            egui::text::CCursor::new(n),
        )));
        s.store(ui.ctx(), id);
        resp.request_focus();
    }
    if resp.changed() {
        events.push(Event::AddressTyped(state.address.clone()));
    }
    // A click somewhere else closes it; on an offer it's that offer's.
    let on_offers = ui
        .input(|i| i.pointer.interact_pos())
        .zip(state.offers_rect)
        .is_some_and(|(at, r)| r.contains(at));
    if resp.lost_focus() && !went && !on_offers {
        events.push(Event::CloseAddress);
    }
    if on_offers && resp.lost_focus() {
        resp.request_focus();
    }
    state.address_focused = resp.has_focus() || opened;
    // The offers below it, over the list: eight at most, then it scrolls; or why Return led nowhere.
    if a.offers.is_empty() && a.trouble.is_empty() && !a.looking {
        state.offers_rect = None;
        return;
    }
    let shown = egui::Area::new(id.with("offers"))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2(rect.left(), rect.bottom() + 2.0))
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style())
                .fill(p.card)
                .stroke(Stroke::new(1.0_f32, p.card_stroke))
                .inner_margin(egui::Margin::same(3.0))
                .show(ui, |ui| {
                    ui.set_width(rect.width() - 6.0);
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    // Return a while ago, and the drive hasn't answered yet.
                    if a.looking {
                        let (row, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 26.0),
                            Sense::hover(),
                        );
                        ui.painter().text(
                            egui::pos2(row.left() + 8.0, row.center().y),
                            Align2::LEFT_CENTER,
                            blaze_app_core::app_core_impl::browse_address::LOOKING,
                            FontId::proportional(TEXT),
                            p.text,
                        );
                        return;
                    }
                    if !a.trouble.is_empty() {
                        let (row, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 26.0),
                            Sense::hover(),
                        );
                        let sign = Rect::from_center_size(
                            egui::pos2(row.left() + 14.0, row.center().y),
                            egui::Vec2::splat(13.0),
                        );
                        icon::paint_tinted(
                            ui,
                            sign,
                            Icon::Warning,
                            Color32::from_rgb(0xE8, 0x96, 0x3C),
                        );
                        ui.painter().text(
                            egui::pos2(sign.right() + 8.0, row.center().y),
                            Align2::LEFT_CENTER,
                            a.trouble,
                            FontId::proportional(TEXT),
                            p.text,
                        );
                        return;
                    }
                    // As tall as its rows, up to eight; then it scrolls.
                    let tall = a.offers.len().min(8) as f32 * 26.0;
                    egui::ScrollArea::vertical()
                        .max_height(tall)
                        .min_scrolled_height(tall)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for (i, name) in a.offers.iter().enumerate() {
                                let (row, resp) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), 26.0),
                                    Sense::click(),
                                );
                                let chosen = a.chosen == Some(i);
                                if chosen || resp.hovered() {
                                    ui.painter().rect_filled(row, 4.0, p.control_hover);
                                }
                                if chosen && state.offers_version != Some(a.version) {
                                    resp.scroll_to_me(None);
                                }
                                ui.painter().with_clip_rect(row).text(
                                    egui::pos2(row.left() + 8.0, row.center().y),
                                    Align2::LEFT_CENTER,
                                    name,
                                    FontId::proportional(TEXT),
                                    p.text,
                                );
                                if chosen {
                                    ui.painter().text(
                                        egui::pos2(row.right() - 8.0, row.center().y),
                                        Align2::RIGHT_CENTER,
                                        "Tab or Enter",
                                        FontId::proportional(TEXT - 1.0),
                                        p.text_secondary,
                                    );
                                }
                                if resp.clicked() {
                                    events.push(Event::AddressPick(i));
                                }
                            }
                        });
                });
        });
    state.offers_version = Some(a.version);
    state.offers_rect = Some(shown.response.rect);
}

fn header(
    ui: &mut egui::Ui,
    p: &Palette,
    sort: blaze_app_core::browse::Sort,
    picture: f32,
    events: &mut Vec<Event>,
) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), HEADER_H), Sense::hover());
    let line = Stroke::new(1.0_f32, p.card_stroke);
    let (date_w, kind_w, size_w) = columns(r.width(), picture);
    let name_w = r.width() - date_w - kind_w - size_w - 12.0;
    let columns = [
        ("Name", SortBy::Name, r.left(), name_w, Align2::LEFT_CENTER),
        (
            "Date modified",
            SortBy::Modified,
            r.left() + name_w,
            date_w,
            Align2::LEFT_CENTER,
        ),
        (
            "Type",
            SortBy::Kind,
            r.left() + name_w + date_w,
            kind_w,
            Align2::LEFT_CENTER,
        ),
        (
            "Size",
            SortBy::Size,
            r.left() + name_w + date_w + kind_w,
            size_w,
            Align2::RIGHT_CENTER,
        ),
    ];
    for (i, (title, by, x, w, align)) in columns.into_iter().enumerate() {
        if w <= 0.0 {
            continue; // no room for it
        }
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

/// The sidebar's width at first and at least, in points, and the room the rows keep beside it.
const SIDE_W: f32 = 150.0;
const SIDE_LEAST: f32 = 110.0;
const ROWS_LEAST: f32 = 190.0;
/// The line between the sidebar and the rows, which can be dragged.
const SPLIT: f32 = 6.0;
const SIDE_ROW_H: f32 = 24.0;

/// The sidebar, as the Windows pane and the Mac's have it: the pins, the user's own folders, the drives, then the
/// folders around the one listed, from the core's tree.
fn sidebar(
    ui: &mut egui::Ui,
    p: &Palette,
    core: &AppCore,
    state: &mut EguiBrowse,
    view: &blaze_app_core::browse::View,
    events: &mut Vec<Event>,
) -> Option<Rect> {
    // The places are read now and then, as a drive can come and go; nothing in them asks a drive anything.
    let stale = state
        .places_at
        .is_none_or(|at| at.elapsed() > std::time::Duration::from_secs(3));
    if stale {
        state.places = (browse_places::favorites(), browse_places::drives());
        state.places_at = Some(std::time::Instant::now());
    }
    let pins = core.browse_pins().to_vec();
    let here = view.folder.clone();
    // What's viewed together: one row above the part that scrolls, always in sight while it's there (the owner,
    // 2026-12-30: scrolled down, he never saw it come), as the Mac's.
    if let Some(v) = core.browse_viewing() {
        // One block with Checked, with one line below both, as on the Mac.
        viewing_row(ui, p, &v, core.browse_checked().count == 0, events);
    }
    // And Checked below it, while something is checked: one block of pinned rows (JD, 2026-12-31).
    checked_row(ui, p, core, events);
    let out = egui::ScrollArea::vertical()
        .id_salt("browse_side")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            if !pins.is_empty() {
                section(ui, p, "Pinned");
                for pin in &pins {
                    let name = browse_places::pin_name(pin);
                    let on = here.as_ref() == Some(pin);
                    let resp = ui.scope(|ui| {
                        // Gray: its network drive isn't connected.
                        if core.browse_away(pin).is_some() {
                            ui.multiply_opacity(0.5);
                        }
                        side_row(ui, p, Icon::Pin, &name, 0.0, on, None)
                    });
                    let resp = resp.inner;
                    place_clicked(&resp.row, pin, here.as_ref() == Some(pin), events);
                    pin_menu(&resp.row, pin, true, events);
                }
            }
            let (favorites, drives) = state.places.clone();
            for (title, places) in [("Favorites", favorites), ("Drives", drives)] {
                // Checked is a pinned row above the part that scrolls (JD, 2026-12-31), not under Favorites.
                if places.is_empty() {
                    continue;
                }
                section(ui, p, title);
                for place in &places {
                    let glyph = match place.kind {
                        browse_places::Kind::Home => Icon::Home,
                        browse_places::Kind::Folder => Icon::Folder,
                        _ => Icon::Drive,
                    };
                    let on = here.as_ref() == Some(&place.path);
                    let resp = side_row(ui, p, glyph, &place.name, 0.0, on, None);
                    place_clicked(&resp.row, &place.path, on, events);
                    pin_menu(&resp.row, &place.path, pins.contains(&place.path), events);
                }
                // Last among the drives (task #432), and the same words as in the Go menu.
                if title == "Drives" {
                    let words = crate::menu::CONNECT_TO_SERVER;
                    let resp = side_row(ui, p, Icon::Network, words, 0.0, false, None);
                    if resp.row.clicked() {
                        events.push(Event::ConnectToServer);
                    }
                }
            }
            let rows = core.browse_tree_rows();
            let above = core.browse_tree_above();
            let eye = core.browse_eye_in_tree();
            if rows.is_empty() && above.is_none() {
                return;
            }
            section(ui, p, "Folders");
            if let Some(name) = above {
                let resp = side_row(ui, p, Icon::ChevronUp, &name, 0.0, false, None);
                if resp.row.clicked() {
                    events.push(Event::TreeClick {
                        path: None,
                        here: false,
                    });
                }
            }
            for r in rows.iter() {
                let indent = r.depth as f32 * 12.0;
                let arrow = r.has_children.then_some(r.expanded);
                let glyph = if r.is_archive {
                    Icon::Archive
                } else {
                    Icon::Folder
                };
                let resp = side_row(ui, p, glyph, &r.name, indent, r.is_current, arrow);
                if eye.as_deref() == Some(&*r.path) {
                    side_eye(ui, p, &resp, resp.row.rect.right() - 4.0);
                }
                let path = r.path.to_path_buf();
                if resp.arrow {
                    events.push(Event::TreeToggle(path.clone()));
                } else if resp.row.double_clicked() {
                    events.push(Event::TreeOpen {
                        path: path.clone(),
                        here: r.is_current,
                    });
                } else if resp.row.clicked() {
                    events.push(Event::TreeClick {
                        path: Some(path.clone()),
                        here: r.is_current,
                    });
                }
                pin_menu(&resp.row, &path, pins.contains(&path), events);
            }
        });
    scroll_bar(ui, &out)
}

/// The pinned Checked row (JD, 2026-12-31), below Viewing's, while something is checked: a check in a disc of the accent,
/// "Checked", how many, and an x that unchecks them all at once, with Undo and without a question. A click lists them; its
/// right-click has Uncheck All too.
fn checked_row(ui: &mut egui::Ui, p: &Palette, core: &AppCore, events: &mut Vec<Event>) {
    let c = core.browse_checked();
    if c.count == 0 {
        return;
    }
    let (strip, row) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), Sense::click());
    let inner = strip.shrink2(egui::vec2(5.0, 4.0));
    if c.here {
        ui.painter().rect_filled(inner, 6.0, p.control_hover);
    }
    let disc = Rect::from_center_size(
        egui::pos2(inner.left() + 13.0, inner.center().y),
        egui::Vec2::splat(14.0),
    );
    ui.painter()
        .circle_filled(disc.center(), disc.width() / 2.0, p.accent);
    icon::paint_tinted(ui, disc.shrink(3.0), Icon::Check, Color32::WHITE);
    let x = Rect::from_center_size(
        egui::pos2(inner.right() - 10.0, inner.center().y),
        egui::vec2(16.0, 20.0),
    );
    let font = FontId::proportional(TEXT);
    let count = ui.painter().text(
        egui::pos2(x.left() - 4.0, inner.center().y),
        Align2::RIGHT_CENTER,
        browse_pane::group(c.count),
        FontId::proportional(TEXT - 1.0),
        p.text_secondary,
    );
    let words = Rect::from_min_max(
        egui::pos2(disc.right() + 7.0, inner.top()),
        egui::pos2(count.left() - 4.0, inner.bottom()),
    );
    let name = ui.painter().layout_no_wrap("Checked".into(), font, p.text);
    ui.painter().with_clip_rect(words).galley(
        egui::pos2(words.left(), words.center().y - name.size().y / 2.0),
        name,
        p.text,
    );
    let close = ui.interact(x, ui.id().with("browse_uncheck_all"), Sense::click());
    icon::paint_tinted(
        ui,
        x.shrink2(egui::vec2(4.0, 6.0)),
        Icon::Xmark,
        p.text_secondary,
    );
    if close.on_hover_text("Uncheck All").clicked() {
        events.push(Event::UncheckAll);
    } else if row
        .clone()
        .on_hover_text("All files you've checked, in any folder")
        .clicked()
    {
        events.push(Event::ToChecked);
    }
    row.context_menu(|ui| {
        if ui.button("Uncheck All").clicked() {
            events.push(Event::UncheckAll);
            ui.close_menu();
        }
    });
    ui.painter().hline(
        strip.x_range(),
        strip.bottom() - 0.5,
        Stroke::new(1.0_f32, p.card_stroke),
    );
}

/// A heading in the sidebar.
fn section(ui: &mut egui::Ui, p: &Palette, title: &str) {
    ui.add_space(6.0);
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), Sense::hover());
    ui.painter().text(
        egui::pos2(r.left() + PAD, r.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(TEXT - 1.0),
        p.text_secondary,
    );
}

struct SideRow {
    row: egui::Response,
    /// Its arrow was clicked.
    arrow: bool,
    /// Where its name ends.
    name_end: f32,
}

/// `text` as it fits in `room`, with an ellipsis at the end when it doesn't.
fn fit_end(text: &str, room: f32, wide: impl Fn(&str) -> f32) -> String {
    if wide(text) <= room {
        return text.to_string();
    }
    let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    for &end in ends.iter().rev() {
        let short = format!("{}\u{2026}", &text[..end]);
        if wide(&short) <= room {
            return short;
        }
    }
    "\u{2026}".to_string()
}

/// The eye after a sidebar row's name: where the viewer is, as the list marks the photo on screen. Left out where
/// there's no room for it before `right`.
fn side_eye(ui: &egui::Ui, p: &Palette, row: &SideRow, right: f32) {
    let at = Rect::from_center_size(
        egui::pos2(row.name_end + 12.0, row.row.rect.center().y),
        egui::Vec2::splat(12.0),
    );
    if at.right() <= right {
        icon::paint_tinted(ui, at, Icon::Eye, p.text);
    }
}

/// One row of the sidebar: an arrow when it can be opened (`Some(open)`), an icon and a name, cut off when long.
fn side_row(
    ui: &mut egui::Ui,
    p: &Palette,
    glyph: Icon,
    name: &str,
    indent: f32,
    on: bool,
    arrow: Option<bool>,
) -> SideRow {
    let (cell, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), SIDE_ROW_H), Sense::hover());
    let mut row = ui.interact(
        cell,
        ui.id().with(("side", name, indent as i32)),
        Sense::click(),
    );
    if on {
        let fill = if p.dark {
            Color32::from_gray(0x3a)
        } else {
            Color32::from_gray(0xd9)
        };
        ui.painter()
            .rect_filled(cell.shrink2(egui::vec2(2.0, 1.0)), 4.0, fill);
    } else if row.hovered() {
        let hover = if p.dark {
            Color32::from_gray(0x2a)
        } else {
            Color32::from_gray(0xf0)
        };
        ui.painter()
            .rect_filled(cell.shrink2(egui::vec2(2.0, 1.0)), 4.0, hover);
    }
    let x = cell.left() + PAD + indent;
    let arrow_rect = Rect::from_center_size(
        egui::pos2(x + 6.0, cell.center().y),
        egui::Vec2::splat(12.0),
    );
    let mut clicked_arrow = false;
    if let Some(open) = arrow {
        let glyph = if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        icon::paint_tinted(ui, arrow_rect.shrink(2.0), glyph, p.text_secondary);
        clicked_arrow = row.clicked()
            && row
                .interact_pointer_pos()
                .is_some_and(|at| arrow_rect.expand(3.0).contains(at));
    }
    let icon_rect = Rect::from_center_size(
        egui::pos2(x + 22.0, cell.center().y),
        egui::Vec2::splat(14.0),
    );
    let tint = match glyph {
        Icon::Folder | Icon::Archive => Color32::from_rgb(0xF2, 0xB8, 0x3C),
        _ => p.text_secondary,
    };
    icon::paint_tinted(ui, icon_rect, glyph, tint);
    let text = Rect::from_min_max(
        egui::pos2(icon_rect.right() + 6.0, cell.top()),
        egui::pos2(cell.right() - 4.0, cell.bottom()),
    );
    let mut name_end = text.left();
    if text.width() > 0.0 {
        // One that's too long ends with an ellipsis, and the pointer shows all of it.
        let format = egui::text::TextFormat::simple(FontId::proportional(TEXT), p.text);
        let mut job = egui::text::LayoutJob::single_section(name.to_string(), format);
        job.wrap = egui::text::TextWrapping::truncate_at_width(text.width());
        let galley = ui.fonts(|f| f.layout_job(job));
        if galley.elided {
            row = row.on_hover_text(name);
        }
        name_end = (text.left() + galley.size().x).min(text.right());
        ui.painter().with_clip_rect(text).galley(
            egui::pos2(text.left(), cell.center().y - galley.size().y / 2.0),
            galley,
            p.text,
        );
    }
    SideRow {
        row,
        arrow: clicked_arrow,
        name_end,
    }
}

/// A click on a place lists it; a double-click views it, as in the tree.
fn place_clicked(
    row: &egui::Response,
    path: &std::path::Path,
    here: bool,
    events: &mut Vec<Event>,
) {
    if row.double_clicked() {
        events.push(Event::TreeOpen {
            path: path.to_path_buf(),
            here,
        });
    } else if row.clicked() {
        events.push(Event::TreeClick {
            path: Some(path.to_path_buf()),
            here,
        });
    }
}

/// A right-click on a folder: pin it, or not any more.
fn pin_menu(row: &egui::Response, path: &std::path::Path, pinned: bool, events: &mut Vec<Event>) {
    row.context_menu(|ui| {
        let (words, event) = if pinned {
            ("Unpin", Event::Unpin(path.to_path_buf()))
        } else {
            ("Pin", Event::Pin(path.to_path_buf()))
        };
        if ui.button(words).clicked() {
            events.push(event);
            ui.close_menu();
        }
    });
}

/// A row's field for a new name (task #360): the part before the ending selected when it opens, what's wrong with the
/// name said under it as it's typed, Return to give it and Esc to leave it as it was.
fn name_field(
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut EguiBrowse,
    rect: Rect,
    events: &mut Vec<Event>,
) {
    let Some(n) = state.renaming.as_mut() else {
        return;
    };
    // Made of the file, not of its row: the caret stays when the row moves.
    let id = egui::Id::new(("browse_rename", &n.what));
    let edit = egui::TextEdit::singleline(&mut n.text)
        .id(id)
        .font(FontId::proportional(TEXT))
        .margin(egui::vec2(2.0, 0.0));
    let resp = ui.put(rect.shrink2(egui::vec2(0.0, 2.0)), edit);
    let fresh = std::mem::take(&mut n.fresh);
    if fresh {
        resp.request_focus();
        let end = match n.text.rfind('.') {
            Some(dot) if !n.folder && dot > 0 => n.text[..dot].chars().count(),
            _ => n.text.chars().count(),
        };
        if let Some(mut s) = egui::text_edit::TextEditState::load(ui.ctx(), id) {
            s.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(end),
            )));
            s.store(ui.ctx(), id);
        } else {
            let mut s = egui::text_edit::TextEditState::default();
            s.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(end),
            )));
            s.store(ui.ctx(), id);
        }
    }
    if resp.changed() {
        n.why = None;
    }
    // It wasn't drawn for a moment, as when the folder is read again, and egui takes the keyboard from what isn't there.
    if !resp.has_focus() && !resp.lost_focus() && ui.memory(|m| m.focused().is_none()) {
        resp.request_focus();
    }
    n.focused = resp.has_focus() || fresh;
    // Why it can't be named that, under the field, over whatever is below it.
    let trouble = n
        .why
        .clone()
        .or_else(|| blaze_app_core::name_trouble(&n.text).map(String::from));
    if let Some(why) = trouble {
        let layer = egui::LayerId::new(egui::Order::Tooltip, id.with("why"));
        let painter = ui.ctx().layer_painter(layer);
        let galley = painter.layout(why, FontId::proportional(TEXT - 1.0), Color32::WHITE, 280.0);
        let at = egui::pos2(rect.left(), rect.bottom() + 2.0);
        let back = Rect::from_min_size(at, galley.size() + egui::vec2(12.0, 8.0));
        painter.rect_filled(back, 4.0, Color32::from_rgb(0xC4, 0x2B, 0x1C));
        painter.galley(at + egui::vec2(6.0, 4.0), galley, Color32::WHITE);
    }
    let (enter, esc) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::Enter),
            i.key_pressed(egui::Key::Escape),
        )
    });
    if esc && (resp.has_focus() || resp.lost_focus()) {
        state.renaming = None;
        events.push(Event::TakeKeys(true));
    } else if resp.lost_focus() {
        // Return gives the name, and so do Tab, a click elsewhere, or another field taking the keys, as in Explorer. Losing
        // them for any other reason gives no name (Rowan, 2026-12-30: a half-typed name once went to a file that way): the
        // field takes the keys back.
        // Nor does a press that only scrolls or changes a size.
        let on_a_handle = |at: egui::Pos2| state.handles.iter().any(|h| h.contains(at));
        let (tab, pressed) = ui.input(|i| {
            let pressed = i.pointer.any_pressed();
            let at = i.pointer.interact_pos();
            (
                i.key_pressed(egui::Key::Tab),
                pressed && !at.is_some_and(on_a_handle),
            )
        });
        let elsewhere = ui.memory(|m| m.focused().is_some_and(|f| f != id));
        if enter || tab || pressed || elsewhere {
            let n = state.renaming.take().expect("renaming");
            events.push(Event::Rename {
                what: n.what,
                name: n.text,
            });
            events.push(Event::TakeKeys(true));
        } else {
            resp.request_focus();
        }
    }
    let _ = p;
}

/// The Viewing row: the stack in the accent, "Viewing" in grey, what's viewed in the text colour, its x always there, a thin
/// line below, and grey behind it while Browse lists them. A click lists them; the x goes back to the folder from before.
fn viewing_row(
    ui: &mut egui::Ui,
    p: &Palette,
    v: &blaze_app_core::app_core_impl::browse_viewing::Viewing,
    line: bool,
    events: &mut Vec<Event>,
) {
    let (strip, row) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), Sense::click());
    let inner = strip.shrink2(egui::vec2(5.0, 4.0));
    if v.here {
        ui.painter().rect_filled(inner, 6.0, p.control_hover);
    }
    let icon_at = Rect::from_center_size(
        egui::pos2(inner.left() + 13.0, inner.center().y),
        egui::Vec2::splat(15.0),
    );
    icon::paint_tinted(ui, icon_at, Icon::Images, p.accent);
    let x = Rect::from_center_size(
        egui::pos2(inner.right() - 10.0, inner.center().y),
        egui::vec2(16.0, 20.0),
    );
    let font = FontId::proportional(TEXT);
    let words = Rect::from_min_max(
        egui::pos2(icon_at.right() + 6.0, inner.top()),
        egui::pos2(x.left() - 2.0, inner.bottom()),
    );
    let lead = ui
        .painter()
        .layout_no_wrap("Viewing".into(), font.clone(), p.text_secondary);
    let name = ui
        .painter()
        .layout_no_wrap(v.name.clone(), font.clone(), p.text);
    let mut at = words.left();
    // "Viewing" first, if both fit; otherwise only what's viewed.
    if lead.size().x + 4.0 + name.size().x <= words.width() {
        let w = lead.size().x;
        ui.painter().galley(
            egui::pos2(at, words.center().y - lead.size().y / 2.0),
            lead,
            p.text_secondary,
        );
        at += w + 4.0;
    }
    ui.painter().with_clip_rect(words).galley(
        egui::pos2(at, words.center().y - name.size().y / 2.0),
        name,
        p.text,
    );
    let close = ui.interact(x, ui.id().with("browse_close_viewing"), Sense::click());
    icon::paint_tinted(
        ui,
        x.shrink2(egui::vec2(4.0, 6.0)),
        Icon::Xmark,
        p.text_secondary,
    );
    let tip = match &v.from {
        Some(from) => format!("Close these and go back to \u{201C}{from}\u{201D}"),
        None => "Close these".to_string(),
    };
    if close.on_hover_text(tip).clicked() {
        events.push(Event::CloseViewing);
    } else if row.on_hover_text(&v.says).clicked() {
        events.push(Event::AllOpen);
    }
    if line {
        ui.painter().hline(
            strip.x_range(),
            strip.bottom() - 0.5,
            Stroke::new(1.0_f32, p.card_stroke),
        );
    }
}

/// The foot, as on Windows: how many there are and a slider for the
/// size of the layout in view.
fn foot(
    ui: &mut egui::Ui,
    p: &Palette,
    view: &blaze_app_core::browse::View,
    says: Option<&str>,
    events: &mut Vec<Event>,
) -> Rect {
    use blaze_app_core::browse::Layout;
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), FOOT_H), Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.top(), Stroke::new(1.0_f32, p.card_stroke));
    let slider_w = 96.0;
    let slider = Rect::from_min_max(
        egui::pos2(r.right() - PAD - slider_w, r.top() + 4.0),
        egui::pos2(r.right() - PAD, r.bottom() - 4.0),
    );
    let (layout, now) = match view.layout {
        Layout::Grid => (Layout::Grid, view.grid_size),
        Layout::List => (Layout::List, view.list_size),
    };
    // Drawn as the Windows pane draws its own: a thin track, the accent up to a round knob. Clicked or dragged
    // anywhere along it.
    let range = layout.sizes();
    let (lo, hi) = (*range.start(), *range.end());
    let resp = ui.interact(slider, ui.id().with("browse_size"), Sense::click_and_drag());
    if let Some(at) = resp
        .interact_pointer_pos()
        .filter(|_| resp.dragged() || resp.clicked())
    {
        let f = ((at.x - slider.left()) / slider.width()).clamp(0.0, 1.0);
        let size = (lo + f * (hi - lo)).round();
        if (size - now).abs() >= 0.5 {
            events.push(Event::Size {
                layout,
                points: size,
            });
        }
    }
    let f = if hi > lo {
        ((now - lo) / (hi - lo)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let knob_x = slider.left() + f * slider.width();
    let y = slider.center().y;
    let painter = ui.painter();
    let track = |from: f32, to: f32, color: Color32| {
        painter.rect_filled(
            Rect::from_min_max(egui::pos2(from, y - 2.0), egui::pos2(to, y + 2.0)),
            2.0,
            color,
        );
    };
    track(slider.left(), slider.right(), p.card_stroke);
    track(slider.left(), knob_x, p.accent);
    let back = if p.dark {
        Color32::from_gray(0x2b)
    } else {
        Color32::WHITE
    };
    painter.circle(
        egui::pos2(knob_x, y),
        7.0,
        back,
        Stroke::new(1.0_f32, p.card_stroke),
    );
    let dot = if resp.hovered() || resp.dragged() {
        4.5
    } else {
        3.5
    };
    painter.circle_filled(egui::pos2(knob_x, y), dot, p.accent);
    let text_right = slider.left() - 12.0;
    let count = Rect::from_min_max(
        egui::pos2(r.left() + PAD + 4.0, r.top()),
        egui::pos2(text_right, r.bottom()),
    );
    ui.painter().with_clip_rect(count).text(
        egui::pos2(count.left(), r.center().y),
        Align2::LEFT_CENTER,
        browse_pane::foot_text(view, says),
        FontId::proportional(TEXT),
        p.text_secondary,
    );
    slider
}

/// The empty part below the rows. A click there is about the folder that's listed, as in Explorer, so nothing is selected any more, and a right-click has what can be
/// done in it.
fn beside_the_rows(
    ui: &mut egui::Ui,
    core: &AppCore,
    view: &blaze_app_core::browse::View,
    list: &Rect,
    row_h: f32,
    offset: f32,
    events: &mut Vec<Event>,
) {
    let end = (list.top() + view.rows as f32 * row_h - offset).max(list.top());
    let beside = Rect::from_min_max(egui::pos2(list.left(), end), list.max);
    if beside.height() < 1.0 {
        return;
    }
    let resp = ui.interact(beside, ui.id().with("browse_beside"), Sense::click());
    if resp.clicked() || resp.secondary_clicked() {
        events.push(Event::PickNone);
    }
    if view.folder.is_some() {
        resp.context_menu(|ui| {
            if ui.button("New folder").clicked() {
                events.push(Event::NewFolder);
                ui.close_menu();
            }
            put_items(ui, core, None, events);
            if let Some(mut all) = view.all_files {
                ui.separator();
                if ui.checkbox(&mut all, "Show all files").changed() {
                    events.push(Event::AllFiles(all));
                    ui.close_menu();
                }
            }
        });
    }
    // Why there's nothing: the folder can't be read, or nothing is checked. Otherwise what an empty folder says.
    let why = view.trouble.as_deref().unwrap_or(&view.empty);
    if !why.is_empty() {
        let words = beside.shrink2(egui::vec2(16.0, 24.0));
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(words), |ui| {
            ui.vertical_centered(|ui| {
                ui.weak(why);
                ui.add_space(8.0);
                if let Some(button) = browse_pane::UnderWords::of(view) {
                    if ui.button(button.words()).clicked() {
                        events.push(button.event());
                    }
                }
            });
        });
    }
}

/// Move and Copy for the checked files, into this folder or into the one that's listed (task #396), when there's something for them to do.
/// How high the bar for checked files is at this width of the list: one line from 440 points, as on the Mac, and two
/// below that, where Move and Copy have one of their own. Without a folder listed there are none, and it's one line.
fn checked_bar_height(width: f32, here: bool) -> f32 {
    if !here || width >= browse_pane::CHECKED_IN_LINE {
        36.0
    } else {
        66.0
    }
}

/// The bar for checked files (task #396), as the native pane and the Mac draw it: a light tint of the accent with a line
/// above, the check sign and "3 checked", Move Here, Copy Here, the trash and an x.
fn checked_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    strip: Rect,
    bar: &blaze_app_core::app_core_impl::browse_checked::CheckedBar,
    events: &mut Vec<Event>,
) {
    use browse_pane::CheckedButton;
    let mix = |a: Color32, b: Color32, t: f32| {
        let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
        Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
    };
    let dark = p.dark;
    // Over the pane's own ground (`pane`), as in the native pane.
    let back = if dark {
        Color32::from_gray(0x19)
    } else {
        Color32::WHITE
    };
    let tint = mix(back, p.accent, if dark { 0.16 } else { 0.10 });
    let painter = ui.painter_at(strip);
    painter.rect_filled(strip, 0.0, tint);
    painter.hline(
        strip.x_range(),
        strip.top(),
        Stroke::new(1.0_f32, p.card_stroke),
    );
    let (pad, row, gap) = (10.0, 24.0, 6.0);
    let one_line = strip.height() < 50.0;
    let first = strip.top() + gap;
    let line = |top: f32| egui::Rangef::new(top, top + row);
    // The check sign and the count.
    let mark = Rect::from_center_size(
        egui::pos2(strip.left() + pad + 8.0, first + row / 2.0),
        egui::Vec2::splat(16.0),
    );
    painter.circle_filled(mark.center(), 8.0, p.accent);
    icon::paint_tinted(ui, mark.shrink(4.0), Icon::Check, Color32::WHITE);
    painter.text(
        egui::pos2(mark.right() + 6.0, mark.center().y),
        egui::Align2::LEFT_CENTER,
        &bar.says,
        FontId::proportional(TEXT),
        p.text,
    );
    let x = Rect::from_x_y_ranges(strip.right() - pad - row..=strip.right() - pad, line(first));
    let ground = mix(tint, p.text, if dark { 0.12 } else { 0.07 });
    let words = browse_pane::checked_words(strip.width());
    let width_of = |w: &str| {
        ui.painter()
            .layout_no_wrap(w.to_string(), FontId::proportional(TEXT), p.text)
            .size()
            .x
            + 9.0
            + 14.0
            + 5.0
            + 9.0
    };
    // The buttons' places: in the line of the count, or on a line of their own with the trash at its end.
    let (put, trash) = if one_line {
        let trash = Rect::from_x_y_ranges(x.left() - gap - 30.0..=x.left() - gap, line(first));
        let put = bar.here.then(|| {
            let copy_w = width_of(words[1]);
            let copy = Rect::from_x_y_ranges(
                trash.left() - gap - copy_w..=trash.left() - gap,
                line(first),
            );
            let move_w = width_of(words[0]);
            let moving =
                Rect::from_x_y_ranges(copy.left() - gap - move_w..=copy.left() - gap, line(first));
            [moving, copy]
        });
        (put, trash)
    } else {
        let second = first + row + gap;
        let trash = Rect::from_x_y_ranges(
            strip.right() - pad - 30.0..=strip.right() - pad,
            line(second),
        );
        let each = (trash.left() - gap - (strip.left() + pad) - gap) / 2.0;
        let moving =
            Rect::from_x_y_ranges(strip.left() + pad..=strip.left() + pad + each, line(second));
        let copy = Rect::from_x_y_ranges(
            moving.right() + gap..=moving.right() + gap + each,
            line(second),
        );
        (Some([moving, copy]), trash)
    };
    let button = |r: Rect, id: &str, glyph: Icon, label: Option<&str>, on: bool, tip: &str| {
        let resp = ui.interact(
            r,
            ui.id().with(("checked_bar", id)),
            if on { Sense::click() } else { Sense::hover() },
        );
        let fill = if on && resp.hovered() {
            mix(ground, p.text, 0.08)
        } else {
            ground
        };
        painter.rect_filled(r, r.height() / 2.0, fill);
        let ink = if on { p.text } else { mix(ground, p.text, 0.4) };
        // The icon and the words together in the middle, as on the Mac: on a line of their own the buttons are wide.
        let glyph_at = match label {
            Some(label) => {
                let words = ui
                    .painter()
                    .layout_no_wrap(label.to_string(), FontId::proportional(TEXT), ink)
                    .size()
                    .x;
                let left = r.center().x - (14.0 + 5.0 + words) / 2.0;
                Rect::from_min_size(
                    egui::pos2(left, r.center().y - 7.0),
                    egui::Vec2::splat(14.0),
                )
            }
            None => Rect::from_center_size(r.center(), egui::Vec2::splat(14.0)),
        };
        icon::paint_tinted(ui, glyph_at, glyph, ink);
        if let Some(label) = label {
            painter.text(
                egui::pos2(glyph_at.right() + 5.0, r.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                FontId::proportional(TEXT),
                ink,
            );
        }
        resp.on_hover_text(tip).clicked()
    };
    if let Some([moving, copy]) = put {
        let all_here = blaze_app_core::app_core_impl::browse_checked::ALL_IN_HERE;
        let tips = bar
            .put
            .clone()
            .unwrap_or([all_here.to_string(), all_here.to_string()]);
        let on = bar.put.is_some();
        if button(moving, "move", Icon::Folder, Some(words[0]), on, &tips[0]) {
            events.push(Event::Checked(CheckedButton::Put { moving: true }));
        }
        if button(copy, "copy", Icon::Copy, Some(words[1]), on, &tips[1]) {
            events.push(Event::Checked(CheckedButton::Put { moving: false }));
        }
    }
    if button(trash, "trash", Icon::Trash, None, true, &bar.trash) {
        events.push(Event::Checked(CheckedButton::Trash));
    }
    let resp = ui.interact(x, ui.id().with(("checked_bar", "x")), Sense::click());
    icon::paint_tinted(
        ui,
        Rect::from_center_size(x.center(), egui::Vec2::splat(10.0)),
        Icon::Xmark,
        p.text_secondary,
    );
    if resp.on_hover_text("Uncheck All").clicked() {
        events.push(Event::Checked(CheckedButton::Uncheck));
    }
}

fn put_items(
    ui: &mut egui::Ui,
    core: &AppCore,
    into: Option<&std::path::Path>,
    events: &mut Vec<Event>,
) {
    let Some(titles) = core.browse_put_checked_titles(into) else {
        return;
    };
    ui.separator();
    for (title, moving) in titles.into_iter().zip([true, false]) {
        if ui.button(title).clicked() {
            // The folder these words name, in this same frame (Rowan).
            let into = into
                .map(std::path::Path::to_path_buf)
                .or_else(|| core.browse_put_checked_to());
            events.push(Event::PutChecked { into, moving });
            ui.close_menu();
        }
    }
}

/// Where the scroll bar of what was just drawn is, if there's more than fits.
fn scroll_bar<T>(ui: &egui::Ui, out: &egui::scroll_area::ScrollAreaOutput<T>) -> Option<Rect> {
    let (inner, style) = (out.inner_rect, &ui.spacing().scroll);
    let width = style.bar_width + style.bar_outer_margin;
    let bar = Rect::from_x_y_ranges(inner.right() - width..=inner.right(), inner.y_range());
    (out.content_size.y > inner.height()).then_some(bar)
}

fn rows(
    ui: &mut egui::Ui,
    p: &Palette,
    core: &AppCore,
    state: &mut EguiBrowse,
    view: &blaze_app_core::browse::View,
    events: &mut Vec<Event>,
) -> Option<Rect> {
    let count = view.rows;
    let version = view.version;
    // Asked once for each version of the rows: it goes over the files being viewed.
    let many = match state.many_folders {
        Some((v, many)) if v == version => many,
        _ => {
            let many = browse_pane::many_folders(core);
            state.many_folders = Some((version, many));
            many
        }
    };
    // The list's size: how large each row's picture is, and the row's height with it.
    let icon_pt = view.list_size.clamp(16.0, 64.0);
    let row_h = ROW_H.max(icon_pt + 8.0);
    let height = ui.available_height();
    let width = ui.available_width();
    let (date_w, kind_w, size_w) = columns(width, icon_pt);
    let name_w = width - date_w - kind_w - size_w - 12.0;
    let mut area = egui::ScrollArea::vertical()
        .id_salt(("browse_rows", version))
        .auto_shrink([false, false])
        .max_height(height);
    // Another list starts where the core says it was: back in a folder, at the rows that were in sight there.
    if state.shown != Some(version) {
        state.shown = Some(version);
        let top = view.top.unwrap_or(0) as f32 * row_h;
        area = area.vertical_scroll_offset(top);
        state.offset = top;
        // The focus came with the list, it didn't move: it's no reason to scroll away from there.
        state.focus = view.focus.map(|f| (version, f));
    }
    // Another size of row (Ctrl+= or the slider): the row somebody is at stays where it was on the screen.
    if state.row_h.is_some_and(|h| (h - row_h).abs() > 0.1) {
        let old = state.row_h.unwrap_or(row_h);
        let anchor = view.focus.unwrap_or_else(|| (state.offset / old) as usize);
        let on_screen = (anchor as f32 * old - state.offset).clamp(0.0, (height - row_h).max(0.0));
        let top = (anchor as f32 * row_h - on_screen).max(0.0);
        area = area.vertical_scroll_offset(top);
        state.offset = top;
    }
    state.row_h = Some(row_h);
    // What's kept in sight (the owner, 2026-12-29): while Browse has the keys, the selected row; while the photo has
    // them, the photo's row, whatever is selected. Scrolled to as far as needed to see it.
    let kept = if view.has_keys {
        view.focus
    } else {
        core.browse_follow()
            .here
            .filter(|_| core.browse_follow().version == version)
    };
    let focus = kept.map(|f| (version, f));
    if focus != state.focus {
        state.focus = focus;
        if let Some(row) = kept {
            // Only as far as needed to see it, as in Explorer.
            let top = row as f32 * row_h;
            if top < state.offset {
                area = area.vertical_scroll_offset(top);
            } else if top + row_h > state.offset + height {
                area = area.vertical_scroll_offset(top + row_h - height);
            }
        }
    }
    // While somebody types a name, the list stays where it is: a field that isn't drawn loses the keyboard for good, and what's typed goes nowhere. If its row
    // has gone out of sight, because so many files came in above it, the list goes to it.
    let naming = state.renaming.as_ref().and_then(|n| n.at);
    if let Some(at) = naming.filter(|at| at.version == version) {
        area = area.enable_scrolling(false);
        let top = at.row as f32 * row_h;
        let offset = state.offset.max(top + row_h - height).min(top);
        if (offset - state.offset).abs() > 0.1 {
            area = area.vertical_scroll_offset(offset);
        }
    }
    let mut keep = Vec::new();
    let mut range = None;
    let out = area.show_rows(ui, row_h, count, |ui, shown| {
        range = Some((shown.start, shown.end.saturating_sub(1)));
        for row in shown {
            let Some(r) = core.browse_row(row) else {
                continue;
            };
            // The row's identity is its version too: a press on a row that's replaced before the release is no click
            // on what came in its place.
            let (cell, _) = ui.allocate_exact_size(egui::vec2(width, row_h), Sense::hover());
            let resp = ui.interact(
                cell,
                egui::Id::new(("browse_row", version, row)),
                Sense::click(),
            );
            let at = At { version, row };
            let selected = r.selected;
            let painter = ui.painter();
            // A checked row looks selected too; the photo on screen has a thin outline in the accent, drawn last and
            // over the row so that the name keeps its room, unless it's all that's selected (the owner, 2026-12-29).
            let all_selected = selected && view.selected == 1;
            let outline = MARK == Mark::Outline && r.here && !all_selected;
            // As Explorer has them: the selection in the accent while Browse has the keys and in grey without, and the
            // row under the pointer fainter than either, so that it never looks like the one selected.
            if selected {
                let fill = match (view.has_keys, p.dark) {
                    (true, true) => p.accent.gamma_multiply(0.45),
                    (true, false) => p.accent.gamma_multiply(0.30),
                    (false, true) => Color32::from_gray(0x3a),
                    (false, false) => Color32::from_gray(0xd9),
                };
                painter.rect_filled(cell.shrink2(egui::vec2(2.0, 1.0)), 4.0, fill);
            } else if resp.hovered() {
                let hover = if p.dark {
                    Color32::from_gray(0x2a)
                } else {
                    Color32::from_gray(0xf0)
                };
                painter.rect_filled(cell.shrink2(egui::vec2(2.0, 1.0)), 4.0, hover);
            }
            // Folders opened in the list: what's in them is indented, and a folder has its arrow in the room before it.
            let nests = view.folders > 0 && view.layout == blaze_app_core::browse::Layout::List;
            const STEP: f32 = 16.0; // an indent, and a folder's arrow, at any size of picture
                                    // The room before the icon is a folder's arrow's, and the eye's at the photo on screen.
            let room = nests || MARK == Mark::Eye;
            let indent = (r.depth + usize::from(room)) as f32 * STEP;
            let icon_rect = Rect::from_center_size(
                egui::pos2(cell.left() + PAD + indent + icon_pt / 2.0, cell.center().y),
                egui::Vec2::splat(icon_pt),
            );
            let arrow_rect = Rect::from_center_size(
                egui::pos2(icon_rect.left() - STEP / 2.0, cell.center().y),
                egui::Vec2::splat(STEP),
            );
            if nests && r.is_folder {
                let glyph = if r.is_open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                let at = Rect::from_center_size(arrow_rect.center(), egui::Vec2::splat(8.0));
                icon::paint_tinted(ui, at, glyph, p.text_secondary);
            }
            // On a folder's row the eye goes after the name, as in the sidebar's tree (the owner, 2026-12-30).
            let eye_after_name = MARK == Mark::Eye && r.here && r.is_folder;
            if MARK == Mark::Eye && r.here && !eye_after_name {
                let at = Rect::from_center_size(arrow_rect.center(), egui::Vec2::splat(11.0));
                icon::paint_tinted(ui, at, Icon::Eye, p.text);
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
                let fit = (icon_pt / size.x.max(size.y)).min(1.0);
                let r = Rect::from_center_size(icon_rect.center(), size * fit);
                ui.painter().image(
                    tex.id(),
                    r,
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else if r.is_archive {
                icon::paint_tinted(
                    ui,
                    icon_rect.shrink(1.0),
                    Icon::Archive,
                    Color32::from_rgb(0xF2, 0xB8, 0x3C),
                );
            } else {
                icon::paint_tinted(ui, icon_rect.shrink(2.0), Icon::File, p.text_secondary);
            }
            // A check, as Explorer badges an icon: on it, so that the name keeps its room.
            if r.checked {
                let side = (icon_pt * 0.6).clamp(9.0, 14.0);
                let badge = Rect::from_min_size(
                    egui::pos2(
                        icon_rect.right() - side * 0.8,
                        icon_rect.bottom() - side * 0.8,
                    ),
                    egui::Vec2::splat(side),
                );
                ui.painter()
                    .circle_filled(badge.center(), side / 2.0, p.accent);
                icon::paint_tinted(ui, badge.shrink(side * 0.22), Icon::Check, Color32::WHITE);
            }
            let painter = ui.painter();
            let font = FontId::proportional(TEXT);
            let name = browse_pane::listed_name(core, row, &r, many);
            let name_rect = Rect::from_min_max(
                egui::pos2(icon_rect.right() + 6.0, cell.top()),
                egui::pos2(cell.left() + name_w - 4.0, cell.bottom()),
            );
            let editing = state
                .renaming
                .as_ref()
                .is_some_and(|n| n.at == Some(At { version, row }));
            if editing {
                name_field(ui, p, state, name_rect, events);
            } else {
                const EYE: f32 = 18.0;
                let name = match eye_after_name {
                    // Shortened at the end for the eye, if it has to be.
                    true => fit_end(&name, name_rect.width() - EYE, |t| {
                        painter
                            .layout_no_wrap(t.to_string(), font.clone(), p.text)
                            .size()
                            .x
                    }),
                    false => name,
                };
                let galley = painter.layout(name, font.clone(), p.text, f32::INFINITY);
                let mut name_end = name_rect.left() + galley.size().x;
                if eye_after_name {
                    let at = Rect::from_center_size(
                        egui::pos2(name_end + EYE / 2.0, cell.center().y),
                        egui::Vec2::splat(11.0),
                    );
                    icon::paint_tinted(ui, at, Icon::Eye, p.text);
                    name_end += EYE;
                }
                let clipped = painter.with_clip_rect(name_rect);
                clipped.galley(
                    egui::pos2(name_rect.left(), cell.center().y - galley.size().y / 2.0),
                    galley,
                    p.text,
                );
                // How much is in a folder, in grey: at the end of its name's column where there's room after the
                // name, otherwise on its icon. The name is never cut shorter for it.
                if let Some(n) = core.browse_count(row).filter(|_| r.is_folder) {
                    let words = crate::browse_pane::group(n);
                    let count = painter.layout_no_wrap(words, font.clone(), p.text_secondary);
                    if name_end + 12.0 + count.size().x <= name_rect.right() {
                        painter.galley(
                            egui::pos2(
                                name_rect.right() - count.size().x,
                                cell.center().y - count.size().y / 2.0,
                            ),
                            count,
                            p.text_secondary,
                        );
                    } else {
                        let small = painter.layout_no_wrap(
                            crate::browse_pane::group(n),
                            FontId::proportional(9.0),
                            p.text_secondary,
                        );
                        let back = Rect::from_min_size(
                            egui::pos2(
                                icon_rect.right() - small.size().x - 1.0,
                                icon_rect.bottom() - small.size().y,
                            ),
                            small.size() + egui::vec2(3.0, 0.0),
                        );
                        let fill = if p.dark {
                            Color32::from_gray(0x19)
                        } else {
                            Color32::WHITE
                        };
                        painter.rect_filled(back, 2.0, fill);
                        painter.galley(back.min + egui::vec2(1.5, 0.0), small, p.text_secondary);
                    }
                }
            }
            let painter = ui.painter();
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
                egui::pos2(cell.left() + name_w + date_w + PAD, cell.top()),
                egui::pos2(cell.left() + name_w + date_w + kind_w - 2.0, cell.bottom()),
            );
            if kind_w > 0.0 {
                painter.with_clip_rect(kind_rect).text(
                    egui::pos2(kind_rect.left(), cell.center().y),
                    Align2::LEFT_CENTER,
                    kind.as_str(),
                    font.clone(),
                    p.text_secondary,
                );
            }
            if let Some(f) = core.browse_facts(row) {
                if let Some(m) = f.modified.filter(|_| date_w > 0.0) {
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
                if let Some(size) = f.size.filter(|_| size_w > 0.0) {
                    painter.text(
                        egui::pos2(
                            cell.left() + name_w + date_w + kind_w + size_w - PAD,
                            cell.center().y,
                        ),
                        Align2::RIGHT_CENTER,
                        browse_pane::at_least(browse_pane::explorer_kb(size), f.more),
                        font,
                        p.text_secondary,
                    );
                }
            }
            if outline {
                ui.painter().rect_stroke(
                    cell.shrink2(egui::vec2(2.0, 1.0)),
                    4.0,
                    Stroke::new(1.5_f32, p.accent),
                );
            }
            let on_arrow = nests
                && r.is_folder
                && resp
                    .interact_pointer_pos()
                    .is_some_and(|p| arrow_rect.expand(2.0).contains(p));
            // One of several selected means all of them: the dialog (task #369). Otherwise that row alone.
            let picked = match r.selected && view.selected > 1 {
                true => {
                    let key = (version, view.selected);
                    match state.picked {
                        Some((k, picked)) if k == key => picked,
                        _ => {
                            let picked = (core.browse_trash_count(), core.browse_picks_folders());
                            state.picked = Some((key, picked));
                            picked
                        }
                    }
                }
                false => (1, r.is_folder),
            };
            // Check or Uncheck: for the selected files this is one of, or for this file alone.
            let check = match r.selected && view.selected > 1 {
                true => {
                    let key = (version, view.selected, view.checked);
                    let (files, all) = match state.check_picked {
                        Some((k, c)) if k == key => c,
                        _ => {
                            let c = core.browse_check_count();
                            state.check_picked = Some((key, c));
                            c
                        }
                    };
                    browse_pane::check_words(files, all)
                }
                false => browse_pane::check_words(1, r.checked),
            };
            // What Delete in its menu is about, from when it opens (AppCore::browse_to_trash): the menu can stay open
            // while the rows or the selection change.
            if resp.secondary_clicked() {
                state.trash_menu = Some((at, core.browse_to_trash(at)));
            }
            let trash = state
                .trash_menu
                .as_ref()
                .filter(|(a, _)| *a == at)
                .and_then(|(_, t)| t.clone());
            resp.context_menu(|ui| {
                for (item, label) in browse_pane::rename_items(picked.0, picked.1) {
                    if ui.button(label).clicked() {
                        if !r.selected {
                            events.push(Event::Click(at));
                        }
                        events.push(match item {
                            browse_pane::RenameItem::One => Event::NamePicked,
                            browse_pane::RenameItem::Many => Event::RenameMany,
                        });
                        ui.close_menu();
                    }
                }
                // A folder in an archive has its size already.
                if picked.1 && !r.folder.is_empty() && ui.button("Calculate size").clicked() {
                    if !r.selected {
                        events.push(Event::Click(at));
                    }
                    events.push(Event::CalculateSize);
                    ui.close_menu();
                }
                if ui.button("New folder").clicked() {
                    events.push(Event::NewFolder);
                    ui.close_menu();
                }
                if let Some(folder) = core.browse_path(row).filter(|_| r.is_folder) {
                    put_items(ui, core, Some(folder), events);
                }
                // The last file command, after a line, as Explorer has it.
                if let Some(these) = &trash {
                    ui.separator();
                    if ui
                        .button(browse_pane::delete_words(these.count()))
                        .clicked()
                    {
                        events.push(Event::TrashThese(these.clone()));
                        ui.close_menu();
                    }
                }
                // A file's Check, and Select Checked Files right below it while some rows are checked (the owner,
                // 2026-12-29); for a folder after a line.
                if !r.is_folder || view.checked > 0 {
                    ui.separator();
                }
                let hint = crate::menu::check_hint(&core.keymap);
                if !r.is_folder
                    && ui
                        .add(egui::Button::new(&check).shortcut_text(hint))
                        .clicked()
                {
                    if !r.selected {
                        events.push(Event::Click(at));
                    }
                    events.push(Event::CheckPicked);
                    ui.close_menu();
                }
                if view.checked > 0 && ui.button("Select Checked Files").clicked() {
                    events.push(Event::SelectChecked);
                    ui.close_menu();
                }
            });
            if on_arrow && resp.clicked() {
                events.push(Event::SetOpen {
                    at,
                    open: !r.is_open,
                });
            } else if resp.double_clicked()
                && state.last_click.is_some_and(|(v, r, when)| {
                    (v, r) == (version, row)
                        && when.elapsed() < std::time::Duration::from_millis(500)
                })
            {
                events.push(Event::Open(at));
            } else if resp.clicked() {
                state.last_click = Some((version, row, std::time::Instant::now()));
                // As in Explorer: Ctrl adds a row or takes it away, Shift reaches from the last one clicked, and
                // Ctrl+Shift keeps what was selected too.
                // egui hears of these keys only while somebody types in a field, so the core says whether they're down.
                let m = core.mods;
                events.push(match (m.ctrl, m.shift) {
                    (_, true) => Event::Pick {
                        at,
                        how: Pick::Through { keep: m.ctrl },
                    },
                    (true, false) => Event::Pick {
                        at,
                        how: Pick::Toggle,
                    },
                    (false, false) => Event::Click(at),
                });
            }
        }
    });
    state.offset = out.state.offset.y;
    beside_the_rows(ui, core, view, &out.inner_rect, row_h, state.offset, events);
    if let Some((first, last)) = range.filter(|_| count > 0) {
        if state.in_view != Some((version, first, last)) {
            state.in_view = Some((version, first, last));
            events.push(Event::InView {
                first: At {
                    version,
                    row: first,
                },
                last: At { version, row: last },
                pixels: (icon_pt * ui.ctx().pixels_per_point()).round() as u32,
            });
        }
    }
    state.textures.retain(|k, _| keep.contains(k));
    if state.dates.len() > 4096 {
        state.dates.retain(|(v, _), _| *v == version);
    }
    scroll_bar(ui, &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A click on the address bar changes nothing but its separators: the field's text has each name where the names were
    /// (the owner, 2026-12-30: "less layout shift"). Measured in what egui draws, to within a point, as Rowan's Mac test
    /// does in pixels.
    /// The bar for checked files (task #396) is there while something is checked, with the core's words; with the files
    /// in this folder already Move and Copy are there too, and say Here at this width. Gone when nothing is checked.
    #[test]
    fn the_bar_for_checked_files_comes_and_goes() {
        let mut b = Bench::new(3);
        b.frames();
        let has = |texts: &[(String, Vec<f32>)], what: &str| texts.iter().any(|(t, _)| t == what);
        assert!(
            !has(&b.texts(), "Move Here"),
            "no bar while nothing is checked"
        );
        for name in ["pic 00.jpg", "pic 01.jpg"] {
            let at = b.row_of(name);
            b.core.browse_check(at, false);
        }
        b.frames();
        let texts = b.texts();
        for what in ["2 checked", "Move Here", "Copy Here"] {
            assert!(
                has(&texts, what),
                "{what} in {:?}",
                texts.iter().map(|t| &t.0).collect::<Vec<_>>()
            );
        }
        b.core.uncheck_all_files();
        b.frames();
        assert!(!has(&b.texts(), "2 checked"), "gone after Uncheck All");
    }

    /// Ctrl+F selects what's in the filter, as in the native pane, and what's typed after it takes its place.
    #[test]
    fn ctrl_f_selects_what_is_in_the_filter() {
        let mut b = Bench::new(3);
        b.frames();
        // Typed, the keys given away, and asked for again. Once more while it has them.
        for (words, leaves) in [("pic", true), ("ma", false), ("x", false)] {
            b.state.focus_filter = true;
            b.frame(Vec::new());
            assert!(b.state.filter_focused, "the filter has the keys");
            b.frame(vec![egui::Event::Text(words.into())]);
            assert_eq!(b.state.filter, words);
            if leaves {
                b.ctx.memory_mut(|m| m.stop_text_input());
                b.frames();
                assert!(!b.state.filter_focused);
            }
        }
    }

    #[test]
    fn the_address_bar_keeps_its_names_where_they_are() {
        let mut bench = Bench::new(2);
        bench.frames();
        let closed = bench.texts();
        let crumbs = bench.core.browse_crumbs();
        let last = crumbs.last().unwrap().name.clone();
        let named = closed
            .iter()
            .find(|(t, _)| *t == last)
            .expect("the folder's name is drawn");
        let names_at = named.1[0];
        bench.core.browse_open_address();
        bench.frames();
        let open = bench.texts();
        let path = crumbs.last().unwrap().path.display().to_string();
        let field = open
            .iter()
            .find(|(t, _)| *t == path)
            .expect("the field has the path");
        let start = path[..path.len() - last.len()].chars().count();
        let field_at = field.1[start];
        assert!(
            (names_at - field_at).abs() <= 1.0,
            "{last} at {names_at} in the names, at {field_at} in the field"
        );
        // And those before it, from the root on: "tmp" was drawn into the arrow after it (2026-12-30). On Windows the path there can be too long to be seen whole.
        if cfg!(unix) {
            let steps = crumbs.iter().map(|c| c.path.as_path());
            let (text, ranges) = browse_pane::path_pieces(steps).unwrap();
            for range in &ranges {
                let name = &text[range.clone()];
                let drawn = closed.iter().find(|(t, _)| t == name).expect(name);
                let (names_at, field_at) =
                    (drawn.1[0], field.1[text[..range.start].chars().count()]);
                assert!(
                    (names_at - field_at).abs() <= 1.0,
                    "{name}: {names_at}, {field_at}"
                );
            }
        }
    }

    /// The pane without a window: each frame gets what a mouse or a keyboard would have sent.
    struct Bench {
        ctx: egui::Context,
        core: AppCore,
        state: EguiBrowse,
        events: Vec<Event>,
        folder: tempfile::TempDir,
    }

    const SIZE: egui::Vec2 = egui::vec2(700.0, 420.0);

    impl Bench {
        fn new(files: usize) -> Self {
            // As on the window's thread. Without it, asking Windows for the name of a file's type now and then ends the program.
            #[cfg(windows)]
            let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
            let folder = tempfile::tempdir().unwrap();
            let mut core = AppCore::new_host(blaze_app_core::Viewport {
                width: 1400,
                height: 840,
                scale_factor: 1.0,
            });
            core.persist_prefs = false;
            let ctx = egui::Context::default();
            blaze_ui::install_fonts(&ctx);
            let mut bench = Bench {
                ctx,
                core,
                state: EguiBrowse::default(),
                events: Vec::new(),
                folder,
            };
            for n in 0..files {
                bench.write(&format!("pic {n:02}.jpg"));
            }
            bench.core.show_browse(true);
            let folder = bench.folder.path().to_path_buf();
            bench.core.browse_to(folder);
            bench.until(files);
            bench
        }

        fn write(&self, name: &str) {
            std::fs::write(self.folder.path().join(name), b"x").unwrap();
        }

        /// The folder has been read, and so many files are listed.
        fn until(&mut self, files: usize) {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                self.core.now = std::time::Instant::now();
                self.core.tick();
                let view = self.core.browse_view();
                if view.rows == files && !view.reading && !view.pending {
                    return;
                }
                assert!(std::time::Instant::now() < end, "{} rows", view.rows);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            // Nobody's own favorites and drives.
            self.state.places_at = Some(std::time::Instant::now());
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
                events,
                ..Default::default()
            };
            let (core, state, out) = (&self.core, &mut self.state, &mut self.events);
            let _ = (self.ctx).run(input, |ctx| pane(ctx, core, state, true, 0.0, SIZE.x, out));
        }

        fn frames(&mut self) {
            (0..4).for_each(|_| self.frame(Vec::new()));
        }

        /// One more frame, and what it drew: every text, by where its letters begin.
        fn texts(&mut self) -> Vec<(String, Vec<f32>)> {
            self.state.places_at = Some(std::time::Instant::now());
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
                ..Default::default()
            };
            let (core, state, out) = (&self.core, &mut self.state, &mut self.events);
            let full = (self.ctx).run(input, |ctx| pane(ctx, core, state, true, 0.0, SIZE.x, out));
            let mut found = Vec::new();
            for clipped in &full.shapes {
                let mut stack = vec![&clipped.shape];
                while let Some(shape) = stack.pop() {
                    match shape {
                        egui::Shape::Text(text) => {
                            let xs = text
                                .galley
                                .rows
                                .iter()
                                .flat_map(|r| r.glyphs.iter())
                                .map(|g| text.pos.x + g.pos.x)
                                .collect();
                            found.push((text.galley.text().to_string(), xs));
                        }
                        egui::Shape::Vec(shapes) => stack.extend(shapes.iter()),
                        _ => {}
                    }
                }
            }
            found
        }

        fn row_of(&self, name: &str) -> At {
            let view = self.core.browse_view();
            let row = (0..view.rows).find(|&r| self.core.browse_row(r).unwrap().name == name);
            let (version, row) = (view.version, row.unwrap());
            At { version, row }
        }

        /// Its field is open, and somebody has typed this over the name without its ending.
        fn naming(&mut self, name: &str, typed: &str) {
            let what = self.core.browse_named(self.row_of(name)).unwrap();
            self.state.renaming = Some(Renaming::new(what, name.into(), None));
            self.frames();
            for letter in typed.chars() {
                self.frame(vec![egui::Event::Text(letter.into())]);
            }
            self.events.clear();
        }

        /// It's still open with this text and the keyboard, on its file's row, and nobody got a name.
        fn is_open(&mut self, name: &str, text: &str) {
            self.frames();
            let at = self.row_of(name);
            let n = self.state.renaming.as_ref().expect("the field is open");
            assert_eq!((n.text.as_str(), n.focused, n.at), (text, true, Some(at)));
            let top = at.row as f32 * self.state.row_h.unwrap() - self.state.offset;
            assert!(
                (0.0..SIZE.y - 60.0).contains(&top),
                "its row is in sight: {top}"
            );
            assert_eq!(self.named(), None);
        }

        fn named(&self) -> Option<(String, String)> {
            self.events.iter().find_map(|e| match e {
                Event::Rename { what, name } => Some((what.name(), name.clone())),
                _ => None,
            })
        }

        /// Where the menu of kinds' button is, by where it was last drawn.
        fn kinds_button(&self) -> egui::Pos2 {
            self.state.kinds_at.unwrap().center()
        }

        /// The menu's left upper corner.
        fn kinds_corner(&self) -> egui::Pos2 {
            let x = self.state.kinds_at.unwrap().right() - crate::kinds_menu::WIDTH as f32;
            egui::pos2(x, self.state.kinds_at.unwrap().bottom() + 4.0)
        }

        fn kinds_asked(&mut self) -> Vec<crate::kinds_menu::Asked> {
            let asked = self.events.iter().filter_map(|e| match e {
                Event::Kinds(asked) => Some(*asked),
                _ => None,
            });
            asked.collect()
        }

        fn apply(&mut self) {
            for event in std::mem::take(&mut self.events) {
                browse_pane::apply(&mut self.core, event);
            }
        }

        fn press(&mut self, at: egui::Pos2) {
            self.frame(vec![egui::Event::PointerMoved(at)]);
            for pressed in [true, false] {
                let (button, modifiers) = (egui::PointerButton::Primary, Default::default());
                self.frame(vec![egui::Event::PointerButton {
                    pos: at,
                    button,
                    pressed,
                    modifiers,
                }]);
            }
        }

        fn key(&mut self, key: egui::Key) {
            for pressed in [true, false] {
                self.frame(vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Default::default(),
                }]);
            }
        }
    }

    /// Ctrl and Shift select more than one row, as in Explorer. Until 2026-12-30 they did nothing here: the pane asked egui for them, which the window doesn't tell.
    #[test]
    fn ctrl_and_shift_select_several() {
        let mut b = Bench::new(6);
        b.frames();
        let clicked = |b: &mut Bench, row: usize, ctrl: bool, shift: bool| {
            (b.core.mods.ctrl, b.core.mods.shift) = (ctrl, shift);
            b.events.clear();
            // Beside the line that the sidebar ends at.
            let long = b
                .state
                .handles
                .iter()
                .filter(|h| h.top() > 1.0 && h.height() > 100.0);
            let list_top = long.map(|h| h.top()).fold(f32::MAX, f32::min);
            let row_h = b.state.row_h.unwrap();
            // The headers are above the first row.
            b.press(egui::pos2(
                500.0,
                list_top + 26.0 + (row as f32 + 0.5) * row_h,
            ));
            let picks = b.events.iter().find_map(|e| match e {
                Event::Click(at) => Some((at.row, None)),
                Event::Pick { at, how } => Some((at.row, Some(*how))),
                _ => None,
            });
            picks.expect("a click")
        };
        let (row, how) = clicked(&mut b, 1, false, false);
        assert_eq!(how, None);
        assert_eq!(
            clicked(&mut b, 3, true, false),
            (row + 2, Some(Pick::Toggle))
        );
        let through = |keep| Some(Pick::Through { keep });
        assert_eq!(clicked(&mut b, 4, false, true).1, through(false));
        assert_eq!(clicked(&mut b, 4, true, true).1, through(true));
    }

    /// Only somebody gives a name, never what goes on around the field (task #388).
    #[test]
    fn nobody_gives_a_name_but_the_person() {
        let mut b = Bench::new(40);
        b.naming("pic 05.jpg", "Half");
        b.is_open("pic 05.jpg", "Half.jpg");
        // The wheel over the list, and a press on its scroll bar.
        let offset = b.state.offset;
        b.frame(vec![egui::Event::PointerMoved(egui::pos2(500.0, 250.0))]);
        for _ in 0..5 {
            b.frame(vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -400.0),
                modifiers: Default::default(),
            }]);
        }
        b.is_open("pic 05.jpg", "Half.jpg");
        assert_eq!(b.state.offset, offset);
        b.press(egui::pos2(SIZE.x - 9.0, 300.0));
        b.is_open("pic 05.jpg", "Half.jpg");
        // What only changes a size: the slider, the pane's edge and the line beside the sidebar.
        for at in b.state.handles.clone() {
            b.press(at.center());
            b.is_open("pic 05.jpg", "Half.jpg");
        }
        // On a PC with many drives the sidebar has a scroll bar as well.
        let handles = b.state.handles.len();
        assert!([4, 5].contains(&handles), "with the scroll bar: {handles}");
        // A frame without the pane: egui takes the keyboard from a field that isn't there.
        let _ = b.ctx.run(egui::RawInput::default(), |_| {});
        b.is_open("pic 05.jpg", "Half.jpg");
        // So many files come in above it that its row would be out of sight.
        (0..60).for_each(|n| b.write(&format!("a {n:02}.jpg")));
        b.core.browse_refresh();
        b.frames(); // while it's being read, too
        b.until(100);
        b.is_open("pic 05.jpg", "Half.jpg");
        // The caret is where it was.
        b.frame(vec![egui::Event::Text("way".into())]);
        b.is_open("pic 05.jpg", "Halfway.jpg");
        // And they go again.
        for n in 0..60 {
            std::fs::remove_file(b.folder.path().join(format!("a {n:02}.jpg"))).unwrap();
        }
        b.core.browse_refresh();
        b.until(40);
        b.is_open("pic 05.jpg", "Halfway.jpg");
        b.key(egui::Key::Enter);
        let named = Some(("pic 05.jpg".to_string(), "Halfway.jpg".to_string()));
        assert_eq!(b.named(), named);
        assert!(b.state.renaming.is_none());
    }

    #[test]
    fn a_click_elsewhere_gives_the_name_and_esc_doesnt() {
        let mut b = Bench::new(12);
        b.naming("pic 02.jpg", "Beach");
        b.press(egui::pos2(500.0, 330.0));
        let named = Some(("pic 02.jpg".to_string(), "Beach.jpg".to_string()));
        assert_eq!(b.named(), named);
        assert!(b.state.renaming.is_none());
        b.naming("pic 03.jpg", "Beach");
        b.key(egui::Key::Escape);
        b.frames();
        assert!(b.named().is_none() && b.state.renaming.is_none());
        // Its file goes away, and no other one gets the name.
        b.naming("pic 04.jpg", "Beach");
        std::fs::remove_file(b.folder.path().join("pic 04.jpg")).unwrap();
        b.core.browse_refresh();
        b.until(11);
        b.frames();
        assert!(b.named().is_none() && b.state.renaming.is_none());
    }

    /// A folder's name with the eye after it is shortened at the end when the eye needs the room, a character at a time.
    #[test]
    fn a_name_makes_room_for_the_eye() {
        let wide = |t: &str| t.chars().count() as f32;
        assert_eq!(fit_end("Trips", 10.0, wide), "Trips");
        assert_eq!(fit_end("Holiday photos", 8.0, wide), "Holiday\u{2026}");
        assert_eq!(fit_end("Ελλάδα 2024", 4.0, wide), "Ελλ\u{2026}");
        assert_eq!(fit_end("Trips", 0.5, wide), "\u{2026}");
    }

    #[test]
    fn the_name_keeps_room_and_the_type_goes_first() {
        assert_eq!(
            columns(600.0, 16.0),
            (DATE_W, KIND_W, SIZE_W),
            "all of them in a wide pane"
        );
        assert_eq!(columns(420.0, 16.0), (DATE_W, 0.0, SIZE_W), "then no type");
        assert_eq!(columns(300.0, 16.0), (DATE_W, 0.0, 0.0), "then no size");
        assert_eq!(
            columns(280.0, 16.0),
            (0.0, 0.0, 0.0),
            "the narrowest pane has the names alone"
        );
        assert_eq!(columns(380.0, 16.0), (DATE_W, 0.0, SIZE_W));
        assert_eq!(
            columns(380.0, 64.0),
            (DATE_W, 0.0, 0.0),
            "large pictures take a column's room"
        );
        for width in [280.0, 300.0, 420.0, 600.0] {
            for picture in [16.0, 40.0, 64.0] {
                let (d, k, s) = columns(width, picture);
                let name = width - d - k - s - 12.0 - (picture - 16.0);
                assert!(
                    name >= 150.0,
                    "names stay readable at {width} with {picture}"
                );
            }
        }
    }

    /// Where the menu of kinds draws these words.
    fn said(bench: &mut Bench, words: &str) -> bool {
        bench.texts().iter().any(|t| t.0 == words)
    }

    /// Two pictures, a film and a text, with the menu open.
    fn kinds_bench() -> Bench {
        blaze_app_core::text_file::switch(true);
        let mut bench = Bench::new(2);
        bench.write("clip.mp4");
        bench.write("notes.txt");
        bench.core.browse_refresh();
        bench.until(4);
        bench.frames();
        assert!(!said(&mut bench, "In the Viewer"));
        let button = bench.kinds_button();
        bench.press(button);
        assert!(said(&mut bench, "In the Viewer"));
        bench
    }

    #[test]
    fn the_menu_of_kinds_has_the_keys_and_stays_for_a_second_one() {
        use crate::kinds_menu::Asked;
        use blaze_app_core::media::Media;
        let mut bench = kinds_bench();
        assert!(bench.state.typing(), "the keys are the menu's");
        bench.events.clear();
        // All Files, Photos, and Space unchecks them.
        for key in [egui::Key::ArrowDown, egui::Key::ArrowDown, egui::Key::Space] {
            bench.key(key);
        }
        let asked = bench.kinds_asked();
        assert_eq!(asked, [Asked::List(Media::Photo, false)], "once");
        bench.apply();
        bench.until(2);
        bench.frames();
        assert!(said(&mut bench, "In the Viewer"), "it's still open");
        bench.key(egui::Key::Space);
        assert_eq!(bench.kinds_asked(), [Asked::List(Media::Photo, true)]);
        bench.apply();
        bench.key(egui::Key::ArrowRight);
        bench.key(egui::Key::Enter);
        assert_eq!(bench.kinds_asked(), [Asked::View(Media::Photo, false)]);
        assert!(!said(&mut bench, "In the Viewer"), "Return closes it");
        assert!(!bench.state.typing());
    }

    #[test]
    fn a_click_beside_the_menu_of_kinds_only_closes_it() {
        let mut bench = kinds_bench();
        bench.events.clear();
        // On the rows, far from the menu.
        bench.press(egui::pos2(300.0, 300.0));
        assert!(!said(&mut bench, "In the Viewer"));
        assert_eq!(bench.events, [], "nothing was selected or opened by it");
        let button = bench.kinds_button();
        bench.press(button);
        bench.events.clear();
        assert!(said(&mut bench, "In the Viewer"));
        bench.key(egui::Key::Escape);
        assert!(!said(&mut bench, "In the Viewer"));
        assert!(bench.events.is_empty(), "Esc is for the menu alone");
    }

    #[test]
    fn a_click_in_the_menu_of_kinds_checks_it() {
        use crate::kinds_menu::{self as model, Asked};
        use blaze_app_core::media::Media;
        let mut bench = kinds_bench();
        bench.events.clear();
        let rows = model::rows(&bench.core, bench.core.browse_view().all_files);
        let (tops, _) = model::tops(&rows);
        let video = rows.iter().position(|r| r.kind == Some(Media::Video));
        let y = tops[video.unwrap()] + model::ROW / 2.0;
        let corner = bench.kinds_corner();
        let at = |x: f64| corner + egui::vec2(x as f32, y as f32);
        bench.press(at(60.0));
        assert_eq!(bench.kinds_asked(), [Asked::List(Media::Video, false)]);
        bench.events.clear();
        bench.press(at(model::WIDTH - 20.0));
        assert_eq!(bench.kinds_asked(), [Asked::View(Media::Video, false)]);
        assert!(said(&mut bench, "In the Viewer"));
    }
}
