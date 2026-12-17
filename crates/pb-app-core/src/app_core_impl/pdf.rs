//! PDF page navigation, with the same worker and password dialog as archives.
use super::*;

impl AppCore {
    /// Label pages by position, not by the document name repeated in every cell.
    pub fn thumbnail_name(&self, i: usize) -> String {
        if let Some(index) = self.source.page(i) {
            return match self.source.page_label(i) {
                Some(label) => format!("Page {label} ({})", index + 1),
                None => format!("Page {}", index + 1),
            };
        }
        let name = self.source.name(i);
        name.rsplit(['/', '\\']).next().unwrap_or(name).to_string()
    }

    /// A PDF can be a folder item, an archive entry, a page or a lock card.
    /// Help is available before decoding and never requires a password.
    pub fn pdf_presented(&self) -> bool {
        self.displayed_item.is_some_and(|i| {
            self.source.page(i).is_some() || pb_decode::pdf::is_pdf(self.source.name(i))
        })
    }

    /// A locked PDF needs a persistent note even if the information line is off.
    pub fn locked_pdf_presented(&self) -> bool {
        self.current.is_none()
            && self.current_nothing_to_show()
            && self
                .displayed_item
                .is_some_and(|i| pb_decode::pdf::is_pdf(self.source.name(i)))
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
        actionable && self.source.path(item).is_some_and(crate::pdf::is_path)
    }

    pub(super) fn install_pdf(&mut self, r: crate::scan::Resolved) {
        // A one-page PDF only needed unlocking. Keep the original folder, cursor and pane.
        if r.source.len() == 1
            && self.displayed_item.and_then(|i| self.source.path(i)) == Some(&r.root)
        {
            self.archive_passwords.attach(self.source.as_ref());
            let item = self.displayed_item.unwrap();
            // Prefetch may already have discovered other locked documents.
            // A newly proven password makes all those misses worth retrying.
            let source = &self.source;
            let pdf = |i: usize| source.path(i).is_some_and(crate::pdf::is_path);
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
            recovered: None,
        }))
    }

    pub(super) fn pdf_position(&self, count: u32, line: bool) -> String {
        if let Some((i, page)) = self
            .displayed_item
            .and_then(|i| self.source.page(i).map(|p| (i, p)))
        {
            let position = format!("{} of {count}", page + 1);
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
            count.to_string()
        } else if count == 1 {
            "1 page".into()
        } else {
            format!("{count} pages")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{photos_named, test_core};
    #[cfg(any(target_os = "macos", windows))]
    use crate::archive_open::ArchiveOutcome;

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
            recovered: None,
        });
        assert_eq!(
            c.info_line_content().unwrap(),
            "report.pdf · 12 pages · PDF"
        );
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

    #[cfg(any(target_os = "macos", windows))]
    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../pb-decode/tests/fixtures")
            .join(name)
    }

    #[cfg(any(target_os = "macos", windows))]
    fn open(c: &mut AppCore, path: &Path, pw: Option<&str>) -> ArchiveOutcome {
        assert!(matches!(
            c.begin_archive_open(path.to_owned(), pw.map(Into::into)),
            ArchiveOutcome::Pending
        ));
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

    #[cfg(any(target_os = "macos", windows))]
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
    }

    #[cfg(any(target_os = "macos", windows))]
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
        assert!(matches!(cursor, pb_core::open::Cursor::At(p) if p == &path));
    }

    #[cfg(any(target_os = "macos", windows))]
    fn queued_folder_scan(c: &AppCore) -> (&[PathBuf], &pb_core::open::Cursor) {
        c.effects
            .iter()
            .find_map(|e| match e {
                contract::CoreEffect::BeginDirScan {
                    source: pb_core::open::Source::Scan { roots, .. },
                    cursor,
                    ..
                } => Some((roots.as_slice(), cursor)),
                _ => None,
            })
            .expect("a folder scan was queued")
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn pdf_breadcrumb_includes_the_file_and_opens_its_ancestors() {
        let mut c = test_core();
        c.native_tree = true;
        let path = fixture("pages.pdf");
        assert!(matches!(open(&mut c, &path, None), ArchiveOutcome::Opened));
        c.displayed_item = Some(1);
        assert!(!c.tree_is_fs(), "the Folders pane keeps its up row");
        assert_eq!(c.breadcrumb_path().as_ref(), Some(&path));
        c.effects.clear();
        c.open_breadcrumb(path.parent().unwrap().to_owned());
        let (_, cursor) = queued_folder_scan(&c);
        assert!(matches!(cursor, pb_core::open::Cursor::At(p) if p == &path));
        c.effects.clear();
        let ancestor = path.parent().unwrap().parent().unwrap().to_owned();
        c.open_breadcrumb(ancestor.clone());
        assert_eq!(queued_folder_scan(&c).0, &[ancestor]);
    }

    #[cfg(any(target_os = "macos", windows))]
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
        assert_ne!(c.compare_identity(0), c.compare_identity(1));
        assert_ne!(c.frame_key(0), c.frame_key(1));
        assert_eq!(c.thumbnail_name(1), "Page 2");
        for purpose in [
            crate::decode_pool::Purpose::Thumb,
            crate::decode_pool::Purpose::Display,
        ] {
            let img = crate::engine::decode_item_for(
                c.source.as_ref(),
                1,
                Some(pb_decode::FitBox {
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
        assert!(c.effects.iter().any(|e|matches!(e,contract::CoreEffect::BeginDirScan{cursor:pb_core::open::Cursor::At(p),..} if p==&path)));
        c.rebuild_playlist(photos_named(&["pages.pdf"]), "p".into(), None, false, 0);
        assert!(!c.folder_tree_open);
        assert!(matches!(open(&mut c, &path, None), ArchiveOutcome::Opened));
        c.toggle_thumbnails();
        c.toggle_thumbnails();
        c.rebuild_playlist(photos_named(&["pages.pdf"]), "p".into(), None, false, 0);
        assert!(c.thumbs_visible(), "user's explicit pane choice wins");
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn pdf_in_archive_only_shows_the_face() {
        struct Entry;
        impl ItemSource for Entry {
            fn len(&self) -> usize {
                1
            }
            fn name(&self, _: usize) -> &str {
                "inside/report.PDF"
            }
            fn container(&self) -> Option<&Path> {
                Some(Path::new("book.cbz"))
            }
            fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
                Ok(include_bytes!("../../../pb-decode/tests/fixtures/pages.pdf").to_vec())
            }
        }
        let mut c = test_core();
        c.source = Arc::new(Entry);
        c.displayed_item = Some(0);
        let img = decode_item(c.source.as_ref(), 0, None, false).unwrap();
        assert_eq!(img.pages, Some(3));
        c.current = Some(meta_for(c.source.as_ref(), 0, Path::new("book.cbz"), &img));
        assert_eq!(c.play_hint_kind(), 0);
        c.toggle_play_pause();
        assert!(!c
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::BeginArchiveOpen { .. })));
    }

    #[cfg(any(target_os = "macos", windows))]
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
            Err(pb_decode::DecodeError::NothingToShow(_))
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
            Err(pb_decode::DecodeError::NothingToShow(_))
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

    #[cfg(any(target_os = "macos", windows))]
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
    #[cfg(any(target_os = "macos", windows))]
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

    #[cfg(any(target_os = "macos", windows))]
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

    #[cfg(any(target_os = "macos", windows))]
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

    #[cfg(any(target_os = "macos", windows))]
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

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn pdf_passwords_require_an_action_and_unlock_the_face() {
        let mut c = test_core();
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
                include_bytes!("../../../pb-decode/tests/fixtures/pages.pdf"),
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

#[cfg(all(test, any(target_os = "macos", windows)))]
#[test]
fn viewing_a_pdf_writes_nothing_to_disk_and_details_are_async() {
    let mut c = crate::app_core_impl::test_support::test_core();
    let dir = std::env::temp_dir().join(format!("blaze-pdf-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("report.PDF");
    let bytes = include_bytes!("../../../pb-decode/tests/fixtures/pages.pdf");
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
