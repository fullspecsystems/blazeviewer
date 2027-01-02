//! **The frame at a time** (task #81, export-plan.md rung 0a): one video frame at full
//! resolution at a playback position — what Copy / Copy Text / Describe / Export capture
//! from a paused (or playing) video instead of its poster.
//!
//! The playback timeline's zero is the stream's start time (the producer's `target_units`
//! base; its origin is the first decoded frame, which is the start time in practice), and the
//! frame **on screen** at `at` is the last one whose timestamp is at or before it — so that is
//! what this returns. 1 ms of slack absorbs `Duration` ↔ time-base rounding without ever
//! reaching the next frame. Seek to the preceding keyframe, decode forward (hardware decode
//! when available, only the winner leaves the GPU), convert at the display size with the
//! clip's rotation — HDR comes out fp16 scene-linear (1.0 = 203 nits, verified by #146's
//! audit), exactly like the poster and playback.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use ffmpeg_next as ff;

use super::convert::FrameConverter;
use super::deinterlace::{frame_ref, still};
use super::io::FfInput;
use super::picture_decoder::PictureDecoder;
use super::probe::{video_facts, VideoFacts};
use crate::video::{VideoInput, POSTER_DEADLINE};
use crate::{DecodeError, DecodedImage, PixelFormat};

/// A decoder holds back as many pictures as it has threads, and the sound's packets lie in between.
const PACKETS_TO_THE_FIRST: usize = 512;

/// Decode the frame shown at `at` on `input`'s playback timeline, at full resolution.
/// `deinterlace`: as it's played, because a copy is what somebody looks at.
/// Read-only, RAM-only; honours `cancel` inside blocking libav work.
pub fn ff_decode_frame_at(
    input: &VideoInput,
    at: Duration,
    deinterlace: bool,
    cancel: &AtomicBool,
) -> Result<DecodedImage, DecodeError> {
    frame_at_inner(input, at, deinterlace, cancel).map_err(DecodeError::Corrupt)
}

fn frame_at_inner(
    input: &VideoInput,
    at: Duration,
    deinterlace: bool,
    cancel: &AtomicBool,
) -> Result<DecodedImage, String> {
    let mut opened = FfInput::open(input, Some(cancel))?;
    opened.set_op_deadline(Some(POSTER_DEADLINE));
    let deadline = std::time::Instant::now() + POSTER_DEADLINE;
    let facts = video_facts(opened.ctx())?;
    let (mut decoder, _hw) = super::poster::decoder_for(
        opened.ctx(),
        &facts,
        super::poster::DecodePurpose::FrameCapture,
    )
    .map_err(|e| e.to_string())?;

    let (disp_w, disp_h) = facts.display_dims();
    let pre_rot = if facts.rotation % 180 == 90 {
        (disp_h, disp_w)
    } else {
        (disp_w, disp_h)
    };
    let mut conv = FrameConverter::new(
        (facts.width, facts.height),
        pre_rot,
        facts.rotation,
        &decoder,
        false, // a still: RGBA (or fp16 for HDR), never the planar GPU path
        false,
    );

    let begins = facts.start_time.unwrap_or(0);
    let base = first_time(&mut opened, &mut decoder, &facts).unwrap_or(begins);
    // Some AVIs have one tick of their clock per picture, so the bar is rounded down: a picture stays until the next one is due.
    let (num, den) = facts.time_base;
    let ticks = (at + Duration::from_millis(1)).as_secs_f64() * f64::from(den) / f64::from(num);
    let bar = base.saturating_add(ticks as i64);
    // The second of two moments is half a picture later, for which such a clock is too coarse.
    let fine_bar = base.saturating_mul(2).saturating_add((ticks * 2.0) as i64);
    let target = begins.saturating_add(facts.duration_to_pts(at).min(bar - base));
    let step = match facts.fps {
        fps if fps > 0.0 => facts.duration_to_pts(Duration::from_secs_f64(1.0 / fps)),
        _ => 1,
    };

    // Keyframe at/before the target; if there is none (a target before the first
    // keyframe), allow landing past it — the first frame decoded then wins.
    let idx = facts.index as i32;
    let starts = match super::probe::needs_seek_lead(input, opened.ctx()) {
        // As playback does it, with more time before it only if the first picture came too late.
        true => [1250, 5250].map(|ms| Some(facts.mpeg_seek_start(begins, target, ms))),
        false => [Some(target), None],
    };
    // With their times: the one that's wanted and, for the lines of an interlaced one, its neighbours.
    let mut winner: Option<(i64, ff::frame::Video)> = None;
    let (mut before, mut after) = (None, None);
    let mut started = None;
    for start in starts.into_iter().flatten() {
        if started.replace(start) == Some(start) {
            break;
        }
        let mut rc = unsafe {
            let ctx = opened.ctx().as_mut_ptr();
            ff::ffi::avformat_seek_file(ctx, idx, i64::MIN, start, start, 0)
        };
        if rc < 0 {
            rc = unsafe {
                let ctx = opened.ctx().as_mut_ptr();
                ff::ffi::avformat_seek_file(ctx, idx, i64::MIN, start, i64::MAX, 0)
            };
        }
        if rc < 0 {
            return Err(if opened.cancelled() {
                "frame capture cancelled".into()
            } else {
                "FFmpeg couldn't seek to that frame".into()
            });
        }
        decoder.flush();

        // Decode forward. `winner` is the last frame at/before the bar (a refcounted clone of
        // the raw — possibly hardware — frame); the first frame past it ends the walk, and wins
        // only if nothing came before it.
        (winner, before, after) = (None, None, None);
        let (mut late, mut last) = (false, None);
        let mut packet = ff::Packet::empty();
        let mut eof_sent = false;
        'decode: loop {
            if opened.cancelled() {
                return Err("frame capture cancelled".into());
            }
            if std::time::Instant::now() >= deadline {
                break; // keep what we have; an empty winner errors below
            }
            let mut decoded = ff::frame::Video::empty();
            while decoder.receive_frame(&mut decoded).is_ok() {
                let time = decoded.timestamp();
                let time = time
                    .unwrap_or_else(|| last.map_or(base, |last: i64| last.saturating_add(step)));
                last = Some(time);
                let this = Some((time, frame_ref(&decoded)?));
                if late || (time > bar && winner.is_some()) {
                    after = this;
                    break 'decode;
                }
                late = time > bar;
                before = std::mem::replace(&mut winner, this);
                if late && !(deinterlace && decoded.is_interlaced()) {
                    break 'decode;
                }
            }
            if eof_sent {
                break; // drained: the last frame of the clip is the winner
            }
            match super::read_into_reused(&mut packet, opened.ctx()) {
                Ok(()) => {
                    if packet.stream() == facts.index {
                        let _ = decoder.send_packet(&packet); // a corrupt packet is skipped
                    }
                }
                // A film that breaks off has its last picture before that.
                Err(ff::Error::Eof | ff::Error::InvalidData) => {
                    let _ = decoder.send_eof();
                    eof_sent = true;
                }
                Err(ff::Error::Other { errno }) if errno == ff::util::error::EAGAIN => {}
                Err(e) => return Err(format!("FFmpeg read: {e}")),
            }
        }
        if winner.is_some() && !late {
            break;
        }
    }
    drop(decoder); // the winner's reference keeps its surface alive on its own
    let (time, raw) = winner.ok_or("no frame decoded at that time")?;
    let in_memory = |(time, raw): (i64, ff::frame::Video)| {
        let moved = super::hw::transfer_if_hw(&raw)?;
        Ok::<_, String>((time.saturating_mul(2), moved.unwrap_or(raw)))
    };
    let (time, frame) = in_memory((time, raw))?;
    let single = if deinterlace && frame.is_interlaced() {
        let before = before.and_then(|p| in_memory(p).ok());
        let after = after.and_then(|p| in_memory(p).ok());
        let known = before.iter().map(|(time, p)| (*time, p));
        let known = known.chain([(time, &frame)]);
        let known: Vec<_> = known
            .chain(after.iter().map(|(time, p)| (*time, p)))
            .collect();
        still(&known, fine_bar.max(time))
    } else {
        None
    };
    let (pixels, w, h) = conv.convert(single.as_ref().unwrap_or(&frame))?;
    let hdr = conv.output_format() == PixelFormat::Rgba16F;
    let sc = conv.source_color();
    Ok(DecodedImage {
        width: w,
        height: h,
        orig_width: disp_w,
        orig_height: disp_h,
        codec: facts.codec,
        format: conv.output_format(),
        pixels,
        is_preview: false,
        color: if hdr {
            crate::ColorTransform::srgb() // already scene-linear; passthrough
        } else {
            super::color::sdr_transform(&sc)
        },
        peak: conv.peak(),
        animated: None,
        pages: None,
        model: None,
        recovered: None,
        taken: None,
        facts: None,
        song: None,
        karaoke: false,
    })
}

/// The time of the first picture, where a film doesn't say it. An AVI has none for its pictures, and those of the packets that they come out
/// with are later by as many as the decoder holds back. Playback counts from the first picture.
fn first_time(
    opened: &mut FfInput,
    decoder: &mut PictureDecoder,
    facts: &VideoFacts,
) -> Option<i64> {
    if opened.ctx().format().name() != "avi" {
        return None;
    }
    let mut packet = ff::Packet::empty();
    let mut decoded = ff::frame::Video::empty();
    for _ in 0..PACKETS_TO_THE_FIRST {
        super::read_into_reused(&mut packet, opened.ctx()).ok()?;
        if packet.stream() == facts.index {
            let _ = decoder.send_packet(&packet);
            if decoder.receive_frame(&mut decoded).is_ok() {
                return decoded.timestamp();
            }
        }
    }
    None
}

#[cfg(all(test, feature = "ffvideo"))]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video")
            .join(name)
    }

    /// Mean luma (0–255) of an RGBA8 frame.
    fn luma(img: &DecodedImage) -> f32 {
        assert_eq!(img.format, PixelFormat::Rgba8);
        let px = img.pixels.chunks_exact(4);
        let n = px.len() as f32;
        px.map(|p| (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0)
            .sum::<f32>()
            / n
    }

    /// `frame_index.mp4`: 30 frames at 30 fps, frame *k* a flat grey of 8·k (+16), H.264
    /// with B-frames — so the frame at `k / 30 s` is identifiable by its brightness, and
    /// a seek has to decode forward from a keyframe through reordered frames to reach it.
    #[test]
    fn decodes_the_frame_shown_at_a_time() {
        let input = VideoInput::Path(fixture("frame_index.mp4"));
        let cancel = AtomicBool::new(false);
        for k in [0u32, 1, 7, 15, 29] {
            let at = Duration::from_secs_f64(k as f64 / 30.0);
            let img = ff_decode_frame_at(&input, at, true, &cancel).unwrap();
            let want = 16.0 + 8.0 * k as f32;
            let got = luma(&img);
            assert!(
                (got - want).abs() < 4.0,
                "frame {k}: luma {got}, want ≈ {want}"
            );
            assert_eq!((img.width, img.height), (64, 48), "full resolution");
        }
        // Between frames, the earlier one is on screen; past the end, the last frame.
        let mid = ff_decode_frame_at(
            &input,
            Duration::from_millis(7 * 1000 / 30 + 20),
            true,
            &cancel,
        )
        .unwrap();
        assert!((luma(&mid) - (16.0 + 56.0)).abs() < 4.0, "{}", luma(&mid));
        let end = ff_decode_frame_at(&input, Duration::from_secs(60), true, &cancel).unwrap();
        assert!(
            (luma(&end) - (16.0 + 8.0 * 29.0)).abs() < 4.0,
            "{}",
            luma(&end)
        );
    }

    /// An HDR clip's frame comes out fp16 scene-linear on the 203-nit scale (#146's card).
    #[test]
    fn an_hdr_frame_is_scene_linear() {
        let card =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hdr/pq-card.mp4");
        let img = ff_decode_frame_at(
            &VideoInput::Path(card),
            Duration::from_millis(40),
            true,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(img.format, PixelFormat::Rgba16F);
        // The 203-nit patch (third of six) at its centre.
        let x = img.width * 5 / 12;
        let i = ((img.height / 2 * img.width + x) * 8) as usize;
        let r = half::f16::from_le_bytes([img.pixels[i], img.pixels[i + 1]]).to_f32();
        assert!((r - 1.0).abs() < 0.03, "203 nits → 1.0, got {r}");
    }

    /// Wall time to capture frames across a real clip: `PB_FRAME_AT_CLIP=<path> cargo test
    /// -p blaze-decode --features ffvideo frame_at_timing -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing report on a local clip (PB_FRAME_AT_CLIP)"]
    fn frame_at_timing() {
        let Ok(path) = std::env::var("PB_FRAME_AT_CLIP") else {
            return;
        };
        let input = VideoInput::Path(path.into());
        let cancel = AtomicBool::new(false);
        for frac in [0.0, 0.25, 0.5, 0.75, 0.99] {
            let dur = 3.0 * frac; // seconds; clamped to the clip by the decoder
            let t = std::time::Instant::now();
            let img =
                ff_decode_frame_at(&input, Duration::from_secs_f64(dur), true, &cancel).unwrap();
            println!(
                "at {dur:.2}s: {}x{} {:?} in {:.0} ms",
                img.width,
                img.height,
                img.format,
                t.elapsed().as_secs_f64() * 1e3
            );
        }
    }

    #[test]
    fn a_cancelled_capture_errors() {
        let cancel = AtomicBool::new(true);
        let r = ff_decode_frame_at(
            &VideoInput::Path(fixture("frame_index.mp4")),
            Duration::ZERO,
            true,
            &cancel,
        );
        assert!(r.is_err());
    }
}
