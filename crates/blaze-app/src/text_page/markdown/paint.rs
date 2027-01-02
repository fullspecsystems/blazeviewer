//! Draws the pieces of a Markdown page that are in the window.

use egui::epaint::{ClippedPrimitive, Mesh, Primitive};
use egui::{pos2, vec2, Color32, Rect, TextureId};
use egui_wgpu::wgpu;

use blaze_hud::text_lines::{Flow, Line, Manner, Side};
use blaze_ui::icon::Icon;

use super::super::atlas::Atlas;
use super::super::fonts::Opened;
use super::super::{over, ATLAS};
use super::lay::{self, Laid, Look};
use super::pictures::Made;
use super::sheet::{Letters, Piece, Shape};
use super::{Click, Markdown, Spot, Texture};
use blaze_app_core::text_file::theme;

/// The longest address that shows under the mouse, in letters.
const LONGEST: usize = 90;

/// The colours of a page, from those of the plain text.
pub(super) struct Ink {
    page: u32,
    foreground: u32,
    dark: bool,
    link: Color32,
}

impl Ink {
    fn new(page: &theme::Page, dark: bool) -> Ink {
        Ink {
            page: page.background,
            foreground: page.foreground,
            dark,
            link: match dark {
                true => Color32::from_rgb(0x6C, 0xB6, 0xFF),
                false => Color32::from_rgb(0x00, 0x5F, 0xB8),
            },
        }
    }

    /// The letters' colour, as pale as this.
    pub(super) fn pale(&self, part: f32) -> Color32 {
        over(
            self.page,
            self.foreground & !0xFF | (part * 255.0).round() as u32,
        )
    }

    fn of(&self, rgba: u32) -> Color32 {
        over(self.page, rgba)
    }
}

/// What the letters are drawn with.
pub(super) struct Pen<'a> {
    pub(super) font: &'a mut Opened,
    atlas: &'a mut Atlas,
    /// From top to bottom: what's under the letters, and they themselves.
    pub(super) under: Mesh,
    text: Mesh,
}

impl Pen<'_> {
    fn area(&mut self, left: f32, top: f32, right: f32, bottom: f32, colour: Color32) {
        if right > left && bottom > top {
            let area = Rect::from_min_max(pos2(left, top), pos2(right, bottom));
            self.under.add_colored_rect(area, colour);
        }
    }

    fn line(&mut self, left: f32, top: f32, right: f32, bottom: f32, colour: Color32) {
        let area = Rect::from_min_max(
            pos2(left.round(), top),
            pos2(right.round().max(left.round() + 1.0), bottom),
        );
        self.text.add_colored_rect(area, colour);
    }

    pub(super) fn letters(
        &mut self,
        line: &Line,
        x: f32,
        baseline: f32,
        colour: &dyn Fn(u32) -> Color32,
    ) {
        let x = x.round();
        for glyph in &line.glyphs {
            let Some(slot) = self.atlas.letter(self.font, glyph.key) else {
                continue;
            };
            let min = pos2(
                x + glyph.x as f32 + slot.left as f32,
                baseline + glyph.y as f32 - slot.top as f32,
            );
            let colour = match slot.own {
                true => Color32::WHITE,
                false => colour(glyph.at),
            };
            let area = Rect::from_min_size(min, vec2(slot.width, slot.height));
            self.text.add_rect_with_uv(area, slot.uv, colour);
        }
    }

    /// One of our own signs, `px` wide and high.
    pub(super) fn sign(&mut self, icon: Icon, left: f32, bottom: f32, px: f32, colour: Color32) {
        if let Some(slot) = self.atlas.sign(icon, px as u32) {
            let area = Rect::from_min_size(
                pos2(left.round(), (bottom - slot.height).round()),
                vec2(slot.width, slot.height),
            );
            self.text.add_rect_with_uv(area, slot.uv, colour);
        }
    }
}

/// What a piece has of a part of the page.
fn within(n: usize, (from, to): (Spot, Spot)) -> Option<(u32, u32)> {
    let begin = if n == from.0 { from.1 } else { 0 };
    let end = if n == to.0 { to.1 } else { u32::MAX };
    (from.0..=to.0).contains(&n).then_some((begin, end))
}

impl Markdown {
    pub fn free(&mut self, renderer: &mut egui_wgpu::Renderer) {
        for id in self.gone.drain(..) {
            renderer.free_texture(&id);
        }
    }

    /// Take the pictures that have come, and forget those that had to go.
    pub fn load(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &mut egui_wgpu::Renderer,
    ) {
        self.free(renderer);
        for (n, made) in self.come.drain(..) {
            let kept = upload(device, queue, &made);
            let view = kept.create_view(&wgpu::TextureViewDescriptor::default());
            let calm = wgpu::SamplerDescriptor {
                label: Some("text-page-picture"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            };
            let id = renderer.register_native_texture_with_sampler_options(device, &view, calm);
            if let Some(old) = self.textures.insert(n, Texture { id, _kept: kept }) {
                renderer.free_texture(&old.id);
            }
        }
    }

    pub fn paint(
        &mut self,
        font: &mut Opened,
        atlas: &mut Atlas,
        theme: &theme::Page,
        dark: bool,
    ) -> Vec<ClippedPrimitive> {
        let Some(look) = self.look else {
            return Vec::new();
        };
        let (at, off) = (self.roll.at, self.roll.off);
        let view = look.page.height();
        let seen = self.with(font, |_, set, _| set.in_sight(at, off, view));
        let seen = seen.unwrap_or_default();
        let ink = Ink::new(theme, dark);
        let mesh = || Mesh::with_texture(ATLAS);
        let mut pen = Pen {
            font,
            atlas,
            under: mesh(),
            text: mesh(),
        };
        let mut pictures = Vec::new();
        for (n, y, laid) in &seen {
            let top = look.page.top() + y;
            let piece = &self.sheet.pieces[*n];
            let left = (look.page.left() + look.left).round();
            self.boxes(&mut pen, *n, (left, top), laid, &ink);
            self.marks(&mut pen, *n, (left, top), laid, &ink, theme);
            marker(&mut pen, piece, (left, top), laid, &look, &ink);
            if let Some((ways, ends)) = laid.ways.as_ref().zip(self.sheet.ends.as_ref()) {
                let hover = self.hover.map(|h| h.click);
                ways.paint(&mut pen, ends, hover, pos2(left, top), &look, &ink);
            }
            self.words(&mut pen, *n, (left, top), laid, &ink, theme, &mut pictures);
        }
        self.cache.tidy(lay::KEEP_BYTES);
        let job = |clip_rect, mesh| ClippedPrimitive {
            clip_rect,
            primitive: Primitive::Mesh(mesh),
        };
        let mut jobs = vec![job(look.page, pen.under), job(look.page, pen.text)];
        for (area, id) in pictures {
            let mut mesh = Mesh::with_texture(id);
            let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            mesh.add_rect_with_uv(area, all, Color32::WHITE);
            jobs.push(job(look.page, mesh));
        }
        let tip = self.hover.filter(|h| h.says).map(|h| {
            let words = match h.click {
                Click::Link(link) => match self.arrow_says(link) {
                    Some(says) => says,
                    None => self.sheet.links[link as usize].as_str(),
                },
                Click::Part(_) => "",
                Click::Fetch(_) => "This picture isn't on this computer. Click to load it.",
            };
            address(pen.font, pen.atlas, words, h.at, &look, &ink)
        });
        jobs.extend(tip.into_iter().flatten().map(|m| job(look.page, m)));
        jobs
    }

    /// The bars of quotes, the boxes around code, and a table's lines.
    fn boxes(&self, pen: &mut Pen, n: usize, (left, top): (f32, f32), laid: &Laid, ink: &Ink) {
        let Some(look) = self.look else { return };
        let piece = &self.sheet.pieces[n];
        let quotes_of = |n: Option<usize>| {
            let piece = n.and_then(|n| self.sheet.pieces.get(n));
            piece.map_or(0, |p| p.quotes)
        };
        let (before, after) = (quotes_of(n.checked_sub(1)), quotes_of(Some(n + 1)));
        let bar = (3.0 * look.scale).round();
        for level in 0..piece.quotes {
            let x = left + look.quote(level);
            // Two paragraphs of a quote have one bar.
            let from = if before > level { 0.0 } else { laid.top };
            let to = if after > level {
                laid.height
            } else {
                laid.bottom
            };
            pen.area(x, top + from, x + bar, top + to, ink.pale(0.28));
        }
        let hair = look.scale.round().max(1.0);
        let inset = left + look.inset(piece);
        let (from, to) = (top + laid.top, top + laid.bottom);
        match piece.shape {
            Shape::Code { .. } => {
                let pale = ink.pale(if ink.dark { 0.09 } else { 0.055 });
                pen.area(inset, from, left + look.width, to, pale);
            }
            Shape::Rule => {
                let y = to - hair;
                pen.area(inset, y, left + look.width, to, ink.pale(0.25));
            }
            Shape::Row { head, .. } => {
                let pad = laid.cells.first().map_or(0.0, |c| c.y - laid.top);
                let ends = laid.cells.iter().map(|c| left + c.x + c.width + pad);
                let ends: Vec<f32> = ends.collect();
                let right = ends.last().copied().unwrap_or(inset);
                if head {
                    pen.area(inset, from, right, to, ink.pale(0.05));
                    pen.area(inset, from, right, from + hair, ink.pale(0.2));
                }
                pen.area(inset, to - hair, right + hair, to, ink.pale(0.2));
                for x in std::iter::once(inset).chain(ends) {
                    pen.area(x, from, x + hair, to, ink.pale(0.2));
                }
            }
            Shape::Words | Shape::Heading(_) | Shape::Ways => {}
        }
    }

    /// Under the letters: words of code, what was found, and what's selected.
    fn marks(
        &self,
        pen: &mut Pen,
        n: usize,
        (left, top): (f32, f32),
        laid: &Laid,
        ink: &Ink,
        theme: &theme::Page,
    ) {
        let Some(look) = self.look else { return };
        let piece = &self.sheet.pieces[n];
        let mut mark = |from: u32, to: u32, colour: Color32, tight: bool| {
            for (cell, row) in laid.rows_in(from, to) {
                let x = (left + cell.x).round();
                let y = top + cell.y + row.top;
                let (mut a, mut b) = (y, y + row.height);
                if a > look.page.bottom() || b < look.page.top() {
                    continue;
                }
                let mut more = 0.0;
                if tight {
                    let of = look.manner(piece).px;
                    (a, b) = (y + row.baseline - of, y + row.baseline + 0.32 * of);
                    more = (2.0 * look.scale).round();
                }
                for (begin, end) in row.line.parts(from, to) {
                    let (begin, end) = ((x + begin).round(), (x + end).round());
                    pen.area(begin - more, a.round(), end + more, b.round(), colour);
                }
            }
        };
        if !matches!(piece.shape, Shape::Code { .. }) {
            let pale = ink.pale(if ink.dark { 0.12 } else { 0.07 });
            for l in piece.letters.iter().filter(|l| l.code) {
                mark(l.from, l.to, pale, true);
            }
        }
        let found = &self.find.found;
        let first = found.partition_point(|(_, to)| to.0 < n);
        for (i, found) in found.iter().enumerate().skip(first) {
            let Some((from, to)) = within(n, *found) else {
                break;
            };
            let here = self.find.at == Some(i);
            let part = if here { 0xFF } else { 0x59 };
            mark(from, to, ink.of(theme.found & !0xFF | part), false);
        }
        let Some((from, to)) = self.selected() else {
            return;
        };
        let Some((begin, end)) = within(n, (from, to)) else {
            return;
        };
        mark(begin, end, ink.of(theme.selection), false);
        // An empty line of code shows that it's selected as well.
        if piece.text.is_empty() && n < to.0 {
            if let Some(cell) = laid.cells.first() {
                let (x, y) = (left + cell.x, top + cell.y);
                let wide = (0.4 * look.size).round();
                let colour = ink.of(theme.selection);
                pen.area(x, y, x + wide, y + cell.flow.height, colour);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn words(
        &self,
        pen: &mut Pen,
        n: usize,
        (left, top): (f32, f32),
        laid: &Laid,
        ink: &Ink,
        theme: &theme::Page,
        pictures: &mut Vec<(Rect, TextureId)>,
    ) {
        let Some(look) = self.look else { return };
        let piece = &self.sheet.pieces[n];
        let plain = match piece.shape {
            Shape::Code { pale: true } => ink.pale(0.6),
            _ => ink.of(theme.foreground),
        };
        let here = self.find.at.and_then(|i| self.find.found.get(i));
        let here = here.and_then(|found| within(n, *found));
        let colour = |at: u32| {
            if here.is_some_and(|(a, b)| (a..b).contains(&at)) {
                return ink.of(theme.on_found);
            }
            let past = piece.letters.partition_point(|l| l.to <= at);
            match piece.letters.get(past).filter(|l| l.from <= at) {
                Some(l) => self.colour_of(l, ink, plain),
                None => plain,
            }
        };
        for cell in &laid.cells {
            let x = (left + cell.x).round();
            for row in &cell.flow.rows {
                let y = top + cell.y + row.top;
                if y > look.page.bottom() || y + row.height < look.page.top() {
                    continue;
                }
                let baseline = y + row.baseline;
                pen.letters(&row.line, x, baseline, &colour);
                for l in piece.letters_in(row.from, row.to) {
                    let (from, to) = (l.from.max(row.from), l.to.min(row.to));
                    if let Some(picture) = l.picture {
                        let first = row.line.parts(l.from, l.from + 1);
                        if let Some((a, b)) = first.first().filter(|_| l.from >= row.from) {
                            let area = (x + a, x + b);
                            self.picture(pen, picture, area, baseline, look, ink, pictures);
                        }
                        if self.size_of(picture).is_some() {
                            continue;
                        }
                    }
                    let hair = (look.size / 15.0).round().max(1.0);
                    let px = look.manner(piece).px;
                    let colour = self.colour_of(l, ink, plain);
                    if l.link.is_some() || self.waits(l.picture) {
                        let y = (baseline + 0.12 * px).round();
                        for (a, b) in row.line.parts(from, to) {
                            pen.line(x + a, y, x + b, y + hair, colour);
                        }
                    }
                    if l.struck {
                        let y = (baseline - 0.28 * px).round();
                        for (a, b) in row.line.parts(from, to) {
                            pen.line(x + a, y, x + b, y + hair, colour);
                        }
                    }
                }
            }
        }
    }

    /// Only a click brings this picture here.
    fn waits(&self, picture: Option<u32>) -> bool {
        picture.is_some_and(|n| self.pictures.waiting(n as usize).is_some())
    }

    fn colour_of(&self, l: &Letters, ink: &Ink, plain: Color32) -> Color32 {
        if let Some(colours) = l.colours {
            return ink.of(colours[usize::from(ink.dark)]);
        }
        match (l.link, l.picture) {
            (Some(_), _) => ink.link,
            (None, Some(_)) if self.waits(l.picture) => ink.link,
            (None, Some(_)) => ink.pale(0.6),
            (None, None) => plain,
        }
    }

    fn size_of(&self, picture: u32) -> Option<(u32, u32)> {
        self.pictures.size_of(picture as usize)
    }

    #[allow(clippy::too_many_arguments)]
    fn picture(
        &self,
        pen: &mut Pen,
        picture: u32,
        (left, right): (f32, f32),
        baseline: f32,
        look: Look,
        ink: &Ink,
        pictures: &mut Vec<(Rect, TextureId)>,
    ) {
        let Some((wide, high)) = self.size_of(picture) else {
            let px = (0.9 * look.size).round();
            let bottom = baseline + 0.1 * look.size;
            let colour = match self.waits(Some(picture)) {
                true => ink.link,
                false => ink.pale(0.6),
            };
            return pen.sign(Icon::Image, left, bottom, px, colour);
        };
        let file = self.pictures.file_of(picture as usize);
        // One that had to go for a while leaves its room.
        let Some(texture) = file.and_then(|n| self.textures.get(&n)) else {
            return;
        };
        let (left, right) = (left.round(), right.round());
        let high = (high as f32 * (right - left) / wide as f32).round();
        let area = Rect::from_min_max(pos2(left, baseline - high), pos2(right, baseline));
        pictures.push((area, texture.id));
    }
}

/// A dot, a number or a box has its place before the words, and the words begin under each other.
fn marker(
    pen: &mut Pen,
    piece: &Piece,
    (left, top): (f32, f32),
    laid: &Laid,
    look: &Look,
    ink: &Ink,
) {
    let Some(cell) = laid.cells.first().filter(|_| !piece.marker.is_empty()) else {
        return;
    };
    let (Some(row), of) = (cell.flow.rows.first(), look.manner(piece)) else {
        return;
    };
    let step = 1.7 * look.size;
    let inset = left + look.inset(piece);
    let of = Manner {
        weight: 400,
        even: false,
        px: look.size,
        width: 4.0 * step,
        side: Side::Begin,
        ..of
    };
    let baseline = top + cell.y + row.top + row.baseline;
    let pale = ink.pale(0.6);
    let right = inset - 0.45 * look.size;
    // A font's own boxes come in two sizes, and on Windows one of them in colour.
    let sign = match piece.marker.as_str() {
        "\u{2610}" => Some(Icon::BoxEmpty),
        "\u{2611}" => Some(Icon::BoxChecked),
        _ => None,
    };
    if let Some(sign) = sign {
        let px = (0.85 * look.size).round();
        // Its middle is that of the capitals.
        let bottom = baseline - 0.35 * look.size + px / 2.0;
        return pen.sign(sign, right - px, bottom, px, pale);
    }
    let flow: Flow = pen.font.font.flow(&piece.marker, &[], &[], of);
    let Some(mark) = flow.rows.first() else {
        return;
    };
    let x = match piece.indent {
        0 => inset - step,
        _ => right - mark.line.width,
    };
    pen.letters(&mark.line, x, baseline, &|_| pale);
}

/// Where a link leads, in a small box below the mouse.
fn address(
    font: &mut Opened,
    atlas: &mut Atlas,
    link: &str,
    at: egui::Pos2,
    look: &Look,
    ink: &Ink,
) -> [Mesh; 2] {
    let mut text: String = link
        .chars()
        .take(LONGEST)
        .filter(|c| !c.is_control())
        .collect();
    if link.chars().count() > LONGEST {
        text.push('\u{2026}');
    }
    let px = (12.0 * look.scale).round();
    let pad = (7.0 * look.scale).round();
    let room = (look.page.width() - 4.0 * pad).max(px);
    let of = Manner {
        weight: 400,
        even: false,
        px,
        line: (px * 1.35).round(),
        width: room,
        side: Side::Begin,
        ligatures: true,
    };
    let flow = font.font.flow(&text, &[], &[], of);
    let size = vec2(flow.width().ceil() + 2.0 * pad, flow.height + pad);
    let most = look.page.right() - size.x - pad;
    let x = at.x.min(most).max(look.page.left() + pad).round();
    let below = at.y + 20.0 * look.scale;
    let y = match below + size.y > look.page.bottom() {
        true => at.y - size.y - 6.0 * look.scale,
        false => below,
    };
    let area = Rect::from_min_size(pos2(x, y.round()), size);
    let mesh = || Mesh::with_texture(ATLAS);
    let mut pen = Pen {
        font,
        atlas,
        under: mesh(),
        text: mesh(),
    };
    let hair = look.scale.round().max(1.0);
    pen.under.add_colored_rect(area, ink.pale(0.35));
    pen.under
        .add_colored_rect(area.shrink(hair), ink.pale(0.06));
    let colour = ink.pale(0.95);
    for row in &flow.rows {
        let baseline = (area.top() + pad / 2.0).round() + row.top + row.baseline;
        pen.letters(&row.line, area.left() + pad, baseline, &|_| colour);
    }
    [pen.under, pen.text]
}

fn upload(device: &wgpu::Device, queue: &wgpu::Queue, made: &Made) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width: made.pixels.0,
        height: made.pixels.1,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("text-page-picture"),
        size,
        mip_level_count: made.levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, pixels) in made.levels.iter().enumerate() {
        let level = level as u32;
        let (width, height) = ((size.width >> level).max(1), (size.height >> level).max(1));
        queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &texture,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }
    texture
}
