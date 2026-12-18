//! Exercise the real winit executable without a display or settings directory.
#![cfg(all(target_os = "linux", feature = "linux-pdf"))]

use blaze_decode::pdf::{
    text::TextError,
    text_helper::{deadline, Helper},
};
use std::sync::{atomic::AtomicBool, Arc};

#[test]
fn linux_helper_reads_text_and_reports_copy_restrictions() {
    let mut helper = Helper::new(
        env!("CARGO_BIN_EXE_blazeviewer").into(),
        vec!["--pdf-text-helper".into()],
    );
    let cancel = AtomicBool::new(false);
    let plain =
        Arc::new(include_bytes!("../../blaze-decode/tests/fixtures/text/one-space.pdf").to_vec());
    let restricted = Arc::new(
        include_bytes!("../../blaze-decode/tests/fixtures/text/encrypted-no-copy.pdf").to_vec(),
    );
    let read = |helper: &mut Helper, bytes: &Arc<Vec<u8>>| {
        let (result, timing) = helper.read(bytes, 0, &[], &cancel, deadline());
        assert!(!timing.failed);
        result
    };
    assert_eq!(read(&mut helper, &plain).unwrap().text, "Test document");
    assert_eq!(read(&mut helper, &restricted), Err(TextError::NotAllowed));
    assert_eq!(helper.started, 1);
    helper.stop();
    assert_eq!(read(&mut helper, &plain).unwrap().text, "Test document");
    assert_eq!(helper.started, 2);
}
