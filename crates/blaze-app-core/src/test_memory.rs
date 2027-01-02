//! A limit on what the tests of this crate may use. On 2026-12-22 a test program reached 534 GB on the
//! owner's computer: a deliberate mistake that made a loop endless, whose time limit had ended only the
//! shell around it. Finding out which test that was took hours. So a run that goes too far ends here,
//! and says who it was.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// All tests together. A normal run stays far below.
const MOST: usize = 6 << 30;

static USED: AtomicUsize = AtomicUsize::new(0);
/// The most that was used at once since [`begins`], for `book/attack_tests.rs`.
static PEAK: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn begins() -> usize {
    let used = USED.load(Ordering::Relaxed);
    PEAK.store(used, Ordering::Relaxed);
    used
}

pub(crate) fn peak() -> usize {
    PEAK.load(Ordering::Relaxed)
}
static STOPPING: AtomicBool = AtomicBool::new(false);

struct Limited;

fn more(size: usize) {
    let used = USED.fetch_add(size, Ordering::Relaxed) + size;
    PEAK.fetch_max(used, Ordering::Relaxed);
    if used > MOST && !STOPPING.swap(true, Ordering::Relaxed) {
        let thread = std::thread::current();
        eprintln!(
            "the tests use {} GB, and `{}` asked for the last of it: stopped",
            used >> 30,
            thread.name().unwrap_or("a worker thread"),
        );
        std::process::abort();
    }
}

// SAFETY: the system's own allocator does the work. This only counts.
unsafe impl GlobalAlloc for Limited {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        more(layout.size());
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        more(layout.size());
        System.alloc_zeroed(layout)
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        USED.fetch_sub(layout.size(), Ordering::Relaxed);
        System.dealloc(at, layout)
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        more(size);
        USED.fetch_sub(layout.size(), Ordering::Relaxed);
        System.realloc(at, layout, size)
    }
}

#[global_allocator]
static LIMITED: Limited = Limited;

/// Only for the test below, in a program of its own.
#[test]
#[ignore = "ends the whole run"]
fn runs_away() {
    let mut all = Vec::new();
    loop {
        // Never written to, so it costs nothing.
        all.push(Vec::<u8>::with_capacity(1 << 30));
    }
}

#[test]
fn a_test_that_runs_away_is_stopped_and_named() {
    let me = std::env::current_exe().unwrap();
    let run = std::process::Command::new(me)
        .args(["--exact", "test_memory::runs_away", "--ignored"])
        .arg("--nocapture")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success());
    assert!(said.contains("`test_memory::runs_away` asked"), "{said}");
}
