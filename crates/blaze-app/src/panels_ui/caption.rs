//! The caption in the Text tab (task #173): the text file beside a picture that belongs to it, above the words that are in the picture.

use super::{middle_truncate, panel_secondary, PanelAction};
use blaze_app_core::caption::Caption;
use blaze_ui::Palette;
use egui::{FontFamily, FontId, RichText};

fn heading() -> FontId {
    FontId::new(14.0, FontFamily::Name(blaze_ui::SEMIBOLD.into()))
}

/// The file's name with Copy beside it, its words, and then the heading for what's in the picture, unless a PDF brings its own headings.
pub fn section(
    ui: &mut egui::Ui,
    p: &Palette,
    caption: &Caption,
    of_a_pdf: bool,
    actions: &mut Vec<PanelAction>,
) {
    let right_to_left = egui::Layout::right_to_left(egui::Align::Center);
    let size = egui::vec2(ui.available_width(), 22.0);
    ui.allocate_ui_with_layout(size, right_to_left, |ui| {
        let copy = egui::Button::new(RichText::new("Copy").color(p.accent)).frame(false);
        let copy = ui.add(copy).on_hover_text("Copy caption");
        if copy.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if copy.clicked() {
            actions.push(PanelAction::CopyCaption);
        }
        let room = ui.available_width();
        let name = middle_truncate(ui, &caption.name, heading(), p.text, room);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let cut = name.text() != caption.name;
            let name = ui.label(name);
            if cut {
                name.on_hover_text(&caption.name);
            }
        });
    });
    // Ctrl+C doesn't reach what would be selected here. Copy takes all of it.
    let words = egui::Label::new(RichText::new(&caption.text).color(p.text));
    ui.add(words.wrap().selectable(false));
    if caption.more {
        ui.label(RichText::new("The file goes on after this.").color(panel_secondary(p)));
    }
    ui.add_space(4.0);
    if !of_a_pdf {
        ui.label(
            RichText::new("In the picture")
                .font(heading())
                .color(p.text),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::text_body;
    use super::*;
    use blaze_app_core::panels::{TextBody, TextPanel};

    /// The words that are drawn, from the top, and what a click at this place does.
    fn drawn(panel: &TextPanel, click: Option<egui::Pos2>) -> (Vec<(String, egui::Rect)>, usize) {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        let (mut words, mut copies) = (Vec::new(), 0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for frame in 0..4 {
            let events = match (click, frame) {
                (Some(at), 1) => vec![egui::Event::PointerMoved(at)],
                (Some(at), 2) => vec![button(at, true)],
                (Some(at), 3) => vec![button(at, false)],
                _ => Vec::new(),
            };
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let mut actions = Vec::new();
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    text_body(ui, &Palette::new(true), panel, 300.0, &mut actions);
                });
            });
            let copy = |a: &&PanelAction| matches!(a, PanelAction::CopyCaption);
            copies += actions.iter().filter(copy).count();
            let texts = out.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => {
                    Some((t.galley.text().to_string(), t.visual_bounding_rect()))
                }
                _ => None,
            });
            words = texts.collect();
        }
        words.sort_by(|a, b| a.1.center().y.total_cmp(&b.1.center().y));
        (words, copies)
    }

    fn panel(caption: Option<(&str, bool)>) -> TextPanel {
        TextPanel {
            caption: caption.map(|(name, more)| Caption {
                name: name.to_string(),
                text: "A red boat.".to_string(),
                more,
            }),
            body: TextBody::Ready {
                qr: Vec::new(),
                paragraphs: vec!["EXIT".to_string()],
                ocr_error: None,
            },
            page_text: None,
            page_text_note: None,
        }
    }

    fn of(panel: &TextPanel) -> Vec<String> {
        let (words, _) = drawn(panel, None);
        words
            .into_iter()
            .map(|w| w.0)
            .filter(|w| w != "Copy")
            .collect()
    }

    #[test]
    fn it_has_a_section_of_its_own_above_the_picture() {
        assert_eq!(of(&panel(None)), ["EXIT"], "as it was");
        let boat = Some(("boat.txt", false));
        let want = ["boat.txt", "A red boat.", "In the picture", "EXIT"];
        assert_eq!(of(&panel(boat)), want);
        let long = of(&panel(Some(("boat.txt", true))));
        assert_eq!(long[2], "The file goes on after this.");
        let mut pdf = panel(boat);
        pdf.page_text_note = Some("There's no text on this page.");
        assert!(!of(&pdf).contains(&"In the picture".to_string()));
    }

    #[test]
    fn copy_is_beside_its_name_also_when_that_is_long() {
        let long = format!("{}.jpg.txt", "a harbour in the evening ".repeat(6));
        let panel = panel(Some((&long, false)));
        let (words, _) = drawn(&panel, None);
        let copy = words.iter().find(|w| w.0 == "Copy").unwrap().1;
        let name = words.iter().find(|w| w.0.starts_with("a harbour")).unwrap();
        assert!(name.0.ends_with(".txt") && name.1.right() < copy.left());
        assert!((name.1.center().y - copy.center().y).abs() < 3.0);
        assert_eq!(drawn(&panel, Some(copy.center())).1, 1);
    }
}
