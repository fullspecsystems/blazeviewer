//! A waveform as a picture (task #326), so that every shell shows the same one, and only has to move it while it goes by.

/// What it's drawn with.
#[derive(Clone, Debug, PartialEq)]
pub struct Ink {
    /// Spread evenly from left to right, and blended in between. One is enough.
    pub colors: Vec<[u8; 3]>,
    /// How strong the peaks are, and the loudness in front of them. From 0 to 1.
    pub peaks: f32,
    pub levels: f32,
}

/// `columns` side by side, a pixel wide each, on `rows` pixels: red, green, blue and alpha from the top left, the colors as
/// they are and not darkened by their alpha. Silence is a line of twice `least` pixels, and so is what hasn't been read yet.
pub fn paint(columns: &[[f32; 2]], rows: usize, least: f32, ink: &Ink) -> Vec<u8> {
    let width = columns.len();
    let middle = rows as f32 / 2.0;
    let high = |of: usize| -> Vec<f32> {
        let half = columns.iter().map(|c| (c[of] * middle).max(least));
        half.map(|h| h.min(middle)).collect()
    };
    let (peaks, levels) = (high(0), high(1));
    let colors: Vec<[u8; 3]> = (0..width)
        .map(|x| blend(&ink.colors, (x as f32 + 0.5) / width as f32))
        .collect();
    let mut rgba = vec![0; width * rows * 4];
    for (y, row) in rgba.chunks_exact_mut(width.max(1) * 4).enumerate() {
        // Where this row is, seen from the middle.
        let (top, bottom) = (y as f32 - middle, y as f32 + 1.0 - middle);
        let pixels = row.chunks_exact_mut(4);
        for (((pixel, color), peak), level) in pixels.zip(&colors).zip(&peaks).zip(&levels) {
            let covers = |half: f32| (bottom.min(half) - top.max(-half)).clamp(0.0, 1.0);
            let level = covers(*level) * ink.levels;
            let peak = covers(*peak) * ink.peaks;
            let alpha = level + peak * (1.0 - level);
            pixel[..3].copy_from_slice(color);
            pixel[3] = (alpha * 255.0).round() as u8;
        }
    }
    rgba
}

/// The color at `along`, from 0 to 1.
fn blend(colors: &[[u8; 3]], along: f32) -> [u8; 3] {
    let (Some(first), Some(last)) = (colors.first(), colors.last()) else {
        return [0; 3];
    };
    let at = along.clamp(0.0, 1.0) * (colors.len() - 1) as f32;
    let i = at as usize;
    let (a, b) = (
        colors.get(i).unwrap_or(first),
        colors.get(i + 1).unwrap_or(last),
    );
    let mix = |c: usize| {
        let (a, b) = (f32::from(a[c]), f32::from(b[c]));
        (a + (b - a) * (at - i as f32)).round() as u8
    };
    [mix(0), mix(1), mix(2)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alphas(rgba: &[u8], width: usize, x: usize) -> Vec<u8> {
        let column = rgba.chunks_exact(4).skip(x).step_by(width);
        column.map(|p| p[3]).collect()
    }

    #[test]
    fn a_bar_is_as_high_as_it_says() {
        let ink = Ink {
            colors: vec![[10, 20, 30]],
            peaks: 0.4,
            levels: 1.0,
        };
        // Full with half of it loud, silence, and what hasn't been read yet.
        let columns = [[1.0, 0.5], [0.0, 0.0], [-1.0, -1.0], [0.55, 0.0]];
        let picture = paint(&columns, 8, 0.5, &ink);
        assert_eq!(picture.len(), 4 * 8 * 4);
        assert!(picture.chunks_exact(4).all(|p| p[..3] == [10, 20, 30]));
        let faint = 102;
        let full = [faint, faint, 255, 255, 255, 255, faint, faint];
        assert_eq!(alphas(&picture, 4, 0), full);
        // Half a pixel above the middle and half a pixel below it.
        let line = [0, 0, 0, 153, 153, 0, 0, 0];
        for x in [1, 2] {
            let seen = alphas(&picture, 4, x);
            let near = seen.iter().zip(&line).all(|(a, b)| a.abs_diff(*b) <= 26);
            assert!(near && seen[3] == seen[4], "{seen:?}");
        }
        // An edge between two pixels is soft: 2.2 pixels up.
        let soft = alphas(&picture, 4, 3);
        assert_eq!((soft[0], soft[1], soft[2]), (0, 20, faint));
        // The same from the top and from the bottom.
        for x in 0..4 {
            let column = alphas(&picture, 4, x);
            assert!(column.iter().eq(column.iter().rev()), "{column:?}");
        }
    }

    #[test]
    fn an_odd_number_of_rows() {
        let ink = Ink {
            colors: vec![[255; 3]],
            peaks: 1.0,
            levels: 1.0,
        };
        let picture = paint(&[[1.0, 1.0], [0.0, 0.0]], 5, 0.5, &ink);
        assert_eq!(alphas(&picture, 2, 0), [255; 5]);
        assert_eq!(alphas(&picture, 2, 1), [0, 0, 255, 0, 0]);
        assert!(paint(&[], 5, 0.5, &ink).is_empty() && paint(&[[1.0; 2]], 0, 0.5, &ink).is_empty());
    }

    #[test]
    fn colors_go_from_left_to_right() {
        let colors = [[0, 0, 0], [200, 100, 50], [100, 100, 100]];
        assert_eq!(blend(&colors, 0.0), [0, 0, 0]);
        assert_eq!(blend(&colors, 0.25), [100, 50, 25]);
        assert_eq!(blend(&colors, 0.5), [200, 100, 50]);
        assert_eq!(blend(&colors, 1.0), [100, 100, 100]);
        assert_eq!(blend(&colors, 1.5), [100, 100, 100], "past the end");
        assert_eq!(blend(&[[7, 8, 9]], 0.7), [7, 8, 9]);
        assert_eq!(blend(&[], 0.5), [0; 3]);
    }

    #[test]
    #[ignore = "a measurement"]
    fn a_strip_takes() {
        let columns: Vec<[f32; 2]> = (0..3840).map(|i| [(i % 100) as f32 / 100.0, 0.3]).collect();
        let ink = Ink {
            colors: (0..=255).map(|i| [i; 3]).collect(),
            peaks: 0.45,
            levels: 1.0,
        };
        let start = std::time::Instant::now();
        std::hint::black_box(paint(&columns, 128, 1.0, &ink));
        println!("a strip: {:?}", start.elapsed());
    }
}
