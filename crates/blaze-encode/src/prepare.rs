//! `prepare`: an [`ExportSource`] → an [`ExportImage`] an encoder can write (export-plan.md
//! § 3.2, rung 0b's minimal set — review F13).
//!
//! In order: un-premultiply, resolve float samples (HDR is tone-mapped to SDR Display P3;
//! encoded floats are quantized to 16-bit), resolve the colour tag (sanitize the profile
//! under *Strip metadata*, synthesize one for CICP, fall back to sRGB when a profile can't
//! describe these pixels), resize (rung 2, linear light), reduce to the target's [`Caps`]
//! (flatten alpha, narrow to 8-bit — rung 2), bake the RAM rotation, then clear the hidden
//! colour under fully transparent pixels when stripping. Last, the metadata to embed (§ 3.7):
//! nothing under *Strip metadata*, else the chosen categories' fresh allowlisted block.

use std::sync::Arc;

use crate::encoder::Caps;
use crate::icc;
use crate::metadata::{MetadataChoice, OutputMetadata, SourceMetadata};
use crate::resize::Resize;
use crate::types::{
    AlphaMode, Channels, ColorDesc, ExportImage, ExportNote, ExportSource, OutputColor,
    SampleEncoding, Samples,
};

/// What the target wants from preparation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrepareSpec {
    /// Clockwise quarter turns to bake in (the RAM rotation): 0..=3.
    pub rotation_cw: u8,
    /// *Strip metadata*: embed no metadata at all, sanitize the profile, and clear colour under
    /// transparency.
    pub strip_metadata: bool,
    /// What to copy when not stripping. The colour profile is kept verbatim only with
    /// `original_profile`; otherwise it is sanitized exactly as under *Strip metadata*.
    pub metadata: MetadataChoice,
    /// What the output format can carry — from its `Encoder::caps`.
    pub caps: Caps,
    /// Downscale to this size (as displayed, after rotation); `None` keeps full resolution.
    pub resize: Option<Resize>,
    /// The background a format without alpha flattens onto, as **output-space encoded** 8-bit
    /// RGB (white and black mean the same in every space). Composited in encoded space, as a
    /// browser or image editor shows the image over that colour.
    pub flatten_onto: [u8; 3],
}

impl PrepareSpec {
    /// Full resolution, every capability, white background, no metadata categories — rung 1's
    /// PNG export.
    pub const fn full(rotation_cw: u8, strip_metadata: bool) -> PrepareSpec {
        PrepareSpec {
            rotation_cw,
            strip_metadata,
            metadata: MetadataChoice::NONE,
            caps: Caps::ALL,
            resize: None,
            flatten_onto: [255, 255, 255],
        }
    }
}

/// Why preparation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrepareError {
    /// The buffer's length doesn't match its dimensions.
    Malformed,
    /// The source's colour model can't be exported yet (e.g. CMYK).
    UnsupportedColor(&'static str),
}

impl std::fmt::Display for PrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PrepareError::Malformed => write!(f, "image buffer is malformed"),
            PrepareError::UnsupportedColor(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for PrepareError {}

/// sRGB / BT.709 linear → Display P3 linear (D65 both; rows sum to 1 so white is kept).
const SRGB_TO_P3: [[f32; 3]; 3] = [
    [0.822_462_1, 0.177_538, 0.0],
    [0.033_194_1, 0.966_805_8, 0.0],
    [0.017_082_7, 0.072_397_4, 0.910_519_9],
];

/// The sRGB (and Display P3) transfer curve, linear → encoded.
fn srgb_oetf(c: f32) -> f32 {
    let x = c.clamp(0.0, 1.0);
    if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

fn q16(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16
}

/// Run the full preparation for a source with no metadata of its own (a captured frame, or a
/// caller that copies none). See [`prepare_with_metadata`].
pub fn prepare(src: ExportSource, spec: &PrepareSpec) -> Result<ExportImage, PrepareError> {
    prepare_with_metadata(src, &SourceMetadata::default(), spec)
}

/// Run the full preparation. Consumes the source so peak memory isn't 2× (review F27).
/// `metadata` is what the source file carries (`blaze_decode::read_export_metadata`); the
/// spec's [`MetadataChoice`] picks what of it the image embeds, unless *Strip metadata* is on.
pub fn prepare_with_metadata(
    src: ExportSource,
    metadata: &SourceMetadata,
    spec: &PrepareSpec,
) -> Result<ExportImage, PrepareError> {
    if !src.is_well_formed() {
        return Err(PrepareError::Malformed);
    }
    let ExportSource {
        width,
        height,
        mut channels,
        mut samples,
        encoding,
        alpha,
        color,
        provenance: _,
    } = src;
    let mut notes = Vec::new();

    if channels.has_alpha() && alpha == AlphaMode::Premultiplied {
        unpremultiply(&mut samples, channels);
    }

    // Floats never reach an encoder.
    let mut color = color;
    if let Samples::F32(f) = &samples {
        if encoding == SampleEncoding::Linear || color == ColorDesc::LinearScRgb {
            let (s, ch, tone_mapped) = tone_map_to_p3(f, channels);
            samples = s;
            channels = ch;
            color = ColorDesc::Icc(Arc::from(icc::display_p3_profile()));
            if tone_mapped {
                notes.push(ExportNote::HdrToneMapped);
            }
        } else {
            samples = Samples::U16(f.iter().map(|&v| q16(v)).collect());
        }
    }

    // The original profile survives only when the user kept metadata *and* chose it.
    let sanitize = spec.strip_metadata || !spec.metadata.original_profile;
    let mut output = resolve_color(&color, sanitize, &mut channels, &mut samples, &mut notes)?;

    // A format without a gray layout (WebP, AVIF, HEIC): widen to RGB, and carry a gray
    // profile over as an RGB one with the same curve (`icc::rgb_for_gray`).
    if !spec.caps.gray && channels.is_gray() {
        expand_gray(&mut channels, &mut samples);
        if let OutputColor::Icc(p) = &output {
            if icc::data_color_space(p) == Some(icc::IccSpace::Gray) {
                output = match icc::rgb_for_gray(p) {
                    Some(rgb) if icc::is_srgb(&rgb) => OutputColor::Srgb,
                    Some(rgb) => OutputColor::Icc(rgb),
                    None => {
                        notes.push(ExportNote::ProfileReplacedWithSrgb);
                        OutputColor::Srgb
                    }
                };
            }
        }
    }

    // Resize: the target is "as displayed", so a quarter-turned image swaps the box.
    let turns = spec.rotation_cw % 4;
    let (mut width, mut height) = (width, height);
    if let Some(resize) = spec.resize {
        let (dw, dh) = if turns % 2 == 1 {
            (height, width)
        } else {
            (width, height)
        };
        if let Some((tw, th)) = resize.target(dw, dh) {
            let (tw, th) = if turns % 2 == 1 { (th, tw) } else { (tw, th) };
            samples = crate::resize::resize(&samples, width, height, channels, tw, th);
            (width, height) = (tw, th);
        }
    }

    // Reduce to what the format can carry.
    if !spec.caps.alpha && channels.has_alpha() {
        flatten(&mut samples, &mut channels, spec.flatten_onto);
    }
    if !spec.caps.sixteen_bit {
        if let Samples::U16(v) = &samples {
            samples = Samples::U8(v.iter().map(|&s| ((s as u32 + 128) / 257) as u8).collect());
        }
    }

    let (samples, w, h) = rotate(
        samples,
        width as usize,
        height as usize,
        channels.count(),
        turns,
    );

    let mut samples = samples;
    if spec.strip_metadata
        && channels.has_alpha()
        && clear_under_transparency(&mut samples, channels)
    {
        notes.push(ExportNote::TransparentColorCleared);
    }

    // Strip means nothing at all; otherwise a fresh block (Orientation 1: the rotation is
    // already in the pixels) of only the chosen, allowlisted categories.
    let metadata = if spec.strip_metadata {
        OutputMetadata::default()
    } else {
        metadata.output(spec.metadata)
    };

    Ok(ExportImage {
        width: w as u32,
        height: h as u32,
        channels,
        samples,
        color: output,
        notes,
        metadata,
    })
}

/// Composite straight-alpha samples over `bg` (encoded 8-bit, scaled to the sample type) and
/// drop the alpha channel. Gray composites over the background's Rec. 709 luma.
fn flatten(samples: &mut Samples, channels: &mut Channels, bg: [u8; 3]) {
    let n = channels.count();
    let gray = channels.is_gray();
    let luma = (0.2126 * bg[0] as f32 + 0.7152 * bg[1] as f32 + 0.0722 * bg[2] as f32) / 255.0;
    let bg: Vec<f32> = if gray {
        vec![luma]
    } else {
        bg.iter().map(|&c| c as f32 / 255.0).collect()
    };
    fn go<T: Copy>(
        v: &[T],
        n: usize,
        bg: &[f32],
        to: impl Fn(T) -> f32,
        from: impl Fn(f32) -> T,
    ) -> Vec<T> {
        let mut out = Vec::with_capacity(v.len() / n * (n - 1));
        for px in v.chunks_exact(n) {
            let a = to(px[n - 1]).clamp(0.0, 1.0);
            for (c, b) in px[..n - 1].iter().zip(bg) {
                out.push(from(to(*c) * a + b * (1.0 - a)));
            }
        }
        out
    }
    *samples = match samples {
        Samples::U8(v) => Samples::U8(go(
            v,
            n,
            &bg,
            |s| s as f32 / 255.0,
            |f| (f * 255.0 + 0.5) as u8,
        )),
        Samples::U16(v) => Samples::U16(go(
            v,
            n,
            &bg,
            |s| s as f32 / 65535.0,
            |f| (f * 65535.0 + 0.5) as u16,
        )),
        Samples::F32(v) => Samples::F32(go(v, n, &bg, |s| s, |f| f)),
    };
    *channels = channels.without_alpha();
}

fn unpremultiply(samples: &mut Samples, channels: Channels) {
    let n = channels.count();
    let a = n - 1;
    match samples {
        Samples::U8(v) => {
            for px in v.chunks_exact_mut(n) {
                let al = px[a] as u32;
                for c in &mut px[..a] {
                    *c = (*c as u32 * 255 + al / 2)
                        .checked_div(al)
                        .map_or(0, |v| v.min(255) as u8);
                }
            }
        }
        Samples::U16(v) => {
            for px in v.chunks_exact_mut(n) {
                let al = px[a] as u64;
                for c in &mut px[..a] {
                    *c = (*c as u64 * 65535 + al / 2)
                        .checked_div(al)
                        .map_or(0, |v| v.min(65535) as u16);
                }
            }
        }
        Samples::F32(v) => {
            for px in v.chunks_exact_mut(n) {
                let al = px[a];
                for c in &mut px[..a] {
                    *c = if al <= 0.0 { 0.0 } else { *c / al };
                }
            }
        }
    }
}

/// Tone-map linear scRGB (BT.709 primaries, 1.0 = SDR white) to Display P3 16-bit
/// (export-plan.md § 3.8): convert to P3-linear first so wide-gamut colour isn't clamped
/// away, clip whatever is still outside P3 (a negative channel) to 0, take the
/// white point from the full-resolution peak, then the **hue-keeping** extended Reinhard
/// (`blaze_color::tonemap` — the brightest channel follows the curve and the others scale with
/// it; per-channel compression turned bright reds magenta), and encode with the sRGB/P3
/// curve — the same maths as the clipboard path and the renderer's SDR shader. Gray input is
/// expanded to RGB (the P3 profile is RGB). Returns the samples, their layout, and whether
/// anything exceeded SDR white (i.e. real tone-mapping happened rather than an identity pass).
fn tone_map_to_p3(f: &[f32], channels: Channels) -> (Samples, Channels, bool) {
    let n = channels.count();
    let has_alpha = channels.has_alpha();
    let px_count = f.len() / n;
    let rgb_of = |px: &[f32]| -> [f32; 3] {
        if channels.is_gray() {
            [px[0]; 3]
        } else {
            [px[0], px[1], px[2]]
        }
    };
    let to_p3 = |c: [f32; 3]| -> [f32; 3] {
        let m = SRGB_TO_P3;
        [
            m[0][0] * c[0] + m[0][1] * c[1] + m[0][2] * c[2],
            m[1][0] * c[0] + m[1][1] * c[1] + m[1][2] * c[2],
            m[2][0] * c[0] + m[2][1] * c[1] + m[2][2] * c[2],
        ]
    };
    use blaze_color::tonemap::{into_gamut, tone_map};
    let in_p3 = |px: &[f32]| into_gamut(to_p3(rgb_of(px)));
    let mut peak = 1.0f32;
    for px in f.chunks_exact(n) {
        for v in in_p3(px) {
            if v.is_finite() && v > peak {
                peak = v;
            }
        }
    }
    let out_ch = if has_alpha {
        Channels::Rgba
    } else {
        Channels::Rgb
    };
    let mut out = Vec::with_capacity(px_count * out_ch.count());
    for px in f.chunks_exact(n) {
        for v in tone_map(in_p3(px), peak) {
            out.push(q16(srgb_oetf(v)));
        }
        if has_alpha {
            out.push(q16(px[n - 1]));
        }
    }
    (Samples::U16(out), out_ch, peak > 1.0 + 1e-4)
}

/// Decide the output colour tag, reconciling the profile with the channel layout. `sanitize`
/// rebuilds an embedded profile without its identifying tags; otherwise it is kept verbatim.
fn resolve_color(
    color: &ColorDesc,
    sanitize: bool,
    channels: &mut Channels,
    samples: &mut Samples,
    notes: &mut Vec<ExportNote>,
) -> Result<OutputColor, PrepareError> {
    let icc_bytes: Vec<u8> = match color {
        ColorDesc::Untagged | ColorDesc::LinearScRgb => return Ok(OutputColor::Srgb),
        ColorDesc::Cicp(c) => match icc::profile_for_cicp(*c) {
            Some(p) => p,
            None => {
                notes.push(ExportNote::ProfileReplacedWithSrgb);
                return Ok(OutputColor::Srgb);
            }
        },
        ColorDesc::Icc(b) => b.to_vec(),
    };
    match icc::data_color_space(&icc_bytes) {
        Some(icc::IccSpace::Rgb) if channels.is_gray() => expand_gray(channels, samples),
        Some(icc::IccSpace::Gray) if !channels.is_gray() => {
            if !reduce_to_gray(channels, samples) {
                notes.push(ExportNote::ProfileReplacedWithSrgb);
                return Ok(OutputColor::Srgb);
            }
        }
        Some(icc::IccSpace::Rgb) | Some(icc::IccSpace::Gray) => {}
        Some(icc::IccSpace::Cmyk) => {
            return Err(PrepareError::UnsupportedColor(
                "CMYK images can't be exported yet",
            ))
        }
        _ => {
            notes.push(ExportNote::ProfileReplacedWithSrgb);
            return Ok(OutputColor::Srgb);
        }
    }
    if !sanitize {
        return Ok(OutputColor::Icc(icc_bytes));
    }
    match icc::sanitize(&icc_bytes) {
        Ok(clean) => {
            let identifying = icc::description(&icc_bytes) != icc::description(&clean);
            if icc::is_srgb(&clean) {
                Ok(OutputColor::Srgb)
            } else {
                if identifying && matches!(color, ColorDesc::Icc(_)) {
                    notes.push(ExportNote::ProfileSanitized);
                }
                Ok(OutputColor::Icc(clean))
            }
        }
        Err(_) => {
            notes.push(ExportNote::ProfileReplacedWithSrgb);
            Ok(OutputColor::Srgb)
        }
    }
}

fn expand_gray(channels: &mut Channels, samples: &mut Samples) {
    fn go<T: Copy>(v: &[T], alpha: bool) -> Vec<T> {
        let n = if alpha { 2 } else { 1 };
        let mut out = Vec::with_capacity(v.len() / n * if alpha { 4 } else { 3 });
        for px in v.chunks_exact(n) {
            out.extend_from_slice(&[px[0], px[0], px[0]]);
            if alpha {
                out.push(px[1]);
            }
        }
        out
    }
    let alpha = channels.has_alpha();
    *samples = match samples {
        Samples::U8(v) => Samples::U8(go(v, alpha)),
        Samples::U16(v) => Samples::U16(go(v, alpha)),
        Samples::F32(v) => Samples::F32(go(v, alpha)),
    };
    *channels = if alpha { Channels::Rgba } else { Channels::Rgb };
}

/// RGB(A) → Gray(A) when every pixel is neutral (R = G = B). `false` (unchanged) otherwise.
fn reduce_to_gray(channels: &mut Channels, samples: &mut Samples) -> bool {
    fn go<T: Copy + PartialEq>(v: &[T], alpha: bool) -> Option<Vec<T>> {
        let n = if alpha { 4 } else { 3 };
        let mut out = Vec::with_capacity(v.len() / n * if alpha { 2 } else { 1 });
        for px in v.chunks_exact(n) {
            if px[0] != px[1] || px[1] != px[2] {
                return None;
            }
            out.push(px[0]);
            if alpha {
                out.push(px[3]);
            }
        }
        Some(out)
    }
    let alpha = channels.has_alpha();
    let reduced = match samples {
        Samples::U8(v) => go(v, alpha).map(Samples::U8),
        Samples::U16(v) => go(v, alpha).map(Samples::U16),
        Samples::F32(v) => go(v, alpha).map(Samples::F32),
    };
    match reduced {
        Some(s) => {
            *samples = s;
            *channels = if alpha {
                Channels::GrayAlpha
            } else {
                Channels::Gray
            };
            true
        }
        None => false,
    }
}

/// Rotate an interleaved buffer by `turns` clockwise quarter turns. Same mapping as
/// `engine::rotate_rgba8`, generic over sample type and channel count.
pub fn rotate(
    samples: Samples,
    w: usize,
    h: usize,
    ch: usize,
    turns: u8,
) -> (Samples, usize, usize) {
    fn go<T: Copy>(
        src: Vec<T>,
        w: usize,
        h: usize,
        ch: usize,
        turns: u8,
    ) -> (Vec<T>, usize, usize) {
        if turns == 0 {
            return (src, w, h);
        }
        let (nw, nh) = if turns % 2 == 1 { (h, w) } else { (w, h) };
        let mut out = src.clone();
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = match turns {
                    1 => (h - 1 - y, x),
                    2 => (w - 1 - x, h - 1 - y),
                    _ => (y, w - 1 - x),
                };
                let s = (y * w + x) * ch;
                let d = (dy * nw + dx) * ch;
                out[d..d + ch].copy_from_slice(&src[s..s + ch]);
            }
        }
        (out, nw, nh)
    }
    match samples {
        Samples::U8(v) => {
            let (v, w, h) = go(v, w, h, ch, turns);
            (Samples::U8(v), w, h)
        }
        Samples::U16(v) => {
            let (v, w, h) = go(v, w, h, ch, turns);
            (Samples::U16(v), w, h)
        }
        Samples::F32(v) => {
            let (v, w, h) = go(v, w, h, ch, turns);
            (Samples::F32(v), w, h)
        }
    }
}

/// Zero the colour channels of fully transparent pixels — hidden pixel data under
/// transparency can't leak (review F25). Returns whether anything changed.
fn clear_under_transparency(samples: &mut Samples, channels: Channels) -> bool {
    let n = channels.count();
    let mut changed = false;
    match samples {
        Samples::U8(v) => {
            for px in v.chunks_exact_mut(n) {
                if px[n - 1] == 0 && px[..n - 1].iter().any(|&c| c != 0) {
                    px[..n - 1].fill(0);
                    changed = true;
                }
            }
        }
        Samples::U16(v) => {
            for px in v.chunks_exact_mut(n) {
                if px[n - 1] == 0 && px[..n - 1].iter().any(|&c| c != 0) {
                    px[..n - 1].fill(0);
                    changed = true;
                }
            }
        }
        Samples::F32(v) => {
            for px in v.chunks_exact_mut(n) {
                if px[n - 1] <= 0.0 && px[..n - 1].iter().any(|&c| c != 0.0) {
                    px[..n - 1].fill(0.0);
                    changed = true;
                }
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Provenance;
    use proptest::prelude::*;

    fn src(w: u32, h: u32, channels: Channels, samples: Samples) -> ExportSource {
        ExportSource {
            width: w,
            height: h,
            channels,
            samples,
            encoding: SampleEncoding::Encoded,
            alpha: AlphaMode::Straight,
            color: ColorDesc::Untagged,
            provenance: Provenance::default(),
        }
    }

    const STRIP: PrepareSpec = PrepareSpec::full(0, true);

    /// JPEG's caps: no alpha, 8-bit.
    const JPEG: PrepareSpec = PrepareSpec {
        caps: Caps {
            alpha: false,
            sixteen_bit: false,
            gray: true,
        },
        ..STRIP
    };

    /// A format without alpha flattens onto the background and narrows to 8-bit.
    #[test]
    fn jpeg_caps_flatten_onto_the_background_and_narrow_to_8_bit() {
        // 25 % red over white → pink; opaque blue unchanged; transparent → pure background.
        let s = src(
            3,
            1,
            Channels::Rgba,
            Samples::U16(vec![65535, 0, 0, 16384, 0, 0, 65535, 65535, 1, 2, 3, 0]),
        );
        let out = prepare(s.clone(), &JPEG).unwrap();
        assert_eq!(out.channels, Channels::Rgb);
        assert_eq!(
            out.samples,
            Samples::U8(vec![255, 191, 191, 0, 0, 255, 255, 255, 255])
        );
        // A black background, and gray composites over its luma.
        let black = PrepareSpec {
            flatten_onto: [0, 0, 0],
            ..JPEG
        };
        let out = prepare(s, &black).unwrap();
        assert_eq!(
            &out.samples,
            &Samples::U8(vec![64, 0, 0, 0, 0, 255, 0, 0, 0])
        );
        let g = src(1, 1, Channels::GrayAlpha, Samples::U8(vec![0, 0]));
        let out = prepare(g, &JPEG).unwrap();
        assert_eq!(
            (out.channels, out.samples),
            (Channels::Gray, Samples::U8(vec![255]))
        );
        // PNG's caps keep both alpha and 16 bits.
        let deep = src(1, 1, Channels::Rgba, Samples::U16(vec![1, 2, 3, 4]));
        assert_eq!(
            prepare(deep, &PrepareSpec::full(0, false)).unwrap().samples,
            Samples::U16(vec![1, 2, 3, 4])
        );
    }

    /// The resize box applies to the image **as displayed**, after the RAM rotation.
    #[test]
    fn resize_targets_the_displayed_orientation() {
        let s = src(8, 4, Channels::Rgb, Samples::U8(vec![90; 8 * 4 * 3]));
        let fit = PrepareSpec {
            resize: Some(Resize::Fit {
                width: 2,
                height: 4,
            }),
            ..STRIP
        };
        // Unrotated, 8×4 into 2×4 → 2×1.
        let out = prepare(s.clone(), &fit).unwrap();
        assert_eq!((out.width, out.height), (2, 1));
        // Turned 90°, it displays 4×8: into 2×4 → 2×4, which is 4×2 before the turn.
        let out = prepare(
            s.clone(),
            &PrepareSpec {
                rotation_cw: 1,
                ..fit
            },
        )
        .unwrap();
        assert_eq!((out.width, out.height), (2, 4));
        assert_eq!(
            out.samples,
            Samples::U8(vec![90; 2 * 4 * 3]),
            "flat stays flat"
        );
        // Never upscaled.
        let big = PrepareSpec {
            resize: Some(Resize::LongEdge(100)),
            ..STRIP
        };
        let out = prepare(s, &big).unwrap();
        assert_eq!((out.width, out.height), (8, 4));
    }

    #[test]
    fn untagged_8bit_passes_through_untouched_and_tags_srgb() {
        let px: Vec<u8> = (0..2 * 3 * 3).map(|i| i as u8 * 7).collect();
        let out = prepare(src(2, 3, Channels::Rgb, Samples::U8(px.clone())), &STRIP).unwrap();
        assert_eq!(out.samples, Samples::U8(px));
        assert_eq!(out.color, OutputColor::Srgb);
        assert!(out.notes.is_empty());
    }

    #[test]
    fn rotation_matches_the_clipboard_mapping() {
        // 2x1 image: [A, B] → 90° CW → 1x2 column [A; B].
        let px = vec![1u8, 2, 3, 4, 5, 6];
        let (r, w, h) = rotate(Samples::U8(px), 2, 1, 3, 1);
        assert_eq!((w, h), (1, 2));
        assert_eq!(r, Samples::U8(vec![1, 2, 3, 4, 5, 6]));
        // 180° of [A, B] is [B, A].
        let (r, w, h) = rotate(Samples::U8(vec![1, 2, 3, 4, 5, 6]), 2, 1, 3, 2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(r, Samples::U8(vec![4, 5, 6, 1, 2, 3]));
    }

    proptest! {
        #[test]
        fn four_quarter_turns_are_identity(w in 1usize..9, h in 1usize..9, seed in any::<u16>()) {
            let px: Vec<u16> = (0..w * h * 4).map(|i| (i as u16).wrapping_mul(seed | 1)).collect();
            let mut s = Samples::U16(px.clone());
            let (mut cw, mut ch) = (w, h);
            for _ in 0..4 {
                let (r, nw, nh) = rotate(s, cw, ch, 4, 1);
                s = r; cw = nw; ch = nh;
            }
            prop_assert_eq!((cw, ch), (w, h));
            prop_assert_eq!(s, Samples::U16(px));
        }

        #[test]
        fn one_turn_then_three_is_identity(w in 1usize..9, h in 1usize..9) {
            let px: Vec<u8> = (0..w * h * 2).map(|i| i as u8).collect();
            let (a, aw, ah) = rotate(Samples::U8(px.clone()), w, h, 2, 1);
            let (b, bw, bh) = rotate(a, aw, ah, 2, 3);
            prop_assert_eq!((bw, bh), (w, h));
            prop_assert_eq!(b, Samples::U8(px));
        }
    }

    #[test]
    fn unpremultiply_restores_straight_alpha() {
        // 50%-alpha red, premultiplied: (128, 0, 0, 128) → (255, 0, 0, 128).
        let mut s = src(1, 1, Channels::Rgba, Samples::U8(vec![128, 0, 0, 128]));
        s.alpha = AlphaMode::Premultiplied;
        let out = prepare(
            s,
            &PrepareSpec {
                strip_metadata: false,
                ..STRIP
            },
        )
        .unwrap();
        assert_eq!(out.samples, Samples::U8(vec![255, 0, 0, 128]));
        // 16-bit keeps precision.
        let mut s = src(1, 1, Channels::Rgba, Samples::U16(vec![10000, 0, 0, 20000]));
        s.alpha = AlphaMode::Premultiplied;
        let out = prepare(s, &STRIP).unwrap();
        assert_eq!(out.samples, Samples::U16(vec![32768, 0, 0, 20000]));
    }

    #[test]
    fn strip_clears_hidden_colour_under_transparency() {
        let s = src(
            2,
            1,
            Channels::Rgba,
            Samples::U8(vec![9, 8, 7, 0, 1, 2, 3, 255]),
        );
        let out = prepare(s.clone(), &STRIP).unwrap();
        assert_eq!(out.samples, Samples::U8(vec![0, 0, 0, 0, 1, 2, 3, 255]));
        assert!(out.notes.contains(&ExportNote::TransparentColorCleared));
        let kept = prepare(
            s,
            &PrepareSpec {
                strip_metadata: false,
                ..STRIP
            },
        )
        .unwrap();
        assert_eq!(kept.samples, Samples::U8(vec![9, 8, 7, 0, 1, 2, 3, 255]));
    }

    #[test]
    fn hdr_is_tone_mapped_to_p3_16bit() {
        // SDR white (1.0) and a 4x-white highlight.
        let mut s = src(
            2,
            1,
            Channels::Rgb,
            Samples::F32(vec![1.0, 1.0, 1.0, 4.0, 4.0, 4.0]),
        );
        s.encoding = SampleEncoding::Linear;
        s.color = ColorDesc::LinearScRgb;
        let out = prepare(s, &STRIP).unwrap();
        let Samples::U16(v) = &out.samples else {
            panic!("16-bit expected")
        };
        // The highlight maps to white (peak → 1.0); SDR white rolls below it.
        assert_eq!(v[3], 65535);
        assert!(v[0] < 65535 && v[0] > 30000, "{}", v[0]);
        assert!(out.notes.contains(&ExportNote::HdrToneMapped));
        let OutputColor::Icc(p) = &out.color else {
            panic!("P3 tag expected")
        };
        assert_eq!(icc::data_color_space(p), Some(icc::IccSpace::Rgb));
        assert!(!icc::is_srgb(p));
    }

    /// Owner report (2026-11-14): an exported HDR video frame's reds looked magenta. A
    /// bright crimson must keep its hue through the export tone map.
    #[test]
    fn a_bright_saturated_highlight_keeps_its_hue() {
        // A peak-white pixel (sets the white point) and a bright crimson, both in P3-linear
        // terms; feed them as BT.709 linear (P3 → 709 is the inverse of SRGB_TO_P3).
        let p3_to_709 = |c: [f32; 3]| -> [f32; 3] {
            let m = [
                [1.224_940_2, -0.224_940_2, 0.0],
                [-0.042_056_9, 1.042_056_9, 0.0],
                [-0.019_637_6, -0.078_636_1, 1.098_273_7],
            ];
            [0, 1, 2].map(|r| m[r][0] * c[0] + m[r][1] * c[1] + m[r][2] * c[2])
        };
        let (white, crimson) = (p3_to_709([10.0; 3]), p3_to_709([8.0, 0.5, 1.0]));
        let mut s = src(2, 1, Channels::Rgb, Samples::F32([white, crimson].concat()));
        s.encoding = SampleEncoding::Linear;
        s.color = ColorDesc::LinearScRgb;
        let out = prepare(s, &STRIP).unwrap();
        let Samples::U16(v) = out.samples else {
            panic!()
        };
        let lin = |q: u16| {
            let e = q as f32 / 65535.0;
            if e <= 0.040_45 {
                e / 12.92
            } else {
                ((e + 0.055) / 1.055).powf(2.4)
            }
        };
        let (r, g, b) = (lin(v[3]), lin(v[4]), lin(v[5]));
        assert!(
            (g / r - 0.0625).abs() < 0.01 && (b / r - 0.125).abs() < 0.01,
            "hue kept: G/R {} B/R {} (per-channel gave ≈0.35 / 0.53)",
            g / r,
            b / r
        );
    }

    #[test]
    fn sdr_range_linear_input_is_not_reported_as_tone_mapped() {
        let mut s = src(1, 1, Channels::Rgb, Samples::F32(vec![0.5, 0.5, 0.5]));
        s.encoding = SampleEncoding::Linear;
        let out = prepare(s, &STRIP).unwrap();
        assert!(!out.notes.contains(&ExportNote::HdrToneMapped));
    }

    #[test]
    fn wide_gamut_hdr_survives_into_p3_instead_of_clamping() {
        // P3's pure green, expressed in BT.709 linear: it has negative red and blue there,
        // so clamping in BT.709 (the clipboard path) would desaturate it. Converting to
        // P3-linear first keeps it exactly P3 green.
        let mut s = src(
            1,
            1,
            Channels::Rgb,
            Samples::F32(vec![-0.224_7, 1.041_9, -0.078_6]),
        );
        s.encoding = SampleEncoding::Linear;
        let out = prepare(s, &STRIP).unwrap();
        let Samples::U16(v) = out.samples else {
            panic!()
        };
        assert!(v[1] > 65000 && v[0] < 1500 && v[2] < 1500, "{v:?}");
    }

    #[test]
    fn a_gray_profile_on_neutral_rgb_reduces_to_gray() {
        let gray_icc = {
            let mut p = moxcms::ColorProfile::new_gray_with_gamma(2.2);
            p.color_space = moxcms::DataColorSpace::Gray;
            p.encode().unwrap()
        };
        let mut s = src(
            2,
            1,
            Channels::Rgb,
            Samples::U8(vec![10, 10, 10, 200, 200, 200]),
        );
        s.color = ColorDesc::Icc(Arc::from(gray_icc));
        let out = prepare(s, &STRIP).unwrap();
        assert_eq!(out.channels, Channels::Gray);
        assert_eq!(out.samples, Samples::U8(vec![10, 200]));
        assert!(matches!(out.color, OutputColor::Icc(_)));
    }

    #[test]
    fn an_rgb_profile_on_gray_pixels_expands_them() {
        let p3 = moxcms::ColorProfile::new_display_p3().encode().unwrap();
        let mut s = src(1, 1, Channels::GrayAlpha, Samples::U8(vec![50, 255]));
        s.color = ColorDesc::Icc(Arc::from(p3));
        let out = prepare(s, &STRIP).unwrap();
        assert_eq!(out.channels, Channels::Rgba);
        assert_eq!(out.samples, Samples::U8(vec![50, 50, 50, 255]));
    }

    /// A codec without a gray layout (WebP, AVIF, HEIC) gets RGB, and a gray profile becomes
    /// an RGB one with the same curve — so the neutral pixels render exactly as before.
    #[test]
    fn a_codec_without_gray_gets_rgb_and_an_equivalent_rgb_profile() {
        let no_gray = PrepareSpec {
            caps: Caps::EIGHT_BIT_ALPHA,
            ..PrepareSpec::full(0, false)
        };
        let gray22 = moxcms::ColorProfile::new_gray_with_gamma(2.2)
            .encode()
            .unwrap();
        let mut s = src(
            2,
            1,
            Channels::GrayAlpha,
            Samples::U8(vec![40, 255, 220, 9]),
        );
        s.color = ColorDesc::Icc(Arc::from(gray22.clone()));
        let out = prepare(s, &no_gray).unwrap();
        assert_eq!(out.channels, Channels::Rgba);
        assert_eq!(
            out.samples,
            Samples::U8(vec![40, 40, 40, 255, 220, 220, 220, 9])
        );
        let OutputColor::Icc(rgb) = &out.color else {
            panic!("an RGB profile, not sRGB: the curve is gamma 2.2");
        };
        assert_eq!(icc::data_color_space(rgb), Some(icc::IccSpace::Rgb));
        // Same lightness for every gray: the profile's neutral axis is the gray profile's.
        let gray = moxcms::ColorProfile::new_from_slice(&gray22).unwrap();
        let rgb = moxcms::ColorProfile::new_from_slice(rgb).unwrap();
        let srgb = moxcms::ColorProfile::new_srgb();
        let opts = moxcms::TransformOptions::default();
        let from_gray = gray
            .create_transform_8bit(moxcms::Layout::Gray, &srgb, moxcms::Layout::Rgb, opts)
            .unwrap();
        let from_rgb = rgb
            .create_transform_8bit(moxcms::Layout::Rgb, &srgb, moxcms::Layout::Rgb, opts)
            .unwrap();
        for v in [0u8, 40, 128, 220, 255] {
            let (mut a, mut b) = ([0u8; 3], [0u8; 3]);
            from_gray.transform(&[v], &mut a).unwrap();
            from_rgb.transform(&[v, v, v], &mut b).unwrap();
            for (x, y) in a.iter().zip(&b) {
                assert!(x.abs_diff(*y) <= 1, "{v}: {a:?} vs {b:?}");
            }
        }
        // Untagged gray just widens.
        let s = src(1, 1, Channels::Gray, Samples::U8(vec![77]));
        let out = prepare(s, &no_gray).unwrap();
        assert_eq!(
            (out.channels, out.color),
            (Channels::Rgb, OutputColor::Srgb)
        );
        assert_eq!(out.samples, Samples::U8(vec![77, 77, 77]));
    }

    #[test]
    fn an_unreadable_profile_falls_back_to_srgb_with_a_note() {
        let mut s = src(1, 1, Channels::Rgb, Samples::U8(vec![1, 2, 3]));
        s.color = ColorDesc::Icc(Arc::from(vec![0u8; 40]));
        let out = prepare(s, &STRIP).unwrap();
        assert_eq!(out.color, OutputColor::Srgb);
        assert!(out.notes.contains(&ExportNote::ProfileReplacedWithSrgb));
    }

    #[test]
    fn an_srgb_profile_becomes_the_srgb_tag() {
        let srgb = moxcms::ColorProfile::new_srgb().encode().unwrap();
        let mut s = src(1, 1, Channels::Rgb, Samples::U8(vec![1, 2, 3]));
        s.color = ColorDesc::Icc(Arc::from(srgb));
        let out = prepare(s, &STRIP).unwrap();
        assert_eq!(out.color, OutputColor::Srgb);
    }

    /// Required test 1 (export-plan.md § 3.7), through `prepare`: a turned photo whose EXIF
    /// carries GPS, a MakerNote, serial numbers, a UserComment and Orientation 6. Camera +
    /// copyright keeps make, model, date and artist with Orientation 1 and nothing private;
    /// location adds GPS; *Strip metadata* embeds nothing at all, whatever was chosen.
    #[test]
    fn metadata_follows_strip_and_the_chosen_categories() {
        use crate::metadata::tests::{assert_clean, dirty_source};
        let meta = dirty_source();
        let s = src(2, 1, Channels::Rgb, Samples::U8(vec![1, 2, 3, 4, 5, 6]));
        let keep = PrepareSpec {
            metadata: MetadataChoice::REVEALED,
            ..PrepareSpec::full(1, false)
        };
        let out = prepare_with_metadata(s.clone(), &meta, &keep).unwrap();
        assert_eq!((out.width, out.height), (1, 2), "the turn is in the pixels");
        assert_clean(out.metadata.exif.as_deref().expect("EXIF kept"), false);
        assert!(out.metadata.text.is_empty());

        let everything = PrepareSpec {
            metadata: MetadataChoice::ALL,
            ..keep
        };
        let out = prepare_with_metadata(s.clone(), &meta, &everything).unwrap();
        assert_clean(out.metadata.exif.as_deref().unwrap(), true);
        assert_eq!(out.metadata.text, meta.generation);

        let strip = PrepareSpec {
            strip_metadata: true,
            ..everything
        };
        let out = prepare_with_metadata(s.clone(), &meta, &strip).unwrap();
        assert_eq!(
            out.metadata,
            OutputMetadata::default(),
            "Strip: nothing at all"
        );

        // Plain `prepare` has no source metadata to copy.
        assert!(prepare(s, &everything).unwrap().metadata.is_empty());
    }

    /// Strip off keeps the profile verbatim only with "Original colour profile"; without it
    /// (and always under Strip) the profile is sanitized.
    #[test]
    fn the_original_profile_is_kept_only_when_chosen() {
        let original = moxcms::ColorProfile::new_adobe_rgb().encode().unwrap();
        let s = || {
            let mut s = src(1, 1, Channels::Rgb, Samples::U8(vec![9, 8, 7]));
            s.color = ColorDesc::Icc(Arc::from(original.clone()));
            s
        };
        let color = |strip: bool, original_profile: bool| {
            let spec = PrepareSpec {
                metadata: MetadataChoice {
                    original_profile,
                    ..MetadataChoice::NONE
                },
                ..PrepareSpec::full(0, strip)
            };
            prepare(s(), &spec).unwrap().color
        };
        assert_eq!(color(false, true), OutputColor::Icc(original.clone()));
        for (strip, keep) in [(false, false), (true, true), (true, false)] {
            let OutputColor::Icc(p) = color(strip, keep) else {
                panic!("Adobe RGB stays a profile");
            };
            assert_ne!(p, original, "strip {strip}, original {keep}: sanitized");
            assert_eq!(
                icc::description(&p),
                icc::description(&icc::sanitize(&original).unwrap())
            );
        }
    }

    #[test]
    fn malformed_buffers_are_rejected() {
        let s = src(4, 4, Channels::Rgb, Samples::U8(vec![0; 5]));
        assert_eq!(prepare(s, &STRIP), Err(PrepareError::Malformed));
    }
}
