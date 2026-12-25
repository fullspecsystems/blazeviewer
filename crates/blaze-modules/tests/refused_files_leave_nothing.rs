//! libopenmpt refuses a file by throwing. MSVC frees what was made until then only with `/EHs`
//! (build.rs), and says nothing when it's missing. In a file of its own, so that no other test's
//! memory is counted.
#![cfg(all(windows, feature = "openmpt"))]

use std::ffi::c_void;

/// `PROCESS_MEMORY_COUNTERS`.
#[repr(C)]
#[derive(Default)]
struct Counters {
    size: u32,
    faults: u32,
    /// Working sets and pools, then the pagefile's: what the process has allocated, and its peak.
    sizes: [usize; 8],
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn K32GetProcessMemoryInfo(process: *mut c_void, to: *mut Counters, size: u32) -> i32;
}

fn allocated() -> usize {
    let size = std::mem::size_of::<Counters>() as u32;
    let mut counters = Counters {
        size,
        ..Counters::default()
    };
    // SAFETY: the structure is Windows' own, with its size.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    assert_ne!(ok, 0);
    counters.sizes[6]
}

#[test]
fn refused_files_leave_nothing() {
    let refuse = |times| {
        for _ in 0..times {
            assert!(blaze_modules::Module::open(&[7; 5000]).is_err());
        }
    };
    refuse(50); // what's made once
    let before = allocated();
    refuse(500);
    let more = allocated().saturating_sub(before);
    println!("{more} bytes more after 500 refused files");
    assert!(more < 4 << 20, "{more} bytes more after 500 refused files");
}
