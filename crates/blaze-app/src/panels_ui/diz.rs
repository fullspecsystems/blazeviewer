//! A ZIP's `FILE_ID.DIZ` on its card (task #173): the few lines that say what the archive is, on black as a bulletin board showed them. The Mac's is in
//! `DoorCardView`, with the same measurements.
//!
//! The core draws it in the DOS font, one pixel for each of the font's. It's shown at about a point a pixel, and always at whole pixels of the screen, as the
//! letters would get uneven strokes otherwise. Where the window is too low it loses rows from its end. It's never squeezed.

use super::{HEADER_H, OPEN_BTN_H};
use blaze_app_core::app_core_impl::archive_look::Contents;
use blaze_app_core::scene_art::Diz;
use egui::{pos2, vec2, Color32, Rect, Vec2};

/// The card's width without a DIZ, its part with the archive's name, and a line of the names in it.
const WIDTH: f32 = 320.0;
pub const HEAD: f32 = 80.0;
pub const LINE: f32 = 24.0;
/// Above the names and below them.
pub const AROUND: f32 = 7.0;
/// At the DIZ's sides, above and below it, and how far its black ground reaches beyond its letters.
const SIDE: f32 = 15.0;
const PAD: f32 = 12.0;
const GROUND: f32 = 4.0;
/// A row of the DOS font, in its own pixels.
const ROW: u32 = 16;
/// With fewer rows than this left of a longer one, it's left out: a sliver of a logo says nothing.
const FEWEST: u32 = 4;

/// What's shown of a DIZ.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    /// From its top.
    rows: u32,
    /// How large one of the font's pixels is, in points.
    pixel: f32,
}

impl Part {
    fn of(diz: &Diz, room: Vec2, scale: f32) -> Option<Part> {
        // As many pixels of the screen as come nearest to a point, or one fewer if it's too wide like that.
        let fits = |times: &f32| diz.width as f32 * times / scale <= room.x;
        let pixel = [scale.round(), scale.floor()]
            .into_iter()
            .map(|times| times.max(1.0))
            .find(fits)?
            / scale;
        let all = diz.height / ROW;
        let rows = ((room.y / (ROW as f32 * pixel) + 0.01).max(0.0) as u32).min(all);
        (rows >= all.clamp(1, FEWEST)).then_some(Part { rows, pixel })
    }

    fn size(&self, diz: &Diz) -> Vec2 {
        vec2(diz.width as f32, (self.rows * ROW) as f32) * self.pixel
    }
}

/// How the card's room is shared out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rooms {
    /// Lines for the names, as `Inside::fit` takes them.
    pub lines: usize,
    /// How high the part with the names is, with the line above it. 0: there is none.
    pub list: f32,
    /// The same for the DIZ.
    pub block: f32,
    pub diz: Option<Part>,
    pub button: f32,
    pub width: f32,
    pub height: f32,
}

/// The names and Open come first, and have what they have without a DIZ: so it never pushes them off a small window. It has the rows that are left.
pub fn rooms(room: Vec2, contents: &Contents, scale: f32) -> Rooms {
    let button = match contents.can_be_opened() {
        true => OPEN_BTN_H + 2.0 * 12.0,
        false => 0.0,
    };
    let fixed = HEADER_H + 1.0 + HEAD + button;
    let lines = ((room.y - fixed - 1.0 - 2.0 * AROUND) / LINE).max(0.0) as usize;
    let inside = match contents {
        Contents::Known(inside) => Some(inside),
        _ => None,
    };
    let named = inside.filter(|_| lines > 0).map_or(0, |inside| {
        let (rows, more) = inside.fit(lines);
        rows.len() + usize::from(!more.is_empty())
    });
    let noted = contents.note().is_some() && lines > 1;
    let list = match named + if noted { 2 } else { 0 } {
        0 => 0.0,
        n => 1.0 + 2.0 * AROUND + n as f32 * LINE,
    };
    let widest = room.x.max(200.0);
    let left = vec2(widest - 2.0 * SIDE, room.y - fixed - list - 1.0 - 2.0 * PAD);
    let of = inside.and_then(|inside| inside.diz.as_ref());
    let shown = of.and_then(|diz| Some((Part::of(diz, left, scale)?, diz)));
    let size = shown.map(|(part, diz)| part.size(diz));
    let block = size.map_or(0.0, |size| 1.0 + size.y + 2.0 * PAD);
    Rooms {
        lines,
        list,
        block,
        diz: shown.map(|(part, _)| part),
        button,
        width: size
            .map_or(WIDTH, |size| WIDTH.max(size.x + 2.0 * SIDE))
            .min(widest),
        height: fixed + block + list,
    }
}

/// The picture of the DIZ that was shown last, and which one that is.
type Kept = (u64, egui::TextureHandle);

fn kept() -> egui::Id {
    egui::Id::new("blaze_diz")
}

fn texture(ctx: &egui::Context, diz: &Diz) -> egui::TextureId {
    // Each in its own step: loading a texture inside `data_mut` would wait for itself (see `art_texture`).
    if let Some((id, texture)) = ctx.data(|d| d.get_temp::<Kept>(kept())) {
        if id == diz.id {
            return texture.id();
        }
    }
    let size = [diz.width as usize, diz.height as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &diz.rgba);
    let texture = ctx.load_texture("blaze_diz", image, egui::TextureOptions::NEAREST);
    let id = texture.id();
    ctx.data_mut(|d| d.insert_temp::<Kept>(kept(), (diz.id, texture)));
    id
}

/// No archive is on the screen: its picture isn't kept either.
pub fn forget(ctx: &egui::Context) {
    if ctx.data(|d| d.get_temp::<Kept>(kept())).is_some() {
        ctx.data_mut(|d| d.remove::<Kept>(kept()));
    }
}

/// In the middle of `area`, on black in both themes.
pub fn show(ui: &egui::Ui, diz: &Diz, part: Part, area: Rect) {
    let size = part.size(diz);
    let scale = ui.ctx().pixels_per_point();
    let at = (area.center() - size / 2.0).to_vec2() * scale;
    let at = Rect::from_min_size((at.round() / scale).to_pos2(), size);
    let black = at.expand(GROUND);
    ui.painter().rect_filled(black, 5.0, Color32::BLACK);
    let end = (part.rows * ROW) as f32 / diz.height as f32;
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, end));
    ui.painter()
        .image(texture(ui.ctx(), diz), at, uv, Color32::WHITE);
    let it = ui.interact(black, ui.id().with("diz"), egui::Sense::hover());
    it.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, spoken(&diz.text)));
}

/// The words of a DIZ for a screen reader: one that names every block and line of the drawing would say nothing else for
/// minutes. A piece without any words says what it is.
fn spoken(text: &str) -> String {
    let drawn = |c: char| matches!(c, '\u{2500}'..='\u{25ff}') || c.is_control();
    let words: Vec<_> = (text.split(|c: char| c.is_whitespace() || drawn(c)))
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .collect();
    if words.is_empty() {
        return "FILE_ID.DIZ".into();
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use blaze_app_core::archive_card::Inside;

    fn diz(rows: u32, columns: u32) -> Diz {
        let (width, height) = (columns * 8, rows * ROW);
        Diz {
            id: (1000 * rows + columns) as u64,
            text: "made up".into(),
            width,
            height,
            rgba: std::sync::Arc::new(vec![255; (width * height * 4) as usize]),
        }
    }

    fn made(names: usize, diz: Option<Diz>) -> Contents {
        let files: Vec<_> = (0..names)
            .map(|n| blaze_source::Listed {
                name: format!("{n:03}.jpg"),
                size: 1000,
                encrypted: false,
            })
            .collect();
        let mut inside = Inside::of(&files);
        inside.diz = diz;
        Contents::Known(inside.into())
    }

    /// In a window of any height the names have the lines they have without a DIZ, and a card that fitted still does.
    #[test]
    fn a_screen_reader_gets_the_words_and_not_the_drawing() {
        let art = "\u{2588}\u{2592}\u{2593} \u{2588}\n\u{2551} CONDO LANE \u{2551}\r\n -=*=- \n12 photos, all\u{2502}made up.";
        assert_eq!(spoken(art), "CONDO LANE 12 photos, all made up.");
        assert_eq!(spoken("\u{2588}\u{2588} --"), "FILE_ID.DIZ");
    }

    #[test]
    fn a_diz_leaves_the_names_what_they_had() {
        for scale in [1.0, 1.5, 2.0] {
            for names in [1, 3, 9, 220] {
                for height in (150..1400).step_by(7) {
                    let room = vec2(1200.0, height as f32);
                    let plain = rooms(room, &made(names, None), scale);
                    let with = rooms(room, &made(names, Some(diz(16, 44))), scale);
                    let at = format!("{names} names in {height} at {scale}");
                    assert_eq!((with.lines, with.list), (plain.lines, plain.list), "{at}");
                    assert_eq!((plain.diz, plain.width), (None, 320.0), "{at}");
                    assert!(with.diz.is_none_or(|d| (FEWEST..=16).contains(&d.rows)));
                    if plain.height <= room.y {
                        assert!(with.height <= room.y + 0.5, "{at}: {}", with.height);
                    }
                }
            }
        }
        let tall = rooms(vec2(1200.0, 1400.0), &made(220, Some(diz(16, 44))), 2.0);
        assert_eq!(tall.diz.map(|d| d.rows), Some(16));
        assert_eq!(tall.width, 44.0 * 8.0 + 30.0);
    }

    /// It loses rows from its end when room gets short, and is left out under four. A short one is shown whole or not at all.
    #[test]
    fn a_diz_gives_way_first() {
        let rows = |height: f32, names, of| {
            let found = rooms(vec2(1200.0, height), &made(names, Some(diz(of, 44))), 1.0);
            found.diz.map_or(0, |d| d.rows)
        };
        let around = rooms(vec2(1200.0, 800.0), &made(3, None), 1.0).height + 1.0 + 2.0 * PAD;
        assert_eq!(rows(around + 16.0 * 16.0, 3, 16), 16);
        assert_eq!(rows(around + 16.0 * 16.0 - 1.0, 3, 16), 15);
        assert_eq!(rows(around + 4.0 * 16.0, 3, 16), 4);
        assert_eq!(rows(around + 4.0 * 16.0 - 1.0, 3, 16), 0);
        assert!(rows(520.0, 3, 16) > rows(520.0, 9, 16));
        assert_eq!(rows(around + 2.0 * 16.0, 3, 2), 2);
        assert_eq!(rows(around + 2.0 * 16.0 - 1.0, 3, 2), 0);
        let low_to_high: Vec<_> = (200..900)
            .step_by(4)
            .map(|h| rows(h as f32, 3, 16))
            .collect();
        assert!(low_to_high.is_sorted(), "{low_to_high:?}");
    }

    /// A pixel of the font is a whole number of the screen's at any scale, and the one nearest to a point. In a window that's too narrow for that it's the next
    /// smaller one at a scale in between, and then there's no DIZ.
    #[test]
    fn its_letters_have_even_strokes() {
        let at = |scale: f32, wide: f32| {
            let found = rooms(vec2(wide, 1400.0), &made(3, Some(diz(16, 80))), scale);
            found.diz.map(|d| d.pixel * scale)
        };
        let scales = [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0];
        let found = scales.map(|scale| at(scale, 1200.0).expect("there's room").round());
        assert_eq!(found, [1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 3.0, 3.0]);
        assert_eq!([at(1.5, 883.0), at(1.5, 884.0)], [Some(1.0), Some(2.0)]);
        assert_eq!([at(2.0, 669.0), at(2.0, 670.0)], [None, Some(2.0)]);
        let narrow = rooms(vec2(1200.0, 800.0), &made(3, Some(diz(5, 30))), 2.0);
        assert_eq!((narrow.width, narrow.diz.map(|d| d.rows)), (320.0, Some(5)));
    }

    /// The picture goes up to the graphics chip once, its first rows are what's drawn, and it's gone with the card.
    #[test]
    fn its_picture_is_loaded_once() {
        let ctx = egui::Context::default();
        let (one, other) = (diz(16, 44), diz(5, 30));
        let part = Part {
            rows: 8,
            pixel: 1.0,
        };
        let draw = |diz: &Diz| {
            let out = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| show(ui, diz, part, ui.max_rect()));
            });
            let id = ctx.data(|d| d.get_temp::<Kept>(kept())).unwrap().1.id();
            let mesh =
                ctx.tessellate(out.shapes, 1.0)
                    .into_iter()
                    .find_map(|p| match p.primitive {
                        egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == id => Some(mesh),
                        _ => None,
                    });
            let set = out.textures_delta.set.iter().filter(|(of, _)| *of == id);
            (mesh.expect("it's drawn"), set.count())
        };
        let (mesh, loaded) = draw(&one);
        assert_eq!(loaded, 1);
        let end = mesh.vertices.iter().map(|v| v.uv.y).fold(0.0, f32::max);
        assert_eq!(end, 0.5, "eight of its sixteen rows");
        assert_eq!(mesh.calc_bounds().size(), vec2(352.0, 128.0));
        assert_eq!(draw(&one).1, 0);
        assert_eq!(draw(&other).1, 1);
        forget(&ctx);
        let out = ctx.run(Default::default(), |_| {});
        assert!(!out.textures_delta.free.is_empty());
    }
}
