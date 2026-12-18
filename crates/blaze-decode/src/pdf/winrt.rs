//! Windows.Data.Pdf on an MTA decode worker. All streams are in memory.
use super::*;
use windows::{
    core::{Error, Interface, HRESULT, HSTRING},
    Data::Pdf::{PdfDocument, PdfPage},
    Storage::Streams::IRandomAccessStream,
    Win32::{
        Foundation::ERROR_WRONG_PASSWORD,
        Graphics::{
            Direct2D::Common::{D2D_COLOR_F, D2D_RECT_F},
            Direct3D::D3D_DRIVER_TYPE_WARP,
            Direct3D11::*,
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice, IDXGISurface,
            },
        },
        System::WinRT::{
            CreateRandomAccessStreamOverStream,
            Pdf::{IPdfRendererNative, PdfCreateRenderer, PDF_RENDER_PARAMS},
            RoInitialize, RoUninitialize, BSOS_DEFAULT, RO_INIT_MULTITHREADED,
        },
    },
};

/// What `LoadFromStreamAsync` answers for encryption it doesn't know, whatever the password:
/// an unknown algorithm, then an unknown security handler (certificates). Undocumented,
/// measured on Windows 11 26300. The first is every AES-256 revision 6 document (what current
/// Acrobat versions write), even one that needs no password to open. RC4, AES-128 and AES-256
/// revision 5 load.
const UNKNOWN_ENCRYPTION: [HRESULT; 2] = [
    HRESULT(0x80048040_u32 as i32),
    HRESULT(0x80048042_u32 as i32),
];

impl From<Error> for PdfError {
    fn from(e: Error) -> Self {
        match e.code() {
            c if c == ERROR_WRONG_PASSWORD.to_hresult() => Self::Locked,
            c if UNKNOWN_ENCRYPTION.contains(&c) => Self::Encryption,
            _ => Self::Corrupt,
        }
    }
}

// Balance RoInitialize on the calling thread, after releasing the document.
struct Apartment(std::marker::PhantomData<*const ()>);
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}
pub(super) struct Native {
    renderer: std::cell::OnceCell<Result<Renderer, PdfError>>,
    doc: PdfDocument,
    count: u32,
    _apartment: Apartment,
    original: Arc<Vec<u8>>,
    decrypted: Option<Arc<Vec<u8>>>,
}
struct Page(PdfPage);
impl Drop for Page {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

// WinRT uses DIPs at 96 per inch, PDF paper sizes use points at 72 per inch.
const DIP: f64 = 96. / 72.;
impl PdfDoc for Native {
    fn open(bytes: Arc<Vec<u8>>, password: Option<&str>) -> Result<Self, PdfError> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        let apartment = Apartment(std::marker::PhantomData);
        let mut decrypted = None;
        let doc = match load(bytes.clone(), password) {
            Err(PdfError::Encryption) => {
                let copy = Arc::new(objects::decrypt(&bytes, password)?);
                load(decrypted.insert(copy).clone(), None)?
            }
            opened => opened?,
        };
        let count = doc.PageCount()?;
        Ok(Self {
            renderer: Default::default(),
            doc,
            count,
            _apartment: apartment,
            original: bytes,
            decrypted,
        })
    }
    fn decrypted(&self) -> Option<Arc<Vec<u8>>> {
        self.decrypted.clone()
    }
    fn page_index(&self, password: Option<&str>) -> PageIndex {
        objects::page_index(&self.original, password)
    }
    fn info(&self, password: Option<&str>) -> RawInfo {
        objects::info(&self.original, password)
    }
    fn count(&self) -> u32 {
        self.count
    }
    fn page(&self, index: u32) -> Result<Geometry, PdfError> {
        // Size is the effective crop after the renderer's own rotation. SourceRect
        // uses this same upright coordinate system. Applying Rotate again flips it.
        let page = Page(self.doc.GetPage(index)?);
        let size = page.0.Size()?;
        Geometry::new(
            [0., 0., size.Width as f64 / DIP, size.Height as f64 / DIP],
            0,
        )
    }
    fn draw(
        &self,
        index: u32,
        _: Geometry,
        src: Rect,
        out: (u32, u32),
    ) -> Result<(Vec<u8>, ColorTransform), PdfError> {
        // On Windows 11 ARM64 concurrent first draws can corrupt the heap in
        // the native rendering stack. Opening a document or creating a renderer
        // alone doesn't prevent it. Let one real page finish successfully.
        // No extra render, and later draws (including waiters) stay parallel.
        #[cfg(target_arch = "aarch64")]
        {
            use std::sync::atomic::{AtomicBool, Ordering};
            static READY: AtomicBool = AtomicBool::new(false);
            static START: std::sync::Mutex<()> = std::sync::Mutex::new(());
            if !READY.load(Ordering::Acquire) {
                let _guard = START
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !READY.load(Ordering::Acquire) {
                    let page = self.draw_page(index, src, out)?;
                    READY.store(true, Ordering::Release);
                    return Ok(page);
                }
            }
        }
        self.draw_page(index, src, out)
    }
}

impl Native {
    fn draw_page(
        &self,
        index: u32,
        src: Rect,
        out: (u32, u32),
    ) -> Result<(Vec<u8>, ColorTransform), PdfError> {
        let page = Page(self.doc.GetPage(index)?);
        // The stream renderer interprets destination sizes in display DIPs and
        // picks the display driver. Render to an exact-size WARP surface instead.
        let renderer = self
            .renderer
            .get_or_init(Renderer::new)
            .as_ref()
            .map_err(|e| *e)?;
        let pixels = renderer.draw(&page.0, src, out)?;
        Ok((pixels, ColorTransform::srgb()))
    }
}

fn load(bytes: Arc<Vec<u8>>, password: Option<&str>) -> Result<PdfDocument, PdfError> {
    // The document reads the shared buffer in place. Each open used to copy the whole
    // file into a WinRT stream, and every page drawn is an open.
    let stream: IRandomAccessStream =
        unsafe { CreateRandomAccessStreamOverStream(&crate::mem_istream(bytes), BSOS_DEFAULT)? };
    let opening = match password {
        Some(pw) => PdfDocument::LoadFromStreamWithPasswordAsync(&stream, &HSTRING::from(pw))?,
        None => PdfDocument::LoadFromStreamAsync(&stream)?,
    };
    Ok(opening.join()?)
}

// Created on the first draw, reused on zoom, released before RoUninitialize.
// A thread-local renderer would release COM resources under the loader lock.
struct Renderer {
    renderer: IPdfRendererNative,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}

impl Renderer {
    fn new() -> Result<Self, PdfError> {
        unsafe {
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.ok_or(PdfError::Unsupported)?;
            let renderer = PdfCreateRenderer(&device.cast::<IDXGIDevice>()?)?;
            Ok(Self {
                renderer,
                device,
                context: context.ok_or(PdfError::Unsupported)?,
            })
        }
    }
    fn texture(&self, desc: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D, PdfError> {
        let mut tex = None;
        unsafe { self.device.CreateTexture2D(desc, None, Some(&mut tex))? };
        tex.ok_or(PdfError::Corrupt)
    }
    fn draw(&self, page: &PdfPage, src: Rect, (w, h): (u32, u32)) -> Result<Vec<u8>, PdfError> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            ..Default::default()
        };
        let target = self.texture(&desc)?;
        let params = PDF_RENDER_PARAMS {
            SourceRect: D2D_RECT_F {
                left: (src.x * DIP) as f32,
                top: (src.y * DIP) as f32,
                right: ((src.x + src.w) * DIP) as f32,
                bottom: ((src.y + src.h) * DIP) as f32,
            },
            DestinationWidth: w,
            DestinationHeight: h,
            BackgroundColor: D2D_COLOR_F {
                r: 1.,
                g: 1.,
                b: 1.,
                a: 1.,
            },
            IgnoreHighContrast: true,
        };
        unsafe {
            self.renderer.RenderPageToSurface(
                page,
                &target.cast::<IDXGISurface>()?,
                Default::default(),
                Some(&params),
            )?;
            let read = self.texture(&D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..desc
            })?;
            self.context.CopyResource(&read, &target);
            let stride = w as usize * 4;
            let mut rgba = vec![0; stride * h as usize];
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&read, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            // A successful map provides h rows of at least w BGRA pixels, with
            // any driver padding at the end of each row. Paper is opaque.
            for (i, row) in rgba.chunks_exact_mut(stride).enumerate() {
                let ptr = mapped.pData.cast::<u8>().add(i * mapped.RowPitch as usize);
                row.copy_from_slice(std::slice::from_raw_parts(ptr, stride));
                for px in row.chunks_exact_mut(4) {
                    px.swap(0, 2);
                }
            }
            self.context.Unmap(&read, 0);
            Ok(rgba)
        }
    }
}
