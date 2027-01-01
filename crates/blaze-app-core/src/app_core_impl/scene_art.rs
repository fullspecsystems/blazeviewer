//! **Scene art** — the `AppCore` half (task #173, phase 7). The subsystem is
//! [`crate::scene_art`]. Paired per the two-halves rule.

use super::*;

impl AppCore {
    /// Whether `item` is a piece of scene art: a picture with one of its endings. A `.bin` is a
    /// picture only after a look has said it's one, and an `.nfo` only with codes in it.
    pub(crate) fn item_is_scene_art(&self, item: usize) -> bool {
        item < self.source.len()
            && crate::scene_art::is_art_name(self.source.name(item))
            && matches!(
                crate::video::item_kind(self.source.as_ref(), item),
                crate::video::LibraryItemKind::Image
            )
    }
}

#[cfg(test)]
mod tests {
    use crate::app_core_impl::test_support::test_core;

    use super::*;

    /// Names only: what's asked here goes by them.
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

    #[test]
    fn a_picture_with_a_scene_ending_is_scene_art() {
        let mut core = test_core();
        core.source = Arc::new(Named(&["a.ans", "b.XB", "c.jpg", "d.nfo", "e.svg"]));
        let art: Vec<bool> = (0..5).map(|i| core.item_is_scene_art(i)).collect();
        // An `.nfo` is text, so it's no picture at all.
        assert_eq!(art, [true, true, false, false, false]);
        assert!(!core.item_is_scene_art(99));
    }

    /// Like a vector picture, a piece has no original to keep: it's drawn again at the size on
    /// screen.
    #[test]
    fn scene_art_keeps_no_original() {
        let mut core = test_core();
        core.source = Arc::new(Named(&["a.ans", "c.jpg"]));
        assert!(!core.full_res_eligible(0));
        assert!(core.full_res_eligible(1));
    }
}
