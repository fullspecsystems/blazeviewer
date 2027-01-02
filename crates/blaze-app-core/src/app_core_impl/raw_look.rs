//! A RAW photo has two pictures: the one that the camera made, and the one that Blaze develops (task #459). Which one is shown is a choice for all of them, and it's
//! kept. It's the same switch as the one between a drawing and its source, and its keys do the same here.

use super::text_forms::{Side, Sides};
use super::*;
use crate::settings::RawLook;

fn is_raw(name: &str) -> bool {
    let ending = Path::new(name).extension().and_then(|e| e.to_str());
    ending.is_some_and(|e| blaze_decode::is_raw_extension(&e.to_ascii_lowercase()))
}

impl AppCore {
    /// Tell the decoder, when Blaze starts and whenever it's another one.
    pub(crate) fn tell_raw_look(&self) {
        blaze_decode::set_raw_look(match self.settings.raw_look {
            RawLook::Preview => blaze_decode::RawLook::Preview,
            RawLook::Developed => blaze_decode::RawLook::Developed,
        });
    }

    pub(crate) fn apply_raw_look(&mut self, old: &crate::settings::Settings) {
        self.tell_raw_look();
        if old.raw_look != self.settings.raw_look && self.redraw_stills(is_raw) {
            self.raw.stills = blaze_decode::look_generation();
        }
    }

    /// The other picture of the RAW photos, from now on. The one on the screen stays until the new one is there.
    pub(super) fn show_raw_as(&mut self, look: RawLook) {
        if self.settings.raw_look == look {
            return;
        }
        let old = self.settings.clone();
        self.settings.raw_look = look;
        self.raw.told = false;
        self.apply_raw_look(&old);
        self.save_settings_soon();
    }

    /// A RAW photo is on the screen, so there's something to choose.
    pub(super) fn raw_sides(&self) -> Option<Sides> {
        let item = self.displayed_item.filter(|&i| self.is_raw_item(i))?;
        if self.current_nothing_to_show() || self.video.is_some() {
            return None;
        }
        // A library's photo is a file of Photos' own, and what comes of it is its choice.
        let kind = crate::video::item_kind(self.source.as_ref(), item);
        let here = kind == crate::video::LibraryItemKind::Image && !self.source.remote();
        here.then_some(Sides {
            preview: true,
            formatted: false,
            now: match self.settings.raw_look {
                RawLook::Preview => Side::Preview,
                RawLook::Developed => Side::Source,
            },
            picture: true,
            raw: true,
        })
    }

    /// The switch says RAW, and nothing else changes: our library doesn't know this camera. Say so, or somebody clicks again and again.
    pub(super) fn tell_if_it_cant_be_developed(&mut self) {
        if self.raw.told || self.settings.raw_look != RawLook::Developed {
            return;
        }
        let Some(item) = self.displayed_item.filter(|&i| self.is_raw_item(i)) else {
            return;
        };
        let meta = self.meta_cache.get(&item);
        let camera = meta.is_some_and(|m| m.codec == blaze_decode::RAW_PREVIEW);
        if camera && self.upgrade_done.contains(&item) && self.target_caught_up() {
            self.raw.told = true;
            self.show_toast("Blaze can't develop this camera's photos yet. This is the preview");
        }
    }

    /// One that was decoded before the choice. It would put the other picture on the screen.
    pub(super) fn raw_outdated(&self, o: &crate::decode_pool::Outcome) -> bool {
        o.look_gen < self.raw.stills && self.is_raw_item(o.key.item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{rgba_full, test_core};

    struct Named(&'static [&'static str]);

    impl ItemSource for Named {
        fn len(&self) -> usize {
            self.0.len()
        }
        fn name(&self, i: usize) -> &str {
            self.0[i]
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }

    fn on_screen(item: usize) -> AppCore {
        let mut core = test_core();
        core.source = Arc::new(Named(&["a.ARW", "b.jpg", "c.nef"]));
        core.playlist = Playlist::new(3, 0).with_cursor(item);
        core.displayed_item = Some(item);
        core
    }

    /// It begins with the camera's picture, and the last choice holds for the next photo.
    #[test]
    fn a_raw_photo_has_two_pictures() {
        let _look = blaze_decode::force_raw_look(blaze_decode::RawLook::Preview);
        let mut core = on_screen(0);
        let now = |core: &AppCore| core.text_sides().map(|s| (s.now, s.raw, s.formatted));
        assert_eq!(now(&core), Some((Side::Preview, true, false)));
        core.show_side(Side::Source);
        assert_eq!(core.settings.raw_look, RawLook::Developed);
        assert_eq!(blaze_decode::raw_look(), blaze_decode::RawLook::Developed);
        core.displayed_item = Some(2);
        assert_eq!(now(&core), Some((Side::Source, true, false)));
        // The keys go back and forth.
        core.dispatch_action(Action::ShowSource);
        assert_eq!(now(&core), Some((Side::Preview, true, false)));
        core.displayed_item = Some(1);
        assert_eq!(now(&core), None, "a JPEG has one");
    }

    /// Our library doesn't know every camera. Then the picture stays as it was, and a message says why, once.
    #[test]
    fn a_camera_that_nobody_knows_is_said_once() {
        let _look = blaze_decode::force_raw_look(blaze_decode::RawLook::Preview);
        let mut core = on_screen(0);
        core.native_toast = true;
        (core.target_item, core.presented_epoch) = (Some(0), Some(core.epoch));
        let mut img = rgba_full(1616, 1080, 1616, 1080);
        img.codec = blaze_decode::RAW_PREVIEW;
        let root = Path::new("/");
        let meta = crate::engine::meta_for(core.source.as_ref(), 0, root, &img);
        core.meta_cache.insert(0, meta);
        core.upgrade_done.insert(0);
        let said = |core: &mut AppCore| {
            core.tell_if_it_cant_be_developed();
            core.toast_native.take().is_some()
        };
        assert!(!said(&mut core), "the preview is what was wanted");
        core.settings.raw_look = RawLook::Developed;
        assert!(said(&mut core));
        assert!(!said(&mut core), "once");
    }

    /// Only RAW photos are decoded again, and one that's on its way from before is dropped.
    #[test]
    fn a_choice_is_for_raw_photos_only() {
        let _look = blaze_decode::force_raw_look(blaze_decode::RawLook::Preview);
        let mut core = on_screen(1);
        let landed = |core: &AppCore, item: usize| {
            let fit = blaze_core::RepKind::Fit;
            let img = Ok(rgba_full(100, 100, 100, 100));
            crate::decode_pool::Outcome::synthetic(item, core.epoch, core.content_gen, fit, img)
        };
        let (raw, photo) = (landed(&core, 0), landed(&core, 1));
        core.show_side(Side::Source);
        assert_eq!(
            core.settings.raw_look,
            RawLook::Preview,
            "a JPEG has no switch"
        );
        core.displayed_item = Some(0);
        core.show_side(Side::Source);
        assert!(core.raw_outdated(&raw) && !core.raw_outdated(&photo));
        assert!(!core.raw_outdated(&landed(&core, 0)));
    }
}
