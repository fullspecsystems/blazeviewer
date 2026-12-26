//! [`preview_song`](crate) for a core without FFmpeg, which has no songs: nothing opens, so nothing else is ever
//! called with more than null. The extension isn't in such an app, but it's still linked while building.

use std::ffi::{c_char, c_void};

#[repr(C)]
#[derive(Default)]
pub struct BlazeNotes {
    key: u64,
    counts: [u32; 4],
}

macro_rules! nothing {
    ($($name:ident($($arg:ident: $type:ty),*) -> $result:ty = $value:expr;)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name($($arg: $type),*) -> $result {
            $(let _ = $arg;)*
            $value
        }
    )*};
}

nothing! {
    blaze_song_open(path: *const c_char, cover: u32) -> *mut c_void = std::ptr::null_mut();
    blaze_song_text(song: *mut c_void) -> *mut c_char = std::ptr::null_mut();
    blaze_song_cover(song: *mut c_void) -> *mut c_void = std::ptr::null_mut();
    blaze_song_length(song: *mut c_void) -> f64 = 0.0;
    blaze_song_read_on(song: *mut c_void, played: bool) -> u32 = 0;
    blaze_song_waveform(song: *mut c_void, out: *mut f32, count: usize) -> usize = 0;
    blaze_song_notes(song: *mut c_void, at: f64, width: f32, height: f32, levels: *mut f32, max: usize) -> BlazeNotes = BlazeNotes::default();
    blaze_song_rows(song: *mut c_void) -> *mut c_char = std::ptr::null_mut();
    blaze_song_sound(song: *mut c_void) -> *mut c_void = std::ptr::null_mut();
    blaze_song_free(song: *mut c_void) -> () = ();
    blaze_sound_rate(sound: *mut c_void) -> u32 = 0;
    blaze_sound_channels(sound: *mut c_void) -> u32 = 0;
    blaze_sound_read(sound: *mut c_void, out: *mut f32, frames: usize) -> isize = -1;
    blaze_sound_seek(sound: *mut c_void, to: f64) -> f64 = -1.0;
    blaze_sound_free(sound: *mut c_void) -> () = ();
}
