//! **A chapter's picture on screen** — the `AppCore` half of [`crate::chapter_art`] (task #179).

use super::*;
use crate::chapter_art::Place;

/// How often to look whether it's there.
const LOOK: Duration = Duration::from_millis(8);

impl AppCore {
    /// The picture that belongs on screen, if there's one for what's being played.
    fn chapter_picture(&self) -> Option<Place> {
        let song = self.audio_here()?;
        let (item, at) = (song.item, song.session.position());
        self.audio_bar()?;
        let track = self.exif_cache.get(&item)?.track.as_ref()?;
        let start = track.pictured.iter().rev().find(|p| p.contains(&at))?.start;
        // As for a cover: all the pixels when it's shown larger than it fits.
        let fits = self.view.mode == ScaleMode::Fit && self.view.zoom <= 1.0;
        Some(Place {
            song: (self.content_gen, item),
            start,
            fit: self.fit.filter(|_| fits).map(crate::engine::song_fit),
        })
    }

    /// Put it up when its chapter comes, and the cover back when it's over.
    pub(super) fn tick_chapter_art(&mut self, now: Instant) -> Option<Instant> {
        if self.audio_play.is_none() && self.chapter_art.up().is_none() {
            return None;
        }
        let Some(item) = self.displayed_item.filter(|&i| self.target_item == Some(i)) else {
            return None; // somebody's leaving
        };
        let want = self.chapter_picture();
        if let Some(image) = self.chapter_art.take(want) {
            if let Some(r) = self.renderer.as_mut() {
                r.set_image(
                    &image.pixels,
                    image.width,
                    image.height,
                    render_color(&image.color),
                    image.format == blaze_decode::PixelFormat::Rgba16F,
                    image.peak,
                );
            }
            self.mark_resolved(item);
            self.emit_panels_changed();
            self.draw();
        }
        match want {
            Some(place) => {
                self.chapter_art.ask(place, self.source.clone());
                // It isn't in the ring, so a new window size leaves nothing to land.
                if self.chapter_art.is_up(item) && self.presented_epoch != Some(self.epoch) {
                    self.mark_resolved(item);
                }
            }
            None if self.chapter_art.is_up(item) => {
                self.chapter_art.gone();
                self.reland_current_still();
                self.emit_panels_changed();
            }
            None => {}
        }
        self.chapter_art.is_coming().then(|| now + LOOK)
    }
}

#[cfg(all(test, feature = "ffprobe"))]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;
    use crate::song_file::SongFile;
    use crate::video::{AudioClockSample, AudioClockState};

    fn frame(id: &str, body: &[u8]) -> Vec<u8> {
        let len = (body.len() as u32).to_be_bytes();
        [id.as_bytes(), &len, &[0, 0], body].concat()
    }

    /// Chapters at 0, 10 and 20 seconds. The second one has a picture of 8 by 4.
    fn podcast(path: &Path) {
        let mut png = std::io::Cursor::new(Vec::new());
        let picture = image::RgbaImage::from_pixel(8, 4, image::Rgba([200, 30, 30, 255]));
        picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let art = [&b"\0image/png\0\x03\0"[..], png.get_ref()].concat();
        let chapter = |n: u8, art: &[u8]| {
            let at = |s: u32| (s * 10_000).to_be_bytes();
            let (start, end) = (at(n.into()), at(u32::from(n) + 1));
            frame(
                "CHAP",
                &[&[b'a' + n, 0], &start[..], &end, &[0xFF; 8], art].concat(),
            )
        };
        let body = [
            chapter(0, &[]),
            chapter(1, &frame("APIC", &art)),
            chapter(2, &[]),
        ]
        .concat();
        let n = body.len() + 100;
        let size = [(n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127];
        let file = [&b"ID3\x03\0\0\0"[..], &size, &body, &[0; 100], &[0; 4000]].concat();
        std::fs::write(path, file).unwrap();
    }

    #[test]
    fn a_chapters_picture_replaces_the_cover_while_it_plays() {
        let _on = crate::audio::force(true);
        let dir = tempfile::tempdir().unwrap();
        let song = dir.path().join("podcast.mp3");
        podcast(&song);
        let mut core = test_core();
        core.source = Arc::new(blaze_source::FsSource::new(vec![song]));
        core.fit = Some(FitBox {
            max_width: 1600,
            max_height: 1000,
        });
        core.target_item = Some(0);
        core.mark_resolved(0);
        let details = crate::media_details::probe_job(core.source.as_ref(), 0, 1);
        core.exif_cache.insert(0, details);
        assert_eq!(core.video_chapters().len(), 3);

        // It has no cover, so its first picture stands in for one.
        let song = SongFile::new(core.source.as_ref(), 0);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let shown = crate::track_picture::on_screen(song, "MP3", None, &cancel).unwrap();
        assert_eq!((shown.width, shown.height), (8, 4));

        core.audio_play_pause(0);
        let id = core.audio_bar().unwrap().session;
        let play = |core: &mut AppCore, at: u64| {
            core.video_audio_clock(AudioClockSample {
                session_id: id,
                state: AudioClockState::Playing,
                position: Duration::from_secs(at),
                sampled_at_monotonic: Duration::ZERO,
                output_latency: None,
                speed: None,
            });
            let now = core.now;
            for _ in 0..500 {
                if core.tick_chapter_art(now).is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            core.chapter_art.is_up(0)
        };
        assert!(!play(&mut core, 0), "the first chapter has none");
        assert!(play(&mut core, 12), "the second one does");
        assert!(!core.may_present_still(0), "nothing puts the cover over it");
        assert!(play(&mut core, 13));
        // Another window size.
        core.epoch += 1;
        play(&mut core, 14);
        assert!(core.target_caught_up());
        assert!(!play(&mut core, 21), "the cover is back for the third");
        assert!(core.may_present_still(0));

        assert!(play(&mut core, 12));
        core.stop_audio();
        let now = core.now;
        core.tick_chapter_art(now);
        assert!(!core.chapter_art.is_up(0), "and when it's stopped");
    }
}
