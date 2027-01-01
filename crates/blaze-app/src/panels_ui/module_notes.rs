//! The notes of a tracker module going by while it plays (task #294): a small card, the rows around the
//! one that's heard, and how loud each channel is. The Mac's `ModuleNotesView`. The core says which
//! rows, and where all of it goes.

use super::*;
use blaze_app_core::module_notes::{NotesFrame, Shown, CARD, HEAD, NUMBER, ROW, TEXT};

const SIDE: f32 = 10.0;

#[derive(Debug, Clone, PartialEq)]
pub struct NotesPanel {
    pub shown: Shown,
    /// How loud each channel is, from 0 to 1.
    pub levels: Vec<f32>,
    pub frame: NotesFrame,
    pub card: blaze_decode::SongCard,
    /// Under the title: "ProTracker MOD (M.K.), 4 channels · 1:01", and the file with its folders.
    pub lines: [String; 2],
}

impl NotesPanel {
    pub fn of(core: &AppCore) -> Option<Self> {
        Some(NotesPanel {
            shown: core.module_notes()?.clone(),
            levels: core.module_levels().to_vec(),
            frame: core.module_notes_frame()?,
            card: core.song_card()?.clone(),
            lines: core.module_card_lines(),
        })
    }
}

pub fn module_notes(
    ctx: &egui::Context,
    p: &Palette,
    base_alpha: u8,
    content: egui::Rect,
    n: &NotesPanel,
) {
    let shown = &n.shown;
    let layout = &shown.layout;
    let font = FontId::new(TEXT, FontFamily::Monospace);
    let width = |c| ctx.fonts(|f| f.glyph_width(&font, c));
    let letter = width('0');
    // Some fonts have to borrow the middle dot from another one, where it's wider.
    let dot = if (width('·') - letter).abs() < 0.01 {
        "·"
    } else {
        "."
    };
    let step = layout.cell + layout.gap;
    let letters = NUMBER + shown.channels.len() * step - layout.gap;
    let size = egui::vec2(
        letters as f32 * letter + 2.0 * SIDE,
        HEAD + shown.rows.len() as f32 * ROW,
    );
    let bottom = content.bottom() - n.frame.bottom;
    let at = egui::pos2(content.center().x - size.x / 2.0, bottom - size.y);
    egui::Area::new(egui::Id::new("blaze_module_notes"))
        .order(egui::Order::Background)
        .fixed_pos(at)
        .interactable(false)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let x = |channel: usize| rect.left() + SIDE + (NUMBER + channel * step) as f32 * letter;
            for (i, channel) in shown.channels.iter().enumerate() {
                let level = n.levels.get(i).copied().unwrap_or(0.0);
                let name = if layout.cell == 13 {
                    format!("Channel {channel}")
                } else {
                    channel.to_string()
                };
                head(
                    ui,
                    p,
                    egui::pos2(x(i), rect.top()),
                    layout.cell as f32 * letter,
                    name,
                    level,
                );
            }
            let middle = shown.rows.len() / 2;
            for (i, row) in shown.rows.iter().enumerate() {
                let Some(number) = row.number else {
                    continue;
                };
                let top = rect.top() + HEAD + i as f32 * ROW;
                let place = egui::Rect::from_min_size(
                    egui::pos2(rect.left(), top),
                    egui::vec2(size.x, ROW),
                );
                let heard = i == middle;
                if heard {
                    ui.painter().rect(
                        place.shrink(0.5),
                        5.0,
                        p.accent.gamma_multiply(0.22),
                        egui::Stroke::new(1.0_f32, p.accent.gamma_multiply(0.6)),
                    );
                } else if number % 4 == 0 {
                    let strength = if number % 16 == 0 { 0.08 } else { 0.04 };
                    ui.painter().rect_filled(
                        place.shrink(0.5),
                        5.0,
                        p.text.gamma_multiply(strength),
                    );
                }
                let fade = 1.0 - 0.55 * i.abs_diff(middle) as f32 / (middle + 3) as f32;
                let fade = if heard { 1.0 } else { fade };
                for (letters, part, color) in
                    written(p, &row.text, number, (layout.cell, step), heard)
                {
                    let part = part.replace('.', dot);
                    let color = color.gamma_multiply(fade);
                    let part = ui.fonts(|f| f.layout_no_wrap(part, font.clone(), color));
                    let x = rect.left() + SIDE + letters as f32 * letter;
                    let y = place.center().y - part.size().y / 2.0;
                    ui.painter().galley(egui::pos2(x, y), part, color);
                }
            }
        });
    if let Some(above) = n.frame.card_bottom {
        small_card(ctx, p, base_alpha, content, n, above);
    }
}

/// A channel's number, and a bar for how loud it is.
fn head(ui: &egui::Ui, p: &Palette, at: egui::Pos2, width: f32, name: String, level: f32) {
    let font = FontId::new(11.0, FontFamily::Name(blaze_ui::SEMIBOLD.into()));
    let name = ui.fonts(|f| f.layout_no_wrap(name, font, p.text_secondary));
    let y = at.y + 7.0 - name.size().y / 2.0;
    ui.painter()
        .galley(egui::pos2(at.x, y), name, p.text_secondary);
    let bar = |w: f32| egui::Rect::from_min_size(at + egui::vec2(0.0, 17.0), egui::vec2(w, 4.0));
    ui.painter()
        .rect_filled(bar(width), 2.0, p.text.gamma_multiply(0.08));
    if level > 0.02 {
        ui.painter()
            .rect_filled(bar((level * width).max(4.0)), 2.0, p.accent);
    }
}

/// A row in its colours: note, instrument, volume and effect, each with how many letters come before
/// it. One text for all of it would drift, since the letters' widths get rounded.
fn written(
    p: &Palette,
    text: &str,
    number: usize,
    (cell, step): (usize, usize),
    heard: bool,
) -> Vec<(usize, String, Color32)> {
    let volume = if p.dark {
        Color32::from_rgb(0x7D, 0xB4, 0xFF)
    } else {
        Color32::from_rgb(0x1F, 0x5F, 0xBF)
    };
    let color = if heard { p.text } else { p.text_secondary };
    let mut all = vec![(0, format!("{number:3}"), color)];
    let parts = [
        (0, 3, p.text),
        (4, 6, p.accent),
        (6, 9, volume),
        (10, 13, p.text_secondary),
    ];
    // All of it is ASCII, so a letter is a byte.
    for start in (0..text.len()).step_by(step) {
        for (from, to, color) in parts.iter().filter(|part| part.1 <= cell) {
            let part = text.get(start + from..start + to).unwrap_or_default();
            if part.trim().is_empty() {
                continue;
            }
            let empty = part.bytes().all(|b| matches!(b, b'.' | b' '));
            let faint = p.text.gamma_multiply(0.2);
            let color = if empty { faint } else { *color };
            all.push((NUMBER + start + from, part.to_string(), color));
        }
    }
    all
}

/// What it is, while the notes have the card's place.
fn small_card(
    ctx: &egui::Context,
    p: &Palette,
    base_alpha: u8,
    content: egui::Rect,
    n: &NotesPanel,
    above: f32,
) {
    const TILE: f32 = 60.0;
    let width = n.frame.card_width;
    let at = egui::pos2(
        content.center().x - width / 2.0,
        content.bottom() - above - CARD,
    );
    let place = (Align2::LEFT_TOP, at - ctx.screen_rect().left_top(), CARD);
    let draw = |ui: &mut egui::Ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, CARD), egui::Sense::hover());
        let tile =
            egui::Rect::from_min_size(rect.min + egui::vec2(10.0, 10.0), egui::Vec2::splat(TILE));
        ui.painter()
            .rect_filled(tile, PANEL_RADIUS - 6.0, p.control);
        let mark = egui::Rect::from_center_size(
            tile.center() - egui::vec2(0.0, 8.0),
            egui::Vec2::splat(23.0),
        );
        blaze_ui::icon::paint_tinted(ui, mark, blaze_ui::icon::Icon::Waveform, p.accent);
        let bold = |size| FontId::new(size, FontFamily::Name(blaze_ui::SEMIBOLD.into()));
        let format = galley(ui, &n.card.format, bold(11.0), p.text, TILE - 8.0);
        let x = tile.center().x - format.size().x / 2.0;
        let y = tile.bottom() - 7.0 - format.size().y;
        ui.painter().galley(egui::pos2(x, y), format, p.text);

        let x = tile.right() + 14.0;
        let room = rect.right() - 14.0 - x;
        let title = galley(ui, &n.card.title, bold(16.0), p.text, room);
        let small = FontId::new(13.0, FontFamily::Proportional);
        let line = |text: &str| galley(ui, text, small.clone(), p.text_secondary, room);
        let [facts, file] = &n.lines;
        // Of the path, the file's name is what has to stay.
        let width = |text: &str| {
            let text = text.to_owned();
            ui.fonts(|f| {
                f.layout_no_wrap(text, small.clone(), p.text_secondary)
                    .size()
                    .x
            })
        };
        let file = keep_end(file, |text| width(text) <= room);
        let lines = [facts, &file].into_iter().filter(|l| !l.is_empty());
        let lines: Vec<_> = lines.map(|l| line(l)).collect();
        let below: f32 = lines.iter().map(|l| 2.0 + l.size().y).sum();
        let mut y = rect.center().y - (title.size().y + below) / 2.0;
        let next = y + title.size().y + 2.0;
        ui.painter().galley(egui::pos2(x, y), title, p.text);
        y = next;
        for line in lines {
            let height = line.size().y;
            ui.painter()
                .galley(egui::pos2(x, y), line, p.text_secondary);
            y += height + 2.0;
        }
    };
    sdf_window(
        ctx,
        p,
        base_alpha,
        "blaze_module_card",
        place,
        PANEL_RADIUS,
        egui::Margin::ZERO,
        1.0,
        Is::Picture,
        draw,
    );
}

/// As much of the end as `fits`, after an ellipsis if that isn't all of it.
fn keep_end(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(text) {
        return text.into();
    }
    let starts: Vec<usize> = text.char_indices().skip(1).map(|(i, _)| i).collect();
    let short = |i: usize| format!("\u{2026}{}", &text[starts[i]..]);
    let first = (0..starts.len()).collect::<Vec<_>>();
    let first = first.partition_point(|&i| !fits(&short(i)));
    starts
        .get(first)
        .map_or("\u{2026}".into(), |_| short(first))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_path_is_cut_off_on_the_left() {
        let ten = |text: &str| text.chars().count() <= 10;
        assert_eq!(keep_end("a/b.mod", ten), "a/b.mod");
        assert_eq!(keep_end("/songs/of/1994/b.mod", ten), "\u{2026}994/b.mod");
        assert_eq!(keep_end("/é/ü/ö/ä/långe.mod", ten), "\u{2026}långe.mod");
        assert_eq!(keep_end("/songs/b.mod", |_| false), "\u{2026}");
        assert_eq!(keep_end("", |_| false), "\u{2026}");
    }

    /// Every part stands at its own letter, whatever is before it, and dots are faint.
    #[test]
    fn a_row_in_its_colours() {
        let p = Palette::new(true);
        let faint = p.text.gamma_multiply(0.2);
        let row = |text, shape| written(&p, text, 7, shape, true);
        let full = row("C-5 01v64 A04   ... ..  .. ...", (13, 16));
        assert_eq!(full[0], (0, "  7".into(), p.text));
        assert_eq!(full[1], (4, "C-5".into(), p.text));
        assert_eq!(full[2], (8, "01".into(), p.accent));
        assert_eq!(full[3].1, "v64");
        assert_eq!(full[4], (14, "A04".into(), p.text_secondary));
        assert_eq!(full[5], (20, "...".into(), faint));
        assert_eq!(full.len(), 9);
        let short = row("C-5 01  ... ..", (6, 8));
        let places: Vec<_> = short.iter().map(|s| (s.0, s.1.as_str())).collect();
        assert_eq!(
            places,
            [(0, "  7"), (4, "C-5"), (8, "01"), (12, "..."), (16, "..")]
        );
        let notes = row("C-5 ... D#4", (3, 4));
        assert_eq!(notes[3], (12, "D#4".into(), p.text));
    }
}
