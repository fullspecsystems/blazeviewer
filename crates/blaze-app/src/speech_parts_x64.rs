//! **The speech engine's files for Windows x64** (tasks #305, #308), written by
//! `scripts/publish-speech-engine.ps1`: don't edit by hand. whisper.cpp 1.9.6, signed by us, packed with
//! `gzip -9n`, on our server in `components/speech-1.9.6-x64-2`. The app loads them only when every file matches this table and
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
        address: "https://downloads.blazeviewer.app/components/speech-1.9.6-x64-2",
        files: &[
            ModelFile {
                path: "blaze-speech.dll",
                size: 31_520,
                sha256: "dbd5798c0c187b9e7340ccbec617f63d694d19895ffcec055a94d0e8f950665d",
                packed: Some(Packed {
                    size: 17_228,
                    sha256: "bae777c0756056d29ecb870eb8fcbb3315b3102dd7fd3d1cbdf891879b66e04c",
                }),
            },
            ModelFile {
                path: "ggml-base.dll",
                size: 714_528,
                sha256: "232c625c9bcd9d33dcde5eb87a6c91db1a71c066281cdb7415875ac0f20b8d9b",
                packed: Some(Packed {
                    size: 305_934,
                    sha256: "c82586ba4546847ad3b225e0e389bd50eacd7b6a14be3dab0ccdffe6270a3386",
                }),
            },
            ModelFile {
                path: "ggml-cpu-alderlake.dll",
                size: 999_200,
                sha256: "b26d65643b78705720a3e58b13b4099091264cfb664286f6af88e0fd5b636dcb",
                packed: Some(Packed {
                    size: 344_497,
                    sha256: "185efcd4fd260d9b63c7892583a6d391ff35498e1811b047dff98f2f8518955e",
                }),
            },
            ModelFile {
                path: "ggml-cpu-cannonlake.dll",
                size: 1_044_256,
                sha256: "81760e0c71c4124cc065049ad2ad7803bc77944b2d987798b71e984ca0de91f5",
                packed: Some(Packed {
                    size: 363_394,
                    sha256: "ba53f42c80e57ec0387e4aee55a7e9ba450d35927f07bcc0220e7f50ab2ce50f",
                }),
            },
            ModelFile {
                path: "ggml-cpu-cascadelake.dll",
                size: 1_045_280,
                sha256: "133f8b50723743cf576a47a29d697eb79a0d2e096ee9b074cbeb3a77bd2853f2",
                packed: Some(Packed {
                    size: 364_950,
                    sha256: "9faade2c984eb0cbd25d7b24ae5dae4e8a4e695c2a02357d88bba9997eb622e6",
                }),
            },
            ModelFile {
                path: "ggml-cpu-haswell.dll",
                size: 1_000_224,
                sha256: "6f69850af90a25f0297dec9dc131e21332b9d06c7d9152b4206db20df68977a2",
                packed: Some(Packed {
                    size: 344_956,
                    sha256: "2117f3b07861469729384e89b1986e40f8ecb23de5e48c5921ec720c3a7a55d9",
                }),
            },
            ModelFile {
                path: "ggml-cpu-icelake.dll",
                size: 1_045_280,
                sha256: "4b93cf90cb96cf0e2110d091ddbbcdbb1aa52e7899469fb893c4a1bebe28baa4",
                packed: Some(Packed {
                    size: 364_950,
                    sha256: "cb8802aca327002b7ba9f81f492523d4902bedf51a97480823820f8bba8916c8",
                }),
            },
            ModelFile {
                path: "ggml-cpu-sandybridge.dll",
                size: 1_020_704,
                sha256: "1dc3a6a09be96a5e77fbdb2d1680401758305959ec655eb9a3ba5cfc79390eeb",
                packed: Some(Packed {
                    size: 352_091,
                    sha256: "645b6c0d000a3a10983426917fc43ca93708b2c7149559c744b12e0919b06b66",
                }),
            },
            ModelFile {
                path: "ggml-cpu-skylakex.dll",
                size: 1_044_256,
                sha256: "6a4bdb23ca413518823522ed12918f1d748552633db5718ed88f5fa3d9e0ca70",
                packed: Some(Packed {
                    size: 363_381,
                    sha256: "dbdbf4e9b2eb771e5588bc22a9f3fe4937c085f1c218cae507e289c337b8d9bf",
                }),
            },
            ModelFile {
                path: "ggml-cpu-sse42.dll",
                size: 858_400,
                sha256: "365d9489df47963113c80918a083ee28506aae2c4a0e80b937fe18d6655cad0a",
                packed: Some(Packed {
                    size: 305_813,
                    sha256: "38205edeb07d07911107d9f06e03e8dadce5a051afeaafd51b6d4701b844664b",
                }),
            },
            ModelFile {
                path: "ggml-cpu-x64.dll",
                size: 859_936,
                sha256: "32be164fa2194afe30cfe9435136b4f59cda56c50a23eea03d0b2372f095ca30",
                packed: Some(Packed {
                    size: 306_387,
                    sha256: "052c5ce743aee32647f1d099fa9d405673b7747183d640fec9a44387d19b2d6d",
                }),
            },
            ModelFile {
                path: "ggml.dll",
                size: 76_064,
                sha256: "c3fd2d9b3a6647e4ad49374ed00074842f5813a95e651dd109d9ed88f7c51723",
                packed: Some(Packed {
                    size: 35_935,
                    sha256: "881268fcdb53cadf1d13a293969dd6b7ccfe8c9ceb12d2f23951366e0eb2262f",
                }),
            },
            ModelFile {
                path: "parakeet.dll",
                size: 587_552,
                sha256: "09098d46d777e2d976e29855e4119a9702ff1e1d4e075aa159baa14a493f1cbc",
                packed: Some(Packed {
                    size: 135_844,
                    sha256: "81ca8f73c88829276966a0a38c0333ee5b8aa7b77c6a80c69e45b2512baa130c",
                }),
            },
            ModelFile {
                path: "whisper.dll",
                size: 1_329_440,
                sha256: "5eb815e14b00c675d665cab774dd91d0b06a0cda185d4324be15ffd031a8280c",
                packed: Some(Packed {
                    size: 311_552,
                    sha256: "e138320aa60910dc2259aac7c6b22209837806aa1064b20468a2e5e55f2fc39d",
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
        address: "https://downloads.blazeviewer.app/components/speech-1.9.6-x64-2",
        files: &[ModelFile {
            path: "ggml-vulkan.dll",
            size: 40_616_224,
            sha256: "52ab7743c27d41211c2f9e89cd140f98611b78df535d6589eb6036f5c0f69c85",
            packed: Some(Packed {
                size: 12_386_415,
                sha256: "9d4d9b01f4cf2a05c159c482861ffa5d0c320eb085f474f973b3b6621784f631",
            }),
        }],
    },
};
