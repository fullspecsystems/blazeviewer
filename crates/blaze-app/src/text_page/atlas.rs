//! The pictures of all letters on the page, side by side in one texture, so that a page is drawn in one go.

use std::collections::HashMap;

use super::fonts::Opened;
use blaze_hud::text_lines::{GlyphKey, Ink, Picture};
use blaze_ui::icon::{white_rgba, Icon};
use egui::epaint::{ColorImage, ImageDelta};
use egui::{pos2, Color32, Rect, TextureOptions};

/// Room for a few thousand letters of the usual size.
pub const SIDE: usize = 2048;
/// Letters don't touch, and the first pixels are white, for plain areas.
const GAP: usize = 1;

/// Where a letter's picture is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub uv: Rect,
    pub width: f32,
    pub height: f32,
    pub left: i32,
    pub top: i32,
    /// It has its own colours.
    pub own: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    /// The font's number and its own key.
    Letter(u32, GlyphKey),
    /// The round end of a scroll bar, so many pixels wide.
    Disc(u32),
    /// One of our own signs, so many pixels wide and high.
    Sign(Icon, u32),
}

pub struct Atlas {
    slots: HashMap<Key, Option<Slot>>,
    /// Where the next one goes, and the height of its row.
    at: (usize, usize),
    tall: usize,
    /// What the graphics card doesn't have yet.
    new: Vec<ImageDelta>,
    dark: bool,
    full: bool,
}

impl Atlas {
    pub fn new(dark: bool) -> Self {
        let mut all = ColorImage::new([SIDE, SIDE], Color32::TRANSPARENT);
        for y in 0..2 {
            for x in 0..2 {
                all.pixels[y * SIDE + x] = Color32::WHITE;
            }
        }
        Atlas {
            slots: HashMap::new(),
            at: (2 + GAP, 0),
            tall: 2,
            new: vec![ImageDelta::full(all, TextureOptions::NEAREST)],
            dark,
            full: false,
        }
    }

    /// There wasn't room for a letter. Begin again with those that are on the page now.
    pub fn is_full(&self) -> bool {
        self.full
    }

    pub fn is_dark(&self) -> bool {
        self.dark
    }

    pub fn take_new(&mut self) -> Vec<ImageDelta> {
        std::mem::take(&mut self.new)
    }

    pub fn letter(&mut self, from: &mut Opened, key: GlyphKey) -> Option<Slot> {
        let known = Key::Letter(from.number, key);
        if let Some(slot) = self.slots.get(&known) {
            return *slot;
        }
        let picture = from.font.picture(key);
        self.put(known, picture)
    }

    pub fn disc(&mut self, wide: u32) -> Option<Slot> {
        if let Some(slot) = self.slots.get(&Key::Disc(wide)) {
            return *slot;
        }
        let middle = wide as f32 / 2.0;
        let cover = |n: u32| {
            let (x, y) = ((n % wide) as f32 + 0.5, (n / wide) as f32 + 0.5);
            let far = ((x - middle).powi(2) + (y - middle).powi(2)).sqrt();
            ((middle - far + 0.5).clamp(0.0, 1.0) * 255.0) as u8
        };
        let picture = Picture {
            left: 0,
            top: 0,
            width: wide as usize,
            height: wide as usize,
            ink: Ink::Coverage((0..wide * wide).map(cover).collect()),
        };
        self.put(Key::Disc(wide), (wide > 0).then_some(picture))
    }

    pub fn sign(&mut self, icon: Icon, wide: u32) -> Option<Slot> {
        if let Some(slot) = self.slots.get(&Key::Sign(icon, wide)) {
            return *slot;
        }
        let rgba = white_rgba(icon, wide);
        let picture = rgba.map(|rgba| Picture {
            left: 0,
            top: 0,
            width: wide as usize,
            height: wide as usize,
            ink: Ink::Coverage(rgba.chunks_exact(4).map(|p| p[3]).collect()),
        });
        self.put(Key::Sign(icon, wide), picture)
    }

    fn put(&mut self, key: Key, picture: Option<Picture>) -> Option<Slot> {
        let Some(picture) = picture else {
            self.slots.insert(key, None);
            return None;
        };
        let (width, height) = (picture.width, picture.height);
        if self.at.0 + width > SIDE {
            self.at = (0, self.at.1 + self.tall + GAP);
            self.tall = 0;
        }
        if width > SIDE || self.at.1 + height > SIDE {
            self.full = true;
            return None;
        }
        let (x, y) = self.at;
        self.at.0 += width + GAP;
        self.tall = self.tall.max(height);
        let own = matches!(picture.ink, Ink::Own(_));
        let pixels = match &picture.ink {
            Ink::Coverage(cover) => {
                let curve = curve(self.dark);
                let of = |c: &u8| {
                    let a = curve[usize::from(*c)];
                    Color32::from_rgba_premultiplied(a, a, a, a)
                };
                cover.iter().map(of).collect()
            }
            Ink::Own(rgba) => rgba
                .chunks_exact(4)
                .map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]))
                .collect(),
        };
        let image = ColorImage {
            size: [width, height],
            pixels,
        };
        self.new
            .push(ImageDelta::partial([x, y], image, TextureOptions::NEAREST));
        let part = |n: usize| n as f32 / SIDE as f32;
        let slot = Slot {
            uv: Rect::from_min_max(
                pos2(part(x), part(y)),
                pos2(part(x + width), part(y + height)),
            ),
            width: width as f32,
            height: height as f32,
            left: picture.left,
            top: picture.top,
            own,
        };
        self.slots.insert(key, Some(slot));
        Some(slot)
    }
}

/// The edges of letters are mixed in linear light, where half a pixel of black on white is far too pale. This gives them the weight that
/// they have in other programs, on either page.
pub fn curve(dark: bool) -> [u8; 256] {
    std::array::from_fn(|n| {
        let a = n as f32 / 255.0;
        let a = if dark {
            a.powf(0.9)
        } else {
            1.0 - (1.0 - a).powf(2.0)
        };
        (a * 255.0).round() as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_lie_side_by_side_until_there_is_no_room() {
        let mut atlas = Atlas::new(true);
        assert_eq!(atlas.take_new().len(), 1, "the empty texture itself");
        let mut all: Vec<Slot> = Vec::new();
        for wide in 1..400 {
            let Some(slot) = atlas.disc(wide) else { break };
            assert_eq!(atlas.disc(wide), Some(slot), "the same one again");
            for other in &all {
                let both = other.uv.intersect(slot.uv);
                assert!(both.width() <= 0.0 || both.height() <= 0.0);
            }
            all.push(slot);
        }
        assert!(all.len() > 100 && atlas.is_full());
        assert_eq!(atlas.take_new().len(), all.len());
        assert!(all.iter().all(|s| s.uv.max.x <= 1.0 && s.uv.max.y <= 1.0));
    }

    #[test]
    fn full_and_empty_pixels_stay_so() {
        for dark in [true, false] {
            let curve = curve(dark);
            assert_eq!((curve[0], curve[255]), (0, 255));
            assert!(curve.windows(2).all(|w| w[0] <= w[1]));
        }
    }
}
