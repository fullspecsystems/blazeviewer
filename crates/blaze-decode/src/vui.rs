//! Colour tags from a compressed video stream's own sequence parameter set: the VUI of an
//! HEVC (H.265 §7.3.2.2, Annex E) or H.264 (§7.3.2.1.1, Annex E) SPS.
//!
//! A container may carry the same tags (an MP4 `colr` box, a Matroska `Colour` element), and
//! Media Foundation reports only those. Its Matroska source ignores the stream's own VUI, so an
//! HDR10 MKV with no `Colour` element came out SDR on Windows. The parameter sets reach us
//! anyway, as `MF_MT_MPEG_SEQUENCE_HEADER` (Annex B), so `mf_hw::native_color` fills each tag
//! the container left out from here.
//!
//! Pure and bounded: the bytes come from whatever file the user browses to, so every read is
//! checked, every count is capped at the spec's limit, and anything malformed is `None`.

/// The colour description an SPS carries. `None` fields were absent or "unspecified".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct StreamColor {
    /// Luma bit depth, 8 to 16.
    pub bit_depth: u8,
    /// H.273 colour primaries (1 = BT.709, 9 = BT.2020, 12 = P3-D65 …).
    pub primaries: Option<u8>,
    /// H.273 transfer characteristics (1 = BT.709, 16 = PQ, 18 = HLG …).
    pub transfer: Option<u8>,
    /// H.273 matrix coefficients (0 = RGB, 1 = BT.709, 9 = BT.2020 NCL …).
    pub matrix: Option<u8>,
    /// `video_full_range_flag`, when the VUI signals a video type at all.
    pub full_range: Option<bool>,
}

/// The rest of what an H.264 stream says about its pictures, for a film with no decoder that reads it (task #458).
#[cfg_attr(not(all(windows, feature = "ffmpeg")), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct H264Facts {
    /// As shown, without the edge that only fills the last blocks.
    pub width: u32,
    pub height: u32,
    /// The shape of a pixel, if it's given.
    pub pixel: Option<(i32, i32)>,
    pub color: StreamColor,
    /// Whether its colors are at half the size (4:2:0) with 8 bits each, the only kind Windows' decoder has.
    pub windows_can: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Codec {
    Hevc,
    H264,
}

/// The first SPS in an Annex B byte stream (start-code delimited NAL units), parsed. `None` when
/// there is no SPS or it doesn't parse as far as the VUI flag.
pub(crate) fn from_annex_b(codec: Codec, bytes: &[u8]) -> Option<StreamColor> {
    let sps = annex_b_nals(bytes).find(|nal| match codec {
        Codec::Hevc => nal.len() > 2 && (nal[0] >> 1) & 0x3f == 33,
        Codec::H264 => nal.len() > 1 && nal[0] & 0x1f == 7,
    })?;
    let header = match codec {
        Codec::Hevc => 2,
        Codec::H264 => 1,
    };
    let rbsp = unescape(&sps[header..]);
    let mut r = Bits::new(&rbsp);
    match codec {
        Codec::Hevc => hevc_sps(&mut r),
        Codec::H264 => h264_sps(&mut r).map(|facts| facts.color),
    }
}

/// All of it, of the first SPS in an Annex B byte stream.
#[cfg_attr(not(all(windows, feature = "ffmpeg")), allow(dead_code))]
pub(crate) fn h264_facts(bytes: &[u8]) -> Option<H264Facts> {
    let sps = annex_b_nals(bytes).find(|nal| nal.len() > 1 && nal[0] & 0x1f == 7)?;
    h264_sps(&mut Bits::new(&unescape(&sps[1..])))
}

/// NAL unit payloads between `00 00 01` start codes (a four-byte `00 00 00 01` leaves its extra
/// zero on the previous unit, trimmed here as trailing zero bytes).
fn annex_b_nals(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        if bytes[i] == 0 && bytes[i + 1] == 0 && bytes[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let ends: Vec<usize> = starts
        .iter()
        .skip(1)
        .map(|&s| s - 3)
        .chain(std::iter::once(bytes.len()))
        .collect();
    starts.into_iter().zip(ends).map(move |(s, e)| {
        let mut nal = &bytes[s..e];
        while let [rest @ .., 0] = nal {
            nal = rest;
        }
        nal
    })
}

/// Drop emulation-prevention bytes (`00 00 03` → `00 00`).
fn unescape(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

/// An MSB-first bit reader; every read is `None` past the end.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Bits { data, pos: 0 }
    }

    fn bit(&mut self) -> Option<bool> {
        let byte = *self.data.get(self.pos / 8)?;
        let bit = byte >> (7 - self.pos % 8) & 1;
        self.pos += 1;
        Some(bit == 1)
    }

    fn u(&mut self, n: u32) -> Option<u32> {
        debug_assert!(n <= 32);
        let mut v = 0u32;
        for _ in 0..n {
            v = v << 1 | self.bit()? as u32;
        }
        Some(v)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        let end = self.pos.checked_add(n)?;
        if end > self.data.len() * 8 {
            return None;
        }
        self.pos = end;
        Some(())
    }

    /// Exp-Golomb `ue(v)`, up to 32 bits of value.
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        let rest = self.u(zeros)?;
        Some(((1u64 << zeros) - 1 + rest as u64).min(u32::MAX as u64) as u32)
    }

    /// `ue(v)` no larger than `max` (a spec range), else malformed.
    fn ue_max(&mut self, max: u32) -> Option<u32> {
        self.ue().filter(|&v| v <= max)
    }

    fn se(&mut self) -> Option<i32> {
        let k = self.ue()? as i64;
        Some(if k % 2 == 1 { (k + 1) / 2 } else { -(k / 2) } as i32)
    }
}

/// `profile_tier_level(1, max_sub_layers_minus1)` (H.265 §7.3.3), skipped.
fn hevc_profile_tier_level(r: &mut Bits, max_sub_layers_minus1: u32) -> Option<()> {
    // general profile space/tier/idc, 32 compatibility flags, 48 constraint bits, level.
    r.skip(96)?;
    let mut present = [(false, false); 7];
    for p in present.iter_mut().take(max_sub_layers_minus1 as usize) {
        *p = (r.bit()?, r.bit()?);
    }
    if max_sub_layers_minus1 > 0 {
        r.skip(2 * (8 - max_sub_layers_minus1 as usize))?;
    }
    for &(profile, level) in present.iter().take(max_sub_layers_minus1 as usize) {
        if profile {
            r.skip(88)?;
        }
        if level {
            r.skip(8)?;
        }
    }
    Some(())
}

/// `scaling_list_data()` (H.265 §7.3.4), skipped.
fn hevc_scaling_list_data(r: &mut Bits) -> Option<()> {
    for size_id in 0..4 {
        let step = if size_id == 3 { 3 } else { 1 };
        for _ in (0..6).step_by(step) {
            if !r.bit()? {
                r.ue_max(5)?; // scaling_list_pred_matrix_id_delta
            } else {
                let coefs = 64.min(1 << (4 + (size_id << 1)));
                if size_id > 1 {
                    r.se()?; // scaling_list_dc_coef_minus8
                }
                for _ in 0..coefs {
                    r.se()?;
                }
            }
        }
    }
    Some(())
}

/// The SPS's `st_ref_pic_set(i)` list (H.265 §7.3.7), skipped. Only the count of each set's
/// delta POCs matters, because a later set predicted from it reads one flag pair per entry.
fn hevc_short_term_ref_pic_sets(r: &mut Bits, count: u32) -> Option<()> {
    // sps_max_dec_pic_buffering is at most 16, so no set lists more pictures than that.
    const MAX_PICS: u32 = 16;
    let mut num_delta_pocs = Vec::with_capacity(count as usize);
    for idx in 0..count as usize {
        let inter = idx != 0 && r.bit()?;
        let n = if inter {
            // In the SPS the reference set is always the previous one (no delta_idx_minus1).
            r.bit()?; // delta_rps_sign
            r.ue_max(1 << 15)?; // abs_delta_rps_minus1
            let mut n = 0;
            for _ in 0..=num_delta_pocs[idx - 1] {
                let used = r.bit()?;
                let use_delta = used || r.bit()?;
                n += use_delta as u32;
            }
            n
        } else {
            let negative = r.ue_max(MAX_PICS)?;
            let positive = r.ue_max(MAX_PICS)?;
            for _ in 0..negative + positive {
                r.ue_max(1 << 15)?; // delta_poc_s*_minus1
                r.bit()?; // used_by_curr_pic_s*_flag
            }
            negative + positive
        };
        if n > MAX_PICS {
            return None;
        }
        num_delta_pocs.push(n);
    }
    Some(())
}

fn hevc_sps(r: &mut Bits) -> Option<StreamColor> {
    r.skip(4)?; // sps_video_parameter_set_id
    let max_sub_layers_minus1 = r.u(3)?;
    if max_sub_layers_minus1 > 6 {
        return None;
    }
    r.skip(1)?; // sps_temporal_id_nesting_flag
    hevc_profile_tier_level(r, max_sub_layers_minus1)?;
    r.ue_max(15)?; // sps_seq_parameter_set_id
    let chroma_format_idc = r.ue_max(3)?;
    if chroma_format_idc == 3 {
        r.skip(1)?; // separate_colour_plane_flag
    }
    r.ue()?; // pic_width_in_luma_samples
    r.ue()?; // pic_height_in_luma_samples
    if r.bit()? {
        // conformance window offsets
        for _ in 0..4 {
            r.ue()?;
        }
    }
    let bit_depth = 8 + r.ue_max(8)?;
    r.ue_max(8)?; // bit_depth_chroma_minus8
    let log2_max_poc_lsb = 4 + r.ue_max(12)?;
    let ordering_info_for_all = r.bit()?;
    let first = if ordering_info_for_all {
        0
    } else {
        max_sub_layers_minus1
    };
    for _ in first..=max_sub_layers_minus1 {
        // max_dec_pic_buffering_minus1, max_num_reorder_pics, max_latency_increase_plus1
        r.ue_max(15)?;
        r.ue_max(15)?;
        r.ue()?;
    }
    for _ in 0..6 {
        // coding/transform block sizes, transform hierarchy depths
        r.ue_max(32)?;
    }
    if r.bit()? && r.bit()? {
        // scaling_list_enabled_flag, sps_scaling_list_data_present_flag
        hevc_scaling_list_data(r)?;
    }
    r.skip(2)?; // amp_enabled_flag, sample_adaptive_offset_enabled_flag
    if r.bit()? {
        // pcm_enabled_flag: sample bit depths (4 + 4), block sizes, loop filter flag
        r.skip(8)?;
        r.ue_max(32)?;
        r.ue_max(32)?;
        r.skip(1)?;
    }
    let sets = r.ue_max(64)?;
    hevc_short_term_ref_pic_sets(r, sets)?;
    if r.bit()? {
        // long_term_ref_pics_present_flag
        let n = r.ue_max(32)?;
        for _ in 0..n {
            r.skip(log2_max_poc_lsb as usize + 1)?; // lt_ref_pic_poc_lsb_sps, used flag
        }
    }
    r.skip(2)?; // sps_temporal_mvp_enabled_flag, strong_intra_smoothing_enabled_flag
    let mut color = StreamColor {
        bit_depth: bit_depth as u8,
        ..StreamColor::default()
    };
    if r.bit()? {
        vui_colour(r, &mut color);
    }
    Some(color)
}

/// `scaling_list(size)` of an H.264 SPS (§7.3.2.1.1.1), skipped.
fn h264_scaling_list(r: &mut Bits, size: usize) -> Option<()> {
    let (mut last, mut next) = (8i32, 8i32);
    for _ in 0..size {
        if next != 0 {
            let delta = r.se()?;
            if !(-128..=127).contains(&delta) {
                return None;
            }
            next = (last + delta + 256) % 256;
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

fn h264_sps(r: &mut Bits) -> Option<H264Facts> {
    let profile_idc = r.u(8)?;
    r.skip(16)?; // constraint flags, level_idc
    r.ue_max(31)?; // seq_parameter_set_id
    let (mut bit_depth, mut chroma_format_idc) = (8, 1);
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = r.ue_max(3)?;
        if chroma_format_idc == 3 {
            r.skip(1)?; // separate_colour_plane_flag
        }
        bit_depth = 8 + r.ue_max(6)?;
        r.ue_max(6)?; // bit_depth_chroma_minus8
        r.skip(1)?; // qpprime_y_zero_transform_bypass_flag
        if r.bit()? {
            // seq_scaling_matrix_present_flag
            let lists = if chroma_format_idc == 3 { 12 } else { 8 };
            for i in 0..lists {
                if r.bit()? {
                    h264_scaling_list(r, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    r.ue_max(12)?; // log2_max_frame_num_minus4
    match r.ue_max(2)? {
        0 => {
            r.ue_max(12)?; // log2_max_pic_order_cnt_lsb_minus4
        }
        1 => {
            r.skip(1)?; // delta_pic_order_always_zero_flag
            r.se()?; // offset_for_non_ref_pic
            r.se()?; // offset_for_top_to_bottom_field
            let cycle = r.ue_max(255)?;
            for _ in 0..cycle {
                r.se()?;
            }
        }
        _ => {}
    }
    r.ue()?; // max_num_ref_frames
    r.skip(1)?; // gaps_in_frame_num_value_allowed_flag
    let width = (r.ue_max(1 << 12)? + 1) * 16; // pic_width_in_mbs_minus1
    let rows = (r.ue_max(1 << 12)? + 1) * 16; // pic_height_in_map_units_minus1
    let fields = if r.bit()? {
        1
    } else {
        r.skip(1)?; // frame_mbs_only_flag = 0: mb_adaptive_frame_field_flag
        2
    };
    let height = rows * fields;
    r.skip(1)?; // direct_8x8_inference_flag
    let (mut across, mut down) = (0, 0);
    if r.bit()? {
        // frame cropping offsets: left, right, top, bottom, counted in the steps of the colors
        let step = |halved| if halved { 2 } else { 1 };
        let mut cut = |step: u32| {
            let both = r.ue_max(1 << 16)? + r.ue_max(1 << 16)?;
            Some(both * step)
        };
        across = cut(step(matches!(chroma_format_idc, 1 | 2)))?;
        down = cut(step(chroma_format_idc == 1) * fields)?;
    }
    let mut color = StreamColor {
        bit_depth: bit_depth as u8,
        ..StreamColor::default()
    };
    let pixel = match r.bit()? {
        true => vui_colour(r, &mut color),
        false => None,
    };
    Some(H264Facts {
        width: width.checked_sub(across).filter(|&n| n > 0)?,
        height: height.checked_sub(down).filter(|&n| n > 0)?,
        pixel,
        color,
        windows_can: bit_depth == 8 && chroma_format_idc == 1,
    })
}

/// The start of `vui_parameters()`, common to both codecs (Annex E): aspect ratio, overscan,
/// then the video signal type with its colour description. Stops there; a truncated VUI keeps
/// whatever it read. Gives the shape of a pixel.
fn vui_colour(r: &mut Bits, color: &mut StreamColor) -> Option<(i32, i32)> {
    /// `aspect_ratio_idc` 1 to 16 (Table E-1).
    const SHAPES: [(i32, i32); 16] = [
        (1, 1),
        (12, 11),
        (10, 11),
        (16, 11),
        (40, 33),
        (24, 11),
        (20, 11),
        (32, 11),
        (80, 33),
        (18, 11),
        (15, 11),
        (64, 33),
        (160, 99),
        (4, 3),
        (3, 2),
        (2, 1),
    ];
    let mut pixel = None;
    let mut read = || -> Option<()> {
        if r.bit()? {
            pixel = match r.u(8)? {
                255 => Some((r.u(16)? as i32, r.u(16)? as i32)), // Extended_SAR
                n => SHAPES.get((n as usize).wrapping_sub(1)).copied(),
            };
        }
        if r.bit()? {
            r.skip(1)?; // overscan_appropriate_flag
        }
        if r.bit()? {
            // video_signal_type_present_flag
            r.skip(3)?; // video_format
            color.full_range = Some(r.bit()?);
            if r.bit()? {
                let specified = |v: u32, reserved: &[u32]| {
                    (v != 2 && !reserved.contains(&v)).then_some(v as u8)
                };
                color.primaries = specified(r.u(8)?, &[0, 3]);
                color.transfer = specified(r.u(8)?, &[0, 3]);
                color.matrix = specified(r.u(8)?, &[3]);
            }
        }
        Some(())
    };
    let _ = read();
    pixel.filter(|&(across, down)| across > 0 && down > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// An SPS NAL (header included, emulation prevention intact) behind a start code.
    fn annex_b(sps_hex: &str) -> Vec<u8> {
        let mut b = vec![0, 0, 0, 1];
        b.extend(hex(sps_hex));
        b
    }

    fn color(
        bit_depth: u8,
        primaries: Option<u8>,
        transfer: Option<u8>,
        matrix: Option<u8>,
        full_range: Option<bool>,
    ) -> StreamColor {
        StreamColor {
            bit_depth,
            primaries,
            transfer,
            matrix,
            full_range,
        }
    }

    // Parameter sets from x265 3.6 and x264 (ffmpeg 7.1.1), checked against ffprobe's reading
    // of the same streams.
    const X265_PQ10: &str = "42010102200000030090000003000003003ca00a080b9f6d96566924caf016a122012080000003008000000f04";
    const X265_HLG10_FULL: &str = "42010102200000030090000003000003003ca00a080b9f6d96566924caf016e122412080000003008000000f04";
    const X265_UNTAGGED10: &str =
        "42010102200000030090000003000003003ca00a080b9f6d96566924caf0168080000003008000000f04";
    const X265_444_12_PQ: &str = "420101040800000300980800000300003c9001410173e5294b2b349265780b5091009040000003004000000782";
    const X265_8BIT_709_SCALING: &str = "42010101600000030090000003000003003ca00a080b9f796566924e5780da808080820000030002000003003c10";
    const X264_PQ10: &str = "676e000da6cd941419f9f016a1220128000003000800000301e078a14cb0";
    const X264_CQM_709_FULL: &str = "6764000dacd941419f9f016e02020280000003008000001e078a14cb";
    const X264_BASELINE_601: &str = "6742c00dd901419f9f016a0c0c0c80000003008000001e078a1524";
    const X264_INTERLACED_UNTAGGED: &str = "67640015acd941433f260220000003002000000783e28532c0";

    #[test]
    fn hevc_parameter_sets_from_x265() {
        let hevc = |s| from_annex_b(Codec::Hevc, &annex_b(s));
        assert_eq!(
            hevc(X265_PQ10),
            Some(color(10, Some(9), Some(16), Some(9), Some(false)))
        );
        assert_eq!(
            hevc(X265_HLG10_FULL),
            Some(color(10, Some(9), Some(18), Some(9), Some(true)))
        );
        // x265 always signals the range, even with no colour description.
        assert_eq!(
            hevc(X265_UNTAGGED10),
            Some(color(10, None, None, None, Some(false)))
        );
        assert_eq!(
            hevc(X265_444_12_PQ),
            Some(color(12, Some(9), Some(16), Some(9), Some(false)))
        );
        assert_eq!(
            hevc(X265_8BIT_709_SCALING),
            Some(color(8, Some(1), Some(1), Some(1), Some(false)))
        );
    }

    #[test]
    fn h264_parameter_sets_from_x264() {
        let avc = |s| from_annex_b(Codec::H264, &annex_b(s));
        assert_eq!(
            avc(X264_PQ10),
            Some(color(10, Some(9), Some(16), Some(9), Some(false)))
        );
        // cqm=jvt: explicit scaling lists ahead of the VUI.
        assert_eq!(
            avc(X264_CQM_709_FULL),
            Some(color(8, Some(1), Some(1), Some(1), Some(true)))
        );
        assert_eq!(
            avc(X264_BASELINE_601),
            Some(color(8, Some(6), Some(6), Some(6), Some(false)))
        );
        assert_eq!(
            avc(X264_INTERLACED_UNTAGGED),
            Some(color(8, None, None, None, None))
        );
    }

    /// Media Foundation's sequence header is VPS, SPS and PPS behind four-byte start codes; the
    /// SPS is found among them, and the other codec's SPS type is not mistaken for it.
    #[test]
    fn finds_the_sps_among_other_units() {
        let mut stream = vec![0, 0, 0, 1, 0x40, 0x01, 0x0c, 0x01, 0xff, 0xff, 0, 0, 0];
        stream.extend(annex_b(X265_PQ10));
        stream.extend([0, 0, 1, 0x44, 0x01, 0xc1, 0x72, 0xb4, 0x62, 0x40]);
        assert_eq!(
            from_annex_b(Codec::Hevc, &stream).map(|c| c.transfer),
            Some(Some(16))
        );
        assert_eq!(from_annex_b(Codec::H264, &stream), None);
        assert_eq!(from_annex_b(Codec::Hevc, &[]), None);
        assert_eq!(from_annex_b(Codec::Hevc, &[0, 0, 1]), None);
    }

    /// Every prefix of a real SPS parses or returns `None`; none panics. A cut inside the VUI
    /// keeps what was read before it.
    #[test]
    fn truncated_parameter_sets_never_panic() {
        for (codec, sps) in [
            (Codec::Hevc, X265_PQ10),
            (Codec::Hevc, X265_444_12_PQ),
            (Codec::Hevc, X265_8BIT_709_SCALING),
            (Codec::H264, X264_PQ10),
            (Codec::H264, X264_CQM_709_FULL),
        ] {
            let full = annex_b(sps);
            for len in 0..full.len() {
                let _ = from_annex_b(codec, &full[..len]);
            }
        }
    }

    /// Writes an SPS bit by bit, for the branches the encoders above never take.
    #[derive(Default)]
    struct Writer {
        bits: Vec<bool>,
    }

    impl Writer {
        fn u(&mut self, n: u32, v: u32) -> &mut Self {
            for i in (0..n).rev() {
                self.bits.push(v >> i & 1 == 1);
            }
            self
        }
        fn flag(&mut self, b: bool) -> &mut Self {
            self.u(1, b as u32)
        }
        fn ue(&mut self, v: u32) -> &mut Self {
            let x = v as u64 + 1;
            let len = 64 - x.leading_zeros();
            self.u(len - 1, 0);
            for i in (0..len).rev() {
                self.bits.push(x >> i & 1 == 1);
            }
            self
        }
        fn se(&mut self, v: i32) -> &mut Self {
            self.ue(if v > 0 {
                2 * v as u32 - 1
            } else {
                (-2 * v) as u32
            })
        }
        /// A NAL unit: the header, then the payload with emulation prevention added.
        fn nal(&self, header: &[u8]) -> Vec<u8> {
            let mut bits = self.bits.clone();
            bits.push(true); // rbsp_stop_one_bit
            while !bits.len().is_multiple_of(8) {
                bits.push(false);
            }
            let payload: Vec<u8> = bits
                .chunks(8)
                .map(|c| c.iter().fold(0, |a, &b| a << 1 | b as u8))
                .collect();
            let mut out = vec![0, 0, 0, 1];
            out.extend(header);
            let mut zeros = 0;
            for b in payload {
                if zeros >= 2 && b <= 3 {
                    out.push(3);
                    zeros = 0;
                }
                zeros = if b == 0 { zeros + 1 } else { 0 };
                out.push(b);
            }
            out
        }
    }

    fn vui_hlg(w: &mut Writer) {
        w.flag(true).u(8, 255).u(16, 4).u(16, 3); // aspect ratio, Extended_SAR
        w.flag(true).flag(false); // overscan
        w.flag(true).u(3, 5).flag(true).flag(true); // video type, full range, description
        w.u(8, 9).u(8, 18).u(8, 9);
    }

    /// Two temporal sub-layers with their own profile and level, a conformance window, explicit
    /// scaling lists, PCM, inter-predicted reference picture sets and long-term pictures: every
    /// field ahead of the VUI that an encoder may write.
    #[test]
    fn hevc_reaches_the_vui_through_every_optional_field() {
        let mut w = Writer::default();
        w.u(4, 0).u(3, 2).flag(true); // vps id, max_sub_layers_minus1 = 2, nesting
        w.u(32, 0x0122_0000).u(32, 0).u(32, 0x5d); // general profile_tier_level, level 93
        w.flag(true).flag(true).flag(false).flag(true); // sub-layer 0 both, sub-layer 1 level
        for _ in 2..8 {
            w.u(2, 0);
        }
        w.u(32, 0).u(32, 0).u(24, 0); // sub-layer 0 profile (88 bits)
        w.u(8, 90).u(8, 93); // sub-layer 0 level, sub-layer 1 level
        w.ue(0).ue(1); // sps id, chroma 4:2:0
        w.ue(1920).ue(1080).flag(true).ue(0).ue(0).ue(0).ue(4); // size, conformance window
        w.ue(2).ue(2).ue(4); // 10-bit, log2_max_poc_lsb = 8
        w.flag(true); // ordering info for every sub-layer
        for _ in 0..3 {
            w.ue(4).ue(2).ue(0);
        }
        w.ue(0).ue(3).ue(0).ue(3).ue(1).ue(1);
        w.flag(true).flag(true); // explicit scaling lists
        for size_id in 0..4 {
            let step = if size_id == 3 { 3 } else { 1 };
            for matrix in (0..6).step_by(step) {
                if matrix % 2 == 0 {
                    w.flag(true);
                    if size_id > 1 {
                        w.se(8);
                    }
                    for i in 0..64.min(1 << (4 + (size_id << 1))) {
                        w.se(if i % 3 == 0 { -2 } else { 1 });
                    }
                } else {
                    w.flag(false).ue(1);
                }
            }
        }
        w.flag(true).flag(true); // amp, sao
        w.flag(true).u(4, 7).u(4, 7).ue(0).ue(1).flag(false); // pcm
        w.ue(3); // three short-term sets
        w.ue(2).ue(1); // set 0: two before, one after
        for _ in 0..3 {
            w.ue(0).flag(true);
        }
        w.flag(true).flag(false).ue(0); // set 1 predicted from set 0
                                        // Four entries (set 0 has three): used; kept; used; dropped. Set 1 has three.
        w.flag(true)
            .flag(false)
            .flag(true)
            .flag(true)
            .flag(false)
            .flag(false);
        w.flag(false).ue(1).ue(0).ue(1).flag(false); // set 2: one before, none after
        w.flag(true).ue(2).u(8, 17).flag(true).u(8, 3).flag(false); // two long-term pictures
        w.flag(true).flag(true); // temporal mvp, strong intra smoothing
        w.flag(true);
        vui_hlg(&mut w);
        assert_eq!(
            from_annex_b(Codec::Hevc, &w.nal(&[0x42, 0x01])),
            Some(color(10, Some(9), Some(18), Some(9), Some(true)))
        );
    }

    /// High 4:4:4 with twelve scaling lists, picture order count type 1 with a cycle, and an
    /// interlaced frame with cropping.
    #[test]
    fn h264_reaches_the_vui_through_every_optional_field() {
        let mut w = Writer::default();
        w.u(8, 244).u(8, 0).u(8, 51).ue(0); // profile, constraints, level, sps id
        w.ue(3).flag(false).ue(4).ue(4).flag(false); // 4:4:4, 12-bit, no bypass
        w.flag(true);
        for i in 0..12 {
            w.flag(i % 2 == 0);
            if i % 2 == 0 {
                for j in 0..if i < 6 { 16 } else { 64 } {
                    w.se(if j == 5 { -8 } else { 1 });
                }
            }
        }
        w.ue(0).ue(1).flag(false).se(-1).se(2).ue(2).se(3).se(-3); // poc type 1
        w.ue(4).flag(false).ue(119).ue(33); // refs, gaps, size
        w.flag(false).flag(true).flag(true); // interlaced (mbaff), direct 8x8
        w.flag(true).ue(0).ue(0).ue(0).ue(4); // cropping
        w.flag(true);
        vui_hlg(&mut w);
        assert_eq!(
            from_annex_b(Codec::H264, &w.nal(&[0x67])),
            Some(color(12, Some(9), Some(18), Some(9), Some(true)))
        );
        let facts = h264_facts(&w.nal(&[0x67])).unwrap();
        assert_eq!(
            (facts.width, facts.height),
            (1920, 1080),
            "two fields, 8 off"
        );
        assert_eq!(facts.pixel, Some((4, 3)));
        assert!(!facts.windows_can);
    }

    /// 640 x 360 is 23 blocks high, and the last one is cut in half.
    #[test]
    fn h264_says_how_big_a_picture_is_and_what_shape_its_pixels_have() {
        let film = |down: u32, shape: u32| {
            let mut w = Writer::default();
            w.u(8, 77).u(8, 0).u(8, 30).ue(0).ue(0).ue(2); // Main, poc type 2
            w.ue(1).flag(false).ue(39).ue(22).flag(true).flag(true);
            w.flag(true).ue(0).ue(0).ue(0).ue(down);
            w.flag(true).flag(true).u(8, shape).flag(false).flag(false);
            h264_facts(&w.nal(&[0x67]))
        };
        let facts = film(4, 2).unwrap();
        assert_eq!((facts.width, facts.height), (640, 360));
        assert_eq!(facts.pixel, Some((12, 11)));
        assert!(facts.windows_can);
        assert_eq!(film(0, 0).unwrap().height, 368);
        assert_eq!(film(0, 0).unwrap().pixel, None, "not said");
        assert_eq!(film(0, 17).unwrap().pixel, None, "no such shape");
        assert_eq!(film(184, 1), None, "nothing is left of it");
    }

    /// Counts beyond the spec's limits are malformed, so a hostile stream can't spin the parser
    /// through billions of loop iterations.
    #[test]
    fn out_of_range_counts_are_rejected() {
        let mut w = Writer::default();
        w.u(4, 0).u(3, 0).flag(true).u(32, 0).u(32, 0).u(32, 0);
        w.ue(0)
            .ue(1)
            .ue(64)
            .ue(64)
            .flag(false)
            .ue(0)
            .ue(0)
            .ue(4)
            .flag(true)
            .ue(1)
            .ue(0)
            .ue(0);
        w.ue(0)
            .ue(3)
            .ue(0)
            .ue(3)
            .ue(1)
            .ue(1)
            .flag(false)
            .flag(false)
            .flag(false)
            .flag(false);
        w.ue(65); // num_short_term_ref_pic_sets > 64
        assert_eq!(from_annex_b(Codec::Hevc, &w.nal(&[0x42, 0x01])), None);
        let mut w = Writer::default();
        w.u(8, 66)
            .u(8, 0)
            .u(8, 30)
            .ue(0)
            .ue(0)
            .ue(1)
            .flag(false)
            .se(0)
            .se(0)
            .ue(256);
        assert_eq!(from_annex_b(Codec::H264, &w.nal(&[0x67])), None);
    }
}
