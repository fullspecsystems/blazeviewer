//! Per-picture Dolby Vision composer parameters. Inputs are unexpanded 10-bit
//! code values. See ETSI GS CCM 001 §5.4 and libavutil/dovi_meta.h.

/// Fixed vec4 rows shared by the FFmpeg accessor and WGSL. Rows 0..3 and
/// 3..6 are the pre/post PQ transforms, 6 holds offsets and source peak,
/// 7..10 the enhancement parameters. Each component has a bounds row,
/// then up to eight pieces of seven rows each (header + 3 MMR orders).
pub const ROWS: usize = 10 + 3 * 57;
#[derive(Clone, Debug, PartialEq)]
pub struct Mapping {
    pub rows: [[f32; 4]; ROWS],
}

/// Metadata travels with its decoded frame, including through a seek.
/// Only full enhancement layers require a second P010 picture.
#[derive(Debug, PartialEq)]
pub struct Picture {
    pub mapping: Mapping,
    pub enhancement: Option<Enhancement>,
}

#[derive(PartialEq)]
pub struct Enhancement {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Enhancement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Enhancement")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

fn dot(row: [f32; 4], [x, y, z]: [f32; 3]) -> f32 {
    row[0] * x + row[1] * y + row[2] * z
}

pub fn residual([offset, slope, threshold, limit]: [f32; 4], code: f32) -> f32 {
    let d = code.round() - offset;
    if d == 0. {
        0.
    } else {
        d.signum() * ((d.abs() - 0.5) * slope + threshold).min(limit)
    }
}

impl Mapping {
    /// Identity mapping for analytic test cards.
    pub fn identity() -> Self {
        let mut rows = [[0.; 4]; ROWS];
        for c in 0..3 {
            rows[c][c] = 1.;
            rows[c + 3][c] = 1.;
            let base = 10 + c * 57;
            rows[base] = [1., 0., 1., 0.];
            rows[base + 1][0] = 1.;
            rows[base + 2][0] = 1.;
        }
        Self { rows }
    }
    pub fn has_residual(&self) -> bool {
        self.rows[7..10].iter().any(|r| r[3] > 0.)
    }
    /// Apply polynomial or multivariate multiple regression to a single
    /// component. Cross terms always use the unmodified base samples.
    fn reshape(&self, c: usize, s: [f32; 3]) -> f32 {
        let head = 10 + c * 57;
        let [count, min, max, _] = self.rows[head];
        let mut i = head + 1;
        for _ in 1..(count as usize).min(8) {
            if s[c] < self.rows[i][0] {
                break;
            }
            i += 7;
        }
        let [_, order, k, _] = self.rows[i];
        let v = if order == 0. {
            let [m, n, ..] = self.rows[i + 1];
            k + s[c] * (m + n * s[c])
        } else {
            let [x, y, z] = s;
            let mut mixed = [x * y, x * z, y * z, x * y * z];
            let mut powers = s;
            let mut v = k;
            for j in 0..(order as usize).min(3) {
                let u = self.rows[i + 1 + 2 * j];
                let t = self.rows[i + 2 + 2 * j];
                v += dot(u, powers) + u[3] * mixed[0] + dot(t, [mixed[1], mixed[2], mixed[3]]);
                powers = std::array::from_fn(|k| powers[k] * s[k]);
                mixed = std::array::from_fn(|k| mixed[k] * [x * y, x * z, y * z, x * y * z][k]);
            }
            v
        };
        v.clamp(min, max)
    }

    /// Base samples have units of 1/1024, residual inputs are 10-bit
    /// integer codes. The caller supplies the same PQ EOTF as ordinary HDR.
    pub fn to_scene(
        &self,
        base: [f32; 3],
        el: Option<[f32; 3]>,
        pq: impl Fn(f32) -> f32,
    ) -> [f32; 3] {
        let composed = std::array::from_fn(|c| {
            let r = el.map_or(0., |e| residual(self.rows[7 + c], e[c]));
            (self.reshape(c, base) + r).clamp(0., 1.) - self.rows[6][c]
        });
        let rgb = std::array::from_fn(|i| pq(dot(self.rows[i], composed).clamp(0., 1.)));
        std::array::from_fn(|i| dot(self.rows[i + 3], rgb))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mapping_uses_the_original_three_inputs_and_changes_at_the_pivot() {
        let mut p = Mapping::identity();
        p.rows[10] = [2., 0., 0.999, 0.];
        p.rows[11] = [0.5, 0., 0.25, 0.];
        p.rows[12] = [0.25, 0., 0., 0.];
        p.rows[18] = [1., 0., 0.1, 0.];
        p.rows[19] = [0.5, 0., 0., 0.];
        p.rows[11 + 57] = [0., 2., 0., 0.];
        p.rows[12 + 57] = [0., 0., 0., 1.];
        p.rows[14 + 57] = [1., 0., 0., 0.];
        let yuv = [0.5, 0.25, 0.75];
        assert_eq!(p.reshape(1, yuv), 0.375);
        assert!((p.reshape(0, yuv) - 0.35).abs() < 1e-6);
        assert_eq!(p.reshape(0, [0.25, 0., 0.]), 0.3125);
    }
    #[test]
    fn residual_is_signed_bounded_and_has_a_neutral_code() {
        let n = [512., 0.25, 0.1, 0.5];
        assert_eq!(residual(n, 512.), 0.);
        assert_eq!(residual(n, 511.), -0.225);
        assert_eq!(residual(n, 513.), 0.225);
        assert_eq!(residual(n, 521.), 0.5);
    }
}
