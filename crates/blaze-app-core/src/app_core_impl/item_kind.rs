//! **Item kind and its affordances** — is this a photo, a video, a live photo, or a door?
//! (task #125.)
//!
//! A *topic*, and a load-bearing one: these are the `AppCore` methods that classify a
//! `LibraryItemKind` and decide what the viewer offers for it — the play-hint pill, the door
//! card, the archive kind.
//!
//! ⚠ **A new `LibraryItemKind` must opt OUT of byte reads, not into them.** Guards written
//! `!matches!(.., Video(_))` silently drop a new kind into the *image* bucket, which is how
//! the thumb strip and the info panel would each `fs::read` every archive in a folder. Read
//! guards are positive and kind matches are exhaustive so the compiler lists the sites — but
//! only *per platform*, so a `cfg(macos)` route stays invisible from Windows. The full rule
//! is in `crates/blaze-app-core/CLAUDE.md`.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;

impl AppCore {
    /// Whether item `item` is a Live Photo, from the pairing cache (populated when the
    /// info panel opens / on dwell). A `&self` read — never triggers a stat — so it's
    /// safe from the render/rows path; the `&mut` [`live_motion_path`](App::live_motion_path)
    /// is what fills the cache.
    pub fn is_live_photo(&self, item: usize) -> bool {
        self.live_motion_cache
            .get(&item)
            .is_some_and(|paired| paired.is_some())
    }

    /// The native play-hint kind for the current item: `0` = none (a still, or already
    /// playing — the hint's job is done), `1` = Live Photo (the livephoto mark), `2` = another
    /// animation (play ▶), `4` = a 3D model ready to turn (360°, reads *Spin*; task #153). An
    /// archive door has **no pill** — its affordance is the door card (task #105), which is the
    /// only thing on screen for it. `3` opens a PDF and `5` plays a disc feature.
    /// `6` offers the next title at the end and `7` adds a shortcut to browse titles.
    /// Stays consistent with `maybe_show_anim_hint` (which bumps `play_hint_seq`): a fresh motion
    /// item is a Live Photo (→1) or has an `animated` container (→2), and a model shows the pill
    /// until the user turns, zooms or spins it (→0 once the live view is up).
    pub fn play_hint_kind(&self) -> u8 {
        if self.next_at_end().is_some() {
            return 6; // Play Next Title
        }
        let song = self.audio_play.is_some();
        if self.playback.is_some()
            || self.video.is_some()
            || song
            || self.pending_disc_play.is_some()
            || self.scene_art_playing()
        {
            return 0; // engaged — no hint while it plays/pauses
        }
        let Some(item) = self.displayed_item else {
            return 0;
        };
        if self.source.feature(item).is_some_and(|t| t.is_main()) {
            5 // Play Main Feature
        } else if self.disc_title_count() > 1 && item < self.disc_extras_start() {
            7 // Play and browse titles
        } else if self.pdf_openable(item) || self.comic_openable(item) {
            3
        } else if self.book_has_contents() {
            9 // a book's contents
        } else if self.burst_size(item).is_some() {
            8 // Open Burst
        } else if self.slides_move() {
            0 // nobody has to press P
        } else if self.is_live_photo(item) || self.library_live_photo(item) {
            1
        } else if self.shows_animation()
            || self.item_is_video(item)
            || self.item_is_audio(item)
            || self.scene_art_plays()
        {
            2
        } else if self.live_model_ready() && !self.live_model.active {
            4
        } else {
            0
        }
    }

    /// Whether item `item` is a video (task #79) — typed off the path, no I/O.
    pub fn item_is_video(&self, item: usize) -> bool {
        self.library_video(item)
            || matches!(
                crate::video::item_kind(self.source.as_ref(), item),
                crate::video::LibraryItemKind::Video(_)
            )
    }

    /// Whether item `item` is an audio file (task #179) — typed off the path, no I/O. Never
    /// true unless [`crate::audio::enabled`].
    pub fn item_is_audio(&self, item: usize) -> bool {
        matches!(
            crate::video::item_kind(self.source.as_ref(), item),
            crate::video::LibraryItemKind::Audio(_)
        )
    }

    /// Whether item `item` is a text file (task #173), going by its name. Never true unless [`crate::text_file::enabled`].
    pub fn item_is_text(&self, item: usize) -> bool {
        matches!(
            crate::video::item_kind(self.source.as_ref(), item),
            crate::video::LibraryItemKind::Text(_)
        )
    }

    /// Take a full decode's original size (and codec) into `item`'s cached facts and, when
    /// it's on screen, the live mirror. Used for a video, whose cache the flat placeholder
    /// preview may have seeded at 320×180 before the poster landed (see `drain_results`).
    pub(super) fn adopt_full_size(&mut self, item: usize, img: &blaze_decode::DecodedImage) {
        let (w, h) = (img.orig_width, img.orig_height);
        if w == 0 || h == 0 {
            return;
        }
        if let Some(m) = self.meta_cache.get_mut(&item) {
            (m.w, m.h, m.codec) = (w, h, img.codec);
        }
        if self.displayed_item == Some(item) {
            if let Some(cur) = self.current.as_mut() {
                (cur.w, cur.h, cur.codec) = (w, h, img.codec);
            }
        }
    }

    /// Whether an archive **door** is on screen right now — the cheap predicate the
    /// shells poll each frame to gate their overlay and spot a change.
    ///
    /// Allocation-free, unlike [`door_card`](Self::door_card), which builds Strings: a
    /// per-frame visibility gate must not allocate.
    pub fn door_presented(&self) -> bool {
        // Gate on the frame being **actually on screen**, not merely named:
        // `rebuild_playlist` sets `displayed_item` to the new current index with
        // `presented_epoch = None` (nothing presented yet — the renderer still holds the old
        // frame). Without this check the door card would flash over that held photo the instant a
        // door becomes the current item, before its own (transparent) frame is presented — the
        // owner-reported "card on top of a photo" (and the archive-open card-with-no-image).
        //
        // In whatever size: a resize makes the frame again, and the empty one that's up stays until then. Asking for today's size, the card went and came after each.
        self.presented_epoch
            .is_some_and(|at| at >= self.content_epoch)
            && self
                .displayed_item
                .is_some_and(|i| self.item_archive_kind(i).is_some())
    }

    /// The **door card** to draw over the letterbox, or `None` when the presented item
    /// isn't a door (task #105).
    ///
    /// A door's frame is a 1×1 transparent sentinel — it draws nothing — so this card is
    /// the entire on-screen presence of an archive: its artwork, its name, and the key
    /// that opens it. The shells snapshot it into their panel frame and render it as
    /// chrome, which is what a door is.
    ///
    /// Keyed off `displayed_item` — the item **actually on screen** — never the playlist
    /// cursor, or the card would name an archive the viewer isn't looking at yet. Pure:
    /// no I/O, safe on the frame path.
    pub fn door_card(&self) -> Option<crate::app_core::DoorCard> {
        // Only once the door's own frame is actually presented (see `door_presented`) — never over
        // a still-held previous photo during a deck rebuild.
        if !self.door_presented() {
            return None;
        }
        let item = self.displayed_item?;
        let kind = self.item_archive_kind(item)?;
        let path = self.source.path(item);
        Some(crate::app_core::DoorCard {
            name: self
                .source
                .path(item)
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.source.name(item).to_string()),
            format: path.map_or_else(|| kind.title(), |path| kind.title_at(path)),
            shortcut: self.shortcut_for(Action::PlayPause),
            size: (self.still_there.news.size_of(item, self.content_gen))
                .or_else(|| self.source.size_hint(item))
                .map_or(String::new(), crate::words::size),
            contents: self.archive_contents(),
        })
    }

    /// The format of item `item` if it is an archive **door** (task #104), else
    /// `None` — typed off the path, no I/O. A door is an archive sitting on disk
    /// that the viewer can enter with `P`; an archive *entry* is never one, so
    /// this answers `None` inside an open archive.
    pub fn item_archive_kind(&self, item: usize) -> Option<blaze_source::ArchiveKind> {
        match crate::video::item_kind(self.source.as_ref(), item) {
            crate::video::LibraryItemKind::Archive(kind) => Some(kind),
            crate::video::LibraryItemKind::Image
            | crate::video::LibraryItemKind::Video(_)
            | crate::video::LibraryItemKind::Audio(_)
            | crate::video::LibraryItemKind::Text(_)
            | crate::video::LibraryItemKind::PhotoLibrary => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{test_core, FakeArchive};

    #[test]
    fn bluray_reveals_the_disc_folder_even_when_opened_via_bdmv() {
        let mut core = test_core();
        let disc = PathBuf::from("Movies").join("A Movie (2026)");
        let bd = disc.join("BDMV");
        let extra = bd.join("STREAM/00002.m2ts");
        let feature = Arc::new(blaze_source::bluray::MainFeature {
            playlist: None,
            dvd: None,
            parts: Vec::new(),
            artwork: Default::default(),
            title: Some("A Movie".into()),
            path: bd.join("STREAM/00001.m2ts"),
            duration: Duration::from_secs(3600),
            chapters: vec![],
            stream_languages: Default::default(),
        });
        let src = Arc::new(FsSource::with_feature(vec![extra.clone()], Some(feature)));
        for root in [&disc, &bd] {
            core.rebuild_playlist(src.clone(), root.clone(), Some(root.clone()), false, 0);
            for (item, expected) in [(0, &disc), (1, &extra)] {
                core.mark_resolved(item);
                assert!(core.can_reveal());
                let expected_guide = if item == 0 {
                    crate::documentation::Guide::BluRay
                } else {
                    crate::documentation::Guide::Video
                };
                assert_eq!(core.help_panel().guide, Some(expected_guide));
                assert_eq!(core.can_modify_file(), item == 1);
                core.show_context_menu();
                let Some(contract::CoreEffect::ShowContextMenu(menu)) = core.effects.pop() else {
                    panic!("missing context menu");
                };
                assert!(menu.can_reveal);
                assert_eq!(menu.can_modify_file, item == 1);
                core.dispatch_action(Action::RevealInFileManager);
                assert!(matches!(core.effects.pop(),
                    Some(contract::CoreEffect::RevealPath(p)) if p == *expected));
                core.copy_path();
                assert!(matches!(core.effects.pop(),
                    Some(contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Text { text, .. }))
                        if text == expected.to_string_lossy()));
            }
        }
    }

    #[test]
    fn reveal_does_not_fall_back_to_the_root_for_an_archive_or_empty_deck() {
        let mut core = test_core();
        assert!(!core.can_reveal());
        let archive = PathBuf::from("images.zip");
        let src = Arc::new(FakeArchive {
            names: vec!["one.jpg".into()],
            container: archive.clone(),
        });
        core.rebuild_playlist(src, archive, None, false, 0);
        core.mark_resolved(0);
        assert!(!core.can_reveal());
        core.show_context_menu();
        let Some(contract::CoreEffect::ShowContextMenu(menu)) = core.effects.pop() else {
            panic!("missing context menu");
        };
        assert!(!menu.can_reveal && !menu.can_modify_file);
        core.dispatch_action(Action::RevealInFileManager);
        assert!(!core
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::RevealPath(_))));
    }

    #[test]
    fn bluray_is_playable_but_never_a_file_operation_target() {
        let mut core = test_core();
        let root = PathBuf::from("disc");
        let stream = root.join("BDMV/STREAM/00011.m2ts");
        let cover = root.join("cover.jpg");
        let feature = Arc::new(blaze_source::bluray::MainFeature {
            playlist: None,
            dvd: None,
            parts: Vec::new(),
            artwork: Default::default(),
            title: None,
            path: stream.clone(),
            duration: Duration::from_secs(3600),
            chapters: vec![Duration::ZERO, Duration::from_secs(600)],
            stream_languages: Default::default(),
        });
        let src = Arc::new(FsSource::with_feature(vec![cover.clone()], Some(feature)));
        core.rebuild_playlist(src, root.clone(), Some(root.clone()), false, 0);
        core.mark_resolved(0);
        core.native_tree = true;
        assert_eq!(core.breadcrumb_path(), Some(root.clone()));
        assert_eq!(core.source.path(0), None);
        assert_eq!(core.source.media_path(0), Some(stream.as_path()));
        assert!(core.source.bytes(0).is_err());
        assert!(core.source.bytes_prefix(0, 32).is_err());
        assert_eq!(core.play_hint_kind(), 5);
        assert!(core
            .help_panel()
            .sections
            .iter()
            .flat_map(|s| &s.rows)
            .any(|(label, _)| label.contains("main feature")));
        core.copy_path();
        assert!(
            crate::app_core_impl::test_support::clipboard_text_effects(&core)
                .iter()
                .any(|(s, _)| s == "disc")
        );
        assert!(core.item_is_video(0));
        assert!(core.video.is_none());
        core.video = Some(crate::video_native::ActiveVideoBackend::Native(
            crate::video_native::NativeVideoProxy::new(0, crate::video::VideoSessionId(1), false),
        ));
        assert_eq!(
            core.play_hint_kind(),
            0,
            "hide during playback, even on pause"
        );
        core.video = None;
        assert!(!core.can_export());
        core.request_delete_confirm();
        assert!(core.pending_confirm_delete.is_none());
        core.settings.quick_sort[0].folder = Some(root.join("sorted"));
        core.quick_sort_to_slot(0);
        assert!(core.quick_sort_queue.is_none());
        let details = crate::media_details::probe_job(core.source.as_ref(), 0, 123);
        let marks = details.media.unwrap().chapters;
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[1].start, Duration::from_secs(600));
        core.handle(contract::CoreEvent::KeyDown {
            key: BlazeKey::Space,
            mods: contract::Modifiers::NONE,
            repeat: false,
        });
        core.handle(contract::CoreEvent::KeyUp {
            key: BlazeKey::Space,
        });
        assert_eq!(core.target_item, Some(1), "Space advances off the feature");
        core.mark_resolved(1);
        assert_eq!(core.play_hint_kind(), 0);
        assert_eq!(core.source.path(1), Some(cover.as_path()));
        core.pending_delete = Some((core.now, 1));
        core.flush_pending_delete();
        assert_eq!(core.source.len(), 1);
        assert_eq!(core.source.media_path(0), Some(stream.as_path()));
        core.reinsert_after_restore(1, &cover);
        assert_eq!(core.source.path(1), Some(cover.as_path()));
        assert_eq!(core.source.path(0), None);
    }

    /// pool-decoded poster lands at the launch epoch, MUST become resident AND be
    /// presented — exactly as a photo does. Reproduces the launch state
    /// `rebuild_playlist` leaves (displayed==target, presented_epoch=None).
    #[test]
    fn initial_video_poster_presents_when_it_lands() {
        let mut core = test_core();
        let root = PathBuf::from("videos");
        core.source = Arc::new(FsSource::new(vec![root.join("clip.mkv")]));
        core.playlist = Playlist::new(1, 0);
        core.ring = ResidentRing::new(4);
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        core.presented_epoch = None;
        core.targets = vec![0];
        assert!(core.item_is_video(0), "clip.mkv is a video item");
        let poster = blaze_decode::DecodedImage {
            width: 64,
            height: 64,
            orig_width: 64,
            orig_height: 64,
            codec: "HEVC",
            format: blaze_decode::PixelFormat::Rgba8,
            pixels: vec![9; 64 * 64 * 4],
            is_preview: false,
            color: blaze_decode::ColorTransform::srgb(),
            peak: 1.0,
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            facts: None,
            song: None,
            karaoke: false,
        };
        core.pending_uploads.push(Outcome::synthetic(
            0,
            core.epoch,
            core.content_gen,
            blaze_core::RepKind::Original,
            Ok(poster),
        ));
        core.drain_results();
        assert!(core.display_slot(0).is_some(), "the poster became resident");
        assert_eq!(
            core.presented_epoch,
            Some(core.epoch),
            "the poster was PRESENTED at launch (not left resident-but-unpresented)"
        );
    }

    /// Poster selection (Windows) shows a video's flat 320×180 placeholder as its preview,
    /// and the preview's decode seeds the item's cached size. The poster that replaces it
    /// must correct that size: Export mode read it ("Frame at 0:03 · 320 × 180" for a
    /// 1280×720 clip) and sized its presets and limits from it.
    #[test]
    fn a_video_posters_size_replaces_the_placeholders() {
        let mut core = test_core();
        core.source = Arc::new(FsSource::new(vec![PathBuf::from("videos/clip.mp4")]));
        core.playlist = Playlist::new(1, 0);
        core.ring = ResidentRing::new(4);
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        core.targets = vec![0];
        // The display rep (an Original in this headless core): the slot a preview upgrades.
        let rk = core.display_kind();
        let mut placeholder = crate::engine::video_placeholder(crate::video::VideoContainer::Mp4);
        placeholder.is_preview = true;
        core.pending_uploads.push(Outcome::synthetic(
            0,
            core.epoch,
            core.content_gen,
            rk,
            Ok(placeholder),
        ));
        core.drain_results();
        assert_eq!(
            core.meta_cache.get(&0).map(|m| (m.w, m.h)),
            Some((320, 180))
        );
        assert!(
            core.preview_resident.contains(&0),
            "the placeholder is a resident preview"
        );

        let poster = blaze_decode::DecodedImage {
            width: 640,
            height: 360,
            orig_width: 1280,
            orig_height: 720,
            codec: "H.264",
            format: blaze_decode::PixelFormat::Rgba8,
            pixels: vec![9; 640 * 360 * 4],
            is_preview: false,
            color: blaze_decode::ColorTransform::srgb(),
            peak: 1.0,
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            facts: None,
            song: None,
            karaoke: false,
        };
        core.pending_uploads.push(Outcome::synthetic(
            0,
            core.epoch,
            core.content_gen,
            rk,
            Ok(poster),
        ));
        core.drain_results();
        assert_eq!(
            core.meta_cache.get(&0).map(|m| (m.w, m.h)),
            Some((1280, 720)),
            "the poster's own size, not the placeholder's"
        );
        if let Some(cur) = core.current.as_ref() {
            assert_eq!((cur.w, cur.h), (1280, 720), "the displayed mirror follows");
        }
    }

    /// A disk deck of `photo.jpg` + `album.zip` in `dir`, cursor on the door.
    fn core_on_a_door(dir: &Path) -> AppCore {
        let mut core = test_core();
        let src: Arc<dyn ItemSource> = Arc::new(FsSource::new(vec![
            dir.join("photo.jpg"),
            dir.join("album.zip"),
        ]));
        core.rebuild_playlist(src, dir.to_path_buf(), Some(dir.to_path_buf()), false, 0);
        core.displayed_item = Some(1);
        core.target_item = Some(1); // the door
        core.presented_epoch = Some(core.epoch); // its frame is on screen (see `door_presented`)
        core
    }

    /// The door's only read. `P` on an archive emits exactly one archive open, with
    /// no password on the first attempt (the shell's failure path prompts and
    /// re-opens with `Some`, which is why guessing here would be wrong).
    #[test]
    fn p_on_a_door_opens_the_archive_and_nothing_else() {
        let dir = std::env::temp_dir().join("blaze_door_enter");
        let mut core = core_on_a_door(&dir);
        core.effects.clear();

        core.toggle_play_pause();

        let opens: Vec<_> = core
            .effects
            .iter()
            .filter_map(|e| match e {
                contract::CoreEffect::BeginArchiveOpen { path, password } => {
                    Some((path.clone(), password.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            opens,
            vec![(dir.join("album.zip"), None)],
            "exactly one open, un-passworded"
        );
        assert!(
            core.playback.is_none(),
            "a door never starts the animation machinery"
        );
    }

    /// Entering is an open like any other, so it ends an Open-Parent climb — else
    /// the next `Alt+Up` would resume from a stale rung and jump somewhere absurd.
    #[test]
    fn entering_a_door_ends_a_climb() {
        let dir = std::env::temp_dir().join("blaze_door_climb");
        let mut core = core_on_a_door(&dir);
        core.climb_anchor = Some(dir.join("somewhere/else"));

        core.toggle_play_pause();

        assert_eq!(core.climb_anchor, None);
    }

    /// `P` keeps its existing meanings — the door arm must not shadow a photo.
    #[test]
    fn p_on_a_photo_is_unaffected_by_the_door_arm() {
        let dir = std::env::temp_dir().join("blaze_door_photo");
        let mut core = core_on_a_door(&dir);
        core.displayed_item = Some(0); // the .jpg
        core.effects.clear();

        core.toggle_play_pause();

        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::BeginArchiveOpen { .. })),
            "a photo must never open an archive"
        );
    }

    /// The card is a door's entire on-screen presence (its frame draws nothing), so it
    /// must carry the name, the format, and the **live** shortcut — and appear only for
    /// a door.
    #[test]
    fn door_card_describes_the_presented_door_only() {
        let dir = std::env::temp_dir().join("blaze_door_card");
        let mut core = core_on_a_door(&dir);

        let card = core.door_card().expect("a door presents a card");
        assert_eq!(card.name, "album.zip", "the file name, not the full path");
        assert_eq!(card.format, "ZIP Archive", "Title Case, like every heading");
        assert!(
            !card.shortcut.is_empty(),
            "from the live keymap, not hard-coded"
        );

        // A photo has no card — otherwise it would float over the picture.
        core.displayed_item = Some(0);
        assert!(core.door_card().is_none());
    }

    /// A `.hqx` is a BinHex file, whatever is in it. In the test Mac the card of one picture that somebody had mailed
    /// was titled "StuffIt Archive" (Fabio, 2027-01-02), which it isn't. A `.sit` keeps its title.
    #[test]
    fn the_card_of_a_binhex_file_says_binhex() {
        let dir = std::env::temp_dir().join("blaze_door_binhex");
        for (name, title) in [
            ("Postcard.hqx", "BinHex File"),
            ("Trip.sit", "StuffIt Archive"),
        ] {
            let mut core = test_core();
            let files = vec![dir.join("photo.jpg"), dir.join(name)];
            let src: Arc<dyn ItemSource> = Arc::new(FsSource::new(files));
            core.rebuild_playlist(src, dir.clone(), Some(dir.clone()), false, 0);
            (core.displayed_item, core.target_item) = (Some(1), Some(1));
            core.presented_epoch = Some(core.epoch);
            let card = core.door_card().expect("a door presents a card");
            assert_eq!((card.name.as_str(), card.format.as_str()), (name, title));
        }
    }

    /// Keyed off the item **on screen**, never the playlist cursor: naming an archive the
    /// viewer is not looking at yet would be worse than naming none.
    #[test]
    fn door_card_follows_the_presented_item_not_the_cursor() {
        let dir = std::env::temp_dir().join("blaze_door_card_cursor");
        let mut core = core_on_a_door(&dir);
        core.target_item = Some(0); // the cursor moved to the photo…
        assert!(
            core.door_card().is_some(),
            "…but the door is still on screen, so its card stays"
        );
        core.displayed_item = None;
        assert!(core.door_card().is_none(), "nothing presented, no card");
    }

    /// A door gets **no** play pill: its affordance is the door card (task #105), which is
    /// the only thing on screen for it. Regression bar for the kind-3 borrow that the card
    /// replaced — re-adding it would put a zip button under the card's own button.
    #[test]
    fn a_door_has_no_play_pill() {
        let dir = std::env::temp_dir().join("blaze_door_hint");
        let mut core = core_on_a_door(&dir);
        assert_eq!(
            core.play_hint_kind(),
            0,
            "the card is the affordance, not a pill"
        );

        // …and settling on one arms nothing.
        let before = core.play_hint_seq;
        core.maybe_show_anim_hint(false);
        assert_eq!(core.play_hint_seq, before);
    }

    /// **The loop the feature promises**: enter a door, then climb back out to the
    /// folder of doors so the next one is a keypress away. The climb half already
    /// worked (`open_parent_cmd` anchors on the source's container); this pins the
    /// two halves together, which is what a viewer actually does.
    #[test]
    fn enter_a_door_then_climb_back_out_to_the_folder_of_doors() {
        let dir = std::env::temp_dir().join("blaze_door_loop");
        let mut core = core_on_a_door(&dir);

        // 1. P enters album.zip.
        core.effects.clear();
        core.toggle_play_pause();
        assert!(core
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::BeginArchiveOpen { path, .. } if *path == dir.join("album.zip"))));

        // 2. The archive deck lands (what the shell feeds back as ArchiveResolved).
        let entries: Arc<dyn ItemSource> = Arc::new(FakeArchive {
            names: vec!["1.jpg".to_string(), "2.jpg".to_string()],
            container: dir.join("album.zip"),
        });
        core.apply_archive(crate::scan::Resolved {
            root: dir.join("album.zip"),
            scan_root: None,
            recursive: false,
            source: entries,
            start: 0,
        });
        assert_eq!(core.source.len(), 2, "viewing inside the archive");

        // 3. Alt+Up climbs out to the folder that holds the archive — the folder of
        //    doors, which is where the next door is.
        core.effects.clear();
        core.open_parent_cmd();
        let scanned = core.effects.iter().rev().find_map(|e| match e {
            contract::CoreEffect::BeginDirScan {
                source: blaze_core::open::Source::Scan { roots, .. },
                ..
            } => roots.first().cloned(),
            _ => None,
        });
        assert_eq!(
            scanned,
            Some(dir),
            "climbing out of an archive lands on its folder"
        );
    }
    /// Task #79 phase 4: `P` on a video item starts a `VideoSession` — never the
    /// animation decode machinery (which would read the file into RAM). A producer
    /// that can't open the file fails the session cleanly through `poll_video`,
    /// which surfaces a toast and clears the session.
    #[test]
    fn p_on_a_video_item_starts_a_session_never_the_animation_machinery() {
        let mut core = test_core();
        core.source = Arc::new(blaze_source::FsSource::new(vec![std::path::PathBuf::from(
            r"C:\nope\clip.mp4",
        )]));
        core.displayed_item = Some(0);
        core.native_toast = true; // headless has no HUD raster; the native path retains text
        assert!(core.item_is_video(0));
        assert_eq!(core.play_hint_kind(), 2, "video badge is the play glyph");

        core.toggle_play_pause();
        assert!(
            core.playback.is_none(),
            "video never uses the animation playback"
        );
        assert!(core.anim_decode.is_none(), "no batch decode kicked");
        assert!(core.anim_stream.is_none(), "no stream kicked");
        // Session platforms: Windows (MF) and Linux with the FFmpeg producer
        // (task #84) — same protocol, same failure contract.
        #[cfg(any(windows, all(unix, not(target_os = "macos"), feature = "ffvideo")))]
        {
            assert!(core.video.is_some(), "P starts the video session");
            // The missing file fails the producer; the session surfaces it via
            // poll (bounded wait — the producer thread races this assert).
            let deadline = Instant::now() + Duration::from_secs(10);
            while core.video.is_some() && Instant::now() < deadline {
                core.now = Instant::now();
                core.poll_video();
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(core.video.is_none(), "failure clears the session");
            // A moment later, for its drive is asked first whether it's there at all.
            while core.tick_still_there(core.now).is_some() && Instant::now() < deadline {
                std::thread::yield_now();
            }
            let said = core.toast_native.as_ref().map(|t| t.message.as_str());
            let why = "Can't play this video. The drive or folder isn't there anymore.";
            assert_eq!(said, Some(why), "the failure surfaces to the user");
        }
        // macOS (task 79.9): `P` starts a `Native` backend and commands the shell's
        // AVPlayer via `PlayVideo` — no Rust producer/session.
        #[cfg(target_os = "macos")]
        {
            assert!(core.video.is_some(), "P starts a native video session");
            assert!(
                core.video.as_ref().unwrap().as_native().is_some(),
                "macOS uses the Native backend, not a VideoSession"
            );
            assert!(
                core.effects
                    .iter()
                    .any(|e| matches!(e, contract::CoreEffect::PlayVideo { .. })),
                "the native player is commanded to open the clip"
            );
        }
        #[cfg(not(any(windows, target_os = "macos", all(unix, feature = "ffvideo"))))]
        assert!(core.video.is_none(), "no producer on this platform yet");
    }

    /// Regression: the door card must NOT flash over a still-held previous frame during a deck
    /// rebuild. `rebuild_playlist` names the current item (a door) but leaves `presented_epoch`
    /// None — the renderer still holds the old photo — so `door_presented`/`door_card` must be
    /// false/None until the door's own (transparent) frame is actually presented. The
    /// owner-reported "card on top of a photo" (and the archive-open card-with-no-image).
    #[test]
    fn door_card_waits_until_the_door_frame_is_presented() {
        let dir = std::env::temp_dir().join("blaze_door_card_wait");
        let mut core = test_core();
        let src: Arc<dyn ItemSource> = Arc::new(FsSource::new(vec![
            dir.join("photo.jpg"),
            dir.join("album.zip"),
        ]));
        // Rebuild with the cursor on the door (start index 1): it is the current item, but nothing
        // is presented yet (the old frame is still held).
        core.rebuild_playlist(src, dir.to_path_buf(), Some(dir.to_path_buf()), false, 1);
        assert_eq!(core.displayed_item, Some(1), "the door is the current item");
        assert!(
            core.presented_epoch.is_none(),
            "a rebuild presents nothing yet"
        );
        assert!(
            !core.door_presented(),
            "no card while the previous frame is still held"
        );
        assert!(core.door_card().is_none());
        // Once the door's own frame is presented (its epoch resolves), the card appears.
        core.presented_epoch = Some(core.epoch);
        assert!(core.door_presented());
        assert!(core.door_card().is_some());
    }

    /// A resize makes the same card again in the new size, and until then the old one stays: it dimmed and brightened after every resize, and when Browse came or
    /// went (the owner, 2026-12-31). New content behind the same number is another matter.
    #[test]
    fn a_door_card_stays_through_a_resize() {
        let dir = std::env::temp_dir().join("blaze_door_card_resize");
        let mut core = test_core();
        let doors = || -> Arc<dyn ItemSource> {
            Arc::new(FsSource::new(vec![
                dir.join("photo.jpg"),
                dir.join("album.zip"),
            ]))
        };
        core.rebuild_playlist(doors(), dir.clone(), Some(dir.clone()), false, 1);
        core.presented_epoch = Some(core.epoch);
        assert!(core.door_card().is_some());
        for _ in 0..3 {
            core.invalidate_geometry();
            assert_ne!(core.presented_epoch, Some(core.epoch), "it's made again");
            assert!(core.door_presented() && core.door_card().is_some());
        }
        core.invalidate_content();
        assert!(!core.door_presented() && core.door_card().is_none());
        core.presented_epoch = Some(core.epoch);
        assert!(core.door_card().is_some());
        // Another folder: a photo may still be on screen, whatever was presented before.
        core.invalidate_geometry();
        core.rebuild_playlist(doors(), dir.clone(), Some(dir), false, 1);
        assert!(core.door_card().is_none());
        core.invalidate_geometry();
        assert!(core.door_card().is_none(), "nor after a resize");
    }

    /// A real folder holding a photo, a photo library with a photo in it, and a sort folder.
    fn pictures(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("blaze_library_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let library = root.join("Photos Library.photoslibrary");
        let inside = library.join("originals/3/3F2A.jpg");
        std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
        std::fs::create_dir_all(root.join("Sorted")).unwrap();
        std::fs::write(&inside, b"photo").unwrap();
        (root, library, inside)
    }

    fn core_showing(path: &Path) -> AppCore {
        let mut core = test_core();
        core.persist_prefs = false;
        core.native_toast = true;
        core.source = Arc::new(blaze_source::FsSource::new(vec![path.to_owned()]));
        core.displayed_item = Some(0);
        core.presented_epoch = Some(core.epoch);
        core
    }

    /// Everything that could move, delete or rewrite a file, tried on a photo library and on a
    /// photo in one (task #256). Trashing the first would take every photo along.
    #[test]
    fn nothing_changes_a_photo_library_or_a_photo_in_one() {
        use crate::quick_sort::{QuickSortSlot, SortMode};
        let (root, library, inside) = pictures("changes");
        #[allow(unused_mut)]
        let mut paths = vec![library.clone(), inside.clone()];
        #[cfg(unix)]
        {
            // A folder that leads into it, under a name that doesn't say so.
            std::os::unix::fs::symlink(inside.parent().unwrap(), root.join("Trip")).unwrap();
            paths.push(root.join("Trip").join(inside.file_name().unwrap()));
        }
        for path in &paths {
            type Act = fn(&mut AppCore);
            let actions: [(&str, Act); 4] = [
                ("delete", |c| c.delete_to_trash()),
                ("delete for good", |c| c.request_delete_confirm()),
                ("sort", |c| c.quick_sort_to_slot(0)),
                ("save rotation", |c| {
                    c.rotations.insert(0, Rotation::R90);
                    c.save_rotation();
                }),
            ];
            for (name, act) in actions {
                let mut core = core_showing(path);
                core.settings.quick_sort = vec![QuickSortSlot {
                    folder: Some(root.join("Sorted")),
                    mode: SortMode::Move,
                    ..Default::default()
                }];
                act(&mut core);
                while core.batch_running() || core.quick_sort_queue().busy() {
                    core.poll_quick_sort();
                }
                let said = core.toast_native.as_ref().map(|t| t.message.clone());
                let said = said.unwrap_or_default();
                assert!(
                    said.ends_with(crate::delete::IN_PHOTO_LIBRARY),
                    "{name} {}: {said}",
                    path.display()
                );
                assert!(core.pending_confirm_delete.is_none() && core.pending_delete.is_none());
                assert_eq!(std::fs::read(&inside).unwrap(), b"photo", "{name}");
            }
        }
        // The menu can't offer them for the library. For a photo in it, using one says why not.
        assert!(!core_showing(&library).can_modify_file());
        assert!(core_showing(&inside).can_modify_file());
        // Below all that, the steps that touch the disk refuse as well.
        let mut turned = core_showing(&inside);
        turned.rotations.insert(0, Rotation::R90);
        assert!(!turned.can_save_rotation());
        for path in &paths {
            assert!(crate::delete::recycle(path).is_err());
            assert!(crate::delete::delete_permanently(path).is_err());
            assert!(crate::save_rotation::set_orientation(path, 6).is_err());
            let sorted = root.join("Sorted");
            assert!(crate::quick_sort::perform(path, &sorted, SortMode::Move).is_err());
        }
        let loose = root.join("a.jpg");
        std::fs::write(&loose, b"loose").unwrap();
        let into = inside.parent().unwrap();
        for mode in [SortMode::Move, SortMode::Copy] {
            assert!(crate::quick_sort::perform(&loose, into, mode).is_err());
            #[cfg(unix)]
            for link in ["Trip", "Trip/New"] {
                assert!(crate::quick_sort::perform(&loose, &root.join(link), mode).is_err());
            }
        }
        assert_eq!(std::fs::read_dir(into).unwrap().count(), 1);
        // Copying a photo out leaves the library as it was.
        crate::quick_sort::perform(&inside, &root.join("Sorted"), SortMode::Copy).unwrap();
        assert!(inside.exists() && root.join("Sorted/3F2A.jpg").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_photo_library_gets_a_card_that_says_what_it_is() {
        let (root, library, _) = pictures("card");
        let mut core = core_showing(&library);
        assert_eq!(
            crate::video::item_kind(core.source.as_ref(), 0),
            crate::video::LibraryItemKind::PhotoLibrary
        );
        let why = core.source.bytes(0).expect_err("it isn't a file");
        assert_eq!(why.kind(), std::io::ErrorKind::Unsupported);
        assert!(core.source.bytes_prefix(0, 16).is_err());
        let error =
            blaze_decode::DecodeError::NothingToShow(crate::engine::PHOTO_LIBRARY_NOTE.to_string());
        core.failed.insert(0);
        core.failed_reason
            .insert(0, crate::engine::fail_reason(&error));
        assert!(core.failure_presented() && core.current_nothing_to_show());
        assert_eq!(core.current_note_title(), "Apple Photo Library");
        assert!(
            core.photo_library_presented(),
            "the Mac's card has a button"
        );
        assert_eq!(
            core.current_decode_error(),
            crate::engine::PHOTO_LIBRARY_NOTE
        );
        assert!(core.export_blocked(0).is_some());
        assert!(!core.door_presented() && core.play_hint_kind() == 0);
        // Text and Describe say the same, and don't try.
        core.ensure_text_scan();
        core.ensure_describe_scan(None);
        assert!(core.text_scan.is_none() && core.describe_scan.is_none());
        assert!(
            matches!(core.text_panel().body, crate::panels::TextBody::Ready {
            ocr_error: Some(why), ..
        } if why == crate::engine::PHOTO_LIBRARY_NOTE)
        );
        assert!(matches!(core.describe_panel().body,
            crate::panels::DescribeBody::Error(why) if why == crate::engine::PHOTO_LIBRARY_NOTE));
        // A damaged photo isn't read either, so Text gives its reason instead of waiting.
        core.failed_reason.insert(0, "No more bytes".into());
        assert!(
            matches!(core.text_panel().body, crate::panels::TextBody::Ready {
            ocr_error: Some(why), ..
        } if why == "No more bytes")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// However it's opened, a library is shown in its folder, like a file.
    #[test]
    fn opening_a_photo_library_opens_the_folder_it_is_in() {
        use blaze_core::open::{Cursor, Source};
        let (root, library, inside) = pictures("open");
        assert!(!crate::scan::opens_as_folder(&library));
        assert!(crate::scan::opens_as_folder(&root));
        assert!(crate::scan::opens_as_folder(inside.parent().unwrap()));
        let mut core = test_core();
        core.settings.recursive = true;
        core.open_dir(library.clone());
        let opened = core.effects.iter().find_map(|e| match e {
            contract::CoreEffect::BeginDirScan { source, cursor, .. } => {
                Some((source.clone(), cursor.clone()))
            }
            _ => None,
        });
        assert_eq!(
            opened,
            Some((
                Source::Scan {
                    roots: vec![root.clone()],
                    recursive: false
                },
                Cursor::At(library)
            ))
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
