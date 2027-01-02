//! The **egui rich-panel overlay** for the winit shell (task #54 Phase 4).
//!
//! The viewer's ephemeral HUD (toasts, the `i` line, hints, scan chip) stays a CPU
//! quad, but the *rich* panels — Help, the Inspector (Details/Text/Describe), and the
//! folder tree — move to a real retained-mode UI so they can scroll, select, copy, and
//! render Markdown, matching the native SwiftUI panels on macOS. On Windows/winit there
//! is no native toolkit, so egui is that presenter (it already powers the dialog chrome
//! via [`blaze_ui`]).
//!
//! Unlike the dialog window ([`crate::dialog`]) — which owns its own wgpu
//! device/surface — this overlay **shares the main renderer's device/queue** and draws
//! into an offscreen `Rgba8UnormSrgb` texture. `blaze-render` draws that texture into its
//! UI layer above the CPU overlays, and the present pass composites the layer over the
//! picture ([`Renderer::set_egui_overlay`](blaze_render::Renderer::set_egui_overlay)): at
//! SDR white on an HDR surface, with the picture under it held to SDR white, and after the
//! tone map on an SDR one. So the panels read the same over any content and cost nothing
//! per nav frame (the texture is retained; egui only re-renders on a real change).

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_wgpu::wgpu;
use winit::window::Window;

use crate::text_page::access::{Asked, Spoken};

/// The offscreen texture format egui renders into. sRGB-aware, so `egui-wgpu` uses its
/// linear-framebuffer path (premultiplied **linear** output, stored sRGB); `blaze-render`'s
/// egui pass then samples it through this same sRGB format — one decode, no double
/// conversion — and composites premultiplied into its linear UI layer.
const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// egui state + renderer for the main window's rich-panel overlay. Holds the shared
/// context, the winit input translator, an `egui-wgpu` renderer targeting the offscreen
/// texture, and that texture. All GPU work uses the *main renderer's* device/queue,
/// passed in per call.
pub struct EguiOverlay {
    ctx: egui::Context,
    state: egui_winit::State,
    /// What Narrator, NVDA and Orca read of the panels (task #416). Nothing is built until one asks.
    access: Option<crate::access::Access>,
    renderer: egui_wgpu::Renderer,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    size: (u32, u32),
    dark: bool,
    shaped: crate::shaped_text::ShapedText,
    /// When egui next wants a *timed* repaint (an animation in flight) — folded into the
    /// event loop's wake `min`, exactly like the dialog's `repaint_at`.
    next_repaint: Option<Instant>,
    /// egui's desired cursor from the last rendered frame (pointer-hand over a tab/button,
    /// resize over a handle, text over selectable text, …). The shell reads this to be the
    /// **single** cursor writer — it composes egui's want with the core's photo cursor and the
    /// live pointer geometry each frame, instead of egui and the core fighting over the window
    /// cursor (which caused the resize-handle flicker crossing in from the photo).
    cursor: egui::CursorIcon,
}

impl EguiOverlay {
    /// Build the overlay for `window`, sharing the main renderer's `device`. `w`/`h` are
    /// the surface's physical pixel size; the offscreen texture tracks it.
    pub fn new(
        window: &Arc<Window>,
        device: &wgpu::Device,
        dark: bool,
        w: u32,
        h: u32,
        access: Option<crate::access::Access>,
    ) -> Self {
        let ctx = egui::Context::default();
        // Lock egui to the OS-resolved theme (explicit, not `System`) so `blaze_ui`'s
        // palette isn't re-clobbered by egui's per-frame light/dark resolution.
        ctx.set_theme(if dark {
            egui::ThemePreference::Dark
        } else {
            egui::ThemePreference::Light
        });
        blaze_ui::install_fonts(&ctx);
        blaze_ui::apply_style(&ctx, dark);
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        );
        let renderer = egui_wgpu::Renderer::new(device, TARGET_FORMAT, None, 1, false);
        let (target, target_view) = make_target(device, w.max(1), h.max(1));
        Self {
            ctx,
            state,
            access,
            renderer,
            target,
            target_view,
            size: (w.max(1), h.max(1)),
            dark,
            shaped: Default::default(),
            next_repaint: None,
            cursor: egui::CursorIcon::Default,
        }
    }

    /// Feed a winit event to egui. Returns the response so the caller can gate
    /// fall-through (`consumed`) and honor `repaint` — **but the caller must still let
    /// key *releases* reach the core held-key tracker even when egui consumes them, or a
    /// swallowed KeyUp on a held nav key strands a blaze** (see the plan's input-routing).
    pub fn on_window_event(
        &mut self,
        window: &Window,
        event: &winit::event::WindowEvent,
    ) -> egui_winit::EventResponse {
        if let Some(access) = self.access.as_mut() {
            access.on_event(window, event);
        }
        // A sign typed with the left Ctrl and Alt looks like a command to egui, which drops it, and the Polish ones on A, C, X and V would
        // select, copy or cut. The AltGr key itself comes without the two.
        if let winit::event::WindowEvent::KeyboardInput { event: key, .. } = event {
            let held = self.state.egui_input().modifiers;
            let mods = blaze_app_core::contract::Modifiers {
                ctrl: held.ctrl,
                alt: held.alt,
                ..Default::default()
            };
            let printed = crate::blaze_key_winit::printed(key);
            let typed = key.text.as_deref().filter(|_| key.state.is_pressed());
            if let Some(typed) =
                typed.filter(|t| crate::search_keys::types_with_alt_gr(mods, Some(t), printed))
            {
                let typed = typed.to_string();
                self.give(egui::Event::Text(typed));
                return egui_winit::EventResponse {
                    consumed: true,
                    repaint: true,
                };
            }
        }
        self.state.on_window_event(window, event)
    }

    /// An event for the field that has the keys, in the next frame.
    pub fn give(&mut self, event: egui::Event) {
        self.state.egui_input_mut().events.push(event);
    }

    /// Use the clipboard already connected to this window's Wayland display.
    #[cfg(target_os = "linux")]
    pub fn set_clipboard_text(&mut self, text: String) {
        self.state.set_clipboard_text(text);
    }

    /// Whether a **physical** window point is over an egui panel/area, tested against the last
    /// frame's layout with the *live* position — so it's exact and lag-free (egui's own
    /// `is_pointer_over_area` uses its stored pointer, which only updates on the next render and
    /// caused the right-to-left edge flicker). Lets the shell flip cursor ownership the instant
    /// the pointer crosses the pane edge from the photo side, not a frame later.
    pub fn physical_point_over_area(&self, x: f64, y: f64) -> bool {
        point_over_area(&self.ctx, x, y)
    }

    /// Whether a menu, a tooltip or the like is there, over the panels. As [`physical_point_over_area`](Self::physical_point_over_area).
    pub fn is_over_popup(&self, x: f64, y: f64) -> bool {
        let ppp = self.ctx.pixels_per_point();
        let at = self
            .ctx
            .layer_id_at(egui::pos2(x as f32 / ppp, y as f32 / ppp));
        at.is_some_and(|id| id.order > egui::Order::Middle)
    }

    /// Whether a physical point of the window is on this panel, and nothing above it. As [`physical_point_over_area`](Self::physical_point_over_area).
    pub fn is_over(&self, panel: egui::Id, x: f64, y: f64) -> bool {
        let ppp = self.ctx.pixels_per_point();
        let at = egui::pos2(x as f32 / ppp, y as f32 / ppp);
        self.ctx.layer_id_at(at).is_some_and(|l| l.id == panel)
    }

    /// Whether a physical point of the window is on something that belongs to the viewer's file: its playback bar, the waveform's buttons, a book's arrows or the
    /// switch to a file's source. A click there is one on the viewer, and gives it the keys.
    pub fn is_over_the_files_own(&self, x: f64, y: f64) -> bool {
        let ppp = self.ctx.pixels_per_point();
        let at = egui::pos2(x as f32 / ppp, y as f32 / ppp);
        let own = [
            egui::Id::new("blaze_info_line"),
            crate::panels_ui::book_bar::area(),
            crate::panels_ui::sides::area(),
        ];
        let its = |id| own.contains(&id) || crate::panels_ui::waveform::buttons().contains(&id);
        self.ctx.layer_id_at(at).is_some_and(|l| its(l.id))
    }

    /// Where its menus, tooltips and other popups are, in physical pixels of the window: what's above the panels. The
    /// native Browse pane, a window of its own over the picture, leaves those places uncovered, or they'd be under it.
    #[cfg(windows)]
    pub fn popup_rects(&self) -> Vec<(i32, i32, i32, i32)> {
        let ppp = self.ctx.pixels_per_point();
        self.ctx.memory(|m| {
            let visible = m.areas().visible_layer_ids();
            m.layer_ids()
                .filter(|l| l.order > egui::Order::Middle && visible.contains(l))
                .filter_map(|l| m.area_rect(l.id))
                .filter(|r| r.is_positive())
                .map(|r| {
                    (
                        (r.min.x * ppp).floor() as i32,
                        (r.min.y * ppp).floor() as i32,
                        (r.max.x * ppp).ceil() as i32,
                        (r.max.y * ppp).ceil() as i32,
                    )
                })
                .collect()
        })
    }

    pub fn owns_mouse(
        &self,
        consumed: bool,
        pressed: bool,
        point: Option<(f64, f64)>,
        inset: u32,
    ) -> bool {
        overlay_owns_mouse(&self.ctx, consumed, pressed, point, inset)
    }

    /// Close an open popup (the path bar's overflow list, an export choice): `true` when one was
    /// open. The overlay gets no keyboard input, so Esc reaches the shell, which closes the popup
    /// with this rather than quitting the app under it.
    pub fn close_popup(&self) -> bool {
        let open = self.ctx.memory(|m| m.any_popup_open());
        if open {
            self.ctx.memory_mut(|m| m.close_popup());
        }
        close_right_click_menu(&self.ctx) || open
    }

    /// egui's desired cursor from the last rendered frame — the shell composes it with the
    /// core's photo cursor and the live pointer geometry to own the window cursor outright.
    pub fn desired_cursor(&self) -> egui::CursorIcon {
        self.cursor
    }

    /// The overlay context's pixels-per-point (physical / logical). The shell converts the
    /// winit **physical** pointer into egui **points** with this to hit-test the panels'
    /// reported (points) resize-zone rects in the same coordinate space egui laid them out.
    pub fn pixels_per_point(&self) -> f32 {
        self.ctx.pixels_per_point()
    }

    /// The offscreen texture the panels were rendered into — handed to
    /// `Renderer::set_egui_overlay` for compositing.
    pub fn target(&self) -> &wgpu::Texture {
        &self.target
    }

    /// The pending timed-repaint deadline (an in-flight egui animation), for the wake calc.
    /// No panel is shown any more: screen readers are told (task #427).
    pub fn nothing_shown(&mut self) {
        if let Some(access) = self.access.as_mut() {
            access.nothing_shown();
        }
    }

    /// A screen reader wants to know what's in the window.
    pub fn screen_reader_listens(&self) -> bool {
        self.access.as_ref().is_some_and(|a| a.listens())
    }

    /// What a screen reader has asked of the text on the screen since the last time.
    pub fn take_asked(&mut self) -> Vec<Asked> {
        self.access
            .as_mut()
            .map(|a| a.take_asked())
            .unwrap_or_default()
    }

    /// A screen reader asked for the panels or for something to be done in them: they're drawn at the next turn.
    pub fn screen_reader_waits(&self) -> bool {
        self.access.as_ref().is_some_and(|a| a.owes_frame())
    }

    pub fn repaint_at(&self) -> Option<Instant> {
        self.next_repaint
    }

    /// Re-resolve the theme (OS light/dark change). Cheap; the next `run` re-applies it.
    pub fn set_theme(&mut self, dark: bool) {
        if dark != self.dark {
            self.dark = dark;
            self.ctx.set_theme(if dark {
                egui::ThemePreference::Dark
            } else {
                egui::ThemePreference::Light
            });
        }
    }

    /// Recreate the offscreen texture on a surface resize. No-op if unchanged.
    pub fn resize(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == self.size {
            return;
        }
        let (target, target_view) = make_target(device, w, h);
        self.target = target;
        self.target_view = target_view;
        self.size = (w, h);
    }

    /// Run one egui frame — `build` lays out the panels into the context — and render the
    /// result into the offscreen texture (cleared transparent, so only the panels show).
    /// Updates the timed-repaint deadline. The caller then composites [`target`](Self::target).
    /// `text`: what a screen reader has of the text under the panels, and whether that has the keys.
    pub fn run(
        &mut self,
        window: &Window,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        text: Option<(&Spoken, bool)>,
        mut build: impl FnMut(&egui::Context),
    ) {
        blaze_ui::apply_style(&self.ctx, self.dark);
        // Belt: lay out and render at the *same* size. `take_egui_input` reads
        // `window.inner_size()` live every frame (egui-winit 0.29), while `self.size` — the
        // target texture and the render viewport — only moves when the shell calls
        // [`resize`]. If those ever disagree, egui lays the panels out for the real window
        // but paints them into a differently-sized texture, which `blaze-render`'s 1:1
        // fullscreen-triangle compositor then stretches over the viewport (the ~10x,
        // aspect-distorted toolbar bug). Re-asserting the live size here makes that class of
        // desync unrepresentable regardless of which shell path drove the resize. No-ops when
        // already in sync, which is every normal frame.
        let live = window.inner_size();
        self.resize(device, live.width, live.height);
        let mut raw_input = frame_input(self.state.take_egui_input(window), window.has_focus());
        if let Some(access) = self.access.as_mut() {
            // The main window behind a question takes nothing from a screen reader either.
            let waits = crate::waits::any_open();
            access.before_frame(&self.ctx, &mut raw_input, waits, text.map(|t| t.0));
        }
        let mut full_output = self.ctx.run(raw_input, |ctx| {
            if let Some((text, _)) = text {
                text.add(ctx);
            }
            build(ctx);
        });
        self.shaped.apply(&self.ctx, &mut full_output);
        if let Some(access) = self.access.as_mut() {
            let in_text = text.filter(|(_, keys)| *keys).map(|(text, _)| text.id());
            access.after_frame(&mut full_output.platform_output, in_text);
        }
        // Capture egui's desired cursor for the shell's single-writer cursor resolve (the
        // shell overrides the window cursor authoritatively each frame, after this).
        self.cursor = full_output.platform_output.cursor_icon;
        self.state
            .handle_platform_output(window, full_output.platform_output);

        let repaint_delay = full_output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::MAX);
        self.next_repaint = if repaint_delay.is_zero() {
            Some(Instant::now())
        } else if repaint_delay < Duration::MAX {
            Some(Instant::now() + repaint_delay)
        } else {
            None
        };

        let paint_jobs = self
            .ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        let desc = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.size.0, self.size.1],
            pixels_per_point: full_output.pixels_per_point,
        };
        for (id, delta) in &full_output.textures_delta.set {
            self.renderer.update_texture(device, queue, *id, delta);
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("egui-overlay"),
        });
        let cmd_bufs =
            self.renderer
                .update_buffers(device, queue, &mut encoder, &paint_jobs, &desc);
        {
            let mut rpass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui-overlay-to-texture"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.target_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            // Transparent so only the panels composite over the photo.
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                })
                .forget_lifetime();
            self.renderer.render(&mut rpass, &paint_jobs, &desc);
        }
        queue.submit(
            cmd_bufs
                .into_iter()
                .chain(std::iter::once(encoder.finish())),
        );
        for id in &full_output.textures_delta.free {
            self.renderer.free_texture(id);
        }
    }
}

/// Create the offscreen render target (+ a default view) egui paints into.
fn make_target(device: &wgpu::Device, w: u32, h: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("egui-overlay-target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TARGET_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    (target, view)
}

/// A right-click menu isn't among egui's popups. It closes by itself when egui hears of Esc, which it doesn't here, and so Esc quit Blaze with a menu open (Linux,
/// 2026-12-30). `true`: there was one on screen.
fn close_right_click_menu(ctx: &egui::Context) -> bool {
    let id = egui::Id::new("__egui::context_menu"); // egui's own name for it, which it doesn't export; the test below notices another one
    let mut menu = egui::menu::BarState::load(ctx, id);
    if menu.is_none() {
        return false;
    }
    **menu = None;
    menu.store(ctx, id);
    // What it was about may be gone from the screen, and the menu with it. Then nobody has seen one.
    ctx.memory(|m| {
        let visible = m.areas().visible_layer_ids();
        let front = |l: &egui::LayerId| l.order == egui::Order::Foreground;
        visible.iter().any(front)
    })
}

fn point_over_area(ctx: &egui::Context, x: f64, y: f64) -> bool {
    let ppp = ctx.pixels_per_point();
    let pos = egui::pos2(x as f32 / ppp, y as f32 / ppp);
    ctx.layer_id_at(pos)
        .is_some_and(|id| id.order != egui::Order::Background)
}

/// egui-winit starts unfocused and learns focus only from `WindowEvent::Focused`, which can
/// arrive before this overlay exists. Read it from the window every frame instead: the movie
/// bar's hold and its track pickers both check `i.focused`, and stayed false forever.
pub(crate) fn frame_input(mut input: egui::RawInput, window_focused: bool) -> egui::RawInput {
    input.focused = window_focused;
    input
}

/// A move and press can reach winit before egui gets another frame.
/// Keep egui's capture decision, and supplement it only for a new press.
/// Docked bars use the background layer, so check their physical inset too.
fn overlay_owns_mouse(
    ctx: &egui::Context,
    consumed: bool,
    pressed: bool,
    point: Option<(f64, f64)>,
    inset: u32,
) -> bool {
    consumed
        || (pressed
            && point.is_some_and(|(x, y)| y < f64::from(inset) || point_over_area(ctx, x, y)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Esc closes a right-click menu, once, and has nothing to close without one.
    #[test]
    fn esc_closes_a_right_click_menu() {
        let ctx = egui::Context::default();
        let shown = std::cell::Cell::new(false);
        let frame = |events: Vec<egui::Event>| {
            shown.set(false);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 300.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let all = ui.max_rect();
                    let row = ui.interact(all, ui.id().with("row"), egui::Sense::click());
                    row.context_menu(|ui| {
                        shown.set(true);
                        let _ = ui.button("Delete");
                    });
                });
            });
        };
        frame(Vec::new());
        assert!(!close_right_click_menu(&ctx), "there's none");
        let at = egui::pos2(100.0, 100.0);
        frame(vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: Default::default(),
            }]);
        }
        frame(Vec::new());
        assert!(shown.get(), "the menu is open");
        assert!(close_right_click_menu(&ctx));
        frame(Vec::new());
        assert!(!shown.get(), "and now it isn't");
        assert!(
            !close_right_click_menu(&ctx),
            "so the next Esc is for Blaze"
        );
    }

    #[test]
    fn batched_panel_presses_use_live_coordinates_before_the_next_frame() {
        for scale in [1.0_f32, 1.25, 2.0] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(scale);
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900., 600.),
                    )),
                    events: vec![egui::Event::PointerMoved(egui::pos2(500., 400.))],
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    egui::TopBottomPanel::top("toolbar")
                        .exact_height(44.)
                        .show(ctx, |_| {});
                    egui::Window::new("Thumbnails")
                        .fixed_pos(egui::pos2(10., 60.))
                        .fixed_size(egui::vec2(200., 300.))
                        .show(ctx, |ui| {
                            ui.label("Folder / Subfolder");
                        });
                    egui::Area::new(egui::Id::new("menu"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(egui::pos2(300., 60.))
                        .show(ctx, |ui| {
                            ui.set_min_size(egui::vec2(100., 100.));
                        });
                });
            }
            // No egui render between the winit move and button down.
            assert!(!ctx.wants_pointer_input());
            let point = |x: f32, y: f32| Some(((x * scale) as f64, (y * scale) as f64));
            let eats = |pressed, consumed, pt| {
                overlay_owns_mouse(&ctx, consumed, pressed, pt, (44. * scale) as u32)
            };
            assert!(eats(true, false, point(50., 100.)), "path bar at {scale}");
            assert!(eats(true, false, point(500., 20.)), "toolbar");
            assert!(eats(true, false, point(330., 90.)), "menu");
            assert!(!eats(true, false, point(500., 400.)), "canvas");
            assert!(!eats(true, false, None), "pointer outside window");
            assert!(
                eats(true, true, point(500., 400.)),
                "egui capture still wins"
            );
            assert!(
                !eats(false, false, point(50., 100.)),
                "never swallow a canvas drag or release"
            );
        }
    }
}
