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
/// And there's a new one when less than this of a view is left.
const EDGE: f64 = 0.05;
/// A button's press.
const STEP: f64 = 2.0;
/// One notch of a wheel, and a point of a swipe up or down.
const NOTCH: f64 = 1.4;
const SWIPED: f64 = 1.0032;
/// The pointer moves this far, in points, before a press is a drag.
const DRAG: f32 = 3.0;
/// A gesture of two fingers has ended when nothing has come for so long, where nobody says so.
const SWIPE_ENDS: Duration = Duration::from_millis(180);
/// Zoomed out, a touch isn't meant as a zoom before it's this much of one.
const MEANT: f64 = 1.08;
/// While they're known to be down they may rest. But if nobody ever says that they've left, it ends as well.
const RESTS: Duration = Duration::from_secs(3);
/// Two fingers have to go so many points before it's clear where they're going.
const DECIDES: f64 = 8.0;
/// Up and down has to be so much more than sideways, once it's zoomed in: a slide always has some of it, and a pinch zooms too.
const UPRIGHT: f64 = 1.5;
/// A pinch may begin with a slide of so many points without anybody wanting one. After a longer one it's a pinch of its own.
const UNEVEN: f64 = 24.0;
/// Colors in a view. More than anyone can tell apart, and in between they're blended.
const COLORS: usize = 256;
/// The way back is offered for so long, after a jump that's at least so far.
const BACK: Duration = Duration::from_secs(12);
const FAR: Duration = Duration::from_secs(5);
/// Room for the buttons on the right, one above the other or side by side, and for the way back on the left.
const STACK: f32 = 48.0;
const ROW: f32 = 82.0;
const WAY_BACK: f32 = 116.0;
/// A waveform has to be so high for a stack of them.
const STACKS: f32 = 52.0;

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
    /// For the colored waveform: how high it sounds from left to right, evenly spread.
    pub(super) heights: Vec<f32>,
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
    /// The plus is above the minus. In a low window there's only room for them side by side.
    pub stacked: bool,
    /// "42:10", if there's a way back to it, and whether that's beside the waveform.
    pub back: Option<String>,
    pub back_beside: bool,
}

/// What a strip was made of.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Made {
    news: u64,
    pixels: usize,
    across: Option<f64>,
    length: Duration,
    /// Where the chapters begin, added up. They may come later than the waveform.
    chapters: u64,
    colored: bool,
}

#[derive(Clone, Copy, Debug)]
struct Grab {
    /// In points, and in seconds of the recording.
    x: f32,
    at: f64,
    moved: bool,
}

/// What two fingers on a trackpad do. One doesn't become the other on the way.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// They've hardly moved yet.
    Unclear,
    Slides,
    Zooms,
    Pinches,
    /// Sideways, with all of it in view.
    Nowhere,
}

/// Two fingers on a trackpad, from when they come down until the waveform doesn't glide any more.
#[derive(Clone, Copy, Debug)]
struct Swipe {
    way: Way,
    /// How far they've gone, in points.
    gone: [f64; 2],
    /// What it has come to while it was still too little to zoom in.
    gathered: f64,
    /// They're down, as far as the shell has said.
    down: bool,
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

fn buttons_room(frame: &WaveformFrame) -> f32 {
    if frame.height >= STACKS {
        STACK
    } else {
        ROW
    }
}

impl AppCore {
    /// Whether what's known of the zoom is about the recording on screen. After a step to another one it isn't, until the
    /// next tick.
    fn waveform_zoom_is_here(&self) -> bool {
        let song = self.displayed_item.map(|i| (self.content_gen, i));
        song.is_some() && self.waveform_zoom.of == song
    }

    /// How the recording on screen is zoomed.
    fn waveform_zoom_here(&self) -> Zoom {
        if self.waveform_zoom_is_here() {
            self.waveform_zoom.zoom
        } else {
            Zoom::default()
        }
    }

    /// Begin zoomed out, with `song`. No strip ever has the number of another one, since shells go by that.
    pub(super) fn forget_waveform_zoom(&mut self, song: Option<crate::waveform::Song>) {
        self.waveform_zoom = WaveformZoom {
            of: song,
            strips: self.waveform_zoom.strips,
            near: self.waveform_zoom.near,
            ..Default::default()
        };
    }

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
        let dragged = dragged.filter(|_| self.waveform_zoom_is_here());
        let playing = || self.audio_here().map(|a| a.place_now(now).as_secs_f64());
        dragged.or_else(playing).unwrap_or(0.0)
    }

    fn zoom_view(&self, now: Instant) -> View {
        let place = self.waveform_place(now);
        self.waveform_zoom_here()
            .view(place, self.waveform_seconds())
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
            heights: Vec::new(),
            from: 0.0,
            across: 0.0,
        };
        if self.waveform_zoom_is_here() {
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
        let (state, zoom) = (&self.waveform_zoom, self.waveform_zoom_here());
        let (strip, view) = (self.waveform_strip(), self.zoom_view(now));
        let zoomed = zoom.is_in();
        let width = f64::from(frame.width);
        let points = |seconds: f64| (seconds / view.across.max(1e-9) * width) as f32;
        let whole = strip.across == 0.0;
        let rests = zoom.is_moving() || self.waveform_is_carried();
        let speed = self.audio_here().map_or(0.0, |a| a.pace());
        let zooms = self.can_zoom_waveform();
        let back = state.back.filter(|b| now < b.1);
        let back = back.filter(|_| self.waveform_zoom_is_here());
        WaveformView {
            strip: if whole {
                0.0
            } else {
                points(strip.from - view.from)
            },
            line: (self.audio_bar().is_some() || zoomed || zoom.is_moving())
                .then_some((view.line * width) as f32),
            speed: if zoomed && !rests {
                points(f64::from(speed))
            } else {
                0.0
            },
            zoomed,
            buttons: zooms && (zoomed || state.near),
            closer: zoom.can_go_closer(self.waveform_seconds()),
            beside: self.waveform_has_room(&frame, buttons_room(&frame)),
            stacked: frame.height >= STACKS,
            back: back.map(|b| crate::video::format_video_duration(b.0)),
            back_beside: self.waveform_has_room(&frame, WAY_BACK),
        }
    }

    /// Whether there's a button beside the waveform right now.
    pub fn waveform_has_buttons(&self) -> bool {
        let view = self.waveform_view(self.at_this_moment());
        view.buttons || view.back.is_some()
    }

    /// Whether there's so much beside it.
    fn waveform_has_room(&self, frame: &WaveformFrame, room: f32) -> bool {
        let window = self.content_size().0 / self.viewport.scale_factor.max(0.1);
        window >= frame.width + 2.0 * room
    }

    /// Look after the zoom of the song on screen, and make a strip when there's none for what's in view. Says whether
    /// something is to be drawn, and when to look again.
    pub(super) fn tick_waveform_zoom(&mut self, now: Instant) -> (bool, Option<Instant>) {
        let song = self.displayed_item.map(|i| (self.content_gen, i));
        let frame = self.waveform_frame();
        let song = song.filter(|_| frame.is_some());
        if self.waveform_zoom.of != song {
            self.forget_waveform_zoom(song);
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
            if swipe.way == Way::Slides {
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
        let ends = strip.from + strip.across;
        if ends >= self.waveform_seconds() - 1e-6 {
            return None; // there's nothing after it
        }
        let left = ends - (view.from + view.across * (1.0 + EDGE));
        // A moment later, or it might be just too early and come again and again.
        let left = (left / speed).clamp(0.0, 3600.0) + 0.02;
        Some(now + Duration::from_secs_f64(left))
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
            chapters: self.video_chapters().iter().fold(0, |all, c| {
                all.wrapping_mul(31)
                    .wrapping_add(c.start.as_millis() as u64 + 1)
            }),
            colored: self.settings.sound_picture == SoundPicture::ColoredWaveform,
        };
        let old = &self.waveform_zoom.strip;
        let (from, to) = (view.from.max(0.0), (view.from + view.across).min(length));
        let edge = view.across * EDGE;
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
        if let Some(sound) = wave.spectrogram.as_ref().filter(|_| made.colored) {
            let rate = f64::from(wave.rate);
            strip.heights = if made.across.is_some() {
                let part = strip.across / view.across;
                let count = (part * COLORS as f64).ceil() as usize;
                let to = strip.from + strip.across;
                sound.heights_between(strip.from * rate, to * rate, count, view.across * rate)
            } else {
                sound.heights(wave.total, COLORS)
            };
        }
        self.waveform_zoom.strips += 1;
        strip.key = self.waveform_zoom.strips;
        self.waveform_zoom.strip = strip;
        self.waveform_zoom.made = Some(made);
        true
    }

    /// Where the pointer is on the waveform: how far along, which may be past its ends, and whether it's on it.
    pub(super) fn waveform_pointer(&self) -> Option<(f32, bool)> {
        let (at, frame) = self.last_cursor.zip(self.waveform_frame())?;
        let scale = self.viewport.scale_factor.max(0.1);
        let [x, y] = self.in_content(at);
        let (w, h) = self.content_size();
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
            let Some([_, y]) = self.last_cursor.map(|at| self.in_content(at)) else {
                return false;
            };
            let scale = self.viewport.scale_factor.max(0.1);
            let above = (self.content_size().1 - y) / scale - frame.bottom;
            let high = (-REACH..=frame.height + REACH).contains(&above);
            let beside = (along - 1.0) * frame.width;
            let room = buttons_room(&frame);
            on || high && self.waveform_has_room(&frame, room) && (0.0..=room).contains(&beside)
        });
        if near != self.waveform_zoom.near {
            self.waveform_zoom.near = near;
            self.emit_panels_changed();
        }
    }

    pub(super) fn waveform_is_zoomed(&self) -> bool {
        self.waveform_zoom_here().is_in()
    }

    /// Whether it has been pressed, and whether it's being dragged by now.
    pub(super) fn waveform_grabbed(&self) -> Option<bool> {
        self.waveform_zoom.grab.map(|g| g.moved)
    }

    fn zoom_waveform(&mut self, factor: f64) {
        // While it's held, the hand has it.
        if self.waveform_zoom.grab.is_some() || !self.waveform_zoom_is_here() {
            return;
        }
        let length = self.waveform_seconds();
        self.waveform_zoom.zoom.by(factor, length);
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
    fn waveform_gesture(&mut self) -> &mut Swipe {
        let now = self.at_this_moment();
        let old = self.waveform_zoom.swipe.take_if(|s| now >= s.ends);
        if old.is_some_and(|s| s.way == Way::Slides) {
            self.waveform_let_go(); // nothing has ticked since it ended
        }
        let mut swipe = self.waveform_zoom.swipe.unwrap_or(Swipe {
            way: Way::Unclear,
            gone: [0.0; 2],
            gathered: 1.0,
            down: false,
            ends: now,
        });
        swipe.ends = now + if swipe.down { RESTS } else { SWIPE_ENDS };
        self.waveform_zoom.swipe.insert(swipe)
    }

    /// The fingers came down or left, from a shell that's told. What comes in between is one movement, however long they rest.
    pub(super) fn waveform_touch(&mut self, touch: contract::Touch) {
        use contract::Touch;
        if touch != Touch::Lifted {
            // What was still gliding stops there.
            let old = self.waveform_zoom.swipe.take();
            if old.is_some_and(|s| s.way == Way::Slides) {
                self.waveform_let_go();
            }
        }
        match touch {
            Touch::Down if self.waveform_takes_gestures() => {
                self.waveform_gesture().down = true;
                self.waveform_gesture(); // and now it may rest
            }
            // It may glide on for a while, and the shell says when that's over. If it doesn't glide, nothing more comes.
            Touch::Lifted if self.waveform_zoom.swipe.is_some() => {
                let ends = self.at_this_moment() + SWIPE_ENDS;
                if let Some(swipe) = &mut self.waveform_zoom.swipe {
                    (swipe.down, swipe.ends) = (false, ends);
                }
            }
            _ => {}
        }
    }

    /// Two fingers zoom by `factor`. Nothing happens for a touch that's too little to be meant.
    fn waveform_zoom_by_touch(&mut self, factor: f64) {
        let zoomed = self.waveform_is_zoomed();
        let swipe = self.waveform_gesture();
        let all = swipe.gathered * factor;
        if zoomed {
            self.zoom_waveform(factor);
        } else if all >= MEANT {
            self.zoom_waveform(all);
        } else {
            swipe.gathered = all.max(1.0);
        }
    }

    /// Two fingers have gone by so many points. Where they've gone altogether says what it is, and not the first bit of it, or
    /// the two ways would get into each other's way.
    fn waveform_two_fingers(&mut self, by: [f64; 2]) {
        let zoomed = self.waveform_is_zoomed();
        let swipe = self.waveform_gesture();
        swipe.gone = [swipe.gone[0] + by[0], swipe.gone[1] + by[1]];
        let ([x, y], mut by) = (swipe.gone, by);
        if swipe.way == Way::Unclear {
            if x.hypot(y) < DECIDES {
                return;
            }
            swipe.way = match zoomed {
                true if y.abs() > x.abs() * UPRIGHT => Way::Zooms,
                true => Way::Slides,
                false if y.abs() > x.abs() => Way::Zooms,
                false => Way::Nowhere,
            };
            by = [x, y]; // with what has gathered, so it doesn't seem to stick
        }
        match swipe.way {
            Way::Slides => self.waveform_swipe(by[0]),
            Way::Zooms if by[1] != 0.0 => {
                self.waveform_zoom_by_touch(SWIPED.powf(by[1].clamp(-120.0, 120.0)));
            }
            _ => {}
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
                } else if x != 0.0 && self.waveform_is_zoomed() {
                    let points = f64::from(x) * 30.0;
                    let swipe = self.waveform_gesture();
                    swipe.way = Way::Slides;
                    swipe.gone[0] += points;
                    self.waveform_swipe(points);
                }
            }
            // One without any way comes when the fingers touch. It says nothing about where they'll go.
            ScrollDelta::Pixels { x: 0.0, y: 0.0 } => {}
            ScrollDelta::Pixels { x, y } => {
                self.waveform_two_fingers([f64::from(x) / scale, f64::from(y) / scale]);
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
            // Two fingers are never put down quite evenly, so a pinch may begin sideways. That wasn't meant.
            let swipe = *self.waveform_gesture();
            if swipe.way == Way::Slides && swipe.gone[0].abs() < UNEVEN {
                self.waveform_stay_here();
            } else if swipe.way == Way::Slides {
                self.waveform_let_go();
            }
            self.waveform_gesture().way = Way::Pinches;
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

    /// Back to where the sound is: the waveform wasn't meant to be moved.
    fn waveform_stay_here(&mut self) {
        self.waveform_zoom.dragged = None;
        self.waveform_zoom.held_from = None;
        self.audio_forget_knob();
        self.emit_panels_changed();
    }

    /// Whether the waveform is being moved, so that nobody else may let go of its place.
    pub(super) fn waveform_is_carried(&self) -> bool {
        let state = &self.waveform_zoom;
        self.waveform_zoom_is_here()
            && (state.grab.is_some_and(|g| g.moved)
                || state.swipe.is_some_and(|s| s.way == Way::Slides))
    }

    /// The sound goes to where the waveform has been moved.
    fn waveform_let_go(&mut self) {
        if !self.waveform_zoom_is_here() {
            // It was another recording's, and that's gone.
            self.waveform_zoom.dragged = None;
            return;
        }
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
        let swipe = self.waveform_zoom.swipe.take();
        if swipe.is_some_and(|s| s.way == Way::Slides) {
            self.waveform_let_go();
        }
        self.waveform_zoom.grab = Some(Grab {
            x: along * frame.width,
            at: view.from + f64::from(along) * view.across,
            moved: false,
        });
        true
    }

    /// A press while it's on its way out: what's under the pointer, and it's all there at once.
    pub(super) fn waveform_pressed_on_the_way_out(&mut self) -> Option<Duration> {
        let zoom = self.waveform_zoom_here();
        let (along, on) = self.waveform_pointer()?;
        if !on || zoom.is_in() || !zoom.is_moving() {
            return None;
        }
        let view = self.zoom_view(self.at_this_moment());
        let at = view.from + f64::from(along) * view.across;
        self.waveform_zoom.zoom = Zoom::default();
        Some(Duration::from_secs_f64(
            at.clamp(0.0, self.waveform_seconds()),
        ))
    }

    /// The pointer moved while it's grabbed. Whether it's grabbed at all.
    pub(super) fn waveform_pull(&mut self) -> bool {
        let grab = self.waveform_zoom.grab;
        let grab = grab.filter(|_| self.waveform_zoom_is_here());
        let Some(((along, _), mut grab)) = self.waveform_pointer().zip(grab) else {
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
        if !self.waveform_zoom_is_here() {
            self.waveform_let_go(); // pressed on another one
        } else if grab.moved {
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
        let back = self.waveform_zoom.back.take();
        let back = back.filter(|_| self.waveform_zoom_is_here());
        let Some(((to, _), item)) = back.zip(self.displayed_item) else {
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
    use contract::{CoreEvent, ScrollDelta, Touch};

    struct Rig {
        core: AppCore,
        now: Instant,
        _on: crate::audio::Forced,
        _dir: tempfile::TempDir,
    }

    /// A minute of sound, read and on screen, and played from 20 seconds on if `playing`.
    fn rig(playing: bool) -> Rig {
        let (on, dir, mut core) = long_song(60);
        core.content_insets = Default::default();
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
        assert_eq!(rig.view().back.as_deref(), Some("0:20"));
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
        assert_eq!(rig.view().back.as_deref(), Some("0:20"));
        // Looking around some more, it's still about where it was first.
        rig.core.audio_seek_fraction(0.9, false);
        assert_eq!(rig.view().back.as_deref(), Some("0:20"));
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

    /// On the way out it's all of it already, but what's under the pointer counts, not where that will be.
    #[test]
    fn a_click_on_the_way_out() {
        let mut rig = rig(true);
        rig.core.waveform_zoom_by_button(true);
        rig.settle();
        rig.core.waveform_zoom_by_button(false);
        for _ in 0..3 {
            rig.now += Duration::from_millis(16);
            rig.core.now = rig.now;
            rig.core.tick_waveform_zoom(rig.now);
        }
        let view = rig.core.zoom_view(rig.now);
        assert!(rig.core.waveform_zoom.zoom.is_moving() && view.across < 50.0);
        rig.point(0.75, 20.0);
        rig.core.set_dragging(true);
        let shown = view.from + 0.75 * view.across;
        assert!((rig.place() - shown).abs() < 0.1, "{} {shown}", rig.place());
        assert!(
            (shown - 45.0).abs() > 2.0,
            "that's where it will be: {shown}"
        );
        // It's all there now, and the drag goes on as it always did.
        rig.point(0.5, 20.0);
        assert!((rig.place() - 30.0).abs() < 0.05, "{}", rig.place());
        rig.core.set_dragging(false);
    }

    /// A wheel that's turned while the button is down doesn't lose the drag.
    #[test]
    fn the_wheel_while_its_held() {
        let mut rig = rig(true);
        rig.core.waveform_zoom_by_button(true);
        rig.settle();
        rig.point(0.5, 20.0);
        rig.core.set_dragging(true);
        rig.point(0.4, 20.0);
        rig.wheel(1.0);
        rig.settle();
        assert_eq!(rig.core.zoom_view(rig.now).across, 30.0);
        rig.point(0.3, 20.0);
        rig.core.set_dragging(false);
        assert!((rig.place() - 26.0).abs() < 0.05);
        // The sound is there, too, and nothing is held any more.
        rig.hear(26.0);
        rig.hear(27.0);
        assert!((rig.place() - 27.0).abs() < 0.05, "{}", rig.place());
    }

    /// The pointer crosses the bar on its way, and the bar lets go of its own knob then.
    #[test]
    fn the_bar_doesnt_let_go_of_the_waveform() {
        let mut rig = rig(true);
        rig.core.waveform_zoom_by_button(true);
        rig.settle();
        rig.point(0.5, 20.0);
        rig.core.set_dragging(true);
        rig.point(0.4, 20.0);
        effects(&mut rig.core);
        rig.core.set_video_controls_held(true);
        rig.core.set_video_controls_held(false);
        let seeks =
            |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::SeekVideoAudio { .. });
        assert!(!effects(&mut rig.core).iter().any(seeks));
        rig.core.set_dragging(false);
        assert!(effects(&mut rig.core).iter().any(seeks));
    }

    /// Pressed on one recording and let go on another, which came before the next tick.
    #[test]
    fn a_press_belongs_to_its_recording() {
        for moved in [false, true] {
            let mut rig = rig(false);
            rig.core.waveform_zoom_by_button(true);
            rig.settle();
            rig.point(0.9, 20.0);
            rig.core.set_dragging(true);
            if moved {
                rig.point(0.6, 20.0);
            }
            effects(&mut rig.core);
            // The same file, as another one.
            rig.core.content_gen += 1;
            rig.core.set_dragging(false);
            let starts =
                |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::StartAudio { .. });
            assert!(!effects(&mut rig.core).iter().any(starts), "{moved}");
            assert!(!rig.core.waveform_is_zoomed() && !rig.core.waveform_is_held());
            assert_eq!(rig.core.waveform_strip().key, 0);
        }
    }

    /// It never asks to be looked at again right away for nothing, and least of all until the end.
    #[test]
    fn it_rests_between_two_strips() {
        let mut rig = rig(true);
        rig.core.waveform_zoom_by_button(true);
        rig.settle();
        let (mut at, mut looks) = (20.0, 0);
        while at < 59.5 {
            rig.hear(at);
            let (_, wake) = rig.core.tick_waveform_zoom(rig.now);
            looks += 1;
            // As the shell does: then, or when the player says something, twice a second.
            let next = wake.map_or(0.5, |w| (w - rig.now).as_secs_f64());
            assert!(
                next > 0.01,
                "at {at} it wants to be looked at again in {next}"
            );
            let next = next.min(0.5);
            rig.now += Duration::from_secs_f64(next);
            at += next;
        }
        assert!(looks < 90, "{looks}");
        // From here on the strip has all there is.
        assert_eq!(rig.core.next_waveform_strip(rig.now), None);
    }

    /// Shells go by the strip's number, so there are never two with the same one.
    #[test]
    fn every_strip_has_its_own_number() {
        let mut rig = rig(false);
        let first = rig.core.waveform_strip().key;
        assert!(first > 0);
        // A photo, for some time, and back.
        rig.core.displayed_item = Some(1);
        for _ in 0..3 {
            rig.core.tick_waveform(rig.now, false);
            assert_eq!(rig.core.waveform_strip().key, 0);
        }
        rig.core.displayed_item = Some(0);
        rig.core.tick_waveform(rig.now, false);
        assert!(rig.core.waveform_strip().key > first);
    }

    /// Two fingers never touch quite evenly: a pinch may begin sideways, and the place stays where it was.
    #[test]
    fn a_pinch_that_begins_sideways() {
        let mut rig = rig(true);
        rig.core.waveform_zoom_by_button(true);
        rig.settle();
        rig.point(0.5, 20.0);
        effects(&mut rig.core);
        let slide = |x| CoreEvent::Scroll(ScrollDelta::Pixels { x, y: 0.0 });
        rig.core.handle(slide(-6.0));
        assert_eq!(rig.place(), 20.0, "too little to be meant");
        rig.core.handle(slide(-14.0));
        assert!((rig.place() - 20.47).abs() < 0.01, "{}", rig.place());
        rig.core.handle(CoreEvent::Pinch { delta: 0.2 });
        assert_eq!(rig.place(), 20.0);
        rig.now += SWIPE_ENDS * 2;
        rig.settle();
        assert!(rig.core.zoom_view(rig.now).across < 29.0);
        let seeks =
            |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::SeekVideoAudio { .. });
        assert!(!effects(&mut rig.core).iter().any(seeks));
        assert_eq!(rig.view().back, None);
    }

    /// Zoomed in to half a minute, with the pointer on it and the fingers down.
    fn touched() -> Rig {
        let mut rig = rig(true);
        rig.core.waveform_zoom_by_button(true);
        rig.settle();
        rig.point(0.5, 20.0);
        effects(&mut rig.core);
        rig.core.handle(CoreEvent::Touch(Touch::Down));
        rig
    }

    impl Rig {
        fn slide(&mut self, x: f32, y: f32) {
            self.core
                .handle(CoreEvent::Scroll(ScrollDelta::Pixels { x, y }));
        }

        fn across(&self) -> f64 {
            self.core.zoom_view(self.now).across
        }

        /// Time goes by in steps, as it does.
        fn wait(&mut self, by: Duration) {
            let until = self.now + by;
            while self.now < until {
                self.now += Duration::from_millis(20);
                self.core.now = self.now;
                self.core.tick_waveform_zoom(self.now);
            }
        }

        fn seeks(&mut self) -> usize {
            let seek =
                |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::SeekVideoAudio { .. });
            effects(&mut self.core).into_iter().filter(seek).count()
        }
    }

    /// A message goes where it's in nobody's way.
    #[test]
    fn a_message_never_covers_the_waveform() {
        let mut rig = rig(true);
        let frame = rig.core.waveform_frame().unwrap();
        let (bottom, top) = (frame.bottom, frame.bottom + frame.height);
        for inset in [0.0, 40.0, 100.0, 150.0, 400.0] {
            rig.core.movie_bar = Some(crate::subtitle_engine::MovieBar {
                left: 0.0,
                right: 2000.0,
                inset,
            });
            let at = rig.core.toast_margin(400, 80) as f32 / 2.0;
            assert!(
                at + 40.0 <= bottom || at >= top,
                "{inset}: {at} {bottom} {top}"
            );
            assert!(at >= inset, "above the bar");
        }
    }

    /// Where nobody says when the fingers are lifted, the next small movement can come before the slide has been let go.
    #[test]
    fn a_slide_thats_over_isnt_forgotten_by_the_next_touch() {
        let mut rig = touched();
        rig.core.handle(CoreEvent::Touch(Touch::Over));
        rig.slide(-256.0, 0.0);
        let place = rig.place();
        assert_eq!(rig.seeks(), 0, "it's still held");
        rig.now += SWIPE_ENDS * 2;
        rig.core.now = rig.now;
        rig.slide(-1.0, 0.0);
        rig.wait(SWIPE_ENDS * 2);
        assert_eq!(rig.seeks(), 1, "the sound goes there");
        assert!((rig.place() - place).abs() < 0.5, "{} {place}", rig.place());
    }

    /// The owner, 2026-12-27: it "resists" sideways and squishes a bit. The first bit of a movement decided, and macOS begins
    /// with one that goes nowhere.
    #[test]
    fn the_way_they_go_altogether_decides() {
        let firsts: [&[(f32, f32)]; 4] = [
            &[(0.0, 0.0)],
            &[(0.0, 2.0)],
            &[(0.0, 0.0), (1.0, -3.0), (0.0, 4.0)],
            &[(-2.0, 6.0), (-6.0, 4.0)],
        ];
        for first in firsts {
            let mut rig = touched();
            for (x, y) in first {
                rig.slide(*x, *y);
            }
            // Mostly sideways, with some of the other in it, and even more of that later.
            for i in 0..20 {
                rig.slide(-10.0, if i % 3 == 0 { 7.0 } else { -4.0 });
            }
            for _ in 0..10 {
                rig.slide(-4.0, 12.0);
            }
            rig.wait(Duration::from_millis(100));
            assert_eq!(rig.across(), 30.0, "{first:?}: it doesn't zoom");
            // 240 pixels are 120 points, and what came first isn't lost.
            let gone = 240.0 - first.iter().map(|f| f64::from(f.0)).sum::<f64>();
            let there = 20.0 + gone / 2.0 / 640.0 * 30.0;
            assert!(
                (rig.place() - there).abs() < 0.01,
                "{first:?}: {} {there}",
                rig.place()
            );
        }
        // Up and down with a little sideways in it zooms, and the place stays.
        let mut rig = touched();
        for _ in 0..20 {
            rig.slide(3.0, 10.0);
        }
        for _ in 0..5 {
            rig.slide(12.0, 1.0);
        }
        rig.wait(Duration::from_millis(500));
        assert!(rig.across() < 25.0, "{}", rig.across());
        assert_eq!(rig.place(), 20.0);
        // A diagonal is a slide, since a pinch can zoom.
        let mut rig = touched();
        rig.slide(-40.0, 40.0);
        assert!(rig.place() > 20.5 && rig.across() == 30.0);
    }

    /// The fingers may rest on the way, and then glide on after they've left. The sound goes there once.
    #[test]
    fn one_slide_from_touch_to_rest() {
        let mut rig = touched();
        rig.slide(-64.0, 0.0);
        rig.wait(SWIPE_ENDS * 4);
        assert_eq!(rig.seeks(), 0, "they're still down");
        assert!((rig.place() - 21.5).abs() < 0.01, "{}", rig.place());
        // It goes on as a slide, even if this bit of it goes up.
        rig.slide(0.0, 30.0);
        rig.slide(-64.0, 9.0);
        rig.core.handle(CoreEvent::Touch(Touch::Lifted));
        for _ in 0..8 {
            rig.wait(Duration::from_millis(100));
            rig.slide(-16.0, 0.0);
        }
        assert_eq!((rig.seeks(), rig.across()), (0, 30.0));
        rig.core.handle(CoreEvent::Touch(Touch::Over));
        assert_eq!(rig.seeks(), 1, "at once");
        assert!((rig.place() - 26.0).abs() < 0.01, "{}", rig.place());

        // Without a glide, nothing more comes after they've left.
        let mut rig = touched();
        rig.slide(-64.0, 0.0);
        rig.core.handle(CoreEvent::Touch(Touch::Lifted));
        rig.wait(SWIPE_ENDS / 2);
        assert_eq!(rig.seeks(), 0);
        rig.wait(SWIPE_ENDS);
        assert_eq!(rig.seeks(), 1);

        // And if nobody says that they've left, it isn't held forever.
        let mut rig = touched();
        rig.slide(-64.0, 0.0);
        rig.wait(RESTS + Duration::from_millis(100));
        assert_eq!(rig.seeks(), 1);
        assert!(!rig.core.waveform_is_carried());

        // Fingers that come down stop it where it is.
        let mut rig = touched();
        rig.slide(-64.0, 0.0);
        rig.core.handle(CoreEvent::Touch(Touch::Lifted));
        rig.core.handle(CoreEvent::Touch(Touch::Down));
        assert_eq!(rig.seeks(), 1);
        rig.slide(0.0, 40.0);
        rig.wait(Duration::from_millis(500));
        assert!(rig.across() < 30.0, "that's a new one");
    }

    /// What's left of a movement after a pinch isn't a zoom or a slide of its own.
    #[test]
    fn a_pinch_stays_one() {
        let mut rig = touched();
        rig.core.handle(CoreEvent::Pinch { delta: 0.1 });
        rig.wait(Duration::from_millis(500));
        let across = rig.across();
        assert!(across < 29.0);
        rig.slide(-60.0, 3.0);
        rig.slide(2.0, 60.0);
        rig.wait(Duration::from_millis(100));
        assert_eq!((rig.across(), rig.place()), (across, 20.0));
    }

    /// A slide that was meant stays, also when a pinch comes while it's still gliding.
    #[test]
    fn a_pinch_after_a_flick() {
        let mut rig = rig(true);
        rig.core.waveform_zoom_by_button(true);
        rig.settle();
        rig.point(0.5, 20.0);
        effects(&mut rig.core);
        let slide = |x| CoreEvent::Scroll(ScrollDelta::Pixels { x, y: 0.0 });
        rig.core.handle(slide(-128.0));
        rig.core.handle(CoreEvent::Pinch { delta: 0.2 });
        assert!((rig.place() - 23.0).abs() < 0.01, "{}", rig.place());
        let seeks =
            |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::SeekVideoAudio { .. });
        assert!(effects(&mut rig.core).iter().any(seeks));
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
        assert!(rig.view().stacked && rig.view().back_beside);
        // On the way to them, and on them.
        rig.point(1.06, 20.0);
        assert!(rig.view().buttons);
        rig.point(1.1, 20.0);
        assert!(!rig.view().buttons);
        // They need less room than the way back.
        rig.core.viewport.width = 1500;
        assert!(rig.view().beside && !rig.view().back_beside);
        // In a narrow window they're on the waveform.
        rig.core.viewport.width = 1400;
        assert!(!rig.view().beside);
        rig.point(1.06, 20.0);
        assert!(!rig.view().buttons);
        rig.point(0.98, 20.0);
        assert!(rig.view().buttons);
        // And in a low one there's no room for one above the other.
        rig.core.fit.as_mut().unwrap().max_height = 900;
        assert!(!rig.view().stacked);
    }
}
