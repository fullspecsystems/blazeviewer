//! Whether what's in the viewer is still in its folder (the owner, 2026-12-29). Nobody watches a folder, but whoever comes back to Blaze may
//! have deleted or moved the file with another program. The picture stays, because they're looking at it, and a message says so once. An
//! archive that's gone has no row in Browse's tree any more, either.
//!
//! The drive is asked on one of the readers' threads. One that never answers costs nothing but that.

use super::*;
use crate::quick_sort::{DRIVE_GONE, GONE};
use std::io::ErrorKind;
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Default)]
pub struct StillThere {
    asking: Option<(PathBuf, Receiver<bool>)>,
    /// What has been said to be gone, so that it isn't said again each time.
    told: Option<PathBuf>,
    wont_play: Option<WontPlay>,
    lost: Lost,
    pub(super) news: super::file_news::FileNews,
    pub(super) archive: super::archive_news::ArchiveNews,
}

/// Photos that couldn't be read because they aren't there. While the card of one is up, Blaze looks again now and then, and when they're back, they come by
/// themselves (Armin, 2026-12-30: with the drive back they stayed errors).
#[derive(Default)]
struct Lost {
    asking: Option<(usize, Receiver<Looked>)>,
    /// Another card has come up meanwhile, or the same one again. What the drive says now may be from before that.
    asked_again: bool,
    /// Some weren't there when one was looked for last.
    some: bool,
    again: Option<Instant>,
    /// The song whose card has nothing in it that has been looked for, and in which deck.
    song: Option<(u64, usize)>,
}

struct Looked {
    missing: Option<&'static str>,
    /// The folder that was opened is there, and only one inside it isn't.
    others: bool,
}

/// A film or song that can't be played, or not any further.
struct WontPlay {
    item: usize,
    what: &'static str,
    why: String,
    /// The reason, if the file isn't there.
    answer: Receiver<Option<&'static str>>,
    until: Instant,
}

/// Whether a file can't be read because it isn't there. **Asks the drive.**
fn missing(path: &Path) -> Option<&'static str> {
    let gone = std::fs::metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    let folder = path.parent().is_some_and(Path::is_dir);
    gone.then_some(if folder { GONE } else { DRIVE_GONE })
}

/// Whether another program has deleted or moved the file. A drive that's away has no folder, either, and that's something else.
/// **Asks the drive.**
pub(super) fn is_gone(path: &Path) -> bool {
    let gone = std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    gone && path.parent().is_some_and(Path::is_dir)
}

impl AppCore {
    /// Blaze's window is in front again. Browse reads its folder anew, and what's in the viewer may be gone.
    pub fn came_to_front(&mut self) {
        self.browse.sizes.came_back();
        if self.browse_on_screen() {
            self.browse_reads_again();
        }
        self.still_there.news.look_again();
        self.captions.look_again(); // somebody can have edited it there
        self.still_there.archive.look_again();
        let Some(path) = self.viewed_on_disk() else {
            return;
        };
        if matches!(&self.still_there.asking, Some((asked, _)) if *asked == path) {
            return; // that drive hasn't answered yet
        }
        let (tell, answer) = std::sync::mpsc::channel();
        let place = path.parent().map(crate::readers::Place::to_list);
        let place = place.unwrap_or(crate::readers::Place::Here);
        self.still_there.asking = Some((path.clone(), answer));
        self.tree_readers.run(place, Default::default(), move || {
            let _ = tell.send(is_gone(&path));
        });
    }

    /// The system says that the drive at this path has gone. Apple's player doesn't notice: the picture stood still, its clock ran on, and at the end it said that
    /// the film was over (2026-12-30). The others hear of it when they read. One that's in memory plays on.
    pub fn a_drive_has_gone(&mut self, at: &Path) {
        self.trees_lose(at);
        self.look_again_on(at);
        let native = self.video.as_ref().and_then(ActiveVideoBackend::as_native);
        let Some((item, session)) = native.map(|p| (p.item, p.session_id)) else {
            return;
        };
        if self.source.path(item).is_some_and(|p| p.starts_with(at)) {
            self.native_video_failed(session.0, DRIVE_GONE.into(), false);
        }
    }

    /// A drive is there, or there again: what's listed from it is read anew, and photos that couldn't be read get another try.
    pub fn a_drive_has_come(&mut self, at: &Path) {
        // An empty folder may have been read where it was.
        self.trees_lose(at);
        self.trees_gain(at);
        self.look_again_on(at);
        self.still_there.lost.again = None;
        // Half a film with the film's name in it, from a copy that the drive has cut off.
        let place = crate::readers::Place::to_list(at);
        self.tree_readers
            .run(place, Default::default(), crate::copying::take_halves_away);
    }

    fn look_again_on(&mut self, drive: &Path) {
        // What couldn't be read of the one on screen, like how long a song is.
        let here = self.displayed_item.filter(|&i| {
            let path = self.source.path(i);
            path.is_some_and(|p| p.starts_with(drive))
        });
        if let Some(item) = here {
            self.details_come_up(item);
        }
        if (self.browse_view().folder).is_some_and(|f| f.starts_with(drive)) {
            self.browse_reads_again();
        }
        self.emit_panels_changed();
    }

    /// `what` can't be played, and `why`. If its file isn't there, that's the reason, and not what the player calls it. A slideshow goes on without a word.
    pub(super) fn say_why_it_wont_play(&mut self, item: usize, what: &'static str, why: &str) {
        if self.slides_move() {
            return;
        }
        let Some(path) = self.viewed_from(item) else {
            return self.show_toast(why);
        };
        let (tell, answer) = std::sync::mpsc::channel();
        self.still_there.wont_play = Some(WontPlay {
            item,
            what,
            why: why.to_string(),
            answer,
            until: self.now + Duration::from_secs(1),
        });
        let place = crate::readers::Place::to_list(path.parent().unwrap_or(&path));
        self.tree_readers.run(place, Default::default(), move || {
            let _ = tell.send(missing(&path));
        });
    }

    /// The card of a photo that can't be shown is up: is its file there at all? One question at a time, however fast they go by.
    pub(super) fn look_for_the_file(&mut self, item: usize) {
        if self.still_there.lost.asking.is_some() {
            self.still_there.lost.asked_again = true;
            return;
        }
        let Some(path) = self.viewed_from(item) else {
            return;
        };
        let root = self.scan_root.clone();
        let (tell, answer) = std::sync::mpsc::channel();
        self.still_there.lost.asking = Some((item, answer));
        let place = crate::readers::Place::to_list(path.parent().unwrap_or(&path));
        self.tree_readers.run(place, Default::default(), move || {
            let missing = missing(&path);
            let others = missing.is_some() && root.is_some_and(|r| r.is_dir());
            let _ = tell.send(Looked { missing, others });
        });
    }

    fn tick_lost(&mut self, now: Instant) -> Option<Instant> {
        const SOON: Duration = Duration::from_millis(50);
        const AGAIN: Duration = Duration::from_secs(2);
        let lost = &mut self.still_there.lost;
        if let Some((item, answer)) = &lost.asking {
            let (item, looked) = match answer.try_recv() {
                Err(TryRecvError::Empty) => return Some(now + SOON),
                Err(TryRecvError::Disconnected) => (*item, None),
                Ok(looked) => (*item, Some(looked)),
            };
            (lost.asking, lost.again) = (None, Some(now + AGAIN));
            let too_early = std::mem::take(&mut lost.asked_again);
            if let Some(looked) = looked {
                self.looked_for(item, looked);
            }
            if let Some(card) = self
                .displayed_item
                .filter(|_| too_early && self.failure_presented())
            {
                self.look_for_the_file(card);
                return Some(now + SOON);
            }
        }
        let some = self.still_there.lost.some;
        let song = self.unread_song();
        let deck = self.content_gen;
        let new = song.filter(|&i| self.still_there.lost.song != Some((deck, i)));
        let card = self.displayed_item.filter(|i| self.failed.contains(i));
        let item = card.or(song).filter(|_| some).or(new)?;
        self.still_there.lost.song = song.map(|i| (deck, i));
        let named = |r: &crate::engine::FailReason| r.isnt_there();
        // Another one than was asked about says what's wrong at once.
        let known = self.failed_reason.get(&item).is_some_and(named);
        let known = known || new.is_none() && song.is_some();
        let again = self.still_there.lost.again.filter(|&t| known && now < t);
        if again.is_none() {
            self.look_for_the_file(item);
        }
        Some(again.unwrap_or(now + SOON))
    }

    fn looked_for(&mut self, item: usize, looked: Looked) {
        let first = !std::mem::replace(&mut self.still_there.lost.some, looked.missing.is_some());
        let Some(reason) = looked.missing else {
            if !first {
                self.try_the_lost_again();
            }
            return;
        };
        if let Some(said) = self
            .failed_reason
            .get_mut(&item)
            .filter(|r| r.text != reason)
        {
            said.text = reason.into();
            // Its picture may be missing while the film itself plays.
            if self.displayed_item == Some(item) && self.video.is_none() {
                let title = self.window_title(item);
                self.effects.push(contract::CoreEffect::SetTitle(title));
                self.emit_panels_changed();
                self.draw();
            }
        }
        if reason != DRIVE_GONE {
            return;
        }
        let folder = self
            .viewed_from(item)
            .and_then(|p| Some(p.parent()?.to_path_buf()));
        if first && folder.is_some() && self.browse_view().folder == folder {
            self.browse_reads_again(); // its rows aren't there, either
        }
        if self.slideshow.on && !looked.others {
            self.slideshow.toggle();
            self.show_toast(&format!("Slideshow stopped. {DRIVE_GONE}"));
        }
    }

    /// The drive is back. What's really broken fails again, and then it's left alone.
    fn try_the_lost_again(&mut self) {
        let failed: Vec<usize> = self
            .failed
            .iter()
            .chain(&self.thumbs.failed)
            .copied()
            .collect();
        failed.into_iter().for_each(|item| self.retry_recover(item));
        if self.unread_song().is_some() {
            // Its picture is made again as after a drag at the window's edge, and it plays on.
            self.invalidate_geometry();
            self.refresh_after_geometry_change();
        }
        if self.video.is_none() {
            self.presented_epoch = None;
        }
        self.request_prefetch();
        self.browse_reads_again();
        self.draw();
    }

    /// The song on screen, if its card says no more than its name because its file wasn't there.
    fn unread_song(&self) -> Option<usize> {
        let card = self.current.as_ref()?.song.as_ref()?;
        self.displayed_item.filter(|_| card.unread)
    }

    /// The file that an item comes from: its own, or its archive.
    fn viewed_from(&self, item: usize) -> Option<PathBuf> {
        let archive = self.archive_on_disk().map(Path::to_path_buf);
        archive.or_else(|| Some(self.source.path(item)?.to_path_buf()))
    }

    /// When to look again. A drive that doesn't answer gets a second, and then what the player says is all there is.
    fn tick_wont_play(&mut self, now: Instant) -> Option<Instant> {
        const AGAIN: Duration = Duration::from_millis(20);
        let asked = self.still_there.wont_play.as_ref()?;
        let reason = match asked.answer.try_recv() {
            Err(TryRecvError::Empty) if now < asked.until => return Some(now + AGAIN),
            answer => answer.ok().flatten(),
        };
        let WontPlay {
            item, what, why, ..
        } = self.still_there.wont_play.take()?;
        // A card that says so already would be in front of the message.
        let card = || self.failure_presented() && self.current_decode_error() == why;
        if Some(item) == self.displayed_item && !self.slides_move() && (reason.is_some() || !card())
        {
            self.show_toast(&reason.map_or(why, |reason| format!("{what}. {reason}")));
        }
        None
    }

    /// The file on screen, or the archive that it's in.
    fn viewed_on_disk(&self) -> Option<PathBuf> {
        let archive = self.archive_on_disk().map(Path::to_path_buf);
        archive.or_else(|| self.viewed_from(self.displayed_item?))
    }

    /// Take in the answer. When to look again, if there's none yet.
    pub(super) fn tick_still_there(&mut self, now: Instant) -> Option<Instant> {
        let wakes = [
            self.tick_wont_play(now),
            self.tick_lost(now),
            self.tick_came_back(now),
            self.tick_archive_news(now),
        ];
        wakes.into_iter().flatten().min()
    }

    fn tick_came_back(&mut self, now: Instant) -> Option<Instant> {
        const AGAIN: Duration = Duration::from_millis(100);
        let (_, answer) = self.still_there.asking.as_ref()?;
        let gone = match answer.try_recv() {
            Err(TryRecvError::Empty) => return Some(now + AGAIN),
            Err(TryRecvError::Disconnected) => None,
            Ok(gone) => Some(gone),
        };
        let (path, _) = self.still_there.asking.take()?;
        // Somebody has gone on meanwhile, or Blaze itself is doing something with files.
        let same = self.viewed_on_disk().as_ref() == Some(&path);
        let gone =
            gone.filter(|_| same && !self.batch_running() && self.pending_delete.is_none())?;
        let known = self.browse.lost_archive.as_ref() == Some(&path);
        if !gone {
            self.still_there.told.take_if(|told| *told == path);
            if known {
                self.browse.lost_archive = None;
                self.emit_panels_changed();
            }
            return None;
        }
        if self.archive_on_disk() == Some(path.as_path()) && !known {
            self.browse.lost_archive = Some(path.clone());
            self.emit_panels_changed();
        }
        // Somebody who has deleted the archive in Browse knows that.
        if !known && self.still_there.told.as_ref() != Some(&path) {
            let name = crate::engine::file_name_of(&path.to_string_lossy());
            let name = crate::browse_picks::short(&name);
            self.show_toast(&format!("{name} isn't in its folder anymore"));
        }
        self.still_there.told = Some(path);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{test_core, FakeArchive};

    fn look(core: &mut AppCore) -> Option<String> {
        core.toast_native = None;
        core.came_to_front();
        let end = Instant::now() + Duration::from_secs(10);
        while core.tick_still_there(core.now).is_some() {
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
        core.toast_native.as_ref().map(|t| t.message.clone())
    }

    fn viewing(names: &[&str]) -> (tempfile::TempDir, Vec<PathBuf>, AppCore) {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<PathBuf> = names
            .iter()
            .map(|n| dir.path().join("trip").join(n))
            .collect();
        std::fs::create_dir(dir.path().join("trip")).unwrap();
        for p in &paths {
            std::fs::write(p, "x").unwrap();
        }
        let mut core = test_core();
        core.native_toast = true;
        let trip = dir.path().join("trip");
        core.rebuild_playlist(
            Arc::new(FsSource::new(paths.clone())),
            trip.clone(),
            Some(trip),
            false,
            0,
        );
        core.displayed_item = Some(0);
        (dir, paths, core)
    }

    #[test]
    fn a_photo_thats_gone_is_told_once_and_stays() {
        let (_dir, paths, mut core) = viewing(&["a.jpg", "b.jpg"]);
        assert_eq!(look(&mut core), None);
        std::fs::remove_file(&paths[0]).unwrap();
        assert_eq!(
            look(&mut core).as_deref(),
            Some("a.jpg isn't in its folder anymore")
        );
        assert_eq!(
            (core.source.len(), core.displayed_item),
            (2, Some(0)),
            "the picture stays"
        );
        assert_eq!(look(&mut core), None, "once");
        // It's put back, and gone again.
        std::fs::write(&paths[0], "x").unwrap();
        assert_eq!(look(&mut core), None);
        std::fs::remove_file(&paths[0]).unwrap();
        assert!(look(&mut core).is_some());
        // Another photo is on screen by the time the drive answers.
        core.came_to_front();
        core.displayed_item = Some(1);
        core.toast_native = None;
        while core.tick_still_there(core.now).is_some() {
            std::thread::yield_now();
        }
        assert!(core.toast_native.is_none());
    }

    /// A drive that has been unplugged says nothing about the file.
    #[test]
    fn a_drive_thats_away_is_no_deleted_photo() {
        let (dir, paths, mut core) = viewing(&["a.jpg"]);
        std::fs::remove_dir_all(dir.path().join("trip")).unwrap();
        assert!(!is_gone(&paths[0]));
        assert_eq!(look(&mut core), None);
    }

    #[test]
    fn an_archive_thats_gone_leaves_the_tree_and_comes_back() {
        let (_dir, paths, mut core) = viewing(&["all.zip"]);
        let deck = FakeArchive {
            names: vec!["1.jpg".into()],
            container: paths[0].clone(),
        };
        core.rebuild_playlist(Arc::new(deck), paths[0].clone(), None, false, 0);
        core.displayed_item = Some(0);
        assert_eq!(look(&mut core), None);
        std::fs::remove_file(&paths[0]).unwrap();
        assert_eq!(
            look(&mut core).as_deref(),
            Some("all.zip isn't in its folder anymore")
        );
        assert_eq!(core.browse.lost_archive.as_ref(), Some(&paths[0]));
        std::fs::write(&paths[0], "x").unwrap();
        assert_eq!(look(&mut core), None);
        assert_eq!(core.browse.lost_archive, None);
        // Deleted in Browse: they know.
        std::fs::remove_file(&paths[0]).unwrap();
        core.browse.lost_archive = Some(paths[0].clone());
        assert_eq!(look(&mut core), None);
        assert_eq!(core.browse.lost_archive.as_ref(), Some(&paths[0]));
    }

    fn film(drive: &Path) -> AppCore {
        let mut core = crate::app_core_impl::test_support::core_with_a_native_video();
        core.source = Arc::new(FsSource::new(vec![drive.join("film.mp4")]));
        core.native_toast = true;
        core
    }

    fn said(core: &mut AppCore) -> Option<String> {
        let end = Instant::now() + Duration::from_secs(10);
        while core.tick_still_there(core.now).is_some() {
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
        core.toast_native.as_ref().map(|t| t.message.clone())
    }

    /// Apple's player goes on as if nothing had happened, with its last picture. So the system's word ends the film.
    #[test]
    fn a_film_ends_with_its_drive_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let drive = dir.path().join("Trips");
        let mut core = film(&drive);
        core.a_drive_has_gone(&dir.path().join("Trip"));
        assert!(core.video.is_some(), "another drive");
        core.a_drive_has_come(&drive);
        assert!(core.video.is_some());
        core.a_drive_has_gone(&drive);
        assert!(core.video.is_none());
        let stops = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::StopVideo { .. });
        assert!(core.effects.iter().any(stops));
        assert_eq!(
            said(&mut core).as_deref(),
            Some("Can't play this video. The drive or folder isn't there anymore.")
        );
    }

    /// What the player says is worth something only while the file is there. Whoever has gone on hears nothing of it.
    #[test]
    fn why_it_wont_play() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = film(dir.path());
        let what = "Can't play this video";
        core.say_why_it_wont_play(0, what, "FFmpeg read: Input/output error");
        assert_eq!(
            said(&mut core).as_deref(),
            Some("Can't play this video. It's no longer there.")
        );
        std::fs::write(dir.path().join("film.mp4"), "x").unwrap();
        core.say_why_it_wont_play(0, what, "No codec for this");
        assert_eq!(said(&mut core).as_deref(), Some("No codec for this"));
        core.toast_native = None;
        core.say_why_it_wont_play(0, what, "No codec for this");
        core.displayed_item = None;
        assert_eq!(said(&mut core), None);
    }

    /// Its card says it already, and the message would be behind it.
    #[test]
    fn nothing_is_said_twice() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = film(dir.path());
        std::fs::write(dir.path().join("film.mp4"), "x").unwrap();
        core.current = None;
        core.failed.insert(0);
        core.failed_reason.insert(0, "No codec for this".into());
        assert!(core.failure_presented());
        assert_eq!(core.current_failure_title(), "Error Playing Video");
        core.say_why_it_wont_play(0, "Can't play this video", "No codec for this");
        assert_eq!(said(&mut core), None);
        core.say_why_it_wont_play(0, "Can't play this video", "Something else");
        assert_eq!(said(&mut core).as_deref(), Some("Something else"));
    }

    /// The card says what's wrong in plain words, and when the drive is back the photos come by themselves, without anybody opening the folder again.
    #[test]
    fn photos_come_back_with_their_drive() {
        let dir = tempfile::tempdir().unwrap();
        let (there, away) = (dir.path().join("Trips"), dir.path().join("away"));
        std::fs::create_dir(&there).unwrap();
        let mut core = test_core();
        let paths: Vec<_> = (0..5).map(|n| there.join(format!("{n}.jpg"))).collect();
        paths.iter().for_each(|p| std::fs::write(p, "x").unwrap());
        core.source = Arc::new(FsSource::new(paths));
        core.playlist = Playlist::new(5, 0).with_cursor(1);
        core.target_item = Some(1);
        std::fs::rename(&there, &away).unwrap();
        let fail = |core: &mut AppCore, item: usize| {
            let e = blaze_decode::DecodeError::Corrupt("read error: os error 2".into());
            core.failed.insert(item);
            core.failed_reason
                .insert(item, crate::engine::fail_reason(&e));
            core.retry.fail(item, true, true);
        };
        (0..5).for_each(|item| fail(&mut core, item));
        core.present_failed(1);
        let title = |core: &AppCore| {
            let titles = core.effects.iter().rev().find_map(|e| match e {
                contract::CoreEffect::SetTitle(title) => Some(title.clone()),
                _ => None,
            });
            titles.unwrap()
        };
        let until = |core: &mut AppCore, so: &dyn Fn(&AppCore) -> bool| {
            let end = Instant::now() + Duration::from_secs(10);
            while !so(core) {
                assert!(Instant::now() < end);
                core.now += Duration::from_millis(50);
                core.tick_still_there(core.now);
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let says = |item: usize| move |core: &AppCore| core.failed_reason[&item].text == DRIVE_GONE;
        until(&mut core, &says(1));
        assert_eq!(title(&core), "1.jpg (2/5)", "no decode error");
        core.present_failed(2);
        until(&mut core, &says(2));
        assert_eq!(core.failed.len(), 5);
        std::fs::rename(&away, &there).unwrap();
        until(&mut core, &|core| core.failed.is_empty());
        assert!(core.failed_reason.is_empty() && !core.target_caught_up());
        // One that's broken, with its file there, is asked about once, and that's it.
        fail(&mut core, 1);
        core.present_failed(1);
        let end = Instant::now() + Duration::from_secs(10);
        while let Some(at) = core.tick_still_there(core.now) {
            assert!(Instant::now() < end, "it stays quiet");
            core.now = at;
            std::thread::yield_now();
        }
        assert!(core.failed.contains(&1));
    }

    /// A film on its way to another folder left the viewer. Its drive goes, so it stays where it is, and the viewer was black, without a word, also when the
    /// drive was back (Fabio, 2026-12-30).
    #[test]
    fn a_film_whose_move_fails_has_a_card() {
        for others in [0, 2] {
            let dir = tempfile::tempdir().unwrap();
            let (there, away) = (dir.path().join("Trips"), dir.path().join("away"));
            std::fs::create_dir(&there).unwrap();
            let names = ["film.mp4", "x.mp4", "y.mp4"];
            let paths: Vec<_> = names[..=others].iter().map(|n| there.join(n)).collect();
            paths.iter().for_each(|p| std::fs::write(p, "x").unwrap());
            let mut core = test_core();
            core.native_toast = true;
            let deck = Arc::new(FsSource::new(paths.clone()));
            core.rebuild_playlist(deck, there.clone(), Some(there.clone()), false, 0);
            let until = |core: &mut AppCore, what: &str, so: &dyn Fn(&AppCore) -> bool| {
                let end = Instant::now() + Duration::from_secs(10);
                while !so(core) {
                    assert!(Instant::now() < end, "{what}, {others} others");
                    core.now += Duration::from_millis(16);
                    core.tick();
                    std::thread::sleep(Duration::from_millis(1));
                }
            };
            until(
                &mut core,
                "it's no film, so it has a card",
                &AppCore::failure_presented,
            );
            core.pending_delete = Some((core.now, 0));
            core.flush_pending_delete();
            assert_eq!(core.source.len(), others);
            std::fs::rename(&there, &away).unwrap();
            core.reinsert_after_restore(0, &paths[0]);
            assert_eq!(core.source.len(), others + 1);
            until(&mut core, "the card", &AppCore::failure_presented);
            let says = |core: &AppCore| {
                let reason = core.failed_reason.get(&0);
                reason.is_some_and(|r| r.text == DRIVE_GONE)
            };
            until(&mut core, "the reason", &says);
            std::fs::rename(&away, &there).unwrap();
            until(&mut core, "another try", &|core: &AppCore| !says(core));
        }
    }

    /// With nothing else to do, the loop sleeps until it's told to wake. The message has to be taken away all the same.
    #[test]
    fn the_message_goes_by_itself() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = film(dir.path());
        core.video = None;
        core.mark_resolved(0);
        core.say_why_it_wont_play(0, "Can't play this video", "broken");
        let end = Instant::now() + Duration::from_secs(10);
        let mut said = false;
        loop {
            assert!(Instant::now() < end);
            core.effects.clear();
            core.tick();
            let up = core.toast_native.is_some();
            if said && !up {
                break;
            }
            said |= up;
            // As a host does it.
            let wake = core.effects.iter().find_map(|e| match e {
                contract::CoreEffect::SetWake(at) => Some(*at),
                _ => None,
            });
            let at = wake.flatten().expect("it sleeps with a message up");
            core.now = at.max(core.now);
            std::thread::yield_now();
        }
    }

    /// A song's card that says only its name gets another try when the file is back, and what plays goes on. One that's there and can't be read is looked at once.
    #[test]
    fn a_song_without_its_facts_gets_another_try() {
        let (dir, paths, mut core) = viewing(&["a.mp3", "b.mp3"]);
        let (there, away) = (dir.path().join("trip"), dir.path().join("away"));
        let unread = |core: &mut AppCore| {
            let img = crate::engine::clear_pixel("MP3");
            let mut meta = crate::engine::meta_for(core.source.as_ref(), 0, &core.root, &img);
            let card = blaze_decode::SongCard {
                unread: true,
                ..Default::default()
            };
            meta.song = Some(card.into());
            core.current = Some(meta);
        };
        let settle = |core: &mut AppCore| {
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                let asks = core.tick_still_there(core.now);
                if core.still_there.lost.asking.is_none() {
                    return asks;
                }
                assert!(Instant::now() < end);
                std::thread::yield_now();
            }
        };
        unread(&mut core);
        let before = core.epoch;
        assert_eq!(settle(&mut core), None, "it's there, so that's that");
        assert_eq!(core.epoch, before);
        // Another one, whose drive goes.
        core.content_gen += 1;
        std::fs::rename(&there, &away).unwrap();
        let again = settle(&mut core).expect("it's looked for again");
        assert_eq!(core.epoch, before);
        assert!(again > core.now + Duration::from_secs(1), "now and then");
        core.now = again;
        std::fs::rename(&away, &there).unwrap();
        assert!(paths[0].exists());
        settle(&mut core);
        assert_ne!(core.epoch, before, "its picture is made again");
    }

    /// Where a film's picture is chosen by itself, as on Windows, a stand-in has its place in the ring when that fails. With the drive back the real one takes that
    /// place, and it's shown like any other: with its facts, and without a loading disc (Armin, 2026-12-30).
    #[test]
    fn a_picture_that_takes_the_place_of_its_stand_in_is_shown() {
        let (dir, _paths, mut core) = viewing(&["film.mp4"]);
        let (there, away) = (dir.path().join("trip"), dir.path().join("away"));
        let fit = blaze_decode::FitBox {
            max_width: 320,
            max_height: 180,
        };
        (core.fit, core.targets, core.target_item) = (Some(fit), vec![0], Some(0));
        core.ring = blaze_core::ResidentRing::new(4);
        // Only what's handed in below comes back. On Windows a worker chooses the film's picture, and this film has none.
        core.results = std::sync::mpsc::channel().1;
        let picture = |core: &mut AppCore, stand_in: bool| {
            let mut img = crate::engine::video_placeholder(crate::video::VideoContainer::Mp4);
            img.is_preview = stand_in;
            let kind = blaze_core::RepKind::Fit;
            core.pending_uploads
                .push(crate::decode_pool::Outcome::synthetic(
                    0,
                    core.epoch,
                    core.content_gen,
                    kind,
                    Ok(img),
                ));
            core.drain_results();
        };
        picture(&mut core, true);
        assert!(core.preview_resident.contains(&0) && core.current.is_some());
        // Its drive goes before the real one is there.
        std::fs::rename(&there, &away).unwrap();
        core.failed.insert(0);
        let why = blaze_decode::DecodeError::Unsupported;
        core.failed_reason
            .insert(0, crate::engine::fail_reason(&why));
        core.present_failed(0);
        assert!(core.failure_presented());
        std::fs::rename(&away, &there).unwrap();
        core.try_the_lost_again();
        assert!(
            !core.target_caught_up(),
            "the disc turns while it's fetched"
        );
        picture(&mut core, false);
        assert!(core.target_caught_up(), "and no longer");
        assert!(core.current.is_some());
        assert_eq!(core.sharpen_now(), None);
    }
}
