//! Fuzz Blaze's fork of pdftext (task #182), the reader behind PDF text selection on Windows:
//! arbitrary bytes, read under the same budget the app sets, must never panic, overflow the stack,
//! hang or allocate far past the budget. The fork is platform-independent, so this runs where
//! libFuzzer runs best (the Mac, Linux), although the app reads it only on Windows.
//!
//! Seed the corpus with `crates/blaze-decode/tests/fixtures/text/*.pdf`. A panic is a bug even though
//! the app catches it; a stack overflow or an aborted allocation would end the app. Run with
//! `-rss_limit_mb=1536 -timeout=20`: the read's own budget is 384 MiB and five seconds.
#![no_main]

use libfuzzer_sys::fuzz_target;
use std::sync::Arc;
use std::time::Duration;

fuzz_target!(|data: &[u8]| {
    let bytes = Arc::new(data.to_vec());
    let budget = pdftext::Budget {
        bytes: 384 << 20,
        work: 30_000_000,
        time: Some(Duration::from_secs(5)),
        cancel: None,
    };
    let _ = pdftext::metered(budget, || {
        let Ok(doc) = pdftext::Document::open_shared(bytes, &[]) else {
            return;
        };
        let _ = doc.copy_allowed();
        for index in 0..3 {
            let Some(page) = doc.page(index) else { break };
            let _ = (page.crop_box(), page.rotation());
            let mut limits = pdftext::Limits {
                operators: 4_000_000,
                letters: 150_000,
                decoded_bytes: 128 << 20,
                cancel: None,
            };
            let _ = page.content_limited(&mut limits);
        }
    });
});
