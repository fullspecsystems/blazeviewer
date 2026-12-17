//! Letters into words and lines.
//!
//! Words use the nearest-neighbour method of PdfPig's `NearestNeighbourWordExtractor`: each letter's
//! baseline end is joined to the nearest baseline start within a fifth of the larger glyph, and the
//! connected groups are words. It copes with kerning, justified text and letters drawn out of order,
//! which simple gap rules do not.

use crate::geometry::{Point, Rect};
use crate::page::{Letter, Orientation};

/// A word: letters that belong together, in the order they were joined.
#[derive(Debug, Clone)]
pub struct Word {
    /// The letters' text, joined.
    pub text: String,
    /// The word's box: from the baseline up to the tallest glyph.
    pub bbox: Rect,
    /// The orientation every letter shares, else [`Orientation::Other`].
    pub orientation: Orientation,
    /// The letters.
    pub letters: Vec<Letter>,
}

/// A line of words, left to right.
#[derive(Debug, Clone)]
pub struct Line {
    /// The words joined by single spaces.
    pub text: String,
    /// The line's box.
    pub bbox: Rect,
    /// The words.
    pub words: Vec<Word>,
}

/// Groups letters into words.
pub fn words(letters: &[Letter]) -> Vec<Word> {
    let mut buckets: [Vec<&Letter>; 5] = Default::default();
    for letter in letters {
        let slot = match letter.orientation {
            Orientation::Horizontal => 0,
            Orientation::Rotate270 => 1,
            Orientation::Rotate180 => 2,
            Orientation::Rotate90 => 3,
            Orientation::Other => 4,
        };
        buckets[slot].push(letter);
    }
    let mut out = Vec::new();
    for (slot, bucket) in buckets.iter().enumerate() {
        if bucket.is_empty() {
            continue;
        }
        let measure: fn(Point, Point) -> f64 = if slot == 4 { Point::distance } else { Point::manhattan };
        for group in nearest_neighbour_groups(bucket, measure) {
            let letters: Vec<Letter> = group.iter().map(|i| bucket[*i].clone()).collect();
            out.push(make_word(letters));
        }
    }
    out
}

fn is_blank(text: &str) -> bool {
    text.chars().all(char::is_whitespace)
}

fn max_distance(a: &Letter, b: &Letter) -> f64 {
    let d = a.bbox.width().abs().max(b.bbox.width().abs()).max(a.width.abs()).max(b.width.abs()).max(a.point_size).max(b.point_size) * 0.2;
    if a.orientation == Orientation::Other || b.orientation == Orientation::Other { 2.0 * d } else { d }
}

fn nearest_neighbour_groups(letters: &[&Letter], measure: fn(Point, Point) -> f64) -> Vec<Vec<usize>> {
    let tree = KdTree::build(letters.iter().map(|l| l.start).collect());
    let mut edges = vec![usize::MAX; letters.len()];
    for (i, pivot) in letters.iter().enumerate() {
        if is_blank(&pivot.text) {
            continue;
        }
        if let Some((j, distance)) = tree.nearest(i, pivot.end, measure)
            && !is_blank(&letters[j].text)
            && distance < max_distance(pivot, letters[j])
        {
            edges[i] = j;
        }
    }
    group_indexes(&edges)
}

fn group_indexes(edges: &[usize]) -> Vec<Vec<usize>> {
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); edges.len()];
    for (i, &j) in edges.iter().enumerate() {
        if j != usize::MAX {
            adjacency[i].push(j);
            adjacency[j].push(i);
        }
    }
    let mut done = vec![false; edges.len()];
    let mut groups = Vec::new();
    for start in 0..edges.len() {
        if done[start] {
            continue;
        }
        let mut group = Vec::new();
        let mut stack = vec![start];
        done[start] = true;
        while let Some(u) = stack.pop() {
            group.push(u);
            for &v in &adjacency[u] {
                if !done[v] {
                    done[v] = true;
                    stack.push(v);
                }
            }
        }
        groups.push(group);
    }
    groups
}

fn make_word(letters: Vec<Letter>) -> Word {
    let first = letters[0].orientation;
    let orientation = if letters.iter().all(|l| l.orientation == first) { first } else { Orientation::Other };
    let text: String = letters.iter().map(|l| l.text.as_str()).collect();
    let bbox = match orientation {
        Orientation::Horizontal => {
            let mut r = Rect::new(f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for l in &letters {
                r.left = r.left.min(l.start.x);
                r.bottom = r.bottom.min(l.start.y);
                r.right = r.right.max(l.start.x + l.width.max(l.bbox.width()));
                r.top = r.top.max(l.bbox.top);
            }
            r
        }
        _ => letters.iter().skip(1).fold(letters[0].bbox, |r, l| r.union(&l.bbox)),
    };
    Word { text, bbox, orientation, letters }
}

/// Groups words into lines by baseline, top to bottom, each left to right.
pub fn lines(words: Vec<Word>) -> Vec<Line> {
    if words.is_empty() {
        return Vec::new();
    }
    let mut heights: Vec<f64> = words.iter().map(|w| w.bbox.height()).filter(|h| *h > 0.0).collect();
    heights.sort_by(f64::total_cmp);
    let median = heights.get(heights.len() / 2).copied().unwrap_or(8.0);
    let tolerance = (median * 0.6).max(1.5);

    let mut ordered = words;
    ordered.sort_by(|a, b| b.bbox.bottom.total_cmp(&a.bbox.bottom).then(a.bbox.left.total_cmp(&b.bbox.left)));
    let mut groups: Vec<(f64, Vec<Word>)> = Vec::new();
    for word in ordered {
        match groups.iter_mut().find(|(baseline, _)| (baseline - word.bbox.bottom).abs() <= tolerance) {
            Some((_, list)) => list.push(word),
            None => groups.push((word.bbox.bottom, vec![word])),
        }
    }
    groups.sort_by(|a, b| b.0.total_cmp(&a.0));
    groups
        .into_iter()
        .map(|(_, mut list)| {
            list.sort_by(|a, b| a.bbox.left.total_cmp(&b.bbox.left));
            let text = list.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            let bbox = list.iter().skip(1).fold(list[0].bbox, |r, w| r.union(&w.bbox));
            Line { text, bbox, words: list }
        })
        .collect()
}

/// A 2-d tree over letters' baseline starts, built and searched the way PdfPig's is.
struct KdTree {
    nodes: Vec<Node>,
    points: Vec<Point>,
    root: Option<usize>,
}

struct Node {
    /// The letter at this node.
    element: usize,
    depth: usize,
    left: Option<usize>,
    right: Option<usize>,
    leaf: bool,
}

impl KdTree {
    fn build(points: Vec<Point>) -> Self {
        let mut tree = Self { nodes: Vec::with_capacity(points.len()), points, root: None };
        let mut order: Vec<usize> = (0..tree.points.len()).collect();
        tree.root = tree.build_node(&mut order, 0);
        tree
    }

    fn build_node(&mut self, slice: &mut [usize], depth: usize) -> Option<usize> {
        match slice.len() {
            0 => return None,
            1 => return Some(self.push(Node { element: slice[0], depth, left: None, right: None, leaf: true })),
            _ => {}
        }
        let points = &self.points;
        if depth.is_multiple_of(2) {
            slice.sort_by(|a, b| points[*a].x.total_cmp(&points[*b].x));
        } else {
            slice.sort_by(|a, b| points[*a].y.total_cmp(&points[*b].y));
        }
        if slice.len() == 2 {
            let left = self.push(Node { element: slice[0], depth: depth + 1, left: None, right: None, leaf: true });
            return Some(self.push(Node { element: slice[1], depth, left: Some(left), right: None, leaf: false }));
        }
        let median = slice.len() / 2;
        let element = slice[median];
        let (low, rest) = slice.split_at_mut(median);
        let left = self.build_node(low, depth + 1);
        let right = self.build_node(&mut rest[1..], depth + 1);
        Some(self.push(Node { element, depth, left, right, leaf: false }))
    }

    fn push(&mut self, node: Node) -> usize {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    /// The nearest element to `point`, never the pivot itself at a leaf (PdfPig's rule).
    fn nearest(&self, pivot: usize, point: Point, measure: fn(Point, Point) -> f64) -> Option<(usize, f64)> {
        self.search(self.root?, pivot, point, measure)
    }

    fn search(&self, index: usize, pivot: usize, point: Point, measure: fn(Point, Point) -> f64) -> Option<(usize, f64)> {
        let node = &self.nodes[index];
        let value = self.points[node.element];
        if node.leaf {
            if node.element == pivot {
                return None;
            }
            return Some((node.element, measure(value, point)));
        }
        let mut best = (node.element, measure(value, point));
        let axis_x = node.depth.is_multiple_of(2);
        let (coordinate, split) = if axis_x { (point.x, value.x) } else { (point.y, value.y) };
        let mut found: Option<(usize, f64)>;
        if coordinate < split {
            found = node.left.and_then(|l| self.search(l, pivot, point, measure));
            if let Some((e, d)) = found
                && d <= best.1
                && e != pivot
            {
                best = (e, d);
            }
            if let Some(r) = node.right
                && coordinate + best.1 >= split
            {
                found = self.search(r, pivot, point, measure);
            }
        } else {
            found = node.right.and_then(|r| self.search(r, pivot, point, measure));
            if let Some((e, d)) = found
                && d <= best.1
                && e != pivot
            {
                best = (e, d);
            }
            if let Some(l) = node.left
                && coordinate - best.1 <= split
            {
                found = self.search(l, pivot, point, measure);
            }
        }
        if let Some((e, d)) = found
            && d <= best.1
            && e != pivot
        {
            best = (e, d);
        }
        Some(best)
    }
}
