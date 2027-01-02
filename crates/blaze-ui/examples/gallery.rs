//! `blaze_ui` component gallery — the egui equivalent of a Storybook page.
//!
//! Renders every design token (color roles, type scale) and every component with a
//! **Light / Dark / Both** switch, so the whole system can be eyeballed in one place —
//! and light vs dark compared **side by side**, which the real single-theme dialogs
//! can't show. This is also the place to A/B the theme identity: tweak `blaze_ui`'s
//! palette and watch both columns update.
//!
//! Dev-only: `cargo run -p blaze-ui --example gallery`. Never compiled into the app.

use blaze_ui::icon::{Icon, Tone};
use blaze_ui::Palette;
use eframe::egui;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Light,
    Dark,
    Both,
}

/// Demo state for the live controls (shared across columns so toggling reads naturally).
struct Gallery {
    mode: Mode,
    start_speed: f32,
    level: u8,
    slideshow_interval: f64,
    recursive: bool,
    fullscreen: bool,
    scale_mode: usize,
    tab: usize,
    shown_as: usize,
    side: usize,
    letterbox: [f32; 3],
    text: String,
    password: String,
    /// The path-bar step last clicked, shown under the demos.
    crumb: String,
}

impl Default for Gallery {
    fn default() -> Self {
        Self {
            mode: Mode::Both,
            start_speed: 8.0,
            level: 70,
            slideshow_interval: 4.0,
            recursive: true,
            fullscreen: false,
            scale_mode: 0,
            tab: 0,
            shown_as: 0,
            side: 0,
            letterbox: [0.05, 0.05, 0.06],
            text: String::new(),
            password: String::new(),
            crumb: String::new(),
        }
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 840.0])
            .with_title("blaze_ui — component gallery"),
        ..Default::default()
    };
    eframe::run_native(
        "blaze_ui gallery",
        options,
        Box::new(|cc| {
            blaze_ui::install_fonts(&cc.egui_ctx);
            Ok(Box::new(Gallery::default()))
        }),
    )
}

impl eframe::App for Gallery {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // The gallery's own shell uses the dark theme; each column overrides per-theme.
        blaze_ui::apply_style(ctx, true);

        egui::TopBottomPanel::top("bar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading("blaze_ui");
                ui.label(
                    egui::RichText::new("design-system gallery")
                        .color(Palette::new(true).text_secondary),
                );
                ui.add_space(20.0);
                ui.selectable_value(&mut self.mode, Mode::Light, "Light");
                ui.selectable_value(&mut self.mode, Mode::Dark, "Dark");
                ui.selectable_value(&mut self.mode, Mode::Both, "Both");
            });
            ui.add_space(6.0);
        });

        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(ctx.style().visuals.panel_fill))
            .show(ctx, |ui| match self.mode {
                Mode::Light => self.theme_column(ui, false),
                Mode::Dark => self.theme_column(ui, true),
                Mode::Both => {
                    ui.columns(2, |cols| {
                        self.theme_column(&mut cols[0], false);
                        self.theme_column(&mut cols[1], true);
                    });
                }
            });
    }
}

impl Gallery {
    /// One themed column: scopes the design system to `dark`, paints the page
    /// background, and renders the token + component catalog.
    fn theme_column(&mut self, ui: &mut egui::Ui, dark: bool) {
        let p = Palette::new(dark);
        blaze_ui::apply_to_ui(ui, dark);
        egui::Frame::none()
            .fill(p.page)
            .inner_margin(egui::Margin::same(16.0))
            .show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                egui::ScrollArea::vertical()
                    .id_salt(if dark { "dark" } else { "light" })
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.catalog(ui, &p));
            });
    }

    /// The token + component catalog, rendered with palette `p`.
    fn catalog(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.label(
            egui::RichText::new(if p.dark { "Dark" } else { "Light" })
                .size(20.0)
                .strong()
                .color(p.text),
        );

        blaze_ui::section_label(ui, p, "Color roles");
        swatches(ui, p);

        blaze_ui::section_label(ui, p, "Type scale");
        ui.label(egui::RichText::new("Heading").size(26.0).color(p.text));
        ui.label(
            egui::RichText::new("Body — the quick brown fox")
                .size(14.5)
                .color(p.text),
        );
        ui.label(
            egui::RichText::new("Small / secondary text")
                .size(12.5)
                .color(p.text_secondary),
        );

        blaze_ui::section_label(ui, p, "Buttons");
        ui.horizontal(|ui| {
            let _ = blaze_ui::primary_button(ui, p, "Primary");
            let _ = blaze_ui::secondary_button(ui, "Secondary");
            let _ = blaze_ui::danger_button(ui, p, "Danger");
            // Square, CONTROL_H on a side, so it reads as a peer of the buttons beside it.
            let _ = blaze_ui::icon_button(ui, p, blaze_ui::icon::Icon::Xmark, "Clear");
        });

        blaze_ui::section_label(ui, p, "Key fields (Shortcuts editor)");
        ui.horizontal(|ui| {
            let _ = blaze_ui::key_field(ui, p, "Shift+Space", false);
            let _ = blaze_ui::key_field(ui, p, "Num -", false);
            let _ = blaze_ui::key_field(ui, p, "Add", true);
        });

        blaze_ui::section_label(ui, p, "Tab bar (pivot)");
        blaze_ui::tab_bar(
            ui,
            p,
            &mut self.tab,
            0.0,
            &[
                (0, "General", Some(blaze_ui::icon::Icon::Sliders)),
                (1, "Display", Some(blaze_ui::icon::Icon::Brush)),
                (2, "Shortcuts", Some(blaze_ui::icon::Icon::Keyboard)),
            ],
        );

        blaze_ui::section_label(ui, p, "Segmented (a choice in a row of controls)");
        blaze_ui::segmented(ui, p, &mut self.shown_as, &[(0, "Fields"), (1, "Pattern")]);

        blaze_ui::section_label(ui, p, "Segments with icons (the frame is the panel's)");
        let sides = [
            ("Preview", Icon::Image),
            ("Formatted", Icon::Indented),
            ("Source", Icon::Code),
        ];
        let fill = blaze_ui::chosen_in_panel(p);
        let sides: Vec<_> = (sides.iter().enumerate())
            .map(|(value, &(label, icon))| blaze_ui::Segment {
                value,
                label,
                icon: Some(icon),
                tip: label,
            })
            .collect();
        if let (_, Some(side)) = blaze_ui::segments(ui, p, self.side, &sides, 28.0, fill) {
            self.side = side;
        }

        blaze_ui::section_label(ui, p, "Toggle");
        ui.horizontal(|ui| {
            blaze_ui::toggle(ui, p, &mut self.recursive);
            ui.add_space(SPACE);
            blaze_ui::toggle(ui, p, &mut self.fullscreen);
        });

        // The icon set (neutral tone), then one icon across every tone — all white
        // sprites tinted at draw, theme-aware via the palette.
        blaze_ui::section_label(ui, p, "Icons");
        ui.horizontal_wrapped(|ui| {
            for ic in [
                Icon::Lock,
                Icon::Warning,
                Icon::Error,
                Icon::Info,
                Icon::Success,
                Icon::Help,
                Icon::Trash,
                Icon::Folder,
                Icon::Images,
                Icon::Play,
                Icon::Pause,
                Icon::MoviePrevious,
                Icon::MovieNext,
                Icon::ChapterPrevious,
                Icon::ChapterNext,
                Icon::Slower,
                Icon::Faster,
                Icon::Volume,
                Icon::Muted,
                Icon::AudioTracks,
                Icon::Waveform,
                Icon::Spin,
                Icon::Captions,
                Icon::Archive,
            ] {
                blaze_ui::icon::image(ui, ic, 22.0, Tone::Neutral, p);
                ui.add_space(SPACE);
            }
        });
        ui.add_space(SPACE);
        ui.horizontal(|ui| {
            for tone in [
                Tone::Neutral,
                Tone::Accent,
                Tone::Warning,
                Tone::Danger,
                Tone::Success,
            ] {
                blaze_ui::icon::image(ui, Icon::Warning, 22.0, tone, p);
                ui.add_space(SPACE);
            }
        });

        // The check of a selected photo, and its empty ring, as large as on the photo and as small
        // as on a thumbnail.
        ui.add_space(SPACE);
        ui.horizontal(|ui| {
            for (size, on) in [(48.0, true), (26.0, true), (26.0, false), (18.0, true)] {
                let (rect, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
                match on {
                    true => blaze_ui::mark::paint(ui, rect.center(), size),
                    false => blaze_ui::mark::paint_ring(ui, rect.center(), size, 1.0),
                }
                ui.add_space(SPACE);
            }
        });

        // A grouped settings card: a heading inside the card, rows auto-spaced by GAP.
        blaze_ui::group_card(ui, p, Some("Grouped Settings"), |ui| {
            blaze_ui::card_row(
                ui,
                p,
                None,
                "Start speed",
                Some("Images per second when you first hold a key"),
                |ui| {
                    blaze_ui::slider(ui, &mut self.start_speed, 1.0..=30.0, "/s");
                },
            );
            blaze_ui::card_row(ui, p, None, "Movie volume", None, |ui| {
                blaze_ui::level_slider(ui, &mut self.level, 84.);
            });
            blaze_ui::card_row(
                ui,
                p,
                None,
                "Slideshow interval",
                Some("Stepped slider (0.1s steps, one decimal)"),
                |ui| {
                    blaze_ui::slider_stepped(
                        ui,
                        &mut self.slideshow_interval,
                        0.1..=60.0,
                        0.1,
                        1,
                        "s",
                    );
                },
            );
            blaze_ui::card_row(
                ui,
                p,
                None,
                "Open folders recursively",
                Some("Include photos in subfolders"),
                |ui| {
                    blaze_ui::toggle_with_label(ui, p, &mut self.recursive);
                },
            );
            blaze_ui::card_row(
                ui,
                p,
                None,
                "Default scale mode",
                Some("How a photo fits the window"),
                |ui| {
                    egui::ComboBox::from_id_salt(("scale", p.dark))
                        .width(150.0)
                        .selected_text(["Fit", "Fill", "Original"][self.scale_mode])
                        .show_ui(ui, |ui| {
                            // The popup opens as a top-level Area on the *global* ctx
                            // style; re-scope it to this column's theme so the options
                            // aren't mis-colored in the non-global column.
                            blaze_ui::apply_to_ui(ui, p.dark);
                            ui.selectable_value(&mut self.scale_mode, 0, "Fit");
                            ui.selectable_value(&mut self.scale_mode, 1, "Fill");
                            ui.selectable_value(&mut self.scale_mode, 2, "Original");
                        });
                },
            );
            blaze_ui::card_row(
                ui,
                p,
                None,
                "Letterbox color",
                Some("Around a photo that doesn't fill the screen"),
                |ui| {
                    ui.color_edit_button_rgb(&mut self.letterbox);
                },
            );
        });

        blaze_ui::section_label(ui, p, "Text field");
        ui.add(blaze_ui::text_field(ui, &mut self.text, "Type here").desired_width(240.0));

        blaze_ui::section_label(ui, p, "Path bar");
        // The Thumbnails panel's bar (task #185) at three widths: all of it, the beginning in
        // the overflow list, and a document whose folder stays in view. Roots don't open.
        {
            use blaze_ui::breadcrumb::{breadcrumb, Step, HEIGHT};
            use blaze_ui::icon::Icon;
            let folder = |label, opens| Step {
                label,
                icon: Icon::Folder,
                opens,
                id: egui::Id::new(label),
            };
            let folders = [
                folder("D:", false),
                folder("Media", true),
                folder("Pictures", true),
                folder("2019-2020", true),
                folder("Banff in the snow", true),
            ];
            let document = [
                folder("D:", false),
                folder("Scans", true),
                Step {
                    label: "set.zip",
                    icon: Icon::Archive,
                    opens: true,
                    id: egui::Id::new("set.zip"),
                },
                folder("docs", true),
                Step {
                    label: "A rather long report name, 2024 edition.pdf",
                    icon: Icon::File,
                    opens: false,
                    id: egui::Id::new("report"),
                },
            ];
            for (n, (width, steps, keep)) in [
                (420.0, &folders[..], false),
                (220.0, &folders[..], false),
                (260.0, &document[..], true),
            ]
            .into_iter()
            .enumerate()
            {
                // Each bar its own ids: the same path shown twice mustn't share its widgets.
                // The theme too: the Both view draws every bar twice, side by side.
                let opened = ui
                    .push_id((p.dark, n), |ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(width, HEIGHT), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 6.0, p.card);
                        breadcrumb(ui, p, rect.shrink2(egui::vec2(6.0, 0.0)), steps, keep)
                    })
                    .inner;
                if let Some(i) = opened {
                    self.crumb = steps[i].label.to_owned();
                }
                ui.add_space(blaze_ui::SPACE_2);
            }
            if !self.crumb.is_empty() {
                ui.label(
                    egui::RichText::new(format!("Opened {}", self.crumb))
                        .size(12.5)
                        .color(p.text_secondary),
                );
            }
        }

        blaze_ui::section_label(ui, p, "Progress bar");
        // A few representative fills (empty, partial, full) — the determinate bar the
        // archive-loading dialog draws from a live OpenProgress fraction.
        for frac in [0.0_f32, 0.35, 0.62, 1.0] {
            ui.horizontal(|ui| {
                ui.set_width(260.0);
                blaze_ui::progress_bar(ui, p, frac);
            });
            ui.label(
                egui::RichText::new(format!("{}%", (frac * 100.0) as u32))
                    .size(12.5)
                    .color(p.text_secondary),
            );
            ui.add_space(blaze_ui::SPACE_2);
        }

        // Dialog patterns — composed from the same blaze_ui buttons/fields as the real app,
        // so editing a button here updates every dialog and they can't drift apart.
        blaze_ui::section_label(ui, p, "Dialogs");

        // Confirm (destructive): a message + note, then [Delete] [Cancel].
        mini_dialog(ui, p, |ui| {
            ui.label(
                egui::RichText::new("Delete this photo?")
                    .size(16.0)
                    .color(p.text),
            );
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("This operation cannot be undone.").color(p.text_secondary),
            );
            dialog_buttons(ui, |ui| {
                let _ = blaze_ui::secondary_button(ui, "Cancel");
                ui.add_space(8.0);
                let _ = blaze_ui::danger_button(ui, p, "Delete");
            });
        });
        ui.add_space(12.0);

        // Message (notification): a line of text, then a single [OK].
        mini_dialog(ui, p, |ui| {
            ui.label(egui::RichText::new("Could not open the archive.").color(p.text));
            dialog_buttons(ui, |ui| {
                let _ = blaze_ui::primary_button(ui, p, "OK");
            });
        });
        ui.add_space(12.0);

        // Password entry: a prompt, a masked field, then [Unlock] [Cancel].
        mini_dialog(ui, p, |ui| {
            ui.label(
                egui::RichText::new("Enter the password for \u{201c}photos.7z\u{201d}")
                    .color(p.text),
            );
            ui.add_space(10.0);
            ui.add(
                blaze_ui::text_field(ui, &mut self.password, "Password")
                    .password(true)
                    .desired_width(f32::INFINITY),
            );
            dialog_buttons(ui, |ui| {
                let _ = blaze_ui::secondary_button(ui, "Cancel");
                ui.add_space(8.0);
                let _ = blaze_ui::primary_button(ui, p, "Unlock");
            });
        });
        ui.add_space(16.0);
    }
}

/// A dialog-window-like frame (page fill, hairline border, rounded, padded, fixed
/// width) for previewing a dialog body inline in the gallery.
fn mini_dialog(ui: &mut egui::Ui, p: &Palette, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none()
        .fill(p.page)
        .stroke(egui::Stroke::new(1.0_f32, p.card_stroke))
        .rounding(egui::Rounding::same(8.0))
        .inner_margin(egui::Margin::same(18.0))
        .show(ui, |ui| {
            ui.set_width(340.0);
            body(ui);
        });
}

/// The bottom action row of a dialog: a divider, then right-aligned buttons (added
/// right-to-left, so e.g. `Cancel` then `Delete` reads `[Delete] [Cancel]`).
fn dialog_buttons(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(16.0);
    ui.separator();
    ui.add_space(12.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add);
}

/// One swatch per color role, with its name underneath.
fn swatches(ui: &mut egui::Ui, p: &Palette) {
    let roles = [
        ("page", p.page),
        ("card", p.card),
        ("control", p.control),
        ("text", p.text),
        ("secondary", p.text_secondary),
        ("accent", p.accent),
        ("danger", p.danger),
        ("toggle off", p.toggle_off),
    ];
    ui.horizontal_wrapped(|ui| {
        for (name, color) in roles {
            ui.vertical(|ui| {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(58.0, 38.0), egui::Sense::hover());
                ui.painter().rect(
                    rect,
                    egui::Rounding::same(6.0),
                    color,
                    egui::Stroke::new(1.0_f32, p.card_stroke),
                );
                ui.label(egui::RichText::new(name).size(11.0).color(p.text_secondary));
            });
        }
    });
}

/// Local alias for the standard inter-item gap (the example doesn't import the tokens
/// namespace wholesale).
const SPACE: f32 = 8.0;
