//! What's over the page of a text file (task #173): why there's no text on it.

use blaze_app_core::text_file::theme;
use egui::{FontFamily, FontId, RichText};

/// What's said where the text would be. It's on the page itself, as everywhere a page has nothing to show.
pub(super) fn trouble(
    ctx: &egui::Context,
    dark: bool,
    content: egui::Rect,
    (title, more): (&str, &str),
) {
    const WIDTH: f32 = 420.0;
    let page = theme::page(dark);
    let width = WIDTH.min(content.width() - 2.0 * super::EDGE).max(120.0);
    let family = |name: &str| FontFamily::Name(name.into());
    let fonts = [
        (title, FontId::new(17.0, family(blaze_ui::SEMIBOLD)), 0xFF),
        (more, FontId::new(13.0, FontFamily::Proportional), 0xB3),
    ];
    // Placed from its own size, so that the first frame is in the middle already.
    let high: f32 = ctx.fonts(|f| {
        let high = |(text, font, _): &(&str, FontId, u32)| {
            let text = text.to_string();
            f.layout(text, font.clone(), egui::Color32::WHITE, width)
                .size()
                .y
        };
        fonts.iter().map(high).sum()
    });
    let at = content.center() - egui::vec2(width, high + 6.0) / 2.0;
    egui::Area::new(egui::Id::new("blaze_text_trouble"))
        .order(egui::Order::Background)
        .interactable(false)
        .fixed_pos(at)
        .show(ctx, |ui| {
            if ui.is_sizing_pass() {
                // The first time egui only measures, and the page would be empty for a frame.
                ctx.request_discard("the size of what's said");
            }
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.vertical_centered(|ui| {
                for (text, font, strength) in fonts {
                    let colour = page.foreground & !0xFF | strength;
                    let text = RichText::new(text)
                        .font(font)
                        .color(crate::text_page::over(page.background, colour));
                    ui.add(egui::Label::new(text).selectable(false).wrap());
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As on the Mac: in the middle of the page from its first frame on, and a click goes through it.
    #[test]
    fn a_page_without_text_says_why() {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        let content = egui::Rect::from_min_max(egui::pos2(300., 60.), egui::pos2(1000., 700.));
        for dark in [true, false] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 700.),
                )),
                ..Default::default()
            };
            let said = ("This isn't a text file", "Something else is in it.");
            let out = ctx.run(input, |ctx| trouble(ctx, dark, content, said));
            let drawn: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some((t.galley.text(), t.visual_bounding_rect())),
                    _ => None,
                })
                .collect();
            assert_eq!(
                [drawn[0].0, drawn[1].0],
                [said.0, said.1],
                "each once, in this order"
            );
            let both = drawn[0].1.union(drawn[1].1);
            let off = both.center() - content.center();
            assert!(off.length() < 3.0, "off by {off:?}");
            assert!(ctx
                .layer_id_at(content.center())
                .is_none_or(|l| l.order == egui::Order::Background));
        }
    }
}
