//! The text page in Blaze's window: when it's drawn, and what of the mouse is its.

use std::time::Instant;

use winit::keyboard::KeyCode;

use super::find::Press;
use super::{TextPage, Window};
use crate::panels_ui::text_over::FindField;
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
        if done.shown {
            self.overlay_dirty |= done.changed && self.text_find.follow(&mut self.core);
        }
        if done.shown && (done.changed || !self.core.text_page_lies()) {
            if let Some(of) = page.of() {
                self.core.lay_text_page(page.target(), of, done.legible);
            }
            window.request_redraw();
        } else if done.changed {
            self.core.take_text_page_away();
            window.request_redraw();
        }
        if !done.shown && self.text_find.focused {
            // Another kind of file: the keys are for going through the folder again.
            self.focus_finder(false);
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

    /// Somebody is typing in a field that the overlay draws.
    pub(crate) fn types_in_a_field(&self) -> bool {
        self.search.focused || self.text_find.focused
    }

    /// The field for words to look for, if it's there.
    pub(crate) fn find_field(&mut self) -> Option<FindField> {
        if !self.text_find.shown || !self.text_is_shown() {
            return None;
        }
        let finder = &mut self.text_find;
        Some(FindField {
            words: finder.words.clone(),
            said: finder.said(),
            finds: finder.finds(),
            focused: finder.focused,
            anew: std::mem::take(&mut finder.anew),
        })
    }

    /// Give that field the keys, or take them back.
    pub(crate) fn focus_finder(&mut self, on: bool) {
        if on {
            self.focus_search(false);
        }
        self.text_find.focused = on;
        self.allow_ime();
        self.overlay_dirty = true;
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    pub(crate) fn close_finder(&mut self) {
        self.text_find.close(&mut self.core);
        self.focus_finder(false);
    }

    /// Ctrl+F looks for words in the text on the screen, unless somebody is at work in Browse. While the field is there, some keys are
    /// its own. `None`: this key has nothing to do with it. Otherwise, whether it's taken, or still the app's.
    pub(crate) fn finder_takes(&mut self, code: KeyCode, alt_gr: bool) -> Option<bool> {
        if !self.text_is_shown() {
            return None;
        }
        let mods = self.core.mods;
        let browse_has_keys = crate::browse_pane::kind().is_some()
            && self.core.browse_on_screen()
            && self.core.browse_view().has_keys;
        if code == KeyCode::KeyF
            && mods.ctrl
            && !(mods.alt || mods.shift || mods.logo)
            && !browse_has_keys
        {
            self.text_find.open(&mut self.core);
            self.focus_finder(true);
            return Some(true);
        }
        match self.text_find.press(code, mods, alt_gr) {
            Press::App => return self.text_find.focused.then_some(false),
            Press::Field => {}
            Press::Next => self.core.text_find_next(false),
            Press::Previous => self.core.text_find_next(true),
            Press::Close => self.close_finder(),
        }
        self.overlay_dirty = true;
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        Some(true)
    }
}
