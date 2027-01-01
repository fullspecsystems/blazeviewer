//! The **Transcript tab** (task #293) for Windows and Linux: what's said in a film or a recording, to read
//! and to find one's way with. The Mac's `TranscriptView`. A click on a word goes there; the sentence that's
//! heard is marked and kept in view until somebody scrolls away, and "Back to 12:04" brings it back. The
//! footer says how far it has got, and where the text comes from. The core has the text and the times
//! (`transcript_tab.rs`).
//!
//! The text can be as long as a book, so only the paragraphs in sight are laid out; the others are as tall
//! as they were last time, or as their length suggests until then.
//!
//! The search field at the top is the one place the overlay takes keys (`search_keys.rs`, the exception to
//! ADR-023). While it has text, the places found replace the text, by chapter, each with its time.

use std::sync::Arc;

use super::*;
use blaze_app_core::app_core_impl::transcript_tab::{TextFrom, TranscriptPlace};
use blaze_app_core::panels::{TranscriptPanel, TranscriptState};
use blaze_app_core::transcription::text::Page;
use blaze_decode::TrackId;
use egui::accesskit::Role;

/// The footer's height.
pub const FOOTER_H: f32 = 30.0;
const TEXT_SIZE: f32 = 14.0;
const SIDE: f32 = 16.0;
/// Between paragraphs.
const GAP: f32 = 14.0;

#[derive(Clone)]
pub struct TranscriptView {
    pub panel: TranscriptPanel,
    /// Shared from one frame to the next while its version stays: it can be long.
    pub page: Arc<Page>,
    /// For each paragraph, a chapter's heading if one begins there, and its time.
    pub headings: Headings,
    /// The sentence that's heard: its paragraph, and from where to where in bytes.
    pub here: Option<(usize, usize, usize)>,
    /// "12:04", for the way back to it.
    pub here_time: Option<String>,
    pub status: String,
    pub progress: Option<f64>,
    /// The file's own subtitles, and which is shown.
    pub tracks: Vec<(TrackId, String, bool)>,
    /// The text is what an engine hears, and in which language: "English · ggml-parakeet-v3-q4_0".
    pub speech: Option<String>,
    /// Beside the file's own subtitles, Transcribe is offered: there's a model, or one can be downloaded.
    pub offers_speech: bool,
    /// The heard sentence is kept in view (the shell's, since the overlay is rebuilt each time).
    pub follows: bool,
    /// What's looked for, and where it's said: how often, and the first places. The shell's.
    pub search: Search,
}

/// The search field's state, kept by the shell.
#[derive(Clone, Default)]
pub struct Search {
    pub text: String,
    /// It has the keys.
    pub focused: bool,
    pub found: Option<(usize, Arc<Vec<TranscriptPlace>>)>,
    /// The chosen place.
    pub at: usize,
}

/// The field's row.
const FIELD_H: f32 = 40.0;
/// The width the search field's clear button takes at its right end.
const CLEAR_W: f32 = 20.0;

/// A paragraph's heading, if a chapter begins there, and its time.
type Headings = Arc<Vec<(Option<String>, String)>>;

thread_local! {
    /// The page and its headings for the version last seen.
    static SHARED: std::cell::RefCell<Option<(u64, Arc<Page>, Headings)>> =
        const { std::cell::RefCell::new(None) };
}

impl TranscriptView {
    pub fn of(core: &AppCore, panel: TranscriptPanel, follows: bool) -> Self {
        let (page, headings) = SHARED.with(|s| {
            let mut s = s.borrow_mut();
            match s.as_ref() {
                Some((v, page, headings)) if *v == panel.version => {
                    (page.clone(), headings.clone())
                }
                _ => {
                    let page = Arc::new(core.transcript_page().clone());
                    let headings = Arc::new(core.transcript_headings());
                    *s = Some((panel.version, page.clone(), headings.clone()));
                    (page, headings)
                }
            }
        });
        let here = core.transcript_here();
        let here_time = here.and_then(|(p, ..)| headings.get(p).map(|(_, t)| t.clone()));
        let speech = (!panel.own).then(|| {
            let language = core.transcription_language();
            let model = panel.model.clone().unwrap_or_default();
            match language {
                Some(l) => format!("{} · {model}", blaze_decode::tracks::language_display(&l)),
                None => model,
            }
        });
        TranscriptView {
            here,
            here_time,
            status: core.transcript_status(),
            progress: core.transcript_progress(),
            tracks: core.transcript_tracks(),
            speech,
            offers_speech: core.transcript_offers_speech(),
            follows,
            page,
            headings,
            panel,
            search: Search::default(),
        }
    }
}

/// The tab's body: the text in its own scroll area, then the footer.
pub fn body(
    ui: &mut egui::Ui,
    p: &Palette,
    view: &TranscriptView,
    width: f32,
    height: f32,
    actions: &mut Vec<PanelAction>,
) {
    let has_text = !view.page.paragraphs.is_empty();
    if has_text {
        field(ui, p, view, width, actions);
    }
    let text_h = (height - FOOTER_H - if has_text { FIELD_H } else { 0.0 }).max(60.0);
    let (room, _) = ui.allocate_exact_size(egui::vec2(width, text_h), egui::Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(room)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    if !has_text {
        nothing_yet(&mut child, p, view, room);
    } else if let Some((_, places)) = view
        .search
        .found
        .as_ref()
        .filter(|_| !view.search.text.is_empty())
    {
        list(&mut child, p, places, view.search.at, room, actions);
    } else {
        text(&mut child, p, view, room, actions);
        if !view.follows {
            if let Some(time) = &view.here_time {
                back(&mut child, p, room, time, actions);
            }
        }
    }
    footer(ui, p, view, width, actions);
}

/// A field that the overlay gives the keys to while the app says that it has them. Returns what the app has to hear: that somebody put
/// them there (`true`), or that they went elsewhere (`false`).
pub(super) fn field_keys(ui: &egui::Ui, r: &egui::Response, has_keys: bool) -> Option<bool> {
    // Unless it had them and they went elsewhere: Tab, or a screen reader that put them on a line, which egui does after the
    // field is drawn, so that its lost_focus() never comes. It took them back at once, and nobody could leave the field (Armin).
    let had_id = r.id.with("had");
    let had = ui.data(|d| d.get_temp::<bool>(had_id)).unwrap_or(false);
    let left = has_keys && !r.has_focus() && (had || r.lost_focus());
    if has_keys && !r.has_focus() && !left {
        r.request_focus();
    }
    // Asked before: inside data_mut egui's context is locked, and has_focus() locks it again (it hung every test).
    let has = r.has_focus();
    ui.data_mut(|d| d.insert_temp(had_id, has));
    // The keys went back to the app (Esc, a click on the picture): no caret left behind.
    if !has_keys && r.has_focus() && !r.gained_focus() {
        r.surrender_focus();
    }
    if left {
        return Some(false);
    }
    (r.gained_focus() && !has_keys).then_some(true)
}

/// The search field: its text, how many places, the way through them, and a way to empty it.
fn field(
    ui: &mut egui::Ui,
    p: &Palette,
    view: &TranscriptView,
    width: f32,
    actions: &mut Vec<PanelAction>,
) {
    let (row, _) = ui.allocate_exact_size(egui::vec2(width, FIELD_H), egui::Sense::hover());
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row.shrink2(egui::vec2(12.0, 6.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let search = &view.search;
    let mut text = search.text.clone();
    let count = search.found.as_ref().map_or(0, |(n, _)| *n);
    // Room beside the field for "12 of 140" and the two arrows.
    let extra = if text.is_empty() { 0.0 } else { 104.0 };
    let mut edit = blaze_ui::text_field(&ui, &mut text, "Search")
        .id(egui::Id::new("blaze_transcript_search"))
        .desired_width((ui.available_width() - extra).max(60.0));
    if !search.text.is_empty() {
        // The × inside the field's right end, like a search box on a web page: the text stops short of it.
        let row = ui.text_style_height(&egui::TextStyle::Body);
        let pad = ((blaze_ui::CONTROL_H - row) * 0.5).max(0.0);
        edit = edit.margin(egui::Margin {
            left: blaze_ui::FIELD_MARGIN.left,
            right: blaze_ui::FIELD_MARGIN.right + CLEAR_W,
            top: pad,
            bottom: pad,
        });
    }
    let r = ui.add(edit);
    named(&ui, r.id, None, "Search the text", None);
    if !search.text.is_empty() {
        let at = egui::pos2(r.rect.right() - CLEAR_W / 2.0 - 4.0, r.rect.center().y);
        let hit = egui::Rect::from_center_size(at, egui::vec2(CLEAR_W, r.rect.height()));
        let clear = ui.interact(
            hit,
            egui::Id::new("blaze_transcript_clear"),
            egui::Sense::click(),
        );
        let tint = if clear.hovered() {
            p.text
        } else {
            p.text_secondary
        };
        if clear.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
        }
        blaze_ui::icon::paint_tinted(&ui, sq(at.x, at.y, 10.0), Icon::Xmark, tint);
        named(&ui, clear.id, Some(Role::Button), "Clear", None);
        if clear.on_hover_text("Clear").clicked() {
            actions.push(PanelAction::TranscriptSearch(String::new()));
        }
    }
    if r.changed() {
        actions.push(PanelAction::TranscriptSearch(text.clone()));
    }
    if let Some(has) = field_keys(&ui, &r, search.focused) {
        actions.push(PanelAction::TranscriptSearchFocus(has));
    }
    if !text.is_empty() {
        let small = FontId::new(11.5, FontFamily::Proportional);
        let number = if count == 0 {
            String::new()
        } else {
            let words = |n| blaze_app_core::words::number(n);
            format!("{} of {}", words(search.at + 1), words(count))
        };
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(number)
                .font(small)
                .color(p.text_secondary),
        );
        for (icon, label, action) in [
            (
                Icon::ChevronUp,
                "Previous",
                PanelAction::TranscriptPlace(search.at.saturating_sub(1)),
            ),
            (
                Icon::ChevronDown,
                "Next",
                PanelAction::TranscriptPlace((search.at + 1).min(count.saturating_sub(1))),
            ),
        ] {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
            named(&ui, resp.id, Some(Role::Button), label, None);
            let tint = if resp.hovered() {
                p.text
            } else {
                p.text_secondary
            };
            blaze_ui::icon::paint_tinted(
                &ui,
                sq(rect.center().x, rect.center().y, 11.0),
                icon,
                tint,
            );
            if resp.on_hover_text(label).clicked() && count > 0 {
                actions.push(action);
            }
        }
    }
}

/// The places found, by chapter, each with its time and a little of what's said around it.
fn list(
    ui: &mut egui::Ui,
    p: &Palette,
    places: &[TranscriptPlace],
    at: usize,
    room: egui::Rect,
    actions: &mut Vec<PanelAction>,
) {
    let font = FontId::new(13.0, FontFamily::Proportional);
    let small = FontId::new(11.5, FontFamily::Proportional);
    let bold = FontId::new(13.0, FontFamily::Name(blaze_ui::SEMIBOLD.into()));
    let wrap = room.width() - 2.0 * SIDE - 8.0;
    ui.visuals_mut().clip_rect_margin = 0.0;
    egui::ScrollArea::vertical()
        .id_salt("blaze_transcript_places")
        .auto_shrink([false, false])
        .max_height(room.height())
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if places.is_empty() {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new("Not found").color(p.text_secondary));
                });
                return;
            }
            for (i, place) in places.iter().enumerate() {
                if let Some(h) = &place.heading {
                    ui.add_space(8.0);
                    let g = galley(ui, h, bold.clone(), p.text, wrap);
                    let (r, _) = ui.allocate_exact_size(
                        egui::vec2(room.width(), g.size().y + 6.0),
                        egui::Sense::hover(),
                    );
                    ui.painter()
                        .galley(egui::pos2(r.left() + SIDE, r.top() + 3.0), g, p.text);
                }
                let mut job = egui::text::LayoutJob::default();
                job.wrap.max_width = wrap;
                let plain = egui::TextFormat {
                    font_id: font.clone(),
                    color: p.text_secondary,
                    ..Default::default()
                };
                let e = &place.excerpt;
                job.append(
                    &format!("{}  ", place.time),
                    0.0,
                    egui::TextFormat {
                        font_id: small.clone(),
                        ..plain.clone()
                    },
                );
                job.append(&e.before, 0.0, plain.clone());
                job.append(
                    &e.hit,
                    0.0,
                    egui::TextFormat {
                        font_id: bold.clone(),
                        color: p.text,
                        ..plain.clone()
                    },
                );
                job.append(&e.after, 0.0, plain);
                let g = ui.fonts(|f| f.layout_job(job));
                let (r, resp) = ui.allocate_exact_size(
                    egui::vec2(room.width(), g.size().y + 10.0),
                    egui::Sense::click(),
                );
                if i == at {
                    ui.painter().rect_filled(
                        r.shrink2(egui::vec2(6.0, 0.0)),
                        6.0,
                        p.accent.gamma_multiply(0.35),
                    );
                    resp.scroll_to_me(None);
                } else if resp.hovered() {
                    ui.painter()
                        .rect_filled(r.shrink2(egui::vec2(6.0, 0.0)), 6.0, p.control_hover);
                }
                ui.painter()
                    .galley(egui::pos2(r.left() + SIDE, r.top() + 5.0), g, p.text);
                let words = format!("{}{}{}", e.before, e.hit, e.after);
                named(
                    ui,
                    resp.id,
                    Some(Role::Button),
                    words.trim(),
                    Some(&place.time),
                );
                if resp.clicked() {
                    actions.push(PanelAction::TranscriptPlace(i));
                }
            }
        });
}

fn nothing_yet(ui: &mut egui::Ui, p: &Palette, view: &TranscriptView, room: egui::Rect) {
    let font = FontId::new(DETAIL_SIZE, FontFamily::Proportional);
    let what = match &view.panel.state {
        TranscriptState::Failed(why) => why.as_str(),
        _ => view.status.as_str(),
    };
    let mut job =
        egui::text::LayoutJob::simple(what.to_owned(), font, p.text_secondary, room.width() - 48.0);
    job.halign = egui::Align::Center;
    let galley = ui.fonts(|f| f.layout_job(job));
    let at = egui::pos2(room.center().x, room.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, p.text_secondary);
}

/// Paragraphs, each under its heading and time, laid out only when in sight.
fn text(
    ui: &mut egui::Ui,
    p: &Palette,
    view: &TranscriptView,
    room: egui::Rect,
    actions: &mut Vec<PanelAction>,
) {
    let wrap = room.width() - 2.0 * SIDE - 8.0;
    let font = FontId::new(TEXT_SIZE, FontFamily::Proportional);
    let small = FontId::new(11.5, FontFamily::Proportional);
    let bold = FontId::new(13.0, FontFamily::Name(blaze_ui::SEMIBOLD.into()));
    let row = ui.fonts(|f| f.row_height(&font));
    let time_h = ui.fonts(|f| f.row_height(&small)) + 2.0;
    let head_h = ui.fonts(|f| f.row_height(&bold)) + 6.0;
    // Heights measured before, kept while the page and the width are the same.
    let mem = egui::Id::new("blaze_transcript_heights");
    let key = (view.panel.version, wrap.round() as i32);
    let mut heights: Vec<Option<f32>> = ui
        .ctx()
        .data(|d| d.get_temp::<((u64, i32), Vec<Option<f32>>)>(mem))
        .filter(|(k, _)| *k == key)
        .map(|(_, h)| h)
        .unwrap_or_default();
    heights.resize(view.page.paragraphs.len(), None);
    let chars_per_line = (wrap / (TEXT_SIZE * 0.48)).max(10.0);
    let guess = |i: usize| -> f32 {
        let para = &view.page.paragraphs[i];
        let chars: usize = para.sentences.iter().map(|s| s.text.len()).sum();
        let lines = (chars as f32 / chars_per_line).ceil().max(1.0);
        let head = if view.headings[i].0.is_some() {
            head_h
        } else {
            0.0
        };
        head + time_h + lines * row + GAP
    };
    let tops: Vec<f32> = heights
        .iter()
        .enumerate()
        .scan(0.0, |y, (i, h)| {
            let top = *y;
            *y += h.unwrap_or_else(|| guess(i));
            Some(top)
        })
        .collect();
    let total = tops.last().copied().unwrap_or(0.0)
        + heights
            .last()
            .and_then(|h| *h)
            .unwrap_or_else(|| guess(heights.len() - 1));
    let id = egui::Id::new("blaze_transcript_scroll");
    let mut area = egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .max_height(room.height());
    // Keep the heard sentence's paragraph in view, a third of the way down.
    if view.follows {
        if let Some(&top) = view.here.and_then(|(para, ..)| tops.get(para)) {
            let target = (top - room.height() / 3.0).clamp(0.0, (total - room.height()).max(0.0));
            area = area.vertical_scroll_offset(target);
        }
    }
    ui.visuals_mut().clip_rect_margin = 0.0;
    let out = area.show_viewport(ui, |ui, viewport| {
        ui.set_height(total);
        let left = ui.max_rect().left() + SIDE;
        let origin = ui.max_rect().top();
        let first = tops
            .partition_point(|&t| t <= viewport.top())
            .saturating_sub(1);
        for i in first..view.page.paragraphs.len() {
            let top = tops[i];
            if top > viewport.bottom() {
                break;
            }
            let mut y = origin + top;
            let (heading, time) = &view.headings[i];
            if let Some(h) = heading {
                let g = galley(ui, h, bold.clone(), p.text, wrap);
                ui.painter().galley(egui::pos2(left, y + 4.0), g, p.text);
                y += head_h;
            }
            let g = galley(ui, time, small.clone(), p.text_secondary, wrap);
            let time_rect = egui::Rect::from_min_size(egui::pos2(left, y), g.size());
            ui.painter().galley(time_rect.min, g, p.text_secondary);
            let r = ui.interact(time_rect, ui.id().with(("t", i)), egui::Sense::click());
            // The line says its time itself; this is only the mouse's.
            ui.ctx().accesskit_node_builder(r.id, |b| b.set_hidden());
            if r.clicked() {
                actions.push(PanelAction::TranscriptGo {
                    paragraph: i,
                    offset: 0,
                });
            }
            y += time_h;
            let para = &view.page.paragraphs[i];
            let text: String = para.sentences.iter().map(|s| s.text.as_str()).collect();
            let here = view
                .here
                .filter(|(hp, ..)| *hp == i)
                .map(|(_, a, b)| (a, b));
            let job = paragraph_job(&text, here, &font, p, wrap);
            let g = ui.fonts(|f| f.layout_job(job));
            let rect = egui::Rect::from_min_size(egui::pos2(left, y), g.size());
            let r = ui.interact(rect, ui.id().with(("p", i)), egui::Sense::click());
            // For a screen reader, only the lines in view, as they're drawn (a transcript can be a book): its words, its
            // time, and "now" while it's the one heard. Its action goes there (task #427).
            let when = match here {
                Some(_) => format!("{time}, now"),
                None => time.clone(),
            };
            named(ui, r.id, Some(Role::Button), text.trim(), Some(&when));
            if r.clicked() {
                // A screen reader's press, or Enter, has no pointer: the line's start (Armin: 0 of 4 went anywhere).
                let offset = r.interact_pointer_pos().map_or(0, |pos| {
                    let char_at = g.cursor_from_pos(pos - rect.min).ccursor.index;
                    text.char_indices()
                        .nth(char_at)
                        .map_or(text.len(), |(b, _)| b)
                });
                actions.push(PanelAction::TranscriptGo {
                    paragraph: i,
                    offset,
                });
            }
            if r.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            ui.painter().galley(rect.min, g, p.text);
            heights[i] = Some(y + rect.height() + GAP - (origin + top));
        }
    });
    // Scrolled by hand: stop following until asked.
    let wheel = ui
        .ctx()
        .input(|i| i.smooth_scroll_delta.y != 0.0 || i.raw_scroll_delta.y != 0.0);
    let over = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|at| room.contains(at));
    if view.follows && wheel && over {
        actions.push(PanelAction::TranscriptFollow(false));
    }
    let _ = out;
    ui.ctx().data_mut(|d| d.insert_temp(mem, (key, heights)));
}

/// A paragraph's text, with the heard sentence marked.
fn paragraph_job(
    text: &str,
    here: Option<(usize, usize)>,
    font: &FontId,
    p: &Palette,
    wrap: f32,
) -> egui::text::LayoutJob {
    let plain = egui::TextFormat {
        font_id: font.clone(),
        color: p.text,
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap;
    match here.filter(|&(a, b)| {
        a <= b && b <= text.len() && text.is_char_boundary(a) && text.is_char_boundary(b)
    }) {
        Some((a, b)) => {
            job.append(&text[..a], 0.0, plain.clone());
            let marked = egui::TextFormat {
                background: p.accent.gamma_multiply(0.5),
                ..plain.clone()
            };
            job.append(&text[a..b], 0.0, marked);
            job.append(&text[b..], 0.0, plain);
        }
        None => job.append(text, 0.0, plain),
    }
    job
}

/// "Back to 12:04", over the foot of the text, after someone scrolled away from what's heard.
/// Its name for a screen reader, with a role and words that follow it. Nothing is built without a screen reader.
pub(super) fn named(
    ui: &egui::Ui,
    id: egui::Id,
    role: Option<Role>,
    name: &str,
    description: Option<&str>,
) {
    ui.ctx().accesskit_node_builder(id, |b| {
        if let Some(role) = role {
            b.set_role(role);
        }
        b.set_name(name);
        if let Some(d) = description.filter(|d| !d.is_empty()) {
            b.set_description(d);
        }
    });
}

fn back(
    ui: &mut egui::Ui,
    p: &Palette,
    room: egui::Rect,
    time: &str,
    actions: &mut Vec<PanelAction>,
) {
    let font = FontId::new(12.5, FontFamily::Proportional);
    let g = galley(
        ui,
        &format!("Back to {time}"),
        font,
        p.on_accent,
        room.width(),
    );
    let size = g.size() + egui::vec2(24.0, 10.0);
    let rect = egui::Rect::from_center_size(
        egui::pos2(room.center().x, room.bottom() - 10.0 - size.y / 2.0),
        size,
    );
    let r = ui.interact(rect, ui.id().with("transcript_back"), egui::Sense::click());
    named(
        ui,
        r.id,
        Some(Role::Button),
        &format!("Back to {time}"),
        None,
    );
    let fill = if r.hovered() {
        p.accent.gamma_multiply(0.85)
    } else {
        p.accent
    };
    ui.painter().rect_filled(rect, size.y / 2.0, fill);
    ui.painter()
        .galley(rect.center() - g.size() / 2.0, g, p.on_accent);
    if r.clicked() {
        actions.push(PanelAction::TranscriptFollow(true));
    }
}

/// How far it is, and where the text comes from.
fn footer(
    ui: &mut egui::Ui,
    p: &Palette,
    view: &TranscriptView,
    width: f32,
    actions: &mut Vec<PanelAction>,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, FOOTER_H), egui::Sense::hover());
    let painter = ui.painter();
    painter.hline(
        rect.x_range(),
        rect.top(),
        egui::Stroke::new(1.0_f32, p.card_stroke),
    );
    if let Some(done) = view.progress {
        let w = rect.width() * done.clamp(0.0, 1.0) as f32;
        painter.rect_filled(
            egui::Rect::from_min_size(rect.left_top(), egui::vec2(w, 2.0)),
            0.0,
            p.accent,
        );
    }
    let small = FontId::new(11.5, FontFamily::Proportional);
    let found = view
        .search
        .found
        .as_ref()
        .filter(|_| !view.search.text.is_empty());
    let status = match found {
        Some((0, _)) => "Not found".to_string(),
        Some((1, _)) => "1 place".to_string(),
        Some((n, _)) => format!("{} places", blaze_app_core::words::number(*n)),
        None if view.page.paragraphs.is_empty() => String::new(),
        None => view.status.clone(),
    };
    let source = match view.tracks.iter().find(|t| t.2) {
        // "English · SubRip": the kind of file is in the menu.
        Some((_, name, _)) => name.split(" · ").next().unwrap_or(name).to_string(),
        None => view.speech.clone().unwrap_or_default(),
    };
    let src = galley(ui, &source, small.clone(), p.text_secondary, width / 2.0);
    let src_rect = egui::Rect::from_min_size(
        egui::pos2(
            rect.right() - SIDE - src.size().x,
            rect.center().y - src.size().y / 2.0,
        ),
        src.size(),
    );
    let st = galley(
        ui,
        &status,
        small,
        p.text_secondary,
        (src_rect.left() - rect.left() - 2.0 * SIDE).max(20.0),
    );
    ui.painter().galley(
        egui::pos2(rect.left() + SIDE, rect.center().y - st.size().y / 2.0),
        st,
        p.text_secondary,
    );
    // Where it comes from: the file's own subtitles, or what's heard.
    let choices = !view.tracks.is_empty();
    let r = ui.interact(
        src_rect.expand(4.0),
        ui.id().with("transcript_source"),
        egui::Sense::click(),
    );
    let role = (!view.tracks.is_empty()).then_some(Role::Button);
    let name = match source.is_empty() {
        // A karaoke song's words are read from its picture: the status says so.
        true => "Where the text comes from".to_string(),
        false => format!("Text from {source}"),
    };
    named(ui, r.id, role, &name, Some(&status));
    ui.painter().galley(
        src_rect.min,
        src,
        if choices && r.hovered() {
            p.text
        } else {
            p.text_secondary
        },
    );
    if !choices {
        return;
    }
    let popup = ui.id().with("transcript_sources");
    if r.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup));
    }
    egui::popup::popup_above_or_below_widget(
        ui,
        popup,
        &r,
        egui::AboveOrBelow::Above,
        egui::PopupCloseBehavior::CloseOnClick,
        |ui| {
            ui.set_min_width(200.0);
            ui.strong("Subtitles");
            for (id, name, shown) in &view.tracks {
                if ui.add(egui::SelectableLabel::new(*shown, name)).clicked() {
                    actions.push(PanelAction::TranscriptFrom(TextFrom::Track(*id)));
                }
            }
            if let Some(speech) = &view.speech {
                ui.separator();
                ui.strong("Transcribe");
                if ui.add(egui::SelectableLabel::new(false, speech)).clicked() {
                    actions.push(PanelAction::TranscriptFrom(TextFrom::Speech));
                }
            } else if view.offers_speech && view.tracks.iter().any(|t| t.2) {
                ui.separator();
                if ui
                    .add(egui::SelectableLabel::new(false, "Transcribe"))
                    .clicked()
                {
                    actions.push(PanelAction::TranscriptFrom(TextFrom::Speech));
                }
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use blaze_app_core::transcription::{plan::Spans, Word};
    use std::time::Duration;

    fn view(follows: bool) -> TranscriptView {
        let words: Vec<Word> = (0..400)
            .map(|i| Word {
                start: Duration::from_millis(i * 400),
                end: Duration::from_millis(i * 400 + 300),
                text: if i % 12 == 11 {
                    " word.".into()
                } else {
                    " word".into()
                },
            })
            .collect();
        let mut done = Spans::default();
        done.add(Duration::ZERO, Duration::from_secs(200));
        let page = Page::of_words(&words, &done, &[]);
        let headings = page
            .paragraphs
            .iter()
            .map(|p| (None, format!("0:{:02}", p.start().as_secs())))
            .collect();
        TranscriptView {
            panel: TranscriptPanel {
                state: TranscriptState::Text,
                version: 1,
                done: Duration::from_secs(160),
                length: Some(Duration::from_secs(200)),
                model: Some("model".into()),
                own: false,
                models: None,
                speakers: None,
            },
            here: Some((0, 0, 10)),
            here_time: Some("0:04".into()),
            status: "2:40 of 3:20 transcribed".into(),
            progress: Some(0.8),
            tracks: Vec::new(),
            speech: Some("English · model".into()),
            offers_speech: true,
            follows,
            page: Arc::new(page),
            headings: Arc::new(headings),
            search: Search::default(),
        }
    }

    /// What a screen reader finds (task #427): each line in view by its words, with its time and "now" for the one heard,
    /// and not the whole book; the search field by name.
    #[test]
    fn a_screen_reader_hears_the_lines_in_view() {
        // A silence after each sentence: a paragraph each, far more than fit.
        let words: Vec<Word> = (0..400u64)
            .map(|i| {
                let start = Duration::from_millis(i * 400) + Duration::from_secs(5 * (i / 12));
                Word {
                    start,
                    end: start + Duration::from_millis(300),
                    text: if i % 12 == 11 {
                        " word.".into()
                    } else {
                        " word".into()
                    },
                }
            })
            .collect();
        let mut done = Spans::default();
        done.add(Duration::ZERO, Duration::from_secs(400));
        let page = Page::of_words(&words, &done, &[]);
        let headings = page
            .paragraphs
            .iter()
            .map(|p| {
                (
                    None,
                    format!(
                        "{}:{:02}",
                        p.start().as_secs() / 60,
                        p.start().as_secs() % 60
                    ),
                )
            })
            .collect();
        let view = TranscriptView {
            page: Arc::new(page),
            headings: Arc::new(headings),
            ..view(true)
        };
        assert!(
            view.page.paragraphs.len() > 20,
            "{}",
            view.page.paragraphs.len()
        );
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        ctx.enable_accesskit();
        let p = Palette::new(true);
        let mut update = None;
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(360.0, 500.0),
                )),
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| body(ui, &p, &view, 360.0, 500.0, &mut Vec::new()));
            });
            update = out.platform_output.accesskit_update.or(update);
        }
        let nodes = update.expect("a tree").nodes;
        let lines: Vec<_> = nodes
            .iter()
            .filter(|(_, n)| {
                n.role() == Role::Button && n.name().is_some_and(|w| w.starts_with("word"))
            })
            .collect();
        assert!(!lines.is_empty(), "the lines are there");
        assert!(
            lines.len() < view.page.paragraphs.len(),
            "only those in view: {} of {}",
            lines.len(),
            view.page.paragraphs.len()
        );
        // The tree's nodes come in no order: the one heard is the first paragraph, and it's the only one said so.
        let now: Vec<_> = lines
            .iter()
            .filter_map(|(_, n)| n.description())
            .filter(|d| d.ends_with("now"))
            .collect();
        assert_eq!(now, ["0:00, now"], "the one heard");
        assert!(nodes
            .iter()
            .any(|(_, n)| n.name() == Some("Search the text")));
    }

    /// Tab in the search field goes on to the lines, and the app hears that the field let go (Armin: three Tabs stayed in
    /// it, and Narrator couldn't walk past the first line).
    #[test]
    fn tab_leaves_the_search_field() {
        let mut view = view(true);
        view.search.focused = true;
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        let p = Palette::new(true);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 500.0));
        let field = egui::Id::new("blaze_transcript_search");
        let mut told = false;
        for frame in 0..4 {
            let events = match frame {
                2 => vec![egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                _ => Vec::new(),
            };
            let mut actions = Vec::new();
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::none())
                        .show(ctx, |ui| body(ui, &p, &view, 360.0, 500.0, &mut actions));
                },
            );
            if frame == 1 {
                assert_eq!(
                    ctx.memory(|m| m.focused()),
                    Some(field),
                    "the field has the keys"
                );
            }
            if actions
                .iter()
                .any(|a| matches!(a, PanelAction::TranscriptSearchFocus(false)))
            {
                told = true;
                // As the shell does when it hears it.
                view.search.focused = false;
            }
        }
        assert!(told, "the app heard that the field let go");
        assert_ne!(
            ctx.memory(|m| m.focused()),
            Some(field),
            "and the keys stayed gone"
        );
    }

    /// A screen reader that puts the keys on a line, from the field: the field lets them go and the app hears it, as egui
    /// moves them only when it reaches the line, after the field (Armin: they were back in the field 0.7 s later).
    #[test]
    fn a_screen_reader_moves_the_keys_from_the_field_to_a_line() {
        let mut view = view(true);
        view.search.focused = true;
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        ctx.enable_accesskit();
        let p = Palette::new(true);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 500.0));
        let field = egui::Id::new("blaze_transcript_search");
        let mut line = None;
        let mut told = false;
        for frame in 0..6 {
            let events = match (frame, line) {
                (3, Some(target)) => vec![egui::Event::AccessKitActionRequest(
                    egui::accesskit::ActionRequest {
                        action: egui::accesskit::Action::Focus,
                        target,
                        data: None,
                    },
                )],
                _ => Vec::new(),
            };
            let mut actions = Vec::new();
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::none())
                        .show(ctx, |ui| body(ui, &p, &view, 360.0, 500.0, &mut actions));
                },
            );
            if let Some(update) = out.platform_output.accesskit_update {
                line = line.or_else(|| {
                    update
                        .nodes
                        .iter()
                        .find(|(_, n)| n.description() == Some("0:00, now"))
                        .map(|(id, _)| *id)
                });
            }
            if frame == 2 {
                assert_eq!(
                    ctx.memory(|m| m.focused()),
                    Some(field),
                    "the field has the keys"
                );
            }
            if actions
                .iter()
                .any(|a| matches!(a, PanelAction::TranscriptSearchFocus(false)))
            {
                told = true;
                view.search.focused = false;
            }
        }
        assert!(line.is_some());
        assert!(told, "the app heard that the field let go");
        assert_ne!(
            ctx.memory(|m| m.focused()),
            Some(field),
            "and the keys stayed on the line"
        );
    }

    /// A screen reader's press on a line has no pointer: it goes to the line's start (Armin, task #427).
    #[test]
    fn a_screen_readers_press_on_a_line_goes_there() {
        let view = view(true);
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        ctx.enable_accesskit();
        let p = Palette::new(true);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 500.0));
        let mut line = None;
        let mut actions = Vec::new();
        for frame in 0..3 {
            let events = match (frame, line) {
                (2, Some(target)) => vec![egui::Event::AccessKitActionRequest(
                    egui::accesskit::ActionRequest {
                        action: egui::accesskit::Action::Default,
                        target,
                        data: None,
                    },
                )],
                _ => Vec::new(),
            };
            actions.clear();
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::none())
                        .show(ctx, |ui| body(ui, &p, &view, 360.0, 500.0, &mut actions));
                },
            );
            if let Some(update) = out.platform_output.accesskit_update {
                line = line.or_else(|| {
                    update
                        .nodes
                        .iter()
                        .find(|(_, n)| n.description() == Some("0:00, now"))
                        .map(|(id, _)| *id)
                });
            }
        }
        assert!(line.is_some(), "the line heard is in the tree");
        assert!(
            actions.iter().any(|a| matches!(
                a,
                PanelAction::TranscriptGo {
                    paragraph: 0,
                    offset: 0
                }
            )),
            "it went to the line's start ({} actions)",
            actions.len()
        );
    }

    /// Run the tab in a 360 × 500 room for two frames with `events` in the second; what it asked for.
    fn run(view: &TranscriptView, events: Vec<egui::Event>) -> Vec<PanelAction> {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        let p = Palette::new(true);
        let mut actions = Vec::new();
        for events in [Vec::new(), events] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(360.0, 500.0),
                )),
                events,
                ..Default::default()
            };
            actions.clear();
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| body(ui, &p, view, 360.0, 500.0, &mut actions));
            });
        }
        actions
    }

    #[test]
    fn scrolling_away_stops_following_and_back_follows_again() {
        let at = egui::pos2(180.0, 200.0);
        let wheel = vec![
            egui::Event::PointerMoved(at),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -120.0),
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let actions = run(&view(true), wheel);
        assert!(actions
            .iter()
            .any(|a| matches!(a, PanelAction::TranscriptFollow(false))));
        // Not following: "Back to 0:04" at the foot of the text, above the footer.
        let back = egui::pos2(180.0, 500.0 - FOOTER_H - 10.0 - 12.0);
        let click = vec![
            egui::Event::PointerMoved(back),
            egui::Event::PointerButton {
                pos: back,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: back,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let actions = run(&view(false), click);
        assert!(actions
            .iter()
            .any(|a| matches!(a, PanelAction::TranscriptFollow(true))));
    }

    #[test]
    fn a_click_on_a_word_goes_to_it() {
        // The first paragraph's text starts under the search field and its time, at the left.
        let at = egui::pos2(SIDE + 30.0, FIELD_H + 30.0);
        let click = vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let actions = run(&view(false), click);
        assert!(
            actions.iter().any(
                |a| matches!(a, PanelAction::TranscriptGo { paragraph: 0, offset } if *offset > 0)
            ),
            "a click on the first paragraph's text"
        );
    }
}
