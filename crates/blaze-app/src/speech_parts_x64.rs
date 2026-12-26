//! **The speech engine's files for Windows x64** (tasks #305, #308), written by
//! `scripts/publish-speech-engine.ps1`: don't edit by hand. whisper.cpp 1.9.6, signed by us, packed with
//! `gzip -9n`, on our server in `components/speech-1.9.6-x64-1`. The app loads them only when every file matches this table and
//! carries our signature.

use blaze_app_core::components::{Component, Kind};
use blaze_app_core::model_files::{ModelFile, ModelSet, Packed};

/// whisper.cpp and ggml: the engine and its processor backends.
pub static ENGINE: Component = Component {
    id: "speech-engine",
    kind: Kind::Code,
    needs: &[],
    set: ModelSet {
        folder: "speech-1.9.6-x64",
        address: "https://downloads.blazeviewer.app/components/speech-1.9.6-x64-1",
        files: &[
            ModelFile {
                path: "ggml-base.dll",
                size: 714_528,
                sha256: "62335cfc2fb8cdbbb25113b1fd8db37c940a128b19a6751171feb44232ebdcfa",
                packed: Some(Packed {
                    size: 305_939,
                    sha256: "c28ce92361a62272170a0d49643a9aeeea9a02f62333a0e7b299920cb3bef8eb",
                }),
            },
            ModelFile {
                path: "ggml-cpu-alderlake.dll",
                size: 999_200,
                sha256: "99b81f85e78dd69e6f164c22a47bde1e2e59ad23d0d54912b1db9d6c88cc657c",
                packed: Some(Packed {
                    size: 344_498,
                    sha256: "8192e8b8afe6a400dc9ff61550ca4bed304d00a217d874566a7da0ed6f667d44",
                }),
            },
            ModelFile {
                path: "ggml-cpu-cannonlake.dll",
                size: 1_044_256,
                sha256: "962a598915484a07b8f75d706e839917388f472b0c858cf5b943241032d828a0",
                packed: Some(Packed {
                    size: 363_395,
                    sha256: "b7f9266264f84fc59ee2c0c4780004382bfc5c9f1d1f8d3b78aa33451c544faa",
                }),
            },
            ModelFile {
                path: "ggml-cpu-cascadelake.dll",
                size: 1_045_280,
                sha256: "9905897cc755ec5037d101aeb3ba25fffa5c0d8f99db17cbcd4827afe0f1f9d1",
                packed: Some(Packed {
                    size: 364_954,
                    sha256: "e1d283cad78174ff5a6dbec458e24a5f2c69533ffdd70143c7f06409d84e537a",
                }),
            },
            ModelFile {
                path: "ggml-cpu-haswell.dll",
                size: 1_000_224,
                sha256: "4ce88a68f1f24a67c508203f30e8f1edfca0bccb743d450f542318000b089cf2",
                packed: Some(Packed {
                    size: 344_955,
                    sha256: "8317d7833122b707c106cd9d73e33ed6759e29180431d5c380a78dff3903ec0f",
                }),
            },
            ModelFile {
                path: "ggml-cpu-icelake.dll",
                size: 1_045_280,
                sha256: "8254d5ede3f3f4d386791e686ea59a03e76d657c3d3028c4a161a2b594dea047",
                packed: Some(Packed {
                    size: 364_947,
                    sha256: "e394a44f793828742d4ad3e7b7d3d0950263ffd0d7a9b9b519b48be6ea29a50c",
                }),
            },
            ModelFile {
                path: "ggml-cpu-sandybridge.dll",
                size: 1_020_704,
                sha256: "8e728eb530b41f9e60ded8caf9d0356f9fe1ab3d26b90f33c73a2c5e939506e3",
                packed: Some(Packed {
                    size: 352_087,
                    sha256: "3cb98e441a6c26998a99f09f4e6417a52fc207a930842e387cd9a24d186cca0d",
                }),
            },
            ModelFile {
                path: "ggml-cpu-skylakex.dll",
                size: 1_044_256,
                sha256: "a4a29ea33693eba60f926338e24169573bd80cfb2187c08d44cd6466e38b17d6",
                packed: Some(Packed {
                    size: 363_384,
                    sha256: "bdaf2a37c6d1e2179aaafd1566cd1a870f173cd28b83751f60568125022923c8",
                }),
            },
            ModelFile {
                path: "ggml-cpu-sse42.dll",
                size: 858_400,
                sha256: "f42b6f8a4963b36aa5fc6cb0447802c69aedc912eb184276d623ca82dad3ab55",
                packed: Some(Packed {
                    size: 305_814,
                    sha256: "51c0764077daabfc92b0f3970dac366a23a200a81bac46f1c08def9bdaf10c12",
                }),
            },
            ModelFile {
                path: "ggml-cpu-x64.dll",
                size: 859_936,
                sha256: "3aeb6f82b367708faa3d9d626a3a2896087c4213478c4760ef64c0329b5a3eb4",
                packed: Some(Packed {
                    size: 306_388,
                    sha256: "3aeb61bf373db92f3037297334faa5f5eb3549c5727b4e028e8e46b747248b6f",
                }),
            },
            ModelFile {
                path: "ggml.dll",
                size: 76_064,
                sha256: "8fc3efeaa70037cf0de5dfd05a53c488038d23d1a28645c8efae1b8466973edb",
                packed: Some(Packed {
                    size: 35_936,
                    sha256: "8a2d1ed18ac4c503e5d587abc57bb8f122bdef7ba5efc450eab1aec332a2acf3",
                }),
            },
            ModelFile {
                path: "parakeet.dll",
                size: 587_552,
                sha256: "09157c8f9c3f791211b8c02424bae1d70209654b53775e10ce8c2baa890ce07a",
                packed: Some(Packed {
                    size: 135_840,
                    sha256: "d586e12981f1b7aafa54e8019559f0b41150af2bb41dc73efcf92fa758a2c712",
                }),
            },
            ModelFile {
                path: "whisper.dll",
                size: 1_329_440,
                sha256: "e0317a37473d7d1bbbf0b5b48978ff6dd488213602fdfb33e13866cb93300438",
                packed: Some(Packed {
                    size: 311_557,
                    sha256: "d2687dae53e47b47fe82bde916dc2bf86eefa7b9a3ab02211ac53505e845d97f",
                }),
            },
        ],
    },
};
/// ggml's Vulkan backend, for the models that run on the graphics card. In the engine's folder, where ggml finds
/// its backends.
pub static GPU: Component = Component {
    id: "speech-gpu",
    kind: Kind::Code,
    needs: &["speech-engine"],
    set: ModelSet {
        folder: "speech-1.9.6-x64",
        address: "https://downloads.blazeviewer.app/components/speech-1.9.6-x64-1",
        files: &[ModelFile {
            path: "ggml-vulkan.dll",
            size: 40_616_224,
            sha256: "f32d63bcdec323f85c9843b074ddf135ae91757a13f3aa395f5efac5e24b9f86",
            packed: Some(Packed {
                size: 12_386_414,
                sha256: "8c51cf72153870a6e6311df0b0dca557bb70d06476eda9f6724675469f494956",
            }),
        }],
    },
};
