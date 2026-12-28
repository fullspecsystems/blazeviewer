//! **The speech engine's files for Windows x64** (tasks #305, #308), written by
//! `scripts/publish-speech-engine.ps1`: don't edit by hand. whisper.cpp 1.9.6, signed by us, packed with
//! `gzip -9n`, on our server in `components/speech-1.9.6-x64-5`. The app loads them only when every file matches this table and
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
        address: "https://downloads.blazeviewer.app/components/speech-1.9.6-x64-5",
        files: &[
            ModelFile {
                path: "blaze-speech.dll",
                size: 32_544,
                sha256: "9ec6522f69238d34c5e4091644bc6bfea19612ad1535a9aced8490d4b55d786c",
                packed: Some(Packed {
                    size: 17_858,
                    sha256: "f9cc4db40044ed3e42a783d74757941fe19c8c69ede789d49551efa2a3e35ae2",
                }),
            },
            ModelFile {
                path: "ggml-base.dll",
                size: 714_528,
                sha256: "537ebdb344f19009c5c3512485d05ce2c52c81ca4610d1b7008de36c80e56474",
                packed: Some(Packed {
                    size: 305_927,
                    sha256: "c815b648568bb3bbeaa8bd2cc0b2cd812da29974f971bc72556de0e40724f8db",
                }),
            },
            ModelFile {
                path: "ggml-cpu-alderlake.dll",
                size: 999_200,
                sha256: "3057b88ff741d251fe713a9ca12d30aac9657be7e71c0f9fa8dc1534ee7b77c2",
                packed: Some(Packed {
                    size: 344_496,
                    sha256: "1dccfe4093a27f983db677370bfc4c8a6496b1d3dc3fcf797a91687f8fa1f4b8",
                }),
            },
            ModelFile {
                path: "ggml-cpu-cannonlake.dll",
                size: 1_044_256,
                sha256: "b8b961f589832c1ccfff8a5faac209c9f6009b6c1d0564edb536210833d2789a",
                packed: Some(Packed {
                    size: 363_398,
                    sha256: "8b4e3b0c940e5d26f5d26f1dcd43b8f1c5dc3aab33951e2b5eeac69faa912455",
                }),
            },
            ModelFile {
                path: "ggml-cpu-cascadelake.dll",
                size: 1_045_280,
                sha256: "1c6cb4607ab7e8fe38ae5fd4c43f2906ac52699a71d379807edaff34d1a4cba3",
                packed: Some(Packed {
                    size: 364_953,
                    sha256: "dfbe28d10ba65ef49237853dbb0f5d0a0b6cb6288ae57cab3b9524866424085e",
                }),
            },
            ModelFile {
                path: "ggml-cpu-haswell.dll",
                size: 1_000_224,
                sha256: "0526b94467480604b78469daa726ce22056e68aa376e0b4f5a93ef2d70e29e3e",
                packed: Some(Packed {
                    size: 344_952,
                    sha256: "7a33afc3aed620344f2fe1e0ad0be84381f494a305fdba7e89573bcff47248ba",
                }),
            },
            ModelFile {
                path: "ggml-cpu-icelake.dll",
                size: 1_045_280,
                sha256: "55be6de7932045013724a65a2c663f3f7f65b2e0e9a848dd255e2623136640f0",
                packed: Some(Packed {
                    size: 364_950,
                    sha256: "82dedb066721d3302fb0e2dd87f657184df8a3b17eab055d08f8d1b431e4acb8",
                }),
            },
            ModelFile {
                path: "ggml-cpu-sandybridge.dll",
                size: 1_020_704,
                sha256: "24999412092bf641673c4a21a324fc41213ac77aeb7928a54b1103fd84c0a2a1",
                packed: Some(Packed {
                    size: 352_083,
                    sha256: "d34c51a9e0a95b17f594865f40c4a68355cac4a3c9697bd18a365c8932ff2c70",
                }),
            },
            ModelFile {
                path: "ggml-cpu-skylakex.dll",
                size: 1_044_256,
                sha256: "fe8a7feaefa6efe063de42d827d5bafeb9963747e07aaa809410793b6ebd3959",
                packed: Some(Packed {
                    size: 363_378,
                    sha256: "d4184c210cdebd3ba07eaa139b7962dd5b118811b1d329d7f78dd6036ef038c0",
                }),
            },
            ModelFile {
                path: "ggml-cpu-sse42.dll",
                size: 858_400,
                sha256: "f907bfdb8aa5766d14eaca5ffa4111e2d61d451012e58762cac57327726fae44",
                packed: Some(Packed {
                    size: 305_804,
                    sha256: "46989a413708e90bbe4c2d3e63842e0c79cd906f3604a8e449dde6591995e69c",
                }),
            },
            ModelFile {
                path: "ggml-cpu-x64.dll",
                size: 859_936,
                sha256: "f0d6b7f472e0fe9792cede238ecd0cf6ed6982d6295b881b59af471001b57bba",
                packed: Some(Packed {
                    size: 306_388,
                    sha256: "7df7ae81f0d3dbb1ee3bf680833e2381705690c54f297b482b6f36f539527ea1",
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
                sha256: "6991f6046206ff7488c9f1ac70418946223b03321cf015ad3a32949377717499",
                packed: Some(Packed {
                    size: 35_936,
                    sha256: "9f68d77803314bc0282eaa6808807b9db761a17d3db9b3418dc7ff316036dc47",
                }),
            },
            ModelFile {
                path: "parakeet.dll",
                size: 587_552,
                sha256: "08ef65bd3aa714b48dc593bfd5408f2feec278db6ed92bcb9c6075c1c8f1b33d",
                packed: Some(Packed {
                    size: 135_836,
                    sha256: "c0e4f38dacc206344f85acf82d206260208cb624fcbfe118c0df8cb76f81cce7",
                }),
            },
            ModelFile {
                path: "whisper.dll",
                size: 1_329_440,
                sha256: "aab171509b8a6f8272d046a8b4189a45017a862eec6fc129536214ccb306c11c",
                packed: Some(Packed {
                    size: 311_555,
                    sha256: "0e17908699af47f109c542e07af3a69bbe75d839e7516eb1292c081b608bbdd8",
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
        address: "https://downloads.blazeviewer.app/components/speech-1.9.6-x64-5",
        files: &[ModelFile {
            path: "ggml-vulkan.dll",
            size: 40_616_224,
            sha256: "c86eb5b8e3f6d3e526e4753dd7658d3fa0cffa15f490ebc63f91babe87f620bd",
            packed: Some(Packed {
                size: 12_386_406,
                sha256: "fe2a438883600bdee0a2f07adaa19e000fe018dee602c6a5763d2dc958f19df8",
            }),
        }],
    },
};
