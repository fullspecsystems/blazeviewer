//! What plays a track (task #179, audio plan §5.4). An [`AudioInput`] names the file but can
//! only be opened on the restricted input: our own reader, with the tags FFmpeg must never
//! see hidden, and no way for FFmpeg to open anything else. There is no path accessor, so
//! nobody can hand the file to a reader by name.

use std::path::PathBuf;

/// A track to play: a file on disk in slice 1 (archive entries come with phase 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioInput {
    path: PathBuf,
}

impl AudioInput {
    /// A track on disk.
    pub fn file(path: impl Into<PathBuf>) -> AudioInput {
        AudioInput { path: path.into() }
    }

    /// The file name, for messages and as the format hint.
    pub fn display_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// The file, for the restricted reader alone.
    #[cfg(feature = "ffprobe")]
    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }
}

/// What a track is, for Details and the info line, from the restricted open (no decoding).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioFacts {
    /// The codec's display name: "FLAC", "MP3", "AAC", "Opus".
    pub format: String,
    pub rate: u32,
    /// Only for formats that keep every sample (lossless and PCM).
    pub bits: Option<u32>,
    pub channels: u32,
    /// The speaker mask, when the file names a layout.
    pub layout_mask: Option<u64>,
    /// In bits per second.
    pub bitrate: Option<u64>,
    /// Best effort: true only for codecs that are variable by nature (Vorbis, Opus, Speex).
    pub variable: bool,
    pub duration: Option<std::time::Duration>,
    /// The file doesn't say how long it is, so this is worked out from its size and bitrate.
    pub estimated: bool,
    /// What the container says, in its own order. Blaze reads those in ID3 tags itself.
    pub chapters: Vec<crate::chapters::Chapter>,
}
