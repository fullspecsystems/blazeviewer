//! The middle row of the movie bar. Its slots never depend on the probe's
//! arrival time. Time labels and chapter marks belong to the full row below.
use super::*;
use blaze_app_core::playback_speed::{label as speed_label, SPEEDS};

pub(super) const CONTROL_HEIGHT: f32 = 26.;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PickerKind {
    Titles,
    Audio,
    Subtitles,
    Speed,
}

#[derive(Clone)]
pub struct MoviePicker {
    pub session: u64,
    pub deck: u64,
    pub kind: PickerKind,
    pub extras: Option<usize>,
    pub known: bool,
    pub rows: std::sync::Arc<[blaze_app_core::tracks::PickerRow]>,
}

impl MoviePicker {
    pub fn open(core: &mut AppCore, kind: PickerKind) -> Self {
        let rows = match kind {
            PickerKind::Titles => (0..core.disc_title_count())
                .map(|i| blaze_app_core::tracks::PickerRow {
                    label: core.disc_title_label(i),
                    active: core.current_disc_title() == Some(i),
                })
                .collect(),
            PickerKind::Audio => core.audio_picker_rows(),
            PickerKind::Subtitles => core.subtitle_picker_rows(),
            PickerKind::Speed => speed_rows(core.playback_speed()),
        };
        Self {
            session: core.video_controls_session_id(),
            deck: core.disc_menu_id(),
            kind,
            extras: (kind == PickerKind::Titles).then(|| core.disc_extras_start()),
            known: matches!(kind, PickerKind::Titles | PickerKind::Speed)
                || core.subtitle_tracks_known(),
            rows: rows.into(),
        }
    }
}

/// The speeds on offer, with the one that's playing.
pub fn speed_rows(now: f32) -> Vec<blaze_app_core::tracks::PickerRow> {
    let row = |s: &f32| blaze_app_core::tracks::PickerRow {
        label: speed_label(*s),
        active: *s == now,
    };
    SPEEDS.iter().map(row).collect()
}

/// The speed's number, and what it takes with an arrow on both sides.
const SPEED: f32 = 40.;
const SPEED_WITH_ARROWS: f32 = SPEED + 48.;

/// Match the SwiftUI slots in VideoControls.swift, in logical points.
pub(super) struct PlaybackLayout {
    pub side: f32,
    pub volume_width: f32,
    pub item_offset: f32,
    pub chapter_offset: f32,
}

impl PlaybackLayout {
    pub fn new(width: f32) -> Self {
        let chapter_offset = if width < 300. { 26. } else { 30. };
        let item_offset = chapter_offset * 2.;
        let side = (width * 0.5 - item_offset - 14.).max(0.);
        Self {
            side,
            item_offset,
            chapter_offset,
            volume_width: (side - 28.).clamp(0., 84.),
        }
    }

    /// Where the speed ends, from the right: next to the buttons for a film's tracks, or a recording's
    /// subtitle button.
    fn speed_offset(&self, titles: bool, song: bool, words: bool) -> f32 {
        match (song, titles && self.side >= 78.) {
            (true, _) if words && self.side >= 48. => 28.,
            (true, _) => 0.,
            (_, true) => 78.,
            _ => 52.,
        }
    }
}

fn button(
    ui: &egui::Ui,
    p: &Palette,
    pos: egui::Pos2,
    icon: Icon,
    size: f32,
    label: &str,
    enabled: bool,
) -> egui::Response {
    let hit = egui::Rect::from_center_size(pos, egui::vec2(24., CONTROL_HEIGHT));
    let response = ui.interact(
        hit,
        ui.id().with(icon),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let tint = if enabled {
        icon_tone(response.hovered(), p)
    } else {
        p.text_secondary.gamma_multiply(0.35)
    };
    blaze_ui::icon::paint_tinted(
        ui,
        snap_rect(sq(pos.x, pos.y, size), ui.ctx().pixels_per_point()),
        icon,
        tint,
    );
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    // Its words for a screen reader too, which had a nameless "Custom" (Armin, task #427).
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    response.on_hover_text(label)
}

/// Returns whether a drag or a track menu must hold the transient bar open.
pub(super) fn controls(
    ui: &mut egui::Ui,
    p: &Palette,
    rect: egui::Rect,
    top: f32,
    pr: &InfoProgress,
    actions: &mut Vec<PanelAction>,
) -> bool {
    let row = rect.shrink2(egui::vec2(INFO_PAD, 0.));
    let y = top + CONTROL_HEIGHT / 2.;
    let x = row.center().x;
    let layout = PlaybackLayout::new(row.width());
    let at = |offset| egui::pos2(x + offset, y);
    let mut send = |offset, icon, size, label, enabled, action| {
        if button(ui, p, at(offset), icon, size, label, enabled).clicked() {
            actions.push(PanelAction::DispatchAction(action));
            ui.ctx().request_repaint();
        }
    };
    let (icon, label) = if pr.show_pause {
        (Icon::Pause, "Pause")
    } else {
        (Icon::Play, "Play")
    };
    send(0., icon, 18., label, true, Action::PlayPause);
    if pr.multiple && layout.side >= 26. {
        send(
            -layout.item_offset,
            Icon::MoviePrevious,
            14.,
            "Previous item",
            true,
            Action::Prev,
        );
        send(
            layout.item_offset,
            Icon::MovieNext,
            14.,
            "Next item",
            true,
            Action::SkipNext,
        );
    }
    if let Some(c) = pr
        .chapters
        .as_ref()
        .filter(|c| c.marks.len() > 1 && row.width() >= 164.)
    {
        send(
            -layout.chapter_offset,
            Icon::ChapterPrevious,
            12.,
            "Previous chapter",
            c.previous,
            Action::ChapterPrev,
        );
        send(
            layout.chapter_offset,
            Icon::ChapterNext,
            12.,
            "Next chapter",
            c.next,
            Action::ChapterNext,
        );
    }

    let mut held = false;
    if row.width() >= 164. {
        let (speaker, label) = if pr.level == 0 {
            (Icon::Muted, "Unmute")
        } else {
            (Icon::Volume, "Mute")
        };
        send(
            row.left() + 12. - x,
            speaker,
            16.,
            label,
            true,
            Action::MuteLiveAudio,
        );
        if layout.volume_width >= 32. {
            let rail = egui::Rect::from_min_size(
                egui::pos2(row.left() + 28., y - 10.),
                egui::vec2(layout.volume_width, 20.),
            );
            let mut child =
                ui.new_child(egui::UiBuilder::new().max_rect(rail).id_salt("movie_gain"));
            let mut level = pr.level;
            let response = blaze_ui::level_slider(&mut child, &mut level, layout.volume_width);
            ui.ctx()
                .accesskit_node_builder(response.id, |b| b.set_name("Volume"));
            held = response.is_pointer_button_down_on() || response.dragged();
            if response.changed() {
                actions.push(PanelAction::MovieLevel(level));
                ui.ctx().request_repaint();
            }
        }
        let mut picker_clicked = false;
        for (kind, icon, label, offset) in [
            (PickerKind::Titles, Icon::TableList, "Titles", 60.),
            (PickerKind::Audio, Icon::AudioTracks, "Audio track", 36.),
            (PickerKind::Subtitles, Icon::Captions, "Subtitles", 12.),
        ] {
            if (kind == PickerKind::Titles && (!pr.titles || layout.side < 78.))
                || (kind == PickerKind::Audio && layout.side < 48.)
                // A song has one sound and no subtitles (task #179).
                || (pr.song && kind != PickerKind::Titles)
            {
                continue;
            }
            let pos = egui::pos2(row.right() - offset, y);
            let response = button(ui, p, pos, icon, 15., label, true);
            if kind == PickerKind::Subtitles && pr.subtitles {
                ui.painter()
                    .circle_filled(pos + egui::vec2(0., 10.), 1.6, p.accent);
            }
            if response.clicked() {
                let close = pr.picker.as_ref().is_some_and(|t| t.kind == kind);
                actions.push(PanelAction::MoviePicker(
                    (!close).then_some((pr.session, kind)),
                ));
                ui.ctx().request_repaint();
                picker_clicked = true;
            }
        }
        // A recording's words go on and off: there's one kind, so it's a button, not a list (task #305).
        if pr.song && pr.song_words && layout.side >= 48. {
            let pos = egui::pos2(row.right() - 12., y);
            let response = button(ui, p, pos, Icon::Captions, 15., "Subtitles", true);
            if pr.subtitles {
                ui.painter()
                    .circle_filled(pos + egui::vec2(0., 10.), 1.6, p.accent);
            }
            if response.clicked() {
                actions.push(PanelAction::DispatchAction(Action::ToggleSubtitles));
                ui.ctx().request_repaint();
            }
        }
        let offset = layout.speed_offset(pr.titles, pr.song, pr.song_words);
        let room = layout.side - offset - 4.;
        if room >= SPEED {
            let arrows = room >= SPEED_WITH_ARROWS;
            let end = row.right() - offset - if arrows { 24. } else { 0. };
            let number = egui::Rect::from_min_max(
                egui::pos2(end - SPEED, y - CONTROL_HEIGHT / 2.),
                egui::pos2(end, y + CONTROL_HEIGHT / 2.),
            );
            if arrows {
                for (x, icon, label, action) in [
                    (
                        number.left() - 12.,
                        Icon::Slower,
                        "Play slower",
                        Action::SpeedSlower,
                    ),
                    (
                        number.right() + 12.,
                        Icon::Faster,
                        "Play faster",
                        Action::SpeedFaster,
                    ),
                ] {
                    if button(ui, p, egui::pos2(x, y), icon, 13., label, true).clicked() {
                        actions.push(PanelAction::DispatchAction(action));
                        ui.ctx().request_repaint();
                    }
                }
            }
            let id = ui.id().with("playback_speed");
            let response = ui.interact(number, id, egui::Sense::click());
            let speed = speed_label(pr.speed);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    true,
                    format!("Playback speed {speed}"),
                )
            });
            let tone = if pr.speed == 1. {
                icon_tone(response.hovered(), p)
            } else {
                p.accent
            };
            // Its digits centered on the icons' line, not its line box (which has room below).
            let label = galley(
                ui,
                &speed_label(pr.speed),
                FontId::proportional(13.),
                tone,
                f32::INFINITY,
            );
            let left = number.center().x - label.size().x / 2.;
            paint_vtext(ui, left, number.center().y, &label);
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            // The first click opens the list at once. It doesn't wait for a second.
            if response.double_clicked() {
                actions.push(PanelAction::MoviePicker(None));
                actions.push(PanelAction::DispatchAction(Action::SpeedNormal));
                picker_clicked = true;
            } else if response.clicked() {
                let kind = PickerKind::Speed;
                let close = pr.picker.as_ref().is_some_and(|t| t.kind == kind);
                actions.push(PanelAction::MoviePicker(
                    (!close).then_some((pr.session, kind)),
                ));
                picker_clicked = true;
            }
            if picker_clicked {
                ui.ctx().request_repaint();
            }
            response.on_hover_text("Playback speed (double-click for 1×)");
        }
        // Register both hit regions even on the click frame.
        if picker_clicked {
            return true;
        }
    }
    if let Some(tracks) = &pr.picker {
        picker_popup(ui.ctx(), tracks, Some(rect), actions);
        held = true;
    }
    held
}

/// Playback bar flyout or the same chooser opened from the Linux menu.
pub fn picker_popup(
    ctx: &egui::Context,
    tracks: &MoviePicker,
    bar: Option<egui::Rect>,
    actions: &mut Vec<PanelAction>,
) {
    let width = (ctx.screen_rect().width() - 32.).clamp(100., 290.);
    let popup = egui::Area::new(egui::Id::new(("movie_tracks", tracks.session, tracks.kind)))
        .order(egui::Order::Foreground)
        .movable(false);
    let height = bar.map_or(ctx.screen_rect().height(), |rect| rect.top());
    let popup = if let Some(rect) = bar {
        popup
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(rect.right_top() - egui::vec2(0., 5.))
    } else {
        popup.anchor(Align2::CENTER_TOP, egui::vec2(0., 32.))
    }
    .show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(width);
            ui.strong(match tracks.kind {
                PickerKind::Audio => "Audio track",
                PickerKind::Subtitles => "Subtitles",
                PickerKind::Titles => "Titles",
                PickerKind::Speed => "Speed (double-click for 1×)",
            });
            if tracks.rows.is_empty() {
                ui.label(if tracks.known {
                    "No tracks available"
                } else {
                    "Reading tracks…"
                });
            }
            // A disc can have dozens of tracks. All the speeds should show.
            let most = if tracks.kind == PickerKind::Speed {
                440.
            } else {
                320.
            };
            egui::ScrollArea::vertical()
                .max_height((height - 68.).clamp(24., most))
                .show(ui, |ui| {
                    for (row, t) in tracks.rows.iter().enumerate() {
                        if tracks.extras == Some(row) {
                            ui.separator();
                            ui.strong("Extras");
                        }
                        if ui
                            .add_enabled(
                                !t.label.ends_with("Unsupported"),
                                egui::SelectableLabel::new(t.active, &t.label),
                            )
                            .clicked()
                        {
                            actions.push(PanelAction::MovieTrack {
                                session: tracks.session,
                                deck: tracks.deck,
                                kind: tracks.kind,
                                row,
                            });
                            ui.ctx().request_repaint();
                        }
                    }
                });
        });
    });
    if popup.response.clicked_elsewhere() || !ctx.input(|i| i.focused) {
        actions.push(PanelAction::MoviePicker(None));
        ctx.request_repaint();
    }
}
