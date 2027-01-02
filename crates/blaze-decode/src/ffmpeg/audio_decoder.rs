//! The streaming **video-audio decoder** (task #84 plan §7): a second FFmpeg
//! demux/decoder instance over the same [`VideoInput`] the video producer
//! reads, pulling the audio track as channel-interleaved f32 PCM — the source
//! the platform sinks (macOS `AVAudioEngine`, Linux PulseAudio) play.
//!
//! Deliberately **pull-based and thread-agnostic**: the sink's feeder calls
//! [`read`](FfAudioDecoder::read) for a chunk at a time (decoding ~100 ms of
//! audio costs ~a millisecond), so there is no ring buffer or thread in here —
//! backpressure is the caller's cadence, and a 2-hour clip stays
//! constant-memory (never a full-clip `Vec`, the `ff_live`/Live-Photo
//! anti-pattern this replaces for long videos).
//!
//! Output is the source's native rate/channel-count (the sinks convert to the
//! device — see `pcm.rs` for why swresample is avoided). PTS discipline
//! mirrors the video producer: normalized so 0 = the media's start, in-place
//! `avformat_seek_file` seeks with decode-forward discard to the target.
//! Read-only, RAM-only (privacy #2).

use std::time::Duration;

use ffmpeg_next as ff;
use ffmpeg_next::Rescale;

use super::io::FfInput;
use super::pcm::append_interleaved_f32;
use crate::movie_audio::MovieMix;
use crate::video::VideoInput;

/// Watchdog for one blocking read/seek burst (hostile-input bound, plan §6).
const OP_DEADLINE: Duration = Duration::from_secs(10);
/// A song's seek begins this much before its target. A Vorbis decoder keeps the first packet to itself,
/// and other lossy ones aren't right from the first sample on. Not for films: it could mean one more
/// stretch of video to read.
#[cfg(feature = "ffprobe")]
const RUN_UP_US: i64 = 100_000;
/// Packets fed without producing a frame before declaring the input stuck.
const MAX_PACKETS_PER_READ: usize = 4096;

/// Opt-in per-open diagnostics (`PB_VIDEO_DIAG=1`) — shares the video producer's
/// switch so a single env var lights up the whole session pipeline. Kept off the
/// read/seek hot path (open-time only).
fn diag() -> bool {
    std::env::var_os("PB_VIDEO_DIAG").is_some()
}

/// A [`read`](FfAudioDecoder::read) / [`seek`](FfAudioDecoder::seek) failure,
/// classified for recovery (plan 1G). `Interrupted` is the per-operation
/// watchdog/cancel abort — **transient**: a slow network read tripped the deadline,
/// and retrying may succeed (the sink rebuffers rather than dying). `Fatal` is a
/// genuine decode/format/corruption error — terminal. `Display` renders both, so
/// callers that only log/`.to_string()` the error are unaffected by the type change.
#[derive(Debug)]
pub enum AudioError {
    /// The op-deadline watchdog (or a cancel flag) aborted a blocking read/seek —
    /// recoverable; retry with a fresh deadline.
    Interrupted,
    /// A terminal decode/format error — do not retry.
    Fatal(String),
}

impl AudioError {
    /// A transient watchdog/cancel abort the caller may retry (vs. a `Fatal` error).
    pub fn is_transient(&self) -> bool {
        matches!(self, AudioError::Interrupted)
    }
}

impl std::fmt::Display for AudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AudioError::Interrupted => write!(f, "audio read/seek interrupted (watchdog/cancel)"),
            AudioError::Fatal(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for AudioError {}

/// One audio stream's selection-relevant facts (R10). Pure data so the
/// [`choose_audio`] policy is unit-testable without a multi-track fixture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AudioCandidate {
    index: usize,
    default: bool,
    forced: bool,
}

/// The R10 audio track-selection policy: an explicit, tested choice among a
/// container's audio streams instead of FFmpeg's blind `best(Audio)`.
///
/// Order of intent: an explicitly **forced** track wins (a rare but deliberate
/// "play this" signal), then the container's **default** track, then a
/// matching system language for a Blu-ray feature, then FFmpeg's
/// `best` heuristic (channel count / bitrate — passed in as `best`), then the
/// first audio stream as a last resort. Returns the chosen index plus a short
/// reason for `PB_VIDEO_DIAG`.
///
/// The **cost-based downgrade** (prefer a cheaper Apple-decodable codec — AC-3 /
/// FLAC over TrueHD — when the premium track is a measured reliability/cost
/// problem) is deliberately deferred: it is route-level and measurement-gated
/// (plan §5.2), and we never silently downgrade a track that plays fine. This
/// seam picks one stream index at open; in-session track switching stays a
/// non-goal but is not precluded.
fn choose_audio(
    cands: &[AudioCandidate],
    preferred: Option<usize>,
    best: Option<usize>,
) -> Option<(usize, &'static str)> {
    if let Some(c) = cands.iter().find(|c| c.forced) {
        return Some((c.index, "forced disposition"));
    }
    if let Some(c) = cands.iter().find(|c| c.default) {
        return Some((c.index, "default disposition"));
    }
    if let Some(i) = preferred {
        return Some((i, "preferred disc language"));
    }
    if let Some(b) = best {
        return Some((b, "best heuristic"));
    }
    cands.first().map(|c| (c.index, "first audio track"))
}

// Compare primary languages through the same ISO 639 aliases as the menu.
// Keep stream order on a tie: the main mix precedes its compatibility
// stream, and a film can have a commentary in the same language.
fn preferred_audio(
    languages: &[(usize, impl AsRef<str>)],
    preferences: impl IntoIterator<Item = impl AsRef<str>>,
) -> Option<usize> {
    fn primary(tag: &str) -> String {
        let code = tag
            .split(['-', '_'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        crate::tracks::language_display(&code)
    }
    for tag in preferences {
        let wanted = primary(tag.as_ref());
        if let Some((index, _)) = languages
            .iter()
            .find(|(_, lang)| primary(lang.as_ref()) == wanted)
        {
            return Some(*index);
        }
    }
    None
}

/// Apply [`choose_audio`] over a live FFmpeg input: collect the audio streams'
/// dispositions in stream order and fold in FFmpeg's `best(Audio)` pick as the
/// heuristic fallback. `None` when the container carries no audio.
pub(super) fn select_audio_stream(
    ctx: &ff::format::context::Input,
    disc: Option<&std::collections::BTreeMap<u16, String>>,
) -> Option<(usize, &'static str)> {
    use ff::format::stream::Disposition;
    let cands: Vec<AudioCandidate> = ctx
        .streams()
        .filter(|s| s.parameters().medium() == ff::media::Type::Audio)
        .map(|s| {
            let d = s.disposition();
            AudioCandidate {
                index: s.index(),
                default: d.contains(Disposition::DEFAULT),
                forced: d.contains(Disposition::FORCED),
            }
        })
        .collect();
    let best = ctx
        .streams()
        .best(ff::media::Type::Audio)
        .map(|s| s.index());
    let preferred = disc.and_then(|languages| {
        if cands.len() < 2 || cands.iter().any(|c| c.default || c.forced) {
            return None;
        }
        let tagged: Vec<_> = ctx
            .streams()
            .filter(|s| s.parameters().medium() == ff::media::Type::Audio)
            .filter_map(|s| {
                Some((
                    s.index(),
                    super::tracks::stream_language(&s, Some(languages))?,
                ))
            })
            .collect();
        preferred_audio(&tagged, sys_locale::get_locales())
    });
    choose_audio(&cands, preferred, best)
}

pub struct FfAudioDecoder {
    input: FfInput<'static>,
    /// Selected audio stream index — the packet filter.
    index: usize,
    /// Stable picker key, which can differ from the packet filter on DVDs.
    track_key: usize,
    decoder: ff::decoder::Audio,
    rate: u32,
    /// The source's native channel count (the decode/interleave stride).
    channels: u16,
    /// Channels actually emitted: `min(channels, cap)` — >2-channel sources
    /// fold to stereo for sinks whose graphs only take mono/stereo
    /// (AVAudioEngine; the MKV-5.1 crash). Native when uncapped (PipeWire
    /// downmixes itself).
    out_channels: u16,
    /// The **speaker mask** of the emitted layout (WAVE/`KSAUDIO_SPEAKER` bit
    /// values — FFmpeg's native order uses the same ones), or `None` when the
    /// container never said. `Some(0x3)` when folded to stereo.
    layout_mask: Option<u64>,
    /// The time base of everything here (num, den), for PTS↔Duration: one tick for each sample.
    time_base: (i32, i32),
    /// The stream's own, which decoded frames have.
    ticks: (i32, i32),
    /// The packets' times are only estimates, so count samples from the start.
    counting: bool,
    /// First-frame PTS (stream units) — the session-relative zero.
    origin: Option<i64>,
    /// Container-declared start time, the origin fallback for pre-read seeks.
    start_time: Option<i64>,
    packet: ff::Packet,
    eof_sent: bool,
    damage: super::Damage,
    at_eof: bool,
    /// Interleaved samples decoded but not yet handed out.
    pending: Vec<f32>,
    /// Native interleave space reused across packets when folding to stereo.
    scratch: Vec<f32>,
    mix: MovieMix,
    /// Frames since the last packet timestamp. Round cumulative time once
    /// because the lookahead normally leaves pending audio across reads.
    pts_frames: usize,
    /// Media position (stream units) of `pending[0]` — the seek-discard cursor
    /// and the landing report.
    pending_pts: i64,
    /// Post-seek: drop decoded audio before this target (stream units).
    discard_until: Option<i64>,
    /// A track's facts, read from the same open (restricted opens only).
    facts: Option<crate::audio_input::AudioFacts>,
    /// For an Ogg track, the page guard's verdict (ended early: the rest can't be shown).
    ogg: Option<std::sync::Arc<super::ogg_guard::OggStatus>>,
    /// How a song was opened, to do it again. `None` for a film's sound.
    #[cfg(feature = "ffprobe")]
    song: Option<(crate::audio_input::AudioInput, u16)>,
    #[cfg(feature = "ffprobe")]
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// For an Ogg file with several songs in a row. The rest of this is the one that's playing.
    #[cfg(feature = "ffprobe")]
    chain: Option<Box<super::ogg_links::Chain>>,
}

// SAFETY: the decoder is a single-owner value used strictly through `&mut self`
// — moving it whole to a sink's feeder thread (the Linux path) is sound.
// Every field is owned heap state: the FFmpeg contexts (format/AVIO/codec/packet)
// carry no thread affinity (libav requires only external synchronization, which
// exclusive ownership provides), the in-RAM cursor owns an `Arc<Vec<u8>>` (Send),
// and the interrupt state's cancel pointer is null on this path (`open` passes
// no borrowed flag; the watchdog fields are atomics).
unsafe impl Send for FfAudioDecoder {}

impl FfAudioDecoder {
    /// Open the container's best audio stream at its native channel count.
    /// `Err` when there is none (the caller treats that as
    /// `AudioClockState::Absent`, not a failure).
    pub fn open(input: &VideoInput) -> Result<FfAudioDecoder, String> {
        Self::open_capped(input, u16::MAX)
    }

    /// [`open`](Self::open) with an output channel ceiling: sources wider than
    /// `max_channels` (5.1/7.1) are folded to stereo with linked peak limiting.
    /// The macOS sink uses 2 —
    /// AVAudioEngine's graph rejects wider-than-stereo standard formats there.
    pub fn open_capped(input: &VideoInput, max_channels: u16) -> Result<FfAudioDecoder, String> {
        Self::open_track(input, max_channels, None)
    }

    /// [`open_capped`](Self::open_capped) with an explicit **track key** (task #99): the
    /// user's chosen audio track, or `None` to apply the automatic policy.
    ///
    /// The track choice used to be baked *inside* this function, which is why nothing could
    /// switch audio: there was no way to ask for a different one, and no way to learn which
    /// one you got. Both are parameters/facts now — see [`stream_index`](Self::stream_index).
    ///
    /// A `track` naming a stream that is missing or isn't audio **falls back to the policy**
    /// rather than failing: a stale selection should cost you the *choice*, not the sound.
    pub fn open_track(
        input: &VideoInput,
        max_channels: u16,
        track: Option<usize>,
    ) -> Result<FfAudioDecoder, String> {
        Self::open_movie(input, max_channels, track, false)
    }

    /// Movie playback with optional level matching before user volume.
    pub fn open_movie(
        input: &VideoInput,
        max_channels: u16,
        track: Option<usize>,
        night_mode: bool,
    ) -> Result<Self, String> {
        // Playback open (task #133): this input reads the full interleaved
        // container (matroskadec fetches every payload regardless of stream
        // selection) AND its clock is the session's pacing master — so it gets
        // the read-ahead ring like the video input. Deliberately NO stream
        // discard here: it saves no Matroska bytes and would risk the `-1`
        // default-stream seek below (see `seek`'s comment).
        let opened = FfInput::open_playback(input, None)?;
        let dvd = matches!(input, VideoInput::Dvd(_));
        Self::from_opened(
            opened,
            dvd,
            input.disc_stream_languages(),
            max_channels,
            track,
            night_mode,
        )
    }

    /// A **track** (task #179): opened on the restricted input only (audio plan §5.4), at its
    /// native channel count up to `max_channels`, with no level matching. Its facts come from
    /// the same open ([`facts`](Self::facts)).
    #[cfg(feature = "ffprobe")]
    pub fn open_audio(
        input: &crate::audio_input::AudioInput,
        max_channels: u16,
    ) -> Result<Self, super::restricted::RestrictedError> {
        use super::ogg_links::{links, Chain};
        let me = Self::open_song(input, max_channels)?;
        let Some(songs) = me.ogg.as_ref().and_then(|_| links(input, None)) else {
            return Ok(me);
        };
        let mut me = Self::open_song(&songs.all[0].input, max_channels)?;
        me.facts = Some(songs.facts);
        me.chain = Some(Box::new(Chain {
            links: songs.all,
            now: 0,
            rate: me.rate,
            channels: me.out_channels,
            mask: me.layout_mask,
            to: None,
            max_channels,
            done: false,
            early: songs.cut,
        }));
        Ok(me)
    }

    #[cfg(feature = "ffprobe")]
    fn open_song(
        input: &crate::audio_input::AudioInput,
        max_channels: u16,
    ) -> Result<Self, super::restricted::RestrictedError> {
        use super::restricted::{open_restricted_streams, Purpose, RestrictedError};
        let opened = open_restricted_streams(input, Purpose::Playback, None)?;
        let ogg = opened.ogg.clone();
        let format = opened.format;
        let mut me = Self::from_opened(opened.input, false, None, max_channels, None, false)
            .map_err(|e| RestrictedError::Unreadable(format!("{}: {e}", input.display_name())))?;
        me.facts = Some(super::audio_facts::read(&mut me.input, me.index, format));
        me.ogg = ogg;
        me.song = Some((input.clone(), max_channels));
        Ok(me)
    }

    /// The track's facts, from the open (`None` for a film's audio).
    pub fn facts(&self) -> Option<&crate::audio_input::AudioFacts> {
        self.facts.as_ref()
    }

    /// How long the recording is: a track's facts, else what the container says (a film). `None`
    /// when neither knows.
    pub fn length(&mut self) -> Option<Duration> {
        if let Some(d) = self.facts.as_ref().and_then(|f| f.duration) {
            return Some(d);
        }
        let us = self.input.ctx().duration();
        (us > 0).then(|| Duration::from_micros(us as u64))
    }

    /// Whether an Ogg track stopped early because its pages would make FFmpeg hold too much:
    /// "the rest of this file can't be shown" (audio plan §5.4).
    pub fn ended_early(&self) -> bool {
        #[cfg(feature = "ffprobe")]
        if self.chain.as_ref().is_some_and(|c| c.early) {
            return true;
        }
        self.ogg.as_ref().is_some_and(|s| s.ended())
    }

    fn from_opened(
        mut opened: FfInput<'static>,
        dvd: bool,
        disc_languages: Option<&std::collections::BTreeMap<u16, String>>,
        max_channels: u16,
        track: Option<usize>,
        night_mode: bool,
    ) -> Result<Self, String> {
        let (index, rate, channels, native_mask, time_base, start_time) = {
            let ctx = opened.ctx();
            // The user's pick, but only if it really is an audio stream in *this* container.
            let chosen = track.and_then(|key| {
                ctx.streams()
                    .find(|s| {
                        super::tracks::stream_key(s, dvd) == key
                            && s.parameters().medium() == ff::media::Type::Audio
                    })
                    .map(|s| s.index())
            });
            // R10: an explicit, tested track-selection policy, not blind `best(Audio)`.
            let (index, reason) = match chosen {
                Some(i) => (i, "user selection"),
                None => select_audio_stream(ctx, disc_languages).ok_or("no audio track")?,
            };
            if diag() {
                eprintln!("[blaze-video] audio track: stream #{index} ({reason})");
            }
            let stream = ctx
                .streams()
                .find(|s| s.index() == index)
                .ok_or("selected audio stream vanished")?;
            let par = stream.parameters();
            let (rate, channels, native_mask) = unsafe {
                let p = par.as_ptr();
                // FFmpeg's NATIVE channel-order mask uses the same bit values as
                // Windows' `KSAUDIO_SPEAKER` / WAVEFORMATEXTENSIBLE masks — the
                // fact `layout_mask` exists to carry. Any other order (unspec,
                // custom, ambisonic) has no mask to claim.
                let mask = ((*p).ch_layout.order
                    == ff::ffi::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE)
                    .then(|| (*p).ch_layout.u.mask)
                    .filter(|&m| m != 0);
                (
                    (*p).sample_rate.max(0) as u32,
                    (*p).ch_layout.nb_channels.max(0) as u16,
                    mask,
                )
            };
            let tb = stream.time_base();
            let st = stream.start_time();
            (
                index,
                rate,
                channels,
                native_mask,
                (tb.numerator(), tb.denominator()),
                (st != ff::ffi::AV_NOPTS_VALUE).then_some(st),
            )
        };
        if rate == 0 || channels == 0 {
            return Err("audio track has no format".into());
        }
        if time_base.0 <= 0 || time_base.1 <= 0 {
            return Err("audio track has an invalid time base".into());
        }
        let stream = opened
            .ctx()
            .streams()
            .find(|s| s.index() == index)
            .ok_or("audio stream vanished")?;
        let track_key = super::tracks::stream_key(&stream, dvd);
        // Count in samples. Some clocks tick once for a whole packet, every 1.7 s in Musepack, and in
        // finer ones a frame's length is rounded.
        let (ticks, time_base) = (time_base, (1, rate as i32));
        let start_time = start_time.map(|t| t.rescale(ticks, time_base));
        let decoder = ff::codec::context::Context::from_parameters(stream.parameters())
            .and_then(|mut c| {
                // Without it FFmpeg cuts an encoder's padding off the first frame but leaves its time
                // as it was, and every place after a seek is off by that much.
                // SAFETY: the context is ours, and it isn't open yet.
                unsafe { (*c.as_mut_ptr()).pkt_timebase = stream.time_base().into() };
                c.decoder().audio()
            })
            .map_err(|e| format!("FFmpeg audio decoder: {e}"))?;
        let out_channels = if channels > max_channels.max(2) {
            2
        } else {
            channels
        };
        // The layout of what this decoder EMITS: folded output is plain stereo;
        // native output carries the container's own speaker mask (when it has one).
        let layout_mask = if out_channels != channels {
            Some(0x3) // FL | FR
        } else {
            native_mask
        };
        Ok(FfAudioDecoder {
            input: opened,
            index,
            track_key,
            decoder,
            rate,
            channels,
            out_channels,
            layout_mask,
            time_base,
            origin: None,
            ticks,
            counting: false,
            start_time,
            packet: ff::Packet::empty(),
            eof_sent: false,
            damage: super::Damage::default(),
            at_eof: false,
            pending: Vec::new(),
            scratch: Vec::new(),
            mix: MovieMix::new(
                rate,
                channels.into(),
                native_mask,
                out_channels != channels,
                night_mode,
            ),
            pts_frames: 0,
            pending_pts: 0,
            discard_until: None,
            facts: None,
            ogg: None,
            #[cfg(feature = "ffprobe")]
            song: None,
            #[cfg(feature = "ffprobe")]
            cancel: None,
            #[cfg(feature = "ffprobe")]
            chain: None,
        })
    }

    /// Preserve the current session's setting when opening a different track.
    pub fn night_mode(&self) -> bool {
        self.mix.night_mode()
    }

    /// Arm an owned cancel flag (plan 1F): the owner (the macOS feeder queue's
    /// `SessionAudioDecoder`) flips this shared `Arc` on teardown so a blocking
    /// network read aborts inside libav instead of holding the queue for the full
    /// op-deadline. No-op-safe to skip (the watchdog is the fallback).
    pub fn arm_cancel(&mut self, cancel: std::sync::Arc<std::sync::atomic::AtomicBool>) {
        #[cfg(feature = "ffprobe")]
        {
            self.cancel = Some(cancel.clone());
        }
        self.input.set_cancel(cancel);
    }

    /// The catalog's `TrackLocator::FfStream` for the actual audio stream.
    /// This is its DVD substream ID or, elsewhere, its container index.
    ///
    /// This is the fact that makes an honest audio picker possible. The policy inside
    /// [`open_track`](Self::open_track) is a *decision*, and until it was reported the app
    /// genuinely did not know which track it was playing — so a picker could not tick a row
    /// without guessing, and a guess that disagreed with the sound would be worse than no
    /// tick. It is also how a fallback stays honest: ask for a stale track, get the policy's
    /// pick, and this says which one that was.
    pub fn stream_index(&self) -> usize {
        self.track_key
    }

    /// The speaker mask of the emitted layout, in WAVE/`KSAUDIO_SPEAKER` bit
    /// values (FFmpeg's native channel order uses the same bits) — what a
    /// `WAVEFORMATEXTENSIBLE` sink declares so >2-channel audio is unambiguous.
    /// `None` when the container never named its layout.
    pub fn layout_mask(&self) -> Option<u64> {
        #[cfg(feature = "ffprobe")]
        if let Some(chain) = &self.chain {
            return chain.mask;
        }
        self.layout_mask
    }

    /// Native sample rate — the sinks hand this to the device layer verbatim.
    pub fn rate(&self) -> u32 {
        #[cfg(feature = "ffprobe")]
        if let Some(chain) = &self.chain {
            return chain.rate;
        }
        self.rate
    }
    /// Emitted channel count (the interleaved stride of [`read`](Self::read)'s
    /// output) — native, or 2 when a wider source is folded down. Deliberately
    /// NOT the `channels` field (clippy misreads the name-mismatch): the
    /// sinks must size buffers by what leaves this decoder, not the source.
    #[allow(clippy::misnamed_getters)]
    pub fn channels(&self) -> u16 {
        #[cfg(feature = "ffprobe")]
        if let Some(chain) = &self.chain {
            return chain.channels;
        }
        self.out_channels
    }
    /// The stream is fully drained — an empty [`read`](Self::read) is final.
    pub fn at_eof(&self) -> bool {
        #[cfg(feature = "ffprobe")]
        if let Some(chain) = &self.chain {
            return chain.done;
        }
        self.drained()
    }

    fn drained(&self) -> bool {
        self.at_eof && self.pending.is_empty()
    }

    /// Decode and return up to `max_frames` interleaved sample frames
    /// (`len == n * channels`). Empty only at end-of-stream. Bounded on hostile
    /// input by the interrupt watchdog + a packet budget; a watchdog abort surfaces
    /// as [`AudioError::Interrupted`] (transient — the caller may retry).
    pub fn read(&mut self, max_frames: usize) -> Result<Vec<f32>, AudioError> {
        #[cfg(feature = "ffprobe")]
        if let Some(mut chain) = self.chain.take() {
            let result = self.read_chain(&mut chain, max_frames);
            self.chain = Some(chain);
            return result;
        }
        self.read_song(max_frames)
    }

    #[cfg(feature = "ffprobe")]
    fn read_chain(
        &mut self,
        chain: &mut super::ogg_links::Chain,
        max_frames: usize,
    ) -> Result<Vec<f32>, AudioError> {
        while !chain.done {
            let ask = chain.to.as_ref().map(|c| c.input_frames(max_frames));
            let got = self.read_song(ask.unwrap_or(max_frames))?;
            let ended = got.is_empty() && self.drained();
            let out = match &mut chain.to {
                Some(to) => to
                    .run((!ended).then_some(&got))
                    .map_err(AudioError::Fatal)?,
                None => got,
            };
            if !out.is_empty() {
                return Ok(out);
            }
            if ended {
                match chain.now + 1 {
                    next if next < chain.links.len() => self.enter(chain, next)?,
                    _ => chain.done = true,
                }
            }
        }
        Ok(Vec::new())
    }

    /// Go to the beginning of another song. What comes out stays as it was.
    #[cfg(feature = "ffprobe")]
    fn enter(&mut self, chain: &mut super::ogg_links::Chain, to: usize) -> Result<(), AudioError> {
        let open = Self::open_song(&chain.links[to].input, chain.max_channels);
        let mut song = open.map_err(|e| AudioError::Fatal(e.to_string()))?;
        if let Some(cancel) = self.cancel.take() {
            song.arm_cancel(cancel);
        }
        chain.early |= self.ogg.as_ref().is_some_and(|s| s.ended());
        let (from, out) = ((song.rate, song.out_channels), (chain.rate, chain.channels));
        chain.to = (from != out)
            .then(|| super::ogg_links::Converter::new(from, out))
            .transpose()
            .map_err(AudioError::Fatal)?;
        song.facts = self.facts.take();
        *self = song;
        (chain.now, chain.done) = (to, false);
        Ok(())
    }

    #[cfg(feature = "ffprobe")]
    fn seek_chain(
        &mut self,
        chain: &mut super::ogg_links::Chain,
        to: Duration,
    ) -> Result<Duration, AudioError> {
        let before = chain.links.partition_point(|l| l.start <= to);
        self.enter(chain, before.saturating_sub(1))?;
        let within = to.saturating_sub(chain.links[chain.now].start);
        if !within.is_zero() {
            self.seek_song(within)?;
        }
        Ok(to)
    }

    fn read_song(&mut self, max_frames: usize) -> Result<Vec<f32>, AudioError> {
        self.input.set_op_deadline(Some(OP_DEADLINE));
        let r = self.read_inner(max_frames);
        self.input.set_op_deadline(None);
        r
    }

    fn read_inner(&mut self, max_frames: usize) -> Result<Vec<f32>, AudioError> {
        let want = max_frames.saturating_mul(self.out_channels as usize);
        // Packets fed to the decoder SINCE THE LAST PRODUCED FRAME — the true
        // "decoder is stuck / corrupt" signal. It must NOT count packets during a
        // long-but-healthy post-seek discard: a keyframe seek lands before the
        // target and decodes-and-discards audio forward to land precisely, which on
        // a sparse-keyframe 4K encode is far more than a total-packet bound like
        // 4096 (the owner's "backward seek breaks audio" — the discard window
        // overran the guard and faked a corrupt-input error). Reset on every frame.
        let mut stuck = 0usize;
        let buffered = want.saturating_add(self.mix.lookahead_samples());
        while self.pending.len() < buffered && !self.at_eof {
            let mut decoded = ff::frame::Audio::empty();
            if self.decoder.receive_frame(&mut decoded).is_ok() {
                stuck = 0; // the decoder is alive (this frame may be discarded)
                self.damage.came = true;
                self.absorb(&decoded)?;
                continue;
            }
            if self.eof_sent {
                self.at_eof = true;
                break;
            }
            if stuck >= MAX_PACKETS_PER_READ {
                return Err(AudioError::Fatal(
                    "audio stream produced no frame (corrupt input?)".into(),
                ));
            }
            let read = match super::read_into_reused(&mut self.packet, self.input.ctx()) {
                Err(e) => match self.damage.ends(&e) {
                    Some(false) => continue,
                    Some(true) => Err(ff::Error::Eof),
                    None => Err(e),
                },
                ok => ok,
            };
            match read {
                Ok(()) => {
                    self.damage.misses = 0;
                    if self.packet.stream() == self.index {
                        stuck += 1;
                        let _ = self.decoder.send_packet(&self.packet); // bad packet → skip
                    }
                }
                Err(ff::Error::Eof) => {
                    let _ = self.decoder.send_eof();
                    self.eof_sent = true;
                }
                Err(ff::Error::Other { errno }) if errno == ff::util::error::EAGAIN => {}
                // The op-deadline watchdog (or a cancel flag) aborted the read —
                // transient (a slow network read), not corruption. Let the caller
                // rebuffer and retry (plan 1G) rather than treat it as terminal.
                Err(ff::Error::Exit) => return Err(AudioError::Interrupted),
                Err(e) => return Err(AudioError::Fatal(format!("FFmpeg audio read: {e}"))),
            }
        }
        let take = want.min(self.pending.len());
        if take > 0 {
            // Anchor the session-relative zero at the first delivered sample's PTS,
            // before we advance the cursor. Explicit now — the unit converter below
            // is side-effect-free (was fused into `frames_to_units`, a refactor trap).
            self.anchor_origin();
        }
        self.mix.process(&mut self.pending, take);
        let out: Vec<f32> = self.pending.drain(..take).collect();
        let before = self.frames_to_units(self.pts_frames);
        self.pts_frames += take / self.mix.channels();
        self.pending_pts = self
            .pending_pts
            .saturating_add(self.frames_to_units(self.pts_frames) - before);
        Ok(out)
    }

    /// Fold one decoded frame into `pending`, honoring a post-seek discard.
    fn absorb(&mut self, decoded: &ff::frame::Audio) -> Result<(), AudioError> {
        let said = decoded.timestamp().filter(|_| !self.counting);
        let said = said.map(|t| t.rescale(self.ticks, self.time_base));
        let mut ts = said.unwrap_or(self.pending_pts);
        let mut early = 0;
        if self.pending.is_empty() {
            self.pending_pts = ts;
            self.pts_frames = 0;
        }
        if let Some(target) = self.discard_until {
            let end = ts + self.frames_to_units(decoded.samples());
            if end <= target {
                // Wholly before the target. Only a packet's first frame has a time, so keep count.
                (self.pending_pts, self.pts_frames) = (end, 0);
                return Ok(());
            }
            // It begins before the target, by up to 26 s in Monkey's Audio.
            early = self.units_to_frames(target - ts).min(decoded.samples());
            // Musepack's decoder keeps the first 0.8 s after a seek to itself, so at the beginning of a
            // song it can't get there.
            #[cfg(feature = "ffprobe")]
            {
                let near = self.duration_to_units(Duration::from_secs(5));
                let base = self.origin.or(self.start_time).unwrap_or(0);
                let late = self.units_to_frames(ts - target) > self.rate as usize / 200;
                if late && target - base < near && !self.counting && self.start_over(target) {
                    return Ok(());
                }
            }
            ts += self.frames_to_units(early);
            self.discard_until = None;
            self.pending.clear();
            self.pending_pts = ts;
            self.pts_frames = 0;
        }
        // The interleaver and speaker matrix both use the opened track's stride.
        // SAFETY: the received frame is live for this borrow, including its layout.
        if unsafe { (*decoded.as_ptr()).ch_layout.nb_channels } != i32::from(self.channels) {
            return Err(AudioError::Fatal(
                "audio channel count changed during playback".into(),
            ));
        }
        let fold = self.out_channels != self.channels;
        let dst = if fold {
            self.scratch.clear();
            &mut self.scratch
        } else {
            &mut self.pending
        };
        append_interleaved_f32(decoded, self.channels.into(), dst)
            .map_err(|fmt| AudioError::Fatal(format!("unsupported audio sample format: {fmt}")))?;
        let early = early * usize::from(self.channels);
        if fold {
            self.mix.append(&self.scratch[early..], &mut self.pending);
        } else if early > 0 {
            self.pending.drain(..early); // the only frame in there
        }
        Ok(())
    }

    /// In-place seek: demuxer to ≤ `to`, decoder flushed, forward discard to
    /// the target inside [`read`](Self::read). Returns the target's normalized
    /// position (the sink's new clock epoch — audio frames are ~20 ms, so the
    /// landing is within one frame of it).
    pub fn seek(&mut self, to: Duration) -> Result<Duration, AudioError> {
        #[cfg(feature = "ffprobe")]
        if let Some(mut chain) = self.chain.take() {
            let result = self.seek_chain(&mut chain, to);
            self.chain = Some(chain);
            return result;
        }
        self.seek_song(to)
    }

    fn seek_song(&mut self, to: Duration) -> Result<Duration, AudioError> {
        let base = self.origin.or(self.start_time).unwrap_or(0);
        // A seek BEFORE the first read (a resume, or the re-position after a track
        // switch) must pin the media-zero base NOW: otherwise `anchor_origin` later
        // anchors `origin` at this seek's landing, and every subsequent seek and
        // `position()` is offset by it — resume at 20:00 then scrub to 5:00 made the
        // discard target 25:00, silently chewing 20 minutes of audio (or EOF-ing).
        // Found by the track-switch tests (macos-video-smoothness §2/§4).
        if self.origin.is_none() {
            self.origin = Some(base);
        }
        let target = base.saturating_add(self.duration_to_units(to));
        // Seek the DEFAULT stream (index -1, AV_TIME_BASE units), NOT the audio
        // stream. Matroska Cues index the VIDEO track, so `avformat_seek_file` by
        // the audio stream index finds no index entries and falls back to a
        // byte-position linear scan — measured ~73 s over SMB on a 16 GB 4K clip,
        // which then blew the op-deadline watchdog and corrupted the demuxer (the
        // owner's "audio never recovers after a network seek", plan §7/1E). Seeking
        // by -1 uses the video Cues (~20-40 ms) and the forward-discard below still
        // lands the audio precisely on `target` (audio units, within a GOP).
        // Both steps need the same absolute timestamp. Seeking by elapsed time
        // alone makes us reread the stream's start offset on every seek (often
        // many seconds of interleaved video for a Blu-ray transport stream).
        let av_target = demux_target_us(target, self.time_base);
        #[cfg(not(feature = "ffprobe"))]
        let rc = self.input.seek_playback(-1, av_target, OP_DEADLINE);
        #[cfg(feature = "ffprobe")]
        let rc = if self.song.is_some() {
            let start = demux_target_us(self.start_time.unwrap_or(0), self.time_base);
            // Musepack SV8's decoder keeps a whole packet, which its clock counts as one.
            let packets = 3_i64.rescale(self.ticks, (1, ff::ffi::AV_TIME_BASE));
            // An Ogg page has a time only at its end, and the last page's is cut short.
            let page = if self.ogg.is_some() { 1_100_000 } else { 0 };
            let early = av_target - packets.max(RUN_UP_US).max(page);
            // Shorten claims that it can, and lands somewhere else.
            let honest = self.decoder.id() != ff::codec::Id::SHORTEN;
            let rc = match honest {
                // An encoder's lead-in is before the start, but not every format looks there.
                true => match self.input.seek_back(-1, early, OP_DEADLINE) {
                    ..0 if early < start => self.input.seek_back(-1, start, OP_DEADLINE),
                    rc => rc,
                },
                false => -1,
            };
            // Rather from the beginning again than on from somewhere behind the target.
            if rc < 0 && ff::Error::from(rc) != ff::Error::Exit && self.start_over(target) {
                return Ok(to);
            }
            rc
        } else {
            self.input.seek_playback(-1, av_target, OP_DEADLINE)
        };
        if rc < 0 {
            // A watchdog/cancel abort mid-seek is transient (a slow network seek) —
            // recoverable; anything else is a real seek failure (plan 1G).
            return Err(if ff::Error::from(rc) == ff::Error::Exit {
                AudioError::Interrupted
            } else {
                AudioError::Fatal(format!("audio seek failed: {}", ff::Error::from(rc)))
            });
        }
        self.decoder.flush();
        self.counting = false;
        self.eof_sent = false;
        self.at_eof = false;
        self.pending.clear();
        self.mix.reset();
        self.discard_until = Some(target);
        Ok(to)
    }

    /// For a format that has no way to seek, such as Shorten: from its beginning, and all that's before
    /// `target` is decoded and dropped, some hundred times as fast as it plays.
    #[cfg(feature = "ffprobe")]
    fn start_over(&mut self, target: i64) -> bool {
        let Some((input, max_channels)) = self.song.clone() else {
            return false;
        };
        let Ok(mut again) = Self::open_song(&input, max_channels) else {
            return false;
        };
        if let Some(cancel) = &self.cancel {
            again.input.set_cancel(cancel.clone());
        }
        (again.facts, again.origin) = (self.facts.take(), self.origin);
        (again.discard_until, again.cancel) = (Some(target), self.cancel.take());
        (again.counting, again.pending_pts) = (true, self.origin.or(self.start_time).unwrap_or(0));
        *self = again;
        true
    }

    /// Normalized media position of the NEXT sample [`read`](Self::read) will
    /// return — the sink anchors its played-position clock here after open/seek.
    pub fn position(&self) -> Duration {
        #[cfg(feature = "ffprobe")]
        if let Some(chain) = &self.chain {
            return chain.links[chain.now].start + self.position_in_song();
        }
        self.position_in_song()
    }

    fn position_in_song(&self) -> Duration {
        let base = self.origin.or(self.start_time).unwrap_or(0);
        let units = self.pending_pts.saturating_sub(base).max(0);
        let (num, den) = self.time_base;
        if num <= 0 || den <= 0 {
            return Duration::ZERO;
        }
        Duration::from_secs_f64(units as f64 * num as f64 / den as f64)
    }

    /// Anchor the session-relative zero (`origin`) at the current `pending_pts` —
    /// the PTS of the first sample actually delivered. Idempotent (sets `origin`
    /// once, only when there is pending audio to anchor to). Split out of
    /// `frames_to_units` so unit conversion carries no hidden clock side effect.
    fn anchor_origin(&mut self) {
        if self.origin.is_none() && !self.pending.is_empty() {
            self.origin = Some(self.pending_pts);
        }
    }

    /// Pure conversion: `frames` (per-channel sample count) → stream time-base
    /// units. No side effects.
    fn frames_to_units(&self, frames: usize) -> i64 {
        let (num, den) = self.time_base;
        if num <= 0 || den <= 0 || self.rate == 0 {
            return 0;
        }
        (frames as f64 / self.rate as f64 * den as f64 / num as f64).round() as i64
    }

    fn units_to_frames(&self, units: i64) -> usize {
        let (num, den) = self.time_base;
        let seconds = units.max(0) as f64 * f64::from(num) / f64::from(den.max(1));
        (seconds * f64::from(self.rate)).round() as usize
    }

    fn duration_to_units(&self, d: Duration) -> i64 {
        let (num, den) = self.time_base;
        if num <= 0 || den <= 0 {
            return 0;
        }
        (d.as_secs_f64() * den as f64 / num as f64).round() as i64
    }
}

/// avformat_seek_file with stream index -1 uses AV_TIME_BASE units.
fn demux_target_us(pts: i64, time_base: (i32, i32)) -> i64 {
    pts.rescale(time_base, (1, ff::ffi::AV_TIME_BASE))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn demux_seek_uses_the_same_absolute_timestamp_as_audio_discard() {
        // Transport stream begins at 11.65 s on a 90 kHz clock. Seeking to
        // movie second 20 must skip the same initial offset as the audio reader.
        let absolute = 1_048_500 + 20 * 90_000;
        assert_eq!(demux_target_us(absolute, (1, 90_000)), 31_650_000);
        assert_eq!(demux_target_us(20_000, (1, 1000)), 20_000_000);
        assert_eq!(demux_target_us(-48, (1, 48_000)), -1000);
    }

    fn fixture(name: &str) -> PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video")
            .join(name)
    }

    fn open(name: &str) -> FfAudioDecoder {
        FfAudioDecoder::open(&VideoInput::Path(fixture(name))).expect("open audio")
    }

    /// The place a song says it's at after a seek is where its samples are.
    #[cfg(feature = "ffprobe")]
    #[test]
    fn a_song_is_where_it_says_after_a_seek() {
        use crate::audio_input::AudioInput;
        let input = AudioInput::file(fixture("sound_only.mp4"));
        let mut song = FfAudioDecoder::open_audio(&input, 2).unwrap();
        let (rate, channels) = (song.rate(), usize::from(song.channels()));
        let mut all = vec![];
        while !song.at_eof() {
            all.extend(song.read(4096).unwrap());
        }
        let length = all.len() / channels;
        for at in [length / 2 + 7, 0, 333, length / 3, length - 700] {
            let to = Duration::from_secs_f64(at as f64 / f64::from(rate));
            song.seek(to).unwrap();
            let got = song.read(600).unwrap();
            let here = song.position().as_secs_f64() * f64::from(rate);
            let begin = here.round() as usize - got.len() / channels;
            assert!(begin.abs_diff(at) <= 1, "{begin}, not {at}");
            let there = &all[begin * channels..][..got.len()];
            let off = got.iter().zip(there).map(|(a, b)| (a - b).abs());
            assert!(off.fold(0.0, f32::max) < 0.01, "at {at}");
        }
    }

    /// Diagnostic (opt-in): can this build's FFmpeg decode a real clip's audio? On
    /// Windows "this build" is the **trimmed demux tree** (task #100), whose audio
    /// decoders were deliberately kept for channel-layout naming — this probes the
    /// deciding fact for the movie-audio fallback (AC-3/E-AC-3/DTS, which MF refuses).
    /// `PB_FF_AUDIO_CLIP=<path> cargo test -p blaze-decode --features ffprobe --lib diag_ff_audio_decode -- --ignored --nocapture`
    #[test]
    #[ignore = "diagnostic — needs PB_FF_AUDIO_CLIP"]
    fn diag_ff_audio_decode() {
        let Ok(clip) = std::env::var("PB_FF_AUDIO_CLIP") else {
            eprintln!("PB_FF_AUDIO_CLIP not set — skipping");
            return;
        };
        let t0 = std::time::Instant::now();
        let mut d = FfAudioDecoder::open(&VideoInput::Path(clip.clone().into())).expect("open");
        eprintln!(
            "{clip}\n  stream #{}, {} Hz, {} ch (open {:?})",
            d.stream_index(),
            d.rate(),
            d.channels(),
            t0.elapsed()
        );
        let mut total = 0usize;
        let mut nonzero = false;
        for _ in 0..200 {
            let chunk = d.read(2400).expect("decode");
            if chunk.is_empty() {
                break;
            }
            nonzero |= chunk.iter().any(|s| s.abs() > 1e-6);
            total += chunk.len();
        }
        eprintln!(
            "  decoded {total} f32 samples ({:.1}s of audio), nonzero={nonzero}, wall {:?}",
            total as f64 / (d.rate().max(1) as u64 * d.channels().max(1) as u64) as f64,
            t0.elapsed()
        );
        assert!(total > 0, "must decode samples");
        assert!(nonzero, "must decode real audio, not silence");
    }

    /// 0D headless audio-decode margin (plan §6.0D): how much faster than
    /// real-time the selected audio track (e.g. TrueHD folded to stereo) decodes
    /// off a (network) share. Drains ~30 s of media and reports the speed-up.
    /// `PB_NET_TEST_MKV=/path cargo test -p blaze-decode --features ffvideo \
    ///   net_audio_throughput -- --nocapture --ignored`
    #[test]
    #[ignore = "needs PB_NET_TEST_MKV pointing at a large (network) container"]
    fn net_audio_throughput() {
        use std::time::Instant;
        let Ok(path) = std::env::var("PB_NET_TEST_MKV") else {
            eprintln!("skipping: set PB_NET_TEST_MKV");
            return;
        };
        let mut a =
            FfAudioDecoder::open_capped(&VideoInput::Path(PathBuf::from(path)), 2).expect("open");
        let rate = a.rate() as f64;
        let ch = a.channels() as f64;
        let want_frames = (rate * 30.0) as usize; // ~30 s of media
        let t = Instant::now();
        let mut got = 0usize;
        while got < want_frames {
            match a.read(48_000) {
                Ok(c) if c.is_empty() => break,
                Ok(c) => got += c.len() / ch as usize,
                Err(e) => {
                    eprintln!("[0d] audio read error: {e}");
                    break;
                }
            }
        }
        let wall = t.elapsed().as_secs_f64();
        let media = got as f64 / rate;
        eprintln!(
            "[0d] audio: {media:.1}s media ({ch} ch @ {rate:.0} Hz) in {wall:.2}s wall → {:.1}x real-time",
            media / wall.max(1e-6)
        );
    }

    /// Manual perf repro for the network-share post-seek stall (plan §7/1E owner
    /// report; 0D characterization). Point `PB_NET_TEST_MKV` at a large (network)
    /// container and it times open+probe, a first read, a seek to the midpoint,
    /// and the post-seek read — the exact `FfAudioDecoder` path the macOS sink
    /// drives — printing whether the post-seek read errors (the watchdog `Exit`,
    /// an SMB I/O error, …). Not run in CI (no fixture). Run with:
    /// `PB_NET_TEST_MKV=/path cargo test -p blaze-decode --features ffvideo \
    ///   net_seek_read_timing -- --nocapture --ignored`
    #[test]
    #[ignore = "needs PB_NET_TEST_MKV pointing at a large (network) container"]
    fn net_seek_read_timing() {
        use std::time::Instant;
        let Ok(path) = std::env::var("PB_NET_TEST_MKV") else {
            eprintln!("skipping: set PB_NET_TEST_MKV to a large (network) container");
            return;
        };
        let input = VideoInput::Path(PathBuf::from(&path));
        let t = Instant::now();
        let mut a = FfAudioDecoder::open_capped(&input, 2).expect("open");
        eprintln!(
            "[net] open+probe {:?} — rate {} ch {} (stream #{})",
            t.elapsed(),
            a.rate(),
            a.channels(),
            a.index
        );
        let t = Instant::now();
        let first = a.read(4800);
        eprintln!(
            "[net] first read {:?} — {:?} samples",
            t.elapsed(),
            first.as_ref().map(|c| c.len())
        );
        // Seek to the midpoint (the owner's "seek into the middle" repro).
        let target = Duration::from_secs(
            std::env::var("PB_NET_FWD")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(3600),
        );
        let t = Instant::now();
        let landed = a.seek(target);
        eprintln!("[net] seek({target:?}) -> {landed:?} in {:?}", t.elapsed());
        let t = Instant::now();
        let post = a.read(4800);
        eprintln!(
            "[net] post-seek read {:?} — {:?}, lands at {:?}",
            t.elapsed(),
            post.as_ref().map(|c| format!("{} samples", c.len())),
            a.position()
        );
        // The seek must be fast (video-Cues path, not the ~73 s audio-index linear
        // scan), error-free, and land within a GOP of the target.
        assert!(landed.is_ok(), "seek errored: {landed:?}");
        assert!(
            post.as_ref().is_ok_and(|c| !c.is_empty()),
            "post-seek read failed: {post:?}"
        );
        let pos = a.position();
        assert!(
            pos.abs_diff(target) <= Duration::from_secs(10),
            "landed at {pos:?}, expected ~{target:?}"
        );

        // A large BACKWARD seek (owner report 2026-07-13: backward still breaks).
        let back = Duration::from_secs(
            std::env::var("PB_NET_BACK")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(600),
        );
        let t = Instant::now();
        let landed_b = a.seek(back);
        eprintln!(
            "[net] BACK seek({back:?}) -> {landed_b:?} in {:?}",
            t.elapsed()
        );
        let t = Instant::now();
        let post_b = a.read(4800);
        eprintln!(
            "[net] post-BACK read {:?} — {:?}, lands at {:?}",
            t.elapsed(),
            post_b.as_ref().map(|c| format!("{} samples", c.len())),
            a.position()
        );
        assert!(landed_b.is_ok(), "back-seek errored: {landed_b:?}");
        assert!(
            post_b.as_ref().is_ok_and(|c| !c.is_empty()),
            "post-back-seek read failed: {post_b:?}"
        );
    }

    /// RMS of interleaved samples — a sine has substantial energy (~0.7 × peak).
    fn rms(s: &[f32]) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt()
    }

    /// The AAC tone fixture end-to-end: real rate/channels, a first chunk with
    /// real signal energy, EOS after ~the clip length, then empty-final reads.
    #[test]
    fn aac_tone_streams_with_real_energy_to_eos() {
        let mut a = open("color_with_tone.mp4");
        assert!(a.rate() >= 22_050, "rate {}", a.rate());
        assert!(a.channels() >= 1);
        let chunk = a.read(4800).expect("first chunk");
        assert_eq!(chunk.len(), 4800 * a.channels() as usize);
        assert!(rms(&chunk) > 0.05, "tone energy, got rms {}", rms(&chunk));
        // Drain: the 1 s fixture is 1 ± 0.2 s of frames.
        let mut total = chunk.len();
        loop {
            let c = a.read(48_000).expect("read");
            if c.is_empty() {
                break;
            }
            total += c.len();
        }
        assert!(a.at_eof());
        let secs = total as f64 / (a.rate() as f64 * a.channels() as f64);
        assert!((0.8..=1.3).contains(&secs), "drained {secs:.2}s");
        assert!(a.read(4800).expect("post-eos read").is_empty());
    }

    /// The macOS-fallback shape: Opus in WebM (AVFoundation can play neither).
    #[test]
    fn opus_webm_streams_with_real_energy() {
        let mut a = open("tone_vp9_opus.webm");
        assert_eq!(a.rate(), 48_000);
        let chunk = a.read(9600).expect("chunk");
        assert!(rms(&chunk) > 0.05, "rms {}", rms(&chunk));
    }

    /// In-place seek: after seek(1s) into the 2 s fixture, roughly one second
    /// of audio remains and the reported position tracks the target.
    #[test]
    fn seek_lands_near_the_target() {
        let mut a = open("tone_vp9_opus.webm");
        let _ = a.read(4800).expect("establish origin");
        a.seek(Duration::from_secs(1)).expect("seek");
        // A small read lands the discard; `position` then reports the next
        // sample — just past the target.
        let first = a.read(480).expect("landing chunk");
        assert!(!first.is_empty(), "audio remains after the seek");
        let pos = a.position();
        assert!(
            pos >= Duration::from_millis(850) && pos <= Duration::from_millis(1400),
            "landed near 1s, position reads {pos:?}"
        );
        let mut total = first.len();
        loop {
            let c = a.read(48_000).expect("read");
            if c.is_empty() {
                break;
            }
            total += c.len();
        }
        let secs = total as f64 / (a.rate() as f64 * a.channels() as f64);
        assert!((0.6..=1.3).contains(&secs), "remaining {secs:.2}s");
    }

    // ── Track-switch semantics (task #99 / macos-video-smoothness §2) ──
    // The macOS FFI's switch (`session_audio_set_track`) is exactly "a fresh
    // `open_track(Some(i))` from the same input replaces the old decoder"; these
    // pin the decoder-level half of the switch-as-rebuffer transaction contract.

    #[test]
    fn disc_decoder_opens_with_an_explicit_stream() {
        let input = VideoInput::BluRay {
            path: fixture("multitrack.mkv"),
            stream_languages: Default::default(),
        };
        assert_eq!(
            FfAudioDecoder::open_track(&input, 2, Some(2))
                .unwrap()
                .stream_index(),
            2
        );
        assert_eq!(
            FfAudioDecoder::open_track(&input, 2, Some(1))
                .unwrap()
                .stream_index(),
            1
        );
    }

    /// Switching the multitrack fixture's default AAC (stream 1, 44.1 kHz stereo)
    /// to the AC-3 commentary (stream 2, 48 kHz 6-ch) rebuilds the format: the
    /// replacement decoder reports the new rate, folds 5.1 to the stereo cap, and
    /// reports the **actual** stream. And it starts at ZERO — the transaction's
    /// seek-to-playhead (step 4) is mandatory, not belt-and-suspenders.
    #[test]
    fn track_switch_rebuilds_format_and_starts_at_zero() {
        let input = VideoInput::Path(fixture("multitrack.mkv"));
        let mut a = FfAudioDecoder::open_capped(&input, 2).expect("open default");
        assert_eq!(a.stream_index(), 1, "policy picks the authored default");
        assert_eq!(a.rate(), 44_100);
        assert_eq!(a.channels(), 2);
        let _ = a.read(4800).expect("play a bit before switching");

        // The switch: a fresh decoder on the chosen stream replaces the old one.
        let mut b = FfAudioDecoder::open_track(&input, 2, Some(2)).expect("switch");
        assert_eq!(b.stream_index(), 2, "the actual stream, not a guess");
        assert_eq!(b.rate(), 48_000, "the new track's own rate — never the old");
        assert_eq!(b.channels(), 2, "6-ch folds to the stereo cap");
        let chunk = b.read(2400).expect("post-switch chunk");
        assert!(!chunk.is_empty(), "the new track produces frames");
        assert_eq!(chunk.len() % 2, 0, "interleaved at the folded stride");
        assert!(
            b.position() < Duration::from_millis(300),
            "a fresh decoder starts at zero (got {:?}) — the caller must seek to \
             the playhead after a switch",
            b.position()
        );
    }

    /// A stale or non-audio `track` falls back to the policy and *reports* the
    /// policy's pick — a bad selection costs the choice, not the sound (the FFI
    /// then answers the picker via `stream_index`, so the tick stays honest).
    #[test]
    fn stale_track_falls_back_to_policy_and_reports_honestly() {
        let input = VideoInput::Path(fixture("multitrack.mkv"));
        // Stream 3 is a subtitle; stream 99 doesn't exist.
        for stale in [3usize, 99] {
            let a = FfAudioDecoder::open_track(&input, 2, Some(stale)).expect("fallback");
            assert_eq!(
                a.stream_index(),
                1,
                "track {stale}: fell back to the policy default and said so"
            );
        }
    }

    /// The refusal path: an unopenable input errors, so the FFI returns `false`
    /// and — by its match structure — never touches the old decoder, which keeps
    /// playing (task #99's "a failed switch costs the choice, not the sound").
    #[test]
    fn switch_to_an_unopenable_input_is_refused() {
        let r = FfAudioDecoder::open_track(
            &VideoInput::Path(PathBuf::from("/nope/never/exists.mkv")),
            2,
            Some(1),
        );
        assert!(r.is_err(), "unopenable input must refuse, not panic");
    }

    /// Post-switch seek+read (transaction steps 2→4 in miniature): the fresh
    /// decoder on the new track seeks to the "playhead" and produces frames
    /// positioned there — resume-where-the-picture-is works on the switched track.
    #[test]
    fn post_switch_seek_and_read_yield_frames_at_the_target() {
        let input = VideoInput::Path(fixture("multitrack.mkv"));
        let mut b = FfAudioDecoder::open_track(&input, 2, Some(2)).expect("switch");
        b.seek(Duration::from_millis(500))
            .expect("seek to playhead");
        let chunk = b.read(2400).expect("landing chunk");
        assert!(!chunk.is_empty(), "audio remains after the seek");
        let pos = b.position();
        assert!(
            pos >= Duration::from_millis(300) && pos <= Duration::from_millis(900),
            "landed near the 0.5s playhead, position reads {pos:?}"
        );
    }

    /// Regression (found by the switch tests): a seek BEFORE the first read (a
    /// resume, or the post-switch re-position) must not corrupt the media-zero
    /// base. Pre-fix, `anchor_origin` pinned `origin` at the pre-read seek's
    /// landing, so a LATER seek targeted `landing + to` — resume at 20:00 then
    /// scrub to 5:00 aimed the discard at 25:00 and silently chewed 20 minutes of
    /// audio (or EOF'd). Both seeks must be media-absolute.
    #[test]
    fn a_pre_read_seek_does_not_offset_later_seeks() {
        let mut a = open("tone_vp9_opus.webm"); // 2 s fixture
                                                // "Resume" at 1 s — no read has happened yet.
        a.seek(Duration::from_secs(1)).expect("pre-read seek");
        let first = a.read(480).expect("resume landing");
        assert!(!first.is_empty());
        assert!(
            a.position() >= Duration::from_millis(850),
            "resume landed near 1s, position reads {:?}",
            a.position()
        );
        // Now "scrub back" to 0.2 s — media-absolute, NOT resume-relative (which
        // would target 1.2 s and leave only ~0.8 s of audio).
        a.seek(Duration::from_millis(200)).expect("scrub back");
        let chunk = a.read(480).expect("post-scrub chunk");
        assert!(!chunk.is_empty());
        let pos = a.position();
        assert!(
            pos <= Duration::from_millis(700),
            "scrub-back landed media-absolute near 0.2s, position reads {pos:?}"
        );
        // Draining from 0.2 s leaves ~1.8 s — impossible if the seek was offset.
        let mut total = chunk.len();
        loop {
            let c = a.read(48_000).expect("read");
            if c.is_empty() {
                break;
            }
            total += c.len();
        }
        let secs = total as f64 / (a.rate() as f64 * a.channels() as f64);
        assert!(
            secs >= 1.4,
            "remaining {secs:.2}s — the scrub-back was offset"
        );
    }

    /// The MKV-5.1 crash regression (owner crash report, 2026-07-12): a
    /// 6-channel source opened with the macOS cap folds to stereo — the engine
    /// graph never sees a wider-than-stereo format — and keeps real energy
    /// (the fixture's tone sits in the center channel, which feeds both sides).
    /// Uncapped (the Linux path) it stays native 6-channel.
    #[test]
    fn surround_source_folds_to_stereo_when_capped() {
        let mut capped = FfAudioDecoder::open_capped(&VideoInput::Path(fixture("tone_51.mp4")), 2)
            .expect("open capped");
        assert_eq!(capped.channels(), 2, "5.1 folds to stereo");
        let chunk = capped.read(4800).expect("chunk");
        assert_eq!(chunk.len(), 4800 * 2);
        // The tone lives in the center channel (plane 2) — energy in BOTH fold
        // sides proves the extended_data plane read (planes 1+ used to read as
        // empty via linesize[i], silencing everything but channel 0).
        let left: Vec<f32> = chunk.iter().step_by(2).copied().collect();
        let right: Vec<f32> = chunk.iter().skip(1).step_by(2).copied().collect();
        assert!(rms(&left) > 0.01, "left carries the center: {}", rms(&left));
        assert!(
            rms(&right) > 0.01,
            "right carries the center: {}",
            rms(&right)
        );

        let native = open("tone_51.mp4");
        assert_eq!(native.channels(), 6, "uncapped stays native");
    }

    #[test]
    fn folded_dialogue_retains_reference_gain_and_tail_and_has_no_clock_drift() {
        let input = VideoInput::Path(fixture("tone_51.mp4"));
        let mut native = FfAudioDecoder::open(&input).unwrap();
        let mut capped = FfAudioDecoder::open_capped(&input, 2).unwrap();
        let reference = native.read(48000 * 10).unwrap();
        let mut actual = vec![];
        loop {
            let batch = capped.read(31).unwrap();
            if batch.is_empty() {
                break;
            }
            actual.extend(batch);
        }
        assert_eq!(actual.len(), reference.len() / 3);
        assert!(capped.position().abs_diff(native.position()) < Duration::from_millis(2));
        for (src, dst) in reference.chunks_exact(6).zip(actual.chunks_exact(2)) {
            let center = src[2] * std::f32::consts::FRAC_1_SQRT_2;
            assert!((dst[0] - center).abs() < 1e-5 && (dst[1] - center).abs() < 1e-5);
        }
        let mut leveled = FfAudioDecoder::open_movie(&input, 2, None, true).unwrap();
        let first = leveled.read(4800).unwrap();
        leveled.read(24000).unwrap();
        leveled.seek(Duration::ZERO).unwrap();
        assert_eq!(leveled.read(4800).unwrap().len(), first.len());
        assert!(leveled.position() < Duration::from_millis(110));
    }

    /// Silent clips are `Err` at open — the sink layer maps that to
    /// `AudioClockState::Absent`, never a toast.
    #[test]
    fn a_silent_clip_reports_no_audio_track() {
        let r = FfAudioDecoder::open(&VideoInput::Path(fixture("black_then_color.mp4")));
        assert!(r.is_err());
    }

    /// In-RAM archive bytes stream identically (no path anywhere).
    #[test]
    fn bytes_input_streams_audio() {
        let data =
            std::sync::Arc::new(std::fs::read(fixture("color_with_tone.mp4")).expect("bytes"));
        let mut a = FfAudioDecoder::open(&VideoInput::Bytes {
            data,
            name: "clip.mp4".into(),
        })
        .expect("open");
        let chunk = a.read(4800).expect("chunk");
        assert!(rms(&chunk) > 0.05);
    }

    #[test]
    fn disc_language_preference_before_the_heuristic() {
        let languages = [
            (1, "eng"),
            (2, "eng"),
            (3, "fra"),
            (4, "fra"),
            (5, "spa"),
            (6, "por"),
            (7, "por"),
            (8, "eng"),
        ];
        assert_eq!(preferred_audio(&languages, ["en-US"]), Some(1));
        assert_eq!(preferred_audio(&languages, ["de", "fr_CA", "en"]), Some(3));
        assert_eq!(preferred_audio(&languages, ["pt-BR"]), Some(6));
        assert_eq!(preferred_audio(&languages, ["ja"]), None);
        assert_eq!(preferred_audio(&[(3, "fre")], ["fr"]), Some(3));
    }

    /// R10 track-selection policy: forced beats default beats best-heuristic
    /// beats first; a container with one audio track just picks it.
    #[test]
    fn choose_audio_honors_disposition_intent() {
        let cand = |index, default, forced| AudioCandidate {
            index,
            default,
            forced,
        };
        // Forced wins even over a later default track.
        assert_eq!(
            choose_audio(
                &[cand(1, true, false), cand(2, false, true)],
                Some(1),
                Some(1)
            ),
            Some((2, "forced disposition"))
        );
        // No forced → the container's default track, over FFmpeg's `best`.
        assert_eq!(
            choose_audio(
                &[cand(1, false, false), cand(3, true, false)],
                Some(1),
                Some(1)
            ),
            Some((3, "default disposition"))
        );
        assert_eq!(
            choose_audio(
                &[cand(1, false, false), cand(2, false, false)],
                Some(1),
                Some(2)
            ),
            Some((1, "preferred disc language"))
        );
        // No disposition or language preference → FFmpeg's best-heuristic pick.
        assert_eq!(
            choose_audio(
                &[cand(1, false, false), cand(2, false, false)],
                None,
                Some(2)
            ),
            Some((2, "best heuristic"))
        );
        // No disposition and no best → the first audio stream.
        assert_eq!(
            choose_audio(&[cand(4, false, false), cand(5, false, false)], None, None),
            Some((4, "first audio track"))
        );
        // No audio at all.
        assert_eq!(choose_audio(&[], None, None), None);
    }

    /// `AudioError` classifies recovery (plan 1G): a watchdog/cancel abort is
    /// transient (retry), a decode/format error is fatal. Display renders both so
    /// log-only callers are unaffected by the typed error.
    #[test]
    fn audio_error_classifies_transient_vs_fatal() {
        assert!(AudioError::Interrupted.is_transient());
        assert!(!AudioError::Fatal("boom".into()).is_transient());
        assert_eq!(AudioError::Fatal("boom".into()).to_string(), "boom");
        assert!(AudioError::Interrupted.to_string().contains("interrupted"));
    }

    /// The single-track fixtures select their one audio stream (exercises the
    /// live `select_audio_stream` glue end-to-end, not just the pure policy).
    #[test]
    fn select_audio_stream_picks_the_lone_track() {
        let mut opened = FfInput::open(&VideoInput::Path(fixture("color_with_tone.mp4")), None)
            .expect("open input");
        let picked = select_audio_stream(opened.ctx(), None);
        assert!(matches!(picked, Some((_, _))), "found an audio stream");
    }

    /// **The fact an honest picker needs** (#99): the decoder reports which stream it
    /// opened. Until it did, nothing in the app knew which audio track was playing — the
    /// policy decided privately — so a picker could only have *guessed* which row to tick.
    #[test]
    fn the_decoder_reports_the_stream_it_opened() {
        let d = FfAudioDecoder::open(&VideoInput::Path(fixture("color_with_tone.mp4")))
            .expect("open audio");
        let mut opened = FfInput::open(&VideoInput::Path(fixture("color_with_tone.mp4")), None)
            .expect("open input");
        let (want, _) = select_audio_stream(opened.ctx(), None).expect("a policy pick");
        assert_eq!(
            d.stream_index(),
            want,
            "the reported index must be the stream the policy actually chose"
        );
        // It is a real stream index in the container, not an ordinal among audio streams —
        // that is what makes it comparable to the catalog's `local_id`.
        assert!(opened
            .ctx()
            .streams()
            .any(|s| s.index() == d.stream_index()
                && s.parameters().medium() == ff::media::Type::Audio));
    }

    /// Asking for a track explicitly opens *that* stream.
    #[test]
    fn an_explicit_track_is_honoured() {
        let mut opened = FfInput::open(&VideoInput::Path(fixture("color_with_tone.mp4")), None)
            .expect("open input");
        let want = opened
            .ctx()
            .streams()
            .find(|s| s.parameters().medium() == ff::media::Type::Audio)
            .map(|s| s.index())
            .expect("an audio stream");
        let d = FfAudioDecoder::open_track(
            &VideoInput::Path(fixture("color_with_tone.mp4")),
            u16::MAX,
            Some(want),
        )
        .expect("open audio");
        assert_eq!(d.stream_index(), want);
    }

    /// A selection naming a stream that is missing — or that is the *video* stream — must
    /// cost you the choice, not the sound: it falls back to the policy rather than failing.
    /// A stale pick reaching a re-open is the expected case, not an exotic one.
    #[test]
    fn a_bogus_track_falls_back_to_the_policy_rather_than_failing() {
        let path = fixture("color_with_tone.mp4");
        let expected = {
            let mut o = FfInput::open(&VideoInput::Path(path.clone()), None).expect("open");
            select_audio_stream(o.ctx(), None).expect("policy").0
        };
        // Way past the end of the stream table.
        let d = FfAudioDecoder::open_track(&VideoInput::Path(path.clone()), u16::MAX, Some(99))
            .expect("still opens");
        assert_eq!(d.stream_index(), expected, "fell back to the policy's pick");

        // ...and a real stream index that isn't audio is refused the same way.
        let video = {
            let mut o = FfInput::open(&VideoInput::Path(path.clone()), None).expect("open");
            o.ctx()
                .streams()
                .find(|s| s.parameters().medium() == ff::media::Type::Video)
                .map(|s| s.index())
                .expect("a video stream")
        };
        let d = FfAudioDecoder::open_track(&VideoInput::Path(path), u16::MAX, Some(video))
            .expect("still opens");
        assert_eq!(
            d.stream_index(),
            expected,
            "a video stream is not an audio pick"
        );
    }

    /// Hostile bytes fail bounded, never hang (watchdog + packet budget).
    #[test]
    fn garbage_bytes_fail_cleanly() {
        let r = FfAudioDecoder::open(&VideoInput::Bytes {
            data: std::sync::Arc::new(vec![0x77u8; 4096]),
            name: "junk.webm".into(),
        });
        assert!(r.is_err());
    }
}
