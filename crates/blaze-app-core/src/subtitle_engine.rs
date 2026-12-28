//! The **subtitle engine** (task #90.3): the runtime that turns a playback position into
//! a bitmap on screen.
//!
//! This is the piece that joins the parts: discovery (#90.1) finds the file, [`CueTrack`]
//! (#90.2) parses it, [`resolve_track`]/[`place`] (#90.3) decide what and where, and the
//! rasterizer (`blaze_hud::subtitle`) draws it. Both shells then read [`Self::bitmap`] +
//! [`Self::rect`] and composite — the wgpu overlay on winit, a SwiftUI overlay on macOS.
//!
//! **Nothing expensive happens on the event loop.** Workers handle three jobs:
//! - Building the rasterizer — `FontSystem::new()` is **261 ms** (spike). Built **once**,
//!   lazily, and kept: paying that per video would be worse than paying it once.
//! - Loading cues — an `fs::read` for a sidecar, or a **full walk of the container** for
//!   an embedded text stream (39 s on the corpus MKV over SMB).
//! - PGS uses a bounded, seekable reader. Only the current picture is
//!   presented, with a short queue for upcoming changes and clears.
//!
//! Until they land, no subtitle draws. A cue arriving 200 ms into the first play of a
//! session is invisible; a frozen window is not.
//!
//! ## Cues stream; they do not arrive in a lump
//!
//! An embedded text stream's reader hands cues over **as it finds them**, in presentation
//! order, and it walks the file ~70× faster than playback consumes it — so the first cue
//! is on screen in well under a second and the reader stays far ahead of the playhead
//! forever. Waiting for the whole 39 s read would be indistinguishable from broken. A
//! sidecar sends one batch and closes, through the same channel: no special case.
//! See `blaze_decode::ffmpeg::cues` for the ratio this rests on.
//!
//! ## Selection goes through the catalog
//!
//! The engine does **not** discover anything itself. It reads the Details probe's
//! [`MediaTrackCatalog`] — which already holds the container's own subtitle streams *and*
//! the sidecars beside it, in one id namespace — and asks [`resolve_track`]. That is what
//! lets an embedded track be selected at all (#90.2), and what makes `Automatic`'s rules
//! real rather than "the first sidecar we tripped over".

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use blaze_decode::tracks::{MediaTrack, MediaTrackCatalog, TrackId, TrackLocator};
use blaze_hud::subtitle::{SubtitleBitmap, SubtitleRasterizer};
use blaze_source::ItemSource;

use crate::cues::{CueTrack, SubtitleCue};
use crate::subtitle::{place, Rect, SubtitleSelection, SubtitleStyle};
use crate::video::VideoInput;

#[cfg(feature = "ffprobe")]
mod pictures;

/// Which track's cues are loaded / loading: an item plus a track's `local_id`.
///
/// The pair, not just the item — switching track (#99's `Shift+C`) has to restart the
/// load even though the item never changed.
type TrackKey = (usize, u64);

/// A cue load in flight.
///
/// Cues arrive in **batches**, not one lump: an embedded stream's reader walks the whole
/// container (39 s on the corpus MKV) and hands cues over as it finds them, staying far
/// ahead of the playhead. See `blaze_decode::ffmpeg::cues`. A sidecar sends exactly one
/// batch and closes — same channel, no special case.
struct CueLoad {
    key: TrackKey,
    /// The deck generation this was started in. A load that outlives a rebuild describes
    /// a different file at that index — the Details probe's rule.
    gen: u64,
    rx: Receiver<Vec<SubtitleCue>>,
    cancel: Arc<AtomicBool>,
}

impl CueLoad {
    /// Read `track` on a worker. `None` when there's nothing to find it by, or when it's inside a film in an
    /// archive that isn't `playing`: only then are its bytes in memory, and they're never unpacked for this.
    fn start(
        source: &Arc<dyn ItemSource>,
        item: usize,
        deck_gen: u64,
        catalog: &MediaTrackCatalog,
        track: &MediaTrack,
        playing: Option<&VideoInput>,
    ) -> Option<CueLoad> {
        let locator = catalog.locator(track.id).cloned()?;
        let codec_raw = track.codec_raw.clone();
        let video_fps = catalog.video_fps();
        let forced = track.flags.forced;
        let path = source.media_path(item).map(|p| VideoInput::Path(p.into()));
        let film = path.or_else(|| playing.filter(|p| p.is_in_memory()).cloned());
        match locator {
            TrackLocator::Sidecar(_) => {}
            TrackLocator::FfStream(_) if cfg!(feature = "ffprobe") && film.is_some() => {}
            _ => return None,
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let source = Arc::clone(source);
        let c2 = Arc::clone(&cancel);
        std::thread::spawn(move || {
            stream_cues(
                source.as_ref(),
                item,
                &locator,
                &codec_raw,
                video_fps,
                forced,
                film,
                c2,
                &tx,
            );
        });
        Some(CueLoad {
            key: (item, track.id.local_id),
            gen: deck_gen,
            rx,
            cancel,
        })
    }

    /// What has come in since, and whether that was all.
    fn take(&mut self) -> (Vec<Vec<SubtitleCue>>, bool) {
        let mut batches = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(b) => batches.push(b),
                Err(TryRecvError::Empty) => return (batches, false),
                // The sender dropped: the read finished, was cancelled, or the worker
                // died. Whichever — there is nothing more coming, and what already
                // arrived is still good.
                Err(TryRecvError::Disconnected) => return (batches, true),
            }
        }
    }
}

/// All the text of one track, for the Transcript tab (task #293), whatever is on screen.
pub struct TrackText {
    item: usize,
    id: TrackId,
    gen: u64,
    load: Option<CueLoad>,
    cues: CueTrack,
}

impl TrackText {
    pub fn read(
        source: &Arc<dyn ItemSource>,
        item: usize,
        deck_gen: u64,
        catalog: &MediaTrackCatalog,
        track: &MediaTrack,
        playing: Option<&VideoInput>,
    ) -> TrackText {
        TrackText {
            item,
            id: track.id,
            gen: deck_gen,
            load: CueLoad::start(source, item, deck_gen, catalog, track, playing),
            cues: CueTrack::default(),
        }
    }

    pub fn is_of(&self, item: usize, deck_gen: u64, track: TrackId) -> bool {
        (self.item, self.gen, self.id) == (item, deck_gen, track)
    }

    /// Pick up what the worker has read. The text so far, and whether that's all of it.
    pub fn poll(&mut self) -> (&CueTrack, bool) {
        if let Some((batches, all)) = self.load.as_mut().map(CueLoad::take) {
            batches.into_iter().for_each(|b| self.cues.extend(b));
            if all {
                self.load = None;
            }
        }
        (&self.cues, self.load.is_none())
    }
}

impl Drop for CueLoad {
    /// **Dropping the load cancels the read.** This is the whole cancellation design: a
    /// nav, a track switch, or a deck rebuild just replaces/clears the `Option`, and the
    /// worker aborts inside libav's blocking I/O rather than chewing through 20 GB of a
    /// film nobody is watching any more. Nothing has to remember to call anything.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// The track id that stands for a transcription's cues: no file's track has it.
const TRANSCRIBED: u64 = u64::MAX;

/// Playback bar footprint in logical points. The inset runs from the bottom
/// of the window to just above the bar, including the gap below the text.
#[derive(Clone, Copy, Debug)]
pub struct MovieBar {
    pub left: f32,
    pub right: f32,
    pub inset: f32,
}

#[derive(Default)]
pub struct SubtitleEngine {
    /// What the user wants: on/off (`C`) and which track (the picker), deliberately apart —
    /// see [`SubtitleSelection`].
    pub selection: SubtitleSelection,
    pub style: SubtitleStyle,
    /// Built once on a worker; `None` until it lands.
    raster: Option<SubtitleRasterizer>,
    raster_rx: Option<Receiver<SubtitleRasterizer>>,
    /// The cues accumulated so far. `Some` but empty while a load is still filling in.
    cues: Option<CueTrack>,
    /// Set once a load has *finished*. While one is in flight, `load` is the guard that
    /// stops `ensure_loaded` from starting another.
    loaded_for: Option<TrackKey>,
    load: Option<CueLoad>,
    #[cfg(feature = "ffprobe")]
    pictures: Option<pictures::Pictures>,
    /// Bumped whenever the bitmap changes, so a shell can skip an unchanged transfer
    /// (the `thumb_gen` pattern). `0` = nothing to show.
    gen: u64,
    awaiting_picture: bool,
    bitmap: Option<SubtitleBitmap>,
    rect: Option<Rect>,
    /// Cues made here, from a transcription (task #305): which item and which version of its
    /// transcript they are, so they're rebuilt only when it grows.
    transcribed: Option<(usize, u64)>,
    /// `PB_SUBTITLE_TRACE=1` — see [`Self::trace`].
    tracing: bool,
    last_trace: Option<String>,
}

impl SubtitleEngine {
    pub fn new(selection: SubtitleSelection) -> Self {
        Self {
            selection,
            ..Default::default()
        }
    }

    /// Start from the user's persisted preferences (`C` / View ▸ Subtitles, plus the
    /// #90.4 appearance).
    ///
    /// ⚠ **Takes the whole `Settings` on purpose, not the `subtitles` bool it needs.**
    /// This is called from three places, one of which (`new_host`) builds the core from
    /// *default* settings and re-derives from the real ones afterwards — and the engine
    /// was once left off that re-derivation list, so `subtitles = true` on disk launched
    /// with captions off and the preference looked like it never saved (post-mortem bug
    /// #2). A signature that asks for the settings *object* cannot be called while
    /// forgetting a field of it; a `bool` parameter had to be remembered. Adding the
    /// style here is exactly the moment that lesson would have been re-learned.
    ///
    /// `PB_SUBTITLE_TRACE=1` additionally prints why nothing is on screen — a diagnostic
    /// only; it never turns subtitles on.
    pub fn from_settings(settings: &crate::settings::Settings) -> Self {
        Self {
            // Only the on/off half is persisted; WHICH track is a per-file, session-only
            // choice (privacy #2 -- it would be a record of what you watched).
            selection: SubtitleSelection {
                // Only the two on/off preferences are persisted; WHICH track is per-file.
                always_forced: settings.forced_subtitles,
                ..if settings.subtitles {
                    SubtitleSelection::automatic()
                } else {
                    SubtitleSelection::off()
                }
            },
            style: settings.subtitle_style.clone(),
            tracing: std::env::var_os("PB_SUBTITLE_TRACE").is_some_and(|v| v == "1"),
            ..Default::default()
        }
    }

    /// `PB_SUBTITLE_TRACE=1` prints why nothing is on screen. Deduped on the message, so a
    /// steady state prints once rather than 120×/second — the log stays readable and the
    /// tick stays free (the closure isn't even called when tracing is off).
    pub fn trace(&mut self, msg: impl FnOnce() -> String) {
        if !self.tracing {
            return;
        }
        let m = msg();
        if self.last_trace.as_deref() != Some(m.as_str()) {
            eprintln!("[subtitles] {m}");
            self.last_trace = Some(m);
        }
    }

    /// Test-only: put the engine in a "showing" state directly, so the *wiring's*
    /// clear-on-exit rules can be tested without decoding a video. The real path only
    /// gets here through `update()`.
    #[cfg(test)]
    pub fn force_showing_for_test(&mut self) {
        self.bitmap = Some(SubtitleBitmap {
            rgba: vec![255; 4],
            w: 1,
            h: 1,
            pad: 0,
        });
        self.rect = Some(Rect {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        });
        self.gen = 1;
    }

    /// Keep the PGS reader, decoded bitmap and cue timeline warm while a
    /// seek settles. Both shells interpret generation zero as no overlay.
    pub(crate) fn set_awaiting_picture(&mut self, waiting: bool) {
        self.awaiting_picture = waiting;
    }

    /// The overlay to draw, or `None`. Physical pixels.
    pub fn bitmap(&self) -> Option<&SubtitleBitmap> {
        self.bitmap.as_ref().filter(|_| !self.awaiting_picture)
    }

    /// Where to draw it, in **logical points** — what a UI toolkit positions in. The
    /// bitmap stays physical, so drawing it into this rect is what makes it Retina-sharp
    /// rather than a scaled-up blur.
    pub fn rect(&self) -> Option<Rect> {
        self.rect.filter(|_| !self.awaiting_picture)
    }

    /// Changes whenever the bitmap does; `0` = nothing showing.
    pub fn gen(&self) -> u64 {
        if self.awaiting_picture {
            0
        } else {
            self.gen
        }
    }

    /// Is a worker still doing something? Keeps the tick alive so results land promptly.
    pub fn working(&self) -> bool {
        #[cfg(feature = "ffprobe")]
        if let Some(p) = &self.pictures {
            return p.working();
        }
        self.raster_rx.is_some() || self.load.is_some()
    }

    /// Start building the rasterizer if it isn't already, and hand it over once it lands.
    ///
    /// **One `FontSystem` per process, ever.** It costs 261 ms and a lot of RAM to build
    /// (1114 faces), so the Settings preview (#90.4) borrows the engine's rather than
    /// standing up a second one — the alternative is paying that twice and holding two
    /// copies of every font for the lifetime of the app.
    ///
    /// `None` means "not yet" — the worker is running. Callers show a placeholder; nobody
    /// blocks the event loop for a quarter of a second.
    pub fn rasterizer_mut(&mut self) -> Option<&mut SubtitleRasterizer> {
        if self.raster.is_none() && self.raster_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(SubtitleRasterizer::new());
            });
            self.raster_rx = Some(rx);
        }
        // Opening Settings is not a tick, so take the result here too rather than waiting
        // for `poll` — which only runs while a video plays.
        if self.raster.is_none() {
            if let Some(rx) = &self.raster_rx {
                match rx.try_recv() {
                    Ok(r) => {
                        self.raster = Some(r);
                        self.raster_rx = None;
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => self.raster_rx = None,
                }
            }
        }
        self.raster.as_mut()
    }

    /// The track whose cues are loaded or loading, if any — what the #99 picker checks to
    /// put its checkmark on the right row.
    pub fn active_track(&self) -> Option<u64> {
        self.load
            .as_ref()
            .map(|l| l.key.1)
            .or(self.loaded_for.map(|k| k.1))
    }

    /// A track's text as far as it has been read for the screen, and whether that's all of it. `None` for
    /// another track.
    pub fn cues_of(&self, item: usize, track: u64) -> Option<(&CueTrack, bool)> {
        let key = Some((item, track));
        let all = self.loaded_for == key;
        (all || self.load.as_ref().map(|l| l.key) == key)
            .then_some(self.cues.as_ref()?)
            .map(|cues| (cues, all))
    }

    pub(crate) fn showing_pictures(&self) -> bool {
        #[cfg(feature = "ffprobe")]
        {
            self.pictures.is_some()
        }
        #[cfg(not(feature = "ffprobe"))]
        {
            false
        }
    }

    /// Drop everything for the current item — navigation, stop, a new session. The next
    /// `ensure_loaded` re-discovers. Cancels an in-flight read (see [`CueLoad::drop`]).
    pub fn clear_item(&mut self) {
        self.cues = None;
        self.loaded_for = None;
        self.load = None;
        self.transcribed = None;
        self.hide();
    }

    pub fn shows_transcribed(&self, item: usize, version: u64) -> bool {
        self.transcribed == Some((item, version))
    }

    /// Show cues made here rather than read from the file: a transcription (task #305). `version`
    /// is its transcript's, so the cues are rebuilt only when it has grown.
    pub fn show_transcribed(&mut self, item: usize, version: u64, cues: impl FnOnce() -> CueTrack) {
        if self.transcribed == Some((item, version)) {
            return;
        }
        if self.transcribed.is_none_or(|(i, _)| i != item) {
            self.clear_item();
        }
        #[cfg(feature = "ffprobe")]
        {
            self.pictures = None;
        }
        self.load = None;
        self.rasterizer_mut();
        self.cues = Some(cues());
        self.loaded_for = Some((item, TRANSCRIBED));
        self.transcribed = Some((item, version));
    }

    /// Stop showing, without forgetting the track. Idempotent — calling it every tick
    /// while nothing is showing costs one `Option` check.
    pub fn hide(&mut self) {
        // Missing geometry or clock invalidates a picture too. Rebuild it
        // at the current playhead when the presentation resumes.
        #[cfg(feature = "ffprobe")]
        if self.pictures.take().is_some() {
            self.loaded_for = None;
        }
        if self.bitmap.is_some() {
            self.bitmap = None;
            self.rect = None;
            self.gen = self.gen.wrapping_add(1).max(1);
        }
    }

    /// Kick the workers for `item` if needed. Idempotent and cheap when warm.
    ///
    /// `catalog` is the item's [`MediaTrackCatalog`] — the Details probe's, which already
    /// merges the container's own subtitle streams *and* the sidecars beside it into one
    /// id namespace. Consulting it is what lets an embedded track be selected at all
    /// (#90.2); before this, the engine did its own sidecar discovery and could not see
    /// inside the container. `None` = the probe hasn't landed yet; nothing to do but wait.
    ///
    /// `audio_language` is what `Automatic`'s forced rule matches against.
    pub fn ensure_loaded(
        &mut self,
        source: &Arc<dyn ItemSource>,
        item: usize,
        deck_gen: u64,
        catalog: Option<&MediaTrackCatalog>,
        audio_language: Option<&str>,
        media: Option<&VideoInput>,
    ) {
        // Leaving a transcription for the file's own tracks starts from nothing.
        if self.transcribed.is_some() {
            self.clear_item();
        }
        let Some(catalog) = catalog else {
            self.trace(|| "waiting: the track catalog hasn't been probed yet".into());
            return;
        };
        // The selection. `resolve_display`, not `resolve`: this is the one place that asks
        // "what goes on screen", so it is the one place the passive forced layer belongs.
        // The picker asks a different question and calls `resolve`.
        let Some(track) = self.selection.resolve_display(catalog, audio_language) else {
            let n = catalog.subtitles.tracks.len();
            self.trace(|| format!("no track resolved from {n} subtitle track(s)"));
            // Not an error — "show nothing" is a normal answer. But it must actually
            // show nothing, including forgetting a track selected a moment ago.
            self.clear_item();
            return;
        };
        let key: TrackKey = (item, track.id.local_id);
        #[cfg(feature = "ffprobe")]
        if track.capability == blaze_decode::tracks::TrackCapability::Picture {
            let forced_only = !self.selection.enabled && !track.flags.forced;
            let opacity = (self.style.opacity.clamp(0., 1.) * 255.).round() as u8;
            let stream = match catalog.locator(track.id) {
                Some(TrackLocator::FfStream(i)) => *i,
                Some(TrackLocator::DvdSubpicture(id)) => usize::from(*id),
                _ => {
                    self.clear_item();
                    return;
                }
            };
            let spec = pictures::Spec {
                deck_gen,
                stream,
                forced_only,
                opacity,
            };
            if self.loaded_for == Some(key)
                && self.pictures.as_ref().is_some_and(|p| p.spec == spec)
            {
                return;
            }
            self.clear_item();
            let Some(input) = media.cloned().or_else(|| {
                if let Some(t) = source.feature(item).and_then(|m| m.dvd.as_ref()) {
                    return Some(blaze_decode::video::VideoInput::Dvd(t.clone()));
                }
                source
                    .media_path(item)
                    .map(|p| blaze_decode::video::VideoInput::Path(p.to_owned()))
            }) else {
                return;
            };
            self.pictures = Some(pictures::Pictures::new(input, spec));
            self.loaded_for = Some(key);
            return;
        }
        #[cfg(feature = "ffprobe")]
        if self.pictures.is_some() {
            self.clear_item();
        }
        self.rasterizer_mut();
        if self.loaded_for == Some(key) {
            return;
        }
        if let Some(l) = &self.load {
            if l.key == key && l.gen == deck_gen {
                return;
            }
        }

        // Replacing the Option cancels any previous read (see `CueLoad::drop`) — a track
        // switch must not leave the old reader racing the new one.
        let Some(load) = CueLoad::start(source, item, deck_gen, catalog, track, media) else {
            self.trace(|| "the resolved track can't be read (yet)".into());
            self.clear_item(); // nor may another one stay up in its place
            return;
        };
        let (name, codec) = (track.language.clone(), track.codec_raw.clone());
        self.trace(|| format!("loading track {} ({name:?}, {codec})", key.1));
        // Some, not None: a load that has started but delivered nothing yet is a real,
        // distinct state from "no track". `update` reads it as "no cue right now".
        self.cues = Some(CueTrack::default());
        self.loaded_for = None;
        self.load = Some(load);
    }

    /// Whether a track is drawn here now, even if nobody is saying anything. The system's player must not draw its
    /// own on top of it.
    pub fn draws(&self) -> bool {
        self.cues.is_some() || self.pictures_on()
    }

    #[cfg(feature = "ffprobe")]
    fn pictures_on(&self) -> bool {
        self.pictures.is_some()
    }

    #[cfg(not(feature = "ffprobe"))]
    fn pictures_on(&self) -> bool {
        false
    }

    /// Pick up whatever the workers produced. Call each tick.
    pub fn poll(&mut self, deck_gen: u64) {
        if let Some(rx) = &self.raster_rx {
            match rx.try_recv() {
                Ok(r) => {
                    self.raster = Some(r);
                    self.raster_rx = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.raster_rx = None, // worker died
            }
        }

        let Some(load) = &mut self.load else { return };

        // The staleness rule, applied to the load rather than to each message: a deck
        // rebuild reassigned the indices, so this load names a different file now.
        if load.gen != deck_gen {
            let g = load.gen;
            self.trace(|| format!("dropped a stale load (gen {g}, deck {deck_gen})"));
            self.clear_item();
            return;
        }

        // Drain everything waiting — a fast reader can deliver several batches between
        // two ticks, and leaving them queued would make cues lag the playhead for no
        // reason.
        let (batches, finished) = load.take();

        let key = load.key;
        if !batches.is_empty() {
            let cues = self.cues.get_or_insert_with(CueTrack::default);
            for b in batches {
                cues.extend(b);
            }
            let n = cues.len();
            self.trace(|| format!("track {} now has {n} cue(s)", key.1));
        }
        if finished {
            self.loaded_for = Some(key);
            self.load = None;
        }
    }

    /// Rebuild the overlay for playback position `t`. Returns true if the bitmap or its placement changed.
    ///
    /// `viewport` and `video` are **physical px**; `scale` converts the placement to the
    /// logical points a UI toolkit wants.
    pub fn update(
        &mut self,
        t: Duration,
        viewport: (f32, f32),
        video: Rect,
        bar: Option<MovieBar>,
        scale: f32,
    ) -> bool {
        let before = self.gen;
        #[cfg(feature = "ffprobe")]
        if let Some(pictures) = self.pictures.as_mut() {
            let changed = pictures.update(t, &mut self.bitmap);
            let rect = pictures.placement(video, viewport, scale, bar, self.style.picture_scale);
            if changed || self.rect != rect {
                self.rect = rect;
                self.gen = self.gen.wrapping_add(1).max(1);
            }
            return self.gen != before;
        }
        // The only cue load that can survive Off is a matching forced track.
        if !self.selection.enabled
            && !(self.selection.always_forced && self.active_track().is_some())
        {
            self.hide();
            return self.gen != before;
        }
        if self.cues.is_none() || self.raster.is_none() {
            let (c, r) = (self.cues.is_some(), self.raster.is_some());
            self.trace(|| format!("waiting: cues={c} rasterizer={r}"));
            self.hide();
            return self.gen != before;
        }
        // `Some` but empty is NOT a wait state — it is a load that has started and not
        // reached this part of the film yet, which reads the same as "no cue right now".
        let cues = self.cues.as_ref().expect("checked above");

        // Every active cue's lines, stacked in source order (overlaps are kept, #90.2) —
        // except that two active cues with *identical text* are drawn once.
        //
        // Overlaps are deliberately preserved because authors really do run a sign and a
        // line of dialogue together. But identical text is different in kind: two such
        // cues can only differ in position, and we deliberately do not honour ASS
        // positioning, so drawing both is guaranteed-wrong rather than merely
        // probably-wrong — it is literal double vision.
        //
        // Not hypothetical: a Half-SBS 3D rip authors every subtitle **twice**, once per
        // eye, identical but for `MarginL`/`MarginR` (`4,964` vs `964,4`). Verified with
        // ffmpeg — the file really does carry 4718 lines for ~2359 subtitles.
        let mut seen: Vec<&[String]> = Vec::new();
        let lines: Vec<String> = cues
            .active_at(t)
            .filter(|c| {
                let fresh = !seen.contains(&c.lines.as_slice());
                if fresh {
                    seen.push(&c.lines);
                }
                fresh
            })
            .flat_map(|c| c.lines.iter().cloned())
            .collect();
        if lines.is_empty() {
            self.hide();
            return self.gen != before;
        }

        let params = self.style.to_params(viewport);
        // The rasterizer caches on (text, params), so an unchanged cue costs a compare —
        // this is safe to call every tick even though it only *works* on a change.
        let raster = self.raster.as_mut().expect("checked above");
        let Some(bmp) = raster.render(&lines, &params) else {
            self.trace(|| format!("the rasterizer drew nothing for {lines:?}"));
            self.hide();
            return self.gen != before;
        };
        let (bw, bh, bpad) = (bmp.w, bmp.h, bmp.pad);
        let changed = self.bitmap.as_ref() != Some(bmp);
        if changed {
            self.bitmap = Some(bmp.clone());
            self.gen = self.gen.wrapping_add(1).max(1);
            self.trace(|| format!("drew {bw}x{bh} at {t:?}: {lines:?}"));
        }
        // Place in physical px, then hand the shell logical points.
        // `bpad` is what keeps a drop shadow from shoving the text upward: placement
        // anchors the TEXT's box, not the bitmap the decoration inflated.
        // Captions are centred. A short cue can sit beside a corner-aligned
        // bar on a wide screen. Test the current cue, even on its first frame.
        let s = scale.max(0.01);
        let left = ((viewport.0 - bw as f32) * 0.5).max(0.);
        let controls_h = bar
            .filter(|bar| bar.left * s < left + bw as f32 && bar.right * s > left)
            .map_or(0., |bar| bar.inset * s);
        let px = place(
            viewport,
            video,
            (bw as f32, bh as f32),
            bpad as f32,
            &self.style,
            controls_h,
        );
        let rect = Rect {
            x: px.x / s,
            y: px.y / s,
            w: px.w / s,
            h: px.h / s,
        };
        if self.rect != Some(rect) {
            self.rect = Some(rect);
            self.trace(|| {
                format!(
                    "placed at {rect:?} pts (video {video:?} px, viewport {viewport:?} px, scale {s})"
                )
            });
            // A move with no repaint still needs the shell to reposition.
            if !changed {
                self.gen = self.gen.wrapping_add(1).max(1);
            }
        }
        self.gen != before
    }
}

/// The worker's job: read one track's cues and send them, in batches, until done or
/// cancelled.
///
/// The two tiers meet here and nowhere else — a sidecar is one batch, an embedded stream
/// is many — and both hand over the same [`SubtitleCue`], normalized by the same
/// [`CueTrack`]. Everything downstream is tier-blind.
///
/// Read-only and RAM-only (privacy #2): the bytes are parsed and dropped, and nothing
/// about which subtitle was shown is remembered.
#[allow(clippy::too_many_arguments)]
fn stream_cues(
    source: &dyn ItemSource,
    item: usize,
    locator: &TrackLocator,
    codec_raw: &str,
    video_fps: Option<f64>,
    forced: bool,
    // Only the embedded tier reads these, and it only exists with `ffprobe`. A build
    // without it still serves sidecars — which is a real configuration (`--no-ffvideo`),
    // not a hypothetical.
    #[cfg_attr(not(feature = "ffprobe"), allow(unused_variables))] film: Option<VideoInput>,
    #[cfg_attr(not(feature = "ffprobe"), allow(unused_variables))] cancel: Arc<AtomicBool>,
    tx: &std::sync::mpsc::Sender<Vec<SubtitleCue>>,
) {
    match locator {
        // Beside the file. Parsed in Rust, never through FFmpeg — which is also what
        // makes sidecars work on Windows, whose trimmed FFmpeg has no srt/webvtt/ass
        // *demuxer* and so cannot open a standalone `.srt` at all (task #100.8).
        TrackLocator::Sidecar(origin) => {
            let Some(bytes) = read_sidecar(source, item, origin) else {
                return;
            };
            let text = crate::sidecar::decode_sidecar_text(&bytes);
            let mut cues = crate::cues::parse_sidecar(&text, codec_raw, video_fps);
            for c in &mut cues {
                c.forced = forced;
            }
            let _ = tx.send(cues);
        }

        // Inside the container (#90.2).
        #[cfg(feature = "ffprobe")]
        TrackLocator::FfStream(index) => {
            // A path, or the bytes of a film in an archive that's playing. `CueLoad::start`
            // never has one unpacked for this.
            let Some(input) = film else {
                return;
            };
            let mut order = 0usize;
            let _ = blaze_decode::ff_stream_subtitle_cues(&input, *index, cancel, |batch| {
                let mut cues = crate::cues::text_cues_to_cues(batch, order);
                order += cues.len();
                for c in &mut cues {
                    c.forced = forced;
                }
                // A closed channel means the engine dropped the load — stop reading.
                // This is the second half of `CueLoad::drop`'s cancellation: the flag
                // aborts a blocking read, this ends a running one.
                tx.send(cues).is_ok()
            });
        }

        // MF/AVFoundation stream locators carry no text we can read, and a bitmap track
        // never resolves in the first place. Nothing to do.
        _ => {}
    }
}

/// Text is far smaller, and so are the pictures of a whole film.
const LARGEST_SIDECAR: u64 = 256 << 20;

/// Read a sidecar back through the source that found it — never by building a path
/// ourselves, so the source's own containment rules still apply.
pub(crate) fn read_sidecar(
    source: &dyn ItemSource,
    item: usize,
    origin: &blaze_decode::tracks::SidecarOrigin,
) -> Option<Vec<u8>> {
    use blaze_decode::tracks::SidecarOrigin;
    let name = match origin {
        SidecarOrigin::Path(p) if source.beside(item).is_some() => {
            p.file_name()?.to_str()?.to_string()
        }
        SidecarOrigin::Path(as_offered) => as_offered.to_str()?.to_string(),
        SidecarOrigin::ArchiveEntry { entry, .. } => entry.clone(),
    };
    source.sibling_bytes(item, &name, LARGEST_SIDECAR).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cues::SubtitleCue;

    fn cue_track() -> CueTrack {
        CueTrack::from_cues(vec![SubtitleCue {
            start: Duration::from_secs(1),
            end: Duration::from_secs(2),
            lines: vec!["Hello there".into()],
            forced: false,
            source_order: 0,
        }])
    }

    fn viewport() -> ((f32, f32), Rect) {
        (
            (1000.0, 500.0),
            Rect {
                x: 0.0,
                y: 50.0,
                w: 1000.0,
                h: 400.0,
            },
        )
    }

    #[cfg(feature = "ffprobe")]
    #[test]
    fn pgs_engine_paused_seek_resize_clear_and_cancel() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/multitrack.mkv");
        let input = blaze_decode::video::VideoInput::Path(path.clone());
        let catalog = blaze_decode::ff_probe_tracks(&input, 7).unwrap();
        let source: Arc<dyn ItemSource> = Arc::new(blaze_source::FsSource::new(vec![path]));
        let mut e = SubtitleEngine::new(SubtitleSelection::track(catalog.subtitles.tracks[2].id));
        e.style.opacity = 0.5;
        let vp = (1000., 500.);
        let video = Rect {
            x: 100.,
            y: 50.,
            w: 640.,
            h: 640.,
        };
        let load = |e: &mut SubtitleEngine, ms: u64| {
            let end = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                e.ensure_loaded(&source, 0, 7, Some(&catalog), None, None);
                e.update(Duration::from_millis(ms), vp, video, None, 2.);
                if !e.working() {
                    break;
                }
                assert!(std::time::Instant::now() < end);
                std::thread::sleep(Duration::from_millis(3));
            }
        };
        load(&mut e, 400);
        assert!(e.raster.is_none() && e.raster_rx.is_none());
        let b = e.bitmap().unwrap();
        assert_eq!((b.w, b.h), (8, 8));
        assert_eq!(b.rgba, [128; 256]);
        assert_eq!(
            e.rect(),
            Some(Rect {
                x: 190.,
                y: 165.,
                w: 40.,
                h: 40.
            })
        );
        assert!(!e.update(Duration::from_millis(401), vp, video, None, 2.));
        assert!(e.update(Duration::from_millis(402), vp, video, None, 1.));
        assert_eq!(e.rect().unwrap().w, 80.);
        // Resuming from a paused seek can move the reported time back
        // within the very same caption. Do not flash or restart the reader.
        assert!(!e.update(Duration::from_millis(370), vp, video, None, 1.));
        assert!(e.bitmap().is_some());
        assert!(!e.working());
        load(&mut e, 800);
        assert!(e.bitmap().is_none());
        load(&mut e, 300);
        assert!(e.bitmap().is_some());
        e.hide();
        load(&mut e, 300);
        assert!(e.bitmap().is_some());
        e.selection = SubtitleSelection::off();
        load(&mut e, 300);
        assert!(e.bitmap().is_none());
        assert_eq!(e.active_track(), None);
    }

    /// Off means off — and it exits before touching the rasterizer, so subtitles cost
    /// nothing at all when unused.
    #[test]
    fn off_shows_nothing_and_needs_no_rasterizer() {
        let mut e = SubtitleEngine {
            selection: SubtitleSelection::off(),
            cues: Some(cue_track()),
            ..Default::default()
        };
        let (vp, video) = viewport();
        e.update(Duration::from_millis(1500), vp, video, None, 1.0);
        assert!(e.bitmap().is_none());
        assert_eq!(e.gen(), 0);
        assert!(e.raster.is_none(), "never even built one");
    }

    /// Nothing draws until the rasterizer worker lands — a missing font system must be a
    /// late subtitle, not a panic or a stall.
    #[test]
    fn nothing_draws_before_the_rasterizer_arrives() {
        let mut e = SubtitleEngine {
            selection: SubtitleSelection::automatic(),
            cues: Some(cue_track()),
            ..Default::default()
        };
        let (vp, video) = viewport();
        assert!(!e.update(Duration::from_millis(1500), vp, video, None, 1.0));
        assert!(e.bitmap().is_none());
    }

    /// The real path: a cue in window renders, and out of window clears — with the
    /// generation bumping exactly on the transitions.
    #[test]
    fn a_cue_renders_in_its_window_and_clears_outside_it() {
        let mut e = SubtitleEngine {
            selection: SubtitleSelection::automatic(),
            cues: Some(cue_track()),
            raster: Some(SubtitleRasterizer::new()),
            ..Default::default()
        };
        let (vp, video) = viewport();

        // Before the cue: nothing.
        e.update(Duration::from_millis(500), vp, video, None, 1.0);
        assert!(e.bitmap().is_none());
        let g0 = e.gen();

        // In the cue: a bitmap and a rect appear.
        assert!(e.update(Duration::from_millis(1500), vp, video, None, 1.0));
        let b = e.bitmap().expect("drew").clone();
        assert!(b.w > 0 && b.h > 0);
        assert!(e.gen() > g0);
        let r = e.rect().expect("placed");
        assert!(r.y > 0.0 && r.bottom() <= 500.0, "on screen: {r:?}");

        // Still in the cue: unchanged, no churn.
        let g1 = e.gen();
        assert!(!e.update(Duration::from_millis(1600), vp, video, None, 1.0));
        assert_eq!(e.gen(), g1, "an unchanged cue must not bump the generation");
        assert_eq!(e.bitmap(), Some(&b));

        // Past the cue: gone.
        assert!(e.update(Duration::from_millis(2500), vp, video, None, 1.0));
        assert!(e.bitmap().is_none());
        assert!(e.gen() > g1);
    }

    #[test]
    fn movie_bar_lifts_only_overlapping_cues_at_display_scale() {
        let mut e = SubtitleEngine {
            selection: SubtitleSelection::automatic(),
            cues: Some(cue_track()),
            raster: Some(SubtitleRasterizer::new()),
            ..Default::default()
        };
        let (vp, video) = viewport();
        let t = Duration::from_millis(1500);
        e.update(t, vp, video, None, 2.0);
        let original = e.rect().unwrap();
        let mut bar = MovieBar {
            left: 0.,
            right: 12.,
            inset: 104.,
        };
        assert!(!e.update(t, vp, video, Some(bar), 2.0), "off to the side");
        bar.right = vp.0 / 2.;
        assert!(e.update(t, vp, video, Some(bar), 2.0));
        let raised = e.rect().unwrap();
        let pad = e.bitmap().unwrap().pad as f32 / 2.;
        assert!(raised.y < original.y);
        assert!((raised.bottom() - pad - (vp.1 / 2. - bar.inset)).abs() < 0.01);
        assert!(!e.update(t, vp, video, Some(bar), 2.0));
        assert!(e.update(t, vp, video, None, 2.0));
        assert_eq!(e.rect(), Some(original));
    }

    /// The rect is in logical points while the bitmap stays physical — that ratio IS the
    /// sharpness. A 2× display gets a 2× bitmap drawn into the same point-sized rect.
    #[test]
    fn the_rect_is_logical_points_while_the_bitmap_is_physical() {
        let mut e = SubtitleEngine {
            selection: SubtitleSelection::automatic(),
            cues: Some(cue_track()),
            raster: Some(SubtitleRasterizer::new()),
            ..Default::default()
        };
        let (vp, video) = viewport();
        e.update(Duration::from_millis(1500), vp, video, None, 2.0);
        let b = e.bitmap().unwrap();
        let r = e.rect().unwrap();
        assert!(
            (r.w - b.w as f32 / 2.0).abs() < 0.01,
            "the rect is half the pixels at 2x: rect {} px {}",
            r.w,
            b.w
        );
    }

    /// A Half-SBS 3D rip authors every subtitle TWICE, once per eye — identical text,
    /// identical timing, differing only in `MarginL`/`MarginR`, which we deliberately do
    /// not honour. Drawing both is literal double vision. Verified against a real file
    /// (4718 ASS lines for ~2359 subtitles); found by looking at output, not by a test.
    #[test]
    fn two_active_cues_with_identical_text_draw_once() {
        let dup = |order| SubtitleCue {
            start: Duration::from_secs(1),
            end: Duration::from_secs(2),
            lines: vec!["The forests of Pandora...".into()],
            forced: false,
            source_order: order,
        };
        let mut e = SubtitleEngine {
            selection: SubtitleSelection::automatic(),
            cues: Some(CueTrack::from_cues(vec![dup(0), dup(1)])),
            raster: Some(SubtitleRasterizer::new()),
            ..Default::default()
        };
        let (vp, video) = viewport();
        e.update(Duration::from_millis(1500), vp, video, None, 1.0);
        let doubled = e.bitmap().expect("drew").h;

        // The same cue alone must produce the SAME bitmap — i.e. the duplicate added
        // nothing. Comparing heights is what catches a second line being stacked.
        let mut single = SubtitleEngine {
            selection: SubtitleSelection::automatic(),
            cues: Some(CueTrack::from_cues(vec![dup(0)])),
            raster: Some(SubtitleRasterizer::new()),
            ..Default::default()
        };
        single.update(Duration::from_millis(1500), vp, video, None, 1.0);
        assert_eq!(
            doubled,
            single.bitmap().expect("drew").h,
            "a duplicated cue must not stack a second copy"
        );
    }

    /// ...but a genuine overlap (a sign AND a line of dialogue) still stacks. The dedup
    /// keys on identical TEXT, not on overlapping at all — losing the sign would be the
    /// exact failure `active_at`'s overlap rule exists to prevent.
    #[test]
    fn a_genuine_overlap_still_stacks_both() {
        let cue = |text: &str, order| SubtitleCue {
            start: Duration::from_secs(1),
            end: Duration::from_secs(2),
            lines: vec![text.into()],
            forced: false,
            source_order: order,
        };
        let mut both = SubtitleEngine {
            selection: SubtitleSelection::automatic(),
            cues: Some(CueTrack::from_cues(vec![
                cue("A SIGN ON THE WALL", 0),
                cue("And a line of dialogue", 1),
            ])),
            raster: Some(SubtitleRasterizer::new()),
            ..Default::default()
        };
        let (vp, video) = viewport();
        both.update(Duration::from_millis(1500), vp, video, None, 1.0);

        let mut one = SubtitleEngine {
            selection: SubtitleSelection::automatic(),
            cues: Some(CueTrack::from_cues(vec![cue("A SIGN ON THE WALL", 0)])),
            raster: Some(SubtitleRasterizer::new()),
            ..Default::default()
        };
        one.update(Duration::from_millis(1500), vp, video, None, 1.0);
        assert!(
            both.bitmap().unwrap().h > one.bitmap().unwrap().h,
            "two different cues must stack"
        );
    }

    /// A load in flight, wired to a channel the test drives by hand — so the poll/append
    /// rules can be exercised without a worker, a container, or a clock.
    fn loading(
        key: TrackKey,
        gen: u64,
    ) -> (SubtitleEngine, std::sync::mpsc::Sender<Vec<SubtitleCue>>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let e = SubtitleEngine {
            cues: Some(CueTrack::default()),
            load: Some(CueLoad {
                key,
                gen,
                rx,
                cancel: Arc::new(AtomicBool::new(false)),
            }),
            ..Default::default()
        };
        (e, tx)
    }

    /// A catalog with no tracks yet, at `generation` — the shape the Details probe
    /// produces before anything is appended to it.
    fn empty_catalog(generation: u64) -> MediaTrackCatalog {
        use blaze_decode::tracks::{MediaBackend, TrackSet};
        MediaTrackCatalog::new(
            generation,
            MediaBackend::FFmpeg,
            TrackSet::complete(vec![]),
            TrackSet::complete(vec![]),
        )
    }

    fn cue_at(secs: u64, text: &str) -> SubtitleCue {
        SubtitleCue {
            start: Duration::from_secs(secs),
            end: Duration::from_secs(secs + 1),
            lines: vec![text.into()],
            forced: false,
            source_order: 0,
        }
    }

    #[cfg(all(feature = "ffprobe", any(windows, feature = "ffvideo")))]
    #[test]
    fn external_text_menu_seek_and_switch_back_to_pgs() {
        use crate::subtitle::{picker_choices, SubtitleChoice};
        let dir = std::env::temp_dir().join(format!("blaze-sidecars-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("movie.mkv");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../blaze-decode/tests/fixtures/video/multitrack.mkv"),
            &path,
        )
        .unwrap();
        for (ext, text) in [
            (
                "ass",
                "[Events]\nDialogue: 0,0:00:00.30,0:00:00.80,Default,,0,0,0,,Test",
            ),
            (
                "ssa",
                "[Events]\nDialogue: Marked=0,0:00:00.30,0:00:00.80,Default,,0,0,0,,Test",
            ),
            ("sub", "{1}{1}30\n{9}{24}Test"),
            ("smi", "<sync start=300><p>Test<sync start=800><p>&nbsp;"),
            ("srt", "1\n00:00:00,300 --> 00:00:00,800\nTest\n"),
            ("vtt", "WEBVTT\n\n00:00.300 --> 00:00.800\nTest\n"),
        ] {
            std::fs::write(path.with_extension(ext), text).unwrap();
        }
        let source: Arc<dyn ItemSource> = Arc::new(blaze_source::FsSource::new(vec![path]));
        let catalog = crate::media_details::probe_job(source.as_ref(), 0, 7)
            .media
            .unwrap();
        let choices = picker_choices(&catalog);
        let mut e = SubtitleEngine::default();
        let mut seen = 0;
        for track in catalog.subtitles.tracks.iter().filter(|t| t.external) {
            let pick = SubtitleChoice::Track(track.id);
            assert!(choices.contains(&pick));
            e.selection.apply(pick, &catalog);
            e.ensure_loaded(&source, 0, 7, Some(&catalog), None, None);
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while e.load.is_some() && std::time::Instant::now() < deadline {
                e.poll(7);
            }
            let cues = e.cues.as_ref().unwrap();
            for (ms, count) in [(400, 1), (900, 0), (300, 1)] {
                assert_eq!(
                    cues.active_at(Duration::from_millis(ms)).count(),
                    count,
                    "{}",
                    track.codec_raw
                );
            }
            seen += 1;
        }
        assert_eq!(seen, 6);
        let pgs = catalog
            .subtitles
            .tracks
            .iter()
            .find(|t| t.capability == blaze_decode::tracks::TrackCapability::Picture)
            .unwrap();
        e.selection.apply(SubtitleChoice::Track(pgs.id), &catalog);
        e.ensure_loaded(&source, 0, 7, Some(&catalog), None, None);
        assert!(e.cues.is_none() && e.pictures.is_some());
        let (vp, video) = viewport();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            e.update(Duration::from_millis(400), vp, video, None, 2.);
            if e.bitmap().is_some() {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(3));
        }
        e.clear_item();
        std::fs::remove_dir_all(dir).ok();
    }

    /// The whole sidecar load path over a **real** filesystem, driven the way the app
    /// drives it: a catalog with a sidecar track, resolved through `resolve_track`, read
    /// back through `ItemSource`, decoded, parsed, and delivered over the load channel.
    /// Every piece between "a file exists on disk" and "the engine has cues" is real —
    /// the parts a fake source would paper over.
    #[test]
    fn a_real_srt_beside_a_real_video_loads_end_to_end() {
        let dir = std::env::temp_dir().join(format!("blaze-sub-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let video = dir.join("Show.S01E01.1080p.mkv");
        std::fs::write(&video, b"not a real mkv, never decoded").unwrap();
        std::fs::write(
            dir.join("Show.S01E01.1080p.eng.srt"),
            "1\n00:00:01,000 --> 00:00:02,000\nHello there\n",
        )
        .unwrap();

        let source: Arc<dyn ItemSource> = Arc::new(blaze_source::FsSource::new(vec![video]));
        // The catalog the Details probe would have built, sidecars and all.
        let found = crate::sidecar::discover(source.as_ref(), 0);
        assert_eq!(found.len(), 1, "the .srt is discovered");
        let mut catalog = empty_catalog(7);
        let mut next = 0u64;
        for (track, locator) in crate::sidecar::sidecar_tracks(&found, 7, &mut next) {
            let id = track.id.local_id;
            catalog.subtitles.tracks.push(track);
            catalog.set_locator(id, locator);
        }

        let mut e = SubtitleEngine {
            selection: SubtitleSelection::automatic(),
            ..Default::default()
        };
        e.ensure_loaded(&source, 0, 7, Some(&catalog), Some("en"), None);
        assert!(e.load.is_some(), "a load was started");

        // Wait for the worker rather than sleeping a magic number.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while e.load.is_some() && std::time::Instant::now() < deadline {
            e.poll(7);
        }
        assert_eq!(e.loaded_for, Some((0, 0)), "the load finished");
        let track = e.cues.as_ref().expect("cues");
        assert_eq!(track.len(), 1);
        let cue = track.active_at(Duration::from_millis(1500)).next().unwrap();
        assert_eq!(cue.lines, vec!["Hello there".to_string()]);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn clear_item_forgets_the_track_and_hides() {
        let mut e = SubtitleEngine {
            selection: SubtitleSelection::automatic(),
            cues: Some(cue_track()),
            loaded_for: Some((3, 0)),
            raster: Some(SubtitleRasterizer::new()),
            ..Default::default()
        };
        let (vp, video) = viewport();
        e.update(Duration::from_millis(1500), vp, video, None, 1.0);
        assert!(e.bitmap().is_some());
        e.clear_item();
        assert!(e.bitmap().is_none());
        assert!(e.cues.is_none());
        assert_eq!(e.loaded_for, None);
    }

    /// A load that outlives a deck rebuild describes a different file at that index —
    /// dropped, the same rule the Details probe applies.
    #[test]
    fn a_cue_load_landing_after_a_deck_rebuild_is_dropped() {
        let (mut e, tx) = loading((1, 0), 3);
        tx.send(vec![cue_at(1, "Hello there")]).unwrap();
        e.poll(4); // the deck was rebuilt while the worker ran
        assert!(e.cues.is_none(), "a stale load must not be installed");
        assert_eq!(e.loaded_for, None);
        assert!(e.load.is_none(), "and the read is cancelled");
    }

    /// Cues arrive in **batches** and accumulate — this is what lets an embedded stream
    /// show its first cue in under a second instead of after a 39 s full-container walk.
    #[test]
    fn streamed_batches_accumulate_and_stay_ordered() {
        let (mut e, tx) = loading((1, 2), 3);

        tx.send(vec![cue_at(1, "first")]).unwrap();
        e.poll(3);
        assert_eq!(e.cues.as_ref().unwrap().len(), 1, "usable before it's done");
        assert!(e.working(), "still reading");
        assert_eq!(e.loaded_for, None, "not finished, so not marked loaded");

        tx.send(vec![cue_at(2, "second"), cue_at(3, "third")])
            .unwrap();
        e.poll(3);
        assert_eq!(e.cues.as_ref().unwrap().len(), 3);

        // Dropping the sender is the worker finishing.
        drop(tx);
        e.poll(3);
        assert_eq!(e.loaded_for, Some((1, 2)));
        assert!(!e.working());

        let cues = e.cues.as_ref().unwrap();
        let texts: Vec<&str> = cues.cues().iter().map(|c| c.lines[0].as_str()).collect();
        assert_eq!(texts, ["first", "second", "third"], "presentation order");
    }

    /// Several batches can queue between two ticks; the poll must take them all, or cues
    /// lag the playhead for no reason.
    #[test]
    fn one_poll_drains_every_queued_batch() {
        let (mut e, tx) = loading((1, 0), 3);
        for i in 0..5 {
            tx.send(vec![cue_at(i, "x")]).unwrap();
        }
        e.poll(3);
        assert_eq!(e.cues.as_ref().unwrap().len(), 5);
    }

    /// Dropping the load cancels the read — the whole cancellation design. A nav or a
    /// track switch must not leave a worker walking 20 GB of a film nobody is watching.
    #[test]
    fn dropping_a_load_cancels_the_read() {
        let (mut e, _tx) = loading((1, 0), 3);
        let cancel = Arc::clone(&e.load.as_ref().unwrap().cancel);
        assert!(!cancel.load(Ordering::Relaxed));
        e.clear_item();
        assert!(
            cancel.load(Ordering::Relaxed),
            "clear_item must cancel the in-flight read"
        );
    }

    /// A track switch (#99's `Shift+C`) restarts the load even though the item didn't
    /// change — which is why the key is (item, track), not item.
    #[test]
    fn switching_track_on_the_same_item_restarts_the_load() {
        let (mut e, _tx) = loading((1, 0), 3);
        let old = Arc::clone(&e.load.as_ref().unwrap().cancel);

        let dir = std::env::temp_dir().join(format!("blaze-sub-sw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let video = dir.join("Clip.mkv");
        std::fs::write(&video, b"x").unwrap();
        std::fs::write(
            dir.join("Clip.fr.srt"),
            "1\n00:00:01,000 --> 00:00:02,000\nBonjour\n",
        )
        .unwrap();
        let source: Arc<dyn ItemSource> = Arc::new(blaze_source::FsSource::new(vec![video]));
        let found = crate::sidecar::discover(source.as_ref(), 0);
        let mut catalog = empty_catalog(3);
        let mut next = 9u64; // a different local_id than the load in flight
        for (track, locator) in crate::sidecar::sidecar_tracks(&found, 3, &mut next) {
            let id = track.id.local_id;
            catalog.subtitles.tracks.push(track);
            catalog.set_locator(id, locator);
        }
        e.selection = SubtitleSelection::track(catalog.subtitles.tracks[0].id);
        e.ensure_loaded(&source, 1, 3, Some(&catalog), Some("en"), None);

        assert!(old.load(Ordering::Relaxed), "the old read is cancelled");
        assert_eq!(
            e.load.as_ref().unwrap().key,
            (1, 9),
            "and the new one started"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Resolving to nothing must forget a track that *was* showing — the "one exit that
    /// clears" rule, applied to selection rather than to the tick.
    #[test]
    fn resolving_to_no_track_forgets_the_previous_one() {
        let source: Arc<dyn ItemSource> = Arc::new(blaze_source::FsSource::new(vec![]));
        let mut e = SubtitleEngine {
            selection: SubtitleSelection::automatic(),
            cues: Some(cue_track()),
            loaded_for: Some((0, 0)),
            ..Default::default()
        };
        // An empty catalog resolves to nothing.
        let catalog = empty_catalog(0);
        e.ensure_loaded(&source, 0, 0, Some(&catalog), Some("en"), None);
        assert!(e.cues.is_none());
        assert_eq!(e.loaded_for, None);
    }

    /// On the Mac an MP4's tracks come from AVFoundation, which doesn't hand over the text of its subtitles. They
    /// were in the menu, and nothing showed.
    #[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
    #[test]
    fn subtitles_inside_an_mp4_show() {
        let film = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/multitrack.mp4");
        let source: Arc<dyn ItemSource> = Arc::new(blaze_source::FsSource::new(vec![film]));
        let catalog = crate::media_details::probe_job(source.as_ref(), 0, 1).media;
        let catalog = catalog.unwrap();
        assert!(catalog.subtitles.tracks.len() > 1, "{catalog:?}");
        let ids: std::collections::HashSet<_> = catalog.tracks().map(|t| t.id).collect();
        assert_eq!(ids.len(), catalog.tracks().count(), "each has its own id");
        for track in &catalog.subtitles.tracks {
            let mut e = SubtitleEngine {
                selection: SubtitleSelection::track(track.id),
                ..Default::default()
            };
            let end = std::time::Instant::now() + Duration::from_secs(20);
            while e.loaded_for.is_none() {
                assert!(std::time::Instant::now() < end);
                e.ensure_loaded(&source, 0, 1, Some(&catalog), None, None);
                e.poll(1);
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(e.cues.is_some_and(|c| !c.is_empty()), "{track:?}");
        }
    }

    /// Subtitles inside a film in an archive come from the bytes that play, once it plays. It's never unpacked
    /// for them.
    #[cfg(feature = "ffprobe")]
    #[test]
    fn subtitles_inside_a_film_in_an_archive_come_from_what_plays() {
        struct Packed;
        impl ItemSource for Packed {
            fn len(&self) -> usize {
                1
            }
            fn name(&self, _: usize) -> &str {
                "f.mkv"
            }
            fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
                panic!("unpacked once more")
            }
        }
        const FILM: &[u8] =
            include_bytes!("../../blaze-decode/tests/fixtures/video/multitrack.mkv");
        let film = VideoInput::Bytes {
            data: Arc::new(FILM.to_vec()),
            name: "f.mkv".into(),
        };
        let catalog = blaze_decode::ff_probe_tracks(&film, 1).unwrap();
        let source: Arc<dyn ItemSource> = Arc::new(Packed);
        let text = catalog.subtitles.tracks.iter();
        let mut text = text.filter(|t| t.capability.is_renderable_text());
        let mut e = SubtitleEngine {
            selection: SubtitleSelection::track(text.next().unwrap().id),
            ..Default::default()
        };
        e.ensure_loaded(&source, 0, 1, Some(&catalog), None, None);
        assert!(
            e.load.is_none() && e.loaded_for.is_none(),
            "not playing yet"
        );
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while e.loaded_for.is_none() {
            assert!(std::time::Instant::now() < end);
            e.ensure_loaded(&source, 0, 1, Some(&catalog), None, Some(&film));
            e.poll(1);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!e.cues.as_ref().unwrap().is_empty());
    }

    /// No catalog yet is a wait, not a decision: it must not clear cues that are already
    /// good, and must not start a load it cannot aim.
    #[test]
    fn no_catalog_yet_starts_nothing() {
        let source: Arc<dyn ItemSource> = Arc::new(blaze_source::FsSource::new(vec![]));
        let mut e = SubtitleEngine {
            selection: SubtitleSelection::automatic(),
            ..Default::default()
        };
        e.ensure_loaded(&source, 0, 0, None, None, None);
        assert!(e.load.is_none());
        assert!(e.cues.is_none());
    }
}
