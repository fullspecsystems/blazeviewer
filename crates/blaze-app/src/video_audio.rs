//! Video audio playback + the shell half of the audio clock bridge (task #79
//! phase 5).
//!
//! The shell owns a platform media player over the **video file itself** (its audio
//! track; the unrendered video track costs nothing user-visible — same posture as
//! the Live Photo audio player it mirrors). The player opens **paused** so it loads
//! in parallel with the `VideoSession`'s frame preroll; the core resumes the two
//! together and keeps them in lockstep through the session-state effects. The shell
//! samples the player's position ~4×/s into [`AudioClockSample`]s — the master
//! clock while audio plays. Mute is applied on the player only, so the clock keeps
//! running muted and A/V sync is mute-independent.
//!
//! Two real backends: Windows (an MF Source Reader → **WASAPI** render engine,
//! `wasapi_audio.rs` — decodes and plays any audio MF can, including legacy
//! MJPEG-in-AVI/PCM the old WinRT `MediaPlayer` opened but refused to play) and
//! Linux with `ffvideo` (task #84 §7: the FFmpeg audio decoder streamed to
//! [`crate::pulse`]). The stub keeps call sites cfg-free — `open` returning `None`
//! makes the shell report `Failed`, and the session degrades to silent playback on
//! its monotonic clock.

use blaze_app_core::video::{AudioClockSample, VideoInput, VideoSessionId};

pub use imp::VideoAudio;

#[cfg(not(any(windows, all(unix, not(target_os = "macos"), feature = "ffvideo"))))]
mod imp {
    use super::*;

    /// No-op stub where there's no video audio backend (macOS uses the SwiftUI
    /// shell's AVAudioEngine sink; Linux needs the `ffvideo` feature).
    pub struct VideoAudio;

    impl VideoAudio {
        pub fn open(
            _input: &VideoInput,
            _session_id: VideoSessionId,
            _gain: f32,
            _night_mode: bool,
            _initial_track: Option<&blaze_decode::TrackLocator>,
        ) -> Option<VideoAudio> {
            None
        }
        pub fn open_track(
            _input: &blaze_decode::AudioInput,
            _session_id: VideoSessionId,
            _gain: f32,
            _start: std::time::Duration,
        ) -> Option<VideoAudio> {
            None
        }
        pub fn duration(&self) -> Option<std::time::Duration> {
            None
        }
        pub fn ended_early(&self) -> bool {
            false
        }
        pub fn pause(&self) {}
        pub fn resume(&self) {}
        pub fn set_gain(&self, _gain: f32) {}
        pub fn seek(&self, _position: std::time::Duration) {}
        pub fn sample(&self) -> Option<AudioClockSample> {
            None
        }
        /// No backend, no switch: completes immediately as refused.
        pub fn set_track(&self, _ff: i64, _mf: i64, _at: std::time::Duration) -> u64 {
            0
        }
        pub fn switch_result(&self, _seq: u64) -> Option<bool> {
            Some(false)
        }
        pub fn active_ff_stream(&self) -> i64 {
            -1
        }
        pub fn active_mf_stream(&self) -> i64 {
            -1
        }
    }
}

#[cfg(all(unix, not(target_os = "macos"), feature = "ffvideo"))]
mod imp {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
    use std::sync::mpsc::{Receiver, Sender, TryRecvError};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use blaze_app_core::video::AudioClockState;
    use blaze_decode::{Paced, SoundDecoder};

    use crate::pulse::Sink;

    /// One write chunk (~50 ms @ 48 kHz) — also the control-latency bound: the
    /// feeder polls its control channel between chunk writes.
    const CHUNK_FRAMES: usize = 2400;

    /// Longer than this without a new measurement, and the sound server (or the disk) has
    /// stopped taking part. The picture then goes on by its own clock.
    const STALLED: Duration = Duration::from_millis(300);

    /// Streaming video audio for Linux: a feeder thread pulls PCM from the
    /// FFmpeg decoder and plays it through [`Sink`], whose short queue paces it,
    /// so a 2-hour clip stays constant-memory.
    pub struct VideoAudio {
        session_id: VideoSessionId,
        ctl: Sender<Ctl>,
        shared: Arc<Shared>,
        feeder: Option<std::thread::JoinHandle<()>>,
        /// Sequence numbers for [`Self::set_track`] asks (the feeder echoes them back).
        switch_seq: AtomicU64,
    }

    struct Shared {
        /// The place in the movie coming out of the speakers, and when that was measured.
        heard: Mutex<(Duration, Instant)>,
        /// The feeder is still opening the file and the sound server.
        opening: AtomicBool,
        paused: AtomicBool,
        /// How long the movie has played, whatever the sound is doing.
        played: Mutex<Stopwatch>,
        gain: AtomicU32,
        /// The playback speed (task #201).
        speed: AtomicU32,
        /// A new speed was asked for, and the feeder hasn't got to it yet.
        changing: AtomicBool,
        /// The decoder drained and the last of the sound has played.
        ended: AtomicBool,
        failed: AtomicBool,
        /// A track with nowhere to play it: no sound server (task #179).
        absent: AtomicBool,
        /// A track's length from its open, in nanoseconds; 0 = unknown (task #179).
        duration_nanos: AtomicU64,
        /// The track ended before its end: the rest can't be shown (task #179).
        ended_early: AtomicBool,
        /// The **FFmpeg stream index** actually decoding (`-1` = unknown) — the
        /// `TrackLocator::FfStream` currency, for the picker's tick (task #99).
        active_track: AtomicI64,
        /// Last completed `SetTrack` sequence + outcome (see the Windows engine's twin).
        switch_done: AtomicU64,
        switch_ok: AtomicBool,
    }

    /// Runs while the movie does.
    #[derive(Default)]
    struct Stopwatch {
        before: Duration,
        since: Option<Instant>,
    }

    impl Stopwatch {
        fn start(&mut self) {
            self.since.get_or_insert_with(Instant::now);
        }
        fn stop(&mut self) {
            self.before = self.total();
            self.since = None;
        }
        fn total(&self) -> Duration {
            self.before + self.since.map_or(Duration::ZERO, |s| s.elapsed())
        }
    }

    /// A movie paused while a new track opens hasn't moved on, however long that takes.
    #[test]
    fn only_playing_time_counts() {
        let nap = || std::thread::sleep(Duration::from_millis(30));
        let mut watch = Stopwatch::default();
        nap();
        assert_eq!(watch.total(), Duration::ZERO);
        watch.start();
        nap();
        watch.start(); // a second Resume doesn't begin again
        watch.stop();
        let played = watch.total();
        assert!(played >= Duration::from_millis(30));
        nap();
        watch.stop();
        assert_eq!(watch.total(), played);
        watch.start();
        nap();
        assert!(watch.total() > played);
    }

    enum Ctl {
        Pause,
        Resume,
        Seek(Duration),
        Speed(f32),
        /// Switch to FFmpeg audio stream `stream` (task #99), completing `seq`.
        SetTrack {
            stream: usize,
            /// Where the picture is, for a track that has already ended.
            at: Duration,
            seq: u64,
        },
        Stop,
    }

    impl VideoAudio {
        fn new_shared(gain: f32) -> Arc<Shared> {
            Arc::new(Shared {
                heard: Mutex::new((Duration::ZERO, Instant::now())),
                opening: AtomicBool::new(true),
                paused: AtomicBool::new(true),
                played: Mutex::default(),
                gain: AtomicU32::new(gain.to_bits()),
                speed: AtomicU32::new(1f32.to_bits()),
                changing: AtomicBool::new(false),
                ended: AtomicBool::new(false),
                failed: AtomicBool::new(false),
                absent: AtomicBool::new(false),
                duration_nanos: AtomicU64::new(0),
                ended_early: AtomicBool::new(false),
                active_track: AtomicI64::new(-1),
                switch_done: AtomicU64::new(0),
                switch_ok: AtomicBool::new(false),
            })
        }

        /// A track (task #179), on the restricted input only, paused and prerolled at `start`.
        /// Unlike a film's sound nothing is skipped to catch up (there's no picture to join),
        /// the end is reported once the last sample has played, and no sound server is
        /// `Absent`, not a broken file.
        pub fn open_track(
            input: &blaze_decode::AudioInput,
            session_id: VideoSessionId,
            gain: f32,
            start: Duration,
        ) -> Option<VideoAudio> {
            let shared = Self::new_shared(gain);
            let (ctl_tx, ctl_rx) = std::sync::mpsc::channel();
            let feeder = std::thread::spawn({
                let shared = shared.clone();
                let input = input.clone();
                move || {
                    let mut decoder = match SoundDecoder::open_audio(&input, u16::MAX) {
                        Ok(d) if d.rate() > 0 && d.channels() > 0 => d,
                        Ok(_) | Err(_) => {
                            eprintln!("track: can't open {}", input.display_name());
                            shared.failed.store(true, Ordering::Relaxed);
                            return;
                        }
                    };
                    if let Some(len) = decoder.facts().and_then(|f| f.duration) {
                        shared
                            .duration_nanos
                            .store(len.as_nanos() as u64, Ordering::Relaxed);
                    }
                    let Some(mut sink) = open_sink(&decoder) else {
                        eprintln!("track: no sound server to play it on");
                        shared.absent.store(true, Ordering::Relaxed);
                        return;
                    };
                    let mut anchor = None;
                    if !start.is_zero() {
                        let landed = match decoder.seek(start) {
                            Ok(_) => land(start, &mut decoder, &mut sink, &shared),
                            Err(_) => None,
                        };
                        match landed {
                            Some(landing) => anchor = Some(shared.landed(landing)),
                            None => {
                                shared.failed.store(true, Ordering::Relaxed);
                                return;
                            }
                        }
                    }
                    shared.opening.store(false, Ordering::Release);
                    feeder_loop(decoder, sink, None, anchor, shared, ctl_rx)
                }
            });
            Some(VideoAudio {
                session_id,
                ctl: ctl_tx,
                shared,
                feeder: Some(feeder),
                switch_seq: AtomicU64::new(0),
            })
        }

        /// A track's length, once the feeder has opened it (task #179).
        pub fn duration(&self) -> Option<Duration> {
            let n = self.shared.duration_nanos.load(Ordering::Relaxed);
            (n > 0).then(|| Duration::from_nanos(n))
        }

        /// The track ended before its end: the rest can't be shown (task #179).
        pub fn ended_early(&self) -> bool {
            self.shared.ended_early.load(Ordering::Relaxed)
        }

        /// Open the sound, **paused** (the core's `ResumeVideoAudio` starts it with the video
        /// preroll). The feeder opens the file, because that can take seconds on a slow share
        /// and this is the event loop. Without a track, a decoder or a sound server the clock
        /// reports `Failed`, and the session plays silently.
        pub fn open(
            input: &VideoInput,
            session_id: VideoSessionId,
            gain: f32,
            night_mode: bool,
            initial_track: Option<&blaze_decode::TrackLocator>,
        ) -> Option<VideoAudio> {
            let selected = match initial_track {
                Some(blaze_decode::TrackLocator::FfStream(index)) => Some(*index),
                _ => None,
            };
            let shared = Self::new_shared(gain);
            let (ctl_tx, ctl_rx) = std::sync::mpsc::channel();
            let feeder = std::thread::spawn({
                let shared = shared.clone();
                let input = input.clone();
                move || {
                    let opened = SoundDecoder::open_movie(&input, u16::MAX, selected, night_mode)
                        .ok()
                        .filter(|d| d.rate() > 0 && d.channels() > 0)
                        .and_then(|d| open_sink(&d).map(|sink| (d, sink)));
                    match opened {
                        Some((decoder, sink)) => {
                            let track = decoder.stream_index() as i64;
                            shared.active_track.store(track, Ordering::Relaxed);
                            shared.opening.store(false, Ordering::Release);
                            feeder_loop(decoder, sink, Some(input), None, shared, ctl_rx)
                        }
                        None => {
                            eprintln!("video audio: no sound to play, or nowhere to play it");
                            shared.failed.store(true, Ordering::Relaxed);
                        }
                    }
                }
            });
            Some(VideoAudio {
                session_id,
                ctl: ctl_tx,
                shared,
                feeder: Some(feeder),
                switch_seq: AtomicU64::new(0),
            })
        }

        pub fn pause(&self) {
            self.shared.paused.store(true, Ordering::Relaxed);
            self.shared.played.lock().unwrap().stop();
            let _ = self.ctl.send(Ctl::Pause);
        }
        pub fn resume(&self) {
            self.shared.heard.lock().unwrap().1 = Instant::now();
            self.shared.paused.store(false, Ordering::Relaxed);
            self.shared.played.lock().unwrap().start();
            let _ = self.ctl.send(Ctl::Resume);
        }
        /// Mute = the feeder zeroes samples; the stream (and clock) keeps running.
        pub fn set_gain(&self, gain: f32) {
            self.shared.gain.store(gain.to_bits(), Ordering::Relaxed);
        }
        pub fn seek(&self, position: Duration) {
            let _ = self.ctl.send(Ctl::Seek(position));
        }
        /// Play faster or slower, from what is heard when the feeder gets to it.
        pub fn set_speed(&self, speed: f32) {
            self.shared.changing.store(true, Ordering::Release);
            let _ = self.ctl.send(Ctl::Speed(speed));
        }

        /// Switch to **FFmpeg audio stream** `ff` (task #99) — the
        /// `TrackLocator::FfStream` currency, straight from
        /// `AppCore::audio_row_ff_stream` (this backend is FFmpeg end-to-end).
        /// `_mf` exists for signature parity with the Windows engine, which
        /// speaks two currencies; there is no MF here. Poll the returned sequence
        /// with [`Self::switch_result`]; a refused switch leaves the current
        /// track playing. `at` is where the picture is: it goes on after a short track ends,
        /// and the new one has to join it there.
        pub fn set_track(&self, ff: i64, _mf: i64, at: Duration) -> u64 {
            let seq = self.switch_seq.fetch_add(1, Ordering::Relaxed) + 1;
            let _ = self.ctl.send(Ctl::SetTrack {
                stream: ff.max(0) as usize,
                at,
                seq,
            });
            seq
        }

        /// The outcome of switch `seq` (`None` = still in flight). A failed backend
        /// answers `false` rather than pending forever — the session treats `Failed`
        /// as terminal, so there is nothing a switch could recover.
        pub fn switch_result(&self, seq: u64) -> Option<bool> {
            if self.shared.switch_done.load(Ordering::Acquire) >= seq {
                return Some(self.shared.switch_ok.load(Ordering::Acquire));
            }
            self.shared.failed.load(Ordering::Relaxed).then_some(false)
        }

        /// The FFmpeg stream index actually decoding (`-1` = unknown) — reported to
        /// the core via `audio_row_for_ff_stream` so the picker ticks what is really
        /// playing.
        pub fn active_ff_stream(&self) -> i64 {
            self.shared.active_track.load(Ordering::Acquire)
        }

        /// This backend never decodes via Media Foundation.
        pub fn active_mf_stream(&self) -> i64 {
            -1
        }

        /// One clock sample: the place last measured, carried forward while it plays,
        /// but never by more than one chunk.
        pub fn sample(&self) -> Option<AudioClockSample> {
            let s = &self.shared;
            let state = if s.absent.load(Ordering::Relaxed) {
                AudioClockState::Absent
            } else if s.failed.load(Ordering::Relaxed) {
                AudioClockState::Failed
            } else if s.opening.load(Ordering::Acquire) {
                AudioClockState::Opening
            } else if s.ended.load(Ordering::Relaxed) {
                AudioClockState::Ended
            } else if s.paused.load(Ordering::Relaxed) {
                AudioClockState::Paused
            } else {
                AudioClockState::Playing
            };
            let (mut position, measured) = *s.heard.lock().unwrap();
            let stuck = measured.elapsed() > STALLED || s.changing.load(Ordering::Acquire);
            let state = if state == AudioClockState::Playing && stuck {
                AudioClockState::Buffering
            } else {
                state
            };
            if state == AudioClockState::Playing {
                position += s.in_the_film(measured.elapsed().min(Duration::from_millis(50)));
            }
            Some(AudioClockSample {
                session_id: self.session_id,
                state,
                position,
                sampled_at_monotonic: Duration::ZERO, // delivered immediately
                output_latency: None,
            })
        }
    }

    impl Drop for VideoAudio {
        fn drop(&mut self) {
            let _ = self.ctl.send(Ctl::Stop);
            if let Some(f) = self.feeder.take() {
                // The feeder polls ctl every ~50 ms chunk.
                crate::pulse::finish_soon(f);
            }
        }
    }

    /// The feeder: pull ~50 ms PCM chunks, apply the volume and queue them (a full
    /// queue waits, which is the pacing), polling the control channel between chunks.
    /// `input` is held to reopen the decoder for another track (task #99); `None` for a song
    /// (task #179), which has one stream and no picture to catch up with. `start` is where
    /// counting starts, when the opener has already seeked there.
    fn feeder_loop(
        mut decoder: SoundDecoder,
        mut sink: Sink,
        input: Option<VideoInput>,
        start: Option<Duration>,
        shared: Arc<Shared>,
        ctl: Receiver<Ctl>,
    ) {
        // The place in the movie where the sink began counting.
        let mut anchor = start.unwrap_or_else(|| decoder.position());
        let mut paced = Paced::new(decoder.rate(), decoder.channels(), anchor);
        // Where the sound is, at the playback speed.
        let heard = |anchor: Duration, sink: &Sink| anchor + shared.in_the_film(sink.heard());
        loop {
            // 1. Control (block while paused/ended — no busy spin).
            let blocking = shared.paused.load(Ordering::Relaxed)
                || shared.ended.load(Ordering::Relaxed)
                || shared.failed.load(Ordering::Relaxed);
            let msg = if blocking {
                ctl.recv().map_err(|_| TryRecvError::Disconnected)
            } else {
                ctl.try_recv()
            };
            match msg {
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) | Ok(Ctl::Stop) => return,
                Ok(Ctl::Pause) => {
                    sink.pause();
                    shared.measured(heard(anchor, &sink));
                    continue;
                }
                Ok(Ctl::Resume) => {
                    if !sink.resume(shared.muted()) {
                        shared.failed.store(true, Ordering::Relaxed);
                    }
                    continue;
                }
                Ok(Ctl::Seek(target)) => {
                    sink.restart();
                    if decoder.seek(target).is_err() {
                        shared.failed.store(true, Ordering::Relaxed);
                        continue;
                    }
                    let landed = land(target, &mut decoder, &mut sink, &shared);
                    shared.failed.store(landed.is_none(), Ordering::Relaxed);
                    if let Some(landing) = landed {
                        anchor = shared.landed(landing);
                        paced.restart(decoder.rate(), decoder.channels(), anchor);
                    }
                    continue;
                }
                Ok(Ctl::Speed(speed)) => {
                    let place = heard(anchor, &sink);
                    let kept = paced.set_speed(speed, place);
                    shared.speed.store(speed.to_bits(), Ordering::Relaxed);
                    shared.changing.store(false, Ordering::Release);
                    if shared.ended.load(Ordering::Relaxed) {
                        // It has all been heard.
                        anchor = place;
                        sink.restart();
                        continue;
                    }
                    sink.restart();
                    if let Some(at) = kept {
                        anchor = at;
                        shared.measured(at);
                        continue;
                    }
                    let landed = match decoder.seek(place) {
                        Ok(_) => land(place, &mut decoder, &mut sink, &shared),
                        Err(_) => None,
                    };
                    shared.failed.store(landed.is_none(), Ordering::Relaxed);
                    if let Some(landing) = landed {
                        anchor = shared.landed(landing);
                        paced.restart(decoder.rate(), decoder.channels(), anchor);
                    }
                    continue;
                }
                Ok(Ctl::SetTrack { seq, .. }) if input.is_none() => {
                    // A song has one stream to play.
                    shared.switch_ok.store(false, Ordering::Release);
                    shared.switch_done.store(seq, Ordering::Release);
                    continue;
                }
                Ok(Ctl::SetTrack { stream, at, seq }) => {
                    let Some(input) = input.as_ref() else {
                        continue;
                    };
                    // Build the ENTIRE new pipeline — decoder, seek, sink — before touching
                    // the old one, so a failed switch costs the choice, never the sound. Note
                    // `open_movie` with a stale/non-audio index falls back to the policy and
                    // still succeeds; `active_track` below reports what actually plays.
                    let from = if shared.ended.load(Ordering::Relaxed) {
                        at
                    } else {
                        heard(anchor, &sink)
                    };
                    let played = || shared.played.lock().unwrap().total();
                    let asked = played();
                    let night = decoder.night_mode();
                    let next = SoundDecoder::open_movie(input, u16::MAX, Some(stream), night)
                        .ok()
                        .and_then(|d| open_sink(&d).map(|sink| (d, sink)))
                        // Its first sound has to come out too. The picture went on while it
                        // opened, unless it was paused, so it joins further on.
                        .and_then(|(mut d, mut s)| {
                            let picture = || from + shared.in_the_film(played() - asked);
                            let mut tries = 0;
                            // Getting there takes time too, on a slow share.
                            loop {
                                let target = picture();
                                d.seek(target).ok()?;
                                let landing = land(target, &mut d, &mut s, &shared)?;
                                let late = picture() - target;
                                if late <= Duration::from_millis(100) || tries == 3 {
                                    return Some((d, s, landing));
                                }
                                tries += 1;
                                s.restart();
                            }
                        });
                    let ok = next.is_some();
                    if let Some((d, s, landing)) = next {
                        (decoder, sink) = (d, s);
                        anchor = shared.landed(landing);
                        paced.restart(decoder.rate(), decoder.channels(), anchor);
                        shared.failed.store(false, Ordering::Relaxed);
                        shared
                            .active_track
                            .store(decoder.stream_index() as i64, Ordering::Relaxed);
                    } else {
                        eprintln!("video audio: track switch failed, keeping the current track");
                    }
                    shared.switch_ok.store(ok, Ordering::Release);
                    shared.switch_done.store(seq, Ordering::Release);
                    continue;
                }
            }

            // 2. One chunk of audio.
            let (started, place) = (Instant::now(), heard(anchor, &sink));
            match paced.read(CHUNK_FRAMES, |frames| decoder.read(frames)) {
                Ok(chunk) if chunk.is_empty() => {
                    shared
                        .ended_early
                        .store(decoder.ended_early(), Ordering::Relaxed);
                    sink.finish();
                    shared.measured(heard(anchor, &sink));
                    shared.ended.store(true, Ordering::Relaxed);
                }
                Ok(chunk) => {
                    if !sink.write(&shared.at_volume(chunk)) {
                        shared.failed.store(true, Ordering::Relaxed);
                    }
                    // The disk or the sound server took too long, and the picture went on
                    // meanwhile: join it where it is now. Getting there can be slow as well.
                    let picture = || place + shared.in_the_film(started.elapsed());
                    let behind = |at: Duration| picture().saturating_sub(at);
                    let mut at = heard(anchor, &sink);
                    let mut tries = 0;
                    // A song has no picture to join: it plays on from where it is.
                    while input.is_some()
                        && started.elapsed() > STALLED
                        && behind(at) > Duration::from_millis(100)
                        && tries < 3
                        && !shared.paused.load(Ordering::Relaxed)
                    {
                        tries += 1;
                        at = picture();
                        sink.restart();
                        let landed = match decoder.seek(at) {
                            Ok(_) => land(at, &mut decoder, &mut sink, &shared),
                            Err(_) => None,
                        };
                        let Some(landing) = landed else {
                            shared.failed.store(true, Ordering::Relaxed);
                            break;
                        };
                        anchor = shared.landed(landing);
                        paced.restart(decoder.rate(), decoder.channels(), anchor);
                    }
                    shared.measured(heard(anchor, &sink));
                }
                Err(e) => {
                    eprintln!("video audio decode failed: {e}");
                    shared.failed.store(true, Ordering::Relaxed);
                }
            }
        }
    }

    fn open_sink(decoder: &SoundDecoder) -> Option<Sink> {
        Sink::open(decoder.rate(), decoder.channels(), decoder.layout_mask())
    }

    /// Where the sound came down after a seek, and whether that is past its end.
    struct Landing {
        at: Duration,
        ended: bool,
    }

    /// Find out where the decoder came down after a seek, and keep the frame it had to read for
    /// that. Past the end of the sound there's nothing to read: it has ended, at the place asked
    /// for. Nobody hears of it until [`Shared::landed`].
    fn land(
        target: Duration,
        decoder: &mut SoundDecoder,
        sink: &mut Sink,
        shared: &Shared,
    ) -> Option<Landing> {
        let first = decoder.read(1).ok()?;
        let ended = first.is_empty();
        if !ended && !sink.write(&shared.at_volume(first)) {
            return None;
        }
        if shared.paused.load(Ordering::Relaxed) {
            sink.pause();
        }
        let at = if ended { target } else { decoder.position() };
        Some(Landing { at, ended })
    }

    impl Shared {
        /// The clock goes by this landing from here on. Returns where counting starts.
        fn landed(&self, landing: Landing) -> Duration {
            self.measured(landing.at);
            self.ended.store(landing.ended, Ordering::Relaxed);
            landing.at
        }

        fn measured(&self, heard: Duration) {
            *self.heard.lock().unwrap() = (heard, Instant::now());
        }

        /// How far the film goes in `time` of listening.
        fn in_the_film(&self, time: Duration) -> Duration {
            let speed = f32::from_bits(self.speed.load(Ordering::Relaxed));
            if speed == 1.0 {
                return time;
            }
            time.mul_f32(speed)
        }

        fn muted(&self) -> bool {
            f32::from_bits(self.gain.load(Ordering::Relaxed)) == 0.0
        }

        /// Muted is zeros: the clock advances either way.
        fn at_volume(&self, mut chunk: Vec<f32>) -> Vec<f32> {
            let gain = f32::from_bits(self.gain.load(Ordering::Relaxed));
            for sample in &mut chunk {
                *sample = super::scaled_sample(*sample, gain);
            }
            chunk
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;

    /// The Windows video-audio backend: an MF Source Reader → WASAPI render engine
    /// (`crate::wasapi_audio`). It replaced the WinRT `MediaPlayer`, which opens but
    /// won't *play* legacy MJPEG-in-AVI camera clips (clock frozen at 0 → silent);
    /// the Source Reader decodes their audio like it already decodes their video, so
    /// audio and video share one permissive MF layer. This is a thin front — all the
    /// WASAPI/MF work runs on the engine's own thread. Dropped on stop, which
    /// disconnects the command channel and tears the engine down.
    pub struct VideoAudio(crate::wasapi_audio::WasapiAudio);

    impl VideoAudio {
        /// Open the container's audio **paused** (the engine prerolls, then the
        /// core's `ResumeVideoAudio` starts it with the video). A path opens by
        /// URL; an archive entry's in-RAM bytes through the same `Arc`-shared
        /// buffer the video producer reads (RAM-only, one resident copy).
        pub fn open(
            input: &VideoInput,
            session_id: VideoSessionId,
            gain: f32,
            night_mode: bool,
            initial_track: Option<&blaze_decode::TrackLocator>,
        ) -> Option<VideoAudio> {
            crate::wasapi_audio::WasapiAudio::open(
                input,
                session_id,
                gain,
                night_mode,
                initial_track,
            )
            .map(VideoAudio)
        }

        /// A track (task #179), on the restricted input only, paused and prerolled. `None`
        /// in a build without FFmpeg, which lists no audio files anyway.
        pub fn open_track(
            input: &blaze_decode::AudioInput,
            session_id: VideoSessionId,
            gain: f32,
            start: std::time::Duration,
        ) -> Option<VideoAudio> {
            #[cfg(feature = "ffprobe")]
            {
                crate::wasapi_audio::WasapiAudio::open_track(input, session_id, gain, start)
                    .map(VideoAudio)
            }
            #[cfg(not(feature = "ffprobe"))]
            {
                let _ = (input, session_id, gain, start);
                None
            }
        }

        /// A track's length, once the engine has opened it (task #179).
        pub fn duration(&self) -> Option<std::time::Duration> {
            self.0.duration()
        }

        /// The track ended before its end: the rest can't be shown (task #179).
        pub fn ended_early(&self) -> bool {
            self.0.ended_early()
        }

        /// Pause (session paused / rebuffering) — keeps the position.
        pub fn pause(&self) {
            self.0.pause();
        }

        /// Start/resume (session entered `Playing`).
        pub fn resume(&self) {
            self.0.resume();
        }

        /// Mute in place — rendering (and the clock) keeps running, so A/V sync is
        /// mute-independent.
        pub fn set_gain(&self, gain: f32) {
            self.0.set_gain(gain);
        }

        /// Seek to `position` (task #79 phase 6). The session treats the next
        /// near-target sample as the ack, so no completion event is needed here.
        pub fn seek(&self, position: std::time::Duration) {
            self.0.seek(position);
        }

        /// Play faster or slower from here on (task #201).
        pub fn set_speed(&self, speed: f32) {
            self.0.set_speed(speed);
        }

        /// One audio clock sample: the engine's state + position right now. The
        /// core routes it to the active session (stale session ids are dropped
        /// there).
        pub fn sample(&self) -> Option<AudioClockSample> {
            self.0.sample()
        }

        /// Switch to the audio stream a picker row named — `ff` (FFmpeg index) and
        /// `mf` (MF reader stream) are its two possible currencies, `-1` = not
        /// located in that one (task #99). The engine serves whichever its decoders
        /// can, FFmpeg first. Poll the returned sequence with
        /// [`Self::switch_result`]; a refused switch leaves the current track
        /// playing. The Linux engine needs `_at`, where the picture is.
        pub fn set_track(&self, ff: i64, mf: i64, _at: std::time::Duration) -> u64 {
            self.0.set_track(ff, mf)
        }

        /// The outcome of switch `seq` (`None` = still in flight).
        pub fn switch_result(&self, seq: u64) -> Option<bool> {
            self.0.switch_result(seq)
        }

        /// The FFmpeg stream index actually decoding (`-1` = the active decoder
        /// isn't FFmpeg) — the picker's tick resolves through
        /// `audio_row_for_ff_stream`.
        pub fn active_ff_stream(&self) -> i64 {
            self.0.active_ff_stream()
        }

        /// The MF reader stream index actually decoding (`-1` = the active decoder
        /// isn't MF) — resolved through `audio_row_for_mf_stream`.
        pub fn active_mf_stream(&self) -> i64 {
            self.0.active_mf_stream()
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use blaze_app_core::video::AudioClockState;

    /// The archive audio path: the WASAPI backend over the tone fixture's **in-RAM
    /// bytes** must construct (the MF Source Reader opens the byte stream, the
    /// engine inits) and leave `Opening` within a bounded time — no path, no disk,
    /// no hang. It settles at `Paused` (ready) on a machine with an audio endpoint,
    /// or `Failed` on a headless one (both valid; the session degrades to silent on
    /// `Failed`). The point is the byte-stream plumbing never stalls or panics.
    #[test]
    fn video_audio_opens_from_in_ram_bytes() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/color_with_tone.mp4");
        let data = std::sync::Arc::new(std::fs::read(fixture).expect("fixture bytes"));
        let input = VideoInput::Bytes {
            data,
            name: "sub/clip.mp4".into(),
        };
        // Muted: the test must not make noise; the clock runs regardless.
        let audio =
            VideoAudio::open(&input, VideoSessionId(9), 0.0, false, None).expect("engine spawns");
        let t0 = std::time::Instant::now();
        loop {
            if let Some(s) = audio.sample() {
                if s.state != AudioClockState::Opening {
                    assert!(
                        matches!(s.state, AudioClockState::Paused | AudioClockState::Failed),
                        "byte-stream audio must settle Paused (ready) or Failed, got {:?}",
                        s.state
                    );
                    break;
                }
            }
            assert!(
                t0.elapsed() < std::time::Duration::from_secs(10),
                "the in-RAM stream source must finish opening"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Audio track switching end to end (task #99): open the multitrack fixture
    /// **muted**, switch to its second MF audio stream, and require a *confirmed*
    /// outcome — then ask for a stream that doesn't exist and require a confirmed
    /// refusal with the previous track still active. Skips gracefully on a host with
    /// no audio endpoint (the engine reports `Failed`; RDP/headless).
    #[test]
    fn video_audio_switches_tracks_and_refuses_bogus_streams() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/multitrack.mp4");
        let input = VideoInput::Path(fixture);
        let audio =
            VideoAudio::open(&input, VideoSessionId(3), 0.0, false, None).expect("engine spawns");
        let t0 = std::time::Instant::now();
        loop {
            match audio.sample().map(|s| s.state) {
                Some(AudioClockState::Paused) => break,
                Some(AudioClockState::Failed) => {
                    eprintln!("no audio endpoint on this host — skipping the switch test");
                    return;
                }
                _ => {}
            }
            assert!(
                t0.elapsed() < std::time::Duration::from_secs(10),
                "never became ready"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        // The engine reports its playing stream in ONE of the two currencies,
        // whichever decoder opened (FFmpeg under `ffprobe`, MF otherwise).
        assert!(
            audio.active_ff_stream() >= 0 || audio.active_mf_stream() >= 0,
            "the default open reports its stream"
        );
        // A specific track addressed in the MF currency (computable in every build
        // config): MF's audio ordinal 0 is the fixture's `fra` track.
        let s0 = blaze_decode::MfAudioDecoder::open_track(&input, 48_000, Some(0))
            .expect("ordinal 0 opens")
            .reader_stream()
            .expect("ordinal 0 resolves") as i64;

        let wait = |seq: u64| {
            let t0 = std::time::Instant::now();
            loop {
                if let Some(ok) = audio.switch_result(seq) {
                    return ok;
                }
                assert!(
                    t0.elapsed() < std::time::Duration::from_secs(10),
                    "a switch must complete"
                );
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        };

        assert!(
            wait(audio.set_track(-1, s0, std::time::Duration::ZERO)),
            "switching to a real AAC stream must be confirmed"
        );
        assert_eq!(
            audio.active_mf_stream(),
            s0,
            "the engine reports the new stream (MF currency — the ask carried no other)"
        );

        assert!(
            !wait(audio.set_track(-1, 99, std::time::Duration::ZERO)),
            "a stream the file hasn't got must be refused, not half-taken"
        );
        assert_eq!(
            audio.active_mf_stream(),
            s0,
            "a refused switch leaves the previous track active"
        );
    }

    /// Opt-in real-playback check (needs an audio endpoint + makes sound):
    /// resume the tone fixture and confirm the clock actually advances — the whole
    /// decode → WASAPI render → clock loop end to end.
    /// `PB_AUDIO_PLAY_TEST=1 cargo test -p blaze-app video_audio_clock_advances -- --nocapture`
    #[test]
    fn video_audio_clock_advances_on_resume() {
        if std::env::var("PB_AUDIO_PLAY_TEST").is_err() {
            eprintln!("PB_AUDIO_PLAY_TEST not set — skipping (needs an audio device)");
            return;
        }
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/color_with_tone.mp4");
        let input = VideoInput::Path(fixture);
        let audio = VideoAudio::open(&input, VideoSessionId(1), 0.0, false, None).expect("engine");
        // Wait until it's ready (Paused), then resume. Skip if the engine reports
        // Failed — this host has no default render endpoint (headless / RDP), so
        // there is nothing to play; that's the environment, not a code fault.
        let t0 = std::time::Instant::now();
        loop {
            match audio.sample().map(|s| s.state) {
                Some(AudioClockState::Paused) => break,
                Some(AudioClockState::Failed) => {
                    eprintln!("no audio endpoint on this host — skipping playback assertion");
                    return;
                }
                _ => {}
            }
            assert!(
                t0.elapsed() < std::time::Duration::from_secs(5),
                "never became ready"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        audio.resume();
        std::thread::sleep(std::time::Duration::from_millis(600));
        let s = audio.sample().expect("sample");
        assert_eq!(s.state, AudioClockState::Playing, "resumed → Playing");
        assert!(
            s.position >= std::time::Duration::from_millis(200),
            "the clock must advance during playback, got {:?}",
            s.position
        );
    }
}

#[cfg(test)]
#[test]
fn gain_scales_both_polarities_and_mute_always_writes_silence() {
    assert_eq!(scaled_sample(-0.8, 0.25), -0.2);
    assert_eq!(scaled_sample(0.75, 1.0), 0.75);
    assert_eq!(scaled_sample(f32::NAN, 0.0), 0.0);
}

#[cfg(any(test, windows, feature = "ffvideo"))]
#[inline]
pub(super) fn scaled_sample(sample: f32, gain: f32) -> f32 {
    if gain == 0.0 {
        0.0
    } else {
        sample * gain
    }
}
