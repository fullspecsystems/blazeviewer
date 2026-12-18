//! Linux AppImage renderer. This module and its form callback shim call PDFium.
//! PDFium requires serialization even across unrelated documents. Take the gate
//! only for its calls, never while waiting for I/O, parsing metadata or between
//! redraws of a cached vector picture.
use super::{objects, ColorTransform, Geometry, PageIndex, PdfDoc, PdfError, RawInfo, Rect};
use std::ffi::{c_char, c_int, c_ulong, c_void};
use std::sync::{Arc, Mutex, MutexGuard, Once};
use zeroize::Zeroizing;

type Handle = *mut c_void;
const FPDF_BITMAP_BGRA: c_int = 4;
const FPDF_ANNOT: c_int = 0x01;
const FPDF_REVERSE_BYTE_ORDER: c_int = 0x10;

#[link(name = "pdfium")]
unsafe extern "C" {
    fn FPDF_InitLibrary();
    fn FPDF_LoadMemDocument64(bytes: *const u8, len: usize, password: *const c_char) -> Handle;
    fn FPDF_GetLastError() -> c_ulong;
    fn FPDF_GetPageCount(doc: Handle) -> c_int;
    fn FPDF_CloseDocument(doc: Handle);
    fn FPDF_LoadPage(doc: Handle, index: c_int) -> Handle;
    fn FPDF_GetPageWidthF(page: Handle) -> f32;
    fn FPDF_GetPageHeightF(page: Handle) -> f32;
    fn FPDF_ClosePage(page: Handle);
    fn FPDFBitmap_CreateEx(
        w: c_int,
        h: c_int,
        format: c_int,
        pixels: *mut u8,
        stride: c_int,
    ) -> Handle;
    fn FPDFBitmap_Destroy(bitmap: Handle);
    fn blaze_pdf_draw_widgets(
        doc: Handle,
        page: Handle,
        index: c_int,
        bitmap: Handle,
        x: c_int,
        y: c_int,
        width: c_int,
        height: c_int,
    );
    fn FPDF_RenderPageBitmapWithMatrix(
        bitmap: Handle,
        page: Handle,
        matrix: *const [f32; 6],
        clip: *const [f32; 4],
        flags: c_int,
    );
}

fn gate() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    static INIT: Once = Once::new();
    let lock = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: initialized once, under the process-wide gate, for the process lifetime.
    INIT.call_once(|| unsafe { FPDF_InitLibrary() });
    lock
}

pub(super) struct Native {
    doc: Handle,
    bytes: Arc<Vec<u8>>,
    count: u32,
}

impl Drop for Native {
    fn drop(&mut self) {
        let _lock = gate();
        // SAFETY: uniquely owned, with the original memory still alive.
        unsafe { FPDF_CloseDocument(self.doc) };
    }
}

struct Page {
    handle: Handle,
    _lock: MutexGuard<'static, ()>,
}
impl Drop for Page {
    fn drop(&mut self) {
        // SAFETY: the guard is held until the page is closed.
        unsafe { FPDF_ClosePage(self.handle) };
    }
}

impl Native {
    fn load(&self, index: u32) -> Result<Page, PdfError> {
        if index >= self.count {
            return Err(PdfError::Corrupt);
        }
        let lock = gate();
        // SAFETY: live document and a checked zero-based index.
        let page = unsafe { FPDF_LoadPage(self.doc, index as c_int) };
        if page.is_null() {
            return Err(PdfError::Corrupt);
        }
        Ok(Page {
            handle: page,
            _lock: lock,
        })
    }
}

impl PdfDoc for Native {
    fn open(bytes: Arc<Vec<u8>>, password: Option<&str>) -> Result<Self, PdfError> {
        let mut pw = Zeroizing::new(Vec::new());
        if let Some(password) = password {
            if password.contains('\0') {
                return Err(PdfError::Locked);
            }
            pw.reserve_exact(password.len() + 1);
            pw.extend_from_slice(password.as_bytes());
            pw.push(0);
        }
        let password = if pw.is_empty() {
            std::ptr::null()
        } else {
            pw.as_ptr().cast()
        };
        let _lock = gate();
        // SAFETY: password is null or terminated. The immutable buffer is retained
        // until after FPDF_CloseDocument. Error codes are read before unlocking.
        unsafe {
            let doc = FPDF_LoadMemDocument64(bytes.as_ptr(), bytes.len(), password);
            if doc.is_null() {
                return Err(match FPDF_GetLastError() {
                    4 => PdfError::Locked,
                    5 => PdfError::Encryption,
                    _ => PdfError::Corrupt,
                });
            }
            let count = FPDF_GetPageCount(doc).max(0) as u32;
            Ok(Self { doc, bytes, count })
        }
    }
    fn count(&self) -> u32 {
        self.count
    }
    fn page_index(&self, password: Option<&str>) -> PageIndex {
        objects::page_index(&self.bytes, password)
    }
    fn info(&self, password: Option<&str>) -> RawInfo {
        objects::info(&self.bytes, password)
    }
    fn page(&self, index: u32) -> Result<Geometry, PdfError> {
        let page = self.load(index)?;
        // SAFETY: live page under the gate. PDFium already applied CropBox and Rotate.
        let (w, h) = unsafe {
            (
                FPDF_GetPageWidthF(page.handle),
                FPDF_GetPageHeightF(page.handle),
            )
        };
        Geometry::new([0., 0., w.into(), h.into()], 0)
    }
    fn draw(
        &self,
        index: u32,
        geometry: Geometry,
        src: Rect,
        (w, h): (u32, u32),
    ) -> Result<(Vec<u8>, ColorTransform), PdfError> {
        let (sx, sy) = (w as f64 / src.w, h as f64 / src.h);
        let matrix = [sx, 0., 0., sy, -src.x * sx, -src.y * sy].map(|v| v as f32);
        if !matrix.iter().all(|n| n.is_finite()) || matrix[0] <= 0. || matrix[3] <= 0. {
            return Err(PdfError::Corrupt);
        }
        let clip = [0., 0., w as f32, h as f32];
        let mut pixels = vec![255; w as usize * h as usize * 4];
        let page = self.load(index)?;
        // SAFETY: fit_size and render_region cap the bitmap. The writable BGRA
        // buffer has exactly h rows of 4*w bytes and outlives the bitmap. FS_MATRIX
        // and FS_RECTF are consecutive floats. Reverse byte order writes RGBA.
        unsafe {
            let bitmap = FPDFBitmap_CreateEx(
                w as i32,
                h as i32,
                FPDF_BITMAP_BGRA,
                pixels.as_mut_ptr(),
                (4 * w) as i32,
            );
            if bitmap.is_null() {
                return Err(PdfError::Corrupt);
            }
            FPDF_RenderPageBitmapWithMatrix(
                bitmap,
                page.handle,
                &matrix,
                &clip,
                FPDF_ANNOT | FPDF_REVERSE_BYTE_ORDER,
            );
            // FPDF_ANNOT omits widgets. FFLDraw takes an integer destination
            // for the whole page, including the part outside a zoomed tile.
            let (pw, ph) = geometry.size();
            let (width, height) = ((pw * sx).round(), (ph * sy).round());
            if width <= i32::MAX as f64 && height <= i32::MAX as f64 {
                blaze_pdf_draw_widgets(
                    self.doc,
                    page.handle,
                    index as i32,
                    bitmap,
                    matrix[4].round() as i32,
                    matrix[5].round() as i32,
                    width as i32,
                    height as i32,
                );
            }
            FPDFBitmap_Destroy(bitmap);
        }
        Ok((pixels, ColorTransform::srgb()))
    }
}
