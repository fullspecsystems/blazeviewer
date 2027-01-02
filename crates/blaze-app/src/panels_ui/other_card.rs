//! The card of a file that Blaze can't show (task #452), while its row is selected in the file browser. It covers the photo from before, and looks as the Mac's does
//! (`OtherCardView.swift`): what the file is, the small picture that its program has put into it, what could be found out, and a button for that program.

use std::sync::Arc;

use blaze_app_core::OtherCard;
use blaze_ui::icon::Icon;
use egui::{Color32, FontFamily, FontId};

use super::*;

const WIDTH: f32 = 320.0;
const PAD: f32 = 14.0;
const ICON: f32 = 44.0;
const PICTURE: egui::Vec2 = egui::vec2(WIDTH - 2.0 * PAD, 200.0);
const GAP: f32 = 5.0;
const BUTTON: f32 = 32.0;

/// Where its panel is, for the shell: a press on it isn't one on the photo.
pub const AREA: &str = "blaze_other_card";

/// What the shell hands over. It's asked for again when the core's number for it changes.
#[derive(Clone)]
pub struct Shown {
    pub seq: u64,
    pub card: OtherCard,
    pub picture: Option<Arc<egui::ColorImage>>,
    /// What's around a photo that doesn't fill the window.
    pub ground: [u8; 3],
}

/// What there's room for. In a low window the picture goes first and then the facts. What the file is and the button stay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rooms {
    pub picture: f32,
    pub rows: f32,
    pub height: f32,
}

pub(super) fn rooms(available: f32, fixed: f32, picture: f32, rows: f32) -> Rooms {
    let fits = |more: f32| fixed + more <= available;
    let (picture, rows) = match () {
        _ if fits(picture + rows) => (picture, rows),
        _ if fits(rows) => (0.0, rows),
        _ => (0.0, 0.0),
    };
    Rooms {
        picture,
        rows,
        height: fixed + picture + rows,
    }
}

/// One texture at a time: the card before this one is gone.
fn texture(ctx: &egui::Context, shown: &Shown) -> Option<egui::TextureHandle> {
    let id = egui::Id::new("blaze_other_picture");
    let Some(picture) = &shown.picture else {
        ctx.data_mut(|d| d.remove::<(u64, egui::TextureHandle)>(id));
        return None;
    };
    let had = ctx.data(|d| d.get_temp::<(u64, egui::TextureHandle)>(id));
    if let Some((_, had)) = had.filter(|(seq, _)| *seq == shown.seq) {
        return Some(had);
    }
    // Never inside `data_mut`, which holds the lock that this takes as well.
    let linear = egui::TextureOptions::LINEAR;
    let new = ctx.load_texture("blaze_other_picture", Arc::clone(picture), linear);
    ctx.data_mut(|d| d.insert_temp(id, (shown.seq, new.clone())));
    Some(new)
}

pub(super) fn show(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    photo: egui::Rect,
    shown: &Shown,
    actions: &mut Vec<PanelAction>,
) {
    let [r, g, b] = shown.ground;
    egui::Area::new(egui::Id::new("blaze_other_ground"))
        .order(egui::Order::Background)
        .fixed_pos(photo.min)
        .interactable(false)
        .show(ctx, |ui| {
            let ground = ui.painter().with_clip_rect(photo);
            ground.rect_filled(photo, 0.0, Color32::from_rgb(r, g, b));
        });

    let card = &shown.card;
    let room = photo.shrink(EDGE);
    let width = WIDTH.min(room.width().max(200.0));
    let inner = width - 2.0 * PAD;
    let name_font = FontId::new(15.0, FontFamily::Proportional);
    let row_font = FontId::new(13.0, FontFamily::Proportional);
    let small_font = FontId::new(12.0, FontFamily::Proportional);
    let wrapped = |text: &str, font: &FontId, ink: Color32, width: f32, lines: usize| {
        let mut job = egui::text::LayoutJob::simple(text.to_string(), font.clone(), ink, width);
        job.wrap.max_rows = lines;
        job.wrap.break_anywhere = false;
        ctx.fonts(|f| f.layout_job(job))
    };
    let beside = inner - ICON - 12.0;
    let name = wrapped(&card.name, &name_font, p.text, beside, 3);
    let about = wrapped(&card.about, &small_font, p.text_secondary, beside, 1);
    let about_h = ctx.fonts(|f| f.row_height(&small_font));
    let labels = (card.rows.iter())
        .map(|(label, _)| wrapped(label, &row_font, p.text_secondary, inner, 1))
        .collect::<Vec<_>>();
    let left = labels.iter().map(|g| g.size().x).fold(0.0, f32::max);
    let values = (card.rows.iter())
        .map(|(_, value)| wrapped(value, &row_font, p.text, inner - left - 16.0, 2))
        .collect::<Vec<_>>();
    let rows_h: f32 = values.iter().map(|g| g.size().y + GAP).sum();
    let note = wrapped(&card.note, &row_font, p.text_secondary, inner, 6);
    let texture = texture(ctx, shown);
    let size = texture.as_ref().map_or(egui::Vec2::ZERO, |t| {
        let whole = t.size_vec2();
        let most = egui::vec2(inner.min(PICTURE.x), PICTURE.y);
        whole * (most / whole).min_elem().min(1.0)
    });

    let who_h = (name.size().y + 3.0 + about_h).max(ICON) + 26.0;
    let note_h = match card.note.is_empty() {
        true => 0.0,
        false => note.size().y + 22.0,
    };
    let button_h = if card.open.is_some() {
        BUTTON + PAD
    } else {
        0.0
    };
    let fixed = HEADER_H + 1.0 + who_h + 1.0 + note_h + button_h;
    let picture_h = if texture.is_some() { size.y + PAD } else { 0.0 };
    let rows_h = if card.rows.is_empty() {
        0.0
    } else {
        1.0 + rows_h - GAP + 20.0
    };
    let fits = rooms(room.height(), fixed, picture_h, rows_h);
    let at = photo.center() - egui::vec2(width, fits.height) / 2.0;
    card_panel(
        ctx,
        p,
        alpha,
        AREA,
        Align2::LEFT_TOP,
        at - ctx.screen_rect().left_top(),
        room.height().max(120.0),
        PANEL_RADIUS,
        egui::Margin::ZERO,
        1.0,
        |ui| {
            ui.set_width(width);
            ui.set_max_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            let area = |ui: &mut egui::Ui, height: f32| {
                let size = egui::vec2(width, height);
                ui.allocate_exact_size(size, egui::Sense::hover()).0
            };
            let head = area(ui, HEADER_H);
            let title = FontId::new(TITLE_SIZE, FontFamily::Name(blaze_ui::SEMIBOLD.into()));
            let kind = middle_truncate(ui, &card.kind, title, p.text, inner);
            let from = head.center().x - kind.size().x / 2.0;
            paint_vtext(ui, from, head.center().y, &kind);
            groove(ui, p);

            if let (Some(texture), true) = (&texture, fits.picture > 0.0) {
                let part = area(ui, fits.picture);
                let at = egui::pos2(part.center().x, part.top() + PAD + size.y / 2.0);
                let at = egui::Rect::from_center_size(at, size);
                egui::Image::new((texture.id(), size))
                    .rounding(4.0)
                    .paint_at(ui, at);
                let line = egui::Stroke::new(1.0_f32, separator(p));
                ui.painter().rect_stroke(at, 4.0, line);
            }

            let who = area(ui, who_h);
            let middle = egui::pos2(who.left() + PAD + ICON / 2.0, who.center().y);
            let at = egui::Rect::from_center_size(middle, egui::Vec2::splat(ICON - 8.0));
            blaze_ui::icon::paint_tinted(ui, at, Icon::File, p.text_secondary);
            let x = who.left() + PAD + ICON + 12.0;
            let y = who.center().y - (name.size().y + 3.0 + about_h) / 2.0;
            let below = y + name.size().y + 3.0;
            ui.painter().galley(egui::pos2(x, y), name, p.text);
            ui.painter()
                .galley(egui::pos2(x, below), about, p.text_secondary);

            if fits.rows > 0.0 {
                groove(ui, p);
                let part = area(ui, fits.rows - 1.0);
                let mut y = part.top() + 10.0;
                for (label, value) in labels.into_iter().zip(values) {
                    let to = part.right() - PAD - value.size().x;
                    let next = y + value.size().y + GAP;
                    let from = egui::pos2(part.left() + PAD, y);
                    ui.painter().galley(from, label, p.text_secondary);
                    ui.painter().galley(egui::pos2(to, y), value, p.text);
                    y = next;
                }
            }

            if note_h > 0.0 {
                groove(ui, p);
                let part = area(ui, note_h);
                let from = egui::pos2(part.left() + PAD, part.top() + 11.0);
                ui.painter().galley(from, note, p.text_secondary);
            }

            if let Some(open) = &card.open {
                let part = area(ui, button_h);
                let from = egui::pos2(part.left() + PAD, part.top());
                let rect = egui::Rect::from_min_size(from, egui::vec2(inner, BUTTON));
                let text = egui::RichText::new(open.as_str()).color(Color32::WHITE);
                let button = egui::Button::new(text).fill(p.accent).truncate();
                let button = ui.put(rect, button.min_size(rect.size()));
                if button
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    actions.push(PanelAction::OpenOther);
                }
            }
        },
    );
}

/// Made up, for `--egui-shot`.
pub fn sample(which: &str, dark: bool) -> Option<Shown> {
    let app = blaze_app_core::APP_NAME;
    let (card, picture) = match which {
        "other" => {
            let rows = [
                ("Title", "Household budget"),
                ("Sheets", "Months, Savings, Cottage"),
            ];
            let card = OtherCard {
                name: "Household budget 2019.numbers".into(),
                kind: "Numbers Spreadsheet".into(),
                about: "412 KB · March 3, 2019".into(),
                rows: rows.map(|(a, b)| (a, b.to_string())).to_vec(),
                note: format!(
                    "{app} can’t show this file. LibreOffice may remember that you opened it."
                ),
                open: Some("Open in LibreOffice".into()),
            };
            let (w, h) = (400_u32, 280_u32);
            let bar = |x: u32, y: u32| {
                let n = (x / 58) as usize;
                let tall = [60, 110, 90, 170, 140, 200, 0][n.min(6)];
                (18..46).contains(&(x % 58)) && (h - 20 - tall..h - 20).contains(&y)
            };
            let pixels = (0..w * h).flat_map(|i| match bar(i % w, i / w) {
                true => [51, 140, 102, 255],
                false => [255; 4],
            });
            let pixels: Vec<u8> = pixels.collect();
            let size = [w as usize, h as usize];
            let picture = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
            (card, Some(Arc::new(picture)))
        }
        "setup" => {
            let card = OtherCard {
                name: "SETUP.EXE".into(),
                kind: "Windows Program".into(),
                about: "1.4 MB · August 24, 1995".into(),
                note: "It could start something on this computer. If you trust it, open it from File Explorer.".into(),
                ..Default::default()
            };
            (card, None)
        }
        _ => return None,
    };
    Some(Shown {
        seq: 1,
        card,
        picture,
        ground: if dark { [28; 3] } else { [238; 3] },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_low_window_keeps_what_the_file_is_and_the_button() {
        let all = rooms(700.0, 200.0, 214.0, 60.0);
        assert_eq!((all.picture, all.rows, all.height), (214.0, 60.0, 474.0));
        let low = rooms(300.0, 200.0, 214.0, 60.0);
        assert_eq!((low.picture, low.rows, low.height), (0.0, 60.0, 260.0));
        let lowest = rooms(220.0, 200.0, 214.0, 60.0);
        assert_eq!((lowest.picture, lowest.rows), (0.0, 0.0));
    }
}
