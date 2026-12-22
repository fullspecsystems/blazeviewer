//! Names in Arabic, Hebrew, Hindi and their like, in every panel and dialog.
//!
//! egui places one letter after another, from left to right. This runs between egui's layout and
//! its drawing: wherever a finished line has letters that need more than that, the line's letters
//! are taken out and a shaped picture of it goes in the same place ([`blaze_hud::shaped`]). Every
//! other line is left alone, and so are the size, the wrapping and the clicks egui worked out.

use std::collections::HashMap;
use std::sync::Arc;

use blaze_hud::shaped;
use egui::epaint::{Color32, ColorImage, Shape, TextShape};
use egui::{pos2, vec2, Align, Rect, TextureHandle, TextureOptions, Vec2};

/// Lines kept between frames, so a list full of names is shaped once and not on every scroll.
const KEEP: usize = 512;

#[derive(Default)]
pub struct ShapedText {
    /// By text, size in 1/64 pixels and weight. `None` for a line this PC has no font for.
    lines: HashMap<(String, u32, bool), (Option<Line>, u64)>,
    frame: u64,
}

#[derive(Clone)]
struct Line {
    texture: TextureHandle,
    /// All in pixels, as in [`shaped::ShapedLine`].
    size: Vec2,
    left: f32,
    top: f32,
    advance: f32,
}

impl ShapedText {
    /// Call after `Context::run` and before `Context::tessellate`.
    pub fn apply(&mut self, ctx: &egui::Context, out: &mut egui::FullOutput) {
        self.frame += 1;
        for clipped in &mut out.shapes {
            self.replace(ctx, &mut clipped.shape, out.pixels_per_point);
        }
        if self.lines.len() > KEEP {
            let now = self.frame;
            self.lines.retain(|_, (_, used)| *used == now);
        }
        // New pictures have to reach the renderer with this frame.
        let delta = ctx.tex_manager().write().take_delta();
        out.textures_delta.append(delta);
    }

    fn replace(&mut self, ctx: &egui::Context, shape: &mut Shape, ppp: f32) {
        match shape {
            Shape::Vec(shapes) => {
                for shape in shapes {
                    self.replace(ctx, shape, ppp);
                }
            }
            Shape::Text(text) if text.angle == 0.0 && needs_shaping(text) => {
                let pictures = self.pictures(ctx, text, ppp);
                let letters = std::mem::replace(shape, Shape::Noop);
                *shape = Shape::Vec(std::iter::once(letters).chain(pictures).collect());
            }
            _ => {}
        }
    }

    /// Take the letters out of the lines that need shaping, and return the pictures for them.
    fn pictures(&mut self, ctx: &egui::Context, text: &mut TextShape, ppp: f32) -> Vec<Shape> {
        let job = text.galley.job.clone();
        let mut pictures = Vec::new();
        for row in &mut Arc::make_mut(&mut text.galley).rows {
            let mut vertex = row.visuals.glyph_vertex_range.start;
            // One style at a time: a row can have a name in one colour and its size in another.
            for run in row
                .glyphs
                .chunk_by(|a, b| a.section_index == b.section_index)
            {
                let drawn = run.iter().filter(|g| !g.uv_rect.is_nothing()).count() * 4;
                let vertices = vertex..vertex + drawn;
                vertex += drawn;
                if !run.iter().any(|g| shaped::needs_shaping(g.chr)) {
                    continue;
                }
                let format = &job.sections[run[0].section_index as usize].format;
                let name: String = run.iter().map(|g| g.chr).collect();
                let last = &run[run.len() - 1];
                let room = (last.pos.x + last.advance_width - run[0].pos.x) * ppp;
                let px = format.font_id.size * ppp;
                let heavy = matches!(&format.font_id.family, egui::FontFamily::Name(name) if **name == *blaze_ui::SEMIBOLD);
                let Some(mut line) = self.line(ctx, &name, px, heavy) else {
                    continue;
                };
                if line.advance > room + 1.0 {
                    match self.line(ctx, &name, px * room / line.advance, heavy) {
                        Some(smaller) => line = smaller,
                        None => continue,
                    }
                }
                for v in row
                    .visuals
                    .mesh
                    .vertices
                    .get_mut(vertices)
                    .unwrap_or_default()
                {
                    v.pos = run[0].pos; // nothing left to draw
                }
                let spare = match job.halign {
                    Align::Min => 0.0,
                    Align::Center => (room - line.advance) / 2.0,
                    Align::Max => room - line.advance,
                };
                let baseline = text.pos + run[0].pos.to_vec2();
                let lift = blaze_ui::TEXT_Y_NUDGE * format.font_id.size;
                let min = pos2(
                    (baseline.x * ppp + spare).round() + line.left,
                    ((baseline.y + lift) * ppp).round() - line.top,
                );
                let color = match (text.override_text_color, format.color) {
                    (Some(color), _) => color,
                    (None, Color32::PLACEHOLDER) => text.fallback_color,
                    (None, color) => color,
                };
                pictures.push(Shape::image(
                    line.texture.id(),
                    Rect::from_min_size((min.to_vec2() / ppp).to_pos2(), line.size / ppp),
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    color.gamma_multiply(text.opacity_factor),
                ));
            }
        }
        pictures
    }

    fn line(&mut self, ctx: &egui::Context, text: &str, px: f32, heavy: bool) -> Option<Line> {
        let key = (text.to_string(), (px * 64.0).round() as u32, heavy);
        let now = self.frame;
        // A picture the graphics card can't hold would end the app. egui's own letters stay.
        let max_side = ctx.input(|i| i.max_texture_side);
        let (line, used) = self.lines.entry(key).or_insert_with(|| {
            let line = shaped::line(text, px, heavy, max_side).map(|line| {
                // The curve egui gives its own letters, so both look equally heavy.
                let alpha = |c: &u8| (f32::from(*c) / 255.0).powf(0.55) * 255.0;
                let pixels = line.coverage.iter().map(alpha).map(|a| {
                    let a = a.round() as u8;
                    Color32::from_rgba_premultiplied(a, a, a, a)
                });
                let image = ColorImage {
                    size: [line.width, line.height],
                    pixels: pixels.collect(),
                };
                Line {
                    texture: ctx.load_texture("shaped name", image, TextureOptions::NEAREST),
                    size: vec2(line.width as f32, line.height as f32),
                    left: line.left as f32,
                    top: line.top as f32,
                    advance: line.advance,
                }
            });
            (line, now)
        });
        *used = now;
        line.clone()
    }
}

fn needs_shaping(text: &TextShape) -> bool {
    let mut letters = text.galley.rows.iter().flat_map(|row| &row.glyphs);
    letters.any(|g| shaped::needs_shaping(g.chr))
}
