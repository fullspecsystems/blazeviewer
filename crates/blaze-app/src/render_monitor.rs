//! Where a hidden window is first made, so that the graphics card that draws it can show it.
//!
//! A window made on a monitor that another graphics adapter drives (one plugged into the board's own graphics, while
//! Blaze draws on the card) shows nothing of what Vulkan presents: it stays white, toolbar and all. Made on one of the
//! drawing card's monitors and then moved there, it shows everything. DX12 shows it either way. Seen on a desktop with
//! a monitor on each (2026-12-29); the scale of the monitors had nothing to do with it.

/// A point on a monitor that the high-performance graphics adapter drives, for when the monitor at `(x, y)` (a saved
/// window's spot) isn't one of them: the window is made there, hidden, and moved to `(x, y)` once the renderer is
/// made. `None`: make it at `(x, y)` itself, because that monitor is the adapter's, or the adapter drives no monitor
/// (as on many laptops, where the card draws for the built-in screen), or nothing could be found out.
#[cfg(windows)]
pub fn start_for(x: i32, y: i32) -> Option<(i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory6, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    };
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONULL};
    // Most PCs have one adapter driving all their monitors, and that answer costs half a millisecond where asking DXGI
    // costs ten, at every start.
    if !monitors_on_several_adapters() {
        return None;
    }
    // SAFETY: plain queries of the system's monitors and adapters; every object is released when it goes out of scope.
    unsafe {
        let target = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL);
        if target.is_invalid() {
            return None;
        }
        let factory: IDXGIFactory6 = CreateDXGIFactory1().ok()?;
        // The one a renderer asking for high performance gets.
        let adapter: IDXGIAdapter1 = factory
            .EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            .ok()?;
        let mut first = None;
        for i in 0.. {
            let Ok(output) = adapter.EnumOutputs(i) else {
                break;
            };
            let Ok(desc) = output.GetDesc() else {
                continue;
            };
            if desc.Monitor == target {
                return None;
            }
            if first.is_none() && desc.AttachedToDesktop.as_bool() {
                let r = desc.DesktopCoordinates;
                first = Some((r.left + 64, r.top + 64));
            }
        }
        first
    }
}

/// Whether the monitors on the desktop are driven by more than one graphics adapter.
#[cfg(windows)]
fn monitors_on_several_adapters() -> bool {
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayDevicesW, DISPLAY_DEVICEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP,
    };
    let mut first: Option<[u16; 128]> = None;
    for i in 0.. {
        let mut d = DISPLAY_DEVICEW {
            cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // SAFETY: `d` is a properly sized DISPLAY_DEVICEW for the call to fill in.
        if !unsafe { EnumDisplayDevicesW(None, i, &mut d, 0) }.as_bool() {
            return false;
        }
        if (d.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP).0 == 0 {
            continue;
        }
        match first {
            None => first = Some(d.DeviceID),
            Some(id) if id != d.DeviceID => return true,
            Some(_) => {}
        }
    }
    false
}

/// Elsewhere a window is made where it's meant to be.
#[cfg(not(windows))]
pub fn start_for(_x: i32, _y: i32) -> Option<(i32, i32)> {
    None
}
