//! A track's facts from an open input (task #179): codec, rate, bits, channels, bitrate and
//! duration, read from the container and stream parameters, never by decoding.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use ffmpeg_next as ff;
use ffmpeg_next::ffi;

use super::io::FfInput;
use super::restricted::{open_restricted_streams, Purpose, RestrictedError};
use crate::audio_input::{AudioFacts, AudioInput};

/// Details' read (audio plan §5.3): 32 MB, 2 s, restricted.
const DETAILS: Purpose = Purpose::Probe {
    bytes: 32 << 20,
    deadline: Duration::from_secs(2),
};

/// A track's facts for Details, from a restricted open with Details' budget.
pub fn audio_facts(
    input: &AudioInput,
    cancel: Option<&AtomicBool>,
) -> Result<AudioFacts, RestrictedError> {
    let (facts, ogg) = of_one(input, DETAILS, cancel)?;
    let links = ogg
        .then(|| super::ogg_links::links(input, cancel))
        .flatten();
    Ok(links.map_or(facts, |l| l.facts))
}

/// The same without looking for more songs behind the first, and whether there can be any: in an Ogg
/// file.
pub(crate) fn of_one(
    input: &AudioInput,
    purpose: Purpose,
    cancel: Option<&AtomicBool>,
) -> Result<(AudioFacts, bool), RestrictedError> {
    let mut opened = open_restricted_streams(input, purpose, cancel)?;
    let index = super::audio_decoder::select_audio_stream(opened.input.ctx(), None)
        .map(|(i, _)| i)
        .ok_or_else(|| {
            RestrictedError::Unreadable(format!("{}: no audio track", input.display_name()))
        })?;
    let facts = read(&mut opened.input, index, opened.format);
    Ok((facts, opened.content == blaze_tags::Format::Ogg))
}

/// The display name for a codec.
fn codec_name(id: ff::codec::Id) -> String {
    use ff::codec::Id::*;
    let name = match id {
        MP3 => "MP3",
        MP2 => "MP2",
        MP1 => "MP1",
        AAC | AAC_LATM => "AAC",
        FLAC => "FLAC",
        ALAC => "ALAC",
        VORBIS => "Vorbis",
        OPUS => "Opus",
        SPEEX => "Speex",
        AC3 => "AC-3",
        EAC3 => "E-AC-3",
        DTS => "DTS",
        TRUEHD => "TrueHD",
        MLP => "MLP",
        WMAV1 | WMAV2 => "WMA",
        WMAPRO => "WMA Pro",
        WMALOSSLESS => "WMA Lossless",
        APE => "Monkey's Audio",
        WAVPACK => "WavPack",
        TTA => "TTA",
        TAK => "TAK",
        SHORTEN => "Shorten",
        MUSEPACK7 | MUSEPACK8 => "Musepack",
        PCM_ALAW => "A-law",
        PCM_MULAW => "µ-law",
        GSM | GSM_MS => "GSM",
        AMR_NB | AMR_WB => "AMR",
        DSD_LSBF | DSD_MSBF | DSD_LSBF_PLANAR | DSD_MSBF_PLANAR | DST => "DSD",
        _ => {
            let raw = format!("{id:?}");
            return if raw.starts_with("PCM_") {
                "PCM".to_string()
            } else if raw.starts_with("ADPCM_") {
                "ADPCM".to_string()
            } else {
                raw
            };
        }
    };
    name.to_string()
}

/// Facts of stream `index` of an open input.
pub(super) fn read(input: &mut FfInput<'_>, index: usize, _format: &str) -> AudioFacts {
    let ctx = input.ctx();
    let (ctx_duration, ctx_bitrate, estimated) = unsafe {
        let p = ctx.as_ptr();
        (
            (*p).duration,
            (*p).bit_rate,
            (*p).duration_estimation_method
                == ffi::AVDurationEstimationMethod::AVFMT_DURATION_FROM_BITRATE,
        )
    };
    let Some(stream) = ctx.streams().find(|s| s.index() == index) else {
        return AudioFacts::default();
    };
    let par = stream.parameters();
    let id = par.id();
    let (rate, channels, mask, bits_raw, bits_coded, bitrate) = unsafe {
        let p = par.as_ptr();
        let mask = ((*p).ch_layout.order == ffi::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE)
            .then(|| (*p).ch_layout.u.mask)
            .filter(|&m| m != 0);
        (
            (*p).sample_rate.max(0) as u32,
            (*p).ch_layout.nb_channels.max(0) as u32,
            mask,
            (*p).bits_per_raw_sample,
            (*p).bits_per_coded_sample,
            (*p).bit_rate,
        )
    };
    let lossless = unsafe {
        let d = ffi::avcodec_descriptor_get(id.into());
        !d.is_null() && (*d).props & ffi::AV_CODEC_PROP_LOSSLESS != 0
    };
    let bits = lossless
        .then_some(if bits_raw > 0 { bits_raw } else { bits_coded })
        .filter(|&b| b > 0)
        .map(|b| b as u32);
    let tb = stream.time_base();
    let duration = (stream.duration() > 0 && tb.denominator() > 0)
        .then(|| stream.duration() as f64 * f64::from(tb.numerator()) / f64::from(tb.denominator()))
        .or_else(|| (ctx_duration > 0).then(|| ctx_duration as f64 / f64::from(ffi::AV_TIME_BASE)))
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(Duration::from_secs_f64);
    let bitrate_of_file = bitrate <= 0;
    let bitrate = [bitrate, ctx_bitrate]
        .into_iter()
        .find(|&b| b > 0)
        .map(|b| b as u64);
    use ff::codec::Id::*;
    let format = codec_name(id);
    // FFmpeg counts eight of DSD's bits as one sample.
    let (rate, bits) = match format.as_str() {
        "DSD" => (rate.saturating_mul(8), Some(1)),
        _ => (rate, bits),
    };
    AudioFacts {
        format,
        rate,
        bits,
        channels,
        layout_mask: mask,
        bitrate,
        bitrate_of_file,
        // Variable by nature. An MP3 says it in a header of its own, which the caller reads.
        coding: matches!(id, VORBIS | OPUS | SPEEX | MUSEPACK7 | MUSEPACK8)
            .then_some(blaze_tags::RateControl::Variable),
        duration,
        estimated,
        chapters: super::tracks::read_chapters(ctx, tb, stream.start_time(), true),
        module: Option::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_says_what_it_is() {
        let dir = std::env::temp_dir().join(format!("blaze-facts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("one-second.wav");
        let frames = 48_000u32;
        let data = frames * 4;
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&2u16.to_le_bytes());
        v.extend_from_slice(&48_000u32.to_le_bytes());
        v.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        v.extend_from_slice(&4u16.to_le_bytes());
        v.extend_from_slice(&16u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data.to_le_bytes());
        v.resize(v.len() + data as usize, 0);
        std::fs::write(&p, v).unwrap();
        let f = audio_facts(&AudioInput::file(&p), None).unwrap();
        assert_eq!(
            (f.format.as_str(), f.rate, f.channels, f.bits),
            ("PCM", 48_000, 2, Some(16))
        );
        assert_eq!(f.bitrate, Some(1_536_000));
        let d = f.duration.expect("a WAV knows its length");
        assert!((d.as_secs_f64() - 1.0).abs() < 0.01, "{d:?}");
        assert_eq!(f.coding, None);
    }

    /// A track opened for playback decodes every sample, and says what it is from the same open.
    #[test]
    fn a_track_plays_through_the_restricted_input() {
        let dir = std::env::temp_dir().join(format!("blaze-facts-play-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("ramp.wav");
        let frames = 22_050u32;
        let data = frames * 2;
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&22_050u32.to_le_bytes());
        v.extend_from_slice(&(22_050u32 * 2).to_le_bytes());
        v.extend_from_slice(&2u16.to_le_bytes());
        v.extend_from_slice(&16u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data.to_le_bytes());
        for i in 0..frames {
            v.extend_from_slice(&((i as i16).wrapping_mul(3)).to_le_bytes());
        }
        std::fs::write(&p, v).unwrap();
        let mut dec = crate::FfAudioDecoder::open_audio(&AudioInput::file(&p), 2).unwrap();
        assert_eq!((dec.rate(), dec.channels()), (22_050, 1));
        let facts = dec.facts().cloned().expect("facts from the open");
        assert_eq!(
            (facts.rate, facts.channels, facts.bits),
            (22_050, 1, Some(16))
        );
        let mut got = 0usize;
        loop {
            match dec.read(4096) {
                Ok(s) if s.is_empty() && dec.at_eof() => break,
                Ok(s) => got += s.len(),
                Err(e) => panic!("{e}"),
            }
        }
        assert_eq!(got, frames as usize, "every sample, once");
        assert!(!dec.ended_early());
    }

    /// A 64-bit float WAV plays (plan §13, slice 1), its values intact.
    #[test]
    fn a_64_bit_float_wav_plays() {
        let dir = std::env::temp_dir().join(format!("blaze-f64-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("f64.wav");
        let frames = 1000u32;
        let data = frames * 16;
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
        v.extend_from_slice(&2u16.to_le_bytes());
        v.extend_from_slice(&48_000u32.to_le_bytes());
        v.extend_from_slice(&(48_000u32 * 16).to_le_bytes());
        v.extend_from_slice(&16u16.to_le_bytes());
        v.extend_from_slice(&64u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data.to_le_bytes());
        for i in 0..frames {
            v.extend_from_slice(&(f64::from(i) / 1000.0).to_le_bytes());
            v.extend_from_slice(&(-0.5f64).to_le_bytes());
        }
        std::fs::write(&p, v).unwrap();
        let mut dec = crate::FfAudioDecoder::open_audio(&AudioInput::file(&p), 2).unwrap();
        let mut all = Vec::new();
        loop {
            match dec.read(4096) {
                Ok(s) if s.is_empty() && dec.at_eof() => break,
                Ok(s) => all.extend(s),
                Err(e) => panic!("{e}"),
            }
        }
        assert_eq!(all.len(), 2000);
        assert!((all[1000] - 0.5).abs() < 1e-6 && (all[1001] + 0.5).abs() < 1e-6);
    }

    /// Slice 1's formats from the corpus, decoded through the restricted input:
    /// `BLAZE_AUDIO_CORPUS=<folder> cargo test -p blaze-decode --features ffprobe -- --ignored
    /// restricted_playback_corpus --nocapture`. Prints frames, facts and outcome.
    #[test]
    #[ignore = "needs the audio corpus"]
    fn restricted_playback_corpus() {
        let root = std::env::var("BLAZE_AUDIO_CORPUS").expect("BLAZE_AUDIO_CORPUS");
        let mut files = Vec::new();
        for section in ["lossy", "lossless", "pcm", "tags", "broken"] {
            let Ok(dir) = std::fs::read_dir(std::path::Path::new(&root).join(section)) else {
                continue;
            };
            files.extend(dir.flatten().map(|e| e.path()).filter(|p| p.is_file()));
        }
        files.sort();
        for p in files {
            let name = p.strip_prefix(&root).unwrap_or(&p).display().to_string();
            let t = std::time::Instant::now();
            let mut dec = match crate::FfAudioDecoder::open_audio(&AudioInput::file(&p), 8) {
                Ok(d) => d,
                Err(e) => {
                    println!("no      {name:48} {e}");
                    continue;
                }
            };
            let (mut frames, mut errors) = (0usize, 0usize);
            let ch = dec.channels().max(1) as usize;
            let outcome = loop {
                match dec.read(8192) {
                    Ok(s) if s.is_empty() && dec.at_eof() => break "end",
                    Ok(s) => frames += s.len() / ch,
                    Err(e) if e.is_transient() => {
                        errors += 1;
                        if errors > 50 {
                            break "stuck";
                        }
                    }
                    Err(_) => break "failed",
                }
            };
            let f = dec.facts().cloned().unwrap_or_default();
            println!(
                "{outcome:7} {name:48} {:>10} frames {:>6} Hz {}ch {:>8} {:?}{} {:>5} ms",
                frames,
                f.rate,
                f.channels,
                f.format,
                f.duration
                    .map(|d| (d.as_secs_f64() * 1000.0).round() / 1000.0),
                if dec.ended_early() {
                    " ENDED EARLY"
                } else {
                    ""
                },
                t.elapsed().as_millis()
            );
        }
    }
}
