use super::*;

fn card(levels: [f32; 6]) -> Frame {
    // A small window with asymmetric padding, a toolbar and a title bar.
    let mut f = Frame {
        width: 260,
        height: 140,
        pixels: vec![[0.04, 0.04, 0.04, 1.]; 260 * 140],
    };
    for y in 66..98 {
        for x in 27..219 {
            let v = levels[(x - 27) / 32];
            f.pixels[y * 260 + x] = [v, v, v, 1.];
        }
    }
    f
}

#[test]
fn finds_letterboxed_card_and_ignores_a_bad_pixel() {
    let levels = expected(PQ, 4.);
    let mut f = card(levels);
    f.pixels[70 * 260 + 107] = [1.; 4];
    let samples = f.measure(None, false).unwrap().samples;
    assert_eq!(samples, levels.map(|v| [v; 3]));
    assert!(failures(&samples, levels).is_empty());
    assert!((levels[4] - 2.70).abs() < 0.01);
}

#[test]
fn a_flat_window_or_a_bad_crop_cannot_pass() {
    let f = card([1.; 6]);
    assert!(f.measure(None, false).is_err());
    assert!(f.measure(Some([0, 0, usize::MAX, 2]), false).is_err());
    assert!(f.measure(Some([27, 66, 192, 32]), false).is_err());
}

#[test]
fn detects_clipped_highlights_and_false_white_level() {
    let reference = expected(PQ, 0.);
    let clipped = card(reference.map(|v| v.min(1.)))
        .measure(None, false)
        .unwrap()
        .samples;
    assert!(failures(&clipped, reference).contains(&"clipping"));
    let bright = card(reference.map(|v| v * 2.54))
        .measure(None, false)
        .unwrap()
        .samples;
    assert!(failures(&bright, reference).contains(&"scale"));
}

#[test]
fn detects_color_cast_even_if_luma_is_correct() {
    let reference = expected(HLG, 0.);
    let mut colors = card(reference)
        .measure(Some([27, 66, 192, 32]), false)
        .unwrap()
        .samples;
    colors[3] = [1.2, 1., 0.8];
    assert!(failures(&colors, reference).contains(&"tint"));
}

#[test]
fn rejects_truncated_overlarge_and_non_float_frames() {
    for input in ["BH1 800 600 1 1 1\n", "BH1 65535 65535 1 1 1\n", "PNG"] {
        assert!(read_frame(&mut input.as_bytes()).is_err());
    }
}

#[test]
fn decodes_counter_away_from_samples() {
    let mut f = card(expected(HLG, 2.));
    for y in 66..98 {
        if (1 << ((y - 66) / 4)) & 37 != 0 {
            for x in 213..219 {
                f.pixels[y * 260 + x] = [0., 0., 0., 1.]
            }
        }
    }
    let m = f.measure(None, false).unwrap();
    assert_eq!(m.counter, Some(37));
    assert!(failures(&m.samples, expected(HLG, 2.)).is_empty());
}

#[test]
fn dim_mf_poster_still_locates_the_card() {
    let levels = [0., 0.004, 0.014, 0.055, 0.198, 0.577];
    let sample = card(levels).measure(None, false).unwrap();
    assert_eq!(sample.samples, levels.map(|l| [l; 3]));
}

#[test]
fn live_hdr_requires_active_headroom() {
    let display = Display {
        id: "test".into(),
        current: 0.,
        potential: 1.,
    };
    assert!(!display.active());
    // Windows: an HDR desktop with SDR white at 396 nits and a 1,000-nit panel.
    #[cfg(windows)]
    assert!(Display {
        current: 4.95,
        potential: 2.53,
        ..display
    }
    .active());
    #[cfg(target_os = "macos")]
    assert!(!Display {
        current: 1.,
        potential: 16.,
        ..display
    }
    .active());
}

// A colour card: the grey row from `top`, the colour row under it.
fn color_card(levels: [f32; 6], colors: Samples, top: usize) -> Frame {
    let mut f = Frame {
        width: 260,
        height: 140,
        pixels: vec![[0.04, 0.04, 0.04, 1.]; 260 * 140],
    };
    for y in top..top + 64 {
        for x in 27..219 {
            let k = (x - 27) / 32;
            let [r, g, b] = if y < top + 32 {
                [levels[k]; 3]
            } else {
                colors[k]
            };
            f.pixels[y * 260 + x] = [r, g, b, 1.];
        }
    }
    f
}

#[test]
fn reads_the_colour_row_under_the_grey_row() {
    let colors = expected_colors(4.);
    // The window's centre in the grey row, then in the colour row.
    for top in [40, 20] {
        let m = color_card(expected(PQ, 4.), colors, top)
            .measure(None, true)
            .unwrap();
        assert_eq!(m.samples, expected(PQ, 4.).map(|v| [v; 3]), "top {top}");
        assert_eq!(m.colors, Some(colors), "top {top}");
        assert!(color_failures(&m.colors.unwrap(), &colors).is_empty());
    }
    // --rect frames the grey row.
    let m = color_card(expected(HLG, 2.), colors, 40)
        .measure(Some([27, 40, 192, 32]), true)
        .unwrap();
    assert_eq!(m.colors, Some(colors));
}

#[test]
fn a_grey_card_has_no_colour_row() {
    let f = card(expected(PQ, 4.));
    assert!(f.measure(None, true).is_err());
    assert_eq!(f.measure(None, false).unwrap().colors, None);
}

#[test]
fn detects_a_colour_error_and_a_gamut_clipped_to_bt709() {
    let target = expected_colors(4.);
    let mut swapped = target;
    swapped[3] = [0.3, 0.4, 0.6];
    assert_eq!(color_failures(&swapped, &target), ["colour"]);
    let clipped = target.map(|rgb| rgb.map(|v| v.max(0.)));
    assert_eq!(color_failures(&clipped, &target), ["colour", "gamut"]);
    // A per-channel HLG curve: red a quarter too bright.
    let mut bright = target;
    bright[0][0] *= 1.26;
    assert_eq!(color_failures(&bright, &target), ["colour"]);
}

#[test]
fn a_rolled_off_highlight_keeps_its_hue() {
    let c = expected_colors(2.53);
    assert_eq!(c[..4], COLOR[..4]);
    assert_eq!(c[5], COLOR[5]);
    let [r, g, b] = c[4];
    assert!((r - expected([0., 0., 0., 0., 0., 2.4 * 203.], 2.53)[5]).abs() < 1e-6);
    assert!((g / r - 0.8 / 2.4).abs() < 1e-6 && b == 0.);
    assert_eq!(expected_colors(0.)[4], COLOR[4]);
}

#[test]
fn texture_noise_does_not_hide_large_steps() {
    let mut f = card(expected(PQ, 16.));
    for (i, p) in f.pixels.iter_mut().enumerate() {
        for v in &mut p[..3] {
            *v += (i % 7) as f32 * 0.001;
        }
    }
    let s = f.measure(None, false).unwrap().samples;
    assert!(failures(&s, expected(PQ, 16.)).is_empty());
}
