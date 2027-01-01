//! **A text that's a picture** (task #173): an `.nfo`, `.diz` or `.asc` with colour codes in it, or
//! with a record that says it's art, is a picture for a text screen under a text's ending. It
//! opens as the picture, and Show Source leads to its text and back, as for Markdown
//! (`text_forms.rs` has the form, `Art`, and what the sitting last chose).
//!
//! The other form isn't made beside the text: the file becomes a picture to the whole of Blaze
//! (`text_file::proven`), so that it's drawn, framed, played and described like any piece, and a
//! text again the same way. Only a file on a drive can be: an entry of an archive has no place
//! that could be remembered, and stays text.

use super::*;
use crate::scene_art::ArtLook;
use crate::video::LibraryItemKind;

impl AppCore {
    /// The file of the item on screen, if it's a picture that has a text's ending: only a
    /// look that found it to be art makes such a file a picture.
    fn art_picture(&self) -> Option<usize> {
        let item = self.displayed_item?;
        let parked = self.target_item.is_none_or(|target| target == item);
        let picture = || {
            let kind = crate::video::item_kind(self.source.as_ref(), item);
            kind == LibraryItemKind::Image && self.source.path(item).is_some()
        };
        (parked && crate::scene_art::may_be_art_text(self.source.name(item)) && picture())
            .then_some(item)
    }

    /// Whether what's on screen is the picture of a text: Show Source leads to its text.
    pub(super) fn art_picture_on_screen(&self) -> bool {
        self.art_picture().is_some()
    }

    /// Whether the text on screen is one that a look has found to be art.
    pub(super) fn text_on_screen_is_art(&self) -> bool {
        let path = self
            .open_text()
            .and_then(|open| self.source.path(open.item));
        let known = self.scene_art.art_text.as_ref();
        path.is_some() && known.is_some_and(|(of, art)| *art && Some(of.as_path()) == path)
    }

    /// A text has just opened. With one of scene art's endings, a worker looks whether it's
    /// art. Only into a file on a drive, and not into one that's only in the cloud.
    pub(super) fn look_for_art(&mut self) {
        let Some(item) = self.open_text().map(|open| open.item) else {
            return;
        };
        if !crate::scene_art::may_be_art_text(self.source.name(item)) {
            return;
        }
        let Some(path) = self.source.path(item).map(Path::to_path_buf) else {
            return;
        };
        let known = |of: &PathBuf| *of == path;
        let state = &self.scene_art;
        if state
            .art_look
            .as_ref()
            .is_some_and(|look| known(&look.path))
            || state.art_text.as_ref().is_some_and(|(of, _)| known(of))
        {
            return;
        }
        let (tell, answer) = std::sync::mpsc::channel();
        let off = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let file = path.clone();
        let place = crate::readers::Place::of(&path);
        self.scene_art
            .readers
            .run(place, Arc::clone(&off), move || {
                let art = !crate::browse_counts::only_in_the_cloud(&file)
                    && crate::scene_art::text_file_is_art(&file);
                let _ = tell.send(art);
            });
        self.scene_art.art_look = Some(ArtLook { path, answer, off });
    }

    /// Takes the look's answer, and keeps a file in the form the sitting shows such files in:
    /// a text that's art becomes its picture, and a picture that's a text becomes its text
    /// when Show Source was chosen last. Returns when it wants to be called next.
    pub(super) fn tick_art_form(&mut self, now: Instant) -> Option<Instant> {
        let as_picture = self.text_view.opens.art();
        // A picture made of a text, and somebody has chosen the text since.
        if !as_picture && self.art_picture_on_screen() {
            self.show_art_as(false);
            return None;
        }
        let shown = self
            .open_text()
            .and_then(|open| self.source.path(open.item));
        let shown = shown.map(Path::to_path_buf);
        // What was looked into is no longer the text on screen: nobody wants the answer.
        let stale = |of: &PathBuf| shown.as_ref() != Some(of);
        if self
            .scene_art
            .art_look
            .as_ref()
            .is_some_and(|l| stale(&l.path))
        {
            self.scene_art.art_look = None;
        }
        if self
            .scene_art
            .art_text
            .as_ref()
            .is_some_and(|(of, _)| stale(of))
        {
            self.scene_art.art_text = None;
        }
        let look = self.scene_art.art_look.as_ref()?;
        let art = match look.answer.try_recv() {
            Ok(art) => art,
            Err(std::sync::mpsc::TryRecvError::Empty) => return Some(now + self.frame_interval),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
        };
        let look = self.scene_art.art_look.take()?;
        self.scene_art.art_text = Some((look.path.clone(), art));
        if art && as_picture {
            self.show_art_as(true);
        } else if art {
            // Show Source has something to show now.
            self.emit_panels_changed();
        }
        None
    }

    /// Shows the file on screen as its picture, or as its text: it's that kind of file to the
    /// whole of Blaze from now on, and is read anew. The old form stays up until the new one is
    /// there.
    pub(super) fn show_art_as(&mut self, picture: bool) {
        let item = match picture {
            true => self.open_text().map(|open| open.item),
            false => self.art_picture(),
        };
        let Some(item) = item else {
            return;
        };
        let Some(path) = self.source.path(item).map(Path::to_path_buf) else {
            return;
        };
        let kind = match picture {
            true => LibraryItemKind::Image,
            false => {
                let named = crate::text_file::names::kind_of(self.source.name(item));
                LibraryItemKind::Text(named.unwrap_or(crate::text_file::names::TextKind::Document))
            }
        };
        crate::text_file::proven::say(&path, kind);
        // The look's answer stays: as a text again, Show Source leads back to the picture.
        self.scene_art.art_text = Some((path, true));
        self.read_again(item, None);
    }
}

#[cfg(test)]
mod tests {
    use crate::app_core_impl::text_file::tests::files;
    use crate::video::classify_library_file;

    use super::*;

    /// A text with colour codes, as an `.nfo` of a group would have them.
    const COLOURED: &str = "\x1b[1;36mBLAZE\x1b[0m art pack\r\n";

    fn path_of(core: &AppCore, item: usize) -> PathBuf {
        core.source.path(item).unwrap().to_path_buf()
    }

    /// Item `item` is what's on screen now, with nothing else on its way.
    fn land(b: &mut crate::app_core_impl::text_file::tests::Bench, item: usize) {
        b.core.target_item = Some(item);
        b.core.mark_resolved(item);
    }

    /// Ticks the text view and the look until both are still.
    fn settle(b: &mut crate::app_core_impl::text_file::tests::Bench) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            b.settle();
            let now = Instant::now();
            b.core.now = now;
            if b.core.tick_art_form(now).is_none() && b.core.tick_text_file(now).is_none() {
                return;
            }
            assert!(now < end, "it never settles");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// An `.nfo` with colour codes becomes a picture once somebody has landed on it. A plain
    /// one stays the text it is, and has only its source.
    #[test]
    fn an_nfo_with_colour_codes_becomes_a_picture() {
        let mut b = files(&[("group.nfo", COLOURED), ("plain.nfo", "just words\r\n")]);
        let coloured = path_of(&b.core, 0);
        assert!(matches!(
            classify_library_file(&coloured),
            Some(LibraryItemKind::Text(_))
        ));
        let before = b.core.content_gen;
        settle(&mut b);
        assert_eq!(
            classify_library_file(&coloured),
            Some(LibraryItemKind::Image)
        );
        assert!(b.core.content_gen > before, "and it's read anew as one");
        // The plain one is looked into as well, and nothing comes of it.
        land(&mut b, 1);
        settle(&mut b);
        let plain = path_of(&b.core, 1);
        assert!(matches!(
            classify_library_file(&plain),
            Some(LibraryItemKind::Text(_))
        ));
        assert_eq!(b.core.text_shows_source(), None);
        assert_eq!(b.core.scene_art.art_text, Some((plain, false)));
    }

    /// Show Source leads from the picture to its text and back, and what was chosen last is
    /// how the next such file opens.
    #[test]
    fn show_source_leads_to_the_text_and_back() {
        let mut b = files(&[("a.nfo", COLOURED), ("b.diz", COLOURED)]);
        settle(&mut b);
        let (a, other) = (path_of(&b.core, 0), path_of(&b.core, 1));
        assert_eq!(classify_library_file(&a), Some(LibraryItemKind::Image));
        // As the picture lands, it's what's on screen, and its source isn't.
        land(&mut b, 0);
        assert!(b.core.art_picture_on_screen());
        assert_eq!(b.core.text_shows_source(), Some(false));
        b.core.dispatch_action(Action::ShowSource);
        assert!(matches!(
            classify_library_file(&a),
            Some(LibraryItemKind::Text(_))
        ));
        land(&mut b, 0);
        settle(&mut b);
        // It stays a text now, and Show Source knows that there's a picture of it.
        assert!(matches!(
            classify_library_file(&a),
            Some(LibraryItemKind::Text(_))
        ));
        assert_eq!(b.core.text_shows_source(), Some(true));
        // The next one opens as text too, as that was chosen last.
        land(&mut b, 1);
        settle(&mut b);
        assert!(matches!(
            classify_library_file(&other),
            Some(LibraryItemKind::Text(_))
        ));
        assert_eq!(b.core.text_shows_source(), Some(true));
        // And back: this one becomes its picture, and the next such file opens as one again.
        b.core.dispatch_action(Action::ShowSource);
        assert_eq!(classify_library_file(&other), Some(LibraryItemKind::Image));
        land(&mut b, 0);
        settle(&mut b);
        assert_eq!(classify_library_file(&a), Some(LibraryItemKind::Image));
    }

    /// A picture made earlier in the sitting goes back to its text when somebody comes to it
    /// after choosing text.
    #[test]
    fn a_picture_made_earlier_follows_what_was_chosen_since() {
        let mut b = files(&[("a.nfo", COLOURED), ("b.nfo", COLOURED)]);
        settle(&mut b);
        land(&mut b, 1);
        settle(&mut b);
        let (a, other) = (path_of(&b.core, 0), path_of(&b.core, 1));
        assert_eq!(classify_library_file(&a), Some(LibraryItemKind::Image));
        assert_eq!(classify_library_file(&other), Some(LibraryItemKind::Image));
        land(&mut b, 1);
        b.core.dispatch_action(Action::ShowSource);
        assert!(matches!(
            classify_library_file(&other),
            Some(LibraryItemKind::Text(_))
        ));
        // Back at the first one, which is still a picture from before.
        land(&mut b, 0);
        settle(&mut b);
        assert!(matches!(
            classify_library_file(&a),
            Some(LibraryItemKind::Text(_))
        ));
    }

    /// A text of more than a megabyte isn't art, whatever is in it, and only these three
    /// endings are asked.
    #[test]
    fn only_a_small_text_with_the_endings_is_asked() {
        let dir = tempfile::tempdir().unwrap();
        let mut large = COLOURED.as_bytes().to_vec();
        large.resize(crate::scene_art::ART_TEXT_BYTES + 1, b' ');
        let big = dir.path().join("big.nfo");
        std::fs::write(&big, &large).unwrap();
        assert!(!crate::scene_art::text_file_is_art(&big));
        std::fs::write(&big, &large[..crate::scene_art::ART_TEXT_BYTES]).unwrap();
        assert!(crate::scene_art::text_file_is_art(&big));
        assert!(!crate::scene_art::text_file_is_art(
            &dir.path().join("gone.nfo")
        ));
        for (name, may) in [
            ("a.nfo", true),
            ("FILE_ID.DIZ", true),
            ("b.asc", true),
            ("c.txt", false),
            ("d.ans", false),
        ] {
            assert_eq!(crate::scene_art::may_be_art_text(name), may, "{name}");
        }
        // A log with colour codes is a log.
        let mut b = files(&[("build.log", COLOURED)]);
        settle(&mut b);
        assert!(b.core.scene_art.art_look.is_none() && b.core.scene_art.art_text.is_none());
    }
}
