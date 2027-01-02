//! A song's waveform (task #179) and the buttons that zoom into it (task #326), the egui half of the Mac's
//! `WaveformView.swift` and `WaveformStrip.swift`.
//!
//! The core paints a strip of it, wider than what's in view when it's zoomed in. Here it's a texture, made once, and while the
//! recording plays only its place changes.

use super::*;
use blaze_app_core::app_core_impl::{WaveformStrip, WaveformView};
use std::cell::RefCell;
use std::sync::Arc;

/// How far the line for the current place stands out, above and below.
const REACH: f32 = 8.0;
/// Beside the waveform: the space next to it, and the buttons.
const GAP: f32 = 14.0;
const BUTTON: f32 = 28.0;
/// No picture is wider, in pixels. That's what egui takes everywhere.
const WIDEST: usize = 2048;

/// Where a song's waveform goes and how high each bar is (task #179), from the core.
#[derive(Clone, PartialEq)]
pub struct WaveformPanel {
    /// In points: the size, and how far its bottom is above the window's. It's centred.
    pub width: f32,
    pub height: f32,
    pub bottom: f32,
    /// "3 of 9" and the title of the chapter or track that's playing, and how far below it is.
    pub title: Option<(String, String)>,
    pub title_bottom: f32,
    /// The cover reaches under it, so it sits on a panel to be seen.
    pub over_cover: bool,
    /// Drawn instead of the strip, if that's what the person chose.
    pub spectrogram: Option<Spectrogram>,
    pub strip: Strip,
    /// Where the strip and the line are, and what's around them.
    pub view: WaveformView,
}

/// The core's strip, painted.
#[derive(Clone)]
pub struct Strip {
    pub width: f32,
    pub marks: Vec<f32>,
    pub times: Vec<(f32, String)>,
    /// The part that's played, and what's to come.
    pub pictures: Option<[Vec<Tile>; 2]>,
    /// Another number whenever the pictures are others, also for another theme.
    pub painted: u64,
}

impl PartialEq for Strip {
    fn eq(&self, other: &Self) -> bool {
        self.painted == other.painted
    }
}

/// A part of a wide picture.
#[derive(Clone)]
pub struct Tile {
    image: Arc<egui::ColorImage>,
    /// Which part of the whole width it's for, from 0 to 1, and where that is in the image: there's a pixel more on
    /// each side, or a seam would show between two that move by parts of a pixel.
    whole: egui::Rangef,
    inside: egui::Rangef,
}

/// `rgba` with `width` pixels in a row, in parts that are no wider than `widest`.
fn tiles(rgba: &[u8], width: usize, rows: usize, widest: usize) -> Vec<Tile> {
    let step = widest - 2;
    let part = |from: usize| {
        let to = (from + step).min(width);
        let (left, right) = (from.saturating_sub(1), (to + 1).min(width));
        let row = |y: usize| &rgba[(y * width + left) * 4..(y * width + right) * 4];
        let pixels: Vec<u8> = (0..rows).flat_map(row).copied().collect();
        let size = [right - left, rows];
        let share = |x: usize, of: usize| x as f32 / of as f32;
        Tile {
            image: egui::ColorImage::from_rgba_unmultiplied(size, &pixels).into(),
            whole: egui::Rangef::new(share(from, width), share(to, width)),
            inside: egui::Rangef::new(share(from - left, size[0]), share(to - left, size[0])),
        }
    };
    (0..width).step_by(step).map(part).collect()
}

/// The picture, under a number that says whether it's still the same one.
#[derive(Clone)]
pub struct Spectrogram(u64, Arc<egui::ColorImage>);

impl PartialEq for Spectrogram {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

/// The overlay asks for every frame, so the last picture is kept.
fn spectrogram(core: &AppCore) -> Option<Spectrogram> {
    thread_local! {
        static LAST: RefCell<Option<Spectrogram>> = const { RefCell::new(None) };
    }
    let (key, draw) = core.spectrogram()?;
    LAST.with_borrow_mut(|last| {
        if last.as_ref().is_none_or(|s| s.0 != key) {
            let p = draw();
            let image = egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.rgba);
            *last = Some(Spectrogram(key, image.into()));
        }
        last.clone()
    })
}

/// What the strip was painted with, so that it's only painted again for something else.
#[derive(Clone, Copy, PartialEq)]
struct PaintedWith {
    key: u64,
    rows: usize,
    dark: bool,
    colored: bool,
    accent: Color32,
}

/// The strip, painted when it's another one than the last time.
fn strip(core: &AppCore, height: f32, colored: bool) -> Strip {
    thread_local! {
        static LAST: RefCell<Option<(PaintedWith, Strip)>> = const { RefCell::new(None) };
    }
    let made: &WaveformStrip = core.waveform_strip();
    let p = Palette::new(core.hud_dark);
    let with = PaintedWith {
        key: made.key,
        rows: (height * core.viewport.scale_factor).round().max(1.0) as usize,
        dark: core.hud_dark,
        colored,
        accent: p.accent,
    };
    LAST.with_borrow_mut(|last| {
        if let Some((_, strip)) = last.as_ref().filter(|(w, _)| *w == with) {
            return strip.clone();
        }
        let painted = last.as_ref().map_or(1, |(_, s)| s.painted + 1);
        let rgb = |c: Color32| [c.r(), c.g(), c.b()];
        let picture = |played: bool| {
            let ink = match played {
                true => (rgb(p.accent), [0.45, 1.0]),
                false => (rgb(p.text), [0.3, 0.55]),
            };
            let rgba = core.waveform_picture(with.rows, played, ink, with.dark);
            tiles(&rgba, made.columns.len(), with.rows, WIDEST)
        };
        let drawn = !made.columns.is_empty() && core.spectrogram().is_none();
        let strip = Strip {
            width: made.width,
            marks: made.marks.clone(),
            times: made.times.clone(),
            pictures: drawn.then(|| [picture(true), picture(false)]),
            painted,
        };
        *last = Some((with, strip.clone()));
        strip
    })
}

impl WaveformPanel {
    pub fn of(core: &AppCore) -> Option<WaveformPanel> {
        let f = core.waveform_frame()?;
        Some(WaveformPanel {
            width: f.width,
            height: f.height,
            bottom: f.bottom,
            title: core.playing_title().map(|(n, title)| (n, title.into())),
            title_bottom: f.title_bottom,
            over_cover: f.over_cover,
            spectrogram: spectrogram(core),
            strip: strip(core, f.height, f.colored),
            view: core.waveform_view(std::time::Instant::now()),
        })
    }

    /// One that nobody plays, for a picture of it: zoomed in, with everything there is around it.
    pub fn sample(dark: bool, colored: bool) -> WaveformPanel {
        use blaze_app_core::spectrogram::height_color;
        use blaze_app_core::waveform::paint::{paint, Ink};
        let columns: Vec<[f32; 2]> = (0..3840)
            .map(|i| {
                let t = i as f32 / 60.0;
                let word = (t * 0.9).sin().max(0.0) * (0.6 + 0.4 * (t * 3.1).sin());
                [word, word * 0.6]
            })
            .collect();
        let p = Palette::new(dark);
        let height = |i: usize| (i as f32 / 40.0).sin() * 0.5 + 0.5;
        let picture = |played: bool| {
            let own = || (0..768).map(|i| height_color(height(i), dark)).collect();
            let color = if played { p.accent } else { p.text };
            let ink = Ink {
                colors: if colored {
                    own()
                } else {
                    vec![[color.r(), color.g(), color.b()]]
                },
                peaks: if played && colored { 0.17 } else { 0.4 },
                levels: match (played, colored) {
                    (true, true) => 0.38,
                    (false, false) => 0.55,
                    _ => 1.0,
                },
            };
            let rgba = paint(&columns, 128, 1.0, &ink);
            tiles(&rgba, columns.len(), 128, WIDEST)
        };
        let time = |i: usize| (i as f32 * 106.7, format!("42:{:02}", i * 5));
        WaveformPanel {
            width: 640.0,
            height: 64.0,
            bottom: 230.0,
            title: Some(("3 of 9".into(), "A letter from 1911".into())),
            title_bottom: 198.0,
            over_cover: false,
            spectrogram: None,
            strip: Strip {
                width: 1920.0,
                marks: vec![1100.0],
                times: (1..12).map(time).collect(),
                pictures: Some([picture(true), picture(false)]),
                painted: 1,
            },
            view: WaveformView {
                strip: -640.0,
                line: Some(320.0),
                speed: 0.0,
                zoomed: true,
                buttons: true,
                closer: true,
                beside: true,
                stacked: true,
                back: Some("42:10".into()),
                back_beside: true,
            },
        }
    }

    /// When it has gone half a pixel further, while it goes by. Nobody sees less.
    fn next(&self, pixels: f32) -> Option<std::time::Duration> {
        let speed = self.view.speed * pixels;
        (speed > 0.0).then(|| {
            let seconds = (0.5 / speed).clamp(1.0 / 62.0, 0.25);
            std::time::Duration::from_secs_f32(seconds)
        })
    }
}

/// `images` as textures, which are only loaded again under another `key`.
fn textures<'a>(
    ctx: &egui::Context,
    name: &str,
    key: u64,
    images: impl Iterator<Item = &'a Arc<egui::ColorImage>>,
) -> Vec<egui::TextureId> {
    // Read, load and insert each on their own, as in `art_texture`.
    let id = egui::Id::new(name);
    let old = ctx.data(|d| d.get_temp::<(u64, Vec<egui::TextureHandle>)>(id));
    let (_, handles) = old.filter(|(k, _)| *k == key).unwrap_or_else(|| {
        let linear = egui::TextureOptions::LINEAR;
        let load = |image: &Arc<egui::ColorImage>| ctx.load_texture(name, image.clone(), linear);
        let new = (key, images.map(load).collect());
        ctx.data_mut(|d| d.insert_temp(id, new.clone()));
        new
    });
    handles.iter().map(|h| h.id()).collect()
}

/// The waveform, between the cover and the info line.
pub fn waveform(
    ctx: &egui::Context,
    p: &Palette,
    base_alpha: u8,
    content: egui::Rect,
    w: &WaveformPanel,
) {
    const PAD: egui::Vec2 = egui::vec2(18.0, 14.0);
    if w.strip.width <= 0.0 && w.spectrogram.is_none() || w.width <= 0.0 || w.height <= 0.0 {
        return;
    }
    if let Some(next) = w.next(ctx.pixels_per_point()) {
        ctx.request_repaint_after(next);
    }
    // The title is below it, in the same panel.
    let below = w.title.as_ref().map_or(0.0, |_| w.bottom - w.title_bottom);
    let size = egui::vec2(w.width, w.height + below);
    let min = egui::pos2(
        content.center().x - w.width / 2.0,
        content.bottom() - w.bottom - w.height,
    );
    let picture = w.spectrogram.as_ref();
    let picture =
        picture.map(|s| textures(ctx, "blaze_spectrogram", s.0, std::iter::once(&s.1))[0]);
    let halves = w.strip.pictures.as_ref().filter(|_| picture.is_none());
    let halves = halves.map(|[played, ahead]| {
        let both = played.iter().chain(ahead).map(|t| &t.image);
        let ids = textures(ctx, "blaze_waveform_strip", w.strip.painted, both);
        let (a, b) = ids.split_at(played.len());
        let with = |ids: &[egui::TextureId], tiles: &[Tile]| -> Vec<_> {
            let places = tiles.iter().map(|t| (t.whole, t.inside));
            ids.iter().copied().zip(places).collect()
        };
        [with(a, played), with(b, ahead)]
    });
    let paint = |ui: &egui::Ui, whole: egui::Rect| {
        let rect = whole.with_max_y(whole.bottom() - below);
        if let Some((place, title)) = &w.title {
            const GAP: f32 = 8.0;
            let small = FontId::new(12.0, FontFamily::Proportional);
            let place = galley(ui, place, small, p.text_secondary, rect.width());
            let room = rect.width() - place.size().x - GAP;
            let bold = FontId::new(14.0, FontFamily::Name(blaze_ui::SEMIBOLD.into()));
            let title = galley(ui, title, bold, p.text, room);
            let x = rect.center().x - (place.size().x + GAP + title.size().x) / 2.0;
            let y = whole.bottom() - 9.0;
            for (x, line) in [(x, &place), (x + place.size().x + GAP, &title)] {
                let at = egui::pos2(x, y - line.size().y / 2.0);
                ui.painter().galley(at, line.clone(), p.text);
            }
        }
        let shade = |a: f32| {
            let c = p.text;
            Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
        };
        // Nothing of the strip goes past the waveform's ends.
        let ends = rect.x_range();
        let within = |x: egui::Rangef| {
            let tall = rect.expand2(egui::vec2(0.0, 2.0 * REACH));
            ui.painter()
                .with_clip_rect(egui::Rect::from_x_y_ranges(x, tall.y_range()))
        };
        let fill = |x: f32, width: f32, h: f32, color: Color32| {
            let y = rect.center().y - h / 2.0;
            within(ends).rect_filled(
                egui::Rect::from_min_size(egui::pos2(rect.left() + x, y), egui::vec2(width, h)),
                width / 2.0,
                color,
            );
        };
        let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        if let Some(picture) = picture {
            ui.painter().image(picture, rect, whole, Color32::WHITE);
        }
        let left = rect.left() + w.view.strip;
        if let Some([played, ahead]) = halves {
            let line = rect.left() + w.view.line.unwrap_or(0.0).clamp(0.0, rect.width());
            for (half, x) in [
                (played, egui::Rangef::new(ends.min, line)),
                (ahead, egui::Rangef::new(line, ends.max)),
            ] {
                let painter = within(x);
                for (id, (part, inside)) in half {
                    let at = |x: f32| left + x * w.strip.width;
                    let place = egui::Rangef::new(at(part.min), at(part.max));
                    if place.max < x.min || place.min > x.max {
                        continue;
                    }
                    let place = egui::Rect::from_x_y_ranges(place, rect.y_range());
                    let uv = egui::Rect::from_x_y_ranges(inside, 0.0..=1.0);
                    painter.image(id, place, uv, Color32::WHITE);
                }
            }
        }
        // A line through it where each chapter begins, standing out a little.
        for &mark in &w.strip.marks {
            let x = w.view.strip + mark - 0.5;
            fill(x, 1.0, rect.height() + REACH, shade(0.35));
        }
        let small = FontId::new(10.5, FontFamily::Proportional);
        for (at, time) in &w.strip.times {
            let time = galley(ui, time, small.clone(), p.text_secondary, f32::INFINITY);
            let at = egui::pos2(left + at - time.size().x / 2.0, rect.bottom() + 1.0);
            within(ends).galley(at, time, p.text_secondary);
        }
        // The current place, standing out further.
        if let Some(x) = w.view.line {
            fill(x - 1.0, 2.0, rect.height() + 2.0 * REACH, p.text);
        }
    };
    if w.over_cover {
        let offset = (min - PAD) - ctx.screen_rect().left_top();
        let bottom = if below > 0.0 { 8.0 } else { PAD.y };
        sdf_window(
            ctx,
            p,
            base_alpha,
            "blaze_waveform",
            (Align2::LEFT_TOP, offset, size.y + PAD.y + bottom),
            PANEL_RADIUS,
            egui::Margin {
                bottom,
                ..egui::Margin::symmetric(PAD.x, PAD.y)
            },
            1.0,
            Is::Picture,
            |ui| {
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                paint(ui, rect);
            },
        );
    } else {
        egui::Area::new(egui::Id::new("blaze_waveform"))
            .order(egui::Order::Background)
            .fixed_pos(min)
            .interactable(false)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                paint(ui, rect);
            });
    }
}

/// The plus and the minus, and the way back to "42:10", beside the waveform or on it in a narrow window.
pub fn waveform_tools(
    ctx: &egui::Context,
    p: &Palette,
    content: egui::Rect,
    w: &WaveformPanel,
    actions: &mut Vec<PanelAction>,
) {
    let view = &w.view;
    let (left, right) = (
        content.center().x - w.width / 2.0,
        content.center().x + w.width / 2.0,
    );
    let y = content.bottom() - w.bottom - w.height / 2.0;
    if view.buttons {
        // From the first one's corner to the other's.
        let (next, all) = if view.stacked {
            (egui::vec2(0.0, BUTTON + 4.0), BUTTON)
        } else {
            (egui::vec2(BUTTON + 6.0, 0.0), 2.0 * BUTTON + 6.0)
        };
        let x = if view.beside {
            right + GAP
        } else {
            right - 6.0 - all
        };
        let first = egui::pos2(x, y - (next.y + BUTTON) / 2.0);
        for (name, plus, works) in [
            ("Zoom out", false, view.zoomed),
            ("Zoom in", true, view.closer),
        ] {
            // The plus is on top, or on the right.
            let second = plus != view.stacked;
            let min = if second { first + next } else { first };
            let size = egui::Vec2::splat(BUTTON);
            let clicked = button(ctx, p, name, min, size, works, |ui, rect, color| {
                let (painter, c, r) = (ui.painter(), rect.center(), 5.0);
                let line = egui::Stroke::new(1.8_f32, color);
                painter.line_segment([c - egui::vec2(r, 0.0), c + egui::vec2(r, 0.0)], line);
                if plus {
                    painter.line_segment([c - egui::vec2(0.0, r), c + egui::vec2(0.0, r)], line);
                }
            });
            if clicked {
                actions.push(PanelAction::WaveformZoom(plus));
            }
        }
    }
    if let Some(back) = &view.back {
        const ICON: f32 = 12.0;
        let font = FontId::new(13.0, FontFamily::Proportional);
        let text = ctx.fonts(|f| f.layout_no_wrap(back.clone(), font, p.text));
        let size = egui::vec2(ICON + 6.0 + text.size().x + 20.0, BUTTON);
        let x = if view.back_beside {
            left - GAP - size.x
        } else {
            left + 6.0
        };
        let min = egui::pos2(x, y - BUTTON / 2.0);
        // Only the time, to save room. The rest is said when somebody asks.
        let name = format!("Back to {back}");
        if button(ctx, p, &name, min, size, true, |ui, rect, color| {
            let icon = egui::pos2(rect.left() + 10.0 + ICON / 2.0, rect.center().y);
            let icon = egui::Rect::from_center_size(icon, egui::Vec2::splat(ICON));
            blaze_ui::icon::paint_tinted(ui, icon, Icon::RotateLeft, color);
            let at = egui::pos2(icon.right() + 6.0, rect.center().y - text.size().y / 2.0);
            ui.painter().galley(at, text.clone(), p.text);
        }) {
            actions.push(PanelAction::WaveformBack);
        }
    }
}

/// The way back has another name every time, and is the same button.
fn button_area(name: &str) -> egui::Id {
    let what = name.split(' ').take(2).collect::<String>();
    egui::Id::new(("blaze_waveform_button", what))
}

/// The areas of its buttons, for whoever asks what the pointer is on.
pub fn buttons() -> [egui::Id; 3] {
    ["Back to", "Zoom in", "Zoom out"].map(button_area)
}

/// A translucent button with round ends. Whether it was clicked.
fn button(
    ctx: &egui::Context,
    p: &Palette,
    name: &str,
    min: egui::Pos2,
    size: egui::Vec2,
    works: bool,
    inside: impl Fn(&egui::Ui, egui::Rect, Color32),
) -> bool {
    egui::Area::new(button_area(name))
        .order(egui::Order::Middle)
        .fixed_pos(min)
        .constrain(false)
        .show(ctx, |ui| {
            let sense = if works {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            };
            let (rect, resp) = ui.allocate_exact_size(size, sense);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, works, name));
            let rect = snap_rect(rect, ui.ctx().pixels_per_point());
            let fill = panel_surface(p);
            let strong = if works && resp.hovered() { 90 } else { 65 };
            let alpha = opacity_to_alpha(strong, p.dark);
            let fill = Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), alpha);
            crate::sdf_rect::round_rect(ui, rect, size.y / 2.0, fill, 1.0, separator(p));
            let color = if works {
                p.text
            } else {
                p.text.gamma_multiply(0.35)
            };
            inside(ui, rect, color);
            if works && resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            resp.on_hover_text(name).clicked()
        })
        .inner
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn panel(view: WaveformView) -> WaveformPanel {
        WaveformPanel {
            bottom: 200.0,
            title: Some(("3 of 9".into(), "A title that's long ".repeat(9))),
            title_bottom: 168.0,
            over_cover: true,
            view,
            ..WaveformPanel::sample(true, false)
        }
    }

    /// Side by side they're the whole picture, and each has its neighbour's first pixel.
    #[test]
    fn a_wide_picture_in_tiles() {
        let (width, rows) = (25, 3);
        let rgba: Vec<u8> = (0..width * rows)
            .flat_map(|i| [i as u8, 0, 0, 255])
            .collect();
        let parts = tiles(&rgba, width, rows, 10);
        assert_eq!(parts.len(), 4);
        let mut x = 0;
        for part in &parts {
            let [w, h] = part.image.size;
            assert!(w <= 10 && h == rows, "{w}");
            let (from, to) = (part.whole.min * 25.0, part.whole.max * 25.0);
            assert_eq!(from.round() as usize, x);
            for i in from.round() as usize..to.round() as usize {
                let inside = (part.inside.min * w as f32).round() as usize + i - x;
                for y in 0..rows {
                    let red = part.image.pixels[y * w + inside].r();
                    assert_eq!(usize::from(red), y * width + i, "{i} {y}");
                }
            }
            x = to.round() as usize;
        }
        assert_eq!(x, width);
        assert_eq!((parts[0].inside.min, parts[3].inside.max), (0.0, 1.0));
        assert!(tiles(&[], 0, 3, 10).is_empty());
    }

    fn run(ctx: &egui::Context, w: &WaveformPanel, events: Vec<egui::Event>) -> Vec<PanelAction> {
        let content = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let mut actions = Vec::new();
        let input = egui::RawInput {
            screen_rect: Some(content),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            let p = panel_palette(true);
            waveform(ctx, &p, 230, content, w);
            waveform_tools(ctx, &p, content, w, &mut actions);
        });
        actions
    }

    fn click(ctx: &egui::Context, w: &WaveformPanel, at: egui::Pos2) -> Vec<PanelAction> {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        // In its first frame egui only finds out how large something new is.
        run(ctx, w, vec![]);
        run(ctx, w, vec![egui::Event::PointerMoved(at)]);
        run(ctx, w, vec![button(true)]);
        run(ctx, w, vec![button(false)])
    }

    /// The centre of the waveform is 232 points above the bottom, and it ends at 960.
    #[test]
    fn its_buttons_are_beside_it_or_on_it() {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        let view = WaveformView {
            buttons: true,
            zoomed: true,
            closer: true,
            beside: true,
            stacked: true,
            back: Some("42:10".into()),
            back_beside: true,
            ..Default::default()
        };
        let w = panel(view.clone());
        let at = |x: f32, y: f32| click(&ctx, &w, egui::pos2(x, y));
        assert!(matches!(
            at(988.0, 552.0)[..],
            [PanelAction::WaveformZoom(true)]
        ));
        assert!(matches!(
            at(988.0, 584.0)[..],
            [PanelAction::WaveformZoom(false)]
        ));
        assert!(matches!(at(270.0, 568.0)[..], [PanelAction::WaveformBack]));
        assert!(at(640.0, 568.0).is_empty(), "the waveform is the canvas's");
        // As close as it gets, and on the waveform.
        let w = panel(WaveformView {
            closer: false,
            beside: false,
            back_beside: false,
            ..view.clone()
        });
        let at = |x: f32, y: f32| click(&ctx, &w, egui::pos2(x, y));
        assert!(at(940.0, 552.0).is_empty(), "there's nothing closer");
        assert!(matches!(
            at(940.0, 584.0)[..],
            [PanelAction::WaveformZoom(false)]
        ));
        assert!(matches!(at(350.0, 568.0)[..], [PanelAction::WaveformBack]));
        // In a low window they're side by side.
        let w = panel(WaveformView {
            stacked: false,
            ..view
        });
        let at = |x: f32| click(&ctx, &w, egui::pos2(x, 568.0));
        assert!(matches!(at(988.0)[..], [PanelAction::WaveformZoom(false)]));
        assert!(matches!(at(1022.0)[..], [PanelAction::WaveformZoom(true)]));
    }

    /// Only what goes by is drawn again and again, and no more often than anybody sees.
    #[test]
    fn it_asks_for_the_next_frame_while_it_goes_by() {
        let next = |speed: f32, pixels: f32| {
            let view = WaveformView {
                speed,
                ..Default::default()
            };
            let ms = panel(view).next(pixels).map(|n| n.as_millis());
            ms.unwrap_or(0)
        };
        assert_eq!(next(0.0, 2.0), 0);
        assert_eq!(next(64.0, 2.0), 16);
        assert_eq!(next(5.0, 1.0), 100);
        assert_eq!(next(0.1, 1.0), 250);
    }
}
