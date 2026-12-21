//! Hardware video decode support (task 79.10): the D3D11 device manager Media
//! Foundation needs for GPU-accelerated (NVDEC/AMF/QuickSync) decode, the NV12
//! output negotiation, and the **pixel-rate policy** that decides when the
//! hardware path pays.
//!
//! Measured (`.taskmaster/docs/79.10-gpu-decode-spike.md`, RTX 5090): the hw path
//! has a ~6 ms/frame flat `Lock2DSize` readback sync — a ~166–195 fps ceiling at
//! *any* resolution. That beats software 3× at 4K60 (72 fps ceiling) but *loses*
//! to it on small clips (software: 480–1190 fps). Hence the policy: hardware for
//! heavy SDR clips, today's software RGB32 path — byte-for-byte unchanged — for
//! everything else and for any hw setup failure.

#![cfg(windows)]

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Multithread, ID3D11Texture2D,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_FORMAT_P010};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer2, IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFMediaType, IMFSample,
    IMFSourceReader, MF2DBuffer_LockFlags_Read, MFCreateAttributes, MFCreateDXGIDeviceManager,
    MFCreateMediaType, MFCreateSourceReaderFromByteStream, MFCreateSourceReaderFromURL,
    MFMediaType_Video, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12,
    MFVideoFormat_P010, MFVideoTransFunc_2084, MFVideoTransFunc_HLG, MF_MT_FRAME_SIZE,
    MF_MT_MAJOR_TYPE, MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION,
    MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_VIDEO_PROFILE, MF_MT_YUV_MATRIX,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_D3D_MANAGER, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM,
};

use crate::video::{VideoInput, VideoTransfer, YuvMatrix};

/// The pixel-rate threshold (native `w·h·fps`) above which hardware decode wins.
/// Sits just past 4K30 (248.8 M px/s) — measured "comfortable" on software, and
/// below it software's 480+ fps ceiling beats the hw readback's flat ~170 fps;
/// 4K60 (498 M px/s) is where software can't hold real time.
pub(crate) const HW_PIXEL_RATE: f64 = 250_000_000.0;

/// The pure policy: does this stream's decode load want the hardware path?
/// `fps == 0` (no rate metadata) assumes 30. Pure and unit-tested; the env
/// override and setup fallbacks wrap it at the call site.
pub(crate) fn pixel_rate_wants_hw(width: u32, height: u32, fps: f64) -> bool {
    let fps = if fps > 0.0 { fps } else { 30.0 };
    width as f64 * height as f64 * fps >= HW_PIXEL_RATE
}

/// `PB_VIDEO_FORCE_HW=1|0` overrides the policy (A/B testing + the integration
/// tests, which force the hw path onto the tiny committed fixture).
pub(crate) fn hw_override() -> Option<bool> {
    match std::env::var("PB_VIDEO_FORCE_HW").ok().as_deref() {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    }
}

/// `PB_MF_ADAPTER=<part of a name>` puts Media Foundation's device on the first
/// adapter whose description contains it, case ignored (`AMD`, `NVIDIA`, `Intel`).
/// Unset, the system's default adapter decodes, as in the app. A diagnostic lever:
/// a hybrid PC can test each GPU's decoder. GREMLIN's CI service gets the AMD iGPU as
/// its default and the desktop session the RTX; AMD's video processor rolled off scaled
/// HDR (#218), which is why HDR no longer goes through one.
unsafe fn chosen_adapter() -> Option<windows::Win32::Graphics::Dxgi::IDXGIAdapter> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    #[cfg(test)]
    let chosen = TEST_ADAPTER.with(|a| a.borrow().clone());
    #[cfg(not(test))]
    let chosen = None;
    let want = chosen
        .or_else(|| std::env::var("PB_MF_ADAPTER").ok())?
        .to_lowercase();
    let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
    (0..).map_while(|i| factory.EnumAdapters(i).ok()).find(|a| {
        a.GetDesc().is_ok_and(|d| {
            let end = d.Description.iter().position(|&c| c == 0).unwrap_or(128);
            String::from_utf16_lossy(&d.Description[..end])
                .to_lowercase()
                .contains(&want)
        })
    })
}

#[cfg(test)]
thread_local! {
    /// A test's [`chosen_adapter`] on this thread, ahead of `PB_MF_ADAPTER`, so one test
    /// can visit every adapter without racing others through the environment.
    pub(crate) static TEST_ADAPTER: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

/// The description of every hardware adapter (not the software Basic Render Driver).
#[cfg(test)]
pub(crate) fn hardware_adapters() -> Vec<String> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };
    (0..)
        .map_while(|i| unsafe { factory.EnumAdapters1(i).ok() })
        .filter_map(|a| unsafe { a.GetDesc1().ok() })
        .filter(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
        .map(|d| {
            let end = d.Description.iter().position(|&c| c == 0).unwrap_or(128);
            String::from_utf16_lossy(&d.Description[..end])
        })
        .collect()
}

/// A D3D11 hardware device (video support on, multithread-protected — MF decodes
/// on its own threads) wrapped in the DXGI device manager the source reader
/// wants. `None` on any failure (VM, no adapter, driver trouble) — the caller
/// falls back to software. Created once per producer run and reused across seek
/// reader recreation; COM refcounting keeps it valid while retiring readers
/// still reference it (see the plan's lifetime-ordering note).
pub(crate) unsafe fn dxgi_manager() -> Option<IMFDXGIDeviceManager> {
    let inner = || -> windows::core::Result<IMFDXGIDeviceManager> {
        let mut device: Option<ID3D11Device> = None;
        let adapter = chosen_adapter();
        D3D11CreateDevice(
            adapter.as_ref(),
            if adapter.is_some() {
                D3D_DRIVER_TYPE_UNKNOWN
            } else {
                D3D_DRIVER_TYPE_HARDWARE
            },
            windows::Win32::Foundation::HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        let device = device.expect("device out param set on success");
        let mt: ID3D11Multithread = device.cast()?;
        let _ = mt.SetMultithreadProtected(true);
        let mut token = 0u32;
        let mut mgr = None;
        MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
        let mgr = mgr.expect("manager out param set on success");
        mgr.ResetDevice(&device, token)?;
        Ok(mgr)
    };
    inner().ok()
}

/// Create a source reader in the **hardware** configuration — the production
/// attributes (advanced processing for rotation/scaling, video-only stream
/// selection) plus the DXGI manager + hardware transforms — with the output
/// format left un-negotiated. Shared by the NV12 and P010 openers.
unsafe fn hw_reader(
    input: &VideoInput,
    manager: &IMFDXGIDeviceManager,
) -> windows::core::Result<IMFSourceReader> {
    let mut attrs: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut attrs, 3)?;
    let attrs = attrs.expect("MFCreateAttributes succeeded");
    attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
    attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, manager)?;
    attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
    let reader: IMFSourceReader = match crate::mf_stream::ReaderSource::new(input)? {
        crate::mf_stream::ReaderSource::Url(url) => MFCreateSourceReaderFromURL(&url, &attrs)?,
        crate::mf_stream::ReaderSource::Stream(bs) => {
            MFCreateSourceReaderFromByteStream(&bs, &attrs)?
        }
    };
    reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
    reader.SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, true)?;
    Ok(reader)
}

/// Open a hardware reader negotiating **NV12** output at the fitted size (falling
/// back to native size). Errors bubble so the caller can fall back to software.
/// `tags` describe an HDR stream (see [`HdrTags`]).
pub(crate) unsafe fn open_nv12_reader(
    input: &VideoInput,
    manager: &IMFDXGIDeviceManager,
    fit: Option<(u32, u32)>,
    tags: Option<HdrTags>,
) -> windows::core::Result<(IMFSourceReader, u32, u32)> {
    open_planar_reader(input, manager, MFVideoFormat_NV12, fit, tags)
}

/// Open a hardware reader negotiating **P010** output (HDR) — the
/// [`open_nv12_reader`] analog at 10-bit, used when the source is PQ/HLG and the
/// renderer supports P010.
pub(crate) unsafe fn open_p010_reader(
    input: &VideoInput,
    manager: &IMFDXGIDeviceManager,
    fit: Option<(u32, u32)>,
    tags: Option<HdrTags>,
) -> windows::core::Result<(IMFSourceReader, u32, u32)> {
    open_planar_reader(input, manager, MFVideoFormat_P010, fit, tags)
}

unsafe fn open_planar_reader(
    input: &VideoInput,
    manager: &IMFDXGIDeviceManager,
    subtype: windows::core::GUID,
    fit: Option<(u32, u32)>,
    tags: Option<HdrTags>,
) -> windows::core::Result<(IMFSourceReader, u32, u32)> {
    let reader = hw_reader(input, manager)?;
    let (w, h) = match fit {
        Some(dims) => negotiate_planar(&reader, subtype, Some(dims), tags)
            .or_else(|_| negotiate_planar(&reader, subtype, None, tags))?,
        None => negotiate_planar(&reader, subtype, None, tags)?,
    };
    Ok((reader, w, h))
}

/// The colour an HDR stream's output type must carry on the GPU path. A video
/// processor converts from the input's colour to the output type's, and an
/// output type that names none is taken as SDR BT.709: scaling a PQ card to a
/// window moved its 100-nit patch from code 509 to 770. Naming the stream's own
/// transfer, primaries, matrix and range leaves only the scaling. Only when the
/// output needs a processor anyway (scaling or rotation): tags at the native size
/// insert one, which softens edges by a row. (The software decoder refuses a tagged
/// P010 type, and software HDR needs no processor.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HdrTags {
    transfer: u32,
    primaries: Option<u32>,
    matrix: u32,
    full_range: bool,
}

/// Negotiate NV12 output; `fit` asks the video processor to scale. NV12 requires
/// even dimensions — MF's processor emits even, and the caller treats odd output as
/// a negotiation failure (→ software fallback).
pub(crate) unsafe fn negotiate_nv12(
    reader: &IMFSourceReader,
    fit: Option<(u32, u32)>,
) -> windows::core::Result<(u32, u32)> {
    negotiate_planar(reader, MFVideoFormat_NV12, fit, None)
}

/// Negotiate **P010** (10-bit 4:2:0) output; the [`negotiate_nv12`] analog for HDR
/// (PQ/HLG) sources. MF passes the PQ/HLG-encoded 10-bit YUV through unconverted
/// (verified byte-exact vs FFmpeg's `p010le`), so the renderer applies the EOTF +
/// primaries in-shader. Even dimensions required.
pub(crate) unsafe fn negotiate_p010(
    reader: &IMFSourceReader,
    fit: Option<(u32, u32)>,
) -> windows::core::Result<(u32, u32)> {
    negotiate_planar(reader, MFVideoFormat_P010, fit, None)
}

unsafe fn negotiate_planar(
    reader: &IMFSourceReader,
    subtype: windows::core::GUID,
    fit: Option<(u32, u32)>,
    tags: Option<HdrTags>,
) -> windows::core::Result<(u32, u32)> {
    let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let out = MFCreateMediaType()?;
    out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    out.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
    if let Some((w, h)) = fit {
        // Even-align what we ask for; 4:2:0 subsamples chroma 2×2.
        out.SetUINT64(
            &MF_MT_FRAME_SIZE,
            (((w & !1) as u64) << 32) | (h & !1) as u64,
        )?;
    }
    if let Some(t) = tags {
        out.SetUINT32(&MF_MT_TRANSFER_FUNCTION, t.transfer)?;
        if let Some(p) = t.primaries {
            out.SetUINT32(&MF_MT_VIDEO_PRIMARIES, p)?;
        }
        out.SetUINT32(&MF_MT_YUV_MATRIX, t.matrix)?;
        out.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, if t.full_range { 1 } else { 2 })?;
    }
    reader.SetCurrentMediaType(video, None, &out)?;
    crate::mf_poster::keep_source_timing(reader);
    let cur = reader.GetCurrentMediaType(video)?;
    let packed = cur.GetUINT64(&MF_MT_FRAME_SIZE)?;
    Ok(((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32))
}

/// The stream's native colorimetry — YUV matrix, range, **transfer** (SDR / PQ /
/// HLG), and CICP colour-primaries — read from the **native** media type. The
/// transfer + primaries drive the HDR `VideoColorInfo` for the P010 path; MF
/// strips those off the negotiated P010 *output* type (verified: it reports no
/// transfer/primaries), so the producer carries them itself. An attribute MF
/// leaves out comes from the stream's own SPS ([`stream_vui`]): its Matroska
/// source reports only the container's `Colour` element, which most HDR MKVs
/// lack. Still missing, they take the broadcast conventions: limited range,
/// BT.709 for ≥720p / BT.601 below, SDR transfer, BT.709 primaries.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NativeColor {
    pub yuv_matrix: YuvMatrix,
    pub full_range: bool,
    pub transfer: VideoTransfer,
    /// CICP colour-primaries code (1 = BT.709, 9 = BT.2020, …) for `ColorTransform`.
    pub primaries: u8,
    /// Known 8-bit (HEVC Main). Asking MF for P010 from an 8-bit HDR stream returns
    /// frames with an empty chroma plane, green on screen, so those decode as NV12.
    pub eight_bit: bool,
}

impl NativeColor {
    /// The output-type tags for an HDR stream on the GPU path ([`HdrTags`]); `None`
    /// for SDR.
    pub(crate) fn hdr_tags(&self) -> Option<HdrTags> {
        let transfer = match self.transfer {
            VideoTransfer::Pq => MFVideoTransFunc_2084.0 as u32,
            VideoTransfer::Hlg => MFVideoTransFunc_HLG.0 as u32,
            _ => return None,
        };
        Some(HdrTags {
            transfer,
            // CICP → MFVideoPrimaries: BT.709 2, BT.2020 9, P3 11.
            primaries: match self.primaries {
                1 => Some(2),
                9 => Some(9),
                11 | 12 => Some(11),
                _ => None,
            },
            // MFVideoTransferMatrix: BT.709 1, BT.601 2, BT.2020 4.
            matrix: match self.yuv_matrix {
                YuvMatrix::Bt709 => 1,
                YuvMatrix::Bt601 => 2,
                YuvMatrix::Bt2020 => 4,
            },
            full_range: self.full_range,
        })
    }
}

pub(crate) unsafe fn native_color(reader: &IMFSourceReader, height: u32) -> NativeColor {
    let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let Ok(native) = reader.GetNativeMediaType(video, 0) else {
        return NativeColor {
            yuv_matrix: default_matrix(height),
            full_range: false,
            transfer: VideoTransfer::SrgbLike,
            primaries: 1,
            eight_bit: false,
        };
    };
    let vui = stream_vui(&native);
    // Each MF enum's 0 is "unknown": treat it like a missing attribute.
    let attr = |key| native.GetUINT32(key).ok().filter(|&v| v != 0);
    let primaries = match attr(&MF_MT_VIDEO_PRIMARIES) {
        Some(p) => mf_primaries_to_cicp(p),
        None => vui.and_then(|v| v.primaries).unwrap_or(1),
    };
    let yuv_matrix = match attr(&MF_MT_YUV_MATRIX) {
        Some(2) => YuvMatrix::Bt601,
        Some(1) | Some(3) => YuvMatrix::Bt709,
        Some(4) | Some(5) => YuvMatrix::Bt2020,
        _ => vui
            .and_then(|v| cicp_matrix(v.matrix?))
            // BT.2020 video uses its own matrix. A VP9 or AV1 stream has no SPS for
            // MF to hand over, and YouTube's Matroska `Colour` names only the
            // primaries and curve.
            .or((primaries == 9).then_some(YuvMatrix::Bt2020))
            .unwrap_or_else(|| default_matrix(height)),
    };
    let full_range = match attr(&MF_MT_VIDEO_NOMINAL_RANGE) {
        Some(range) => range == 1, // MFNominalRange_0_255
        None => vui.and_then(|v| v.full_range).unwrap_or(false),
    };
    let transfer = match attr(&MF_MT_TRANSFER_FUNCTION) {
        Some(t) if t == MFVideoTransFunc_2084.0 as u32 => VideoTransfer::Pq,
        Some(t) if t == MFVideoTransFunc_HLG.0 as u32 => VideoTransfer::Hlg,
        Some(_) => VideoTransfer::SrgbLike,
        None => match vui.and_then(|v| v.transfer) {
            Some(16) => VideoTransfer::Pq,
            Some(18) => VideoTransfer::Hlg,
            _ => VideoTransfer::SrgbLike,
        },
    };
    // The SPS says the bit depth outright. Without one, HEVC Main (profile 1) is 8-bit;
    // Main 10 is 2, and other codecs report profiles that don't say, so they keep P010.
    let eight_bit = match vui {
        Some(v) => v.bit_depth == 8,
        None => {
            native
                .GetGUID(&MF_MT_SUBTYPE)
                .is_ok_and(|s| s == MFVideoFormat_HEVC)
                && native.GetUINT32(&MF_MT_VIDEO_PROFILE) == Ok(1)
        }
    };
    NativeColor {
        yuv_matrix,
        full_range,
        transfer,
        primaries,
        eight_bit,
    }
}

/// The colour tags in the stream's own SPS, from the native type's
/// `MF_MT_MPEG_SEQUENCE_HEADER` (Annex B parameter sets). HEVC and H.264; `None`
/// for any other codec, or when there is no SPS that parses.
pub(crate) unsafe fn stream_vui(native: &IMFMediaType) -> Option<crate::vui::StreamColor> {
    let codec = match native.GetGUID(&MF_MT_SUBTYPE).ok()? {
        s if s == MFVideoFormat_HEVC => crate::vui::Codec::Hevc,
        s if s == MFVideoFormat_H264 => crate::vui::Codec::H264,
        _ => return None,
    };
    // Parameter sets are a few hundred bytes; anything vast is not worth reading.
    let len = native.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).ok()?;
    if len == 0 || len > 1 << 16 {
        return None;
    }
    let mut header = vec![0u8; len as usize];
    native
        .GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut header, None)
        .ok()?;
    crate::vui::from_annex_b(codec, &header)
}

/// CICP (H.273) matrix coefficients → the shader's YUV matrix, for the ones it has.
fn cicp_matrix(m: u8) -> Option<YuvMatrix> {
    match m {
        1 => Some(YuvMatrix::Bt709),
        5 | 6 => Some(YuvMatrix::Bt601),
        9 | 10 => Some(YuvMatrix::Bt2020),
        _ => None,
    }
}

/// MFVideoPrimaries enum → CICP (H.273) colour-primaries code. The HDR case that
/// matters is BT.2020 (both 9); the rest map to their CICP equivalents, defaulting
/// to BT.709 (1).
fn mf_primaries_to_cicp(p: u32) -> u8 {
    match p {
        2 => 1,   // MFVideoPrimaries_BT709      → CICP 1
        4 => 5,   // BT470_2_SysBG (PAL)         → CICP 5
        5 => 6,   // SMPTE170M (NTSC)            → CICP 6
        6 => 7,   // SMPTE240M                   → CICP 7
        9 => 9,   // BT2020                      → CICP 9
        11 => 12, // DCI_P3 → the common display P3-D65 (CICP 12)
        _ => 1,   // unknown → BT.709
    }
}

/// Check that a hardware sample's GPU surface is in the negotiated format. With no
/// video processor in the chain the reader can hand over the decoder's own surface:
/// the GPU AV1 decoder returns 10-bit P010 for an NV12 request, which reads as noise.
/// A sample that isn't on a GPU surface passes.
pub(crate) unsafe fn check_surface_format(sample: &IMFSample, p010: bool) -> Result<(), String> {
    let Ok(buffer) = sample.GetBufferByIndex(0) else {
        return Ok(());
    };
    let Ok(dxgi) = buffer.cast::<IMFDXGIBuffer>() else {
        return Ok(());
    };
    let mut raw = std::ptr::null_mut();
    dxgi.GetResource(&ID3D11Texture2D::IID, &mut raw)
        .map_err(|e| e.to_string())?;
    let texture = ID3D11Texture2D::from_raw(raw);
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    texture.GetDesc(&mut desc);
    let want = if p010 {
        DXGI_FORMAT_P010
    } else {
        DXGI_FORMAT_NV12
    };
    if desc.Format == want {
        Ok(())
    } else {
        Err(format!(
            "the decoder returned DXGI format {}",
            desc.Format.0
        ))
    }
}

/// Copy one NV12 sample into a tightly packed `w·h·3/2` buffer (Y plane, then
/// the interleaved UV plane) — the spike-measured `Lock2DSize` readback that
/// skips `ConvertToContiguousBuffer`'s internal copy. Falls back to the
/// contiguous path for a buffer that isn't 2D (or reports a bottom-up pitch,
/// which real NV12 decoders never emit).
pub(crate) unsafe fn sample_to_nv12(
    sample: &IMFSample,
    w: u32,
    h: u32,
) -> windows::core::Result<Vec<u8>> {
    let (wu, hu) = (w as usize, h as usize);
    let mut out = vec![0u8; wu * hu * 3 / 2];
    let buffer = sample.GetBufferByIndex(0)?;
    if let Ok(b2d) = buffer.cast::<IMF2DBuffer2>() {
        let mut scan0: *mut u8 = std::ptr::null_mut();
        let mut pitch: i32 = 0;
        let mut start: *mut u8 = std::ptr::null_mut();
        let mut len: u32 = 0;
        b2d.Lock2DSize(
            MF2DBuffer_LockFlags_Read,
            &mut scan0,
            &mut pitch,
            &mut start,
            &mut len,
        )?;
        if pitch > 0 {
            let pitch = pitch as isize;
            for y in 0..hu {
                let row = std::slice::from_raw_parts(scan0.offset(y as isize * pitch), wu);
                out[y * wu..(y + 1) * wu].copy_from_slice(row);
            }
            let uv_base = scan0.offset(hu as isize * pitch);
            let uv_out = &mut out[wu * hu..];
            for y in 0..hu / 2 {
                let row = std::slice::from_raw_parts(uv_base.offset(y as isize * pitch), wu);
                uv_out[y * wu..(y + 1) * wu].copy_from_slice(row);
            }
            b2d.Unlock2D()?;
            return Ok(out);
        }
        b2d.Unlock2D()?;
        // Negative pitch: fall through to the contiguous copy below.
    }
    let contiguous = sample.ConvertToContiguousBuffer()?;
    let mut data: *mut u8 = std::ptr::null_mut();
    let mut len: u32 = 0;
    contiguous.Lock(&mut data, None, Some(&mut len))?;
    let n = out.len().min(len as usize);
    out[..n].copy_from_slice(std::slice::from_raw_parts(data, n));
    contiguous.Unlock()?;
    Ok(out)
}

/// Copy one **P010** sample into a tightly packed `w·h·3` buffer (10-bit-in-16 Y
/// plane, then the interleaved UV plane) — the [`sample_to_nv12`] analog at 2 bytes
/// per sample. P010 is high-aligned 10-bit and the renderer's `planar_range` ten-bit
/// path expects exactly that, so no bit-shift here (byte-matches FFmpeg's `p010le`).
pub(crate) unsafe fn sample_to_p010(
    sample: &IMFSample,
    w: u32,
    h: u32,
) -> windows::core::Result<Vec<u8>> {
    let (wu, hu) = (w as usize, h as usize);
    let row = wu * 2; // bytes per Y (and per interleaved-UV) row
    let mut out = vec![0u8; wu * hu * 3];
    let buffer = sample.GetBufferByIndex(0)?;
    if let Ok(b2d) = buffer.cast::<IMF2DBuffer2>() {
        let mut scan0: *mut u8 = std::ptr::null_mut();
        let mut pitch: i32 = 0;
        let mut start: *mut u8 = std::ptr::null_mut();
        let mut len: u32 = 0;
        b2d.Lock2DSize(
            MF2DBuffer_LockFlags_Read,
            &mut scan0,
            &mut pitch,
            &mut start,
            &mut len,
        )?;
        if pitch > 0 {
            let pitch = pitch as isize;
            for y in 0..hu {
                let src = std::slice::from_raw_parts(scan0.offset(y as isize * pitch), row);
                out[y * row..(y + 1) * row].copy_from_slice(src);
            }
            let uv_base = scan0.offset(hu as isize * pitch);
            let uv_out = &mut out[wu * hu * 2..];
            for y in 0..hu / 2 {
                let src = std::slice::from_raw_parts(uv_base.offset(y as isize * pitch), row);
                uv_out[y * row..(y + 1) * row].copy_from_slice(src);
            }
            b2d.Unlock2D()?;
            return Ok(out);
        }
        b2d.Unlock2D()?;
        // Negative pitch: fall through to the contiguous copy below.
    }
    let contiguous = sample.ConvertToContiguousBuffer()?;
    let mut data: *mut u8 = std::ptr::null_mut();
    let mut len: u32 = 0;
    contiguous.Lock(&mut data, None, Some(&mut len))?;
    let n = out.len().min(len as usize);
    out[..n].copy_from_slice(std::slice::from_raw_parts(data, n));
    contiguous.Unlock()?;
    Ok(out)
}

/// The height heuristic when the container doesn't say (the industry default).
fn default_matrix(height: u32) -> YuvMatrix {
    if height >= 720 {
        YuvMatrix::Bt709
    } else {
        YuvMatrix::Bt601
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The policy's measured boundaries: 4K30+ wants hardware, 1080p60 and
    /// below stays software, and missing fps metadata assumes 30.
    #[test]
    fn pixel_rate_policy_matches_the_measured_boundaries() {
        assert!(pixel_rate_wants_hw(3840, 2160, 60.0), "4K60 → hw");
        assert!(pixel_rate_wants_hw(3840, 2160, 50.0), "4K50 → hw");
        // 4K30 (248.8 M px/s) sits deliberately just under the line: measured
        // comfortable on software, and software wins below the threshold.
        assert!(
            !pixel_rate_wants_hw(3840, 2160, 30.0),
            "4K30 stays software"
        );
        assert!(!pixel_rate_wants_hw(1920, 1080, 60.0), "1080p60 → software");
        assert!(
            !pixel_rate_wants_hw(1920, 1440, 46.4),
            "the VFR clip → software"
        );
        assert!(!pixel_rate_wants_hw(1102, 720, 29.97), "the MKV → software");
        // No fps metadata assumes 30: 4K unknown-rate stays software too.
        assert!(!pixel_rate_wants_hw(3840, 2160, 0.0));
        assert!(pixel_rate_wants_hw(7680, 4320, 0.0), "8K any-rate → hw");
    }

    #[test]
    fn default_matrix_uses_the_height_heuristic() {
        assert_eq!(default_matrix(2160), YuvMatrix::Bt709);
        assert_eq!(default_matrix(720), YuvMatrix::Bt709);
        assert_eq!(default_matrix(480), YuvMatrix::Bt601);
    }

    #[test]
    fn mf_primaries_map_to_cicp() {
        assert_eq!(mf_primaries_to_cicp(2), 1, "BT709");
        assert_eq!(mf_primaries_to_cicp(9), 9, "BT2020 (the HDR case)");
        assert_eq!(mf_primaries_to_cicp(11), 12, "DCI_P3 -> P3-D65");
        assert_eq!(mf_primaries_to_cicp(0), 1, "unknown -> BT709");
    }
}
