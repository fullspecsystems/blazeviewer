//! Whatever makes a song's sound: FFmpeg decodes a file, and a tracker module is performed (task #294).
//! Nothing after this has to know which.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use crate::audio_input::{AudioFacts, AudioInput};
use crate::ffmpeg::restricted::RestrictedError;
use crate::video::VideoInput;
use crate::{AudioError, FfAudioDecoder};

pub enum SoundDecoder {
    File(Box<FfAudioDecoder>),
    #[cfg(feature = "openmpt")]
    Module(Box<module::Playing>),
}

/// The same for both.
macro_rules! either {
    ($self:ident, $one:ident => $what:expr) => {
        match $self {
            SoundDecoder::File($one) => $what,
            #[cfg(feature = "openmpt")]
            SoundDecoder::Module($one) => $what,
        }
    };
}

impl SoundDecoder {
    /// A film's sound: [`FfAudioDecoder::open_movie`].
    pub fn open_movie(
        input: &VideoInput,
        max_channels: u16,
        track: Option<usize>,
        night_mode: bool,
    ) -> Result<Self, String> {
        let film = FfAudioDecoder::open_movie(input, max_channels, track, night_mode)?;
        Ok(SoundDecoder::File(Box::new(film)))
    }

    /// A song: [`FfAudioDecoder::open_audio`], or a module.
    pub fn open_audio(input: &AudioInput, max_channels: u16) -> Result<Self, RestrictedError> {
        #[cfg(feature = "openmpt")]
        if let Some(module) = module::open(input) {
            return Ok(SoundDecoder::Module(Box::new(module?)));
        }
        let song = FfAudioDecoder::open_audio(input, max_channels)?;
        Ok(SoundDecoder::File(Box::new(song)))
    }

    pub fn read(&mut self, max_frames: usize) -> Result<Vec<f32>, AudioError> {
        either!(self, d => d.read(max_frames))
    }

    pub fn seek(&mut self, to: Duration) -> Result<Duration, AudioError> {
        either!(self, d => d.seek(to))
    }

    pub fn position(&self) -> Duration {
        either!(self, d => d.position())
    }

    pub fn at_eof(&self) -> bool {
        either!(self, d => d.at_eof())
    }

    pub fn rate(&self) -> u32 {
        either!(self, d => d.rate())
    }

    pub fn channels(&self) -> u16 {
        either!(self, d => d.channels())
    }

    pub fn layout_mask(&self) -> Option<u64> {
        either!(self, d => d.layout_mask())
    }

    pub fn facts(&self) -> Option<&AudioFacts> {
        either!(self, d => d.facts())
    }

    /// [`FfAudioDecoder::ended_early`].
    pub fn ended_early(&self) -> bool {
        either!(self, d => d.ended_early())
    }

    /// [`FfAudioDecoder::arm_cancel`]. A module is in memory, so nothing it does takes long.
    pub fn arm_cancel(&mut self, cancel: Arc<AtomicBool>) {
        match self {
            SoundDecoder::File(d) => d.arm_cancel(cancel),
            #[cfg(feature = "openmpt")]
            SoundDecoder::Module(_) => drop(cancel),
        }
    }

    /// [`FfAudioDecoder::stream_index`].
    pub fn stream_index(&self) -> usize {
        match self {
            SoundDecoder::File(d) => d.stream_index(),
            #[cfg(feature = "openmpt")]
            SoundDecoder::Module(_) => 0,
        }
    }

    pub fn night_mode(&self) -> bool {
        match self {
            SoundDecoder::File(d) => d.night_mode(),
            #[cfg(feature = "openmpt")]
            SoundDecoder::Module(_) => false,
        }
    }
}

/// A song's facts for Details and its card.
pub fn audio_facts(
    input: &AudioInput,
    cancel: Option<&AtomicBool>,
) -> Result<AudioFacts, RestrictedError> {
    #[cfg(feature = "openmpt")]
    if let Some(module) = module::open(input) {
        return Ok(module?.facts);
    }
    crate::ffmpeg::audio_facts::audio_facts(input, cancel)
}

#[cfg(feature = "openmpt")]
mod module {
    use super::*;
    use blaze_modules::{Module, RATE};

    /// A module that's being played.
    pub struct Playing {
        module: Module,
        pub(super) facts: AudioFacts,
    }

    /// `None` for a file that isn't called one. All of it is read: most are smaller than a photo.
    pub(super) fn open(input: &AudioInput) -> Option<Result<Playing, RestrictedError>> {
        let name = input.display_name();
        blaze_modules::is_module_name(&name).then(|| {
            let bytes = input.whole(blaze_modules::LARGEST as u64);
            let bytes = bytes.map_err(|e| RestrictedError::Unreadable(format!("{name}: {e}")))?;
            let module = Module::open(&bytes);
            let module = module.map_err(|e| RestrictedError::Refused(format!("{name}: {e}")))?;
            let facts = module.facts();
            let facts = AudioFacts {
                format: facts.short_format.to_uppercase(),
                rate: RATE,
                channels: 2,
                layout_mask: Some(0x3),
                duration: Some(facts.duration),
                module: Some(facts.into()),
                ..Default::default()
            };
            Ok(Playing { module, facts })
        })
    }

    impl Playing {
        pub fn read(&mut self, max_frames: usize) -> Result<Vec<f32>, AudioError> {
            Ok(self.module.read(max_frames))
        }

        pub fn seek(&mut self, to: Duration) -> Result<Duration, AudioError> {
            self.module.seek(to);
            Ok(to)
        }

        pub fn position(&self) -> Duration {
            self.module.position()
        }

        pub fn at_eof(&self) -> bool {
            self.module.ended()
        }

        pub fn rate(&self) -> u32 {
            RATE
        }

        pub fn channels(&self) -> u16 {
            2
        }

        pub fn layout_mask(&self) -> Option<u64> {
            Some(0x3)
        }

        pub fn facts(&self) -> Option<&AudioFacts> {
            Some(&self.facts)
        }

        pub fn ended_early(&self) -> bool {
            false
        }
    }
}
