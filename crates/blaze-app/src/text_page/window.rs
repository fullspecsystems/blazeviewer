//! The text page in Blaze's window: when it's drawn, and what of the mouse is its.

use std::time::Instant;

use winit::event::WindowEvent;
use winit::keyboard::KeyCode;

use super::access::{Asked, Spoken};
use super::find::{Looker, Press};
use super::{TextPage, Window};
use crate::panels_ui::sides::{self, SideSwitch};
use crate::panels_ui::text_over::{FindField, HEAD};
use crate::text_menu;
use crate::App;
use blaze_app_core::text_file::markdown::Leads;
use blaze_app_core::text_file::pattern::How;
use blaze_app_core::AppCore;

/// Where the field in the corner looks for its words.
fn looker<'a>(page: &'a mut Option<TextPage>, core: &'a mut AppCore) -> Looker<'a> {
    match page {
        Some(page) => page.looker(core),
        None => Looker::Text(core),
    }
}

/// As the messages so far say it, and for somebody who has swapped the buttons, too.
#[cfg(windows)]
fn left_button_is_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_LBUTTON};
    // SAFETY: it only reads the state of a button.
    unsafe { GetKeyState(i32::from(VK_LBUTTON.0)) < 0 }
}

#[cfg(not(windows))]
fn left_button_is_down() -> bool {
    true
}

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
        let has_head = self.text_find.shown || self.core.text_sides().is_some();
        let scale = window.scale_factor() as f32;
        let window_now = Window {
            size: (size.width, size.height),
            scale,
            insets: self.content_insets_px(),
            head: if has_head {
                (HEAD * scale).round() as u32
            } else {
                0
            },
        };
        let listens = (self.egui_overlay.as_ref()).is_some_and(|o| o.screen_reader_listens());
        let page = self.text_page.as_mut()?;
        if self.pointer_over_panel {
            page.left();
        }
        let again = page.tick(&mut self.core, now);
        let said = page.said();
        let done = page.follow(&mut self.core, window_now);
        self.overlay_dirty |= said != page.said();
        if done.shown {
            self.overlay_dirty |=
                done.changed && self.text_find.follow(page.looker(&mut self.core));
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
        let (news, read_again) = page.read_out(&self.core, listens, done, now);
        self.overlay_dirty |= news;
        if !done.shown && self.text_find.focused {
            // Another kind of file: the keys are for going through the folder again.
            self.focus_finder(false);
        }
        match (again, read_again) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// The switch between a file's sides comes with the pointer where there's a picture below it.
    pub(crate) fn switch_hears(&mut self, event: &WindowEvent) {
        let (x, y, mouse) = match event {
            // Windows also says so when nobody has moved it, as after another window has gone.
            WindowEvent::CursorMoved { position, .. }
                if self.last_pointer != Some((position.x, position.y)) =>
            {
                (position.x, position.y, true)
            }
            WindowEvent::Touch(touch) => (touch.location.x, touch.location.y, false),
            WindowEvent::CursorLeft { .. } => return self.side_near.left(),
            _ => return,
        };
        let Some(window) = &self.window else {
            return;
        };
        let (size, insets) = (window.inner_size(), self.core.content_insets);
        let scale = self.core.viewport.scale_factor.max(0.1);
        let point = |x: f32, y: f32| egui::pos2(x, y) / scale;
        let photo = egui::Rect::from_min_max(
            point(insets.left as f32, insets.top as f32),
            point(size.width as f32, size.height as f32),
        );
        let at = point(x as f32, y as f32);
        let overlay = self.egui_overlay.as_ref().filter(|_| mouse);
        let on = overlay.map(|o| o.is_over(sides::area(), x, y));
        self.side_near.moved(at, photo, on, Instant::now());
    }

    /// Bring that switch, or take it away. Returns when the pointer will have rested, if that's what it goes by.
    pub(crate) fn follow_sides(&mut self, now: Instant) -> Option<Instant> {
        let all = self.core.text_sides();
        let text = self.core.text_presented();
        let over_a_picture = all.is_some_and(|sides| !sides::stays(&sides, text));
        if let Some(overlay) = self.egui_overlay.as_ref().filter(|_| over_a_picture) {
            let scale = f64::from(self.core.viewport.scale_factor.max(0.1));
            (self.side_near).look(|at| {
                let (x, y) = (f64::from(at.x) * scale, f64::from(at.y) * scale);
                overlay.is_over(sides::area(), x, y)
            });
        }
        let near = self.side_near.is(now);
        let shown = all.filter(|_| !over_a_picture || near);
        let was = std::mem::replace(&mut self.sides_shown, shown);
        self.overlay_dirty |= was != shown;
        // It comes and goes with its file at once, and only the pointer makes it fade.
        if std::mem::replace(&mut self.had_sides, all.is_some()) && all.is_some() {
            self.side_fade.edge(shown.is_some(), now);
        } else {
            self.side_fade.at_once(shown.is_some());
        }
        self.side_near.until(now).filter(|_| over_a_picture)
    }

    pub(crate) fn side_switch(&self) -> Option<SideSwitch> {
        let keys = || crate::menu::text_source_keys(&self.core.keymap);
        let with_keys = |sides| SideSwitch {
            sides,
            keys: keys(),
        };
        self.sides_shown.map(with_keys)
    }

    /// What a screen reader has of the text.
    pub(crate) fn text_read(&self) -> Option<&std::rc::Rc<Spoken>> {
        self.text_page.as_ref()?.read()
    }

    /// The fingers that are down began on another text, or on something else before a text came. They do nothing to what's there now.
    pub(crate) fn fingers_are_astray(&self) -> bool {
        let Some(page) = &self.text_page else {
            return false;
        };
        (self.touch.on_text || page.is_shown()) && !page.has_fingers(&self.core)
    }

    /// The keys aren't Browse's or those of a field, so a screen reader is in the text.
    pub(crate) fn text_has_keys(&self) -> bool {
        !self.browse_has_keys() && !self.types_in_a_field()
    }

    fn browse_has_keys(&self) -> bool {
        crate::browse_pane::kind().is_some()
            && self.core.browse_on_screen()
            && self.core.browse_view().has_keys
    }

    /// Do what a screen reader has asked of the text.
    pub(crate) fn answer_reader(&mut self, all: Vec<Asked>) {
        for asked in all {
            if asked == Asked::Keys {
                self.core.browse_take_keys(false);
                if self.text_find.focused {
                    self.focus_finder(false);
                }
            }
            let page = self.text_page.as_mut();
            if let Some(link) = page.and_then(|p| p.answer(&mut self.core, asked)) {
                self.follow_text_link(&link);
            }
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }

    /// The left button over the page. Returns whether it was the page's.
    pub(crate) fn text_button(&mut self, pressed: bool) -> bool {
        let shift = self.core.mods.shift;
        let Some(page) = self.text_page.as_mut() else {
            return false;
        };
        if !pressed {
            let (had, link) = page.release(self.last_pointer);
            if let Some(link) = link {
                self.follow_text_link(&link);
            }
            return had;
        }
        let Some((x, y)) = self.last_pointer else {
            return false;
        };
        page.press(&mut self.core, x, y, shift, Instant::now())
    }

    /// The window has lost the mouse.
    pub(crate) fn text_lets_go(&mut self) {
        if let Some(page) = self.text_page.as_mut() {
            page.cancel();
        }
    }

    /// A link in a Markdown page leads to the browser or the mail program, to a heading, or to a file, which the core opens.
    fn follow_text_link(&mut self, link: &str) {
        match self.core.follow_link(link) {
            Leads::Out(to) => {
                #[cfg(windows)]
                crate::reveal::open_uri(&to);
                #[cfg(not(windows))]
                let _ = webbrowser::open(&to);
            }
            Leads::Here(heading) => {
                if let Some(page) = self.text_page.as_mut() {
                    page.go_to(&heading);
                }
            }
            Leads::Block(n) => {
                if let Some(page) = self.text_page.as_mut() {
                    page.go_to_block(n);
                }
            }
            Leads::File(_) | Leads::Nowhere => {}
        }
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// The mouse is on a link in the page.
    pub(crate) fn text_has_a_link_there(&self) -> bool {
        self.text_page.as_ref().is_some_and(|p| p.is_on_link())
    }

    /// The mouse is somewhere else. Returns whether the page holds it.
    pub(crate) fn text_moved(&mut self, x: f64, y: f64) -> bool {
        if self.text_page.as_ref().is_some_and(|p| p.is_held()) && !left_button_is_down() {
            // A menu had the mouse when it came up, and winit says nothing about that.
            self.text_lets_go();
        }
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
        let part = self.core.finds_in_a_part();
        let finder = &mut self.text_find;
        Some(FindField {
            part,
            words: finder.words.clone(),
            said: finder.said(part),
            finds: finder.finds(),
            focused: finder.focused,
            anew: std::mem::take(&mut finder.anew),
            how: finder.how,
            wrong: finder.wrong(),
        })
    }

    /// Give that field the keys, or take them back.
    pub(crate) fn focus_finder(&mut self, on: bool) {
        if on {
            self.focus_search(false);
            self.browse_lets_go();
        }
        self.text_find.focused = on;
        self.unseen.expects();
        self.allow_ime();
        self.overlay_dirty = true;
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn open_finder(&mut self) {
        self.text_find
            .open(looker(&mut self.text_page, &mut self.core));
        self.focus_finder(true);
    }

    /// What View > Text says now. `None`: no text is on the screen, and no picture of one.
    pub(crate) fn text_menu_state(&self) -> Option<text_menu::State> {
        text_menu::State::of(&self.core, self.text_find.finds())
    }

    /// Whether View > Text and Rotate still say what's true. If not, they're filled again when somebody opens the menu.
    pub(crate) fn refresh_text_menu(&mut self) {
        let Some(items) = self.text_menu.as_ref() else {
            return;
        };
        let now = self.text_menu_state();
        let keys = match now {
            Some(_) => crate::menu::text_source_keys(&self.core.keymap),
            None => String::new(),
        };
        let now = Some((now, keys));
        if self.text_menu_shows == now {
            return;
        }
        if let Some((state, keys)) = now.clone() {
            let items = items.clone();
            let fill = move || items.show(state.as_ref(), &keys);
            #[cfg(windows)]
            crate::menu_native::before_opening(fill);
            #[cfg(not(windows))]
            fill();
        }
        self.text_menu_shows = now;
    }

    pub(crate) fn run_text_command(&mut self, command: text_menu::Command) {
        // The menu may have been opened over another file. The picture of a text has Show Source, and the core knows about that one.
        if !self.text_is_shown() && command != text_menu::Command::Source {
            return;
        }
        match command {
            text_menu::Command::Find => self.open_finder(),
            text_menu::Command::FindNext => self.find_next(false),
            text_menu::Command::FindPrevious => self.find_next(true),
            _ => text_menu::run(&mut self.core, command),
        }
        self.overlay_dirty = true;
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    pub(crate) fn find_next(&mut self, back: bool) {
        if let Some(page) = self.text_page.as_mut() {
            page.finds_again();
        }
        looker(&mut self.text_page, &mut self.core).next(back);
    }

    pub(crate) fn find_typed(&mut self, words: String) {
        let text = looker(&mut self.text_page, &mut self.core);
        self.text_find.typed(text, words);
    }

    /// One of the two buttons beside the field.
    pub(crate) fn find_by(&mut self, how: How) {
        let text = looker(&mut self.text_page, &mut self.core);
        self.text_find.looks(text, how);
    }

    pub(crate) fn close_finder(&mut self) {
        self.text_find
            .close(looker(&mut self.text_page, &mut self.core));
        self.focus_finder(false);
    }

    /// Ctrl+F looks for words in the text on the screen, unless somebody is at work in Browse. While the field is there, some keys are
    /// its own. `None`: this key has nothing to do with it. Otherwise, whether it's taken, or still the app's.
    pub(crate) fn finder_takes(&mut self, code: KeyCode, alt_gr: bool) -> Option<bool> {
        if !self.text_is_shown() {
            return None;
        }
        let mods = self.core.mods;
        let browse_has_keys = self.browse_has_keys();
        if code == KeyCode::KeyF
            && mods.ctrl
            && !(mods.alt || mods.shift || mods.logo)
            && !browse_has_keys
        {
            self.open_finder();
            return Some(true);
        }
        match self.text_find.press(code, mods, alt_gr) {
            Press::App => return self.text_find.focused.then_some(false),
            Press::Field => {}
            Press::Next => self.find_next(false),
            Press::Previous => self.find_next(true),
            Press::Close => self.close_finder(),
        }
        self.overlay_dirty = true;
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        Some(true)
    }
}
