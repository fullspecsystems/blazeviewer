//! Display HDR / wide-gamut capability, queried from the OS.
//!
//! Picks the renderer's output path: when the desktop is in **HDR mode** we present
//! an fp16 **scRGB** surface (wide gamut + HDR headroom); otherwise an SDR 8-bit
//! surface. Windows uses DXGI `IDXGIOutput6::GetDesc1`; other platforms report SDR
//! for now (macOS EDR detection slots in here later, behind the same struct).

/// What the (primary) display can show.
#[derive(Debug, Clone, Copy)]
pub struct DisplayHdr {
    /// The desktop is in HDR mode (DXGI reports an HDR10 color space) / the panel has
    /// EDR headroom (macOS). Drives whether highlights get extended range.
    pub hdr_on: bool,
    /// The panel covers a wider gamut than sRGB (≈Display-P3 or better). On macOS this
    /// is set even for an SDR P3 panel, so wide-gamut photos light up without needing
    /// EDR (the "best mode the display can handle" rule). On Windows it currently
    /// tracks `hdr_on` (wide gamut is gated behind HDR-desktop mode there).
    pub wide_gamut: bool,
    /// Peak luminance in nits (best-effort; 0 if unknown).
    pub max_nits: f32,
    /// The brightness, in nits, that SDR content should map to. scRGB defines
    /// 1.0 = 80 nits, so the output scale for SDR content is `sdr_white_nits / 80`.
    pub sdr_white_nits: f32,
    /// Highlight roll-off target for the present pass, in multiples of SDR white.
    /// macOS EDR hard-clips above the panel's headroom, and on Windows neither DWM
    /// nor every monitor tone-maps scRGB above the panel's peak, so the present pass
    /// rolls highlights off toward this value instead of blowing them out: the
    /// panel's max EDR multiplier on a Mac (1.0 on a wide-gamut-only SDR panel), peak
    /// over SDR white on Windows. **0.0 = "pass straight through"**: SDR surfaces, an
    /// unknown peak, and `PB_HDR_LEGACY`.
    pub edr_headroom: f32,
}

impl DisplayHdr {
    /// The SDR-content output scale in scRGB units (1.0 = 80 nits).
    pub fn sdr_scale(&self) -> f32 {
        (self.sdr_white_nits / 80.0).max(1.0)
    }

    /// The output scale for HDR content, whose 1.0 is the 203-nit reference white.
    /// It goes to SDR white, as on macOS EDR, so HDR and SDR pictures share one white
    /// and highlights rise above it (task #146). On a Mac `sdr_scale` is 1.0.
    /// `PB_HDR_LEGACY` restores scRGB 1.0, 80 nits, the old Windows mapping.
    pub fn hdr_scale(&self) -> f32 {
        if legacy_hdr() {
            1.0
        } else {
            self.sdr_scale()
        }
    }
}

impl Default for DisplayHdr {
    fn default() -> Self {
        // SDR, sRGB-gamut desktop assumption.
        Self {
            hdr_on: false,
            wide_gamut: false,
            max_nits: 0.0,
            sdr_white_nits: 80.0,
            edr_headroom: 0.0,
        }
    }
}

/// Query the primary display's HDR state.
#[cfg(windows)]
pub fn primary_hdr() -> DisplayHdr {
    unsafe { primary_hdr_win().unwrap_or_default() }
}

#[cfg(windows)]
unsafe fn primary_hdr_win() -> Option<DisplayHdr> {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6};

    let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
    let adapter = factory.EnumAdapters1(0).ok()?;
    let output = adapter.EnumOutputs(0).ok()?;
    let output6: IDXGIOutput6 = output.cast().ok()?;
    let desc = output6.GetDesc1().ok()?;
    let hdr_on = desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
    let legacy = legacy_hdr();
    // Windows' "SDR content brightness" for this display. 200 nits if it can't be read.
    let sdr_white_nits = match hdr_on {
        false => 80.0,
        true if legacy => 200.0,
        true => sdr_white_level(&desc.DeviceName).unwrap_or(200.0),
    };
    Some(DisplayHdr {
        hdr_on,
        // Windows gates wide gamut behind HDR-desktop mode (unchanged behavior); a
        // standalone SDR-P3 detection could light it up more, but not without testing.
        wide_gamut: hdr_on,
        max_nits: desc.MaxLuminance,
        sdr_white_nits,
        // Neither DWM nor every monitor tone-maps scRGB above the panel's peak, so roll
        // highlights off toward it, as on the Mac: headroom is peak over SDR white. An
        // unknown or implausible peak passes straight through.
        edr_headroom: match hdr_on && !legacy && desc.MaxLuminance > sdr_white_nits {
            true => desc.MaxLuminance / sdr_white_nits,
            false => 0.0,
        },
    })
}

/// `PB_HDR_LEGACY=1`: the Windows HDR mapping before #146, for A/B. HDR reference white
/// at scRGB 1.0 (80 nits), SDR white assumed to be 200 nits, no highlight roll-off.
pub fn legacy_hdr() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PB_HDR_LEGACY").is_some_and(|v| v != "0"))
}

/// The SDR white level, in nits, of the display DXGI names `\\.\DISPLAYn`: Windows'
/// "SDR content brightness" setting. Read-only.
#[cfg(windows)]
fn sdr_white_level(gdi_name: &[u16; 32]) -> Option<f32> {
    use windows::Win32::Devices::Display::{
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
        DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL,
        DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
    };
    let (mut np, mut nm) = (0u32, 0u32);
    unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm)
            .ok()
            .ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        )
        .ok()
        .ok()?;
        let len = |s: &[u16]| s.iter().position(|&c| c == 0).unwrap_or(s.len());
        let want = &gdi_name[..len(gdi_name)];
        for path in &paths[..np as usize] {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            source.header.size = std::mem::size_of_val(&source) as u32;
            source.header.adapterId = path.sourceInfo.adapterId;
            source.header.id = path.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut source.header) != 0 {
                continue;
            }
            let name = &source.viewGdiDeviceName;
            if &name[..len(name)] != want {
                continue;
            }
            let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
            white.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL;
            white.header.size = std::mem::size_of_val(&white) as u32;
            white.header.adapterId = path.targetInfo.adapterId;
            white.header.id = path.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&mut white.header) != 0 || white.SDRWhiteLevel == 0 {
                return None;
            }
            // In thousandths of scRGB's 80-nit white.
            return Some(white.SDRWhiteLevel as f32 / 1000.0 * 80.0);
        }
    }
    None
}

/// Query the primary display's EDR / wide-gamut state from `NSScreen`. Uses the
/// *potential* EDR headroom (the panel's capability, independent of whether HDR
/// content is currently on screen) and the P3 gamut check, so an SDR-P3 Mac still
/// reports `wide_gamut` per the "best mode the display can handle" rule.
#[cfg(target_os = "macos")]
pub fn primary_hdr() -> DisplayHdr {
    macos_primary_hdr().unwrap_or_default()
}

// Force-link AppKit so the `NSScreen` Objective-C class is registered with the
// runtime (the real app gets it transitively via winit; a standalone blaze-render
// build/test/example would otherwise fail to find the class).
#[cfg(target_os = "macos")]
#[link(name = "AppKit", kind = "framework")]
extern "C" {}

#[cfg(target_os = "macos")]
fn macos_primary_hdr() -> Option<DisplayHdr> {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send, MainThreadMarker};

    // NSScreen must be touched on the main thread; bail to the SDR default otherwise
    // (this is called during surface setup, which is on the winit main thread).
    MainThreadMarker::new()?;
    // SAFETY: standard AppKit calls on the main thread; `mainScreen` returns an
    // autoreleased NSScreen we only read scalars off (no storage past this scope).
    unsafe {
        let screen: Option<Retained<AnyObject>> = msg_send![class!(NSScreen), mainScreen];
        let screen = screen?;
        // Potential EDR headroom over SDR white: 1.0 = SDR, >1.0 = EDR-capable.
        let max_edr: f64 = msg_send![
            &*screen,
            maximumPotentialExtendedDynamicRangeColorComponentValue
        ];
        // NSDisplayGamut: SRGB = 0, P3 = 1.
        let p3: Bool = msg_send![&*screen, canRepresentDisplayGamut: 1isize];
        let p3 = p3.as_bool();

        let hdr_on = max_edr > 1.01;
        Some(DisplayHdr {
            hdr_on,
            // Every Apple-Silicon panel is P3; this confirms it (and catches a plain
            // sRGB external monitor, where we keep the narrow-gamut path).
            wide_gamut: p3 || hdr_on,
            // Reference SDR white on macOS internal panels ≈ 100 nits; the panel's peak
            // is that times the EDR headroom. 0 when there's no headroom.
            max_nits: if hdr_on {
                (max_edr * 100.0) as f32
            } else {
                0.0
            },
            // The macOS extended-linear-sRGB surface defines 1.0 = SDR white, so SDR
            // content needs no extra scale → 80 nits makes `sdr_scale()` == 1.0.
            sdr_white_nits: 80.0,
            // EDR clips above the panel headroom, so roll highlights off toward the
            // panel's max EDR multiplier; 1.0 (= clamp to SDR white) on a non-EDR panel.
            edr_headroom: if hdr_on { max_edr as f32 } else { 1.0 },
        })
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn primary_hdr() -> DisplayHdr {
    DisplayHdr::default()
}
