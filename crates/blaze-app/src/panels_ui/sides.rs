//! The switch between a file's picture or page and the source it's made from (task #173): an `.svg`, a `.scad`, Markdown, JSON and the `.nfo` of a group. A
//! file that a program has squeezed into a few endless lines has a formatted side as well. The Mac's is `SourceSwitch.swift`.
//!
//! Over a text it has its own room above the lines, [`text_over::HEAD`]. A picture would be covered by it, so there it comes only while the pointer is near the
//! top, and goes when the pointer rests (the owner, 2027-01-01). On the switch itself the pointer may rest as long as somebody thinks.

use std::time::{Duration, Instant};

use blaze_app_core::app_core_impl::text_forms::{Side, Sides};
use blaze_ui::icon::Icon;
use blaze_ui::{Palette, Segment};
use egui::{Align2, Rect};

use super::{text_over, PanelAction, EDGE};

/// What the switch shows, as the shell has it.
#[derive(Clone, Debug, PartialEq)]
pub struct SideSwitch {
    pub sides: Sides,
    /// Show Source's keys.
    pub keys: String,
}

impl SideSwitch {
    fn each(&self) -> Vec<Segment<'static, Side>> {
        let Sides {
            preview,
            formatted,
            picture,
            raw,
            ..
        } = self.sides;
        let (source, its) = match raw {
            true => ("RAW", Icon::Camera),
            false => ("Source", Icon::Code),
        };
        let sign = if picture {
            Icon::Image
        } else {
            Icon::FileLines
        };
        [
            preview.then_some((Side::Preview, "Preview", sign)),
            formatted.then_some((Side::Formatted, "Formatted", Icon::Indented)),
            Some((Side::Source, source, its)),
        ]
        .into_iter()
        .flatten()
        .map(|(value, label, icon)| Segment {
            value,
            label,
            icon: Some(icon),
            tip: "",
        })
        .collect()
    }

    /// The keys go between the two that a file has. With three they lead from the picture to the text and back. The side that's there says nothing.
    fn tip(&self, side: Side, label: &str) -> String {
        if side == self.sides.now {
            return String::new();
        }
        let all = self.sides.preview && self.sides.formatted;
        match self.keys.as_str() {
            "" => format!("Show {label}"),
            _ if all && side != Side::Preview => format!("Show {label}"),
            keys => format!("Show {label} ({keys})"),
        }
    }
}

/// How much room is left for it at the top of the picture or the text.
pub(super) struct Room {
    pub photo: Rect,
    /// Where a panel at the left ends, and one at the right begins.
    pub free: egui::Rangef,
    /// What's at the right is the field for words, which goes when somebody is done with it.
    pub beside_find: bool,
}

impl Room {
    /// Where the switch begins: in the middle, and beside that only as far as it has to. `None`: there's no room as long as the field is there.
    fn left_of(&self, wide: f32) -> Option<f32> {
        let gap = EDGE / 2.0;
        let (least, most) = (self.free.min + gap, self.free.max - gap - wide);
        if most < least {
            return (!self.beside_find).then_some(least);
        }
        Some((self.photo.center().x - wide / 2.0).clamp(least, most))
    }
}

const AREA: &str = "blaze_side_switch";

/// Its area, for whoever asks what the pointer is on.
pub fn area() -> egui::Id {
    egui::Id::new(AREA)
}

pub(super) fn switch(
    ctx: &egui::Context,
    p: &Palette,
    (alpha, fade): (u8, f32),
    room: &Room,
    it: &SideSwitch,
    actions: &mut Vec<PanelAction>,
) {
    /// With the panel's edge it's as high as the Mac's.
    const HIGH: f32 = 28.0;
    const PAD: f32 = 1.0;
    let tips: Vec<String> = (it.each().iter())
        .map(|s| it.tip(s.value, s.label))
        .collect();
    let mut each = it.each();
    for (segment, tip) in each.iter_mut().zip(&tips) {
        segment.tip = tip;
    }
    let wide = blaze_ui::segment_widths(ctx, &each).iter().sum::<f32>() + 2.0 * PAD;
    let Some(left) = room.left_of(wide) else {
        return;
    };
    // The same middle as the field's.
    let top = room.photo.top() + EDGE / 2.0 + (text_over::FIND_HEIGHT - HIGH) / 2.0 - PAD;
    super::sdf_panel(
        ctx,
        p,
        alpha,
        AREA,
        Align2::LEFT_TOP,
        egui::pos2(left, top) - ctx.screen_rect().left_top(),
        f32::INFINITY,
        8.0,
        egui::Margin::same(PAD),
        fade,
        |ui| {
            // Stronger than in a dialog, as there may be any picture around it.
            let fill = blaze_ui::chosen_in_panel(p);
            let (_, chosen) = blaze_ui::segments(ui, p, it.sides.now, &each, HIGH, fill);
            actions.extend(chosen.map(PanelAction::ShowSide));
        },
    );
}

/// Whether the switch is there without the pointer, as it has room of its own. Also while the text is still on its way. Both sides of a RAW photo are pictures.
pub fn stays(sides: &Sides, text: bool) -> bool {
    !sides.raw && (sides.now != Side::Preview || text)
}

/// When the pointer was last moved near the switch's place, and whether it's on the switch.
#[derive(Default)]
pub struct Near(Option<Seen>);

struct Seen {
    when: Instant,
    at: egui::Pos2,
    /// `None`: a finger, which is never on it.
    on: Option<bool>,
}

impl Near {
    /// It rests somewhere on the picture, and somebody looks at what's there.
    const REST: Duration = Duration::from_millis(2500);
    const WIDE: f32 = 560.0;
    const BELOW: f32 = 120.0;

    /// `at`: in points, as `photo`. The bars above the picture belong to what's near. `on`: the mouse is on the switch, `None` for a finger.
    pub fn moved(&mut self, at: egui::Pos2, photo: Rect, on: Option<bool>, when: Instant) {
        let near =
            at.y < photo.top() + Self::BELOW && (at.x - photo.center().x).abs() <= Self::WIDE / 2.0;
        self.0 = (near || on == Some(true)).then_some(Seen { when, at, on });
    }

    /// The mouse may have been at its place before the switch came, and nobody moves it since. It went away under the mouse then (Armin, 2027-01-01).
    pub fn look(&mut self, on_it: impl FnOnce(egui::Pos2) -> bool) {
        if let Some(seen) = self.0.as_mut().filter(|seen| seen.on == Some(false)) {
            seen.on = Some(on_it(seen.at));
        }
    }

    pub fn left(&mut self) {
        self.0 = None;
    }

    pub fn is(&self, now: Instant) -> bool {
        (self.0.as_ref()).is_some_and(|s| s.on == Some(true) || s.when + Self::REST > now)
    }

    /// When it won't be near any more, if nobody moves it.
    pub fn until(&self, now: Instant) -> Option<Instant> {
        let seen = self.0.as_ref().filter(|s| s.on != Some(true))?;
        Some(seen.when + Self::REST).filter(|&end| end > now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Rangef};

    fn switch_of(preview: bool, formatted: bool, now: Side, picture: bool) -> SideSwitch {
        let sides = Sides {
            preview,
            formatted,
            now,
            picture,
            raw: false,
        };
        SideSwitch {
            sides,
            keys: "Ctrl+U".into(),
        }
    }

    fn all_three() -> SideSwitch {
        switch_of(true, true, Side::Preview, true)
    }

    #[test]
    fn it_has_the_sides_that_the_file_has() {
        let labels = |it: &SideSwitch| it.each().iter().map(|s| s.label).collect::<Vec<_>>();
        let page = switch_of(true, false, Side::Preview, false);
        assert_eq!(labels(&page), ["Preview", "Source"]);
        assert!(page.each()[0].icon == Some(Icon::FileLines), "a page");
        let json = switch_of(false, true, Side::Source, false);
        assert_eq!(labels(&json), ["Formatted", "Source"]);
        let drawing = all_three();
        assert_eq!(labels(&drawing), ["Preview", "Formatted", "Source"]);
        assert!(drawing.each()[0].icon == Some(Icon::Image), "a picture");
        // The keys are said where they lead.
        assert_eq!(page.tip(Side::Source, "Source"), "Show Source (Ctrl+U)");
        assert_eq!(page.tip(Side::Preview, "Preview"), "", "it's there");
        assert_eq!(drawing.tip(Side::Source, "Source"), "Show Source");
        let text = switch_of(true, true, Side::Source, true);
        let back = text.tip(Side::Preview, "Preview");
        assert_eq!(back, "Show Preview (Ctrl+U)");
    }

    /// A RAW photo has the camera's picture and the developed one (task #459). Neither has room for the switch beside it, so it goes with the pointer.
    #[test]
    fn a_raw_photo_has_its_own_words() {
        for now in [Side::Preview, Side::Source] {
            let mut photo = switch_of(true, false, now, true);
            photo.sides.raw = true;
            let labels: Vec<_> = photo.each().iter().map(|s| s.label).collect();
            assert_eq!(labels, ["Preview", "RAW"]);
            assert!(!stays(&photo.sides, false));
            let (there, other) = match now {
                Side::Preview => ("Preview", (Side::Source, "RAW")),
                _ => ("RAW", (Side::Preview, "Preview")),
            };
            assert_eq!(
                photo.tip(other.0, other.1),
                format!("Show {} (Ctrl+U)", other.1)
            );
            assert_eq!(photo.tip(now, there), "");
        }
    }

    /// In the middle of the picture, and only as far beside that as a panel makes it go. Beside the field for words it goes when there's no room for both.
    #[test]
    fn it_gives_way_to_what_is_beside_it() {
        let at = |free: Rangef, beside_find| {
            let photo = Rect::from_min_max(pos2(200., 60.), pos2(1200., 800.));
            let room = Room {
                photo,
                free,
                beside_find,
            };
            room.left_of(300.)
        };
        assert_eq!(at(Rangef::new(200., 1200.), false), Some(550.));
        assert_eq!(at(Rangef::new(200., 800.), true), Some(488.));
        assert_eq!(at(Rangef::new(600., 1200.), false), Some(612.));
        assert_eq!(at(Rangef::new(200., 510.), true), None);
        assert_eq!(at(Rangef::new(200., 510.), false), Some(212.));
    }

    #[test]
    fn it_comes_with_the_pointer_and_goes_when_that_rests() {
        let photo = Rect::from_min_max(pos2(200., 60.), pos2(1200., 800.));
        let (mut near, t0) = (Near::default(), Instant::now());
        let later = |ms| t0 + Duration::from_millis(ms);
        assert!(!near.is(t0));
        near.moved(pos2(700., 100.), photo, Some(false), t0);
        assert!(near.is(later(2499)));
        assert_eq!(near.until(later(2499)), Some(later(2500)));
        assert!(!near.is(later(2500)), "it rests");
        assert_eq!(near.until(later(2500)), None);
        near.moved(pos2(710., 20.), photo, Some(false), later(3000));
        assert!(near.is(later(5000)), "on the toolbar");
        near.moved(pos2(710., 181.), photo, Some(false), later(5100));
        assert!(!near.is(later(5100)), "down in the picture");
        near.moved(pos2(419., 100.), photo, Some(false), later(5200));
        assert!(!near.is(later(5200)), "in the corner");
        near.moved(pos2(421., 100.), photo, Some(false), later(5300));
        near.left();
        assert!(!near.is(later(5300)), "out of the window");
    }

    /// Somebody who reads its three words, or waits for what it says about itself, doesn't lose it under the mouse.
    #[test]
    fn it_stays_while_the_pointer_is_on_it() {
        let photo = Rect::from_min_max(pos2(200., 60.), pos2(1200., 800.));
        let (mut near, t0) = (Near::default(), Instant::now());
        let later = |ms| t0 + Duration::from_millis(ms);
        near.moved(pos2(700., 90.), photo, Some(true), t0);
        assert!(near.is(later(60_000)));
        assert_eq!(near.until(later(1000)), None, "nothing to wake up for");
        // Beside Details it can be far from the middle.
        near.moved(pos2(300., 90.), photo, Some(true), later(61_000));
        assert!(near.is(later(90_000)));
        near.moved(pos2(700., 130.), photo, Some(false), later(91_000));
        assert!(near.is(later(93_000)));
        assert!(!near.is(later(93_500)), "beside it, it rests as before");
    }

    /// It comes where the mouse already is, and nobody moves that.
    #[test]
    fn it_stays_if_it_comes_under_the_pointer() {
        let photo = Rect::from_min_max(pos2(200., 60.), pos2(1200., 800.));
        let t0 = Instant::now();
        let after = |on, there: bool| {
            let mut near = Near::default();
            near.moved(pos2(700., 90.), photo, on, t0);
            near.look(|at| {
                assert_eq!(at, pos2(700., 90.));
                there
            });
            near.is(t0 + Near::REST)
        };
        assert!(after(Some(false), true));
        assert!(!after(Some(false), false), "beside it");
        assert!(!after(None, true), "a finger that has gone again");
        Near::default().look(|_| panic!("nothing is near"));
    }

    #[test]
    fn over_a_text_it_stays() {
        let sides = |now| switch_of(true, false, now, true).sides;
        assert!(!stays(&sides(Side::Preview), false), "over a picture");
        assert!(stays(&sides(Side::Source), false), "its text is on the way");
        assert!(stays(&sides(Side::Preview), true), "a page");
    }

    /// A click on a side that isn't shown asks for it, with the real panel, from its first frame's place.
    #[test]
    fn a_click_turns_it() {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.0);
        blaze_ui::install_fonts(&ctx);
        let photo = Rect::from_min_max(pos2(0., 60.), pos2(1000., 700.));
        let it = all_three();
        let wide: Vec<f32> = blaze_ui_widths(&ctx, &it);
        let total: f32 = wide.iter().sum();
        let click = |x: f32| {
            let mut actions = Vec::new();
            let at = pos2(
                500. - total / 2. + x,
                60. + 12. + text_over::FIND_HEIGHT / 2.,
            );
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let frames = [
                vec![egui::Event::PointerMoved(at)],
                vec![button(true)],
                vec![button(false)],
            ];
            for events in frames {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_max(pos2(0., 0.), photo.max)),
                    events,
                    ..Default::default()
                };
                let room = Room {
                    photo,
                    free: photo.x_range(),
                    beside_find: false,
                };
                let p = Palette::new(true);
                let _ = ctx.run(input, |ctx| {
                    switch(ctx, &p, (230, 1.0), &room, &it, &mut actions)
                });
            }
            actions
        };
        assert!(click(wide[0] / 2.).is_empty(), "it's on the screen already");
        let formatted = click(wide[0] + wide[1] / 2.);
        assert!(matches!(
            formatted[..],
            [PanelAction::ShowSide(Side::Formatted)]
        ));
        let source = click(total - wide[2] / 2.);
        assert!(matches!(source[..], [PanelAction::ShowSide(Side::Source)]));
    }

    fn blaze_ui_widths(ctx: &egui::Context, it: &SideSwitch) -> Vec<f32> {
        let mut wide = Vec::new();
        let _ = ctx.run(Default::default(), |ctx| {
            wide = blaze_ui::segment_widths(ctx, &it.each());
        });
        wide
    }
}
