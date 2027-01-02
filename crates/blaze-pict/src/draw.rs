//! Shapes as rows of spans: what QuickDraw's lines, rectangles, ovals, arcs and polygons cover, a row at a time.
//!
//! Everything here is in the picture's own whole coordinates, where a pixel is the square below and to the right of its point.
//! Nothing is smoothed, as nothing was. Every loop goes over rows or columns that can show (`seen`) and no further, so a
//! shape's own size, which a file may give as anything, never decides how long this takes.

use crate::canvas::Rect;

/// Takes a span: its row, its first column and the one after its last. `None` stops the drawing.
pub(crate) type Sink<'a> = &'a mut dyn FnMut(i32, i32, i32) -> Option<()>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Rect,
    Oval,
    /// A rectangle with corners from an oval of this width and height.
    Round(i32, i32),
}

/// How far an oval's edge is from the side of the box around it, in a row. `w` and `h` are the oval's size and `row` is how
/// far down the row's middle is.
fn inset(w: f64, h: f64, row: f64) -> f64 {
    let t = ((row - h / 2.0) / (h / 2.0)).clamp(-1.0, 1.0);
    w / 2.0 * (1.0 - (1.0 - t * t).sqrt())
}

/// The one span a shape has in a row: the pixels whose middles are in it.
pub(crate) fn span(shape: Shape, r: &Rect, y: i32) -> Option<(i32, i32)> {
    if r.is_empty() || y < r.top || y >= r.bottom {
        return None;
    }
    let (w, h) = (r.width() as f64, r.height() as f64);
    let row = (y - r.top) as f64 + 0.5;
    let edge = match shape {
        Shape::Rect => 0.0,
        Shape::Oval => inset(w, h, row),
        Shape::Round(ow, oh) => {
            let (ow, oh) = ((ow.max(0) as f64).min(w), (oh.max(0) as f64).min(h));
            match (row < oh / 2.0, h - row < oh / 2.0) {
                (true, _) => inset(ow, oh, row),
                (_, true) => inset(ow, oh, h - row),
                _ => 0.0,
            }
        }
    };
    let cut = (edge - 0.5).ceil().max(0.0) as i32;
    let (from, to) = (r.left.saturating_add(cut), r.right.saturating_sub(cut));
    (to > from).then_some((from, to))
}

/// The rows of `r` that can show.
fn rows(r: &Rect, seen: &Rect) -> std::ops::Range<i32> {
    r.top.max(seen.top)..r.bottom.min(seen.bottom)
}

pub(crate) fn fill(shape: Shape, r: &Rect, seen: &Rect, sink: Sink) -> Option<()> {
    if r.is_empty() {
        return Some(());
    }
    for y in rows(r, seen) {
        if let Some((from, to)) = span(shape, r, y) {
            sink(y, from, to)?;
        }
    }
    Some(())
}

/// The outline of a shape, drawn inwards from its edge by a pen of this width and height.
pub(crate) fn frame(
    shape: Shape,
    r: &Rect,
    pen: (i32, i32),
    seen: &Rect,
    sink: Sink,
) -> Option<()> {
    let inner = Rect {
        top: r.top.saturating_add(pen.1),
        left: r.left.saturating_add(pen.0),
        bottom: r.bottom.saturating_sub(pen.1),
        right: r.right.saturating_sub(pen.0),
    };
    let inner_shape = match shape {
        Shape::Round(ow, oh) => {
            Shape::Round(ow.saturating_sub(2 * pen.0), oh.saturating_sub(2 * pen.1))
        }
        other => other,
    };
    if r.is_empty() {
        return Some(());
    }
    for y in rows(r, seen) {
        let Some((from, to)) = span(shape, r, y) else {
            continue;
        };
        match span(inner_shape, &inner, y) {
            Some((hole, after)) => {
                let (hole, after) = (hole.clamp(from, to), after.clamp(from, to));
                if hole > from {
                    sink(y, from, hole)?;
                }
                if to > after {
                    sink(y, after, to)?;
                }
            }
            None => sink(y, from, to)?,
        }
    }
    Some(())
}

/// A piece of an oval, like a piece of a pie: from `start` degrees, where nought is straight up and the numbers go clockwise,
/// for `sweep` degrees. Angles are the oval's own: 45 points at the corner of the box around it. With a pen it's only the
/// curved edge.
pub(crate) fn wedge(
    r: &Rect,
    (start, sweep): (i32, i32),
    pen: Option<(i32, i32)>,
    seen: &Rect,
    sink: Sink,
) -> Option<()> {
    let (from, length) = match sweep < 0 {
        true => (
            (start + sweep).rem_euclid(360) as f64,
            f64::from(-sweep).min(360.0),
        ),
        false => (start.rem_euclid(360) as f64, f64::from(sweep).min(360.0)),
    };
    if length <= 0.0 {
        return Some(());
    }
    let inner = pen.map(|pen| Rect {
        top: r.top.saturating_add(pen.1),
        left: r.left.saturating_add(pen.0),
        bottom: r.bottom.saturating_sub(pen.1),
        right: r.right.saturating_sub(pen.0),
    });
    let (w, h) = (r.width() as f64, r.height() as f64);
    let (cx, cy) = (r.left as f64 + w / 2.0, r.top as f64 + h / 2.0);
    for y in rows(r, seen) {
        let Some((a, b)) = span(Shape::Oval, r, y) else {
            continue;
        };
        let hole = inner.as_ref().and_then(|inner| span(Shape::Oval, inner, y));
        let mut run: Option<i32> = None;
        for x in a.max(seen.left)..b.min(seen.right) {
            let (nx, ny) = (
                (x as f64 + 0.5 - cx) / (w / 2.0),
                (y as f64 + 0.5 - cy) / (h / 2.0),
            );
            let angle = nx.atan2(-ny).to_degrees().rem_euclid(360.0);
            let within = (angle - from).rem_euclid(360.0) <= length || length >= 360.0;
            let in_hole = hole.is_some_and(|(c, d)| x >= c && x < d);
            match (within && !in_hole, run) {
                (true, None) => run = Some(x),
                (false, Some(began)) => {
                    sink(y, began, x)?;
                    run = None;
                }
                _ => {}
            }
        }
        if let Some(began) = run {
            sink(y, began, b.min(seen.right))?;
        }
    }
    Some(())
}

/// What a pen of this size covers when it's dragged from one point to another. The pen hangs below and to the right of its
/// point, so a line is as thick as the pen and its end is the pen's whole rectangle.
pub(crate) fn line(
    from: (i32, i32),
    to: (i32, i32),
    pen: (i32, i32),
    seen: &Rect,
    sink: Sink,
) -> Option<()> {
    let (pw, ph) = pen;
    if pw <= 0 || ph <= 0 || seen.is_empty() {
        return Some(());
    }
    let ((x0, y0), (x1, y1)) = (from, to);
    let (dx, dy) = (i64::from(x1) - i64::from(x0), i64::from(y1) - i64::from(y0));
    // The rows the point itself goes through, as far as they can show: each reaches `ph` rows down.
    let first = y0.min(y1).max(seen.top.saturating_sub(ph - 1));
    let last = y0.max(y1).min(seen.bottom - 1);
    if last < first {
        return Some(());
    }
    // For each of them, the first and the last column the point is at.
    let mut reach = vec![(i32::MAX, i32::MIN); (last - first + 1) as usize];
    if dy.abs() >= dx.abs() {
        for y in first..=last {
            let x = match dy {
                0 => x0,
                _ => {
                    x0 + ((i64::from(y) - i64::from(y0)) as f64 * dx as f64 / dy as f64).round()
                        as i32
                }
            };
            reach[(y - first) as usize] = (x, x);
        }
    } else {
        // Flatter than steep: several columns to a row. Only the columns that can show.
        let left = x0.min(x1).max(seen.left.saturating_sub(pw - 1));
        let right = x0.max(x1).min(seen.right - 1);
        for x in left..=right {
            let y =
                y0 + ((i64::from(x) - i64::from(x0)) as f64 * dy as f64 / dx as f64).round() as i32;
            if let Some(at) = usize::try_from(y - first)
                .ok()
                .and_then(|i| reach.get_mut(i))
            {
                *at = (at.0.min(x), at.1.max(x));
            }
        }
    }
    // A row shows what the point covered in it and in the `ph - 1` rows above it. The line goes one way, so that's from the
    // least to the most of the two rows at the ends of those.
    for y in first.max(seen.top)..=last.saturating_add(ph - 1).min(seen.bottom - 1) {
        let top = (y.saturating_sub(ph - 1)).max(first);
        let bottom = y.min(last);
        if bottom < top {
            continue;
        }
        let (a, b) = (
            reach[(top - first) as usize],
            reach[(bottom - first) as usize],
        );
        let (least, most) = (a.0.min(b.0), a.1.max(b.1));
        if most >= least {
            sink(y, least, most.saturating_add(pw))?;
        }
    }
    Some(())
}

/// What a polygon hands over, row by row.
pub(crate) enum Piece {
    /// A row is gone through, and this is what finding its spans costs: each side in the row, and the sorting of where
    /// they cross it. A file can put thousands of sides into every row while next to nothing of them shows.
    Row(u64),
    /// A span: its row, its first column and the one after its last.
    Span(i32, i32, i32),
}

/// The inside of a polygon, by the rule that a point is inside when a line from it crosses the outline an odd number of
/// times. The outline closes itself. `None` from the sink stops the drawing.
pub(crate) fn polygon(
    points: &[(i32, i32)],
    seen: &Rect,
    sink: &mut dyn FnMut(Piece) -> Option<()>,
) -> Option<()> {
    if points.len() < 3 {
        return Some(());
    }
    // Every side that isn't level, from its upper end down: the rows it's in, where it starts and how it leans.
    let mut sides: Vec<(i32, i32, f64, f64)> = Vec::with_capacity(points.len());
    for (i, &(x0, y0)) in points.iter().enumerate() {
        let (x1, y1) = points[(i + 1) % points.len()];
        if y0 == y1 {
            continue;
        }
        let ((xa, ya), (xb, yb)) = match y0 < y1 {
            true => ((x0, y0), (x1, y1)),
            false => ((x1, y1), (x0, y0)),
        };
        let lean = (f64::from(xb) - f64::from(xa)) / (f64::from(yb) - f64::from(ya));
        sides.push((ya, yb, f64::from(xa), lean));
    }
    sides.sort_unstable_by_key(|side| side.0);
    let Some(top) = sides.first().map(|side| side.0) else {
        return Some(());
    };
    let bottom = sides.iter().map(|side| side.1).max().unwrap_or(top);
    let (mut next, mut live, mut crossings) = (0, Vec::<usize>::new(), Vec::<f64>::new());
    for y in top.max(seen.top)..bottom.min(seen.bottom) {
        while next < sides.len() && sides[next].0 <= y {
            live.push(next);
            next += 1;
        }
        live.retain(|&side| sides[side].1 > y);
        // Sorting `n` crossings takes about `n` times the digits of `n`.
        let n = live.len() as u64;
        sink(Piece::Row(
            n * (1 + u64::from(u64::BITS - n.leading_zeros())),
        ))?;
        crossings.clear();
        let middle = f64::from(y) + 0.5;
        crossings.extend(live.iter().map(|&side| {
            let (ya, _, xa, lean) = sides[side];
            xa + (middle - f64::from(ya)) * lean
        }));
        crossings.sort_unstable_by(f64::total_cmp);
        // Every pair is handed over, also one beside what can show: whoever takes them counts them.
        for pair in crossings.chunks_exact(2) {
            sink(Piece::Span(
                y,
                (pair[0] - 0.5).ceil() as i32,
                (pair[1] - 0.5).ceil() as i32,
            ))?;
        }
    }
    Some(())
}
