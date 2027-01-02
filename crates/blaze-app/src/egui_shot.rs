//! Hidden dev command (`--egui-shot [out.png]`): render the egui rich panels (Help /
//! Inspector / folder tree) **headlessly** to a PNG, composited over a gray gradient the
//! way they sit over a photo — the egui-overlay equivalent of `--hud-gallery`. Lets the
//! panels be previewed and iterated without the event loop or a live window (screen
//! capture is unreliable on HDR / borderless-Metal surfaces). Dev-only; never a user path.
//!
//! The readback is faithful to the real pipeline: egui renders premultiplied into an
//! `Rgba8UnormSrgb` texture (the exact format [`crate::egui_overlay`] uses), and the
//! software composite here linearizes, blends premultiplied-over the background, and
//! re-encodes sRGB — mirroring `blaze-render`'s `fs_egui` pass + tone-map, so what the PNG
//! shows is what the app composites.

use std::path::Path;

use blaze_app_core::fs_tree;
use blaze_app_core::panels::{
    DescribeBody, DescribePanel, DetailRow, DetailsPanel, HelpPanel, HelpSection,
    InspectorSnapshot, TextBody, TextPanel,
};
use blaze_app_core::InspectorTab;
use egui_wgpu::wgpu;
use resvg::tiny_skia;

use crate::panels_ui::{self, InspectorFrame, PanelFrame, TreeFrame};

/// Render the panels to `out` as a PNG. `dark` picks the theme; `tab` the Inspector tab.
/// `welcome` renders the empty-state welcome screen alone instead of the full panel set.
pub fn write_shot(out: &Path, dark: bool, tab: InspectorTab, welcome: bool) -> Result<(), String> {
    pollster::block_on(run(out, dark, tab, welcome))
}

/// Render a **Settings** tab's card stack to `out` as a PNG (`--settings-shot`) — the
/// Settings equivalent of [`write_shot`], for previewing the dialog's cards headlessly
/// (screen capture is unreliable on this host). `appearance` picks the Appearance tab over
/// General. The page fills its own opaque background (`Palette::page` via a `CentralPanel`),
/// so — unlike the panel shot — there's nothing to composite: the readback is written straight.
pub fn write_settings_shot(out: &Path, dark: bool, tab: &str) -> Result<(), String> {
    pollster::block_on(run_settings(out, dark, tab))
}

/// The Thumbnails path bar (task #185) for `--settings-shot --tab=pathbar`: the component as
/// the panel draws it, at the pane's narrowest and a roomy width, over a drive path, a network
/// share and a PDF from an archive, the last with its overflow list open.
fn path_bar_shot_body(ui: &mut egui::Ui, dark: bool) {
    use blaze_ui::breadcrumb::{breadcrumb, Step, HEIGHT};
    use blaze_ui::icon::Icon;
    let p = blaze_ui::Palette::new(dark);
    let step = |label, icon, opens| Step {
        label,
        icon,
        opens,
        id: egui::Id::new(label),
    };
    let drive = [
        step("D:", Icon::Folder, false),
        step("Media", Icon::Folder, true),
        step("Pictures", Icon::Folder, true),
        step("2019-2020", Icon::Folder, true),
        step("Banff in the snow", Icon::FolderOpen, false),
    ];
    let share = [
        step(r"\\server\Media", Icon::Folder, false),
        step("Movies", Icon::Folder, true),
        step("Stills", Icon::FolderOpen, false),
    ];
    let document = [
        step("D:", Icon::Folder, false),
        step("Scans", Icon::Folder, true),
        step("set.zip", Icon::Archive, true),
        step("docs", Icon::Folder, true),
        step(
            "A rather long report name, 2024 edition.pdf",
            Icon::File,
            false,
        ),
    ];
    ui.add_space(16.0);
    for (n, (width, steps, keep, open)) in [
        (212.0, &drive[..], false, false),
        (420.0, &drive[..], false, false),
        (300.0, &share[..], false, false),
        (260.0, &document[..], true, true),
    ]
    .into_iter()
    .enumerate()
    {
        ui.push_id(n, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(width, HEIGHT), egui::Sense::hover());
                ui.painter().rect_filled(rect, 8.0, p.card);
                if open {
                    // The list's id is the bar's path (see `breadcrumb`).
                    let context = steps
                        .iter()
                        .fold(egui::Id::new("crumbs"), |id, s| id.with(s.id));
                    let popup = ui.id().with(("crumbs_overflow_list", context));
                    ui.memory_mut(|m| m.open_popup(popup));
                }
                let _ = breadcrumb(ui, &p, rect.shrink2(egui::vec2(8.0, 0.0)), steps, keep);
            });
        });
        ui.add_space(if open { 120.0 } else { 12.0 });
    }
}

async fn run_settings(out: &Path, dark: bool, tab: &str) -> Result<(), String> {
    // `PB_SHOT_PPP` previews another display scale, as for `--egui-shot`.
    let ppp = std::env::var("PB_SHOT_PPP")
        .ok()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| *v > 0.0)
        .unwrap_or(2.0);
    // 560pt wide = the real Settings window; tall enough that the General tab lays out
    // without scrolling (cropped afterward). `PB_SHOT_H` raises the canvas for a tab that
    // runs longer than that — Quick Sort's sixteen two-line slot rows push its footer well
    // past the default, and a preview that cannot reach the bottom of the page cannot
    // review it.
    let h = std::env::var("PB_SHOT_H")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(2600)
        .clamp(600, 16384);
    // A small question is drawn at its own window's size (`--tab=dialog-lose-selection`).
    let dialog = crate::dialog::dialog_shot(tab);
    let (w, h) = match dialog {
        Some((dw, dh, _)) => (
            (dw * f64::from(ppp)).round() as u32,
            (dh * f64::from(ppp)).round() as u32,
        ),
        // `PB_SHOT_W` (points) checks a narrower window than the default 560.
        None => {
            let pts = std::env::var("PB_SHOT_W")
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(560.0)
                .clamp(200.0, 4000.0);
            ((pts * ppp).round() as u32, h)
        }
    };

    let instance = wgpu::Instance::default();
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions::default())
        .await
        .ok_or("no wgpu adapter")?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor::default(), None)
        .await
        .map_err(|e| e.to_string())?;

    let ctx = egui::Context::default();
    ctx.set_theme(if dark {
        egui::ThemePreference::Dark
    } else {
        egui::ThemePreference::Light
    });
    blaze_ui::install_fonts(&ctx);
    blaze_ui::apply_style(&ctx, dark);
    ctx.set_pixels_per_point(ppp);
    let mut renderer =
        egui_wgpu::Renderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, None, 1, false);

    let page = blaze_ui::Palette::new(dark).page;
    let build = |ctx: &egui::Context| {
        if let Some((_, _, kind)) = dialog {
            crate::dialog::dialog_shot_body(ctx, kind);
            return;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(page))
            .show(ctx, |ui| {
                if tab == "pathbar" {
                    path_bar_shot_body(ui, dark);
                } else if tab == "selection" {
                    panels_ui::selection_shot(ctx, dark);
                } else if let Some(part) = tab.strip_prefix("toolbar-") {
                    let part = part.parse().unwrap_or(50.0);
                    crate::toolbar::toolbar_shot(ctx, dark, part / 100.0);
                } else {
                    crate::dialog::settings_shot_body(ui, dark, tab);
                }
            });
    };
    let size = egui::vec2(w as f32 / ppp, h as f32 / ppp);
    // `PB_SHOT_POINTER=40,37`: the pointer rests there, from the top right corner.
    let pointer = std::env::var("PB_SHOT_POINTER").ok().and_then(|v| {
        let (x, y) = v.split_once(',')?;
        Some(egui::pos2(size.x - x.parse::<f32>().ok()?, y.parse().ok()?))
    });
    let seconds = std::cell::Cell::new(0.0);
    let raw = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        time: pointer.map(|_| seconds.replace(seconds.get() + 1.0)),
        events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
        ..Default::default()
    };
    // Two warm-up frames settle the responsive card_row layout at the real width (the first
    // run reports a default screen_rect); the third is the one we read back.
    for _ in 0..if pointer.is_some() { 5 } else { 2 } {
        let warm = ctx.run(raw(), build);
        for (id, d) in &warm.textures_delta.set {
            renderer.update_texture(&device, &queue, *id, d);
        }
    }
    let mut full = ctx.run(raw(), build);
    crate::shaped_text::ShapedText::default().apply(&ctx, &mut full);
    let jobs = ctx.tessellate(full.shapes, full.pixels_per_point);
    let desc = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [w, h],
        pixels_per_point: ppp,
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("settings-shot"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    for (id, d) in &full.textures_delta.set {
        renderer.update_texture(&device, &queue, *id, d);
    }
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("settings-shot"),
    });
    let cmd = renderer.update_buffers(&device, &queue, &mut enc, &jobs, &desc);
    {
        let mut rp = enc
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("settings-shot"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // The CentralPanel fills the opaque page, so a transparent clear is fine.
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            })
            .forget_lifetime();
        renderer.render(&mut rp, &jobs, &desc);
    }

    let bpp = 4u32;
    let padded = (w * bpp).div_ceil(256) * 256;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("settings-shot-readback"),
        size: (padded * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        wgpu::ImageCopyTexture {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::ImageCopyBuffer {
            buffer: &readback,
            layout: wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(cmd.into_iter().chain(std::iter::once(enc.finish())));

    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::Maintain::Wait);
    rx.recv()
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:?}"))?;
    let data = slice.get_mapped_range();

    // Opaque page → the sRGB readback is the final image; just drop the row padding + force
    // alpha (any 1px transparent seam at the very edge reads as page).
    let mut px = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let si = (y * padded + x * bpp) as usize;
            let di = ((y * w + x) * 4) as usize;
            px[di] = data[si];
            px[di + 1] = data[si + 1];
            px[di + 2] = data[si + 2];
            px[di + 3] = 255;
        }
    }
    drop(data);
    readback.unmap();

    let size = tiny_skia::IntSize::from_wh(w, h).ok_or("invalid size")?;
    let pixmap = tiny_skia::Pixmap::from_vec(px, size).ok_or("could not build pixmap")?;
    let png = pixmap
        .encode_png()
        .map_err(|e| format!("PNG encode: {e}"))?;
    std::fs::write(out, png).map_err(|e| e.to_string())?;
    Ok(())
}

async fn run(out: &Path, dark: bool, tab: InspectorTab, welcome: bool) -> Result<(), String> {
    // Dev override so the panels can be previewed at a specific display scale (e.g. the WSL
    // physical 1.5 vs the default 2.0) — non-integer scales round glyph positions differently.
    let ppp = std::env::var("PB_SHOT_PPP")
        .ok()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| *v > 0.0)
        .unwrap_or(2.0);
    let (w, h) = (2400u32, 1400u32); // physical pixels

    // Headless device (the golden-test path).
    let instance = wgpu::Instance::default();
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions::default())
        .await
        .ok_or("no wgpu adapter")?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor::default(), None)
        .await
        .map_err(|e| e.to_string())?;

    // egui context + design system (same setup the overlay uses).
    let ctx = egui::Context::default();
    ctx.set_theme(if dark {
        egui::ThemePreference::Dark
    } else {
        egui::ThemePreference::Light
    });
    blaze_ui::install_fonts(&ctx);
    blaze_ui::apply_style(&ctx, dark);
    ctx.set_pixels_per_point(ppp);
    let mut renderer =
        egui_wgpu::Renderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, None, 1, false);

    // The picture is of the end of every fade, or the panels come out paler than they are.
    ctx.style_mut(|s| s.animation_time = 0.0);
    let mut frame = sample_frame(dark, tab, welcome);
    // The date going by (task #274) in the info line's place: `PB_SHOT_DATE="2019-08-04 14:05"`
    // (empty for a photo without a date), written as `PB_SHOT_DATE_STYLE` says: system (the
    // default), iso, month or day.
    if let Ok(stamp) = std::env::var("PB_SHOT_DATE") {
        use blaze_app_core::settings::PassingDate;
        let style = match std::env::var("PB_SHOT_DATE_STYLE").as_deref() {
            Ok("iso") => PassingDate::Iso,
            Ok("month") => PassingDate::MonthFirst,
            Ok("day") => PassingDate::DayFirst,
            _ => PassingDate::System,
        };
        let align = frame.info.take().map_or(Default::default(), |i| i.align);
        frame.date = Some(crate::passing::pill(
            &crate::passing::format(style),
            &stamp,
            align,
        ));
    }
    // A recording's waveform, zoomed in (task #326): `PB_SHOT_WAVEFORM=plain`, or `colored`. Nothing else is there.
    if let Ok(look) = std::env::var("PB_SHOT_WAVEFORM") {
        (frame.help, frame.inspector, frame.tree) = (None, None, None);
        (frame.scan, frame.play_hint) = (None, None);
        let colored = look == "colored";
        frame.waveform = Some(panels_ui::WaveformPanel::sample(dark, colored));
    }
    if std::env::var_os("PB_SHOT_DISC_NOTICE").is_some() {
        frame.scan = None;
        frame.disc_notice = Some((1, "This Blu-ray movie spans several clips."));
    }
    // Linux renders the in-client menu bar, so inset the top-anchored panels below it (the
    // shell does this live in `render_overlay_frame`).
    #[cfg(all(unix, not(target_os = "macos")))]
    let frame = PanelFrame {
        top_inset: panels_ui::MENU_BAR_H,
        ..frame
    };
    let mut actions = Vec::new();
    // Linux: also render the windowed menu bar (the egui stand-in for the native muda bar), so
    // `--egui-shot` previews it too. A sample MenuState exercises checks / enabled / the Undo label.
    #[cfg(all(unix, not(target_os = "macos")))]
    let menu_groups = {
        let keymap = crate::keymap::Keymap::load();
        let state = crate::contract::MenuState {
            info_basic: true,
            recursive: true,
            save_rotation_enabled: true,
            reveal_enabled: true,
            go_to_page_enabled: false,
            file_actions_enabled: true,
            compare_pin_enabled: true,
            undo: Some("Undo Rotate photo.jpg".to_string()),
            ..Default::default()
        };
        crate::menu::menu_bar_spec(
            &keymap,
            &state,
            [false, false],
            false,
            &Default::default(),
            &blaze_app_core::command_target::file_commands(
                &blaze_app_core::command_target::Facts {
                    file: true,
                    ..Default::default()
                },
            ),
            None,
        )
    };
    let raw = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(w as f32 / ppp, h as f32 / ppp),
        )),
        ..Default::default()
    };
    // egui is immediate-mode: the first frame lays out (Window sizes/positions settle);
    // render the second so anchored panels are placed. (The dialog window primes two
    // frames for the same reason.) The first frame also emits the font-atlas texture
    // delta, so its `textures_delta` must be applied — else egui's draws reference a
    // texture the renderer never got and render nothing.
    // Two warm-up frames: the first run reports a bogus default `screen_rect`, so the
    // anchored windows would cache a wrong size; a second settles them at the real size.
    // Dev override: `PB_SHOT_WARMUP=0` renders the *un-settled* first frame, reproducing what
    // the live overlay shows while a folder scan streams new tree rows in every frame (the
    // layout never settles). Default 2 (settled).
    let warmups: usize = std::env::var("PB_SHOT_WARMUP")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2);
    // Dev toggle: `PB_SHOT_LAG=1` reproduces the streaming-scan overflow — warm-up frames render
    // a *short* tree so the egui Window settles small, then the final frame's full tree overflows
    // that stale window rect (the exact condition a live scan creates as it appends rows).
    let warm_frame = std::env::var("PB_SHOT_LAG").is_ok().then(|| PanelFrame {
        help: None,
        inspector: None,
        export: None,
        tree: frame.tree.as_ref().map(|t| TreeFrame {
            rows: std::sync::Arc::new(t.rows.iter().take(4).cloned().collect()),
            parent_name: t.parent_name.clone(),
            archive: Vec::new(),
            tabs: t.tabs,
            book: t.book,
        }),
        info: None,
        date: None,
        scan: None,
        disc_notice: None,
        welcome: None,
        failure: None,
        text_trouble: None,
        text_find: None,
        sides: None,
        book: None,
        contents: None,
        sides_fade: 1.0,
        selected: false,
        selected_count: None,
        play_hint: None,
        waveform: None,
        notes: None,
        song: None,
        song_words: None,
        door: None,
        other: None,
        dark,
        panel_alpha: shot_alpha(dark),
        top_inset: frame.top_inset,
        left_inset: 0.0,
        tree_fade: 1.0,
        inspector_fade: 1.0,
        pane_width: frame.pane_width,
        inspector_width: frame.inspector_width,
    });
    for _ in 0..warmups {
        let warm_target = warm_frame.as_ref().unwrap_or(&frame);
        let warm = ctx.run(raw(), |ctx| {
            panels_ui::build(ctx, warm_target, &mut actions);
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                let mut nav = crate::menu::MenuNav::default();
                panels_ui::menu_bar(ctx, dark, 235, &menu_groups, &mut nav, &mut actions);
                if std::env::var("PB_SHOT_TREE_ONLY").is_err() {
                    if let Some(g) = menu_groups.get(4) {
                        panels_ui::menu_dropdown_preview(ctx, dark, 300.0, g);
                    }
                }
            }
        });
        for (id, d) in &warm.textures_delta.set {
            renderer.update_texture(&device, &queue, *id, d);
        }
    }
    let mut full = ctx.run(raw(), |ctx| {
        panels_ui::build(ctx, &frame, &mut actions);
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let mut nav = crate::menu::MenuNav::default();
            panels_ui::menu_bar(ctx, dark, 235, &menu_groups, &mut nav, &mut actions);
            // Preview the "Image" drop-down open so `--egui-shot` shows the row styling
            // (checks / disabled / shortcuts), which a closed bar can't. Skipped in
            // tree-only mode so it doesn't crowd the tree.
            if std::env::var("PB_SHOT_TREE_ONLY").is_err() {
                if let Some(g) = menu_groups.get(4) {
                    panels_ui::menu_dropdown_preview(ctx, dark, 300.0, g);
                }
            }
        }
    });
    crate::shaped_text::ShapedText::default().apply(&ctx, &mut full);
    let jobs = ctx.tessellate(full.shapes, full.pixels_per_point);
    let desc = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [w, h],
        pixels_per_point: ppp,
    };

    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("egui-shot"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    for (id, d) in &full.textures_delta.set {
        renderer.update_texture(&device, &queue, *id, d);
    }
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("egui-shot"),
    });
    let cmd = renderer.update_buffers(&device, &queue, &mut enc, &jobs, &desc);
    {
        let mut rp = enc
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui-shot"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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
        renderer.render(&mut rp, &jobs, &desc);
    }

    // Read the texture back (rows padded to 256 bytes).
    let bpp = 4u32;
    let padded = (w * bpp).div_ceil(256) * 256;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("egui-shot-readback"),
        size: (padded * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        wgpu::ImageCopyTexture {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::ImageCopyBuffer {
            buffer: &readback,
            layout: wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(cmd.into_iter().chain(std::iter::once(enc.finish())));

    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::Maintain::Wait);
    rx.recv()
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:?}"))?;
    let data = slice.get_mapped_range();

    // Composite premultiplied-over a diagonal gray gradient, in linear light (the
    // pipeline: sRGB-decode → blend → sRGB-encode). Opaque output → premultiplied ==
    // straight, which is what tiny_skia's Pixmap wants. `PB_SHOT_BACKDROP=255` puts them over
    // plain white instead, the worst case for the dark theme (0 is the light theme's).
    let backdrop: Option<u8> = std::env::var("PB_SHOT_BACKDROP")
        .ok()
        .and_then(|v| v.parse().ok());
    let mut px = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let si = (y * padded + x * bpp) as usize;
            let (pr, pg, pb, pa) = (
                srgb_to_lin(data[si]),
                srgb_to_lin(data[si + 1]),
                srgb_to_lin(data[si + 2]),
                data[si + 3] as f32 / 255.0,
            );
            let t = (x as f32 / w as f32 + y as f32 / h as f32) * 0.5;
            let bg = srgb_to_lin(backdrop.unwrap_or((60.0 + t * 90.0) as u8));
            let out = |p: f32| lin_to_srgb(p + bg * (1.0 - pa));
            let di = ((y * w + x) * 4) as usize;
            px[di] = out(pr);
            px[di + 1] = out(pg);
            px[di + 2] = out(pb);
            px[di + 3] = 255;
        }
    }
    drop(data);
    readback.unmap();

    let size = tiny_skia::IntSize::from_wh(w, h).ok_or("invalid size")?;
    let pixmap = tiny_skia::Pixmap::from_vec(px, size).ok_or("could not build pixmap")?;
    let png = pixmap
        .encode_png()
        .map_err(|e| format!("PNG encode: {e}"))?;
    std::fs::write(out, png).map_err(|e| e.to_string())?;
    Ok(())
}

fn srgb_to_lin(u: u8) -> f32 {
    let x = u as f32 / 255.0;
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn lin_to_srgb(x: f32) -> u8 {
    let x = x.clamp(0.0, 1.0);
    let s = if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// The panels as solid as they are by default, or by `PB_SHOT_OPACITY` (in percent).
fn shot_alpha(dark: bool) -> u8 {
    let asked = std::env::var("PB_SHOT_OPACITY")
        .ok()
        .and_then(|v| v.parse().ok());
    let default = blaze_app_core::settings::Settings::default().panel_opacity;
    panels_ui::opacity_to_alpha(asked.unwrap_or(default), dark)
}

/// Representative panel data so every panel + row kind shows.
fn sample_frame(dark: bool, tab: InspectorTab, welcome: bool) -> PanelFrame {
    // Welcome preview: the empty-state buttons alone (no photo, no other panels).
    if welcome {
        return PanelFrame {
            help: None,
            inspector: None,
            export: None,
            tree: None,
            info: None,
            date: None,
            scan: None,
            disc_notice: None,
            welcome: Some(panels_ui::WelcomePanel {
                file_key: "O".into(),
                folder_key: "\u{21e7}O".into(),
                next_key: "Space".into(),
                prev_key: "Backspace".into(),
                message_up: false,
                // `PB_SHOT_BROWSE=1`: the welcome screen with Browse Files in Open Folder's place.
                browse_key: std::env::var_os("PB_SHOT_BROWSE").map(|_| "Ctrl+B".into()),
                browse_open: std::env::var_os("PB_SHOT_BROWSE").is_some_and(|v| v == "open"),
                drops: true,
                browse: std::env::var_os("PB_SHOT_BROWSE").is_some(),
            }),
            failure: None,
            text_trouble: None,
            text_find: None,
            sides: None,
            book: None,
            contents: None,
            sides_fade: 1.0,
            selected: false,
            selected_count: None,
            play_hint: None,
            waveform: None,
            notes: None,
            song: None,
            song_words: None,
            door: None,
            other: None,
            dark,
            panel_alpha: shot_alpha(dark),
            top_inset: 0.0,
            left_inset: 0.0,
            tree_fade: 1.0,
            inspector_fade: 1.0,
            pane_width: 280.0,
            inspector_width: 360.0,
        };
    }
    let help = HelpPanel {
        guide: None,
        sections: vec![
            HelpSection {
                title: "Navigation".into(),
                rows: vec![
                    ("Next image".into(), "Space / →".into()),
                    ("Previous image".into(), "⌫ / ←".into()),
                    ("Random image".into(), "X".into()),
                    ("Quit".into(), "Esc".into()),
                ],
            },
            HelpSection {
                title: "View & Zoom".into(),
                rows: vec![
                    ("Zoom out / in".into(), "- / =".into()),
                    ("Pan".into(), "\u{2190} \u{2191} \u{2193} \u{2192}".into()),
                    // Chords (mac thin-space glyphs) — should each render as ONE keycap.
                    ("Rotate right / left".into(), "R / \u{21e7}\u{2009}R".into()),
                    ("Flip / pin compare".into(), "Y / \u{21e7}\u{2009}Y".into()),
                    ("Slideshow faster / slower".into(), "[ / ]".into()),
                    ("Detailed info panel".into(), "\u{2318}\u{2009}I".into()),
                ],
            },
        ],
    };

    let snapshot = match tab {
        InspectorTab::Details => InspectorSnapshot::Details(DetailsPanel {
            rows: vec![
                DetailRow::Span {
                    text: "84F7A1BB-5877-49C7.jpeg".into(),
                    bold: true,
                },
                DetailRow::Pair {
                    label: "Dimensions".into(),
                    value: "6048 × 4024".into(),
                },
                // Chapters (task #341): the time is a link, from "0:00" to the longest, "10:01:01".
                DetailRow::Span {
                    text: "Chapters".into(),
                    bold: true,
                },
                DetailRow::Chapter {
                    row: 0,
                    time: "0:00".into(),
                    title: "Opening".into(),
                },
                DetailRow::Chapter {
                    row: 1,
                    time: "42:10".into(),
                    title: "A chapter with a title long enough to wrap onto a second line".into(),
                },
                DetailRow::Chapter {
                    row: 2,
                    time: "10:01:01".into(),
                    title: "The end".into(),
                },
                DetailRow::Pair {
                    label: "Codec".into(),
                    value: "HEIC → JPEG".into(),
                },
                DetailRow::Pair {
                    label: "Camera".into(),
                    value: "Apple iPhone 15 Pro".into(),
                },
                DetailRow::Pair {
                    label: "Lens".into(),
                    value: "Main Camera — 6.86mm f/1.78".into(),
                },
                // A generation prompt (task #137) — the screenshot's only
                // multi-line body row, so the shot exercises paragraph wrapping
                // rather than only the label/value grid.
                // With its two buttons, as genmeta builds it: in a narrow panel they go under it.
                DetailRow::Section {
                    text: "Generation (Automatic1111)".into(),
                    actions: vec![
                        blaze_app_core::panels::RowAction {
                            label: "Copy prompt".into(),
                            action: blaze_app_core::Action::CopyGenerationPrompt,
                        },
                        blaze_app_core::panels::RowAction {
                            label: "Copy parameters".into(),
                            action: blaze_app_core::Action::CopyGenerationData,
                        },
                    ],
                },
                DetailRow::Body {
                    text: "a red bird on a wire at golden hour, shallow depth of field, \
                           35mm, highly detailed feathers, soft rim light"
                        .into(),
                },
                DetailRow::Span {
                    text: "Exposure".into(),
                    bold: true,
                },
                DetailRow::Pair {
                    label: "Shutter".into(),
                    value: "1/120 s".into(),
                },
                DetailRow::Pair {
                    label: "ISO".into(),
                    value: "64".into(),
                },
                // Medium-long labels that should now fit on one line at the wider column.
                DetailRow::Pair {
                    label: "DateTimeDigitized".into(),
                    value: "2005:09:21 13:58:57".into(),
                },
                DetailRow::Pair {
                    label: "MaxApertureValue".into(),
                    value: "2 EV".into(),
                },
                DetailRow::Pair {
                    label: "ExposureBiasValue".into(),
                    value: "0 EV".into(),
                },
                DetailRow::Pair {
                    label: "PhotographicSensitivity".into(),
                    value: "64".into(),
                },
                DetailRow::Pair {
                    label: "FocalLengthIn35mmFilm".into(),
                    value: "24 mm".into(),
                },
                // A long value (wraps) + a long label (wraps in its column) — the #3 blow-out.
                DetailRow::Pair {
                    label: "Flash".into(),
                    value: "not fired, no return light detection function, auto mode 0 (unknown)"
                        .into(),
                },
                DetailRow::Pair {
                    label: "ComponentsConfiguration".into(),
                    value: "YCbCr".into(),
                },
            ],
        }),
        InspectorTab::Text => InspectorSnapshot::Text(TextPanel {
            body: TextBody::Ready {
                qr: vec!["https://blazeviewer.app".into()],
                paragraphs: vec![
                    "OPEN HOUSE".into(),
                    "Saturday 1–4 PM · 123 Condo Lane".into(),
                ],
                ocr_error: None,
            },
            page_text: None,
            page_text_note: None,
            // `PB_SHOT_CAPTION=1`: the text file beside the picture.
            caption: std::env::var_os("PB_SHOT_CAPTION").map(|_| {
                blaze_app_core::caption::Caption {
                    name: "open-house.txt".into(),
                    text:
                        "The sign at the corner, before they took it down.\n\nCondo Lane, in May."
                            .into(),
                    more: false,
                }
            }),
        }),
        InspectorTab::Transcript => {
            InspectorSnapshot::Transcript(blaze_app_core::panels::TranscriptPanel {
                state: blaze_app_core::panels::TranscriptState::Listening,
                version: 0,
                done: std::time::Duration::ZERO,
                length: None,
                model: None,
                own: false,
                models: None,
                speakers: None,
            })
        }
        InspectorTab::Describe => InspectorSnapshot::Describe(DescribePanel {
            title: DescribePanel::TITLE,
            asks: true,
            body: DescribeBody::Ready(
                "Here are some interesting details from the image:\n\n\
                 1. **Bed Design**: The bed features a unique black headboard with rectangular \
                 panels, creating a geometric and modern look.\n\
                 2. **Color Contrast**: The yellow pillow adds a vibrant pop of color against \
                 the neutral tones of the bedding (gray with floral patterns).\n\
                 3. **Lighting**: A tall floor lamp with an arched neck provides warm lighting \
                 to the room, enhancing its cozy atmosphere.\n\n\
                 These details collectively create a balanced, cozy bedroom design."
                    .into(),
            ),
        }),
    };
    let inspector = InspectorFrame {
        tab,
        tabs: vec![
            InspectorTab::Details,
            InspectorTab::Text,
            InspectorTab::Describe,
        ],
        snapshot,
        guide: None,
        transcript: None,
    };

    let row = |name: &str, depth: u32, cur: bool, exp: bool, kids: bool, count: Option<u64>| {
        fs_tree::Row {
            path: std::path::PathBuf::from(format!("/Users/jdlien/Pictures/{name}")).into(),
            name: name.into(),
            depth,
            expanded: exp,
            loading: false,
            has_children: kids,
            is_current: cur,
            count,
            is_archive: false,
        }
    };
    // Mirrors a real deck: nested years, long dated folder names (truncation), and a deep
    // current folder — enough rows to overflow so scroll/height show.
    let tree = TreeFrame {
        parent_name: Some("jdlien".into()),
        rows: std::sync::Arc::new(vec![
            row("Pictures", 0, false, true, true, None),
            row("$RECYCLE.BIN", 1, false, false, true, None),
            row("1990s", 1, false, true, true, None),
            row(
                "1990-12-24 - Christmas1990",
                2,
                false,
                false,
                false,
                Some(11),
            ),
            row(
                "1991-09-20 - Grade 5 School Photos",
                2,
                false,
                false,
                false,
                Some(1),
            ),
            row(
                "1999-06-01 - CCHS Grad 1999 Ceremony",
                2,
                true,
                false,
                false,
                Some(1),
            ),
            row("2000", 1, false, false, true, Some(842)),
            row("2001", 1, false, false, true, Some(1203)),
            row("2002", 1, false, false, true, Some(978)),
            row("2003", 1, false, false, true, Some(1544)),
            row("2004", 1, false, false, true, Some(2011)),
            row("2005", 1, false, false, true, Some(1766)),
            row("2006", 1, false, false, true, Some(2450)),
            row("2007", 1, false, false, true, Some(1889)),
            row("2008", 1, false, false, true, Some(3102)),
            row("2009", 1, false, false, true, Some(2733)),
            row("2010", 1, false, false, true, Some(1998)),
            row("2011", 1, false, false, true, Some(2560)),
            row("2012", 1, false, false, true, Some(1580)),
            row("2013", 1, false, false, true, Some(3989)),
            row("Screenshots", 1, false, false, false, Some(27)),
        ]),
        archive: Vec::new(),
        tabs: true,
        book: false,
    };

    // Dev toggle: isolate the folder tree (drop the other panels) so its overflow / clipping
    // can be eyeballed without the inspector, scan pill, and menu preview crowding it.
    let tree_only = std::env::var("PB_SHOT_TREE_ONLY").is_ok();
    // Dev toggle: the archive door card alone (task #105), over an empty letterbox — what a
    // door actually looks like, since its frame is a transparent sentinel. `PB_SHOT_DOOR=long`
    // uses a pathological filename to check the middle-elision.
    let door_only = std::env::var("PB_SHOT_DOOR").ok();
    if let Some(mode) = &door_only {
        return PanelFrame {
            help: None,
            inspector: None,
            export: None,
            tree: None,
            info: None,
            date: None,
            scan: None,
            disc_notice: None,
            welcome: None,
            failure: None,
            text_trouble: None,
            text_find: None,
            sides: None,
            book: None,
            contents: None,
            sides_fade: 1.0,
            selected: false,
            selected_count: None,
            play_hint: None,
            waveform: None,
            notes: None,
            song: None,
            song_words: None,
            // `PB_SHOT_DOOR=other`: the card of a file that Blaze can't show (task #452) in its place, and `setup` of one that isn't opened from here.
            other: panels_ui::other_card::sample(mode, dark),
            door: (!matches!(&**mode, "other" | "setup")).then(|| {
                blaze_app_core::app_core::DoorCard {
                    name: if mode == "long" {
                        "a-really-quite-unreasonably-long-archive-name-from-2019.tar.zst".into()
                    } else {
                        "album.zip".into()
                    },
                    format: "ZIP Archive".into(),
                    shortcut: "P".into(),
                    size: "1.8 GB".into(),
                    contents: Default::default(),
                }
            }),
            dark,
            panel_alpha: shot_alpha(dark),
            top_inset: 0.0,
            // `PB_SHOT_LEFT=<points>`: Browse open at the left, as wide as that.
            left_inset: std::env::var("PB_SHOT_LEFT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0.0),
            tree_fade: 1.0,
            inspector_fade: 1.0,
            pane_width: 280.0,
            inspector_width: 320.0,
        };
    }
    PanelFrame {
        help: (!tree_only).then_some(help),
        inspector: (!tree_only).then_some(inspector),
        export: None,
        tree: Some(tree),
        info: (!tree_only).then(|| panels_ui::InfoLine {
            main: "1990s/1990-12-24 · 6048 × 4024".into(),
            codec: "HEIC → JPEG".into(),
            is_live: true,
            is_animated: false,
            is_audio: false,
            align: blaze_app_core::settings::InfoLineAlign::Right,
            // Preview the video playback row (task #79) in the design shot.
            progress: Some(panels_ui::InfoProgress {
                session: 1,
                level: 65,
                speed: 1.5,
                multiple: true,
                titles: false,
                subtitles: true,
                song: false,
                song_words: false,
                picker: None,
                chapters: Some(panels_ui::ChapterBar::sample()),
                elapsed: "0:42".into(),
                total: Some("9:01".into()),
                fraction: 0.35,
                show_pause: true,
                playing: true,
                held: None,
            }),
            fade: 1.0,
        }),
        date: None,
        // The ambient scan pill (top-center) — a long sub-folder to exercise truncation.
        disc_notice: None,
        scan: (!tree_only).then(|| panels_ui::ScanPill {
            opening: false,
            name: "Pictures".into(),
            found: 1232945,
            current: "2013/2013-08-14 - Summer Road Trip Photos and Videos".into(),
        }),
        welcome: None,
        // The play hint (bottom-center) — previews its spacing above the info line.
        failure: None,
        text_trouble: None,
        text_find: None,
        sides: None,
        book: None,
        contents: None,
        sides_fade: 1.0,
        selected: false,
        selected_count: None,
        play_hint: (!tree_only).then(|| panels_ui::PlayHintFrame {
            kind: 1,
            browse: None,
            shortcut: "P".into(),
            alpha: 1.0,
        }),
        // The shot has no door mode yet (plan 105 phase 5 adds them).
        waveform: None,
        notes: None,
        song: None,
        song_words: None,
        door: None,
        other: None,
        dark,
        panel_alpha: shot_alpha(dark),
        left_inset: 0.0,
        top_inset: 0.0, // Linux overrides this in `run()` (menu bar reserves the top strip)
        tree_fade: 1.0,
        inspector_fade: 1.0,
        pane_width: 280.0,
        inspector_width: 360.0,
    }
}

#[cfg(test)]
mod photo_area_tests {
    use super::*;
    use blaze_app_core::passing_date::PassingFormat;
    use blaze_app_core::settings::InfoLineAlign;
    use blaze_app_core::settings::PassingDate;

    const SIZE: egui::Vec2 = egui::vec2(1600.0, 1000.0);
    const LEFT: f32 = 520.0;
    const TOP: f32 = 28.0;

    /// The panels of `frame` that aren't in the photo's part of the window, Browse being `LEFT` wide and a menu bar `TOP`
    /// high.
    fn outside(mut frame: PanelFrame) -> Vec<String> {
        frame.left_inset = LEFT;
        frame.top_inset = TOP;
        let photo = egui::Rect::from_min_max(egui::pos2(LEFT, TOP), SIZE.to_pos2());
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                let mut actions = Vec::new();
                let _ = panels_ui::build(ctx, &frame, &mut actions);
            });
        }
        ctx.memory(|m| {
            m.layer_ids()
                // egui's own, which every context has and no panel draws on.
                .filter(|l| *l != egui::LayerId::background())
                .filter(|l| m.areas().visible_last_frame(l))
                .filter_map(|l| m.area_rect(l.id).map(|r| (l, r)))
                .filter(|(_, r)| !photo.expand(0.5).contains_rect(*r))
                .map(|(l, r)| format!("{:?} {:?} at {r:?}", l.order, l.id))
                .collect()
        })
    }

    /// Everything about the photo stays in the photo's part of the window (JD, 2026-12-31: the scan pill was half under
    /// Browse, and that wasn't the first of its kind). The sample frame has most panels at once, with the info line at each
    /// of its places; then the date going by and the checked corner, and the welcome screen.
    #[test]
    fn every_panel_stays_in_the_photos_part_of_the_window() {
        let aligns = [
            InfoLineAlign::Left,
            InfoLineAlign::Center,
            InfoLineAlign::Right,
        ];
        for align in aligns {
            let mut frame = sample_frame(true, InspectorTab::Details, false);
            if let Some(info) = frame.info.as_mut() {
                info.align = align;
            }
            let out = outside(frame);
            assert!(out.is_empty(), "info line {align:?}:\n{}", out.join("\n"));
        }
        for align in aligns {
            let mut frame = sample_frame(true, InspectorTab::Details, false);
            frame.info = None;
            let format = PassingFormat::new(PassingDate::Iso, "M/d/yyyy", "h:mm tt");
            frame.date = Some(crate::passing::pill(&format, "2019-05-09 09:41", align));
            frame.selected = true;
            let out = outside(frame);
            assert!(out.is_empty(), "date {align:?}:\n{}", out.join("\n"));
        }
        let out = outside(sample_frame(true, InspectorTab::Details, true));
        assert!(out.is_empty(), "welcome:\n{}", out.join("\n"));
    }
}
