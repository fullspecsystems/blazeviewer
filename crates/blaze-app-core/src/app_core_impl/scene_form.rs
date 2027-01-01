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

/// A text that may be a picture in a moment isn't drawn for so long: its colour codes would
/// flash up as letters before the picture otherwise. After that it shows as the text it is
/// until the look has an answer, as on a drive that takes its time.
const SOON: Duration = Duration::from_millis(250);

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

    /// The text on screen counts as a picture by now, and that picture hasn't been shown yet.
    pub(super) fn art_is_on_its_way(&self) -> bool {
        let path = self.displayed_item.and_then(|item| self.source.path(item));
        let turning = self.scene_art.art_turning.as_ref();
        let shown = self
            .presented_epoch
            .is_some_and(|at| at >= self.content_epoch);
        turning.is_some_and(|(of, _)| Some(of.as_path()) == path) && !shown
    }

    /// Whether the text on screen isn't drawn yet: it's being looked into, or the look has
    /// just said it's art and its picture is on the way. Only while such files open as
    /// pictures, and never for long.
    pub(super) fn text_waits_for_its_picture(&self) -> bool {
        let path = self
            .open_text()
            .and_then(|open| self.source.path(open.item));
        let (Some(path), true) = (path, self.text_view.opens.art()) else {
            return false;
        };
        let soon = |since: Instant| self.now < since + SOON;
        let looking = self.scene_art.art_look.as_ref();
        let turning = self.scene_art.art_turning.as_ref();
        looking.is_some_and(|look| look.path == path && soon(look.since))
            || turning.is_some_and(|(of, since)| of == path && soon(*since))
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
        let since = self.now;
        self.scene_art.art_look = Some(ArtLook {
            path,
            answer,
            off,
            since,
        });
    }

    /// From the text's own tick: takes the look's answer when it's there. Returns whether the
    /// text still waits for it, and isn't drawn.
    pub(super) fn follow_art_look(&mut self) -> bool {
        self.take_art_answer();
        let now = self.now;
        if let Some(until) = self.scene_art.art_look.as_ref().map(|l| l.since + SOON) {
            // It has taken too long: the text is drawn as it is so far, and the host is told once.
            if now >= until && self.scene_art.art_waited != Some(until) {
                self.scene_art.art_waited = Some(until);
                self.text_changed();
            }
        }
        self.text_waits_for_its_picture()
    }

    /// Keeps a file in the form the sitting shows such files in: a picture that's a text
    /// becomes its text when Show Source was chosen last. And comes back for a look's answer
    /// for as long as it takes, which the text's own tick does only while it isn't drawn.
    pub(super) fn tick_art_form(&mut self, now: Instant) -> Option<Instant> {
        if !self.text_view.opens.art() && self.art_picture_on_screen() {
            self.show_art_as(false);
            return None;
        }
        // Also with no text open, so that a look nobody waits for any more is let go.
        self.take_art_answer();
        self.scene_art.art_look.as_ref()?;
        Some(now + self.frame_interval)
    }

    /// The look's answer, if it's there: a text that's art becomes its picture, while such
    /// files open as pictures. What's about another file than the one on screen, or the one
    /// somebody is on the way to, goes. It stays while the same file changes its form, so
    /// that nobody has to look again to know that a text has a picture.
    fn take_art_answer(&mut self) {
        let now = self.now;
        let about = self.target_item.or(self.displayed_item);
        let shown = about.and_then(|item| self.source.path(item));
        let shown = shown.map(Path::to_path_buf);
        let stale = |of: &PathBuf| shown.as_ref() != Some(of);
        let state = &mut self.scene_art;
        if state.art_look.as_ref().is_some_and(|l| stale(&l.path)) {
            state.art_look = None;
        }
        if state.art_text.as_ref().is_some_and(|(of, _)| stale(of)) {
            state.art_text = None;
        }
        // For as long as its picture takes: until then nobody has seen the file, and nothing
        // is done with it (`art_is_on_its_way`). Only its letters stop waiting after a while.
        if state.art_turning.as_ref().is_some_and(|(of, _)| stale(of)) {
            state.art_turning = None;
        }
        let Some(look) = state.art_look.as_ref() else {
            return;
        };
        let art = match look.answer.try_recv() {
            Ok(art) => art,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
        };
        let path = look.path.clone();
        state.art_look = None;
        state.art_text = Some((path.clone(), art));
        if art && self.text_view.opens.art() {
            // Its picture is on the way, and its letters stay away until then.
            self.scene_art.art_turning = Some((path, now));
            self.show_art_as(true);
        } else {
            // It's drawn now, and Show Source may have something to show.
            self.text_changed();
            self.emit_panels_changed();
        }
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
        match picture {
            true => crate::text_file::proven::say(&path, LibraryItemKind::Image),
            // Its name counts again, and that says it's a text.
            false => {
                crate::text_file::proven::unsay(&path);
                self.scene_art.art_turning = None;
            }
        }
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

    /// Item `item` is what's on screen now, with nothing else on its way: the deck is at it,
    /// so that it's also where Blaze is when the file is read anew.
    fn land(b: &mut crate::app_core_impl::text_file::tests::Bench, item: usize) {
        b.core.playlist.jump_to(item);
        b.core.target_item = Some(item);
        b.core.mark_resolved(item);
    }

    /// Ticks the text view, which follows the look, and what the whole of Blaze does about a
    /// form, until both are still.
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

    /// Two jobs that keep the readers of a file's place busy until they're let go, so that a
    /// look into it has to wait: a drive that takes its time.
    fn busy(
        b: &crate::app_core_impl::text_file::tests::Bench,
        item: usize,
    ) -> Vec<std::sync::mpsc::Sender<()>> {
        let place = crate::readers::Place::of(&path_of(&b.core, item));
        let hold = || {
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let off = Arc::new(std::sync::atomic::AtomicBool::new(false));
            b.core.scene_art.readers.run(place.clone(), off, move || {
                let _ = wait.recv();
            });
            go
        };
        vec![hold(), hold()]
    }

    /// An `.nfo` with colour codes becomes a picture once somebody has landed on it. A plain
    /// one stays the text it is, and has only its source.
    #[test]
    fn an_nfo_with_colour_codes_becomes_a_picture() {
        let mut b = files(&[
            ("first.txt", "words"),
            ("group.nfo", COLOURED),
            ("plain.nfo", "just words\r\n"),
        ]);
        // Nobody looks into a file that's only listed.
        let coloured = path_of(&b.core, 1);
        assert!(matches!(
            classify_library_file(&coloured),
            Some(LibraryItemKind::Text(_))
        ));
        let before = b.core.content_gen;
        land(&mut b, 1);
        settle(&mut b);
        assert_eq!(
            classify_library_file(&coloured),
            Some(LibraryItemKind::Image)
        );
        assert!(b.core.content_gen > before, "and it's read anew as one");
        // The plain one is looked into as well, and nothing comes of it.
        land(&mut b, 2);
        settle(&mut b);
        let plain = path_of(&b.core, 2);
        assert!(matches!(
            classify_library_file(&plain),
            Some(LibraryItemKind::Text(_))
        ));
        assert_eq!(b.core.text_shows_source(), None);
        assert_eq!(b.core.scene_art.art_text, Some((plain, false)));
    }

    /// Its colour codes never flash up as letters before the picture: at no tick on the way
    /// from landing on it to its picture is there a text to draw. A plain one shows once the
    /// look has said so, and the text's own tick is all it takes: nothing else has to wake.
    #[test]
    fn its_letters_dont_flash_up_before_the_picture() {
        let mut b = files(&[
            ("first.txt", "words"),
            ("group.nfo", COLOURED),
            ("plain.nfo", "just words\r\n"),
        ]);
        land(&mut b, 1);
        let end = Instant::now() + Duration::from_secs(20);
        let mut opened = false;
        loop {
            let now = Instant::now();
            b.core.now = now;
            let wake = b.core.tick_text_file(now);
            opened |= b.core.open_text().is_some();
            assert!(b.core.text_frame().is_none(), "its letters are drawn");
            let filed = b.core.displayed_item_for_file_action();
            assert_eq!(filed, None, "nobody has seen it yet");
            if wake.is_none() {
                break;
            }
            assert!(now < end);
            std::thread::sleep(Duration::from_micros(200));
        }
        assert!(opened, "it was a text on the way");
        // Its picture is there: from now on it can be moved and deleted.
        land(&mut b, 1);
        assert_eq!(b.core.displayed_item_for_file_action(), Some(1));
        let coloured = path_of(&b.core, 1);
        assert_eq!(
            classify_library_file(&coloured),
            Some(LibraryItemKind::Image)
        );

        land(&mut b, 2);
        b.settle();
        assert_eq!(b.texts(), ["just words"]);
        assert_eq!(b.core.text_shows_source(), None);
    }

    /// On a drive that takes its time, the picture may be long in coming after the look has
    /// said it's art. Nobody has seen the file for all that time, so nothing is done with it,
    /// and its letters aren't what's shown meanwhile either: the text is closed.
    #[test]
    fn a_picture_thats_long_in_coming_is_unseen_until_its_there() {
        let mut b = files(&[("first.txt", "words"), ("group.nfo", COLOURED)]);
        land(&mut b, 1);
        b.settle();
        assert!(b.core.scene_art.art_turning.is_some());
        for later in [SOON, SOON * 4, Duration::from_secs(30)] {
            let now = b.core.now + later;
            b.core.now = now;
            b.core.tick_art_form(now);
            b.core.tick_text_file(now);
            assert!(b.core.art_is_on_its_way(), "after {later:?}");
            assert_eq!(b.core.displayed_item_for_file_action(), None);
            assert!(b.core.open_text().is_none() && b.core.text_frame().is_none());
        }
        land(&mut b, 1);
        assert!(!b.core.art_is_on_its_way());
        assert_eq!(b.core.displayed_item_for_file_action(), Some(1));
        // Another file, and it's forgotten.
        land(&mut b, 0);
        let now = b.core.now;
        b.core.tick_art_form(now);
        assert!(b.core.scene_art.art_turning.is_none());
    }

    /// On a drive that takes its time, the text shows after a quarter of a second, as the text
    /// it is so far, and becomes its picture when the answer comes. With Show Source chosen,
    /// nothing waits at all.
    #[test]
    fn a_look_that_takes_long_shows_the_text_meanwhile() {
        let mut b = files(&[
            ("first.txt", "words"),
            ("group.nfo", COLOURED),
            ("other.nfo", COLOURED),
        ]);
        let held = busy(&b, 1);
        land(&mut b, 1);
        let now = Instant::now();
        b.core.now = now;
        while b.core.scene_art.art_look.is_none() {
            assert!(
                b.core.tick_text_file(now).is_some(),
                "it waits for its rows, then for the look"
            );
            std::thread::sleep(Duration::from_micros(200));
        }
        assert!(
            b.core.tick_text_file(now).is_some(),
            "it comes back for the answer"
        );
        assert!(b.core.text_frame().is_none());
        // A quarter of a second later there's still no answer: it's drawn, and the host is told.
        let seq = b.core.text_seq();
        b.core.now = now + SOON;
        b.core.tick_text_file(now + SOON);
        assert!(b.core.text_frame().is_some());
        assert!(b.core.text_seq() > seq);
        assert!(
            b.core.tick_art_form(now + SOON).is_some(),
            "and Blaze comes back for the answer"
        );
        // The drive answers.
        drop(held);
        settle(&mut b);
        let coloured = path_of(&b.core, 1);
        assert_eq!(
            classify_library_file(&coloured),
            Some(LibraryItemKind::Image)
        );

        // Text was chosen: the next one is drawn while it's looked into.
        land(&mut b, 1);
        b.core.dispatch_action(Action::ShowSource);
        let held = busy(&b, 2);
        land(&mut b, 2);
        let now = Instant::now();
        b.core.now = now;
        while b.core.scene_art.art_look.is_none() {
            b.core.tick_text_file(now);
            std::thread::sleep(Duration::from_micros(200));
        }
        assert!(b.core.text_frame().is_some());
        drop(held);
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
        b.settle();
        // Nobody has to look again to know that this text has a picture.
        assert!(b.core.scene_art.art_look.is_none());
        assert_eq!(b.core.text_shows_source(), Some(true));
        assert_eq!(b.texts().len(), 1, "and it's drawn at once");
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
