//! Moving through a folder, timed without a window: the real core and decode workers, with a
//! renderer that only keeps count. For comparing two builds on the same photos and machine, so a
//! change to the shared engine shows up (or doesn't) in ordinary folders.
//!
//!     cargo run --release -p blaze-app-core --example nav_bench -- <folder> [width height]
//!
//! Four things: a held key at 120 Hz, taps, a window size change, and going back and forth. For
//! each, what the main thread pays per frame and how long until the photo shows, then until it's
//! sharp. Dev tool only: it writes nothing, and reads only the folder it's given.

use blaze_app_core::action::Action;
use blaze_app_core::app_core::Nav;
use blaze_app_core::blaze_key::BlazeKey;
use blaze_app_core::decode_pool::{recommended_workers, DecodePool};
use blaze_app_core::{engine, AppCore, Viewport};
use blaze_core::{ResidentRing, SlotIdentity};
use blaze_decode::FitBox;
use blaze_source::ItemSource;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

static UPLOADS: AtomicUsize = AtomicUsize::new(0);
static DECODES: AtomicUsize = AtomicUsize::new(0);
const FRAME: Duration = Duration::from_micros(8_333);

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(
        args.next()
            .expect("usage: nav_bench <folder> [width height]"),
    );
    let mut num = |d: u32| args.next().and_then(|a| a.parse().ok()).unwrap_or(d);
    let (w, h) = (num(3840), num(2160));
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("read the folder")
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(blaze_decode::is_supported_extension)
        })
        .collect();
    files.sort();
    println!("{} photos, {w}x{h}", files.len());

    let mut core = open(files, w, h);
    until_sharp(&mut core);

    // Taps: look at each photo for a moment.
    let (mut shown, mut sharp, mut cost) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..40 {
        tap(&mut core, Nav::Forward, &mut shown, &mut sharp, &mut cost);
    }
    report("tap: shown after", &mut shown);
    report("tap: sharp after", &mut sharp);
    report("tap: per frame", &mut cost);

    // Back and forth over photos that were just here.
    let (mut shown, mut sharp, mut cost) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..40 {
        let nav = if i % 4 < 2 {
            Nav::Backward
        } else {
            Nav::Forward
        };
        tap(&mut core, nav, &mut shown, &mut sharp, &mut cost);
    }
    report("back and forth: shown after", &mut shown);
    report("back and forth: sharp after", &mut sharp);

    // A held key.
    let mut cost = Vec::new();
    let first = core.displayed_item;
    let mut photos = 0;
    core.now = Instant::now();
    core.hold_start = Some(core.now);
    core.held.insert(BlazeKey::Space, Action::Next);
    core.advance(Nav::Forward);
    let (start, mut last) = (Instant::now(), first);
    while start.elapsed() < Duration::from_secs(12) {
        frame(&mut core, &mut cost);
        if core.displayed_item != last {
            (last, photos) = (core.displayed_item, photos + 1);
        }
    }
    core.held.clear();
    report("held: per frame", &mut cost);
    println!(
        "{:<28} {:.1} photos a second",
        "held: speed",
        photos as f64 / start.elapsed().as_secs_f64()
    );
    let mut stop = vec![until_sharp(&mut core)];
    report("held: sharp after stopping", &mut stop);

    // The window changes size.
    let (mut shown, mut sharp) = (Vec::new(), Vec::new());
    for i in 0..12 {
        let k = if i % 2 == 0 { 2 } else { 1 };
        core.fit = Some(FitBox {
            max_width: w / k,
            max_height: h / k,
        });
        let t = Instant::now();
        core.now = t;
        core.invalidate_geometry();
        core.request_prefetch();
        shown.push(until(&mut core, |c| c.target_caught_up()));
        until_sharp(&mut core);
        sharp.push(t.elapsed());
    }
    report("resize: shown after", &mut shown);
    report("resize: sharp after", &mut sharp);
    println!(
        "{} decodes, {} uploads, {} MB at most",
        DECODES.load(Ordering::Relaxed),
        UPLOADS.load(Ordering::Relaxed),
        peak_mb()
    );
}

fn open(files: Vec<PathBuf>, w: u32, h: u32) -> AppCore {
    let mut core = AppCore::headless(Viewport {
        width: w,
        height: h,
        scale_factor: 1.0,
    });
    let (pool, results) = DecodePool::new(
        recommended_workers(),
        engine::POOL_BUDGET_BYTES,
        Arc::new(|src, item, fit, preview, purpose, cancel| {
            DECODES.fetch_add(1, Ordering::Relaxed);
            engine::decode_item_for(src, item, fit, preview, purpose, cancel)
        }),
    );
    (core.pool, core.results) = (pool, results);
    core.fit = Some(FitBox {
        max_width: w,
        max_height: h,
    });
    core.renderer = Some(Box::new(Counter::default()));
    let cap = engine::ring_capacity(core.slot_bytes_estimate());
    core.ring = ResidentRing::new_with_budget(cap, engine::RING_BUDGET_BYTES);
    (core.ahead, core.behind) = engine::window_for_capacity(cap);
    let source: Arc<dyn ItemSource> = Arc::new(blaze_source::FsSource::new(files));
    core.now = Instant::now();
    core.rebuild_playlist(source, "bench".into(), None, false, 0);
    core
}

fn frame(core: &mut AppCore, cost: &mut Vec<Duration>) {
    let t = Instant::now();
    core.now = t;
    core.tick();
    core.effects.clear();
    cost.push(t.elapsed());
    if let Some(rest) = FRAME.checked_sub(t.elapsed()) {
        std::thread::sleep(rest);
    }
}

fn until(core: &mut AppCore, done: impl Fn(&AppCore) -> bool) -> Duration {
    let (start, mut cost) = (Instant::now(), Vec::new());
    while !done(core) && start.elapsed() < Duration::from_secs(10) {
        frame(core, &mut cost);
    }
    start.elapsed()
}

fn sharp(core: &AppCore) -> bool {
    core.target_caught_up()
        && core
            .displayed_item
            .is_some_and(|i| !core.preview_resident.contains(&i))
}

fn until_sharp(core: &mut AppCore) -> Duration {
    until(core, sharp)
}

fn tap(
    core: &mut AppCore,
    nav: Nav,
    shown: &mut Vec<Duration>,
    sharpened: &mut Vec<Duration>,
    cost: &mut Vec<Duration>,
) {
    let t = Instant::now();
    core.now = t;
    core.advance(nav);
    cost.push(t.elapsed());
    let (mut a, mut b) = (None, None);
    while t.elapsed() < Duration::from_millis(150) || b.is_none() {
        if core.target_caught_up() {
            a.get_or_insert_with(|| t.elapsed());
        }
        if sharp(core) {
            b.get_or_insert_with(|| t.elapsed());
        }
        if t.elapsed() > Duration::from_secs(10) {
            break;
        }
        frame(core, cost);
    }
    shown.push(a.unwrap_or(Duration::MAX));
    sharpened.push(b.unwrap_or(Duration::MAX));
}

fn report(what: &str, v: &mut [Duration]) {
    v.sort_unstable();
    let at = |p: usize| v[(v.len() * p / 100).min(v.len() - 1)].as_secs_f64() * 1e3;
    println!(
        "{what:<28} p50 {:>8.3} ms  p95 {:>8.3}  p99 {:>8.3}  max {:>8.3}  ({})",
        at(50),
        at(95),
        at(99),
        at(100),
        v.len()
    );
}

#[cfg(unix)]
fn peak_mb() -> u64 {
    let pid = std::process::id().to_string();
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output();
    out.ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0)
        / 1024
}
#[cfg(not(unix))]
fn peak_mb() -> u64 {
    0
}

/// Takes every picture, copies it like an upload would, and shows nothing.
#[derive(Default)]
struct Counter {
    slots: HashMap<usize, (SlotIdentity, u32, u32)>,
    staging: Vec<u8>,
    shown: (u32, u32),
}

impl blaze_render::Renderer for Counter {
    fn resize(&mut self, _: u32, _: u32) {}
    fn set_image(
        &mut self,
        _: &[u8],
        w: u32,
        h: u32,
        _: blaze_render::ColorTransform,
        _: bool,
        _: f32,
    ) {
        self.shown = (w, h);
    }
    fn clear_image(&mut self) {}
    fn set_view(&mut self, _: blaze_render::ViewTransform) {}
    fn set_overlay(&mut self, _: Option<(&[u8], u32, u32)>, _: u32, _: u32) {}
    fn set_info_line(&mut self, _: Option<(&[u8], u32, u32)>, _: u32, _: blaze_render::HAlign) {}
    fn reserve_ring(&mut self, _: usize, _: u32, _: u32) {
        self.slots.clear();
    }
    fn remap_ring(&mut self, _: usize, remaps: &[blaze_core::SlotRemap]) -> Vec<usize> {
        let mut old = std::mem::take(&mut self.slots);
        remaps
            .iter()
            .filter_map(|m| {
                self.slots.insert(m.to, old.remove(&m.from)?);
                Some(m.to)
            })
            .collect()
    }
    fn upload_slot(
        &mut self,
        slot: usize,
        px: &[u8],
        w: u32,
        h: u32,
        _: blaze_render::ColorTransform,
        _: bool,
        _: f32,
        _: bool,
        id: SlotIdentity,
    ) -> bool {
        UPLOADS.fetch_add(1, Ordering::Relaxed);
        self.staging.clear();
        self.staging.extend_from_slice(px);
        std::hint::black_box(&self.staging);
        self.slots.insert(slot, (id, w, h));
        true
    }
    fn present_slot(&mut self, slot: usize, id: SlotIdentity) -> bool {
        match self.slots.get(&slot) {
            Some(&(have, w, h)) if have == id => {
                self.shown = (w, h);
                true
            }
            _ => false,
        }
    }
    fn surface_size(&self) -> (u32, u32) {
        (0, 0)
    }
    fn set_letterbox(&mut self, _: [u8; 3]) {}
    fn set_toast(&mut self, _: Option<(&[u8], u32, u32)>, _: u32) {}
    fn set_pie(&mut self, _: Option<(&[u8], u32, u32)>, _: u32) {}
    fn set_tree(&mut self, _: Option<(&[u8], u32, u32)>, _: u32) {}
    fn set_subtitle_overlay(&mut self, _: Option<(&[u8], u32, u32)>, _: [f32; 4]) {}
    fn device(&self) -> &blaze_render::wgpu::Device {
        unreachable!("no window")
    }
    fn queue(&self) -> &blaze_render::wgpu::Queue {
        unreachable!("no window")
    }
    fn set_egui_overlay(&mut self, _: Option<&blaze_render::wgpu::Texture>) {}
    fn image_size(&self) -> (u32, u32) {
        self.shown
    }
    fn set_edr_headroom(&mut self, _: f32) {}
    fn hdr_surface_wants_edr(&self) -> Option<bool> {
        None
    }
    fn poll(&self) {}
    fn render(&mut self) -> Result<bool, blaze_render::RenderError> {
        Ok(true)
    }
}
