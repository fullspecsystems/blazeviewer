//! What plays a track (task #179, audio plan §5.4). An [`AudioInput`] names the file but can
//! only be opened on the restricted input: our own reader, with the tags FFmpeg must never
//! see hidden, and no way for FFmpeg to open anything else. There is no path accessor, so
//! nobody can hand the file to a reader by name.

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A track to play: a file on disk, or an archive's entry in memory.
#[derive(Clone, PartialEq, Eq)]
pub struct AudioInput {
    from: From,
    /// Only these bytes of it: one of several songs in an Ogg file.
    part: Option<(u64, u64)>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum From {
    Disk(PathBuf),
    Memory(Arc<Vec<u8>>, String),
}

impl std::fmt::Debug for AudioInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AudioInput({})", self.display_name())
    }
}

impl AudioInput {
    /// A track on disk.
    pub fn file(path: impl Into<PathBuf>) -> AudioInput {
        AudioInput {
            from: From::Disk(path.into()),
            part: None,
        }
    }

    /// A track in an archive, unpacked. `name` is the entry's.
    pub fn memory(bytes: Arc<Vec<u8>>, name: &str) -> AudioInput {
        AudioInput {
            from: From::Memory(bytes, name.into()),
            part: None,
        }
    }

    /// The bytes from `from` to `to`, as if they were a file of their own.
    #[cfg(feature = "ffprobe")]
    pub(crate) fn part(&self, from: u64, to: u64) -> AudioInput {
        let base = self.part.map_or(0, |p| p.0);
        AudioInput {
            from: self.from.clone(),
            part: Some((base + from, base + to.max(from))),
        }
    }

    /// The file name, for messages and as the format hint.
    pub fn display_name(&self) -> String {
        let path = match &self.from {
            From::Disk(path) => path.as_path(),
            From::Memory(_, name) => Path::new(name),
        };
        let name = path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    /// All of it, up to `most` bytes, for what performs a tracker module.
    pub fn whole(&self, most: u64) -> std::io::Result<Arc<Vec<u8>>> {
        match &self.from {
            From::Memory(bytes, _) if bytes.len() as u64 > most => {
                Err(std::io::ErrorKind::FileTooLarge.into())
            }
            From::Memory(bytes, _) => Ok(bytes.clone()),
            From::Disk(path) => {
                use std::io::Read;
                let mut bytes = Vec::new();
                std::fs::File::open(path)?
                    .take(most + 1)
                    .read_to_end(&mut bytes)?;
                Ok(Arc::new(bytes))
            }
        }
    }

    /// Where it is, for the restricted reader alone.
    #[cfg(feature = "ffprobe")]
    pub(crate) fn from(&self) -> (&From, Option<(u64, u64)>) {
        (&self.from, self.part)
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
    /// The format doesn't say, so that's worked out from the size of the file, pictures and all.
    pub bitrate_of_file: bool,
    /// Whether that's steady or an average (task #304). `None` where it isn't certain.
    pub coding: Option<blaze_tags::RateControl>,
    pub duration: Option<std::time::Duration>,
    /// The file doesn't say how long it is, so this is worked out from its size and bitrate.
    pub estimated: bool,
    /// What the container says, in its own order. Blaze reads those in ID3 tags itself.
    pub chapters: Vec<crate::chapters::Chapter>,
    /// A tracker module's own (task #294).
    pub module: Option<Arc<blaze_modules::Facts>>,
}
