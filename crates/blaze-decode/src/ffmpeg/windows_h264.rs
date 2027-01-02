//! Windows' own H.264 decoder for a film that FFmpeg takes apart (task #458).
//!
//! Most Flash files since about 2008 hold H.264. Media Foundation can't read a Flash file, and our small FFmpeg has no H.264, as Windows brings one.
//! So FFmpeg gives the packets, with their times, places to jump to and the sound beside them, and Windows makes them into pictures.

use std::mem::ManuallyDrop;

use ffmpeg_next as ff;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

use crate::vui::H264Facts;

/// What a decoder answers that needs more packets, as FFmpeg says it.
const MORE: ff::Error = ff::Error::Other {
    errno: ff::util::error::EAGAIN,
};

pub(super) struct H264 {
    decoder: IMFTransform,
    header: Header,
    /// The header goes in front of the next packet.
    begin: bool,
    ended: bool,
    /// Of the packets' times, as FFmpeg counts them.
    unit: (i128, i128),
    output: Option<Output>,
}

/// How Windows lays out a picture, and the memory that it writes each one into.
struct Output {
    buffer: IMFMediaBuffer,
    stride: usize,
    rows: usize,
    /// What's shown of it, as the rest only fills the last blocks: left, top, width, height.
    shown: [usize; 4],
}

impl H264 {
    /// `None` if it isn't H.264, or a kind of it that Windows has no decoder for.
    pub fn open(stream: &ff::format::stream::Stream) -> Option<H264> {
        let parameters = stream.parameters();
        if parameters.id() != ff::codec::Id::H264 {
            return None;
        }
        let header = Header::read(extradata(&parameters))?;
        let facts = header.facts()?;
        if !facts.windows_can {
            return None;
        }
        // Windows' decoder is told no limit, so the size that the header says is held to ours here.
        super::picture_size::check(ff::codec::Id::H264, facts.width, facts.height).ok()?;
        crate::mf_poster::mf_hidden_codec("H.264").ok()?;
        crate::mf_video::ensure_mf();
        let unit = stream.time_base();
        // SAFETY: plain COM calls with objects made here.
        let decoder = unsafe {
            let decoder: IMFTransform =
                CoCreateInstance(&CMSH264DecoderMFT, None, CLSCTX_INPROC_SERVER).ok()?;
            let packets = MFCreateMediaType().ok()?;
            packets
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .ok()?;
            packets.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).ok()?;
            decoder.SetInputType(0, &packets, 0).ok()?;
            decoder
        };
        let mut me = H264 {
            decoder,
            header,
            begin: true,
            ended: false,
            unit: (
                unit.numerator().max(1).into(),
                unit.denominator().max(1).into(),
            ),
            output: None,
        };
        me.choose_output().ok()?;
        Some(me)
    }

    pub fn send(&mut self, packet: &ff::Packet) -> Result<(), ff::Error> {
        let changed = |d: &ff::packet::side_data::SideData| {
            d.kind() == ff::packet::side_data::Type::NewExtraData
        };
        if let Some(header) = packet.side_data().find(changed) {
            if let Some(header) = Header::read(header.data()) {
                self.header = header;
                self.begin = true;
            }
        }
        let mut data = Vec::new();
        if self.begin || packet.is_key() {
            data.extend(&self.header.sets);
        }
        self.header.unpack(packet.data().unwrap_or(&[]), &mut data);
        let at = packet.pts().or(packet.dts());
        // SAFETY: the buffer is as long as what's copied into it, and locked meanwhile.
        let sent = unsafe {
            (|| -> windows::core::Result<()> {
                let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
                let mut to = std::ptr::null_mut();
                buffer.Lock(&mut to, None, None)?;
                std::ptr::copy_nonoverlapping(data.as_ptr(), to, data.len());
                buffer.Unlock()?;
                buffer.SetCurrentLength(data.len() as u32)?;
                let sample = MFCreateSample()?;
                sample.AddBuffer(&buffer)?;
                if let Some(at) = at {
                    sample.SetSampleTime(to_hns(at, self.unit))?;
                }
                self.decoder.ProcessInput(0, &sample, 0)
            })()
        };
        match sent {
            Ok(()) => {
                self.begin = false;
                Ok(())
            }
            Err(e) if e.code() == MF_E_NOTACCEPTING => Err(MORE),
            Err(_) => Err(ff::Error::InvalidData),
        }
    }

    pub fn send_eof(&mut self) -> Result<(), ff::Error> {
        self.ended = true;
        self.say(MFT_MESSAGE_NOTIFY_END_OF_STREAM);
        self.say(MFT_MESSAGE_COMMAND_DRAIN);
        Ok(())
    }

    pub fn flush(&mut self) {
        (self.begin, self.ended) = (true, false);
        self.say(MFT_MESSAGE_COMMAND_FLUSH);
    }

    fn say(&self, message: MFT_MESSAGE_TYPE) {
        // SAFETY: none of the messages sent here has a parameter.
        let _ = unsafe { self.decoder.ProcessMessage(message, 0) };
    }

    pub fn receive(&mut self, frame: &mut ff::frame::Video) -> Result<(), ff::Error> {
        // Windows says what the pictures look like once it has read the header, and again if that changes.
        for _ in 0..4 {
            let Some(output) = &self.output else {
                return Err(ff::Error::InvalidData);
            };
            match self.next_picture(output) {
                Ok(at) => {
                    *frame = output.copy().ok_or(ff::Error::InvalidData)?;
                    let at = at.map(|at| from_hns(at, self.unit));
                    frame.set_pts(at);
                    // SAFETY: a frame that has just been made.
                    unsafe {
                        (*frame.as_mut_ptr()).best_effort_timestamp =
                            at.unwrap_or(ff::ffi::AV_NOPTS_VALUE);
                    }
                    return Ok(());
                }
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let chosen = self.choose_output();
                    chosen.map_err(|_| ff::Error::InvalidData)?;
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT && self.ended => {
                    return Err(ff::Error::Eof)
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Err(MORE),
                Err(_) => return Err(ff::Error::InvalidData),
            }
        }
        Err(ff::Error::InvalidData)
    }

    /// Has Windows write the next picture into the memory for it, and gives its time.
    fn next_picture(&self, output: &Output) -> windows::core::Result<Option<i64>> {
        // SAFETY: the sample holds the buffer whose size Windows named, and both outlive the call. What Windows may add to the struct is let go of.
        unsafe {
            // Windows writes behind what's in there already.
            output.buffer.SetCurrentLength(0)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&output.buffer)?;
            let mut slot = [MFT_OUTPUT_DATA_BUFFER {
                pSample: ManuallyDrop::new(Some(sample.clone())),
                ..Default::default()
            }];
            let made = self.decoder.ProcessOutput(0, &mut slot, &mut 0);
            let [slot] = &mut slot;
            ManuallyDrop::drop(&mut slot.pSample);
            ManuallyDrop::drop(&mut slot.pEvents);
            made.map(|()| sample.GetSampleTime().ok())
        }
    }

    /// NV12, in which the graphics card takes pictures from our other decoders too.
    fn choose_output(&mut self) -> windows::core::Result<()> {
        // SAFETY: plain COM calls; the area is read into a struct of its own size.
        unsafe {
            for n in 0.. {
                let kind = self.decoder.GetOutputAvailableType(0, n)?;
                if kind.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                    continue;
                }
                self.decoder.SetOutputType(0, &kind, 0)?;
                let size = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
                let (width, rows) = ((size >> 32) as usize, size as u32 as usize);
                let stride = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE);
                let mut area = [0u8; size_of::<MFVideoArea>()];
                let area = kind
                    .GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None)
                    .ok()
                    .map(|()| std::ptr::read_unaligned(area.as_ptr().cast::<MFVideoArea>()));
                let shown = area.map_or([0, 0, width, rows], |a| {
                    let of = |n: i32| n.max(0) as usize;
                    let (x, y) = (a.OffsetX.value.into(), a.OffsetY.value.into());
                    [of(x), of(y), of(a.Area.cx), of(a.Area.cy)]
                });
                let bytes = self.decoder.GetOutputStreamInfo(0)?.cbSize;
                self.output = Some(Output {
                    buffer: MFCreateMemoryBuffer(bytes)?,
                    stride: stride.map_or(width, |s| s as usize),
                    rows,
                    shown,
                });
                return Ok(());
            }
        }
        unreachable!("the list of types ends with an error")
    }
}

impl Output {
    fn copy(&self) -> Option<ff::frame::Video> {
        let [left, top, width, height] = self.shown;
        // SAFETY: the slice is as long as Windows says that the buffer is, and is let go of before the buffer is unlocked.
        unsafe {
            let (mut from, mut long) = (std::ptr::null_mut(), 0);
            self.buffer.Lock(&mut from, None, Some(&mut long)).ok()?;
            let all = std::slice::from_raw_parts(from, long as usize);
            let frame = (|| {
                let (gray, colors) = all.split_at_checked(self.stride.checked_mul(self.rows)?)?;
                let mut frame =
                    ff::frame::Video::new(ff::format::Pixel::NV12, width as u32, height as u32);
                for (plane, from, top, rows) in [
                    (0, gray, top, height),
                    (1, colors, top / 2, height.div_ceil(2)),
                ] {
                    let (to_stride, wide) =
                        (frame.stride(plane), width.next_multiple_of(1 + plane));
                    let to = frame.data_mut(plane).chunks_mut(to_stride);
                    let from = from.chunks(self.stride).skip(top);
                    let mut done = 0;
                    for (to, from) in to.zip(from).take(rows) {
                        let left = left & !plane;
                        to.get_mut(..wide)?
                            .copy_from_slice(from.get(left..left + wide)?);
                        done += 1;
                    }
                    (done == rows).then_some(())?;
                }
                Some(frame)
            })();
            let _ = self.buffer.Unlock();
            frame
        }
    }
}

/// Windows counts in 100 ns.
fn to_hns(at: i64, (num, den): (i128, i128)) -> i64 {
    (i128::from(at) * num * 10_000_000).div_euclid(den) as i64
}

/// Back to the film's own count. What was rounded on the way there comes out as it was.
fn from_hns(at: i64, (num, den): (i128, i128)) -> i64 {
    let (at, second) = (i128::from(at) * den, num * 10_000_000);
    (at + second / 2).div_euclid(second) as i64
}

/// What a decoder has to know before the first picture ("parameter sets"), and how the packets are divided.
struct Header {
    /// Each one behind 0, 0, 0, 1, which is how Windows wants it.
    sets: Vec<u8>,
    /// How many bytes say how long a piece of a packet is. 0: the pieces begin with 0, 0, 1 already.
    long: usize,
}

const MARK: [u8; 4] = [0, 0, 0, 1];

impl Header {
    /// From an `avcC`, which Flash and MP4 have, or from what stands in a stream without a container.
    fn read(from: &[u8]) -> Option<Header> {
        if from.starts_with(&[0, 0, 1]) || from.starts_with(&MARK) {
            let sets = from.to_vec();
            return Some(Header { sets, long: 0 });
        }
        let [1, _, _, _, long, rest @ ..] = from else {
            return None;
        };
        let (mut sets, mut rest) = (Vec::new(), rest);
        // First what's said for the whole film, then for its pictures.
        for most in [0x1f, 0xff] {
            let (count, mut left) = rest.split_first()?;
            for _ in 0..count & most {
                let (long, after) = left.split_first_chunk::<2>()?;
                let (set, after) = after.split_at_checked(u16::from_be_bytes(*long).into())?;
                sets.extend(MARK);
                sets.extend(set);
                left = after;
            }
            rest = left;
        }
        let long = usize::from(long & 3) + 1;
        Some(Header { sets, long })
    }

    /// The pieces of a packet with the mark in front of each instead of its length. What doesn't fit is left out.
    fn unpack(&self, packet: &[u8], to: &mut Vec<u8>) {
        if self.long == 0 {
            return to.extend(packet);
        }
        let mut rest = packet;
        while let Some((long, after)) = rest.split_at_checked(self.long) {
            let long = long.iter().fold(0usize, |n, b| n << 8 | usize::from(*b));
            let Some((piece, after)) = after.split_at_checked(long) else {
                break;
            };
            to.extend(MARK);
            to.extend(piece);
            rest = after;
        }
    }

    fn facts(&self) -> Option<H264Facts> {
        crate::vui::h264_facts(&self.sets)
    }
}

fn extradata(of: &ff::codec::Parameters) -> &[u8] {
    // SAFETY: FFmpeg's own pointer and length, and the slice lives as long as the parameters do.
    unsafe {
        let of = &*of.as_ptr();
        match of.extradata.is_null() || of.extradata_size <= 0 {
            true => &[],
            false => std::slice::from_raw_parts(of.extradata, of.extradata_size as usize),
        }
    }
}

/// FFmpeg takes a film's size, pixel shape and colors from its decoder, as what Flash says about them is often wrong or missing. Without one they're
/// read here, from the same header.
pub(super) fn add_facts(ctx: &mut ff::format::context::Input) {
    if ff::decoder::find(ff::codec::Id::H264).is_some() {
        return;
    }
    for stream in ctx.streams() {
        let mut of = stream.parameters();
        if of.id() != ff::codec::Id::H264 {
            continue;
        }
        let Some(facts) = Header::read(extradata(&of)).and_then(|h| h.facts()) else {
            continue;
        };
        // SAFETY: the stream's own parameters, which nothing else reads meanwhile.
        unsafe {
            let of = &mut *of.as_mut_ptr();
            (of.width, of.height) = (facts.width as i32, facts.height as i32);
            if let Some((num, den)) = facts.pixel {
                of.sample_aspect_ratio = ff::ffi::AVRational { num, den };
            }
            // FFmpeg counts them as the stream does, and these are those it has names for.
            let put = |to: *mut i32, said: Option<u8>, last: u8| {
                if let Some(n) = said.filter(|n| (1..=last).contains(n)) {
                    *to = n.into();
                }
            };
            let color = facts.color;
            put((&raw mut of.color_primaries).cast(), color.primaries, 12);
            put((&raw mut of.color_trc).cast(), color.transfer, 18);
            put((&raw mut of.color_space).cast(), color.matrix, 14);
            let range = color.full_range.map(|full| if full { 2 } else { 1 });
            put((&raw mut of.color_range).cast(), range, 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Its second-last set says how the film is packed, with lengths of `long` bytes.
    fn avcc(long: u8) -> Vec<u8> {
        let mut all = vec![1, 66, 0, 10, 0xfc | (long - 1), 0xe1, 0, 9];
        all.extend([0x67, 66, 0, 10, 0xf8, 0x41, 0xa2, 0, 0]);
        all.extend([1, 0, 4, 0x68, 0xce, 0x38, 0x80]);
        all
    }

    #[test]
    fn a_packet_gets_marks_instead_of_lengths() {
        for long in [1, 2, 4] {
            let header = Header::read(&avcc(long)).unwrap();
            let sets = [&MARK, &avcc(1)[8..17], &MARK, &[0x68, 0xce, 0x38, 0x80]];
            assert_eq!(header.sets, sets.concat());
            let length = |n: u32| n.to_be_bytes()[4 - usize::from(long)..].to_vec();
            let packet = [length(2), vec![0x65, 1], length(0), length(1), vec![0x41]].concat();
            let marked = [&MARK[..], &[0x65, 1], &MARK, &MARK, &[0x41]].concat();
            let mut out = Vec::new();
            header.unpack(&packet, &mut out);
            assert_eq!(out, marked, "{long}");
            // One that's cut off gives what's whole in it.
            out.clear();
            header.unpack(
                &[length(1), vec![0x41], length(9), vec![7]].concat(),
                &mut out,
            );
            assert_eq!(out, [&MARK[..], &[0x41]].concat());
        }
        let begun = [0, 0, 1, 0x67, 66];
        let header = Header::read(&begun).unwrap();
        let mut out = Vec::new();
        header.unpack(&begun, &mut out);
        assert_eq!((header.sets, out), (begun.to_vec(), begun.to_vec()));
    }

    #[test]
    fn a_header_that_breaks_off_is_none() {
        let whole = avcc(4);
        for n in 0..whole.len() {
            assert!(Header::read(&whole[..n]).is_none(), "{n}");
        }
        assert!(Header::read(&[1, 66, 0, 10, 0xff, 0xff, 0xff, 0xff, 0x67]).is_none());
    }

    #[test]
    fn a_time_comes_back_as_it_was() {
        for unit in [(1, 1000), (1, 90_000), (1001, 30_000), (1, 10_000_000)] {
            for at in [-3, 0, 1, 2, 67, 33_333, 5_432_900, i64::from(i32::MAX)] {
                assert_eq!(from_hns(to_hns(at, unit), unit), at, "{unit:?}");
            }
        }
    }
}
