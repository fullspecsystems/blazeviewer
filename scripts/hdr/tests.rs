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
    let samples = f.measure(None).unwrap().samples;
    assert_eq!(samples, levels.map(|v| [v; 3]));
    assert!(failures(&samples, levels).is_empty());
    assert!((levels[4] - 2.70).abs() < 0.01);
}

#[test]
fn a_flat_window_or_a_bad_crop_cannot_pass() {
    let f = card([1.; 6]);
    assert!(f.measure(None).is_err());
    assert!(f.measure(Some([0, 0, usize::MAX, 2])).is_err());
    assert!(f.measure(Some([27, 66, 192, 32])).is_err());
}

#[test]
fn detects_clipped_highlights_and_false_white_level() {
    let reference = expected(PQ, 0.);
    let clipped = card(reference.map(|v| v.min(1.)))
        .measure(None)
        .unwrap()
        .samples;
    assert!(failures(&clipped, reference).contains(&"clipping"));
    let bright = card(reference.map(|v| v * 2.54))
        .measure(None)
        .unwrap()
        .samples;
    assert!(failures(&bright, reference).contains(&"scale"));
}

#[test]
fn detects_color_cast_even_if_luma_is_correct() {
    let reference = expected(HLG, 0.);
    let mut colors = card(reference)
        .measure(Some([27, 66, 192, 32]))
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
    let m = f.measure(None).unwrap();
    assert_eq!(m.counter, Some(37));
    assert!(failures(&m.samples, expected(HLG, 2.)).is_empty());
}

#[test]
fn dim_mf_poster_still_locates_the_card() {
    let levels = [0., 0.004, 0.014, 0.055, 0.198, 0.577];
    let sample = card(levels).measure(None).unwrap();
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

#[test]
fn texture_noise_does_not_hide_large_steps() {
    let mut f = card(expected(PQ, 16.));
    for (i, p) in f.pixels.iter_mut().enumerate() {
        for v in &mut p[..3] {
            *v += (i % 7) as f32 * 0.001;
        }
    }
    let s = f.measure(None).unwrap().samples;
    assert!(failures(&s, expected(PQ, 16.)).is_empty());
}
