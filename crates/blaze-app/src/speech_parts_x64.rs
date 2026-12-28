//! **The speech engine's files for Windows x64** (tasks #305, #308), written by
//! `scripts/publish-speech-engine.ps1`: don't edit by hand. whisper.cpp 1.9.6, signed by us, packed with
//! `gzip -9n`, on our server in `components/speech-1.9.6-x64-4`. The app loads them only when every file matches this table and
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
        address: "https://downloads.blazeviewer.app/components/speech-1.9.6-x64-4",
        files: &[
            ModelFile {
                path: "blaze-speech.dll",
                size: 32_032,
                sha256: "a60d67cae660852294af98faa1fa6719637b3e7052077f6937473a6c6d41893a",
                packed: Some(Packed {
                    size: 17_477,
                    sha256: "57e5d97903f226f6ef732baf1f7cb0862bac9e029ededa2eb6208bfdfddf8d93",
                }),
            },
            ModelFile {
                path: "ggml-base.dll",
                size: 714_528,
                sha256: "453511977b64aa01988dc49ec8e452a7b8de5bd2f3f0576d8179af8ac2d0020d",
                packed: Some(Packed {
                    size: 305_930,
                    sha256: "3c1fa3ff64caee17bd6c7b7dfa7a49cd7aaffeeac6adb3fe4b5809ecde7d564a",
                }),
            },
            ModelFile {
                path: "ggml-cpu-alderlake.dll",
                size: 999_200,
                sha256: "d5c7ba4e191c7407886b9526795f45c00587499aa100b942e0392b441dce6047",
                packed: Some(Packed {
                    size: 344_495,
                    sha256: "e7cff0272891f8b7e3db8c0e4c74fc265f151e1d8c17cfec42693f2f6532b0f4",
                }),
            },
            ModelFile {
                path: "ggml-cpu-cannonlake.dll",
                size: 1_044_256,
                sha256: "1d5b60373fdeafeb08f97b70400df81e360c2b1c385011cb433d9e50eaf7429f",
                packed: Some(Packed {
                    size: 363_396,
                    sha256: "e7da2f23fb9603f6b7776897b9b33d2568b499763670ab2d9c536fd328af8f2a",
                }),
            },
            ModelFile {
                path: "ggml-cpu-cascadelake.dll",
                size: 1_045_280,
                sha256: "89ab019bcf0baade91d470dd0aaf35bf6002d30914a8c838c0dc07296c126acb",
                packed: Some(Packed {
                    size: 364_951,
                    sha256: "005bdf817c259f7b5a44063ef24022aa7b5dead8d50528f8450fc78a682b9e29",
                }),
            },
            ModelFile {
                path: "ggml-cpu-haswell.dll",
                size: 1_000_224,
                sha256: "e12adab1467b93f19634c2e5bd1063368d5c5edc74f583d87b5888af2ed25f7e",
                packed: Some(Packed {
                    size: 344_961,
                    sha256: "42615516e31caada5a8872bea0c37b4d63700a31a39e716290696556b1b2fd6c",
                }),
            },
            ModelFile {
                path: "ggml-cpu-icelake.dll",
                size: 1_045_280,
                sha256: "dda0f484086517c2df2750a2e3771519f13094166c93ad937660036da57fc5d8",
                packed: Some(Packed {
                    size: 364_949,
                    sha256: "e7918707e5b2088c2c7d0399b8d072b0432bac7841d295ba8e89e3df38170055",
                }),
            },
            ModelFile {
                path: "ggml-cpu-sandybridge.dll",
                size: 1_020_704,
                sha256: "63f3548ae54202179c85de4221f67ee5ce8d8997318577272fae569f3f0ab3f0",
                packed: Some(Packed {
                    size: 352_091,
                    sha256: "b773fe498d632097e2020116592dd6912ecbec299fe2384631a2a2809b6ee29a",
                }),
            },
            ModelFile {
                path: "ggml-cpu-skylakex.dll",
                size: 1_044_256,
                sha256: "5447964d52c8b23677216f54e7a31400d886f4bb7e92802b3d81f15a3f697209",
                packed: Some(Packed {
                    size: 363_385,
                    sha256: "3c3a03251e67677b78ae45ef211780d8292bf638c6cd2c2eea8b64da25216c03",
                }),
            },
            ModelFile {
                path: "ggml-cpu-sse42.dll",
                size: 858_400,
                sha256: "c2f231a384b5dfd24e680d840569c3e50ba6be96c3867ecbdc347203b5f38a1f",
                packed: Some(Packed {
                    size: 305_812,
                    sha256: "bf270744b960369e8ab0de47382e390e7172c989b412e252a2342bbfd260ea7d",
                }),
            },
            ModelFile {
                path: "ggml-cpu-x64.dll",
                size: 859_936,
                sha256: "e9da11ddc3329ba2d184de25b25eb3feacd005da9be5d0e45a07f59b0d4fc78a",
                packed: Some(Packed {
                    size: 306_392,
                    sha256: "673d1638565f2bc53d24683c3442099ec3dd69db2e29f956f90fb9e7dccc6c17",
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
                sha256: "f552ab839c366edf4ebc6a5d565a050d96582a35887669923b99c158e33f6ede",
                packed: Some(Packed {
                    size: 35_934,
                    sha256: "a7cf9d2e68d2ba51c8a029c1656d61459d902146618f2108f3ea0d245ca89357",
                }),
            },
            ModelFile {
                path: "parakeet.dll",
                size: 587_552,
                sha256: "cb3b661f1dc2c4ddf8f3c2d771d6ab2b532b945aed040abaf513c4ba75444893",
                packed: Some(Packed {
                    size: 135_847,
                    sha256: "9afbd2621712d867ce1a42ec802aef99cffdf2cbf7e0e0518365172bdd478787",
                }),
            },
            ModelFile {
                path: "whisper.dll",
                size: 1_329_440,
                sha256: "6ae5316facf91629c52e655834488216f66c81f763216197f39982514a32d955",
                packed: Some(Packed {
                    size: 311_556,
                    sha256: "6a291a5499462aac1e10a3a2573bf642bd15989d4c61ed89be6d98cb283cdd03",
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
        address: "https://downloads.blazeviewer.app/components/speech-1.9.6-x64-4",
        files: &[ModelFile {
            path: "ggml-vulkan.dll",
            size: 40_616_224,
            sha256: "7e2c7527fb4da2620c691dd213a585cc9e7ac8220bda8d2fc087712d02463ec7",
            packed: Some(Packed {
                size: 12_386_403,
                sha256: "6b80dc65d417480d09552b5ab6338dce07b66aaa14da2fc40c31cd2ae4508bd6",
            }),
        }],
    },
};
