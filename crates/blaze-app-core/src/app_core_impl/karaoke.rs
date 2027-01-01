//! **Karaoke on screen** — the `AppCore` half of [`crate::karaoke`] (task #418). The song's own clock says which moment is up.

use super::*;
use crate::karaoke::{Karaoke, SIZE};
use crate::song_file::SongFile;

impl AppCore {
    /// Whether what's shown for this song is its karaoke graphics. Known as soon as its picture is there.
    pub(super) fn is_karaoke(&self, item: usize) -> bool {
        let here = self.displayed_item == Some(item);
        let shown = self.current.as_ref().filter(|_| here);
        shown
            .or_else(|| self.meta_cache.get(&item))
            .is_some_and(|m| m.karaoke)
    }

    /// Where an item's picture goes. A song's cover leaves room for its waveform, and a long piece of scene art gets the window's width
    /// (task #173). Everything else has the whole window, and so has karaoke.
    pub(super) fn room_for(&self, item: usize) -> Option<blaze_render::Room> {
        let song = self.item_is_audio(item) && !self.is_karaoke(item);
        song.then(|| self.song_room())
            .or_else(|| self.long_art_room(item))
    }

    pub(super) fn open_karaoke(&self, item: usize) -> Karaoke {
        if !self.is_karaoke(item) {
            return Karaoke::default();
        }
        let source = self.source.clone();
        Karaoke::open(move || crate::karaoke::read(SongFile::new(source.as_ref(), item), None))
    }

    /// Draw the moment that's heard, when it's another picture. In between nobody is woken.
    pub(super) fn tick_karaoke(&mut self, now: Instant) -> Option<Instant> {
        let item = self.displayed_item.filter(|&i| self.is_karaoke(i))?;
        // The still picture was put up again, as after a change of the window's size.
        let shown = self.last_present;
        let a = self.audio_play.as_mut().filter(|a| a.item == item)?;
        if a.parked {
            return None;
        }
        let at = a.place_now(now);
        let again = a.karaoke_over != shown;
        a.karaoke_over = shown;
        let picture = a.karaoke.follow(at, again);
        let speed = a.pace();
        let next = a.karaoke.next_change(at).filter(|_| speed > 0.0);
        let next = next.map(|n| now + n.div_f32(speed).max(self.frame_interval));
        let opening = a.karaoke.is_opening().then(|| now + self.frame_interval);
        // Somebody looks at a picture that may be damaged. It's looked at now and then whether the better one is there.
        let better = a.karaoke.may_get_better() && speed > 0.0;
        let better = better.then(|| now + Duration::from_millis(250));
        if let Some(rgba) = picture {
            let srgb = render_color(&blaze_decode::ColorTransform::srgb());
            if let Some(r) = self.renderer.as_mut() {
                r.set_image(&rgba, SIZE.0, SIZE.1, srgb, false, 1.0);
            }
            self.draw();
        }
        [next, opening, better].into_iter().flatten().min()
    }
}

#[cfg(test)]
#[path = "karaoke_tests.rs"]
pub(super) mod tests;
