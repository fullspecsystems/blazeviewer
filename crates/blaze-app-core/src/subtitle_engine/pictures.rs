//! The presenter owns one image. The reader can run roughly one second
//! ahead (also in silence), then parks on a bounded channel. Dropping the
//! receiver wakes a blocked send and cancellation interrupts FFmpeg I/O.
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
                let result = blaze_decode::ff_stream_pgs(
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

    pub fn update(
        &mut self,
        t: Duration,
        video: Rect,
        scale: f32,
        bitmap: &mut Option<SubtitleBitmap>,
        rect: &mut Option<Rect>,
    ) -> bool {
        let ms = t.as_millis() as u64;
        let old = *rect;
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
        let scale = scale.max(0.01);
        *rect = self.normalized.map(|r| Rect {
            x: (video.x + video.w * r.x) / scale,
            y: (video.y + video.h * r.y) / scale,
            w: video.w * r.w / scale,
            h: video.h * r.h / scale,
        });
        changed || old != *rect
    }
}
