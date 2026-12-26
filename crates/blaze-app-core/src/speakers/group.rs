//! **Whose voice is it?** Groups voice prints that belong together, without knowing how many people there are.
//!
//! The method of pyannote's community-1: prints that are close are put together one pair at a time (centroid
//! linkage), which leaves too many groups, and then VBx (Landini, Diez, Burget and others at Brno University of
//! Technology) takes away those that explain nothing. Written anew from the published method, with
//! settings that were measured in task #307.

/// How far apart two groups may be and still be put together, as the distance of unit vectors.
const CLOSE: f32 = 0.6;
/// VBx: how much each print counts, and how reluctant it is to keep a voice. With 0.1 for the first one, short
/// recordings often had too few voices, and with 0.2 long ones sometimes had one too many.
const FA: f64 = 0.15;
const FB: f64 = 0.8;
const ROUNDS: usize = 20;
/// What a voice must explain to stay.
const LEAST: f64 = 1e-7;

/// What's known about voice prints in general: how they differ between people, and how one person's do.
#[derive(Debug, Clone)]
pub struct Plda {
    pub mean1: Vec<f64>,
    /// From the print's size to the smaller one, row by row.
    pub lda: Vec<f64>,
    pub mean2: Vec<f64>,
    pub mu: Vec<f64>,
    pub tr: Vec<f64>,
    pub psi: Vec<f64>,
}

impl Plda {
    /// A print as VBx wants it: the directions that tell people apart, each as wide as it's worth.
    fn project(&self, print: &[f32]) -> Vec<f64> {
        let (long, short) = (self.mean1.len(), self.mean2.len());
        let mut x: Vec<f64> = (print.iter().zip(&self.mean1))
            .map(|(p, m)| f64::from(*p) - m)
            .collect();
        to_length(&mut x, (long as f64).sqrt());
        let mut y = vec![0.0; short];
        for (x, row) in x.iter().zip(self.lda.chunks_exact(short)) {
            for (y, l) in y.iter_mut().zip(row) {
                *y += x * l;
            }
        }
        for (y, m) in y.iter_mut().zip(&self.mean2) {
            *y -= m;
        }
        to_length(&mut y, (short as f64).sqrt());
        for (y, m) in y.iter_mut().zip(&self.mu) {
            *y -= m;
        }
        let rows = self.tr.chunks_exact(short).zip(&self.psi);
        rows.map(|(row, psi)| dot(row, &y) * psi.sqrt()).collect()
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn to_length(x: &mut [f64], length: f64) {
    let now = dot(x, x).sqrt();
    if now > 0.0 {
        x.iter_mut().for_each(|x| *x *= length / now);
    }
}

fn unit(print: &[f32]) -> Vec<f32> {
    let length = print.iter().map(|x| x * x).sum::<f32>().sqrt();
    let by = if length > 0.0 { 1.0 / length } else { 0.0 };
    print.iter().map(|x| x * by).collect()
}

/// The voices in these prints, each as the direction in which its prints lie on average. At least one, unless there
/// are no prints.
pub fn voices(prints: &[&[f32]], plda: &Plda) -> Vec<Vec<f32>> {
    if prints.is_empty() {
        return Vec::new();
    }
    let units: Vec<Vec<f32>> = prints.iter().map(|p| unit(p)).collect();
    let first = close_ones(&units);
    let projected: Vec<Vec<f64>> = prints.iter().map(|p| plda.project(p)).collect();
    let shares = vbx(&projected, &plda.psi, &first);
    let found = shares.first().map_or(0, Vec::len);
    let mean = |voice: usize| {
        let mut sum = vec![0.0f64; prints[0].len()];
        for (print, share) in prints.iter().zip(&shares) {
            for (s, p) in sum.iter_mut().zip(print.iter()) {
                *s += share[voice] * f64::from(*p);
            }
        }
        unit(&sum.iter().map(|s| *s as f32).collect::<Vec<_>>())
    };
    (0..found).map(mean).collect()
}

/// Puts the two closest groups together until none are close. Returns each print's group, from 0 without gaps.
fn close_ones(units: &[Vec<f32>]) -> Vec<usize> {
    let n = units.len();
    // The squared distances, each pair once: row `a` has those to all before it.
    let at = |a: usize, b: usize| {
        if a > b {
            a * (a - 1) / 2 + b
        } else {
            b * (b - 1) / 2 + a
        }
    };
    let mut far = Vec::with_capacity(n * n.saturating_sub(1) / 2);
    for a in 1..n {
        for b in 0..a {
            let same: f32 = units[a].iter().zip(&units[b]).map(|(x, y)| x * y).sum();
            far.push((2.0 - 2.0 * same).max(0.0));
        }
    }
    let mut group: Vec<usize> = (0..n).collect();
    let mut size = vec![1.0f32; n];
    let mut alive: Vec<usize> = (0..n).collect();
    // For each the closest one before it.
    let mut near: Vec<(f32, usize)> = vec![(f32::INFINITY, 0); n];
    let look = |a: usize, alive: &[usize], far: &[f32]| {
        let before = alive.iter().take_while(|&&b| b < a);
        before.fold((f32::INFINITY, 0), |best, &b| {
            let d = far[at(a, b)];
            if d < best.0 {
                (d, b)
            } else {
                best
            }
        })
    };
    for &a in &alive {
        near[a] = look(a, &alive, &far);
    }
    while alive.len() > 1 {
        let Some(&a) = alive[1..]
            .iter()
            .min_by(|&&a, &&b| near[a].0.total_cmp(&near[b].0))
        else {
            break;
        };
        let (d, b) = near[a];
        if d > CLOSE * CLOSE {
            break;
        }
        // `a` goes into `b`.
        let (na, nb) = (size[a], size[b]);
        let both = na + nb;
        alive.retain(|&x| x != a);
        for &x in alive.iter().filter(|&&x| x != b) {
            let to = (na * far[at(x, a)] + nb * far[at(x, b)]) / both - na * nb * d / (both * both);
            far[at(x, b)] = to.max(0.0);
        }
        size[b] = both;
        group.iter_mut().filter(|g| **g == a).for_each(|g| *g = b);
        near[b] = look(b, &alive, &far);
        for i in 0..alive.len() {
            let x = alive[i];
            if x > b {
                let d = far[at(x, b)];
                if d < near[x].0 {
                    near[x] = (d, b);
                } else if near[x].1 == a || near[x].1 == b {
                    near[x] = look(x, &alive, &far);
                }
            } else if near[x].1 == a {
                near[x] = look(x, &alive, &far);
            }
        }
    }
    let mut names: Vec<usize> = Vec::new();
    let name = |g: usize| {
        names.iter().position(|&n| n == g).unwrap_or_else(|| {
            names.push(g);
            names.len() - 1
        })
    };
    group.into_iter().map(name).collect()
}

/// For each print, how much it belongs to each voice that's left.
fn vbx(prints: &[Vec<f64>], psi: &[f64], first: &[usize]) -> Vec<Vec<f64>> {
    let mut count = first.iter().max().map_or(1, |m| m + 1);
    // Sure of the first guess, but not quite.
    let rest = (-7.0f64).exp();
    let sum = 1.0 + rest * (count - 1) as f64;
    let start = |&g: &usize| {
        (0..count)
            .map(|v| if v == g { 1.0 / sum } else { rest / sum })
            .collect()
    };
    let mut shares: Vec<Vec<f64>> = first.iter().map(start).collect();
    let mut weight = vec![1.0 / count as f64; count];
    // The same for every voice, so it only counts for when to stop.
    let own: Vec<f64> = prints
        .iter()
        .map(|p| {
            -0.5 * p
                .iter()
                .zip(psi)
                .map(|(x, s)| x * x / s.max(1e-12) + std::f64::consts::TAU.ln())
                .sum::<f64>()
        })
        .collect();
    let size = psi.len();
    let ratio = FA / FB;
    let mut before = f64::NEG_INFINITY;
    for _ in 0..ROUNDS {
        // Each voice's place, and how far that's to be trusted.
        let mut place = vec![vec![0.0; size]; count];
        let mut much = vec![0.0; count];
        for (p, share) in prints.iter().zip(&shares) {
            for (v, &s) in share.iter().enumerate().filter(|(_, s)| **s > 1e-12) {
                much[v] += s;
                place[v].iter_mut().zip(p).for_each(|(a, x)| *a += s * x);
            }
        }
        let mut gain = 0.0;
        let mut offset = vec![0.0; count];
        for v in 0..count {
            for (a, s) in place[v].iter_mut().zip(psi) {
                let inverse = 1.0 / (1.0 + ratio * much[v] * s);
                *a *= ratio * inverse;
                offset[v] -= 0.5 * (inverse + *a * *a) * s;
                gain += inverse.ln() - inverse - *a * *a + 1.0;
            }
        }
        let mut fits = 0.0;
        let logs: Vec<f64> = weight.iter().map(|w| w.max(1e-8).ln()).collect();
        for ((p, share), own) in prints.iter().zip(&mut shares).zip(&own) {
            for (v, s) in share.iter_mut().enumerate() {
                *s = FA * (dot(p, &place[v]) + offset[v] + own) + logs[v];
            }
            let most = share.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            share.iter_mut().for_each(|s| *s = (*s - most).exp());
            let sum: f64 = share.iter().sum();
            share.iter_mut().for_each(|s| *s /= sum);
            fits += most + sum.ln();
        }
        for (v, w) in weight.iter_mut().enumerate() {
            *w = shares.iter().map(|s| s[v]).sum::<f64>() / prints.len() as f64;
        }
        let now = fits + FB * 0.5 * gain;
        let done = (now - before).abs() < 1e-4;
        before = now;
        // The ones that explain nothing any more only cost time.
        let stays: Vec<bool> = weight.iter().map(|w| *w > LEAST).collect();
        if stays.contains(&false) && stays.contains(&true) {
            let keep = |x: &mut Vec<f64>| {
                let mut i = 0;
                x.retain(|_| {
                    i += 1;
                    stays[i - 1]
                });
            };
            shares.iter_mut().for_each(keep);
            keep(&mut weight);
            count = weight.len();
        }
        if done {
            break;
        }
    }
    shares
}

/// Which voice each of these prints is. They were heard in the same few seconds, so no two are the same one.
pub fn whose(prints: &[&[f32]], voices: &[Vec<f32>]) -> Vec<Option<usize>> {
    let score = |print: &[f32]| -> Vec<f32> {
        let print = unit(print);
        voices
            .iter()
            .map(|v| v.iter().zip(&print).map(|(a, b)| a * b).sum())
            .collect()
    };
    let scores: Vec<Vec<f32>> = prints.iter().map(|p| score(p)).collect();
    let mut best = (f32::NEG_INFINITY, vec![None; prints.len()]);
    let mut now = vec![None; prints.len()];
    let without = prints.len().saturating_sub(voices.len());
    try_all(&scores, 0, without, 0.0, &mut now, &mut best);
    best.1
}

/// `without`: how many have to do without a voice, when there are more prints than voices.
fn try_all(
    scores: &[Vec<f32>],
    i: usize,
    without: usize,
    sum: f32,
    now: &mut Vec<Option<usize>>,
    best: &mut (f32, Vec<Option<usize>>),
) {
    let Some(row) = scores.get(i) else {
        if sum > best.0 {
            *best = (sum, now.clone());
        }
        return;
    };
    // With so few prints, one of a print's own first few is always as good as any other.
    let mut order: Vec<usize> = (0..row.len())
        .filter(|v| !now[..i].contains(&Some(*v)))
        .collect();
    order.sort_by(|&a, &b| row[b].total_cmp(&row[a]));
    for &v in order.iter().take(scores.len()) {
        now[i] = Some(v);
        try_all(scores, i + 1, without, sum + row[v], now, best);
    }
    if without > 0 {
        now[i] = None;
        try_all(scores, i + 1, without - 1, sum, now, best);
    }
    now[i] = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Always the same numbers, from -1 to 1.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        }
    }

    const SIZE: usize = 24;

    /// It knows nothing about directions, but how much one voice varies here: a third of what lies between two.
    fn plda() -> Plda {
        let one = |i: usize| f64::from(u8::from(i / SIZE == i % SIZE));
        Plda {
            mean1: vec![0.0; SIZE],
            lda: (0..SIZE * SIZE).map(one).collect(),
            mean2: vec![0.0; SIZE],
            mu: vec![0.0; SIZE],
            tr: (0..SIZE * SIZE).map(|i| 3.0 * one(i)).collect(),
            psi: vec![9.0; SIZE],
        }
    }

    /// Prints of so many people, by turns, each with its noise.
    fn prints(people: usize, count: usize, noise: f32) -> Vec<Vec<f32>> {
        let mut dice = Dice(7);
        let mut faces: Vec<Vec<f32>> = Vec::new();
        for _ in 0..people {
            faces.push(unit(&(0..SIZE).map(|_| dice.roll()).collect::<Vec<_>>()));
        }
        let print = |i: usize| {
            let face = faces[i % people].iter();
            face.map(|x| 3.0 * (x + noise * dice.roll())).collect()
        };
        (0..count).map(print).collect()
    }

    #[test]
    fn it_finds_out_how_many_there_are() {
        for people in [1, 2, 3, 6] {
            let all = prints(people, 240, 0.12);
            let all: Vec<&[f32]> = all.iter().map(|p| &p[..]).collect();
            let voices = voices(&all, &plda());
            assert_eq!(voices.len(), people);
            let whose = |p: &[f32]| super::whose(&[p], &voices)[0].unwrap();
            let first: Vec<usize> = all[..people].iter().map(|p| whose(p)).collect();
            for (i, p) in all.iter().enumerate() {
                assert_eq!(whose(p), first[i % people], "{people}: {i}");
            }
        }
        assert!(voices(&[], &plda()).is_empty());
        assert_eq!(
            voices(&[&[0.0; SIZE]], &plda()).len(),
            1,
            "silence is no reason to fail"
        );
    }

    /// The quick way against looking at every pair each time.
    #[test]
    fn the_closest_are_put_together_first() {
        for (people, noise) in [(3, 0.12), (5, 0.16), (9, 0.2)] {
            let units: Vec<Vec<f32>> = prints(people, 90, noise).iter().map(|p| unit(p)).collect();
            let mut groups: Vec<Vec<usize>> = (0..units.len()).map(|i| vec![i]).collect();
            let middle = |g: &Vec<usize>| -> Vec<f64> {
                let sum = |k: usize| g.iter().map(|&i| f64::from(units[i][k])).sum::<f64>();
                (0..SIZE).map(|k| sum(k) / g.len() as f64).collect()
            };
            loop {
                let middles: Vec<Vec<f64>> = groups.iter().map(middle).collect();
                let mut best = (f64::INFINITY, 0, 0);
                for a in 0..groups.len() {
                    for b in 0..a {
                        let pairs = middles[a].iter().zip(&middles[b]);
                        let far: f64 = pairs.map(|(x, y)| (x - y) * (x - y)).sum();
                        if far < best.0 {
                            best = (far, a, b);
                        }
                    }
                }
                if best.0.sqrt() > f64::from(CLOSE) {
                    break;
                }
                let gone = groups.remove(best.1);
                groups[best.2].extend(gone);
            }
            let quick = close_ones(&units);
            assert_eq!(quick.iter().max().unwrap() + 1, groups.len());
            assert!(groups.len() > 1 && groups.len() < 90, "{}", groups.len());
            for group in &groups {
                assert!(group.iter().all(|&i| quick[i] == quick[group[0]]));
            }
        }
    }

    #[test]
    fn nobody_is_two_people_at_once() {
        let voices = vec![vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0]];
        // Both are most like the first, and one of them more so.
        let (a, b): (&[f32], &[f32]) = (&[1.0, 0.2, 0.0], &[1.0, 0.1, 0.0]);
        assert_eq!(whose(&[a, b], &voices), [Some(1), Some(0)]);
        assert_eq!(whose(&[a], &voices), [Some(0)]);
        // Three where two are known: the worst one is left over.
        let c: &[f32] = &[0.0, 0.1, 1.0];
        assert_eq!(whose(&[c, a, b], &voices), [None, Some(1), Some(0)]);
        assert_eq!(whose(&[], &voices), []);
    }
}
