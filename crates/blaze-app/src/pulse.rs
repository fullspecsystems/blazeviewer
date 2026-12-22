//! Sound on Linux, for movies and Live Photos, through PulseAudio's client library.
//!
//! PipeWire answers to it too, and every desktop we checked installs it (Ubuntu 22.04 to 26.04,
//! Debian 12 and 13). PipeWire's `pw-cat`, which this replaced, plays raw sound only from
//! version 1.4 on, so Ubuntu 24.04 was silent. The library is loaded when first needed: without
//! it, or without a sound server, videos play with no sound.

use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;
use std::time::Duration;

/// How much sound waits in the server. Short, so a new volume or track is heard at once.
const QUEUE: Duration = Duration::from_millis(100);

const PLAYBACK: c_int = 1;
const FLOAT32LE: c_int = 5;
const MONO: c_int = 0;
/// PulseAudio's number for each speaker, in the order of the bits in a speaker mask.
const SPEAKERS: [c_int; 18] = [
    1, 2, 3, 7, 5, 6, 8, 9, 4, 10, 11, 44, 45, 47, 46, 48, 50, 49,
];

#[repr(C)]
struct SampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

#[repr(C)]
#[derive(Debug, PartialEq)]
struct ChannelMap {
    channels: u8,
    map: [c_int; 32],
}

#[repr(C)]
struct BufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

type Stream = *mut c_void;
type NewFn = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    c_int,
    *const c_char,
    *const c_char,
    *const SampleSpec,
    *const ChannelMap,
    *const BufferAttr,
    *mut c_int,
) -> Stream;

struct Api {
    new: NewFn,
    write: unsafe extern "C" fn(Stream, *const c_void, usize, *mut c_int) -> c_int,
    flush: unsafe extern "C" fn(Stream, *mut c_int) -> c_int,
    drain: unsafe extern "C" fn(Stream, *mut c_int) -> c_int,
    latency: unsafe extern "C" fn(Stream, *mut c_int) -> u64,
    free: unsafe extern "C" fn(Stream),
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        // SAFETY: the names and signatures are the library's stable interface
        // (pulse/simple.h), and the library is never unloaded.
        unsafe {
            let lib = libloading::Library::new("libpulse-simple.so.0").ok()?;
            let api = Api {
                new: *lib.get(b"pa_simple_new\0").ok()?,
                write: *lib.get(b"pa_simple_write\0").ok()?,
                flush: *lib.get(b"pa_simple_flush\0").ok()?,
                drain: *lib.get(b"pa_simple_drain\0").ok()?,
                latency: *lib.get(b"pa_simple_get_latency\0").ok()?,
                free: *lib.get(b"pa_simple_free\0").ok()?,
            };
            std::mem::forget(lib);
            Some(api)
        }
    })
    .as_ref()
}

/// Which speaker each channel is for. Without a map PulseAudio assumes an order that puts a
/// movie's center channel, its dialogue, in the wrong speaker.
fn channel_map(channels: u8, mask: Option<u64>) -> Option<ChannelMap> {
    let mut map = [0; 32];
    if channels == 1 {
        map[0] = MONO;
        return Some(ChannelMap { channels, map });
    }
    let mask = mask.or((channels == 2).then_some(0b11))?;
    if mask.count_ones() != u32::from(channels) || mask >> SPEAKERS.len() != 0 {
        return None;
    }
    let speakers = (0..SPEAKERS.len()).filter(|bit| mask >> bit & 1 == 1);
    for (slot, bit) in map.iter_mut().zip(speakers) {
        *slot = SPEAKERS[bit];
    }
    Some(ChannelMap { channels, map })
}

/// Wait for a sound thread that was told to stop, but not for a sound server that has stopped
/// answering: a write to it ends only when it does. That thread then finishes by itself.
pub fn finish_soon(thread: std::thread::JoinHandle<()>) {
    let started = std::time::Instant::now();
    while !thread.is_finished() {
        if started.elapsed() > Duration::from_millis(250) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = thread.join();
}

/// A stream to the speakers. It belongs to the thread that opened it.
pub struct Sink {
    api: &'static Api,
    stream: Stream,
    rate: u32,
    channels: usize,
    /// Frames sent since the stream opened or restarted.
    sent: u64,
    /// The last [`QUEUE`]'s worth of samples and a little more, to play again after a pause.
    recent: VecDeque<f32>,
    /// Sent but not heard when it paused.
    unheard: Vec<f32>,
}

impl Sink {
    /// `mask` names the speakers, in the WAVE bit order FFmpeg uses too.
    pub fn open(rate: u32, channels: u16, mask: Option<u64>) -> Option<Sink> {
        let api = api()?;
        let spec = SampleSpec {
            format: FLOAT32LE,
            rate,
            channels: u8::try_from(channels)
                .ok()
                .filter(|c| (1..=32).contains(c))?,
        };
        let map = channel_map(spec.channels, mask);
        let buffer = BufferAttr {
            maxlength: u32::MAX,
            tlength: (QUEUE.as_secs_f64() * f64::from(rate)) as u32 * u32::from(channels) * 4,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: u32::MAX,
        };
        // SAFETY: every pointer outlives the call; null picks the defaults.
        let stream = unsafe {
            (api.new)(
                std::ptr::null(),
                c"Blaze Viewer".as_ptr(),
                PLAYBACK,
                std::ptr::null(),
                c"Video".as_ptr(),
                &spec,
                map.as_ref().map_or(std::ptr::null(), |m| m),
                &buffer,
                std::ptr::null_mut(),
            )
        };
        (!stream.is_null()).then(|| Sink {
            api,
            stream,
            rate,
            channels: usize::from(channels),
            sent: 0,
            recent: VecDeque::new(),
            unheard: Vec::new(),
        })
    }

    /// Queue interleaved samples, waiting while the queue is full. False if the server is gone.
    pub fn write(&mut self, samples: &[f32]) -> bool {
        // SAFETY: the length is the slice's own.
        let sent = unsafe {
            (self.api.write)(
                self.stream,
                samples.as_ptr().cast(),
                std::mem::size_of_val(samples),
                std::ptr::null_mut(),
            )
        };
        self.sent += (samples.len() / self.channels) as u64;
        self.recent.extend(samples);
        let keep = self.rate as usize * self.channels / 2;
        self.recent.drain(..self.recent.len().saturating_sub(keep));
        sent >= 0
    }

    /// Go quiet at once. [`Self::resume`] carries on from the same place.
    pub fn pause(&mut self) {
        let queued = (self.latency().as_secs_f64() * f64::from(self.rate)) as u64;
        let frames = queued
            .min(self.sent)
            .min((self.recent.len() / self.channels) as u64);
        let from = self.recent.len() - frames as usize * self.channels;
        self.unheard = self.recent.split_off(from).into();
        self.sent -= frames;
        self.flush();
    }

    /// `muted` silences what was waiting: it was queued before the mute, at the old volume.
    pub fn resume(&mut self, muted: bool) -> bool {
        let mut unheard = std::mem::take(&mut self.unheard);
        if muted {
            unheard.fill(0.0);
        }
        unheard.is_empty() || self.write(&unheard)
    }

    /// Drop what's queued and count from zero, for a jump in the movie.
    pub fn restart(&mut self) {
        self.flush();
        self.sent = 0;
        self.recent.clear();
        self.unheard.clear();
    }

    /// Wait until everything queued has been heard.
    pub fn finish(&mut self) {
        // SAFETY: a live stream.
        unsafe { (self.api.drain)(self.stream, std::ptr::null_mut()) };
    }

    /// How much has come out of the speakers since the stream opened or restarted.
    pub fn heard(&self) -> Duration {
        let sent = Duration::from_secs_f64(self.sent as f64 / f64::from(self.rate));
        sent.saturating_sub(self.latency())
    }

    fn latency(&self) -> Duration {
        // SAFETY: a live stream.
        Duration::from_micros(unsafe { (self.api.latency)(self.stream, std::ptr::null_mut()) })
    }

    fn flush(&self) {
        // SAFETY: a live stream.
        unsafe { (self.api.flush)(self.stream, std::ptr::null_mut()) };
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        // SAFETY: a live stream, used no more.
        unsafe { (self.api.free)(self.stream) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speakers(channels: u8, mask: Option<u64>) -> Option<Vec<c_int>> {
        channel_map(channels, mask).map(|m| m.map[..usize::from(channels)].to_vec())
    }

    #[test]
    fn a_stuck_sound_thread_holds_nobody_up() {
        let (stuck, wait) = std::sync::mpsc::channel::<()>();
        let started = std::time::Instant::now();
        finish_soon(std::thread::spawn(move || {
            let _ = wait.recv();
        }));
        assert!(started.elapsed() < Duration::from_secs(2));
        drop(stuck);
        // One that does stop is waited for, so two films never sound at once.
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let set = done.clone();
        finish_soon(std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            set.store(true, std::sync::atomic::Ordering::Relaxed);
        }));
        assert!(done.load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn every_channel_goes_to_its_own_speaker() {
        const CENTER: c_int = 3;
        const LFE: c_int = 7;
        assert_eq!(speakers(1, Some(0x4)), Some(vec![MONO]));
        assert_eq!(speakers(2, None), Some(vec![1, 2]));
        // 5.1 with the surrounds at the sides, then at the back, and 7.1.
        assert_eq!(
            speakers(6, Some(0x60F)),
            Some(vec![1, 2, CENTER, LFE, 10, 11])
        );
        assert_eq!(speakers(6, Some(0x3F)), Some(vec![1, 2, CENTER, LFE, 5, 6]));
        assert_eq!(
            speakers(8, Some(0x63F)),
            Some(vec![1, 2, CENTER, LFE, 5, 6, 10, 11])
        );
        assert_eq!(
            speakers(6, None),
            None,
            "an unnamed layout is the server's guess"
        );
        assert_eq!(
            speakers(6, Some(0x3)),
            None,
            "a mask for another channel count"
        );
    }
}
