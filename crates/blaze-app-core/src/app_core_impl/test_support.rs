//! Shared test fixtures for the `app_core_impl` concern test modules (task #128).
//!
//! The cross-concern fixtures — `test_core` and the deck/photo/residency builders that every
//! concern's tests lean on. Concern-*local* fixtures stay with their concern's `mod tests`;
//! only what more than one concern needs lives here.
//!
//! `pub(super)` == `pub(in crate::app_core_impl)`: visible to `app_core_impl` and every
//! descendant (the parent's `mod tests` and each `<concern>::tests`), no wider. Import these
//! **explicitly and absolutely** from a concern's tests —
//! `use crate::app_core_impl::test_support::{test_core, ...}` — never by glob (plan §5): a
//! glob can silently rebind a generically-named helper, compiling green while testing the
//! wrong thing.

use super::*;
use crate::{LeftTab, Viewport};

pub(super) fn test_core() -> AppCore {
    AppCore::headless(Viewport {
        width: 1,
        height: 1,
        scale_factor: 1.0,
    })
}

/// So many films in a folder.
pub(super) fn films(count: usize) -> Arc<dyn ItemSource> {
    let film = |i| PathBuf::from(format!("films/{i}.mp4"));
    Arc::new(FsSource::new((0..count).map(film).collect()))
}

/// A five-item source named `a.jpg`..`e.jpg` under a folder, for the launch-start tests.
pub(super) fn five_photos() -> Arc<dyn ItemSource> {
    Arc::new(FsSource::new(
        ["a", "b", "c", "d", "e"]
            .iter()
            .map(|n| PathBuf::from(format!("photos/{n}.jpg")))
            .collect(),
    ))
}

pub(super) fn photos_named(names: &[&str]) -> Arc<dyn ItemSource> {
    Arc::new(FsSource::new(
        names
            .iter()
            .map(|n| PathBuf::from(format!("p/{n}")))
            .collect(),
    ))
}

/// Populate the ring so `item` is resident in `rep` at the core's current content gen.
pub(super) fn make_resident(
    core: &mut AppCore,
    item: usize,
    rep: blaze_core::Representation,
    keep: &[usize],
) {
    let cg = core.content_gen;
    let res = core
        .ring
        .reserve_bytes(item, cg, rep, 64, keep)
        .expect("a free slot");
    assert!(core.ring.mark_resident(item, res.slot, cg, rep));
}

/// A definitive full-quality decode (`is_preview: false`, sized to the fit) for the
/// #109.4 refused-upload tests.
pub(super) fn rgba_full(w: u32, h: u32, orig_w: u32, orig_h: u32) -> blaze_decode::DecodedImage {
    blaze_decode::DecodedImage {
        width: w,
        height: h,
        orig_width: orig_w,
        orig_height: orig_h,
        codec: "JPEG",
        format: blaze_decode::PixelFormat::Rgba8,
        pixels: vec![0; (w * h * 4) as usize],
        is_preview: false,
        color: blaze_decode::ColorTransform::srgb(),
        peak: 1.0,
        animated: None,
        pages: None,
        model: None,
        recovered: None,
        taken: None,
        facts: None,
        song: None,
        karaoke: false,
    }
}

pub(super) fn track(codec: &str, lang: &str) -> blaze_decode::MediaTrack {
    blaze_decode::MediaTrack {
        id: blaze_decode::TrackId {
            catalog_generation: 1,
            local_id: 0,
        },
        kind: blaze_decode::TrackKind::Audio,
        language: Some(lang.into()),
        title: None,
        codec_raw: codec.to_ascii_lowercase(),
        codec: codec.into(),
        capability: blaze_decode::TrackCapability::Playable,
        flags: blaze_decode::TrackFlags::none(),
        audio: Some(blaze_decode::AudioFormat {
            channels: 2,
            layout: Some("stereo".into()),
            sample_rate: 48000,
        }),
        external: false,
    }
}

/// A core with a live **Native** backend on item 0 — the macOS sample-buffer /
/// AVPlayer shape, which is what MKV and WebM actually take since Phase 3F.
pub(super) fn core_with_a_native_video() -> AppCore {
    let mut core = test_core();
    let sid = blaze_decode::VideoSessionId(7);
    let mut proxy = crate::video_native::NativeVideoProxy::new(0, sid, false);
    proxy.on_state_changed(sid, crate::video::VideoSessionState::Playing);
    core.video = Some(crate::video_native::ActiveVideoBackend::Native(proxy));
    core.displayed_item = Some(0);
    core.source = films(1);
    core
}

pub(super) fn text_result(qr: &[&str], lines: &[&str]) -> crate::image_text::ImageText {
    crate::image_text::ImageText {
        qr: qr.iter().map(|s| s.to_string()).collect(),
        lines: lines.iter().map(|s| s.to_string()).collect(),
        ocr_error: None,
        frame: Default::default(),
        whole: None,
    }
}

pub(super) fn clipboard_text_effects(core: &AppCore) -> Vec<(String, Option<String>)> {
    core.effects
        .iter()
        .filter_map(|e| match e {
            contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Text {
                text,
                toast,
            }) => Some((text.clone(), toast.clone())),
            _ => None,
        })
        .collect()
}

/// Wait for the Details that a worker is reading, and for a copy of them.
pub(super) fn wait_for_details(core: &mut AppCore) {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    let waits = |c: &AppCore| c.details_probe.is_some() || c.details_desk.copy.is_some();
    while waits(core) && std::time::Instant::now() < end {
        core.poll_details_probe();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!waits(core), "no answer");
}

/// Seed the Details cache for `item` with a catalog, as a probe would.
pub(super) fn seed_details(
    core: &mut AppCore,
    item: usize,
    media: Option<blaze_decode::MediaTrackCatalog>,
    has_audio: Option<bool>,
) {
    core.exif_cache.insert(
        item,
        crate::app_core::ItemDetails {
            size: 1234,
            fields: vec![("Video codec".into(), "HEVC".into())],
            media,
            video_format: None,
            has_audio,
            probe_state: crate::media_details::ProbeState::Ready,
            dovi_incompatible: false,
            dovi: None,
            gen: None,
            track: None,
            ..Default::default()
        },
    );
}

pub(super) fn poster_payload(item: usize, fitted: (u32, u32)) -> blaze_decode::PosterSelection {
    let img = |w: u32, h: u32| blaze_decode::DecodedImage {
        width: w,
        height: h,
        orig_width: 3840,
        orig_height: 2160,
        codec: "HEVC",
        format: blaze_decode::PixelFormat::Rgba8,
        pixels: vec![128; (w * h * 4) as usize],
        is_preview: false,
        color: blaze_decode::ColorTransform::srgb(),
        peak: 1.0,
        animated: None,
        pages: None,
        model: None,
        recovered: None,
        taken: None,
        facts: None,
        song: None,
        karaoke: false,
    };
    blaze_decode::PosterSelection {
        choice: blaze_decode::PosterChoice {
            origin_hns: 0,
            relative_hns: item as i64 * 10_000_000,
            native_w: 3840,
            native_h: 2160,
            content_hdr: false,
        },
        fit_img: Some(img(fitted.0, fitted.1)),
        thumb_img: Some(img(64, 36)),
        native: None,
    }
}

/// Sets up a core parked on item 0 displayed as a resident PREVIEW, with a nav key stuck
/// held (the lost-key-up race): `held` claims Space is down, but no release will ever come.
/// `hold_start`/`initial_delay` are pinned so the tick's step-3 advance machinery stays out
/// of the way — the subject under test is the 3b sharpen gate, not hold-to-blaze.
pub(super) fn stuck_preview_core() -> AppCore {
    let mut core = test_core();
    core.source = photos_named(&["a.jpg"]);
    core.playlist = Playlist::new(1, 0).with_cursor(0);
    core.ring = ResidentRing::new(4);
    core.fit = Some(FitBox {
        max_width: 100,
        max_height: 100,
    });
    core.view.mode = ScaleMode::Fit;
    let fit_rep = core.rep_of(blaze_core::RepKind::Fit);
    make_resident(&mut core, 0, fit_rep, &[0]);
    core.preview_resident.insert(0);
    core.targets = vec![0];
    core.displayed_item = Some(0);
    core.target_item = Some(0);
    core.mark_resolved(0);
    core.held.insert(BlazeKey::Space, Action::Next);
    core.hold_start = Some(core.now);
    core.initial_delay = Duration::from_secs(3600);
    // Nothing decodes in this scenario. The headless pool's real worker thread fails every
    // decode, and whether that failure reached a later tick depended on thread scheduling:
    // a drained failure marks the item `upgrade_done`, so `sharpen_now` went `None` mid-test
    // (seen once in the Linux gate, 2026-11-29, task #134). A results channel nobody writes
    // to removes the race; the worker exits on its first send to the dropped receiver.
    core.results = std::sync::mpsc::channel().1;
    core
}

/// A fake archive source: named entries with no fs paths and a container —
/// exactly what a Zip/SevenZSource looks like to the core, without disk.
pub(super) struct FakeArchive {
    pub(super) names: Vec<String>,
    pub(super) container: PathBuf,
}

impl ItemSource for FakeArchive {
    fn len(&self) -> usize {
        self.names.len()
    }
    fn name(&self, i: usize) -> &str {
        self.names.get(i).map(String::as_str).unwrap_or("")
    }
    fn container(&self) -> Option<&Path> {
        Some(&self.container)
    }
    fn bytes(&self, i: usize) -> std::io::Result<Vec<u8>> {
        self.names
            .get(i)
            .map(|_| vec![0u8])
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "oob"))
    }
}

/// A `Renderer` double whose uploads succeed and whose `derive_fit` always works —
/// the shape a real GPU gives when a mipped Original is resident. `device`/`queue`
/// are never reached headless.
pub(super) struct DeriveOk;

impl blaze_render::Renderer for DeriveOk {
    fn resize(&mut self, _: u32, _: u32) {}
    fn set_image(
        &mut self,
        _: &[u8],
        _: u32,
        _: u32,
        _: blaze_render::ColorTransform,
        _: bool,
        _: f32,
    ) {
    }
    fn clear_image(&mut self) {}
    fn set_view(&mut self, _: blaze_render::ViewTransform) {}
    fn set_overlay(&mut self, _: Option<(&[u8], u32, u32)>, _: u32, _: u32) {}
    fn set_info_line(&mut self, _: Option<(&[u8], u32, u32)>, _: u32, _: blaze_render::HAlign) {}
    fn reserve_ring(&mut self, _: usize, _: u32, _: u32) {}
    #[allow(clippy::too_many_arguments)]
    fn upload_slot(
        &mut self,
        _: usize,
        _: &[u8],
        _: u32,
        _: u32,
        _: blaze_render::ColorTransform,
        _: bool,
        _: f32,
        _: bool,
        _: blaze_core::SlotIdentity,
    ) -> bool {
        true
    }
    fn derive_fit(
        &mut self,
        _source: blaze_render::DeriveSource,
        _dst_slot: usize,
        fit_w: u32,
        fit_h: u32,
        _kernel: u32,
        _mip_bias: i32,
        _identity: blaze_core::SlotIdentity,
    ) -> Option<blaze_render::DerivedFit> {
        Some(blaze_render::DerivedFit {
            w: fit_w,
            h: fit_h,
            bytes: fit_w as u64 * fit_h as u64 * 8,
        })
    }
    fn present_slot(&mut self, _: usize, _: blaze_core::SlotIdentity) -> bool {
        true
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
        unreachable!("headless test double")
    }
    fn queue(&self) -> &blaze_render::wgpu::Queue {
        unreachable!("headless test double")
    }
    fn set_egui_overlay(&mut self, _: Option<&blaze_render::wgpu::Texture>) {}
    fn image_size(&self) -> (u32, u32) {
        (0, 0)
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

/// A `Renderer` double with working stash semantics: tracks the presented ring slot
/// (so `stash_fit`'s verify-the-presented-slot rule is real) and two stash slots.
#[derive(Default)]
pub(super) struct StashOk {
    pub(super) presented: Option<usize>,
    pub(super) stashed: [bool; 2],
}

impl blaze_render::Renderer for StashOk {
    fn resize(&mut self, _: u32, _: u32) {}
    fn set_image(
        &mut self,
        _: &[u8],
        _: u32,
        _: u32,
        _: blaze_render::ColorTransform,
        _: bool,
        _: f32,
    ) {
    }
    fn clear_image(&mut self) {}
    fn set_view(&mut self, _: blaze_render::ViewTransform) {}
    fn set_overlay(&mut self, _: Option<(&[u8], u32, u32)>, _: u32, _: u32) {}
    fn set_info_line(&mut self, _: Option<(&[u8], u32, u32)>, _: u32, _: blaze_render::HAlign) {}
    fn reserve_ring(&mut self, _: usize, _: u32, _: u32) {}
    #[allow(clippy::too_many_arguments)]
    fn upload_slot(
        &mut self,
        _: usize,
        _: &[u8],
        _: u32,
        _: u32,
        _: blaze_render::ColorTransform,
        _: bool,
        _: f32,
        _: bool,
        _: blaze_core::SlotIdentity,
    ) -> bool {
        true
    }
    fn present_slot(&mut self, slot: usize, _: blaze_core::SlotIdentity) -> bool {
        self.presented = Some(slot);
        true
    }
    fn stash_fit(&mut self, stash_idx: usize, ring_slot: usize) -> bool {
        if stash_idx < 2 && self.presented == Some(ring_slot) {
            self.stashed[stash_idx] = true;
            true
        } else {
            false
        }
    }
    fn present_stash(&mut self, stash_idx: usize) -> bool {
        if stash_idx < 2 && self.stashed[stash_idx] {
            self.presented = None;
            true
        } else {
            false
        }
    }
    fn clear_stash(&mut self, stash_idx: usize) {
        if stash_idx < 2 {
            self.stashed[stash_idx] = false;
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
        unreachable!("headless test double")
    }
    fn queue(&self) -> &blaze_render::wgpu::Queue {
        unreachable!("headless test double")
    }
    fn set_egui_overlay(&mut self, _: Option<&blaze_render::wgpu::Texture>) {}
    fn image_size(&self) -> (u32, u32) {
        (0, 0)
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

/// What [`AuxOk`] saw of Export mode's preview textures (rung 3).
#[derive(Default, Debug)]
pub(super) struct AuxLog {
    /// Each aux slot's uploaded size.
    pub(super) uploaded: [Option<(u32, u32)>; 2],
    /// The aux slot on screen, and the layout it was presented at.
    pub(super) shown: Option<(usize, u32, u32)>,
    /// Viewer presents (ring slots, images, clears) since the start.
    pub(super) viewer_presents: usize,
}

/// A `Renderer` double with working aux slots: presenting one covers the screen, any viewer
/// present supersedes it, `dismiss_aux` uncovers. The log is shared so a test can read it
/// after the double moves into the core.
pub(super) struct AuxOk(pub(super) std::sync::Arc<std::sync::Mutex<AuxLog>>);

impl AuxOk {
    fn viewer_present(&self) {
        let mut l = self.0.lock().unwrap();
        l.shown = None;
        l.viewer_presents += 1;
    }
}

impl blaze_render::Renderer for AuxOk {
    fn resize(&mut self, _: u32, _: u32) {}
    fn set_image(
        &mut self,
        _: &[u8],
        _: u32,
        _: u32,
        _: blaze_render::ColorTransform,
        _: bool,
        _: f32,
    ) {
        self.viewer_present();
    }
    fn clear_image(&mut self) {
        self.viewer_present();
    }
    fn set_view(&mut self, _: blaze_render::ViewTransform) {}
    fn set_overlay(&mut self, _: Option<(&[u8], u32, u32)>, _: u32, _: u32) {}
    fn set_info_line(&mut self, _: Option<(&[u8], u32, u32)>, _: u32, _: blaze_render::HAlign) {}
    fn reserve_ring(&mut self, _: usize, _: u32, _: u32) {}
    #[allow(clippy::too_many_arguments)]
    fn upload_slot(
        &mut self,
        _: usize,
        _: &[u8],
        _: u32,
        _: u32,
        _: blaze_render::ColorTransform,
        _: bool,
        _: f32,
        _: bool,
        _: blaze_core::SlotIdentity,
    ) -> bool {
        true
    }
    fn present_slot(&mut self, _: usize, _: blaze_core::SlotIdentity) -> bool {
        self.viewer_present();
        true
    }
    fn upload_aux(
        &mut self,
        idx: usize,
        rgba: &[u8],
        w: u32,
        h: u32,
        _: blaze_render::ColorTransform,
    ) -> bool {
        assert_eq!(
            rgba.len(),
            (w * h * 4) as usize,
            "aux upload is tightly packed RGBA8"
        );
        self.0.lock().unwrap().uploaded[idx] = Some((w, h));
        true
    }
    fn present_aux(&mut self, idx: usize, w: u32, h: u32) -> bool {
        let mut l = self.0.lock().unwrap();
        if l.uploaded[idx].is_none() {
            return false;
        }
        l.shown = Some((idx, w, h));
        true
    }
    fn dismiss_aux(&mut self) {
        self.0.lock().unwrap().shown = None;
    }
    fn aux_presented(&self) -> Option<usize> {
        self.0.lock().unwrap().shown.map(|(i, _, _)| i)
    }
    fn clear_aux(&mut self, idx: usize) {
        let mut l = self.0.lock().unwrap();
        if l.shown.is_some_and(|(i, _, _)| i == idx) {
            l.shown = None;
        }
        l.uploaded[idx] = None;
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
        unreachable!("headless test double")
    }
    fn queue(&self) -> &blaze_render::wgpu::Queue {
        unreachable!("headless test double")
    }
    fn set_egui_overlay(&mut self, _: Option<&blaze_render::wgpu::Texture>) {}
    fn image_size(&self) -> (u32, u32) {
        (0, 0)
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

pub(super) const ARCHIVE: &[&str] = &[
    "a/b/one.jpg",
    "a/b/c/two.jpg",
    "a/bc/three.jpg", // `a/bc` must never match a scope of `a/b`
    "a/four.jpg",
    "top.jpg",
];

/// A window that draws the panels itself, as both shells do: it looks again when it's told to, and
/// otherwise keeps what it has.
pub(super) struct Window {
    shows: Panes,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Panes {
    folders: bool,
    thumbnails: bool,
    only_selected: bool,
    inspector: bool,
    help: bool,
    export: bool,
    info: bool,
}

impl Panes {
    fn of(core: &AppCore) -> Self {
        let thumbnails = core.thumbs_visible();
        Panes {
            folders: core.tree_panel_visible(),
            thumbnails,
            only_selected: thumbnails && core.selection.only,
            inspector: core.inspector_panel_visible(),
            help: core.help_panel_visible(),
            export: core.export_panel_visible(),
            info: core.info_line_snapshot().is_some(),
        }
    }
}

impl Window {
    pub(super) fn of(core: &mut AppCore) -> Self {
        core.native_help = true;
        core.native_open = true;
        core.native_inspector = true;
        core.native_tree = true;
        core.native_thumbs = true;
        core.native_toast = true;
        core.native_info = true;
        let mut window = Window {
            shows: Panes::of(core),
        };
        window.a_while(core);
        window.shows = Panes::of(core);
        window
    }

    fn hears(&mut self, core: &mut AppCore) {
        let mut effects = core.effects.drain(..);
        if effects.any(|e| matches!(e, contract::CoreEffect::PanelsChanged)) {
            drop(effects);
            self.shows = Panes::of(core);
        }
    }

    fn a_while(&mut self, core: &mut AppCore) {
        self.hears(core);
        for _ in 0..3 {
            core.now += std::time::Duration::from_millis(8);
            core.tick();
            self.hears(core);
        }
    }

    /// Do it, and the window must show what's open after it.
    pub(super) fn after(&mut self, core: &mut AppCore, action: Action, so_far: &str) {
        core.dispatch_action(action);
        self.a_while(core);
        let should = Panes::of(core);
        assert_eq!(self.shows, should, "after {so_far} {action:?}");
    }

    /// Tab hides everything that's open and brings it back, whatever that is.
    pub(super) fn tab_works_with_any_panels(&mut self, core: &mut AppCore) {
        for left in [None, Some(LeftTab::Folders), Some(LeftTab::Thumbnails)] {
            for others in 0..8 {
                let on = |bit: u8| others & bit != 0;
                core.panels = crate::overlay::Panels::default();
                core.folder_tree_open = left.is_some();
                core.left_tab = left.unwrap_or(LeftTab::Folders);
                core.info_line = on(1);
                if on(2) {
                    core.panels.open_inspector(InspectorTab::Details);
                }
                core.selection.only = on(4);
                core.emit_panels_changed();
                self.a_while(core);
                let open = self.shows;
                assert_eq!(open, Panes::of(core));
                self.after(core, Action::TogglePanels, &format!("{open:?}"));
                let seen = self.shows;
                assert!(
                    !(seen.folders || seen.thumbnails || seen.inspector || seen.info),
                    "{open:?} left {seen:?}"
                );
                self.after(core, Action::TogglePanels, &format!("{open:?}, hidden,"));
                assert_eq!(self.shows, open);
            }
        }
    }

    /// Any panel's key after any other.
    pub(super) fn any_order_works(&mut self, core: &mut AppCore) {
        const KEYS: [Action; 9] = [
            Action::TogglePanels,
            Action::TogglePanels,
            Action::FolderTree,
            Action::Thumbnails,
            Action::ShowSelected,
            Action::Info,
            Action::FullExif,
            Action::Help,
            Action::ExportMode,
        ];
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut pressed = Vec::new();
        for _ in 0..2_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let key = KEYS[(x >> 11) as usize % KEYS.len()];
            let from = pressed.len().saturating_sub(6);
            let so_far = format!("{:?}", &pressed[from..]);
            self.after(core, key, &so_far);
            pressed.push(key);
        }
    }
}
