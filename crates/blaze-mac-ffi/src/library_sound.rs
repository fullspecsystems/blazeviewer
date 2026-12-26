//! The sound of a video in Apple Photos as the core's [`SoundSource`] (task #305). Photos hands its videos to
//! AVFoundation and to nobody else, so `BlazeLibrarySound` in `mac/Sources/BlazeViewerMac/LibrarySound.swift` reads
//! it, called by name through the Objective-C runtime on the job's own thread. ⚠ The class name and the selectors
//! must match the Swift file.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use blaze_app_core::transcription::SoundSource;
use objc2::msg_send;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSData, NSError, NSString};

pub struct LibrarySound {
    reader: Retained<AnyObject>,
    length: Option<Duration>,
}

// SAFETY: the Swift object only keeps an AVAsset and its tracks, which may be used on any thread, one at a time. The
// job makes it, uses it and drops it on its own.
unsafe impl Send for LibrarySound {}

impl LibrarySound {
    /// The video with this identifier, if all of it is on this Mac.
    pub fn open(photo: &str) -> Result<LibrarySound, String> {
        let gone = "Videos in Apple Photos can't be transcribed in this build";
        let cls = AnyClass::get(c"BlazeLibrarySound").ok_or(gone)?;
        autoreleasepool(|_| {
            // SAFETY: `+ (LibrarySound *)openPhoto:(NSString *)error:(NSError **)`: an object, or nil and an error.
            // `openFile` is the same.
            let opened: Result<Retained<AnyObject>, Retained<NSError>> = match pretend(photo) {
                None => unsafe { msg_send![cls, openPhoto: &*NSString::from_str(photo), error: _] },
                Some(file) => unsafe {
                    msg_send![cls, openFile: &*NSString::from_str(&file), error: _]
                },
            };
            let reader = opened.map_err(|e| e.localizedDescription().to_string())?;
            // SAFETY: `@property double seconds`.
            let seconds: f64 = unsafe { msg_send![&*reader, seconds] };
            let length = Duration::try_from_secs_f64(seconds).ok();
            Ok(LibrarySound {
                reader,
                length: length.filter(|l| !l.is_zero()),
            })
        })
    }
}

/// The file, when it's the pretend library that's open.
fn pretend(_photo: &str) -> Option<String> {
    #[cfg(any(debug_assertions, feature = "pretend-library"))]
    if crate::pretend_library::PretendLibrary::from_env().is_some() {
        return Some(crate::pretend_library::film(_photo, false));
    }
    None
}

impl SoundSource for LibrarySound {
    fn length(&self) -> Option<Duration> {
        self.length
    }

    fn read(
        &mut self,
        from: Duration,
        length: Duration,
        _cancel: &AtomicBool, // half a minute of it takes a few hundredths of a second
    ) -> Result<Vec<f32>, String> {
        autoreleasepool(|_| {
            let (from, length) = (from.as_secs_f64(), length.as_secs_f64());
            // SAFETY: `- (NSData *)readFrom:(double)length:(double)error:(NSError **)`: 32-bit samples of this
            // Mac's byte order, or nil and an error.
            let sound: Result<Retained<NSData>, Retained<NSError>> =
                unsafe { msg_send![&*self.reader, readFrom: from, length: length, error: _] };
            let sound = sound.map_err(|e| e.localizedDescription().to_string())?;
            let samples = sound.to_vec();
            let one = |b: &[u8]| f32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
            Ok(samples.chunks_exact(4).map(one).collect())
        })
    }
}
