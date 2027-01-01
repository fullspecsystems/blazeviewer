//! The page of a text file on Windows and Linux (task #173); the Mac's is `TextFile.swift`.
//!
//! The core says which lines are on the screen, where they wrap and what's selected. This places their letters, draws the page into a
//! texture of its own, and tells the core where the mouse is in the text. The renderer puts the texture under every other layer, so
//! that messages and panels are over the text as they're over a photo.

pub mod atlas;
pub mod find;
mod place;
mod window;

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use blaze_app_core::action::Action;
use blaze_app_core::app_core_impl::text_file::MEASURE;
use blaze_app_core::contract::{CoreEvent, ScrollDelta};
use blaze_app_core::text_file::theme;
use blaze_app_core::text_file::view::{Drawn, Frame};
use blaze_app_core::AppCore;
use blaze_hud::text_lines::{Line, Styled, TextFont};
use egui::epaint::{ClippedPrimitive, Mesh, Primitive};
use egui::{pos2, vec2, Color32, Rect, TextureId};
use egui_wgpu::wgpu;

use atlas::Atlas;
use place::{point, Cell, Place, Row, Set};

/// The same as the panels' target: premultiplied, stored as sRGB.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const ATLAS: TextureId = TextureId::Managed(0);
/// A longer line of plain letters is placed in pieces of this many, and only those in sight.
const PIECE: usize = 256;
/// Lines whose letters stay placed.
const KEEP: usize = 2000;
/// While the mouse selects above or below the text, it goes on this often.
const STEP: Duration = Duration::from_millis(33);
/// Seconds in which a thrown text loses most of its speed.
const GLIDE: f32 = 0.325;
/// Fingers that go apart by this much make the letters a point larger.
const PINCH: f32 = 1.08;

/// What has to be the same for the page to stay as it's drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    seq: u64,
    page: Rect,
    scale: f32,
    dark: bool,
    sideways: f32,
    hot: bool,
    font: u32,
    size: (u32, u32),
}

/// A font is looked for on a thread of its own.
#[derive(Default)]
struct Fonts {
    now: Option<TextFont>,
    /// The name that somebody chose, once it has been looked for.
    of: Option<String>,
    coming: Option<(String, Receiver<Option<TextFont>>)>,
    /// Another number for each font.
    times: u32,
}

impl Fonts {
    /// Returns whether there's an answer for this name.
    fn follow(&mut self, name: &str, wake: &Wake) -> bool {
        if let Some((of, coming)) = &self.coming {
            match coming.try_recv() {
                Err(TryRecvError::Empty) => {}
                got => {
                    self.now = got.ok().flatten();
                    self.times += 1;
                    self.of = Some(of.clone());
                    self.coming = None;
                }
            }
        }
        if self.of.as_deref() == Some(name) {
            return true;
        }
        if self.coming.is_none() {
            let (give, take) = std::sync::mpsc::channel();
            let (family, wake) = (name.to_string(), wake.clone());
            let started = std::thread::Builder::new()
                .name("text-font".into())
                .spawn(move || {
                    let _ = give.send(TextFont::open(&family));
                    wake();
                });
            if started.is_ok() {
                self.coming = Some((name.to_string(), take));
            }
        }
        false
    }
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
        let placed = Placed {
            row: row.clone(),
            text: text.to_string(),
            used: self.times,
        };
        self.all.insert(key, placed);
        row
    }

    fn tidy(&mut self) {
        if self.all.len() > KEEP {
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
    atlas: Atlas,
    renderer: egui_wgpu::Renderer,
    target: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
    /// The page as it's drawn now, for the mouse. `None`: no text file is on the screen.
    drawn: Option<(Seen, Frame, Place)>,
    sideways: f32,
    held: Option<Held>,
    /// The mouse is on the scroll bar.
    hot: bool,
    /// The last press: when, where, and which one of a double or triple click it was.
    clicked: Option<(Instant, (f32, f32), u32)>,
    /// Thrown with a finger: pixels a second, as of this moment.
    glides: Option<((f32, f32), Instant)>,
    /// How far two fingers have gone apart since the last change of size.
    spread: f32,
    said: Option<(&'static str, &'static str)>,
}

/// What [`TextPage::follow`] has done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Followed {
    /// A text's page is there, and belongs on the screen.
    pub shown: bool,
    /// It was drawn anew, or has come or gone.
    pub changed: bool,
}

/// The window, as the page needs it.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    pub size: (u32, u32),
    pub scale: f32,
    /// What the toolbar, the menu bar and Browse take.
    pub insets: blaze_render::Insets,
}

impl TextPage {
    pub fn new(device: &wgpu::Device, wake: Wake) -> Self {
        let (target, view) = make_target(device, (1, 1));
        TextPage {
            wake,
            fonts: Fonts::default(),
            lines: Lines::default(),
            atlas: Atlas::new(true),
            renderer: egui_wgpu::Renderer::new(device, FORMAT, None, 1, false),
            target,
            view,
            size: (1, 1),
            drawn: None,
            sideways: 0.0,
            held: None,
            hot: false,
            clicked: None,
            glides: None,
            spread: 1.0,
            said: None,
        }
    }

    /// The texture that the page is drawn into.
    pub fn target(&self) -> &wgpu::Texture {
        &self.target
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
            (self.held, self.hot, self.sideways) = (None, false, 0.0);
            (self.glides, self.spread) = (None, 1.0);
            return Followed {
                shown: false,
                changed: was,
            };
        }
        let name = core.settings.text_font.clone();
        self.fonts.follow(&name, &self.wake);
        let page = Rect::from_min_max(
            pos2(window.insets.left as f32, window.insets.top as f32),
            pos2(
                window.size.0 as f32 - window.insets.right as f32,
                window.size.1 as f32 - window.insets.bottom as f32,
            ),
        );
        let px = core.settings.text_size * window.scale;
        let ligatures = core.settings.text_ligatures;
        let of = (self.fonts.times, px.to_bits(), ligatures);
        if self.lines.of != Some(of) {
            self.lines = Lines {
                of: Some(of),
                ..Lines::default()
            };
        }
        let cell = self
            .fonts
            .now
            .as_mut()
            .map(|font| Cell::new(px, font.sizes(px)));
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
        let seen = Seen {
            seq: core.text_seq(),
            page,
            scale: window.scale,
            dark: core.hud_dark,
            sideways: self.sideways,
            hot: self.hot || matches!(self.held, Some(Held::Thumb(_))),
            font: self.fonts.times,
            size: window.size,
        };
        if self.drawn.as_ref().is_some_and(|d| d.0 == seen) {
            return Followed {
                shown: true,
                changed: false,
            };
        }
        // Without a text there's nothing to scroll.
        let frame = core.text_frame().unwrap_or(Frame {
            thumb: (0.0, 1.0),
            ..Frame::default()
        });
        self.said = if self.fonts.of.is_some() && self.fonts.now.is_none() {
            Some((
                "There's no font for this text",
                "Install a font with letters of equal width, such as DejaVu Sans Mono.",
            ))
        } else {
            core.text_trouble().filter(|_| frame.lines.is_empty())
        };
        let set = Set {
            margin: core.text_margin(),
            measure: if core.text_is_set() { MEASURE } else { 0 },
            widest: frame.widest,
        };
        let cell = cell.unwrap_or(Cell {
            px,
            width: px * 0.6,
            height: px * 1.5,
            baseline: px,
            underline: 1.0,
        });
        let place = Place::new(page, window.scale, cell, set, frame.off, self.sideways);
        self.sideways = place.sideways;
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
        self.drawn = Some((seen, frame, place));
        Followed {
            shown: true,
            changed: true,
        }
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
        if size != self.size {
            (self.target, self.view) = make_target(device, size);
            self.size = size;
        }
        if self.atlas.is_dark() != dark {
            self.atlas = Atlas::new(dark);
        }
        let mut jobs = self.paint(frame, place, &theme::page(dark), hot);
        if self.atlas.is_full() {
            // Letters of other sizes and files have filled it. Those of this page alone have room.
            self.atlas = Atlas::new(dark);
            jobs = self.paint(frame, place, &theme::page(dark), hot);
        }
        self.lines.tidy();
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
        let (mut paper, mut text, mut bar) = (mesh(), mesh(), mesh());
        paper.add_colored_rect(place.page, ink.background);
        let mut clip = place.page;
        if place.sideways > 0.0 {
            // Scrolled to the left, the text goes under the line numbers.
            clip.min.x = place.left - (4.0 * place.scale).round();
        }
        if let Some(font) = self.fonts.now.as_mut() {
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
        let job = |clip_rect, mesh| ClippedPrimitive {
            clip_rect,
            primitive: Primitive::Mesh(mesh),
        };
        // egui stops the program when there's nothing in a mesh.
        [(place.page, paper), (clip, text), (place.page, bar)]
            .into_iter()
            .filter(|(_, mesh)| !mesh.is_empty())
            .map(|(clip, mesh)| job(clip, mesh))
            .collect()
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
        let row = row(self.fonts.now.as_mut()?, &mut self.lines, &line, cell);
        Some((line, row.place_at(x - begin)))
    }

    /// A press of the left button. Returns whether it was on the page.
    pub fn press(&mut self, core: &mut AppCore, x: f64, y: f64, shift: bool, now: Instant) -> bool {
        if !self.has(x, y) {
            return false;
        }
        self.stop();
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
                let lines = (frame.lines.len() as f32 - 3.0).max(1.0);
                core.text_scroll(if at.1 < thumb.top() { -lines } else { lines });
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
        if let Some((line, byte)) = self.letter_at(at.0, at.1) {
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
            None => false,
            Some(Held::Thumb(below)) => {
                let below = *below;
                if let Some((_, frame, place)) = &self.drawn {
                    core.text_scroll_to(place.part_at(frame, at.1 - below));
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
        if let Some((line, byte)) = self.letter_at(at.0, at.1) {
            core.text_drag(&line, byte);
        }
    }

    /// The button is up again, or the window has lost the mouse. Returns whether the page had it.
    pub fn release(&mut self) -> bool {
        self.held.take().is_some()
    }

    /// The mouse has left the window.
    pub fn left(&mut self) {
        self.hot = false;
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
            return None;
        };
        if now < next {
            return Some(next);
        }
        let lines = self.drawn.as_ref().and_then(|d| d.2.goes_on(at.1))?;
        core.text_scroll(lines);
        self.select_to(core, at);
        let next = now + STEP;
        self.held = Some(Held::Selects(at, Some(next)));
        Some(next)
    }

    /// A finger has let go of the page while it moved, so many pixels a second.
    pub fn throw(&mut self, x: f32, y: f32, now: Instant) {
        self.glides = Some(((x, y), now));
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
            ScrollDelta::Lines { x, y } => self.wheel(core, x, y),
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
            core.text_scroll(-y / place.cell.height);
        }
    }

    /// By so many notches of the wheel.
    fn wheel(&mut self, core: &mut AppCore, x: f32, y: f32) {
        let Some((_, frame, place)) = &self.drawn else {
            return;
        };
        let lines = wheel_lines().unwrap_or((frame.lines.len() as f32 - 3.0).max(1.0));
        let (width, height) = (3.0 * place.cell.width, lines * place.cell.height);
        self.pan(core, x * width, y * height);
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
    font: &'a mut TextFont,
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
        let row = self.lines.get(self.font, &text, Vec::new(), cell.px);
        let end = self.place.left - (2.0 * cell.width).round();
        let begin = (end - row.width).round();
        let colour = self.ink.numbers;
        self.letters(mesh, &row, (begin, self.place.top(n)), &|_| colour);
    }

    fn line(&mut self, mesh: &mut Mesh, n: usize, line: &Drawn) {
        let (place, ink) = (*self.place, self.ink);
        let (begin, top, cell) = (place.begin(), place.top(n), place.cell);
        let row = row(self.font, self.lines, line, cell);
        let area = |from: f32, to: f32| {
            let (from, to) = (begin + from, begin + to);
            Rect::from_min_max(pos2(from.round(), top), pos2(to.round(), top + cell.height))
        };
        for (from, to) in &line.found {
            for (a, b) in row.parts(*from, *to) {
                mesh.add_colored_rect(area(a, b), ink.found);
            }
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
            if line.marks.iter().any(|(a, b, _)| inside(at, *a, *b)) {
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
                    let styles = styles(line, from as u32, to as u32);
                    let letters = self.lines.get(self.font, text, styles, cell.px);
                    let at = (begin + n as f32 * piece, top);
                    self.letters(mesh, &letters, at, &|b| colour(b + from as u32));
                }
            }
        }
        for span in line.spans.iter().filter(|s| s.underlined) {
            let under = (top + cell.baseline + 2.0 * cell.underline).round();
            for (a, b) in row.parts(span.from, span.to) {
                let mut line = area(a, b);
                (line.min.y, line.max.y) = (under, under + cell.underline);
                mesh.add_colored_rect(line, over(page, span.colour));
            }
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

/// The bold and italic parts between two bytes of a line, counted from the first one.
fn styles(line: &Drawn, from: u32, to: u32) -> Vec<Styled> {
    let here = line.spans.iter().filter(|s| s.bold || s.italic);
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
    let styles = styles(line, 0, text.len() as u32);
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
