//! **A playing track** (task #179, audio plan §8.1): `P` on an audio item starts an
//! [`AudioSession`](crate::audio_session::AudioSession), and the session's commands become the
//! shell's audio effects.
//!
//! The track opens with `StartAudio`; pause, resume, seek, mute and stop are the effects films
//! use, with the same session id, and the engine's clock samples come back through
//! [`video_audio_clock`](AppCore::video_audio_clock), which routes a sample for this session
//! here. A track never touches the video session, the decode pool or the animation machinery.

use super::*;
use std::sync::mpsc::{Receiver, TryRecvError};

use crate::audio_session::{AudioSession, Command, Intent, Report, State};
use crate::song_file::SongFile;
use crate::video::{AudioClockSample, AudioClockState, VideoSessionId};

/// Left and Right step a track as they step a film: ±2 s, Shift ±10 s.
const STEP: Duration = Duration::from_secs(2);
const SHIFT_STEP: Duration = Duration::from_secs(10);
/// From this length on, a recording goes on where it was left, like a film. A song starts over.
const LONG: Duration = Duration::from_secs(10 * 60);
/// How long a report of the player's place can be carried on from.
const FRESH: Duration = Duration::from_millis(400);

/// `PB_AUDIO_TRACE=1`: one line per state change and key, beside the engine's own lines.
fn trace(msg: impl FnOnce() -> String) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var("PB_AUDIO_TRACE").is_ok_and(|v| v != "0")) {
        eprintln!("[blaze-audio core] {}", msg());
    }
}

/// The track being played.
#[derive(Debug)]
pub struct ActiveAudio {
    pub item: usize,
    /// `None` while it's unpacked from its archive.
    input: Option<blaze_decode::AudioInput>,
    unpacking: Option<Receiver<Option<blaze_decode::AudioInput>>>,
    pub session: AudioSession,
    /// The session's clock epoch: `now` is passed to it as the time since this.
    epoch: Instant,
    /// Where the bar's knob is while it's dragged. The track plays on until it's let go: a new start
    /// for every move would only make noise.
    knob: Option<Duration>,
    /// It's dragged on the waveform, not on the bar.
    pub(super) holds_waveform: bool,
    /// What a tracker module's channels play (task #294).
    pub(super) notes: crate::module_notes::Notes,
    /// What a karaoke song shows (task #418).
    pub(super) karaoke: crate::karaoke::Karaoke,
    /// When the picture below it was put up, as that covers it.
    pub(super) karaoke_over: Option<Instant>,
    /// What the player said last, for what moves with the music.
    heard: Option<Heard>,
    /// Whether it was said that it ended early.
    told_early: bool,
    /// The player itself says that it's paused, so nothing moves.
    rests: bool,
    /// Not a podcast or an audiobook, so it has a speed of its own (task #201).
    pub(super) is_song: bool,
    /// Only shown, paused where it was left (see `parked.rs`). There's no player for it yet.
    pub(super) parked: bool,
}

/// A place that the player reported.
#[derive(Clone, Copy, Debug)]
struct Heard {
    place: Duration,
    at: Instant,
    /// How fast it goes from there. 0 while it's paused or waits for the file.
    speed: f32,
    /// The session's, which is another one after a jump.
    generation: u64,
}

impl ActiveAudio {
    /// How often to look at the clock: for every half point of the waveform, but not all the time.
    fn step(&self, speed: f32) -> Duration {
        let (least, most) = (Duration::from_millis(16), Duration::from_millis(250));
        let length = self.session.duration();
        length.map_or(most, |d| (d / 1280).div_f32(speed).clamp(least, most))
    }

    /// Where it is right now. The player only says so a few times a second, which is too coarse for
    /// what moves with the music.
    pub(super) fn place_now(&self, now: Instant) -> Duration {
        let valid = |h: &Heard| self.knob.is_none() && h.generation == self.session.generation();
        let Some(heard) = self.heard.filter(valid) else {
            return self.position();
        };
        let since = now.saturating_duration_since(heard.at).min(FRESH);
        heard.place + since.mul_f32(heard.speed)
    }

    /// How many seconds of it go by in a second. 0 while it stands still or its knob is dragged.
    pub(super) fn pace(&self) -> f32 {
        let valid = |h: &Heard| self.knob.is_none() && h.generation == self.session.generation();
        let heard = self.heard.filter(valid).map_or(0.0, |h| h.speed);
        if self.session.is_playing() && !self.rests {
            heard
        } else {
            0.0
        }
    }

    /// Whether it should be moving, but isn't as far as is known. The player will say so any moment.
    fn is_starting(&self) -> bool {
        let stands = self.heard.is_none_or(|h| h.speed == 0.0);
        stands && self.session.intent() == Intent::Play
    }

    /// The player says that it's at `place`, and goes on from there at `speed`.
    fn hear(&mut self, place: Duration, speed: f32, now: Instant) {
        /// Its reports waver by a little. Notes shouldn't go back for that, nor move at all for it while
        /// it's paused.
        const WAVERS: Duration = Duration::from_millis(60);
        let generation = self.session.generation();
        let before = self.heard.filter(|h| h.generation == generation);
        let before = before.map(|_| self.place_now(now));
        let near = before.filter(|b| b.abs_diff(place) < WAVERS);
        let place = match near {
            Some(before) if speed == 0.0 => before,
            Some(before) => before.max(place),
            None => place,
        };
        self.heard = Some(Heard {
            place,
            at: now,
            speed,
            generation,
        });
    }

    /// What the bar shows.
    pub(super) fn position(&self) -> Duration {
        let position = self.knob.unwrap_or(self.session.position());
        self.session
            .duration()
            .map_or(position, |d| position.min(d))
    }
}

/// See [`AppCore::audio_bar`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioBar {
    pub session: VideoSessionId,
    pub position: Duration,
    pub length: Option<Duration>,
    /// Pressing the button pauses.
    pub shows_pause: bool,
}

impl AppCore {
    fn audio_now(&self) -> Option<Duration> {
        self.audio_play
            .as_ref()
            .map(|a| self.now.saturating_duration_since(a.epoch))
    }

    /// The track of the displayed item, if one is open.
    pub(super) fn audio_here(&self) -> Option<&ActiveAudio> {
        self.audio_play
            .as_ref()
            .filter(|a| Some(a.item) == self.displayed_item && a.session.state() != &State::Stopped)
    }

    /// `P` or Space on an audio item: play or pause it, replay it after its end, retry it after a
    /// failure, or start it.
    pub(crate) fn audio_play_pause(&mut self, item: usize) {
        if self.is_karaoke(item) {
            self.arm_video_line_flash(); // its controls don't stay, as they'd cover the words
        }
        let Some(now) = self.audio_now() else {
            return self.start_audio(item);
        };
        let a = self
            .audio_play
            .as_mut()
            .expect("audio_now said there is one");
        trace(|| format!("P on {item}: track {} {:?}", a.item, a.session.state()));
        if a.item != item {
            return self.start_audio(item);
        }
        if a.parked {
            let at = a.session.position();
            return self.start_audio_at(item, at);
        }
        match a.session.state() {
            // It couldn't be read from its archive. Perhaps it can now.
            State::Failed(_) if a.input.is_none() => {
                let at = a.session.position();
                return self.start_audio_at(item, at);
            }
            State::Ended | State::Failed(_) => a.session.replay(now),
            State::Stopped => return self.start_audio(item),
            _ => {
                // Paused, it stops right here, before the player says so.
                if a.heard.is_some() {
                    a.hear(a.place_now(self.now), 0.0, self.now);
                }
                a.session.toggle(now);
                self.arm_video_line_flash(); // as for a video
            }
        }
        self.flush_audio();
        self.draw();
    }

    pub(super) fn start_audio(&mut self, item: usize) {
        let left = self.place_of(item);
        self.start_audio_at(item, left.unwrap_or_default());
    }

    /// Remember where a long recording, a podcast or an audiobook is left, for as long as films' places
    /// are kept: in RAM, until Blaze quits.
    fn keep_audio_place(&mut self) {
        let Some(a) = self.audio_play.as_ref() else {
            return;
        };
        let (item, place) = (a.item, a.session.position());
        let parked = a.parked;
        match a.session.state() {
            State::Opening if !parked => return, // it hasn't got anywhere, so what was kept stays
            State::Ended => {
                self.forget_place(item);
                return;
            }
            _ => {}
        }
        let Some(length) = a.session.duration() else {
            return;
        };
        // Its tags may have been read only after it started.
        let song = a.is_song && self.is_song(item);
        if parked {
            // It may have been moved in the bar.
            if !place.is_zero() && (!song || length >= LONG) {
                self.keep_place(item, place);
            }
        } else if !song || length >= LONG {
            // Past its end, the length was a guess.
            let length = if place > length {
                Duration::MAX
            } else {
                length
            };
            self.note_video_position(item, place, length);
        }
    }

    /// A podcast, an audiobook or something long, which is more likely to be speech than a song is.
    pub(super) fn is_recording(&self, item: usize) -> bool {
        let playing = self.audio_play.as_ref().filter(|a| a.item == item);
        let long = playing.and_then(|a| a.session.duration());
        let here = self.displayed_item == Some(item);
        let long = long.or_else(|| self.song_length().filter(|_| here));
        long.is_some_and(|l| l >= LONG) || !self.is_song(item)
    }

    pub(super) fn is_module(&self, item: usize) -> bool {
        crate::song_file::SongFile::new(self.source.as_ref(), item).is_module()
    }

    /// Go to a chapter, and start there if it doesn't play yet.
    pub(super) fn audio_go_to(&mut self, item: usize, to: Duration) {
        let now = self.audio_now().unwrap_or_default();
        if self.audio_bar().is_none() || self.audio_play.as_ref().is_some_and(|a| a.parked) {
            return self.start_audio_at(item, to);
        }
        if let Some(a) = self.audio_play.as_mut() {
            let place = a.session.position();
            a.knob = None;
            a.session.seek(to, now);
            self.left_place(place, to);
        }
        self.flush_audio();
        self.arm_video_line_flash();
        self.update_video_progress();
        self.draw();
    }

    fn start_audio_at(&mut self, item: usize, at: Duration) {
        // Someone may have chosen a speed for it before pressing Play.
        let waits = self.audio_play.as_ref();
        let chosen = waits.filter(|a| a.parked && a.item == item);
        let speed = chosen.map_or(1.0, |_| self.speeds.song);
        // Read again, a module's notes would be gone for a moment.
        let here = self.audio_play.as_mut().filter(|a| a.item == item);
        let read = here.map(|a| (std::mem::take(&mut a.notes), std::mem::take(&mut a.karaoke)));
        let (notes, karaoke) = read.unzip();
        self.stop_playback();
        self.speeds.song = speed;
        let on_disk = SongFile::new(self.source.as_ref(), item).path().is_some();
        let input = on_disk.then(|| SongFile::new(self.source.as_ref(), item).input().ok());
        let unpacking = (!on_disk).then(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            let source = self.source.clone();
            std::thread::spawn(move || {
                let _ = tx.send(SongFile::new(source.as_ref(), item).input().ok());
            });
            rx
        });
        self.video_seq += 1;
        let id = VideoSessionId(self.video_seq);
        let session = AudioSession::open(id, at, Intent::Play, Duration::ZERO);
        self.audio_play = Some(ActiveAudio {
            item,
            input: input.flatten(),
            unpacking,
            session,
            epoch: self.now,
            knob: None,
            holds_waveform: false,
            notes: notes.unwrap_or_else(|| self.open_module_notes(item)),
            karaoke: karaoke.unwrap_or_else(|| self.open_karaoke(item)),
            karaoke_over: None,
            heard: None,
            told_early: false,
            rests: false,
            is_song: self.is_song(item),
            parked: false,
        });
        if SongFile::new(self.source.as_ref(), item).is_graphics() {
            self.show_toast("This file has no sound, only the karaoke graphics");
        }
        self.anim_hint_shown_for = Some(item); // engaged: the play hint is done
        self.poster_probe = Some(item); // its chapters
        self.flush_audio();
        self.update_video_progress();
        self.draw();
    }

    /// Show the recording paused where it was left, without a player.
    pub(super) fn park_audio(&mut self, item: usize, at: Duration) {
        self.video_seq += 1;
        let id = VideoSessionId(self.video_seq);
        self.speeds.song = 1.0;
        let mut session = AudioSession::open(id, at, Intent::Pause, Duration::ZERO);
        session.set_duration(self.unplayed_length());
        self.audio_play = Some(ActiveAudio {
            item,
            input: None,
            unpacking: None,
            session,
            epoch: self.now,
            knob: None,
            holds_waveform: false,
            notes: self.open_module_notes(item),
            karaoke: self.open_karaoke(item),
            karaoke_over: None,
            heard: None,
            told_early: false,
            rests: false,
            is_song: self.is_song(item),
            parked: true,
        });
        self.update_video_progress();
        self.emit_panels_changed();
        self.draw();
    }

    /// Stop the track, if one plays: leaving the item, a new source, quitting.
    pub(super) fn stop_audio(&mut self) {
        self.keep_audio_place();
        if let Some(a) = self.audio_play.as_mut() {
            a.session.stop();
            self.flush_audio();
            self.audio_play = None;
            self.update_video_progress();
            self.emit_panels_changed(); // its bar is gone
        }
    }

    /// Turn the session's commands into the shell's effects.
    fn flush_audio(&mut self) {
        let muted = self.effective_mute();
        let gain = if muted { 0.0 } else { self.movie_gain() };
        let speed = self.playback_speed();
        let Some(a) = self.audio_play.as_mut() else {
            return;
        };
        let Some(input) = a.input.clone() else {
            return; // the commands wait, too
        };
        for c in a.session.take_commands() {
            let opens = matches!(c, Command::Open { .. });
            self.effects.push(match c {
                Command::Open { at, .. } => contract::CoreEffect::StartAudio {
                    session_id: a.session.id(),
                    input: input.clone(),
                    muted,
                    gain,
                    start: at,
                },
                Command::Start => contract::CoreEffect::ResumeVideoAudio,
                Command::Pause => contract::CoreEffect::PauseVideoAudio,
                Command::Seek { to, .. } => contract::CoreEffect::SeekVideoAudio { position: to },
                Command::Close => contract::CoreEffect::StopVideoAudio,
            });
            if opens && speed != 1.0 {
                self.effects
                    .push(contract::CoreEffect::SetPlaybackSpeed(speed));
            }
        }
    }

    /// A clock sample for the track's session, as the session's reports. `false`: not this
    /// session's, so the film path should have it.
    pub(super) fn audio_clock(&mut self, sample: AudioClockSample) -> bool {
        let Some(now) = self.audio_now() else {
            return false;
        };
        let speed = self.playback_speed();
        let a = self
            .audio_play
            .as_mut()
            .expect("audio_now said there is one");
        if sample.session_id != a.session.id() {
            return false;
        }
        // The engine hasn't heard of the last seek or start yet, so this is from before it.
        let old = |e: &contract::CoreEffect| {
            use contract::CoreEffect::*;
            matches!(e, StartAudio { .. } | SeekVideoAudio { .. })
        };
        let old = self.effects.iter().any(old);
        let id = sample.session_id;
        let there = a.session.lands(sample.position, speed, now);
        let landed = a.session.state() != &State::Seeking || there;
        let plays = a.session.intent() == Intent::Play;
        a.rests = sample.state == AudioClockState::Paused && !old && landed && !plays;
        match sample.state {
            _ if old || !landed => {}
            // From before the pause.
            AudioClockState::Playing if !plays => {}
            AudioClockState::Playing => {
                // It has been told to, but nothing is heard yet.
                let waits = a.is_starting() && sample.position == a.session.position();
                let speed = if waits {
                    0.0
                } else {
                    sample.speed.unwrap_or(speed)
                };
                a.hear(sample.position, speed, self.now);
            }
            AudioClockState::Paused | AudioClockState::Buffering => {
                a.hear(sample.position, 0.0, self.now);
            }
            _ => a.heard = None,
        }
        let item = a.item;
        let s = &mut a.session;
        let before = s.state().clone();
        match sample.state {
            AudioClockState::Opening => {}
            AudioClockState::Playing | AudioClockState::Paused => {
                match s.state() {
                    State::Opening => {
                        let generation = s.generation();
                        s.report(
                            id,
                            Report::Prerolled {
                                generation,
                                queued: true,
                                finished: false,
                            },
                            now,
                        );
                    }
                    State::Seeking => {
                        if there {
                            let generation = s.generation();
                            s.report(
                                id,
                                Report::SeekLanded {
                                    generation,
                                    queued: true,
                                },
                                now,
                            );
                        }
                    }
                    State::Buffering if sample.state == AudioClockState::Playing => {
                        s.report(id, Report::Refilled, now);
                    }
                    _ => {}
                }
                s.report(
                    id,
                    Report::Heard {
                        position: sample.position,
                    },
                    now,
                );
            }
            AudioClockState::Buffering => s.report(id, Report::Underrun, now),
            AudioClockState::Ended => {
                // Nothing is left to play from there on.
                let generation = s.generation();
                match s.state() {
                    _ if old => {}
                    State::Opening => s.report(
                        id,
                        Report::Prerolled {
                            generation,
                            queued: false,
                            finished: true,
                        },
                        now,
                    ),
                    State::Seeking if there => s.report(
                        id,
                        Report::SeekLanded {
                            generation,
                            queued: false,
                        },
                        now,
                    ),
                    _ => {}
                }
                s.report(
                    id,
                    Report::Heard {
                        position: sample.position,
                    },
                    now,
                );
                s.report(id, Report::DecoderFinished, now);
                s.report(id, Report::Drained, now);
            }
            // `Absent`: the file is fine, but there's nothing to hear it on.
            AudioClockState::Absent => s.report(id, Report::DeviceLost, now),
            AudioClockState::Failed => {
                let reason = "Can't play this file".into();
                s.report(id, Report::Error { reason }, now)
            }
        }
        let after = s.state().clone();
        self.flush_audio();
        if before != after {
            trace(|| {
                format!(
                    "{before:?} -> {after:?} on {:?} {:?}",
                    sample.state, sample.position
                )
            });
            if let State::Failed(why) = &after {
                self.say_why_it_wont_play(item, "Can't play this file", why);
                self.emit_panels_changed(); // its bar is gone
            }
            self.update_video_progress();
            self.draw();
        }
        // Played to its end: with Play Folder, the next one (task #179).
        let played = self
            .audio_play
            .as_ref()
            .is_some_and(|a| a.session.played_to_end());
        if before != after && played {
            self.play_next_track();
        }
        true
    }

    /// The engine read the track's length from its open.
    pub fn audio_track_duration(&mut self, session_id: u64, duration: Option<Duration>) {
        // Counting beats what the file says, unless it's only the rounding.
        let here = self.audio_here().is_some();
        let counted = self.counted_length().filter(|_| here);
        let duration = crate::track_details::shown_length(duration, counted);
        if let Some(a) = self.audio_play.as_mut() {
            if a.session.id().0 == session_id && a.session.duration() != duration {
                a.session.set_duration(duration);
                self.update_video_progress();
            }
        }
    }

    /// The engine has come to the track's end, but there was more that can't be played: an Ogg file
    /// made to fill the memory. Engines may repeat themselves.
    pub fn audio_track_ended_early(&mut self, session_id: u64) {
        let here = self.audio_play.as_mut();
        if let Some(a) = here.filter(|a| a.session.id().0 == session_id && !a.told_early) {
            a.told_early = true;
            self.show_toast("The rest of this track can't be played");
        }
    }

    /// The entry of an archive is in memory now.
    fn audio_unpacked(&mut self, now: Duration) {
        let Some(a) = self.audio_play.as_mut() else {
            return;
        };
        let Some(input) = a.unpacking.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(input) => Some(input),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        }) else {
            return;
        };
        (a.unpacking, a.input) = (None, input);
        if a.input.is_none() {
            let reason = "Can't read this file from the archive".to_string();
            let id = a.session.id();
            a.session.report(id, Report::Error { reason }, now);
        }
    }

    /// Per tick: stop a track whose item is no longer on screen, and run the session's timers.
    pub(crate) fn poll_audio(&mut self) {
        let Some(now) = self.audio_now() else {
            return;
        };
        let gone = self
            .audio_play
            .as_ref()
            .is_some_and(|a| self.target_item.is_some_and(|t| t != a.item));
        if gone {
            trace(|| format!("left the track for {:?}", self.target_item));
            return self.stop_audio();
        }
        let before = self.audio_play.as_ref().map(|a| a.session.state().clone());
        if self.audio_play.as_ref().is_some_and(|a| a.parked) {
            // Its length may have been read only now.
            let length = self.unplayed_length();
            let a = self.audio_play.as_mut().expect("just seen");
            if length.is_some() && a.session.duration() != length {
                a.session.set_duration(length);
                self.update_video_progress();
            }
            return;
        }
        self.audio_unpacked(now);
        let a = self
            .audio_play
            .as_mut()
            .expect("audio_now said there is one");
        let item = a.item;
        a.session.tick(now);
        let after = Some(a.session.state().clone());
        self.flush_audio();
        if before != after {
            if let Some(State::Failed(why)) = &after {
                self.say_why_it_wont_play(item, "Can't play this file", why);
                self.emit_panels_changed(); // its bar is gone
            }
            self.update_video_progress();
            self.draw();
        }
    }

    /// While a track is open, wake to take the engine's clock: a track has no frames to
    /// wake the loop, and without this the end (or a failure) would go unnoticed until the
    /// next key, which would then act on a stale state. Quicker while opening or seeking.
    pub(super) fn audio_wake(&self, now: Instant) -> Option<Instant> {
        let a = self.audio_play.as_ref().filter(|a| !a.parked)?;
        match a.session.state() {
            State::Opening | State::Seeking => Some(now + Duration::from_millis(20)),
            // Only an output that goes away has to be noticed. A key wakes the app by itself.
            State::Paused if a.rests => Some(now + Duration::from_secs(1)),
            s if s.is_live() && a.is_starting() => Some(now + Duration::from_millis(20)),
            s if s.is_live() => Some(now + a.step(self.playback_speed())),
            _ => None,
        }
    }

    /// Whether the displayed track's clock runs (it holds a slideshow and drives repaints).
    pub(super) fn audio_playing(&self) -> bool {
        self.audio_here().is_some_and(|a| a.session.is_playing())
    }

    /// Whether a track is engaged (not ended, failed or stopped): Space and the arrows act on
    /// it, and a slideshow waits.
    pub(super) fn audio_engaged(&self) -> bool {
        self.audio_here()
            .is_some_and(|a| a.session.state().is_live() && !a.parked)
    }

    /// Left/Right on a playing track: ±2 s, Shift ±10 s. `false` if there is no track here.
    pub(super) fn audio_seek(&mut self, back: bool) -> bool {
        let step = if self.mods.shift { SHIFT_STEP } else { STEP };
        let Some(now) = self.audio_now() else {
            return false;
        };
        if self.audio_here().is_none() {
            return false;
        }
        let a = self
            .audio_play
            .as_mut()
            .expect("audio_here said there is one");
        let base = a.session.position();
        let target = if back {
            base.saturating_sub(step)
        } else {
            base.saturating_add(step)
        };
        a.session.seek(target, now);
        self.flush_audio();
        self.arm_video_line_flash();
        self.update_video_progress();
        true
    }

    /// A click or drag on the bar: `frac` of the track's length. `moving` only moves the knob.
    pub(super) fn audio_seek_fraction(&mut self, frac: f32, moving: bool) -> bool {
        let Some(now) = self.audio_now() else {
            return false;
        };
        let Some(d) = self.audio_here().and_then(|a| a.session.duration()) else {
            return self.audio_here().is_some(); // no length, no bar to click
        };
        let a = self
            .audio_play
            .as_mut()
            .expect("audio_here said there is one");
        let to = d.mul_f64(f64::from(frac.clamp(0.0, 1.0)));
        let place = a.session.position();
        a.knob = moving.then_some(to);
        if moving {
            self.hold_place(place);
        } else {
            a.session.seek(to, now);
            self.left_place(place, to);
            self.flush_audio();
        }
        self.update_video_progress();
        true
    }

    /// The knob goes back to where the sound is, as if nobody had touched it.
    pub(super) fn audio_forget_knob(&mut self) {
        if let Some(a) = self.audio_play.as_mut() {
            a.knob = None;
            self.update_video_progress();
        }
    }

    /// The knob was let go where it is.
    pub(super) fn audio_drop_knob(&mut self) {
        let now = self.audio_now().unwrap_or_default();
        let knob = self.audio_play.as_mut().and_then(|a| a.knob.take());
        if let (Some(to), Some(a)) = (knob, self.audio_play.as_mut()) {
            let place = a.session.position();
            a.session.seek(to, now);
            self.left_place(place, to);
            self.flush_audio();
            self.update_video_progress();
        }
    }

    /// What a shell's own playback bar shows for the track on screen, once it has been played.
    pub fn audio_bar(&self) -> Option<AudioBar> {
        let a = self.audio_here()?;
        let s = &a.session;
        let length = self.bar_length(a);
        (!matches!(s.state(), State::Failed(_))).then(|| AudioBar {
            session: s.id(),
            position: a.position(),
            length,
            shows_pause: s.state().is_live() && s.intent() == Intent::Play,
        })
    }

    /// The player's. One that waits hasn't been told, and the song's tags may be read after it came up.
    fn bar_length(&self, a: &ActiveAudio) -> Option<Duration> {
        let said = || self.unplayed_length().filter(|_| a.parked);
        a.session.duration().or_else(said)
    }

    /// The info line's playback row for the displayed track.
    pub(super) fn audio_progress_row(&self) -> Option<hud::ProgressRow> {
        let a = self.audio_here()?;
        if matches!(a.session.state(), State::Failed(_)) {
            return None;
        }
        let duration = self.bar_length(a);
        let pos = a.position();
        let (total, fraction) = match duration {
            Some(d) if !d.is_zero() => (
                Some(crate::video::format_video_duration(d)),
                (pos.as_secs_f32() / d.as_secs_f32()).clamp(0.0, 1.0),
            ),
            _ => (None, 0.0),
        };
        Some(hud::ProgressRow {
            elapsed: crate::video::format_video_duration(pos),
            total,
            fraction,
        })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;

    pub(crate) fn song_core() -> (AppCore, crate::audio::Forced) {
        let on = crate::audio::force(true);
        let mut core = test_core();
        let dir = std::env::temp_dir().join(format!("blaze-audio-play-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join("song.flac");
        std::fs::write(&song, b"fLaC").unwrap();
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(vec![song]));
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        (core, on)
    }

    /// What's known of the picture that stands in for it.
    fn meta() -> crate::meta::PhotoMeta {
        crate::meta::PhotoMeta {
            rel: "song.flac".into(),
            w: 1,
            h: 1,
            size: None,
            codec: "FLAC",
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            song: None,
            karaoke: false,
        }
    }

    pub(crate) fn sample(
        id: VideoSessionId,
        state: AudioClockState,
        secs: f64,
    ) -> AudioClockSample {
        AudioClockSample {
            session_id: id,
            state,
            position: Duration::from_secs_f64(secs),
            sampled_at_monotonic: Duration::ZERO,
            output_latency: None,
            speed: None,
        }
    }

    fn has(fx: &[contract::CoreEffect], f: impl Fn(&contract::CoreEffect) -> bool) -> bool {
        fx.iter().any(f)
    }

    pub(crate) fn effects(core: &mut AppCore) -> Vec<contract::CoreEffect> {
        std::mem::take(&mut core.effects)
    }

    #[test]
    fn p_on_a_song_starts_it_and_the_engine_drives_it_to_the_end() {
        let (mut core, _on) = song_core();
        assert!(core.item_is_audio(0));
        core.toggle_play_pause();
        let fx = effects(&mut core);
        let id = match fx
            .iter()
            .find(|e| matches!(e, contract::CoreEffect::StartAudio { .. }))
        {
            Some(contract::CoreEffect::StartAudio {
                session_id, start, ..
            }) => {
                assert_eq!(*start, Duration::ZERO);
                *session_id
            }
            _ => panic!("no StartAudio in {fx:?}"),
        };
        assert!(core.space_toggles_video(), "Space acts on the song");
        core.audio_track_duration(id.0, Some(Duration::from_secs(30)));
        // The engine prerolled: the session starts it.
        core.video_audio_clock(sample(id, AudioClockState::Paused, 0.0));
        assert!(has(&effects(&mut core), |e| matches!(
            e,
            contract::CoreEffect::ResumeVideoAudio
        )));
        core.video_audio_clock(sample(id, AudioClockState::Playing, 12.0));
        assert!(core.video_playing(), "the clock runs");
        let row = core.video_progress_row().expect("the bar");
        assert_eq!(
            (row.elapsed.as_str(), row.total.as_deref()),
            ("0:12", Some("0:30"))
        );
        // Space pauses.
        core.nav_press(BlazeKey::Space, Action::Next);
        assert!(has(&effects(&mut core), |e| matches!(
            e,
            contract::CoreEffect::PauseVideoAudio
        )));
        assert!(!core.video_playing());
        core.toggle_play_pause();
        assert!(has(&effects(&mut core), |e| matches!(
            e,
            contract::CoreEffect::ResumeVideoAudio
        )));
        // The last sample heard.
        core.video_audio_clock(sample(id, AudioClockState::Ended, 30.0));
        assert!(!core.video_playing());
        assert!(!core.space_toggles_video(), "Space goes on after the end");
        // P replays from the start.
        core.toggle_play_pause();
        assert!(effects(&mut core).iter().any(|e| matches!(
            e,
            contract::CoreEffect::StartAudio { start, .. } if *start == Duration::ZERO
        )));
    }

    #[test]
    fn a_seek_lands_when_the_clock_reaches_its_target() {
        let (mut core, _on) = song_core();
        core.toggle_play_pause();
        let id = core.audio_play.as_ref().unwrap().session.id();
        core.audio_track_duration(id.0, Some(Duration::from_secs(60)));
        core.video_audio_clock(sample(id, AudioClockState::Playing, 10.0));
        effects(&mut core);
        assert!(core.audio_seek(false));
        assert!(has(
            &effects(&mut core),
            |e| matches!(e, contract::CoreEffect::SeekVideoAudio { position } if *position == Duration::from_secs(12))
        ));
        // A straggler from before the seek doesn't land it.
        core.video_audio_clock(sample(id, AudioClockState::Playing, 10.1));
        assert_eq!(
            core.audio_play.as_ref().unwrap().session.state(),
            &State::Seeking
        );
        core.video_audio_clock(sample(id, AudioClockState::Playing, 12.0));
        assert_eq!(
            core.audio_play.as_ref().unwrap().session.state(),
            &State::Playing
        );
        // The bar takes a click.
        assert!(core.audio_seek_fraction(0.5, false));
        assert!(has(
            &effects(&mut core),
            |e| matches!(e, contract::CoreEffect::SeekVideoAudio { position } if *position == Duration::from_secs(30))
        ));
    }

    /// The buttons that play are for songs, too.
    #[test]
    fn the_toolbar_and_the_menu_can_play_a_song() {
        let (mut core, _on) = song_core();
        assert!(core.current_has_motion() && !core.motion_playing());
        core.toggle_play_pause();
        let id = core.audio_play.as_ref().unwrap().session.id();
        core.video_audio_clock(sample(id, AudioClockState::Playing, 1.0));
        assert!(core.current_has_motion() && core.motion_playing());
        core.toggle_play_pause();
        assert!(!core.motion_playing());
        // And so is the one in the menu of a right-click.
        core.show_context_menu();
        assert!(has(
            &effects(&mut core),
            |e| matches!(e, contract::CoreEffect::ShowContextMenu(menu) if menu.has_motion)
        ));
    }

    /// The clock is only asked four times a second, and at 4x a second has gone by until then.
    #[test]
    fn a_seek_lands_at_any_speed() {
        for (speed, heard) in [
            (4.0, [12.8, 13.8]),
            (1.0, [12.4, 12.6]),
            (2.0, [12.0, 12.5]),
        ] {
            let (mut core, _on) = song_core();
            core.toggle_play_pause();
            let id = core.audio_play.as_ref().unwrap().session.id();
            core.audio_track_duration(id.0, Some(Duration::from_secs(60)));
            core.set_playback_speed(speed);
            core.video_audio_clock(sample(id, AudioClockState::Playing, 10.0));
            assert!(core.audio_seek(false));
            effects(&mut core);
            for at in heard {
                core.now += Duration::from_millis(250);
                core.video_audio_clock(sample(id, AudioClockState::Playing, at));
            }
            let state = |c: &AppCore| c.audio_play.as_ref().unwrap().session.state().clone();
            assert_eq!(state(&core), State::Playing, "at {speed}x");
            core.toggle_play_pause();
            let pauses = |e: &_| matches!(e, contract::CoreEffect::PauseVideoAudio);
            assert!(has(&effects(&mut core), pauses), "at {speed}x");
        }
    }

    /// The sound's device went away and came back, and somebody pressed Pause in between.
    #[test]
    fn play_goes_on_after_a_pause_while_it_buffered() {
        let (mut core, _on) = song_core();
        core.toggle_play_pause();
        let id = core.audio_play.as_ref().unwrap().session.id();
        core.video_audio_clock(sample(id, AudioClockState::Playing, 10.0));
        core.video_audio_clock(sample(id, AudioClockState::Buffering, 10.0));
        core.toggle_play_pause();
        effects(&mut core);
        for _ in 0..60 {
            core.now += Duration::from_millis(250);
            core.video_audio_clock(sample(id, AudioClockState::Paused, 10.0));
            core.poll_audio();
        }
        core.toggle_play_pause();
        let goes_on = |e: &_| matches!(e, contract::CoreEffect::ResumeVideoAudio);
        assert!(has(&effects(&mut core), goes_on));
        core.video_audio_clock(sample(id, AudioClockState::Playing, 10.1));
        assert_eq!(
            core.audio_play.as_ref().unwrap().session.state(),
            &State::Playing
        );
    }

    /// A song in an archive that can't be read the first time.
    #[test]
    fn a_song_that_couldnt_be_unpacked_is_unpacked_once_more() {
        struct Flaky(std::sync::atomic::AtomicUsize);
        impl blaze_source::ItemSource for Flaky {
            fn len(&self) -> usize {
                1
            }
            fn name(&self, _: usize) -> &str {
                "song.flac"
            }
            fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
                match self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed) {
                    0 => Err(std::io::ErrorKind::TimedOut.into()),
                    _ => Ok(b"fLaC".to_vec()),
                }
            }
        }
        let (mut core, _on) = song_core();
        let flaky = std::sync::Arc::new(Flaky(Default::default()));
        core.source = flaky.clone();
        let starts = |e: &_| matches!(e, contract::CoreEffect::StartAudio { .. });
        let reads = || flaky.0.load(std::sync::atomic::Ordering::Relaxed);
        // However slowly a busy PC unpacks it (task #354): the first time until its read has failed and been heard,
        // the second until it plays.
        for (time, plays) in [(1, false), (2, true)] {
            core.audio_play_pause(0);
            let mut all = Vec::new();
            let end = std::time::Instant::now() + Duration::from_secs(10);
            let mut after = 200;
            while std::time::Instant::now() < end && after > 0 && !has(&all, starts) {
                core.poll_audio();
                all.extend(effects(&mut core));
                if !plays && reads() >= time {
                    after -= 1; // read, and it shouldn't play: a while more to hear that it doesn't
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(reads() >= time, "time {time}: never read");
            assert_eq!(has(&all, starts), plays, "time {time}");
        }
    }

    /// The engine has nothing left to play there, so it never says that it plays.
    #[test]
    fn a_seek_to_the_very_end_ends_the_song() {
        let (mut core, _on) = song_core();
        core.audio_play_pause(0);
        let id = core.audio_play.as_ref().unwrap().session.id();
        core.audio_track_duration(id.0, Some(Duration::from_secs(10)));
        effects(&mut core);
        core.video_audio_clock(sample(id, AudioClockState::Playing, 0.1));
        core.audio_go_to(0, Duration::from_secs(12));
        let state = |core: &AppCore| core.audio_play.as_ref().unwrap().session.state().clone();
        assert_eq!(state(&core), State::Seeking);
        // From before the seek.
        core.video_audio_clock(sample(id, AudioClockState::Ended, 9.0));
        assert_eq!(state(&core), State::Seeking);
        effects(&mut core);
        core.video_audio_clock(sample(id, AudioClockState::Ended, 10.0));
        assert_eq!(state(&core), State::Ended);
        // And P plays it again. What the old engine still says isn't about that.
        core.audio_play_pause(0);
        assert_eq!(state(&core), State::Opening);
        core.video_audio_clock(sample(id, AudioClockState::Ended, 0.0));
        assert_eq!(state(&core), State::Opening);
        effects(&mut core);
        core.video_audio_clock(sample(id, AudioClockState::Playing, 0.1));
        assert_eq!(state(&core), State::Playing);
    }

    #[test]
    fn a_song_without_any_sound_ends_at_once() {
        let (mut core, _on) = song_core();
        core.audio_play_pause(0);
        let id = core.audio_play.as_ref().unwrap().session.id();
        effects(&mut core);
        core.video_audio_clock(sample(id, AudioClockState::Ended, 0.0));
        assert_eq!(core.audio_play.unwrap().session.state(), &State::Ended);
    }

    #[test]
    fn leaving_the_song_stops_it_and_late_samples_are_ignored() {
        let (mut core, _on) = song_core();
        core.toggle_play_pause();
        let id = core.audio_play.as_ref().unwrap().session.id();
        effects(&mut core);
        core.target_item = Some(1);
        core.poll_audio();
        assert!(core.audio_play.is_none());
        assert!(has(&effects(&mut core), |e| matches!(
            e,
            contract::CoreEffect::StopVideoAudio
        )));
        core.video_audio_clock(sample(id, AudioClockState::Failed, 0.0));
        assert!(effects(&mut core).is_empty(), "nothing from a gone session");
    }

    /// Nothing else wakes the loop for a track, so the session must, until it ends.
    /// Play the song from where P starts it, up to `secs` of `length`, and leave. Says where it started.
    fn listen(core: &mut AppCore, length: u64, secs: f64) -> Duration {
        effects(core);
        core.toggle_play_pause();
        let started = effects(core).into_iter().find_map(|e| match e {
            contract::CoreEffect::StartAudio {
                session_id, start, ..
            } => Some((session_id, start)),
            _ => None,
        });
        let (id, start) = started.expect("P starts it");
        core.audio_track_duration(id.0, Some(Duration::from_secs(length)));
        core.video_audio_clock(sample(id, AudioClockState::Paused, start.as_secs_f64()));
        core.video_audio_clock(sample(id, AudioClockState::Playing, secs));
        core.stop_audio();
        start
    }

    #[test]
    fn a_long_recording_goes_on_where_it_was_left() {
        let (mut core, _on) = song_core();
        let s = Duration::from_secs;
        assert_eq!(listen(&mut core, 3600, 1200.), s(0));
        assert_eq!(
            listen(&mut core, 3600, 2000.),
            s(1198),
            "a moment before, as a film"
        );
        // Left before the sound had started: the place stays.
        core.toggle_play_pause();
        core.stop_audio();
        assert_eq!(listen(&mut core, 3600, 3598.), s(1998));
        assert_eq!(listen(&mut core, 3600, 3.), s(0), "it was at its end");
        assert_eq!(
            listen(&mut core, 3600, 100.),
            s(0),
            "just a glance at the start"
        );
        // A guessed length can be too short.
        assert_eq!(listen(&mut core, 2700, 3000.), s(98));
        assert_eq!(listen(&mut core, 3600, 10.), s(2998));
    }

    #[test]
    fn after_its_end_a_long_recording_starts_over() {
        let (mut core, _on) = song_core();
        listen(&mut core, 3600, 1200.);
        core.toggle_play_pause();
        let id = core.audio_play.as_ref().unwrap().session.id();
        core.audio_track_duration(id.0, Some(Duration::from_secs(3600)));
        core.video_audio_clock(sample(id, AudioClockState::Paused, 1198.));
        // Shorter than the file says.
        core.video_audio_clock(sample(id, AudioClockState::Ended, 3400.));
        core.stop_audio();
        assert_eq!(listen(&mut core, 3600, 1.), Duration::ZERO);
    }

    #[test]
    fn a_song_starts_at_its_beginning_and_a_podcast_never_has_to() {
        let (mut core, _on) = song_core();
        listen(&mut core, 599, 300.);
        assert_eq!(listen(&mut core, 599, 300.), Duration::ZERO, "a song");
        let track = crate::track_details::Track {
            spoken: true,
            ..Default::default()
        };
        let details = crate::app_core::ItemDetails {
            track: Some(track),
            ..Default::default()
        };
        core.exif_cache.insert(0, details);
        listen(&mut core, 300, 200.);
        assert_eq!(listen(&mut core, 300, 1.), Duration::from_secs(198));
    }

    #[test]
    fn an_open_track_keeps_the_loop_awake_until_it_ends() {
        let (mut core, _on) = song_core();
        core.toggle_play_pause();
        let id = core.audio_play.as_ref().unwrap().session.id();
        let now = core.now;
        assert!(core
            .audio_wake(now)
            .is_some_and(|w| w <= now + Duration::from_millis(20)));
        core.video_audio_clock(sample(id, AudioClockState::Playing, 1.0));
        assert!(core
            .audio_wake(now)
            .is_some_and(|w| w <= now + Duration::from_millis(250)));
        core.video_audio_clock(sample(id, AudioClockState::Ended, 9.0));
        assert_eq!(core.audio_wake(now), None);
    }

    /// The bar, the volume and M do for a song what they do for a video.
    #[test]
    fn the_playback_bar_is_there_for_a_song() {
        let (mut core, _on) = song_core();
        core.native_info = true;
        core.info_line = false;
        core.current = Some(meta());
        core.viewport.height = 1000;
        core.video_hover_reveal(900.0);
        assert!(core.video_osd.is_none(), "nothing plays, so there's no bar");

        core.audio_play_pause(0);
        let bar = core.audio_bar().unwrap();
        assert!(bar.shows_pause && bar.length.is_none());
        core.video_hover_reveal(900.0);
        assert!(core.video_osd.is_some(), "the pointer brings it up");
        core.video_osd = None;
        core.audio_play_pause(0);
        assert!(core.video_osd.is_some(), "and so does a pause");
        assert!(!core.audio_bar().unwrap().shows_pause);
        let id = core.audio_bar().unwrap().session;
        core.audio_track_duration(id.0, Some(Duration::from_secs(252)));
        let line = core.info_line_main().unwrap();
        assert!(line.contains("4:12"), "{line}");

        effects(&mut core);
        core.launch.mute = Some(false);
        core.set_movie_level(35);
        assert_eq!(core.movie_level(), 35);
        core.launch.mute = Some(true);
        core.apply_video_mute();
        let fx = effects(&mut core);
        let muted = |e: &_| matches!(e, contract::CoreEffect::SetVideoAudioMuted(true));
        assert!(has(&fx, muted), "{fx:?}");
    }

    /// A film's controls get out of the picture's way. A song has no picture to look at.
    #[test]
    fn a_songs_controls_stay_until_tab_hides_them() {
        let (mut core, _on) = song_core();
        (core.native_info, core.info_line) = (true, false);
        core.current = Some(meta());
        core.viewport.height = 1000;
        let told = |core: &mut AppCore| {
            let fx = effects(core);
            has(&fx, |e| matches!(e, contract::CoreEffect::PanelsChanged))
        };
        assert!(!core.info_line_visible(), "nothing plays yet");
        effects(&mut core);
        core.toggle_play_pause();
        assert!(core.info_line_visible() && told(&mut core));
        core.video_osd = None; // its time is up
        assert!(core.info_line_visible(), "playing");
        core.toggle_play_pause();
        core.video_osd = None;
        assert!(core.info_line_visible(), "paused");

        core.dispatch_action(Action::TogglePanels);
        assert!(!core.info_line_visible(), "Tab hides it");
        core.toggle_play_pause();
        core.video_hover_reveal(900.0);
        assert!(!core.info_line_visible(), "and it stays hidden");
        core.dispatch_action(Action::TogglePanels);
        assert!(core.info_line_visible());

        core.video_osd = None;
        effects(&mut core);
        core.stop_audio();
        assert!(!core.info_line_visible() && told(&mut core));

        core.toggle_play_pause();
        core.video_osd = None;
        let id = core.audio_bar().unwrap().session;
        effects(&mut core);
        core.video_audio_clock(sample(id, AudioClockState::Failed, 0.0));
        assert!(!core.info_line_visible() && told(&mut core));
    }

    #[test]
    fn a_song_plays_on_while_the_knob_is_dragged() {
        let (mut core, _on) = song_core();
        core.audio_play_pause(0);
        let id = core.audio_bar().unwrap().session;
        core.audio_track_duration(id.0, Some(Duration::from_secs(100)));
        core.video_audio_clock(sample(id, AudioClockState::Playing, 0.0));
        effects(&mut core);
        let seeks = |core: &mut AppCore| -> Vec<f64> {
            let to = |e| match e {
                contract::CoreEffect::SeekVideoAudio { position } => Some(position.as_secs_f64()),
                _ => None,
            };
            effects(core).into_iter().filter_map(to).collect()
        };
        let shown = |core: &AppCore| core.audio_bar().unwrap().position.as_secs();

        core.video_scrub_fraction(0.25, false, true);
        assert_eq!(seeks(&mut core), [25.0], "a press goes there at once");
        core.video_audio_clock(sample(id, AudioClockState::Playing, 25.0));
        for part in [0.375, 0.5, 0.75] {
            core.video_scrub_fraction(part, true, true);
            core.video_audio_clock(sample(id, AudioClockState::Playing, 25.5));
            assert_eq!(shown(&core), (part * 100.0) as u64, "the knob goes along");
        }
        assert!(seeks(&mut core).is_empty());
        core.end_video_scrub();
        assert_eq!(seeks(&mut core), [75.0]);
        core.end_video_scrub();
        core.set_video_controls_held(false);
        assert!(seeks(&mut core).is_empty(), "once");
        // The other way a drag ends: with one last place.
        core.video_scrub_fraction(0.5, true, true);
        core.video_scrub_fraction(0.125, false, false);
        core.end_video_scrub();
        assert_eq!(seeks(&mut core), [12.5]);
    }

    #[test]
    fn a_track_that_ends_early_says_so_once() {
        let (mut core, _on) = song_core();
        core.native_toast = true;
        core.toggle_play_pause();
        let id = core.audio_bar().unwrap().session.0;
        let said = |core: &mut AppCore, id| {
            let before = core.toast_seq;
            core.audio_track_ended_early(id);
            core.toast_seq > before
        };
        assert!(!said(&mut core, id + 1), "that's another track");
        assert!(said(&mut core, id));
        assert!(!said(&mut core, id));
    }

    /// Its card says what Details says. That's nothing to read or describe.
    #[test]
    fn text_and_describe_need_a_cover() {
        use crate::panels::{DescribeBody, TextBody};
        let (mut core, _on) = song_core();
        core.presented_epoch = Some(core.epoch);
        let card = blaze_decode::SongCard {
            format: "FLAC".into(),
            title: "Song".into(),
            artist: String::new(),
            rows: vec![],
            ..Default::default()
        };
        core.current = Some(crate::meta::PhotoMeta {
            song: Some(card.into()),
            karaoke: false,
            ..meta()
        });
        core.ensure_text_scan();
        core.ensure_describe_scan(Some("What is this?".into()));
        assert!(core.text_scan.is_none() && core.describe_scan.is_none());
        let why = "This track doesn't have a cover.";
        assert!(matches!(core.text_panel().body,
            TextBody::Ready { ocr_error: Some(e), .. } if e == why));
        assert!(matches!(core.describe_panel().body, DescribeBody::Error(e) if e == why));
        core.copy_image_text();
        assert!(core.text_scan.is_none(), "it isn't read for a copy either");
        core.current = Some(meta());
        assert!(core.no_picture().is_none());
    }

    /// Its chapters come once it's on screen, and the menu, the keys and the bar use them.
    #[test]
    fn the_chapters_of_a_song() {
        use blaze_decode::chapters::Chapter;
        let (mut core, _on) = song_core();
        let secs = Duration::from_secs;
        let mark = |s, title: &str| Chapter::new(secs(s), title);
        let mut details = crate::app_core::ItemDetails::ready(0, Vec::new());
        details.track = Some(crate::track_details::Track {
            facts: Some(blaze_decode::AudioFacts {
                duration: Some(secs(100)),
                ..Default::default()
            }),
            chapters: [mark(0, "Intro"), mark(30, "News"), mark(60, "Mail")].into(),
            generation: 7,
            ..Default::default()
        });
        core.exif_cache.insert(0, details);
        assert_eq!(core.video_chapters().len(), 3);
        assert!(core.session_chapters().is_none(), "there's no bar yet");
        let start = |fx: &[contract::CoreEffect]| {
            fx.iter().find_map(|e| match e {
                contract::CoreEffect::StartAudio { start, .. } => Some(*start),
                _ => None,
            })
        };
        // A chapter from the menu starts it there.
        let menu = core.chapter_menu_id();
        core.jump_chapter(menu, 1);
        let fx = effects(&mut core);
        assert_eq!(start(&fx), Some(secs(30)));
        let id = core.audio_bar().unwrap().session;
        assert_eq!(core.chapter_menu_id(), id.0);
        assert_eq!(core.media_session_id(), id.0, "the media keys act on it");
        core.video_audio_clock(sample(id, AudioClockState::Playing, 30.0));
        assert_eq!(core.current_chapter(), Some(1));
        assert_eq!(core.session_chapters().unwrap().1, secs(100));
        effects(&mut core);
        core.step_chapter(true);
        let to = |e: &_| matches!(e, contract::CoreEffect::SeekVideoAudio { position } if *position == secs(60));
        let fx = effects(&mut core);
        assert!(has(&fx, to), "{fx:?}");
        assert_eq!(core.chapter_destination(true), None, "that was the last");
        core.jump_chapter(menu, 0);
        assert!(
            effects(&mut core).is_empty(),
            "a menu from before it played"
        );
        core.video_audio_clock(sample(id, AudioClockState::Playing, 60.0));
        core.video_audio_clock(sample(id, AudioClockState::Ended, 100.0));
        assert_eq!(core.media_session_id(), 0, "it's over");
    }

    /// A chapter's time in Details takes one there (task #341).
    #[test]
    fn a_chapters_time_in_details_goes_there() {
        use crate::panels::DetailRow;
        use blaze_decode::chapters::Chapter;
        let (mut core, _on) = song_core();
        let secs = Duration::from_secs;
        let mark = |s, title: &str| Chapter::new(secs(s), title);
        let facts = blaze_decode::AudioFacts {
            duration: Some(secs(4000)),
            chapters: vec![mark(0, "Intro"), mark(30, ""), mark(3661, "Mail")],
            ..Default::default()
        };
        let known = Some(facts.clone());
        let track =
            crate::track_details::Track::new(&Default::default(), &facts, known, Vec::new, 7);
        let mut details = crate::app_core::ItemDetails::ready(0, Vec::new());
        details.track = Some(track);
        core.exif_cache.insert(0, details);
        let panel = core.details_panel();
        let listed = panel.rows.iter().filter_map(|r| match r {
            DetailRow::Chapter { row, time, title } => Some((*row, &time[..], &title[..])),
            _ => None,
        });
        assert_eq!(
            listed.collect::<Vec<_>>(),
            [
                (0, "0:00", "Intro"),
                (1, "0:30", "Chapter 2"),
                (2, "1:01:01", "Mail")
            ]
        );
        assert!(panel.copy_text().contains("1:01:01: Mail"));
        // It hasn't been played yet, so it starts there.
        let list = core.listed_item().unwrap();
        core.go_to_listed_chapter(list, 1);
        let starts = |e: &_| matches!(e, contract::CoreEffect::StartAudio { .. });
        let from = |e: &_| matches!(e, contract::CoreEffect::StartAudio { start, .. } if *start == secs(30));
        let fx = effects(&mut core);
        assert!(has(&fx, from), "{fx:?}");
        // While it plays it goes there, and the list from before is still good.
        let id = core.audio_bar().unwrap().session;
        core.video_audio_clock(sample(id, AudioClockState::Playing, 30.0));
        effects(&mut core);
        core.go_to_listed_chapter(list, 2);
        let to = |e: &_| matches!(e, contract::CoreEffect::SeekVideoAudio { position } if *position == secs(3661));
        let fx = effects(&mut core);
        assert!(has(&fx, to) && !has(&fx, starts), "{fx:?}");
        core.video_audio_clock(sample(id, AudioClockState::Playing, 3661.0));
        // Paused, it goes there and stays paused.
        core.toggle_play_pause();
        core.video_audio_clock(sample(id, AudioClockState::Paused, 3661.0));
        effects(&mut core);
        core.go_to_listed_chapter(list, 0);
        assert!(effects(&mut core).iter().any(
            |e| matches!(e, contract::CoreEffect::SeekVideoAudio { position } if position.is_zero())
        ));
        let session = &core.audio_play.as_ref().unwrap().session;
        assert_eq!(session.intent(), Intent::Pause);
        core.video_audio_clock(sample(id, AudioClockState::Paused, 0.0));
        effects(&mut core);
        // A row that isn't there, and the list of another song or folder, do nothing.
        core.go_to_listed_chapter(list, 3);
        core.go_to_listed_chapter((list.0, 1), 0);
        core.go_to_listed_chapter((list.0 + 1, list.1), 0);
        assert!(effects(&mut core).is_empty());
    }

    /// The title of the part that's playing, for under the waveform.
    #[test]
    fn the_title_of_whats_playing() {
        use blaze_decode::chapters::Chapter;
        let (mut core, _on) = song_core();
        let secs = Duration::from_secs;
        let show = |core: &mut AppCore, marks: &[(u64, &str)]| {
            let marks: Vec<_> = marks.iter().map(|m| Chapter::new(secs(m.0), m.1)).collect();
            let mut details = crate::app_core::ItemDetails::ready(0, Vec::new());
            details.track = Some(crate::track_details::Track {
                facts: Some(blaze_decode::AudioFacts {
                    duration: Some(secs(100)),
                    ..Default::default()
                }),
                chapters: marks.into(),
                ..Default::default()
            });
            core.exif_cache.insert(0, details);
        };
        let title = |core: &AppCore| {
            let title = core.playing_title();
            title.map(|(place, title)| format!("{place}|{title}"))
        };
        let marks = [(5, "Intro"), (30, "News"), (60, ""), (80, "Mail")];
        show(&mut core, &marks);
        assert_eq!(title(&core), None, "it isn't playing yet");
        core.toggle_play_pause();
        let id = core.audio_bar().unwrap().session;
        core.audio_track_duration(id.0, Some(secs(100)));
        for (at, there) in [
            (0.0, None),
            (5.0, Some("1 of 4|Intro")),
            (29.9, Some("1 of 4|Intro")),
            (30.0, Some("2 of 4|News")),
            (61.0, None),
            (99.0, Some("4 of 4|Mail")),
        ] {
            core.video_audio_clock(sample(id, AudioClockState::Playing, at));
            assert_eq!(title(&core).as_deref(), there, "at {at}");
        }
        // It says where the knob would land, and stays while the song is paused.
        core.audio_seek_fraction(0.4, true);
        assert_eq!(title(&core).as_deref(), Some("2 of 4|News"));
        core.audio_drop_knob();
        core.toggle_play_pause();
        assert_eq!(title(&core).as_deref(), Some("2 of 4|News"));
        // One chapter for all of it isn't worth a line.
        show(&mut core, &[(0, "All of it")]);
        assert_eq!(title(&core), None);
        core.displayed_item = Some(1);
        assert_eq!(title(&core), None);
    }

    /// Nothing moves while it's paused, and a key or a click wakes the app. Only an output that goes away has to
    /// be noticed.
    #[test]
    fn a_paused_song_lets_the_computer_rest() {
        let (mut core, _on) = song_core();
        core.toggle_play_pause();
        let id = core.audio_play.as_ref().unwrap().session.id();
        core.audio_track_duration(id.0, Some(Duration::from_secs(100)));
        effects(&mut core); // the player has them
        core.video_audio_clock(sample(id, AudioClockState::Paused, 0.0));
        core.video_audio_clock(sample(id, AudioClockState::Playing, 2.0));
        let wait = |core: &AppCore| core.audio_wake(core.now).unwrap() - core.now;
        assert!(
            wait(&core) < Duration::from_millis(100),
            "{:?}",
            wait(&core)
        );
        core.toggle_play_pause();
        // Until the player has stopped, it's still asked often.
        assert!(
            wait(&core) < Duration::from_millis(100),
            "{:?}",
            wait(&core)
        );
        core.video_audio_clock(sample(id, AudioClockState::Paused, 2.1));
        assert_eq!(wait(&core), Duration::from_secs(1));
        core.toggle_play_pause();
        assert!(
            wait(&core) < Duration::from_millis(100),
            "{:?}",
            wait(&core)
        );
    }

    #[test]
    fn a_failed_open_says_so() {
        let (mut core, _on) = song_core();
        core.toggle_play_pause();
        let id = core.audio_play.as_ref().unwrap().session.id();
        let state = |core: &AppCore| core.audio_play.as_ref().unwrap().session.state().clone();
        core.video_audio_clock(sample(id, AudioClockState::Failed, 0.0));
        assert_eq!(state(&core), State::Failed("Can't play this file".into()));
        assert!(core.video_progress_row().is_none());
        // P tries again. A PC without speakers isn't the file's fault.
        core.toggle_play_pause();
        assert_eq!(state(&core), State::Opening);
        core.video_audio_clock(sample(id, AudioClockState::Absent, 0.0));
        assert_eq!(state(&core), State::Failed("No audio output found".into()));
    }
}

/// The privacy rule for songs (AGENTS.md, Privacy): showing a track, its Details, and decoding
/// it from start to end through the restricted input write nothing beside it, and change
/// nothing in it. Covers a WAV and a sound-only MP4 that identification turns into a song.
#[cfg(all(test, feature = "ffprobe"))]
#[test]
fn viewing_and_playing_a_song_writes_nothing_to_disk() {
    let _on = crate::audio::force(true);
    let dir = std::env::temp_dir().join(format!("blaze-song-privacy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("tone.wav");
    let frames = 4410u32;
    let mut v = Vec::new();
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + frames * 2).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    for x in [1u16, 1] {
        v.extend_from_slice(&x.to_le_bytes());
    }
    for x in [44_100u32, 88_200] {
        v.extend_from_slice(&x.to_le_bytes());
    }
    for x in [2u16, 16] {
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.extend_from_slice(b"data");
    v.extend_from_slice(&(frames * 2).to_le_bytes());
    v.resize(v.len() + frames as usize * 2, 0x11);
    std::fs::write(&wav, &v).unwrap();
    let mp4 = dir.join("sound.mp4");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/sound_only.mp4"),
        &mp4,
    )
    .unwrap();
    let before: Vec<_> = [&wav, &mp4]
        .iter()
        .map(|p| {
            (
                std::fs::read(p).unwrap(),
                std::fs::metadata(p).unwrap().modified().unwrap(),
            )
        })
        .collect();

    let mut c = crate::app_core_impl::test_support::test_core();
    c.source = std::sync::Arc::new(blaze_source::FsSource::new(vec![wav.clone(), mp4.clone()]));
    let cancel = std::sync::atomic::AtomicBool::new(false);
    for item in 0..2 {
        let _ = crate::engine::select_item(c.source.as_ref(), item, None, true, None, &cancel);
        let img = crate::engine::decode_item(c.source.as_ref(), item, None, false).unwrap();
        c.displayed_item = Some(item);
        c.current = Some(crate::engine::meta_for(c.source.as_ref(), item, &dir, &img));
        assert!(c.item_is_audio(item), "item {item} is a song");
        c.ensure_exif_cached(item);
        let deadline = Instant::now() + Duration::from_secs(5);
        while c.details_probe.is_some() && Instant::now() < deadline {
            c.poll_details_probe();
            std::thread::yield_now();
        }
        // Played through: the decoder reads it all on the restricted input.
        let path = c.source.path(item).unwrap().to_path_buf();
        let mut dec =
            blaze_decode::FfAudioDecoder::open_audio(&blaze_decode::AudioInput::file(path), 2)
                .unwrap();
        while let Ok(chunk) = dec.read(4096) {
            if chunk.is_empty() && dec.at_eof() {
                break;
            }
        }
    }
    let names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(names.len(), 2, "nothing written beside them: {names:?}");
    for (p, (bytes, stamp)) in [&wav, &mp4].iter().zip(before) {
        assert_eq!(std::fs::read(p).unwrap(), bytes);
        assert_eq!(std::fs::metadata(p).unwrap().modified().unwrap(), stamp);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
