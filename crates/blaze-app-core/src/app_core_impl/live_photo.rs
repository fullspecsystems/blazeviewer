//! **Live Photo motion through the video session** — the `AppCore` half of the route in
//! [`crate::animation::LiveRoute`] (task #216; plan `.taskmaster/docs/live-photo-video-route-plan.md`).
//!
//! `P` on a Live Photo plays its companion `.mov` through the regular `VideoSession`
//! ([`SessionClip::LivePhoto`]): bounded memory, the audio engine, HDR and the display fit.
//! The session stays keyed by the still's item; this file holds what makes it read as a
//! photo rather than a movie: when it may start, the revert to the still when it ends, and
//! the gate that keeps still presents from covering motion that is on screen. Frame-step
//! from the still keeps the animation path (scrub mode, `animation.rs`).

use super::*;
use crate::animation::LiveRoute;

/// How often a filling prepared session is polled. Short: it fills in tens of ms, and
/// polling stops once it is ready.
const PREPARE_POLL: Duration = Duration::from_millis(4);

/// How often a companion header read is checked for (it takes ~1 ms locally).
const FACTS_POLL: Duration = Duration::from_millis(16);
use crate::video::VideoSessionState;
use crate::video_session::SessionClip;

impl AppCore {
    /// Whether `P` on `item` should play its motion through the video session.
    pub(super) fn live_session_route(&mut self, item: usize) -> bool {
        self.live_route == LiveRoute::Session && self.live_motion_path(item).is_some()
    }

    /// Whether a Live Photo session may start for `item` now (plan §4.1): it is the displayed
    /// and target item with nothing pending that could pull it away or change it.
    pub(super) fn live_engagement_ok(&self, item: usize) -> bool {
        self.displayed_item == Some(item)
            && self.target_item == Some(item)
            && self.presented_epoch.is_some()
            && self.pending_delete.is_none()
            && self.pending_confirm_delete.is_none()
            && !self.quick_sort_queue.as_ref().is_some_and(|q| q.busy())
            && self.live_reland.is_none()
    }

    /// `P` on a session-route Live Photo: play, pause, replay or start, like a video,
    /// without the movie chrome.
    pub(super) fn live_photo_play_pause(&mut self, item: usize) {
        let existing = self
            .session_ref()
            .filter(|v| v.item == item && v.clip.is_live_photo())
            .map(|v| v.session.state());
        match existing {
            Some(VideoSessionState::Playing | VideoSessionState::Paused) => {
                self.video_play_pause(item);
            }
            Some(VideoSessionState::Ended) => {
                // Played muted, now unmuted: a fresh session, so the replay has sound.
                let silent = self.session_ref().is_some_and(|v| v.session.is_silent());
                if silent && !self.effective_mute() {
                    if let Some(motion) = self.live_motion_path(item) {
                        self.stop_video();
                        self.open_session_with(
                            item,
                            SessionClip::LivePhoto { motion },
                            None,
                            true,
                            false,
                        );
                        return;
                    }
                }
                if let Some(v) = self.session_mut() {
                    v.live_revert_at = None;
                }
                self.video_play_pause(item);
            }
            // Still opening or filling: `P` flips whether it plays once the first frame
            // lands, so `P,P` lands paused on that frame with no sound.
            Some(VideoSessionState::Opening | VideoSessionState::Buffering) => {
                if let Some(v) = self.session_mut() {
                    let play = !v.session.open_intent();
                    v.session.set_open_intent(play);
                }
            }
            Some(VideoSessionState::Seeking) => {}
            Some(VideoSessionState::Failed | VideoSessionState::Stopped) | None => {
                if !self.live_engagement_ok(item) {
                    return;
                }
                self.request_live_facts(item);
                if self.promote_prepared_live(item) {
                    return;
                }
                let Some(motion) = self.live_motion_path(item) else {
                    return;
                };
                self.stop_video();
                self.open_session_with(item, SessionClip::LivePhoto { motion }, None, true, false);
            }
        }
    }

    /// Read `item`'s companion header facts for Details (plan §4.7), off the event loop,
    /// once per deck. A no-op where there is no FFmpeg to read them with.
    pub(super) fn request_live_facts(&mut self, item: usize) {
        #[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
        {
            if self.live_facts.contains_key(&item)
                || self
                    .live_facts_job
                    .as_ref()
                    .is_some_and(|(i, _)| *i == item)
            {
                return;
            }
            let Some(motion) = self.live_motion_path(item) else {
                return;
            };
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let input = blaze_decode::VideoInput::Path(motion);
                let facts =
                    blaze_decode::ff_clip_facts(&input).map(|f| crate::animation::LiveFacts {
                        duration: f.duration,
                        fps: f.fps,
                        frames: f.frames,
                    });
                let _ = tx.send(facts);
            });
            self.live_facts_job = Some((item, rx));
        }
        #[cfg(not(any(feature = "ffvideo", all(windows, feature = "ffprobe"))))]
        {
            let _ = item;
        }
    }

    /// Pick up a finished header read; returns a short poll deadline while one runs.
    pub(super) fn tick_live_facts(&mut self, now: Instant) -> Option<Instant> {
        use std::sync::mpsc::TryRecvError;
        let (item, result) = {
            let (item, rx) = self.live_facts_job.as_ref()?;
            match rx.try_recv() {
                Ok(facts) => (*item, facts),
                Err(TryRecvError::Empty) => return Some(now + FACTS_POLL),
                Err(TryRecvError::Disconnected) => (*item, None),
            }
        };
        self.live_facts_job = None;
        if let Some(facts) = result {
            self.live_facts.insert(item, facts);
            if self.displayed_item == Some(item) {
                self.refresh_details_after_prep();
            }
        }
        None
    }

    /// Open `item`'s motion session ahead of `P` (plan §4.3): its producer fills the first
    /// frames and its audio player opens, but nothing plays or presents.
    pub(super) fn start_live_prepare(&mut self, item: usize) {
        #[cfg(any(windows, all(unix, feature = "ffvideo")))]
        {
            let Some(motion) = self.live_motion_path(item) else {
                return;
            };
            let fit = self.decode_fit();
            let content_gen = self.content_gen;
            let active =
                self.build_session(item, SessionClip::LivePhoto { motion }, None, true, false);
            self.prepared_live = Some(crate::video_session::PreparedLive {
                active,
                since: self.now,
                fit,
                content_gen,
                ready: false,
            });
        }
        #[cfg(not(any(windows, all(unix, feature = "ffvideo"))))]
        {
            let _ = item;
        }
    }

    /// Drive a prepared session until its head is queued, then leave it alone (no
    /// refresh-rate wakeups while parked). Returns a short poll deadline while it fills.
    pub(super) fn tick_live_prepare(&mut self, now: Instant) -> Option<Instant> {
        let muted = self.effective_mute();
        let (state, audio) = {
            let p = self.prepared_live.as_mut()?;
            if p.ready {
                return None;
            }
            let state = p.active.session.poll_prepare();
            // Its audio player opens now, paused, so `P` doesn't wait for it; muted, it
            // opens none (`play_silent`).
            let mut audio = None;
            if p.active.session.has_audio() == Some(true)
                && !p.active.audio_started
                && !p.active.session.is_silent()
            {
                if muted {
                    p.active.session.play_silent();
                } else if let Some(input) = p.active.media.get().cloned() {
                    p.active.audio_started = true;
                    audio = Some((input, p.active.session.id));
                }
            }
            if state == crate::video_session::PrepareState::Ready
                || (state == crate::video_session::PrepareState::Pending
                    && now.saturating_duration_since(p.since)
                        >= crate::video_session::PREPARE_GIVE_UP)
            {
                p.ready = true;
            }
            let state = if p.ready {
                crate::video_session::PrepareState::Ready
            } else {
                state
            };
            (state, audio)
        };
        if let Some((input, session_id)) = audio {
            self.effects.push(contract::CoreEffect::StartVideoAudio {
                initial_track: None,
                input,
                session_id,
                muted: false,
            });
        }
        match state {
            crate::video_session::PrepareState::Pending => Some(now + PREPARE_POLL),
            crate::video_session::PrepareState::Ready => None,
            crate::video_session::PrepareState::Failed => {
                let item = self.prepared_live.as_ref().map(|p| p.active.item);
                self.drop_prepared_live();
                // Silent: the user never asked. `P` tries once more and reports it.
                self.eager_prep_failed = item;
                None
            }
        }
    }

    /// Drop a prepared session: stop its producer and any audio player it opened.
    pub(super) fn drop_prepared_live(&mut self) {
        if let Some(mut p) = self.prepared_live.take() {
            p.active.session.stop();
            if p.active.audio_started {
                self.effects.push(contract::CoreEffect::StopVideoAudio);
            }
        }
    }

    /// `P` with a prepared session for `item`: move it into place and run the ordinary
    /// poll at once, which prerolls from the queued head. `false` when there is none that
    /// still fits (another item, fit or content, or prepared silent and now unmuted).
    fn promote_prepared_live(&mut self, item: usize) -> bool {
        let fits = self.prepared_live.as_ref().is_some_and(|p| {
            p.active.item == item
                && p.fit == self.decode_fit()
                && p.content_gen == self.content_gen
                && !(p.active.session.is_silent()
                    && p.active.session.has_audio() == Some(true)
                    && !self.effective_mute())
        });
        if !fits {
            self.drop_prepared_live();
            return false;
        }
        let Some(p) = self.prepared_live.take() else {
            return false;
        };
        self.stop_video();
        self.video = Some(crate::video_native::ActiveVideoBackend::Session(p.active));
        self.anim_hint_shown_for = Some(item);
        self.poll_video();
        self.draw();
        true
    }

    /// Motion of a Live Photo session is on screen for `item`: it has presented a frame and
    /// not failed or stopped.
    pub(super) fn live_motion_on_screen(&self, item: usize) -> bool {
        self.session_ref().is_some_and(|v| {
            v.item == item
                && v.clip.is_live_photo()
                && v.session.has_started()
                && !matches!(
                    v.session.state(),
                    VideoSessionState::Failed | VideoSessionState::Stopped
                )
        })
    }

    /// Whether a still present for `item` is allowed (plan §4.5): never over a Live Photo's
    /// motion while it owns the display. The revert's own re-land runs after the session
    /// stops, so it is never refused.
    pub(super) fn may_present_still(&self, item: usize) -> bool {
        let animation_shown = self.playback.is_some() && self.displayed_item == Some(item);
        let chapter = self.chapter_art.is_up(item);
        !animation_shown && !chapter && !self.live_motion_on_screen(item)
    }

    /// Arm the revert when a Live Photo session reaches its end (plan §4.4). Called from
    /// `poll_video` on every state change.
    pub(super) fn live_session_state_changed(&mut self, state: VideoSessionState) {
        let now = self.now;
        let Some(v) = self.session_mut().filter(|v| v.clip.is_live_photo()) else {
            return;
        };
        match state {
            VideoSessionState::Ended if v.live_revert_at.is_none() => {
                v.live_revert_at = Some(now + crate::engine::LIVE_REVERT_DELAY);
            }
            VideoSessionState::Ended => {}
            // Left the end (a step back, a replay): the deadline no longer applies.
            _ => v.live_revert_at = None,
        }
    }

    /// The revert tick (plan §4.4), run before slideshow eligibility so a synchronous
    /// re-land can't lose the slideshow's wake. Returns the deadline still pending.
    pub(super) fn tick_live_revert(&mut self, now: Instant) -> Option<Instant> {
        let displayed = self.displayed_item;
        let (item, at, ended) = {
            let v = self
                .session_ref()
                .filter(|v| v.clip.is_live_photo() && Some(v.item) == displayed)?;
            (
                v.item,
                v.live_revert_at?,
                v.session.state() == VideoSessionState::Ended,
            )
        };
        if !ended {
            if let Some(v) = self.session_mut() {
                v.live_revert_at = None;
            }
            return None;
        }
        if now < at {
            return Some(at);
        }
        self.end_live_session(item);
        None
    }

    /// Stop a Live Photo session and put the still back without navigating: the revert,
    /// a failure, or a file operation that keeps the item on screen.
    pub(super) fn end_live_session(&mut self, item: usize) {
        self.stop_video();
        if self.displayed_item == Some(item) {
            self.reland_current_still();
        }
    }

    /// Re-land the displayed still the way navigation lands an item (plan §4.4): mark it
    /// not shown, then try the resident and stashed representations, else request it and
    /// let the normal landing present it. Whatever was on screen (the last motion frame)
    /// stays until then. Never a decode on the event loop.
    pub fn reland_current_still(&mut self) {
        let Some(item) = self.displayed_item else {
            return;
        };
        // A stale resize hold would let a preview mark the item resolved without binding.
        self.resize_hold = None;
        self.presented_epoch = None;
        self.presented_kind = None;
        self.target_item = Some(item);
        self.live_reland = Some(item);
        let shown = self.try_present_fit_stash() || self.try_present_target();
        if !shown {
            self.request_prefetch();
        }
        self.draw();
    }

    /// The re-land completed: the still for `item` is bound again.
    pub(super) fn live_reland_landed(&mut self, item: usize) {
        if self.live_reland == Some(item) {
            self.live_reland = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;
    use crate::video::{SeekGeneration, VideoProducerEvent, VideoSessionId};
    use crate::video_native::ActiveVideoBackend;
    use crate::video_session::{ActiveVideo, VideoSession, VideoSessionIo};
    use blaze_decode::video::VideoColorInfo;

    const SID: VideoSessionId = VideoSessionId(41);

    /// A core showing item 0, a Live Photo, with a motion session for it fed by a fake
    /// producer. `frames` frames are delivered and polled, so it is playing.
    fn live_core(frames: u64) -> (AppCore, VideoSessionIo) {
        session_core(true, 100, 0, frames)
    }

    /// [`live_core`] for any clip: `live` picks a Live Photo or a movie session,
    /// `duration_ms` the clip length and `start_ms` the first frame's timestamp.
    fn session_core(
        live: bool,
        duration_ms: u64,
        start_ms: u64,
        frames: u64,
    ) -> (AppCore, VideoSessionIo) {
        let mut core = test_core();
        core.native_toast = true; // records toasts without a HUD to draw them
        core.live_route = LiveRoute::Session;
        let file = if live { "IMG_0001.HEIC" } else { "film.mp4" };
        core.source = crate::app_core_impl::test_support::photos_named(&[file]);
        core.live_motion_cache
            .insert(0, Some(std::path::PathBuf::from("IMG_0001.MOV")));
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        core.presented_epoch = Some(core.epoch);
        let (session, io) = VideoSession::new(SID, 4);
        let mut active = ActiveVideo::new(session, 0);
        if live {
            active.clip = SessionClip::LivePhoto {
                motion: std::path::PathBuf::from("IMG_0001.MOV"),
            };
        }
        core.video = Some(ActiveVideoBackend::Session(active));
        io.events
            .send(VideoProducerEvent::Opened {
                session_id: SID,
                duration: Some(Duration::from_millis(duration_ms)),
                width: 1,
                height: 1,
                has_audio: false,
                frame_bytes: 4,
            })
            .unwrap();
        for i in 0..frames {
            io.events
                .send(VideoProducerEvent::Frame(frame(start_ms + i * 33)))
                .unwrap();
        }
        core.poll_video();
        (core, io)
    }

    /// The fake producer's half of the credit protocol: one frame per credit granted,
    /// timestamps continuing from `next_ms`. Returns how many it sent.
    fn feed_credits(io: &VideoSessionIo, next_ms: &mut u64) -> usize {
        let mut sent = 0;
        while let Ok(msg) = io.msgs.try_recv() {
            if matches!(msg, crate::video::VideoProducerMsg::Credit) {
                io.events
                    .send(VideoProducerEvent::Frame(frame(*next_ms)))
                    .unwrap();
                *next_ms += 33;
                sent += 1;
            }
        }
        sent
    }

    fn frame(pts_ms: u64) -> blaze_decode::VideoFrame {
        blaze_decode::VideoFrame {
            session_id: SID,
            seek_generation: SeekGeneration::FIRST,
            pts: Duration::from_millis(pts_ms),
            width: 1,
            height: 1,
            format: blaze_decode::PixelFormat::Rgba8,
            pixels: vec![0; 4],
            color: VideoColorInfo::srgb(),
        }
    }

    fn state(core: &AppCore) -> Option<VideoSessionState> {
        core.video.as_ref().map(|v| v.state())
    }

    /// Plan §4.2: a Live Photo session is not a movie. No timeline, media keys, track
    /// menus or scrubber; Space keeps browsing; the toolbar still shows Pause.
    #[test]
    fn a_live_photo_session_shows_no_movie_chrome() {
        let (core, _io) = live_core(2);
        assert_eq!(state(&core), Some(VideoSessionState::Playing));
        assert!(core.live_session_shown());
        assert!(!core.video_showing());
        assert_eq!(core.media_session_id(), 0);
        assert_eq!(core.video_controls_session_id(), 0);
        assert!(
            !core.space_toggles_video(),
            "Space browses past a Live Photo"
        );
        assert!(core.video_progress_row().is_none());
        assert!(!core.video_session_active());
        assert!(
            core.video_shows_pause(),
            "the toolbar glyph follows the motion"
        );
        assert!(!core.displayed_is_video(), "no video help or track menus");
    }

    /// Plan §4.5: no still present over motion that is on screen; allowed once it stops.
    #[test]
    fn still_presents_wait_while_motion_is_on_screen() {
        let (mut core, _io) = live_core(2);
        assert!(!core.may_present_still(0));
        core.stop_video();
        assert!(core.may_present_still(0));
    }

    /// Plan §4.4: the end arms the revert; at the deadline the session stops and the
    /// still is re-landed the way navigation lands it (marked not shown, re-requested).
    #[test]
    fn the_end_arms_the_revert_and_puts_the_still_back() {
        let (mut core, io) = live_core(2);
        io.events
            .send(VideoProducerEvent::EndOfStream {
                session_id: SID,
                seek_generation: SeekGeneration::FIRST,
            })
            .unwrap();
        // Play through the two frames to the end.
        for _ in 0..20 {
            core.now += Duration::from_millis(40);
            core.poll_video();
        }
        assert_eq!(state(&core), Some(VideoSessionState::Ended));
        let at = core.session_ref().and_then(|v| v.live_revert_at);
        assert!(at.is_some(), "the end arms the revert");
        let at = at.unwrap();
        assert_eq!(
            core.tick_live_revert(at - Duration::from_millis(1)),
            Some(at)
        );
        assert!(core.video.is_some(), "not before the deadline");
        assert_eq!(core.tick_live_revert(at), None);
        assert!(core.video.is_none(), "the motion session stops");
        assert_eq!(core.target_item, Some(0));
        assert_eq!(core.live_reland, Some(0), "the still is being put back");
        assert!(!core.live_engagement_ok(0), "no new motion until it lands");
    }

    /// Plan §4.4: a step back from the end leaves `Ended`, so the deadline passes without a
    /// revert; a forward step at the end changes nothing and keeps it armed.
    #[test]
    fn a_step_back_from_the_end_cancels_the_revert() {
        let (mut core, io) = live_core(2);
        io.events
            .send(VideoProducerEvent::EndOfStream {
                session_id: SID,
                seek_generation: SeekGeneration::FIRST,
            })
            .unwrap();
        for _ in 0..20 {
            core.now += Duration::from_millis(40);
            core.poll_video();
        }
        assert_eq!(state(&core), Some(VideoSessionState::Ended));
        let at = core.session_ref().and_then(|v| v.live_revert_at).unwrap();
        core.frame_step(1);
        assert_eq!(state(&core), Some(VideoSessionState::Ended));
        assert!(core.session_ref().unwrap().live_revert_at.is_some());
        core.frame_step(-1);
        assert_ne!(state(&core), Some(VideoSessionState::Ended));
        assert_eq!(core.tick_live_revert(at), None);
        assert!(core.video.is_some(), "no revert after stepping back");
        assert!(core.session_ref().unwrap().live_revert_at.is_none());
    }

    /// A failed Live Photo session goes through common teardown, puts the still back
    /// and says so plainly.
    #[test]
    fn a_failed_live_photo_puts_the_still_back_and_says_so() {
        let (mut core, io) = live_core(0);
        io.events
            .send(VideoProducerEvent::Failed {
                session_id: SID,
                error: "decoder exploded".into(),
            })
            .unwrap();
        core.poll_video();
        assert!(core.video.is_none());
        assert_eq!(core.live_reland, Some(0));
        let toast = core.toast_native.as_ref().expect("a failure is reported");
        assert_eq!(toast.message, "Can't play this Live Photo");
    }

    /// A Live Photo always plays from the top: stopping it records no resume position,
    /// where a movie stopped at the same point does.
    #[test]
    fn a_live_photo_remembers_no_resume_position() {
        for live in [false, true] {
            let (mut core, _io) = session_core(live, 60_000, 20_000, 3);
            assert!(core.video.is_some());
            core.now += Duration::from_millis(20);
            core.stop_video();
            assert_eq!(
                core.video_resume.is_empty(),
                live,
                "a movie 20 s into 60 s resumes; a Live Photo never does"
            );
        }
    }

    /// Plan §4.1: nothing starts while the item could be pulled away or changed.
    #[test]
    fn p_waits_out_a_pending_delete() {
        let mut core = test_core();
        core.live_route = LiveRoute::Session;
        core.live_motion_cache
            .insert(0, Some(std::path::PathBuf::from("IMG_0001.MOV")));
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        core.presented_epoch = Some(core.epoch);
        assert!(core.live_engagement_ok(0));
        core.pending_delete = Some((core.now, 0));
        assert!(!core.live_engagement_ok(0));
        core.pending_delete = None;
        core.target_item = Some(1);
        assert!(!core.live_engagement_ok(0), "navigation pending");
    }

    /// A prepared session for item 0 fed by a fake producer (`has_audio` as given),
    /// installed in `prepared_live`, not in `video`.
    fn prepared_core(has_audio: bool) -> (AppCore, VideoSessionIo) {
        let mut core = test_core();
        core.native_toast = true;
        core.live_route = LiveRoute::Session;
        core.live_motion_cache
            .insert(0, Some(std::path::PathBuf::from("IMG_0001.MOV")));
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        core.presented_epoch = Some(core.epoch);
        let (session, io) = VideoSession::new(SID, 4);
        let mut active = ActiveVideo::new(session, 0);
        active.clip = SessionClip::LivePhoto {
            motion: std::path::PathBuf::from("IMG_0001.MOV"),
        };
        let _ = active
            .media
            .set(crate::video::VideoInput::Path("IMG_0001.MOV".into()));
        core.prepared_live = Some(crate::video_session::PreparedLive {
            active,
            since: core.now,
            fit: core.decode_fit(),
            content_gen: core.content_gen,
            ready: false,
        });
        io.events
            .send(VideoProducerEvent::Opened {
                session_id: SID,
                duration: Some(Duration::from_millis(100)),
                width: 1,
                height: 1,
                has_audio,
                frame_bytes: 4,
            })
            .unwrap();
        (core, io)
    }

    /// Drive a prepared session the way the producer would: frames only for credits.
    fn fill_prepared(core: &mut AppCore, io: &VideoSessionIo) {
        let mut next = 0;
        for _ in 0..6 {
            let now = core.now;
            core.tick_live_prepare(now);
            feed_credits(io, &mut next);
        }
    }

    /// Plan §4.3: a prepared session fills its head (one frame per credit) without
    /// playing, presenting or counting as a video, then stops asking to be polled.
    #[test]
    fn a_prepared_live_photo_fills_without_playing() {
        let (mut core, io) = prepared_core(false);
        let now = core.now;
        assert!(
            core.tick_live_prepare(now).is_some(),
            "polls until its head is queued"
        );
        let mut next = 0;
        assert!(feed_credits(&io, &mut next) >= 1, "credits are granted");
        fill_prepared(&mut core, &io);
        let p = core.prepared_live.as_ref().expect("still prepared");
        assert!(p.ready);
        assert_eq!(p.active.session.state(), VideoSessionState::Opening);
        assert!(!p.active.session.has_started(), "nothing presented");
        assert!(core.video.is_none(), "not a playing session");
        assert!(!core.live_session_shown());
        assert_eq!(core.tick_live_prepare(now), None, "no further polling");
        assert!(
            !core.work_pending(),
            "a ready preparation keeps nothing awake"
        );
    }

    /// `P` promotes the prepared session and it plays from its queued head at once.
    #[test]
    fn p_promotes_the_prepared_session() {
        let (mut core, io) = prepared_core(false);
        fill_prepared(&mut core, &io);
        assert!(core.prepared_live.as_ref().unwrap().ready);
        core.live_photo_play_pause(0);
        assert!(core.prepared_live.is_none());
        assert_eq!(state(&core), Some(VideoSessionState::Playing));
        assert!(core.live_session_shown());
    }

    /// Muted, a prepared Live Photo opens no audio player; with sound it opens one,
    /// paused, once, and waits for it to report ready.
    #[test]
    fn preparation_opens_audio_only_with_sound() {
        let starts = |core: &AppCore| {
            core.effects
                .iter()
                .filter(|e| matches!(e, contract::CoreEffect::StartVideoAudio { .. }))
                .count()
        };
        let (mut core, io) = prepared_core(true);
        core.launch.mute = Some(true);
        core.effects.clear();
        fill_prepared(&mut core, &io);
        assert_eq!(starts(&core), 0);
        assert!(core
            .prepared_live
            .as_ref()
            .unwrap()
            .active
            .session
            .is_silent());

        let (mut core, io) = prepared_core(true);
        core.launch.mute = Some(false);
        core.effects.clear();
        fill_prepared(&mut core, &io);
        assert_eq!(starts(&core), 1);
        assert!(
            !core.prepared_live.as_ref().unwrap().ready,
            "waits for the audio player to report ready"
        );
    }

    /// Navigating away drops a prepared session: its producer is told to stop and the
    /// audio player it opened is stopped.
    #[test]
    fn navigation_drops_the_prepared_session() {
        let (mut core, io) = prepared_core(true);
        core.launch.mute = Some(false);
        fill_prepared(&mut core, &io);
        assert!(core.prepared_live.as_ref().unwrap().active.audio_started);
        core.source = crate::app_core_impl::test_support::five_photos();
        core.playlist = blaze_core::Playlist::new(5, 0).with_cursor(0);
        core.effects.clear();
        core.advance(crate::Nav::Forward);
        assert!(core.prepared_live.is_none());
        assert!(core
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::StopVideoAudio)));
        let mut stopped = false;
        while let Ok(msg) = io.msgs.try_recv() {
            stopped |= matches!(msg, crate::video::VideoProducerMsg::Stop);
        }
        assert!(stopped, "the producer is told to stop");
    }

    /// Unmuting while a muted Live Photo plays doesn't open sound mid-play (it would start
    /// behind the picture); the next `P` after the end opens a fresh session that has it.
    #[test]
    fn unmuted_the_next_play_has_sound() {
        let (mut core, io) = live_core(2);
        {
            let v = core.session_mut().unwrap();
            v.session.force_has_audio_for_test(true);
            v.session.play_silent();
        }
        core.launch.mute = Some(false);
        core.effects.clear();
        core.apply_video_mute();
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::StartVideoAudio { .. })),
            "no audio player opens mid-play"
        );
        io.events
            .send(VideoProducerEvent::EndOfStream {
                session_id: SID,
                seek_generation: SeekGeneration::FIRST,
            })
            .unwrap();
        for _ in 0..20 {
            core.now += Duration::from_millis(40);
            core.poll_video();
        }
        assert_eq!(state(&core), Some(VideoSessionState::Ended));
        // Replay needs a real producer. The injected session above works on
        // builds without one, where the route selector keeps animation.
        #[cfg(any(windows, all(unix, feature = "ffvideo")))]
        {
            core.live_photo_play_pause(0);
            let v = core.session_ref().expect("a session plays again");
            assert_ne!(v.session.id, SID, "a fresh session, not a silent replay");
            assert!(!v.session.is_silent());
        }
    }

    /// A preparation that fails is dropped silently and not prepared again while parked.
    #[test]
    fn a_failed_preparation_is_not_retried() {
        let mut core = test_core();
        core.native_toast = true;
        core.live_route = LiveRoute::Session;
        core.live_motion_cache
            .insert(0, Some(std::path::PathBuf::from("IMG_0001.MOV")));
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        core.presented_epoch = Some(core.epoch);
        let (session, io) = VideoSession::new(SID, 4);
        let mut active = ActiveVideo::new(session, 0);
        active.clip = SessionClip::LivePhoto {
            motion: std::path::PathBuf::from("IMG_0001.MOV"),
        };
        core.prepared_live = Some(crate::video_session::PreparedLive {
            active,
            since: core.now,
            fit: core.decode_fit(),
            content_gen: core.content_gen,
            ready: false,
        });
        io.events
            .send(VideoProducerEvent::Failed {
                session_id: SID,
                error: "bad clip".into(),
            })
            .unwrap();
        let now = core.now;
        assert_eq!(core.tick_live_prepare(now), None);
        assert!(core.prepared_live.is_none());
        assert_eq!(core.eager_prep_failed, Some(0));
        assert!(core.toast_native.is_none(), "silent: the user never asked");
        core.last_present = Some(now);
        assert!(core
            .maybe_prepare_animation(now + Duration::from_secs(2))
            .is_none());
        assert!(
            core.prepared_live.is_none(),
            "not prepared again while parked"
        );
    }

    /// Plan §4.7: Details reads the companion's header facts while the session plays.
    #[test]
    fn details_show_the_clip_facts_during_playback() {
        let (mut core, _io) = live_core(2);
        core.live_facts.insert(
            0,
            crate::animation::LiveFacts {
                duration: Some(Duration::from_secs(3)),
                fps: 30.0,
                frames: Some(90),
            },
        );
        let rows = core.animation_rows(0);
        let value = |label: &str| {
            rows.iter().find_map(|r| match r {
                DetailRow::Pair { label: l, value } if l == label => Some(value.clone()),
                _ => None,
            })
        };
        assert_eq!(value("Live Photo").as_deref(), Some("90 frames"));
        assert_eq!(value("Frame Rate").as_deref(), Some("30.0 fps"));
        assert_eq!(value("Duration").as_deref(), Some("3.00 s"));
        assert!(value("Frame").is_some_and(|f| f.starts_with("about ")));
    }

    /// Plan §4.6: Copy and Export act on what is on screen: the motion frame from the
    /// companion clip while the session plays, the still while it is only prepared.
    #[test]
    fn capture_follows_what_is_on_screen() {
        let (mut core, _io) = live_core(2);
        let _ = core
            .session_mut()
            .unwrap()
            .media
            .set(crate::video::VideoInput::Path("IMG_0001.MOV".into()));
        match core.frame_target(0) {
            crate::frame_capture::FrameSource::Video {
                input: Some(crate::video::VideoInput::Path(path)),
                ..
            } => assert_eq!(path, std::path::PathBuf::from("IMG_0001.MOV")),
            _ => panic!("expected the motion frame from the companion clip"),
        }
        let (mut core, _io) = prepared_core(false);
        let now = core.now;
        core.tick_live_prepare(now);
        assert!(matches!(
            core.frame_target(0),
            crate::frame_capture::FrameSource::Still
        ));
    }

    /// Plan §4.3: a session-route Live Photo never decodes its whole clip ahead; after the
    /// dwell it prepares a session instead and keeps polling it until its head is queued.
    #[cfg(any(windows, all(unix, feature = "ffvideo")))]
    #[test]
    fn a_session_route_live_photo_skips_the_eager_prep() {
        let mut core = test_core();
        core.live_route = LiveRoute::Session;
        core.live_motion_cache
            .insert(0, Some(std::path::PathBuf::from("IMG_0001.MOV")));
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        core.presented_epoch = Some(core.epoch);
        core.last_present = Some(core.now);
        core.now += Duration::from_secs(2);
        let now = core.now;
        let wake = core.maybe_prepare_animation(now);
        assert!(core.anim_stream.is_none() && core.anim_decode.is_none());
        // There's no such film. Mostly nobody knows yet, but on a busy computer the thread that opens it can be quicker, and then the session is gone again.
        let failed = core.eager_prep_failed == Some(0);
        assert!(
            core.prepared_live.is_some() != failed,
            "a session is prepared instead"
        );
        assert!(
            wake.is_some() != failed,
            "and polled until its head is queued"
        );
    }
}
