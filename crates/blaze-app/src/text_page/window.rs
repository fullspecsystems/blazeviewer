//! The text page in Blaze's window: when it's drawn, and what of the mouse is its.

use std::time::Instant;

use super::{TextPage, Window};
use crate::App;

impl App {
    /// The text on the screen now has its page here.
    pub(crate) fn text_is_shown(&self) -> bool {
        self.text_page.as_ref().is_some_and(|p| p.is_shown())
    }

    /// What's said on the page in place of a text.
    pub(crate) fn text_said(&self) -> Option<(&'static str, &'static str)> {
        self.text_page.as_ref()?.said()
    }

    /// Draw the page if it's another one now, and hand it to the renderer. Returns when to come back.
    pub(crate) fn update_text_page(&mut self, now: Instant) -> Option<Instant> {
        if self.text_page.is_none() {
            // Most people look at photos, and never need one.
            if !self.core.text_presented() {
                return None;
            }
            let device = self.core.renderer.as_ref()?.device();
            self.text_page = Some(TextPage::new(device, self.wake.clone()));
        }
        let window = self.window.as_ref()?.clone();
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return None;
        }
        let window_now = Window {
            size: (size.width, size.height),
            scale: window.scale_factor() as f32,
            insets: self.content_insets_px(),
        };
        let page = self.text_page.as_mut()?;
        let again = page.tick(&mut self.core, now);
        let said = page.said();
        let done = page.follow(&mut self.core, window_now);
        self.overlay_dirty |= said != page.said();
        if done.changed {
            if let Some(renderer) = self.core.renderer.as_mut() {
                renderer.set_page_layer(done.shown.then(|| page.target()));
            }
            window.request_redraw();
        }
        again
    }

    /// The left button over the page. Returns whether it was the page's.
    pub(crate) fn text_button(&mut self, pressed: bool) -> bool {
        let shift = self.core.mods.shift;
        let Some(page) = self.text_page.as_mut() else {
            return false;
        };
        if !pressed {
            return page.release();
        }
        let Some((x, y)) = self.last_pointer else {
            return false;
        };
        page.press(&mut self.core, x, y, shift, Instant::now())
    }

    /// The mouse is somewhere else. Returns whether the page holds it.
    pub(crate) fn text_moved(&mut self, x: f64, y: f64) -> bool {
        match self.text_page.as_mut() {
            Some(page) => page.moved(&mut self.core, x, y, Instant::now()),
            None => false,
        }
    }

    /// Whether the mouse points into the text there.
    pub(crate) fn text_is_under(&self, (x, y): (f64, f64)) -> bool {
        self.text_page.as_ref().is_some_and(|p| p.is_text_at(x, y))
    }
}
