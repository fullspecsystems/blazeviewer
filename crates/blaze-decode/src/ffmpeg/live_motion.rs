//! Live Photo motion through the shared FFmpeg video stack: the poster decoder
//! setup, in software with four frame threads (a hardware device costs more to
//! create than a short clip takes to decode), the shared [`FrameConverter`] for colour, scaling and rotation,
//! and each frame's own timestamp for its delay. Windows uses it for HEVC motion,
//! so a Live Photo needs no HEVC Video Extensions ([`HevcRoute`](super::dovi::HevcRoute));
//! H.264 motion stays on Media Foundation, which ships with Windows.
//!
//! The output is the [`MotionChunk`] stream every motion backend emits. Live Photo
//! playback takes 8-bit SDR frames, so an HDR clip (HLG or PQ) is tone-mapped here
//! with the shader's SDR curve. Read-only and RAM-only (privacy #2).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ffmpeg_next as ff;

use super::convert::FrameConverter;
use super::io::FfInput;
use super::poster::{decoder_for, DecodePurpose};
use super::probe::{fit_dims, video_facts};
use crate::animation::MAX_DECODED_BYTES;
use crate::video::VideoInput;
use crate::{
    AnimFrame, ColorTransform, DecodeError, FitBox, MotionChunk, MotionHeader, PixelFormat,
};

/// Runaway guard: a real Live Photo is about 3 s. Matches the other backends.
const MAX_MOTION_FRAMES: usize = 600;

/// The delay for a frame whose timestamps say nothing usable (30 fps).
const FALLBACK_DELAY: Duration = Duration::from_nanos(33_333_333);

/// Decode the motion clip at `input`, emitting each frame as it is ready. Frames
/// fit within `max_long_edge`; the frame and byte budgets match the other
/// backends. Once `cancel` is set it returns without a terminal chunk, because
/// the consumer has already dropped the stream.
pub fn ff_live_motion_streaming(
    input: &VideoInput,
    max_long_edge: u32,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(MotionChunk),
) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    if let Err(e) = stream(input, max_long_edge, cancel, emit) {
        if !cancel.load(Ordering::Relaxed) {
            emit(MotionChunk::Failed(DecodeError::Corrupt(format!(
                "FFmpeg: {e}"
            ))));
        }
    }
}

/// One decoded frame ready to emit, held back one step so its delay can come
/// from the next frame's timestamp.
struct Pending {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    at: Option<Duration>,
}

fn stream(
    input: &VideoInput,
    max_long_edge: u32,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(MotionChunk),
) -> Result<(), String> {
    let mut opened = FfInput::open(input, Some(cancel))?;
    let facts = video_facts(opened.ctx())?;
    let (mut decoder, _hw) =
        decoder_for(opened.ctx(), &facts, DecodePurpose::Motion).map_err(|e| e.to_string())?;
    let fit = FitBox {
        max_width: max_long_edge.max(1),
        max_height: max_long_edge.max(1),
    };
    let (disp_w, disp_h) = facts.display_dims();
    let (fw, fh) = fit_dims(disp_w, disp_h, fit);
    let pre_rotation = if facts.rotation % 180 == 90 {
        (fh, fw)
    } else {
        (fw, fh)
    };
    let mut conv = FrameConverter::new(
        (facts.width, facts.height),
        pre_rotation,
        facts.rotation,
        &decoder,
        false,
        false,
    );
    // Frame rate from the stream, for the last frame and any frame without a
    // usable timestamp.
    let nominal = if facts.fps > 0.0 {
        Duration::from_secs_f64(1.0 / facts.fps)
            .clamp(Duration::from_millis(1), Duration::from_secs(2))
    } else {
        FALLBACK_DELAY
    };

    let mut header: Option<(u32, u32)> = None;
    let mut pending: Option<Pending> = None;
    let (mut count, mut bytes, mut truncated) = (0usize, 0u64, false);
    let mut packet = ff::Packet::empty();
    let mut decoded = ff::frame::Video::empty();
    let mut eof = false;

    // Emit the held frame with `delay`. Returns false once a budget is spent.
    let mut flush = |p: Pending, delay: Duration, emit: &mut dyn FnMut(MotionChunk)| -> bool {
        let next = bytes.saturating_add(p.rgba.len() as u64);
        if count >= MAX_MOTION_FRAMES || next > MAX_DECODED_BYTES {
            return false;
        }
        bytes = next;
        count += 1;
        emit(MotionChunk::Frame(AnimFrame {
            rgba: p.rgba,
            width: p.width,
            height: p.height,
            delay,
        }));
        true
    };

    'outer: loop {
        while decoder.receive_frame(&mut decoded).is_ok() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            let transferred = super::hw::transfer_if_hw(&decoded)?;
            let src = transferred.as_ref().unwrap_or(&decoded);
            let at = src.timestamp().map(|t| facts.pts_to_duration(t));
            let (pixels, w, h) = conv.convert(src)?;
            let rgba = match conv.output_format() {
                PixelFormat::Rgba8 => pixels,
                PixelFormat::Rgba16F => {
                    crate::thumb::scrgb_f16_to_srgb8(&pixels, w, h, conv.peak())
                        .ok_or("HDR frame has the wrong size")?
                }
                other => return Err(format!("unexpected motion format {other:?}")),
            };
            match header {
                None => {
                    header = Some((w, h));
                    // An HDR clip was tone-mapped to sRGB above; an SDR one keeps
                    // its own primaries for the shader.
                    let color = if conv.output_format() == PixelFormat::Rgba16F {
                        ColorTransform::srgb()
                    } else {
                        super::color::sdr_transform(&conv.source_color())
                    };
                    emit(MotionChunk::Header(MotionHeader {
                        width: w,
                        height: h,
                        color,
                        codec: "Live Photo",
                    }));
                }
                Some(dims) if dims != (w, h) => {
                    emit(MotionChunk::Failed(DecodeError::Corrupt(
                        "Live Photo motion frame size changed mid-stream".into(),
                    )));
                    return Ok(());
                }
                Some(_) => {}
            }
            let frame = Pending {
                rgba,
                width: w,
                height: h,
                at,
            };
            if let Some(prev) = pending.replace(frame) {
                let delay = match (prev.at, pending.as_ref().and_then(|p| p.at)) {
                    (Some(a), Some(b)) if b > a => {
                        (b - a).clamp(Duration::from_millis(1), Duration::from_secs(2))
                    }
                    _ => nominal,
                };
                if !flush(prev, delay, emit) {
                    truncated = true;
                    break 'outer;
                }
            }
        }
        if eof {
            break;
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        match super::read_into_reused(&mut packet, opened.ctx()) {
            Ok(()) => {
                if packet.stream() == facts.index {
                    // A corrupt packet is skipped, not fatal.
                    let _ = decoder.send_packet(&packet);
                }
            }
            Err(ff::Error::Eof) => {
                let _ = decoder.send_eof();
                eof = true;
            }
            Err(ff::Error::Other { errno }) if errno == ff::util::error::EAGAIN => {}
            Err(e) => return Err(format!("read: {e}")),
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Ok(());
    }
    if !truncated {
        if let Some(last) = pending.take() {
            truncated = !flush(last, nominal, emit);
        }
    }
    if count == 0 {
        emit(MotionChunk::Failed(DecodeError::Corrupt(
            "Live Photo motion decoded no frames".into(),
        )));
    } else {
        // A Live Photo plays once and stops, like every motion backend.
        emit(MotionChunk::Done {
            loop_count: 1,
            truncated,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::MotionCollector;

    fn fixture(name: &str) -> VideoInput {
        VideoInput::Path(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/video")
                .join(name),
        )
    }

    fn collect(input: &VideoInput, edge: u32) -> crate::Animation {
        let mut c = MotionCollector::default();
        ff_live_motion_streaming(input, edge, &AtomicBool::new(false), &mut |chunk| {
            c.push(chunk)
        });
        c.finish().unwrap()
    }

    /// An HDR10 HEVC clip decodes to SDR frames that follow the chunk
    /// contract, inside the requested long edge, with real delays.
    #[test]
    fn hevc_motion_decodes_to_sdr_frames() {
        if ff::decoder::find(ff::codec::Id::HEVC).is_none() {
            return; // a demux-only build has no HEVC decoder
        }
        let anim = collect(&fixture("hdr_pq.mp4"), 32);
        assert!(!anim.frames.is_empty());
        assert_eq!(anim.loop_count, 1);
        for f in &anim.frames {
            assert!(f.width.max(f.height) <= 32);
            assert_eq!(f.rgba.len(), (f.width * f.height * 4) as usize);
            assert!(f.delay >= Duration::from_millis(1));
        }
    }

    /// A cancelled decode emits nothing at all, not even a terminal chunk.
    #[test]
    fn a_cancelled_decode_emits_nothing() {
        let mut chunks = 0;
        ff_live_motion_streaming(
            &fixture("hdr_pq.mp4"),
            64,
            &AtomicBool::new(true),
            &mut |_| chunks += 1,
        );
        assert_eq!(chunks, 0);
    }
}
