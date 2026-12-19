//! Chapter navigation is scoped to the playing movie. All three players use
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
        let Some(video) = self.displayed_video() else {
            return &[];
        };
        let marks = match video.as_native() {
            Some(proxy) if !proxy.chapters.is_empty() => &proxy.chapters[..],
            _ => self
                .exif_cache
                .get(&video.item())
                .and_then(|e| e.media.as_ref())
                .map_or(&[][..], |c| c.chapters.as_ref()),
        };
        match video.duration() {
            Some(d) => &marks[..marks.partition_point(|c| c.start < d)],
            None => &[],
        }
    }

    /// Cheap retained overlay snapshot for the winit player. Titles are never
    /// copied on a frame or scrub.
    pub fn session_chapters(&self) -> Option<(Arc<[Chapter]>, Duration)> {
        let player = self.video.as_ref()?.as_session()?;
        if self.video_chapters().is_empty() {
            return None;
        }
        let catalog = self.exif_cache.get(&player.item)?.media.as_ref()?;
        Some((Arc::clone(&catalog.chapters), player.session.duration?))
    }

    /// Active chapter follows the landed clock, including while a seek is pending.
    pub fn current_chapter(&self) -> Option<usize> {
        let at = match self.video.as_ref()? {
            ActiveVideoBackend::Native(proxy) => proxy.position()?,
            ActiveVideoBackend::Session(v) => v.session.position(self.now),
        };
        chapters::at(self.video_chapters(), at)
    }

    /// Repeated commands advance from the last request even before the player lands.
    pub fn chapter_destination(&self, forward: bool) -> Option<usize> {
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
            self.jump_chapter(self.video_controls_session_id(), row);
        }
    }

    pub fn jump_chapter(&mut self, session: u64, row: usize) {
        if session == 0 || session != self.video_controls_session_id() {
            return;
        }
        let Some(position) = self.video_chapters().get(row).map(|m| m.start) else {
            return;
        };
        if let Some(proxy) = self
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
            self.seek_session_to(position);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
