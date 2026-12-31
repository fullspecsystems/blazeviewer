//! A stand-in for a screen reader that works inside the program, as NVDA and JAWS do: whenever Windows says that something about a button changed, it asks
//! that button at once for its words and its state. `toolbar.ps1 -Case reader` loads it into its own test window's program only.
//! Build: rustc -O --crate-type cdylib reader.rs
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
#[link(name = "user32")]
extern "system" {
    fn GetClassNameW(h: *mut c_void, s: *mut u16, n: i32) -> i32;
    fn SendMessageW(h: *mut c_void, m: u32, w: usize, l: isize) -> isize;
    fn SetPropW(h: *mut c_void, name: *const u16, value: *mut c_void) -> i32;
    fn GetAncestor(h: *mut c_void, which: u32) -> *mut c_void;
}
static ASKED: AtomicU32 = AtomicU32::new(0);

#[no_mangle]
pub extern "system" fn OnChange(
    _: *mut c_void,
    _event: u32,
    h: *mut c_void,
    _object: i32,
    _child: i32,
    _: u32,
    _: u32,
) {
    let mut class = [0u16; 32];
    // SAFETY: a window's class name, words and state, asked for in its own program and on its own thread.
    unsafe {
        let n = GetClassNameW(h, class.as_mut_ptr(), 32).max(0) as usize;
        if String::from_utf16_lossy(&class[..n]) != "Button" {
            return;
        }
        let mut words = [0u16; 200];
        SendMessageW(h, 0x000D, 200, words.as_mut_ptr() as isize); // WM_GETTEXT
        SendMessageW(h, 0x00F0, 0, 0); // BM_GETCHECK
                                       // How often it has asked, for the test to read.
        let name: Vec<u16> = "ReaderAsked\0".encode_utf16().collect();
        let count = ASKED.fetch_add(1, Ordering::Relaxed) + 1;
        SetPropW(
            GetAncestor(h, 2),
            name.as_ptr(),
            count as usize as *mut c_void,
        );
    }
}
