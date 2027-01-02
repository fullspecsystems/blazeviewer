//! Audio files as library items (task #179, slice 1; `.taskmaster/docs/audio-plan.md` §4).
//!
//! Pure classification: which extensions are only ever audio, and whether audio is switched on
//! at all. It needs FFmpeg (`ffprobe`, which `ffvideo` implies): a build without it lists no audio
//! files. `BLAZE_AUDIO=0` is as if it had none, to compare with: no item ever becomes
//! [`LibraryItemKind::Audio`], so nothing takes a new path. It can go once 0.11 has been out for a
//! while.
//!
//! [`LibraryItemKind::Audio`]: crate::video::LibraryItemKind::Audio

/// The container an audio-only extension names. Recognition is not playability, as for
/// video: the decoder FFmpeg was built with decides, and a file it can't play is a visible item
/// with an error on play. The container the content really is comes from `blaze_tags::view` and
/// FFmpeg's probe, never from this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioContainer {
    /// .mp3 .mp2 .mpa (MPEG audio)
    Mpeg,
    /// .m4a .m4b .m4r (MP4 holding only audio)
    Mp4,
    /// .aac .adts (raw ADTS)
    Adts,
    /// .ogg .oga .opus .spx
    Ogg,
    /// .flac
    Flac,
    /// .wav .wave .w64 .rf64 .bwf
    Wav,
    /// .aif .aiff .aifc
    Aiff,
    /// .caf (Core Audio Format)
    Caf,
    /// .au .snd
    Au,
    /// .voc
    Voc,
    /// .ape (Monkey's Audio)
    Ape,
    /// .mpc .mp+ (Musepack)
    Musepack,
    /// .wv (WavPack)
    WavPack,
    /// .tta (True Audio)
    Tta,
    /// .tak
    Tak,
    /// .shn (Shorten)
    Shorten,
    /// .dsf .dff (DSD)
    Dsd,
    /// .wma
    Wma,
    /// .mka .weba (Matroska or WebM holding only audio)
    Matroska,
    /// .ra (RealAudio), and an .rm without a picture
    Real,
    /// An .flv without a picture
    Flash,
    /// .ac3 .eac3 .ec3
    Ac3,
    /// .dts .dtshd
    Dts,
    /// .thd .mlp (TrueHD, MLP)
    TrueHd,
    /// .amr .awb
    Amr,
    /// .gsm
    Gsm,
    /// .cdg .mcg (karaoke graphics, task #418). There's no sound in it. By itself it plays silently, and beside its song it isn't listed.
    Cdg,
    /// .mod .xm .it .s3m and others: a tracker module (task #294)
    Module,
}

/// The extensions that are only ever audio. The Open dialogs offer these too ([`extensions`]).
const EXTENSIONS: &[(&str, AudioContainer)] = {
    use AudioContainer::*;
    &[
        ("mp3", Mpeg),
        ("mp2", Mpeg),
        ("mpa", Mpeg),
        ("m4a", Mp4),
        ("m4b", Mp4),
        ("m4r", Mp4),
        ("aac", Adts),
        ("adts", Adts),
        ("ogg", Ogg),
        ("oga", Ogg),
        ("opus", Ogg),
        ("spx", Ogg),
        ("flac", Flac),
        ("wav", Wav),
        ("wave", Wav),
        ("w64", Wav),
        ("rf64", Wav),
        ("bwf", Wav),
        ("aif", Aiff),
        ("aiff", Aiff),
        ("aifc", Aiff),
        ("caf", Caf),
        ("au", Au),
        ("snd", Au),
        ("voc", Voc),
        ("ape", Ape),
        ("mpc", Musepack),
        ("mp+", Musepack),
        ("wv", WavPack),
        ("tta", Tta),
        ("tak", Tak),
        ("shn", Shorten),
        ("dsf", Dsd),
        ("dff", Dsd),
        ("wma", Wma),
        ("mka", Matroska),
        ("weba", Matroska),
        ("ac3", Ac3),
        ("eac3", Ac3),
        ("ec3", Ac3),
        ("dts", Dts),
        ("dtshd", Dts),
        ("thd", TrueHd),
        ("mlp", TrueHd),
        ("amr", Amr),
        ("awb", Amr),
        ("gsm", Gsm),
        ("cdg", Cdg),
        ("mcg", Cdg),
    ]
};

/// What an Open dialog offers: nothing while audio is off.
pub fn extensions() -> impl Iterator<Item = &'static str> {
    let on = enabled();
    let all = EXTENSIONS.iter().map(|&(ext, _)| ext);
    let old = crate::video::OLD_FILMS.then_some("ra");
    all.chain(old).chain(modules()).filter(move |_| on)
}

/// Those of tracker modules, in a build that plays them.
fn modules() -> impl Iterator<Item = &'static str> {
    let on = cfg!(feature = "ffprobe");
    blaze_modules::EXTENSIONS
        .iter()
        .copied()
        .filter(move |_| on)
}

impl AudioContainer {
    /// Classify a file extension (no dot, any case) as an audio-only container. Ambiguous
    /// containers (`mp4`, `mkv`, `webm`, ...) are never audio here: they are videos until a
    /// restricted identification proves otherwise (§4).
    pub fn from_extension(ext: &str) -> Option<AudioContainer> {
        let known = |(e, _): &&(&str, AudioContainer)| e.eq_ignore_ascii_case(ext);
        EXTENSIONS
            .iter()
            .find(known)
            .map(|&(_, container)| container)
            .or((crate::video::OLD_FILMS && ext.eq_ignore_ascii_case("ra"))
                .then_some(AudioContainer::Real))
            .or(modules()
                .any(|e| e.eq_ignore_ascii_case(ext))
                .then_some(AudioContainer::Module))
    }

    /// Display name for the panel and error copy.
    pub fn name(self) -> &'static str {
        use AudioContainer::*;
        match self {
            Mpeg => "MP3",
            Mp4 => "M4A",
            Adts => "AAC",
            Ogg => "Ogg",
            Flac => "FLAC",
            Wav => "WAV",
            Aiff => "AIFF",
            Caf => "CAF",
            Au => "AU",
            Voc => "VOC",
            Ape => "Monkey's Audio",
            Musepack => "Musepack",
            WavPack => "WavPack",
            Tta => "TTA",
            Tak => "TAK",
            Shorten => "Shorten",
            Dsd => "DSD",
            Wma => "WMA",
            Matroska => "Matroska",
            Real => "RealAudio",
            Flash => "Flash",
            Ac3 => "AC-3",
            Dts => "DTS",
            TrueHd => "TrueHD",
            Amr => "AMR",
            Gsm => "GSM",
            Cdg => "CD+G",
            Module => "Module",
        }
    }
}

/// Whether audio files are part of the library: in a build with FFmpeg, unless `BLAZE_AUDIO=0`.
/// Read once per process. Tests set it per thread with [`force`].
pub fn enabled() -> bool {
    #[cfg(test)]
    if let Some(on) = FORCED.with(|f| f.get()) {
        return on;
    }
    #[cfg(feature = "ffprobe")]
    {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("BLAZE_AUDIO").map_or(true, |v| v != "0"))
    }
    #[cfg(not(feature = "ffprobe"))]
    false
}

/// An audio-only extension's container, when audio is [`enabled`].
pub fn container(ext: &str) -> Option<AudioContainer> {
    if enabled() {
        AudioContainer::from_extension(ext)
    } else {
        None
    }
}

/// The same for a whole name. On the Amiga a module's kind came first: `mod.axel f`.
pub fn container_of(name: &str) -> Option<AudioContainer> {
    let ext = name.rsplit_once('.').map(|(_, ext)| ext);
    let known = ext.and_then(container);
    // `mod.photo.jpg` is a photo.
    let another = ext.is_some_and(blaze_decode::is_supported_extension)
        || blaze_source::archive_kind(std::path::Path::new(name)).is_some();
    let module = !another && blaze_modules::is_module_name(name);
    match known {
        Some(AudioContainer::Module) => module.then_some(AudioContainer::Module),
        None if module && enabled() => Some(AudioContainer::Module),
        known => known,
    }
}

#[cfg(test)]
thread_local! {
    static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Switch audio on or off for this test thread until the guard drops.
#[cfg(test)]
pub(crate) fn force(on: bool) -> Forced {
    let was = FORCED.with(|f| f.replace(Some(on)));
    Forced(was)
}

#[cfg(test)]
pub(crate) struct Forced(Option<bool>);

#[cfg(test)]
impl Drop for Forced {
    fn drop(&mut self) {
        FORCED.with(|f| f.set(self.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_only_extensions_are_audio_and_ambiguous_ones_are_not() {
        assert_eq!(
            AudioContainer::from_extension("MP3"),
            Some(AudioContainer::Mpeg)
        );
        assert_eq!(
            AudioContainer::from_extension("opus"),
            Some(AudioContainer::Ogg)
        );
        assert_eq!(
            AudioContainer::from_extension("mp+"),
            Some(AudioContainer::Musepack)
        );
        assert_eq!(
            AudioContainer::from_extension("weba"),
            Some(AudioContainer::Matroska)
        );
        let _on = force(true);
        assert!(extensions().all(|ext| container(ext).is_some()));
        assert!(extensions().any(|ext| ext == "flac"));
        drop(_on);
        let _off = force(false);
        assert_eq!(extensions().count(), 0);
        for ext in [
            "mp4", "m4v", "mov", "qt", "mkv", "webm", "avi", "wmv", "asf", "mpg", "mpeg", "3gp",
            "3g2",
        ] {
            assert_eq!(
                AudioContainer::from_extension(ext),
                None,
                "{ext} is ambiguous"
            );
            assert!(
                crate::video::VideoContainer::from_extension(ext).is_some(),
                "{ext} stays a video"
            );
        }
    }

    #[test]
    fn no_audio_extension_is_also_an_image_or_a_video() {
        let all = [
            "mp3", "mp2", "mpa", "m4a", "m4b", "m4r", "aac", "adts", "ogg", "oga", "opus", "spx",
            "flac", "wav", "wave", "w64", "rf64", "bwf", "aif", "aiff", "aifc", "caf", "au", "snd",
            "voc", "ape", "mpc", "mp+", "wv", "tta", "tak", "shn", "dsf", "dff", "wma", "mka",
            "weba", "ac3", "eac3", "ec3", "dts", "dtshd", "thd", "mlp", "amr", "awb", "gsm",
        ];
        for ext in all {
            assert!(AudioContainer::from_extension(ext).is_some(), "{ext}");
            assert!(
                !blaze_decode::is_supported_extension(ext),
                "{ext} is also an image"
            );
            assert!(
                crate::video::VideoContainer::from_extension(ext).is_none(),
                "{ext} is also a video"
            );
        }
    }

    #[test]
    fn audio_is_off_unless_switched_on() {
        let _off = force(false);
        assert_eq!(container("flac"), None);
        let _on = force(true);
        assert_eq!(container("flac"), Some(AudioContainer::Flac));
    }
}
