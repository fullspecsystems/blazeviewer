//! WASAPI shared-mode render engine for video audio (task #79, Windows).
//!
//! The **render** half of video audio: a dedicated audio thread pulls decoded PCM
//! from a decoder and writes it to a shared-mode, event-driven WASAPI endpoint.
//! The engine owns the WASAPI + decoder objects on its own thread (COM apartment
//! safety); the event loop only reads a lock-free clock via `sample`. Mute writes
//! silence but keeps rendering, so the clock runs muted and A/V sync is
//! mute-independent.
//!
//! ## Two decode backends, FFmpeg first (task #99 follow-up, 2026-07-17)
//!
//! Media Foundation cannot decode the codecs most films carry — AC-3, E-AC-3 and
//! DTS all fail `SetCurrentMediaType` with `0xC00D36B4` — while the Windows FFmpeg
//! tree ships every audio decoder already (the #100 trim kept them for
//! channel-layout naming; decoding Apollo 13's AC-3 5.1 was measured at ~100×
//! real-time over SMB). So under the `ffprobe` feature the engine decodes with
//! [`FfAudioDecoder`] — which also brings the R10 track policy (the *authored
//! default* track, not "whatever enumerates first") — and falls back to
//! [`MfAudioDecoder`] for anything the trimmed demuxer list can't open. Without
//! `ffprobe` (a plain dev build) MF remains the only decoder, as before. MF's
//! WinRT predecessor is long gone: the Source Reader decodes the legacy
//! MJPEG-in-AVI/PCM clips the `MediaPlayer` refused to play, and FFmpeg decodes
//! them too.
//!
//! ## The sink speaks the decoder's format
//!
//! `MfAudioDecoder` resamples to any requested rate, but `FfAudioDecoder` emits
//! the source's own rate — so the client is initialized with the **source's**
//! rate/channels plus `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM`, letting the OS audio
//! engine insert the sample-rate converter and channel matrix. If the device
//! refuses that format, the stereo fallback uses the same dialogue-preserving
//! mix as the Mac. Night mode operates before the user's volume on both paths. A
//! track switch that changes the source format rebuilds the sink; a failed
//! rebuild refuses the switch and keeps the old track playing.
//!
//! ## Recovering (audio plan §8.1)
//!
//! When the output goes away (a device error such as `AUDCLNT_E_DEVICE_INVALIDATED`) or Windows
//! makes another one the default (headphones plugged in, told by an `IMMNotificationClient`), the
//! engine opens the default output again and goes on from the place that was heard, at the same
//! speed, volume and intent; a film's sound that took longer than [`JOIN_PICTURE_AFTER`] joins its
//! picture instead. It reports Buffering meanwhile, or Paused if it was paused, and gives
//! up after [`RECOVER_FOR`]: a film's sound has then failed, and a song has no output. Tests inject
//! the loss (`lose_device`); a debug build loses it once with `PB_AUDIO_LOSE_AFTER=<seconds>`.
//!
//! ## A new speed without a break (task #201)
//!
//! What the endpoint holds plays out at the old speed and the stretch goes on from its own state at the
//! new one (`Paced::turn`); `Places` says the place and the speed heard. The endpoint is given only
//! [`LEAD`] ahead, so a change is heard after about 150 ms.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use blaze_app_core::video::{AudioClockSample, AudioClockState, VideoInput, VideoSessionId};
#[cfg(feature = "ffprobe")]
use blaze_decode::FfAudioDecoder;
use blaze_decode::{MfAudioDecoder, Paced, Places};

use windows::core::{implement, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, PROPERTYKEY};
use windows::Win32::Media::Audio::{
    eConsole, eRender, EDataFlow, ERole, IAudioClient, IAudioRenderClient, IMMDevice,
    IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_DEVICE_IN_USE,
    AUDCLNT_E_ENDPOINT_CREATE_FAILED, AUDCLNT_E_RESOURCES_INVALIDATED,
    AUDCLNT_E_SERVICE_NOT_RUNNING, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

/// `PB_AUDIO_TRACE=1` — one-line diagnostics for the render engine: decoder
/// choice, sink mode, underruns, switch commits. A native audio pipeline is
/// otherwise invisible to everything but a listener.
fn trace_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("PB_AUDIO_TRACE").is_ok_and(|v| v != "0"))
}

fn atrace(msg: impl FnOnce() -> String) {
    if trace_on() {
        eprintln!("[blaze-audio] {}", msg());
    }
}

// ── The lock-free clock the event loop samples ──────────────────────────────

// AudioClockState as a u8 (atomic). Kept in sync with the mapping below.
const ST_OPENING: u8 = 0;
const ST_PLAYING: u8 = 1;
const ST_PAUSED: u8 = 2;
const ST_FAILED: u8 = 3;
/// A track (task #179) whose last sample has been heard.
const ST_ENDED: u8 = 4;
/// A track with nothing to play it on: no output device (task #179). The file may be fine.
const ST_ABSENT: u8 = 5;

/// What the engine plays: a film's audio, or a track on the restricted input (task #179).
#[derive(Clone)]
enum EngineInput {
    Video(VideoInput),
    /// A track, and where to start it.
    #[cfg(feature = "ffprobe")]
    Track(blaze_decode::AudioInput, Duration),
}

impl EngineInput {
    fn is_track(&self) -> bool {
        match self {
            EngineInput::Video(_) => false,
            #[cfg(feature = "ffprobe")]
            EngineInput::Track(..) => true,
        }
    }

    fn start(&self) -> Duration {
        match self {
            EngineInput::Video(_) => Duration::ZERO,
            #[cfg(feature = "ffprobe")]
            EngineInput::Track(_, at) => *at,
        }
    }
}

struct Shared {
    /// One of the `ST_*` constants.
    state: AtomicU8,
    /// Media position (time into the clip) in nanoseconds.
    position_nanos: AtomicU64,
    /// The **FFmpeg stream index** actually being decoded (`-1` = the decoder isn't
    /// FFmpeg) — one of the two currencies the picker's tick resolves through
    /// (task #99). Set at open and after every confirmed switch.
    active_ff: AtomicI64,
    /// The **MF reader stream index** actually being decoded (`-1` = the decoder
    /// isn't MF) — the other currency.
    active_mf: AtomicI64,
    /// The sequence of the last completed `SetTrack`, and its outcome. The engine runs
    /// on its own thread, so the shell polls [`WasapiAudio::switch_result`] rather than
    /// blocking; `switch_ok` is only meaningful for the latest sequence, and the shell
    /// only ever has one switch in flight.
    switch_done: AtomicU64,
    switch_ok: AtomicBool,
    /// How fast what's heard goes (task #201): after a change, the old speed until the new one gets to
    /// the speakers.
    speed: AtomicU32,
    /// The output went away or the default moved, and the engine is looking for one (audio plan
    /// §8.1, Recovering). The clock holds the place that was heard meanwhile.
    recovering: AtomicBool,
    /// A track's length from its open, in nanoseconds; 0 = unknown (task #179).
    duration_nanos: AtomicU64,
    /// A track stopped before its end because the rest can't be shown (an Ogg over the page
    /// limit, task #179).
    ended_early: AtomicBool,
    /// Tests and debug builds: the next device call fails as if the output had been unplugged.
    #[cfg(any(test, debug_assertions))]
    lose_device: AtomicBool,
    /// Tests: there is no output to find.
    #[cfg(test)]
    no_output: AtomicBool,
    /// Tests: Windows says the default changed, and the engine takes it for another device.
    #[cfg(test)]
    new_default: AtomicBool,
    /// Tests: how many times the engine went on with an output it opened again.
    #[cfg(test)]
    recoveries: AtomicU64,
    /// Tests: the first channel of everything handed to the endpoint, before the volume.
    #[cfg(test)]
    tap: std::sync::Mutex<Vec<f32>>,
    /// Tests: the same, with the volume it was written at.
    #[cfg(test)]
    tap_out: std::sync::Mutex<Vec<f32>>,
    /// Tests: the next output opened is in the device's own format, as PB_AUDIO_MIX_SINK makes it.
    #[cfg(test)]
    force_mix: AtomicBool,
    /// Tests: the rate of the last output opened after a loss.
    #[cfg(test)]
    sink_rate: AtomicU64,
}

impl Shared {
    fn set_state(&self, s: u8) {
        self.state.store(s, Ordering::Release);
    }
    fn set_position(&self, p: Duration) {
        self.position_nanos
            .store(p.as_nanos() as u64, Ordering::Release);
    }
    fn set_active(&self, (ff, mf): (i64, i64)) {
        self.active_ff.store(ff, Ordering::Release);
        self.active_mf.store(mf, Ordering::Release);
    }
}

/// Commands from the shell (event loop) to the audio thread.
enum Cmd {
    Resume,
    Pause,
    SetGain(f32),
    Seek(Duration),
    SetSpeed(f32),
    /// Switch to the audio stream `ff` (FFmpeg index) / `mf` (MF reader stream) —
    /// whichever currency the row carries; `-1` = not located in that currency
    /// (task #99). Completion of `seq` lands in `Shared::switch_done`/`switch_ok`.
    SetTrack {
        ff: i64,
        mf: i64,
        seq: u64,
    },
}

/// The public handle — a thin front for the audio thread. Dropping it disconnects
/// the command channel, which the thread treats as Stop (tearing down WASAPI and
/// the decoder).
pub struct WasapiAudio {
    cmd_tx: Sender<Cmd>,
    shared: Arc<Shared>,
    session_id: VideoSessionId,
    /// Sequence numbers for [`Self::set_track`] asks (the engine echoes them back).
    switch_seq: AtomicU64,
}

impl WasapiAudio {
    /// Spawn the render thread over `input`'s audio, **paused**. Returns `None`
    /// only if the thread can't be spawned; a device/decoder failure surfaces
    /// asynchronously as an `AudioClockState::Failed` sample (the session then
    /// degrades to silent), matching the old backend's contract.
    pub fn open(
        input: &VideoInput,
        session_id: VideoSessionId,
        gain: f32,
        night_mode: bool,
        initial_track: Option<&blaze_decode::TrackLocator>,
    ) -> Option<WasapiAudio> {
        let initial = match initial_track {
            Some(blaze_decode::TrackLocator::FfStream(i)) => Some((*i as i64, -1)),
            Some(blaze_decode::TrackLocator::MfStream(i)) => Some((-1, i64::from(*i))),
            _ => None,
        };
        Self::spawn(
            EngineInput::Video(input.clone()),
            session_id,
            gain,
            night_mode,
            initial,
        )
    }

    /// A **track** (task #179): opened only on the restricted input, never by Media
    /// Foundation (which would read the file by name), paused and prerolled. Unlike a film's
    /// audio, the clock stops at the last real sample, and the engine reports Ended once that
    /// is heard, or Failed if the decoder broke off.
    #[cfg(feature = "ffprobe")]
    pub fn open_track(
        input: &blaze_decode::AudioInput,
        session_id: VideoSessionId,
        gain: f32,
        start: Duration,
    ) -> Option<WasapiAudio> {
        Self::spawn(
            EngineInput::Track(input.clone(), start),
            session_id,
            gain,
            false,
            None,
        )
    }

    fn spawn(
        input: EngineInput,
        session_id: VideoSessionId,
        gain: f32,
        night_mode: bool,
        initial: Option<(i64, i64)>,
    ) -> Option<WasapiAudio> {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let shared = Arc::new(Shared {
            state: AtomicU8::new(ST_OPENING),
            position_nanos: AtomicU64::new(0),
            active_ff: AtomicI64::new(-1),
            active_mf: AtomicI64::new(-1),
            switch_done: AtomicU64::new(0),
            switch_ok: AtomicBool::new(false),
            speed: AtomicU32::new(1f32.to_bits()),
            recovering: AtomicBool::new(false),
            duration_nanos: AtomicU64::new(0),
            ended_early: AtomicBool::new(false),
            #[cfg(any(test, debug_assertions))]
            lose_device: AtomicBool::new(false),
            #[cfg(test)]
            no_output: AtomicBool::new(false),
            #[cfg(test)]
            new_default: AtomicBool::new(false),
            #[cfg(test)]
            recoveries: AtomicU64::new(0),
            #[cfg(test)]
            tap: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            tap_out: std::sync::Mutex::new(Vec::new()),
            #[cfg(test)]
            force_mix: AtomicBool::new(false),
            #[cfg(test)]
            sink_rate: AtomicU64::new(0),
        });
        let thread_shared = shared.clone();
        std::thread::Builder::new()
            .name("blaze-video-audio".into())
            .spawn(move || {
                // COM per-thread; MF is started by the decoder's `ensure_mf`.
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                if let Err(e) =
                    run_engine(&input, gain, night_mode, initial, &thread_shared, &cmd_rx)
                {
                    eprintln!("video audio (WASAPI) failed: {e}");
                    thread_shared.set_state(ST_FAILED);
                }
                unsafe {
                    CoUninitialize();
                }
            })
            .ok()?;
        Some(WasapiAudio {
            cmd_tx,
            shared,
            session_id,
            switch_seq: AtomicU64::new(0),
        })
    }

    pub fn pause(&self) {
        let _ = self.cmd_tx.send(Cmd::Pause);
    }
    pub fn resume(&self) {
        let _ = self.cmd_tx.send(Cmd::Resume);
    }
    pub fn set_gain(&self, gain: f32) {
        let _ = self.cmd_tx.send(Cmd::SetGain(gain));
    }
    pub fn seek(&self, position: Duration) {
        let _ = self.cmd_tx.send(Cmd::Seek(position));
    }
    pub fn set_speed(&self, speed: f32) {
        let _ = self.cmd_tx.send(Cmd::SetSpeed(speed));
    }

    /// Ask the engine to switch to the audio stream a picker row named — `ff` and
    /// `mf` are the row's two possible currencies (`-1` = not located in that one);
    /// the engine uses whichever its decoders can serve, FFmpeg first (task #99).
    /// Asynchronous: poll the returned sequence with [`Self::switch_result`]. A
    /// refused switch leaves the current track playing — the engine's rule.
    pub fn set_track(&self, ff: i64, mf: i64) -> u64 {
        let seq = self.switch_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.cmd_tx.send(Cmd::SetTrack { ff, mf, seq });
        seq
    }

    /// The outcome of switch `seq`, once the engine has processed it (`None` = still
    /// pending). Only the latest sequence's answer is held, which matches the caller:
    /// the shell keeps at most one switch in flight.
    ///
    /// A **failed engine answers `false`** rather than pending forever: `Failed` means
    /// the render thread exited (no decoder could open the clip's audio at all), so
    /// nothing is left to serve the ask.
    pub fn switch_result(&self, seq: u64) -> Option<bool> {
        if self.shared.switch_done.load(Ordering::Acquire) >= seq {
            return Some(self.shared.switch_ok.load(Ordering::Acquire));
        }
        (self.shared.state.load(Ordering::Acquire) == ST_FAILED).then_some(false)
    }

    /// The FFmpeg stream index actually being decoded (`-1` = the active decoder
    /// isn't FFmpeg) — resolved to a picker row via `AppCore::audio_row_for_ff_stream`.
    pub fn active_ff_stream(&self) -> i64 {
        self.shared.active_ff.load(Ordering::Acquire)
    }

    /// The MF reader stream index actually being decoded (`-1` = the active decoder
    /// isn't MF) — resolved via `AppCore::audio_row_for_mf_stream`.
    pub fn active_mf_stream(&self) -> i64 {
        self.shared.active_mf.load(Ordering::Acquire)
    }

    /// Tests: the output opened after the next loss is in the device's own format; the rate it has.
    #[cfg(all(test, feature = "ffprobe"))]
    pub fn force_mix_sink(&self) {
        self.shared.force_mix.store(true, Ordering::Release);
    }

    #[cfg(all(test, feature = "ffprobe"))]
    pub fn sink_rate(&self) -> u32 {
        self.shared.sink_rate.load(Ordering::Acquire) as u32
    }

    /// Tests: the next call to the device fails as if it had been unplugged.
    #[cfg(all(test, feature = "ffprobe"))]
    pub fn lose_device(&self) {
        self.shared.lose_device.store(true, Ordering::Release);
    }

    /// Tests: Windows says the default output changed (to the same device, taken for another).
    #[cfg(all(test, feature = "ffprobe"))]
    pub fn new_default(&self) {
        self.shared.new_default.store(true, Ordering::Release);
    }

    /// Tests: what was handed to the endpoint so far (first channel, before the volume).
    #[cfg(all(test, feature = "ffprobe"))]
    pub fn tapped(&self) -> Vec<f32> {
        self.shared.tap.lock().unwrap().clone()
    }

    /// Tests: what was handed to the endpoint so far, at the volume it was written with (first channel).
    #[cfg(all(test, feature = "ffprobe"))]
    pub fn tapped_out(&self) -> Vec<f32> {
        self.shared.tap_out.lock().unwrap().clone()
    }

    /// Tests: how many times the engine opened an output again and went on.
    #[cfg(all(test, feature = "ffprobe"))]
    pub fn recoveries(&self) -> u64 {
        self.shared.recoveries.load(Ordering::Acquire)
    }

    /// Tests: the PC has no output to find (`true`), or has its own again.
    #[cfg(all(test, feature = "ffprobe"))]
    pub fn no_output(&self, none: bool) {
        self.shared.no_output.store(none, Ordering::Release);
    }

    /// Whether the track ended before its end because the rest can't be shown (task #179).
    pub fn ended_early(&self) -> bool {
        self.shared.ended_early.load(Ordering::Acquire)
    }

    /// A track's length, once its decoder has opened (task #179).
    pub fn duration(&self) -> Option<Duration> {
        let n = self.shared.duration_nanos.load(Ordering::Acquire);
        (n > 0).then(|| Duration::from_nanos(n))
    }

    /// The current clock sample (lock-free reads). The core drops stale session ids.
    pub fn sample(&self) -> Option<AudioClockSample> {
        let state = match self.shared.state.load(Ordering::Acquire) {
            // Looking for an output: the place heard stands still meanwhile.
            ST_PLAYING if self.shared.recovering.load(Ordering::Acquire) => {
                AudioClockState::Buffering
            }
            ST_PLAYING => AudioClockState::Playing,
            ST_PAUSED => AudioClockState::Paused,
            ST_FAILED => AudioClockState::Failed,
            ST_ENDED => AudioClockState::Ended,
            ST_ABSENT => AudioClockState::Absent,
            _ => AudioClockState::Opening,
        };
        Some(AudioClockSample {
            session_id: self.session_id,
            state,
            position: Duration::from_nanos(self.shared.position_nanos.load(Ordering::Acquire)),
            sampled_at_monotonic: Duration::ZERO, // delivered immediately after sampling
            output_latency: None,
            speed: Some(f32::from_bits(self.shared.speed.load(Ordering::Acquire))),
        })
    }
}

// Dropping `cmd_tx` disconnects the channel; the thread sees `Disconnected` and
// tears down. No explicit join — teardown is quick and must not stall the loop.

// ── The decoder seam (task #99: FFmpeg first, MF fallback) ──────────────────

/// One frame-pull audio decoder, whichever backend opened the clip. Lives on the
/// engine thread only. (The FFmpeg decoder is boxed for the clippy size lint —
/// one allocation per clip, nowhere near any hot path.)
enum AudioDecoder {
    Mf(MfAudioDecoder),
    #[cfg(feature = "ffprobe")]
    Ff(Box<FfAudioDecoder>),
    /// A song (task #179): a file on the restricted input, or a tracker module.
    #[cfg(feature = "ffprobe")]
    Song(Box<blaze_decode::SoundDecoder>),
}

/// How much sound the endpoint is given ahead of what's heard. A new speed is heard after it (task
/// #201), so less is better, but not so little that a slow moment of the decoder is heard.
const LEAD: Duration = Duration::from_millis(100);

/// How long the engine looks for an output after it lost one before it gives up (audio plan §8.1,
/// Recovering).
const RECOVER_FOR: Duration = Duration::from_secs(5);

/// Frames per FFmpeg pull (~50 ms @ 48 kHz) — the same chunking the Linux feeder
/// uses; MF picks its own sample sizes.
const CHUNK_FRAMES: usize = 2400;

/// Why a decoder gave no sound, when it isn't at the end.
enum NoSound {
    /// A gap (MF only).
    Yet,
    Failed(String),
}

impl AudioDecoder {
    fn rate(&self) -> u32 {
        match self {
            AudioDecoder::Mf(d) => d.format().sample_rate,
            #[cfg(feature = "ffprobe")]
            AudioDecoder::Ff(d) => d.rate(),
            #[cfg(feature = "ffprobe")]
            AudioDecoder::Song(d) => d.rate(),
        }
    }

    fn channels(&self) -> u16 {
        match self {
            AudioDecoder::Mf(d) => d.format().channels,
            #[cfg(feature = "ffprobe")]
            AudioDecoder::Ff(d) => d.channels(),
            #[cfg(feature = "ffprobe")]
            AudioDecoder::Song(d) => d.channels(),
        }
    }

    /// Interleaved f32. `Ok(None)` = EOS; an empty `Some` is a gap tick (MF only).
    fn next_chunk(&mut self) -> Result<Option<Vec<f32>>, String> {
        match self {
            AudioDecoder::Mf(d) => d.next_chunk().map_err(|e| e.to_string()),
            #[cfg(feature = "ffprobe")]
            AudioDecoder::Ff(d) => match d.read(CHUNK_FRAMES) {
                Ok(chunk) if chunk.is_empty() => Ok(None), // FFmpeg's EOS shape
                Ok(chunk) => Ok(Some(chunk)),
                Err(e) => Err(e.to_string()),
            },
            #[cfg(feature = "ffprobe")]
            AudioDecoder::Song(d) => match d.read(CHUNK_FRAMES) {
                Ok(chunk) if chunk.is_empty() => Ok(None),
                Ok(chunk) => Ok(Some(chunk)),
                Err(e) => Err(e.to_string()),
            },
        }
    }

    fn seek(&mut self, pos: Duration) -> Result<(), String> {
        match self {
            AudioDecoder::Mf(d) => d.seek(pos).map_err(|e| e.to_string()),
            #[cfg(feature = "ffprobe")]
            AudioDecoder::Ff(d) => d.seek(pos).map(|_| ()).map_err(|e| e.to_string()),
            #[cfg(feature = "ffprobe")]
            AudioDecoder::Song(d) => d.seek(pos).map(|_| ()).map_err(|e| e.to_string()),
        }
    }

    /// The playing stream in each currency: `(ffmpeg_index, mf_reader_stream)`,
    /// `-1` for the currency this decoder doesn't speak. Read back from the
    /// decoder, never remembered — the tick must report what *plays*.
    fn active(&self) -> (i64, i64) {
        match self {
            AudioDecoder::Mf(d) => (-1, d.reader_stream().map_or(-1, |s| s as i64)),
            #[cfg(feature = "ffprobe")]
            AudioDecoder::Ff(d) => (d.stream_index() as i64, -1),
            #[cfg(feature = "ffprobe")]
            AudioDecoder::Song(d) => (d.stream_index() as i64, -1),
        }
    }

    fn mix(&self, sink: &Sink, night_mode: bool) -> blaze_decode::movie_audio::MovieMix {
        // The direct path already delegates speaker routing to Windows.
        let stereo = !sink.direct && sink.fmt.channels == 2;
        blaze_decode::movie_audio::MovieMix::new(
            self.rate(),
            self.channels().into(),
            self.layout_mask(),
            stereo,
            night_mode,
        )
    }

    /// The emitted layout's speaker mask (WAVE bit values), where the container
    /// declared one — what the direct sink's `WAVEFORMATEXTENSIBLE` carries so
    /// >2-channel audio is unambiguous to the OS converter.
    fn layout_mask(&self) -> Option<u64> {
        match self {
            AudioDecoder::Mf(_) => None, // MF's native types expose no mask (measured)
            #[cfg(feature = "ffprobe")]
            AudioDecoder::Ff(d) => d.layout_mask(),
            #[cfg(feature = "ffprobe")]
            AudioDecoder::Song(d) => d.layout_mask(),
        }
    }
}

/// Carries a freshly opened decoder from the switch worker back to the engine
/// thread. Soundness mirrors `mf_poster::retire_reader`: both threads are
/// MTA-initialized and MF source readers are free-threaded, so the cross-thread
/// move is within the COM rules; the FFmpeg decoder is `Send` in its own right.
struct SendDecoder(AudioDecoder);
unsafe impl Send for SendDecoder {}

/// An off-thread track-switch open in flight (task #99). The open can block for
/// seconds on a network share, so the engine keeps rendering the current track
/// and commits when this resolves — against a *fresh* playhead, so the master
/// clock (which the video follows) never jumps back by the open's duration.
struct PendingOpen {
    rx: Receiver<Result<SendDecoder, String>>,
    seq: u64,
}

/// Open the clip's **default** audio: FFmpeg first (it decodes the film codecs MF
/// refuses, and its R10 policy picks the *authored default* track rather than the
/// first stream), MF as the fallback for containers the trimmed demuxer list
/// can't open. `mf_rate` is the resample target the MF decoder needs.
fn open_default_decoder(input: &EngineInput, mf_rate: u32) -> Result<AudioDecoder, String> {
    // One arm without `ffprobe`.
    #[allow(clippy::infallible_destructuring_match)]
    let input = match input {
        EngineInput::Video(v) => v,
        // A track: the restricted input or nothing (audio plan §5.4).
        #[cfg(feature = "ffprobe")]
        EngineInput::Track(t, _) => {
            return blaze_decode::SoundDecoder::open_audio(t, u16::MAX)
                .map(|d| AudioDecoder::Song(Box::new(d)))
                .map_err(|e| e.to_string())
        }
    };
    #[cfg(feature = "ffprobe")]
    match FfAudioDecoder::open(input) {
        Ok(d) if d.rate() > 0 && d.channels() > 0 => return Ok(AudioDecoder::Ff(Box::new(d))),
        Ok(_) => eprintln!("video audio: FFmpeg reported a zero format, trying Media Foundation"),
        Err(e) => {
            eprintln!("video audio: FFmpeg can't open this audio, trying Media Foundation: {e}")
        }
    }
    MfAudioDecoder::open(input, mf_rate)
        .map(AudioDecoder::Mf)
        .map_err(|e| e.to_string())
}

/// Open the audio stream a picker row named, in whichever currency it carries:
/// FFmpeg (`ff` ≥ 0) first, MF (`mf` ≥ 0) as the fallback. `Err` when neither
/// currency can be served — the switch is then refused.
fn open_track_decoder(
    input: &VideoInput,
    mf_rate: u32,
    ff: i64,
    mf: i64,
) -> Result<AudioDecoder, String> {
    #[cfg(feature = "ffprobe")]
    if ff >= 0 {
        // A stale index falls back to the policy inside `open_track` (a failed
        // switch should cost the choice, not the sound); `active()` reports what
        // actually plays either way.
        match FfAudioDecoder::open_track(input, u16::MAX, Some(ff as usize)) {
            Ok(d) if d.rate() > 0 && d.channels() > 0 => return Ok(AudioDecoder::Ff(Box::new(d))),
            Ok(_) => eprintln!("video audio: FFmpeg reported a zero format for the switch"),
            Err(e) => eprintln!("video audio: FFmpeg switch failed, trying Media Foundation: {e}"),
        }
    }
    #[cfg(not(feature = "ffprobe"))]
    let _ = ff;
    if mf >= 0 {
        return MfAudioDecoder::open_reader_stream(input, mf_rate, mf as u32)
            .map(AudioDecoder::Mf)
            .map_err(|e| e.to_string());
    }
    Err("this track is not reachable by any available decoder".into())
}

// ── The audio thread's engine ───────────────────────────────────────────────

/// The sink endpoint's sample type. The direct (source-format) path is always
/// f32; the mix-format fallback is nearly always f32 too, but 16/32-bit PCM
/// endpoints are handled.
#[derive(Clone, Copy)]
enum SampleKind {
    F32,
    I16,
    I32,
}

struct DeviceFormat {
    channels: u16,
    sample_rate: u32,
    kind: SampleKind,
}

/// One initialized WASAPI render client. Rebuilt on a track switch that changes
/// the source format (the client's format is fixed at `Initialize`).
struct Sink {
    client: IAudioClient,
    render: IAudioRenderClient,
    event: HANDLE,
    buffer_frames: u32,
    /// The format frames are **written** in — the source's own on the direct
    /// path, the device mix format on the fallback.
    fmt: DeviceFormat,
    /// Direct = initialized with the source format + `AUTOCONVERTPCM` (the OS
    /// resamples and channel-mixes). False = mix-format fallback (we map
    /// channels ourselves; no resampling — the MF decoder covers that case by
    /// resampling decoder-side).
    direct: bool,
}

impl Sink {
    /// Build a sink for a source of `rate`/`channels` (+ its speaker `mask`, if
    /// declared): the direct path first, the mix-format fallback if the device
    /// refuses.
    unsafe fn build(
        device: &IMMDevice,
        rate: u32,
        channels: u16,
        mask: Option<u64>,
    ) -> Result<Sink, EngineError> {
        // `PB_AUDIO_MIX_SINK=1` — diagnostic lever: skip the direct path entirely,
        // so a suspected OS-converter problem can be A/B'd in one relaunch.
        if std::env::var("PB_AUDIO_MIX_SINK").is_ok_and(|v| v != "0") {
            atrace(|| "PB_AUDIO_MIX_SINK set: forcing the mix-format sink".into());
            return Self::build_mix(device);
        }
        match Self::build_direct(device, rate, channels, mask) {
            Ok(sink) => Ok(sink),
            // Gone is gone: the mix format won't be had either.
            Err(EngineError::Lost(e)) => Err(EngineError::Lost(e)),
            Err(e) => {
                eprintln!("video audio: source-format sink refused ({e}); using the mix format");
                Self::build_mix(device)
            }
        }
    }

    /// The direct path: our own f32 format at the source rate/channel count,
    /// with the OS audio engine converting to the device (sample-rate converter
    /// + channel matrix — a proper center-aware downmix on stereo devices).
    ///
    /// Anything past stereo goes as **`WAVEFORMATEXTENSIBLE` with a speaker
    /// mask** — a bare `WAVEFORMATEX` is ambiguous about which speaker each
    /// channel is, and the converter's guess is exactly the kind of subtle wrong
    /// that reads as glitchy/garbled multichannel (owner-hit 2026-07-17). The
    /// mask is the container's own where declared (FFmpeg's native-order bits
    /// are WAVE bits), else the standard layout for the count.
    unsafe fn build_direct(
        device: &IMMDevice,
        rate: u32,
        channels: u16,
        mask: Option<u64>,
    ) -> Result<Sink, EngineError> {
        if rate == 0 || channels == 0 {
            return Err(EngineError::Fatal("zero source format".into()));
        }
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(ws("Activate(IAudioClient)"))?;
        let block_align = channels as u32 * 4;
        let fmt = DeviceFormat {
            channels,
            sample_rate: rate,
            kind: SampleKind::F32,
        };
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if channels <= 2 {
            let wf = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
                nChannels: channels,
                nSamplesPerSec: rate,
                nAvgBytesPerSec: rate * block_align,
                nBlockAlign: block_align as u16,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            return Self::finish(client, flags, std::ptr::addr_of!(wf), fmt, true);
        }
        let ext = WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
                nChannels: channels,
                nSamplesPerSec: rate,
                nAvgBytesPerSec: rate * block_align,
                nBlockAlign: block_align as u16,
                wBitsPerSample: 32,
                cbSize: 22, // sizeof(WAVEFORMATEXTENSIBLE) - sizeof(WAVEFORMATEX)
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: 32,
            },
            dwChannelMask: mask.unwrap_or_else(|| default_speaker_mask(channels)) as u32,
            SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
        };
        Self::finish(client, flags, std::ptr::addr_of!(ext.Format), fmt, true)
    }

    /// The fallback: the device mix format, channels mapped by us (as this
    /// engine always did before the direct path existed).
    unsafe fn build_mix(device: &IMMDevice) -> Result<Sink, EngineError> {
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(ws("Activate(IAudioClient)"))?;
        let mix_ptr = client.GetMixFormat().map_err(ws("GetMixFormat"))?;
        if mix_ptr.is_null() {
            return Err(EngineError::Fatal("no device mix format".into()));
        }
        let fmt = device_format(mix_ptr);
        // The mix format is CoTaskMemAlloc'd and technically ours to free; it is
        // deliberately leaked (one small allocation per sink) as before.
        Self::finish(
            client,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            mix_ptr,
            fmt,
            false,
        )
    }

    unsafe fn finish(
        client: IAudioClient,
        flags: u32,
        wf: *const WAVEFORMATEX,
        fmt: DeviceFormat,
        direct: bool,
    ) -> Result<Sink, EngineError> {
        // ~200 ms buffer for slack, in 100-ns units.
        let buffer_hns: i64 = 2_000_000;
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, buffer_hns, 0, wf, None)
            .map_err(ws("Initialize"))?;
        let event = CreateEventW(None, false, false, None).map_err(ws("CreateEventW"))?;
        client.SetEventHandle(event).map_err(ws("SetEventHandle"))?;
        let render: IAudioRenderClient = client.GetService().map_err(ws("GetService"))?;
        let buffer_frames = client.GetBufferSize().map_err(ws("GetBufferSize"))?;
        Ok(Sink {
            client,
            render,
            event,
            buffer_frames,
            fmt,
            direct,
        })
    }

    /// Stop + release. The COM objects drop with the struct; the event handle is
    /// the one raw resource to close.
    unsafe fn close(self) {
        let _ = self.client.Stop();
        let _ = CloseHandle(self.event);
    }
}

/// The standard speaker layout for a channel count (WAVE mask bits), used when
/// the container declared none. Side-vs-back surround ambiguity is harmless —
/// either way the surrounds land on surround speakers.
fn default_speaker_mask(channels: u16) -> u64 {
    match channels {
        1 => 0x4,   // FC
        2 => 0x3,   // FL FR
        3 => 0x7,   // FL FR FC
        4 => 0x33,  // quad
        5 => 0x37,  // 5.0
        6 => 0x3F,  // 5.1
        7 => 0x13F, // 6.1
        8 => 0x63F, // 7.1
        _ => (1 << channels.min(18)) - 1,
    }
}

/// The device mix rate — the resample target handed to the MF decoder (which
/// converts decoder-side; the FFmpeg decoder doesn't need one, the direct sink
/// takes its native rate).
unsafe fn mix_rate(device: &IMMDevice) -> Result<u32, EngineError> {
    let client: IAudioClient = device
        .Activate(CLSCTX_ALL, None)
        .map_err(ws("Activate(IAudioClient)"))?;
    let mix_ptr = client.GetMixFormat().map_err(ws("GetMixFormat"))?;
    if mix_ptr.is_null() {
        return Err(EngineError::Fatal("no device mix format".into()));
    }
    Ok((*mix_ptr).nSamplesPerSec)
}

/// Build + run the render engine to completion (returns on Stop / channel
/// disconnect / a fatal error). All WASAPI + decoder objects are thread-local.
fn run_engine(
    input: &EngineInput,
    gain: f32,
    night_mode: bool,
    initial: Option<(i64, i64)>,
    shared: &Arc<Shared>,
    cmd_rx: &Receiver<Cmd>,
) -> Result<(), EngineError> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(ws("CoCreateInstance"))?;
        // Told when the default output changes, to move there (audio plan §8.1).
        let watch = Arc::new(DefaultWatch::new());
        let notifier: IMMNotificationClient = Notifier(watch.clone()).into();
        let listening = enumerator
            .RegisterEndpointNotificationCallback(&notifier)
            .is_ok();
        let run = Run {
            input,
            night_mode,
            initial,
            shared,
            cmd_rx,
        };
        let result = drive(&run, enumerator.clone(), watch, gain);
        if listening {
            let _ = enumerator.UnregisterEndpointNotificationCallback(&notifier);
        }
        result
    }
}

/// What the engine was opened with.
struct Run<'a> {
    input: &'a EngineInput,
    night_mode: bool,
    initial: Option<(i64, i64)>,
    shared: &'a Arc<Shared>,
    cmd_rx: &'a Receiver<Cmd>,
}

unsafe fn drive(
    run: &Run,
    enumerator: IMMDeviceEnumerator,
    watch: Arc<DefaultWatch>,
    mut gain: f32,
) -> Result<(), EngineError> {
    let Run {
        input,
        night_mode,
        initial,
        shared,
        cmd_rx,
    } = *run;
    // First sound (audio plan §13): from the open to the device starting with the prerolled
    // buffer in it. `PB_AUDIO_TRACE` prints it once per engine.
    let opened_at = std::time::Instant::now();
    let mut first_start = true;
    {
        // 1. Default render endpoint.
        let device = match enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
            Ok(d) => d,
            // A track says "no audio output", not "can't play this file" (task #179).
            Err(e) if input.is_track() => {
                atrace(|| format!("no audio output: {e}"));
                shared.set_state(ST_ABSENT);
                return Ok(());
            }
            Err(e) => return Err(ws("GetDefaultAudioEndpoint")(e)),
        };
        let mf_rate = mix_rate(&device)?;
        let mut out = Output {
            id: device_id(&device),
            enumerator,
            device,
            mf_rate,
            seen: watch.changes.load(Ordering::Acquire),
            watch,
        };

        // 2. Open the poster pick directly. A different part can lack it.
        let decoder = match (initial, input) {
            (Some((ff, mf)), EngineInput::Video(v)) => {
                open_track_decoder(v, out.mf_rate, ff, mf)
                    .or_else(|_| open_default_decoder(input, out.mf_rate))?
            }
            _ => open_default_decoder(input, out.mf_rate)?,
        };
        shared.set_active(decoder.active());

        // 3. A sink in the decoder's own format (mix-format fallback inside).
        let mut sink = Sink::build(
            &out.device,
            decoder.rate(),
            decoder.channels(),
            decoder.layout_mask(),
        )?;
        atrace(|| {
            let (ff, mf) = decoder.active();
            format!(
                "open: decoder={} ff={ff} mf={mf} {} Hz {} ch mask={:#x?} sink={}",
                match &decoder {
                    AudioDecoder::Mf(_) => "MF",
                    #[cfg(feature = "ffprobe")]
                    AudioDecoder::Ff(_) => "FFmpeg",
                    #[cfg(feature = "ffprobe")]
                    AudioDecoder::Song(_) => "song",
                },
                decoder.rate(),
                decoder.channels(),
                decoder.layout_mask(),
                if sink.direct { "direct" } else { "mix" },
            )
        });

        let mut engine = Engine {
            mix: decoder.mix(&sink, night_mode),
            resampler: resampler_for(&sink, &decoder),
            paced: Paced::new(decoder.rate(), decoder.channels(), Duration::ZERO),
            places: Places::new(Duration::ZERO, 1.0),
            decoder,
            pending: Vec::new(),
            pending_pos: 0,
            base_position: Duration::ZERO,
            frames_since_base: 0,
            eos: false,
            underruns: 0,
            track: input.is_track(),
            real_frames: 0,
            failure: None,
            heard: Duration::ZERO,
            #[cfg(test)]
            shared: shared.clone(),
        };
        #[cfg(feature = "ffprobe")]
        if let AudioDecoder::Song(d) = &engine.decoder {
            if let Some(len) = d.facts().and_then(|f| f.duration) {
                shared
                    .duration_nanos
                    .store(len.as_nanos() as u64, Ordering::Release);
            }
        }
        // A track replayed from a point (a seek after its end) starts there.
        let start = input.start();
        if !start.is_zero() {
            engine.reseek(start)?;
        }

        // 4. Preroll one full buffer while stopped, then report Paused (ready).
        engine.fill(&sink, gain)?;
        let prerolled_at = opened_at.elapsed();
        shared.set_position(start);
        shared.set_state(ST_PAUSED);

        // 5. Command + render loop.
        let mut playing = false;
        // Play or pause, as last asked: kept through a recovery (audio plan §8.1).
        let mut want_play = false;
        // The output went away or the default moved: why, for Recovering at the top of the loop.
        let mut lost_why: Option<String> = None;
        let mut pending_open: Option<PendingOpen> = None;
        // A command the stopped wait below already received; it is handled first.
        let mut received: Option<Cmd> = None;
        #[cfg(debug_assertions)]
        let mut lose_after = debug_lose_after();
        'run: loop {
            if let Some(why) = lost_why.take() {
                let mut ctx = Recovery {
                    out: &mut out,
                    sink: &mut sink,
                    engine: &mut engine,
                    want_play: &mut want_play,
                    gain: &mut gain,
                };
                match recover(&why, &mut ctx, run)? {
                    Recovered::Playing => playing = true,
                    Recovered::Paused => playing = false,
                    Recovered::Stop | Recovered::GaveUp => {
                        sink.close();
                        return Ok(());
                    }
                }
            }
            // Drain commands (a disconnect = teardown).
            loop {
                match received.take().map_or_else(|| cmd_rx.try_recv(), Ok) {
                    // 🪤 "Audio takes a couple seconds to come back on play (or after a
                    // seek)" is almost always the OUTPUT DEVICE, not this engine —
                    // check that FIRST before instrumenting here. A Bluetooth A2DP link
                    // (esp. AirPods, which idle-sleep in ~1 s when off-head via the
                    // proximity sensor) powers down while `Stop()`ped and takes 1–3 s to
                    // re-establish on the next `Start()`. Signature (measured 2026-07-17,
                    // `PB_AUDIO_TRACE`): `Start()` returns in <1 ms, the ~200 ms buffer is
                    // full, yet the endpoint doesn't drain and there are NO underruns —
                    // it's just the wireless link waking up. Reproduce wired and it's
                    // gone. The engine-side mitigation (feeding silence during pause to
                    // keep the link warm) was prototyped and reverted as unnecessary —
                    // it's in git history if a device ever makes it worth shipping.
                    Ok(Cmd::Resume) => {
                        want_play = true;
                        if !playing {
                            // A paused film or song plays on where the default has gone since.
                            if out.default_moved() {
                                engine.note_heard(&sink);
                                lost_why = Some("the default output changed".into());
                                continue 'run;
                            }
                            let started =
                                injected_loss(shared).and_then(|()| sink.client.Start().map_err(w));
                            let Some(()) = lost(started, &mut lost_why)? else {
                                continue 'run;
                            };
                            playing = true;
                            #[cfg(debug_assertions)]
                            if let Some((_, armed)) = &mut lose_after {
                                armed.get_or_insert_with(Instant::now);
                            }
                            if std::mem::take(&mut first_start) {
                                let pre = prerolled_at;
                                atrace(|| {
                                    format!(
                                        "first sound: device started {:.1} ms after the open (prerolled at {:.1} ms)",
                                        opened_at.elapsed().as_secs_f64() * 1000.0,
                                        pre.as_secs_f64() * 1000.0
                                    )
                                });
                            }
                        }
                        shared.set_state(ST_PLAYING);
                    }
                    Ok(Cmd::Pause) => {
                        want_play = false;
                        if playing {
                            let _ = sink.client.Stop();
                            playing = false;
                        }
                        engine.note_heard(&sink);
                        shared.set_state(ST_PAUSED);
                    }
                    Ok(Cmd::SetGain(m)) => {
                        let changed = m != gain;
                        gain = m;
                        // Paused, the endpoint still holds about LEAD of sound written at the old volume, and it
                        // would be heard first after Play: unmuted for a moment after muting (review, 2026-12-28).
                        // So it's written again, from the place heard. Playing, the new volume follows within LEAD.
                        if changed && !playing {
                            engine.note_heard(&sink);
                            let heard = engine.heard;
                            let _ = sink.client.Reset();
                            engine.reseek(heard)?;
                            let refilled =
                                injected_loss(shared).and_then(|()| engine.fill(&sink, gain));
                            let Some(()) = lost(refilled, &mut lost_why)? else {
                                continue 'run;
                            };
                            shared.set_position(heard);
                        }
                    }
                    Ok(Cmd::Seek(pos)) => {
                        // Wall time of the reseek — the term that stacks on the core's
                        // settle residual (PB_AV_SYNC) to make the felt A/V gap. The
                        // decoder seek is where SMB shows up (FfAudioDecoder does an
                        // avformat_seek_file + decode-forward to the target).
                        let t0 = trace_on().then(std::time::Instant::now);
                        let was_playing = playing;
                        if playing {
                            let _ = sink.client.Stop();
                            playing = false;
                        }
                        let _ = sink.client.Reset(); // flush the queued buffer (needs Stopped)
                        let t_seek = trace_on().then(std::time::Instant::now);
                        engine.reseek(pos)?;
                        let seek_wall = t_seek.map(|t| t.elapsed());
                        // Preroll at the new position.
                        let filled = injected_loss(shared).and_then(|()| engine.fill(&sink, gain));
                        let Some(()) = lost(filled, &mut lost_why)? else {
                            continue 'run;
                        };
                        shared.set_position(pos);
                        if engine.track {
                            // Out of Ended, if it was there.
                            shared.set_state(if was_playing { ST_PLAYING } else { ST_PAUSED });
                        }
                        if was_playing {
                            let started = sink.client.Start().map_err(w);
                            let Some(()) = lost(started, &mut lost_why)? else {
                                continue 'run;
                            };
                            playing = true;
                        }
                        if let Some(t0) = t0 {
                            atrace(|| {
                                format!(
                                    "reseek to {:.2}s: decoder seek {:?}, total (stop+reset+seek+preroll) {:?}",
                                    pos.as_secs_f64(),
                                    seek_wall.unwrap_or_default(),
                                    t0.elapsed(),
                                )
                            });
                        }
                    }
                    Ok(Cmd::SetSpeed(speed)) => {
                        // Without a break (task #201): what the endpoint holds plays on at the old
                        // speed, and the stretch goes on from its own state at the new one. The
                        // clock and the speed it reports change when that's heard.
                        let rate = engine.decoder.rate();
                        if let Some(turn) = engine.paced.turn(speed, u64::MAX) {
                            engine.places.turn(turn, rate, speed);
                            atrace(|| {
                                // How long until it's heard: what's queued before it.
                                let padding = sink.client.GetCurrentPadding().unwrap_or(0);
                                let heard = engine.frames_since_base.saturating_sub(padding.into());
                                let wait = turn.after.saturating_sub(heard) as f64;
                                format!(
                                    "speed {speed} at {:.3}s, heard in {:.0} ms",
                                    turn.place.as_secs_f64(),
                                    wait * 1000.0 / f64::from(rate.max(1)),
                                )
                            });
                        }
                    }
                    // The audio track switch (task #99). The open can block for
                    // SECONDS on a network share (avformat open + stream info), so
                    // it runs on a scratch thread while the CURRENT track keeps
                    // rendering — blocking here drained the buffer (audible glitch)
                    // AND froze the master clock the video follows (owner-hit:
                    // jerky playback after every switch). The commit below re-aims
                    // at a FRESH playhead for the same reason.
                    Ok(Cmd::SetTrack { seq, .. }) if engine.track => {
                        // A track has one audio stream to play.
                        shared.switch_ok.store(false, Ordering::Release);
                        shared.switch_done.store(seq, Ordering::Release);
                    }
                    Ok(Cmd::SetTrack { ff, mf, seq }) => {
                        // Supersede an older in-flight open: the shell only ever
                        // tracks its newest ask. Dropping the receiver makes the
                        // worker's send fail; its decoder drops on its own thread.
                        if let Some(old) = pending_open.take() {
                            shared.switch_ok.store(false, Ordering::Release);
                            shared.switch_done.store(old.seq, Ordering::Release);
                        }
                        atrace(|| format!("switch asked: ff={ff} mf={mf} (seq {seq})"));
                        let (tx, rx) = std::sync::mpsc::channel();
                        let mf_rate = out.mf_rate;
                        let worker_input = match input {
                            EngineInput::Video(v) => v.clone(),
                            #[cfg(feature = "ffprobe")]
                            EngineInput::Track(..) => continue,
                        };
                        let spawned = std::thread::Builder::new()
                            .name("blaze-audio-switch".into())
                            .spawn(move || {
                                // MTA for the MF-fallback open; the decoder is
                                // carried back under the retire_reader rules.
                                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                                let _ = tx.send(
                                    open_track_decoder(&worker_input, mf_rate, ff, mf)
                                        .map(SendDecoder),
                                );
                                CoUninitialize();
                            });
                        match spawned {
                            Ok(_) => pending_open = Some(PendingOpen { rx, seq }),
                            Err(e) => {
                                eprintln!("audio track switch failed to start: {e}");
                                shared.switch_ok.store(false, Ordering::Release);
                                shared.switch_done.store(seq, Ordering::Release);
                            }
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        sink.close();
                        return Ok(());
                    }
                }
            }

            // A finished off-thread switch open? Commit it — against the playhead
            // as it is NOW, not as it was when the switch was asked.
            if let Some(p) = &pending_open {
                match p.rx.try_recv() {
                    Ok(result) => {
                        let seq = p.seq;
                        pending_open = None;
                        let ok = match result {
                            Ok(SendDecoder(next)) => match commit_switch(
                                &out.device,
                                next,
                                &mut sink,
                                &mut engine,
                                &mut playing,
                                gain,
                                shared,
                            ) {
                                Ok(()) => true,
                                // The output went away while the new track was being made
                                // ready: it is refused, and Recovering takes over below.
                                Err(EngineError::Lost(e)) => {
                                    lost_why = Some(e);
                                    false
                                }
                                Err(e) => {
                                    eprintln!(
                                        "audio track switch failed, keeping the current track: {e}"
                                    );
                                    false
                                }
                            },
                            Err(e) => {
                                eprintln!(
                                    "audio track switch failed, keeping the current track: {e}"
                                );
                                false
                            }
                        };
                        atrace(|| format!("switch seq {seq}: ok={ok}"));
                        shared.switch_ok.store(ok, Ordering::Release);
                        shared.switch_done.store(seq, Ordering::Release);
                        if lost_why.is_some() {
                            continue 'run;
                        }
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => {
                        let seq = p.seq;
                        pending_open = None;
                        shared.switch_ok.store(false, Ordering::Release);
                        shared.switch_done.store(seq, Ordering::Release);
                    }
                }
            }

            // Playing: wait for buffer space (the event) or a ~20 ms tick to re-poll
            // commands and a switch in flight. Stopped, the event never fires and there
            // is nothing to render, so sleep on the command channel itself: a paused
            // player costs no wakeups (a prepared Live Photo holds one paused, task
            // #216), and `Resume` starts the device the moment it arrives.
            if playing || pending_open.is_some() {
                let _ = WaitForSingleObject(sink.event, 20);
            } else {
                match cmd_rx.recv() {
                    Ok(cmd) => received = Some(cmd),
                    Err(_) => {
                        sink.close();
                        return Ok(());
                    }
                }
                continue;
            }

            // Top up the buffer whenever there is space (no-op while stopped/full).
            #[cfg(debug_assertions)]
            if let Some((after, Some(since))) = lose_after {
                if since.elapsed() >= after {
                    shared.lose_device.store(true, Ordering::Release);
                    lose_after = None;
                }
            }
            let filled = injected_loss(shared).and_then(|()| engine.fill(&sink, gain));
            let Some(()) = lost(filled, &mut lost_why)? else {
                continue 'run;
            };
            engine.publish_clock(&sink, shared);
            #[cfg(test)]
            if shared.new_default.swap(false, Ordering::AcqRel) {
                out.watch.note();
                out.id.clear();
            }
            // Headphones plugged in: go on there.
            if playing && out.default_moved() {
                engine.note_heard(&sink);
                lost_why = Some("the default output changed".into());
                continue 'run;
            }
            // A track that has been heard to its end (or broke off) stops the device rather than
            // playing silence: a running stream keeps Windows awake (task #179). The core opens
            // a fresh engine to play it again.
            let done = matches!(shared.state.load(Ordering::Acquire), ST_ENDED | ST_FAILED);
            if engine.track && playing && done {
                let _ = sink.client.Stop();
                playing = false;
                want_play = false;
                atrace(|| "track over: device stopped".into());
            }
        }
    }
}

// ── Recovering: the output goes away or the default moves (audio plan §8.1) ──────────

/// Windows says a new default several times in a row: the engine moves once it has stopped this long.
const SETTLE: Duration = Duration::from_millis(150);

/// A film's picture goes on while the sound looks for an output. Back sooner than this, the sound
/// goes on from the place heard and the picture is brought to it in small steps; later, the sound
/// joins the picture where it is.
const JOIN_PICTURE_AFTER: Duration = Duration::from_millis(150);

/// Windows' "the default output changed", counted for the engine.
struct DefaultWatch {
    epoch: Instant,
    /// Changes of the default output for the console role so far.
    changes: AtomicU64,
    /// When the last came, in milliseconds after `epoch`.
    last_ms: AtomicU64,
}

impl DefaultWatch {
    fn new() -> DefaultWatch {
        DefaultWatch {
            epoch: Instant::now(),
            changes: AtomicU64::new(0),
            last_ms: AtomicU64::new(0),
        }
    }

    fn note(&self) {
        let now = self.epoch.elapsed().as_millis() as u64;
        self.last_ms.store(now, Ordering::Release);
        self.changes.fetch_add(1, Ordering::AcqRel);
    }

    /// The count of changes, once there are some the engine hasn't looked at and they've stopped.
    fn settled(&self, seen: u64) -> Option<u64> {
        let changes = self.changes.load(Ordering::Acquire);
        let last = Duration::from_millis(self.last_ms.load(Ordering::Acquire));
        settled(seen, changes, self.epoch.elapsed().saturating_sub(last))
    }
}

/// Changes not yet looked at, and `quiet` since the last of them: time to look.
fn settled(seen: u64, changes: u64, quiet: Duration) -> Option<u64> {
    (changes != seen && quiet >= SETTLE).then_some(changes)
}

/// Windows calls this on a thread of its own: it only counts.
#[implement(IMMNotificationClient)]
struct Notifier(Arc<DefaultWatch>);

impl IMMNotificationClient_Impl for Notifier_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        if flow == eRender && role == eConsole {
            self.0.note();
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

/// An endpoint's id, to tell a new default from the same one again.
unsafe fn device_id(device: &IMMDevice) -> String {
    let Ok(id) = device.GetId() else {
        return String::new();
    };
    let text = id.to_string().unwrap_or_default();
    CoTaskMemFree(Some(id.0 as *const _));
    text
}

/// The output the engine plays on.
struct Output {
    enumerator: IMMDeviceEnumerator,
    device: IMMDevice,
    id: String,
    /// The device's mix rate, which Media Foundation decodes to.
    mf_rate: u32,
    watch: Arc<DefaultWatch>,
    /// The changes of the default already looked at.
    seen: u64,
}

impl Output {
    /// Whether the default output is another device now, once Windows has stopped saying so.
    unsafe fn default_moved(&mut self) -> bool {
        let Some(changes) = self.watch.settled(self.seen) else {
            return false;
        };
        self.seen = changes;
        // None at all: the next call to the device says so, and Recovering waits for one.
        self.enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .is_ok_and(|d| device_id(&d) != self.id)
    }
}

/// `Some` to carry on; `None` when the output went away, noted in `why` for Recovering; or a
/// failure.
fn lost<T>(
    result: Result<T, EngineError>,
    why: &mut Option<String>,
) -> Result<Option<T>, EngineError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(EngineError::Lost(e)) => {
            *why = Some(e);
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// What Recovering works on.
struct Recovery<'a> {
    out: &'a mut Output,
    sink: &'a mut Sink,
    engine: &'a mut Engine,
    want_play: &'a mut bool,
    gain: &'a mut f32,
}

/// How Recovering ended.
enum Recovered {
    Playing,
    Paused,
    /// The engine was told to stop meanwhile.
    Stop,
    /// No output within [`RECOVER_FOR`]: the state says Failed, or Absent for a song.
    GaveUp,
}

/// Recovering (audio plan §8.1): the output went away or the default moved. Look for the default
/// output for up to [`RECOVER_FOR`], and go on there from the place heard, at the same speed and
/// volume, playing or paused as last asked. Meanwhile a playing film or song reports Buffering, so
/// the picture waits, and a paused one stays paused. A seek asked for meanwhile is held, the
/// newest winning; a track switch is refused.
unsafe fn recover(why: &str, ctx: &mut Recovery, run: &Run) -> Result<Recovered, EngineError> {
    let shared = run.shared;
    let began = Instant::now();
    let mut place = ctx.engine.heard;
    let mut speed = ctx.engine.paced.speed();
    let mut found = false;
    // How far a film's picture has gone meanwhile: it runs while playing, at the speed.
    let mut picture_went = Duration::ZERO;
    let mut looked = began;
    let _ = ctx.sink.client.Stop();
    shared.set_position(place);
    shared.recovering.store(true, Ordering::Release);
    atrace(|| format!("recovering from {:.3}s: {why}", place.as_secs_f64()));
    let result = 'look: loop {
        loop {
            match run.cmd_rx.try_recv() {
                Ok(Cmd::Resume) => *ctx.want_play = true,
                Ok(Cmd::Pause) => *ctx.want_play = false,
                Ok(Cmd::SetGain(gain)) => *ctx.gain = gain,
                Ok(Cmd::Seek(at)) => {
                    place = at;
                    picture_went = Duration::ZERO;
                    shared.set_position(at);
                }
                Ok(Cmd::SetSpeed(s)) => speed = s,
                Ok(Cmd::SetTrack { seq, .. }) => {
                    shared.switch_ok.store(false, Ordering::Release);
                    shared.switch_done.store(seq, Ordering::Release);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break 'look Ok(Recovered::Stop),
            }
        }
        shared.set_state(if *ctx.want_play {
            ST_PLAYING
        } else {
            ST_PAUSED
        });
        if *ctx.want_play {
            picture_went += looked.elapsed().mul_f32(speed);
        }
        looked = Instant::now();
        // A song has no picture: it goes on from the place heard.
        let from = if !ctx.engine.track && began.elapsed() > JOIN_PICTURE_AFTER {
            place + picture_went
        } else {
            place
        };
        match reopen(ctx, run, from, speed, &mut found) {
            Ok(()) if *ctx.want_play => break 'look Ok(Recovered::Playing),
            Ok(()) => break 'look Ok(Recovered::Paused),
            Err(EngineError::Lost(_)) => {}
            Err(e) => break 'look Err(e),
        }
        if began.elapsed() >= RECOVER_FOR {
            eprintln!("audio: no output to go on with after {RECOVER_FOR:?} ({why})");
            // A song with nothing to play it on says so; anything else has failed.
            let gone = ctx.engine.track && !found;
            shared.set_state(if gone { ST_ABSENT } else { ST_FAILED });
            break 'look Ok(Recovered::GaveUp);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    shared.recovering.store(false, Ordering::Release);
    if let Ok(Recovered::Playing | Recovered::Paused) = result {
        #[cfg(test)]
        shared.recoveries.fetch_add(1, Ordering::AcqRel);
        let place = ctx.engine.heard;
        shared.set_position(place);
        atrace(|| {
            format!(
                "recovered in {:.0} ms at {:.3}s (clock from {:.3}s): {} Hz {} ch sink={}",
                began.elapsed().as_secs_f64() * 1000.0,
                place.as_secs_f64(),
                ctx.engine.base_position.as_secs_f64(),
                ctx.sink.fmt.sample_rate,
                ctx.sink.fmt.channels,
                if ctx.sink.direct { "direct" } else { "mix" },
            )
        });
    }
    result
}

/// One try at going on with the default output from `place`.
unsafe fn reopen(
    ctx: &mut Recovery,
    run: &Run,
    place: Duration,
    speed: f32,
    found: &mut bool,
) -> Result<(), EngineError> {
    #[cfg(test)]
    if run.shared.no_output.load(Ordering::Acquire) {
        return Err(classify(NOT_FOUND, "no output (test)".into()));
    }
    // The changes this move answers: those before it looks. One that comes while it opens is followed next.
    let answers = ctx.out.watch.changes.load(Ordering::Acquire);
    let device = ctx
        .out
        .enumerator
        .GetDefaultAudioEndpoint(eRender, eConsole)
        .map_err(ws("GetDefaultAudioEndpoint"))?;
    *found = true;
    let rate = mix_rate(&device)?;
    let decoder = &ctx.engine.decoder;
    #[cfg(test)]
    let fresh = if run.shared.force_mix.load(Ordering::Acquire) {
        Sink::build_mix(&device)?
    } else {
        Sink::build(
            &device,
            decoder.rate(),
            decoder.channels(),
            decoder.layout_mask(),
        )?
    };
    #[cfg(not(test))]
    let fresh = Sink::build(
        &device,
        decoder.rate(),
        decoder.channels(),
        decoder.layout_mask(),
    )?;
    #[cfg(test)]
    run.shared
        .sink_rate
        .store(u64::from(fresh.fmt.sample_rate), Ordering::Release);
    let play = *ctx.want_play;
    match go_on(ctx.engine, &fresh, run, place, speed, *ctx.gain, play) {
        Ok(()) => {
            std::mem::replace(ctx.sink, fresh).close();
            ctx.out.id = device_id(&device);
            ctx.out.device = device;
            ctx.out.mf_rate = rate;
            ctx.out.seen = answers;
            Ok(())
        }
        Err(e) => {
            fresh.close();
            Err(e)
        }
    }
}

/// A converter to the sink's rate, for a sink in the device's own format whose rate isn't the sound's. The direct sink
/// takes any rate (Windows converts), and Media Foundation decodes to the sink's rate itself. Without it a 44.1 kHz song
/// on a 48 kHz device played 9% too fast and too high (`PB_AUDIO_MIX_SINK=1` shows it; review, 2026-12-28).
fn resampler_for(sink: &Sink, decoder: &AudioDecoder) -> Option<crate::stream_resample::Resampler> {
    let (from, to) = (decoder.rate(), sink.fmt.sample_rate);
    (!sink.direct && from != to && from > 0)
        .then(|| crate::stream_resample::Resampler::new(from, to, usize::from(decoder.channels())))
}

/// Make the engine ready on `sink` from `place`, and start it if it's to play.
// Without `ffprobe` every decoder is Media Foundation's and every input a film's.
#[cfg_attr(not(feature = "ffprobe"), allow(irrefutable_let_patterns))]
unsafe fn go_on(
    engine: &mut Engine,
    sink: &Sink,
    run: &Run,
    place: Duration,
    speed: f32,
    gain: f32,
    play: bool,
) -> Result<(), EngineError> {
    // Media Foundation decodes to the old device's rate. The direct sink converts any rate, so only
    // a sink in the device's own format needs the sound decoded again at the new one.
    if !sink.direct && sink.fmt.sample_rate != engine.decoder.rate() {
        if let (AudioDecoder::Mf(_), EngineInput::Video(v)) = (&engine.decoder, run.input) {
            let (_, mf) = engine.decoder.active();
            let mut next = open_track_decoder(v, sink.fmt.sample_rate, -1, mf)?;
            next.seek(place)?;
            engine.swap_decoder(next, place, sink);
        }
    }
    engine.mix = engine.decoder.mix(sink, engine.mix.night_mode());
    engine.resampler = resampler_for(sink, &engine.decoder);
    // A seek asked for meanwhile moves the decoder: what Paced remembers ends where it had got to.
    if place != engine.heard {
        engine.reseek(place)?;
    }
    // Back to the place heard: from what was decoded already, or by a seek.
    engine.set_speed(speed, place)?;
    engine.fill(sink, gain)?;
    if play {
        sink.client.Start().map_err(w)?;
    }
    Ok(())
}

/// Debug builds: `PB_AUDIO_LOSE_AFTER=<seconds>` loses the output once, that long after it first
/// starts, to try Recovering in the app without unplugging anything.
#[cfg(debug_assertions)]
fn debug_lose_after() -> Option<(Duration, Option<Instant>)> {
    let secs: f64 = std::env::var("PB_AUDIO_LOSE_AFTER").ok()?.parse().ok()?;
    Some((Duration::from_secs_f64(secs.max(0.0)), None))
}

/// Commit a switch whose decoder finished opening off-thread: seek it to the
/// **current** playhead (the old track kept playing during the open), rebuild
/// the sink if the source format changed — built *before* anything old is torn
/// down — then swap, preroll, and restart. `Err` = the switch is refused and the
/// old track plays on untouched (except a `fill` failure after the swap, which
/// is a device-level fault the next loop iteration surfaces anyway).
unsafe fn commit_switch(
    device: &IMMDevice,
    mut next: AudioDecoder,
    sink: &mut Sink,
    engine: &mut Engine,
    playing: &mut bool,
    gain: f32,
    shared: &Arc<Shared>,
) -> Result<(), EngineError> {
    let target = engine.playhead(sink);
    next.seek(target)?;
    let fmt_changed = (next.rate(), next.channels(), next.layout_mask())
        != (
            engine.decoder.rate(),
            engine.decoder.channels(),
            engine.decoder.layout_mask(),
        );
    // The direct sink speaks the old track's format; a format change needs a new
    // one. The mix-format fallback rebuilds the channel matrix on every switch.
    let new_sink = if fmt_changed && sink.direct {
        Some(Sink::build(
            device,
            next.rate(),
            next.channels(),
            next.layout_mask(),
        )?)
    } else {
        None
    };
    let was_playing = *playing;
    if *playing {
        let _ = sink.client.Stop();
        *playing = false;
    }
    if let Some(fresh) = new_sink {
        let old = std::mem::replace(sink, fresh);
        old.close();
    } else {
        let _ = sink.client.Reset();
    }
    engine.swap_decoder(next, target, sink);
    // Preroll the new track at the playhead. The switch is made: if the output has gone, the
    // loop's next top-up finds that out and recovers.
    let _ = engine.fill(sink, gain);
    shared.set_position(target);
    shared.set_active(engine.decoder.active());
    atrace(|| {
        let (ff, mf) = engine.decoder.active();
        format!(
            "switch committed at {target:?}: ff={ff} mf={mf} {} Hz {} ch sink={}",
            engine.decoder.rate(),
            engine.decoder.channels(),
            if sink.direct { "direct" } else { "mix" },
        )
    });
    if was_playing {
        let _ = sink.client.Start();
        *playing = true;
    }
    Ok(())
}

/// The per-buffer render state. Owns the decoder so a track switch can swap it;
/// the sink is passed in because a switch can swap *that* too.
struct Engine {
    mix: blaze_decode::movie_audio::MovieMix,
    decoder: AudioDecoder,
    /// The decoder's sound at the playback speed (task #201).
    paced: Paced,
    /// The place and speed of each piece of listening since `base_position` (task #201).
    places: Places,
    /// On a sink in the device's own format at another rate: the sound converted to it ([`resampler_for`]).
    resampler: Option<crate::stream_resample::Resampler>,
    /// Interleaved frames after channel mapping, before gain, from `pending_pos`.
    pending: Vec<f32>,
    pending_pos: usize,
    /// Media time at the last seek/start; the clock base.
    base_position: Duration,
    /// Frames written to the endpoint since `base_position`.
    frames_since_base: u64,
    eos: bool,
    /// Fills that came up short of the available space with the decoder still
    /// live — the decoder not keeping real-time. Diagnostic (`PB_AUDIO_TRACE`).
    underruns: u64,
    /// Playing a track (task #179): the clock stops at the last real sample, and the end
    /// and errors are reported.
    track: bool,
    /// Frames of real audio (not the zeros after the end) written since `base_position`.
    real_frames: u64,
    /// A track's decoder broke off with this error: reported as Failed once what was
    /// queued has been heard, apart from a clean end.
    failure: Option<String>,
    /// The place last known to have been heard, kept for Recovering: a lost device can't say
    /// how much of what it was given it played (audio plan §8.1).
    heard: Duration,
    /// Tests: where the tap is.
    #[cfg(test)]
    shared: Arc<Shared>,
}

impl Engine {
    /// Fill all currently-available buffer space with channel-mapped audio (zeros
    /// past EOS, or when muted). Safe to call while stopped — space is then 0.
    unsafe fn fill(&mut self, sink: &Sink, gain: f32) -> Result<(), EngineError> {
        let padding = sink.client.GetCurrentPadding().map_err(w)?;
        let lead = (u64::from(sink.fmt.sample_rate) * LEAD.as_millis() as u64 / 1000) as u32;
        let avail = lead.min(sink.buffer_frames).saturating_sub(padding);
        if avail == 0 {
            return Ok(());
        }
        let ptr = sink.render.GetBuffer(avail).map_err(w)?;
        let mut produced = 0u32;
        let mut empty_pulls = 0;
        let channels = self.mix.channels();
        while produced < avail {
            let have = self.pending.len() - self.pending_pos;
            let ahead = if self.eos {
                0
            } else {
                self.mix.lookahead_samples()
            };
            let ready = have.saturating_sub(ahead) / channels;
            if ready == 0 {
                if self.eos {
                    break;
                }
                let decoder = &mut self.decoder;
                let chunk = self
                    .paced
                    .read(CHUNK_FRAMES, |_| match decoder.next_chunk() {
                        Ok(Some(chunk)) if chunk.is_empty() => Err(NoSound::Yet),
                        Ok(chunk) => Ok(chunk.unwrap_or_default()),
                        Err(e) => Err(NoSound::Failed(e)),
                    });
                match chunk {
                    Ok(chunk) if !chunk.is_empty() => {
                        // Compact and append (drop the consumed prefix).
                        self.pending.drain(..self.pending_pos);
                        self.pending_pos = 0;
                        match &mut self.resampler {
                            Some(r) => self.mix.append(&r.process(&chunk), &mut self.pending),
                            None => self.mix.append(&chunk, &mut self.pending),
                        }
                    }
                    Err(NoSound::Yet) => {
                        // A gap tick (no data yet) — bounded retry, else silence.
                        empty_pulls += 1;
                        if empty_pulls > 8 {
                            break;
                        }
                    }
                    Ok(_) => {
                        // The converter's last few frames, before the end.
                        if let Some(r) = &mut self.resampler {
                            let tail = r.flush();
                            if !tail.is_empty() {
                                self.pending.drain(..self.pending_pos);
                                self.pending_pos = 0;
                                self.mix.append(&tail, &mut self.pending);
                            }
                        }
                        self.eos = true;
                        continue;
                    }
                    Err(NoSound::Failed(e)) => {
                        if self.track {
                            atrace(|| format!("track decoder error: {e}"));
                            self.failure = Some(e);
                        }
                        self.eos = true;
                        break;
                    }
                }
                continue;
            }
            let take = ready.min((avail - produced) as usize) * channels;
            let pending = &mut self.pending[self.pending_pos..];
            self.mix.process(pending, take);
            #[cfg(test)]
            self.shared
                .tap
                .lock()
                .unwrap()
                .extend(pending[..take].iter().step_by(channels));
            #[cfg(test)]
            self.shared.tap_out.lock().unwrap().extend(
                (pending[..take].iter().step_by(channels))
                    .map(|s| crate::video_audio::scaled_sample(*s, gain)),
            );
            for frame in pending[..take].chunks_exact(channels) {
                write_frame(sink, ptr, produced, frame, gain);
                produced += 1;
            }
            self.pending_pos += take;
        }
        self.real_frames += u64::from(produced);
        // Zero any remainder (EOS/underrun) so the endpoint never repeats stale data.
        if produced < avail {
            zero_frames(sink, ptr, produced, avail - produced);
            #[cfg(test)]
            self.shared
                .tap
                .lock()
                .unwrap()
                .extend(std::iter::repeat_n(0.0, (avail - produced) as usize));
            if !self.eos {
                self.underruns += 1;
                let n = self.underruns;
                if n == 1 || n.is_multiple_of(50) {
                    atrace(|| format!("underrun #{n}: decoder produced {produced}/{avail} frames"));
                }
            }
        }
        let flags = if gain == 0.0 {
            AUDCLNT_BUFFERFLAGS_SILENT.0 as u32
        } else {
            0
        };
        sink.render.ReleaseBuffer(avail, flags).map_err(w)?;
        self.frames_since_base += avail as u64;
        Ok(())
    }

    /// Reposition the decoder + reset the clock base for a seek.
    fn reseek(&mut self, pos: Duration) -> Result<(), String> {
        self.decoder.seek(pos)?;
        self.paced
            .restart(self.decoder.rate(), self.decoder.channels(), pos);
        self.count_from(pos);
        Ok(())
    }

    /// Play faster or slower from `heard` on. The endpoint's buffer was dropped.
    fn set_speed(&mut self, speed: f32, heard: Duration) -> Result<(), String> {
        match self.paced.set_speed(speed, heard) {
            Some(at) => self.count_from(at),
            None => self.reseek(heard)?,
        }
        Ok(())
    }

    /// What comes next is the sound at `pos`.
    fn count_from(&mut self, pos: Duration) {
        self.mix.reset();
        if let Some(r) = &mut self.resampler {
            r.reset();
        }
        self.pending.clear();
        self.pending_pos = 0;
        self.base_position = pos;
        self.frames_since_base = 0;
        self.real_frames = 0;
        self.failure = None;
        self.eos = false;
        self.heard = pos;
        self.places = Places::new(pos, self.paced.speed());
    }

    /// Replace the decoder with one already positioned at `at` (a track switch,
    /// #99): the clock re-bases exactly as a seek does, and the channel count
    /// follows the new track — a 5.1 main beside a stereo commentary is the
    /// normal case, not an edge.
    fn swap_decoder(&mut self, next: AudioDecoder, at: Duration, sink: &Sink) {
        self.mix = next.mix(sink, self.mix.night_mode());
        self.resampler = resampler_for(sink, &next);
        self.paced.restart(next.rate(), next.channels(), at);
        self.decoder = next;
        self.pending.clear();
        self.pending_pos = 0;
        self.base_position = at;
        self.frames_since_base = 0;
        self.real_frames = 0;
        self.eos = false;
        self.heard = at;
        self.places = Places::new(at, self.paced.speed());
    }

    /// The media position right now: base + (written − still-queued) / rate.
    fn playhead(&self, sink: &Sink) -> Duration {
        let padding = unsafe { sink.client.GetCurrentPadding() }.unwrap_or(0);
        self.playhead_at(padding, sink.fmt.sample_rate)
    }

    /// The media position with `padding` frames still queued in the endpoint.
    fn playhead_at(&self, padding: u32, rate: u32) -> Duration {
        self.heard_at(padding, rate).0
    }

    /// The place heard with `padding` frames still queued, and how fast it goes.
    fn heard_at(&self, padding: u32, rate: u32) -> (Duration, f32) {
        let mut rendered = self.frames_since_base.saturating_sub(padding as u64);
        if self.track {
            // A track's clock stops at its last sample; the zeros after it aren't the track.
            rendered = rendered.min(self.real_frames);
        }
        let listened = Duration::from_secs_f64(rendered as f64 / f64::from(rate.max(1)));
        self.places.at(listened)
    }

    /// Note what has been heard, while the device can still say. False if it can't.
    fn note_heard(&mut self, sink: &Sink) -> bool {
        match unsafe { sink.client.GetCurrentPadding() } {
            Ok(padding) => {
                self.heard = self.playhead_at(padding, sink.fmt.sample_rate);
                true
            }
            Err(_) => false,
        }
    }

    /// Publish the media position, and for a track the end once its last sample is heard. A
    /// device that has gone leaves the place as it was last heard.
    fn publish_clock(&mut self, sink: &Sink, shared: &Arc<Shared>) {
        let Ok(padding) = (unsafe { sink.client.GetCurrentPadding() }) else {
            return;
        };
        let speed;
        (self.heard, speed) = self.heard_at(padding, sink.fmt.sample_rate);
        shared.set_position(self.heard);
        shared.speed.store(speed.to_bits(), Ordering::Release);
        if self.track && self.eos && shared.state.load(Ordering::Acquire) == ST_PLAYING {
            let heard = self.frames_since_base.saturating_sub(padding as u64);
            if heard >= self.real_frames {
                if let Some(e) = &self.failure {
                    eprintln!("track playback stopped: {e}");
                    shared.set_state(ST_FAILED);
                } else {
                    atrace(|| format!("track ended: {} frames heard", self.real_frames));
                    #[cfg(feature = "ffprobe")]
                    if let AudioDecoder::Song(d) = &self.decoder {
                        shared.ended_early.store(d.ended_early(), Ordering::Release);
                    }
                    shared.set_state(ST_ENDED);
                }
            }
        }
    }
}

/// Write one output frame at `frame`, mapping source channels → sink channels
/// (`muted` → zeros). On the direct path the two counts are equal and this is a
/// pass-through. `ptr` is the raw endpoint buffer.
unsafe fn write_frame(sink: &Sink, ptr: *mut u8, frame: u32, src: &[f32], gain: f32) {
    let dev_ch = sink.fmt.channels as usize;
    for c in 0..dev_ch {
        let v = crate::video_audio::scaled_sample(map_sample(src, c), gain);
        write_sample(sink, ptr, (frame as usize) * dev_ch + c, v);
    }
}

unsafe fn zero_frames(sink: &Sink, ptr: *mut u8, start_frame: u32, count: u32) {
    let dev_ch = sink.fmt.channels as usize;
    for f in 0..count as usize {
        for c in 0..dev_ch {
            write_sample(sink, ptr, (start_frame as usize + f) * dev_ch + c, 0.0);
        }
    }
}

unsafe fn write_sample(sink: &Sink, ptr: *mut u8, index: usize, v: f32) {
    match sink.fmt.kind {
        SampleKind::F32 => *(ptr as *mut f32).add(index) = v,
        SampleKind::I16 => *(ptr as *mut i16).add(index) = (v.clamp(-1.0, 1.0) * 32767.0) as i16,
        SampleKind::I32 => {
            *(ptr as *mut i32).add(index) = (v.clamp(-1.0, 1.0) * 2_147_483_647.0) as i32
        }
    }
}

/// Map a source frame's channel `out_ch` for the sink: mono → both fronts,
/// otherwise pass matching channels through and silence any extra sink channels.
/// Surround has already been folded for a stereo fallback. Direct output
/// still sends the full source frame to the OS matrix.
fn map_sample(src: &[f32], out_ch: usize) -> f32 {
    match src.len() {
        0 => 0.0,
        1 => {
            if out_ch < 2 {
                src[0]
            } else {
                0.0
            }
        }
        _ => *src.get(out_ch).unwrap_or(&0.0),
    }
}

/// Read an endpoint mix format into our own `DeviceFormat` (so the raw pointer
/// need not outlive this call). Handles `WAVEFORMATEXTENSIBLE` (the common shape)
/// and the plain tags.
unsafe fn device_format(p: *const WAVEFORMATEX) -> DeviceFormat {
    let wf = &*p;
    let channels = wf.nChannels;
    let sample_rate = wf.nSamplesPerSec;
    let bits = wf.wBitsPerSample;
    let is_float = if wf.wFormatTag == WAVE_FORMAT_EXTENSIBLE as u16 {
        // WAVEFORMATEXTENSIBLE is 1-byte packed; read the GUID unaligned rather
        // than taking a reference to the packed field (UB / E0793).
        let ext = p as *const WAVEFORMATEXTENSIBLE;
        let sub = std::ptr::addr_of!((*ext).SubFormat).read_unaligned();
        sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
    } else {
        wf.wFormatTag == WAVE_FORMAT_IEEE_FLOAT as u16
    };
    let kind = if is_float {
        SampleKind::F32
    } else if bits == 16 {
        SampleKind::I16
    } else {
        SampleKind::I32
    };
    DeviceFormat {
        channels,
        sample_rate,
        kind,
    }
}

/// Why the engine couldn't go on.
#[derive(Debug)]
enum EngineError {
    /// The output went away (unplugged, turned off, the audio service restarted): Recovering looks
    /// for another (audio plan §8.1).
    Lost(String),
    /// Anything else, which fails the engine.
    Fatal(String),
}

impl From<String> for EngineError {
    fn from(e: String) -> Self {
        EngineError::Fatal(e)
    }
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::Lost(e) => write!(f, "{e} (the output went away)"),
            EngineError::Fatal(e) => f.write_str(e),
        }
    }
}

/// `HRESULT_FROM_WIN32(ERROR_NOT_FOUND)`: no output has the role any more.
const NOT_FOUND: windows::core::HRESULT = windows::core::HRESULT(0x8007_0490_u32 as i32);

/// Whether a device error means the output has gone, not that the engine asked for something wrong.
fn output_gone(code: windows::core::HRESULT) -> bool {
    [
        AUDCLNT_E_DEVICE_INVALIDATED,
        AUDCLNT_E_RESOURCES_INVALIDATED,
        AUDCLNT_E_SERVICE_NOT_RUNNING,
        AUDCLNT_E_ENDPOINT_CREATE_FAILED,
        // Taken for exclusive use by another program: it may let go within the time allowed.
        AUDCLNT_E_DEVICE_IN_USE,
        NOT_FOUND,
    ]
    .contains(&code)
}

fn classify(code: windows::core::HRESULT, text: String) -> EngineError {
    if output_gone(code) {
        EngineError::Lost(text)
    } else {
        EngineError::Fatal(text)
    }
}

/// Tests and debug builds: a device loss asked for with [`WasapiAudio::lose_device`].
#[cfg(any(test, debug_assertions))]
fn injected_loss(shared: &Shared) -> Result<(), EngineError> {
    if shared.lose_device.swap(false, Ordering::AcqRel) {
        return Err(w(windows::core::Error::from(AUDCLNT_E_DEVICE_INVALIDATED)));
    }
    Ok(())
}

#[cfg(not(any(test, debug_assertions)))]
fn injected_loss(_: &Shared) -> Result<(), EngineError> {
    Ok(())
}

fn w(e: windows::core::Error) -> EngineError {
    classify(e.code(), format!("WASAPI: {e}"))
}

/// Step-labeled error mapper: names the WASAPI call that failed, so a device
/// setup failure points at the exact stage rather than a bare HRESULT.
fn ws(step: &'static str) -> impl Fn(windows::core::Error) -> EngineError {
    move |e| classify(e.code(), format!("WASAPI {step}: {e}"))
}

#[cfg(test)]
mod rule_tests {
    use super::*;

    #[test]
    fn a_gone_output_is_told_from_a_real_failure() {
        for code in [
            AUDCLNT_E_DEVICE_INVALIDATED,
            AUDCLNT_E_RESOURCES_INVALIDATED,
            AUDCLNT_E_SERVICE_NOT_RUNNING,
            NOT_FOUND,
        ] {
            assert!(
                matches!(classify(code, String::new()), EngineError::Lost(_)),
                "{code:?}"
            );
        }
        let unsupported = windows::Win32::Media::Audio::AUDCLNT_E_UNSUPPORTED_FORMAT;
        assert!(matches!(
            classify(unsupported, String::new()),
            EngineError::Fatal(_)
        ));
    }

    #[test]
    fn a_burst_of_new_defaults_is_one_move_once_it_stops() {
        let ms = Duration::from_millis;
        assert_eq!(settled(0, 0, ms(1000)), None, "nothing new");
        assert_eq!(settled(0, 3, ms(20)), None, "still coming");
        assert_eq!(settled(0, 3, SETTLE), Some(3), "one move for all three");
        assert_eq!(settled(3, 3, ms(1000)), None, "already looked at");
    }
}

#[cfg(all(test, feature = "ffprobe"))]
mod tests {
    //! The engine on the PC's real output, muted. Where there is none (a CI service), each test
    //! says so and passes.
    use super::*;
    use std::time::Instant;

    const SID: VideoSessionId = VideoSessionId(7);

    /// `secs` of a quiet stereo tone as a WAV, in RAM.
    fn tone(secs: u32) -> blaze_decode::AudioInput {
        blaze_decode::AudioInput::memory(Arc::new(tone_wav(secs)), "tone.wav")
    }

    fn tone_wav(secs: u32) -> Vec<u8> {
        let rate = 44_100u32;
        let frames = rate * secs;
        let mut wav = Vec::with_capacity(44 + frames as usize * 4);
        let data = frames * 4;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data.to_le_bytes());
        for i in 0..frames {
            let v =
                ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 3000.0) as i16;
            wav.extend_from_slice(&v.to_le_bytes());
            wav.extend_from_slice(&v.to_le_bytes());
        }
        wav
    }

    /// `secs` of a tone whose pitch rises steadily from `from` to `to` Hz, in mono, at 44.1 kHz: a
    /// repeat steps the pitch back, a gap is silence, and a seam is a jump between samples.
    fn chirp(secs: f64, from: f64, to: f64) -> blaze_decode::AudioInput {
        let rate = 44_100.0;
        let frames = (rate * secs) as u32;
        let rise = (to - from) / secs;
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        let data = frames * 2;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&44_100u32.to_le_bytes());
        wav.extend_from_slice(&88_200u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data.to_le_bytes());
        for i in 0..frames {
            let t = f64::from(i) / rate;
            let phase = std::f64::consts::TAU * (from * t + rise * t * t / 2.0);
            let v = (phase.sin() * CHIRP_LEVEL * 32767.0) as i16;
            wav.extend_from_slice(&v.to_le_bytes());
        }
        blaze_decode::AudioInput::memory(Arc::new(wav), "chirp.wav")
    }

    const CHIRP_LEVEL: f64 = 0.3;

    /// What's wrong with a chirp as it was handed to the endpoint: where its pitch steps back, goes
    /// silent, or jumps. Before `from` and after `to` (seconds of the tap) isn't looked at.
    fn chirp_faults(tap: &[f32], from: f64, to: f64) -> Vec<String> {
        let rate = 44_100.0;
        let (start, end) = (
            (from * rate) as usize,
            ((to * rate) as usize).min(tap.len()),
        );
        let mut faults = Vec::new();
        // Pitch, from the zero crossings of 40 ms pieces.
        let piece = (rate * 0.04) as usize;
        let mut highest = 0.0f64;
        let level = CHIRP_LEVEL as f32;
        for (n, w) in tap[start..end].chunks(piece).enumerate() {
            if w.len() < piece {
                break;
            }
            let at = from + n as f64 * 0.04;
            let rms = (w.iter().map(|x| x * x).sum::<f32>() / w.len() as f32).sqrt();
            if rms < level * 0.707 * 0.5 {
                faults.push(format!("{at:.2}s: quiet ({rms:.3})"));
                continue;
            }
            let crossings: Vec<f64> = w
                .windows(2)
                .enumerate()
                .filter(|(_, p)| p[0] < 0.0 && p[1] >= 0.0)
                .map(|(i, p)| i as f64 + f64::from(p[0] / (p[0] - p[1])))
                .collect();
            if crossings.len() < 3 {
                continue;
            }
            let span = crossings[crossings.len() - 1] - crossings[0];
            let pitch = (crossings.len() - 1) as f64 * rate / span;
            if pitch < highest - 30.0 {
                faults.push(format!(
                    "{at:.2}s: pitch back from {highest:.0} to {pitch:.0} Hz"
                ));
            }
            highest = highest.max(pitch);
        }
        // A seam: a step no tone this loud and this high can make.
        let most = 2.0 * std::f32::consts::PI * 3_200.0 * level / 44_100.0 * 1.6;
        for (i, p) in tap[start..end].windows(2).enumerate() {
            if (p[1] - p[0]).abs() > most {
                let at = from + i as f64 / rate;
                faults.push(format!("{at:.4}s: a jump of {:.3}", p[1] - p[0]));
            }
        }
        faults
    }

    fn state(a: &WasapiAudio) -> (AudioClockState, Duration) {
        let s = a.sample().expect("a sample");
        (s.state, s.position)
    }

    /// Waits up to `most` for `want`; the states seen on the way.
    fn wait(
        a: &WasapiAudio,
        most: Duration,
        want: impl Fn(AudioClockState, Duration) -> bool,
    ) -> Option<Vec<AudioClockState>> {
        let until = Instant::now() + most;
        let mut seen = Vec::new();
        while Instant::now() < until {
            let (s, at) = state(a);
            if seen.last() != Some(&s) {
                seen.push(s);
            }
            if want(s, at) {
                return Some(seen);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        eprintln!("seen: {seen:?}, now {:?}", state(a));
        None
    }

    /// A muted tone, playing past `from`; `None` where the PC has no output.
    fn playing(from: Duration) -> Option<WasapiAudio> {
        let a = WasapiAudio::open_track(&tone(30), SID, 0.0, Duration::ZERO).expect("a thread");
        let ready = wait(&a, Duration::from_secs(5), |s, _| {
            s != AudioClockState::Opening
        });
        if state(&a).0 != AudioClockState::Paused {
            eprintln!("no output to play on ({ready:?}): skipped");
            return None;
        }
        a.resume();
        wait(&a, Duration::from_secs(5), |s, at| {
            s == AudioClockState::Playing && at >= from
        })
        .expect("it plays");
        Some(a)
    }

    #[test]
    fn a_new_speed_follows_what_was_handed_out_without_a_repeat_a_gap_or_a_seam() {
        let a = WasapiAudio::open_track(&chirp(10.0, 300.0, 3_000.0), SID, 0.0, Duration::ZERO)
            .expect("a thread");
        wait(&a, Duration::from_secs(5), |s, _| {
            s != AudioClockState::Opening
        });
        if state(&a).0 != AudioClockState::Paused {
            eprintln!("no output to play on: skipped");
            return;
        }
        let speed = |a: &WasapiAudio| a.sample().and_then(|s| s.speed);
        assert_eq!(speed(&a), Some(1.0));
        a.resume();
        wait(&a, Duration::from_secs(3), |s, at| {
            s == AudioClockState::Playing && at >= Duration::from_millis(600)
        })
        .expect("plays");
        // Tapped quickly.
        for s in [1.5, 2.0, 1.25] {
            a.set_speed(s);
            std::thread::sleep(Duration::from_millis(40));
        }
        // The clock goes on at the old speed until the new one is heard, and nothing waits.
        assert_eq!(state(&a).0, AudioClockState::Playing);
        wait(&a, Duration::from_secs(1), |_, _| speed(&a) == Some(1.25)).expect("heard");
        std::thread::sleep(Duration::from_millis(500));
        a.set_speed(3.0);
        std::thread::sleep(Duration::from_millis(400));
        // While paused.
        a.pause();
        std::thread::sleep(Duration::from_millis(100));
        a.set_speed(0.75);
        std::thread::sleep(Duration::from_millis(200));
        a.resume();
        std::thread::sleep(Duration::from_millis(600));
        a.set_speed(4.0);
        // Just before the end.
        wait(&a, Duration::from_secs(10), |_, at| {
            at >= Duration::from_millis(9_600)
        })
        .expect("near the end");
        a.set_speed(1.0);
        wait(&a, Duration::from_secs(5), |s, _| {
            s == AudioClockState::Ended
        })
        .expect("ends");
        let tap = a.tapped();
        let sound = tap.iter().rposition(|x| x.abs() > 0.05).unwrap_or(0);
        let faults = chirp_faults(&tap, 0.05, sound as f64 / 44_100.0 - 0.05);
        assert!(
            faults.is_empty(),
            "{} faults: {:#?}",
            faults.len(),
            &faults[..faults.len().min(12)]
        );
    }

    /// Paused, muted, played again: what the endpoint holds was written at the old volume, and about `LEAD` of it was
    /// heard after the resume (review, 2026-12-28). A new volume while paused rewrites it at once, from the place heard.
    /// Inaudible either way: from 0.001 to silence.
    #[test]
    fn a_new_volume_while_paused_rewrites_what_the_endpoint_holds() {
        let a = WasapiAudio::open_track(&tone(30), SID, 0.001, Duration::ZERO).expect("a thread");
        wait(&a, Duration::from_secs(5), |s, _| {
            s != AudioClockState::Opening
        });
        if state(&a).0 != AudioClockState::Paused {
            eprintln!("no output to play on: skipped");
            return;
        }
        a.resume();
        wait(&a, Duration::from_secs(5), |s, at| {
            s == AudioClockState::Playing && at >= Duration::from_millis(500)
        })
        .expect("it plays");
        a.pause();
        wait(&a, Duration::from_secs(2), |s, _| {
            s == AudioClockState::Paused
        })
        .expect("paused");
        std::thread::sleep(Duration::from_millis(50));
        let heard = state(&a).1;
        let written = a.tapped_out().len();
        a.set_gain(0.0);
        std::thread::sleep(Duration::from_millis(200));
        let out = a.tapped_out();
        let rewritten = &out[written..];
        let lead = (LEAD.as_secs_f64() * 44_100.0 * 0.9) as usize;
        assert!(
            rewritten.len() >= lead,
            "{} frames written again while paused, not the {lead} the endpoint holds",
            rewritten.len()
        );
        assert!(rewritten.iter().all(|s| *s == 0.0), "at the new volume");
        assert_eq!(
            state(&a).1,
            heard,
            "from the place heard, not after what was queued"
        );
    }

    /// An output in the device's own format at another rate (the fallback, as PB_AUDIO_MIX_SINK forces it): a 440 Hz
    /// tone at 44.1 kHz stays 440 Hz on a 48 kHz device, not 479, and its clock keeps time (review, 2026-12-28). Muted.
    #[test]
    fn a_song_on_the_mix_format_keeps_its_pitch_and_time() {
        let Some(a) = playing(Duration::from_millis(400)) else {
            return;
        };
        a.force_mix_sink();
        a.lose_device();
        wait(&a, RECOVER_FOR, |s, _| s == AudioClockState::Playing).expect("plays on");
        std::thread::sleep(Duration::from_millis(300));
        let rate = a.sink_rate();
        if rate == 44_100 {
            eprintln!("the device mixes at 44.1 kHz itself: nothing to convert, skipped");
            return;
        }
        let (t0, p0) = (Instant::now(), state(&a).1);
        let from = a.tapped().len();
        std::thread::sleep(Duration::from_millis(1_000));
        let (t1, p1) = (Instant::now(), state(&a).1);
        let tap = a.tapped();
        let piece = &tap[from..];
        let ups: Vec<f64> = piece
            .windows(2)
            .enumerate()
            .filter(|(_, p)| p[0] < 0.0 && p[1] >= 0.0)
            .map(|(i, p)| i as f64 + f64::from(p[0] / (p[0] - p[1])))
            .collect();
        let pitch = (ups.len() - 1) as f64 * f64::from(rate) / (ups[ups.len() - 1] - ups[0]);
        assert!(
            (pitch - 440.0).abs() < 3.0,
            "{pitch:.1} Hz on a {rate} Hz output"
        );
        let pace = (p1 - p0).as_secs_f64() / (t1 - t0).as_secs_f64();
        assert!((pace - 1.0).abs() < 0.04, "the clock goes at {pace:.3}");
    }

    #[test]
    fn a_lost_device_plays_on_from_what_was_heard() {
        let Some(a) = playing(Duration::from_millis(800)) else {
            return;
        };
        let before = state(&a).1;
        a.lose_device();
        let seen = wait(&a, RECOVER_FOR, |s, _| s == AudioClockState::Playing).expect("plays");
        assert!(!seen.contains(&AudioClockState::Failed), "{seen:?}");
        // From the place heard, not from the start and not from the end of what was queued.
        std::thread::sleep(Duration::from_millis(100));
        let again = state(&a).1;
        let near = before..before + Duration::from_millis(500);
        assert!(near.contains(&again), "{before:?} → {again:?}");
        // And on at the normal pace.
        std::thread::sleep(Duration::from_secs(1));
        let went = state(&a).1.saturating_sub(again).as_secs_f64();
        assert!((0.8..1.3).contains(&went), "{went}");
    }

    #[test]
    fn a_paused_track_stays_paused_through_a_loss_and_plays_on_after() {
        let Some(a) = playing(Duration::from_millis(800)) else {
            return;
        };
        a.pause();
        wait(&a, Duration::from_secs(2), |s, _| {
            s == AudioClockState::Paused
        })
        .expect("paused");
        let here = state(&a).1;
        a.lose_device();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(state(&a), (AudioClockState::Paused, here));
        a.resume();
        let seen = wait(&a, RECOVER_FOR, |s, _| s == AudioClockState::Playing).expect("plays");
        assert!(!seen.contains(&AudioClockState::Failed), "{seen:?}");
        std::thread::sleep(Duration::from_millis(100));
        let again = state(&a).1;
        let near = here..here + Duration::from_millis(500);
        assert!(near.contains(&again), "{here:?} → {again:?}");
    }

    #[test]
    fn the_speed_and_a_seek_held_through_a_loss_are_kept() {
        let Some(a) = playing(Duration::from_millis(500)) else {
            return;
        };
        a.set_speed(2.0);
        std::thread::sleep(Duration::from_millis(300));
        // The seek comes while it looks for an output, past anything decoded so far.
        a.no_output(true);
        a.lose_device();
        wait(&a, Duration::from_secs(2), |s, _| {
            s == AudioClockState::Buffering
        })
        .expect("recovering");
        a.seek(Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(200));
        a.no_output(false);
        wait(&a, Duration::from_secs(2), |s, _| {
            s == AudioClockState::Playing
        })
        .expect("it plays again");
        std::thread::sleep(Duration::from_millis(100));
        let from = state(&a).1;
        let near = Duration::from_millis(10_000)..Duration::from_millis(10_700);
        assert!(near.contains(&from), "from the seek: {from:?}");
        std::thread::sleep(Duration::from_secs(1));
        let went = state(&a).1.saturating_sub(from).as_secs_f64();
        assert!((1.6..2.6).contains(&went), "twice the speed: {went}");
    }

    #[test]
    fn an_output_that_comes_back_within_the_time_allowed_is_played_on() {
        let Some(a) = playing(Duration::from_millis(500)) else {
            return;
        };
        let before = state(&a).1;
        a.no_output(true);
        a.lose_device();
        std::thread::sleep(Duration::from_millis(1500));
        let waiting = (AudioClockState::Buffering, before);
        assert_eq!(
            state(&a),
            waiting,
            "it waits where it was, so the picture waits too"
        );
        a.no_output(false);
        let seen = wait(&a, Duration::from_secs(2), |s, _| {
            s == AudioClockState::Playing
        })
        .expect("it plays on");
        assert!(!seen.contains(&AudioClockState::Failed), "{seen:?}");
        std::thread::sleep(Duration::from_millis(100));
        let again = state(&a).1;
        let near = before..before + Duration::from_millis(500);
        assert!(near.contains(&again), "{before:?} → {again:?}");
    }

    #[test]
    fn a_new_default_output_is_moved_to_once_and_played_on_from_what_was_heard() {
        let Some(a) = playing(Duration::from_millis(500)) else {
            return;
        };
        a.new_default();
        std::thread::sleep(Duration::from_millis(40));
        a.new_default(); // Windows says it more than once
        let before = state(&a).1;
        let moved = Instant::now() + Duration::from_secs(2);
        while a.recoveries() == 0 && Instant::now() < moved {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(a.recoveries(), 1, "one move");
        wait(&a, Duration::from_secs(1), |s, _| {
            s == AudioClockState::Playing
        })
        .expect("plays");
        std::thread::sleep(Duration::from_millis(100));
        let again = state(&a).1;
        let near = before..before + Duration::from_millis(500);
        assert!(near.contains(&again), "{before:?} → {again:?}");
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(a.recoveries(), 1, "and no more");
    }

    #[test]
    fn a_film_whose_output_was_slow_to_come_back_joins_its_picture() {
        let film = blaze_decode::VideoInput::Bytes {
            data: Arc::new(tone_wav(20)),
            name: "film.wav".into(),
        };
        let a = WasapiAudio::open(&film, SID, 0.0, false, None).expect("a thread");
        wait(&a, Duration::from_secs(5), |s, _| {
            s != AudioClockState::Opening
        });
        if state(&a).0 != AudioClockState::Paused {
            eprintln!("no output to play on: skipped");
            return;
        }
        a.resume();
        wait(&a, Duration::from_secs(3), |s, at| {
            s == AudioClockState::Playing && at >= Duration::from_millis(500)
        })
        .expect("plays");
        let before = state(&a).1;
        a.no_output(true);
        a.lose_device();
        std::thread::sleep(Duration::from_millis(600));
        a.no_output(false);
        wait(&a, Duration::from_secs(2), |s, _| {
            s == AudioClockState::Playing
        })
        .expect("plays");
        // The picture went on for about 0.6 s meanwhile, and the sound joins it there.
        let again = state(&a).1.saturating_sub(before).as_secs_f64();
        assert!((0.5..0.85).contains(&again), "{again}");
    }

    #[test]
    fn a_song_with_no_output_left_says_so_after_the_time_allowed() {
        let Some(a) = playing(Duration::from_millis(300)) else {
            return;
        };
        a.no_output(true);
        a.lose_device();
        let lost_at = Instant::now();
        let seen = wait(&a, RECOVER_FOR + Duration::from_secs(2), |s, _| {
            s == AudioClockState::Absent
        })
        .expect("no audio output");
        assert!(
            lost_at.elapsed() >= RECOVER_FOR,
            "not before the time allowed"
        );
        assert!(!seen.contains(&AudioClockState::Failed), "{seen:?}");
    }
}
