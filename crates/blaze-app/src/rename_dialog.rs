//! The dialog for renaming many files at once (task #369), for Windows and Linux: the Mac's sheet (`RenameSheet.swift`) in
//! blaze-ui's controls, in the same order and with the same words. The core has the files, the plan and every word that
//! depends on them; this has what somebody types, which stays while Blaze runs and is never written down.

use std::sync::Arc;

use blaze_app_core::app_core_impl::rename_many::{RenameRow, RenameView, SortRows};
use blaze_app_core::rename_many::{Capitals, Duplicates, Endings, Extras, Spot, Way};
use blaze_app_core::rename_signs::{self, Sign, Signs};
use blaze_app_core::AppCore;
use blaze_ui::icon::{self, Icon};
use blaze_ui::{Palette, CONTROL_H, SPACE_2, SPACE_3};
use egui::text::LayoutJob;
use egui::{Align2, Color32, FontId, Rect, RichText, Sense, Stroke, TextFormat};

use crate::pattern_row::PatternRow;

/// The four ways, as the Mac names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Replace,
    Add,
    Number,
    Metadata,
}

/// What the dialog wants from the core, after a frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Go,
    Cancel,
    /// The viewer shows this row's file (its number in the plan).
    Show(usize),
    /// These rows' names to the clipboard: the old and the new, or only the new (`true`).
    Copy(Vec<usize>, bool),
}

/// A field that a name can have, as Add Field lists it, with what the first file has for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldItem {
    pub group: String,
    pub id: String,
    pub label: String,
    pub example: String,
}

/// Which of the editors Add Field puts a field in: the one somebody was in last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Editor {
    #[default]
    With,
    Pattern,
}

pub struct RenameDialog {
    tab: Tab,
    find: String,
    with: String,
    regex: bool,
    match_case: bool,
    added: String,
    add_after: bool,
    name: String,
    start: String,
    digits: usize,
    pattern: String,
    /// The pattern is somebody's own, and not one of those to begin with.
    typed_pattern: bool,
    /// The pattern as text, and not as capsules.
    as_text: bool,
    skip: bool,
    capitals: Capitals,
    endings: Endings,
    only_marked: bool,
    /// The pattern as a row of pieces, while Fields is shown.
    row: PatternRow,

    view: Option<RenameView>,
    /// The rows of this plan that have been asked for, by their numbers: those in sight, and a few around them.
    rows: std::collections::HashMap<usize, RenameRow>,
    rows_for: Option<u64>,
    /// The numbers of the rows in the order the list shows them (`AppCore::rename_order`), and what it's for.
    order: Vec<usize>,
    order_for: Option<(u64, bool, SortRows, bool)>,
    sort: SortRows,
    down: bool,
    /// The selected rows, by their numbers, and where a Shift-click goes from (a place in `order`).
    selected: std::collections::BTreeSet<usize>,
    pick_from: Option<usize>,
    /// The row whose sentence is open, after a click on its word.
    said: Option<usize>,
    /// Names from the core for the clipboard, put there with the next frame.
    to_copy: Option<String>,
    /// The rows the list showed in the last frame.
    shown: std::ops::Range<usize>,
    presets: Vec<(String, String)>,
    /// What the field list shows: for the words typed in its search, or after a `%`.
    fields: Vec<FieldItem>,
    fields_for: Option<String>,
    /// All the fields these files can have, for capsules' names and for telling a field from text.
    all_fields: Vec<FieldItem>,
    /// What was asked of the core last, so that it's asked only when something changes.
    asked: Option<(Way, Extras)>,
    began: bool,
    actions: Vec<Action>,

    /// Add Field's list is open, with its search and the row the arrows are at.
    adding: bool,
    search: String,
    chosen: Option<usize>,
    /// Where Add Field puts its field, and where in it the caret was.
    editor: Editor,
    caret: Option<usize>,
    /// A `%` and some letters right before the caret in the text editor: the list follows them.
    after_percent: Option<(usize, String)>,
    focus_pattern: bool,
    /// Add Field's list opened with this frame's click.
    opened_now: bool,
    /// The text fields of the last frame: Return in one of them renames, as on the Mac.
    text_ids: Vec<egui::Id>,
    frame_ids: Vec<egui::Id>,
    /// Whether the last Return the window had went down there, or repeats.
    return_fresh: Option<bool>,
    /// The ? list of common signs is open beside Regular expression.
    signs_open: bool,
    /// Where the caret was in Find, for a sign from that list; and a caret for Find to take with the next frame.
    find_caret: Option<usize>,
    find_caret_to: Option<usize>,
    /// "Show only the marked" didn't fit beside the menus in the last frame.
    marked_below: bool,
    /// The dialog has just opened: the way's first field gets the caret.
    focus_first: bool,
    /// A dropdown (Duplicate names, Preset, Digits, where to add) was open in the last frame.
    popup_open: bool,
    /// Where Add Field's button is, and the field being typed in, for the list to open under.
    anchor: Option<Rect>,
    typing_in: Option<Rect>,
}

impl Default for RenameDialog {
    fn default() -> Self {
        Self {
            tab: Tab::default(),
            find: String::new(),
            with: String::new(),
            regex: false,
            match_case: false,
            added: String::new(),
            add_after: true,
            name: String::new(),
            start: "1".into(),
            digits: 2,
            pattern: String::new(),
            typed_pattern: false,
            as_text: false,
            skip: false,
            capitals: Capitals::Keep,
            endings: Endings::Keep,
            only_marked: false,
            row: PatternRow::default(),
            view: None,
            rows: Default::default(),
            rows_for: None,
            order: Vec::new(),
            order_for: None,
            sort: SortRows::AsListed,
            down: false,
            selected: Default::default(),
            pick_from: None,
            said: None,
            to_copy: None,
            shown: 0..40,
            presets: Vec::new(),
            fields: Vec::new(),
            fields_for: None,
            all_fields: Vec::new(),
            asked: None,
            began: false,
            actions: Vec::new(),
            adding: false,
            search: String::new(),
            chosen: None,
            editor: Editor::default(),
            caret: None,
            after_percent: None,
            focus_pattern: false,
            signs_open: false,
            find_caret: None,
            find_caret_to: None,
            marked_below: false,
            opened_now: false,
            text_ids: Vec::new(),
            frame_ids: Vec::new(),
            return_fresh: None,
            focus_first: false,
            popup_open: false,
            anchor: None,
            typing_in: None,
        }
    }
}

/// What a file's fields are called in a capsule: "Track", "ISO".
pub fn field_name(id: &str) -> String {
    if id == "iso" {
        return "ISO".into();
    }
    let mut chars = id.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

impl RenameDialog {
    /// The dialog has opened, for other files than the last time.
    pub fn begin(&mut self, core: &AppCore) {
        self.began = true;
        // Other files may be in it now, with other numbers.
        self.selected.clear();
        self.pick_from = None;
        self.said = None;
        self.order_for = None;
        // So that one can type at once, as on the Mac: in the way's first text field, or at the end of the pattern's row.
        self.focus_first = true;
        self.only_marked = false;
        self.asked = None;
        self.rows_for = None;
        self.fields_for = None;
        self.adding = false;
        self.presets = core
            .rename_presets()
            .into_iter()
            .map(|(name, pattern)| (name.to_string(), pattern.to_string()))
            .collect();
        self.all_fields = fields_of(core, "");
        let preset = self.presets.iter().any(|(_, p)| *p == self.pattern);
        if !preset && (self.pattern.is_empty() || !self.typed_pattern) {
            self.pattern = self
                .presets
                .first()
                .map(|(_, p)| p.clone())
                .unwrap_or_default();
        }
        self.row.set(&self.pattern, &self.all_fields);
    }

    /// The dialog has closed: the next one begins anew, with what was typed.
    pub fn end(&mut self) {
        self.began = false;
        self.view = None;
        self.rows.clear();
    }

    pub fn began(&self) -> bool {
        self.began
    }

    /// Whether Esc is for something open inside the dialog (its list of fields, a capsule's menu), not for the dialog.
    pub fn wants_esc(&self) -> bool {
        self.adding
            || self.after_percent.is_some()
            || self.row.menu_open()
            || self.popup_open
            || self.signs_open
    }

    /// Return went down in the dialog's window: `fresh`, or repeating, because it's held (perhaps since it opened the dialog).
    pub fn note_return(&mut self, fresh: bool) {
        self.return_fresh = Some(fresh);
    }

    /// The window's title: "Rename 12 Files".
    pub fn title(&self) -> Option<String> {
        self.view.as_ref().map(|v| v.title.clone())
    }

    /// Before each frame: what was typed goes to the core, and what it has now comes back.
    pub fn refresh(&mut self, core: &mut AppCore) {
        let wanted = (self.way(), self.extras());
        if self.asked.as_ref() != Some(&wanted) {
            core.rename_ask(wanted.0.clone(), wanted.1);
            self.asked = Some(wanted);
        }
        self.view = core.rename_view();
        let Some(view) = &self.view else {
            return;
        };
        // Back to all of them once nothing is marked any more.
        if view.marked == 0 && self.only_marked && view.trouble.is_empty() && view.can_go {
            self.only_marked = false;
        }
        if self.rows_for != Some(view.version) {
            // Files may have gone meanwhile, and the rows' numbers with them.
            if self.rows.len() != view.rows || self.selected.iter().any(|&n| n >= view.rows) {
                self.selected.clear();
                self.pick_from = None;
                self.said = None;
            }
            self.rows.clear();
            self.rows_for = Some(view.version);
            // The fields' examples come from the first file, which may only now be read.
            self.all_fields = fields_of(core, "");
            self.fields_for = None;
        }
        let order_key = (view.version, self.only_marked, self.sort, self.down);
        if self.order_for != Some(order_key) {
            self.order = core.rename_order(self.only_marked, self.sort, self.down);
            self.order_for = Some(order_key);
        }
        // Only what can be seen is asked for: a folder may have thousands, and a new plan comes with every file read.
        let count = self.order.len();
        let near = self.shown.start.saturating_sub(40)..(self.shown.end + 40).min(count);
        for at in near {
            let n = self.order[at];
            if let std::collections::hash_map::Entry::Vacant(slot) = self.rows.entry(n) {
                if let Some(row) = core.rename_row(n, false) {
                    slot.insert(row);
                }
            }
        }
        let words = match &self.after_percent {
            Some((_, typed)) => typed.clone(),
            None => self.search.clone(),
        };
        if self.fields_for.as_ref() != Some(&words) {
            self.fields = fields_of(core, &words);
            if let Some((_, typed)) = &self.after_percent {
                // Those that are called so, before those that only have to do with it.
                let typed = typed.to_lowercase();
                self.fields.sort_by_key(|f| !f.id.starts_with(&typed));
            }
            self.fields_for = Some(words);
        }
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    /// Names from the core for the clipboard (after [`Action::Copy`]).
    pub fn copy(&mut self, text: String) {
        self.to_copy = Some(text);
    }

    fn extras(&self) -> Extras {
        Extras {
            duplicates: match self.skip {
                true => Duplicates::Skip,
                false => Duplicates::Number,
            },
            capitals: self.capitals,
            endings: self.endings,
        }
    }

    fn way(&self) -> Way {
        match self.tab {
            Tab::Replace => Way::Replace {
                find: self.find.clone(),
                with: self.with.clone(),
                regex: self.regex,
                capitals: self.match_case,
            },
            Tab::Add => Way::Add {
                text: self.added.clone(),
                after: self.add_after,
            },
            Tab::Number => Way::Number {
                name: self.name.clone(),
                start: self.start.trim().parse().unwrap_or(0),
                digits: self.digits,
            },
            Tab::Metadata => Way::Pattern(self.pattern.clone()),
        }
    }

    /// Somebody is in the middle of typing a field, so there's nothing wrong yet with one that has no end.
    fn in_a_field(&self) -> bool {
        self.after_percent.is_some()
    }

    pub fn ui(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(view) = self.view.clone() else {
            egui::CentralPanel::default().show(ctx, |_| {});
            return;
        };
        // Return renames, as the default button does: from a text field or with nothing focused, and not while it repeats.
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, modifiers, .. } if !modifiers.any())
            })
        });
        // egui calls the first press this window sees fresh; the window's own message says whether it repeats.
        let fresh = pressed && std::mem::take(&mut self.return_fresh) == Some(true);
        let focused = ctx.memory(|m| m.focused());
        let list_open =
            self.adding || self.after_percent.is_some() || ctx.memory(|m| m.any_popup_open());
        if return_renames(fresh, focused, &self.text_ids, list_open) && view.can_go {
            self.actions.push(Action::Go);
        }
        let mut text_ids = Vec::new();
        egui::TopBottomPanel::bottom("rename_buttons")
            .frame(
                egui::Frame::none()
                    .fill(p.page)
                    .inner_margin(egui::Margin::symmetric(20.0, 14.0)),
            )
            .show_separator_line(false)
            .show(ctx, |ui| self.footer(ui, p, &view));
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(p.page).inner_margin(egui::Margin {
                left: 20.0,
                right: 20.0,
                top: 14.0,
                bottom: 0.0,
            }))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(SPACE_2, SPACE_2);
                // The title is the window's; below it, where these files are.
                if !view.place.is_empty() {
                    ui.add(
                        egui::Label::new(RichText::new(&view.place).color(p.text_secondary))
                            .truncate(),
                    );
                }
                let before = self.tab;
                blaze_ui::tab_bar(
                    ui,
                    p,
                    &mut self.tab,
                    0.0,
                    &[
                        (Tab::Replace, "Replace Text", None),
                        (Tab::Add, "Add Text", None),
                        (Tab::Number, "Number", None),
                        (Tab::Metadata, "From Metadata", None),
                    ],
                );
                if self.tab != before {
                    self.adding = false;
                    self.after_percent = None;
                    // Another way's first field has the keys, as when the window opens (Fabio, on the Mac).
                    self.focus_first = true;
                }
                ui.add_space(SPACE_2);
                // As tall as the tallest way, so that the list stays where it is.
                let block = 112.0;
                let top = ui.cursor().min;
                ui.allocate_ui(egui::vec2(ui.available_width(), block), |ui| {
                    ui.set_min_height(block);
                    match self.tab {
                        Tab::Replace => self.replace(ui, p),
                        Tab::Add => self.add(ui, p),
                        Tab::Number => self.number(ui, p),
                        Tab::Metadata => self.metadata(ui, p),
                    }
                    self.hint(ui, p, &view);
                });
                ui.allocate_space(egui::vec2(
                    0.0,
                    (top.y + block - ui.cursor().min.y).max(0.0),
                ));
                ui.add_space(SPACE_2);
                // "Show only the marked" goes on a line of its own when it doesn't fit beside the three menus.
                let marked_below = view.marked > 0 && self.marked_below;
                let below = if marked_below {
                    CONTROL_H + SPACE_2
                } else {
                    0.0
                };
                let list_h =
                    (ui.available_height() - CONTROL_H - 2.0 * SPACE_3 - 4.0 - below).max(80.0);
                self.list(ui, p, list_h);
                ui.add_space(SPACE_2);
                ui.horizontal(|ui| {
                    // The same three as on the Mac, each with its short label before it. Each choice in Capitals is written
                    // as it makes a name, so the menu shows what it does.
                    ui.label(RichText::new("Duplicates").color(p.text_secondary));
                    egui::ComboBox::from_id_salt("rename_duplicates")
                        .selected_text(if self.skip { "Skip" } else { "Add a number" })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.skip, false, "Add a number");
                            ui.selectable_value(&mut self.skip, true, "Skip");
                        });
                    ui.add_space(SPACE_2);
                    ui.label(RichText::new("Capitals").color(p.text_secondary));
                    egui::ComboBox::from_id_salt("rename_capitals")
                        .selected_text(self.capitals.label())
                        .show_ui(ui, |ui| {
                            for c in Capitals::ALL {
                                ui.selectable_value(&mut self.capitals, c, c.label());
                            }
                        });
                    ui.add_space(SPACE_2);
                    ui.label(RichText::new("Extension").color(p.text_secondary));
                    egui::ComboBox::from_id_salt("rename_endings")
                        .selected_text(self.endings.label())
                        .show_ui(ui, |ui| {
                            for e in Endings::ALL {
                                ui.selectable_value(&mut self.endings, e, e.label());
                            }
                        });
                    if view.marked > 0 {
                        let wide =
                            width_of(ui, &view.only_marked, &FontId::proportional(14.5)) + 40.0;
                        let fits = ui.available_width() >= wide;
                        if fits != !self.marked_below {
                            self.marked_below = !fits;
                            ui.ctx().request_repaint();
                        }
                        if fits {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.checkbox(&mut self.only_marked, &view.only_marked);
                                },
                            );
                        }
                    }
                });
                if marked_below {
                    ui.add_space(SPACE_2);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.checkbox(&mut self.only_marked, &view.only_marked);
                    });
                }
            });
        if self.adding || self.after_percent.is_some() {
            self.field_list(ctx, p);
        }
        // Esc closes an open dropdown, and only that; the next Esc is the dialog's.
        if self.popup_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.memory_mut(|m| m.close_popup());
        }
        self.popup_open = ctx.memory(|m| m.any_popup_open());
        // The text fields of this frame, for the next one's Return.
        text_ids.extend(std::mem::take(&mut self.frame_ids));
        text_ids.extend(self.row.piece_ids());
        self.text_ids = text_ids;
    }

    fn footer(&mut self, ui: &mut egui::Ui, p: &Palette, view: &RenameView) {
        ui.horizontal(|ui| {
            ui.add(
                egui::Label::new(RichText::new(&view.status).color(p.text_secondary)).truncate(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let go = ui.add_enabled_ui(view.can_go, |ui| {
                    blaze_ui::primary_button(ui, p, &view.button)
                });
                if go.inner.clicked() {
                    self.actions.push(Action::Go);
                }
                if blaze_ui::secondary_button(ui, "Cancel").clicked() {
                    self.actions.push(Action::Cancel);
                }
            });
        });
    }

    /// A field with its label above it, as on the Mac.
    fn labelled<R>(
        ui: &mut egui::Ui,
        p: &Palette,
        title: &str,
        width: f32,
        body: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.label(RichText::new(title).color(p.text_secondary).size(12.5));
            body(ui)
        })
        .inner
    }

    /// Beside labelled fields, a control without a label of its own: an empty one of the same size above it, so that it
    /// lines up with the fields (JD, 2026-12-30: a fixed gap left Add Field and "after the name" higher than the fields).
    fn unlabelled<R>(ui: &mut egui::Ui, p: &Palette, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
        ui.vertical(|ui| {
            ui.label(RichText::new(" ").color(p.text_secondary).size(12.5));
            body(ui)
        })
        .inner
    }

    fn replace(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            let button = 110.0;
            let w = ((ui.available_width() - button - 2.0 * SPACE_3) / 2.0).max(80.0);
            Self::labelled(ui, p, "Find", w, |ui| {
                let regex = self.regex;
                let mut layouter = signs_layouter(p, move |t: &str| rename_signs::find(t, regex));
                let id = egui::Id::new("rename_find");
                if let Some(caret) = self.find_caret_to.take() {
                    let mut s =
                        egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                    s.cursor.set_char_range(Some(egui::text::CCursorRange::one(
                        egui::text::CCursor::new(caret),
                    )));
                    s.store(ui.ctx(), id);
                    ui.memory_mut(|m| m.request_focus(id));
                }
                let out = blaze_ui::text_field(ui, &mut self.find, "")
                    .id(id)
                    .desired_width(w)
                    .layouter(&mut layouter)
                    .show(ui);
                if std::mem::take(&mut self.focus_first) {
                    out.response.request_focus();
                }
                if let Some(range) = &out.cursor_range {
                    self.find_caret = Some(range.primary.ccursor.index);
                }
                self.frame_ids.push(out.response.id);
            });
            ui.add_space(SPACE_3 - SPACE_2);
            Self::labelled(ui, p, "Replace with", w, |ui| {
                // A $1 has the colour of the ( ) it puts back, and is red when Find has no such ( ).
                let groups = self.regex.then(|| rename_signs::groups(&self.find));
                let stars = if self.regex {
                    0
                } else {
                    self.find.matches('*').count()
                };
                let signs = move |t: &str| rename_signs::with(t, groups, stars);
                let out = pattern_text(ui, p, &mut self.with, w, 1, "rename_with", signs);
                self.frame_ids.push(out.response.id);
                self.after_text(ui, &out, Editor::With);
            });
            ui.add_space(SPACE_3 - SPACE_2);
            Self::unlabelled(ui, p, |ui| {
                self.add_field_button(ui, Editor::With);
            });
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.match_case, "Match case");
            ui.add_space(SPACE_2);
            ui.checkbox(&mut self.regex, "Regular expression");
            self.signs_button(ui, p);
        });
    }

    /// The "?" beside Regular expression: the signs that most people need, and what they mean (task #382). A click on one
    /// puts it into Find where the caret was, and makes Find an expression.
    fn signs_button(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let size = egui::Vec2::splat(CONTROL_H * 0.62);
        let (at, button) = ui.allocate_exact_size(size, Sense::click());
        let tint = match button.hovered() || self.signs_open {
            true => p.text,
            false => p.text_secondary,
        };
        icon::paint_tinted(ui, at, Icon::Help, tint);
        let button = button.on_hover_text("Common signs in regular expressions");
        if button.clicked() {
            self.signs_open = !self.signs_open;
        }
        if !self.signs_open {
            return;
        }
        let mut chosen = None;
        let area = egui::Area::new(egui::Id::new("rename_signs"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(at.right() + SPACE_2, at.top() - SPACE_2))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).inner_margin(14.0).show(ui, |ui| {
                    ui.set_width(430.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Find looks for this in each name, and only that part is replaced. Click a sign to put it into Find.",
                            )
                            .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                    ui.add_space(SPACE_2);
                    egui::Grid::new("rename_signs_grid")
                        .num_columns(2)
                        .spacing(egui::vec2(12.0, 3.0))
                        .show(ui, |ui| {
                            for (sign, meaning) in rename_signs::COMMON {
                                let text = RichText::new(sign).monospace().size(13.0);
                                let b = egui::Button::new(text).min_size(egui::vec2(62.0, 22.0));
                                if ui.add(b).clicked() {
                                    chosen = Some(if sign == "( )" { "(.*)" } else { sign });
                                }
                                ui.add(egui::Label::new(meaning).wrap());
                                ui.end_row();
                            }
                        });
                });
            });
        if let Some(sign) = chosen {
            self.signs_open = false;
            self.regex = true;
            let caret = self.find_caret.unwrap_or(self.find.chars().count());
            let at = self
                .find
                .char_indices()
                .nth(caret)
                .map_or(self.find.len(), |(i, _)| i);
            self.find.insert_str(at, sign);
            self.find_caret_to = Some(caret + sign.chars().count());
            ui.ctx().request_repaint();
        } else if area.response.clicked_elsewhere() && !button.clicked() {
            self.signs_open = false;
        }
    }

    fn add(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 180.0).max(120.0);
            Self::labelled(ui, p, "Text", w, |ui| {
                let field = ui.add(blaze_ui::text_field(ui, &mut self.added, "").desired_width(w));
                if std::mem::take(&mut self.focus_first) {
                    field.request_focus();
                }
                self.frame_ids.push(field.id);
            });
            Self::unlabelled(ui, p, |ui| {
                egui::ComboBox::from_id_salt("rename_where")
                    .selected_text(if self.add_after {
                        "after the name"
                    } else {
                        "before the name"
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.add_after, true, "after the name");
                        ui.selectable_value(&mut self.add_after, false, "before the name");
                    });
            });
        });
    }

    fn number(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 90.0 - 150.0 - 3.0 * SPACE_3).max(120.0);
            Self::labelled(ui, p, "Name", w, |ui| {
                let field = ui.add(blaze_ui::text_field(ui, &mut self.name, "").desired_width(w));
                if std::mem::take(&mut self.focus_first) {
                    field.request_focus();
                }
                self.frame_ids.push(field.id);
            });
            ui.add_space(SPACE_3 - SPACE_2);
            Self::labelled(ui, p, "Start at", 90.0, |ui| {
                let resp =
                    ui.add(blaze_ui::text_field(ui, &mut self.start, "").desired_width(90.0));
                self.frame_ids.push(resp.id);
                if resp.changed() {
                    self.start.retain(|c| c.is_ascii_digit());
                }
            });
            ui.add_space(SPACE_3 - SPACE_2);
            Self::labelled(ui, p, "Digits", 150.0, |ui| {
                let names = ["1", "01", "001", "0001"];
                egui::ComboBox::from_id_salt("rename_digits")
                    .width(110.0)
                    .selected_text(names[self.digits.clamp(1, 4) - 1])
                    .show_ui(ui, |ui| {
                        for (n, name) in names.iter().enumerate() {
                            ui.selectable_value(&mut self.digits, n + 1, *name);
                        }
                    });
            });
        });
    }

    fn metadata(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Preset").color(p.text_secondary));
            let preset = self.presets.iter().find(|(_, pat)| *pat == self.pattern);
            let shown = preset
                .map_or("Custom", |(name, _)| name.as_str())
                .to_string();
            let mut picked = None;
            egui::ComboBox::from_id_salt("rename_preset")
                .selected_text(shown)
                .width(220.0)
                .show_ui(ui, |ui| {
                    for (name, pattern) in &self.presets {
                        if ui
                            .selectable_label(*pattern == self.pattern, name)
                            .clicked()
                        {
                            picked = Some(pattern.clone());
                        }
                    }
                    if preset.is_none() {
                        ui.separator();
                        let _ = ui.selectable_label(true, "Custom");
                    }
                });
            if let Some(pattern) = picked {
                self.typed_pattern = false;
                self.pattern = pattern;
                self.row.set(&self.pattern, &self.all_fields);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.add_field_button(ui, Editor::Pattern);
                ui.add_space(SPACE_2);
                let mut as_text = self.as_text;
                blaze_ui::segmented(ui, p, &mut as_text, &[(false, "Fields"), (true, "Pattern")]);
                if as_text != self.as_text {
                    self.as_text = as_text;
                    if !as_text {
                        self.row.set(&self.pattern, &self.all_fields);
                    }
                    self.after_percent = None;
                }
            });
        });
        let w = ui.available_width();
        if self.as_text {
            let signs = |t: &str| rename_signs::with(t, None, 0);
            let out = pattern_text(ui, p, &mut self.pattern, w, 2, "rename_pattern", signs);
            self.frame_ids.push(out.response.id);
            if out.response.changed() {
                self.typed_pattern = true;
            }
            if std::mem::take(&mut self.focus_pattern) | std::mem::take(&mut self.focus_first) {
                out.response.request_focus();
            }
            self.after_text(ui, &out, Editor::Pattern);
        } else {
            if std::mem::take(&mut self.focus_first) {
                self.row.caret_to_end();
            }
            let changed = self.row.ui(ui, p, w, &self.all_fields);
            if let Some(text) = changed {
                self.pattern = text;
                self.typed_pattern = true;
            }
            if self.row.has_focus() {
                self.editor = Editor::Pattern;
                self.typing_in = self.row.rect();
            }
            // Edit as Pattern, from a capsule's menu.
            if self.row.take_as_text() {
                self.as_text = true;
                self.focus_pattern = true;
            }
            self.after_percent = self.row.after_percent();
        }
    }

    /// After a text editor's frame: where its caret is, for Add Field, and whether a `%` is being followed by letters.
    fn after_text(&mut self, ui: &egui::Ui, out: &egui::text_edit::TextEditOutput, editor: Editor) {
        let text = match editor {
            Editor::With => &self.with,
            Editor::Pattern => &self.pattern,
        };
        if ui.memory(|m| m.has_focus(out.response.id)) {
            self.typing_in = Some(out.response.rect);
            self.editor = editor;
            if let Some(range) = &out.cursor_range {
                let caret = range.primary.ccursor.index;
                self.caret = Some(caret);
                self.after_percent = begun(text, caret);
            }
        } else if self.editor == editor && !self.adding && out.response.lost_focus() {
            // A click in the list doesn't end what's being typed after a %.
            let in_list = ui.ctx().is_pointer_over_area();
            if !in_list {
                self.after_percent = None;
            }
        }
    }

    fn add_field_button(&mut self, ui: &mut egui::Ui, editor: Editor) {
        let button = blaze_ui::secondary_button(ui, "Add Field\u{2026}");
        if self.adding && self.editor == editor {
            self.anchor = Some(button.rect);
        }
        if button.clicked() {
            self.anchor = Some(button.rect);
            self.adding = !self.adding;
            self.opened_now = self.adding;
            self.editor = editor;
            self.search.clear();
            self.chosen = None;
            self.after_percent = None;
        }
    }

    /// What can be typed here, or what's wrong with what was typed.
    fn hint(&self, ui: &mut egui::Ui, p: &Palette, view: &RenameView) {
        let trouble = if self.in_a_field() {
            ""
        } else {
            view.trouble.as_str()
        };
        let help = match self.tab {
            Tab::Replace if self.regex => "In Replace with, $1 is what the first ( ) found.",
            Tab::Replace => "A * is any text. In Replace with, it puts that text back.",
            Tab::Add | Tab::Number => "",
            Tab::Metadata if self.as_text => {
                "A % lists the fields, a / makes a folder, and [ ] is left out when something in it is missing."
            }
            Tab::Metadata => "Click a field to change it. Type between the fields. A / makes a folder.",
        };
        let (text, color) = match trouble.is_empty() {
            true => (help, p.text_secondary),
            false => (trouble, Color32::from_rgb(0xE8, 0x96, 0x3C)),
        };
        ui.add(egui::Label::new(RichText::new(text).color(color).size(12.5)).wrap());
    }

    /// Every file: the name it has, and the one it gets.
    fn list(&mut self, ui: &mut egui::Ui, p: &Palette, height: f32) {
        if let Some(text) = self.to_copy.take() {
            ui.ctx().copy_text(text);
        }
        let (outer, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::hover());
        ui.painter()
            .rect(outer, 6.0, p.card, Stroke::new(1.0_f32, p.card_stroke));
        let head_h = 26.0;
        let old_w = (outer.width() * 0.34).clamp(120.0, 300.0);
        // The note is a column of its own, as on the Mac, so that sorting by it brings the same ones together.
        let note_w = (outer.width() * 0.2).clamp(120.0, 170.0);
        let note_x = outer.right() - note_w;
        let head = Rect::from_min_size(outer.min, egui::vec2(outer.width(), head_h));
        let small = FontId::proportional(12.5);
        // A click on a heading sorts by it, the next one the other way, and a third goes back to the order as listed, as
        // Browse's do. It never changes a name or a number.
        for (title, by, x0, x1) in [
            (
                "Current name",
                SortRows::Current,
                head.left(),
                head.left() + old_w,
            ),
            ("New name", SortRows::New, head.left() + old_w, note_x),
            ("Note", SortRows::Mark, note_x, head.right()),
        ] {
            let cell =
                Rect::from_min_max(egui::pos2(x0, head.top()), egui::pos2(x1, head.bottom()));
            let resp = ui.interact(cell, ui.id().with(("rename_head", title)), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(
                    cell.shrink(1.0),
                    4.0,
                    p.control_hover.gamma_multiply(0.5),
                );
            }
            let words = ui.painter().text(
                egui::pos2(x0 + 12.0, head.center().y),
                Align2::LEFT_CENTER,
                title,
                small.clone(),
                p.text_secondary,
            );
            if self.sort == by {
                let arrow = if self.down {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronUp
                };
                let at = Rect::from_center_size(
                    egui::pos2(words.right() + 10.0, head.center().y),
                    egui::Vec2::splat(9.0),
                );
                icon::paint_tinted(ui, at, arrow, p.text_secondary);
            }
            if resp.clicked() {
                (self.sort, self.down) = next_sort(self.sort, self.down, by);
                ui.ctx().request_repaint();
            }
        }
        ui.painter().hline(
            outer.x_range(),
            head.bottom(),
            Stroke::new(1.0_f32, p.card_stroke),
        );
        let body = Rect::from_min_max(
            egui::pos2(outer.left() + 1.0, head.bottom() + 1.0),
            outer.max - egui::vec2(1.0, 1.0),
        );
        let row_h = 26.0;
        let mut shown = self.shown.clone();
        let mut clicked: Option<(usize, egui::Modifiers, bool)> = None;
        let mut menu: Option<bool> = None;
        let mut said_rect = None;
        let order = std::mem::take(&mut self.order);
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(body), |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("rename_list", self.only_marked))
                .auto_shrink([false, false])
                .show_rows(ui, row_h, order.len(), |ui, range| {
                    shown = range.clone();
                    for at in range {
                        let n = order[at];
                        let (cell, resp) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), row_h),
                            Sense::click(),
                        );
                        if self.selected.contains(&n) {
                            let fill = if p.dark {
                                p.accent.gamma_multiply(0.35)
                            } else {
                                p.accent.gamma_multiply(0.22)
                            };
                            ui.painter()
                                .rect_filled(cell.shrink2(egui::vec2(3.0, 1.0)), 4.0, fill);
                        }
                        let Some(row) = self.rows.get(&n) else {
                            continue;
                        };
                        let word = row_ui(ui, p, row, cell, old_w, note_x, &resp);
                        if self.said == Some(n) {
                            said_rect = word.map(|w| (w, row.sentence.clone()));
                        }
                        if resp.clicked() {
                            let on_word = word
                                .zip(resp.interact_pointer_pos())
                                .is_some_and(|(w, at)| w.contains(at));
                            clicked = Some((at, ui.input(|i| i.modifiers), on_word));
                        }
                        if resp.secondary_clicked() && !self.selected.contains(&n) {
                            self.selected = [n].into();
                            self.pick_from = Some(at);
                        }
                        resp.context_menu(|ui| {
                            if ui.button("Copy").clicked() {
                                menu = Some(false);
                                ui.close_menu();
                            }
                            if ui.button("Copy New Names").clicked() {
                                menu = Some(true);
                                ui.close_menu();
                            }
                        });
                    }
                });
        });
        self.order = order;
        if let Some((at, mods, on_word)) = clicked {
            let n = self.order[at];
            if on_word {
                self.said = if self.said == Some(n) { None } else { Some(n) };
            } else {
                self.said = None;
                self.select(at, mods);
            }
        } else if self.said.is_some() && ui.input(|i| i.pointer.any_click()) {
            self.said = None;
        }
        // Its sentence, under the word that was clicked, as the tooltip says it.
        if let Some((word, sentence)) = said_rect {
            egui::Area::new(egui::Id::new("rename_said"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(
                    word.left().min(body.right() - 330.0),
                    word.bottom() + 4.0,
                ))
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).fill(p.card).show(ui, |ui| {
                        ui.set_max_width(320.0);
                        ui.add(egui::Label::new(sentence).wrap());
                    });
                });
        }
        if let Some(only_new) = menu {
            self.actions
                .push(Action::Copy(self.selected_in_order(), only_new));
        }
        self.list_keys(ui);
        if shown != self.shown {
            self.shown = shown;
            // The rows that have come into sight are asked for before the next frame.
            ui.ctx().request_repaint();
        }
    }

    /// A click on the row at this place in the list: with Ctrl it's added or taken away, with Shift the rows from the
    /// last one are selected; and the viewer shows its file.
    fn select(&mut self, at: usize, mods: egui::Modifiers) {
        let n = self.order[at];
        if mods.command {
            if !self.selected.remove(&n) {
                self.selected.insert(n);
            }
            self.pick_from = Some(at);
        } else if mods.shift {
            let from = self.pick_from.unwrap_or(at);
            let (a, b) = (from.min(at), from.max(at));
            self.selected = self.order[a..=b].iter().copied().collect();
        } else {
            self.selected = [n].into();
            self.pick_from = Some(at);
        }
        self.actions.push(Action::Show(n));
    }

    /// The selected rows in the order the list shows them.
    fn selected_in_order(&self) -> Vec<usize> {
        self.order
            .iter()
            .copied()
            .filter(|n| self.selected.contains(n))
            .collect()
    }

    /// Up and Down go through the list, and Ctrl+C copies what's selected, while no text field has the caret. They never
    /// reach the viewer: this is a window of its own.
    fn list_keys(&mut self, ui: &egui::Ui) {
        if self.selected.is_empty() || ui.memory(|m| m.focused().is_some()) || self.adding {
            return;
        }
        let (up, down, copy) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
            )
        });
        if copy {
            self.actions
                .push(Action::Copy(self.selected_in_order(), false));
        }
        let Some(at) = self.pick_from.filter(|&a| a < self.order.len()) else {
            return;
        };
        let to = match (up, down) {
            (true, false) => at.checked_sub(1),
            (false, true) => (at + 1 < self.order.len()).then_some(at + 1),
            _ => None,
        };
        if let Some(to) = to {
            self.select(to, egui::Modifiers::NONE);
            ui.ctx().request_repaint();
        }
    }

    /// Add Field's list, and the one after a `%`: the fields these files can have, each with what the first one has.
    fn field_list(&mut self, ctx: &egui::Context, p: &Palette) {
        let from_percent = self.after_percent.is_some();
        let mut choose = None;
        let fields = self.fields.clone();
        let (up, down, enter, esc) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if !fields.is_empty() {
            let last = fields.len() - 1;
            if down {
                self.chosen = Some(self.chosen.map_or(0, |c| (c + 1).min(last)));
            }
            if up {
                self.chosen = Some(self.chosen.map_or(0, |c| c.saturating_sub(1)));
            }
            if enter {
                choose = Some(self.chosen.unwrap_or(0).min(last));
            }
        }
        if esc {
            self.adding = false;
            self.after_percent = None;
            return;
        }
        // Under Add Field, its right edge with the button's, as a popover; after a %, under the field being typed in.
        let screen = ctx.screen_rect();
        let at = match self.anchor {
            Some(r) if !from_percent => egui::pos2(r.right() - 356.0, r.bottom() + 4.0),
            _ => match self.typing_in {
                Some(r) => egui::pos2(r.left() + 8.0, r.bottom() + 4.0),
                None => screen.center() - egui::vec2(178.0, 120.0),
            },
        };
        let at = egui::pos2(
            at.x.clamp(screen.left() + 8.0, (screen.right() - 364.0).max(8.0)),
            at.y,
        );
        let area = egui::Area::new(egui::Id::new("rename_fields_list"))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).fill(p.card).show(ui, |ui| {
                    ui.set_width(340.0);
                    if !from_percent {
                        let resp = ui.add(
                            blaze_ui::text_field(
                                ui,
                                &mut self.search,
                                "Search, like \u{201c}band\u{201d} or \u{201c}lens\u{201d}",
                            )
                            .desired_width(320.0),
                        );
                        if resp.changed() {
                            self.chosen = None;
                        }
                        if !resp.has_focus() && !ui.ctx().memory(|m| m.focused().is_some()) {
                            resp.request_focus();
                        }
                    }
                    egui::ScrollArea::vertical()
                        .max_height(300.0)
                        .show(ui, |ui| {
                            let mut group = "";
                            for (n, f) in fields.iter().enumerate() {
                                if f.group != group {
                                    group = &f.group;
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(group)
                                            .color(p.text_secondary)
                                            .size(12.0)
                                            .strong(),
                                    );
                                }
                                let (cell, resp) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), 24.0),
                                    Sense::click(),
                                );
                                let on = self.chosen == Some(n);
                                if on || resp.hovered() {
                                    ui.painter().rect_filled(cell, 4.0, p.control_hover);
                                }
                                if on {
                                    ui.scroll_to_rect(cell, None);
                                }
                                ui.painter().text(
                                    egui::pos2(cell.left() + 8.0, cell.center().y),
                                    Align2::LEFT_CENTER,
                                    &f.label,
                                    FontId::proportional(13.5),
                                    p.text,
                                );
                                let example = ui.painter().layout_no_wrap(
                                    f.example.clone(),
                                    FontId::proportional(13.0),
                                    p.text_secondary,
                                );
                                let room = (cell.width() * 0.5).max(40.0);
                                let clip = Rect::from_min_max(
                                    egui::pos2(cell.right() - room, cell.top()),
                                    cell.max,
                                );
                                ui.painter().with_clip_rect(clip).galley(
                                    egui::pos2(
                                        (cell.right() - 8.0 - example.size().x).max(clip.left()),
                                        cell.center().y - example.size().y / 2.0,
                                    ),
                                    example,
                                    p.text_secondary,
                                );
                                if resp.clicked() {
                                    choose = Some(n);
                                }
                            }
                        });
                    ui.separator();
                    ui.label(
                        RichText::new("In gray, as an example: what the first file has.")
                            .color(p.text_secondary)
                            .size(11.5),
                    );
                });
            });
        // A click elsewhere closes Add Field's list; not the one that opened it.
        let opened_now = std::mem::take(&mut self.opened_now);
        if self.adding
            && !opened_now
            && ctx.input(|i| i.pointer.any_click())
            && !area.response.hovered()
            && choose.is_none()
        {
            let over = ctx
                .pointer_interact_pos()
                .is_some_and(|at| area.response.rect.contains(at));
            if !over {
                self.adding = false;
            }
        }
        if let Some(n) = choose {
            if let Some(f) = fields.get(n) {
                self.insert(&f.id.clone());
            }
        }
    }

    /// Put a field where somebody was typing last, or finish the one begun with a `%`.
    fn insert(&mut self, id: &str) {
        let percent = self.after_percent.take();
        self.adding = false;
        if self.tab == Tab::Metadata && !self.as_text {
            self.row.insert_field(id, percent.is_some());
            self.pattern = self.row.text();
            self.typed_pattern = true;
            return;
        }
        let text = match self.editor {
            Editor::With => &mut self.with,
            Editor::Pattern => &mut self.pattern,
        };
        let field = format!("%{id}%");
        match percent {
            // The `%` and what came after it become the field.
            Some((start, typed)) => {
                let begin = start.saturating_sub(1);
                let end = (start + typed.chars().count()).min(text.chars().count());
                let (a, b) = (byte_at(text, begin), byte_at(text, end));
                text.replace_range(a..b, &field);
            }
            None => {
                let at = self.caret.map_or(text.len(), |c| byte_at(text, c));
                text.insert_str(at, &field);
            }
        }
        if self.editor == Editor::Pattern {
            self.typed_pattern = true;
            self.focus_pattern = true;
        }
    }
}

/// Whether Return renames: a fresh press, not one that repeats (it may be the one that opened the dialog, held a moment too
/// long), in a text field or with nothing focused. Never while a list or a menu is open, nor on a button, a box or a
/// choice that has the focus, whose own press Return is.
fn return_renames(
    fresh: bool,
    focused: Option<egui::Id>,
    text_fields: &[egui::Id],
    list_open: bool,
) -> bool {
    fresh && !list_open && focused.is_none_or(|id| text_fields.contains(&id))
}

/// The fields for these words, from the core.
fn fields_of(core: &AppCore, words: &str) -> Vec<FieldItem> {
    core.rename_fields(words)
        .into_iter()
        .map(|(f, example)| FieldItem {
            group: f.group.to_string(),
            id: f.id.to_string(),
            label: f.label.to_string(),
            example,
        })
        .collect()
}

/// The byte where the `n`th character begins.
fn byte_at(text: &str, n: usize) -> usize {
    text.char_indices().nth(n).map_or(text.len(), |(b, _)| b)
}

/// What has been typed after a `%` that has no other one yet, right before the caret: where it begins, and the letters.
pub fn begun(text: &str, caret: usize) -> Option<(usize, String)> {
    let before: String = text.chars().take(caret).collect();
    if before.matches('%').count().is_multiple_of(2) {
        return None;
    }
    let at = before.rfind('%')?;
    let word = &before[at + 1..];
    if word.chars().count() > 20 || word.chars().any(|c| "[](),/$".contains(c)) {
        return None;
    }
    Some((before[..at].chars().count() + 1, word.to_string()))
}

/// A text editor for a pattern, as it's typed, with its signs in their colours.
fn pattern_text(
    ui: &mut egui::Ui,
    p: &Palette,
    text: &mut String,
    width: f32,
    lines: usize,
    id: &str,
    signs: impl Fn(&str) -> Signs + 'static,
) -> egui::text_edit::TextEditOutput {
    let mut layouter = signs_layouter(p, signs);
    // One line is as tall as Add Field beside it, and as Find (JD, 2026-12-31).
    let edit = match lines {
        1 => blaze_ui::field_height(ui, egui::TextEdit::singleline(text)),
        n => egui::TextEdit::multiline(text)
            .desired_rows(n)
            .margin(egui::Margin::symmetric(8.0, 7.0)),
    };
    let out = edit
        .id(egui::Id::new(id))
        .desired_width(width)
        .layouter(&mut layouter)
        .show(ui);
    // A line break becomes a space, as everywhere in a name.
    if text.contains(['\n', '\r']) {
        *text = text.replace(['\r', '\n'], " ");
    }
    out
}

/// A layouter for a text field that colours what `signs` finds in it (task #381: "syntax highlight regex like regexpal").
pub(crate) fn signs_layouter(
    p: &Palette,
    signs: impl Fn(&str) -> Signs + 'static,
) -> impl FnMut(&egui::Ui, &str, f32) -> Arc<egui::Galley> {
    let p = *p;
    move |ui: &egui::Ui, text: &str, wrap: f32| {
        let mut job = coloured_signs(text, &signs(text), &p);
        job.wrap.max_width = wrap;
        ui.fonts(|f| f.layout_job(job))
    }
}

/// A field's text with each sign in its colour, as the Mac colours them (`RenameSpot.colour(sign:)`). Red is only for what's
/// wrong, and it's underlined too, for whoever can't tell red.
fn coloured_signs(text: &str, signs: &Signs, p: &Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font = FontId::proportional(14.5);
    let plain = TextFormat {
        font_id: font.clone(),
        color: p.text,
        ..Default::default()
    };
    let mut at = 0;
    for (range, sign) in signs {
        let range = range.start.max(at)..range.end;
        if range.is_empty()
            || text.get(range.clone()).is_none()
            || text.get(at..range.start).is_none()
        {
            continue;
        }
        if at < range.start {
            job.append(&text[at..range.start], 0.0, plain.clone());
        }
        let mut format = plain.clone();
        format.color = sign_colour(*sign, p);
        if *sign == Sign::Wrong {
            format.underline = Stroke::new(1.0_f32, format.color);
        }
        job.append(&text[range.clone()], 0.0, format);
        at = range.end;
    }
    if at < text.len() || text.is_empty() {
        job.append(&text[at..], 0.0, plain);
    }
    job
}

/// A sign's colour, as on the Mac.
fn sign_colour(sign: Sign, p: &Palette) -> Color32 {
    let pick = |light: [u8; 3], dark: [u8; 3]| {
        let [r, g, b] = if p.dark { dark } else { light };
        Color32::from_rgb(r, g, b)
    };
    match sign {
        Sign::Field => pick([0x00, 0x68, 0xDA], [0x41, 0x9C, 0xFF]),
        Sign::Folder | Sign::Escape | Sign::OneOf => pick([0xC9, 0x6A, 0x00], [0xFF, 0x9F, 0x0A]),
        Sign::Often => pick([0x00, 0x7A, 0xFF], [0x0A, 0x84, 0xFF]),
        Sign::Place => pick([0x58, 0x56, 0xD6], [0x5E, 0x5C, 0xE6]),
        Sign::Wrong => pick([0xD7, 0x00, 0x15], [0xFF, 0x45, 0x3A]),
        Sign::Group(0) | Sign::Function => p.text_secondary,
        Sign::Group(n) => group_colour(n, p.dark),
    }
}

/// Each ( ) has a colour of its own, in Find, in Replace with and in both names: the Mac's purple, teal, pink, green and
/// brown, in turn.
fn group_colour(n: usize, dark: bool) -> Color32 {
    const LIGHT: [[u8; 3]; 5] = [
        [0xAF, 0x52, 0xDE],
        [0x30, 0xB0, 0xC7],
        [0xFF, 0x2D, 0x55],
        [0x34, 0xC7, 0x59],
        [0xA2, 0x84, 0x5E],
    ];
    const DARK: [[u8; 3]; 5] = [
        [0xBF, 0x5A, 0xF2],
        [0x40, 0xC8, 0xE0],
        [0xFF, 0x37, 0x5F],
        [0x30, 0xD1, 0x58],
        [0xAC, 0x8E, 0x68],
    ];
    let [r, g, b] = if dark { DARK } else { LIGHT }[(n.max(1) - 1) % 5];
    Color32::from_rgb(r, g, b)
}

/// The background for a part of a name that Find found (0: all of it, in yellow) or that a ( ) found, in its colour. The
/// Mac lays them on at 28% and 38%, blended as sRGB; egui blends in linear light, which makes the same alpha far brighter
/// on a dark background and fainter on a light one. These match what the Mac shows (measured: 38% purple came out as
/// 126, 65, 159 here, where the Mac's blend is 99, 61, 119).
fn spot_fill(group: usize, dark: bool) -> Color32 {
    let (base, alpha) = match (group, dark) {
        (0, true) => (Color32::from_rgb(0xFF, 0xD6, 0x0A), 0.17),
        (0, false) => (Color32::from_rgb(0xFF, 0xCC, 0x00), 0.34),
        (n, true) => (group_colour(n, true), 0.22),
        (n, false) => (group_colour(n, false), 0.45),
    };
    let a = (alpha * 255.0_f32) as u8;
    Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), a)
}

/// A name cut into runs by what's coloured in it: each run's range in bytes and its background, if any. Later spots lie over
/// earlier ones, as in the core.
fn spot_runs(
    text: &str,
    spots: &[Spot],
    more_cuts: &[usize],
) -> Vec<(std::ops::Range<usize>, Option<usize>)> {
    let mut cuts: Vec<usize> = vec![0, text.len()];
    cuts.extend(
        more_cuts
            .iter()
            .filter(|&&c| c <= text.len() && text.is_char_boundary(c)),
    );
    for s in spots {
        if s.at.end <= text.len()
            && text.is_char_boundary(s.at.start)
            && text.is_char_boundary(s.at.end)
        {
            cuts.extend([s.at.start, s.at.end]);
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .map(|w| {
            let group = spots
                .iter()
                .rev()
                .find(|s| s.at.start <= w[0] && w[1] <= s.at.end && s.at.end <= text.len())
                .map(|s| s.group);
            (w[0]..w[1], group)
        })
        .collect()
}

/// How wide a text is in this font.
fn width_of(ui: &egui::Ui, text: &str, font: &FontId) -> f32 {
    ui.fonts(|f| {
        f.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x
    })
}

/// The text shortened in the middle with "…" to fit `room`, as the Mac shortens a name, so that its end stays in sight.
pub fn fit_middle(text: &str, room: f32, wide: impl Fn(&str) -> f32) -> String {
    if wide(text) <= room {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let cut = |keep: usize| -> String {
        let head = keep.div_ceil(2);
        let tail = keep / 2;
        let mut s: String = chars[..head].iter().collect();
        s.push('\u{2026}');
        s.extend(&chars[chars.len() - tail..]);
        s
    };
    // The most characters that still fit, found by halving.
    let (mut lo, mut hi) = (0, chars.len().saturating_sub(1));
    while lo < hi {
        let try_keep = (lo + hi).div_ceil(2);
        if wide(&cut(try_keep)) <= room {
            lo = try_keep;
        } else {
            hi = try_keep - 1;
        }
    }
    cut(lo)
}

/// The text has letters that crate::shaped_text lays out itself, a run at a time: Hebrew, Arabic, Hindi and the like.
fn shaped(text: &str) -> bool {
    text.chars().any(blaze_hud::shaped::needs_shaping)
}

/// The next order after a click on this heading: by it, then the other way, then as listed.
fn next_sort(sort: SortRows, down: bool, by: SortRows) -> (SortRows, bool) {
    match (sort == by, down) {
        (false, _) => (by, false),
        (true, false) => (by, true),
        (true, true) => (SortRows::AsListed, false),
    }
}

/// One row of the list: the name now, then the folders and the name it gets, with its word on the right. Returns where its
/// word is, for a click on it to say its sentence.
fn row_ui(
    ui: &egui::Ui,
    p: &Palette,
    r: &RenameRow,
    cell: Rect,
    old_w: f32,
    note_x: f32,
    resp: &egui::Response,
) -> Option<Rect> {
    let painter = ui.painter();
    let font = FontId::proportional(13.5);
    let mid = cell.center().y;
    let wide = |t: &str| width_of(ui, t, &font);
    let old_room = old_w - 12.0 - 10.0;
    // What Find found is coloured in the name, unless it had to be shortened: then the parts aren't where they were. Nor in
    // a name in Hebrew, Arabic and the like: crate::shaped_text puts each coloured part right to left by itself, and the
    // parts would stand in the wrong order.
    let old_text = fit_middle(&r.old, old_room, wide);
    let old = match old_text == r.old && !r.found.is_empty() && !shaped(&r.old) {
        true => {
            let mut job = LayoutJob::default();
            for (at, group) in spot_runs(&r.old, &r.found, &[]) {
                job.append(
                    &r.old[at],
                    0.0,
                    TextFormat {
                        font_id: font.clone(),
                        color: p.text,
                        background: group.map_or(Color32::TRANSPARENT, |g| spot_fill(g, p.dark)),
                        ..Default::default()
                    },
                );
            }
            ui.fonts(|f| f.layout_job(job))
        }
        false => painter.layout_no_wrap(old_text, font.clone(), p.text),
    };
    painter.galley(
        egui::pos2(cell.left() + 12.0, mid - old.size().y / 2.0),
        old,
        p.text,
    );
    // The note, its icon and its word, in a column of its own on the right.
    let right = note_x - 4.0;
    let mut word_rect = None;
    if !r.word.is_empty() {
        let color = match r.stays {
            true => Color32::from_rgb(0xE8, 0x96, 0x3C),
            false => Color32::from_rgb(0x5A, 0x9A, 0xF0),
        };
        let small = FontId::proportional(12.5);
        let icon_rect =
            Rect::from_center_size(egui::pos2(note_x + 18.0, mid), egui::Vec2::splat(12.0));
        let wx = icon_rect.right() + 6.0;
        let room = cell.right() - 10.0 - wx;
        let text = fit_middle(&r.word, room, |t| width_of(ui, t, &small));
        let word = painter.layout_no_wrap(text, small, color);
        icon::paint_tinted(
            ui,
            icon_rect,
            if r.stays { Icon::Warning } else { Icon::Info },
            color,
        );
        word_rect = Some(Rect::from_min_max(
            egui::pos2(icon_rect.left() - 4.0, cell.top()),
            egui::pos2(wx + word.size().x + 4.0, cell.bottom()),
        ));
        painter.galley(egui::pos2(wx, mid - word.size().y / 2.0), word, color);
    }
    // The new name: its folders in gray, then the name, with an added number in the accent. Without room the folders are
    // shortened first, in the middle, and the name only when they're gone, so that its end stays in sight.
    let ink = if r.changes { p.text } else { p.text_secondary };
    let mut job = LayoutJob::default();
    let format = |color: Color32| TextFormat {
        font_id: font.clone(),
        color,
        ..Default::default()
    };
    let room = right - (cell.left() + 12.0 + old_w) - 4.0;
    let name = format!("{}{}{}", r.head, r.number, r.tail);
    let name_w = wide(&name);
    let folders = r
        .folders
        .iter()
        .map(|f| format!("{f} / "))
        .collect::<String>();
    let gap = wide(" / ");
    // Each folder is a run of its own, and so is each " / ": a name in Hebrew or Arabic is put right to left within its own
    // run (crate::shaped_text), and the folders stay in their order around it.
    let shown: Option<Vec<String>> = if folders.is_empty() || name_w + wide(&folders) <= room {
        Some(r.folders.clone())
    } else if name_w + gap + wide("\u{2026}") <= room {
        let short = fit_middle(&r.folders.join(" / "), room - name_w - gap, wide);
        Some(short.split(" / ").map(str::to_string).collect())
    } else {
        None
    };
    for folder in shown.iter().flatten() {
        job.append(folder, 0.0, format(p.text_secondary));
        job.append(" / ", 0.0, format(p.text_secondary));
    }
    if name_w <= room && shaped(&name) {
        job.append(&r.head, 0.0, format(ink));
        if !r.number.is_empty() {
            job.append(&r.number, 0.0, format(p.accent));
        }
        job.append(&r.tail, 0.0, format(ink));
    } else if name_w <= room {
        // The added number in the accent, and what came from Find on the colour it has in the old name.
        let number = r.head.len()..r.head.len() + r.number.len();
        for (at, group) in spot_runs(&name, &r.placed, &[number.start, number.end]) {
            let color = match number.contains(&at.start) {
                true => p.accent,
                false => ink,
            };
            let mut f = format(color);
            f.background = group.map_or(Color32::TRANSPARENT, |g| spot_fill(g, p.dark));
            job.append(&name[at], 0.0, f);
        }
    } else {
        job.append(&fit_middle(&name, room, wide), 0.0, format(ink));
    }
    let galley = ui.fonts(|f| f.layout_job(job));
    let new_clip = Rect::from_min_max(
        egui::pos2(cell.left() + old_w, cell.top()),
        egui::pos2(right, cell.bottom()),
    );
    painter.with_clip_rect(new_clip).galley(
        egui::pos2(cell.left() + 12.0 + old_w, mid - galley.size().y / 2.0),
        galley,
        ink,
    );
    let whole = format!(
        "{}{}{}{}",
        r.folders
            .iter()
            .map(|f| format!("{f}/"))
            .collect::<String>(),
        r.head,
        r.number,
        r.tail
    );
    let tip = match r.sentence.is_empty() {
        true => whole,
        false => format!("{whole}\n{}", r.sentence),
    };
    resp.clone().on_hover_text(tip);
    word_rect
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Find, Replace with and Add Field are in one line and equally tall. JD saw that Replace with was taller (2026-12-31).
    #[test]
    fn the_fields_are_as_tall_as_the_button_beside_them() {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        blaze_ui::apply_style(&ctx, true);
        let p = Palette::new(true);
        let tall = std::cell::Cell::new([0.0; 3]);
        for _ in 0..2 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let (mut find, mut with) = (String::from("IMG"), String::from("Trip $1"));
                    // A field's own response leaves its margin out.
                    let find = ui.scope(|ui| blaze_ui::text_field(ui, &mut find, "").show(ui));
                    let signs = |t: &str| rename_signs::with(t, None, 0);
                    let with =
                        ui.scope(|ui| pattern_text(ui, &p, &mut with, 200.0, 1, "with", signs));
                    let button = ui.scope(|ui| blaze_ui::secondary_button(ui, "Add Field\u{2026}"));
                    tall.set(
                        [find.response, with.response, button.response].map(|r| r.rect.height()),
                    );
                });
            });
        }
        assert_eq!(tall.get(), [CONTROL_H; 3]);
    }

    /// A name is cut where what Find found begins and ends; a ( ) lies over all that was found, and a cut that isn't
    /// between two letters (in "é") or lies past the end is left out.
    #[test]
    fn a_name_is_cut_by_what_was_found() {
        let spot = |at: std::ops::Range<usize>, group| Spot { at, group };
        let runs = spot_runs(
            "IMG_4021.jpg",
            &[spot(0..8, 0), spot(0..3, 1), spot(4..8, 2)],
            &[],
        );
        assert_eq!(
            runs,
            vec![
                (0..3, Some(1)),
                (3..4, Some(0)),
                (4..8, Some(2)),
                (8..12, None)
            ]
        );
        // "é" is two bytes: a spot that cuts it in half colours nothing.
        assert_eq!(spot_runs("é1", &[spot(1..3, 1)], &[]), vec![(0..3, None)]);
        assert_eq!(spot_runs("ab", &[spot(1..9, 1)], &[]), vec![(0..2, None)]);
        // The number's own cuts, for its colour.
        assert_eq!(
            spot_runs("Trip 01", &[spot(0..4, 1)], &[5, 7]),
            vec![(0..4, Some(1)), (4..5, None), (5..7, None)]
        );
    }

    /// Each sign has its colour and the text between them stays as typed; a ( without its ) is red and underlined.
    #[test]
    fn signs_are_coloured_and_nothing_is_lost() {
        let p = Palette::new(true);
        let text = r"(IMG)_(\d+";
        let job = coloured_signs(text, &rename_signs::find(text, true), &p);
        assert_eq!(job.text, text);
        let colour_at = |byte: usize| {
            job.sections
                .iter()
                .find(|s| s.byte_range.contains(&byte))
                .map(|s| s.format.clone())
                .unwrap()
        };
        assert_eq!(colour_at(0).color, group_colour(1, true), "the first ( )");
        assert_eq!(colour_at(1).color, p.text, "what it looks for");
        assert_eq!(
            colour_at(6).color,
            sign_colour(Sign::Wrong, &p),
            "a ( without its )"
        );
        assert!(colour_at(6).underline.width > 0.0);
        // The colours go round after five.
        assert_eq!(group_colour(6, false), group_colour(1, false));
        // A $2 that Find has no ( ) for is wrong too.
        let with = rename_signs::with("$1 $2", Some(1), 0);
        let job = coloured_signs("$1 $2", &with, &p);
        assert_eq!(
            job.sections.last().unwrap().format.color,
            sign_colour(Sign::Wrong, &p)
        );
    }

    /// Return renames from a text field or with nothing focused; not on a button, not while it repeats, not with a list open.
    #[test]
    fn return_renames_only_from_a_field_and_once() {
        let field = egui::Id::new("find");
        let cancel = egui::Id::new("cancel");
        let fields = [field];
        assert!(return_renames(true, Some(field), &fields, false));
        assert!(return_renames(true, None, &fields, false));
        assert!(
            !return_renames(true, Some(cancel), &fields, false),
            "Cancel has the focus: Return is its own"
        );
        assert!(
            !return_renames(false, Some(field), &fields, false),
            "held: it may be the press that opened the dialog"
        );
        assert!(
            !return_renames(true, Some(field), &fields, true),
            "the list of fields is open"
        );
    }

    /// The dialog for no files, open on this way, as it is after `begin`.
    fn opened(tab: Tab, as_text: bool) -> RenameDialog {
        let mut d = RenameDialog {
            tab,
            as_text,
            focus_first: true,
            view: Some(RenameView {
                title: "Rename 3 Files".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        d.row.set("%title%", &[]);
        d
    }

    /// A context with blaze-ui's fonts and look, as the dialog's window has.
    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        blaze_ui::apply_style(&ctx, true);
        ctx
    }

    /// One frame of it, without a window.
    fn frame(d: &mut RenameDialog, ctx: &egui::Context, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(780.0, 620.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| d.ui(ctx, &Palette::new(true)));
    }

    /// One can type at once: the way's first text field has the caret, and in Fields the end of the row has it.
    #[test]
    fn the_first_field_has_the_caret() {
        for (tab, as_text) in [
            (Tab::Replace, false),
            (Tab::Add, false),
            (Tab::Number, false),
            (Tab::Metadata, true),
        ] {
            let (ctx, mut d) = (context(), opened(tab, as_text));
            frame(&mut d, &ctx, Vec::new());
            frame(&mut d, &ctx, Vec::new());
            let focused = ctx.memory(|m| m.focused());
            assert_eq!(
                focused,
                d.text_ids.first().copied(),
                "{tab:?}: the first field"
            );
        }
        let (ctx, mut d) = (context(), opened(Tab::Metadata, false));
        for _ in 0..3 {
            frame(&mut d, &ctx, Vec::new());
        }
        assert!(d.row.has_focus(), "Fields: the row has the caret");
    }

    /// Esc with a dropdown open closes the dropdown, and only the next one is the dialog's.
    #[test]
    fn esc_closes_a_dropdown_first() {
        let (ctx, mut d) = (context(), opened(Tab::Replace, false));
        frame(&mut d, &ctx, Vec::new());
        assert!(!d.wants_esc());
        ctx.memory_mut(|m| m.open_popup(egui::Id::new("rename_duplicates_popup")));
        frame(&mut d, &ctx, Vec::new());
        assert!(d.wants_esc(), "a dropdown is open");
        let esc = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut d, &ctx, vec![esc]);
        assert!(!ctx.memory(|m| m.any_popup_open()));
        assert!(!d.wants_esc(), "the next Esc is the dialog's");
    }

    /// A heading sorts by it, the next click the other way, and a third goes back to the order as listed; another
    /// heading begins with its own.
    #[test]
    fn a_heading_sorts_then_turns_then_lets_go() {
        let mut at = (SortRows::AsListed, false);
        let mut seen = Vec::new();
        for _ in 0..3 {
            at = next_sort(at.0, at.1, SortRows::New);
            seen.push(at);
        }
        assert_eq!(
            seen,
            [
                (SortRows::New, false),
                (SortRows::New, true),
                (SortRows::AsListed, false)
            ]
        );
        assert_eq!(
            next_sort(SortRows::New, true, SortRows::Mark),
            (SortRows::Mark, false)
        );
    }

    /// The dialog with these rows, in this order, and nothing with the caret.
    fn listed(order: Vec<usize>) -> RenameDialog {
        let mut d = opened(Tab::Replace, false);
        d.focus_first = false;
        for &n in &order {
            d.rows.insert(n, RenameRow::default());
        }
        d.order = order;
        d
    }

    /// A click selects a row and shows its file; Ctrl adds or takes away, and Shift selects from the last one in the
    /// order the list shows, which needn't be the files' own.
    #[test]
    fn rows_are_selected_as_in_a_list_and_show_their_file() {
        let mut d = listed(vec![3, 1, 0, 2]);
        d.select(1, egui::Modifiers::NONE);
        assert_eq!(d.selected_in_order(), [1]);
        d.select(3, egui::Modifiers::SHIFT);
        assert_eq!(
            d.selected_in_order(),
            [1, 0, 2],
            "from the second to the last as shown"
        );
        d.select(2, egui::Modifiers::COMMAND);
        assert_eq!(d.selected_in_order(), [1, 2]);
        d.select(0, egui::Modifiers::COMMAND);
        assert_eq!(d.selected_in_order(), [3, 1, 2]);
        let shown: Vec<_> = d
            .take_actions()
            .into_iter()
            .map(|a| match a {
                Action::Show(n) => n,
                _ => panic!("only Show"),
            })
            .collect();
        assert_eq!(shown, [1, 2, 0, 3], "each click shows its row's file");
    }

    /// Down goes to the next row and shows its file, and Ctrl+C copies what's selected in the list's order: the rename
    /// window's keys, which never reach the viewer.
    #[test]
    fn the_lists_keys_move_and_copy() {
        let (ctx, mut d) = (context(), listed(vec![2, 0, 1]));
        frame(&mut d, &ctx, Vec::new());
        d.select(0, egui::Modifiers::NONE);
        let _ = d.take_actions();
        let down = egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut d, &ctx, vec![down]);
        assert!(matches!(d.take_actions()[..], [Action::Show(0)]));
        d.select(2, egui::Modifiers::SHIFT);
        let _ = d.take_actions();
        frame(&mut d, &ctx, vec![egui::Event::Copy]);
        match &d.take_actions()[..] {
            [Action::Copy(rows, false)] => assert_eq!(rows, &[0, 1]),
            other => panic!("{other:?}"),
        }
    }

    /// A long name is shortened in the middle, so that its end stays in sight; one that fits stays as it is.
    #[test]
    fn a_long_name_loses_its_middle() {
        let wide = |t: &str| t.chars().count() as f32;
        assert_eq!(fit_middle("short.mp3", 20.0, wide), "short.mp3");
        let cut = fit_middle("a very long name of a song.mp3", 13.0, wide);
        assert_eq!(cut.chars().count(), 13);
        assert!(
            cut.starts_with("a very") && cut.ends_with(".mp3") && cut.contains('\u{2026}'),
            "{cut}"
        );
        assert_eq!(fit_middle("abc", 0.0, wide), "\u{2026}");
    }
}
