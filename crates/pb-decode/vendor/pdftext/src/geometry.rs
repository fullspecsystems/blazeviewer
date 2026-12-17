//! Points, rectangles and the PDF affine matrix.

/// A point in user space.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    /// Horizontal, rightwards.
    pub x: f64,
    /// Vertical, upwards.
    pub y: f64,
}

impl Point {
    /// A point.
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    /// Straight-line distance.
    pub fn distance(self, other: Self) -> f64 {
        ((self.x - other.x).powi(2) + (self.y - other.y).powi(2)).sqrt()
    }

    /// Manhattan distance.
    pub fn manhattan(self, other: Self) -> f64 {
        (self.x - other.x).abs() + (self.y - other.y).abs()
    }
}

/// An axis-aligned rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// Left edge.
    pub left: f64,
    /// Bottom edge.
    pub bottom: f64,
    /// Right edge.
    pub right: f64,
    /// Top edge.
    pub top: f64,
}

impl Rect {
    /// A rectangle from its edges.
    pub const fn new(left: f64, bottom: f64, right: f64, top: f64) -> Self {
        Self { left, bottom, right, top }
    }

    /// Width.
    pub fn width(&self) -> f64 {
        self.right - self.left
    }

    /// Height.
    pub fn height(&self) -> f64 {
        self.top - self.bottom
    }

    /// The smallest rectangle holding every point.
    pub fn bounding(points: &[Point]) -> Option<Self> {
        let first = points.first()?;
        Some(points.iter().fold(Self::new(first.x, first.y, first.x, first.y), |r, p| {
            Self::new(r.left.min(p.x), r.bottom.min(p.y), r.right.max(p.x), r.top.max(p.y))
        }))
    }

    /// The smallest rectangle holding both.
    pub fn union(&self, other: &Self) -> Self {
        Self::new(self.left.min(other.left), self.bottom.min(other.bottom), self.right.max(other.right), self.top.max(other.top))
    }
}

/// `[a b c d e f]`: maps `(x, y)` to `(a·x + c·y + e, b·x + d·y + f)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix(pub [f64; 6]);

impl Matrix {
    /// The identity.
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// A translation.
    pub const fn translate(x: f64, y: f64) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, x, y])
    }

    /// `self` then `other`, as PDF composes them (row vectors: `self × other`).
    pub fn multiply(&self, other: &Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [a2, b2, c2, d2, e2, f2] = other.0;
        Self([a * a2 + b * c2, a * b2 + b * d2, c * a2 + d * c2, c * b2 + d * d2, e * a2 + f * c2 + e2, e * b2 + f * d2 + f2])
    }

    /// Transforms a point.
    pub fn apply(&self, p: Point) -> Point {
        let [a, b, c, d, e, f] = self.0;
        Point::new(a * p.x + c * p.y + e, b * p.x + d * p.y + f)
    }

    /// How much the matrix stretches its vertical axis.
    pub fn vertical_scale(&self) -> f64 {
        (self.0[2].powi(2) + self.0[3].powi(2)).sqrt()
    }
}
