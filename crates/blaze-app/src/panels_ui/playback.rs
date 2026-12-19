//! The middle row of the movie bar. Its slots never depend on the probe's
//! arrival time. Time labels and chapter marks belong to the full row below.
use super::*;

pub(super) const CONTROL_HEIGHT: f32 = 26.;
#[derive(Clone)]
pub struct MoviePicker {
    pub session: u64,
    pub audio: bool,
    pub known: bool,
    pub rows: std::sync::Arc<[blaze_app_core::tracks::PickerRow]>,
}

impl MoviePicker {
    pub fn open(core: &mut AppCore, audio: bool) -> Self {
        let rows = if audio {
            core.audio_picker_rows()
        } else {
            core.subtitle_picker_rows()
        };
        Self {
            session: core.video_controls_session_id(),
            audio,
            known: core.subtitle_tracks_known(),
            rows: rows.into(),
        }
    }
}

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
            held = response.is_pointer_button_down_on() || response.dragged();
            if response.changed() {
                actions.push(PanelAction::MovieLevel(level));
                ui.ctx().request_repaint();
            }
        }
        let mut picker_clicked = false;
        for audio in [true, false] {
            if audio && layout.side < 48. {
                continue;
            }
            let (icon, label) = if audio {
                (Icon::AudioTracks, "Audio track")
            } else {
                (Icon::Captions, "Subtitles")
            };
            let pos = egui::pos2(row.right() - if audio { 36. } else { 12. }, y);
            let response = button(ui, p, pos, icon, 15., label, true);
            if !audio && pr.subtitles {
                ui.painter()
                    .circle_filled(pos + egui::vec2(0., 10.), 1.6, p.accent);
            }
            if response.clicked() {
                let close = pr.picker.as_ref().is_some_and(|t| t.audio == audio);
                actions.push(PanelAction::MoviePicker(
                    (!close).then_some((pr.session, audio)),
                ));
                ui.ctx().request_repaint();
                picker_clicked = true;
            }
        }
        // Register both hit regions even on the click frame.
        if picker_clicked {
            return true;
        }
    }
    if let Some(tracks) = &pr.picker {
        let ctx = ui.ctx();
        let width = (ctx.screen_rect().width() - 32.).clamp(100., 290.);
        let popup = egui::Area::new(egui::Id::new((
            "movie_tracks",
            tracks.session,
            tracks.audio,
        )))
        .order(egui::Order::Foreground)
        .movable(false)
        .pivot(Align2::RIGHT_BOTTOM)
        .fixed_pos(rect.right_top() - egui::vec2(0., 5.))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(width);
                ui.strong(if tracks.audio {
                    "Audio track"
                } else {
                    "Subtitles"
                });
                if tracks.rows.is_empty() {
                    ui.label(if tracks.known {
                        "No tracks available"
                    } else {
                        "Reading tracks…"
                    });
                }
                egui::ScrollArea::vertical()
                    .max_height((rect.top() - 68.).clamp(24., 320.))
                    .show(ui, |ui| {
                        for (row, t) in tracks.rows.iter().enumerate() {
                            if ui
                                .add_enabled(
                                    !t.label.ends_with("Unsupported"),
                                    egui::SelectableLabel::new(t.active, &t.label),
                                )
                                .clicked()
                            {
                                actions.push(PanelAction::MovieTrack {
                                    session: tracks.session,
                                    audio: tracks.audio,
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
        held = true;
    }
    held
}
