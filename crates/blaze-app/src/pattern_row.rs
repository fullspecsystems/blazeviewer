//! The rename dialog's pattern as fields (task #369): one box with a row of pieces, the text between fields typed as in any
//! field and each field a capsule with its own menu, as the Mac's `PatternEditor.swift` has it. egui's text field can only
//! lay out the characters it holds, so a field can't be one capsule inside it; the row is made to behave as one field
//! instead: Left and Right step over a capsule, Backspace and Delete remove one, Home and End go to the ends, Ctrl+A takes
//! all of it for Copy, Cut, Paste and Delete, a pasted pattern becomes capsules, and Undo goes back step by step.

use blaze_pattern::{join, pieces, Missing, Piece};
use blaze_ui::Palette;
use egui::text::{CCursor, CCursorRange};
use egui::{Color32, FontId, Key, Modifiers, Rect, Sense, Stroke};

use crate::rename_dialog::{begun, field_name, FieldItem};

/// Fields that every file has, so nothing is to be done when one is missing.
const ALWAYS: [&str; 5] = ["name", "folder", "counter", "ending", "date modified"];
/// Fields that are numbers, with digits to choose.
const COUNTED: [&str; 5] = ["track", "tracks", "disc", "discs", "counter"];
/// How far a capsule's text is from its edge.
const PAD: f32 = 9.0;

#[derive(Default)]
pub struct PatternRow {
    /// Text, a field, text, a field, …, text: there's always text before, between and after the fields, if only empty.
    pieces: Vec<Piece>,
    /// The text piece where the caret is to go with the next frame, and where in it.
    put_caret: Option<(usize, usize)>,
    /// Where the caret was after the last frame.
    caret: Option<(usize, usize)>,
    /// Ctrl+A: all of it is selected, and the box has the keys.
    all: bool,
    /// What it said before each change, for Undo.
    history: Vec<String>,
    /// The capsule whose menu is open.
    menu: Option<usize>,
    /// Somebody chose Edit as Pattern in a capsule's menu.
    as_text: bool,
    /// Whether one of the capsules' menus was open in the last frame.
    menu_open: bool,
    rect: Option<Rect>,
    ids: Vec<egui::Id>,
}

impl PatternRow {
    /// Show this pattern, as somebody chose it.
    pub fn set(&mut self, pattern: &str, fields: &[FieldItem]) {
        self.pieces = tidy(pieces(pattern), fields);
        self.history.clear();
        self.all = false;
        self.menu = None;
        self.caret = None;
    }

    pub fn text(&self) -> String {
        join(&self.pieces)
    }

    /// The caret goes to the end of the row with the next frame.
    pub fn caret_to_end(&mut self) {
        self.put_caret = Some((self.pieces.len().saturating_sub(1), usize::MAX));
    }

    /// The text pieces' fields in the last frame: Return in one of them renames.
    pub fn piece_ids(&self) -> Vec<egui::Id> {
        self.ids.clone()
    }

    /// Where the box was in the last frame.
    pub fn rect(&self) -> Option<Rect> {
        self.rect
    }

    /// A capsule's menu is open.
    pub fn menu_open(&self) -> bool {
        self.menu_open
    }

    pub fn has_focus(&self) -> bool {
        self.caret.is_some() || self.all
    }

    /// Edit as Pattern was chosen in a capsule's menu, once.
    pub fn take_as_text(&mut self) -> bool {
        std::mem::take(&mut self.as_text)
    }

    /// A `%` and some letters right before the caret: where they begin in the whole row's text, and the letters.
    pub fn after_percent(&self) -> Option<(usize, String)> {
        let (n, at) = self.caret?;
        let Piece::Text(text) = self.pieces.get(n)? else {
            return None;
        };
        begun(text, at)
    }

    /// Put a field where the caret is: in place of a `%` and the letters after it (`typed`), or between the characters.
    pub fn insert_field(&mut self, id: &str, typed: bool) {
        self.remember();
        let (n, mut at) = self
            .caret
            .or(self.put_caret)
            .unwrap_or((self.pieces.len().saturating_sub(1), usize::MAX));
        let Some(Piece::Text(text)) = self.pieces.get(n).cloned() else {
            return;
        };
        at = at.min(text.chars().count());
        let mut before: String = text.chars().take(at).collect();
        let after: String = text.chars().skip(at).collect();
        if typed {
            if let Some(cut) = before.rfind('%') {
                before.truncate(cut);
            }
        }
        // One that's found while typing keeps the name of a file without it; one from Add Field is left out with the text after
        // it, as people expect to read it.
        let missing = if typed {
            Missing::Stay
        } else {
            Missing::WithText
        };
        let field = Piece::Field {
            id: id.to_string(),
            digits: 0,
            missing,
        };
        self.pieces
            .splice(n..=n, [Piece::Text(before), field, Piece::Text(after)]);
        self.put_caret = Some((n + 2, 0));
        self.all = false;
    }

    /// Back one step, if there is one: only this pattern's own steps, since [`set`](Self::set) begins anew.
    fn undo(&mut self, fields: &[FieldItem]) {
        if let Some(last) = self.history.pop() {
            self.pieces = tidy(pieces(&last), fields);
            self.put_caret = Some((self.pieces.len() - 1, usize::MAX));
            self.all = false;
        }
    }

    fn remember(&mut self) {
        let now = self.text();
        if self.history.last() != Some(&now) {
            self.history.push(now);
        }
        if self.history.len() > 200 {
            self.history.remove(0);
        }
    }

    /// Replace all of it with this text, as typed or pasted: its fields become capsules. A line break is a space.
    fn replace_all(&mut self, text: &str, fields: &[FieldItem]) {
        self.remember();
        let text = text.replace("\r\n", " ").replace(['\r', '\n'], " ");
        self.pieces = tidy(pieces(&text), fields);
        self.all = false;
        self.put_caret = Some((self.pieces.len() - 1, usize::MAX));
    }

    /// The text has changed in piece `n`, with the caret at `at`: what's a field in it now becomes a capsule, and the caret stays
    /// after what was typed.
    fn reparse(&mut self, n: usize, at: usize, fields: &[FieldItem]) {
        let Some(Piece::Text(text)) = self.pieces.get(n) else {
            return;
        };
        let text = text.replace("\r\n", " ").replace(['\r', '\n'], " ");
        let left_text: String = text.chars().take(at).collect();
        let mut left = self.pieces[..n].to_vec();
        left.push(Piece::Text(left_text));
        let mut whole = left.clone();
        whole.push(Piece::Text(text.chars().skip(at).collect()));
        whole.extend_from_slice(&self.pieces[n + 1..]);
        let new = tidy(pieces(&join(&whole)), fields);
        // Where the caret goes: after as many capsules as there are before it, behind the text that follows the last of them.
        let before = tidy(pieces(&join(&left)), fields);
        let capsules = before
            .iter()
            .filter(|p| !matches!(p, Piece::Text(_)))
            .count();
        let offset = match before.last() {
            Some(Piece::Text(t)) => t.chars().count(),
            _ => 0,
        };
        if new.iter().filter(|p| !matches!(p, Piece::Text(_))).count() < capsules {
            // It doesn't read as it did (a [ that isn't closed yet): it stays as typed.
            if let Some(Piece::Text(t)) = self.pieces.get_mut(n) {
                *t = text;
            }
            return;
        }
        self.pieces = new;
        self.put_caret = Some(((capsules * 2).min(self.pieces.len() - 1), offset));
    }

    /// Remove the capsule at `c`, joining the text on either side; the caret goes where it was.
    fn remove(&mut self, c: usize) {
        if c == 0 || c + 1 >= self.pieces.len() {
            return;
        }
        self.remember();
        let (Piece::Text(a), Piece::Text(b)) =
            (self.pieces[c - 1].clone(), self.pieces[c + 1].clone())
        else {
            return;
        };
        let at = a.chars().count();
        self.pieces.splice(c - 1..=c + 1, [Piece::Text(a + &b)]);
        self.put_caret = Some((c - 1, at));
    }

    /// The row in a box `width` wide. Returns the pattern if it has changed.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        width: f32,
        fields: &[FieldItem],
    ) -> Option<String> {
        if self.pieces.is_empty() {
            self.pieces.push(Piece::Text(String::new()));
        }
        let before = self.text();
        let box_id = ui.id().with("pattern_row_box");
        // Esc closes a capsule's menu (the dialog stays).
        if self.menu_open && ui.input(|i| i.key_pressed(Key::Escape)) {
            ui.memory_mut(|m| m.close_popup());
        }
        let focused_piece = self.caret.map(|(n, _)| n);
        // The keys that go past a piece's ends, read before any piece's own field can use them up.
        let keys = ui.input(|i| {
            (
                i.key_pressed(Key::ArrowLeft) && !i.modifiers.shift,
                i.key_pressed(Key::ArrowRight) && !i.modifiers.shift,
                i.key_pressed(Key::Backspace),
                i.key_pressed(Key::Delete),
                i.key_pressed(Key::Home),
                i.key_pressed(Key::End),
            )
        });
        // Keys for the whole row, before a piece's own field takes them.
        if focused_piece.is_some() || self.all {
            let undo = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z));
            if undo {
                self.undo(fields);
            }
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
                self.all = true;
                ui.memory_mut(|m| m.request_focus(box_id));
            }
        }
        if self.all {
            self.keys_for_all(ui, fields);
        }
        let stroke = if self.caret.is_some() || self.all {
            Stroke::new(2.0_f32, p.accent)
        } else {
            Stroke::new(1.0_f32, p.card_stroke)
        };
        let frame = egui::Frame::none()
            .fill(if p.dark {
                Color32::from_gray(0x1c)
            } else {
                Color32::WHITE
            })
            .stroke(stroke)
            .rounding(5.0)
            .inner_margin(egui::Margin::symmetric(8.0, 6.0));
        self.ids.clear();
        let mut caret_now = None;
        let mut changed_piece = None;
        // The pointer is on one of the pieces.
        let mut on_piece = false;
        let mut steps: Vec<Step> = Vec::new();
        let font = FontId::proportional(14.5);
        let out = frame.show(ui, |ui| {
            ui.set_width(width - 16.0);
            ui.set_min_height(44.0);
            ui.spacing_mut().item_spacing = egui::vec2(1.0, 4.0);
            ui.horizontal_wrapped(|ui| {
                let count = self.pieces.len();
                for n in 0..count {
                    match self.pieces[n].clone() {
                        Piece::Text(mut text) => {
                            let id = box_id.with(("piece", n));
                            self.ids.push(id);
                            if let Some((at, offset)) = self.put_caret.filter(|(at, _)| *at == n) {
                                let _ = at;
                                let chars = text.chars().count();
                                let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id)
                                    .unwrap_or_default();
                                state
                                    .cursor
                                    .set_char_range(Some(CCursorRange::one(CCursor::new(
                                        offset.min(chars),
                                    ))));
                                state.store(ui.ctx(), id);
                                ui.memory_mut(|m| m.request_focus(id));
                                self.put_caret = None;
                                self.all = false;
                            }
                            let shown =
                                ui.painter()
                                    .layout_no_wrap(text.clone(), font.clone(), p.text);
                            let w = (shown.size().x + 6.0).clamp(6.0, (width - 40.0).max(6.0));
                            let was = self.caret.filter(|(at, _)| *at == n).map(|(_, c)| c);
                            // egui says a field changed even when Backspace at its start deleted nothing: the text tells.
                            let had = text.clone();
                            let edit = egui::TextEdit::singleline(&mut text)
                                .id(id)
                                .frame(false)
                                .font(font.clone())
                                .text_color(p.text)
                                .margin(egui::Margin::symmetric(0.0, 3.0))
                                .desired_width(w);
                            let out = edit.show(ui);
                            on_piece |= out.response.hovered();
                            if out.response.changed() {
                                changed_piece = Some(n);
                            }
                            // Memory's focus, not the response's: that one is also false while the window is in the background.
                            if ui.memory(|m| m.has_focus(id)) {
                                let at = out.cursor_range.map_or(0, |r| r.primary.ccursor.index);
                                caret_now = Some((n, at));
                                let end = text.chars().count();
                                // The caret was at the very start or end already: the keys go on past the capsule.
                                let (left, right, back, delete, home, end_key) = keys;
                                if left && was == Some(0) && n >= 2 {
                                    steps.push(Step::Caret(n - 2, usize::MAX));
                                }
                                if right && was == Some(end) && at == end && n + 2 < count {
                                    steps.push(Step::Caret(n + 2, 0));
                                }
                                if back && was == Some(0) && at == 0 && n >= 2 && text == had {
                                    steps.push(Step::Remove(n - 1));
                                }
                                if delete
                                    && was == Some(end)
                                    && at == end
                                    && n + 2 < count
                                    && text == had
                                {
                                    steps.push(Step::Remove(n + 1));
                                }
                                if home && count > 1 {
                                    steps.push(Step::Caret(0, 0));
                                }
                                if end_key && count > 1 {
                                    steps.push(Step::Caret(count - 1, usize::MAX));
                                }
                            }
                            self.pieces[n] = Piece::Text(text);
                        }
                        piece => {
                            let label = capsule_label(&piece, fields);
                            let optional = matches!(
                                piece,
                                Piece::Field {
                                    missing: Missing::LeaveOut | Missing::WithText,
                                    ..
                                }
                            );
                            let galley = ui.painter().layout_no_wrap(
                                label,
                                FontId::proportional(13.0),
                                p.text,
                            );
                            let size = egui::vec2(galley.size().x + 2.0 * PAD, 24.0);
                            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                            on_piece |= resp.hovered();
                            paint_capsule(ui, p, rect, optional, self.all || resp.hovered());
                            ui.painter().galley(
                                rect.center() - galley.size() / 2.0,
                                galley,
                                p.text,
                            );
                            let popup = box_id.with(("menu", n));
                            if resp.clicked() {
                                self.menu = Some(n);
                                ui.memory_mut(|m| m.toggle_popup(popup));
                            }
                            if let Some(step) = capsule_menu(ui, popup, &resp, &piece, n, fields) {
                                steps.push(step);
                            }
                        }
                    }
                }
            });
        });
        // A click in the box beside the pieces goes to the end of the text. Not a widget of its own: one registered after the
        // pieces would take their clicks.
        let beside = ui.input(|i| {
            i.pointer.primary_clicked()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|at| out.response.rect.contains(at))
        });
        if beside && !on_piece && caret_now.is_none() {
            steps.push(Step::Caret(self.pieces.len() - 1, usize::MAX));
        }
        if self.all {
            ui.painter().rect_filled(
                out.response.rect.shrink(3.0),
                3.0,
                p.accent.gamma_multiply(0.18),
            );
        }
        if let Some(n) = changed_piece {
            self.history.push(before.clone());
            let at = caret_now
                .filter(|(c, _)| *c == n)
                .map_or(usize::MAX, |(_, at)| at);
            self.reparse(n, at, fields);
        }
        for step in steps {
            match step {
                Step::Caret(n, at) => self.put_caret = Some((n, at)),
                Step::Remove(c) => self.remove(c),
                Step::Change(c, piece) => {
                    self.remember();
                    self.pieces[c] = piece;
                    self.pieces = tidy(std::mem::take(&mut self.pieces), fields);
                }
                Step::AsText => self.as_text = true,
            }
        }
        self.caret = caret_now;
        self.rect = Some(out.response.rect);
        self.menu_open = ui.memory(|m| m.any_popup_open());
        if self.put_caret.is_some() {
            ui.ctx().request_repaint();
        }
        let after = self.text();
        (after != before).then_some(after)
    }

    /// While all of it is selected, the box has the keys: typing or pasting replaces it, Copy and Cut take the whole pattern.
    fn keys_for_all(&mut self, ui: &mut egui::Ui, fields: &[FieldItem]) {
        let events = ui.input(|i| i.events.clone());
        for event in events {
            match event {
                egui::Event::Copy => ui.ctx().copy_text(self.text()),
                egui::Event::Cut => {
                    ui.ctx().copy_text(self.text());
                    self.replace_all("", fields);
                }
                egui::Event::Paste(text) | egui::Event::Text(text) => {
                    self.replace_all(&text, fields)
                }
                egui::Event::Key {
                    key: Key::Backspace | Key::Delete,
                    pressed: true,
                    ..
                } => self.replace_all("", fields),
                egui::Event::Key {
                    key: Key::ArrowLeft | Key::Home,
                    pressed: true,
                    ..
                } => {
                    self.all = false;
                    self.put_caret = Some((0, 0));
                }
                egui::Event::Key {
                    key: Key::ArrowRight | Key::End,
                    pressed: true,
                    ..
                } => {
                    self.all = false;
                    self.put_caret = Some((self.pieces.len() - 1, usize::MAX));
                }
                egui::Event::PointerButton { pressed: true, .. } => self.all = false,
                _ => {}
            }
        }
        // What was done here isn't done again by the piece that gets the caret in this same frame.
        ui.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                        | egui::Event::Text(_)
                        | egui::Event::Key { .. }
                )
            })
        });
    }
}

enum Step {
    Caret(usize, usize),
    Remove(usize),
    Change(usize, Piece),
    AsText,
}

/// Text, a field, text, …, text: neighbours that are both text become one, and there's text around every field. A field that
/// these files can't have stays text, as typed.
fn tidy(all: Vec<Piece>, fields: &[FieldItem]) -> Vec<Piece> {
    let known = |id: &str| fields.is_empty() || fields.iter().any(|f| f.id == id);
    let mut out: Vec<Piece> = vec![Piece::Text(String::new())];
    for piece in all {
        let piece = match piece {
            Piece::Field {
                id,
                digits: 0,
                missing: Missing::Stay,
            } if !known(&id) => Piece::Text(format!("%{id}%")),
            other => other,
        };
        match (out.last_mut(), piece) {
            (Some(Piece::Text(last)), Piece::Text(text)) => last.push_str(&text),
            (_, Piece::Text(text)) => out.push(Piece::Text(text)),
            (Some(Piece::Text(_)), other) => out.push(other),
            (_, other) => {
                out.push(Piece::Text(String::new()));
                out.push(other);
            }
        }
    }
    if !matches!(out.last(), Some(Piece::Text(_))) {
        out.push(Piece::Text(String::new()));
    }
    out
}

/// What a capsule says: the field's name, with its digits as an example ("Track 01"), or what only text can say.
fn capsule_label(piece: &Piece, fields: &[FieldItem]) -> String {
    match piece {
        Piece::Text(text) | Piece::Raw(text) => text.clone(),
        Piece::Field { id, digits, .. } => {
            let name = fields
                .iter()
                .find(|f| f.id == *id)
                .map_or_else(|| field_name(id), |f| f.label.clone());
            match *digits > 1 {
                true => format!("{name} {}1", "0".repeat(*digits as usize - 1)),
                false => name,
            }
        }
    }
}

/// A capsule: an accent tint with an accent edge, which is dashed when the field may be left out.
fn paint_capsule(ui: &egui::Ui, p: &Palette, rect: Rect, optional: bool, lit: bool) {
    let r = rect.height() / 2.0;
    let fill = p.accent.gamma_multiply(match (optional, lit) {
        (true, false) => 0.14,
        (false, false) => 0.28,
        (true, true) => 0.24,
        (false, true) => 0.38,
    });
    let painter = ui.painter();
    painter.rect_filled(rect.shrink(1.0), r, fill);
    let edge = Stroke::new(1.0_f32, p.accent.gamma_multiply(0.85));
    if !optional {
        painter.rect_stroke(rect.shrink(1.0), r, edge);
        return;
    }
    // Around the capsule's edge, in dashes.
    let inner = rect.shrink(1.5);
    let mut points = Vec::new();
    let steps = 12;
    let (rad, cy) = (inner.height() / 2.0, inner.center().y);
    for s in 0..=steps {
        let a = std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * s as f32 / steps as f32;
        points.push(egui::pos2(
            inner.left() + rad + rad * a.cos(),
            cy - rad * a.sin(),
        ));
    }
    for s in 0..=steps {
        let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * s as f32 / steps as f32;
        points.push(egui::pos2(
            inner.right() - rad + rad * a.cos(),
            cy - rad * a.sin(),
        ));
    }
    points.push(points[0]);
    painter.extend(egui::Shape::dashed_line(&points, edge, 3.0, 2.0));
}

/// One line of a capsule's menu, with a check when it's what the capsule does now, as a menu has it: the accent stays the
/// window's Rename button's.
fn menu_item(ui: &mut egui::Ui, on: bool, title: &str) -> egui::Response {
    let p = Palette::new(ui.visuals().dark_mode);
    let (cell, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(240.0), 28.0),
        Sense::click(),
    );
    if resp.hovered() {
        ui.painter().rect_filled(cell, 4.0, p.control_hover);
    }
    if on {
        let mark = Rect::from_center_size(
            egui::pos2(cell.left() + 14.0, cell.center().y),
            egui::Vec2::splat(11.0),
        );
        blaze_ui::icon::paint_tinted(ui, mark, blaze_ui::icon::Icon::Check, p.text);
    }
    ui.painter().text(
        egui::pos2(cell.left() + 30.0, cell.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        FontId::proportional(14.0),
        p.text,
    );
    resp
}

/// A capsule's menu, as on the Mac: what happens to a file without the field, its digits, and Remove.
fn capsule_menu(
    ui: &egui::Ui,
    popup: egui::Id,
    resp: &egui::Response,
    piece: &Piece,
    n: usize,
    fields: &[FieldItem],
) -> Option<Step> {
    let mut step = None;
    // Closed by a click outside, or by choosing something (below): a click that closes on any click would close it as it opens.
    egui::popup::popup_below_widget(
        ui,
        popup,
        resp,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(260.0);
            let heading = |ui: &mut egui::Ui, text: &str| {
                ui.add_space(2.0);
                ui.label(egui::RichText::new(text).size(11.5).strong().weak());
            };
            let Piece::Field {
                id,
                digits,
                missing,
            } = piece
            else {
                if menu_item(ui, false, "Edit as Pattern").clicked() {
                    step = Some(Step::AsText);
                }
                ui.separator();
                if menu_item(ui, false, "Remove").clicked() {
                    step = Some(Step::Remove(n));
                }
                return;
            };
            let change = |digits: u8, missing: Missing| {
                Step::Change(
                    n,
                    Piece::Field {
                        id: id.clone(),
                        digits,
                        missing,
                    },
                )
            };
            if !ALWAYS.contains(&id.as_str()) {
                let name = fields
                    .iter()
                    .find(|f| f.id == *id)
                    .map_or_else(|| field_name(id), |f| f.label.clone());
                heading(ui, &format!("If a File Has No {name}"));
                for (title, to) in [
                    ("Leave It Out", Missing::LeaveOut),
                    ("Leave It Out, with the Text After It", Missing::WithText),
                    ("Don\u{2019}t Rename That File", Missing::Stay),
                    ("Use the Current Name", Missing::Name),
                ] {
                    if menu_item(ui, *missing == to, title).clicked() {
                        step = Some(change(*digits, to));
                    }
                }
                ui.separator();
            }
            if COUNTED.contains(&id.as_str()) {
                heading(ui, "Digits");
                for (title, to) in [("1", 0), ("01", 2), ("001", 3), ("0001", 4)] {
                    if menu_item(ui, *digits == to, title).clicked() {
                        step = Some(change(to, *missing));
                    }
                }
                ui.separator();
            }
            if menu_item(ui, false, "Remove").clicked() {
                step = Some(Step::Remove(n));
            }
        },
    );
    if step.is_some() {
        ui.memory_mut(|m| m.close_popup());
    }
    step
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(id: &str) -> FieldItem {
        FieldItem {
            group: "Song".into(),
            id: id.into(),
            label: field_name(id),
            example: String::new(),
        }
    }

    fn fields() -> Vec<FieldItem> {
        ["track", "artist", "title"].map(field).to_vec()
    }

    /// The pattern comes back as it went in, with text around every capsule.
    #[test]
    fn a_pattern_is_text_and_capsules_in_turn() {
        let mut row = PatternRow::default();
        row.set("[%track%. ]%artist% - %title%", &fields());
        assert_eq!(row.text(), "[%track%. ]%artist% - %title%");
        let kinds: Vec<bool> = row
            .pieces
            .iter()
            .map(|p| matches!(p, Piece::Text(_)))
            .collect();
        assert_eq!(kinds, [true, false, true, false, true, false, true]);
    }

    /// A pasted pattern with a line break: the break is a space, and its fields are capsules.
    #[test]
    fn a_pasted_pattern_becomes_capsules() {
        let mut row = PatternRow::default();
        row.set("", &fields());
        row.replace_all("%artist%\n- %title%", &fields());
        assert_eq!(row.text(), "%artist% - %title%");
        assert_eq!(
            row.pieces
                .iter()
                .filter(|p| !matches!(p, Piece::Text(_)))
                .count(),
            2
        );
    }

    /// The second `%` of a field typed in the text makes it a capsule, and the caret stays after it.
    #[test]
    fn a_field_typed_out_becomes_a_capsule() {
        let mut row = PatternRow::default();
        row.set("%artist% - ", &fields());
        let last = row.pieces.len() - 1;
        row.pieces[last] = Piece::Text(" - %title%!".into());
        row.reparse(last, " - %title%".chars().count(), &fields());
        assert_eq!(row.text(), "%artist% - %title%!");
        assert_eq!(
            row.put_caret,
            Some((4, 0)),
            "after the new capsule, before the !"
        );
    }

    /// A field these files don't have stays text.
    #[test]
    fn an_unknown_field_stays_text() {
        let mut row = PatternRow::default();
        row.set("%nothing% %title%", &fields());
        assert_eq!(
            row.pieces
                .iter()
                .filter(|p| !matches!(p, Piece::Text(_)))
                .count(),
            1
        );
        assert_eq!(row.text(), "%nothing% %title%");
    }

    /// Backspace after a capsule removes it and joins the text around it; Undo brings it back.
    #[test]
    fn removing_a_capsule_joins_its_neighbours_and_undoes() {
        let mut row = PatternRow::default();
        row.set("a%artist%b", &fields());
        row.remove(1);
        assert_eq!(row.text(), "ab");
        assert_eq!(row.put_caret, Some((0, 1)));
        assert_eq!(row.history.last().map(String::as_str), Some("a%artist%b"));
    }

    /// Undo after another pattern was chosen goes back no further than that pattern, however often it's pressed (on the Mac
    /// the old field's steps were still there, and Blaze ended).
    #[test]
    fn undo_after_switching_stays_with_the_new_pattern() {
        let mut row = PatternRow::default();
        row.set("a%artist%b", &fields());
        row.remove(1);
        row.set("%title%", &fields());
        row.caret = Some((2, 0));
        row.insert_field("artist", false);
        for _ in 0..10 {
            row.undo(&fields());
        }
        assert_eq!(row.text(), "%title%");
    }

    /// Add Field puts a capsule at the caret; one found after a `%` takes the place of what was typed.
    #[test]
    fn inserting_a_field() {
        let mut row = PatternRow::default();
        row.set("ab", &fields());
        row.caret = Some((0, 1));
        row.insert_field("title", false);
        assert_eq!(row.text(), "a[%title%b]");
        let mut row = PatternRow::default();
        row.set("x %ti", &fields());
        row.caret = Some((0, 5));
        row.insert_field("title", true);
        assert_eq!(row.text(), "x %title%");
    }
}
