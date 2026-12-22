//! **HDR brightness audit** (task #146): does every HDR decoder agree that scene-linear
//! 1.0 means the 203-nit SDR reference white (BT.2408, `color::SDR_WHITE_NITS`)?
//!
//! The cards in `tests/fixtures/hdr/` (made by `generate-hdr-cards.sh`, with tools
//! independent of our decoders) are flat grey patches of known display brightness, encoded
//! with the exact PQ / HLG code values. Patch *k* must decode to `nits[k] / 203` through
//! every path: the display decode, the export decode (#89), and the video posters. A
//! backend on a different scale shows the same photo brighter or dimmer depending on which
//! decoder opened it, mis-tone-maps on SDR screens, and would bake the error into HDR
//! exports.
//!
//! `cargo test -p blaze-decode hdr_audit::report -- --ignored --nocapture` prints the whole
//! table; the other tests pin each backend.

use std::path::{Path, PathBuf};

use crate::{DecodedImage, PixelFormat};

/// Keep in step with `make_card.py`.
pub(crate) const PQ_NITS: [f32; 6] = [0.0, 100.0, 203.0, 400.0, 1000.0, 4000.0];
pub(crate) const HLG_NITS: [f32; 6] = [0.0, 50.0, 100.0, 203.0, 400.0, 1000.0];
const SDR_WHITE: f32 = 203.0;

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/hdr")
        .join(name)
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(fixture_path(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn nits_for(name: &str) -> [f32; 6] {
    if name.starts_with("hlg") {
        HLG_NITS
    } else {
        PQ_NITS
    }
}

/// The mean of R, G, B at the centre of each of the six patches of a `w`-wide card, read
/// through `px(x, y) -> [r, g, b]`.
fn patches(w: u32, h: u32, px: impl Fn(u32, u32) -> [f32; 3]) -> Vec<f32> {
    let n = PQ_NITS.len() as u32;
    (0..n)
        .map(|k| {
            let [r, g, b] = px(w * (2 * k + 1) / (2 * n), h / 2);
            (r + g + b) / 3.0
        })
        .collect()
}

/// Patch values of a display decode, or `None` when it came back SDR (8-bit).
fn display_patches(img: &DecodedImage) -> Option<Vec<f32>> {
    if img.format != PixelFormat::Rgba16F {
        return None;
    }
    let f = |i: usize| half::f16::from_le_bytes([img.pixels[i], img.pixels[i + 1]]).to_f32();
    Some(patches(img.width, img.height, |x, y| {
        let i = ((y * img.width + x) * 8) as usize;
        [f(i), f(i + 2), f(i + 4)]
    }))
}

/// Patch values of an export decode, or `None` when it isn't linear HDR.
fn export_patches(src: &blaze_encode::ExportSource) -> Option<Vec<f32>> {
    let blaze_encode::Samples::F32(v) = &src.samples else {
        return None;
    };
    if !src.is_hdr() {
        return None;
    }
    let n = src.channels.count();
    Some(patches(src.width, src.height, |x, y| {
        let i = (y * src.width + x) as usize * n;
        [v[i], v[i + 1], v[i + 2]]
    }))
}

/// `measured / expected` per non-black patch (1.0 = on the 203-nit scale), plus the black
/// patch's raw value.
fn ratios(nits: &[f32; 6], measured: &[f32]) -> (f32, Vec<f32>) {
    let black = measured[0];
    let r = nits
        .iter()
        .zip(measured)
        .skip(1)
        .map(|(n, m)| m / (n / SDR_WHITE))
        .collect();
    (black, r)
}

/// A decode result as a report line: an error, SDR, or the patch ratios.
fn decoded_line(
    label: &str,
    nits: &[f32; 6],
    img: Result<DecodedImage, crate::DecodeError>,
) -> String {
    match img {
        Ok(i) if i.format != PixelFormat::Rgba16F => {
            format!(
                "{label:<34} not HDR: {:?} {}x{}",
                i.format, i.width, i.height
            )
        }
        Ok(i) => line(label, nits, display_patches(&i)),
        Err(e) => format!("{label:<34} error: {e}"),
    }
}

fn line(label: &str, nits: &[f32; 6], measured: Option<Vec<f32>>) -> String {
    match measured {
        None => format!("{label:<34} SDR (not decoded as HDR)"),
        Some(m) => {
            let (black, r) = ratios(nits, &m);
            let cells: Vec<String> = nits[1..]
                .iter()
                .zip(&m[1..])
                .zip(&r)
                .map(|((n, v), r)| format!("{n:>4}:{v:>7.3} ({r:.2}x)"))
                .collect();
            format!("{label:<34} black {black:>6.3} | {}", cells.join("  "))
        }
    }
}

/// Every patch within `tol` (relative) of the 203-nit scale, black within `abs`.
fn assert_on_scale(label: &str, nits: &[f32; 6], measured: &[f32], tol: f32) {
    let (black, r) = ratios(nits, measured);
    assert!(black.abs() < 0.01, "{label}: black patch {black}");
    for (n, r) in nits[1..].iter().zip(&r) {
        assert!(
            (r - 1.0).abs() < tol,
            "{label}: the {n}-nit patch decodes {r:.3}x off the 203-nit scale \
             ({})",
            line(label, nits, Some(measured.to_vec()))
        );
    }
}

const STILLS: [&str; 6] = [
    "pq-card.avif",
    "pq-card.heic",
    "pq-card.jxl",
    "hlg-card.avif",
    "hlg-card.heic",
    "hlg-card.jxl",
];
const PNGS: [&str; 2] = ["pq-card.png", "hlg-card.png"];
const CLIPS: [&str; 2] = ["pq-card.mp4", "hlg-card.mp4"];
/// The clips in Matroska with no colour description in the container, so Windows must read
/// the HEVC VUI (`vui.rs`). Windows only: macOS routes MKV through FFmpeg, which reads the
/// VUI itself and decodes the same stream as the MP4.
#[cfg(windows)]
const MKV_CLIPS: [&str; 2] = ["pq-card.mkv", "hlg-card.mkv"];

/// The colour row of the `-color` cards, under their grey row: linear BT.709 display light in
/// multiples of the 203-nit reference white, the scRGB a decoder must return. Keep in step
/// with `make_card.py` and `scripts/hdr/measure.rs`. Red, green and blue; a warm mid tone;
/// orange above reference white; and BT.2020 green at 0.6, outside BT.709 (negative red and
/// blue). HLG's colours follow BT.2100's OOTF, which scales all three channels by the scene
/// luminance, so a per-channel HLG curve shows them too bright.
pub(crate) const COLOR: [[f32; 3]; 6] = [
    [0.75, 0.0, 0.0],
    [0.0, 0.75, 0.0],
    [0.0, 0.0, 0.75],
    [0.6, 0.4, 0.3],
    [2.4, 0.8, 0.0],
    [-0.3526, 0.6797, -0.0603],
];
const COLOR_STILLS: [&str; 6] = [
    "pq-color.png",
    "hlg-color.png",
    "pq-color.avif",
    "hlg-color.avif",
    "pq-color.heic",
    "hlg-color.heic",
];
/// The colour clips are the playback probes in `scripts/hdr` (`motion.sh color`): 10-bit,
/// Matroska with the colour only in the HEVC VUI, 8-bit, and 4K letterboxed.
#[cfg(any(target_os = "macos", windows, feature = "ffvideo"))]
const COLOR_CLIPS: [&str; 8] = [
    "pq-color-motion.mp4",
    "hlg-color-motion.mp4",
    "pq-color-motion.mkv",
    "hlg-color-motion.mkv",
    "pq-color-motion-8bit.mp4",
    "hlg-color-motion-8bit.mp4",
    "pq-color-motion-4k.mp4",
    "hlg-color-motion-4k.mp4",
];
type Colors = [[f32; 3]; 6];

#[cfg(any(target_os = "macos", windows, feature = "ffvideo"))]
fn motion_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/hdr")
        .join(name)
}

/// The colour row of a colour card shown `w` x `h`: the 3:1 card spans the width, centred
/// (the 4K clips are letterboxed), and its lower half holds the colours.
fn color_patches(w: u32, h: u32, px: impl Fn(u32, u32) -> [f32; 3]) -> Colors {
    let card = w / 3;
    let y = (h - card) / 2 + card * 3 / 4;
    std::array::from_fn(|k| px(w * (2 * k as u32 + 1) / 12, y))
}

fn display_colors(img: &DecodedImage) -> Option<Colors> {
    if img.format != PixelFormat::Rgba16F {
        return None;
    }
    let f = |i: usize| half::f16::from_le_bytes([img.pixels[i], img.pixels[i + 1]]).to_f32();
    Some(color_patches(img.width, img.height, |x, y| {
        let i = ((y * img.width + x) * 8) as usize;
        [f(i), f(i + 2), f(i + 4)]
    }))
}

fn export_colors(src: &blaze_encode::ExportSource) -> Option<Colors> {
    let blaze_encode::Samples::F32(v) = &src.samples else {
        return None;
    };
    if !src.is_hdr() {
        return None;
    }
    let n = src.channels.count();
    Some(color_patches(src.width, src.height, |x, y| {
        let i = (y * src.width + x) as usize * n;
        [v[i], v[i + 1], v[i + 2]]
    }))
}

/// Compare 8-bit video to the light encoded in the actual limited-range
/// (Y, Cb, Cr) triplets. Chroma rounding alone shifts PQ blue by 3.4%.
/// Independent reference: invert BT.2020 NCL, apply ST 2084 or BT.2100
/// (1000 nits, gamma 1.2), then convert to linear BT.709 / 203 nits.
fn color_targets(label: &str) -> Colors {
    if label.contains("pq-color-motion-8bit.mp4") {
        [
            [0.7453, 0.0021, -0.0004],  // (93, 110, 151)
            [0.0168, 0.7374, 0.0033],   // (126, 107, 119)
            [-0.0001, -0.0006, 0.7753], // (65, 166, 135)
            [0.5985, 0.3914, 0.2868],   // (124, 124, 131)
            [2.4121, 0.7834, 0.0],      // (142, 103, 138)
            [-0.3440, 0.6631, -0.0589], // (94, 85, 74)
        ]
    } else if label.contains("hlg-color-motion-8bit.mp4") {
        [
            [0.7453, 0.0020, 0.0],      // (91, 101, 176)
            [-0.0054, 0.7468, -0.0018], // (149, 84, 106)
            [-0.0010, 0.0, 0.7411],     // (53, 199, 133)
            [0.6017, 0.4067, 0.2981],   // (149, 119, 134)
            [2.3445, 0.8105, -0.0029],  // (177, 75, 146)
            [-0.3580, 0.6903, -0.0613], // (117, 73, 58)
        ]
    } else {
        COLOR
    }
}

/// Each patch's worst channel error as a fraction of the patch's largest target channel, so
/// a red patch's green and blue answer to its red.
fn color_errors(measured: &Colors, target: &Colors) -> [f32; 6] {
    std::array::from_fn(|k| {
        let peak = target[k].iter().fold(0f32, |m, v| m.max(v.abs()));
        (0..3).fold(0f32, |m, c| m.max((measured[k][c] - target[k][c]).abs())) / peak
    })
}

fn color_line(label: &str, measured: Option<Colors>) -> String {
    let Some(m) = measured else {
        return format!("{label:<34} SDR (not decoded as HDR)");
    };
    let errors = color_errors(&m, &color_targets(label));
    let worst = errors.iter().fold(0f32, |a, &b| a.max(b));
    let cells: Vec<String> = m
        .iter()
        .zip(errors)
        .map(|(rgb, e)| {
            format!(
                "{:.3},{:.3},{:.3} ({:.0}%)",
                rgb[0],
                rgb[1],
                rgb[2],
                e * 100.0
            )
        })
        .collect();
    format!(
        "{label:<34} worst {:>3.0}% | {}",
        worst * 100.0,
        cells.join("  ")
    )
}

fn color_decoded_line(label: &str, img: Result<DecodedImage, crate::DecodeError>) -> String {
    match img {
        Ok(i) if i.format != PixelFormat::Rgba16F => format!("{label:<34} not HDR: {:?}", i.format),
        Ok(i) => color_line(label, display_colors(&i)),
        Err(e) => format!("{label:<34} error: {e}"),
    }
}

/// Every channel of every colour patch within `tol` of the target, relative to the patch's
/// largest channel.
fn assert_colors(label: &str, measured: &Colors, tol: f32) {
    let target = color_targets(label);
    for (k, e) in color_errors(measured, &target).iter().enumerate() {
        assert!(
            *e < tol,
            "{label}: colour patch {k} ({:?}) is {:.1}% off\n{}",
            target[k],
            e * 100.0,
            color_line(label, Some(*measured))
        );
    }
}

/// The whole table, every path this build has. Read the ratios: 1.00x is on scale.
#[test]
#[ignore = "a report: run with --ignored --nocapture"]
fn report() {
    let mut out = vec![String::from(
        "HDR audit — measured value (ratio to nits/203) per patch",
    )];
    for name in STILLS.iter().chain(&PNGS) {
        let nits = nits_for(name);
        let bytes = fixture(name);
        out.push(decoded_line(
            &format!("{name} display"),
            &nits,
            crate::decode_named_bytes(name, &bytes, None, false),
        ));
        let export = match crate::decode_named_bytes_for_export(name, &bytes) {
            Ok(s) => export_patches(&s),
            Err(e) => {
                out.push(format!(
                    "{:<34} export refused: {e}",
                    format!("{name} export")
                ));
                continue;
            }
        };
        out.push(line(&format!("{name} export"), &nits, export));
    }
    #[cfg(windows)]
    let clips = CLIPS.iter().chain(&MKV_CLIPS);
    #[cfg(target_os = "macos")]
    let clips = CLIPS.iter();
    #[cfg(any(target_os = "macos", windows))]
    for name in clips {
        let backend = if cfg!(windows) {
            "Media Foundation"
        } else {
            "AVFoundation"
        };
        let img = crate::decode_video_poster(
            &fixture_path(name),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        );
        out.push(decoded_line(
            &format!("{name} poster ({backend})"),
            &nits_for(name),
            img,
        ));
    }
    #[cfg(feature = "ffvideo")]
    for name in CLIPS {
        let img = crate::ff_decode_video_poster(
            &crate::VideoInput::Path(fixture_path(name)),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        );
        out.push(decoded_line(
            &format!("{name} poster (FFmpeg)"),
            &nits_for(name),
            img,
        ));
    }
    let _ = CLIPS;
    out.push(String::from(
        "Colour row — measured linear BT.709 RGB (worst channel error vs the patch's peak)",
    ));
    for name in COLOR_STILLS {
        let bytes = fixture(name);
        out.push(color_decoded_line(
            &format!("{name} display"),
            crate::decode_named_bytes(name, &bytes, None, false),
        ));
        out.push(match crate::decode_named_bytes_for_export(name, &bytes) {
            Ok(s) => color_line(&format!("{name} export"), export_colors(&s)),
            Err(e) => format!("{:<34} export refused: {e}", format!("{name} export")),
        });
    }
    #[cfg(any(target_os = "macos", windows))]
    for name in COLOR_CLIPS {
        let backend = if cfg!(windows) { "MF" } else { "AVF" };
        let img = crate::decode_video_poster(
            &motion_path(name),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        );
        out.push(color_decoded_line(&format!("{name} ({backend})"), img));
    }
    #[cfg(feature = "ffvideo")]
    for name in COLOR_CLIPS {
        let img = crate::ff_decode_video_poster(
            &crate::VideoInput::Path(motion_path(name)),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        );
        out.push(color_decoded_line(&format!("{name} (FFmpeg)"), img));
    }
    println!("{}", out.join("\n"));
}

/// The colour cards themselves, read back by reference maths independent of the decoders:
/// PQ per channel, HLG through BT.2100's luminance OOTF, then BT.2020 to BT.709. Both rows
/// must land on target, so a failing backend below is the backend, not the card.
#[test]
fn the_color_cards_encode_the_intended_colors() {
    // BT.2087's BT.2020 to BT.709 matrix, from the primaries.
    const TO_709: [[f32; 3]; 3] = [
        [1.660_491, -0.587_641, -0.072_850],
        [-0.124_550, 1.132_9, -0.008_349],
        [-0.018_151, -0.100_579, 1.118_73],
    ];
    fn hlg_scene(e: f32) -> f32 {
        const A: f32 = 0.178_832_77;
        const B: f32 = 0.284_668_92;
        const C: f32 = 0.559_910_7;
        if e <= 0.5 {
            e * e / 3.0
        } else {
            (((e - C) / A).exp() + B) / 12.0
        }
    }
    for name in ["pq-color.png", "hlg-color.png"] {
        let bytes = fixture(name);
        let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
        dec.set_transformations(png::Transformations::IDENTITY);
        let mut reader = dec.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        let (w, h) = (info.width, info.height);
        assert_eq!((w, h), (384, 128), "{name}: two rows of six 64 px patches");
        let code = |x: u32, y: u32| -> [f32; 3] {
            let i = ((y * w + x) * 6) as usize;
            std::array::from_fn(|c| {
                u16::from_be_bytes([buf[i + 2 * c], buf[i + 2 * c + 1]]) as f32 / 65535.0
            })
        };
        // The grey row is the grey card's, code for code.
        let grey: Vec<f32> = (0..6).map(|k| code(64 * k + 32, 32)[0]).collect();
        let card = fixture(&name.replace("color", "card"));
        let mut dec = png::Decoder::new(std::io::Cursor::new(card));
        dec.set_transformations(png::Transformations::IDENTITY);
        let mut reader = dec.read_info().unwrap();
        let mut grey_buf = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut grey_buf).unwrap();
        for (k, g) in grey.iter().enumerate() {
            let i = (32 * 384 + 64 * k + 32) * 6;
            let want = u16::from_be_bytes([grey_buf[i], grey_buf[i + 1]]) as f32 / 65535.0;
            assert_eq!(*g, want, "{name}: grey patch {k}");
        }
        let measured = color_patches(w, h, |x, y| {
            let e = code(x, y);
            let display = if name.starts_with("hlg") {
                let s = e.map(hlg_scene);
                let ys = 0.2627 * s[0] + 0.6780 * s[1] + 0.0593 * s[2];
                s.map(|v| 1000.0 * ys.powf(0.2) * v / 203.0)
            } else {
                e.map(crate::color::pq_to_scrgb)
            };
            std::array::from_fn(|r| (0..3).map(|c| TO_709[r][c] * display[c]).sum())
        });
        assert_colors(name, &measured, 0.005);
    }
}

/// The cards themselves: the reference maths (`pq_to_scrgb`, and `blaze_color::hlg` on a
/// grey) reads the generator's code values back onto the 203-nit scale, so a failing
/// backend test below is the backend, not the card.
#[test]
fn the_cards_encode_the_intended_brightness() {
    for (name, decode) in [
        ("pq-card.png", crate::color::pq_to_scrgb as fn(f32) -> f32),
        ("hlg-card.png", |e| {
            blaze_color::hlg::ootf([blaze_color::hlg::scene(e); 3])[0]
        }),
    ] {
        let bytes = fixture(name);
        let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
        dec.set_transformations(png::Transformations::IDENTITY);
        let mut reader = dec.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        let (w, h) = (info.width, info.height);
        let measured = patches(w, h, |x, y| {
            let i = ((y * w + x) * 6) as usize;
            let v = u16::from_be_bytes([buf[i], buf[i + 1]]) as f32 / 65535.0;
            [decode(v); 3]
        });
        assert_on_scale(name, &nits_for(name), &measured, 0.01);
    }
}

/// The HDR AVIF + HEIC stills, through the display decode **and** the export decode (#89 —
/// an HDR export tone-maps from these values, so a scale error here is baked into files).
///
/// macOS (Image I/O → `kCGColorSpaceExtendedLinearSRGB`): measured exactly on scale for
/// PQ and HLG (2026-11-14) — Apple's extended-linear 1.0 *is* 203 nits, and its HLG uses
/// the same 1000-nit reference OOTF as `blaze_color::hlg`. Windows (WIC
/// `128bppRGBAFloat`) returns scRGB, where 1.0 is 80 nits, and its own HLG curve:
/// `wic::to_reference_white` rescales both (#146). Within 1% on x64, 2026-12-18.
/// Linux decodes them with libheif and our own curves (#237).
#[cfg(any(target_os = "macos", windows, heic_libheif))]
#[test]
fn hdr_avif_and_heic_stills_decode_on_the_203_nit_scale() {
    for name in STILLS.iter().filter(|n| !n.ends_with(".jxl")) {
        let nits = nits_for(name);
        let bytes = fixture(name);
        let img = crate::decode_named_bytes(name, &bytes, None, false)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = display_patches(&img)
            .unwrap_or_else(|| panic!("{name}: displayed as {:?}, not HDR", img.format));
        assert_on_scale(&format!("{name} display"), &nits, &m, 0.03);
        let src = crate::decode_named_bytes_for_export(name, &bytes)
            .unwrap_or_else(|e| panic!("{name} export: {e}"));
        let m = export_patches(&src).unwrap_or_else(|| panic!("{name}: export isn't HDR"));
        assert_on_scale(&format!("{name} export"), &nits, &m, 0.03);
    }
}

/// Linux: the colour cards, from both containers, on screen and in an export. Colour shows
/// what grey can't: the wrong primaries, or HLG's OOTF applied to each channel by itself.
#[cfg(all(heic_libheif, not(windows)))]
#[test]
fn libheif_hdr_stills_keep_their_colors() {
    for name in COLOR_STILLS.iter().filter(|n| !n.ends_with(".png")) {
        let bytes = fixture(name);
        let img = crate::decode_named_bytes(name, &bytes, None, false)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = display_colors(&img)
            .unwrap_or_else(|| panic!("{name}: displayed as {:?}, not HDR", img.format));
        assert_colors(&format!("{name} display"), &m, 0.05);
        let src = crate::decode_named_bytes_for_export(name, &bytes)
            .unwrap_or_else(|e| panic!("{name} export: {e}"));
        let m = export_colors(&src).unwrap_or_else(|| panic!("{name}: export isn't HDR"));
        assert_colors(&format!("{name} export"), &m, 0.05);
    }
}

/// HDR MP4/MOV posters on macOS (task #144's AVFoundation path).
#[cfg(target_os = "macos")]
#[test]
fn avfoundation_hdr_posters_are_on_the_203_nit_scale() {
    for name in CLIPS {
        let img = crate::decode_video_poster(
            &fixture_path(name),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = display_patches(&img).unwrap_or_else(|| panic!("{name}: poster isn't HDR"));
        assert_on_scale(&format!("{name} poster"), &nits_for(name), &m, 0.05);
    }
}

/// Exact limited-range 10-bit cards (#193). Unlike the older RGB-encoded
/// fixtures these expose errors that cancel between the encoder and decoder.
#[cfg(feature = "ffvideo")]
#[test]
fn ffmpeg_exact_motion_posters() {
    for name in [
        "pq-motion.mkv",
        "hlg-motion.mkv",
        "pq-motion-4k.mp4",
        "hlg-motion-4k.mp4",
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/hdr")
            .join(name);
        let input = crate::VideoInput::Path(path);
        let small = crate::FitBox {
            max_width: 1280,
            max_height: 720,
        };
        for fit in [None, Some(small)] {
            let img = crate::ff_decode_video_poster(
                &input,
                fit,
                &std::sync::atomic::AtomicBool::new(false),
            )
            .unwrap();
            let m = display_patches(&img).expect("HDR");
            eprintln!("{}", line(name, &nits_for(name), Some(m.clone())));
            assert_on_scale(name, &nits_for(name), &m, 0.01);
        }
    }
}

/// HDR posters through FFmpeg (macOS's MKV/WebM route; Linux) — the same `FrameConverter`
/// the Session playback route uses for RGBA frames. Measured exactly on scale.
#[cfg(feature = "ffvideo")]
#[test]
fn ffmpeg_hdr_posters_are_on_the_203_nit_scale() {
    for name in CLIPS {
        let img = crate::ff_decode_video_poster(
            &crate::VideoInput::Path(fixture_path(name)),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = display_patches(&img).unwrap_or_else(|| panic!("{name}: poster isn't HDR"));
        assert_on_scale(&format!("{name} poster"), &nits_for(name), &m, 0.03);
    }
}

/// HDR posters through Media Foundation (Windows), #146: the chosen frame read again
/// as P010 (NV12 for 8-bit) by `mf_poster::hdr_frame`. The MKVs carry the
/// transfer function only in the video bitstream.
#[cfg(windows)]
#[test]
fn media_foundation_hdr_posters_are_on_the_203_nit_scale() {
    for name in CLIPS.iter().chain(&MKV_CLIPS) {
        let img = crate::decode_video_poster(
            &fixture_path(name),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = display_patches(&img).unwrap_or_else(|| panic!("{name}: poster isn't HDR"));
        assert_on_scale(&format!("{name} poster"), &nits_for(name), &m, 0.05);
    }
}

/// The colour cards' PNGs, display and export. HLG went through a per-channel curve until
/// 2026-12-19, which showed the pure blue patch 65% too bright.
#[test]
fn hdr_png_colors_decode_on_target() {
    for name in ["pq-color.png", "hlg-color.png"] {
        let bytes = fixture(name);
        let img = crate::decode_named_bytes(name, &bytes, None, false)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = display_colors(&img).unwrap_or_else(|| panic!("{name}: not HDR"));
        assert_colors(&format!("{name} display"), &m, 0.01);
        let src = crate::decode_named_bytes_for_export(name, &bytes)
            .unwrap_or_else(|e| panic!("{name} export: {e}"));
        let m = export_colors(&src).unwrap_or_else(|| panic!("{name}: export isn't HDR"));
        assert_colors(&format!("{name} export"), &m, 0.01);
    }
}

/// The colour cards through the OS decoders: WIC on Windows (whose HLG scales by
/// luminance, `wic::to_reference_white`), Image I/O on macOS.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn hdr_avif_and_heic_colors_decode_on_target() {
    for name in &COLOR_STILLS[2..] {
        let bytes = fixture(name);
        let img = crate::decode_named_bytes(name, &bytes, None, false)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = display_colors(&img).unwrap_or_else(|| panic!("{name}: not HDR"));
        assert_colors(&format!("{name} display"), &m, 0.03);
        let src = crate::decode_named_bytes_for_export(name, &bytes)
            .unwrap_or_else(|e| panic!("{name} export: {e}"));
        let m = export_colors(&src).unwrap_or_else(|| panic!("{name}: export isn't HDR"));
        assert_colors(&format!("{name} export"), &m, 0.03);
    }
}

/// The colour clips' posters through Media Foundation: the matrix and primaries of a
/// 10-bit, an 8-bit and a GPU-decoded 4K stream, and an MKV whose colour is only in the
/// HEVC VUI (`vui.rs`). 8-bit chroma rounds to about 3%.
#[cfg(windows)]
#[test]
fn media_foundation_hdr_poster_colors_are_on_target() {
    for name in COLOR_CLIPS {
        let img = crate::decode_video_poster(
            &motion_path(name),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = display_colors(&img).unwrap_or_else(|| panic!("{name}: poster isn't HDR"));
        assert_colors(&format!("{name} poster"), &m, 0.05);
    }
}

/// The MP4 colour clips' posters through AVFoundation (macOS routes MKV elsewhere).
#[cfg(target_os = "macos")]
#[test]
fn avfoundation_hdr_poster_colors_are_on_target() {
    for name in COLOR_CLIPS.iter().filter(|n| n.ends_with(".mp4")) {
        let img = crate::decode_video_poster(
            &motion_path(name),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = display_colors(&img).unwrap_or_else(|| panic!("{name}: poster isn't HDR"));
        assert_colors(&format!("{name} poster"), &m, 0.05);
    }
}

/// The colour clips' posters through FFmpeg's `FrameConverter` (macOS MKV, Linux).
#[cfg(feature = "ffvideo")]
#[test]
fn ffmpeg_hdr_poster_colors_are_on_target() {
    for name in COLOR_CLIPS {
        let input = crate::VideoInput::Path(motion_path(name));
        let fit = crate::FitBox {
            max_width: 1280,
            max_height: 720,
        };
        for size in [None, Some(fit)] {
            if size.is_some() && !name.contains("4k") {
                continue;
            }
            let img = crate::ff_decode_video_poster(
                &input,
                size,
                &std::sync::atomic::AtomicBool::new(false),
            )
            .unwrap_or_else(|e| panic!("{name}: {e}"));
            let m = display_colors(&img).unwrap_or_else(|| panic!("{name}: poster isn't HDR"));
            assert_colors(&format!("{name} poster {}px", img.width), &m, 0.05);
        }
    }
}

/// HDR PNGs (`cICP` PQ/HLG, `png_hdr`) — pure Rust, so the same on every platform. Before
/// `png_hdr` these displayed their raw code values as SDR (the audit's first finding).
#[test]
fn hdr_pngs_decode_on_the_203_nit_scale() {
    for name in PNGS {
        let nits = nits_for(name);
        let bytes = fixture(name);
        let img = crate::decode_named_bytes(name, &bytes, None, false)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let m = display_patches(&img)
            .unwrap_or_else(|| panic!("{name}: displayed as {:?}, not HDR", img.format));
        assert_on_scale(&format!("{name} display"), &nits, &m, 0.01);
        assert!(img.peak > 4.0, "{name}: a real HDR peak, got {}", img.peak);
        let src = crate::decode_named_bytes_for_export(name, &bytes)
            .unwrap_or_else(|e| panic!("{name} export: {e}"));
        let m = export_patches(&src).unwrap_or_else(|| panic!("{name}: export isn't HDR"));
        assert_on_scale(&format!("{name} export"), &nits, &m, 0.01);
    }
}
