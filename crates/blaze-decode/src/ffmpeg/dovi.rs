//! Decode per-frame Dolby Vision metadata on the worker. No bitstream parsing
//! on the UI thread and no hand-declared libavutil structure layouts.
#[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
pub(super) fn mapping(frame: &ffmpeg_next::frame::Video) -> Option<blaze_color::dovi::Mapping> {
    use blaze_color::dovi::{Mapping, ROWS};
    unsafe extern "C" {
        fn blaze_dovi(
            frame: *const ffmpeg_next::ffi::AVFrame,
            rows: *mut [f32; 4],
            count: usize,
        ) -> i32;
    }
    frame.side_data(ffmpeg_next::util::frame::side_data::Type::DOVI_METADATA)?;
    let mut p = Mapping {
        rows: [[0.; 4]; ROWS],
    };
    // SAFETY: the frame and its immutable side data outlive the call and the
    // accessor checks the destination row count before writing. No pointer escapes.
    if unsafe { blaze_dovi(frame.as_ptr(), p.rows.as_mut_ptr(), ROWS) } == 0 {
        return None;
    }
    // The signalled linear transform produces HPE LMS. Fold the inverse
    // BT.2020 HPE transform and the renderer's 2020 → 709 into it once.
    let hpe = [
        [3.0643969, -2.1659613, 0.10155741],
        [-0.6561313, 1.7855694, -0.1294395],
        [0.017360633, -0.04724453, 1.0298895],
    ];
    for mat in [hpe, super::color::linear_primaries_matrix(9)] {
        let before = [p.rows[3], p.rows[4], p.rows[5]];
        for (dst, row) in p.rows[3..6].iter_mut().zip(mat) {
            for (j, out) in dst.iter_mut().take(3).enumerate() {
                *out = (0..3).map(|k| row[k] * before[k][j]).sum()
            }
        }
    }
    Some(p)
}

#[cfg(not(any(feature = "ffvideo", all(windows, feature = "ffprobe"))))]
pub(super) fn mapping(_: &ffmpeg_next::frame::Video) -> Option<blaze_color::dovi::Mapping> {
    None
}

pub(super) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(any(feature = "ffvideo", all(windows, feature = "ffprobe")))
        && *ENABLED.get_or_init(|| std::env::var_os("BLAZE_DOVI").is_none_or(|v| v != "0"))
}

/// Route a Dolby Vision HEVC stream through FFmpeg only when the linked
/// build can decode HEVC. A demux-only build leaves it on Media Foundation, which
/// shows the base layer.
#[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
pub fn playback_available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    enabled()
        && *AVAILABLE
            .get_or_init(|| ffmpeg_next::decoder::find(ffmpeg_next::codec::Id::HEVC).is_some())
}

/// The Dolby Vision configuration a container header declares for its HEVC
/// video, read without the stream probe. Posters and Windows frame capture
/// can use the same decoder as
/// playback. A UHD transport stream carries no record, so the standard base
/// and enhancement PIDs stand in for one.
#[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
pub fn header_summary(input: &crate::video::VideoInput) -> Option<crate::DoviSummary> {
    if !playback_available() {
        return None;
    }
    header_dovi(input)
}

#[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
fn header_dovi(input: &crate::video::VideoInput) -> Option<crate::DoviSummary> {
    if matches!(input, crate::video::VideoInput::Dvd(_)) {
        return None;
    }
    let mut opened = super::io::FfInput::open_header(input, None).ok()?;
    header_dovi_in(opened.ctx())
}

/// Which HEVC video Windows decodes with FFmpeg instead of Media Foundation.
/// FFmpeg's HEVC decoder ships in the app, so this is what lets HEVC play on a
/// PC without Microsoft's paid HEVC Video Extensions. `BLAZE_HEVC` chooses:
/// unset is [`All`](HevcRoute::All), `dovi` the Dolby Vision-only routing of
/// 2026-12-20, `mf` none. `BLAZE_DOVI=0`, or an FFmpeg without the HEVC
/// decoder, also means none.
#[cfg(all(windows, feature = "ffprobe"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HevcRoute {
    /// Every HEVC stream.
    All,
    /// Dolby Vision Profiles 5, 7 and 8 only. Media Foundation decodes the rest.
    DolbyVision,
    /// No HEVC: Media Foundation decodes it all.
    MediaFoundation,
}

#[cfg(all(windows, feature = "ffprobe"))]
impl HevcRoute {
    /// This process's routing, read once.
    pub fn current() -> Self {
        static ROUTE: std::sync::OnceLock<HevcRoute> = std::sync::OnceLock::new();
        *ROUTE.get_or_init(|| {
            let setting = std::env::var("BLAZE_HEVC").ok();
            Self::from_setting(setting.as_deref(), playback_available())
        })
    }

    fn from_setting(setting: Option<&str>, decoder: bool) -> Self {
        match setting.map(str::to_ascii_lowercase).as_deref() {
            _ if !decoder => HevcRoute::MediaFoundation,
            Some("mf") => HevcRoute::MediaFoundation,
            Some("dovi") => HevcRoute::DolbyVision,
            _ => HevcRoute::All,
        }
    }

    /// Whether FFmpeg decodes a video whose main stream is (or isn't) HEVC,
    /// with the Dolby Vision configuration the container declares.
    pub fn takes(self, hevc: bool, dovi: Option<crate::DoviSummary>) -> bool {
        let dolby_vision = dovi.is_some_and(|s| matches!(s.profile, 5 | 7 | 8));
        match self {
            HevcRoute::All => hevc || dolby_vision,
            HevcRoute::DolbyVision => dolby_vision,
            HevcRoute::MediaFoundation => false,
        }
    }
}

/// How long looking for the streams of an MPEG program stream may take. Here it's 1 to 20 ms.
#[cfg(all(windows, feature = "ffprobe"))]
const MPEG_STREAMS: std::time::Duration = std::time::Duration::from_secs(20);

/// Whether FFmpeg plays `input`: HEVC ([`HevcRoute::takes`]), the old films that
/// Windows has nothing for (Flash and RealMedia), and MPEG-1 and MPEG-2 outside of a transport
/// stream, as Windows' reader never comes back from some of those. From its container header alone,
/// except for MPEG program streams: 0.2 ms
/// locally, 20–35 ms over SMB, against 0.1–0.5 s for the stream probe. Windows
/// asks before playback, posters and Copy/Export frames, so all three use the
/// same decoder. DVDs have their own route.
#[cfg(all(windows, feature = "ffprobe"))]
pub fn header_route(input: &crate::video::VideoInput) -> bool {
    let route = HevcRoute::current();
    if matches!(input, crate::video::VideoInput::Dvd(_)) {
        return false;
    }
    // An identified file (task #179, audio plan §4) has had its header read already, on the
    // restricted input; the same facts decide the route without a second open.
    if let crate::video::VideoInput::Path(path) = input {
        if let Some(id) = super::identify::identified(path)
            .filter(|id| id.identity == super::identify::Identity::RealVideo)
        {
            return id.old || route.takes(id.hevc, id.dovi);
        }
    }
    let Ok(mut opened) = super::io::FfInput::open_header(input, None) else {
        return false;
    };
    // What an MPEG program stream holds is known from its packets only.
    if opened.ctx().format().name() == "mpeg" && !opened.find_stream_info(MPEG_STREAMS) {
        return false;
    }
    let ctx = opened.ctx();
    if super::probe::is_old_film(ctx) {
        return true;
    }
    let hevc = super::probe::select_video_stream(ctx)
        .is_some_and(|s| s.parameters().id() == ffmpeg_next::codec::Id::HEVC);
    route.takes(hevc, header_dovi_in(ctx))
}

#[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
pub(super) fn header_dovi_in(
    ctx: &ffmpeg_next::format::context::Input,
) -> Option<crate::DoviSummary> {
    use ffmpeg_next::{codec::Id, media::Type};
    let hevc = |s: &ffmpeg_next::format::stream::Stream| {
        let par = s.parameters();
        par.medium() == Type::Video && par.id() == Id::HEVC
    };
    let found = ctx
        .streams()
        .filter(|s| hevc(s))
        .find_map(|s| super::probe::dovi_summary(&s));
    found.or_else(|| {
        let pids = ctx.streams().filter(|s| hevc(s)).map(|s| s.id());
        let pids: Vec<i32> = pids.collect();
        (ctx.format().name() == "mpegts" && pids.contains(&0x1011) && pids.contains(&0x1015))
            .then_some(crate::DoviSummary {
                profile: 7,
                bl_compat_id: 6,
            })
    })
}

/// On UHD transport streams the HEVC enhancement is carried separately.
/// Only match the standard PID pair with a common clock and half-size EL.
/// This is also used by the probe so a cover or secondary video is never
/// advertised as a Dolby Vision layer.
pub(super) fn uhd_stream(
    ctx: &ffmpeg_next::format::context::Input,
    base: &super::probe::VideoFacts,
) -> Option<usize> {
    use ffmpeg_next::codec::Id;
    if ctx.format().name() != "mpegts" || (base.width, base.height) != (3840, 2160) {
        return None;
    }
    let primary = ctx.stream(base.index)?;
    if primary.id() != 0x1011 || primary.parameters().id() != Id::HEVC {
        return None;
    }
    ctx.streams()
        .find(|s| {
            if s.id() != 0x1015 || s.time_base() != primary.time_base() {
                return false;
            }
            let par = s.parameters();
            // SAFETY: the stream's parameters are valid for the input lifetime.
            par.id() == Id::HEVC
                && unsafe { ((*par.as_ptr()).width, (*par.as_ptr()).height) == (1920, 1080) }
        })
        .map(|s| s.index())
}

#[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
pub(super) mod layer {
    use super::super::picture_decoder::PictureDecoder;
    use super::super::{convert::FrameConverter, hw, probe::VideoFacts};
    use blaze_color::dovi::{Enhancement, Picture};
    use ffmpeg_next as ff;
    use std::collections::VecDeque;

    use crate::dovi_nal::unpack;

    // Covers mux skew and the decoders' different reorder depths. The
    // three real FEL samples exercise early, late and backward seeks.
    pub const LOOKAHEAD: usize = 6;
    const MAX_FRAMES: usize = 2 * LOOKAHEAD + 2;

    /// One demux, two decoders. Delay the base by up to six compressed packets
    /// because UHD muxes commonly put the same-time EL immediately after
    /// it, with variable interleaving around random access points. Never
    /// pair by order. A missing/late EL leaves plain HDR10.
    pub struct Layer {
        pub index: Option<usize>,
        length_size: usize,
        scratch: Vec<u8>,
        /// An embedded minimum enhancement layer needs only the RPU
        /// from the primary decoder. Stop decoding empty secondary pictures.
        minimal: bool,
        pub delayed: VecDeque<ff::Packet>,
        decoder: PictureDecoder,
        _hw: Option<hw::HwSession>,
        conv: FrameConverter,
        frames: VecDeque<ff::frame::Video>,
    }
    impl Layer {
        pub fn open(ctx: &ff::format::context::Input, base: &VideoFacts) -> Option<Self> {
            let index = super::uhd_stream(ctx, base);
            let (mut c, length_size) = if let Some(i) = index {
                (
                    super::super::picture_size::context(ctx.stream(i)?.parameters()).ok()?,
                    0,
                )
            } else {
                if (base.width, base.height) != (3840, 2160) {
                    return None;
                }
                let stream = ctx.stream(base.index)?;
                let par = stream.parameters();
                if par.id() != ff::codec::Id::HEVC
                    || super::super::probe::dovi_summary(&stream)?.profile != 7
                {
                    return None;
                }
                // SAFETY: codec parameters are owned by this input. Check
                // the hvcC record length before reading its NAL length size.
                let len = unsafe {
                    let p = &*par.as_ptr();
                    if p.extradata_size < 23 || p.extradata.is_null() || *p.extradata != 1 {
                        return None;
                    }
                    (*p.extradata.add(21) & 3) as usize + 1
                };
                let codec = ff::decoder::find(ff::codec::Id::HEVC)?;
                let mut context = ff::codec::context::Context::new_with_codec(codec);
                super::super::picture_size::hold(&mut context, ff::codec::Id::HEVC);
                (context, len)
            };
            let hw = hw::try_enable(&mut c, ff::codec::Id::HEVC);
            if hw.is_some() {
                // D3D11VA (and VAAPI) decode into a fixed surface pool. Pairing
                // holds up to MAX_FRAMES pictures, so reserve them beyond the
                // decoder's own references. VideoToolbox ignores this.
                // SAFETY: the context is built but not yet opened.
                unsafe { (*c.as_mut_ptr()).extra_hw_frames = MAX_FRAMES as i32 };
            } else {
                hw::software_threads(&mut c);
            }
            let decoder = PictureDecoder::ffmpeg(c.decoder().video().ok()?);
            let conv = FrameConverter::new((1920, 1080), (1920, 1080), 0, &decoder, true, true);
            Some(Self {
                index,
                length_size,
                scratch: Vec::new(),
                minimal: false,
                delayed: VecDeque::with_capacity(LOOKAHEAD + 1),
                decoder,
                _hw: hw,
                conv,
                frames: VecDeque::with_capacity(MAX_FRAMES),
            })
        }
        pub fn flush(&mut self) {
            hw::flush_video(&mut self.decoder);
            self.frames.clear();
            self.delayed.clear();
            self.minimal = false;
        }
        pub fn embedded(&mut self, base: &ff::Packet) {
            if self.minimal {
                return;
            }
            let Some(src) = base.data() else { return };
            if unpack(src, self.length_size, &mut self.scratch).is_none() {
                return;
            }
            let mut packet = ff::Packet::new(self.scratch.len());
            let Some(data) = packet.data_mut() else {
                return;
            };
            data.copy_from_slice(&self.scratch);
            packet.set_pts(base.pts());
            packet.set_dts(base.dts());
            self.feed(Some(&packet));
        }
        pub fn feed(&mut self, packet: Option<&ff::Packet>) {
            if let Some(p) = packet {
                if self.decoder.send_packet(p).is_err() {
                    return;
                }
            } else {
                let _ = self.decoder.send_eof();
            }
            loop {
                let mut frame = ff::frame::Video::empty();
                if self.decoder.receive_frame(&mut frame).is_err() {
                    break;
                }
                if (frame.width(), frame.height()) != (1920, 1080) || frame.pts().is_none() {
                    continue;
                }
                if self.frames.len() == MAX_FRAMES {
                    self.frames.pop_front();
                }
                self.frames.push_back(frame);
            }
        }
        pub fn pair(&mut self, base: &ff::frame::Video) -> Option<Picture> {
            let embedded = self.index.is_none();
            let meta = if embedded {
                let mapping = super::mapping(base)?;
                if !mapping.has_residual() {
                    if !self.minimal {
                        self.minimal = true;
                        self.frames.clear();
                        hw::flush_video(&mut self.decoder);
                    }
                    return Some(Picture {
                        mapping,
                        enhancement: None,
                    });
                }
                self.minimal = false;
                Some(mapping)
            } else {
                None
            };
            let pts = base.pts()?;
            let pos = self.frames.iter().position(|v| v.pts() == Some(pts))?;
            // Both decoders deliver display order. Release surfaces skipped
            // during the seek run-up instead of retaining them until eviction.
            self.frames.drain(..pos);
            let frame = self.frames.pop_front()?;
            let mapping = meta.or_else(|| super::mapping(&frame))?;
            let enhancement = if mapping.has_residual() {
                let sw = hw::transfer_if_hw(&frame).ok()?;
                let (pixels, width, height) =
                    self.conv.convert(sw.as_ref().unwrap_or(&frame)).ok()?;
                if self.conv.output_format() != crate::PixelFormat::P010 {
                    return None;
                }
                Some(Enhancement {
                    width,
                    height,
                    pixels,
                })
            } else {
                None
            };
            Some(Picture {
                mapping,
                enhancement,
            })
        }
    }
}

/// CPU counterpart to fs_dovi for posters, stills, rotated clips and
/// devices without P010 textures. Chroma is sampled at pixel centres.
pub(super) fn scene_fp16(
    frame: &ffmpeg_next::frame::Video,
    m: &blaze_color::dovi::Mapping,
) -> Vec<u8> {
    static PQ: std::sync::OnceLock<Box<[f32]>> = std::sync::OnceLock::new();
    let lut = PQ.get_or_init(|| {
        (0..=u16::MAX)
            .map(|i| super::color::pq_to_scrgb(i as f32 / 65535.))
            .collect()
    });
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    let (ys, cs) = (frame.stride(0), frame.stride(1));
    let (luma, chroma) = (frame.data(0), frame.data(1));
    let mut pixels = vec![0; w * h * 8];
    let workers =
        std::thread::available_parallelism().map_or(1, |v| v.get().saturating_sub(2).max(1));
    let rows = h.div_ceil(workers).max(32);
    let read = |p: &[u8], i: usize| u16::from_le_bytes([p[i], p[i + 1]]) as f32 / 65536.;
    let neighbour = |i: usize, n: usize| {
        if i.is_multiple_of(2) {
            (i / 2).saturating_sub(1)
        } else {
            (i / 2 + 1).min((n - 1) / 2)
        }
    };
    std::thread::scope(|s| {
        for (band, buf) in pixels.chunks_mut(w * 8 * rows).enumerate() {
            s.spawn(move || {
                for (r, row) in buf.chunks_exact_mut(w * 8).enumerate() {
                    let y = band * rows + r;
                    let a = (y / 2) * cs;
                    let b = neighbour(y, h) * cs;
                    for (x, dst) in row.chunks_exact_mut(8).enumerate() {
                        let i = x / 2 * 4;
                        let j = neighbour(x, w) * 4;
                        let sample = |c| {
                            (9. * read(chroma, a + i + c)
                                + 3. * read(chroma, a + j + c)
                                + 3. * read(chroma, b + i + c)
                                + read(chroma, b + j + c))
                                / 16.
                        };
                        let base = [read(luma, y * ys + 2 * x), sample(0), sample(2)];
                        let rgb = m.to_scene(base, None, |v| lut[(v * 65535. + 0.5) as usize]);
                        for (d, c) in dst.chunks_exact_mut(2).zip([rgb[0], rgb[1], rgb[2], 1.]) {
                            d.copy_from_slice(
                                &half::f16::from_f32(c.clamp(-65504., 65504.)).to_le_bytes(),
                            );
                        }
                    }
                }
            });
        }
    });
    pixels
}

#[cfg(all(test, windows, feature = "ffprobe"))]
mod tests {
    use crate::video::VideoInput;
    use crate::DoviSummary;

    fn fixture(name: &str) -> VideoInput {
        VideoInput::Path(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/video")
                .join(name),
        )
    }

    const P5: DoviSummary = DoviSummary {
        profile: 5,
        bl_compat_id: 0,
    };

    #[test]
    fn the_header_names_dolby_vision_without_the_stream_probe() {
        assert_eq!(super::header_dovi(&fixture("dovi_p5.mp4")), Some(P5));
        assert_eq!(super::header_dovi(&fixture("hdr_pq.mp4")), None);
        assert_eq!(super::header_dovi(&fixture("frame_index.ts")), None);
    }

    #[test]
    fn the_details_probe_reports_dolby_vision_beside_the_catalog() {
        let (_, dovi) = crate::ff_probe_tracks_dovi(&fixture("dovi_p5.mp4"), 1).unwrap();
        assert_eq!(dovi, Some(P5));
        let (_, plain) = crate::ff_probe_tracks_dovi(&fixture("hdr_pq.mp4"), 1).unwrap();
        assert_eq!(plain, None);
    }

    /// The route needs FFmpeg's HEVC decoder. A demux-only build keeps
    /// Media Foundation, so the gate must never claim a stream it cannot play.
    #[test]
    fn the_route_follows_the_linked_hevc_decoder() {
        let hevc = ffmpeg_next::decoder::find(ffmpeg_next::codec::Id::HEVC).is_some();
        assert_eq!(super::playback_available(), hevc && super::enabled());
        assert_eq!(
            super::header_summary(&fixture("dovi_p5.mp4")),
            super::playback_available().then_some(P5)
        );
    }

    #[test]
    fn blaze_hevc_chooses_which_hevc_ffmpeg_decodes() {
        use super::HevcRoute::*;
        let from = super::HevcRoute::from_setting;
        assert_eq!(from(None, true), All);
        assert_eq!(from(Some("ffmpeg"), true), All);
        assert_eq!(from(Some("DoVi"), true), DolbyVision);
        assert_eq!(from(Some("mf"), true), MediaFoundation);
        // Without FFmpeg's HEVC decoder nothing can move off Media Foundation.
        assert_eq!(from(None, false), MediaFoundation);
        assert_eq!(from(Some("dovi"), false), MediaFoundation);

        let p8 = DoviSummary {
            profile: 8,
            bl_compat_id: 1,
        };
        let p4 = DoviSummary {
            profile: 4,
            bl_compat_id: 2,
        };
        assert!(All.takes(true, None));
        assert!(!All.takes(false, None));
        assert!(DolbyVision.takes(true, Some(p8)));
        assert!(DolbyVision.takes(true, Some(P5)));
        assert!(!DolbyVision.takes(true, None));
        assert!(!DolbyVision.takes(true, Some(p4)));
        assert!(!MediaFoundation.takes(true, Some(P5)));
    }

    /// What moving HEVC posters to FFmpeg costs: each file's Media Foundation
    /// scored walk against FFmpeg's at a 1920x1080 fit, twice, alternating which
    /// goes first so neither always reads a warm cache. Media Foundation needs
    /// the HEVC Video Extensions for this.
    #[test]
    #[ignore = "set PB_HEVC_POSTER_LIST to a file listing HEVC video paths"]
    fn hevc_poster_timing() {
        use std::time::Instant;
        let list = std::env::var("PB_HEVC_POSTER_LIST").unwrap();
        let fit = Some(crate::FitBox {
            max_width: 1920,
            max_height: 1080,
        });
        let thumb = crate::FitBox {
            max_width: 256,
            max_height: 256,
        };
        let cancel = std::sync::atomic::AtomicBool::new(false);
        for path in std::fs::read_to_string(list).unwrap().lines() {
            let path = path.trim();
            if path.is_empty() {
                continue;
            }
            let input = VideoInput::Path(path.into());
            let mf = || {
                let t = Instant::now();
                let r =
                    crate::decode_video_poster_select(&input, fit, thumb, false, false, &cancel);
                (t.elapsed().as_secs_f64(), r.is_ok())
            };
            let ff = || {
                let t = Instant::now();
                let r = crate::ff_decode_video_poster(&input, fit, &cancel);
                (t.elapsed().as_secs_f64(), r.is_ok())
            };
            let (m1, f1) = (mf(), ff());
            let (f2, m2) = (ff(), mf());
            let name = std::path::Path::new(path)
                .file_name()
                .unwrap()
                .to_string_lossy();
            let short: String = name.chars().take(24).collect();
            eprintln!(
                "{short:24} MF {:.2}s {:.2}s ok={}  FFmpeg {:.2}s {:.2}s ok={}",
                m1.0,
                m2.0,
                m1.1 && m2.1,
                f1.0,
                f2.0,
                f1.1 && f2.1
            );
        }
    }

    /// Every HEVC file goes to FFmpeg by default, Dolby Vision or not; other
    /// codecs stay on Media Foundation.
    #[test]
    fn the_header_route_takes_all_hevc() {
        let all = super::HevcRoute::current() == super::HevcRoute::All;
        assert_eq!(super::header_route(&fixture("hdr_pq.mp4")), all);
        assert_eq!(super::header_route(&fixture("hdr_pq.mkv")), all);
        assert_eq!(
            super::header_route(&fixture("dovi_p5.mp4")),
            super::playback_available()
        );
        assert!(!super::header_route(&fixture("frame_index.ts")));
        assert!(!super::header_route(&fixture("rotated90.mp4")));
    }
}
