//! The Text tab's caption (task #173): asks for the one of the picture on the screen, and copies it. [`crate::caption`] finds and reads it.

use super::*;
use crate::caption::Caption;

impl AppCore {
    /// The picture on the screen, as the caption knows it.
    fn captioned(&self) -> Option<(u64, usize)> {
        Some((self.content_gen, self.displayed_item?))
    }

    /// The text beside the picture on the screen that belongs to it, once it's been read.
    pub fn caption(&self) -> Option<&Caption> {
        self.captions.get(self.captioned()?)
    }

    /// The Text tab is open and somebody has stopped here: look for a caption, once for each picture. Only where files beside an item may be
    /// looked at (`ItemSource::beside`), and not for a text, which shows its words itself.
    pub(super) fn ensure_caption(&mut self) {
        let Some(of) = self.captioned() else {
            return;
        };
        if !self.captions.is_new(of) || self.item_is_text(of.1) {
            return;
        }
        let path = self.source.beside(of.1).and(self.source.path(of.1));
        let Some(path) = path.map(Path::to_path_buf) else {
            return;
        };
        let (tell, answer) = std::sync::mpsc::channel();
        let place = crate::readers::Place::of(&path);
        let off = Arc::<std::sync::atomic::AtomicBool>::default();
        let stop = off.clone();
        self.tree_readers.run(place, off.clone(), move || {
            let _ = tell.send(Caption::of(&path, &stop));
        });
        self.captions.wait_for(answer, off);
    }

    /// Copy on the caption's heading.
    pub fn copy_caption(&mut self) {
        let Some(caption) = self.caption() else {
            return;
        };
        let text = caption.text.clone();
        self.forget_other_copies(); // one that's still being read would take its place
        let toast = Some("Copied caption".to_string());
        self.effects.push(contract::CoreEffect::WriteClipboard(
            contract::ClipboardPayload::Text { text, toast },
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{clipboard_text_effects, test_core};
    use blaze_source::FsSource;

    fn read(core: &mut AppCore) {
        let end = Instant::now() + Duration::from_secs(20);
        core.ensure_caption();
        while core.captions.is_reading() {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
            core.captions.take();
        }
    }

    #[test]
    fn the_text_tab_has_the_caption_of_the_picture_on_screen() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::write(at("1.txt"), "a red boat").unwrap();
        let mut core = test_core();
        core.source = Arc::new(FsSource::new(vec![at("1.png"), at("2.png")]));
        core.playlist = Playlist::new(2, 0);
        core.displayed_item = Some(0);
        assert_eq!(core.text_panel().caption, None, "nobody has looked yet");
        let version = core.captions.version();
        read(&mut core);
        assert!(
            core.captions.version() > version,
            "the tab has something new"
        );
        assert_eq!(core.text_panel().caption.unwrap().text, "a red boat");
        core.copy_caption();
        assert_eq!(clipboard_text_effects(&core).len(), 1);

        // Somebody edits it in another program, and comes back.
        std::fs::write(at("1.txt"), "a blue boat").unwrap();
        read(&mut core);
        assert_eq!(core.caption().unwrap().text, "a red boat");
        core.handle(contract::CoreEvent::FocusLost);
        core.ensure_caption();
        assert_eq!(core.caption().unwrap().text, "a red boat", "until then");
        read(&mut core);
        assert_eq!(core.caption().unwrap().text, "a blue boat");
        std::fs::remove_file(at("1.txt")).unwrap();
        core.captions.leave();
        read(&mut core);
        assert_eq!(core.caption(), None);

        // The next picture never has the last one's words, not for a moment.
        core.displayed_item = Some(1);
        assert_eq!(core.caption(), None);
        read(&mut core);
        assert_eq!(core.caption(), None);
        core.copy_caption();
        assert_eq!(
            clipboard_text_effects(&core).len(),
            1,
            "there's nothing to copy"
        );
    }
}
