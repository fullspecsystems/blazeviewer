//! PDF page navigation, with the same worker and password dialog as archives.
use super::*;

impl AppCore {
    /// Only a document entered as a page deck supports physical page jumps.
    pub fn pdf_page_count(&self) -> usize {
        if self.source.page(0).is_some() {
            self.source.len()
        } else {
            0
        }
    }

    /// Page Up and Page Down in an open PDF turn its pages, and hold on to what every other program does with them (the owner, 2027-01-01). A page that's taller
    /// than the window is read to its end first. At the document's ends they're used up all the same: a folder isn't left by reading on, and Alt with the arrows,
    /// or Command, still goes to another one.
    pub(super) fn pdf_page_key(
        &mut self,
        key: BlazeKey,
        mods: contract::Modifiers,
        repeat: bool,
    ) -> bool {
        // Somebody who has given these keys to something else means that.
        let usual = match key {
            BlazeKey::PageUp => Action::PrevFolder,
            BlazeKey::PageDown => Action::NextFolder,
            _ => return false,
        };
        let means = self.keymap.action_for(&mods.chord_with(key));
        if means != Some(usual) || self.pdf_page_count() == 0 {
            return false;
        }
        let on = key == BlazeKey::PageDown;
        if self.held.contains_key(&key) {
            return true; // it's going through the pages
        }
        // The page that's on its way is another one's business: a press while it comes does what it does for Space.
        if self.displayed_item == self.target_item && self.pans_a_window(on) {
            return true;
        }
        let nav = if on { Nav::Forward } else { Nav::Backward };
        if self.pdf_ends(nav) {
            return true;
        }
        self.page_from_its_end = !on;
        match repeat {
            // It was held to read down a tall page. The next one is read as well, and not flown past.
            true => self.take_step(nav, Step::Press),
            false => {
                let act = if on { Action::Next } else { Action::Prev };
                self.nav_start(key, act);
            }
        }
        true
    }

    /// Nothing comes after this page of the PDF, or before it.
    fn pdf_ends(&self, nav: Nav) -> bool {
        let at = self.playlist.current().unwrap_or(0);
        match nav {
            Nav::Backward => at == 0,
            _ => at + 1 >= self.pdf_page_count(),
        }
    }

    /// A held Page key stops at the document's last page and its first one, while a held Space begins again.
    pub(super) fn held_page_key_is_at_the_end(&self, nav: Nav) -> bool {
        let by_page_key = [BlazeKey::PageUp, BlazeKey::PageDown]
            .iter()
            .any(|key| self.held.contains_key(key));
        by_page_key && self.pdf_page_count() > 0 && self.pdf_ends(nav)
    }

    /// Moves a page that's taller than the window by nearly the window's height. `false`: its end is in sight already, or all of it is.
    pub(super) fn pans_a_window(&mut self, on: bool) -> bool {
        let Some((iw, ih, sw, sh)) = self.screen_and_image() else {
            return false;
        };
        let most = self.view.max_pan(iw, ih, sw, sh)[1];
        let left = if on {
            self.view.pan[1] + most
        } else {
            most - self.view.pan[1]
        };
        if !self.view.pannable_axes(iw, ih, sw, sh)[1] || left <= ViewTransform::PAN_DEADZONE_PX {
            return false;
        }
        let window = 0.9 * sh as f32;
        self.pan_by_pixels(0.0, if on { -window } else { window });
        true
    }

    /// A PDF's page that's taller than the window begins at its top, as it's read, and at its end for whoever has come back to it with Page Up.
    pub(super) fn start_pdf_page(&mut self, item: usize) {
        let from_its_end = std::mem::take(&mut self.page_from_its_end);
        if self.source.page(item).is_none() {
            return;
        }
        let size = self.meta_cache.get(&item).map(|m| (m.w.max(1), m.h.max(1)));
        let (Some(fit), Some((w, h))) = (self.fit, size) else {
            return;
        };
        let (width, height) = self.content_insets.content(fit.max_width, fit.max_height);
        let most = self.view.max_pan(w, h, width, height)[1];
        self.view.pan[1] = if from_its_end { -most } else { most };
    }

    /// Label pages by position, not by the document name repeated in every cell.
    pub fn thumbnail_name(&self, i: usize) -> String {
        if let Some(name) = crate::pdf::page_name(self.source.as_ref(), i) {
            return name;
        }
        if self.source.feature(i).is_some() {
            let label = self.disc_title_label(i);
            if self.source.is_disc_library() {
                // Which disc, and for one of several episodes which of them.
                let disc = self.source.name(i).split(" · ").next().unwrap_or_default();
                let one_film = self.source.feature(i).is_some_and(|f| f.is_main());
                return if one_film {
                    disc.to_string()
                } else {
                    format!("{disc} · {label}")
                };
            }
            return if i >= self.disc_extras_start() {
                format!("Extra · {label}")
            } else {
                label
            };
        }
        let name = self.source.name(i);
        // A library's photos have no names worth showing.
        if let Some(date) = self.library_stamp(i).filter(|_| name.is_empty()) {
            return date;
        }
        name.rsplit(['/', '\\']).next().unwrap_or(name).to_string()
    }

    /// A PDF can be a folder item, an archive entry, a page or a lock card.
    /// Help is available before decoding and never requires a password.
    pub fn pdf_presented(&self) -> bool {
        self.displayed_item.is_some_and(|i| {
            self.source.page(i).is_some() || blaze_decode::pdf::is_pdf(self.source.name(i))
        })
    }

    /// A locked PDF needs a persistent note even if the information line is off.
    pub fn locked_pdf_presented(&self) -> bool {
        self.current.is_none()
            && self.current_nothing_to_show()
            && self
                .displayed_item
                .is_some_and(|i| blaze_decode::pdf::is_pdf(self.source.name(i)))
    }

    /// Commands that need pixels cannot act on a lock card. Only Open asks
    /// for a password. In particular, don't cache a pre-unlock OCR error.
    pub(super) fn reject_locked_pdf(&mut self) -> bool {
        if !self.locked_pdf_presented() {
            return false;
        }
        self.show_toast(&self.current_decode_error());
        true
    }

    pub(super) fn pdf_openable(&self, item: usize) -> bool {
        let actionable = match &self.current {
            Some(meta) => meta.pages.is_some_and(|n| n > 1),
            None => self.current_nothing_to_show(),
        };
        actionable && crate::pdf::is_document(self.source.as_ref(), item)
    }

    /// `P` on a PDF inside an archive. Its pages open from the bytes the archive deck reads into
    /// RAM, and the deck is kept so `Alt+Up` can return to it ([`crate::ArchivePdf`]).
    pub(super) fn open_archive_pdf(&mut self, item: usize) {
        let Some(archive) = self.source.container() else {
            return;
        };
        let path = Self::archive_member_path(archive, self.source.name(item));
        if path == archive {
            return;
        }
        self.archive_pdf = Some(crate::ArchivePdf {
            path: path.clone(),
            deck: Arc::clone(&self.source),
            item,
            root: self.root.clone(),
            scope: self.archive_scope.clone(),
            entered: false,
        });
        self.open_plan(
            blaze_core::open::Source::Archive(path),
            blaze_core::open::Cursor::First,
        );
    }

    /// Forget a PDF still opening from an archive, once its open ends without its pages (`path`:
    /// only the open of that document). An entered PDF's return frame belongs to its deck and
    /// goes with it instead.
    pub(super) fn forget_pending_archive_pdf(&mut self, path: Option<&Path>) {
        if self
            .archive_pdf
            .as_ref()
            .is_some_and(|a| !a.entered && path.is_none_or(|p| p == a.path))
        {
            self.archive_pdf = None;
        }
    }

    /// The archive file and entry name a PDF's pages came from, while they are the deck.
    pub(super) fn archive_pdf_entry(&self) -> Option<(&Path, &str)> {
        let a = self.archive_pdf.as_ref().filter(|a| a.entered)?;
        Some((a.deck.container()?, a.deck.name(a.item)))
    }

    /// The archive that's open, for the line under the title: "Holiday.zip · 6 of 36" (the owner, 2026-12-29). A long name is shortened
    /// in the middle, so that the count stays whole. A PDF's pages have its name in the title already.
    pub fn archive_title(&self) -> Option<String> {
        let archive = self.disk_container()?;
        let pages = self.source.page(0).is_some() && self.archive_pdf_entry().is_none();
        let name = crate::engine::file_name_of(&archive.to_string_lossy());
        (!pages).then(|| crate::browse_picks::short_to(&name, 40))
    }

    /// The deck's container as a file on disk: the archive for the pages of a PDF from one,
    /// whose own place exists only inside it. What Open and Export start beside.
    pub fn disk_container(&self) -> Option<&Path> {
        match self.archive_pdf_entry() {
            Some((archive, _)) => Some(archive),
            None => self.source.container(),
        }
    }

    /// Leave the pages of a PDF opened inside an archive: put the archive deck back as it was,
    /// from RAM, on the PDF. `false` when the deck isn't such a PDF.
    pub(super) fn return_to_archive(&mut self) -> bool {
        if self.source.page(0).is_none() || !self.archive_pdf.as_ref().is_some_and(|a| a.entered) {
            return false;
        }
        let a = self.archive_pdf.take().expect("checked above");
        self.climb_anchor = None;
        self.rebuild_playlist(a.deck, a.root, None, false, a.item);
        self.archive_scope = a.scope;
        true
    }

    pub(super) fn install_pdf(&mut self, r: crate::scan::Resolved) {
        let from_archive = self.archive_pdf.take().filter(|a| a.path == r.root);
        // Still the deck the PDF is in? The user may have moved on to another item meanwhile.
        let same_deck = match &from_archive {
            Some(a) => Arc::ptr_eq(&self.source, &a.deck),
            None => {
                let here = |i: usize| self.source.path(i) == Some(r.root.as_path());
                self.displayed_item.is_some_and(here) || (0..self.source.len()).any(here)
            }
        };
        // A one-page PDF only needed unlocking. Keep the deck, the cursor where the user is now,
        // and the pane.
        if let Some(item) = self
            .displayed_item
            .filter(|_| r.source.len() == 1 && same_deck)
        {
            self.archive_passwords.attach(self.source.as_ref());
            // Prefetch may already have discovered other locked documents.
            // A newly proven password makes all those misses worth retrying.
            let source = &self.source;
            let pdf = |i: usize| crate::pdf::is_document(source.as_ref(), i);
            self.failed_reason.retain(|i, r| {
                if r.nothing_to_show && pdf(*i) {
                    self.failed.remove(i);
                    self.exif_cache.remove(i);
                    false
                } else {
                    true
                }
            });
            self.thumbs.failed.retain(|i| !pdf(*i));
            self.pool.retry_documents(source.as_ref());
            self.pending_uploads
                .retain(|o| !self.pool.obsolete_document_failure(source.as_ref(), o));
            if self.details_probe.as_ref().is_some_and(|p| p.item == item) {
                self.details_probe = None;
            }
            self.presented_epoch = None;
            self.target_item = Some(item);
            self.request_prefetch();
            self.draw();
            return;
        }
        self.rebuild_playlist(r.source, r.root, None, false, 0);
        self.archive_pdf = from_archive.map(|a| crate::ArchivePdf { entered: true, ..a });
        if self.native_thumbs && !self.thumbs_visible() {
            let saved = (self.folder_tree_open, self.left_tab, self.panels.hidden);
            self.toggle_thumbnails();
            self.pdf_pane_restore = Some(saved);
        }
    }

    pub(super) fn restore_pdf_pane(&mut self) {
        if let Some((open, tab, hidden)) = self.pdf_pane_restore.take() {
            self.folder_tree_open = open;
            self.left_tab = tab;
            self.panels.hidden = hidden;
            self.emit_panels_changed();
        }
    }

    /// A locked face has no pixels and therefore no current photo. Synthesize only
    /// its readout, leaving the failure state intact for the note and password UI.
    pub(super) fn info_meta(&self) -> Option<std::borrow::Cow<'_, crate::meta::PhotoMeta>> {
        use std::borrow::Cow;
        if let Some(m) = self.current.as_ref() {
            return Some(Cow::Borrowed(m));
        }
        let item = self.displayed_item?;
        if !self.locked_pdf_presented() {
            return None;
        }
        Some(Cow::Owned(crate::meta::PhotoMeta {
            rel: self.source.name(item).into(),
            w: 0,
            h: 0,
            size: None,
            pages: None,
            codec: "PDF",
            animated: None,
            model: None,
            recovered: None,
            taken: None,
            song: None,
            karaoke: false,
        }))
    }

    pub(super) fn pdf_position(&self, count: u32, line: bool) -> String {
        if let Some((i, page)) = self
            .displayed_item
            .and_then(|i| self.source.page(i).map(|p| (i, p)))
        {
            let position = format!("{} of {}", pages(page + 1), pages(count));
            let text = match self.source.page_label(i) {
                Some(label) => format!("{label} ({position})"),
                None => position,
            };
            if line {
                format!("Page {text}")
            } else {
                text
            }
        } else if !line {
            pages(count)
        } else if count == 1 {
            "1 page".into()
        } else {
            format!("{} pages", pages(count))
        }
    }
}

/// How many pages, or which of them, with commas between the thousands.
fn pages(n: u32) -> String {
    crate::words::number(n as usize)
}

#[cfg(test)]
mod readout_tests {
    use super::*;
    use crate::app_core_impl::test_support::{photos_named, test_core};

    #[test]
    fn pdf_readouts_use_page_counts_and_honor_resolution() {
        let mut c = test_core();
        c.source = photos_named(&["report.pdf"]);
        c.displayed_item = Some(0);
        c.settings.info_show_folder = false;
        c.settings.info_show_filename = true;
        c.settings.info_show_resolution = true;
        c.settings.info_show_codec = true;
        c.current = Some(crate::meta::PhotoMeta {
            rel: "report.pdf".into(),
            codec: "PDF",
            w: 612,
            h: 792,
            size: None,
            pages: Some(12),
            animated: None,
            model: None,
            recovered: None,
            taken: None,
            song: None,
            karaoke: false,
        });
        assert_eq!(
            c.info_line_content().unwrap(),
            "report.pdf · 12 pages · PDF"
        );
        // A long one has its comma, as a line and as a row of Details.
        c.current.as_mut().unwrap().pages = Some(1_200);
        assert_eq!(
            c.info_line_content().unwrap(),
            "report.pdf · 1,200 pages · PDF"
        );
        assert_eq!(c.pdf_position(1_200, false), "1,200");
        c.current.as_mut().unwrap().pages = Some(1);
        assert_eq!(c.info_line_main().unwrap(), "report.pdf · 1 page");
        assert_eq!(c.play_hint_kind(), 0);
        c.toggle_play_pause();
        assert!(!c
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::BeginArchiveOpen { .. })));
        c.settings.info_show_resolution = false;
        assert_eq!(c.info_line_content().unwrap(), "report.pdf · PDF");
    }
}

#[cfg(all(
    test,
    any(
        target_os = "macos",
        windows,
        all(target_os = "linux", feature = "linux-pdf")
    )
))]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{photos_named, test_core};
    use crate::archive_open::ArchiveOutcome;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures")
            .join(name)
    }

    fn open(c: &mut AppCore, path: &Path, pw: Option<&str>) -> ArchiveOutcome {
        assert!(matches!(
            c.begin_archive_open(path.to_owned(), pw.map(Into::into)),
            ArchiveOutcome::Pending
        ));
        landed(c)
    }

    /// Wait for the open in flight to finish.
    fn landed(c: &mut AppCore) -> ArchiveOutcome {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let result = c.poll_archive_load();
            if result.is_terminal() {
                return result;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_pdf_page_copies_the_document_path_without_becoming_editable() {
        let mut c = test_core();
        let path = fixture("pages.pdf");
        assert!(matches!(open(&mut c, &path, None), ArchiveOutcome::Opened));
        c.displayed_item = Some(1);
        c.dispatch_action(Action::CopyPath);
        let copied = c.effects.iter().find_map(|e| match e {
            contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Text {
                text, ..
            }) => Some(text.as_str()),
            _ => None,
        });
        assert_eq!(copied, path.to_str());
        assert!(c.source.path(1).is_none());
        assert!(c.can_reveal());
        assert!(!c.can_modify_file());
        c.dispatch_action(Action::RevealInFileManager);
        assert!(matches!(c.effects.pop(), Some(contract::CoreEffect::RevealPath(p)) if p == path));
        c.show_context_menu();
        assert!(
            matches!(c.effects.pop(), Some(contract::CoreEffect::ShowContextMenu(menu))
            if menu.can_reveal && !menu.can_modify_file)
        );
    }

    #[test]
    fn jump_to_a_physical_page_only_in_the_requesting_document() {
        let mut c = test_core();
        c.dispatch_action(Action::GoToPage);
        assert_eq!(c.pdf_page_count(), 0);
        assert!(!c
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::ShowDialog(_))));
        let path = fixture("pages.pdf");
        assert!(matches!(open(&mut c, &path, None), ArchiveOutcome::Opened));
        c.displayed_item = Some(0);
        c.dispatch_action(Action::GoToPage);
        assert!(matches!(
            c.effects.pop(),
            Some(contract::CoreEffect::ShowDialog(
                contract::DialogKind::GoToPage
            ))
        ));
        let deck = c.content_gen;
        let last = c.pdf_page_count();
        assert!(last >= 3);
        for (request, page) in [(deck, 0), (deck, last + 1), (deck.wrapping_add(1), 2)] {
            c.handle_dialog_resolved(contract::DialogResult::PageChosen {
                deck: request,
                page,
            });
            assert_eq!(c.playlist.current(), Some(0));
        }
        c.handle_dialog_resolved(contract::DialogResult::PageChosen { deck, page: last });
        assert_eq!(c.playlist.current(), Some(last - 1));
        assert_eq!(c.target_item, Some(last - 1));
    }

    fn meta(w: u32, h: u32) -> crate::meta::PhotoMeta {
        crate::meta::PhotoMeta {
            rel: String::new(),
            w,
            h,
            size: None,
            codec: "PDF",
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            song: None,
            karaoke: false,
        }
    }

    /// The three pages of a PDF, the first one on the screen.
    fn on_page_one() -> AppCore {
        let mut c = test_core();
        assert!(matches!(
            open(&mut c, &fixture("pages.pdf"), None),
            ArchiveOutcome::Opened
        ));
        c.fit = Some(blaze_decode::FitBox {
            max_width: 800,
            max_height: 600,
        });
        arrive(&mut c);
        c
    }

    /// Each row had the document's name and size (the owner, 2027-01-02).
    #[test]
    fn the_pages_have_names_of_their_own_in_browse() {
        use crate::app_core_impl::browse::tests::{at, rows, settle};
        use crate::browse::{Sort, SortBy};
        let mut c = on_page_one();
        c.native_toast = true;
        c.show_browse(true);
        settle(&mut c);
        let all: Vec<String> = (0..c.source.len()).map(|i| c.thumbnail_name(i)).collect();
        assert!(all.len() > 1 && all[0].starts_with("Page "), "{all:?}");
        assert_eq!(rows(&c), all);
        // By name and by size they stay in the document's order, and a page has no size.
        for by in [SortBy::Name, SortBy::Size] {
            c.browse_set_sort(Sort {
                by,
                reversed: false,
            });
            settle(&mut c);
            assert_eq!(rows(&c), all);
        }
        assert_eq!(c.browse_facts(0).and_then(|f| f.size), None);
        // No page is a file, so neither command begins anything with the document.
        let second = at(&c, &all[1], 0);
        c.browse_focus(second);
        c.effects.clear();
        assert!(c.browse_rename(second, "Other.pdf").is_err());
        c.browse_trash_picked();
        let asks = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::ShowDialog(_));
        assert!(!c.effects.iter().any(asks), "{:?}", c.effects);
        assert!(fixture("pages.pdf").exists());
        c.browse_set_filter(all.last().unwrap());
        settle(&mut c);
        assert_eq!(rows(&c), all[all.len() - 1..]);
    }

    /// The page that's on its way is there.
    fn arrive(c: &mut AppCore) {
        let item = c.playlist.current();
        (c.displayed_item, c.target_item) = (item, item);
        c.view_for(item.unwrap());
    }

    fn press(c: &mut AppCore, key: BlazeKey, repeat: bool) {
        c.effects.clear();
        let mods = contract::Modifiers::NONE;
        c.handle(contract::CoreEvent::KeyDown { key, mods, repeat });
        let leaves =
            |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::BeginDirScan { .. });
        assert!(!c.effects.iter().any(leaves), "{key:?} leaves the document");
    }

    /// The owner, 2027-01-01: "We should be using page up and page down to navigate through PDFs".
    #[test]
    fn the_page_keys_turn_the_pages() {
        let mut c = on_page_one();
        let last = c.pdf_page_count() - 1;
        press(&mut c, BlazeKey::PageUp, false);
        assert_eq!(
            c.playlist.current(),
            Some(0),
            "nothing comes before the first"
        );
        for page in 1..=last {
            press(&mut c, BlazeKey::PageDown, false);
            c.handle(contract::CoreEvent::KeyUp {
                key: BlazeKey::PageDown,
            });
            assert_eq!(c.playlist.current(), Some(page));
            arrive(&mut c);
        }
        press(&mut c, BlazeKey::PageDown, false);
        assert_eq!(
            c.playlist.current(),
            Some(last),
            "and nothing after the last"
        );
        assert!(c.held.is_empty());
        press(&mut c, BlazeKey::PageUp, false);
        assert_eq!(c.playlist.current(), Some(last - 1));
    }

    /// Held down, they go through the pages as Space does, but not round and round.
    #[test]
    fn a_held_page_key_stops_at_the_last_page() {
        let mut c = on_page_one();
        press(&mut c, BlazeKey::PageDown, false);
        assert_eq!(c.held_nav(), Some(Nav::Forward));
        assert!(!c.held_page_key_is_at_the_end(Nav::Forward));
        arrive(&mut c);
        press(&mut c, BlazeKey::PageDown, true);
        assert_eq!(
            c.playlist.current(),
            Some(1),
            "the key's own repeat adds nothing to that"
        );
        c.go_to_last();
        arrive(&mut c);
        assert!(c.held_page_key_is_at_the_end(Nav::Forward));
        assert!(!c.held_page_key_is_at_the_end(Nav::Backward));
        c.held.clear();
        c.held.insert(BlazeKey::Space, Action::Next);
        assert!(
            !c.held_page_key_is_at_the_end(Nav::Forward),
            "Space is as it was"
        );
    }

    /// A page that's taller than the window is read to its end, and the next one begins at its top. Back, it's the other way round.
    #[test]
    fn a_tall_page_is_read_before_its_turned() {
        let mut c = on_page_one();
        c.view.mode = ScaleMode::Fill;
        let tall = |c: &mut AppCore| {
            c.nav_tip.image = Some((600, 1350));
            for item in 0..3 {
                c.meta_cache.insert(item, meta(600, 1350));
            }
            arrive(c);
        };
        tall(&mut c);
        // 800 by 1,800 in a window of 800 by 600: it goes from 600 to -600.
        assert_eq!(c.view.pan[1], 600.0, "it begins at its top");
        let mut at = Vec::new();
        for _ in 0..3 {
            press(&mut c, BlazeKey::PageDown, true);
            at.push((c.playlist.current().unwrap(), c.view.pan[1]));
        }
        assert_eq!(at, [(0, 60.0), (0, -480.0), (0, -600.0)]);
        press(&mut c, BlazeKey::PageDown, true);
        assert_eq!(c.playlist.current(), Some(1));
        assert!(
            c.held.is_empty(),
            "whoever holds it reads on, and doesn't fly"
        );
        arrive(&mut c);
        assert_eq!(c.view.pan[1], 600.0);
        press(&mut c, BlazeKey::PageUp, false);
        assert_eq!(c.playlist.current(), Some(0));
        c.held.clear();
        arrive(&mut c);
        assert_eq!(c.view.pan[1], -600.0, "where somebody was");
        press(&mut c, BlazeKey::PageUp, false);
        assert_eq!((c.playlist.current(), c.view.pan[1]), (Some(0), -60.0));
    }

    /// Whoever has given the keys to something else gets that.
    #[test]
    fn other_page_keys_stay_what_they_are() {
        let mut c = on_page_one();
        c.keymap.clear_slot(Action::NextFolder, 1);
        assert!(!c.pdf_page_key(BlazeKey::PageDown, contract::Modifiers::NONE, false));
        let mut c = test_core();
        assert!(
            !c.pdf_page_key(BlazeKey::PageDown, contract::Modifiers::NONE, false),
            "a folder"
        );
    }

    #[test]
    fn previous_folder_returns_to_the_document_from_any_page() {
        let mut c = test_core();
        let path = fixture("pages.pdf");
        assert!(matches!(open(&mut c, &path, None), ArchiveOutcome::Opened));
        c.settings.show_archives = false;
        c.displayed_item = Some(2);
        c.effects.clear();
        c.dispatch_action(Action::PrevFolder);
        let (roots, cursor) = queued_folder_scan(&c);
        assert_eq!(roots, &[path.parent().unwrap()]);
        assert!(matches!(cursor, blaze_core::open::Cursor::At(p) if p == &path));
    }

    fn queued_folder_scan(c: &AppCore) -> (&[PathBuf], &blaze_core::open::Cursor) {
        c.effects
            .iter()
            .find_map(|e| match e {
                contract::CoreEffect::BeginDirScan {
                    source: blaze_core::open::Source::Scan { roots, .. },
                    cursor,
                    ..
                } => Some((roots.as_slice(), cursor)),
                _ => None,
            })
            .expect("a folder scan was queued")
    }

    #[test]
    fn pdf_breadcrumb_includes_the_file_and_opens_its_ancestors() {
        let mut c = test_core();
        c.native_tree = true;
        let path = fixture("pages.pdf");
        assert!(matches!(open(&mut c, &path, None), ArchiveOutcome::Opened));
        c.displayed_item = Some(1);
        assert!(!c.tree_is_fs(), "the Folders pane keeps its up row");
        assert_eq!(c.breadcrumb_path().as_ref(), Some(&path));
        // The Windows bar's steps end at the document, which doesn't open; its folder does.
        let steps = c.breadcrumb_crumbs();
        let (doc, folder) = (&steps[steps.len() - 1], &steps[steps.len() - 2]);
        assert_eq!(doc.kind, crate::fs_tree::CrumbKind::Document);
        assert!(!doc.opens);
        assert_eq!(folder.path, path.parent().unwrap());
        assert!(folder.opens);
        c.effects.clear();
        c.open_breadcrumb(path.parent().unwrap().to_owned());
        let (_, cursor) = queued_folder_scan(&c);
        assert!(matches!(cursor, blaze_core::open::Cursor::At(p) if p == &path));
        c.effects.clear();
        let ancestor = path.parent().unwrap().parent().unwrap().to_owned();
        c.open_breadcrumb(ancestor.clone());
        assert_eq!(queued_folder_scan(&c).0, &[ancestor]);
    }

    #[test]
    fn pdf_pages_share_bytes_but_not_ink_or_identity() {
        let mut c = test_core();
        c.native_thumbs = true;
        let path = fixture("pages.pdf");
        c.source = Arc::new(FsSource::new(vec![path.clone()]));
        c.displayed_item = Some(0);
        let img = decode_item(c.source.as_ref(), 0, None, false).unwrap();
        c.current = Some(meta_for(c.source.as_ref(), 0, path.parent().unwrap(), &img));
        assert_eq!(c.play_hint_kind(), 3);
        c.toggle_play_pause();
        assert!(c.effects.iter().any(
            |e| matches!(e,contract::CoreEffect::BeginArchiveOpen{path:p,password:None} if p==&path)
        ));
        assert!(matches!(open(&mut c, &path, None), ArchiveOutcome::Opened));
        assert!(c.thumbs_visible());
        assert_eq!(c.source.len(), 3);
        assert!(c.source.path(0).is_none());
        assert_ne!(c.item_id(0), c.item_id(1));
        assert_ne!(c.frame_key(0), c.frame_key(1));
        assert_eq!(c.thumbnail_name(1), "Page 2");
        for purpose in [
            crate::decode_pool::Purpose::Thumb,
            crate::decode_pool::Purpose::Display,
        ] {
            let img = crate::engine::decode_item_for(
                c.source.as_ref(),
                1,
                Some(blaze_decode::FitBox {
                    max_width: 512,
                    max_height: 512,
                }),
                false,
                purpose,
                &std::sync::atomic::AtomicBool::new(false),
            )
            .unwrap();
            let mid = (img.height / 2 * img.width + img.width / 2) as usize * 4;
            assert!(img.pixels[mid + 1] > 200 && img.pixels[mid] < 150);
            c.displayed_item = Some(1);
            // The 1:1 size stays the same even when the fit is only 512px.
            assert_eq!((img.orig_width, img.orig_height), (1275, 1650));
            c.current = Some(meta_for(c.source.as_ref(), 1, &path, &img));
            assert!(c.info_line_main().unwrap().contains("Page 2 of 3"));
            assert_eq!(c.play_hint_kind(), 0);
        }
        // Export and Copy freeze the displayed page before navigation resumes.
        let (frame, _) = c.export_frame(1);
        let frame = frame.unwrap();
        assert_eq!(frame.name_suffix(), "-page2");
        let image = crate::frame_capture::capture(
            c.source.as_ref(),
            1,
            &frame,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!((image.width, image.height), (1275, 1650));
        let mid = (image.height / 2 * image.width + image.width / 2) as usize * 4;
        assert!(image.pixels[mid + 1] > 200 && image.pixels[mid] < 150);

        // Only one background probe owns a receiver. Returning to a page must
        // be able to start another after its receiver was superseded.
        c.ensure_exif_cached(0);
        c.ensure_exif_cached(1);
        assert!(!c.exif_cache.contains_key(&0));
        c.ensure_exif_cached(0);
        assert_eq!(c.details_probe.as_ref().unwrap().item, 0);
        c.settings.show_archives = false;
        c.open_parent_cmd();
        assert!(c.effects.iter().any(|e|matches!(e,contract::CoreEffect::BeginDirScan{cursor:blaze_core::open::Cursor::At(p),..} if p==&path)));
        c.rebuild_playlist(photos_named(&["pages.pdf"]), "p".into(), None, false, 0);
        assert!(!c.folder_tree_open);
        assert!(matches!(open(&mut c, &path, None), ArchiveOutcome::Opened));
        c.toggle_thumbnails();
        c.toggle_thumbnails();
        c.rebuild_playlist(photos_named(&["pages.pdf"]), "p".into(), None, false, 0);
        assert!(c.thumbs_visible(), "user's explicit pane choice wins");
    }

    /// One entry of an archive, `book.cbz`, that doesn't exist on disk.
    struct OneEntry(&'static str, &'static [u8]);

    impl ItemSource for OneEntry {
        fn len(&self) -> usize {
            1
        }
        fn name(&self, _: usize) -> &str {
            self.0
        }
        fn container(&self) -> Option<&Path> {
            Some(Path::new("book.cbz"))
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            Ok(self.1.to_vec())
        }
    }

    /// A PDF inside an archive opens from the bytes the archive deck reads into RAM: here the
    /// archive doesn't even exist on disk, so a read from its path would fail.
    #[test]
    fn a_pdf_entry_opens_from_ram() {
        let pages = include_bytes!("../../../blaze-decode/tests/fixtures/pages.pdf");
        let mut c = test_core();
        c.source = Arc::new(OneEntry("inside/report.PDF", pages));
        c.displayed_item = Some(0);
        let img = decode_item(c.source.as_ref(), 0, None, false).unwrap();
        assert_eq!(img.pages, Some(3));
        c.current = Some(meta_for(c.source.as_ref(), 0, Path::new("book.cbz"), &img));
        assert_eq!(c.play_hint_kind(), 3);
        c.toggle_play_pause();
        let inside = Path::new("book.cbz").join("inside").join("report.PDF");
        assert!(c.effects.iter().any(|e| matches!(e,
            contract::CoreEffect::BeginArchiveOpen { path, password: None } if path == &inside)));
        assert!(matches!(
            open(&mut c, &inside, None),
            ArchiveOutcome::Opened
        ));
        assert_eq!(c.source.len(), 3);
        assert_eq!(c.source.container(), Some(inside.as_path()));
        assert_eq!(c.current_file_name(), "report.PDF");
    }

    /// A temp ZIP of the PDF fixtures, AES-256 encrypted when `password` is given.
    fn pdf_zip(tag: &str, password: Option<&str>) -> PathBuf {
        use std::io::Write;
        use zip::{write::SimpleFileOptions, AesMode, ZipWriter};
        let path =
            std::env::temp_dir().join(format!("blaze_pdfs_{tag}_{}.zip", std::process::id()));
        let mut zw = ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (entry, file) in [
            ("docs/locked-pages.pdf", "locked-pages.pdf"),
            ("docs/pages.pdf", "pages.pdf"),
            ("locked.pdf", "locked.pdf"),
        ] {
            let mut options = SimpleFileOptions::default();
            if let Some(pw) = password {
                options = options.with_aes_encryption(AesMode::Aes256, pw);
            }
            zw.start_file(entry, options).unwrap();
            zw.write_all(&std::fs::read(fixture(file)).unwrap())
                .unwrap();
        }
        zw.finish().unwrap();
        path
    }

    /// Open `zip` as the deck, the way the picker or a door does.
    fn open_zip(c: &mut AppCore, zip: &Path, password: Option<&str>) {
        let mut done = c.begin_archive_open(zip.to_owned(), password.map(Into::into));
        if password.is_some() {
            // Checking a password decrypts a whole entry: never on the event loop.
            assert!(matches!(done, ArchiveOutcome::Pending), "{done:?}");
            done = landed(c);
        }
        assert!(matches!(done, ArchiveOutcome::Opened), "{done:?}");
    }

    /// Put deck entry `name` on screen as a decode would land it: its first page, or its lock
    /// card when the PDF is locked.
    fn show_entry(c: &mut AppCore, name: &str) -> usize {
        let item = (0..c.source.len())
            .find(|&i| c.source.name(i) == name)
            .unwrap();
        c.playlist.jump_to(item);
        c.displayed_item = Some(item);
        c.target_item = Some(item);
        c.failed.remove(&item);
        match decode_item(c.source.as_ref(), item, None, false) {
            Ok(img) => {
                let root = c.root.clone();
                c.current = Some(meta_for(c.source.as_ref(), item, &root, &img));
            }
            Err(e) => {
                c.current = None;
                c.failed.insert(item);
                c.failed_reason.insert(item, crate::engine::fail_reason(&e));
                c.present_failed(item);
            }
        }
        item
    }

    fn effect_opens(c: &AppCore, inside: &Path) -> bool {
        c.effects.iter().any(|e| {
            matches!(e, contract::CoreEffect::BeginArchiveOpen { path, password: None } if path == inside)
        })
    }

    /// The owner's case: a PDF inside an encrypted archive. `P` opens its pages, and `Alt+Up`
    /// puts the archive deck back from RAM on the PDF, with no reopening and no second prompt.
    #[test]
    fn a_pdf_inside_an_encrypted_zip_opens_and_returns_to_the_archive() {
        let zip = pdf_zip("encrypted", Some("blaze"));
        let mut c = test_core();
        c.native_tree = true;
        open_zip(&mut c, &zip, Some("blaze"));
        let archive = Arc::clone(&c.source);
        let item = show_entry(&mut c, "docs/pages.pdf");
        assert_eq!(c.play_hint_kind(), 3, "the Open cue");
        c.effects.clear();
        c.toggle_play_pause();
        let inside = zip.join("docs").join("pages.pdf");
        assert!(effect_opens(&c, &inside));
        assert!(matches!(
            open(&mut c, &inside, None),
            ArchiveOutcome::Opened
        ));
        assert_eq!(c.source.len(), 3);
        assert_eq!(c.source.page(2), Some(2));
        assert_eq!(c.source.container(), Some(inside.as_path()));
        assert_eq!(
            c.breadcrumb_path(),
            Some(inside.clone()),
            "the path bar runs through it"
        );
        // The Windows bar marks the archive and the document, and the folder inside opens.
        let steps = c.breadcrumb_crumbs();
        let kind = |p: &Path| steps.iter().find(|s| s.path == p).map(|s| s.kind);
        assert_eq!(kind(&zip), Some(crate::fs_tree::CrumbKind::Archive));
        assert_eq!(kind(&inside), Some(crate::fs_tree::CrumbKind::Document));
        assert!(steps.iter().any(|s| s.path == zip.join("docs") && s.opens));
        // A page is part of an open document, not one to open again.
        show_entry(&mut c, "pages.pdf");
        assert_eq!(c.play_hint_kind(), 0);
        // Pages are located and copied like the entry they came from, and Open and Export
        // start beside the archive: the PDF's own "folder" exists only inside it.
        assert_eq!(c.disk_container(), Some(zip.as_path()));
        assert!(!c.can_reveal(), "a member of a ZIP has no file path");
        let rows = c.details_panel().rows;
        let place = format!("{} › docs", zip.display());
        assert!(
            rows.iter()
                .any(|r| matches!(r, DetailRow::Span { text, .. } if text == &place)),
            "{rows:?}"
        );
        c.effects.clear();
        c.copy_path();
        assert!(c.effects.iter().any(|e| matches!(e,
            contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Text { text, .. })
                if text == "docs/pages.pdf")));
        c.open_picker(false);
        let beside = zip.parent().unwrap().to_owned();
        assert!(c.effects.iter().any(|e| matches!(e,
            contract::CoreEffect::OpenFilePanel { start_dir } if start_dir == &beside)));
        c.anim_hint_shown_for = Some(item); // as if the cue had flashed on this index here

        c.effects.clear();
        c.open_parent_cmd();
        assert!(
            !c.effects.iter().any(|e| matches!(
                e,
                contract::CoreEffect::BeginDirScan { .. }
                    | contract::CoreEffect::BeginArchiveOpen { .. }
            )),
            "back from RAM, not a reopen: {:?}",
            c.effects
        );
        assert!(Arc::ptr_eq(&c.source, &archive));
        assert_eq!(c.playlist.current(), Some(item));
        let scope = c.archive_scope.as_ref().unwrap();
        assert!(scope.prefix.is_empty() && Arc::ptr_eq(&scope.full, &archive));
        assert!(c.archive_pdf.is_none());
        assert_eq!(
            c.anim_hint_shown_for, None,
            "the Open cue shows again on return"
        );
        // Its locked neighbour shares the archive's password, which unlocked it already.
        show_entry(&mut c, "docs/locked-pages.pdf");
        assert!(!c.locked_pdf_presented());
        let _ = std::fs::remove_file(zip);
    }

    /// A locked PDF in an archive asks for its password like one in a folder. The password it
    /// proves then unlocks the archive's other locked PDFs in the background.
    #[test]
    fn a_locked_pdf_in_an_archive_asks_for_its_password() {
        let zip = pdf_zip("locked", None);
        let mut c = test_core();
        open_zip(&mut c, &zip, None);
        let item = show_entry(&mut c, "docs/locked-pages.pdf");
        assert!(c.locked_pdf_presented());
        assert_eq!(c.play_hint_kind(), 3, "the lock card's Unlock");
        c.effects.clear();
        c.toggle_play_pause();
        let inside = zip.join("docs").join("locked-pages.pdf");
        assert!(effect_opens(&c, &inside));
        assert!(matches!(
            open(&mut c, &inside, None),
            ArchiveOutcome::NeedPassword { wrong: false, ref path } if path == &inside
        ));
        assert_eq!(c.password_archive.as_ref(), Some(&inside));
        assert!(matches!(
            open(&mut c, &inside, Some("bad")),
            ArchiveOutcome::NeedPassword { wrong: true, .. }
        ));
        assert!(matches!(
            open(&mut c, &inside, Some("blaze")),
            ArchiveOutcome::Opened
        ));
        assert_eq!(c.source.len(), 3);
        assert_eq!(
            c.archive_passwords_snapshot()[0],
            crate::SecretString::new("blaze")
        );

        c.open_parent_cmd();
        assert_eq!(c.playlist.current(), Some(item));
        assert_eq!(
            show_entry(&mut c, "locked.pdf"),
            0,
            "a proven password reaches the archive's locked PDFs"
        );
        assert!(!c.locked_pdf_presented());
        let _ = std::fs::remove_file(zip);
    }

    /// A one-page PDF only needed unlocking, so it unlocks where it is, as it does in a folder.
    #[test]
    fn a_locked_one_page_pdf_in_an_archive_unlocks_in_place() {
        let zip = pdf_zip("one_page", None);
        let mut c = test_core();
        open_zip(&mut c, &zip, None);
        let archive = Arc::clone(&c.source);
        let neighbour = show_entry(&mut c, "docs/locked-pages.pdf");
        assert!(c.failed.contains(&neighbour));
        let item = show_entry(&mut c, "locked.pdf");
        assert!(c.failed.contains(&item) && c.locked_pdf_presented());
        c.toggle_play_pause();
        // The user moves on while the password is checked.
        show_entry(&mut c, "docs/locked-pages.pdf");
        let inside = zip.join("locked.pdf");
        assert!(matches!(
            open(&mut c, &inside, Some("blaze")),
            ArchiveOutcome::Opened
        ));
        assert!(Arc::ptr_eq(&c.source, &archive), "still the archive deck");
        assert_eq!(
            c.displayed_item,
            Some(neighbour),
            "and still where the user is"
        );
        assert!(!c.failed.contains(&item));
        assert!(
            !c.failed.contains(&neighbour),
            "retry its locked neighbours too"
        );
        assert!(c.archive_pdf.is_none());
        assert_eq!(
            decode_item(c.source.as_ref(), item, None, false)
                .unwrap()
                .pages,
            Some(1)
        );
        let _ = std::fs::remove_file(zip);
    }

    /// Opened from a scoped archive deck, the PDF returns to that scope, and the scope ladder
    /// carries on from there.
    #[test]
    fn a_pdf_returns_to_the_archive_folder_it_was_opened_from() {
        let zip = pdf_zip("scoped", None);
        let mut c = test_core();
        open_zip(&mut c, &zip, None);
        c.rescope_archive("docs".into());
        let scoped = Arc::clone(&c.source);
        let item = show_entry(&mut c, "docs/pages.pdf");
        c.toggle_play_pause();
        let inside = zip.join("docs").join("pages.pdf");
        assert!(matches!(
            open(&mut c, &inside, None),
            ArchiveOutcome::Opened
        ));
        // The Folders pane's up row is the folder inside the archive: it returns, too.
        c.open_folder_row(zip.join("docs"));
        assert!(Arc::ptr_eq(&c.source, &scoped));
        assert_eq!(c.playlist.current(), Some(item));
        assert_eq!(c.archive_scope.as_ref().unwrap().prefix, "docs");
        c.open_parent_cmd();
        assert_eq!(c.archive_scope.as_ref().unwrap().prefix, "");
        let _ = std::fs::remove_file(zip);
    }

    /// Moving around the archive while a PDF opens doesn't lose the way back: the PDF returns
    /// to the deck it was opened from.
    #[test]
    fn a_pdf_still_opening_keeps_the_archive_it_came_from() {
        let zip = pdf_zip("pending", None);
        let mut c = test_core();
        open_zip(&mut c, &zip, None);
        c.rescope_archive("docs".into());
        let scoped = Arc::clone(&c.source);
        let item = show_entry(&mut c, "docs/pages.pdf");
        c.toggle_play_pause();
        let inside = zip.join("docs").join("pages.pdf");
        assert!(matches!(
            c.begin_archive_open(inside.clone(), None),
            ArchiveOutcome::Pending
        ));
        c.open_parent_cmd(); // up to the whole archive, before the worker lands
        assert_eq!(c.archive_scope.as_ref().unwrap().prefix, "");
        assert!(matches!(landed(&mut c), ArchiveOutcome::Opened));
        assert_eq!(c.source.len(), 3);
        c.open_parent_cmd();
        assert!(Arc::ptr_eq(&c.source, &scoped));
        assert_eq!(c.playlist.current(), Some(item));
        let _ = std::fs::remove_file(zip);
    }

    /// Cancel while a typed password is being checked stops the check: the PDF doesn't open
    /// later, the password isn't remembered, and nothing of the open is kept.
    #[test]
    fn cancelling_a_password_check_abandons_the_pdf() {
        use contract::DialogResult as R;
        let zip = pdf_zip("cancel", None);
        let mut c = test_core();
        open_zip(&mut c, &zip, None);
        let archive = Arc::clone(&c.source);
        show_entry(&mut c, "docs/locked-pages.pdf");
        c.toggle_play_pause();
        let inside = zip.join("docs").join("locked-pages.pdf");
        assert!(matches!(
            open(&mut c, &inside, None),
            ArchiveOutcome::NeedPassword { .. }
        ));
        c.effects.clear();
        c.handle_dialog_resolved(R::PasswordSubmitted(Some("blaze".into())));
        assert!(
            c.effects.iter().any(|e| matches!(e,
            contract::CoreEffect::BeginArchiveOpen { path, password: Some(_) } if path == &inside))
        );
        assert!(matches!(
            c.begin_archive_open(inside.clone(), Some("blaze".into())),
            ArchiveOutcome::Pending
        ));
        c.effects.clear();
        c.handle_dialog_resolved(R::PasswordCancelled);
        assert!(c
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::CancelArchiveLoad)));
        c.cancel_archive_load(); // what both shells do with that effect
        assert!(c.archive_pdf.is_none());
        assert!(
            matches!(c.poll_archive_load(), ArchiveOutcome::Pending),
            "nothing in flight"
        );
        assert!(Arc::ptr_eq(&c.source, &archive));
        assert!(c.archive_passwords_snapshot().is_empty());
        let _ = std::fs::remove_file(zip);
    }

    /// A PDF that fails to open leaves nothing behind, and an entry name can't place the
    /// document's identity outside its archive, whatever it contains.
    #[test]
    fn a_hostile_or_broken_pdf_entry_stays_inside_its_archive() {
        let mut c = test_core();
        c.source = Arc::new(OneEntry("../a/C:evil/../x.pdf", b"not a PDF"));
        c.open_archive_pdf(0);
        let path = c.archive_pdf.as_ref().unwrap().path.clone();
        assert!(path.starts_with("book.cbz"), "{path:?}");
        assert_eq!(path.file_name(), Some(std::ffi::OsStr::new("x.pdf")));
        assert!(
            path.components()
                .all(|p| matches!(p, std::path::Component::Normal(_))),
            "{path:?}"
        );
        assert!(matches!(
            open(&mut c, &path, None),
            ArchiveOutcome::Failed(_)
        ));
        assert!(c.archive_pdf.is_none());
    }

    /// The Mac path bar runs through the archive: its folders and the archive itself go back to
    /// the archive deck at that folder, on the PDF, and a folder on disk lands on the archive.
    #[test]
    fn the_path_bar_climbs_through_the_archive() {
        let zip = pdf_zip("crumbs", None);
        let mut c = test_core();
        c.native_tree = true;
        c.settings.show_archives = true;
        open_zip(&mut c, &zip, None);
        let inside = zip.join("docs").join("pages.pdf");
        let enter = |c: &mut AppCore| {
            show_entry(c, "docs/pages.pdf");
            c.toggle_play_pause();
            assert!(matches!(open(c, &inside, None), ArchiveOutcome::Opened));
        };
        let on_pdf = |c: &AppCore| c.playlist.current().map(|i| c.source.name(i).to_owned());
        show_entry(&mut c, "locked.pdf");
        assert_eq!(c.breadcrumb_path(), Some(zip.clone()));
        show_entry(&mut c, "docs/pages.pdf");
        assert_eq!(c.breadcrumb_path(), Some(zip.join("docs")));
        c.open_breadcrumb(zip.join("docs"));
        assert_eq!(c.archive_scope.as_ref().unwrap().prefix, "docs");
        enter(&mut c);
        c.open_breadcrumb(zip.join("docs"));
        assert_eq!(c.archive_scope.as_ref().unwrap().prefix, "docs");
        assert_eq!(on_pdf(&c).as_deref(), Some("docs/pages.pdf"));

        enter(&mut c);
        c.open_breadcrumb(zip.clone());
        assert_eq!(c.archive_scope.as_ref().unwrap().prefix, "");
        assert_eq!(on_pdf(&c).as_deref(), Some("docs/pages.pdf"));

        enter(&mut c);
        c.effects.clear();
        c.open_breadcrumb(zip.parent().unwrap().to_owned());
        assert!(c.effects.iter().any(|e| matches!(e,
            contract::CoreEffect::BeginDirScan { cursor: blaze_core::open::Cursor::At(p), .. }
                if p == &zip)));
        let _ = std::fs::remove_file(zip);
    }

    /// Opening anything else forgets the archive a PDF came from, and its RAM.
    #[test]
    fn another_open_forgets_the_archive_a_pdf_came_from() {
        let zip = pdf_zip("forget", None);
        let mut c = test_core();
        open_zip(&mut c, &zip, None);
        show_entry(&mut c, "docs/pages.pdf");
        c.toggle_play_pause();
        let inside = zip.join("docs").join("pages.pdf");
        assert!(matches!(
            open(&mut c, &inside, None),
            ArchiveOutcome::Opened
        ));
        assert!(c.archive_pdf.as_ref().is_some_and(|a| a.entered));
        c.rebuild_playlist(photos_named(&["a.jpg"]), "p".into(), None, false, 0);
        assert!(c.archive_pdf.is_none());
        let _ = std::fs::remove_file(zip);
    }

    #[test]
    fn pdf_prefetch_reuses_archive_passwords_and_observes_teardown() {
        let mut c = test_core();
        let path = fixture("locked-pages.pdf");
        c.remember_archive_password(&"blaze".into());
        c.remember_archive_password(&"another".into());
        c.rebuild_playlist(
            Arc::new(FsSource::new(vec![path.clone()])),
            path.parent().unwrap().to_owned(),
            None,
            false,
            0,
        );
        assert_eq!(
            decode_item(c.source.as_ref(), 0, None, false)
                .unwrap()
                .pages,
            Some(3)
        );
        assert!(matches!(open(&mut c, &path, None), ArchiveOutcome::Opened));
        assert_eq!(
            c.archive_passwords_snapshot()[0],
            crate::SecretString::new("blaze")
        );
        c.clear_archive_passwords();
        assert!(matches!(
            decode_item(c.source.as_ref(), 0, None, false),
            Err(blaze_decode::DecodeError::NothingToShow(_))
        ));
    }

    /// Windows can't open AES-256, so a deck of its pages draws from a copy decrypted once, and
    /// keeps the file's own bytes for what Details says about it.
    #[cfg(windows)]
    #[test]
    fn an_aes_256_deck_decrypts_once_and_reports_the_original_file() {
        let mut c = test_core();
        let path = fixture("aes256-locked.pdf");
        c.rebuild_playlist(
            Arc::new(FsSource::new(vec![path.clone()])),
            path.parent().unwrap().to_owned(),
            None,
            false,
            0,
        );
        assert!(matches!(
            decode_item(c.source.as_ref(), 0, None, false),
            Err(blaze_decode::DecodeError::NothingToShow(_))
        ));
        for (password, wrong) in [(None, false), (Some("bad"), true)] {
            assert!(matches!(
                open(&mut c, &path, password),
                ArchiveOutcome::NeedPassword { wrong: w, .. } if w == wrong
            ));
        }
        assert!(matches!(
            open(&mut c, &path, Some("blaze")),
            ArchiveOutcome::Opened
        ));
        let deck = Arc::clone(&c.source);
        assert_eq!(deck.len(), 3);
        let file = std::fs::read(&path).unwrap();
        assert_eq!(deck.size_hint(1), Some(file.len() as u64));
        assert_eq!(*deck.shared_bytes(1).unwrap(), file);
        let copy = deck.decrypted_bytes(1).unwrap();
        assert!(Arc::ptr_eq(&copy, &deck.decrypted_bytes(2).unwrap()));
        assert!(deck.decrypted_bytes(3).is_none());

        let security = |source: &dyn ItemSource, item| {
            let rows = crate::pdf::details(source, item).unwrap();
            let row = rows.into_iter().find(|(k, _)| k == "Security");
            row.unwrap().1
        };
        assert!(security(deck.as_ref(), 1).starts_with("Password to open"));
        // Back in the folder, the face and its details use the session's password.
        let folder = FsSource::new(vec![path.clone()]);
        c.archive_passwords.attach(&folder);
        assert_eq!(decode_item(&folder, 0, None, false).unwrap().pages, Some(3));
        assert!(security(&folder, 0).starts_with("Password to open"));

        // Pages draw from the copy, so they need no password. The file itself still does.
        c.clear_archive_passwords();
        assert!(decode_item(deck.as_ref(), 2, None, false).is_ok());
        // A new page’s size comes from the readable copy. Its security row
        // comes from the original at open, just like printed page labels.
        assert!(security(deck.as_ref(), 2).starts_with("Password to open"));
        assert!(crate::pdf::details(&folder, 0).is_err());
        assert!(decode_item(&folder, 0, None, false).is_err());
    }

    fn locked_face() -> AppCore {
        let mut c = test_core();
        c.source = Arc::new(FsSource::new(vec![fixture("locked.pdf")]));
        c.playlist = Playlist::new(1, 0);
        let error = decode_item(c.source.as_ref(), 0, None, false).unwrap_err();
        c.failed.insert(0);
        c.failed_reason
            .insert(0, crate::engine::fail_reason(&error));
        c.present_failed(0);
        assert!(c.locked_pdf_presented());
        c
    }

    /// Details says what the lock card says, in the same words.
    #[test]
    fn locked_pdf_details_say_it_needs_a_password() {
        let c = locked_face();
        let rows = c.details_panel().rows;
        assert!(
            rows.iter().any(|r| matches!(r,
                crate::panels::DetailRow::Pair { label, value }
                    if label == "Note" && value == "This PDF needs a password.")),
            "{rows:?}"
        );
    }

    #[test]
    fn locked_pdf_explains_why_the_text_and_describe_tabs_are_idle() {
        let mut c = locked_face();
        c.ensure_text_scan();
        assert!(c.text_scan.is_none());
        assert!(matches!(c.text_panel().body, TextBody::Ready {
            ocr_error: Some(reason), ..
        } if reason == c.current_decode_error()));
        c.ensure_describe_scan(None);
        assert!(c.describe_scan.is_none() && c.descriptions.is_empty());
        assert!(matches!(c.describe_panel().body,
            DescribeBody::Error(reason) if reason == c.current_decode_error()));
    }

    #[test]
    fn locked_pdf_copy_does_not_cache_a_failed_scan_or_start_a_frame_copy() {
        let mut c = locked_face();
        c.copy_image_text();
        assert!(c.text_scan.is_none());
        c.copy_image();
        assert!(c.frame_capture.copy.is_none());
        assert!(c.password_archive.is_none());
        assert!(matches!(
            open(&mut c, &fixture("locked.pdf"), Some("blaze")),
            ArchiveOutcome::Opened
        ));
        assert!(matches!(c.text_panel().body, TextBody::Scanning));
        assert!(c.can_export());
    }

    #[test]
    fn locked_pdf_export_explains_the_block_before_showing_a_save_dialog() {
        let mut c = locked_face();
        assert!(!c.can_export());
        c.toggle_export_mode();
        assert_eq!(
            c.export_panel().source.unwrap().blocked,
            Some(c.current_decode_error())
        );
        let locked = c.export_panel_key();
        c.retry_recover(0);
        assert_ne!(locked, c.export_panel_key());
    }

    #[test]
    fn pdf_passwords_require_an_action_and_unlock_the_face() {
        let mut c = test_core();
        // Unlock schedules fresh decodes. The headless worker always fails
        // those with "headless", racing the two obsolete lock outcomes this
        // test injects. Only the latter belong in this test's results queue.
        let (tx, rx) = std::sync::mpsc::channel();
        c.results = rx;
        let path = fixture("locked.pdf");
        c.source = Arc::new(FsSource::new(vec![
            path.clone(),
            fixture("locked-pages.pdf"),
        ]));
        c.playlist = Playlist::new(2, 0);
        c.displayed_item = Some(0);
        let error = decode_item(c.source.as_ref(), 0, None, false).unwrap_err();
        c.failed.insert(0);
        c.failed_reason
            .insert(0, crate::engine::fail_reason(&error));
        c.failed.insert(1);
        c.failed_reason
            .insert(1, crate::engine::fail_reason(&error));
        c.thumbs.failed.insert(1);
        assert!(c.info_line_content().unwrap().contains("Locked"));
        assert!(c.locked_pdf_presented());
        assert_eq!(c.play_hint_kind(), 3);
        assert!(c.password_archive.is_none());
        assert!(matches!(
            open(&mut c, &path, None),
            ArchiveOutcome::NeedPassword { wrong: false, .. }
        ));
        assert!(matches!(
            open(&mut c, &path, Some("bad")),
            ArchiveOutcome::NeedPassword { wrong: true, .. }
        ));
        assert!(matches!(
            open(&mut c, &path, Some("blaze")),
            ArchiveOutcome::Opened
        ));
        assert_eq!(c.source.path(0), Some(path.as_path()));
        assert!(!c.failed.contains(&0));
        assert!(!c.locked_pdf_presented());
        assert!(
            !c.failed.contains(&1),
            "retry a prefetched neighbor after a successful unlock"
        );
        assert!(!c.thumbs.failed.contains(&1));
        // Old failures can already be in the result channel when the
        // password is proven. Neither display nor thumbnail may relock.
        for purpose in [
            crate::decode_pool::Purpose::Display,
            crate::decode_pool::Purpose::Thumb,
        ] {
            let mut old = crate::decode_pool::Outcome::synthetic(
                1,
                c.epoch,
                c.content_gen,
                blaze_core::RepKind::Fit,
                Err(blaze_decode::DecodeError::NothingToShow(
                    "This PDF needs a password.".into(),
                )),
            );
            old.key.purpose = purpose;
            tx.send(old).unwrap();
        }
        c.drain_results();
        assert!(
            !c.failed.contains(&1) && !c.thumbs.failed.contains(&1),
            "obsolete lock arrived after unlock"
        );
        assert_eq!(
            decode_item(c.source.as_ref(), 0, None, false)
                .unwrap()
                .pages,
            Some(1)
        );
        assert!(matches!(
            open(&mut c, &fixture("locked-pages.pdf"), None),
            ArchiveOutcome::Opened
        ));
        assert_eq!(
            decode_item(c.source.as_ref(), 2, None, false)
                .unwrap()
                .pages,
            Some(3)
        );
        let zip = crate::scan::archive_video_tests::write_encrypted_zip(
            "pdf-session",
            "blaze",
            &[(
                "a.pdf",
                include_bytes!("../../../blaze-decode/tests/fixtures/pages.pdf"),
            )],
        );
        assert!(
            matches!(open(&mut c, &zip, None), ArchiveOutcome::Opened),
            "a PDF password must also unlock a ZIP"
        );
        assert_eq!(c.archive_passwords_snapshot().len(), 1);
        c.clear_archive_passwords();
        assert!(c.archive_passwords_snapshot().is_empty());
        drop(c);
        std::fs::remove_file(zip).unwrap();
    }
}

#[cfg(all(
    test,
    any(
        target_os = "macos",
        windows,
        all(target_os = "linux", feature = "linux-pdf")
    )
))]
#[test]
fn viewing_a_pdf_writes_nothing_to_disk_and_details_are_async() {
    let mut c = crate::app_core_impl::test_support::test_core();
    let dir = std::env::temp_dir().join(format!("blaze-pdf-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("report.PDF");
    let bytes = include_bytes!("../../../blaze-decode/tests/fixtures/pages.pdf");
    std::fs::write(&file, bytes).unwrap();
    let stamp = std::fs::metadata(&file).unwrap().modified().unwrap();
    assert!(crate::scan::is_supported_library_file(&file));
    c.source = Arc::new(FsSource::new(vec![file.clone()]));
    c.displayed_item = Some(0);
    let img = decode_item(c.source.as_ref(), 0, None, false).unwrap();
    c.current = Some(meta_for(c.source.as_ref(), 0, &dir, &img));
    c.ensure_exif_cached(0);
    assert_eq!(
        c.exif_cache[&0].probe_state,
        crate::media_details::ProbeState::Loading
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.details_probe.is_some() && Instant::now() < deadline {
        c.poll_details_probe();
        std::thread::yield_now();
    }
    let rows = c.exif_rows();
    for (key, text) in [
        ("Page size", "Letter, 8.5 × 11 in"),
        ("Pages", "3"),
        #[cfg(target_os = "macos")]
        ("Author", "Blaze"),
    ] {
        assert!(
            rows.iter()
                .any(|r| matches!(r,DetailRow::Pair{label,value} if label==key && value==text)),
            "{rows:?}"
        );
    }
    assert!(!rows
        .iter()
        .any(|r| matches!(r,DetailRow::Pair{label,..} if label=="Dimensions")));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), stamp);
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
