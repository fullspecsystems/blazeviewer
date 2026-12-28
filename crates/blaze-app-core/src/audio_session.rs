//! The audio session (task #179, audio plan §8.1): what a playing track is doing, as pure rules.
//!
//! Three things are kept apart, as the film session keeps them:
//! - the **identity**, fixed for the session's life: every engine report carries it, and a
//!   report for another identity is ignored;
//! - the **generation**, bumped by each seek and replay (not by play or pause), so a
//!   completion of a superseded operation is ignored;
//! - the **intent**, play or pause, changed by the person at any time and applied by each
//!   state when it can.
//!
//! No I/O and no clock of its own: the caller passes `now` (a duration from any fixed epoch)
//! with every call and carries out the [`Command`]s the session leaves in its outbox. Every
//! transition is tested here on a fake clock before any engine. Recovering (a lost device
//! reopened) and Handoff (Play Folder) come with phases 4 and 8; in slice 1 a lost device fails
//! the session.

use std::time::Duration;

use crate::video::VideoSessionId;

/// With the intent to play and samples queued, a clock that hasn't moved for this long fails
/// the session ("stalled").
pub const WATCHDOG: Duration = Duration::from_secs(5);
/// Buffering with no data for this long fails the session ("couldn't read the file").
pub const STARVED: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    Play,
    Pause,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// The decoder and device are opening and prerolling.
    Opening,
    /// Prerolled, waiting to apply the intent.
    Ready,
    Playing,
    Paused,
    /// The decoder is seeking; the queue was flushed.
    Seeking,
    /// The sink ran dry before the decoder finished; the clock stands still.
    Buffering,
    /// The decoder has finished; the sink plays what is queued.
    Draining,
    /// The last sample was heard (or there was nothing to play).
    Ended,
    Failed(String),
    /// Terminal: the item was left or the app is quitting.
    Stopped,
}

impl State {
    /// Every state but Ended, Failed and Stopped.
    pub fn is_live(&self) -> bool {
        !matches!(self, State::Ended | State::Failed(_) | State::Stopped)
    }
}

/// What the session asks of the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Open the decoder and device at `at`, preroll, and don't start.
    Open { generation: u64, at: Duration },
    /// Start or resume output.
    Start,
    /// Pause output; the clock stops.
    Pause,
    /// Flush the queue and seek the decoder.
    Seek { generation: u64, to: Duration },
    /// Close the decoder and device. Nothing from this identity matters afterwards.
    Close,
}

/// What the engine reports. Every report carries the session's identity; those that complete an
/// operation carry its generation.
#[derive(Debug, Clone, PartialEq)]
pub enum Report {
    /// The open finished and the preroll queued samples (`queued`), or decoded nothing at all.
    /// `finished`: the decoder already reached the end during preroll.
    Prerolled {
        generation: u64,
        queued: bool,
        finished: bool,
    },
    /// A seek landed: the first samples after the target are queued, or there was nothing to
    /// queue (the target is at or past the end).
    SeekLanded { generation: u64, queued: bool },
    /// The position heard now.
    Heard { position: Duration },
    /// The sink ran dry before the decoder finished.
    Underrun,
    /// Enough is queued again after an underrun.
    Refilled,
    /// The decoder reached the end of the stream.
    DecoderFinished,
    /// The last queued sample was heard.
    Drained,
    /// There's nothing to hear it on, or not any more. The file is fine.
    DeviceLost,
    /// The decoder or device can't go on.
    Error { reason: String },
}

/// How close a player must be to a seek's target to have landed there.
const LANDED: Duration = Duration::from_millis(300);

#[derive(Debug)]
pub struct AudioSession {
    id: VideoSessionId,
    generation: u64,
    intent: Intent,
    state: State,
    /// The position last heard (or landed on).
    position: Duration,
    duration: Option<Duration>,
    /// A seek asked for while Opening: applied when the open completes.
    held_seek: Option<Duration>,
    /// The decoder finished (so the end of the queue is the end of the track).
    decoder_done: bool,
    /// When the last seek was asked for.
    sought_at: Duration,
    /// When the clock last moved, or when watching began.
    moved_at: Duration,
    buffering_since: Option<Duration>,
    /// It ended by playing to its end with the intent to play, not by a seek to the end, a failure
    /// or Stop: Play Folder goes on from such an end (task #179).
    played_to_end: bool,
    /// Where the file itself failed, and whether that was the second time in a row there.
    broke_at: Option<Duration>,
    broken_here: bool,
    out: Vec<Command>,
}

impl AudioSession {
    /// A session for one track, opening at `at` with the given intent.
    pub fn open(id: VideoSessionId, at: Duration, intent: Intent, now: Duration) -> AudioSession {
        let mut s = AudioSession {
            id,
            generation: 0,
            intent,
            state: State::Opening,
            position: at,
            duration: None,
            held_seek: None,
            decoder_done: false,
            sought_at: now,
            moved_at: now,
            buffering_since: None,
            played_to_end: false,
            broke_at: None,
            broken_here: false,
            out: Vec::new(),
        };
        s.out.push(Command::Open { generation: 0, at });
        s
    }

    pub fn id(&self) -> VideoSessionId {
        self.id
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn intent(&self) -> Intent {
        self.intent
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Where the track is, as heard (or the target of a pending seek).
    pub fn position(&self) -> Duration {
        self.held_seek.unwrap_or(self.position)
    }

    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    /// The track's length, once the decoder's facts say it.
    pub fn set_duration(&mut self, d: Option<Duration>) {
        self.duration = d;
    }

    /// Whether the clock is running: what holds a slideshow and drives the bar.
    pub fn is_playing(&self) -> bool {
        matches!(self.state, State::Playing | State::Draining) && self.intent == Intent::Play
    }

    /// The commands left for the engine, oldest first.
    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.out)
    }

    // --- what the person does -------------------------------------------------------------

    pub fn play(&mut self, now: Duration) {
        if self.intent == Intent::Play {
            return;
        }
        self.intent = Intent::Play;
        self.moved_at = now;
        match self.state {
            State::Ready | State::Paused => {
                self.state = if self.decoder_done {
                    State::Draining
                } else {
                    State::Playing
                };
                self.out.push(Command::Start);
            }
            State::Draining => self.out.push(Command::Start),
            _ => {}
        }
    }

    pub fn pause(&mut self) {
        if self.intent == Intent::Pause {
            return;
        }
        self.intent = Intent::Pause;
        match self.state {
            // What's missing while it buffers comes in while it's paused, and nobody waits for it then.
            State::Playing | State::Buffering => {
                self.buffering_since = None;
                self.state = State::Paused;
                self.out.push(Command::Pause);
            }
            // Draining pauses in place: device paused, clock stopped, still Draining.
            State::Draining => self.out.push(Command::Pause),
            _ => {}
        }
    }

    pub fn toggle(&mut self, now: Duration) {
        match self.intent {
            Intent::Play => self.pause(),
            Intent::Pause => self.play(now),
        }
    }

    /// Seek to `to`. From Ended this replays from there; in Opening the newest target is held.
    pub fn seek(&mut self, to: Duration, now: Duration) {
        let to = self.duration.map_or(to, |d| to.min(d));
        match self.state {
            State::Opening => self.held_seek = Some(to),
            State::Stopped | State::Failed(_) => {}
            State::Ended => self.reopen(to, now),
            _ => {
                self.generation += 1;
                self.state = State::Seeking;
                self.sought_at = now;
                self.position = to;
                self.decoder_done = false;
                self.buffering_since = None;
                self.out.push(Command::Seek {
                    generation: self.generation,
                    to,
                });
            }
        }
    }

    /// Whether a player that's at `heard` has made the seek that waits, and isn't still where it was. It has played on
    /// from there since: a shell asks a few times a second, and at 4x a second goes by meanwhile.
    pub fn lands(&self, heard: Duration, speed: f32, now: Duration) -> bool {
        let since = now.saturating_sub(self.sought_at).mul_f32(speed.max(1.0));
        let to = self.position();
        heard + LANDED >= to && heard <= to + LANDED + since
    }

    /// It ended by playing to its end, with the intent to play (task #179).
    pub fn played_to_end(&self) -> bool {
        self.state == State::Ended && self.played_to_end
    }

    /// Replay from the start after Ended. After Failed go on from where it was: headphones that were
    /// unplugged are no reason to lose one's place. A file that fails there twice may be broken at that
    /// place, and then it's from the start.
    pub fn replay(&mut self, now: Duration) {
        let at = match self.state {
            State::Ended => Duration::ZERO,
            State::Failed(_) if self.broken_here => Duration::ZERO,
            State::Failed(_) => self.position(),
            _ => return,
        };
        self.broken_here = false;
        self.intent = Intent::Play;
        self.reopen(at, now);
    }

    fn reopen(&mut self, at: Duration, now: Duration) {
        self.played_to_end = false;
        self.generation += 1;
        self.state = State::Opening;
        self.position = at;
        self.held_seek = None;
        self.decoder_done = false;
        self.buffering_since = None;
        self.moved_at = now;
        self.out.push(Command::Open {
            generation: self.generation,
            at,
        });
    }

    /// Leave the item or quit: terminal. The identity is invalidated before the engine closes,
    /// so a late report finds no session.
    pub fn stop(&mut self) {
        if self.state != State::Stopped {
            self.state = State::Stopped;
            self.out.push(Command::Close);
        }
    }

    // --- what the engine reports -----------------------------------------------------------

    /// Take a report from the engine. Reports for another identity, for a superseded
    /// generation, or after the session ended are ignored.
    pub fn report(&mut self, id: VideoSessionId, report: Report, now: Duration) {
        if id != self.id || !self.state.is_live() {
            return;
        }
        match report {
            Report::Prerolled {
                generation,
                queued,
                finished,
            } => {
                if generation != self.generation || self.state != State::Opening {
                    return;
                }
                self.decoder_done = finished;
                if let Some(to) = self.held_seek.take() {
                    // The open completed; now apply the newest target asked for meanwhile.
                    self.state = State::Ready;
                    self.seek(to, now);
                    return;
                }
                if !queued {
                    // Nothing in it: as good as played, so a run of songs doesn't stop here.
                    self.state = State::Ended;
                    self.played_to_end = self.intent == Intent::Play;
                    return;
                }
                self.state = State::Ready;
                self.apply_intent(now);
            }
            Report::SeekLanded { generation, queued } => {
                if generation != self.generation || self.state != State::Seeking {
                    return;
                }
                if !queued {
                    // At or past the end: Ended there, no advance.
                    self.state = State::Ended;
                    self.position = self.duration.unwrap_or(self.position);
                    return;
                }
                self.state = State::Ready;
                self.apply_intent(now);
            }
            Report::Heard { position } => {
                if matches!(self.state, State::Opening | State::Seeking) {
                    return; // a straggler from before the open or seek
                }
                if position != self.position {
                    self.moved_at = now;
                }
                self.position = position;
            }
            Report::Underrun => {
                if self.state == State::Playing {
                    self.state = State::Buffering;
                    self.buffering_since = Some(now);
                }
            }
            Report::Refilled => {
                if self.state == State::Buffering {
                    self.buffering_since = None;
                    self.state = State::Ready;
                    self.apply_intent(now);
                }
            }
            Report::DecoderFinished => {
                self.decoder_done = true;
                match self.state {
                    State::Playing | State::Buffering => {
                        self.buffering_since = None;
                        self.state = State::Draining;
                        self.moved_at = now;
                    }
                    _ => {}
                }
            }
            Report::Drained => {
                if matches!(self.state, State::Draining | State::Playing) && self.decoder_done {
                    self.state = State::Ended;
                    self.played_to_end = self.intent == Intent::Play;
                    if let Some(d) = self.duration {
                        self.position = d;
                    }
                }
            }
            Report::DeviceLost => self.fail("No audio output found"),
            Report::Error { reason } => {
                let here = Some(self.position());
                self.broken_here = self.broke_at == here;
                self.broke_at = here;
                self.fail(&reason);
            }
        }
    }

    fn fail(&mut self, reason: &str) {
        self.state = State::Failed(reason.to_string());
        self.out.push(Command::Close);
    }

    fn apply_intent(&mut self, now: Duration) {
        self.moved_at = now;
        match self.intent {
            Intent::Play => {
                self.state = if self.decoder_done {
                    State::Draining
                } else {
                    State::Playing
                };
                self.out.push(Command::Start);
            }
            Intent::Pause => {
                self.state = State::Paused;
                self.out.push(Command::Pause);
            }
        }
    }

    /// The timers: the watchdog while playing, the starvation limit while buffering.
    pub fn tick(&mut self, now: Duration) {
        match self.state {
            State::Playing | State::Draining
                if self.intent == Intent::Play && now.saturating_sub(self.moved_at) >= WATCHDOG =>
            {
                self.fail("stalled");
            }
            State::Buffering
                if self
                    .buffering_since
                    .is_some_and(|t| now.saturating_sub(t) >= STARVED) =>
            {
                self.fail("couldn't read the file");
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: VideoSessionId = VideoSessionId(7);
    const OTHER: VideoSessionId = VideoSessionId(8);

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// A session opened to play, prerolled and playing.
    fn playing() -> AudioSession {
        let mut a = AudioSession::open(ID, s(0), Intent::Play, s(0));
        a.take_commands();
        a.report(
            ID,
            Report::Prerolled {
                generation: 0,
                queued: true,
                finished: false,
            },
            ms(100),
        );
        assert_eq!(a.take_commands(), vec![Command::Start]);
        a
    }

    #[test]
    fn opens_prerolls_then_applies_the_intent() {
        let mut a = AudioSession::open(ID, s(3), Intent::Play, s(0));
        assert_eq!(
            a.take_commands(),
            vec![Command::Open {
                generation: 0,
                at: s(3)
            }]
        );
        assert_eq!(a.state(), &State::Opening);
        a.report(
            ID,
            Report::Prerolled {
                generation: 0,
                queued: true,
                finished: false,
            },
            ms(50),
        );
        assert_eq!(a.state(), &State::Playing);
        assert_eq!(a.take_commands(), vec![Command::Start]);

        let mut b = AudioSession::open(ID, s(0), Intent::Pause, s(0));
        b.take_commands();
        b.report(
            ID,
            Report::Prerolled {
                generation: 0,
                queued: true,
                finished: false,
            },
            ms(50),
        );
        assert_eq!(b.state(), &State::Paused);
        assert_eq!(b.take_commands(), vec![Command::Pause]);
    }

    #[test]
    fn only_an_end_that_was_played_to_counts_as_played_to() {
        let mut a = playing();
        a.report(ID, Report::DecoderFinished, s(5));
        assert!(!a.played_to_end(), "not yet heard");
        a.report(ID, Report::Drained, s(6));
        assert!(a.played_to_end());
        // Played again, it starts over.
        a.replay(s(7));
        assert!(!a.played_to_end());

        // A seek to the end is not.
        let mut b = playing();
        b.set_duration(Some(s(10)));
        b.seek(s(10), s(1));
        let generation = b.generation();
        b.report(
            ID,
            Report::SeekLanded {
                generation,
                queued: false,
            },
            s(1),
        );
        assert_eq!(b.state(), &State::Ended);
        assert!(!b.played_to_end());

        // Nor a failure.
        let mut c = playing();
        c.report(
            ID,
            Report::Error {
                reason: "broken".into(),
            },
            s(1),
        );
        assert!(!c.played_to_end());

        // A track with nothing in it goes by as played.
        let mut d = AudioSession::open(ID, s(0), Intent::Play, s(0));
        let empty = Report::Prerolled {
            generation: 0,
            queued: false,
            finished: true,
        };
        d.report(ID, empty, ms(10));
        assert!(d.played_to_end());
    }

    #[test]
    fn nothing_decoded_is_ended_at_once() {
        let mut a = AudioSession::open(ID, s(0), Intent::Play, s(0));
        a.report(
            ID,
            Report::Prerolled {
                generation: 0,
                queued: false,
                finished: true,
            },
            ms(10),
        );
        assert_eq!(a.state(), &State::Ended);
    }

    #[test]
    fn a_short_track_that_finished_in_preroll_drains() {
        let mut a = AudioSession::open(ID, s(0), Intent::Play, s(0));
        a.report(
            ID,
            Report::Prerolled {
                generation: 0,
                queued: true,
                finished: true,
            },
            ms(10),
        );
        assert_eq!(a.state(), &State::Draining);
        a.report(ID, Report::Drained, ms(400));
        assert_eq!(a.state(), &State::Ended);
    }

    #[test]
    fn play_and_pause_change_only_the_intent_while_opening() {
        let mut a = AudioSession::open(ID, s(0), Intent::Play, s(0));
        a.take_commands();
        a.pause();
        a.play(ms(1));
        a.pause();
        assert_eq!(a.take_commands(), vec![], "nothing to do until it's open");
        a.report(
            ID,
            Report::Prerolled {
                generation: 0,
                queued: true,
                finished: false,
            },
            ms(30),
        );
        assert_eq!(a.state(), &State::Paused, "the last intent wins");
    }

    #[test]
    fn a_seek_while_opening_is_held_and_the_newest_wins() {
        let mut a = AudioSession::open(ID, s(0), Intent::Play, s(0));
        a.take_commands();
        a.seek(s(10), ms(1));
        a.seek(s(20), ms(2));
        assert_eq!(a.position(), s(20));
        assert_eq!(a.take_commands(), vec![], "the open isn't invalidated");
        a.report(
            ID,
            Report::Prerolled {
                generation: 0,
                queued: true,
                finished: false,
            },
            ms(40),
        );
        assert_eq!(a.state(), &State::Seeking);
        assert_eq!(
            a.take_commands(),
            vec![Command::Seek {
                generation: 1,
                to: s(20)
            }]
        );
        a.report(
            ID,
            Report::SeekLanded {
                generation: 1,
                queued: true,
            },
            ms(60),
        );
        assert_eq!(a.state(), &State::Playing);
    }

    #[test]
    fn a_superseded_seek_completion_is_ignored() {
        let mut a = playing();
        a.seek(s(10), s(1));
        a.seek(s(30), s(1));
        a.take_commands();
        a.report(
            ID,
            Report::SeekLanded {
                generation: 1,
                queued: true,
            },
            s(1),
        );
        assert_eq!(a.state(), &State::Seeking, "generation 1 was superseded");
        a.report(
            ID,
            Report::SeekLanded {
                generation: 2,
                queued: true,
            },
            s(1),
        );
        assert_eq!(a.state(), &State::Playing);
        assert_eq!(a.position(), s(30));
    }

    #[test]
    fn reports_for_another_session_are_ignored() {
        let mut a = playing();
        a.report(OTHER, Report::Error { reason: "x".into() }, s(1));
        a.report(OTHER, Report::Heard { position: s(99) }, s(1));
        assert_eq!(a.state(), &State::Playing);
        assert_ne!(a.position(), s(99));
    }

    #[test]
    fn a_straggler_position_during_a_seek_is_ignored() {
        let mut a = playing();
        a.report(ID, Report::Heard { position: s(5) }, s(5));
        a.seek(s(60), s(5));
        a.report(ID, Report::Heard { position: s(5) }, s(5));
        assert_eq!(a.position(), s(60));
    }

    #[test]
    fn pause_then_play() {
        let mut a = playing();
        a.pause();
        assert_eq!(a.state(), &State::Paused);
        assert_eq!(a.take_commands(), vec![Command::Pause]);
        a.play(s(2));
        assert_eq!(a.state(), &State::Playing);
        assert_eq!(a.take_commands(), vec![Command::Start]);
        assert!(a.is_playing());
    }

    #[test]
    fn buffering_then_refilled_follows_the_intent() {
        let mut a = playing();
        a.report(ID, Report::Underrun, s(1));
        assert_eq!(a.state(), &State::Buffering);
        assert!(!a.is_playing(), "the clock stands still");
        a.report(ID, Report::Refilled, s(2));
        assert_eq!(a.state(), &State::Playing);
    }

    #[test]
    fn buffering_with_no_data_fails_after_ten_seconds() {
        let mut a = playing();
        a.report(ID, Report::Underrun, s(1));
        a.tick(s(10));
        assert_eq!(a.state(), &State::Buffering);
        a.tick(s(11));
        assert_eq!(a.state(), &State::Failed("couldn't read the file".into()));
        assert!(a.take_commands().contains(&Command::Close));
    }

    #[test]
    fn plays_to_the_end_by_draining() {
        let mut a = playing();
        a.set_duration(Some(s(30)));
        a.report(ID, Report::Heard { position: s(29) }, s(29));
        a.report(ID, Report::DecoderFinished, s(29));
        assert_eq!(a.state(), &State::Draining);
        assert!(a.is_playing());
        a.report(ID, Report::Drained, s(30));
        assert_eq!(a.state(), &State::Ended);
        // Replay opens again at 0, playing, with a new generation.
        a.replay(s(31));
        assert_eq!(a.state(), &State::Opening);
        assert_eq!(
            a.take_commands().last(),
            Some(&Command::Open {
                generation: 1,
                at: s(0)
            })
        );
        // A late report from the old open is ignored.
        a.report(
            ID,
            Report::Prerolled {
                generation: 0,
                queued: true,
                finished: false,
            },
            s(31),
        );
        assert_eq!(a.state(), &State::Opening);
    }

    #[test]
    fn pausing_while_draining_stays_draining() {
        let mut a = playing();
        a.report(ID, Report::DecoderFinished, s(1));
        a.take_commands();
        a.pause();
        assert_eq!(a.state(), &State::Draining);
        assert_eq!(a.take_commands(), vec![Command::Pause]);
        assert!(!a.is_playing());
        a.play(s(3));
        assert_eq!(a.take_commands(), vec![Command::Start]);
        // A drained report while paused in Draining still ends it once heard.
        a.report(ID, Report::Drained, s(4));
        assert_eq!(a.state(), &State::Ended);
    }

    #[test]
    fn a_seek_past_the_end_ends_there_without_advancing() {
        let mut a = playing();
        a.set_duration(Some(s(30)));
        a.seek(s(40), s(1));
        assert_eq!(a.position(), s(30), "clamped to the length");
        a.report(
            ID,
            Report::SeekLanded {
                generation: 1,
                queued: false,
            },
            s(1),
        );
        assert_eq!(a.state(), &State::Ended);
        assert_eq!(a.position(), s(30));
    }

    #[test]
    fn a_seek_from_ended_replays_from_there() {
        let mut a = playing();
        a.report(ID, Report::DecoderFinished, s(1));
        a.report(ID, Report::Drained, s(2));
        a.take_commands();
        a.seek(s(10), s(3));
        assert_eq!(
            a.take_commands(),
            vec![Command::Open {
                generation: 1,
                at: s(10)
            }]
        );
    }

    #[test]
    fn the_watchdog_fails_a_stalled_clock_only_while_meaning_to_play() {
        let mut a = playing();
        a.report(ID, Report::Heard { position: ms(500) }, s(1));
        a.tick(s(5));
        assert_eq!(a.state(), &State::Playing);
        a.tick(s(6));
        assert_eq!(a.state(), &State::Failed("stalled".into()));

        let mut b = playing();
        b.pause();
        b.tick(s(60));
        assert_eq!(b.state(), &State::Paused, "a paused clock isn't stalled");
    }

    #[test]
    fn a_moving_clock_keeps_the_watchdog_away() {
        let mut a = playing();
        for t in 1..20 {
            a.report(ID, Report::Heard { position: s(t) }, s(t));
            a.tick(s(t));
        }
        assert_eq!(a.state(), &State::Playing);
    }

    #[test]
    fn a_lost_device_or_an_error_fails_the_session() {
        let mut a = playing();
        a.report(ID, Report::DeviceLost, s(1));
        assert!(matches!(a.state(), State::Failed(_)));
        let mut b = playing();
        b.report(
            ID,
            Report::Error {
                reason: "corrupt".into(),
            },
            s(1),
        );
        assert_eq!(b.state(), &State::Failed("corrupt".into()));
        b.replay(s(2));
        assert_eq!(b.state(), &State::Opening, "retry");
    }

    #[test]
    fn stop_is_terminal_and_late_reports_find_nothing() {
        let mut a = playing();
        a.stop();
        assert_eq!(a.take_commands(), vec![Command::Close]);
        a.report(ID, Report::Heard { position: s(9) }, s(9));
        a.report(
            ID,
            Report::Prerolled {
                generation: 0,
                queued: true,
                finished: false,
            },
            s(9),
        );
        a.play(s(9));
        a.seek(s(1), s(9));
        assert_eq!(a.state(), &State::Stopped);
        assert_eq!(a.take_commands(), vec![], "no command after Close");
        a.stop();
        assert_eq!(a.take_commands(), vec![], "Close once");
    }

    /// Headphones that were unplugged for too long, say. A podcast doesn't begin again for that.
    #[test]
    fn after_a_failure_it_goes_on_where_it_was() {
        let opened_at = |a: &mut AudioSession| {
            a.take_commands().into_iter().find_map(|c| match c {
                Command::Open { at, .. } => Some(at),
                _ => None,
            })
        };
        let mut a = playing();
        a.set_duration(Some(s(3600)));
        a.report(ID, Report::Heard { position: s(1500) }, s(1500));
        a.report(ID, Report::DeviceLost, s(1505));
        a.take_commands();
        a.replay(s(1510));
        assert_eq!((opened_at(&mut a), a.position()), (Some(s(1500)), s(1500)));
        // Still nothing to hear it on, as often as P is pressed.
        for t in 1511..1514 {
            a.report(ID, Report::DeviceLost, s(t));
            a.take_commands();
            a.replay(s(t));
            assert_eq!(opened_at(&mut a), Some(s(1500)));
        }
        // An error is something else. Once more from there, and then that place may be what's broken.
        a.report(
            ID,
            Report::Error {
                reason: "corrupt".into(),
            },
            s(1520),
        );
        a.take_commands();
        a.replay(s(1521));
        assert_eq!(opened_at(&mut a), Some(s(1500)));
        a.report(
            ID,
            Report::Error {
                reason: "corrupt".into(),
            },
            s(1522),
        );
        a.take_commands();
        a.replay(s(1523));
        assert_eq!(opened_at(&mut a), Some(Duration::ZERO));
        // And at its end, it's from the start as always.
        let mut a = playing();
        a.set_duration(Some(s(30)));
        a.report(ID, Report::Heard { position: s(29) }, s(29));
        a.report(ID, Report::DecoderFinished, s(29));
        a.report(ID, Report::Drained, s(30));
        assert_eq!(a.state(), &State::Ended);
        a.take_commands();
        a.replay(s(31));
        assert_eq!(opened_at(&mut a), Some(Duration::ZERO));
    }
}
