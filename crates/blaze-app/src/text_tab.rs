//! The Text tab of the settings (task #173): how text files look. The Mac's is `TextPane.swift`.
//!
//! The list of fonts and the sample come from a thread of their own, as both look at font files.

use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Duration;

use blaze_app_core::app_core_impl::text_file::TextSettings;
use blaze_app_core::settings::{AnsiArtLook, AsFits, Settings};
use blaze_hud::text_lines::{even_families, Ink, TextFont};
use blaze_ui as pbui;

use crate::text_page::atlas::curve;

const SAMPLE: &str = "if size != 0 { a -> b } // 0O 1lI";
const SAMPLE_H: f32 = 52.0;
/// More than any window of the settings is wide.
const WIDEST: usize = 2048;

/// What's chosen, in the draft of the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub text: TextSettings,
    /// Code and data in folders: by what most of them is, always or never.
    pub code: AsFits,
    /// How ANSI art is drawn.
    pub art: AnsiArtLook,
}

impl Look {
    pub fn of(s: &Settings) -> Self {
        Look {
            text: TextSettings {
                font: s.text_font.clone(),
                size: s.text_size,
                line_numbers: s.text_line_numbers,
                wrap: s.text_wrap,
                ligatures: s.text_ligatures,
            },
            code: s.code_in_viewer,
            art: s.ansi_art_look,
        }
    }

    pub fn fold(&self, s: &mut Settings) {
        fold_text(self.text.clone(), s);
        s.ansi_art_look = self.art;
        // Somebody may have chosen differently for Browse, in its own menu. That stays until they choose here.
        if self.code != s.code_in_viewer {
            (s.code_in_viewer, s.code_in_browse) = (self.code, self.code);
        }
    }
}

fn fold_text(text: TextSettings, s: &mut Settings) {
    let TextSettings {
        font,
        size,
        line_numbers,
        wrap,
        ligatures,
    } = text;
    s.text_font = font;
    s.text_size = size;
    (s.text_line_numbers, s.text_wrap) = (line_numbers, wrap);
    s.text_ligatures = ligatures;
}

/// Takes the choice for code out of `new` if it's another one than in `old`: the core looks through the folder again for it, and has to see
/// the change itself.
pub fn code_apart(new: &mut Settings, old: &Settings) -> Option<AsFits> {
    let chosen = new.code_in_viewer;
    let changed = chosen != old.code_in_viewer;
    (new.code_in_viewer, new.code_in_browse) = (old.code_in_viewer, old.code_in_browse);
    changed.then_some(chosen)
}

/// The same for the texts' settings. What somebody had switched in the menu only for now is over when they choose it here, and the core
/// knows that only when it can compare.
pub fn text_apart(new: &mut Settings, old: &Settings) -> Option<TextSettings> {
    let (chosen, was) = (Look::of(new).text, Look::of(old).text);
    let changed = chosen != was;
    fold_text(was, new);
    changed.then_some(chosen)
}

/// The size of text, line numbers and so on can change in the viewer behind this window as well, and code in Browse's menu. Returns
/// whether they have.
pub fn follow(draft: &mut Look, base: &mut Settings, now: &Settings) -> bool {
    let (new, code) = (Look::of(now), (now.code_in_viewer, now.code_in_browse));
    if Look::of(base) == new && (base.code_in_viewer, base.code_in_browse) == code {
        return false;
    }
    (base.code_in_viewer, base.code_in_browse) = code;
    new.fold(base);
    *draft = new;
    true
}

/// A sample to draw.
#[derive(Clone, Debug, PartialEq)]
struct Sample {
    font: String,
    px: f32,
    ligatures: bool,
    dark: bool,
}

enum Answer {
    Fonts(Vec<String>),
    Drawn(Sample, egui::ColorImage),
}

/// What the tab has found out and drawn. Nothing happens before it's shown for the first time.
#[derive(Default)]
pub struct TextTab {
    fonts: Option<Vec<String>>,
    worker: Option<(Sender<Sample>, Receiver<Answer>)>,
    /// Its thread couldn't start or has ended, so there are no answers and no sample.
    lost: bool,
    asked: Option<Sample>,
    drawn: Option<(Sample, egui::TextureHandle)>,
}

impl TextTab {
    fn ask(&mut self, ctx: &egui::Context, sample: Sample) {
        if self.lost {
            return;
        }
        let (asks, answers) = self.worker.get_or_insert_with(|| {
            let (ask, asks) = std::sync::mpsc::channel();
            let (answer, answers) = std::sync::mpsc::channel();
            let thread = std::thread::Builder::new().name("text-settings".into());
            let _ = thread.spawn(move || work(asks, answer));
            (ask, answers)
        });
        loop {
            match answers.try_recv() {
                Ok(Answer::Fonts(fonts)) => self.fonts = Some(fonts),
                Ok(Answer::Drawn(of, image)) => {
                    let options = egui::TextureOptions::NEAREST;
                    self.drawn = Some((of, ctx.load_texture("text-sample", image, options)));
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    (self.lost, self.drawn) = (true, None);
                    return;
                }
            }
        }
        // The one before stays until the new one is there, so nothing flickers under the slider.
        let waits = self.fonts.is_none() || self.drawn.as_ref().is_none_or(|(of, _)| *of != sample);
        if self.asked.as_ref() != Some(&sample) {
            let _ = asks.send(sample.clone());
            self.asked = Some(sample);
        }
        if waits {
            // The thread can't wake this window.
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }
}

fn work(asks: Receiver<Sample>, answer: Sender<Answer>) {
    let mut open: Option<(String, Option<TextFont>)> = None;
    let mut listed = false;
    while let Ok(mut sample) = asks.recv() {
        // Only the newest counts, while somebody drags the slider.
        while let Ok(newer) = asks.try_recv() {
            sample = newer;
        }
        if open.as_ref().is_none_or(|(font, _)| *font != sample.font) {
            open = Some((sample.font.clone(), TextFont::open(&sample.font)));
        }
        let image = match &mut open {
            Some((_, Some(font))) => draw(font, &sample),
            _ => egui::ColorImage::new([1, 1], egui::Color32::TRANSPARENT),
        };
        if answer.send(Answer::Drawn(sample, image)).is_err() {
            return;
        }
        if !std::mem::replace(&mut listed, true) {
            let _ = answer.send(Answer::Fonts(even_families()));
        }
    }
}

/// The sample in white, to be tinted.
fn draw(font: &mut TextFont, sample: &Sample) -> egui::ColorImage {
    let sizes = font.sizes(sample.px);
    let line = font.line(SAMPLE, &[], sample.px, sample.ligatures);
    let wide = (line.width.ceil() as usize + 2).clamp(1, WIDEST);
    let high = ((sizes.ascent + sizes.descent).ceil() as usize).max(1);
    let base = sizes.ascent.round() as i32;
    let curve = curve(sample.dark);
    let mut image = egui::ColorImage::new([wide, high], egui::Color32::TRANSPARENT);
    for glyph in &line.glyphs {
        let Some(picture) = font.picture(glyph.key) else {
            continue;
        };
        let Ink::Coverage(cover) = &picture.ink else {
            continue;
        };
        let (left, top) = (glyph.x + picture.left + 1, base + glyph.y - picture.top);
        for (n, cover) in cover.iter().enumerate() {
            let x = left + (n % picture.width) as i32;
            let y = top + (n / picture.width) as i32;
            if (0..wide as i32).contains(&x) && (0..high as i32).contains(&y) {
                let pixel = &mut image.pixels[y as usize * wide + x as usize];
                let white = curve[*cover as usize].max(pixel.a());
                *pixel = egui::Color32::from_white_alpha(white);
            }
        }
    }
    image
}

pub fn ui(ui: &mut egui::Ui, p: &pbui::Palette, look: &mut Look, tab: &mut TextTab) {
    let text = &mut look.text;
    tab.ask(
        ui.ctx(),
        Sample {
            font: text.font.clone(),
            px: text.size * ui.ctx().pixels_per_point(),
            ligatures: text.ligatures,
            dark: p.dark,
        },
    );
    pbui::group_card(ui, p, Some("Font"), |ui| {
        pbui::card_row(ui, p, None, "Font", None, |ui| {
            let named = |font: &str| match font {
                "" => "System monospace".to_owned(),
                font => font.to_owned(),
            };
            egui::ComboBox::from_id_salt("text_font")
                .width(210.0)
                .selected_text(named(&text.font))
                .show_ui(ui, |ui| {
                    pbui::apply_to_ui(ui, p.dark);
                    ui.selectable_value(&mut text.font, String::new(), named(""));
                    let fonts = tab.fonts.as_deref().unwrap_or_default();
                    // One that's gone stays chosen, and is there again when somebody installs it.
                    let gone = Some(&text.font).filter(|f| !f.is_empty() && !fonts.contains(f));
                    for font in gone.cloned().iter().chain(fonts) {
                        ui.selectable_value(&mut text.font, font.clone(), font);
                    }
                });
        });
        pbui::card_row(ui, p, None, "Size", None, |ui| {
            pbui::slider_stepped(ui, &mut text.size, 8.0..=40.0, 1.0, 0, " pt");
        });
        pbui::card_row(
            ui,
            p,
            None,
            "Ligatures",
            Some("Draw pairs such as -> as one sign, if the font has them"),
            |ui| {
                pbui::toggle(ui, p, &mut text.ligatures);
            },
        );
        let room = egui::vec2(ui.available_width(), SAMPLE_H);
        let (room, _) = ui.allocate_exact_size(room, egui::Sense::hover());
        if let Some((_, drawn)) = &tab.drawn {
            let scale = ui.ctx().pixels_per_point();
            let size = drawn.size_vec2() / scale;
            // In the middle, and one that's too wide from its beginning on.
            let left = room.left() + ((room.width() - size.x) / 2.0).max(0.0);
            let top = room.center().y - size.y / 2.0;
            let at = egui::pos2((left * scale).round(), (top * scale).round()) / scale;
            let whole = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            let painter = ui.painter().with_clip_rect(room.intersect(ui.clip_rect()));
            let place = egui::Rect::from_min_size(at, size);
            painter.image(drawn.id(), place, whole, p.text);
        }
    });
    ui.add_space(pbui::SECTION_GAP);
    pbui::group_card(ui, p, Some("Lines"), |ui| {
        fits(
            ui,
            p,
            "Line numbers",
            "Automatic leaves them out for documents of fewer than 100 lines",
            &mut text.line_numbers,
        );
        fits(
            ui,
            p,
            "Wrap lines",
            "Automatic wraps documents, and not code or data",
            &mut text.wrap,
        );
    });
    let menu = match cfg!(windows) {
        true => "View > Text",
        false => "The Text menu",
    };
    let note = format!("{menu} has both as well, and changes them only until you quit Blaze.");
    ui.add_space(pbui::SPACE_2);
    ui.label(egui::RichText::new(note).size(12.5).color(p.text_secondary));
    ui.add_space(pbui::SECTION_GAP);
    pbui::group_card(ui, p, Some("Folders"), |ui| {
        fits(
            ui,
            p,
            "Show code and data",
            "Automatic shows them in folders that are mostly text, and not among photos",
            &mut look.code,
        );
    });
    ui.add_space(pbui::SECTION_GAP);
    pbui::group_card(ui, p, Some("ANSI Art"), |ui| {
        let note = "Automatic goes by what the file says, and by its year if it says nothing. A DOS screen has wider letters and taller pixels.";
        choice(ui, p, ("Look", note), AnsiArtLook::ALL, &mut look.art);
    });
}

fn fits(ui: &mut egui::Ui, p: &pbui::Palette, title: &str, note: &str, chosen: &mut AsFits) {
    const ALL: [(AsFits, &str); 3] = [
        (AsFits::Automatic, "Automatic"),
        (AsFits::Always, "Always"),
        (AsFits::Never, "Never"),
    ];
    choice(ui, p, (title, note), ALL, chosen);
}

/// A row with a list of three, the first of them the usual one.
fn choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    p: &pbui::Palette,
    (title, note): (&str, &str),
    all: [(T, &'static str); 3],
    chosen: &mut T,
) {
    pbui::card_row(ui, p, None, title, Some(note), |ui| {
        let named = all.iter().find(|(c, _)| c == chosen);
        egui::ComboBox::from_id_salt(title)
            .width(150.0)
            .selected_text(named.map_or("", |(_, name)| name))
            .show_ui(ui, |ui| {
                pbui::apply_to_ui(ui, p.dark);
                for (value, name) in all {
                    ui.selectable_value(chosen, value, name);
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wrap Lines in the menu is only for now. It can't stay stronger than what somebody chooses here after that.
    #[test]
    fn what_is_chosen_here_counts_at_once() {
        let mut core = blaze_app_core::AppCore::new_host(blaze_app_core::Viewport {
            width: 800,
            height: 600,
            scale_factor: 1.0,
        });
        core.persist_prefs = false;
        core.settings = Settings::default();
        // As the window does it.
        let edit = |core: &mut blaze_app_core::AppCore, change: &dyn Fn(&mut Settings)| {
            let mut new = core.settings.clone();
            change(&mut new);
            let text = text_apart(&mut new, &core.settings);
            core.settings = new;
            if let Some(text) = text {
                core.set_text_settings(text);
            }
        };
        core.toggle_text_wrap();
        let now = core.text_wraps();
        edit(&mut core, &|s| s.start_speed = 7.0);
        assert_eq!((core.settings.start_speed, core.text_wraps()), (7.0, now));
        edit(&mut core, &|s| s.text_size = 20.0);
        assert_eq!((core.settings.text_size, core.text_wraps()), (20.0, now));
        let other = if now { AsFits::Never } else { AsFits::Always };
        edit(&mut core, &|s| s.text_wrap = other);
        assert_ne!(core.text_wraps(), now);
        assert_eq!(core.settings.text_wrap, other);
    }

    #[test]
    fn what_is_chosen_here_is_saved_and_the_rest_stays() {
        let mut s = Settings {
            code_in_browse: AsFits::Always,
            ..Settings::default()
        };
        let mut look = Look::of(&s);
        look.text.font = "Consolas".into();
        look.text.size = 20.0;
        look.text.wrap = AsFits::Never;
        look.art = AnsiArtLook::Square;
        look.fold(&mut s);
        assert_eq!(Look::of(&s), look);
        assert_eq!(
            s.code_in_browse,
            AsFits::Always,
            "nobody has chosen code here"
        );
        look.code = AsFits::Never;
        look.fold(&mut s);
        assert_eq!(
            (s.code_in_viewer, s.code_in_browse),
            (AsFits::Never, AsFits::Never)
        );
    }

    #[test]
    fn the_core_hears_about_code_by_itself() {
        let old = Settings {
            code_in_browse: AsFits::Always,
            ..Settings::default()
        };
        let mut new = old.clone();
        new.start_speed = 7.0;
        assert_eq!(code_apart(&mut new, &old), None);
        (new.code_in_viewer, new.code_in_browse) = (AsFits::Never, AsFits::Never);
        assert_eq!(code_apart(&mut new, &old), Some(AsFits::Never));
        assert_eq!(new.code_in_viewer, old.code_in_viewer);
        assert_eq!(new.code_in_browse, old.code_in_browse);
    }

    /// Ctrl with the wheel over the text, while this window is open.
    #[test]
    fn a_change_in_the_viewer_is_taken_over() {
        let mut base = Settings::default();
        let mut draft = Look::of(&base);
        let mut now = base.clone();
        assert!(!follow(&mut draft, &mut base, &now));
        now.text_size = 21.0;
        now.code_in_browse = AsFits::Never;
        assert!(follow(&mut draft, &mut base, &now));
        assert_eq!(draft.text.size, 21.0);
        assert_eq!(base, now);
        assert!(!follow(&mut draft, &mut base, &now));
    }

    #[test]
    fn the_sample_shows_what_is_chosen() {
        let mut font = TextFont::open("").expect("a font");
        let mut sample = |px: f32, ligatures| {
            let of = Sample {
                font: String::new(),
                px,
                ligatures,
                dark: true,
            };
            draw(&mut font, &of)
        };
        let (small, large) = (sample(13.0, true), sample(26.0, true));
        assert!(small.pixels.iter().any(|p| p.a() > 200));
        let twice = large.size[0] as f32 / small.size[0] as f32;
        assert!((twice - 2.0).abs() < 0.1, "{twice}");
        // At the largest size on the densest screen it's still a texture that every graphics card takes.
        assert!(sample(40.0 * 4.0, true).size[0] <= WIDEST);
    }

    /// The thread's answers arrive, and a font that isn't installed stays chosen.
    #[test]
    fn the_tab_gets_its_fonts_and_its_sample() {
        let ctx = egui::Context::default();
        pbui::install_fonts(&ctx);
        pbui::apply_style(&ctx, true);
        let mut look = Look::of(&Settings::default());
        look.text.font = "No Such Font".into();
        let mut tab = TextTab::default();
        let began = std::time::Instant::now();
        while tab.fonts.is_none() || tab.drawn.is_none() {
            assert!(began.elapsed() < Duration::from_secs(20), "no answer");
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |u| {
                    ui(u, &pbui::Palette::new(true), &mut look, &mut tab)
                });
            });
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(look.text.font, "No Such Font");
        // The thread ends. Nobody waits for it, or the window would draw itself again and again.
        let (ask, _) = std::sync::mpsc::channel();
        let (_, answers) = std::sync::mpsc::channel();
        tab.worker = Some((ask, answers));
        look.text.size += 1.0;
        let mut waits = Duration::ZERO;
        for _ in 0..5 {
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |u| {
                    ui(u, &pbui::Palette::new(true), &mut look, &mut tab)
                });
            });
            waits = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        assert!(tab.lost && tab.drawn.is_none(), "no sample of another size");
        assert!(waits > Duration::from_secs(1), "{waits:?}");
    }
}
