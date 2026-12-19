//! Hybrid Log-Gamma (ARIB STD-B67, BT.2100) to display light, the one definition the HLG
//! still, poster and playback paths share. The WGSL planar shader in `blaze-render` keeps
//! its own copy, checked against the spec by that crate's golden test.
//!
//! BT.2100's reference EOTF is the inverse OETF, per channel, then the OOTF, which scales
//! **all three channels by the scene luminance**: display = Lw · Ys^(γ−1) · scene, with
//! Lw = 1,000 nits and γ = 1.2. A per-channel curve (scene^1.2 on each channel) gives the
//! same grey but shows saturated colours too bright, the more so the darker the primary:
//! BT.709 red a quarter over, blue two thirds over. Windows' WIC and Apple's decoders scale
//! by luminance, so a per-channel path also disagrees with them on the same file (task
//! #146's colour cards found this on 2026-12-19).
//!
//! Output is in multiples of the 203-nit reference white (BT.2408), Blaze's scene-linear
//! scale, so 1,000 nits is 1000 / 203.

/// HLG's nominal peak display luminance, the OOTF's Lw.
pub const PEAK_NITS: f32 = 1000.0;
/// BT.2408 reference white, 1.0 on Blaze's scale.
pub const REFERENCE_WHITE_NITS: f32 = 203.0;
/// BT.2100's system gamma at a 1,000-nit peak.
const GAMMA: f32 = 1.2;

/// The inverse OETF: an encoded value (clamped to `[0, 1]`) → normalised scene light in
/// `[0, 1]`.
pub fn scene(e: f32) -> f32 {
    const A: f32 = 0.178_832_77;
    const B: f32 = 0.284_668_92; // 1 - 4a
    const C: f32 = 0.559_910_7;
    let e = e.clamp(0.0, 1.0);
    let s = if e <= 0.5 {
        e * e / 3.0
    } else {
        (((e - C) / A).exp() + B) / 12.0
    };
    s.max(0.0)
}

/// The OOTF: scene light ([`scene`] of each channel, already in **linear BT.709**
/// primaries) → display light in multiples of 203 nits. A primaries conversion keeps
/// luminance, so converting before or after gives the same result; BT.709 lets every
/// caller use one set of luma weights. Wide-gamut channels may be negative, as scRGB
/// allows; the luminance itself never is.
pub fn ootf([r, g, b]: [f32; 3]) -> [f32; 3] {
    let k = gain(0.2126 * r + 0.7152 * g + 0.0722 * b);
    [r * k, g * k, b * k]
}

const STEPS: usize = 4096;

/// (1000 / 203) · Ys^0.2, from a table over t = √Ys (where it is t^0.4, gentle enough to
/// interpolate): a square root and a lookup per pixel rather than a `powf`, which a 4K
/// frame would pay 8 million times. Within 0.01% for Ys above 10⁻⁴; below, the pixel is
/// black to within 0.001 of reference white either way.
fn gain(ys: f32) -> f32 {
    static TABLE: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        (0..=STEPS)
            .map(|i| {
                let t = i as f64 / STEPS as f64;
                (PEAK_NITS as f64 / REFERENCE_WHITE_NITS as f64
                    * t.powf(2.0 * (GAMMA as f64 - 1.0))) as f32
            })
            .collect()
    });
    let t = ys.clamp(0.0, 1.0).sqrt() * STEPS as f32;
    let i = (t as usize).min(STEPS - 1);
    table[i] + (table[i + 1] - table[i]) * (t - i as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol * b.abs().max(1e-3)
    }

    #[test]
    fn grey_matches_the_per_channel_curve() {
        for e in [0.0, 0.1, 0.5, 0.75, 1.0] {
            let s = scene(e);
            let per_channel = PEAK_NITS * s.powf(GAMMA) / REFERENCE_WHITE_NITS;
            let [r, g, b] = ootf([s; 3]);
            assert!(close(r, per_channel, 1e-5) && r == g && g == b, "e={e}");
        }
        assert_eq!(ootf([scene(0.0); 3]), [0.0; 3]);
        assert!(close(ootf([scene(1.0); 3])[0], 1000.0 / 203.0, 1e-5));
    }

    #[test]
    fn the_gain_table_matches_the_power_curve() {
        let exact = |ys: f32| PEAK_NITS / REFERENCE_WHITE_NITS * (ys as f64).powf(0.2) as f32;
        let mut ys = 1e-4f32;
        while ys <= 1.0 {
            assert!(
                close(gain(ys), exact(ys), 1e-4),
                "Ys={ys}: {} vs {}",
                gain(ys),
                exact(ys)
            );
            ys *= 1.07;
        }
        assert!(close(gain(1.0), exact(1.0), 1e-6));
        assert_eq!(gain(0.0), 0.0);
        assert!(gain(-1.0) == 0.0 && gain(2.0) == gain(1.0));
        // Near black the table's error stays far below a visible step.
        for ys in [1e-8f32, 1e-6, 1e-5] {
            assert!((gain(ys) - exact(ys)).abs() * ys < 1e-6, "Ys={ys}");
        }
    }

    #[test]
    fn the_inverse_oetf_is_continuous_and_reaches_one() {
        assert!(close(scene(0.5), 1.0 / 12.0, 1e-5));
        assert!(close(scene(0.5 + 1e-4), 1.0 / 12.0, 1e-3));
        assert!(close(scene(1.0), 1.0, 1e-5));
        assert_eq!(scene(-1.0), 0.0);
        assert_eq!(scene(2.0), scene(1.0));
    }

    /// Display luminance is Lw · Ys^γ whatever the colour, and every channel scales alike,
    /// so hue holds. A per-channel curve shows a pure blue's luminance 1.69x too high.
    #[test]
    fn display_luminance_follows_the_scene_luminance() {
        let y = |[r, g, b]: [f32; 3]| 0.2126 * r + 0.7152 * g + 0.0722 * b;
        for rgb in [
            [0.3, 0.0, 0.0],
            [0.0, 0.0, 0.4],
            [0.2, 0.5, 0.1],
            [-0.1, 0.4, -0.02],
        ] {
            let d = ootf(rgb);
            let want = PEAK_NITS / REFERENCE_WHITE_NITS * y(rgb).powf(GAMMA);
            assert!(close(y(d), want, 1e-4), "{rgb:?}");
            for c in 0..3 {
                assert!(close(d[c] / y(d), rgb[c] / y(rgb), 1e-4), "{rgb:?} hue");
            }
        }
        let blue = [0.0, 0.0, 0.4];
        let per_channel = 0.0722 * PEAK_NITS * 0.4f32.powf(GAMMA) / REFERENCE_WHITE_NITS;
        assert!(close(
            per_channel / y(ootf(blue)),
            0.0722f32.powf(-0.2),
            1e-4
        ));
    }
}
