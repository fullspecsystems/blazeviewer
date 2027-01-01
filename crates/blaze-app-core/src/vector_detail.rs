//! **Sharp zoom for vector pictures** (task #169.5) — the subsystem: what part of a zoomed SVG
//! or DXF to redraw, and the worker that redraws it. The `AppCore` half is
//! `app_core_impl/vector_detail.rs` (two-halves rule).
//!
//! A vector picture is decoded once at the display fit, like any image, so zooming past that
//! magnifies its pixels. Once the view has held still for [`SETTLE`], the core asks for the
//! part on screen (plus a [`MARGIN`], so a small pan stays sharp) drawn at screen resolution,
//! and the renderer lays it over the picture in the picture's own coordinates. Zooming on
//! shows the last redraw magnified until the next one lands; navigating away drops it.

use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use blaze_decode::{DecodedImage, VectorPicture, MAX_REGION_PIXELS};
use blaze_render::{Insets, ViewTransform};
use blaze_source::ItemSource;

/// How long the view must hold still before a redraw is asked for: past a pinch or a scroll
/// burst, short enough that it reads as the picture sharpening on its own.
pub const SETTLE: Duration = Duration::from_millis(120);

/// The poll while a redraw is being made.
pub const POLL: Duration = Duration::from_millis(8);

/// Redraw only when the picture is magnified past this many screen pixels per pixel of it;
/// below it the decoded picture is already sharp.
pub const MIN_MAGNIFY: f32 = 1.15;

/// Drawn beyond each screen edge, as a fraction of the screen, so a small pan stays sharp.
pub const MARGIN: f32 = 0.1;

/// The same above and below a long piece of scene art, which is read by scrolling (task #173):
/// a Page key's step is still sharp when it lands. With the window itself that's two and a half
/// of it, which fits [`MAX_SIDE`] on a 5K screen.
pub const MARGIN_ALONG: f32 = 0.75;

/// The longest side of a redraw: within every GPU's texture limit (8192 is the common floor),
/// so the renderer never has to shrink it. A 7680-wide screen plus its margin needs a touch
/// more, and gets a redraw a few percent short of screen resolution.
pub const MAX_SIDE: f32 = 8192.0;

/// A part of the picture (`uv`, in its own unrotated UV space) and the pixel size to draw it
/// at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    pub uv: [f32; 4],
    pub out: (u32, u32),
}

/// The region to redraw for `view` of a picture decoded at `base` pixels, laid out on a
/// `screen` (the content area, px) with `insets` around it, where the picture goes on under a
/// translucent bar. `None` when the picture isn't magnified enough to need one, or shows none
/// of itself.
pub fn wanted(
    view: &ViewTransform,
    base: (u32, u32),
    screen: (u32, u32),
    insets: Insets,
) -> Option<Region> {
    wanted_with(view, base, screen, insets, [MARGIN; 2])
}

/// [`wanted`] with other margins beside and above the screen: `[sideways, up and down]`.
pub fn wanted_with(
    view: &ViewTransform,
    base: (u32, u32),
    screen: (u32, u32),
    insets: Insets,
    margin: [f32; 2],
) -> Option<Region> {
    if base.0 == 0 || base.1 == 0 || screen.0 == 0 || screen.1 == 0 {
        return None;
    }
    let p = view.placement(base.0, base.1, screen.0, screen.1);
    let across = if view.rotation.swaps_axes() {
        base.1
    } else {
        base.0
    };
    let magnify = p.w / across as f32;
    if magnify.is_nan() || magnify < MIN_MAGNIFY {
        return None;
    }
    let around = [insets.left, insets.top, insets.right, insets.bottom].map(|px| px as f32);
    let sw = screen.0 as f32 + around[0] + around[2];
    let sh = screen.1 as f32 + around[1] + around[3];
    let rect = [
        -around[0] - sw * margin[0],
        -around[1] - sh * margin[1],
        screen.0 as f32 + around[2] + sw * margin[0],
        screen.1 as f32 + around[3] + sh * margin[1],
    ];
    let uv = view.uv_of_screen_rect(base.0, base.1, screen.0, screen.1, rect)?;
    let mut w = (uv[2] - uv[0]) * base.0 as f32 * magnify;
    let mut h = (uv[3] - uv[1]) * base.1 as f32 * magnify;
    let cap = MAX_REGION_PIXELS as f32;
    if w * h > cap {
        let k = (cap / (w * h)).sqrt();
        w *= k;
        h *= k;
    }
    let longest = w.max(h);
    if longest > MAX_SIDE {
        w *= MAX_SIDE / longest;
        h *= MAX_SIDE / longest;
    }
    Some(Region {
        uv,
        out: (w.floor().max(1.0) as u32, h.floor().max(1.0) as u32),
    })
}

/// Which picture a redraw is of: the worker keeps the last one parsed while this holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureKey {
    pub item: usize,
    pub content_gen: u64,
    pub name: String,
}

/// One redraw to make.
pub struct Request {
    pub gen: u64,
    pub source: Arc<dyn ItemSource>,
    pub key: PictureKey,
    /// The picture's decoded size, which `region.uv` is measured against.
    pub base: (u32, u32),
    pub region: Region,
}

/// A finished redraw.
pub struct Done {
    pub gen: u64,
    pub item: usize,
    pub base: (u32, u32),
    pub region: Region,
    pub result: Result<DecodedImage, String>,
    /// Parse (when the picture wasn't kept) plus draw.
    pub took: Duration,
}

/// Handle to the redraw thread. Dropping it ends the thread and frees the picture it keeps.
pub struct Worker {
    jobs: Sender<Request>,
    done: Receiver<Done>,
}

impl Worker {
    pub fn new() -> Worker {
        let (jobs, job_rx) = std::sync::mpsc::channel::<Request>();
        let (done_tx, done) = std::sync::mpsc::channel::<Done>();
        std::thread::Builder::new()
            .name("blaze-vector-detail".into())
            .spawn(move || worker_loop(&job_rx, &done_tx))
            .expect("spawn the vector redraw worker");
        Worker { jobs, done }
    }

    /// Queue a redraw; anything still queued is skipped for it (latest wins). `false` if the
    /// worker is gone.
    pub fn submit(&self, req: Request) -> bool {
        self.jobs.send(req).is_ok()
    }

    /// Finished redraws since the last drain; `None` once the thread is gone.
    pub fn drain(&self) -> Option<Vec<Done>> {
        let mut out = Vec::new();
        loop {
            match self.done.try_recv() {
                Ok(d) => out.push(d),
                Err(std::sync::mpsc::TryRecvError::Empty) => return Some(out),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return None,
            }
        }
    }
}

impl Default for Worker {
    fn default() -> Self {
        Self::new()
    }
}

fn worker_loop(jobs: &Receiver<Request>, done: &Sender<Done>) {
    // The last picture parsed, RAM-only: zooming on the same drawing never re-reads it.
    let mut kept: Option<(PictureKey, VectorPicture)> = None;
    while let Ok(mut req) = jobs.recv() {
        while let Ok(newer) = jobs.try_recv() {
            req = newer;
        }
        let started = Instant::now();
        let result = (|| {
            if kept.as_ref().map(|k| &k.0) != Some(&req.key) {
                kept = None; // free the old picture before reading the next
                let picture = if blaze_decode::pdf::is_pdf(&req.key.name) {
                    let doc = crate::pdf::document(req.source.as_ref(), req.key.item)
                        .map_err(|e| e.to_string())?;
                    VectorPicture::pdf(doc, req.source.page(req.key.item).unwrap_or(0))
                } else {
                    // A piece of scene art is never more than 16 MB, whatever the file is by now.
                    let bytes = match crate::scene_art::is_art_name(&req.key.name) {
                        true => crate::scene_art::bytes(req.source.as_ref(), req.key.item),
                        false => req.source.bytes(req.key.item),
                    };
                    let bytes = bytes.map_err(|e| e.to_string())?;
                    VectorPicture::open(&req.key.name, &bytes).map_err(|e| e.to_string())?
                };
                kept = Some((req.key.clone(), picture));
            }
            let (_, picture) = kept.as_ref().expect("kept above");
            picture
                .render_region(req.base, req.region.uv, req.region.out)
                .map_err(|e| e.to_string())
        })();
        let sent = done.send(Done {
            gen: req.gen,
            item: req.key.item,
            base: req.base,
            region: req.region,
            result,
            took: started.elapsed(),
        });
        if sent.is_err() {
            return; // the core is gone
        }
    }
}

/// What the screen's vector picture looks like now: when it changes, the settle clock
/// restarts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewKey {
    pub item: usize,
    pub content_gen: u64,
    pub base: (u32, u32),
    pub screen: (u32, u32),
    pub insets: Insets,
    pub view: ViewTransform,
}

/// A redraw the renderer is showing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown {
    pub item: usize,
    pub base: (u32, u32),
    pub region: Region,
    pub gen: u64,
}

/// The core's sharp-zoom state.
#[derive(Default)]
pub struct DetailState {
    pub worker: Option<Worker>,
    pub gen: u64,
    /// The view last seen, and since when: the settle clock.
    pub seen: Option<(ViewKey, Instant)>,
    /// The settled view already acted on, so it asks once.
    pub asked: Option<ViewKey>,
    /// The generation being made.
    pub in_flight: Option<u64>,
    pub shown: Option<Shown>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use blaze_render::Rotation;

    #[test]
    fn a_picture_at_its_fit_needs_no_redraw() {
        // 1000 x 500 fit into a 1000 x 800 screen: one screen pixel per pixel of it.
        let v = ViewTransform::default();
        assert_eq!(
            wanted(&v, (1000, 500), (1000, 800), Insets::default()),
            None
        );
        let v = ViewTransform {
            zoom: 1.1,
            ..Default::default()
        };
        assert_eq!(
            wanted(&v, (1000, 500), (1000, 800), Insets::default()),
            None,
            "barely magnified"
        );
    }

    /// A long piece of scene art is read by scrolling, so its redraw reaches three quarters of
    /// a window above and below what shows, and the usual tenth to the sides.
    #[test]
    fn a_long_piece_is_redrawn_well_past_the_window_up_and_down() {
        // A strip of 50 by 1,000 that a long room makes as wide as the window of 400: eight
        // times magnified and 8,000 tall, half way down.
        let v = ViewTransform {
            room: Some(blaze_render::Room {
                width: 1.0,
                height: f32::MAX,
                lift: 0.0,
            }),
            ..Default::default()
        };
        let (base, screen) = ((50, 1000), (400, 400));
        let usual = wanted(&v, base, screen, Insets::default()).unwrap();
        let long =
            wanted_with(&v, base, screen, Insets::default(), [MARGIN, MARGIN_ALONG]).unwrap();
        // The window is a twentieth of the piece: 0.05 of its height, around the middle.
        let tall = |r: &Region| r.uv[3] - r.uv[1];
        assert!((tall(&usual) - 0.05 * 1.2).abs() < 1e-3, "{usual:?}");
        assert!((tall(&long) - 0.05 * 2.5).abs() < 1e-3, "{long:?}");
        assert!(((long.uv[1] + long.uv[3]) / 2.0 - 0.5).abs() < 1e-3);
        // At the screen's resolution: two and a half windows of 400.
        assert_eq!(long.out, (400, 1000));
        assert_eq!((long.uv[0], long.uv[2]), (0.0, 1.0));
    }

    #[test]
    fn a_zoomed_picture_redraws_what_shows_at_screen_resolution() {
        let v = ViewTransform {
            zoom: 4.0,
            ..Default::default()
        };
        let r = wanted(&v, (1000, 500), (1000, 800), Insets::default()).expect("magnified 4x");
        // Centred, 4x: the screen shows a quarter of the width (and 0.4 of the height), plus
        // the margin each side.
        let uw = r.uv[2] - r.uv[0];
        assert!((uw - 0.25 * 1.2).abs() < 1e-3, "{r:?}");
        assert!(
            ((r.uv[0] + r.uv[2]) / 2.0 - 0.5).abs() < 1e-3,
            "centred: {r:?}"
        );
        // At screen resolution: 1000 px across, plus the margin.
        assert!((r.out.0 as f32 - 1200.0).abs() <= 1.0, "{r:?}");
    }

    #[test]
    fn a_turned_picture_redraws_in_its_own_orientation() {
        let v = ViewTransform {
            zoom: 4.0,
            rotation: Rotation::R90,
            ..Default::default()
        };
        let r = wanted(&v, (1000, 500), (800, 1000), Insets::default()).expect("magnified");
        // Turned, its width runs down the screen: the redraw is wider than tall in its own
        // orientation exactly as the screen is taller than wide.
        assert!(r.out.0 > r.out.1, "{r:?}");
    }

    #[test]
    fn a_huge_screen_is_capped_at_the_pixel_budget() {
        let v = ViewTransform {
            zoom: 8.0,
            ..Default::default()
        };
        let r = wanted(&v, (7680, 4320), (7680, 4320), Insets::default()).expect("magnified");
        assert!(
            r.out.0 as u64 * r.out.1 as u64 <= MAX_REGION_PIXELS,
            "{r:?}"
        );
        // An ultrawide: under the pixel budget, but wider than a GPU texture may be.
        let r = wanted(&v, (7680, 2160), (7680, 2160), Insets::default()).expect("magnified");
        assert!(
            r.out.0 <= MAX_SIDE as u32 && r.out.1 <= MAX_SIDE as u32,
            "{r:?}"
        );
    }
}
