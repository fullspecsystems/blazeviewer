//! **Frame capture** — the `AppCore` half of [`crate::frame_capture`] (task #81; the
//! two-halves rule in `docs/where-code-goes.md`).
//!
//! Reads live playback state to decide which frame a command acts on
//! ([`frame_target`](AppCore::frame_target) / the cheap [`frame_key`](AppCore::frame_key)),
//! and runs Copy Image's capture off the event loop — a video or animation frame is a decode
//! (seconds, worst case), and Copy used to run even a video's poster walk synchronously.

use super::*;
use crate::file_stamp::FileStamp;
use crate::frame_capture::{copy_pixels, CopyJob, PHOTO_CHANGED};
use crate::frame_capture::{FrameKey, FrameSource};

/// Where the item is on screen right now — cheap (no pixel clones); the one decision both
/// [`AppCore::frame_key`] and [`AppCore::frame_target`] are built from, so they can't
/// disagree.
enum FramePos {
    Still,
    Video(Duration),
    Live(Duration),
    Animation(usize),
    /// A turned 3D model: its camera and the viewport size in pixels.
    View(blaze_mesh::LiveFrame, [u32; 2]),
}

impl AppCore {
    fn frame_pos(&self, item: usize) -> FramePos {
        use crate::video::VideoSessionState as S;
        // A video with a live (or ended — its last frame stays parked) player/session. While
        // it is still opening, the poster is what's on screen: the still.
        if let Some(v) = self.video.as_ref().filter(|v| v.item() == item) {
            if !matches!(v.state(), S::Opening | S::Failed | S::Stopped) {
                let at = match v.as_session() {
                    // The presented frame's own PTS — exactly the pixels on screen.
                    Some(s) => s.session.current_pts,
                    // AVPlayer's mirrored playhead (exact once paused).
                    None => v.as_native().and_then(|p| p.position()),
                };
                if let Some(at) = at {
                    return FramePos::Video(at);
                }
            }
        }
        // `playback` belongs to the displayed item (`stop_playback` runs on every navigate).
        if let (Some(pb), Some(true)) = (
            self.playback.as_ref(),
            self.displayed_item.map(|d| d == item),
        ) {
            return if pb.kind() == blaze_decode::AnimationKind::LivePhoto {
                FramePos::Live(pb.elapsed())
            } else {
                FramePos::Animation(pb.index())
            };
        }
        if let Some((frame, size)) = self.live_view_capture(item) {
            return FramePos::View(frame, size);
        }
        FramePos::Still
    }

    /// The cache key for the frame of `item` on screen now (see [`FrameKey`]).
    pub(crate) fn frame_key(&self, item: usize) -> FrameKey {
        match self.frame_pos(item) {
            FramePos::Still => self
                .source
                .page(item)
                .map_or(FrameKey::Still, FrameKey::Page),
            FramePos::Video(at) | FramePos::Live(at) => FrameKey::Video {
                millis: at.as_millis() as u64,
            },
            FramePos::Animation(index) => FrameKey::Animation { index },
            FramePos::View(frame, [width, height]) => FrameSource::ModelView {
                frame,
                width,
                height,
            }
            .key(),
        }
    }

    /// Whether `item`'s frame is changing — a video or animation playing, or a turned model
    /// spinning or still being turned. The automatic OCR / describe runs wait for it to stop
    /// rather than chase every frame.
    pub(crate) fn frame_is_moving(&self, item: usize) -> bool {
        if self.displayed_item == Some(item) && self.live_view_moving() {
            return true;
        }
        let video = self
            .video
            .as_ref()
            .is_some_and(|v| v.item() == item && v.is_playing());
        let anim = self.playback.as_ref().is_some_and(|pb| pb.is_playing())
            && self.displayed_item == Some(item);
        video || anim
    }

    /// The frame of `item` a command acts on, frozen now (task #81). Explicit commands only —
    /// it clones the on-screen frame for animations; per-tick callers use
    /// [`frame_key`](Self::frame_key).
    pub(crate) fn frame_target(&mut self, item: usize) -> FrameSource {
        match self.frame_pos(item) {
            FramePos::Still => self
                .source
                .page(item)
                .map_or(FrameSource::Still, FrameSource::Page),
            FramePos::Video(at) => {
                let session = self.video.as_ref().and_then(|v| v.as_session());
                FrameSource::Video {
                    input: session.and_then(|s| s.media.get().cloned()),
                    at,
                    deinterlace: session.map_or(self.settings.deinterlace, |s| s.deinterlace),
                }
            }
            FramePos::Live(at) => {
                let shown = Box::new(self.shown_animation_frame());
                match self.live_motion_path(item) {
                    Some(movie) => FrameSource::LiveMotion { movie, at, shown },
                    // No movie to re-decode: the frame on screen is the best there is.
                    None => FrameSource::Animation {
                        index: 0,
                        shown,
                        native: true,
                    },
                }
            }
            FramePos::Animation(index) => {
                let shown = self.shown_animation_frame();
                // The playing frames are fitted to the screen; fitting never upscales, so a
                // frame smaller than the fit box on both axes is already full size.
                let native = self
                    .decode_fit()
                    .is_none_or(|fit| shown.width < fit.max_width && shown.height < fit.max_height);
                FrameSource::Animation {
                    index,
                    shown: Box::new(shown),
                    native,
                }
            }
            FramePos::View(frame, [width, height]) => FrameSource::ModelView {
                frame,
                width,
                height,
            },
        }
    }

    /// The in-RAM rotation a capture of `frame` bakes in: the item's own, except for a turned
    /// model's view, which is captured as the mesh is on screen (`R` turns the still only).
    pub(crate) fn capture_rotation(&self, item: usize, frame: &FrameSource) -> Rotation {
        match frame {
            FrameSource::ModelView { .. } => Rotation::default(),
            _ => self.rotations.get(&item).copied().unwrap_or_default(),
        }
    }

    fn shown_animation_frame(&self) -> blaze_decode::DecodedImage {
        let pb = self.playback.as_ref().expect("an animation is playing");
        let f = pb.current_frame();
        crate::frame_capture::rgba8_image(f.rgba.clone(), f.width, f.height, pb.codec(), pb.color())
    }

    /// Snapshot the frame and rotation at press time. Full-size decode, colour
    /// preparation and rotation all run on the existing copy worker.
    pub(super) fn copy_frame(&mut self, item: usize, frame: FrameSource) {
        if matches!(frame, FrameSource::Video { .. }) && !crate::frame_capture::CAN_CAPTURE_VIDEO {
            self.show_toast("Copying video frames isn't supported in this build");
            return;
        }
        let (source, at) = self.deck_to_read(item);
        let job = CopyJob {
            source,
            item: at,
            rot: self.capture_rotation(item, &frame),
            with_file: false,
            seen: None,
        };
        self.start_copy(job, frame);
    }

    pub(super) fn start_copy(&mut self, job: CopyJob, frame: FrameSource) {
        // An animation goes whole, unless it's turned or there's no form to paste it in.
        let whole = crate::frame_capture::CAN_COPY_ANIMATION
            && matches!(frame, FrameSource::Animation { .. })
            && job.rot == Rotation::R0
            && crate::frame_capture::may_copy_whole(job.source.as_ref(), job.item);
        let one_frame = !frame.is_still() && !whole;
        let (source, item, rot) = (Arc::clone(&job.source), job.item, job.rot);
        let (with_file, seen) = (job.with_file, job.seen);
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("blaze-frame-copy".into())
            .spawn(move || {
                crate::export_worker::lower_thread_priority();
                let stamp = || source.path(item).and_then(FileStamp::of);
                let now = stamp();
                let mut result = copy_pixels(source.as_ref(), item, &frame, rot);
                // The question was about the photo that was copied, and it can stay open for long.
                if with_file && (now != seen || stamp() != seen) {
                    result = Err(PHOTO_CHANGED.into());
                }
                let _ = tx.send((result, now));
            });
        if spawned.is_err() {
            self.show_toast("Copy failed");
            return;
        }
        // A second Copy replaces the first (its receiver drops; that worker's send fails).
        self.frame_capture.copy = Some(crate::frame_capture::CopyCapture { rx, job });
        if one_frame {
            self.show_toast("Copying frame…");
        }
    }

    /// Land a finished frame copy (called each tick).
    pub fn poll_frame_copy(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(mut copy) = self.frame_capture.copy.take() else {
            return;
        };
        let result = match copy.rx.try_recv() {
            Err(TryRecvError::Empty) => {
                self.frame_capture.copy = Some(copy);
                return;
            }
            Ok((result, stamp)) => {
                copy.job.seen = stamp;
                result
            }
            Err(TryRecvError::Disconnected) => Err("the capture worker stopped".into()),
        };
        match result {
            Ok(payload) => {
                self.write_photo(payload, copy.job, crate::frame_capture::CAN_COPY_FILE);
            }
            Err(why) if why == PHOTO_CHANGED => self.show_toast(PHOTO_CHANGED),
            Err(_) => self.copy_failed(),
        }
    }

    /// Nothing reached the clipboard, so there is nothing to ask about either.
    pub fn copy_failed(&mut self) {
        self.frame_capture.asked = None;
        self.show_toast("Copy failed");
    }

    /// Whether the question after a copy still has its photo.
    pub fn copy_question_stands(&self) -> bool {
        self.frame_capture.asked.is_some()
    }

    /// Put a copied photo on the clipboard. The original file goes along only if the person
    /// chose that, because it carries the photo's location and camera details. Until they have
    /// a remembered answer, the picture is copied and then the question comes up.
    fn write_photo(
        &mut self,
        mut payload: contract::ClipboardPayload,
        job: CopyJob,
        can_copy_file: bool,
    ) {
        use crate::settings::CopyPhoto;
        let mut ask = false;
        if let contract::ClipboardPayload::Image {
            file, animation, ..
        } = &mut payload
        {
            let include = job.with_file || self.settings.copy_photo == CopyPhoto::WithFile;
            if !(can_copy_file && include) {
                let had_file = file.take().is_some();
                // An animation is all there, and hardly ever has anything to ask about.
                ask = had_file
                    && can_copy_file
                    && animation.is_none()
                    && self.settings.copy_photo == CopyPhoto::Ask;
            }
        }
        self.effects
            .push(contract::CoreEffect::WriteClipboard(payload));
        if ask {
            self.frame_capture.asked = Some(job);
            self.effects.push(contract::CoreEffect::ShowDialog(
                contract::DialogKind::CopyPrompt,
            ));
        }
    }

    /// The answer to that question. `remember` makes it the setting. With the file, copy the
    /// same photo again: what's on the clipboard now doesn't have it.
    pub(super) fn answer_copy_prompt(&mut self, with_file: bool, remember: bool) {
        use crate::settings::CopyPhoto;
        if remember {
            self.settings.copy_photo = if with_file {
                CopyPhoto::WithFile
            } else {
                CopyPhoto::Picture
            };
            if self.persist_prefs {
                self.settings.save();
            }
        }
        if let Some(job) = self.frame_capture.asked.take().filter(|_| with_file) {
            self.start_copy(CopyJob { with_file, ..job }, FrameSource::Still);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;
    use crate::video::{VideoSessionId, VideoSessionState as S};
    use crate::video_native::{ActiveVideoBackend, NativeVideoProxy};

    /// 30 frames at 30 fps; frame k is a flat grey of RGB 16 + 8k (blaze-decode's fixture).
    fn frame_index_clip() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/frame_index.mp4")
    }

    /// A core showing the frame-index clip on the AVPlayer-style (native) route, in `state`
    /// at `at`.
    fn video_core(state: S, at: Duration) -> AppCore {
        let mut core = test_core();
        core.source = Arc::new(blaze_source::FsSource::new(vec![frame_index_clip()]));
        core.mark_resolved(0);
        let id = VideoSessionId(7);
        let mut p = NativeVideoProxy::new(0, id, true);
        p.on_state_changed(id, state);
        p.set_position(at);
        core.video = Some(ActiveVideoBackend::Native(p));
        core
    }

    fn pump(core: &mut AppCore, mut done: impl FnMut(&AppCore) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while !done(core) {
            assert!(std::time::Instant::now() < deadline, "never settled");
            core.poll_frame_copy();
            core.poll_export();
            core.poll_text_scan();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// What the next Copy puts on the clipboard: the original file, or None, and whether the
    /// question comes up after it.
    fn copied(core: &mut AppCore) -> (Option<PathBuf>, bool) {
        pump(core, |c| {
            c.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::WriteClipboard(_)))
        });
        let (mut copied, mut asked) = (None, false);
        for effect in core.effects.drain(..) {
            match effect {
                contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Image {
                    file,
                    ..
                }) => {
                    assert!(!asked, "the picture first");
                    copied = file;
                }
                contract::CoreEffect::ShowDialog(contract::DialogKind::CopyPrompt) => asked = true,
                _ => {}
            }
        }
        (copied, asked)
    }

    /// The original file leaves only for someone who chose it.
    #[test]
    fn a_copied_photo_leaves_the_file_out_until_asked_for() {
        use crate::settings::CopyPhoto::{Ask, Picture, WithFile};
        assert_eq!(crate::settings::Settings::default().copy_photo, Ask);
        let photo = |file: Option<&str>| contract::ClipboardPayload::Image {
            rgba: vec![0; 4],
            w: 1,
            h: 1,
            file: file.map(PathBuf::from),
            icc: None,
            animation: None,
        };
        // The setting, whether this system can copy a file, and whether this copy was asked to.
        for (setting, can, wanted, expected) in [
            (Ask, true, false, (false, true)),
            (Ask, true, true, (true, false)),
            (Picture, true, false, (false, false)),
            (WithFile, true, false, (true, false)),
            (Ask, false, false, (false, false)),
            (WithFile, false, true, (false, false)),
        ] {
            let mut core = test_core();
            core.settings.copy_photo = setting;
            let mut job = job(&core);
            job.with_file = wanted;
            core.write_photo(photo(Some("/p/IMG_1.jpg")), job, can);
            let (file, asked) = copied(&mut core);
            assert_eq!(
                (file.is_some(), asked),
                expected,
                "{setting:?} {can} {wanted}"
            );
        }
        // A frame of a film or a page has no file to include, so there's nothing to ask.
        let mut core = test_core();
        let job = job(&core);
        core.write_photo(photo(None), job, true);
        assert_eq!(copied(&mut core), (None, false));
    }

    fn job(core: &AppCore) -> CopyJob {
        CopyJob {
            source: Arc::clone(&core.source),
            item: 0,
            rot: Rotation::default(),
            with_file: false,
            seen: None,
        }
    }

    /// An answer holds from now on only with the box ticked. Asking for the file copies the
    /// photo in question again, even if another is on screen by then.
    #[test]
    fn the_copy_answer_is_for_that_photo_and_remembered_on_request() {
        use crate::settings::CopyPhoto::{Ask, Picture, WithFile};
        use contract::DialogResult as Answer;
        let folder = tempfile::tempdir().unwrap();
        let photos = ["1.jpg", "2.jpg"].map(|n| folder.path().join(n));
        for photo in &photos {
            let jpeg = blaze_encode::encode_jpeg_rgba8(&[90; 8 * 8 * 4], 8, 8, 90).unwrap();
            std::fs::write(photo, jpeg).unwrap();
        }
        let answer = |with_file, remember| Answer::CopyAnswered {
            with_file,
            remember,
        };
        let closed = |kind| Answer::Dismissed(Some(kind));
        // The file has to be the one that was copied, however long the question stays open.
        if crate::frame_capture::CAN_COPY_FILE {
            let mut core = test_core();
            core.persist_prefs = false;
            core.source = Arc::new(blaze_source::FsSource::new(photos.to_vec()));
            core.mark_resolved(0);
            core.presented_epoch = None; // the deck was rebuilt, and this one isn't up yet
            core.copy_image();
            assert!(core.frame_capture.copy.is_none());
            core.mark_resolved(0);
            core.copy_image();
            assert_eq!(copied(&mut core), (None, true));
            let mut other = std::fs::read(&photos[0]).unwrap();
            other.push(0);
            std::fs::write(&photos[0], other).unwrap();
            core.handle(contract::CoreEvent::DialogResolved(answer(true, false)));
            pump(&mut core, |c| {
                let nothing_copied = |e| !matches!(e, &contract::CoreEffect::WriteClipboard(_));
                assert!(c.effects.iter().all(nothing_copied));
                c.frame_capture.copy.is_none()
            });
            // And with no picture on the clipboard, there is no question.
            core.copy_image();
            assert_eq!(copied(&mut core), (None, true));
            assert!(core.copy_question_stands());
            core.copy_failed();
            assert!(!core.copy_question_stands());
        }
        for (result, setting, file) in [
            (answer(false, true), Picture, false),
            (answer(false, false), Ask, false),
            (answer(true, true), WithFile, true),
            (answer(true, false), Ask, true),
            (closed(contract::DialogKind::CopyPrompt), Ask, false),
        ] {
            let mut core = test_core();
            core.persist_prefs = false;
            core.source = Arc::new(blaze_source::FsSource::new(photos.to_vec()));
            core.mark_resolved(0);
            core.copy_image();
            let asks = crate::frame_capture::CAN_COPY_FILE;
            assert_eq!(copied(&mut core), (None, asks));
            if !asks {
                return;
            }
            core.displayed_item = Some(1); // a slideshow moved on
            core.handle(contract::CoreEvent::DialogResolved(result));
            assert_eq!(core.settings.copy_photo, setting);
            assert!(core.frame_capture.asked.is_none());
            assert_eq!(core.frame_capture.copy.is_some(), file);
            if file {
                assert_eq!(copied(&mut core), (Some(photos[0].clone()), false));
            }
        }
    }

    #[test]
    fn clipboard_late_image_cannot_overwrite_a_newer_copy_path() {
        let mut core = test_core();
        core.source = Arc::new(FsSource::new(vec![PathBuf::from("newer.jpg")]));
        core.mark_resolved(0);
        let (tx, rx) = std::sync::mpsc::channel();
        let job = job(&core);
        core.frame_capture.copy = Some(crate::frame_capture::CopyCapture { rx, job });
        core.dispatch_action(Action::CopyPath);
        let _ = tx.send((
            Ok(contract::ClipboardPayload::Image {
                rgba: vec![0; 4],
                w: 1,
                h: 1,
                file: None,
                icc: None,
                animation: None,
            }),
            None,
        ));
        core.poll_frame_copy();
        let writes: Vec<_> = core
            .effects
            .iter()
            .filter_map(|e| match e {
                contract::CoreEffect::WriteClipboard(payload) => Some(payload),
                _ => None,
            })
            .collect();
        assert!(
            matches!(writes.as_slice(), [contract::ClipboardPayload::Text {text, ..}] if text == "newer.jpg")
        );
    }

    #[test]
    fn clipboard_p3_still_keeps_rotation_and_the_file_reference() {
        let path = std::env::temp_dir().join(format!("blaze-copy-p3-{}.png", std::process::id()));
        let mut info = png::Info::with_size(2, 1);
        info.color_type = png::ColorType::Rgba;
        info.icc_profile = Some(blaze_encode::icc::display_p3_profile().into());
        let px = [180, 110, 60, 255, 32, 96, 200, 128];
        {
            let encoder =
                png::Encoder::with_info(std::fs::File::create(&path).unwrap(), info).unwrap();
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&px)
                .unwrap();
        }
        let mut core = test_core();
        core.settings.copy_photo = crate::settings::CopyPhoto::WithFile;
        core.source = Arc::new(FsSource::new(vec![path.clone()]));
        core.mark_resolved(0);
        core.rotations.insert(0, Rotation::R90);
        core.copy_image();
        assert!(
            core.frame_capture.copy.is_some(),
            "full resolution copy must leave the event loop"
        );
        pump(&mut core, |c| c.frame_capture.copy.is_none());
        std::fs::remove_file(&path).unwrap();
        let payload = core
            .effects
            .iter()
            .find_map(|effect| match effect {
                contract::CoreEffect::WriteClipboard(p) => Some(p),
                _ => None,
            })
            .unwrap();
        let contract::ClipboardPayload::Image {
            rgba,
            w,
            h,
            file,
            icc,
            animation,
        } = payload
        else {
            panic!("image expected")
        };
        assert_eq!((*w, *h), (1, 2));
        assert!(animation.is_none());
        let offered = crate::frame_capture::CAN_COPY_FILE.then_some(&path);
        assert_eq!(file.as_ref(), offered);
        if cfg!(any(windows, target_os = "macos")) {
            assert_eq!(rgba, &px);
            let profile = icc.as_deref().expect("P3 profile");
            assert!(blaze_decode::ColorTransform::from_icc(profile).matrix[0][0] > 1.15);
        } else {
            assert!(icc.is_none());
            assert!(rgba[0] > 180 && rgba[1] < 110 && rgba[2] < 60);
            assert_eq!(rgba[7], 128);
        }
    }

    /// Task #282: a GIF goes whole beside its picture on Windows and the Mac. An animated PNG goes
    /// whole only on the Mac: Windows has no clipboard format other apps would take one in.
    #[test]
    fn copying_an_animation_takes_all_of_it_where_apps_can_paste_one() {
        let dir = std::env::temp_dir().join(format!("blaze-copy-anim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Two 1×1 frames, each with a color table of its own.
        let mut gif = b"GIF89a\x01\0\x01\0\x80\0\0\xFF\0\0\0\0\xFF".to_vec();
        gif.extend_from_slice(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\0\0\0");
        for _ in 0..2 {
            gif.extend_from_slice(b"\x21\xF9\x04\0\x32\0\0\0");
            gif.extend_from_slice(b"\x2C\0\0\0\0\x01\0\x01\0\x80\x01\x02\x03\x04\x05\x06");
            gif.extend_from_slice(b"\x02\x02\x44\x01\0");
        }
        gif.push(0x3B);
        let mut apng = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut apng, 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_animated(2, 0).unwrap();
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[255, 0, 0, 255]).unwrap();
            writer.write_image_data(&[0, 0, 255, 255]).unwrap();
        }
        let copied = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            let mut core = test_core();
            core.source = Arc::new(FsSource::new(vec![path]));
            core.mark_resolved(0);
            core.copy_image();
            pump(&mut core, |c| c.frame_capture.copy.is_none());
            core.effects.iter().find_map(|effect| match effect {
                contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Image {
                    animation,
                    ..
                }) => Some(animation.as_ref().map(|(kind, bytes)| (*kind, bytes.len()))),
                _ => None,
            })
        };
        let gif_copy = copied("a.gif", &gif);
        let png_copy = copied("b.png", &apng);
        std::fs::remove_dir_all(&dir).unwrap();
        use blaze_decode::AnimationKind::{Apng, Gif};
        let mac = cfg!(target_os = "macos");
        let gif_goes = cfg!(any(windows, target_os = "macos"));
        assert_eq!(gif_copy, Some(gif_goes.then_some((Gif, gif.len()))));
        assert!(
            matches!(png_copy, Some(Some((Apng, _)))) == mac,
            "{png_copy:?}"
        );
        assert!(png_copy.is_some(), "the picture is copied either way");
    }

    fn mean_red(rgba: &[u8]) -> f32 {
        let px = rgba.chunks_exact(4);
        let n = px.len() as f32;
        px.map(|p| p[0] as f32).sum::<f32>() / n
    }

    /// A change in Settings is for the next film. Until then a copy is as the picture on screen, with its combs or without.
    #[test]
    fn a_copied_frame_is_deinterlaced_if_its_film_is() {
        let mut core = test_core();
        let _io = crate::app_core_impl::video::tests::play_a_session(&mut core);
        for plays in [true, false] {
            core.session_mut().unwrap().deinterlace = plays;
            core.settings.deinterlace = !plays;
            let copied = core.frame_target(0);
            assert!(
                matches!(copied, FrameSource::Video { deinterlace, .. } if deinterlace == plays)
            );
        }
    }

    #[test]
    fn the_frozen_frame_follows_the_player() {
        let at = Duration::from_millis(1234);
        let mut core = video_core(S::Paused, at);
        assert_eq!(core.frame_key(0), FrameKey::Video { millis: 1234 });
        assert!(!core.frame_is_moving(0));
        assert!(matches!(core.frame_target(0), FrameSource::Video { at: a, .. } if a == at));

        // Playing: still a frame (the one at the keypress), but a moving one.
        let core = video_core(S::Playing, at);
        assert!(core.frame_is_moving(0));
        // Still opening: the poster is on screen — the still.
        let core = video_core(S::Opening, at);
        assert_eq!(core.frame_key(0), FrameKey::Still);
        // Another item's player doesn't count.
        let mut core = video_core(S::Paused, at);
        core.source = Arc::new(blaze_source::FsSource::new(vec![
            frame_index_clip(),
            frame_index_clip(),
        ]));
        core.mark_resolved(1);
        assert_eq!(core.frame_key(1), FrameKey::Still);
    }

    /// Copy on a video never blocks the event loop — even the poster is captured on a
    /// worker (the poster walk used to run synchronously, for up to 15 s).
    #[test]
    fn copy_on_a_video_captures_off_the_event_loop() {
        let mut core = test_core();
        core.source = Arc::new(blaze_source::FsSource::new(vec![frame_index_clip()]));
        core.mark_resolved(0);
        core.copy_image();
        assert!(core.frame_capture.copy.is_some(), "a capture is in flight");
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::WriteClipboard(_))),
            "nothing written synchronously"
        );
    }

    /// The paused frame is what lands on the clipboard — image only (no video file).
    #[cfg(feature = "ffvideo")]
    #[test]
    fn copy_on_a_paused_video_copies_the_frame_on_screen() {
        let mut core = video_core(S::Paused, Duration::from_secs_f64(20.0 / 30.0));
        core.copy_image();
        pump(&mut core, |c| c.frame_capture.copy.is_none());
        let copied = core.effects.iter().find_map(|e| match e {
            contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Image {
                rgba,
                w,
                h,
                file,
                ..
            }) => Some((rgba.clone(), *w, *h, file.clone())),
            _ => None,
        });
        let (rgba, w, h, file) = copied.expect("a clipboard write");
        assert_eq!((w, h), (64, 48), "full resolution");
        assert!(file.is_none(), "image only — not the movie file");
        let red = mean_red(&rgba);
        assert!((red - 176.0).abs() < 4.0, "frame 20 (grey 176), got {red}");
    }

    /// A reading cached from the still (or another frame) is never served for the paused
    /// frame: Copy Text starts a fresh read of the frame on screen.
    #[test]
    fn copy_text_reads_the_frame_on_screen_not_another_frames_cache() {
        let mut core = video_core(S::Paused, Duration::from_secs(1));
        core.recognized_text.insert(
            0,
            crate::app_core_impl::test_support::text_result(&[], &["poster text"]),
        );
        core.copy_image_text();
        let scan = core.text_scan.as_ref().expect("a fresh read");
        assert_eq!(scan.frame, FrameKey::Video { millis: 1000 });
        assert!(scan.copy_when_done);
        assert!(
            !core.recognized_text.contains_key(&0),
            "the other frame's text is dropped, not shown as this frame's"
        );
        assert!(
            crate::app_core_impl::test_support::clipboard_text_effects(&core).is_empty(),
            "the poster's text was not copied"
        );
    }

    /// The automatic read (Text tab open) waits for playback to stop, then reads the
    /// paused frame once.
    #[test]
    fn the_automatic_text_read_waits_for_playback_to_stop() {
        let mut core = video_core(S::Playing, Duration::from_secs(1));
        core.ensure_text_scan();
        assert!(core.text_scan.is_none(), "not while playing");
        let mut core = video_core(S::Paused, Duration::from_secs(1));
        core.ensure_text_scan();
        assert_eq!(
            core.text_scan.as_ref().map(|s| s.frame),
            Some(FrameKey::Video { millis: 1000 })
        );
    }

    /// An animation's current frame: keyed by index, used as shown when it's full size.
    #[test]
    fn an_animation_frame_is_the_one_on_screen() {
        let frame = |v: u8| blaze_decode::AnimFrame {
            rgba: [v, v, v, 255].repeat(4),
            width: 2,
            height: 2,
            delay: Duration::from_millis(100),
        };
        let anim = blaze_decode::Animation {
            kind: blaze_decode::AnimationKind::Gif,
            width: 2,
            height: 2,
            frames: vec![frame(10), frame(20), frame(30)],
            loop_count: 0,
            codec: "GIF",
            color: blaze_decode::ColorTransform::srgb(),
            truncated: false,
        };
        let mut core = test_core();
        core.source = Arc::new(blaze_source::FsSource::new(vec![PathBuf::from("/x/a.gif")]));
        core.mark_resolved(0);
        let mut pb = crate::animation::Playback::new(anim, false);
        pb.step(1);
        core.playback = Some(pb);
        assert_eq!(core.frame_key(0), FrameKey::Animation { index: 1 });
        let FrameSource::Animation {
            index,
            shown,
            native,
        } = core.frame_target(0)
        else {
            panic!("an animation frame")
        };
        assert_eq!((index, native), (1, true), "2×2 is under any fit box");
        assert_eq!(shown.pixels[0], 20);
        // Copy lands that frame (no file read needed — it is native size).
        core.copy_image();
        pump(&mut core, |c| c.frame_capture.copy.is_none());
        let red = core.effects.iter().find_map(|e| match e {
            contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Image {
                rgba,
                ..
            }) => Some(mean_red(rgba)),
            _ => None,
        });
        assert_eq!(red, Some(20.0));
    }

    /// A GIF of three frames of one pixel, each its own grey, with a comment in it.
    #[cfg(target_os = "macos")]
    fn write_gif(path: &Path) {
        let mut bytes = b"GIF89a\x01\0\x01\0\0\0\0".to_vec();
        for grey in [10, 90, 200] {
            bytes.extend(b"\x21\xF9\x04\0\x32\0\0\0\x2C\0\0\0\0\x01\0\x01\0\x80");
            bytes.extend([grey, grey, grey, 0, 0, 0]);
            bytes.extend(b"\x02\x02\x44\x01\0");
        }
        bytes.extend(b"\x21\xFE\x06secret\0\x3B");
        std::fs::write(path, bytes).unwrap();
    }

    /// "If we copy an animated gif we probably want to copy all of it" (the owner, 2026-12-24).
    #[cfg(target_os = "macos")]
    #[test]
    fn copying_an_animation_takes_all_of_it_and_the_frame_on_screen() {
        let path = std::env::temp_dir().join(format!("blaze-copy-{}.gif", std::process::id()));
        write_gif(&path);
        let file = std::fs::read(&path).unwrap();
        let copy = |playing: bool, rot: Rotation| {
            let mut core = test_core();
            core.native_toast = true;
            core.source = Arc::new(FsSource::new(vec![path.clone()]));
            core.mark_resolved(0);
            core.rotations.insert(0, rot);
            if playing {
                let anim = blaze_decode::decode_animation(&file, None).unwrap();
                let mut pb = crate::animation::Playback::new(anim, false);
                pb.step(2);
                core.playback = Some(pb);
            }
            core.copy_image();
            let said = core.toast_native.as_ref().map(|t| t.message.clone());
            pump(&mut core, |c| c.frame_capture.copy.is_none());
            let asked = core.frame_capture.asked.is_some();
            let copied = core.effects.drain(..).find_map(|e| match e {
                contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Image {
                    rgba,
                    animation,
                    ..
                }) => Some((mean_red(&rgba).round(), animation)),
                _ => None,
            });
            (copied.unwrap(), asked, said)
        };
        for (playing, grey) in [(false, 10.0), (true, 200.0)] {
            let ((red, animation), asked, said) = copy(playing, Rotation::R0);
            let (kind, whole) = animation.expect("all of it");
            assert_eq!((red, kind), (grey, blaze_decode::AnimationKind::Gif));
            let again = blaze_decode::decode_animation(&whole, None).unwrap();
            assert_eq!(again.frames.len(), 3);
            assert!(!whole.windows(6).any(|w| w == b"secret"));
            assert_eq!((asked, said), (false, None), "nothing to ask or to say yet");
        }
        // Turned, its file would come out the wrong way around.
        let ((red, animation), asked, said) = copy(true, Rotation::R90);
        assert_eq!((red, animation, asked), (200.0, None, false));
        assert_eq!(said.as_deref(), Some("Copying frame…"));
        assert!(copy(false, Rotation::R90).1, "a picture without its file");
        std::fs::remove_file(&path).unwrap();
    }

    /// Export a paused video frame end to end: the suggested name carries the time, and the
    /// PNG holds exactly that frame at full size.
    #[cfg(feature = "ffvideo")]
    #[test]
    fn exporting_a_paused_video_frame_writes_that_frame() {
        let out = std::env::temp_dir().join(format!("blaze-frame-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let mut core = video_core(S::Paused, Duration::from_secs_f64(12.0 / 30.0));
        core.persist_prefs = false;
        assert!(core.can_export());
        core.export_cmd(crate::export_panel::ExportSettings::default());
        pump(&mut core, |c| {
            c.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShowSavePanel { .. }))
        });
        let (id, name) = core
            .effects
            .iter()
            .find_map(|e| match e {
                contract::CoreEffect::ShowSavePanel {
                    request_id,
                    suggested_name,
                    ..
                } => Some((*request_id, suggested_name.clone())),
                _ => None,
            })
            .unwrap();
        assert_eq!(name, "frame_index-0h00m00s.png");
        let dest = out.join("f.png");
        core.save_panel_resolved(id, Some(dest.clone()));
        pump(&mut core, |c| !c.export.busy());
        let png = std::fs::read(&dest).expect("written");
        let img = blaze_decode::decode_named_bytes("f.png", &png, None, false).unwrap();
        assert_eq!((img.width, img.height), (64, 48));
        let red = mean_red(&img.pixels);
        assert!(
            (red - (16.0 + 96.0)).abs() < 4.0,
            "frame 12 (grey 112), got {red}"
        );
        let _ = std::fs::remove_dir_all(&out);
    }
}
