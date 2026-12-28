//! **Zooming into a recording's waveform** (task #326): the `AppCore` half of [`crate::waveform::zoom`]. The wheel, a pinch
//! and two small buttons zoom, and dragging the waveform moves the place that's played. There's no view of its own that
//! could be somewhere else than the sound.
//!
//! A shell draws a [`WaveformStrip`] once and then only moves it, by what [`AppCore::waveform_view`] says. Zoomed in,
//! the strip is a few views wide, so it lasts for a while.

use super::waveform::REACH;
use super::*;
use crate::settings::SoundPicture;
use crate::waveform::paint::{paint, Ink};
use crate::waveform::zoom::{times, View, Zoom};

/// The strip goes on for so many views on each side.
const BESIDE: f64 = 1.0;
/// A button's press.
const STEP: f64 = 2.0;
/// One notch of a wheel, and a point of a swipe up or down.
const NOTCH: f64 = 1.4;
const SWIPED: f64 = 1.0032;
/// The pointer moves this far, in points, before a press is a drag.
const DRAG: f32 = 3.0;
/// A gesture of two fingers has ended when nothing has come for so long. Nobody says so.
const SWIPE_ENDS: Duration = Duration::from_millis(180);
/// Zoomed out, a touch isn't meant as a zoom before it's this much of one.
const MEANT: f64 = 1.08;
/// The way back is offered for so long, after a jump that's at least so far.
const BACK: Duration = Duration::from_secs(12);
const FAR: Duration = Duration::from_secs(5);
/// Room for the buttons on the right, and for the way back on the left.
const BUTTONS: f32 = 90.0;
const WAY_BACK: f32 = 150.0;

/// What a shell draws, and only draws again when the number is another one. In points from its left edge.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WaveformStrip {
    /// 0 is for none.
    pub key: u64,
    pub width: f32,
    /// One for every pixel from left to right: how high its peak and its loudness are, from 0 to 1, or -1 where the
    /// song hasn't been read yet.
    pub columns: Vec<[f32; 2]>,
    /// Where chapters begin. The first one's start says nothing.
    pub marks: Vec<f32>,
    /// Zoomed in: the times to write below it, and where their middles are.
    pub times: Vec<(f32, String)>,
    /// In seconds.
    from: f64,
    across: f64,
}

/// Where the strip is now, and what's around it. In points from the waveform's left edge.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WaveformView {
    /// The strip's left edge.
    pub strip: f32,
    /// The line for the place, if there's one to show.
    pub line: Option<f32>,
    /// The strip goes to the left by so much in a second, until something else is said.
    pub speed: f32,
    pub zoomed: bool,
    /// The buttons: whether they can be seen, and whether there's more to see closer up.
    pub buttons: bool,
    pub closer: bool,
    /// They're beside the waveform, and in a narrow window on top of it.
    pub beside: bool,
    /// "Back to 42:10", or nothing.
    pub back: Option<String>,
}

/// What a strip was made of.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Made {
    news: u64,
    pixels: usize,
    across: Option<f64>,
    length: Duration,
}

#[derive(Clone, Copy, Debug)]
struct Grab {
    /// In points, and in seconds of the recording.
    x: f32,
    at: f64,
    moved: bool,
}

/// Two fingers on a trackpad.
#[derive(Clone, Copy, Debug)]
struct Swipe {
    /// It slides the waveform. Otherwise it zooms. One doesn't become the other on the way.
    sideways: bool,
    /// What it has come to while it was still too little to zoom in.
    gathered: f64,
    ends: Instant,
}

#[derive(Debug, Default)]
pub struct WaveformZoom {
    zoom: Zoom,
    /// Of this recording. Another one begins zoomed out.
    of: Option<crate::waveform::Song>,
    strip: WaveformStrip,
    made: Option<Made>,
    /// One more with each strip.
    strips: u64,
    grab: Option<Grab>,
    /// Where it was dragged to, for a recording that isn't playing yet.
    dragged: Option<f64>,
    swipe: Option<Swipe>,
    /// The pointer is on it or on its buttons.
    near: bool,
    /// Where it was before a jump, and until when to offer that.
    back: Option<(Duration, Instant)>,
    /// Where it was when the knob or the waveform was grabbed.
    held_from: Option<Duration>,
}

impl AppCore {
    /// A closer look needs the finer data, and there's none for a spectrogram.
    fn can_zoom_waveform(&self) -> bool {
        let song = self.displayed_item.map(|i| (self.content_gen, i));
        let wave = song.and_then(|s| self.waveform.wave(s));
        self.settings.sound_picture != SoundPicture::Spectrogram
            && wave.is_some_and(|w| w.form.closer().is_some())
            && self.waveform_seconds() > 0.0
    }

    /// How long the recording is.
    fn waveform_seconds(&self) -> f64 {
        let wave = self.displayed_item.map(|i| (self.content_gen, i));
        let wave = wave.and_then(|s| self.waveform.wave(s));
        let read = || wave.map_or(0.0, |w| w.total as f64 / f64::from(w.rate.max(1)));
        self.song_length().map_or_else(read, |l| l.as_secs_f64())
    }

    /// The place that's played, or that it was dragged to.
    fn waveform_place(&self, now: Instant) -> f64 {
        let dragged = self.waveform_zoom.dragged;
        let playing = || self.audio_here().map(|a| a.place_now(now).as_secs_f64());
        dragged.or_else(playing).unwrap_or(0.0)
    }

    fn zoom_view(&self, now: Instant) -> View {
        let place = self.waveform_place(now);
        self.waveform_zoom.zoom.view(place, self.waveform_seconds())
    }

    /// The strip to draw. Another one has another key.
    pub fn waveform_strip(&self) -> &WaveformStrip {
        // Until the next tick it may still be another recording's.
        static NONE: WaveformStrip = WaveformStrip {
            key: 0,
            width: 0.0,
            columns: Vec::new(),
            marks: Vec::new(),
            times: Vec::new(),
            from: 0.0,
            across: 0.0,
        };
        let song = self.displayed_item.map(|i| (self.content_gen, i));
        if self.waveform_zoom.of == song {
            &self.waveform_zoom.strip
        } else {
            &NONE
        }
    }

    /// The strip on `rows` pixels, a pixel wide for each column, for the part that's played or for what's to come. The
    /// colored waveform has colors of its own, and otherwise it's in the shell's `color`, with the peaks and the loudness
    /// as `strong` as that says.
    pub fn waveform_picture(
        &self,
        rows: usize,
        played: bool,
        (color, strong): ([u8; 3], [f32; 2]),
        dark: bool,
    ) -> Vec<u8> {
        /// Of the colored one, what's over steps back.
        const OVER: f32 = 0.38;
        let own = self.waveform_colors(dark);
        let height = self.waveform_frame().map_or(1.0, |f| f.height);
        let [peaks, levels] = match (own.is_empty(), played) {
            (true, _) => strong,
            (false, false) => [0.45, 1.0],
            (false, true) => [0.45 * OVER, OVER],
        };
        let ink = Ink {
            colors: if own.is_empty() { vec![color] } else { own },
            peaks,
            levels,
        };
        // Half a point up and down at least.
        let least = 0.5 * rows as f32 / height;
        paint(&self.waveform_strip().columns, rows, least, &ink)
    }

    /// Where it goes.
    pub fn waveform_view(&self, now: Instant) -> WaveformView {
        let Some(frame) = self.waveform_frame() else {
            return WaveformView::default();
        };
        let state = &self.waveform_zoom;
        let (strip, view) = (&state.strip, self.zoom_view(now));
        let zoomed = state.zoom.is_in();
        let width = f64::from(frame.width);
        let points = |seconds: f64| (seconds / view.across.max(1e-9) * width) as f32;
        let whole = strip.across == 0.0;
        let rests = state.zoom.is_moving() || state.grab.is_some_and(|g| g.moved);
        let speed = self.audio_here().map_or(0.0, |a| a.pace());
        let zooms = self.can_zoom_waveform();
        let back = state.back.filter(|b| now < b.1);
        WaveformView {
            strip: if whole {
                0.0
            } else {
                points(strip.from - view.from)
            },
            line: (self.audio_bar().is_some() || zoomed || state.zoom.is_moving())
                .then_some((view.line * width) as f32),
            speed: if zoomed && !rests {
                points(f64::from(speed))
            } else {
                0.0
            },
            zoomed,
            buttons: zooms && (zoomed || state.near),
            closer: state.zoom.can_go_closer(self.waveform_seconds()),
            beside: self.waveform_has_sides(&frame),
            back: back.map(|b| format!("Back to {}", crate::video::format_video_duration(b.0))),
        }
    }

    fn waveform_has_sides(&self, frame: &WaveformFrame) -> bool {
        let window = self.viewport.width as f32 / self.viewport.scale_factor.max(0.1);
        window >= frame.width + 2.0 * WAY_BACK
    }

    /// Look after the zoom of the song on screen, and make a strip when there's none for what's in view. Says whether
    /// something is to be drawn, and when to look again.
    pub(super) fn tick_waveform_zoom(&mut self, now: Instant) -> (bool, Option<Instant>) {
        let song = self.displayed_item.map(|i| (self.content_gen, i));
        let frame = self.waveform_frame();
        let song = song.filter(|_| frame.is_some());
        if self.waveform_zoom.of != song {
            self.waveform_zoom = WaveformZoom {
                of: song,
                strips: self.waveform_zoom.strips,
                ..Default::default()
            };
        }
        let Some((frame, song)) = frame.zip(song) else {
            return (false, None);
        };
        let mut news = false;
        if self.waveform_zoom.zoom.is_in() && !self.can_zoom_waveform() {
            self.waveform_zoom.zoom = Zoom::default();
            news = true;
        }
        if let Some(swipe) = self.waveform_zoom.swipe.take_if(|s| now >= s.ends) {
            if swipe.sideways {
                self.waveform_let_go();
            }
        }
        if self.waveform_zoom.back.is_some_and(|b| now >= b.1) {
            self.waveform_zoom.back = None;
            news = true;
        }
        let length = self.waveform_seconds();
        let was_moving = self.waveform_zoom.zoom.is_moving();
        let moving = self.waveform_zoom.zoom.step(now, length);
        news |= was_moving;
        news |= self.make_waveform_strip(now, &frame, song);
        let next = [
            moving.then_some(now),
            self.waveform_zoom.swipe.map(|s| s.ends),
            self.waveform_zoom.back.map(|b| b.1),
            self.next_waveform_strip(now),
        ];
        (news, next.into_iter().flatten().min())
    }

    /// When the view comes to the strip's end.
    fn next_waveform_strip(&self, now: Instant) -> Option<Instant> {
        let (strip, view) = (&self.waveform_zoom.strip, self.zoom_view(now));
        let speed = f64::from(self.audio_here()?.pace());
        if strip.across == 0.0 || speed <= 0.0 {
            return None;
        }
        let left = strip.from + strip.across - (view.from + view.across);
        // A tenth of a view before, so nobody sees it.
        let left = (left - view.across * 0.1).max(0.0);
        Some(now + Duration::from_secs_f64((left / speed).min(3600.0)))
    }

    fn make_waveform_strip(
        &mut self,
        now: Instant,
        frame: &WaveformFrame,
        song: crate::waveform::Song,
    ) -> bool {
        let Some((wave, pixels)) = self.waveform.wave(song).zip(self.waveform_pixels()) else {
            return false;
        };
        let zoom = &self.waveform_zoom.zoom;
        let view = self.zoom_view(now);
        let length = self.waveform_seconds();
        let close = wave
            .form
            .closer()
            .filter(|_| zoom.is_in() || zoom.is_moving());
        let made = Made {
            news: self.waveform.news(),
            pixels,
            across: close.map(|_| view.across),
            length: Duration::from_secs_f64(length),
        };
        let old = &self.waveform_zoom.strip;
        let (from, to) = (view.from.max(0.0), (view.from + view.across).min(length));
        let edge = view.across * 0.05;
        let covers = made.across.is_none()
            || (old.from <= (from - edge).max(0.0)
                && old.from + old.across >= (to + edge).min(length));
        if self.waveform_zoom.made == Some(made) && covers {
            return false;
        }
        let point = frame.width / pixels.max(1) as f32;
        let mut strip = WaveformStrip::default();
        if let Some(close) = close {
            let column = view.across / pixels.max(1) as f64;
            // While it's still moving, the next picture has another one.
            let more = if zoom.is_moving() { 0.06 } else { BESIDE } * view.across;
            let first = ((view.from - more) / column).floor().max(0.0) as usize;
            let end = (view.from + view.across + more).min(length);
            let count = ((end / column).ceil() as usize).saturating_sub(first);
            let bars = close.bars(first, count, column * f64::from(wave.rate));
            strip.columns = crate::waveform::heights_in(&bars, wave.form.highest());
            strip.from = first as f64 * column;
            strip.across = count as f64 * column;
        } else {
            strip.columns = crate::waveform::heights(&wave.form.bars(pixels, wave.total));
        }
        strip.width = strip.columns.len() as f32 * point;
        let (from, across) = match made.across {
            Some(_) => (strip.from, strip.across),
            None => (0.0, length),
        };
        let x = |at: f64| ((at - from) / across.max(1e-9)) as f32 * strip.width;
        let on = 0.0..=strip.width;
        let starts = self.video_chapters().iter().map(|c| c.start.as_secs_f64());
        let marks = starts.filter(|s| *s > 0.0).map(|s| x(s.min(length)));
        strip.marks = marks.filter(|m| on.contains(m)).collect();
        if zoom.is_in() {
            let (mut at, step) = times(from, view.across, f64::from(frame.width));
            while at as f64 <= from + across && strip.width > 0.0 {
                let time = crate::video::format_video_duration(Duration::from_secs(at));
                strip.times.push((x(at as f64), time));
                at += step;
            }
        }
        self.waveform_zoom.strips += 1;
        strip.key = self.waveform_zoom.strips;
        self.waveform_zoom.strip = strip;
        self.waveform_zoom.made = Some(made);
        true
    }

    /// The part of the recording that the strip shows, in frames, and how many are in view. `None` for all of it.
    pub(super) fn waveform_strip_part(&self) -> Option<(f64, f64, f64)> {
        let song = self.displayed_item.map(|i| (self.content_gen, i))?;
        let rate = f64::from(self.waveform.wave(song)?.rate);
        let strip = &self.waveform_zoom.strip;
        let view = self.waveform_zoom.made?.across?;
        let to = strip.from + strip.across;
        Some((strip.from * rate, to * rate, view * rate))
    }

    /// Where the pointer is on the waveform: how far along, which may be past its ends, and whether it's on it.
    pub(super) fn waveform_pointer(&self) -> Option<(f32, bool)> {
        let ([x, y], frame) = self.last_cursor.zip(self.waveform_frame())?;
        let scale = self.viewport.scale_factor.max(0.1);
        let (w, h) = (self.viewport.width as f32, self.viewport.height as f32);
        let along = (x - w / 2.0) / scale / frame.width + 0.5;
        let above = (h - y) / scale - frame.bottom;
        let high = (-REACH..=frame.height + REACH).contains(&above);
        Some((along, high && (0.0..=1.0).contains(&along)))
    }

    /// The pointer moved, and with it what's shown beside the waveform.
    pub(super) fn waveform_hover(&mut self) {
        let near = self.waveform_pointer().is_some_and(|(along, on)| {
            let Some(frame) = self.waveform_frame() else {
                return false;
            };
            let Some([_, y]) = self.last_cursor else {
                return false;
            };
            let scale = self.viewport.scale_factor.max(0.1);
            let above = (self.viewport.height as f32 - y) / scale - frame.bottom;
            let high = (-REACH..=frame.height + REACH).contains(&above);
            let beside = (along - 1.0) * frame.width;
            on || high && self.waveform_has_sides(&frame) && (0.0..=BUTTONS).contains(&beside)
        });
        if near != self.waveform_zoom.near {
            self.waveform_zoom.near = near;
            self.emit_panels_changed();
        }
    }

    pub(super) fn waveform_is_zoomed(&self) -> bool {
        self.waveform_zoom.zoom.is_in()
    }

    /// Whether it has been pressed, and whether it's being dragged by now.
    pub(super) fn waveform_grabbed(&self) -> Option<bool> {
        self.waveform_zoom.grab.map(|g| g.moved)
    }

    fn zoom_waveform(&mut self, factor: f64) {
        let length = self.waveform_seconds();
        self.waveform_zoom.zoom.by(factor, length);
        self.waveform_zoom.grab = None;
        self.emit_panels_changed();
    }

    /// The minus and the plus.
    pub fn waveform_zoom_by_button(&mut self, closer: bool) {
        if self.can_zoom_waveform() {
            self.zoom_waveform(if closer { STEP } else { 1.0 / STEP });
        }
    }

    /// A shell may have told the time a while ago.
    fn at_this_moment(&self) -> Instant {
        self.now.max(Instant::now())
    }

    /// The gesture of two fingers that's going on, or a new one.
    fn waveform_gesture(&mut self, sideways: bool) -> Swipe {
        let now = self.at_this_moment();
        let going = self.waveform_zoom.swipe.filter(|s| now < s.ends);
        let mut swipe = going.unwrap_or(Swipe {
            sideways,
            gathered: 1.0,
            ends: now,
        });
        swipe.ends = now + SWIPE_ENDS;
        self.waveform_zoom.swipe = Some(swipe);
        swipe
    }

    /// Two fingers zoom by `factor`. Nothing happens for a touch that's too little to be meant.
    fn waveform_zoom_by_touch(&mut self, factor: f64) {
        let swipe = self.waveform_gesture(false);
        if swipe.sideways {
            return;
        }
        let all = swipe.gathered * factor;
        if self.waveform_is_zoomed() {
            self.zoom_waveform(factor);
        } else if all >= MEANT {
            self.zoom_waveform(all);
        } else if let Some(swipe) = &mut self.waveform_zoom.swipe {
            swipe.gathered = all.max(1.0);
        }
    }

    /// A wheel or two fingers over the waveform are for it. Up is closer, and sideways slides it, once it's zoomed in.
    pub(super) fn waveform_scroll(&mut self, delta: &contract::ScrollDelta) -> bool {
        use contract::ScrollDelta;
        if !self.waveform_takes_gestures() {
            return false;
        }
        let scale = f64::from(self.viewport.scale_factor.max(0.1));
        match *delta {
            ScrollDelta::Lines { x, y } => {
                let notches = f64::from(y).clamp(-3.0, 3.0);
                if notches != 0.0 {
                    self.zoom_waveform(NOTCH.powf(notches));
                } else if self.waveform_is_zoomed() && self.waveform_gesture(true).sideways {
                    self.waveform_swipe(f64::from(x) * 30.0);
                }
            }
            ScrollDelta::Pixels { x, y } => {
                let swipe = self.waveform_gesture(x.abs() > y.abs());
                if swipe.sideways && self.waveform_is_zoomed() {
                    self.waveform_swipe(f64::from(x) / scale);
                } else if !swipe.sideways && y != 0.0 {
                    let points = (f64::from(y) / scale).clamp(-120.0, 120.0);
                    self.waveform_zoom_by_touch(SWIPED.powf(points));
                }
            }
        }
        true
    }

    /// The pointer is on it, and it can be zoomed.
    pub(super) fn waveform_takes_gestures(&self) -> bool {
        self.waveform_pointer().is_some_and(|p| p.1) && self.can_zoom_waveform()
    }

    /// The same for a pinch. `factor` is more than 1 for closer.
    pub(super) fn waveform_pinch(&mut self, factor: f32) -> bool {
        let mine = self.waveform_takes_gestures();
        if mine {
            self.waveform_zoom_by_touch(f64::from(factor.clamp(0.2, 5.0)));
        }
        mine
    }

    /// Two taps with two fingers: all of it again.
    pub(super) fn waveform_double_tap(&mut self) -> bool {
        if !self.waveform_takes_gestures() || !self.waveform_is_zoomed() {
            return false;
        }
        let length = self.waveform_seconds();
        self.waveform_zoom.zoom.out(length);
        self.emit_panels_changed();
        true
    }

    fn waveform_swipe(&mut self, points: f64) {
        let Some(frame) = self.waveform_frame() else {
            return;
        };
        let now = self.at_this_moment();
        let (place, length) = (self.waveform_place(now), self.waveform_seconds());
        let across = self.zoom_view(now).across;
        let to = place - points / f64::from(frame.width) * across;
        self.waveform_carry(to.clamp(0.0, length));
    }

    /// The waveform is moved to `to` and still held. The sound goes there once it's let go.
    fn waveform_carry(&mut self, to: f64) {
        let length = self.waveform_seconds();
        self.waveform_zoom.zoom.stay();
        let waits = self.audio_bar().is_none() || self.is_parked();
        if waits || length <= 0.0 {
            self.waveform_zoom.dragged = Some(to);
        } else {
            self.audio_seek_fraction((to / length) as f32, true);
        }
        self.emit_panels_changed();
    }

    /// The sound goes to where the waveform has been moved.
    fn waveform_let_go(&mut self) {
        let dragged = self.waveform_zoom.dragged.take();
        match dragged.zip(self.displayed_item) {
            Some((to, item)) => self.audio_go_to(item, Duration::from_secs_f64(to)),
            None => self.audio_drop_knob(),
        }
        self.emit_panels_changed();
    }

    /// Zoomed in, a press may become a drag, so nothing happens yet.
    pub(super) fn waveform_grab(&mut self) -> bool {
        let Some((along, true)) = self.waveform_pointer() else {
            return false;
        };
        let Some(frame) = self.waveform_frame().filter(|_| self.waveform_is_zoomed()) else {
            return false;
        };
        let view = self.zoom_view(self.at_this_moment());
        // A finger that comes down stops what was still sliding.
        if self.waveform_zoom.swipe.take().is_some_and(|s| s.sideways) {
            self.waveform_let_go();
        }
        self.waveform_zoom.grab = Some(Grab {
            x: along * frame.width,
            at: view.from + f64::from(along) * view.across,
            moved: false,
        });
        true
    }

    /// The pointer moved while it's grabbed. Whether it's grabbed at all.
    pub(super) fn waveform_pull(&mut self) -> bool {
        let Some(((along, _), mut grab)) = self.waveform_pointer().zip(self.waveform_zoom.grab)
        else {
            return false;
        };
        let width = self.waveform_frame().map_or(1.0, |f| f.width);
        grab.moved |= (along * width - grab.x).abs() > DRAG;
        self.waveform_zoom.grab = Some(grab);
        if grab.moved {
            let length = self.waveform_seconds();
            let zoom = &self.waveform_zoom.zoom;
            let to = zoom.dragged(grab.at, f64::from(along), length);
            self.waveform_carry(to);
        }
        true
    }

    /// The button came up: the end of a drag, or a click on that place. Whether it was grabbed.
    pub(super) fn waveform_drop(&mut self) -> bool {
        let Some(grab) = self.waveform_zoom.grab.take() else {
            return false;
        };
        if grab.moved {
            self.waveform_let_go();
        } else if let Some(item) = self.displayed_item {
            let to = grab.at.clamp(0.0, self.waveform_seconds());
            let place = self.waveform_place(self.at_this_moment());
            self.waveform_zoom.zoom.slide(to - place);
            self.audio_go_to(item, Duration::from_secs_f64(to));
            self.emit_panels_changed();
        }
        true
    }

    /// Somebody holds the knob or the waveform, and the sound is at `place`.
    pub(super) fn hold_place(&mut self, place: Duration) {
        self.waveform_zoom.held_from.get_or_insert(place);
    }

    /// The sound goes from `place` to `to` because somebody chose that. It may have been a slip, so there's a way back.
    pub(super) fn left_place(&mut self, place: Duration, to: Duration) {
        let now = self.at_this_moment();
        let place = self.waveform_zoom.held_from.take().unwrap_or(place);
        // While looking around, it's still the first place.
        let place = match self.waveform_zoom.back {
            Some((first, until)) if now < until => first,
            _ => place,
        };
        self.waveform_zoom.back = (place.abs_diff(to) >= FAR).then_some((place, now + BACK));
        self.emit_panels_changed();
    }

    /// "Back to 42:10".
    pub fn waveform_go_back(&mut self) {
        let Some(((to, _), item)) = self.waveform_zoom.back.take().zip(self.displayed_item) else {
            return;
        };
        let place = self.waveform_place(self.at_this_moment());
        self.waveform_zoom.zoom.slide(to.as_secs_f64() - place);
        self.audio_go_to(item, to);
        // That was the way back, and not a new jump.
        self.waveform_zoom.back = None;
        self.emit_panels_changed();
    }
}

#[cfg(all(test, feature = "ffprobe"))]
mod tests {
    use super::super::audio_play::tests::{effects, sample};
    use super::super::waveform::tests::{long_song, read};
    use super::*;
    use crate::video::AudioClockState;
    use contract::{CoreEvent, ScrollDelta};

    struct Rig {
        core: AppCore,
        now: Instant,
        _on: crate::audio::Forced,
        _dir: tempfile::TempDir,
    }

    /// A minute of sound, read and on screen, and played from 20 seconds on if `playing`.
    fn rig(playing: bool) -> Rig {
        let (on, dir, mut core) = long_song(60);
        core.content_top_inset = 0;
        (core.viewport.width, core.viewport.height) = (2560, 1640);
        let now = core.now + Duration::from_secs(1);
        core.now = now;
        read(&mut core, now, false);
        let mut rig = Rig {
            core,
            now,
            _on: on,
            _dir: dir,
        };
        if playing {
            rig.core.audio_go_to(0, Duration::from_secs(20));
            let id = rig.core.audio_bar().unwrap().session.0;
            rig.core
                .audio_track_duration(id, Some(Duration::from_secs(60)));
            rig.hear(20.0);
        }
        rig.settle();
        rig
    }

    impl Rig {
        /// The pointer, along the waveform from 0 to 1, and in points above its bottom.
        fn point(&mut self, along: f32, up: f32) {
            let frame = self.core.waveform_frame().unwrap();
            let port = self.core.viewport;
            let x = port.width as f32 / 2.0 + (along - 0.5) * frame.width * port.scale_factor;
            let y = port.height as f32 - (frame.bottom + up) * port.scale_factor;
            self.core.handle(CoreEvent::PointerMoved { x, y });
        }

        fn wheel(&mut self, notches: f32) {
            let lines = ScrollDelta::Lines { x: 0.0, y: notches };
            self.core.handle(CoreEvent::Scroll(lines));
        }

        /// The player says that it plays there.
        fn hear(&mut self, at: f64) {
            effects(&mut self.core);
            self.core.now = self.now;
            let id = self.core.audio_bar().unwrap().session;
            let said = sample(id, AudioClockState::Playing, at);
            self.core.audio_clock(said);
        }

        /// Until nothing moves by itself any more.
        fn settle(&mut self) {
            for _ in 0..100 {
                self.now += Duration::from_millis(16);
                self.core.now = self.now;
                self.core.tick_waveform_zoom(self.now);
                if !self.core.waveform_zoom.zoom.is_moving() {
                    return;
                }
            }
            panic!("it never settles");
        }

        /// What's in view, from and to, by where the strip is.
        fn seen(&self) -> (f64, f64) {
            let (strip, view) = (self.core.waveform_strip(), self.view());
            let width = f64::from(self.core.waveform_frame().unwrap().width);
            let across = self.core.zoom_view(self.now).across;
            let from = strip.from - f64::from(view.strip) / width * across;
            (from, from + across)
        }

        fn view(&self) -> WaveformView {
            self.core.waveform_view(self.now)
        }

        fn place(&self) -> f64 {
            self.core
                .audio_bar()
                .map_or(-1.0, |b| b.position.as_secs_f64())
        }
    }

    fn near(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05
    }

    #[test]
    fn the_wheel_zooms_in_on_the_place() {
        let mut rig = rig(true);
        let whole = rig.core.waveform_strip().clone();
        let width = rig.core.waveform_frame().unwrap().width;
        assert!((whole.width - width).abs() < 1.0 && whole.times.is_empty());
        let line = rig.view().line.unwrap();
        assert!((line - width / 3.0).abs() < 1.0, "{line}");
        // Beside it, the wheel is for the cover.
        rig.point(0.5, 200.0);
        rig.wheel(1.0);
        assert!(!rig.view().zoomed && !rig.view().buttons);
        rig.point(0.9, 20.0);
        assert!(rig.view().buttons, "the pointer is there");
        rig.wheel(-1.0);
        assert!(!rig.view().zoomed, "there's no further out");
        rig.wheel(1.0);
        rig.settle();
        // The first notch is half of it, wherever the pointer is.
        let view = rig.view();
        assert!(view.zoomed && view.closer);
        assert_eq!(view.line, Some(width / 2.0));
        assert!(near(rig.seen(), (5.0, 35.0)), "{:?}", rig.seen());
        for _ in 0..9 {
            rig.wheel(1.0);
        }
        rig.settle();
        assert!(!rig.view().closer);
        assert!(near(rig.seen(), (15.0, 25.0)), "{:?}", rig.seen());
        let strip = rig.core.waveform_strip();
        // A view more on both sides, in the same steps.
        assert!((strip.width - 3.0 * width).abs() < 3.0, "{}", strip.width);
        assert!((strip.columns.len() as f32 - 2.0 * strip.width).abs() < 3.0);
        let times: Vec<&str> = strip.times.iter().map(|t| &*t.1).collect();
        assert_eq!(times[..3], ["0:06", "0:08", "0:10"]);
        assert!((strip.times[1].0 - strip.times[0].0 - width / 5.0).abs() < 0.1);
        // 80 samples of sound and 80 of silence can't be told apart in a minute, but here they can.
        let least = |c: &[[f32; 2]]| c.iter().map(|c| c[1]).fold(1.0, f32::min);
        let (all, close) = (least(&whole.columns), least(&strip.columns));
        assert!(all > 0.6 && close < 0.1, "{all} {close}");
        rig.point(0.5, 300.0);
        assert!(rig.view().buttons, "the way out is always there");
        // Chapters are where they begin, and those outside aren't there.
        let mark = |s| blaze_decode::chapters::Chapter::new(Duration::from_secs(s), "");
        let mut details = crate::app_core::ItemDetails::ready(0, Vec::new());
        details.track = Some(crate::track_details::Track {
            chapters: [mark(0), mark(22), mark(59)].into(),
            ..Default::default()
        });
        rig.core.exif_cache.insert(0, details);
        rig.core.waveform_zoom.made = None;
        rig.core.tick_waveform_zoom(rig.now);
        let strip = rig.core.waveform_strip();
        assert_eq!(strip.marks.len(), 1);
        let two = strip.times.iter().find(|t| t.1 == "0:22").unwrap();
        assert!((strip.marks[0] - two.0).abs() < 0.01);
        // The next recording begins zoomed out.
        rig.core.displayed_item = Some(1);
        rig.core.tick_waveform(rig.now, false);
        rig.core.displayed_item = Some(0);
        rig.core.tick_waveform(rig.now, false);
        assert!(!rig.view().zoomed);
        assert_eq!(rig.core.waveform_strip().columns, whole.columns);
    }

    /// Moving on doesn't make another strip for a good while, and then in time.
    #[test]
    fn a_strip_lasts() {
        let mut rig = rig(true);
        rig.core.waveform_zoom_by_button(true);
        rig.core.waveform_zoom_by_button(true);
        rig.core.waveform_zoom_by_button(true);
        rig.settle();
        assert!(near(rig.seen(), (15.0, 25.0)), "{:?}", rig.seen());
        let (mut keys, mut last) = (Vec::new(), rig.view().strip);
        for tenth in 1..=250 {
            rig.now += Duration::from_millis(100);
            let at = 20.0 + f64::from(tenth) * 0.1;
            rig.hear(at);
            rig.core.tick_waveform_zoom(rig.now);
            let (strip, view) = (rig.core.waveform_strip(), rig.view());
            let seen = rig.seen();
            assert!(near(seen, (at - 5.0, at + 5.0)), "{at}: {seen:?}");
            assert!(strip.from <= seen.0 && strip.from + strip.across >= seen.1.min(60.0) - 0.01);
            assert_eq!(view.line, Some(320.0));
            if keys.last() == Some(&strip.key) {
                // A tenth of a second is 6.4 points here, and the shell is told so.
                assert!(
                    (last - view.strip - 6.4).abs() < 0.1,
                    "{last} {}",
                    view.strip
                );
                assert!((view.speed - 64.0).abs() < 0.1, "{}", view.speed);
            } else {
                keys.push(strip.key);
            }
            last = view.strip;
        }
        assert!((3..=4).contains(&keys.len()), "{keys:?}");
    }

    #[test]
    fn dragging_it_moves_the_place() {
        let mut rig = rig(true);
        for _ in 0..3 {
            rig.core.waveform_zoom_by_button(true);
        }
        rig.settle();
        rig.point(0.8, 20.0);
        let cursor = |rig: &Rig| rig.core.waveform_cursor();
        assert_eq!(cursor(&rig), Some(contract::CursorKind::Grab));
        effects(&mut rig.core);
        rig.core.set_dragging(true);
        assert_eq!(rig.place(), 20.0, "it may become a drag");
        rig.point(0.3, 20.0);
        assert_eq!(cursor(&rig), Some(contract::CursorKind::Grabbing));
        assert!((rig.place() - 25.0).abs() < 0.01, "{}", rig.place());
        // What was grabbed at 23 seconds is under the pointer, and stays there beyond the edge.
        rig.core.tick_waveform_zoom(rig.now);
        assert!(near(rig.seen(), (20.0, 30.0)), "{:?}", rig.seen());
        rig.point(-0.2, 400.0);
        assert!((rig.place() - 30.0).abs() < 0.01);
        assert!(rig.core.waveform_is_held() && !rig.core.dragging);
        // The sound only goes there when it's let go.
        let seeks = |rig: &mut Rig| {
            let all = effects(&mut rig.core).into_iter();
            all.filter(|e| matches!(e, contract::CoreEffect::SeekVideoAudio { .. }))
                .count()
        };
        assert_eq!(seeks(&mut rig), 0);
        rig.core.set_dragging(false);
        assert_eq!(seeks(&mut rig), 1);
        assert!((rig.place() - 30.0).abs() < 0.01);
        assert_eq!(rig.view().back.as_deref(), Some("Back to 0:20"));
        rig.hear(30.0);
        // Two fingers sideways do the same, and nobody says when they're lifted.
        rig.point(0.5, 20.0);
        let swipe = ScrollDelta::Pixels { x: -256.0, y: 3.0 };
        rig.core.handle(CoreEvent::Scroll(swipe));
        assert!((rig.place() - 32.0).abs() < 0.01, "{}", rig.place());
        assert_eq!(seeks(&mut rig), 0);
        rig.now += SWIPE_ENDS;
        rig.core.tick_waveform_zoom(rig.now);
        assert_eq!(seeks(&mut rig), 1);
        rig.hear(32.0);
        // A hand that slides also goes up a little, and that's no zoom.
        let across = |rig: &Rig| rig.core.zoom_view(rig.now).across;
        for (x, y) in [(-64.0, 0.0), (-2.0, 40.0), (-128.0, -9.0)] {
            rig.core
                .handle(CoreEvent::Scroll(ScrollDelta::Pixels { x, y }));
        }
        rig.settle();
        assert_eq!(across(&rig), 10.0);
        assert!((rig.place() - 33.52).abs() < 0.02, "{}", rig.place());
        // Not past the end.
        rig.core.set_dragging(true);
        rig.point(-50.0, 20.0);
        rig.core.set_dragging(false);
        assert_eq!(rig.place(), 60.0);
    }

    #[test]
    fn a_click_goes_there_and_back_goes_back() {
        let mut rig = rig(true);
        rig.core.waveform_zoom_by_button(true);
        rig.settle();
        assert_eq!(rig.view().back, None);
        rig.point(0.9, 20.0);
        rig.core.set_dragging(true);
        // A hand is never quite still.
        rig.point(0.901, 21.0);
        rig.core.set_dragging(false);
        assert!((rig.place() - 32.0).abs() < 0.05, "{}", rig.place());
        rig.core.tick_waveform_zoom(rig.now);
        assert!(rig.core.waveform_zoom.zoom.is_moving(), "it slides there");
        rig.settle();
        assert!(near(rig.seen(), (17.0, 47.0)), "{:?}", rig.seen());
        assert_eq!(rig.view().back.as_deref(), Some("Back to 0:20"));
        // Looking around some more, it's still about where it was first.
        rig.core.audio_seek_fraction(0.9, false);
        assert_eq!(rig.view().back.as_deref(), Some("Back to 0:20"));
        rig.core.waveform_go_back();
        assert_eq!((rig.place(), rig.view().back), (20.0, None));
        // It's only there for a while, and not for a small step.
        rig.core.audio_seek_fraction(0.9, false);
        assert!(rig.view().back.is_some());
        let (_, wake) = rig.core.tick_waveform_zoom(rig.now);
        rig.now = wake.unwrap().max(rig.now + BACK);
        rig.core.now = rig.now;
        assert!(rig.core.tick_waveform_zoom(rig.now).0);
        assert_eq!(rig.view().back, None);
        rig.core.audio_seek_fraction(0.95, false);
        assert_eq!(rig.view().back, None);
    }

    /// Before it plays, it can be looked at as well, and it starts where it was dragged to.
    #[test]
    fn one_that_isnt_playing() {
        let mut rig = rig(false);
        assert_eq!(rig.view().line, None);
        for _ in 0..3 {
            rig.core.waveform_zoom_by_button(true);
        }
        rig.settle();
        assert!(near(rig.seen(), (-5.0, 5.0)), "{:?}", rig.seen());
        let strip = rig.view().strip;
        assert!(
            (strip - 320.0).abs() < 0.5,
            "it begins in the middle: {strip}"
        );
        rig.point(0.9, 20.0);
        rig.core.set_dragging(true);
        rig.point(0.2, 20.0);
        rig.core.tick_waveform_zoom(rig.now);
        assert!(near(rig.seen(), (2.0, 12.0)), "{:?}", rig.seen());
        assert!(rig.core.audio_bar().is_none());
        rig.core.set_dragging(false);
        let start = effects(&mut rig.core).into_iter().find_map(|e| match e {
            contract::CoreEffect::StartAudio { start, .. } => Some(start.as_secs_f64()),
            _ => None,
        });
        assert!((start.unwrap() - 7.0).abs() < 0.01, "{start:?}");
    }

    #[test]
    fn a_pinch_and_two_taps() {
        let mut rig = rig(true);
        rig.point(0.5, 20.0);
        let zoom = rig.core.view.zoom;
        // Two fingers that only rest there aren't meant to zoom.
        rig.core.handle(CoreEvent::Pinch { delta: 0.01 });
        rig.core.handle(CoreEvent::Pinch { delta: -0.01 });
        let swipe = |y| CoreEvent::Scroll(ScrollDelta::Pixels { x: 0.0, y });
        rig.core.handle(swipe(4.0));
        assert!(!rig.view().zoomed);
        for _ in 0..12 {
            rig.core.handle(CoreEvent::Pinch { delta: 0.02 });
        }
        rig.core.handle(CoreEvent::ZoomFling { v_log: 5.0 });
        rig.settle();
        assert!(rig.view().zoomed && rig.core.view.zoom == zoom);
        assert!(rig.core.zoom_inertia.is_none(), "the cover stays as it is");
        let across = |rig: &Rig| rig.core.zoom_view(rig.now).across;
        assert!(across(&rig) < 30.0, "{}", across(&rig));
        let before = across(&rig);
        rig.core.handle(CoreEvent::Pinch { delta: -0.05 });
        rig.settle();
        assert!(across(&rig) > before, "and out");
        rig.core.handle(CoreEvent::DoubleTap);
        rig.settle();
        assert!(!rig.view().zoomed);
        // A spectrogram has no closer look yet, so there it's all for the cover.
        rig.core.settings.sound_picture = SoundPicture::Spectrogram;
        rig.core.handle(CoreEvent::Pinch { delta: 0.1 });
        assert!(!rig.view().zoomed && !rig.view().buttons);
        assert_ne!(rig.core.view.zoom, zoom);
        // Changed while it's zoomed in, it's all there again.
        rig.core.settings.sound_picture = SoundPicture::Waveform;
        rig.core.waveform_zoom_by_button(true);
        assert!(rig.view().zoomed);
        rig.core.settings.sound_picture = SoundPicture::Spectrogram;
        rig.settle();
        assert!(!rig.view().zoomed);
    }

    #[test]
    fn the_buttons_come_with_the_pointer() {
        let mut rig = rig(true);
        assert!(!rig.view().buttons);
        rig.point(0.5, 20.0);
        assert!(rig.view().buttons && rig.view().beside);
        // On the way to them, and on them.
        rig.point(1.1, 20.0);
        assert!(rig.view().buttons);
        rig.point(1.3, 20.0);
        assert!(!rig.view().buttons);
        // In a narrow window they're on the waveform.
        rig.core.viewport.width = 1500;
        assert!(!rig.view().beside);
        rig.point(1.1, 20.0);
        assert!(!rig.view().buttons);
        rig.point(0.98, 20.0);
        assert!(rig.view().buttons);
    }
}
