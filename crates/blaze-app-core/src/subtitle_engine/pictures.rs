//! The presenter owns one image. The reader can run roughly one second
//! ahead (also in silence), then parks on a bounded channel. Dropping the
//! receiver wakes a blocked send and cancellation interrupts FFmpeg I/O.
use super::MovieBar;
use crate::subtitle::Rect;
use blaze_decode::{video::VideoInput, PictureEvent};
use blaze_hud::subtitle::SubtitleBitmap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{sync_channel, Receiver, TryRecvError},
    Arc,
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Spec {
    pub deck_gen: u64,
    pub stream: usize,
    pub forced_only: bool,
    pub opacity: u8,
}

struct Reader {
    cancel: Arc<AtomicBool>,
    rx: Receiver<PictureEvent>,
}
impl Drop for Reader {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl Reader {
    fn start(input: VideoInput, spec: Spec, ms: u64) -> Self {
        let (tx, rx) = sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let _ = std::thread::Builder::new()
            .name("subtitle-pictures".into())
            .spawn(move || {
                let result = blaze_decode::ff_stream_pictures(
                    &input,
                    spec.stream,
                    ms,
                    spec.forced_only,
                    &stop,
                    |mut event| {
                        if spec.opacity != 255 {
                            if let PictureEvent::Display(d) = &mut event {
                                if let Some(p) = &mut d.picture {
                                    for c in &mut p.rgba {
                                        *c = ((u16::from(*c) * u16::from(spec.opacity) + 127) / 255)
                                            as u8;
                                    }
                                }
                            }
                        }
                        tx.send(event).is_ok()
                    },
                );
                if result.is_err() && !stop.load(Ordering::Relaxed) {
                    let _ = tx.send(PictureEvent::Display(blaze_decode::pgs::Display {
                        at_ms: 0,
                        picture: None,
                    }));
                }
            });
        Self { cancel, rx }
    }
}

pub(super) struct Pictures {
    pub spec: Spec,
    input: VideoInput,
    reader: Option<Reader>,
    restart: Option<Instant>,
    last: Option<u64>,
    /// Earliest time for which the currently presented state is known.
    valid_from: u64,
    next: Option<PictureEvent>,
    normalized: Option<Rect>,
}

impl Pictures {
    pub fn new(input: VideoInput, spec: Spec) -> Self {
        Self {
            spec,
            input,
            reader: None,
            restart: Some(Instant::now()),
            last: None,
            valid_from: 0,
            next: None,
            normalized: None,
        }
    }

    // A paused player only needs to tick while waiting for the current display.
    pub fn working(&self) -> bool {
        self.restart.is_some() || (self.reader.is_some() && self.next.is_none())
    }

    pub fn update(&mut self, t: Duration, bitmap: &mut Option<SubtitleBitmap>) -> bool {
        let ms = t.as_millis() as u64;
        let mut changed = false;
        // A paused frame's PTS and the clock on resume can differ by
        // a frame. A backward correction within this display interval
        // needs neither a clear nor a second network seek.
        if self.last.replace(ms).is_some_and(|last| {
            (ms < last && (ms < self.valid_from || self.restart.is_some()))
                || ms > last.saturating_add(1500)
        }) {
            self.reader = None;
            self.next = None;
            self.normalized = None;
            *bitmap = None;
            // During a fast scrub, wait for a settled target before opening another reader.
            self.restart = Some(Instant::now() + Duration::from_millis(90));
        }
        if self.restart.is_some_and(|at| Instant::now() >= at) {
            self.valid_from = ms;
            self.reader = Some(Reader::start(self.input.clone(), self.spec, ms));
            self.restart = None;
        }
        // Cap work even for a stream containing many coincident changes.
        for _ in 0..16 {
            let Some(r) = self.reader.as_ref() else { break };
            let event = match self.next.take().map(Ok).unwrap_or_else(|| r.rx.try_recv()) {
                Ok(e) => e,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.reader = None;
                    break;
                }
            };
            match event {
                PictureEvent::Through(until) if until <= ms + 500 => continue,
                PictureEvent::Display(d) if d.at_ms <= ms => {
                    changed = true;
                    self.valid_from = d.at_ms;
                    self.normalized = None;
                    *bitmap = d.picture.map(|p| {
                        let (w, h) = (p.canvas_w as f32, p.canvas_h as f32);
                        self.normalized = Some(Rect {
                            x: p.x as f32 / w,
                            y: p.y as f32 / h,
                            w: p.w as f32 / w,
                            h: p.h as f32 / h,
                        });
                        SubtitleBitmap {
                            w: p.w as u32,
                            h: p.h as u32,
                            pad: 0,
                            rgba: p.rgba,
                        }
                    });
                }
                other => {
                    self.next = Some(other);
                    break;
                }
            }
        }
        changed
    }

    /// Always start from the authored bounds, including while paused. Resizing
    /// or revealing the controls needs neither a seek nor a resampled bitmap.
    pub fn placement(
        &self,
        video: Rect,
        viewport: (f32, f32),
        scale: f32,
        bar: Option<MovieBar>,
        picture_scale: f32,
    ) -> Option<Rect> {
        let r = self.normalized?;
        let scale = scale.max(0.01);
        let mut rect = Rect {
            x: (video.x + video.w * r.x) / scale,
            y: (video.y + video.h * r.y) / scale,
            w: video.w * r.w / scale,
            h: video.h * r.h / scale,
        };
        // One image can combine signs and dialogue. Keep such artwork
        // centred in its own bounds. Only lower captions follow the bar.
        let lower = r.y >= 0.5;
        let resize = |rect: &mut Rect, factor: f32| {
            let (w, h) = (rect.w * factor, rect.h * factor);
            rect.x += (rect.w - w) * 0.5;
            rect.y += (rect.h - h) * if lower { 1.0 } else { 0.5 };
            rect.w = w;
            rect.h = h;
        };
        if picture_scale > 1.0 {
            // Grow uniformly within the visible part of the video. A sign near
            // an edge can slide inward, but don't bring a panned-away sign back.
            let left = video.x.max(0.) / scale;
            let top = video.y.max(0.) / scale;
            let right = (video.x + video.w).min(viewport.0) / scale;
            let bottom = video.bottom().min(viewport.1) / scale;
            if rect.x >= right
                || rect.x + rect.w <= left
                || rect.y >= bottom
                || rect.bottom() <= top
            {
                return Some(rect);
            }
            let factor = picture_scale
                .min((right - left) / rect.w)
                .min((bottom - top) / rect.h);
            resize(&mut rect, factor);
            rect.x = rect.x.clamp(left, (right - rect.w).max(left));
            rect.y = rect.y.clamp(top, (bottom - rect.h).max(top));
        } else if picture_scale < 1.0 {
            resize(&mut rect, picture_scale);
        }

        if let Some(bar) = bar {
            let height = viewport.1 / scale;
            let limit = height - bar.inset;
            if lower
                && rect.y < height
                && rect.x < bar.right
                && rect.x + rect.w > bar.left
                && rect.bottom() > limit
            {
                rect.y = (limit - rect.h).max(0.0);
            }
        }
        Some(rect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subtitle_engine::SubtitleEngine;

    fn paused(normalized: Rect) -> SubtitleEngine {
        let spec = Spec {
            deck_gen: 1,
            stream: 9,
            forced_only: false,
            opacity: 255,
        };
        let mut pictures = Pictures::new(VideoInput::Path("test.m2ts".into()), spec);
        pictures.restart = None;
        pictures.normalized = Some(normalized);
        let mut engine = SubtitleEngine::default();
        engine.force_showing_for_test();
        engine.pictures = Some(pictures);
        engine
    }

    const VIDEO: Rect = Rect {
        x: 0.,
        y: 60.,
        w: 1280.,
        h: 720.,
    };
    const BAR: MovieBar = MovieBar {
        left: 80.,
        right: 560.,
        inset: 104.,
    };
    const DIALOGUE: Rect = Rect {
        x: 0.125,
        y: 0.8125,
        w: 0.75,
        h: 0.125,
    };

    #[test]
    fn pgs_lifts_only_while_controls_cover_the_bottom_caption() {
        let mut e = paused(DIALOGUE);
        let tick =
            |e: &mut SubtitleEngine, bar| e.update(Duration::ZERO, (1280., 840.), VIDEO, bar, 2.);
        tick(&mut e, None);
        let authored = e.rect().unwrap();
        let pixels = e.bitmap().unwrap().rgba.as_ptr();
        assert_eq!(authored.bottom(), 367.5);
        assert!(tick(&mut e, Some(BAR)));
        let raised = e.rect().unwrap();
        assert_eq!(raised.bottom(), 420. - BAR.inset);
        assert_eq!(
            (raised.x, raised.w, raised.h),
            (authored.x, authored.w, authored.h)
        );
        assert!(!tick(&mut e, Some(BAR)), "stable while paused");
        assert!(tick(&mut e, None));
        assert_eq!(e.rect(), Some(authored));
        assert_eq!(pixels, e.bitmap().unwrap().rgba.as_ptr());
        assert!(!e.working());
    }

    #[test]
    fn pgs_scales_the_destination_before_checking_for_overlap() {
        let mut e = paused(DIALOGUE);
        let tick =
            |e: &mut SubtitleEngine, bar| e.update(Duration::ZERO, (1280., 840.), VIDEO, bar, 2.);
        tick(&mut e, None);
        let pixels = e.bitmap().unwrap().rgba.as_ptr();
        e.style.picture_scale = 0.75;
        let side = MovieBar {
            left: 0.,
            right: 130.,
            ..BAR
        };
        assert!(tick(&mut e, Some(side)));
        let smaller = Rect {
            x: 140.,
            y: 333.75,
            w: 360.,
            h: 33.75,
        };
        assert_eq!(e.rect(), Some(smaller));
        assert!(!tick(&mut e, None));
        assert!(tick(&mut e, Some(BAR)));
        assert_eq!(e.rect().unwrap().bottom(), 420. - BAR.inset);
        assert!(!tick(&mut e, Some(BAR)));
        assert!(tick(&mut e, None));
        assert_eq!(e.rect(), Some(smaller));
        assert_eq!(pixels, e.bitmap().unwrap().rgba.as_ptr());
        assert!(!e.working());
    }

    #[test]
    fn pgs_grows_at_the_bottom_centre_then_clears_the_bar() {
        let mut e = paused(Rect {
            x: 0.25,
            w: 0.5,
            ..DIALOGUE
        });
        e.style.picture_scale = 1.25;
        let tick =
            |e: &mut SubtitleEngine, bar| e.update(Duration::ZERO, (1280., 840.), VIDEO, bar, 2.);
        tick(&mut e, None);
        let big = e.rect().unwrap();
        assert_eq!((big.w, big.h), (400., 56.25));
        assert_eq!((big.x + big.w / 2., big.bottom()), (320., 367.5));
        assert!(tick(&mut e, Some(BAR)));
        assert_eq!(e.rect().unwrap().bottom(), 420. - BAR.inset);
        assert!(tick(&mut e, None));
        assert_eq!(e.rect(), Some(big));
    }

    #[test]
    fn pgs_enlargement_fits_wide_captions_and_edge_signs_without_distortion() {
        for (cue, expected) in [
            (
                Rect {
                    x: 0.10,
                    w: 0.80,
                    ..DIALOGUE
                },
                Rect {
                    x: 0.,
                    y: 311.25,
                    w: 640.,
                    h: 56.25,
                },
            ),
            (
                Rect {
                    x: 0.75,
                    y: 0.,
                    w: 0.25,
                    h: 0.25,
                },
                Rect {
                    x: 427.2,
                    y: 30.,
                    w: 212.8,
                    h: 119.7,
                },
            ),
            (
                Rect {
                    x: 0.,
                    y: 0.,
                    w: 0.25,
                    h: 1.,
                },
                Rect {
                    x: 0.,
                    y: 30.,
                    w: 160.,
                    h: 360.,
                },
            ),
        ] {
            let mut e = paused(cue);
            e.style.picture_scale = 1.33;
            e.update(Duration::ZERO, (1280., 840.), VIDEO, None, 2.);
            let r = e.rect().unwrap();
            assert!((r.x - expected.x).abs() < 0.001 && (r.y - expected.y).abs() < 0.001);
            assert!((r.w - expected.w).abs() < 0.001 && (r.h - expected.h).abs() < 0.001);
        }
    }

    #[test]
    fn pgs_enlargement_respects_the_visible_width_when_zoomed() {
        let mut e = paused(DIALOGUE);
        e.style.picture_scale = 1.33;
        let zoomed = Rect { x: -160., ..VIDEO };
        e.update(Duration::ZERO, (960., 840.), zoomed, None, 2.);
        let r = e.rect().unwrap();
        assert_eq!((r.x, r.w, r.h), (0., 480., 45.));
    }

    #[test]
    fn pgs_preserves_uncovered_artwork_and_mixed_signs() {
        for (cue, bar, viewport) in [
            (
                DIALOGUE,
                MovieBar {
                    left: 560.,
                    right: 630.,
                    ..BAR
                },
                (1280., 840.),
            ),
            (DIALOGUE, BAR, (1280., 1100.)), // enough letterbox space
            (
                Rect {
                    y: 0.05,
                    ..DIALOGUE
                },
                BAR,
                (1280., 840.),
            ), // top sign
            (
                Rect {
                    y: 0.05,
                    h: 0.9,
                    ..DIALOGUE
                },
                BAR,
                (1280., 840.),
            ), // sign and dialogue
            (DIALOGUE, BAR, (1280., 600.)),  // below a zoomed viewport
        ] {
            let mut e = paused(cue);
            e.update(Duration::ZERO, viewport, VIDEO, None, 2.);
            let authored = e.rect();
            assert!(!e.update(Duration::ZERO, viewport, VIDEO, Some(bar), 2.));
            assert_eq!(e.rect(), authored);
        }
    }
}
