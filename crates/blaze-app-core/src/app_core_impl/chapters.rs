//! Chapter navigation is scoped to the displayed movie or song. All players use
//! the same marks, boundary rules and selection checks.
use super::*;
use blaze_decode::chapters::{self, Chapter};

fn destination(marks: &[Chapter], at: Duration, forward: bool) -> Option<usize> {
    let next = marks.partition_point(|m| m.start <= at);
    if forward {
        return (next < marks.len()).then_some(next);
    }
    let current = next.checked_sub(1)?;
    if at - marks[current].start >= Duration::from_secs(3) {
        Some(current)
    } else {
        current.checked_sub(1)
    }
}

/// Line up the titles in the native menus. Figure spaces pad the chapter
/// numbers to the width of the largest one. Every row uses the same clock.
fn menu_label(marks: &[Chapter], row: usize) -> String {
    let Some(mark) = marks.get(row) else {
        return String::new();
    };
    let number = row + 1;
    let digits = marks.len().ilog10() as usize + 1;
    let last = marks[marks.len() - 1].start.as_secs();
    let secs = mark.start.as_secs();
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let mut label = format!("{number:\u{2007}>digits$}   ");
    use std::fmt::Write;
    if last >= 3600 {
        let width = (last / 3600).ilog10() as usize + 1;
        let _ = write!(label, "{h:0width$}:{m:02}:{s:02}");
    } else {
        let width = if last >= 600 { 2 } else { 1 };
        let _ = write!(label, "{m:0width$}:{s:02}");
    }
    if !mark.title.is_empty() {
        label.push_str("   ");
        label.push_str(&mark.title);
    }
    label
}

impl AppCore {
    /// What's known about the song on screen (task #179), once it has been read.
    fn song_here(&self) -> Option<&crate::track_details::Track> {
        let item = self.displayed_item.filter(|&i| self.item_is_audio(i))?;
        self.exif_cache.get(&item)?.track.as_ref()
    }

    /// Its length, from the player if there's one.
    pub(super) fn song_length(&self) -> Option<Duration> {
        let playing = self.audio_bar().and_then(|a| a.length);
        playing.or_else(|| self.unplayed_length())
    }

    /// What counting it says, unless that's only the rounding of what the file says (as while it plays).
    pub(super) fn unplayed_length(&self) -> Option<Duration> {
        let said = self.song_here().and_then(|s| s.facts.as_ref()?.duration);
        crate::track_details::shown_length(said, self.counted_length())
    }

    /// One wake per settled poster. A track picker, Details or Play can
    /// already have requested this same catalog. Give explicit work priority.
    pub(super) fn poster_chapter_wake(&mut self, now: Instant) -> Option<Instant> {
        let item = self.poster_probe?;
        if self.displayed_item != Some(item)
            || self.video.is_some()
            || self.exif_cache.contains_key(&item)
        {
            self.poster_probe = None;
            return None;
        }
        if !self.target_caught_up() || self.details_probe.is_some() {
            return None;
        }
        let due = self.last_present? + Duration::from_millis(500);
        if now < due {
            return Some(due);
        }
        self.poster_probe = None;
        // Check again after the dwell. A deck rebuild can reuse an index.
        let film = self.item_is_video(item) && self.source.media_path(item).is_some();
        if film || self.item_is_audio(item) {
            self.ensure_exif_cached(item);
        }
        None
    }

    fn poster_catalog(&self) -> Option<&blaze_decode::MediaTrackCatalog> {
        if self.video.is_some() || !self.target_caught_up() {
            return None;
        }
        self.exif_cache.get(&self.displayed_item?)?.media.as_ref()
    }

    /// Keep the poster menu distinct from a live session, even when the two
    /// counters coincide. Catalog generations are unique across deck rebuilds.
    pub fn chapter_menu_id(&self) -> u64 {
        if let Some(playing) = self.audio_bar() {
            return playing.session.0;
        }
        if let Some(song) = self.song_here() {
            return (1 << 63) | song.generation;
        }
        self.poster_catalog().map_or_else(
            || self.video_controls_session_id(),
            |catalog| (1 << 63) | catalog.generation,
        )
    }

    pub fn chapters_loading(&self) -> bool {
        self.displayed_item.is_some_and(|i| {
            self.poster_probe == Some(i)
                || self
                    .details_probe
                    .as_ref()
                    .is_some_and(|p| p.item == i && !blaze_decode::pdf::is_pdf(&p.identity))
        })
    }

    pub fn chapter_menu_label(&self, row: usize) -> String {
        menu_label(self.video_chapters(), row)
    }

    pub fn set_native_chapters(&mut self, id: u64, mut marks: Vec<Chapter>) {
        let Some(proxy) = self
            .video
            .as_mut()
            .and_then(ActiveVideoBackend::as_native_mut)
        else {
            return;
        };
        if proxy.session_id.0 != id || Some(proxy.item) != self.displayed_item {
            return;
        }
        chapters::normalize(&mut marks, proxy.duration());
        proxy.chapters = marks;
    }

    /// A borrowed slice, also used by the playback bar on each draw.
    pub fn video_chapters(&self) -> &[Chapter] {
        if let Some(song) = self.song_here() {
            let marks = &song.chapters[..];
            let known = song.facts.as_ref().is_some_and(|f| !f.estimated);
            return match self.song_length().filter(|_| known) {
                Some(d) => &marks[..marks.partition_point(|c| c.start < d)],
                None => marks,
            };
        }
        let Some(video) = self.displayed_movie() else {
            return self.poster_catalog().map_or(&[], |c| c.chapters.as_ref());
        };
        let marks = match video.as_native() {
            Some(proxy) if !proxy.chapters.is_empty() => &proxy.chapters[..],
            _ => self
                .exif_cache
                .get(&video.item())
                .and_then(|e| e.media.as_ref())
                .map_or(&[][..], |c| c.chapters.as_ref()),
        };
        match self.timeline_duration(video.item(), video.duration()) {
            Some(d) => &marks[..marks.partition_point(|c| c.start < d)],
            None => &[],
        }
    }

    /// Cheap retained overlay snapshot for the winit player. Titles are never
    /// copied on a frame or scrub.
    pub fn session_chapters(&self) -> Option<(Arc<[Chapter]>, Duration)> {
        if let Some(song) = self.song_here().filter(|_| self.audio_bar().is_some()) {
            let marks = (!self.video_chapters().is_empty()).then(|| Arc::clone(&song.chapters));
            return marks.zip(self.song_length());
        }
        let player = self.video.as_ref()?.as_session()?;
        if self.video_chapters().is_empty() {
            return None;
        }
        let catalog = self.exif_cache.get(&player.item)?.media.as_ref()?;
        Some((
            Arc::clone(&catalog.chapters),
            self.timeline_duration(player.item, player.session.duration)?,
        ))
    }

    /// Active chapter follows the landed clock, including while a seek is pending.
    pub fn current_chapter(&self) -> Option<usize> {
        if let Some(a) = self.audio_here() {
            return chapters::at(self.video_chapters(), a.session.position());
        }
        let at = match self.video.as_ref()? {
            ActiveVideoBackend::Native(proxy) => proxy.position()?,
            ActiveVideoBackend::Session(v) => {
                v.part.map_or(Duration::ZERO, |p| p.start) + v.session.position(self.now)
            }
        };
        chapters::at(self.video_chapters(), at)
    }

    /// The chapter, or the track of an album in one file, where the song on screen is playing. It
    /// follows the knob while that's dragged, so one sees where it would land.
    pub fn playing_chapter(&self) -> Option<usize> {
        chapters::at(self.video_chapters(), self.audio_bar()?.position)
    }

    /// Its place among them and its title, for under the waveform: "3 of 9". `None` if it has no title.
    pub fn playing_title(&self) -> Option<(String, &str)> {
        let marks = self.video_chapters();
        let row = self.playing_chapter().filter(|_| marks.len() > 1)?;
        let title = marks[row].title.as_str();
        (!title.is_empty()).then(|| (format!("{} of {}", row + 1, marks.len()), title))
    }

    /// Repeated commands advance from the last request even before the player lands.
    pub fn chapter_destination(&self, forward: bool) -> Option<usize> {
        if self.audio_bar().is_some() {
            let at = self.audio_here()?.session.position();
            return destination(self.video_chapters(), at, forward);
        }
        let video = self.video.as_ref()?;
        let at = video
            .as_native()
            .and_then(|p| p.chapter_target)
            .or_else(|| video.position(self.now))
            .unwrap_or_default();
        destination(self.video_chapters(), at, forward)
    }

    pub(super) fn step_chapter(&mut self, forward: bool) {
        if let Some(row) = self.chapter_destination(forward) {
            let song = self.audio_bar().map(|a| a.session.0);
            let session = song.unwrap_or_else(|| self.video_controls_session_id());
            self.jump_chapter(session, row);
        }
    }

    pub fn jump_chapter(&mut self, session: u64, row: usize) {
        if session == 0 || session != self.chapter_menu_id() {
            return;
        }
        let Some(position) = self.video_chapters().get(row).map(|m| m.start) else {
            return;
        };
        self.go_to_time(position);
    }

    /// Whose chapters Details lists right now. Whoever shows that list keeps this with it: by the time somebody clicks in
    /// it, another song can be on screen.
    pub fn listed_item(&self) -> Option<(u64, usize)> {
        self.displayed_item.map(|item| (self.details_gen, item))
    }

    /// The time of a chapter in Details was clicked (task #341).
    pub fn go_to_listed_chapter(&mut self, list: (u64, usize), row: usize) {
        if self.listed_item() != Some(list) {
            return;
        }
        let chapter = self.song_here().and_then(|s| s.chapters.get(row));
        if let Some(at) = chapter.map(|c| c.start) {
            self.go_to_time(at);
        }
    }

    /// Go to a place in the film or the recording on screen, and start there if it doesn't play yet.
    pub(super) fn go_to_time(&mut self, position: Duration) {
        if let Some(item) = self.displayed_item.filter(|&i| self.item_is_audio(i)) {
            self.audio_go_to(item, position);
        } else if self.video.is_none() {
            let Some(item) = self.displayed_video_item() else {
                return;
            };
            // The explicit choice supersedes any remembered position. Pass it
            // through the existing seek-before-reveal path, including fallback
            // players and archive reads which complete asynchronously.
            if position.is_zero() {
                self.forget_place(item);
            } else {
                self.keep_place(item, position);
            }
            self.start_video_session(item);
        } else if let Some(proxy) = self
            .video
            .as_mut()
            .and_then(ActiveVideoBackend::as_native_mut)
        {
            let generation = proxy.begin_seek();
            proxy.chapter_target = Some(position);
            self.effects.push(contract::CoreEffect::SeekVideoTo {
                session_id: proxy.session_id,
                generation,
                position,
            });
        } else {
            self.seek_session_to(position, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{photos_named, seed_details, test_core};

    fn poster() -> AppCore {
        let mut core = test_core();
        core.source = photos_named(&["movie.mp4", "other.mp4", "photo.jpg"]);
        core.target_item = Some(0);
        core.mark_resolved(0);
        core.last_present = Some(core.now);
        core
    }

    #[test]
    fn poster_chapters_wait_for_the_displayed_file_and_reuse_one_probe() {
        let mut core = poster();
        let now = core.now;
        // Windows refreshes Audio before the user ever opens the submenu.
        assert!(core.audio_menu_rows().is_empty());
        core.tick();
        assert_eq!(
            core.poster_chapter_wake(now),
            Some(now + Duration::from_millis(500))
        );
        assert!(core.chapters_loading());
        assert!(core.details_probe.is_none());
        core.now = now + Duration::from_millis(300);
        core.tick();
        assert!(core.details_probe.is_none());
        core.target_item = Some(1);
        core.mark_resolved(1);
        core.last_present = Some(core.now);
        core.now = now + Duration::from_millis(550);
        core.tick();
        assert!(
            core.details_probe.is_none(),
            "new poster gets its own delay"
        );
        core.now = now + Duration::from_millis(900);
        core.tick();
        assert_eq!(core.details_probe.as_ref().map(|p| p.item), Some(1));
        assert_eq!(core.catalog_seq, 1);
        assert!(!core.video_showing());
        assert_eq!(core.media_session_id(), 0);
        core.now += Duration::from_secs(1);
        core.tick();
        assert_eq!(core.catalog_seq, 1);
    }

    #[test]
    fn moving_on_to_a_photo_cancels_the_poster_dwell() {
        let mut core = poster();
        core.tick();
        core.target_item = Some(2);
        core.mark_resolved(2);
        core.now += Duration::from_secs(1);
        core.tick();
        assert!(!core.chapters_loading());
        assert!(core.exif_cache.is_empty());
        assert_eq!(core.catalog_seq, 0);
        assert_eq!(core.chapter_menu_id(), 0);
    }

    #[test]
    fn poster_chapters_are_visible_before_playback_and_scoped_to_the_movie() {
        let mut core = poster();
        for item in [0, 1] {
            let mut catalog = blaze_decode::MediaTrackCatalog::new(
                item as u64 + 1,
                blaze_decode::MediaBackend::FFmpeg,
                blaze_decode::TrackSet::complete(vec![]),
                blaze_decode::TrackSet::complete(vec![]),
            );
            catalog.chapters = [0, 6, 12]
                .map(|s| Chapter::new(Duration::from_secs(s), "Arrival"))
                .into();
            seed_details(&mut core, item, Some(catalog), Some(false));
        }
        assert_eq!(core.chapter_menu_label(2), "3   0:12   Arrival");
        assert_eq!(core.current_chapter(), None);
        assert_eq!(core.chapter_destination(true), None);
        assert_eq!(core.video_controls_session_id(), 0);
        assert_eq!(core.media_session_id(), 0);
        let old = core.chapter_menu_id();
        assert_ne!(old, 0);
        core.target_item = Some(1);
        assert!(core.video_chapters().is_empty());
        core.mark_resolved(1);
        let id = core.chapter_menu_id();
        assert_ne!(old, id);
        core.jump_chapter(old, 2);
        core.jump_chapter(id, 3);
        assert!(core.video.is_none());
        #[cfg(target_os = "macos")]
        {
            core.keep_place(1, Duration::from_secs(37));
            core.jump_chapter(id, 2);
            assert!(core.effects.iter().any(|effect| matches!(effect,
                contract::CoreEffect::PlayVideo {start_secs, ..} if *start_secs == 12.0)));
            assert_ne!(core.chapter_menu_id(), id);
        }
    }

    #[test]
    fn menu_places_consistent_numbers_and_times_before_chapter_titles() {
        let mut marks = [0, 6, 12, 18]
            .map(|s| Chapter::new(Duration::from_secs(s), "Opening"))
            .to_vec();
        assert_eq!(menu_label(&marks, 0), "1   0:00   Opening");
        marks.resize(10, Chapter::new(Duration::from_secs(3723), "Finale"));
        assert_eq!(menu_label(&marks, 0), "\u{2007}1   0:00:00   Opening");
        assert_eq!(menu_label(&marks, 9), "10   1:02:03   Finale");
        assert_eq!(menu_label(&marks, 10), "");
        marks.resize(100, Chapter::new(Duration::from_secs(3723), "Finale"));
        assert_eq!(
            menu_label(&marks, 0),
            "\u{2007}\u{2007}1   0:00:00   Opening"
        );
        assert_eq!(menu_label(&marks, 9), "\u{2007}10   1:02:03   Finale");
        assert_eq!(menu_label(&marks, 99), "100   1:02:03   Finale");
        let unnamed = [0, 600].map(|s| Chapter::new(Duration::from_secs(s), ""));
        assert_eq!(menu_label(&unnamed, 0), "1   00:00");
    }

    #[test]
    fn chapter_boundaries_never_move_between_files_or_invent_an_intro() {
        let s = Duration::from_secs;
        let marks = [5, 10, 20].map(|t| Chapter::new(s(t), ""));
        for (t, prev, next) in [
            (0, None, Some(0)),
            (5, None, Some(1)),
            (8, Some(0), Some(1)),
            (10, Some(0), Some(2)),
            (12, Some(0), Some(2)),
            (13, Some(1), Some(2)),
            (20, Some(1), None),
            (25, Some(2), None),
        ] {
            assert_eq!(destination(&marks, s(t), false), prev);
            assert_eq!(destination(&marks, s(t), true), next);
        }
    }
}
