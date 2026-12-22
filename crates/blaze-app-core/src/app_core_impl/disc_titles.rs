//! A disc's authored titles occupy the front of the open folder. Ordinary
//! clips and artwork stay browsable, but never participate in continuation.
use super::*;

impl AppCore {
    /// The open disc's titles. None in a folder of discs, where each is an item of its own.
    pub fn disc_title_count(&self) -> usize {
        if self.source.is_disc_library() {
            return 0;
        }
        self.source.disc_titles().len()
    }
    pub fn disc_episode_count(&self) -> usize {
        self.source.disc_episode_count()
    }

    pub fn disc_menu_id(&self) -> u64 {
        if self.disc_title_count() > 1 {
            self.content_gen
        } else {
            0
        }
    }

    pub fn current_disc_title(&self) -> Option<usize> {
        self.displayed_item.filter(|&i| i < self.disc_title_count())
    }

    /// First entry in the Extras group. On a bonus disc every title is
    /// a peer. Do not bury the whole disc in an Extras submenu.
    pub fn disc_extras_start(&self) -> usize {
        if self.disc_episode_count() > 0 {
            self.disc_episode_count()
        } else if self.source.feature(0).is_some_and(|f| f.is_main()) {
            1
        } else {
            self.disc_title_count()
        }
    }

    pub fn disc_title_label(&self, row: usize) -> String {
        let Some(f) = self.source.feature(row) else {
            return String::new();
        };
        let name = if f.is_main() {
            "Main Feature".to_string()
        } else if let Some(dvd) = &f.dvd {
            format!("Title {}", dvd.number)
        } else {
            format!("Playlist {:05}", f.playlist.unwrap_or_default())
        };
        let time = crate::export_panel::clock_label(f.duration.as_secs_f64().round() as u64);
        format!("{name} · {time}")
    }

    fn next_episode(&self, item: usize) -> Option<usize> {
        item.checked_add(1)
            .filter(|&i| i < self.disc_episode_count())
    }

    pub(super) fn next_at_end(&self) -> Option<usize> {
        let video = self.displayed_video()?;
        if video.state() != crate::video::VideoSessionState::Ended {
            return None;
        }
        let i = video.item();
        if i < self.disc_episode_count() {
            return self.next_episode(i);
        }
        let next = i.checked_add(1)?;
        (next < self.disc_title_count() && next != self.disc_extras_start()).then_some(next)
    }

    pub(super) fn play_next_at_end(&mut self) -> bool {
        let Some(row) = self.next_at_end() else {
            return false;
        };
        self.play_disc_title(self.disc_menu_id(), row);
        true
    }

    /// The menu can outlive a scan. Reject stale picks and let the same
    /// resident / async landing path as keyboard navigation present the
    /// poster before giving the session ownership of the canvas.
    pub fn play_disc_title(&mut self, deck: u64, row: usize) {
        if deck == 0 || deck != self.disc_menu_id() || row >= self.disc_title_count() {
            return;
        }
        self.stop_playback();
        self.held.clear();
        self.hold_start = None;
        self.video_resume.remove(&row);
        self.playlist.jump_to(row);
        self.pending_disc_play = Some(row);
        self.follow_playlist();
        self.start_pending_disc_title();
    }

    pub(super) fn start_pending_disc_title(&mut self) {
        let Some(row) = self.pending_disc_play else {
            return;
        };
        if self.target_item != Some(row) || self.source.feature(row).is_none() {
            self.pending_disc_play = None;
        } else if self.displayed_item == Some(row) {
            self.pending_disc_play = None;
            self.start_video_session(row);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;
    use blaze_source::bluray::MainFeature;

    fn disc() -> AppCore {
        let mut core = test_core();
        // These tests drive the landing explicitly. A racing failure from the
        // headless poster worker would resolve the next episode prematurely.
        core.results = std::sync::mpsc::channel().1;
        let features = [1296, 1254, 1296, 7]
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                Arc::new(MainFeature {
                    dvd: None,
                    playlist: Some(3 + i as u32),
                    parts: vec![],
                    artwork: Default::default(),
                    title: None,
                    path: PathBuf::from(format!("TV/BDMV/STREAM/{i:05}.m2ts")),
                    duration: Duration::from_secs(s),
                    chapters: vec![Duration::ZERO],
                    stream_languages: Default::default(),
                })
            })
            .collect();
        core.rebuild_playlist(
            Arc::new(FsSource::with_features(vec!["still.png".into()], features)),
            "TV".into(),
            None,
            false,
            0,
        );
        core.mark_resolved(0);
        core
    }

    #[test]
    fn folder_subtitles_belong_only_to_the_main_feature() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Concert.2026");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("Concert.2026.srt"), "").unwrap();
        for (playlist, matches) in [(None, 1), (Some(207), 0)] {
            let feature = Arc::new(MainFeature {
                dvd: None,
                playlist,
                parts: vec![],
                artwork: Default::default(),
                title: None,
                path: root.join("BDMV/STREAM/00207.m2ts"),
                duration: Duration::from_secs(900),
                chapters: vec![],
                stream_languages: Default::default(),
            });
            let source = FsSource::with_features(vec![], vec![feature]);
            assert_eq!(
                crate::sidecar::discover(&source, 0).len(),
                matches,
                "{playlist:?}"
            );
        }
    }

    #[test]
    fn disc_titles_are_short_checked_and_do_not_run_into_extras() {
        let mut c = disc();
        assert!(!c.settings.continuous_episodes);
        assert_eq!(c.disc_title_count(), 4);
        assert_eq!(c.disc_episode_count(), 3);
        assert_eq!(c.thumbnail_name(1), "Playlist 00004 · 20:54");
        assert_eq!(c.thumbnail_name(4), "still.png");
        assert_eq!(c.next_episode(1), Some(2));
        assert_eq!(c.next_episode(2), None);
        assert_eq!(c.next_episode(3), None);
        assert_eq!(c.next_episode(4), None);
        let id = c.disc_menu_id();
        assert_ne!(id, 0);
        c.play_disc_title(id + 1, 1);
        c.play_disc_title(id, 4);
        assert_eq!(c.target_item, Some(0));
        c.play_disc_title(id, 2);
        assert_eq!(c.target_item, Some(2));
        c.thumb_jump(1);
        assert!(c.pending_disc_play.is_none());
    }

    /// Several discs side by side: each is an item, and nothing treats them as one disc's titles.
    #[test]
    fn a_folder_of_discs_has_no_title_menu() {
        let mut core = disc();
        let discs = core.source.disc_titles().to_vec();
        let shelf = FsSource::with_disc_library(vec!["still.png".into()], discs);
        core.rebuild_playlist(Arc::new(shelf), "Shelf".into(), None, false, 0);
        core.mark_resolved(0);
        assert_eq!((core.disc_title_count(), core.disc_episode_count()), (0, 0));
        assert_eq!((core.disc_menu_id(), core.current_disc_title()), (0, None));
        assert_eq!(core.next_at_end(), None);
        assert!(core.thumbnail_name(0).starts_with("TV · Playlist 00003"));
        assert_ne!(core.play_hint_kind(), 0, "P plays it");
        // Discs of the same name are still different discs, each a folder to step between.
        let named = |show: &str| {
            Arc::new(MainFeature {
                dvd: None,
                playlist: None,
                parts: vec![],
                artwork: Default::default(),
                title: None,
                path: format!("/{show}/Disc 1/BDMV/STREAM/00001.m2ts").into(),
                duration: Duration::from_secs(5400),
                chapters: vec![],
                stream_languages: Default::default(),
            })
        };
        let two = FsSource::with_disc_library(vec![], vec![named("Lost"), named("Fringe")]);
        assert_eq!(two.name(0), two.name(1));
        assert_ne!(
            crate::app_core_impl::compare::item_id(&two, 0),
            crate::app_core_impl::compare::item_id(&two, 1)
        );
        let mut shelf = test_core();
        shelf.rebuild_playlist(Arc::new(two), "/".into(), None, true, 0);
        shelf.mark_resolved(0);
        assert_eq!(
            shelf.current_folder_abs(),
            Some(PathBuf::from("/Lost/Disc 1"))
        );
        shelf.open_sibling_cmd(1);
        assert_eq!(shelf.target_item, Some(1));
        assert!(shelf.tree_io.is_none());
        // One disc in a folder: the next folder is that folder's neighbour, and it opens.
        let tmp = tempfile::tempdir().unwrap();
        for folder in ["A/Disc 1/BDMV", "B"] {
            std::fs::create_dir_all(tmp.path().join(folder)).unwrap();
        }
        std::fs::write(tmp.path().join("B/photo.jpg"), b"x").unwrap();
        let film = tmp.path().join("A");
        let one = named(film.to_str().unwrap().trim_start_matches('/'));
        let one = FsSource::with_disc_library(vec![], vec![one]);
        shelf.rebuild_playlist(Arc::new(one), film.clone(), Some(film), false, 0);
        shelf.mark_resolved(0);
        shelf.open_sibling_cmd(1);
        assert!(shelf.tree_io.is_some());
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while shelf.tree_io.is_some() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
            let now = shelf.now;
            shelf.handle(contract::CoreEvent::Tick(now));
        }
        let opens =
            |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::BeginDirScan { .. });
        assert!(shelf.effects.iter().any(opens), "B opens");
        // Unless a second disc turned up meanwhile, for that is the next one.
        let discs = vec![named("Lost"), named("Fringe")];
        let two = FsSource::with_disc_library(vec![], discs);
        shelf.rebuild_playlist(Arc::new(two), "/".into(), None, true, 0);
        shelf.mark_resolved(1);
        shelf.effects.clear();
        let (tx, rx) = std::sync::mpsc::channel();
        let b = crate::folder_tree::DiskTarget::Directory(tmp.path().join("B"));
        tx.send(crate::folder_tree::TreeIoResult::Sibling {
            from_root: "/".into(),
            target: Some(b),
        })
        .unwrap();
        shelf.tree_io = Some(crate::folder_tree::tree_io_for_tests(rx));
        let now = shelf.now;
        shelf.handle(contract::CoreEvent::Tick(now));
        assert!(shelf.tree_io.is_none() && !shelf.effects.iter().any(opens));
        // It stays one when a file around the discs goes.
        core.pending_delete = Some((core.now, 4));
        core.flush_pending_delete();
        assert_eq!(core.source.len(), 4);
        assert!(core.source.is_disc_library());
    }

    #[test]
    fn disc_titles_survive_deleting_and_restoring_an_ordinary_file() {
        let mut c = disc();
        let file = PathBuf::from("still.png");
        let batch = crate::scan::Resolved {
            source: c.source.clone(),
            root: c.root.clone(),
            scan_root: None,
            recursive: false,
            start: 0,
        };
        c.scanning = true;
        c.pending_delete = Some((c.now, 4));
        c.flush_pending_delete();
        assert_eq!(c.disc_title_count(), 4);
        assert_eq!(c.filter_deleted(batch).source.len(), 4);
        c.reinsert_after_restore(4, &file);
        assert_eq!(c.disc_title_count(), 4);
        assert_eq!(c.source.path(4), Some(file.as_path()));
        assert_eq!(c.disc_episode_count(), 3);
    }

    fn finish(c: &mut AppCore, item: usize, paused_seek: bool) {
        use crate::video::{SeekGeneration, VideoProducerEvent as E, VideoSessionId};
        use crate::video_session::{ActiveVideo, VideoSession};
        c.playlist.jump_to(item);
        c.target_item = Some(item);
        c.mark_resolved(item);
        let session_id = VideoSessionId(43);
        let (session, io) = VideoSession::new(session_id, 16);
        c.video = Some(ActiveVideoBackend::Session(ActiveVideo::new(session, item)));
        io.events
            .send(E::Opened {
                session_id,
                duration: Some(Duration::from_secs(20)),
                width: 2,
                height: 2,
                has_audio: false,
                frame_bytes: 16,
            })
            .unwrap();
        c.poll_video();
        for ms in [0, 33] {
            io.events
                .send(E::Frame(blaze_decode::VideoFrame {
                    session_id,
                    seek_generation: SeekGeneration::FIRST,
                    pts: Duration::from_millis(ms),
                    width: 2,
                    height: 2,
                    format: blaze_decode::PixelFormat::Rgba8,
                    pixels: vec![0; 16],
                    color: blaze_decode::video::VideoColorInfo::srgb(),
                }))
                .unwrap();
        }
        c.poll_video();
        c.now += Duration::from_millis(40);
        c.poll_video();
        if paused_seek {
            let now = c.now;
            c.video
                .as_mut()
                .unwrap()
                .as_session_mut()
                .unwrap()
                .session
                .seek_to(Duration::from_secs(20), now, Some(false))
                .unwrap();
        }
        io.events
            .send(E::EndOfStream {
                session_id,
                seek_generation: if paused_seek {
                    SeekGeneration(1)
                } else {
                    SeekGeneration::FIRST
                },
            })
            .unwrap();
        c.poll_video();
    }

    #[test]
    fn disc_titles_prompt_at_end_or_continue_only_on_a_playing_episode() {
        let mut c = disc();
        assert_eq!(c.play_hint_kind(), 7);
        finish(&mut c, 0, false);
        assert_eq!(c.play_hint_kind(), 6);
        c.nav_press(BlazeKey::Space, Action::SkipNext);
        assert_eq!(c.pending_disc_play, Some(1));
        assert!(c.held.is_empty());
        for (item, paused, expected) in [
            (0, false, Some(1)),
            (1, false, Some(2)),
            (0, true, None),
            (2, false, None),
            (3, false, None),
        ] {
            let mut c = disc();
            c.settings.continuous_episodes = true;
            finish(&mut c, item, paused);
            assert_eq!(
                c.pending_disc_play, expected,
                "item {item}, paused {paused}"
            );
            assert_eq!(c.target_item, Some(expected.unwrap_or(item)));
            if item >= 2 {
                assert_eq!(c.play_hint_kind(), 0);
            }
        }
    }
}
