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
                let Some(motion) = self.live_motion_path(item) else {
                    return;
                };
                self.stop_video();
                self.open_session_with(item, SessionClip::LivePhoto { motion }, None, true, false);
            }
        }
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
        !self.live_motion_on_screen(item)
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
        let mut core = test_core();
        core.native_toast = true; // records toasts without a HUD to draw them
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
        core.video = Some(ActiveVideoBackend::Session(active));
        io.events
            .send(VideoProducerEvent::Opened {
                session_id: SID,
                duration: Some(Duration::from_millis(100)),
                width: 1,
                height: 1,
                has_audio: false,
                frame_bytes: 4,
            })
            .unwrap();
        for i in 0..frames {
            io.events
                .send(VideoProducerEvent::Frame(frame(i * 33)))
                .unwrap();
        }
        core.poll_video();
        (core, io)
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

    /// Plan §4.4: leaving the end (a step back, a replay) drops the deadline; a no-op at
    /// the end keeps it.
    #[test]
    fn leaving_the_end_cancels_the_revert() {
        let (mut core, _io) = live_core(2);
        core.session_mut().unwrap().live_revert_at = Some(core.now);
        core.live_session_state_changed(VideoSessionState::Ended);
        assert!(core.session_ref().unwrap().live_revert_at.is_some());
        core.live_session_state_changed(VideoSessionState::Paused);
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

    /// A Live Photo always plays from the top: stopping it records no resume position.
    #[test]
    fn a_live_photo_remembers_no_resume_position() {
        let (mut core, _io) = live_core(2);
        core.now += Duration::from_millis(50);
        core.stop_video();
        assert!(core.video_resume.is_empty());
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

    /// Plan §4.3: a session-route Live Photo never decodes its whole clip ahead.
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
        let later = core.now + Duration::from_secs(2);
        assert!(core.maybe_prepare_animation(later).is_none());
        assert!(core.anim_stream.is_none() && core.anim_decode.is_none());
    }
}
