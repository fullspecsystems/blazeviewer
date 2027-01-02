//! Folders pinned to the sidebar of Browse (task #260). They're in Blaze only: Finder and Explorer have their own, which
//! a host lists beside these. A pin is something a person asked Blaze to remember, so it's in the settings (ADR-026).
//!
//! Nobody asks a drive about a pinned folder until it's clicked. One on a drive that's away stays pinned.

use super::*;

impl AppCore {
    pub fn browse_pins(&self) -> &[PathBuf] {
        &self.settings.pinned_folders
    }

    /// Pin a folder, before the one that's at this place now or after all of them. One that's pinned already goes there.
    pub fn browse_pin(&mut self, folder: &Path, at: Option<usize>) -> bool {
        if !folder.is_absolute() || blaze_source::is_photo_library(folder) {
            return false;
        }
        if self.is_in_the_archive(folder) {
            return false; // a pin is a folder on a disk
        }
        let pins = &mut self.settings.pinned_folders;
        let mut at = at.unwrap_or(pins.len()).min(pins.len());
        if let Some(was) = pins.iter().position(|p| p == folder) {
            pins.remove(was);
            at -= usize::from(was < at);
        }
        pins.insert(at, folder.to_path_buf());
        self.browse_pins_changed();
        true
    }

    pub fn browse_unpin(&mut self, folder: &Path) -> bool {
        let pins = &mut self.settings.pinned_folders;
        let before = pins.len();
        pins.retain(|p| p != folder);
        let gone = pins.len() < before;
        if gone {
            self.browse_pins_changed();
        }
        gone
    }

    fn browse_pins_changed(&mut self) {
        self.keep_pinned_shares();
        if self.persist_prefs {
            self.settings.save();
        }
        self.emit_panels_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;

    #[test]
    fn folders_are_pinned_in_the_order_somebody_wants() {
        let mut core = test_core();
        assert!(!core.persist_prefs);
        let root = std::env::temp_dir();
        let at = |name: &str| root.join(name);
        let names = |core: &AppCore| -> String {
            let name = |p: &PathBuf| p.file_name().unwrap().to_str().unwrap().to_string();
            core.browse_pins().iter().map(name).collect()
        };
        for name in ["a", "b", "c"] {
            assert!(core.browse_pin(&at(name), None));
        }
        assert_eq!(names(&core), "abc");
        core.browse_pin(&at("d"), Some(1));
        assert_eq!(names(&core), "adbc");
        // One that's there already is moved: to the end, forward, back, and to where it is.
        for (name, to, now) in [
            ("a", None, "dbca"),
            ("d", Some(2), "bdca"),
            ("a", Some(0), "abdc"),
            ("b", Some(1), "abdc"),
            ("b", Some(2), "abdc"),
            ("a", Some(99), "bdca"),
        ] {
            core.browse_pin(&at(name), to);
            assert_eq!(names(&core), now, "{name} to {to:?}");
        }
        let news = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        core.effects.clear();
        assert!(core.browse_unpin(&at("d")));
        assert!(core.effects.iter().any(news), "the host has to hear of it");
        assert!(!core.browse_unpin(&at("d")));
        assert_eq!(names(&core), "bca");
        // Not a place, and nothing Blaze looks into as a folder.
        assert!(!core.browse_pin(Path::new("trip"), None));
        assert!(!core.browse_pin(&at("Mine.photoslibrary"), None));
        assert_eq!(names(&core), "bca");
    }

    /// They're kept as they are, a folder on a drive that's away included. What a hand-edited file has twice counts once.
    #[test]
    fn pins_are_kept_in_the_settings() {
        let away = std::env::temp_dir().join("not there/at all");
        let settings = crate::settings::Settings {
            pinned_folders: vec![away.clone(), "relative".into(), away.clone()],
            ..Default::default()
        };
        let text = toml::to_string_pretty(&settings).unwrap();
        let mut back: crate::settings::Settings = toml::from_str(&text).unwrap();
        back.clamp();
        assert_eq!(back.pinned_folders, [away]);
    }
}
