//! A seekable PGS and DVD subpicture reader for players that don't expose their demuxed
//! packets (including the native players). Video timestamps bound lookahead
//! even during long gaps in dialogue. The consumer provides backpressure.
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ffmpeg_next as ff;

use super::{io::FfInput, probe};
use crate::{
    pgs::{Decoder, Display},
    video::VideoInput,
};

pub enum PictureEvent {
    Display(Display),
    Through(u64),
}

fn relative_ms(pts: i64, clock: (i32, i32), origin: i64, video_clock: (i32, i32)) -> u64 {
    let seconds = |t: i64, (num, den): (i32, i32)| t as f64 * num as f64 / den as f64;
    // Round once, after removing the video origin. A subtitle stream's
    // own first timestamp may be several minutes into the film.
    ((seconds(pts, clock) - seconds(origin, video_clock)) * 1000.).round() as u64
}

/// Reassemble a DVD subtitle across MPEG private stream packets. The first
/// two bytes give the entire unit length and bound the pending allocation.
#[derive(Default)]
struct Spu {
    bytes: Vec<u8>,
    anchor: u64,
}

impl Spu {
    fn push(
        &mut self,
        title: &blaze_dvd::Title,
        ms: u64,
        data: &[u8],
        timestamped: bool,
        forced: bool,
        mut emit: impl FnMut(Display),
    ) {
        if timestamped {
            self.bytes.clear();
        }
        if self.bytes.is_empty() {
            self.anchor = ms;
        }
        if data.len() > u16::MAX as usize - self.bytes.len() {
            self.bytes.clear();
            return;
        }
        self.bytes.extend_from_slice(data);
        if self.bytes.len() < 2 {
            return;
        }
        let size = usize::from(u16::from_be_bytes([self.bytes[0], self.bytes[1]]));
        if self.bytes.len() < size {
            return;
        }
        if let Some(c) = title.caption(&self.bytes[..size], forced) {
            emit(Display {
                at_ms: self.anchor.saturating_add(c.start_ms),
                picture: Some(crate::pgs::Picture {
                    canvas_w: title.canvas.0.into(),
                    canvas_h: title.canvas.1.into(),
                    x: c.x,
                    y: c.y,
                    w: c.width,
                    h: c.height,
                    rgba: c.rgba,
                }),
            });
            emit(Display {
                at_ms: self.anchor.saturating_add(c.stop_ms),
                picture: None,
            });
        }
        self.bytes.clear();
    }
}

/// Demux only the selected picture stream and a video clock. The callback
/// may block to bound lookahead, or return false to stop without draining.
pub fn ff_stream_pictures(
    input: &VideoInput,
    stream: usize,
    start_ms: u64,
    forced_only: bool,
    cancel: &AtomicBool,
    mut send: impl FnMut(PictureEvent) -> bool,
) -> Result<(), String> {
    const DEADLINE: Duration = Duration::from_secs(10);
    super::init::ff_init();
    let mut opened = FfInput::open(input, Some(cancel))?;
    let ctx = opened.ctx();
    let facts = probe::video_facts(ctx)?;
    let base = facts.start_time.unwrap_or(0);
    let dvd = if let VideoInput::Dvd(title) = input {
        if !title.subtitles.iter().any(|s| usize::from(s.id) == stream) {
            return Err("missing DVD subpicture".into());
        }
        // A stream carrying only forced signs might first appear far beyond
        // the probe window. MPEG-PS adds streams as it discovers packets.
        let mut keep = vec![facts.index];
        keep.extend(
            ctx.streams()
                .filter(|s| s.id() == stream as i32)
                .map(|s| s.index()),
        );
        probe::keep_streams(ctx, &keep);
        Some(title)
    } else {
        let sub = ctx.stream(stream).ok_or("missing PGS stream")?;
        if sub.parameters().id() != ff::codec::Id::HDMV_PGS_SUBTITLE {
            return Err("expected PGS".into());
        }
        probe::keep_streams(ctx, &[facts.index, stream]);
        None
    };
    // Seek on the indexed video stream. A seek into an existing caption
    // needs its preceding composition, palette and objects, not just END.
    let from = start_ms.saturating_sub(8_000);
    if from > 0 {
        let target = base.saturating_add(facts.duration_to_pts(Duration::from_millis(from)));
        opened.set_op_deadline(Some(DEADLINE));
        let rc = unsafe {
            ff::ffi::avformat_seek_file(
                opened.ctx().as_mut_ptr(),
                facts.index as i32,
                i64::MIN,
                target,
                target,
                0,
            )
        };
        opened.set_op_deadline(None);
        if rc < 0 {
            return Err(format!("Subtitle seek: {}", ff::Error::from(rc)));
        }
    }
    let mut decoder = Decoder::default();
    let mut spu = Spu::default();
    let mut packet = ff::Packet::empty();
    let mut progress = 0u64;
    let mut pending = None;
    let mut running = true;
    let mut bytes_since_progress = 0usize;
    while running && !cancel.load(Ordering::Relaxed) {
        opened.set_op_deadline(Some(DEADLINE));
        let r = super::read_into_reused(&mut packet, opened.ctx());
        opened.set_op_deadline(None);
        match r {
            Ok(()) => {}
            Err(ff::Error::Eof) => break,
            Err(ff::Error::Other { errno }) if errno == ff::util::error::EAGAIN => continue,
            Err(e) => return Err(format!("Subtitle read: {e}")),
        }
        bytes_since_progress = bytes_since_progress.saturating_add(packet.size());
        if bytes_since_progress > 64 * 1024 * 1024 {
            return Err("Subtitle read without video timestamps".into());
        }
        if packet.stream() == facts.index {
            let Some(ts) = packet.dts().or_else(|| packet.pts()) else {
                continue;
            };
            let ms = relative_ms(ts, facts.time_base, base, facts.time_base);
            if progress == 0 && ms.saturating_add(15_000) < from {
                // A broken index that reports a successful seek to the
                // beginning must never trigger an unbounded catch-up read.
                return Err("Subtitle seek landed outside recovery window".into());
            }
            if ms >= progress.saturating_add(250) {
                progress = ms;
                bytes_since_progress = 0;
                if ms >= start_ms {
                    if let Some(event) = pending.take() {
                        if !send(PictureEvent::Display(event)) {
                            break;
                        }
                    }
                    running = send(PictureEvent::Through(ms));
                }
            }
        } else {
            let Some(sub) = opened.ctx().stream(packet.stream()) else {
                continue;
            };
            if dvd.is_some() {
                if sub.id() != stream as i32 {
                    continue;
                }
            } else if packet.stream() != stream {
                continue;
            }
            let sub_time = (sub.time_base().numerator(), sub.time_base().denominator());
            let ms = packet
                .pts()
                .or_else(|| packet.dts())
                .map(|ts| relative_ms(ts, sub_time, base, facts.time_base))
                .unwrap_or(progress);
            let emit = |d: Display| {
                if !running {
                    return;
                }
                if d.at_ms <= start_ms {
                    // Coalesce pre-roll. Never flash every preceding line on a seek.
                    pending = Some(d);
                } else {
                    if let Some(event) = pending.take() {
                        running = send(PictureEvent::Display(event));
                    }
                    running = running && send(PictureEvent::Display(d));
                }
            };
            let data = packet.data().unwrap_or_default();
            if let Some(title) = dvd {
                spu.push(title, ms, data, packet.pts().is_some(), forced_only, emit);
            } else {
                decoder.push(ms, data, forced_only, emit);
            }
        }
    }
    if let Some(event) = pending {
        if running && !cancel.load(Ordering::Relaxed) {
            send(PictureEvent::Display(event));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pgs_rounds_after_subtracting_the_video_origin() {
        assert_eq!(
            relative_ms(52_313_520, (1, 90_000), 1_048_560, (1, 90_000)),
            569611
        );
        assert_eq!(relative_ms(12_000, (1, 1000), 1_048_560, (1, 90_000)), 349);
        assert_eq!(relative_ms(10, (1, 1000), 1_048_560, (1, 90_000)), 0);
    }

    #[test]
    fn pgs_mkv_embedded_picture_and_timed_clear() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video/multitrack.mkv");
        for forced in [false, true] {
            let mut out = Vec::new();
            ff_stream_pictures(
                &VideoInput::Path(path.clone()),
                5,
                0,
                forced,
                &AtomicBool::new(false),
                |event| {
                    if let PictureEvent::Display(d) = event {
                        out.push(d);
                    }
                    true
                },
            )
            .unwrap();
            assert_eq!(out.len(), 2);
            assert_eq!((out[0].at_ms, out[1].at_ms), (0, 800));
            assert!(out[1].picture.is_none());
            if forced {
                assert!(out[0].picture.is_none());
                continue;
            }
            let p = out[0].picture.as_ref().unwrap();
            assert_eq!(
                (p.x, p.y, p.w, p.h, p.canvas_w, p.canvas_h),
                (28, 28, 8, 8, 64, 64)
            );
            assert_eq!(p.rgba, [255; 256]);
        }
    }
    #[test]
    #[ignore = "set BLAZE_PGS_SAMPLE to a local clip, plus stream and times in ms"]
    fn pgs_at_position() {
        let input = VideoInput::Path(std::env::var_os("BLAZE_PGS_SAMPLE").unwrap().into());
        let stream = std::env::var("BLAZE_PGS_STREAM").unwrap().parse().unwrap();
        let t = std::env::var("BLAZE_PGS_TIME").unwrap().parse().unwrap();
        let start = std::time::Instant::now();
        let mut active = None;
        ff_stream_pictures(
            &input,
            stream,
            t,
            false,
            &AtomicBool::new(false),
            |event| match event {
                PictureEvent::Through(ms) => ms < t + 500,
                PictureEvent::Display(d) => {
                    let pos = d.picture.map(|p| {
                        (
                            p.x,
                            p.y,
                            p.w,
                            p.h,
                            p.rgba.chunks_exact(4).filter(|c| c[3] != 0).count(),
                        )
                    });
                    eprintln!(
                        "PGS at {} ms {:?} after {:?}",
                        d.at_ms,
                        pos,
                        start.elapsed()
                    );
                    if d.at_ms <= t {
                        active = pos;
                    }
                    true
                }
            },
        )
        .unwrap();
        assert!(active.is_some_and(|p| p.4 > 0));
    }
}
