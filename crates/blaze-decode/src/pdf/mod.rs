//! PDF pages as still vector pictures. Indices are zero-based until the native API.
//! All file access belongs to the source. A document stays on its opening thread.
use crate::{ColorTransform, DecodeError, DecodedImage, FitBox, MAX_REGION_PIXELS};
use std::sync::Arc;

#[cfg(target_os = "macos")]
mod cg;
#[cfg(target_os = "macos")]
use cg::Native;
#[cfg(all(target_os = "linux", feature = "linux-pdf"))]
mod pdfium;
#[cfg(all(target_os = "linux", feature = "linux-pdf"))]
use pdfium::Native;
#[cfg(any(
    windows,
    all(target_os = "linux", feature = "linux-pdf"),
    feature = "fuzz-internals"
))]
mod objects;
#[cfg(windows)]
mod winrt;
#[cfg(windows)]
use winrt::Native;

mod info;
use info::RawInfo;
pub use info::{Labels, PageIndex};
#[cfg(test)]
mod tests;
pub mod text;
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
pub mod text_helper;

/// Everything the object reader does with one file (`fuzz/fuzz_targets/pdf_objects.rs`).
#[cfg(feature = "fuzz-internals")]
pub fn fuzz_objects(data: &[u8]) {
    for password in [None, Some("blaze")] {
        objects::info(data, password);
        objects::page_index(data, password);
        let _ = objects::decrypt(data, password);
    }
}

pub const AVAILABLE: bool = cfg!(any(
    windows,
    target_os = "macos",
    all(target_os = "linux", feature = "linux-pdf")
));

/// The resolution of a page drawn with no fit box: what Export, Copy, text recognition and 1:1
/// use. A page has no pixels of its own, only points (72 per inch), and at 72 dpi small print is
/// a smudge. 150 dpi reads clearly down to 5 pt; Letter is 1275 × 1650.
const PAGE_DPI: f64 = 150.;

pub fn is_pdf(name: &str) -> bool {
    AVAILABLE
        && name
            .get(name.len().saturating_sub(4)..)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(".pdf"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PdfError {
    NotPdf,
    Locked,
    /// Encryption nobody here can read, with or without a password (a certificate's, say).
    Encryption,
    Corrupt,
    Unsupported,
}

impl std::fmt::Display for PdfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotPdf => "This file isn't a PDF.",
            Self::Locked => "This PDF needs a password.",
            Self::Encryption => "This PDF uses encryption that Blaze can't read.",
            Self::Corrupt => "This PDF couldn't be read.",
            Self::Unsupported => "PDFs aren't supported here.",
        })
    }
}

impl From<PdfError> for DecodeError {
    fn from(e: PdfError) -> Self {
        match e {
            PdfError::Locked => Self::NothingToShow(e.to_string()),
            PdfError::Unsupported => Self::Unsupported,
            _ => Self::Corrupt(e.to_string()),
        }
    }
}

trait PdfDoc: Sized {
    fn open(bytes: Arc<Vec<u8>>, password: Option<&str>) -> Result<Self, PdfError>;
    fn count(&self) -> u32;
    /// The copy it had to be decrypted into, where the system couldn't read the original.
    fn decrypted(&self) -> Option<Arc<Vec<u8>>> {
        None
    }
    /// Labels and facts are read from the original. `password` is the one it was opened with:
    /// a document doesn't keep it.
    fn page_index(&self, _password: Option<&str>) -> PageIndex {
        PageIndex::default()
    }
    fn info(&self, _password: Option<&str>) -> RawInfo {
        RawInfo::default()
    }
    fn page(&self, index: u32) -> Result<Geometry, PdfError>;
    fn draw(
        &self,
        index: u32,
        geometry: Geometry,
        src: Rect,
        out: (u32, u32),
    ) -> Result<(Vec<u8>, ColorTransform), PdfError>;
}

#[cfg(not(any(
    windows,
    target_os = "macos",
    all(target_os = "linux", feature = "linux-pdf")
)))]
enum Native {}
#[cfg(not(any(
    windows,
    target_os = "macos",
    all(target_os = "linux", feature = "linux-pdf")
)))]
impl PdfDoc for Native {
    fn open(_: Arc<Vec<u8>>, _: Option<&str>) -> Result<Self, PdfError> {
        Err(PdfError::Unsupported)
    }
    fn count(&self) -> u32 {
        match *self {}
    }
    fn page(&self, _: u32) -> Result<Geometry, PdfError> {
        match *self {}
    }
    fn draw(
        &self,
        _: u32,
        _: Geometry,
        _: Rect,
        _: (u32, u32),
    ) -> Result<(Vec<u8>, ColorTransform), PdfError> {
        match *self {}
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[derive(Clone, Copy)]
struct Geometry {
    crop: Rect,
    rotation: i32,
}

impl Geometry {
    #[cfg(any(
        target_os = "macos",
        windows,
        all(target_os = "linux", feature = "linux-pdf"),
        test
    ))]
    fn new([x, y, w, h]: [f64; 4], rotation: i32) -> Result<Self, PdfError> {
        if ![x, y, w, h].iter().all(|n| n.is_finite() && n.abs() <= 1e9)
            || w < 0.001
            || h < 0.001
            || rotation % 90 != 0
        {
            return Err(PdfError::Corrupt);
        }
        Ok(Self {
            crop: Rect { x, y, w, h },
            rotation: rotation.rem_euclid(360),
        })
    }
    fn size(self) -> (f64, f64) {
        if self.rotation % 180 == 0 {
            (self.crop.w, self.crop.h)
        } else {
            (self.crop.h, self.crop.w)
        }
    }
    // Top-left origin, in upright page points, independent of the rounded fit bitmap.
    fn region(self, uv: [f32; 4]) -> Rect {
        let (w, h) = self.size();
        let [x, y, r, b] = uv.map(f64::from);
        Rect {
            x: w * x,
            y: h * y,
            w: w * (r - x),
            h: h * (b - y),
        }
    }
    #[cfg(target_os = "macos")]
    fn transform(self, src: Rect, (w, h): (u32, u32)) -> [f64; 6] {
        // PDF and Quartz are both y-up. Rotate clockwise about the crop's lower
        // left, translate into the positive quadrant, then select the viewport.
        let c = self.crop;
        let [a, b, cx, d, tx, ty] = match self.rotation {
            90 => [0., -1., 1., 0., -c.y, c.x + c.w],
            180 => [-1., 0., 0., -1., c.x + c.w, c.y + c.h],
            270 => [0., 1., -1., 0., c.y + c.h, -c.x],
            _ => [1., 0., 0., 1., -c.x, -c.y],
        };
        let (sx, sy) = (w as f64 / src.w, h as f64 / src.h);
        [
            a * sx,
            b * sy,
            cx * sx,
            d * sy,
            (tx - src.x) * sx,
            (ty - self.size().1 + src.y + src.h) * sy,
        ]
    }
}

/// Pixels for a page `w` × `h` points: inside `fit`, or at [`PAGE_DPI`] without one.
fn fit_size((w, h): (f64, f64), fit: Option<FitBox>) -> Result<(u32, u32), PdfError> {
    if !(w > 0. && h > 0. && w.is_finite() && h.is_finite()) {
        return Err(PdfError::Corrupt);
    }
    let scale = fit.map_or(PAGE_DPI / 72., |f| {
        (f.max_width as f64 / w).min(f.max_height as f64 / h)
    });
    if scale <= 0. {
        return Err(PdfError::Corrupt);
    }
    let limit = (MAX_REGION_PIXELS as f64 / (w * h))
        .sqrt()
        .min(16384. / w.max(h));
    let side = |n: f64| {
        if scale > limit {
            (n * limit).floor().max(1.) as u32
        } else {
            (n * scale).round().max(1.) as u32
        }
    };
    let (x, y) = (side(w), side(h));
    Ok((x, y.min((MAX_REGION_PIXELS / x as u64) as u32)))
}

/// An open PDF. Sharing its immutable encoded bytes is cheap, even for a scanned book.
pub struct Document(Native);
impl Document {
    pub fn open(bytes: Arc<Vec<u8>>, password: Option<&str>) -> Result<Self, PdfError> {
        if !AVAILABLE {
            return Err(PdfError::Unsupported);
        }
        if !bytes[..bytes.len().min(1024)]
            .windows(5)
            .any(|s| s == b"%PDF-")
        {
            return Err(PdfError::NotPdf);
        }
        let doc = Native::open(bytes, password)?;
        if doc.count() == 0 {
            return Err(PdfError::Corrupt);
        }
        Ok(Self(doc))
    }
    pub fn page_count(&self) -> u32 {
        self.0.count()
    }
    /// A decrypted copy of the bytes, when one had to be made to open them (AES-256 on Windows).
    /// It opens with no password and at no further cost, so a deck of pages draws from it.
    pub fn decrypted(&self) -> Option<Arc<Vec<u8>>> {
        self.0.decrypted()
    }
    pub fn decode(&self, index: u32, fit: Option<FitBox>) -> Result<DecodedImage, DecodeError> {
        let g = self.0.page(index)?;
        let out = fit_size(g.size(), fit)?;
        let mut img = render(&self.0, index, g, [0., 0., 1., 1.], out)?;
        (img.orig_width, img.orig_height) = fit_size(g.size(), None)?;
        Ok(img)
    }
    pub(super) fn region(
        &self,
        index: u32,
        uv: [f32; 4],
        out: (u32, u32),
    ) -> Result<DecodedImage, DecodeError> {
        render(&self.0, index, self.0.page(index)?, uv, out)
    }
}

fn render(
    doc: &impl PdfDoc,
    index: u32,
    g: Geometry,
    uv: [f32; 4],
    out: (u32, u32),
) -> Result<DecodedImage, DecodeError> {
    let (pixels, color) = doc.draw(index, g, g.region(uv), out)?;
    let mut img = crate::common::finalize(pixels, out.0, out.1, None, "PDF", None, false)?;
    img.color = color;
    img.pages = Some(doc.count());
    Ok(img)
}

pub(crate) fn decode(bytes: &[u8], fit: Option<FitBox>) -> Result<DecodedImage, DecodeError> {
    Document::open(Arc::new(bytes.to_vec()), None)?.decode(0, fit)
}

pub fn paper_size(w: f64, h: f64) -> String {
    let landscape = w > h;
    let (s, l) = (w.min(h), w.max(h));
    for (name, a, b, inches) in [
        ("Letter", 8.5, 11., true),
        ("Legal", 8.5, 14., true),
        ("Tabloid", 11., 17., true),
        ("A3", 297., 420., false),
        ("A4", 210., 297., false),
        ("A5", 148., 210., false),
        ("B5", 176., 250., false),
    ] {
        let unit = if inches { 72. } else { 72. / 25.4 };
        if (s - a * unit).abs() <= 2. && (l - b * unit).abs() <= 2. {
            let (x, y) = if landscape { (b, a) } else { (a, b) };
            return format!(
                "{name}, {x} × {y} {}{}",
                if inches { "in" } else { "mm" },
                if landscape { ", landscape" } else { "" }
            );
        }
    }
    let inches = |n: f64| (n * 100. / 72.).round() / 100.;
    format!(
        "{} × {} in ({:.0} × {:.0} mm)",
        inches(w),
        inches(h),
        w * 25.4 / 72.,
        h * 25.4 / 72.
    )
}
