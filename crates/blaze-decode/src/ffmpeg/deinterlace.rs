//! One lazy, producer-thread BWDIF graph per interlaced playback segment.
//! The filter owns its temporal neighbours. A keyframe seek drops the graph
//! so a field from before the seek can never be woven into the new picture.

use ff::{frame::Video, Rescale};
use ffmpeg_next as ff;

pub(super) struct Fields {
    // Contexts are handles into the graph. Keep it alive until they drop.
    source: ff::filter::Context,
    sink: ff::filter::Context,
    _graph: ff::filter::Graph,
    time_base: (i32, i32),
    of: (u32, u32, ff::format::Pixel),
    pub(super) draining: bool,
}

impl Fields {
    pub(super) fn new(frame: &Video, time_base: (i32, i32)) -> Result<Self, ff::Error> {
        let mut graph = ff::filter::Graph::new();
        // SAFETY: this thread exclusively owns the new graph. Configure it
        // before adding filters. Avoid a machine-sized thread pool per seek.
        unsafe { (*graph.as_mut_ptr()).nb_threads = 1 };
        let pixel = frame.format().descriptor().ok_or(ff::Error::InvalidData)?;
        let args = format!(
            "video_size={}x{}:pix_fmt={}:time_base={}/{}",
            frame.width(),
            frame.height(),
            pixel.name(),
            time_base.0,
            time_base.1
        );
        let mut add = |name: &str, args: &str| {
            let filter = ff::filter::find(name).ok_or(ff::Error::FilterNotFound)?;
            graph.add(&filter, name, args)
        };
        let mut source = add("buffer", &args)?;
        let mut bwdif = add("bwdif", "mode=send_field:parity=auto:deint=interlaced")?;
        let mut sink = add("buffersink", "")?;
        source.link(0, &mut bwdif, 0);
        bwdif.link(0, &mut sink, 0);
        graph.validate()?;
        Ok(Self {
            source,
            sink,
            _graph: graph,
            time_base,
            of: (frame.width(), frame.height(), frame.format()),
            draining: false,
        })
    }

    /// It's made for pictures of one size. The film may go on in another.
    pub(super) fn takes(&self, frame: &Video) -> bool {
        self.of == (frame.width(), frame.height(), frame.format())
    }

    pub(super) fn push(&mut self, frame: &mut Video, stamp: i64) -> Result<(), ff::Error> {
        // Use the reader's best-effort (or synthesized) timestamp. The raw
        // decoder PTS can be absent on MPEG program streams.
        frame.set_pts(Some(stamp));
        self.source.source().add(frame)
    }

    pub(super) fn finish(&mut self) -> Result<(), ff::Error> {
        self.source.source().flush()?;
        self.draining = true;
        Ok(())
    }

    /// Pull at most one picture per credit. BWDIF doubles the time base's
    /// denominator. Return to the stream clock used by seeks and audio.
    pub(super) fn pull(&mut self, frame: &mut Video) -> Result<Option<i64>, ff::Error> {
        let mut sink = self.sink.sink();
        match sink.frame(frame) {
            Ok(()) => {
                let pts = frame.pts().ok_or(ff::Error::InvalidData)?;
                Ok(Some(pts.rescale(sink.time_base(), self.time_base)))
            }
            Err(ff::Error::Other { errno }) if errno == ff::util::error::EAGAIN => Ok(None),
            Err(ff::Error::Eof) if self.draining => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Another reference to the same picture, wherever it is, also on the graphics card. A `clone` copies it into memory.
pub(super) fn frame_ref(src: &Video) -> Result<Video, String> {
    let mut dst = Video::empty();
    // SAFETY: both frames are live, and `dst` is empty.
    let rc = unsafe { ff::ffi::av_frame_ref(dst.as_mut_ptr(), src.as_ptr()) };
    match rc {
        0.. => Ok(dst),
        _ => Err(format!("FFmpeg frame ref failed ({rc})")),
    }
}

/// The single picture that playback has on screen at `at`, from the interlaced one of that time and those before and after it, as far as
/// they're known. Each comes with its time, in ticks of 1/90,000 s. `None` if it isn't interlaced, or is the only one: nothing says what moves in it.
pub(super) fn still(pictures: &[(i64, &Video)], at: i64) -> Option<Video> {
    let (_, of) = pictures.iter().rev().find(|(time, _)| *time <= at)?;
    if !of.is_interlaced() || pictures.len() < 2 {
        return None;
    }
    let mut fields = Fields::new(of, (1, 90_000)).ok()?;
    // The last one that began by then.
    let mut best: Option<(i64, Video)> = None;
    let mut look = |fields: &mut Fields| {
        let mut out = Video::empty();
        while let Ok(Some(time)) = fields.pull(&mut out) {
            if best.as_ref().is_none_or(|b| b.0 < time && time <= at) {
                best = Some((time, std::mem::replace(&mut out, Video::empty())));
            }
        }
    };
    for (time, picture) in pictures {
        if fields.takes(picture) {
            fields.push(&mut frame_ref(picture).ok()?, *time).ok()?;
            look(&mut fields);
        }
    }
    fields.finish().ok()?;
    look(&mut fields);
    best.map(|(_, picture)| picture)
}

#[cfg(test)]
mod tests {
    use super::*;

    // A vertical edge advances eight pixels per field. Its position reveals
    // both reversed fields and an accidental weave of the two instants.
    fn edge(even: usize, odd: usize, top_first: Option<bool>) -> Video {
        let mut frame = Video::new(ff::format::Pixel::YUV420P, 96, 32);
        let stride = frame.stride(0);
        for (i, row) in frame.data_mut(0).chunks_mut(stride).enumerate() {
            row.fill(16);
            row[..if i % 2 == 0 { even } else { odd }].fill(235);
        }
        frame.data_mut(1).fill(128);
        frame.data_mut(2).fill(128);
        if let Some(top_first) = top_first {
            // SAFETY: the test owns the newly allocated frame exclusively.
            unsafe {
                (*frame.as_mut_ptr()).flags |= ff::ffi::AV_FRAME_FLAG_INTERLACED;
                if top_first {
                    (*frame.as_mut_ptr()).flags |= ff::ffi::AV_FRAME_FLAG_TOP_FIELD_FIRST;
                }
            }
        }
        frame
    }

    /// Where the edge is, if it's at the same place in all lines.
    fn at(picture: &Video) -> usize {
        let lines = picture.data(0).chunks(picture.stride(0)).skip(8).take(16);
        let edges = lines.map(|line| line.iter().take_while(|&&v| v > 128).count());
        let edges: Vec<_> = edges.collect();
        assert!(edges.iter().all(|e| *e == edges[0]), "{edges:?}");
        edges[0]
    }

    #[test]
    fn a_single_picture_shows_a_single_moment() {
        super::super::init::ff_init();
        let film = [(8, 16), (24, 32), (40, 48)].map(|(a, b)| edge(a, b, Some(true)));
        let [before, now, after] = [0, 1, 2].map(|n| (n as i64 * 3600, &film[n]));
        for known in [&[now, after][..], &[before, now], &[before, now, after]] {
            assert_eq!(at(&still(known, 3600).unwrap()), 24, "{}", known.len());
            assert_eq!(at(&still(known, 5000).unwrap()), 24, "{}", known.len());
        }
        assert_eq!(at(&still(&[before, now, after], 5400).unwrap()), 32);
        assert!(still(&[now], 3600).is_none());
        let whole = edge(8, 8, None);
        assert!(still(&[(0, &whole), (3600, &whole)], 0).is_none());
    }

    #[test]
    fn motion_follows_field_order_and_progressive_frames_stay_single() {
        super::super::init::ff_init();
        for top_first in [true, false] {
            let mut fields = Fields::new(&edge(0, 0, None), (1, 1000)).unwrap();
            for n in 0..4 {
                let x = 8 + n * 16;
                let (even, odd) = if top_first { (x, x + 8) } else { (x + 8, x) };
                fields
                    .push(&mut edge(even, odd, Some(top_first)), n as i64 * 40)
                    .unwrap();
            }
            fields.push(&mut edge(72, 72, None), 160).unwrap();
            fields.push(&mut edge(80, 80, None), 200).unwrap();
            fields.finish().unwrap();
            let mut output = Video::empty();
            for (n, t) in [0, 20, 40, 60, 80, 100, 120, 140, 160, 200]
                .into_iter()
                .enumerate()
            {
                assert_eq!(fields.pull(&mut output).unwrap(), Some(t));
                assert!(!output.is_interlaced());
                for row in output.data(0).chunks(output.stride(0)).skip(8).take(16) {
                    let x = row.iter().take_while(|&&value| value > 128).count();
                    assert_eq!(x, 8 + n * 8, "top_first={top_first} t={t}");
                }
                output = Video::empty();
            }
            assert_eq!(fields.pull(&mut output).unwrap(), None);
        }
    }
}
