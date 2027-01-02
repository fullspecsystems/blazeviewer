//! **Frame capture** (task #81, export-plan.md rung 0a): *which* frame Copy, Copy Text,
//! Describe/Ask and Export act on, and the worker-side decode that fetches it at full
//! resolution.
//!
//! Before this, every one of them used the item's **still** — for a video, its poster —
//! even while a different frame was on screen. Now the command freezes a [`FrameSource`] at
//! the moment it runs (`AppCore::frame_target`, in `app_core_impl/frame_capture.rs`):
//!
//! - a **video** with a live player/session: its playback position. The Session route's
//!   position is the presented frame's own PTS; the macOS AVPlayer route's is the ~20 Hz
//!   mirror, exact whenever the video is paused (the shell publishes on pause, seek and
//!   step) and at most one report stale while it plays;
//! - a **Live Photo's motion** on screen: the motion movie at the shown frame's time;
//! - an **animation** frame on screen: its index;
//! - otherwise the **still** — which for a video showing its poster *is* the frame on screen.
//!
//! [`capture`] then runs on the consumer's worker thread (never the event loop) and decodes
//! that frame: a video through FFmpeg (macOS, Linux) or Media Foundation's replay (Windows);
//! an animation by re-decoding at full size only when the playing frames were fitted to the
//! screen. A result cache keyed by item records the [`FrameKey`] it was made from, so a
//! cached OCR or description of one frame is never served for another. On demand only —
//! nothing captures while you merely watch.

use crate::file_stamp::FileStamp;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use blaze_decode::{DecodeError, DecodedImage, PixelFormat, VideoInput};
use blaze_source::ItemSource;

/// Which frame a result was made from — the cache key that keeps a cached OCR or
/// description of one frame from being served for another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum FrameKey {
    /// The item's still (a photo; a video's poster; a Live Photo's still).
    #[default]
    Still,
    Page(u32),
    /// A video or Live Photo motion frame, by playback time (ms).
    Video {
        millis: u64,
    },
    /// An animation frame, by index.
    Animation {
        index: usize,
    },
    /// A turned 3D model's view, by camera: any turn, zoom or pan is a new view.
    View {
        id: u64,
    },
}

/// The frame a command acts on, frozen when it runs — owned, so it travels to a worker.
#[derive(Debug, Clone)]
pub enum FrameSource {
    /// The item's still: a photo, a video's poster, a Live Photo's still.
    Still,
    Page(u32),
    /// A video at `at` on its playback timeline. `input` is the session's exact input when
    /// it has one (archive bytes already in RAM); otherwise it is resolved from the item.
    /// `deinterlace`: whether it's being played like that.
    Video {
        input: Option<VideoInput>,
        at: Duration,
        deinterlace: bool,
    },
    /// A Live Photo's motion movie at `at`; `shown` (the frame on screen, motion-sized) is
    /// the fallback if the movie can't be decoded at full size.
    LiveMotion {
        movie: PathBuf,
        at: Duration,
        shown: Box<DecodedImage>,
    },
    /// Frame `index` of an animation. `shown` is that frame as displayed; `native` says it
    /// is already full size, so nothing is re-decoded.
    Animation {
        index: usize,
        shown: Box<DecodedImage>,
        native: bool,
    },
    /// A 3D model the user has turned (task #153): its camera `frame`, rendered at the
    /// viewport's `width`×`height` in pixels, so the capture is the window as shown.
    ModelView {
        frame: blaze_mesh::LiveFrame,
        width: u32,
        height: u32,
    },
}

impl FrameSource {
    /// The cache key for results made from this frame.
    pub fn key(&self) -> FrameKey {
        match self {
            FrameSource::Still => FrameKey::Still,
            FrameSource::Page(i) => FrameKey::Page(*i),
            FrameSource::Video { at, .. } | FrameSource::LiveMotion { at, .. } => FrameKey::Video {
                millis: at.as_millis() as u64,
            },
            FrameSource::Animation { index, .. } => FrameKey::Animation { index: *index },
            FrameSource::ModelView {
                frame,
                width,
                height,
            } => {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                frame
                    .view_proj
                    .as_flattened()
                    .iter()
                    .for_each(|v| v.to_bits().hash(&mut h));
                (width, height).hash(&mut h);
                FrameKey::View { id: h.finish() }
            }
        }
    }

    /// The still — no capture needed (the original decode/export paths apply).
    pub fn is_still(&self) -> bool {
        matches!(self, FrameSource::Still)
    }

    /// A suffix for an exported file's name: `-0h01m23s` for a video time, `-frame12`
    /// (1-based) for an animation frame, `-view` for a turned model, nothing for the still.
    pub fn name_suffix(&self) -> String {
        match self {
            FrameSource::Still => String::new(),
            FrameSource::Page(i) => format!("-page{}", i + 1),
            FrameSource::Video { at, .. } | FrameSource::LiveMotion { at, .. } => {
                let s = at.as_secs();
                format!("-{}h{:02}m{:02}s", s / 3600, (s / 60) % 60, s % 60)
            }
            FrameSource::Animation { index, .. } => format!("-frame{}", index + 1),
            FrameSource::ModelView { .. } => "-view".to_string(),
        }
    }
}

/// The worker owns the source and file reference from the instant of Copy.
/// Never look up the original index in a potentially different playlist on delivery.
pub struct CopyCapture {
    pub rx: std::sync::mpsc::Receiver<Copied>,
    pub job: CopyJob,
}

/// The picture, or why there is none, and the file it came from as it was then.
pub type Copied = (
    Result<crate::contract::ClipboardPayload, String>,
    Option<FileStamp>,
);

/// Another photo has taken the place of the one that was copied.
pub const PHOTO_CHANGED: &str = "That photo has changed, so its file wasn't copied";

/// What was copied, kept so that the answer to [`COPY_PROMPT`] copies that same photo again.
#[derive(Clone)]
pub struct CopyJob {
    pub source: std::sync::Arc<dyn ItemSource>,
    pub item: usize,
    pub rot: blaze_render::Rotation,
    /// Include the original file whatever the setting says: the person just asked for it.
    pub with_file: bool,
    /// The photo's file when its picture was copied.
    pub seen: Option<FileStamp>,
}

/// Preserve an RGB profile only on pasteboards with a way to carry it. Use
/// Export's sanitizer so the pixel representation contains no source metadata.
/// Formats refused by export retain the normal viewer capture path.
fn profiled_still(
    source: &dyn ItemSource,
    item: usize,
    rot: blaze_render::Rotation,
) -> Option<(DecodedImage, Vec<u8>)> {
    // Art for a text screen has no profile, and Export doesn't read it. It may be a file of gigabytes that only has the
    // ending: the viewer's own way reads no more of it than a piece can have.
    if crate::scene_art::is_art_name(source.name(item)) {
        return None;
    }
    // Nor is a file read whose name doesn't say that it's a picture: it can be anything, of any size.
    if !crate::engine::name_says_picture(source, item) {
        return None;
    }
    let bytes = source.bytes(item).ok()?;
    let src = blaze_decode::decode_named_bytes_for_export(
        &crate::engine::item_decode_name(source, item),
        &bytes,
    )
    .ok()?;
    let spec = blaze_encode::PrepareSpec::full(crate::export::quarter_turns(rot), true);
    let prepared = blaze_encode::prepare(src, &spec).ok()?;
    let img = blaze_decode::export::display_from_export_image(&prepared);
    let icc = match prepared.color {
        blaze_encode::OutputColor::Icc(profile)
            if blaze_encode::icc::data_color_space(&profile)
                == Some(blaze_encode::icc::IccSpace::Rgb) =>
        {
            profile
        }
        blaze_encode::OutputColor::Srgb => Vec::new(),
        _ => return None,
    };
    Some((img, icc))
}

/// The whole animation `frame` belongs to, without what its file says about whoever made it (the owner,
/// 2026-12-24: copying a GIF means all of it, and Export is for one frame). Not when it's turned: the
/// file can't say that, and the frame should be the way it's on screen.
fn whole_animation(
    source: &dyn ItemSource,
    item: usize,
    frame: &FrameSource,
    rot: blaze_render::Rotation,
) -> Option<(blaze_decode::AnimationKind, Vec<u8>)> {
    /// Other programs hold on to what's copied.
    const MOST: u64 = 100 << 20;
    let maybe = may_copy_whole(source, item);
    let moves = matches!(frame, FrameSource::Still | FrameSource::Animation { .. });
    if !(CAN_COPY_ANIMATION && moves && maybe && rot == blaze_render::Rotation::R0)
        || source.size_hint(item).is_some_and(|size| size > MOST)
    {
        return None;
    }
    // A folder doesn't know how large its files are.
    let bytes = source.bytes_prefix(item, MOST as usize + 1).ok()?;
    let fits = bytes.len() as u64 <= MOST;
    fits.then(|| blaze_decode::animation_to_share(&bytes))?
}

/// Whether Copy may take this file's animation whole, by its name (task #282).
pub(crate) fn may_copy_whole(source: &dyn ItemSource, item: usize) -> bool {
    let name = source.name(item).to_ascii_lowercase();
    // A library's photo often has no name, and its file is in memory.
    name.is_empty() || source.remote() || ANIMATIONS_TO_COPY.iter().any(|ext| name.ends_with(ext))
}

pub(crate) fn copy_pixels(
    source: &dyn ItemSource,
    item: usize,
    frame: &FrameSource,
    rot: blaze_render::Rotation,
) -> Result<crate::contract::ClipboardPayload, String> {
    let picture = matches!(
        crate::video::item_kind(source, item),
        crate::video::LibraryItemKind::Image
    ) && !blaze_decode::pdf::is_pdf(source.name(item));
    let still = frame.is_still() && picture;
    let animation = picture
        .then(|| whole_animation(source, item, frame, rot))
        .flatten();
    let file = if still {
        source.path(item).map(std::path::Path::to_path_buf)
    } else {
        None
    };
    if still && cfg!(any(windows, target_os = "macos")) {
        if let Some((img, profile)) = profiled_still(source, item, rot) {
            return Ok(crate::contract::ClipboardPayload::Image {
                rgba: img.pixels,
                w: img.width,
                h: img.height,
                file,
                icc: (!profile.is_empty()).then_some(profile),
                animation,
            });
        }
    }
    // Untagged pasteboards and captures with no ICC need actual sRGB bytes.
    let img = capture(source, item, frame, &AtomicBool::new(false)).map_err(|e| e.to_string())?;
    let rgba = crate::engine::to_clipboard_rgba8(&img);
    let (rgba, w, h) = crate::engine::rotate_rgba8(&rgba, img.width, img.height, rot);
    Ok(crate::contract::ClipboardPayload::Image {
        rgba,
        w,
        h,
        file,
        icc: None,
        animation,
    })
}

/// Whether Copy can offer the original file beside the picture. Linux copies only the picture.
pub const CAN_COPY_FILE: bool = cfg!(any(windows, target_os = "macos"));

/// Whether Copy can offer a whole animation beside the picture (task #282). Not on Linux yet.
pub const CAN_COPY_ANIMATION: bool = cfg!(any(windows, target_os = "macos"));

/// The files whose animation goes with Copy. Windows has a clipboard format for a GIF, which Word
/// takes whole, and none for an animated PNG: it copies the frame.
const ANIMATIONS_TO_COPY: &[&str] = if cfg!(windows) {
    &[".gif"]
} else {
    &[".gif", ".png", ".apng"]
};

/// The question after copying a photo, and what it means. The answers are "Image Only", the
/// default, and "Complete Original File".
pub const COPY_PROMPT: [&str; 2] = [
    "Include all info from the original photo?",
    "The picture was copied without its location and some other details.\n\n\
     To always copy the complete original file, change this in Settings \u{2192} General.",
];

/// `AppCore::frame_capture` — the one field this subsystem adds.
#[derive(Default)]
pub struct FrameCaptureState {
    /// Copy Image of a video/animation frame, capturing off the event loop.
    pub copy: Option<CopyCapture>,
    /// The copied photo that [`COPY_PROMPT`] is asking about.
    pub asked: Option<CopyJob>,
    /// What a question is being written about. Something else may be on screen once it's finished.
    pub(crate) asked_about: Option<Asked>,
    /// Which frame each cached description (`AppCore::descriptions`) was made from. A
    /// description cached without an entry here is the still's.
    pub described: std::collections::HashMap<usize, FrameKey>,
    /// Somebody wants a description, with a question or without one, and the photo it's about isn't on screen yet.
    pub(crate) describe_soon: Option<Option<String>>,
}

/// A picture, by what a library calls it, its file (or its archive's) and its name.
pub(crate) type Asked = (
    Option<std::sync::Arc<str>>,
    Option<std::path::PathBuf>,
    String,
);

/// Whether this build can decode a video frame at a time (FFmpeg on macOS/Linux, Media
/// Foundation on Windows). Without it, video frames can't be captured and the commands say
/// so rather than silently using the poster.
pub const CAN_CAPTURE_VIDEO: bool = cfg!(any(windows, feature = "ffvideo"));

/// Decode `frame` of `item` at full resolution. Runs on a worker thread; honours `cancel`.
pub fn capture(
    source: &dyn ItemSource,
    item: usize,
    frame: &FrameSource,
    cancel: &AtomicBool,
) -> Result<DecodedImage, DecodeError> {
    match frame {
        FrameSource::Still | FrameSource::Page(_) => still(source, item, cancel),
        FrameSource::Video {
            input,
            at,
            deinterlace,
        } => {
            let input = match input {
                Some(i) => i.clone(),
                None => video_input(source, item)?,
            };
            video_frame_at(&input, *at, *deinterlace, cancel)
        }
        FrameSource::LiveMotion { movie, at, shown } => {
            let movie = VideoInput::Path(movie.clone());
            video_frame_at(&movie, *at, false, cancel).or_else(|e| {
                eprintln!(
                    "frame capture: full-size motion frame failed ({e}); using the shown one"
                );
                Ok((**shown).clone())
            })
        }
        FrameSource::Animation {
            index,
            shown,
            native,
        } => {
            if *native {
                return Ok((**shown).clone());
            }
            animation_frame(source, item, *index, cancel).or_else(|e| {
                eprintln!(
                    "frame capture: full-size animation frame failed ({e}); using the shown frame"
                );
                Ok((**shown).clone())
            })
        }
        FrameSource::ModelView {
            frame,
            width,
            height,
        } => {
            let bytes = source
                .bytes(item)
                .map_err(|e| DecodeError::Corrupt(format!("read: {e}")))?;
            blaze_decode::decode_model_view(
                &crate::engine::item_decode_name(source, item),
                &bytes,
                frame,
                *width,
                *height,
            )
        }
    }
}

/// The still — the display decode at full size. A macOS archive MP4/MOV's display poster
/// is drawn by the shell (AVFoundation can't read archive bytes here), so the decode
/// returns a placeholder tile; for a consumer, take the FFmpeg poster of the bytes instead.
fn still(
    source: &dyn ItemSource,
    item: usize,
    cancel: &AtomicBool,
) -> Result<DecodedImage, DecodeError> {
    #[cfg(all(target_os = "macos", feature = "ffvideo"))]
    if source.media_path(item).is_none()
        && matches!(
            crate::video::item_kind(source, item),
            crate::video::LibraryItemKind::Video(_)
        )
    {
        return blaze_decode::ff_decode_video_poster(&video_input(source, item)?, None, cancel);
    }
    crate::engine::decode_item_cancellable(source, item, None, false, cancel)
}

/// The item as a video input: its path, or an archive entry's bytes.
pub fn video_input(source: &dyn ItemSource, item: usize) -> Result<VideoInput, DecodeError> {
    if let Some(title) = source.feature(item).and_then(|t| t.dvd.as_ref()) {
        return Ok(VideoInput::Dvd(title.clone()));
    }
    match source.media_path(item) {
        Some(p) => Ok(VideoInput::Path(p.to_path_buf())),
        None => {
            let data = source
                .shared_bytes(item)
                .map_err(|e| DecodeError::Corrupt(format!("read: {e}")))?;
            Ok(VideoInput::Bytes {
                data,
                name: source.name(item).to_string(),
            })
        }
    }
}

/// The frame shown at `at` on `input`'s playback timeline, at full resolution.
#[allow(unused_variables)] // a build with neither backend uses none of them
fn video_frame_at(
    input: &VideoInput,
    at: Duration,
    deinterlace: bool,
    cancel: &AtomicBool,
) -> Result<DecodedImage, DecodeError> {
    // Windows: Media Foundation, the decoder playback uses. The replay seeks to the
    // preceding keyframe and decodes forward to the first frame at/after the target —
    // the presented frame's own PTS on the Session route (origin = the stream start).
    #[cfg(windows)]
    {
        // DVDs and HEVC play through FFmpeg, so their frames come from it too:
        // the same timeline, and Dolby Vision's RPU colours.
        #[cfg(feature = "ffprobe")]
        if matches!(input, VideoInput::Dvd(_)) || blaze_decode::ff_header_route(input) {
            return blaze_decode::ff_decode_frame_at(input, at, deinterlace, cancel);
        }
        let thumb = blaze_decode::FitBox {
            max_width: 64,
            max_height: 64,
        };
        let at_hns = (at.as_nanos() / 100) as i64;
        // Playback stamps frames relative to the stream's first sample (the producer's
        // origin), which isn't always MF's 0: replay on MF's own timeline, or the capture
        // lands that many frames early (two, on a B-frame H.264 MP4).
        let origin = blaze_decode::video_stream_origin(input, cancel)?;
        let sel = blaze_decode::decode_video_poster_replay(
            input, origin, at_hns, None, thumb, true, cancel,
        )?;
        // With no display fit (`None`) the replay returns its native-capped frame as
        // `fit_img` and leaves `native` empty, so the two aren't held twice
        // (`cut_selection`'s Fill/Original branch). Either one is the full-size frame.
        return sel
            .native
            .or(sel.fit_img)
            .ok_or_else(|| DecodeError::Corrupt("no frame at that time".into()));
    }
    #[cfg(all(not(windows), feature = "ffvideo"))]
    {
        return blaze_decode::ff_decode_frame_at(input, at, deinterlace, cancel);
    }
    #[allow(unreachable_code)]
    Err(DecodeError::Unsupported)
}

/// Frame `index` of the item's animation at full size: the same decoder playback uses, so
/// the indices agree, without the fit (bounded by its own frame and byte caps).
fn animation_frame(
    source: &dyn ItemSource,
    item: usize,
    index: usize,
    cancel: &AtomicBool,
) -> Result<DecodedImage, DecodeError> {
    let bytes = source
        .bytes(item)
        .map_err(|e| DecodeError::Corrupt(format!("read: {e}")))?;
    let anim = blaze_decode::decode_animation_cancellable(&bytes, None, cancel)?;
    let codec = anim.codec;
    let color = anim.color;
    let frame = anim
        .frames
        .into_iter()
        .nth(index)
        .ok_or_else(|| DecodeError::Corrupt("frame past the decoded sequence".into()))?;
    Ok(rgba8_image(
        frame.rgba,
        frame.width,
        frame.height,
        codec,
        color,
    ))
}

/// Wrap straight-alpha RGBA8 pixels (an animation or motion frame) as a [`DecodedImage`].
pub fn rgba8_image(
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    codec: &'static str,
    color: blaze_decode::ColorTransform,
) -> DecodedImage {
    DecodedImage {
        width,
        height,
        orig_width: width,
        orig_height: height,
        codec,
        format: PixelFormat::Rgba8,
        pixels: rgba,
        is_preview: false,
        color,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_name_suffixes() {
        let v = FrameSource::Video {
            input: None,
            at: Duration::from_millis(83_250),
            deinterlace: true,
        };
        assert_eq!(v.key(), FrameKey::Video { millis: 83_250 });
        assert_eq!(v.name_suffix(), "-0h01m23s");
        let long = FrameSource::Video {
            input: None,
            at: Duration::from_secs(2 * 3600 + 5 * 60 + 9),
            deinterlace: true,
        };
        assert_eq!(long.name_suffix(), "-2h05m09s");
        let shown = Box::new(rgba8_image(
            vec![0; 4],
            1,
            1,
            "GIF",
            blaze_decode::ColorTransform::srgb(),
        ));
        let a = FrameSource::Animation {
            index: 11,
            shown,
            native: true,
        };
        assert_eq!(a.key(), FrameKey::Animation { index: 11 });
        assert_eq!(a.name_suffix(), "-frame12");
        assert_eq!(FrameSource::Still.key(), FrameKey::Still);
        assert_eq!(FrameSource::Still.name_suffix(), "");
        assert!(FrameSource::Still.is_still() && !a.is_still());
    }

    /// A native-size animation frame is used as shown — no decode, not even a byte read.
    #[test]
    fn a_native_animation_frame_is_not_re_decoded() {
        struct NoBytes;
        impl ItemSource for NoBytes {
            fn len(&self) -> usize {
                1
            }
            fn name(&self, _: usize) -> &str {
                "a.gif"
            }
            fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
                panic!("a native frame must not be re-read")
            }
        }
        let shown = rgba8_image(
            vec![1, 2, 3, 255],
            1,
            1,
            "GIF",
            blaze_decode::ColorTransform::srgb(),
        );
        let frame = FrameSource::Animation {
            index: 3,
            shown: Box::new(shown),
            native: true,
        };
        let img = capture(&NoBytes, 0, &frame, &AtomicBool::new(false)).unwrap();
        assert_eq!(img.pixels, vec![1, 2, 3, 255]);
    }

    /// A video frame from the frame-index fixture (frame k = grey 16 + 8k): the capture
    /// returns the frame at the frozen time, not the poster. On Windows this is the Media
    /// Foundation replay, which has no feature gate: before it ran here, every Windows
    /// capture (Copy, Export, OCR, Describe of a paused video) failed "no frame at that
    /// time", because the replay hands a full-size frame back in `fit_img`, not `native`.
    #[cfg(any(windows, feature = "ffvideo"))]
    #[test]
    fn a_video_capture_returns_the_frame_at_its_time() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/frame_index.mp4");
        let source = blaze_source::FsSource::new(vec![path]);
        let frame = FrameSource::Video {
            input: None,
            at: Duration::from_secs_f64(20.0 / 30.0),
            deinterlace: true,
        };
        let img = capture(&source, 0, &frame, &AtomicBool::new(false)).unwrap();
        let mean = img.pixels.chunks_exact(4).map(|p| p[0] as f32).sum::<f32>()
            / (img.pixels.len() / 4) as f32;
        assert!((mean - (16.0 + 160.0)).abs() < 4.0, "frame 20, got {mean}");
    }

    /// The last frames of a video, where one that has played to its end is parked (task #297).
    /// Describe, Copy and Export of an ended video failed on Windows: this H.264 MP4's first
    /// frame comes 2 frames late, so its last 2 frames lie past the duration Media Foundation
    /// reports, and it refused to seek there.
    #[cfg(any(windows, feature = "ffvideo"))]
    #[test]
    fn a_video_capture_at_its_end_returns_the_last_frame() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/frame_index.mp4");
        let source = blaze_source::FsSource::new(vec![path]);
        for n in [28.0f32, 29.0] {
            let frame = FrameSource::Video {
                input: None,
                at: Duration::from_secs_f64(f64::from(n) / 30.0),
                deinterlace: true,
            };
            let img = capture(&source, 0, &frame, &AtomicBool::new(false))
                .unwrap_or_else(|e| panic!("frame {n}: {e}"));
            let mean = img.pixels.chunks_exact(4).map(|p| p[0] as f32).sum::<f32>()
                / (img.pixels.len() / 4) as f32;
            assert!(
                (mean - (16.0 + 8.0 * n)).abs() < 4.0,
                "frame {n}, got {mean}"
            );
            // Copy takes the same frame (Export does too, through `capture`).
            let copied = copy_pixels(&source, 0, &frame, blaze_render::Rotation::R0)
                .unwrap_or_else(|e| panic!("copy of frame {n}: {e}"));
            assert!(
                matches!(
                    copied,
                    crate::contract::ClipboardPayload::Image { w: 64, h: 48, .. }
                ),
                "copy of frame {n}"
            );
        }
    }
}

/// Copy Frame takes an old film's picture from the decoder that plays it (task #458).
#[cfg(all(test, windows, feature = "ffprobe"))]
#[test]
fn a_frame_of_an_old_film() {
    let film = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../blaze-decode/tests/fixtures/video/red.flv"
    );
    let input = VideoInput::Path(film.into());
    let frame = video_frame_at(
        &input,
        Duration::from_millis(500),
        true,
        &AtomicBool::new(false),
    );
    let frame = frame.unwrap();
    assert_eq!((frame.width, frame.height), (32, 32));
    assert!(frame.pixels[0] > 220 && frame.pixels[1] < 40);
}
