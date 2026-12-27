//! Synthetic exact retrieval. No model, media, network or application dependencies.
use std::{hint::black_box, time::Instant};

type Vector = [f32; 512];
const N: usize = 1_000_000;
const KEEP: usize = 50;

// All rows have the same length and every product and sum is exact in f32.
// The dot product thus gives the same ordering as cosine similarity.
fn dot(a: &Vector, b: &Vector) -> i32 {
    let mut sums = [0.0; 16];
    for (x, y) in a.chunks_exact(16).zip(b.chunks_exact(16)) {
        for i in 0..16 {
            sums[i] += x[i] * y[i];
        }
    }
    sums.into_iter().sum::<f32>() as i32
}

// Higher score first. The lower row ID wins ties.
fn top(rows: &[Vector], query: &Vector, step: usize) -> [(i32, usize); KEEP] {
    let mut best = [(i32::MAX, usize::MAX); KEEP];
    for i in (0..rows.len()).step_by(step) {
        let key = (-dot(&rows[i], query), i);
        if key < best[KEEP - 1] {
            let where_to = best.partition_point(|&existing| existing < key);
            best.copy_within(where_to..KEEP - 1, where_to + 1);
            best[where_to] = key;
        }
    }
    best
}

fn correctness(rows: &[Vector], step: usize) {
    let query = &rows[73 * step];
    let mut reference: Vec<_> = (0..rows.len())
        .step_by(step)
        .map(|i| {
            let score = rows[i].iter().zip(query).map(|(x, y)| x * y).sum::<f32>();
            (-(score as i32), i)
        })
        .collect();
    reference.sort_unstable();
    assert_eq!(&top(rows, query, step)[..], &reference[..KEEP]);
}

fn measure(rows: &[Vector], step: usize) {
    let count = rows.len() / step;
    let mut samples = Vec::new();
    for j in 0..105 {
        let target = ((j * 997 + 59) % count) * step;
        let query = rows[target];
        let start = Instant::now();
        let hits = black_box(top(black_box(rows), black_box(&query), step));
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(hits[0], (-512, target));
        if j >= 5 {
            samples.push(ms);
        }
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "{} rows, stride {}, {} candidates, n=100, ms p50/p95/p99 {:.3} {:.3} {:.3}",
        rows.len(),
        step,
        count,
        samples[49],
        samples[94],
        samples[98]
    );
}

fn main() {
    let mut seed = 7u64;
    let mut rows = Vec::<Vector>::with_capacity(N);
    for _ in 0..N {
        let mut row = [0.0; 512];
        for x in &mut row {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            *x = if seed >> 63 == 0 { -1.0 } else { 1.0 };
        }
        rows.push(row);
    }
    for step in [1, 100] {
        correctness(&rows[..100_000], step);
    }
    for n in [100_000, N] {
        for step in [1, 100] {
            measure(&rows[..n], step);
        }
    }
}
