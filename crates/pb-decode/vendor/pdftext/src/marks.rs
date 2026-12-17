//! What a page paints, as a list a renderer can draw: filled and stroked paths with their curves and
//! colours, and images with where they sit. Text is left out: [`crate::PageContent`] has it as letters,
//! and drawing glyphs needs the font programs, which this crate does not read.
//!
//! Everything is in page user space (points, origin bottom left), with the current transformation
//! matrix already applied, so a renderer only has to map the page box onto its pixels.

use crate::geometry::{Matrix, Point};

/// A colour, converted to RGB the simple way (no colour management).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colour {
    /// Red, 0 to 1.
    pub r: f32,
    /// Green, 0 to 1.
    pub g: f32,
    /// Blue, 0 to 1.
    pub b: f32,
}

impl Colour {
    /// Black, every colour's starting value.
    pub const BLACK: Self = Self { r: 0.0, g: 0.0, b: 0.0 };

    /// A grey level.
    pub fn grey(level: f32) -> Self {
        let v = level.clamp(0.0, 1.0);
        Self { r: v, g: v, b: v }
    }

    /// From RGB components.
    pub fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self { r: r.clamp(0.0, 1.0), g: g.clamp(0.0, 1.0), b: b.clamp(0.0, 1.0) }
    }

    /// From CMYK components, naively.
    pub fn cmyk(c: f32, m: f32, y: f32, k: f32) -> Self {
        let k = k.clamp(0.0, 1.0);
        Self::rgb((1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k))
    }

    /// From one, three or four components (grey, RGB, CMYK); anything else is black.
    pub fn from_components(values: &[f32]) -> Self {
        match values {
            [v] => Self::grey(*v),
            [r, g, b] => Self::rgb(*r, *g, *b),
            [c, m, y, k] => Self::cmyk(*c, *m, *y, *k),
            _ => Self::BLACK,
        }
    }

    /// Perceived brightness, 0 (black) to 1 (white).
    pub fn luminance(&self) -> f32 {
        0.299 * self.r + 0.587 * self.g + 0.114 * self.b
    }
}

/// One piece of a path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathSegment {
    /// Starts a new subpath.
    MoveTo(Point),
    /// A straight line from the current point.
    LineTo(Point),
    /// A cubic Bézier curve: two control points, then the end.
    CurveTo(Point, Point, Point),
    /// Closes the subpath back to its start.
    Close,
}

/// How a path is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// Filled; `even_odd` picks the even-odd rule over non-zero winding.
    Fill {
        /// The even-odd rule (`f*`, `B*`, `b*`).
        even_odd: bool,
    },
    /// Stroked.
    Stroke,
    /// Filled, then stroked.
    FillStroke {
        /// The even-odd rule for the fill.
        even_odd: bool,
    },
}

/// A painted path.
#[derive(Debug, Clone, PartialEq)]
pub struct PathMark {
    /// The path, in page space.
    pub segments: Vec<PathSegment>,
    /// Fill, stroke or both.
    pub paint: Paint,
    /// The fill colour.
    pub fill: Colour,
    /// The stroke colour.
    pub stroke: Colour,
    /// The stroke width in page space (the line width scaled by the matrix).
    pub line_width: f64,
}

/// How an image's samples are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageEncoding {
    /// Plain samples, every general filter already undone.
    Raw,
    /// A JPEG file (`DCTDecode`).
    Jpeg,
    /// A JPEG 2000 codestream (`JPXDecode`).
    Jpeg2000,
    /// CCITT Group 3 or 4 fax (`CCITTFaxDecode`); its parameters are in [`Image::decode_parms`].
    Ccitt,
    /// JBIG2 (`JBIG2Decode`).
    Jbig2,
}

/// An image's colour space.
#[derive(Debug, Clone, PartialEq)]
pub enum ColourSpace {
    /// One component.
    Grey,
    /// Three components.
    Rgb,
    /// Four components.
    Cmyk,
    /// One index per sample into a palette of RGB colours.
    Indexed(Vec<Colour>),
    /// Something else, with this many components.
    Other(usize),
}

impl ColourSpace {
    /// Components per sample.
    pub fn components(&self) -> usize {
        match self {
            Self::Grey | Self::Indexed(_) => 1,
            Self::Rgb => 3,
            Self::Cmyk => 4,
            Self::Other(n) => *n,
        }
    }
}

/// An image's samples and how to read them.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    /// Width in samples.
    pub width: u32,
    /// Height in samples.
    pub height: u32,
    /// Bits per component (1, 2, 4, 8 or 16).
    pub bits_per_component: u32,
    /// The colour space; for an image mask, [`ColourSpace::Grey`].
    pub colour_space: ColourSpace,
    /// A stencil: 1-bit samples painted in [`Image::mask_colour`] where they are 0 (or 1 when
    /// [`Image::decode`] is `[1 0]`).
    pub is_mask: bool,
    /// The fill colour an image mask is painted in.
    pub mask_colour: Colour,
    /// The `/Decode` array, if there was one.
    pub decode: Option<Vec<f64>>,
    /// How [`Image::data`] is encoded.
    pub encoding: ImageEncoding,
    /// The image codec's parameters (CCITT's `/K`, `/Columns`, `/BlackIs1` …).
    pub decode_parms: Option<crate::object::Dictionary>,
    /// The samples (for [`ImageEncoding::Raw`]) or the encoded image.
    pub data: Vec<u8>,
}

/// A drawn image.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageMark {
    /// Maps the unit square onto the page: `(0, 0)` is the image's bottom-left corner and `(1, 1)` its
    /// top right. The image's first row is its top.
    pub matrix: Matrix,
    /// The image.
    pub image: Image,
}

/// One thing the page paints.
#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    /// A path.
    Path(PathMark),
    /// An image.
    Image(ImageMark),
}
