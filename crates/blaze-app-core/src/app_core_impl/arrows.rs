//! The arrow keys on a photo (task #242), and the tip for a key that does nothing.
//!
//! ← and → pan when there's something to pan sideways and change photos when there isn't, the
//! rule a video already used for seek or pan. What a press means is decided when it goes down
//! and lasts until the key comes up, so a pan never runs on into the next photo.

use super::*;

impl AppCore {
    /// A pan key went down.
    pub(super) fn pan_press(&mut self, key: BlazeKey, action: Action) {
        if let Some(nav) = self.arrow_nav(action) {
            self.nav_start(key, nav);
            return;
        }
        if self.arrow_does_something(action) {
            self.held.insert(key, action);
        } else {
            // Not held either. At the end of a video a forward seek would land a moment before
            // the end, paused, and Space would then play that moment instead of moving on.
            self.dead_press();
        }
    }

    /// The photo step ← or → takes here, or `None` where it pans, seeks or turns a model.
    fn arrow_nav(&self, action: Action) -> Option<Action> {
        let nav = match action {
            Action::PanLeft => Action::Prev,
            Action::PanRight => Action::Next,
            _ => return None,
        };
        let taken = self.displayed_movie().is_some()
            || self.arrows_turn_a_model()
            || self.pannable_horizontally();
        (!taken).then_some(nav)
    }

    /// A 3D model keeps the arrows from the moment it's on screen, not only once it can turn, so
    /// the same press doesn't mean two things a second apart. One whose live view failed is a
    /// picture like any other.
    fn arrows_turn_a_model(&self) -> bool {
        self.displayed_item.is_some_and(|i| {
            self.item_is_model(i) && self.live_model.failed != Some((i, self.content_gen))
        })
    }

    /// Whether a pan key has anything to do: ← and → seek a video, all four turn a model, and
    /// any picture bigger than the window on that side moves until it reaches its edge.
    fn arrow_does_something(&self, action: Action) -> bool {
        if self.arrows_turn_a_model() {
            return true;
        }
        let sideways = matches!(action, Action::PanLeft | Action::PanRight);
        if let Some(movie) = self.displayed_movie() {
            if sideways && !self.pannable_horizontally() {
                // At the end there's nothing ahead, only behind.
                return action == Action::PanLeft
                    || movie.state() != crate::video::VideoSessionState::Ended;
            }
        }
        // The signs `pan_held` gives the four directions.
        let (axis, sign) = match action {
            Action::PanLeft => (0, 1.0),
            Action::PanRight => (0, -1.0),
            Action::PanUp => (1, 1.0),
            Action::PanDown => (1, -1.0),
            _ => return true,
        };
        self.screen_and_image().is_some_and(|(iw, ih, sw, sh)| {
            let room = self.view.max_pan(iw, ih, sw, sh)[axis] - sign * self.view.pan[axis];
            self.view.pannable_axes(iw, ih, sw, sh)[axis]
                && room > blaze_render::ViewTransform::PAN_DEADZONE_PX
        })
    }

    /// The key being pressed did nothing. The second in a row says which keys change photos,
    /// except in a slideshow, which is no place for a message.
    pub(super) fn dead_press(&mut self) {
        if self.slideshow.on || !self.nav_tip.dead_press() || self.source.len() < 2 {
            return;
        }
        // Over a playing video the Next key pauses it, so name the one that still moves on.
        let live = self.space_toggles_video();
        let key = |a| self.keymap.menu_hint(a, live).map(|c| c.shortcut_label());
        let tip = [(Action::Next, "next"), (Action::Prev, "previous")]
            .into_iter()
            .filter_map(|(a, word)| Some(format!("{} for {word}", key(a)?)))
            .collect::<Vec<_>>()
            .join(" \u{b7} ");
        if !tip.is_empty() {
            self.show_toast(&tip);
            self.nav_tip.showing = true;
        }
    }

    /// The one line under the Open buttons in a blank window. Empty when Next has no key.
    pub fn welcome_tip(&self) -> String {
        match self.shortcut_for(Action::Next) {
            key if key.is_empty() => key,
            key => format!("{key} for next \u{b7} {}", crate::nav_tip::HOLD_HINT),
        }
    }

    /// The end of a key press: one that did something takes the tip away.
    pub(super) fn end_key_press(&mut self) {
        if self.nav_tip.end_press() {
            self.clear_toast();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::app_core_impl::test_support::{five_photos, photos_named, test_core};
    use crate::blaze_key::BlazeKey;
    use crate::contract::{CoreEvent, Modifiers};
    use crate::{Action, AppCore, Nav};

    /// Five photos with the third on screen, `image` pixels in an 800 by 600 window.
    fn on_a_photo(image: (u32, u32)) -> AppCore {
        let mut core = test_core();
        core.source = five_photos();
        core.playlist = blaze_core::Playlist::new(5, 7).with_cursor(2);
        core.displayed_item = Some(2);
        core.target_item = Some(2);
        core.native_toast = true;
        core.fit = Some(blaze_decode::FitBox {
            max_width: 800,
            max_height: 600,
        });
        core.nav_tip.image = Some(image);
        core
    }

    fn down(core: &mut AppCore, key: BlazeKey, mods: Modifiers) {
        for repeat in [false, true] {
            core.handle(CoreEvent::KeyDown { key, mods, repeat });
        }
    }

    fn tap(core: &mut AppCore, key: BlazeKey) {
        down(core, key, Modifiers::NONE);
        core.handle(CoreEvent::KeyUp { key });
    }

    fn message(core: &AppCore) -> Option<&str> {
        core.toast_native.as_ref().map(|t| t.message.as_str())
    }

    const FITS: (u32, u32) = (800, 600);

    #[test]
    fn at_fit_left_and_right_change_photos() {
        let shift = Modifiers {
            shift: true,
            ..Modifiers::NONE
        };
        for mods in [Modifiers::NONE, shift] {
            let mut core = on_a_photo(FITS);
            down(&mut core, BlazeKey::ArrowRight, mods);
            assert_eq!(core.target_item, Some(3));
            assert_eq!(core.held_nav(), Some(Nav::Forward), "holding blazes on");
            assert_eq!(core.pan_held(), (0.0, 0.0));
            core.handle(CoreEvent::KeyUp {
                key: BlazeKey::ArrowRight,
            });
            assert_eq!(core.held_nav(), None);

            let mut core = on_a_photo(FITS);
            down(&mut core, BlazeKey::ArrowLeft, mods);
            assert_eq!(core.target_item, Some(1));
            assert_eq!(core.held_nav(), Some(Nav::Backward));
        }
    }

    #[test]
    fn zoomed_in_they_pan_and_stop_at_the_edge() {
        let mut core = on_a_photo((800, 600));
        core.view.zoom = 2.0; // 400 pixels to spare on each side
        down(&mut core, BlazeKey::ArrowRight, Modifiers::NONE);
        assert_eq!(core.target_item, Some(2));
        assert_eq!(core.held_nav(), None);
        assert_eq!(core.pan_held(), (-1.0, 0.0));
        core.handle(CoreEvent::KeyUp {
            key: BlazeKey::ArrowRight,
        });
        // At the right edge there's nowhere to go, and it still doesn't change photos.
        core.view.pan = [-400.0, 0.0];
        for _ in 0..3 {
            tap(&mut core, BlazeKey::ArrowRight);
            assert_eq!(core.target_item, Some(2));
        }
        // Zooming out with the key still down doesn't turn the pan into a photo change.
        core.view.pan = [0.0, 0.0];
        down(&mut core, BlazeKey::ArrowRight, Modifiers::NONE);
        core.view.zoom = 1.0;
        assert_eq!(core.held_nav(), None);
    }

    /// Fill, on a tall photo: nothing to pan sideways, so ← and → still change photos.
    #[test]
    fn each_axis_is_judged_by_itself() {
        let mut core = on_a_photo((600, 900));
        core.view.mode = blaze_render::ScaleMode::Fill;
        tap(&mut core, BlazeKey::ArrowRight);
        assert_eq!(core.target_item, Some(3));
        core.displayed_item = Some(3);
        down(&mut core, BlazeKey::ArrowDown, Modifiers::NONE);
        assert_eq!(core.pan_held(), (0.0, -1.0));
        assert_eq!(core.target_item, Some(3));
        assert_eq!(message(&core), None);
    }

    #[test]
    fn a_model_keeps_the_arrows_for_turning() {
        let mut core = on_a_photo(FITS);
        core.source = photos_named(&["a.jpg", "b.jpg", "part.stl", "d.jpg", "e.jpg"]);
        for key in [BlazeKey::ArrowRight, BlazeKey::ArrowUp] {
            tap(&mut core, key);
            tap(&mut core, key);
            assert_eq!(core.target_item, Some(2));
            assert_eq!(message(&core), None);
        }
        // One that can't be turned is a picture like any other.
        core.live_model.failed = Some((2, core.content_gen));
        tap(&mut core, BlazeKey::ArrowRight);
        assert_eq!(core.target_item, Some(3));
    }

    #[test]
    fn the_second_dead_press_names_the_keys() {
        let mut core = on_a_photo(FITS);
        tap(&mut core, BlazeKey::ArrowUp);
        assert_eq!(message(&core), None, "one press says nothing");
        tap(&mut core, BlazeKey::ArrowDown);
        let tip = message(&core).expect("the second does").to_string();
        let back = core.keymap.slot(Action::Prev, 0).unwrap().shortcut_label();
        assert_eq!(tip, format!("Space for next \u{b7} {back} for previous"));
        tap(&mut core, BlazeKey::ArrowDown);
        assert_eq!(message(&core), Some(tip.as_str()), "and it stays");
        // The next key that does something takes it away, and the count starts again.
        tap(&mut core, BlazeKey::ArrowRight);
        assert_eq!(message(&core), None);
        core.displayed_item = core.target_item;
        tap(&mut core, BlazeKey::ArrowUp);
        assert_eq!(message(&core), None);
        tap(&mut core, BlazeKey::ArrowUp);
        assert!(message(&core).is_some());
        // Another message is not the tip's to take away.
        core.show_toast("Saved");
        tap(&mut core, BlazeKey::ArrowRight);
        assert_eq!(message(&core), Some("Saved"));
    }

    #[test]
    fn a_press_that_pans_is_never_dead_and_a_slideshow_stays_quiet() {
        let mut core = on_a_photo((800, 600));
        core.view.zoom = 2.0;
        for _ in 0..3 {
            tap(&mut core, BlazeKey::ArrowRight);
            tap(&mut core, BlazeKey::ArrowUp);
        }
        assert_eq!(message(&core), None);
        core.view.pan = [-400.0, 0.0];
        tap(&mut core, BlazeKey::ArrowRight);
        tap(&mut core, BlazeKey::ArrowRight);
        assert!(message(&core).is_some(), "the edge has nothing left");

        let mut core = on_a_photo(FITS);
        core.slideshow.on = true;
        for _ in 0..3 {
            tap(&mut core, BlazeKey::ArrowUp);
        }
        assert_eq!(message(&core), None);
        // Nothing to move on to: no tip about moving on.
        let mut core = on_a_photo(FITS);
        core.source = photos_named(&["a.jpg"]);
        core.displayed_item = Some(0);
        tap(&mut core, BlazeKey::ArrowUp);
        tap(&mut core, BlazeKey::ArrowUp);
        assert_eq!(message(&core), None);
    }

    /// Enter used to jump to a random photo. On a plain photo it now does nothing, which the
    /// tip answers too.
    #[test]
    fn enter_on_a_plain_photo_stays_put() {
        let mut core = on_a_photo(FITS);
        tap(&mut core, BlazeKey::Enter);
        assert_eq!((core.target_item, message(&core)), (Some(2), None));
        tap(&mut core, BlazeKey::Enter);
        assert_eq!(core.target_item, Some(2));
        assert!(message(&core).is_some());
    }

    #[test]
    fn holding_is_taught_where_people_look() {
        let mut core = test_core();
        assert_eq!(
            core.welcome_tip(),
            "Space for next \u{b7} hold to blaze through files"
        );
        let rows: Vec<_> = core
            .help_panel()
            .sections
            .into_iter()
            .flat_map(|s| s.rows)
            .collect();
        let (_, keys) = rows
            .iter()
            .find(|(what, _)| what == "Blaze ahead (hold)")
            .expect("a row for holding");
        assert_eq!(keys, "Space");
        core.keymap.merge_toml("[keys]\nnext = \"N\"\n");
        assert!(core.welcome_tip().starts_with("N for next"));
        core.keymap.merge_toml("[keys]\nnext = []\n");
        assert_eq!(core.welcome_tip(), "");
    }

    #[test]
    fn the_tip_uses_the_keys_you_chose() {
        let mut core = on_a_photo(FITS);
        core.keymap.merge_toml("[keys]\nnext = \"N\"\nprev = []\n");
        tap(&mut core, BlazeKey::ArrowUp);
        tap(&mut core, BlazeKey::ArrowUp);
        assert_eq!(message(&core), Some("N for next"));
    }
}
