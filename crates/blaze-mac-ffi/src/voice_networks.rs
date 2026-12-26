//! The two networks that tell speakers apart (task #307), run by Core ML: [`VoiceNetworks`] for the core.
//! `BlazeVoiceNetworks` in `mac/Sources/BlazeViewerMac/VoiceNetworks.swift` is called by name through the Objective-C
//! runtime, on the job's own thread. ⚠ The class name and the selectors must match the Swift file.

use std::path::Path;

use blaze_app_core::components::{Component, Kind};
use blaze_app_core::model_files::{ModelFile, ModelSet};
use blaze_app_core::speakers::turns::FRAMES;
use blaze_app_core::speakers::VoiceNetworks;
use objc2::msg_send;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSData, NSError, NSString};

/// pyannote's community-1, converted to Core ML by FluidInference. CC-BY-4.0, with credit to pyannote, WeSpeaker, BUT
/// Speech@FIT and FluidInference (`THIRD-PARTY-NOTICES.md`).
pub static MODELS: Component = Component {
    id: "speakers",
    kind: Kind::Data,
    needs: &[],
    set: ModelSet {
    folder: "speakers-community-1",
    address: "https://huggingface.co/FluidInference/speaker-diarization-coreml/resolve/7eab74f3463c736418d0eb10296261ae581146c9",
    files: &[
        ModelFile {
            path: "Segmentation.mlmodelc/analytics/coremldata.bin",
            size: 243,
            sha256: "64265f8e7ad41a5f68d630c15288c2499cca5892ad49e20096819cdeac004cdb",
            packed: None,
        },
        ModelFile {
            path: "Segmentation.mlmodelc/coremldata.bin",
            size: 812,
            sha256: "ea51481b8bd3e496ad3cf16f066ddaa37f20e8772eaac76b3393c28de20e06bc",
            packed: None,
        },
        ModelFile {
            path: "Segmentation.mlmodelc/metadata.json",
            size: 3_410,
            sha256: "88dbf0b07208fe142e1729c2b4c974ad3599fcb2ae5d5f18fce782b225384124",
            packed: None,
        },
        ModelFile {
            path: "Segmentation.mlmodelc/model.mil",
            size: 43_063,
            sha256: "d37e4ce30b406a6b34f765f769b9baed3178cc0c2b2e299c641daa43a052dd3f",
            packed: None,
        },
        ModelFile {
            path: "Segmentation.mlmodelc/weights/weight.bin",
            size: 5_959_360,
            sha256: "c3189a64946c75bc24fcb98afe89ad78c52bdbadfdf65e857fb1b81e2cc9fbb2",
            packed: None,
        },
        ModelFile {
            path: "Embedding.mlmodelc/analytics/coremldata.bin",
            size: 243,
            sha256: "8d6706436639b53830b4dbe8aaf9c9a843f7f582d63e16f3cb8bb7c6ccd58682",
            packed: None,
        },
        ModelFile {
            path: "Embedding.mlmodelc/coremldata.bin",
            size: 704,
            sha256: "4a705bac27d151d9642f37609296042a15602a42253039e0921dc9e75da7e004",
            packed: None,
        },
        ModelFile {
            path: "Embedding.mlmodelc/metadata.json",
            size: 2_818,
            sha256: "1854371eb6b438fb8aeac96afb45c999af7902581c06afdfcd7ff3cb1ce66be5",
            packed: None,
        },
        ModelFile {
            path: "Embedding.mlmodelc/model.mil",
            size: 78_432,
            sha256: "22fa958aef72a561c21f874a07cbdcd30fdf40ee961c0bc2fb67c119273b46d3",
            packed: None,
        },
        ModelFile {
            path: "Embedding.mlmodelc/weights/weight.bin",
            size: 13_412_288,
            sha256: "99356b2985b8d43880a657024d941d450b38820451ccff903f76ed4e52d1868b",
            packed: None,
        },
        ModelFile {
            path: "plda-parameters.json",
            size: 89_416,
            sha256: "38ee28d4269c076cef254ee760bbd811f0738a92e0f01f9699ad372828c5de8f",
            packed: None,
        },
        ModelFile {
            path: "xvector-transform.json",
            size: 177_499,
            sha256: "f7cd5cc16e63e2d89db052a23018ecfc47a311998ed1e9e39838fbac65048688",
            packed: None,
        },
    ],
},
};

pub struct CoreMl(Retained<AnyObject>);

impl CoreMl {
    /// From the folder with the files in [`MODELS`].
    pub fn open(folder: &Path) -> Result<CoreMl, String> {
        let gone = "Speakers can't be told apart in this build";
        let cls = AnyClass::get(c"BlazeVoiceNetworks").ok_or(gone)?;
        let folder = NSString::from_str(&folder.to_string_lossy());
        autoreleasepool(|_| {
            // SAFETY: `+ (BlazeVoiceNetworks *)openIn:(NSString *)error:(NSError **)`: an object, or nil and an error.
            let open: Result<Retained<AnyObject>, Retained<NSError>> =
                unsafe { msg_send![cls, openIn: &*folder, error: _] };
            open.map(CoreMl).map_err(why)
        })
    }
}

fn why(e: Retained<NSError>) -> String {
    e.localizedDescription().to_string()
}

fn data<T: Copy>(numbers: &[T]) -> Retained<NSData> {
    // SAFETY: only used with `f32` and arrays of them, which are plain bytes without gaps.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            numbers.as_ptr().cast::<u8>(),
            std::mem::size_of_val(numbers),
        )
    };
    NSData::with_bytes(bytes)
}

impl VoiceNetworks for CoreMl {
    fn who(&mut self, sound: &[f32]) -> Result<Vec<u8>, String> {
        autoreleasepool(|_| {
            let sound = data(sound);
            // SAFETY: `- (NSData *)whoIn:(NSData *)error:(NSError **)`: a byte for each moment, or nil and an error.
            let said: Result<Retained<NSData>, Retained<NSError>> =
                unsafe { msg_send![&*self.0, whoIn: &*sound, error: _] };
            said.map(|d| d.to_vec()).map_err(why)
        })
    }

    fn prints(&mut self, bands: &[f32], marked: &[[f32; FRAMES]]) -> Result<Vec<Vec<f32>>, String> {
        autoreleasepool(|_| {
            let (window, marks) = (data(bands), data(marked));
            // SAFETY: `- (NSData *)printsIn:(NSData *)marked:(NSData *)error:(NSError **)`: 32-bit numbers of this
            // Mac's byte order, or nil and an error.
            let found: Result<Retained<NSData>, Retained<NSError>> =
                unsafe { msg_send![&*self.0, printsIn: &*window, marked: &*marks, error: _] };
            let found = found.map_err(why)?.to_vec();
            let one = |b: &[u8]| f32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
            let numbers: Vec<f32> = found.chunks_exact(4).map(one).collect();
            let size = numbers.len() / marked.len().max(1);
            Ok(numbers
                .chunks_exact(size.max(1))
                .map(<[f32]>::to_vec)
                .collect())
        })
    }
}
