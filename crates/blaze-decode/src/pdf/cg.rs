//! Core Graphics implementation. The provider holds a strong reference to the bytes until
//! Quartz releases them. All page and dictionary references are borrowed from the document.
use super::*;
use std::ffi::{c_char, c_void, CString};

type Ref = *const c_void;
#[repr(C)]
struct Transform([f64; 6]);

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGDataProviderCreateWithData(
        info: *mut c_void,
        data: Ref,
        len: usize,
        release: extern "C" fn(*mut c_void, Ref, usize),
    ) -> Ref;
    fn CGDataProviderRelease(p: Ref);
    fn CGPDFDocumentCreateWithProvider(p: Ref) -> Ref;
    fn CGPDFDocumentRelease(doc: Ref);
    fn CGPDFDocumentIsUnlocked(doc: Ref) -> bool;
    fn CGPDFDocumentUnlockWithPassword(doc: Ref, password: *const c_char) -> bool;
    fn CGPDFDocumentGetNumberOfPages(doc: Ref) -> usize;
    fn CGPDFDocumentGetPage(doc: Ref, n: usize) -> Ref;
    fn CGPDFPageGetBoxRect(page: Ref, kind: i32) -> Rect;
    fn CGPDFPageGetRotationAngle(page: Ref) -> i32;
    fn CGContextConcatCTM(ctx: *mut c_void, m: Transform);
    fn CGContextDrawPDFPage(ctx: *mut c_void, page: Ref);
    fn blaze_pdf_annotations_open(
        bytes: Ref,
        length: usize,
        owner: *mut c_void,
        release: extern "C" fn(*mut c_void),
        password: *const c_char,
    ) -> Ref;
    fn blaze_pdf_annotations_draw(doc: Ref, index: usize, ctx: *mut c_void) -> bool;
}

pub(super) struct Native {
    doc: Ref,
    count: u32,
    password_required: bool,
    bytes: Arc<Vec<u8>>,
    annotations: std::cell::OnceCell<Ref>,
}

impl Drop for Native {
    fn drop(&mut self) {
        if let Some(&doc) = self.annotations.get() {
            if !doc.is_null() {
                unsafe { CFRelease(doc) }
            }
        }
        unsafe { CGPDFDocumentRelease(self.doc) }
    }
}

extern "C" fn release_bytes(info: *mut c_void, _: Ref, _: usize) {
    // Exactly the Arc::into_raw reference handed to the provider below.
    unsafe {
        drop(Arc::from_raw(info.cast::<Vec<u8>>()));
    }
}

impl Native {
    fn annotations(&self, password: *const c_char) -> Ref {
        extern "C" fn release(owner: *mut c_void) {
            // Balance the clone handed to the NSData deallocator.
            unsafe { drop(Arc::from_raw(owner.cast::<Vec<u8>>())) }
        }
        *self.annotations.get_or_init(|| unsafe {
            blaze_pdf_annotations_open(
                self.bytes.as_ptr().cast(),
                self.bytes.len(),
                Arc::into_raw(Arc::clone(&self.bytes)).cast_mut().cast(),
                release,
                password,
            )
        })
    }

    fn page_ref(&self, i: u32) -> Result<Ref, PdfError> {
        if i >= self.count {
            return Err(PdfError::Corrupt);
        }
        let page = unsafe { CGPDFDocumentGetPage(self.doc, i as usize + 1) };
        if page.is_null() {
            Err(PdfError::Corrupt)
        } else {
            Ok(page)
        }
    }
}
impl PdfDoc for Native {
    fn open(bytes: Arc<Vec<u8>>, password: Option<&str>) -> Result<Self, PdfError> {
        let (ptr, len) = (bytes.as_ptr().cast(), bytes.len());
        let info = Arc::into_raw(Arc::clone(&bytes)).cast_mut().cast();
        unsafe {
            let p = CGDataProviderCreateWithData(info, ptr, len, release_bytes);
            if p.is_null() {
                release_bytes(info, ptr, len);
                return Err(PdfError::Corrupt);
            }
            let doc = CGPDFDocumentCreateWithProvider(p);
            CGDataProviderRelease(p);
            if doc.is_null() {
                return Err(PdfError::Corrupt);
            }
            let mut native = Self {
                doc,
                count: 0,
                password_required: false,
                bytes,
                annotations: Default::default(),
            };
            if !CGPDFDocumentIsUnlocked(doc) && !CGPDFDocumentUnlockWithPassword(doc, c"".as_ptr())
            {
                native.password_required = true;
                let pw = CString::new(password.ok_or(PdfError::Locked)?)
                    .map_err(|_| PdfError::Locked)?;
                let ok = CGPDFDocumentUnlockWithPassword(doc, pw.as_ptr());
                // Unlock a form while the password is available. Never retain a copy for zoom.
                if ok
                    && !Dict(CGPDFDocumentGetCatalog(doc))
                        .dict(c"AcroForm")
                        .0
                        .is_null()
                {
                    native.annotations(pw.as_ptr());
                }
                let mut buf = pw.into_bytes_with_nul();
                for b in &mut buf {
                    std::ptr::write_volatile(b, 0);
                }
                if !ok {
                    return Err(PdfError::Locked);
                }
            }
            native.count = CGPDFDocumentGetNumberOfPages(doc)
                .try_into()
                .map_err(|_| PdfError::Corrupt)?;
            Ok(native)
        }
    }
    // The document stays unlocked, so neither needs the password again.
    fn page_index(&self, _: Option<&str>) -> PageIndex {
        PageIndex {
            labels: self.read_labels(),
            fields: None, // Core Graphics reads these on demand.
        }
    }
    fn info(&self, _: Option<&str>) -> RawInfo {
        self.read_info()
    }
    fn count(&self) -> u32 {
        self.count
    }
    fn page(&self, index: u32) -> Result<Geometry, PdfError> {
        let page = self.page_ref(index)?;
        unsafe {
            let media = CGPDFPageGetBoxRect(page, 0);
            let crop = CGPDFPageGetBoxRect(page, 1);
            let (x, y) = (media.x.max(crop.x), media.y.max(crop.y));
            let w = (media.x + media.w).min(crop.x + crop.w) - x;
            let h = (media.y + media.h).min(crop.y + crop.h) - y;
            Geometry::new([x, y, w, h], CGPDFPageGetRotationAngle(page))
        }
    }
    fn draw(
        &self,
        index: u32,
        g: Geometry,
        src: Rect,
        out: (u32, u32),
    ) -> Result<(Vec<u8>, ColorTransform), PdfError> {
        let page = self.page_ref(index)?;
        let transform = Transform(g.transform(src, out));
        let annots = Dict(unsafe { CGPDFPageGetDictionary(page) }).array(c"Annots");
        // Skip link-only pages such as tables of contents. Reuse one PDFKit document
        // for all zoom tiles on a worker. The ordinary page stays on Core Graphics.
        let appearances = (0..annots.len().min(4096)).any(|i| {
            annots
                .dict(i)
                .is_some_and(|a| !a.dict(c"AP").0.is_null() || a.name(c"Subtype") == b"Widget")
        });
        let pixels = unsafe {
            crate::imageio::draw_p3(out.0 as usize, out.1 as usize, 255, |ctx| {
                CGContextConcatCTM(ctx, transform);
                if appearances {
                    let doc = self.annotations(std::ptr::null());
                    if !doc.is_null() && blaze_pdf_annotations_draw(doc, index as usize, ctx) {
                        return;
                    }
                }
                CGContextDrawPDFPage(ctx, page);
            })
        }
        .ok_or(PdfError::Corrupt)?;
        Ok((pixels, ColorTransform::from_cicp(12, 13, 0, true)))
    }
}

// Dictionary and array entries are unretained and confined to this module.
// Missing optional nodes become empty, including on malformed trees.
use std::ffi::CStr;
type Key = &'static CStr;
#[repr(C)]
struct Range {
    location: isize,
    length: isize,
}
extern "C" {
    fn CGPDFDocumentGetInfo(doc: Ref) -> Ref;
    fn CGPDFDocumentGetCatalog(doc: Ref) -> Ref;
    fn CGPDFDocumentGetVersion(doc: Ref, major: *mut i32, minor: *mut i32);
    fn CGPDFDocumentIsEncrypted(doc: Ref) -> bool;
    fn CGPDFDocumentAllowsPrinting(doc: Ref) -> bool;
    fn CGPDFDocumentAllowsCopying(doc: Ref) -> bool;
    fn CGPDFPageGetDictionary(page: Ref) -> Ref;
    fn CGPDFDictionaryGetDictionary(d: Ref, k: *const c_char, out: *mut Ref) -> bool;
    fn CGPDFDictionaryGetArray(d: Ref, k: *const c_char, out: *mut Ref) -> bool;
    fn CGPDFDictionaryGetName(d: Ref, k: *const c_char, out: *mut *const c_char) -> bool;
    fn CGPDFDictionaryGetString(d: Ref, k: *const c_char, out: *mut Ref) -> bool;
    fn CGPDFDictionaryGetInteger(d: Ref, k: *const c_char, out: *mut isize) -> bool;
    fn CGPDFArrayGetCount(a: Ref) -> usize;
    fn CGPDFArrayGetInteger(a: Ref, i: usize, out: *mut isize) -> bool;
    fn CGPDFArrayGetDictionary(a: Ref, i: usize, out: *mut Ref) -> bool;
    fn CGPDFStringGetLength(s: Ref) -> usize;
    fn CGPDFStringCopyTextString(s: Ref) -> Ref;
    fn CFStringGetLength(s: Ref) -> isize;
    fn CFStringGetCharacters(s: Ref, range: Range, out: *mut u16);
    fn CFRelease(s: Ref);
}

#[derive(Clone, Copy)]
struct Dict(Ref);
#[derive(Clone, Copy)]
struct Array(Ref);
impl Dict {
    fn dict(self, key: Key) -> Self {
        let mut r = std::ptr::null();
        if !self.0.is_null() {
            unsafe {
                CGPDFDictionaryGetDictionary(self.0, key.as_ptr(), &mut r);
            }
        }
        Self(r)
    }
    fn array(self, key: Key) -> Array {
        let mut r = std::ptr::null();
        if !self.0.is_null() {
            unsafe {
                CGPDFDictionaryGetArray(self.0, key.as_ptr(), &mut r);
            }
        }
        Array(r)
    }
    fn name(self, key: Key) -> Vec<u8> {
        let mut r = std::ptr::null();
        unsafe {
            if !self.0.is_null()
                && CGPDFDictionaryGetName(self.0, key.as_ptr(), &mut r)
                && !r.is_null()
            {
                return CStr::from_ptr(r)
                    .to_bytes()
                    .iter()
                    .take(32)
                    .copied()
                    .collect();
            }
        }
        Vec::new()
    }
    fn text(self, key: Key) -> Option<String> {
        let mut r = std::ptr::null();
        unsafe {
            if self.0.is_null()
                || !CGPDFDictionaryGetString(self.0, key.as_ptr(), &mut r)
                || r.is_null()
                || CGPDFStringGetLength(r) > 65536
            {
                return None;
            }
            let s = CGPDFStringCopyTextString(r);
            if s.is_null() {
                return None;
            }
            let length = CFStringGetLength(s).clamp(0, 2000);
            let mut chars = vec![0u16; length as usize];
            CFStringGetCharacters(
                s,
                Range {
                    location: 0,
                    length,
                },
                chars.as_mut_ptr(),
            );
            CFRelease(s);
            Some(String::from_utf16_lossy(&chars))
        }
    }
    /// Name trees and number trees can be nested, cyclic or extremely wide.
    fn leaves(self, mut visit: impl FnMut(Dict)) {
        if self.0.is_null() {
            return;
        }
        let mut todo = vec![self];
        let mut seen = std::collections::HashSet::new();
        while let Some(node) = todo.pop() {
            if !seen.insert(node.0) {
                continue;
            }
            visit(node);
            let kids = node.array(c"Kids");
            let room = 4096usize.saturating_sub(seen.len() + todo.len());
            for i in 0..kids.len().min(room) {
                if let Some(d) = kids.dict(i) {
                    todo.push(d);
                }
            }
        }
    }
}
impl Array {
    fn len(self) -> usize {
        if self.0.is_null() {
            0
        } else {
            unsafe { CGPDFArrayGetCount(self.0) }
        }
    }
    fn dict(self, i: usize) -> Option<Dict> {
        let mut r = std::ptr::null();
        (unsafe { CGPDFArrayGetDictionary(self.0, i, &mut r) } && !r.is_null()).then_some(Dict(r))
    }
}

impl Native {
    fn read_labels(&self) -> Labels {
        let catalog = Dict(unsafe { CGPDFDocumentGetCatalog(self.doc) });
        let mut labels = Vec::new();
        catalog.dict(c"PageLabels").leaves(|leaf| {
            let nums = leaf.array(c"Nums");
            for i in 0..(nums.len() / 2).min(4096usize.saturating_sub(labels.len())) {
                let mut start = 0;
                if !unsafe { CGPDFArrayGetInteger(nums.0, i * 2, &mut start) }
                    || start < 0
                    || start >= self.count as isize
                {
                    continue;
                }
                let Some(d) = nums.dict(i * 2 + 1) else {
                    continue;
                };
                let mut first = 1;
                unsafe {
                    CGPDFDictionaryGetInteger(d.0, c"St".as_ptr(), &mut first);
                }
                labels.push(info::Label {
                    start: start as u32,
                    style: d.name(c"S").first().copied().unwrap_or(0),
                    first: u32::try_from(first).unwrap_or(1).max(1),
                    prefix: info::clean(&d.text(c"P").unwrap_or_default())
                        .chars()
                        .take(80)
                        .collect(),
                });
            }
        });
        labels.sort_by_key(|r| r.start);
        Labels(labels)
    }

    fn read_info(&self) -> RawInfo {
        let mut out = RawInfo::default();
        let d = Dict(unsafe { CGPDFDocumentGetInfo(self.doc) });
        for (key, label) in info::ENTRIES {
            if let Some(s) = d.text(key) {
                out.fields.push((label, s));
            }
        }
        let (mut major, mut minor) = (0, 0);
        unsafe {
            CGPDFDocumentGetVersion(self.doc, &mut major, &mut minor);
        }
        if major > 0 {
            out.fields.push(("PDF version", format!("{major}.{minor}")));
        }
        let (printing, copying) = unsafe {
            let open = !CGPDFDocumentIsEncrypted(self.doc);
            (
                open || CGPDFDocumentAllowsPrinting(self.doc),
                open || CGPDFDocumentAllowsCopying(self.doc),
            )
        };
        let security = info::security(self.password_required, printing, copying);
        out.fields.push(("Security", security));
        let catalog = Dict(unsafe { CGPDFDocumentGetCatalog(self.doc) });
        out.bookmarks = !catalog.dict(c"Outlines").dict(c"First").0.is_null();
        out.forms = catalog.dict(c"AcroForm").array(c"Fields").len() > 0;
        let names = catalog.dict(c"Names");
        names.dict(c"EmbeddedFiles").leaves(|d| {
            out.attachments = out.attachments.saturating_add(d.array(c"Names").len() / 2)
        });
        out.script = !names.dict(c"JavaScript").0.is_null()
            || catalog.dict(c"OpenAction").name(c"S") == b"JavaScript";
        out.comments = (0..self.count.min(1000)).any(|i| {
            let Ok(p) = self.page_ref(i) else {
                return false;
            };
            let annotations = Dict(unsafe { CGPDFPageGetDictionary(p) }).array(c"Annots");
            (0..annotations.len().min(4096)).any(|j| {
                annotations.dict(j).is_some_and(|a| {
                    !matches!(a.name(c"Subtype").as_slice(), b"Link" | b"Widget" | b"")
                })
            })
        });
        out
    }
}
