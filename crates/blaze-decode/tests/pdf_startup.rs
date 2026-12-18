//! Keep this test in its own process. Any earlier draw can hide the WinRT
//! startup race seen on Windows 11 ARM64 when prefetch workers start together.
#![cfg(windows)]

use blaze_decode::{pdf::Document, FitBox};
use std::sync::{Arc, Barrier};

#[test]
fn concurrent_first_pdf_draws() {
    const WORKERS: usize = 6;
    let bytes = Arc::new(include_bytes!("fixtures/pages.pdf").to_vec());
    let start = Barrier::new(WORKERS);
    std::thread::scope(|scope| {
        for _ in 0..WORKERS {
            scope.spawn(|| {
                start.wait();
                let doc = Document::open(Arc::clone(&bytes), None).unwrap();
                let page = doc
                    .decode(
                        0,
                        Some(FitBox {
                            max_width: 128,
                            max_height: 128,
                        }),
                    )
                    .unwrap();
                assert!(page.is_well_formed());
            });
        }
    });
}
