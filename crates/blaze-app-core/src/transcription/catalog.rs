//! **The speech models Blaze offers to download** (task #305): what each is good at, its size, where it comes
//! from, and its file pinned by commit and checksum, as a component of the `Data` kind (components plan §2).
//! Compiled in, so nothing is asked of a server to know what's right. For ggml hosts (Windows and Linux); the
//! Mac's own engine needs none.
//!
//! Checked 2026-12-26: both files are the ones measured in the transcription plan (§2), byte for byte.

use crate::components::{Component, Kind};
use crate::model_files::{ModelFile, ModelSet};

/// A model in the list.
#[derive(Debug)]
pub struct SpeechModel {
    /// What the list calls it.
    pub name: &'static str,
    /// What it's good at, in a line, for the list.
    pub about: &'static str,
    /// The credit its licence asks for, or who made it.
    pub credit: &'static str,
    /// It needs a graphics card to keep up with playback (and its graphics-card part comes with it).
    pub gpu: bool,
    /// Its file, in the models folder.
    pub component: &'static Component,
}

impl SpeechModel {
    /// The name the engine knows it by: its file's, without `.bin`.
    pub fn model(&self) -> &'static str {
        let path = self.component.set.files[0].path;
        path.strip_suffix(".bin").unwrap_or(path)
    }

    pub fn size(&self) -> u64 {
        self.component.set.size()
    }
}

/// Parakeet first: quick on any computer.
pub static SPEECH_MODELS: [SpeechModel; 2] = [
    SpeechModel {
        name: "Parakeet v3",
        about: "Quick on any computer. 25 European languages, and it tells which is spoken.",
        credit: "Parakeet by NVIDIA, CC BY 4.0",
        gpu: false,
        component: &Component {
            id: "parakeet-v3-q4_0",
            kind: Kind::Data,
            needs: &[],
            set: ModelSet {
                folder: "",
                address: "https://huggingface.co/ggml-org/parakeet-GGUF/resolve/35156454d1a39de06863303dd209fd2bed6ee079",
                files: &[ModelFile {
                    path: "ggml-parakeet-tdt-0.6b-v3-q4_0.bin",
                    size: 355_615_679,
                    sha256: "aa7fe2f5fb47d863ca23e8b1d490632d63a2599f515268b6d6bd656158dad45e",
                    packed: None,
                }],
            },
        },
    },
    SpeechModel {
        name: "Whisper Turbo",
        // The engine for ARM64 has no graphics-card part. On six of an Apple chip's cores it just kept up.
        about: if cfg!(all(windows, target_arch = "aarch64")) {
            "The most accurate for English, and 99 languages. Slow on this computer: it may not keep up with playback."
        } else {
            "The most accurate for English, and 99 languages. Keeps up with playback when the graphics card helps."
        },
        credit: "Whisper by OpenAI, MIT",
        gpu: true,
        component: &Component {
            id: "whisper-large-v3-turbo-q5_0",
            kind: Kind::Data,
            needs: &[],
            set: ModelSet {
                folder: "",
                address: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1",
                files: &[ModelFile {
                    path: "ggml-large-v3-turbo-q5_0.bin",
                    size: 574_041_195,
                    sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
                    packed: None,
                }],
            },
        },
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_pinned_and_checked() {
        for m in &SPEECH_MODELS {
            let set = &m.component.set;
            assert_eq!(m.component.kind, Kind::Data);
            assert!(
                set.address.starts_with("https://huggingface.co/"),
                "{}",
                m.name
            );
            let commit = set.address.rsplit('/').next().unwrap();
            assert_eq!(commit.len(), 40, "{}: a commit, not a branch", m.name);
            assert!(commit.chars().all(|c| c.is_ascii_hexdigit()));
            for f in set.files {
                assert_eq!(f.sha256.len(), 64);
                assert!(f.size > 100_000_000, "{}", f.path);
            }
        }
        assert_eq!(SPEECH_MODELS[0].model(), "ggml-parakeet-tdt-0.6b-v3-q4_0");
    }
}
