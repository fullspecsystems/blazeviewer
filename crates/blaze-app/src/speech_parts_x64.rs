//! **The speech engine's files for Windows x64** (tasks #305, #308), written by
//! `scripts/publish-speech-engine.ps1`: don't edit by hand. whisper.cpp 1.9.6, signed by us, packed with
//! `gzip -9n`, on our server in `components/speech-1.9.6-x64-6`. The app loads them only when every file matches this table and
//! carries our signature.

use blaze_app_core::components::{Component, Kind};
use blaze_app_core::model_files::{ModelFile, ModelSet, Packed};

/// The interface `blaze-speech.dll` answers (`BS_INTERFACE`): the same as `blaze_speech::INTERFACE`, or this
/// engine can't be used by this Blaze.
pub const INTERFACE: u32 = 1;

/// whisper.cpp and ggml (the engine and its processor backends), and `blaze-speech.dll`, the only one the app loads.
pub static ENGINE: Component = Component {
    id: "speech-engine",
    kind: Kind::Code(INTERFACE),
    needs: &[],
    set: ModelSet {
        folder: "speech-1.9.6-x64",
        address: "https://downloads.blazeviewer.app/components/speech-1.9.6-x64-6",
        files: &[
            ModelFile {
                path: "blaze-speech.dll",
                size: 33_056,
                sha256: "67afb646e8624f60a3e1c3b62aec9db0f9044bba590e4ca22a7582578cde0c32",
                packed: Some(Packed {
                    size: 18_103,
                    sha256: "fbea3a8cb4c044cdc52c3366fc499d463a2a2158fe9c946142835f73971251dd",
                }),
            },
            ModelFile {
                path: "ggml-base.dll",
                size: 714_528,
                sha256: "6463660fb5c4650466be1f788ffafea5a3c1ce32240ff6a753c721606e75229c",
                packed: Some(Packed {
                    size: 305_924,
                    sha256: "9f7ed1cee9fabe5e8c053152dc9276fc8ab5b9efff7698fd54f091c9a0f5f07b",
                }),
            },
            ModelFile {
                path: "ggml-cpu-alderlake.dll",
                size: 999_200,
                sha256: "310735090995c80bceaea04c1ae71b6eb73491dc929e59fdc8632832f46c98ea",
                packed: Some(Packed {
                    size: 344_493,
                    sha256: "be8237546d7306d59d38004297d796f52d0d8569d366092d8398799b50f1eb15",
                }),
            },
            ModelFile {
                path: "ggml-cpu-cannonlake.dll",
                size: 1_044_256,
                sha256: "1b85c54119e6861ed66328174760bf483ed0b89d308c2bbd1e06af923cf81fb9",
                packed: Some(Packed {
                    size: 363_395,
                    sha256: "64e746f0b51afdd45670e38258843b0b347ba95581d9fead81328ecde381a087",
                }),
            },
            ModelFile {
                path: "ggml-cpu-cascadelake.dll",
                size: 1_045_280,
                sha256: "dfed8a8e14164ff8dfddf66133957e76c6ace44e8b427fecf32832e0dd4809aa",
                packed: Some(Packed {
                    size: 364_954,
                    sha256: "3869d843caafe1dc2d513b7fa73d4d1ab795dd2a004e17699bae609584070ae4",
                }),
            },
            ModelFile {
                path: "ggml-cpu-haswell.dll",
                size: 1_000_224,
                sha256: "c30881af316505ff56cfcb700fe3ab1fd00be627b14b2cd0ec27af1177434f41",
                packed: Some(Packed {
                    size: 344_952,
                    sha256: "d32a42fd9b3950650b69ce3cef9a4ef3e512be542efed5ee1ce41f04c6fa0d8e",
                }),
            },
            ModelFile {
                path: "ggml-cpu-icelake.dll",
                size: 1_045_280,
                sha256: "a4626490458a4af010130bfbe477c7ec341a6313492e4f0a6c464ac7a8dad126",
                packed: Some(Packed {
                    size: 364_941,
                    sha256: "d917dd841aee5c76c85b90279e46535a282058ae48aa21c4e1a8ccaf6e8eda95",
                }),
            },
            ModelFile {
                path: "ggml-cpu-sandybridge.dll",
                size: 1_020_704,
                sha256: "65a0d769e9502328b305e5d6debd177323e382901974fed10bedc7872f819915",
                packed: Some(Packed {
                    size: 352_085,
                    sha256: "5cd537f5a3f5bd0efb1c3bf581c759c740b784dcc1e4b5b95fd94b22be7d6de2",
                }),
            },
            ModelFile {
                path: "ggml-cpu-skylakex.dll",
                size: 1_044_256,
                sha256: "d4b3f6af4c0fb1ced504ffc5faa6b9233d9bae9437f5c5a64f367e25081d0f22",
                packed: Some(Packed {
                    size: 363_379,
                    sha256: "0143d328daebbb56e85035197948e3206a7b1d69201693b4631d8047a9f82913",
                }),
            },
            ModelFile {
                path: "ggml-cpu-sse42.dll",
                size: 858_400,
                sha256: "1a0b95e7700addbb08ce52710d3a25740d808e487c941f1143564cfb2c282e53",
                packed: Some(Packed {
                    size: 305_807,
                    sha256: "062100997e7f9f3e4a5b1356143a4e464f07e8b0c2d40d9baca04790c0c33e7c",
                }),
            },
            ModelFile {
                path: "ggml-cpu-x64.dll",
                size: 859_936,
                sha256: "0af70310ccea81f0216560b3752c50fad3b9b786f2764de3d1fc5660ad4e9d0c",
                packed: Some(Packed {
                    size: 306_392,
                    sha256: "073e8c030d15cc4d2b2a4269d4dcc7a2facaaf504b5c4b29c6fa907fc530d93b",
                }),
            },
            ModelFile {
                path: "ggml-silero-v6.2.0.bin",
                size: 885_098,
                sha256: "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987",
                packed: Some(Packed {
                    size: 823_590,
                    sha256: "4cb487a6851e851ed1d29c3db77dc87da4a150aa32161ff46544f173127e8794",
                }),
            },
            ModelFile {
                path: "ggml.dll",
                size: 76_064,
                sha256: "50d81777bcd3ca1fa8b52a7dfbb319ef5e758722e8ba3269b86c80126eec6315",
                packed: Some(Packed {
                    size: 35_937,
                    sha256: "251c90a4ae1f5a6d5ffc326dd3784562cb4fa2b5c36b36379f3f2854167f0b9c",
                }),
            },
            ModelFile {
                path: "parakeet.dll",
                size: 587_552,
                sha256: "9b087d8399239b4373dbb5c1154b683af955155951bb3b67fcf43c3eb7ef57f8",
                packed: Some(Packed {
                    size: 135_843,
                    sha256: "2395956bc5eb3c0f763e4be9c00619887f689bb5688130bbf39aa56cbe7613ec",
                }),
            },
            ModelFile {
                path: "whisper.dll",
                size: 1_329_440,
                sha256: "d201986f3389f3ac6aa895c4ca9596d231177f7727b1a355881f331a730adab8",
                packed: Some(Packed {
                    size: 311_554,
                    sha256: "b953cb7a84adc8fd95f018343d892eacbbd2ab3e5f26c37091d5d75bcf44c1d6",
                }),
            },
        ],
    },
};
/// ggml's Vulkan backend, for the models that run on the graphics card. In the engine's folder, where ggml finds
/// its backends.
pub static GPU: Component = Component {
    id: "speech-gpu",
    kind: Kind::Code(INTERFACE),
    needs: &["speech-engine"],
    set: ModelSet {
        folder: "speech-1.9.6-x64",
        address: "https://downloads.blazeviewer.app/components/speech-1.9.6-x64-6",
        files: &[ModelFile {
            path: "ggml-vulkan.dll",
            size: 40_616_224,
            sha256: "897dc4739fcf894a3cdfb1edd4a711131cd9d04ad1b2ea3250940e3edaee22a5",
            packed: Some(Packed {
                size: 12_386_403,
                sha256: "126d8bac9183e0bd132a37edd086dba9629b39b439f07e94025ded9c77b4b87b",
            }),
        }],
    },
};
