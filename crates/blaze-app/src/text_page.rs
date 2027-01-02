//! The page of a text file on Windows and Linux (task #173); the Mac's is `TextFile.swift`.
//!
//! The core says which lines are on the screen, where they wrap and what's selected. This places their letters, draws the page into a
//! texture of its own, and tells the core where the mouse is in the text. The renderer puts the texture under every other layer, so
//! that messages and panels are over the text as they're over a photo.

pub mod access;
pub mod atlas;
pub mod find;
mod fonts;
mod markdown;
mod place;
mod reading;
mod window;

pub(crate) use markdown::{piece_under, way_at, ways_line};

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use blaze_app_core::action::Action;
use blaze_app_core::app_core_impl::TextOf;
use blaze_app_core::contract::{CoreEvent, ScrollDelta};
use blaze_app_core::text_file::theme;
use blaze_app_core::text_file::view::{Drawn, Frame};
use blaze_app_core::AppCore;
use blaze_hud::text_lines::{Line, Styled, TextFont};
use egui::epaint::{ClippedPrimitive, Mesh, Primitive};
use egui::{pos2, vec2, Color32, Rect, TextureId};
use egui_wgpu::wgpu;

use atlas::Atlas;
use find::Looker;
use fonts::{Fonts, Opened};
use markdown::Markdown;
use place::{point, Cell, Place, Row, Set};

/// The same as the panels' target: premultiplied, stored as sRGB.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const ATLAS: TextureId = TextureId::Managed(0);
/// A longer line of plain letters is placed in pieces of this many, and only those in sight.
const PIECE: usize = 256;
/// Lines whose letters stay placed, and how much memory they may take.
const KEEP: usize = 2000;
const KEEP_BYTES: usize = 32 << 20;
/// While the mouse selects above or below the text, it goes on this often.
const STEP: Duration = Duration::from_millis(33);
/// Seconds in which a thrown text loses most of its speed.
const GLIDE: f32 = 0.325;
/// Fingers that go apart by this much make the letters a point larger.
const PINCH: f32 = 1.08;
const NO_FONT: (&str, &str) = (
    "There's no font for this text",
    "Install a font with letters of equal width, such as DejaVu Sans Mono.",
);

/// What has to be the same for the page to stay as it's drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    seq: u64,
    page: Rect,
    scale: f32,
    dark: bool,
    sideways: f32,
    hot: bool,
    /// Its number, and whether there's none.
    font: (u32, bool),
    size: (u32, u32),
    of: TextOf,
}

pub type Wake = std::sync::Arc<dyn Fn() + Send + Sync>;

/// The page's own colours, without transparency.
struct Ink {
    background: Color32,
    foreground: Color32,
    selection: Color32,
    numbers: Color32,
    stand_in: Color32,
    found: Color32,
    found_here: Color32,
    on_found: Color32,
    thumb: Color32,
}

impl Ink {
    fn new(page: &theme::Page) -> Self {
        let over = |rgba| over(page.background, rgba);
        let with = |rgba: u32, alpha: f32| rgba & !0xFF | (alpha * 255.0) as u32;
        Ink {
            background: over(page.background),
            foreground: over(page.foreground),
            selection: over(page.selection),
            numbers: over(page.numbers),
            stand_in: over(page.stand_in),
            found: over(with(page.found, 0.35)),
            found_here: over(page.found),
            on_found: over(page.on_found),
            thumb: over(with(page.foreground, 0.4)),
        }
    }
}

/// 0xRRGGBBAA on a page that has no transparency, mixed as the themes' authors see it in other programs.
pub fn over(page: u32, rgba: u32) -> Color32 {
    let alpha = (rgba & 0xFF) as f32 / 255.0;
    let part = |shift: u32| {
        let of = |c: u32| (c >> shift & 0xFF) as f32;
        (of(page) + (of(rgba) - of(page)) * alpha).round() as u8
    };
    Color32::from_rgb(part(24), part(16), part(8))
}

/// Somebody has pressed the mouse on the page, and still does.
enum Held {
    /// The mouse selects. It's here now, and goes on by itself from this moment.
    Selects((f32, f32), Option<Instant>),
    /// The scroll bar's thumb, held so far below its top.
    Thumb(f32),
}

struct Placed {
    row: Rc<Line>,
    text: String,
    used: u64,
    bytes: usize,
}

/// The lines whose letters are placed already, for one font and size.
#[derive(Default)]
struct Lines {
    all: HashMap<(u64, Vec<Styled>), Placed>,
    of: Option<(u32, u32, bool)>,
    times: u64,
}

impl Lines {
    fn get(&mut self, font: &mut TextFont, text: &str, styles: Vec<Styled>, px: f32) -> Rc<Line> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        text.hash(&mut hash);
        let ligatures = self.of.is_some_and(|of| of.2);
        let key = (hash.finish(), styles);
        if let Some(placed) = self.all.get_mut(&key).filter(|p| p.text == text) {
            placed.used = self.times;
            return placed.row.clone();
        }
        let row = Rc::new(font.line(text, &key.1, px, ligatures));
        let styles = key.1.len() * std::mem::size_of::<Styled>();
        let placed = Placed {
            bytes: row.bytes() + text.len() + styles,
            row: row.clone(),
            text: text.to_string(),
            used: self.times,
        };
        self.all.insert(key, placed);
        row
    }

    fn bytes(&self) -> usize {
        self.all.values().map(|p| p.bytes).sum()
    }

    /// The page was drawn. What it didn't need goes once there's more than so much.
    fn tidy(&mut self, most: usize) {
        if self.all.len() > KEEP || self.bytes() > most {
            let now = self.times;
            self.all.retain(|_, p| p.used == now);
        }
        self.times += 1;
    }
}

pub struct TextPage {
    wake: Wake,
    fonts: Fonts,
    lines: Lines,
    /// A Markdown file as a page, while that's on the screen.
    markdown: Markdown,
    atlas: Atlas,
    renderer: egui_wgpu::Renderer,
    target: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
    /// The page as it's drawn now, for the mouse. `None`: no text file is on the screen.
    drawn: Option<(Seen, Frame, Place)>,
    sideways: f32,
    /// What was found and is selected, as a row of the file and the bytes of it. The page has gone sideways to this one already.
    found: Option<(u64, u32, u32)>,
    held: Option<Held>,
    /// The mouse is on the scroll bar.
    hot: bool,
    /// The last press: when, where, and which one of a double or triple click it was.
    clicked: Option<(Instant, (f32, f32), u32)>,
    /// A finger is down that began on this text. On the next one it does nothing.
    fingers: bool,
    /// Thrown with a finger: pixels a second, as of this moment.
    glides: Option<((f32, f32), Instant)>,
    /// How far two fingers have gone apart since the last change of size.
    spread: f32,
    said: Option<(&'static str, &'static str)>,
    legible: bool,
    /// Whose text was drawn last.
    of: Option<TextOf>,
    /// The text that the mouse and the fingers are on.
    touched: Option<Side>,
    /// [`Window::head`], as the page is drawn.
    head: f32,
    reader: access::Reader,
}

impl Side {
    /// The one that the core has now. `None`: another text opens with the next turn of the loop.
    fn now(core: &AppCore) -> Option<Side> {
        Some(Side {
            of: core.text_page_of()?,
            page: core.text_page_number(),
            source: core.text_shows_source(),
        })
    }
}

/// A file, and which side of it: its page, or what's in it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Side {
    of: TextOf,
    page: u64,
    source: Option<bool>,
}

/// What [`TextPage::follow`] has done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Followed {
    /// A text's page is there, and belongs on the screen.
    pub shown: bool,
    /// It was drawn anew, or has come or gone.
    pub changed: bool,
    /// There's something to read on it, or the reason why not.
    pub legible: bool,
}

/// The window, as the page needs it.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    pub size: (u32, u32),
    pub scale: f32,
    /// What the toolbar, the menu bar and Browse take.
    pub insets: blaze_render::Insets,
    /// Above the lines, for the field for words and the switch between a file's sides. It's the page's, and the text goes out of sight below it.
    pub head: u32,
}

/// The paper above the lines, which has nothing on it.
fn head(page: Rect, high: f32, colour: Color32) -> ClippedPrimitive {
    let mut paper = Mesh::with_texture(ATLAS);
    let above = Rect::from_min_max(page.min - vec2(0.0, high), page.right_top());
    paper.add_colored_rect(above, colour);
    job(above, paper)
}

impl TextPage {
    pub fn new(device: &wgpu::Device, wake: Wake) -> Self {
        let (target, view) = make_target(device, (1, 1));
        TextPage {
            wake,
            fonts: Fonts::default(),
            lines: Lines::default(),
            markdown: Markdown::default(),
            atlas: Atlas::new(true),
            renderer: egui_wgpu::Renderer::new(device, FORMAT, None, 1, false),
            target,
            view,
            size: (1, 1),
            drawn: None,
            sideways: 0.0,
            found: None,
            held: None,
            hot: false,
            clicked: None,
            fingers: false,
            glides: None,
            spread: 1.0,
            said: None,
            legible: false,
            of: None,
            head: 0.0,
            touched: None,
            reader: Default::default(),
        }
    }

    /// The texture that the page is drawn into.
    pub fn target(&self) -> &wgpu::Texture {
        &self.target
    }

    /// The file that it was drawn from.
    pub fn of(&self) -> Option<TextOf> {
        self.of
    }

    /// What to say on the page because there's no text on it.
    pub fn said(&self) -> Option<(&'static str, &'static str)> {
        self.said
    }

    /// Draw what the core has now, if it's something else.
    pub fn follow(&mut self, core: &mut AppCore, window: Window) -> Followed {
        let was = self.drawn.is_some();
        if !core.text_presented() {
            (self.drawn, self.said) = (None, None);
            self.let_go();
            (self.hot, self.of) = (false, None);
            self.markdown.leave(&mut self.renderer);
            return Followed {
                changed: was,
                ..Followed::default()
            };
        }
        // Another text is there now, and opens with the next turn of the loop. What can be drawn until then is the one before it.
        let Some(side) = Side::now(core) else {
            return Followed {
                shown: was,
                changed: false,
                legible: self.legible,
            };
        };
        let of = side.of;
        if self.touched.replace(side) != Some(side) {
            // What somebody began in the one before ends there.
            self.let_go();
            self.touched = Some(side);
        }
        self.head = window.head as f32;
        let page = Rect::from_min_max(
            pos2(
                window.insets.left as f32,
                (window.insets.top + window.head) as f32,
            ),
            pos2(
                window.size.0 as f32 - window.insets.right as f32,
                window.size.1 as f32 - window.insets.bottom as f32,
            ),
        );
        if core.text_page().is_some() {
            return self.follow_page(core, window, page, of);
        }
        self.markdown.leave(&mut self.renderer);
        let name = core.settings.text_font.clone();
        let dos = core.text_is_dos();
        self.fonts.follow(&name, dos, &self.wake);
        let px = core.settings.text_size * window.scale;
        let ligatures = core.settings.text_ligatures;
        let letters = (self.fonts.number(), px.to_bits(), ligatures);
        if self.lines.of != Some(letters) {
            self.lines = Lines {
                of: Some(letters),
                ..Lines::default()
            };
        }
        let cell = self.fonts.now().map(|o| match dos {
            true => Cell::dos(px),
            false => Cell::new(px, o.font.sizes(px)),
        });
        if let Some(cell) = cell.filter(|_| page.is_positive()) {
            // Another size changes how much fits, and with more line numbers there's less room for columns.
            for _ in 0..3 {
                let seq = core.text_seq();
                let (lines, columns) = Place::room(page, window.scale, cell);
                core.text_resize(lines, columns);
                if core.text_seq() == seq {
                    break;
                }
            }
        }
        let mut seen = Seen {
            seq: core.text_seq(),
            page,
            scale: window.scale,
            dark: core.hud_dark,
            sideways: self.sideways,
            hot: self.hot || matches!(self.held, Some(Held::Thumb(_))),
            font: (self.fonts.number(), self.fonts.is_missing()),
            size: window.size,
            of,
        };
        if self.drawn.as_ref().is_some_and(|d| d.0 == seen) {
            return Followed {
                shown: true,
                changed: false,
                legible: self.legible,
            };
        }
        // Without a text there's nothing to scroll.
        let frame = core.text_frame();
        let arrived = frame.is_some() && cell.is_some();
        let frame = frame.unwrap_or(Frame {
            thumb: (0.0, 1.0),
            ..Frame::default()
        });
        self.said = if self.fonts.is_missing() {
            Some(NO_FONT)
        } else {
            core.text_trouble().filter(|_| frame.lines.is_empty())
        };
        self.legible = arrived || self.said.is_some();
        let set = Set {
            margin: core.text_margin(),
            measure: core.text_measure(),
            widest: frame.widest,
            wraps: core.text_wraps(),
        };
        let cell = cell.unwrap_or(Cell {
            px,
            width: px * 0.6,
            height: px * 1.5,
            baseline: px,
            underline: 1.0,
            plain: false,
        });
        let mut place = Place::new(page, window.scale, cell, set, frame.off, self.sideways);
        if let Some(to) = self.goes_to_found(&frame, &place) {
            place.sideways = to;
        }
        (self.sideways, seen.sideways) = (place.sideways, place.sideways);
        let Some(renderer) = core.renderer.as_ref() else {
            return Followed::default();
        };
        let (device, queue) = (renderer.device(), renderer.queue());
        self.draw(
            device,
            queue,
            window.size,
            seen.dark,
            seen.hot,
            &frame,
            &place,
        );
        (self.drawn, self.of) = (Some((seen, frame, place)), Some(of));
        Followed {
            shown: true,
            changed: true,
            legible: self.legible,
        }
    }

    /// How far to the side the page goes for the word that was found. Only once for each one, as somebody may scroll away from it then.
    fn goes_to_found(&mut self, frame: &Frame, place: &Place) -> Option<f32> {
        let (line, (from, to)) = frame.lines.iter().find_map(|line| {
            let here = line.selected.filter(|s| line.found.contains(s))?;
            Some((line, here))
        })?;
        let found = Some((line.row, line.from + from, line.from + to));
        // What's under somebody's mouse is seen already.
        if self.found == found || self.held.is_some() {
            return None;
        }
        self.found = found;
        let font = &mut self.fonts.now()?.font;
        let parts = row(font, &mut self.lines, line, place.cell).parts(from, to);
        let begin = parts.iter().map(|p| p.0).reduce(f32::min)?;
        let end = parts.iter().map(|p| p.1).reduce(f32::max)?;
        Some(place.sideways_to(begin, end))
    }

    /// Somebody wants to see what was found, also when it's the one that they have scrolled away from.
    pub fn finds_again(&mut self) {
        self.found = None;
    }

    /// The same for a Markdown page.
    fn follow_page(
        &mut self,
        core: &mut AppCore,
        window: Window,
        page: Rect,
        of: TextOf,
    ) -> Followed {
        self.fonts
            .follow_pages(&core.settings.text_font, &self.wake);
        let mut changed = false;
        if let Some(font) = self.fonts.pages().filter(|_| page.is_positive()) {
            changed = (self.markdown).follow(core, font, (page, window.scale), &self.wake);
        }
        let (font, missing) = self.fonts.of_pages();
        let seen = Seen {
            seq: core.text_seq(),
            page,
            scale: window.scale,
            dark: core.hud_dark,
            sideways: 0.0,
            hot: self.hot || matches!(self.held, Some(Held::Thumb(_))),
            font: (font, missing),
            size: window.size,
            of,
        };
        if !changed && self.drawn.as_ref().is_some_and(|d| d.0 == seen) {
            return Followed {
                shown: true,
                changed: false,
                legible: self.legible,
            };
        }
        self.said = missing.then_some(NO_FONT);
        self.legible = font != 0 || missing;
        let px = core.settings.text_size * window.scale;
        let cell = Cell {
            px,
            width: px * 0.6,
            height: (px * 1.7).round(),
            baseline: px,
            underline: 1.0,
            plain: false,
        };
        let frame = Frame {
            thumb: self.markdown.thumb(),
            ..Frame::default()
        };
        self.sideways = 0.0;
        let place = Place::new(page, window.scale, cell, Set::default(), 0.0, 0.0);
        let Some(renderer) = core.renderer.as_ref() else {
            return Followed::default();
        };
        let (device, queue) = (renderer.device(), renderer.queue());
        self.draw_page(
            device,
            queue,
            window.size,
            seen.dark,
            seen.hot,
            &frame,
            &place,
        );
        (self.drawn, self.of) = (Some((seen, frame, place)), Some(of));
        Followed {
            shown: true,
            changed: true,
            legible: self.legible,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_page(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        dark: bool,
        hot: bool,
        frame: &Frame,
        place: &Place,
    ) {
        self.markdown.load(device, queue, &mut self.renderer);
        let theme = theme::page(dark);
        self.render(device, queue, size, dark, |this| {
            let ink = Ink::new(&theme);
            let mut paper = Mesh::with_texture(ATLAS);
            paper.add_colored_rect(place.page, ink.background);
            let above = head(place.page, this.head, ink.background);
            let mut jobs = vec![above, job(place.page, paper)];
            if let Some(font) = this.fonts.pages() {
                jobs.extend((this.markdown).paint(font, &mut this.atlas, &theme, dark));
            }
            jobs.push(job(place.page, this.bar(frame, place, hot, &ink)));
            jobs
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        dark: bool,
        hot: bool,
        frame: &Frame,
        place: &Place,
    ) {
        let theme = theme::page(dark);
        self.render(device, queue, size, dark, |this| {
            this.paint(frame, place, &theme, hot)
        });
        self.lines.tidy(KEEP_BYTES);
    }

    /// Draw what `paint` gives into the page's texture.
    fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        dark: bool,
        paint: impl Fn(&mut Self) -> Vec<ClippedPrimitive>,
    ) {
        if size != self.size {
            (self.target, self.view) = make_target(device, size);
            self.size = size;
        }
        if self.atlas.is_dark() != dark {
            self.atlas = Atlas::new(dark);
        }
        let mut jobs = paint(self);
        if self.atlas.is_full() {
            // Letters of other sizes and files have filled it. Those of this page alone have room.
            self.atlas = Atlas::new(dark);
            jobs = paint(self);
        }
        // egui stops the program when there's nothing in a mesh.
        jobs.retain(|j| matches!(&j.primitive, Primitive::Mesh(m) if !m.is_empty()));
        for picture in self.atlas.take_new() {
            self.renderer.update_texture(device, queue, ATLAS, &picture);
        }
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [size.0, size.1],
            pixels_per_point: 1.0,
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("text-page"),
        });
        let buffers = self
            .renderer
            .update_buffers(device, queue, &mut encoder, &jobs, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("text-page-to-texture"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                })
                .forget_lifetime();
            self.renderer.render(&mut pass, &jobs, &screen);
        }
        queue.submit(buffers.into_iter().chain([encoder.finish()]));
    }

    /// The whole page: the paper and the line numbers, the text, and the scroll bar over it.
    fn paint(
        &mut self,
        frame: &Frame,
        place: &Place,
        page: &theme::Page,
        hot: bool,
    ) -> Vec<ClippedPrimitive> {
        let ink = Ink::new(page);
        let mesh = || Mesh::with_texture(ATLAS);
        let (mut paper, mut text) = (mesh(), mesh());
        paper.add_colored_rect(place.page, ink.background);
        let mut clip = place.page;
        if place.sideways > 0.0 {
            clip.min.x = place.edge;
        }
        if let Some(font) = self.fonts.now() {
            let mut draws = Draws {
                font,
                atlas: &mut self.atlas,
                lines: &mut self.lines,
                place,
                ink: &ink,
                clip,
            };
            for (n, line) in frame.lines.iter().enumerate() {
                draws.number(&mut paper, n, line);
                draws.line(&mut text, n, line);
            }
        }
        let bar = self.bar(frame, place, hot, &ink);
        vec![
            head(place.page, self.head, ink.background),
            job(place.page, paper),
            job(clip, text),
            job(place.page, bar),
        ]
    }

    fn bar(&mut self, frame: &Frame, place: &Place, hot: bool, ink: &Ink) -> Mesh {
        let mut bar = Mesh::with_texture(ATLAS);
        if let Some(thumb) = place.thumb(frame, hot) {
            // Two round ends and what's between them.
            let round = self.atlas.disc(thumb.width() as u32);
            if let Some(round) = round {
                let half = (thumb.width() / 2.0).floor();
                let middle = thumb.shrink2(vec2(0.0, half));
                bar.add_colored_rect(middle, ink.thumb);
                let v = (round.uv.top() + round.uv.bottom()) / 2.0;
                let (mut up, mut down) = (round.uv, round.uv);
                (up.max.y, down.min.y) = (v, v);
                let end = vec2(thumb.width(), half);
                bar.add_rect_with_uv(Rect::from_min_size(thumb.min, end), up, ink.thumb);
                let low = pos2(thumb.left(), middle.bottom());
                bar.add_rect_with_uv(Rect::from_min_size(low, end), down, ink.thumb);
            }
        }
        bar
    }

    // --- the mouse ---------------------------------------------------------------------------------------------------

    /// There's a text on the screen.
    pub fn is_shown(&self) -> bool {
        self.drawn.is_some()
    }

    /// Whether the page has this place of the window.
    pub fn has(&self, x: f64, y: f64) -> bool {
        self.drawn
            .as_ref()
            .is_some_and(|(_, _, place)| place.page.contains(point(x, y)))
    }

    /// The mouse holds the page or its scroll bar.
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Whether the mouse points into the text there, and not at the scroll bar.
    pub fn is_text_at(&self, x: f64, y: f64) -> bool {
        let selects = matches!(self.held, Some(Held::Selects(..)));
        selects || self.held.is_none() && self.has(x, y) && !self.is_bar_at(x, y)
    }

    /// The mouse is on a link, which a click follows.
    pub fn is_on_link(&self) -> bool {
        self.held.is_none() && self.markdown.is_on_link()
    }

    fn is_bar_at(&self, x: f64, y: f64) -> bool {
        self.drawn.as_ref().is_some_and(|(_, frame, place)| {
            place.bar().contains(point(x, y)) && place.thumb(frame, true).is_some()
        })
    }

    /// The line at this place of the window and the byte of its text. Above the first line it's that one's beginning.
    fn letter_at(&mut self, x: f32, y: f32) -> Option<(Drawn, usize)> {
        let (_, frame, place) = self.drawn.as_ref()?;
        let n = match place.line_at(y, frame.lines.len()) {
            Ok(n) => n,
            Err(false) => return Some((frame.lines.first()?.clone(), 0)),
            Err(true) => {
                let last = frame.lines.last()?.clone();
                let end = last.text.len();
                return Some((last, end));
            }
        };
        let line = frame.lines[n].clone();
        let (begin, cell) = (place.begin(), place.cell);
        let row = row(&mut self.fonts.now()?.font, &mut self.lines, &line, cell);
        Some((line, row.place_at(x - begin)))
    }

    /// A press of the left button. Returns whether it was on the page.
    pub fn press(&mut self, core: &mut AppCore, x: f64, y: f64, shift: bool, now: Instant) -> bool {
        if !self.has(x, y) {
            return false;
        }
        self.stop();
        self.cancel();
        let at = (x as f32, y as f32);
        if self.is_bar_at(x, y) {
            let Some((_, frame, place)) = &self.drawn else {
                return true;
            };
            let Some(thumb) = place.thumb(frame, true) else {
                return true;
            };
            if at.1 < thumb.top() || at.1 > thumb.bottom() {
                // Beside the thumb: a page on, as anywhere.
                let lines = page_of(frame, place);
                let up = at.1 < thumb.top();
                self.by(core, if up { -lines } else { lines });
            } else {
                self.held = Some(Held::Thumb(at.1 - thumb.top()));
            }
            return true;
        }
        let (again, slop) = double_click();
        let clicks = match self.clicked {
            Some((when, before, n))
                if now.saturating_duration_since(when) <= again
                    && (before.0 - at.0).abs() <= slop
                    && (before.1 - at.1).abs() <= slop =>
            {
                n % 3 + 1
            }
            _ => 1,
        };
        self.clicked = Some((now, at, clicks));
        if self.markdown.is_on() {
            if let Some(font) = self.fonts.pages() {
                self.markdown.press(font, at.into(), clicks, shift);
                self.held = Some(Held::Selects(at, None));
            }
        } else if let Some((line, byte)) = self.letter_at(at.0, at.1) {
            core.text_press(&line, byte, clicks, shift);
            self.held = Some(Held::Selects(at, None));
        }
        true
    }

    /// The mouse is here now. Returns whether the page holds it, so that nobody else hears of it.
    pub fn moved(&mut self, core: &mut AppCore, x: f64, y: f64, now: Instant) -> bool {
        let at = (x as f32, y as f32);
        self.hot = self.held.is_none() && self.is_bar_at(x, y);
        match &self.held {
            None => {
                let here = self.has(x, y) && !self.hot;
                match self.fonts.pages().filter(|_| here) {
                    Some(font) => self.markdown.hovers(font, at.into(), now),
                    None => self.markdown.left(),
                }
                false
            }
            Some(Held::Thumb(below)) => {
                let below = *below;
                if let Some((_, frame, place)) = &self.drawn {
                    let part = place.part_at(frame, at.1 - below);
                    match self.fonts.pages().filter(|_| self.markdown.is_on()) {
                        Some(font) => self.markdown.go_to_part(font, part),
                        None => core.text_scroll_to(part),
                    }
                }
                true
            }
            Some(Held::Selects(_, next)) => {
                let outside = self
                    .drawn
                    .as_ref()
                    .is_some_and(|d| d.2.goes_on(at.1).is_some());
                let next = outside.then(|| next.unwrap_or(now + STEP));
                self.held = Some(Held::Selects(at, next));
                self.select_to(core, at);
                true
            }
        }
    }

    fn select_to(&mut self, core: &mut AppCore, at: (f32, f32)) {
        if self.markdown.is_on() {
            if let Some(font) = self.fonts.pages() {
                self.markdown.drag(font, at.into());
            }
        } else if let Some((line, byte)) = self.letter_at(at.0, at.1) {
            core.text_drag(&line, byte);
        }
    }

    /// By so many lines, down or up.
    fn by(&mut self, core: &mut AppCore, lines: f32) {
        let height = self.drawn.as_ref().map_or(0.0, |d| d.2.cell.height);
        match self.fonts.pages().filter(|_| self.markdown.is_on()) {
            Some(font) => self.markdown.by(font, lines * height),
            None => core.text_scroll(lines),
        }
    }

    /// The button is up, and the mouse is there. Returns whether the page had it, and the link that was clicked.
    pub fn release(&mut self, at: Option<(f64, f64)>) -> (bool, Option<String>) {
        let held = self.held.take();
        let pressed = at.filter(|_| matches!(held, Some(Held::Selects(..))));
        let link = match (pressed, self.fonts.pages()) {
            (Some((x, y)), Some(font)) => self.markdown.release(font, point(x, y)),
            _ => None,
        };
        self.markdown.cancel();
        (held.is_some(), link)
    }

    /// Nobody will let go of the button over this page any more: the window has lost the mouse.
    pub fn cancel(&mut self) {
        self.held = None;
        self.markdown.cancel();
    }

    /// Another text is there, or none. Nothing goes on in it that began in the last one.
    fn let_go(&mut self) {
        self.cancel();
        self.stop();
        (self.touched, self.clicked, self.found) = (None, None, None);
        (self.spread, self.sideways, self.fingers) = (1.0, 0.0, false);
    }

    /// What a key has asked of a Markdown page, at once.
    pub fn obey(&mut self, core: &mut AppCore) {
        if let Some(font) = self.fonts.pages() {
            self.markdown.obey(core, font);
        }
    }

    /// Go to a heading of the page.
    pub fn go_to(&mut self, heading: &str) {
        if let Some(font) = self.fonts.pages() {
            self.markdown.go_to(font, heading);
        }
    }

    pub fn go_to_block(&mut self, block: usize) {
        if let Some(font) = self.fonts.pages() {
            self.markdown.go_to_block(font, block);
        }
    }

    /// Where the field in the corner looks for its words.
    pub fn looker<'a>(&'a mut self, core: &'a mut AppCore) -> Looker<'a> {
        match self.fonts.pages().filter(|_| self.markdown.is_on()) {
            Some(font) => Looker::Page(&mut self.markdown, font),
            None => Looker::Text(core),
        }
    }

    /// The mouse has left the window.
    pub fn left(&mut self) {
        self.hot = false;
        self.markdown.left();
    }

    /// What goes on by itself: a text that somebody has thrown with a finger, and selecting above or below it, which is faster the
    /// farther away the mouse is. Returns when to come back.
    pub fn tick(&mut self, core: &mut AppCore, now: Instant) -> Option<Instant> {
        if let Some((speed, at)) = self.glides {
            let past = now.saturating_duration_since(at).as_secs_f32();
            let slower = (-past / GLIDE).exp();
            let way = GLIDE * (1.0 - slower);
            self.pan(core, speed.0 * way, speed.1 * way);
            let speed = (speed.0 * slower, speed.1 * slower);
            self.glides = (speed.0.hypot(speed.1) > 20.0).then_some((speed, now));
            return self.glides.map(|_| now + core.frame_interval);
        }
        let Some(Held::Selects(at, Some(next))) = self.held else {
            if let Some(font) = self.fonts.pages().filter(|_| core.page_glides()) {
                self.markdown.glide(core, font, now);
                return Some(now + core.frame_interval);
            }
            return self.markdown.tick(now);
        };
        if now < next {
            return Some(next);
        }
        let lines = self.drawn.as_ref().and_then(|d| d.2.goes_on(at.1))?;
        self.by(core, lines);
        self.select_to(core, at);
        let next = now + STEP;
        self.held = Some(Held::Selects(at, Some(next)));
        Some(next)
    }

    /// The first finger has gone down, on this text or beside it.
    pub fn finger_down(&mut self) {
        self.stop();
        self.fingers = self.is_shown();
    }

    /// What the fingers do is for this text. They began on it, and it's still there.
    pub fn has_fingers(&self, core: &AppCore) -> bool {
        self.fingers && self.touched.is_some() && self.touched == Side::now(core)
    }

    /// A finger has let go of the page while it moved, so many pixels a second.
    pub fn throw(&mut self, x: f32, y: f32, now: Instant) {
        if self.fingers {
            self.glides = Some(((x, y), now));
        }
    }

    /// A finger or the mouse is down: it stays where it is.
    pub fn stop(&mut self) {
        self.glides = None;
    }

    /// The wheel or a touchpad. Returns whether there's a text to scroll. With Ctrl the wheel changes its size, as in other programs here.
    pub fn scrolled(&mut self, core: &mut AppCore, by: ScrollDelta) -> bool {
        if !self.is_shown() {
            return false;
        }
        self.stop();
        match by {
            ScrollDelta::Lines { y, .. } if core.mods.ctrl => {
                if y != 0.0 {
                    larger(core, y > 0.0);
                }
            }
            ScrollDelta::Lines { x, y } => {
                let (x, y) = turned(x, y, core.mods.shift);
                self.wheel(core, x, y);
            }
            ScrollDelta::Pixels { x, y } => self.pan(core, x, y),
        }
        true
    }

    /// Two fingers make the letters larger or smaller, a point at a time. Returns whether there's a text.
    pub fn pinched(&mut self, core: &mut AppCore, factor: f32) -> bool {
        if !self.is_shown() {
            return false;
        }
        self.spread *= factor.clamp(0.5, 2.0);
        while !(1.0 / PINCH..=PINCH).contains(&self.spread) {
            let more = self.spread > 1.0;
            self.spread *= if more { 1.0 / PINCH } else { PINCH };
            larger(core, more);
        }
        true
    }

    /// By so many pixels, from a touchpad or a finger.
    fn pan(&mut self, core: &mut AppCore, x: f32, y: f32) {
        let Some((_, _, place)) = &self.drawn else {
            return;
        };
        // Along with a scroll down, a finger always goes a little to the side.
        if x.abs() > y.abs() {
            self.sideways = (self.sideways - x).clamp(0.0, place.most_sideways).round();
        } else if y != 0.0 {
            let lines = -y / place.cell.height;
            self.by(core, lines);
        }
    }

    /// By so many notches of the wheel.
    fn wheel(&mut self, core: &mut AppCore, x: f32, y: f32) {
        let Some((_, frame, place)) = &self.drawn else {
            return;
        };
        let lines = wheel_lines().unwrap_or(page_of(frame, place));
        let (width, height) = (3.0 * place.cell.width, lines * place.cell.height);
        self.pan(core, x * width, y * height);
    }
}

/// How many lines there are in the window, apart from a few that stay when somebody goes on by a page.
fn page_of(frame: &Frame, place: &Place) -> f32 {
    let lines = match frame.lines.len() {
        // A Markdown page.
        0 => place.page.height() / place.cell.height,
        lines => lines as f32,
    };
    (lines - 3.0).max(1.0)
}

/// By so many notches. With Shift the wheel goes sideways, as in browsers and editors.
fn turned(x: f32, y: f32, shift: bool) -> (f32, f32) {
    if shift && x == 0.0 {
        (y, 0.0)
    } else {
        (x, y)
    }
}

fn job(clip_rect: Rect, mesh: Mesh) -> ClippedPrimitive {
    ClippedPrimitive {
        clip_rect,
        primitive: Primitive::Mesh(mesh),
    }
}

fn larger(core: &mut AppCore, more: bool) {
    let size = if more {
        Action::ZoomIn
    } else {
        Action::ZoomOut
    };
    core.handle(CoreEvent::MenuAction(size));
}

/// Draws the lines of a page.
struct Draws<'a> {
    font: &'a mut Opened,
    atlas: &'a mut Atlas,
    lines: &'a mut Lines,
    place: &'a Place,
    ink: &'a Ink,
    clip: Rect,
}

impl Draws<'_> {
    /// The number of a line, which ends two letters before the text.
    fn number(&mut self, mesh: &mut Mesh, n: usize, line: &Drawn) {
        let Some(number) = line.number else { return };
        let text = blaze_hud::hud::format_thousands(number);
        let cell = self.place.cell;
        let row = self
            .lines
            .get(&mut self.font.font, &text, Vec::new(), cell.px);
        let end = self.place.left - (2.0 * cell.width).round();
        let begin = (end - row.width).round();
        let colour = self.ink.numbers;
        // They stay while the text is scrolled sideways, so where that goes out of sight isn't where they do.
        let clip = std::mem::replace(&mut self.clip, self.place.page);
        self.letters(mesh, &row, (begin, self.place.top(n)), &|_| colour);
        self.clip = clip;
    }

    fn line(&mut self, mesh: &mut Mesh, n: usize, line: &Drawn) {
        let (place, ink) = (*self.place, self.ink);
        let (begin, top, cell) = (place.begin(), place.top(n), place.cell);
        let row = row(&mut self.font.font, self.lines, line, cell);
        let area = |from: f32, to: f32| {
            let (from, to) = (begin + from, begin + to);
            Rect::from_min_max(pos2(from.round(), top), pos2(to.round(), top + cell.height))
        };
        for (_, a, b) in row.each_part(&line.found) {
            mesh.add_colored_rect(area(a, b), ink.found);
        }
        // What's selected is the one that somebody looks for.
        let here = line.selected.is_some_and(|s| line.found.contains(&s));
        if let Some((from, to)) = line.selected {
            let colour = if here { ink.found_here } else { ink.selection };
            for (a, b) in row.parts(from, to) {
                mesh.add_colored_rect(area(a, b), colour);
            }
        }
        if line.selected_past {
            // A line break shows as a space.
            let end = row.width();
            mesh.add_colored_rect(area(end, end + cell.width), ink.selection);
        }
        let inside = |at: u32, from: u32, to: u32| (from..to).contains(&at);
        let page = theme_page(ink);
        let colour = |at: u32| {
            if here && line.selected.is_some_and(|(a, b)| inside(at, a, b)) {
                return ink.on_found;
            }
            let n = line.marks.partition_point(|(_, to, _)| *to <= at);
            if line.marks.get(n).is_some_and(|(from, ..)| *from <= at) {
                return ink.stand_in;
            }
            let n = line.spans.partition_point(|s| s.to <= at);
            match line.spans.get(n).filter(|s| s.from <= at) {
                Some(span) => over(page, span.colour),
                None => ink.foreground,
            }
        };
        match &row {
            Row::Whole(letters) => self.letters(mesh, letters, (begin, top), &colour),
            Row::Even { bytes, wide } => {
                let piece = PIECE as f32 * wide;
                let seen = |x: f32| ((x - begin) / piece).floor().max(0.0) as usize;
                let last = (*bytes as usize - 1) / PIECE;
                for n in seen(self.clip.left())..=seen(self.clip.right()).min(last) {
                    let from = n * PIECE;
                    let to = (from + PIECE).min(*bytes as usize);
                    let text = &line.text[from..to];
                    let styles = styles(line, from as u32, to as u32, cell.plain);
                    let letters = self.lines.get(&mut self.font.font, text, styles, cell.px);
                    let at = (begin + n as f32 * piece, top);
                    self.letters(mesh, &letters, at, &|b| colour(b + from as u32));
                }
            }
        }
        let underlined: Vec<_> = line.spans.iter().filter(|s| s.underlined).collect();
        let places: Vec<_> = underlined.iter().map(|s| (s.from, s.to)).collect();
        let under = (top + cell.baseline + 2.0 * cell.underline).round();
        for (n, a, b) in row.each_part(&places) {
            let mut line = area(a, b);
            (line.min.y, line.max.y) = (under, under + cell.underline);
            mesh.add_colored_rect(line, over(page, underlined[n].colour));
        }
    }

    fn letters(
        &mut self,
        mesh: &mut Mesh,
        line: &Line,
        (x, top): (f32, f32),
        colour: &dyn Fn(u32) -> Color32,
    ) {
        let (x, baseline) = (x.round(), top + self.place.cell.baseline);
        // Letters can stand out on either side of their own room.
        let more = self.place.cell.px * 2.0;
        for glyph in &line.glyphs {
            let at = x + glyph.x as f32;
            if at < self.clip.left() - more && self.clip.left() > self.place.page.left()
                || at < self.place.page.left() - more
                || at > self.clip.right() + more
            {
                continue;
            }
            let Some(slot) = self.atlas.letter(self.font, glyph.key) else {
                continue;
            };
            let min = pos2(
                at + slot.left as f32,
                baseline + glyph.y as f32 - slot.top as f32,
            );
            let area = Rect::from_min_size(min, vec2(slot.width, slot.height));
            let colour = if slot.own {
                Color32::WHITE
            } else {
                colour(glyph.at)
            };
            mesh.add_rect_with_uv(area, slot.uv, colour);
        }
    }
}

fn theme_page(ink: &Ink) -> u32 {
    let [r, g, b, _] = ink.background.to_array();
    u32::from_be_bytes([r, g, b, 255])
}

/// The bold and italic parts between two bytes of a line, counted from the first one. None in a `plain` font, which has no such letters.
fn styles(line: &Drawn, from: u32, to: u32, plain: bool) -> Vec<Styled> {
    let here = (line.spans.iter()).filter(|s| !plain && (s.bold || s.italic));
    here.filter(|s| s.from < to && s.to > from)
        .map(|s| Styled {
            from: s.from.max(from) - from,
            to: s.to.min(to) - from,
            bold: s.bold,
            italic: s.italic,
        })
        .collect()
}

fn row(font: &mut TextFont, lines: &mut Lines, line: &Drawn, cell: Cell) -> Row {
    let text = &line.text;
    if text.len() > 2 * PIECE && text.is_ascii() {
        return Row::Even {
            bytes: text.len() as u32,
            wide: cell.width,
        };
    }
    let styles = styles(line, 0, text.len() as u32, cell.plain);
    Row::Whole(lines.get(font, text, styles, cell.px))
}

/// How quickly a second click has to come, and how near.
#[cfg(windows)]
fn double_click() -> (Duration, f32) {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDOUBLECLK};
    // SAFETY: both only read a setting.
    let (time, near) = unsafe { (GetDoubleClickTime(), GetSystemMetrics(SM_CXDOUBLECLK)) };
    (Duration::from_millis(time.into()), near.max(2) as f32)
}

#[cfg(not(windows))]
fn double_click() -> (Duration, f32) {
    (Duration::from_millis(400), 5.0)
}

/// How many lines a notch of the wheel goes. `None`: a whole page, as somebody can set it in Windows.
#[cfg(windows)]
fn wheel_lines() -> Option<f32> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut lines = 3u32;
    // SAFETY: it writes one u32, which lives until it's back.
    let got = unsafe {
        SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some(std::ptr::from_mut(&mut lines).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    match lines {
        _ if got.is_err() => Some(3.0),
        u32::MAX => None,
        n => Some(n as f32),
    }
}

#[cfg(not(windows))]
fn wheel_lines() -> Option<f32> {
    Some(3.0)
}

fn make_target(
    device: &wgpu::Device,
    (width, height): (u32, u32),
) -> (wgpu::Texture, wgpu::TextureView) {
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("text-page-target"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    (target, view)
}

#[cfg(test)]
#[path = "text_page/tests.rs"]
mod tests;
