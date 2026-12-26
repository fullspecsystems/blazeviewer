//! The sound of a video in Apple Photos as the core's [`SoundSource`] (task #305). Photos hands its videos to
//! AVFoundation and to nobody else, so `BlazeLibrarySound` in `mac/Sources/BlazeViewerMac/LibrarySound.swift` reads
//! it, called by name through the Objective-C runtime on the job's own thread. ⚠ The class names and the selectors
//! must match the Swift file.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use blaze_app_core::app_core_impl::transcription::{NoSound, SoundAccess};
use blaze_app_core::transcription::SoundSource;
use objc2::msg_send;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSData, NSError, NSString};

/// So long without a word from Photos or iCloud, and nothing will come any more.
const SILENCE: Duration = Duration::from_secs(30);
/// How often to look whether the sound is still wanted.
const LOOK: Duration = Duration::from_millis(50);
/// `LibrarySound.inCloud`.
const IN_CLOUD: isize = 2;

pub struct LibrarySound {
    reader: Retained<AnyObject>,
    length: Option<Duration>,
}

// SAFETY: the Swift object only keeps an AVAsset and its tracks, which may be used on any thread. The job makes it, uses
// it and drops it on its own.
unsafe impl Send for LibrarySound {}

/// The sound of the video with this identifier. One that's only in iCloud is streamed if it may be.
pub fn open(photo: &str, how: &SoundAccess) -> Result<Box<dyn SoundSource>, NoSound> {
    let gone = || "Videos in Apple Photos can't be transcribed in this build".to_string();
    let cls = AnyClass::get(c"BlazeLibrarySound").ok_or_else(gone)?;
    let ask = |network: bool| {
        autoreleasepool(|_| {
            // SAFETY: `+ (BlazeLibraryWork *)openPhoto:(NSString *)network:(BOOL)`, and `openFile` with a path.
            let work: Retained<AnyObject> = match pretend(photo) {
                None => unsafe {
                    msg_send![cls, openPhoto: &*NSString::from_str(photo), network: network]
                },
                Some(file) => unsafe {
                    msg_send![cls, openFile: &*NSString::from_str(&file), network: network]
                },
            };
            let reader = wait(&work, how.stop, SILENCE)?;
            // SAFETY: `@property double seconds`.
            let seconds: f64 = unsafe { msg_send![&*reader, seconds] };
            let length = Duration::try_from_secs_f64(seconds).ok();
            let length = length.filter(|l| !l.is_zero());
            Ok(LibrarySound { reader, length })
        })
    };
    let sound = match ask(false) {
        Err(NoSound::InCloud) if how.fetch => {
            (how.fetching)();
            ask(true)
        }
        here => here,
    };
    Ok(Box::new(sound?))
}

/// What comes of a `BlazeLibraryWork`, unless it's no longer wanted or nothing comes for too long.
fn wait(
    work: &AnyObject,
    stop: &AtomicBool,
    silence: Duration,
) -> Result<Retained<AnyObject>, NoSound> {
    let (mut signs, mut heard) = (0, Instant::now());
    // SAFETY: `- (BOOL)waitFor:(double)`, `@property NSInteger signs` and `- (void)leave`.
    while !unsafe { msg_send![work, waitFor: LOOK.as_secs_f64()] } {
        let now: isize = unsafe { msg_send![work, signs] };
        if now != signs {
            (signs, heard) = (now, Instant::now());
        }
        let stopped = stop.load(Ordering::Acquire);
        if stopped || heard.elapsed() > silence {
            let _: () = unsafe { msg_send![work, leave] };
            return Err("Photos didn't answer".to_string().into());
        }
    }
    // SAFETY: `- (NSObject *)result:(NSError **)`: an object, or nil and an error.
    let found: Result<Retained<AnyObject>, Retained<NSError>> =
        unsafe { msg_send![work, result: _] };
    found.map_err(|e| match e.code() {
        IN_CLOUD if e.domain().to_string() == "BlazeLibrarySound" => NoSound::InCloud,
        _ => e.localizedDescription().to_string().into(),
    })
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
        cancel: &AtomicBool,
    ) -> Result<Vec<f32>, String> {
        autoreleasepool(|_| {
            let (from, length) = (from.as_secs_f64(), length.as_secs_f64());
            // SAFETY: `- (BlazeLibraryWork *)readFrom:(double)length:(double)`, which finds an NSData of 32-bit samples
            // of this Mac's byte order.
            let work: Retained<AnyObject> =
                unsafe { msg_send![&*self.reader, readFrom: from, length: length] };
            let sound = wait(&work, cancel, SILENCE).map_err(|e| e.to_string())?;
            let sound = sound.downcast::<NSData>().map_err(|_| "no sound came")?;
            let samples = sound.to_vec();
            let one = |b: &[u8]| f32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
            Ok(samples.chunks_exact(4).map(one).collect())
        })
    }
}
