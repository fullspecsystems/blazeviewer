//! The C ABI for songs in Quick Look (task #303), beside [`crate::preview`] and with its rules: opaque
//! handles that are freed once, every body under `catch_unwind`, and no reader's text in an error.
//!
//! A [`BlazeSong`] is what's shown, and belongs to one thread at a time. A [`BlazeSound`] is what plays it,
//! and may be on another.

use std::ffi::{c_char, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use blaze_app_core::song_preview::SongPreview;
use blaze_decode::preview::{from_decoded, PreviewLimits};
use blaze_decode::{FitBox, SoundDecoder};

use crate::preview::{path_arg, BlazePreview};

pub struct BlazeSong(SongPreview);
pub struct BlazeSound(SoundDecoder);

/// How the notes are laid out. `rows` is 0 for a song without notes, or without room for them.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct BlazeNotes {
    /// Another number whenever the rows are others.
    pub key: u64,
    pub rows: u32,
    pub channels: u32,
    /// Letters for each channel, and between two of them.
    pub cell: u32,
    pub gap: u32,
}

/// Run `f` on what `p` points to. `other` for null, or if it panics.
///
/// # Safety
/// `p` must be null or a live handle that nothing else uses at the moment.
unsafe fn with<T, R>(p: *mut T, other: R, f: impl FnOnce(&mut T) -> R) -> R {
    // SAFETY: by contract.
    let Some(it) = (unsafe { p.as_mut() }) else {
        return other;
    };
    catch_unwind(AssertUnwindSafe(|| f(it))).unwrap_or(other)
}

fn text(of: String) -> *mut c_char {
    CString::new(of.replace('\0', " "))
        .unwrap_or_default()
        .into_raw()
}

fn seconds(n: f64) -> Duration {
    Duration::try_from_secs_f64(n).unwrap_or_default()
}

/// Open the song at `path` to show it, with its cover to fit `cover` pixels. Null if it can't be read or
/// isn't a song that Blaze plays.
///
/// # Safety
/// `path` must be null or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_song_open(path: *const c_char, cover: u32) -> *mut BlazeSong {
    // SAFETY: by contract, null or NUL-terminated.
    let Some(path) = (unsafe { path_arg(path) }) else {
        return std::ptr::null_mut();
    };
    let fit = FitBox {
        max_width: cover.max(1),
        max_height: cover.max(1),
    };
    let open = || SongPreview::open(path, fit, &AtomicBool::new(false));
    match catch_unwind(AssertUnwindSafe(open)) {
        Ok(Some(song)) => Box::into_raw(Box::new(BlazeSong(song))),
        _ => std::ptr::null_mut(),
    }
}

/// What's said about it, UTF-8, a line for each: `T` title, `A` artist, `F` a short name for the format,
/// `P\t<label>\t<value>` a row of its card, and of a tracker module `M` a line of the author's message, `I`
/// an instrument's name and `S` a sample's, empty ones included. A tab follows the letter. Free it with
/// `blaze_preview_text_free`. Null only for null.
///
/// # Safety
/// `song` must be null or a live song that nothing else uses at the moment.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_song_text(song: *mut BlazeSong) -> *mut c_char {
    // SAFETY: by contract.
    let said = unsafe {
        with(song, None, |song| {
            let (song, mut all) = (&song.0, String::new());
            let mut say = |kind: char, parts: &[&str]| {
                all.push(kind);
                for part in parts {
                    all.push('\t');
                    all.extend(part.chars().map(|c| if c.is_control() { ' ' } else { c }));
                }
                all.push('\n');
            };
            let card = &song.card;
            say('T', &[&card.title]);
            say('A', &[&card.artist]);
            say('F', &[&card.format]);
            card.rows.iter().for_each(|(l, v)| say('P', &[l, v]));
            song.message.lines().for_each(|line| say('M', &[line]));
            song.instruments.iter().for_each(|name| say('I', &[name]));
            song.samples.iter().for_each(|name| say('S', &[name]));
            Some(all)
        })
    };
    said.map_or(std::ptr::null_mut(), text)
}

/// Its cover, which the caller frees with `blaze_preview_free`. Null without one.
///
/// # Safety
/// `song` must be null or a live song that nothing else uses at the moment.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_song_cover(song: *mut BlazeSong) -> *mut BlazePreview {
    // SAFETY: by contract.
    unsafe {
        with(song, std::ptr::null_mut(), |song| {
            let cover = song.0.cover.clone();
            let limits = cover
                .as_ref()
                .map(|c| PreviewLimits::for_size(c.width, c.height));
            let cover = cover
                .zip(limits)
                .and_then(|(c, l)| from_decoded(c, &l).ok());
            cover.map_or(std::ptr::null_mut(), |c| {
                Box::into_raw(Box::new(BlazePreview(c)))
            })
        })
    }
}

/// In seconds. 0 if it isn't known. It can change while the waveform is read.
///
/// # Safety
/// `song` must be null or a live song that nothing else uses at the moment.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_song_length(song: *mut BlazeSong) -> f64 {
    // SAFETY: by contract.
    unsafe {
        with(song, 0.0, |song| {
            song.0.length.map_or(0.0, |l| l.as_secs_f64())
        })
    }
}

/// Go on with the waveform, some 20 times a second. `played` once it has been played: only then all of a
/// long song is read, or one on another computer. Bit 0: there's more to draw. Bit 1: ask again.
///
/// # Safety
/// `song` must be null or a live song that nothing else uses at the moment.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_song_read_on(song: *mut BlazeSong, played: bool) -> u32 {
    // SAFETY: by contract.
    unsafe {
        with(song, 0, |song| {
            let news = song.0.read_on(played);
            u32::from(news) | u32::from(song.0.is_working()) << 1
        })
    }
}

/// Fill `out` with `count` pairs from left to right: how high the peak and the loudness are, from 0 to 1, or
/// -1 where it hasn't been read yet. How many pairs were written: `count`, or 0 without a waveform.
///
/// # Safety
/// `song` must be null or a live song that nothing else uses at the moment, and `out` room for `2 * count`
/// numbers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_song_waveform(
    song: *mut BlazeSong,
    out: *mut f32,
    count: usize,
) -> usize {
    if out.is_null() || count == 0 || count > 1 << 16 {
        return 0;
    }
    // SAFETY: by contract.
    let columns = unsafe { with(song, Vec::new(), |song| song.0.waveform(count)) };
    let columns = columns.concat();
    if columns.len() != 2 * count {
        return 0;
    }
    // SAFETY: `out` has room for that by contract, and isn't Rust's.
    unsafe { std::ptr::copy_nonoverlapping(columns.as_ptr(), out, columns.len()) };
    count
}

/// Bring the notes to `at` seconds, in an area of `width` x `height` points: 28 for the channels' heads and
/// 21 for each row. How loud the channels are, from 0 to 1, goes to `levels`, which has room for
/// `max_levels`.
///
/// # Safety
/// `song` must be null or a live song that nothing else uses at the moment, and `levels` null or room for
/// `max_levels` numbers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_song_notes(
    song: *mut BlazeSong,
    at: f64,
    width: f32,
    height: f32,
    levels: *mut f32,
    max_levels: usize,
) -> BlazeNotes {
    // SAFETY: by contract.
    let found = unsafe {
        with(song, None, |song| {
            let (shown, loud) = song.0.notes(seconds(at), width, height)?;
            let layout = shown.layout;
            let notes = BlazeNotes {
                key: shown.key,
                rows: shown.rows.len() as u32,
                channels: shown.channels.len() as u32,
                cell: layout.cell as u32,
                gap: layout.gap as u32,
            };
            Some((notes, loud.to_vec()))
        })
    };
    let Some((notes, mut loud)) = found else {
        return BlazeNotes::default();
    };
    loud.resize(notes.channels as usize, 0.0);
    if !levels.is_null() {
        let count = loud.len().min(max_levels);
        // SAFETY: `levels` has room for that by contract, and isn't Rust's.
        unsafe { std::ptr::copy_nonoverlapping(loud.as_ptr(), levels, count) };
    }
    notes
}

/// The rows of the last `blaze_song_notes`, a line for each: its number, or nothing before the pattern's
/// beginning and after its end, a tab, and its letters. The first line is the channels' numbers instead,
/// with a tab after each. Free it with `blaze_preview_text_free`. Null for null.
///
/// # Safety
/// `song` must be null or a live song that nothing else uses at the moment.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_song_rows(song: *mut BlazeSong) -> *mut c_char {
    // SAFETY: by contract.
    let said = unsafe {
        with(song, None, |song| {
            let mut all = String::new();
            if let Some(shown) = song.0.shown() {
                for channel in &shown.channels {
                    all += &format!("{channel}\t");
                }
                for row in &shown.rows {
                    let number = row.number.map_or(String::new(), |n| n.to_string());
                    all += &format!("\n{number}\t{}", row.text);
                }
            }
            Some(all)
        })
    };
    said.map_or(std::ptr::null_mut(), text)
}

/// What plays it, or null. It's independent of `song`, which may be freed first.
///
/// # Safety
/// `song` must be null or a live song that nothing else uses at the moment.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_song_sound(song: *mut BlazeSong) -> *mut BlazeSound {
    // SAFETY: by contract.
    unsafe {
        with(song, std::ptr::null_mut(), |song| {
            let sound = song.0.sound();
            sound.map_or(std::ptr::null_mut(), |s| {
                Box::into_raw(Box::new(BlazeSound(s)))
            })
        })
    }
}

/// Null is a no-op.
///
/// # Safety
/// `song` must be null or a song from [`blaze_song_open`] not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_song_free(song: *mut BlazeSong) {
    if !song.is_null() {
        // SAFETY: by contract, from `Box::into_raw` and freed once.
        let song = unsafe { Box::from_raw(song) };
        let _ = catch_unwind(AssertUnwindSafe(|| drop(song)));
    }
}

/// Frames in a second, 0 for null.
///
/// # Safety
/// `sound` must be null or a live sound that nothing else uses at the moment.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_sound_rate(sound: *mut BlazeSound) -> u32 {
    // SAFETY: by contract.
    unsafe { with(sound, 0, |sound| sound.0.rate()) }
}

/// 1 or 2, 0 for null.
///
/// # Safety
/// `sound` must be null or a live sound that nothing else uses at the moment.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_sound_channels(sound: *mut BlazeSound) -> u32 {
    // SAFETY: by contract.
    unsafe { with(sound, 0, |sound| u32::from(sound.0.channels())) }
}

/// The samples that come next, all channels of a frame together: how many of `frames` were written to `out`.
/// 0 at the end, -1 if it can't be read any further.
///
/// # Safety
/// `sound` must be null or a live sound that nothing else uses at the moment, and `out` room for `frames`
/// times its channels.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_sound_read(
    sound: *mut BlazeSound,
    out: *mut f32,
    frames: usize,
) -> isize {
    if out.is_null() || frames == 0 {
        return -1;
    }
    // SAFETY: by contract.
    let read = unsafe {
        with(sound, None, |sound| {
            let channels = usize::from(sound.0.channels().max(1));
            let samples = sound.0.read(frames).ok()?;
            Some((samples, channels))
        })
    };
    let Some((samples, channels)) = read else {
        return -1;
    };
    let whole = samples.len().min(frames * channels) / channels;
    // SAFETY: `out` has room for that by contract, and isn't Rust's.
    unsafe { std::ptr::copy_nonoverlapping(samples.as_ptr(), out, whole * channels) };
    whole as isize
}

/// Go to `to` seconds. Where that ended up, or -1 if it isn't possible.
///
/// # Safety
/// `sound` must be null or a live sound that nothing else uses at the moment.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_sound_seek(sound: *mut BlazeSound, to: f64) -> f64 {
    // SAFETY: by contract.
    unsafe {
        with(sound, -1.0, |sound| {
            sound
                .0
                .seek(seconds(to))
                .map_or(-1.0, |at| at.as_secs_f64())
        })
    }
}

/// Null is a no-op.
///
/// # Safety
/// `sound` must be null or a sound from [`blaze_song_sound`] not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_sound_free(sound: *mut BlazeSound) {
    if !sound.is_null() {
        // SAFETY: by contract, from `Box::into_raw` and freed once.
        let sound = unsafe { Box::from_raw(sound) };
        let _ = catch_unwind(AssertUnwindSafe(|| drop(sound)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::*;
    use std::ffi::CStr;

    fn said(text: *mut c_char) -> String {
        assert!(!text.is_null());
        // SAFETY: a string from this ABI, freed once.
        unsafe {
            let owned = CStr::from_ptr(text).to_str().unwrap().to_string();
            blaze_preview_text_free(text);
            owned
        }
    }

    #[test]
    fn a_module_from_open_to_free() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("greetings.mod");
        std::fs::write(&path, blaze_modules::greetings()).unwrap();
        let path = CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: live handles, used here only and freed once, and buffers of the sizes given.
        unsafe {
            let song = blaze_song_open(path.as_ptr(), 400);
            assert!(!song.is_null());
            let text = said(blaze_song_text(song));
            assert!(
                text.starts_with("T\t") && text.contains("\nF\tMOD\n"),
                "{text}"
            );
            assert!(text.contains("\nP\tFormat\tProTracker") && text.contains("\nS\t"));
            assert!(blaze_song_cover(song).is_null());
            assert!((blaze_song_length(song) - 7.68).abs() < 0.1);

            let mut levels = [9.0f32; 4];
            let notes = blaze_song_notes(song, 0.0, 700.0, 300.0, levels.as_mut_ptr(), 4);
            assert_eq!((notes.channels, notes.cell, levels[1]), (1, 13, 9.0));
            let rows = said(blaze_song_rows(song));
            let rows: Vec<&str> = rows.split('\n').collect();
            assert_eq!((rows[0], rows.len()), ("1\t", notes.rows as usize + 1));
            assert!(rows[1 + rows.len() / 2 - 1].starts_with("0\t"), "{rows:?}");
            let none = blaze_song_notes(song, 0.0, 700.0, 10.0, std::ptr::null_mut(), 0);
            assert_eq!(none.rows, 0);

            let mut columns = vec![9.0f32; 200];
            for _ in 0..2000 {
                if blaze_song_read_on(song, false) & 2 == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            blaze_song_read_on(song, false);
            assert_eq!(blaze_song_waveform(song, columns.as_mut_ptr(), 100), 100);
            assert!(columns.iter().all(|c| (0.0..=1.0).contains(c)));

            let sound = blaze_song_sound(song);
            blaze_song_free(song); // the sound goes on without it
            let channels = blaze_sound_channels(sound) as usize;
            assert!(channels == 2 && blaze_sound_rate(sound) > 8_000);
            let mut out = vec![0.0f32; 1024 * channels];
            assert!(blaze_sound_read(sound, out.as_mut_ptr(), 1024) > 0);
            assert!((blaze_sound_seek(sound, 7.6) - 7.6).abs() < 0.1);
            let mut left = 0;
            while blaze_sound_read(sound, out.as_mut_ptr(), 1024) > 0 {
                left += 1;
                assert!(left < 1000, "it never ends");
            }
            blaze_sound_free(sound);
        }
    }

    #[test]
    fn null_and_what_isnt_a_song() {
        let gone = CString::new("/nowhere/at all.ogg").unwrap();
        let null = std::ptr::null_mut();
        // SAFETY: null is allowed everywhere.
        unsafe {
            assert!(blaze_song_open(std::ptr::null(), 400).is_null());
            assert!(blaze_song_open(gone.as_ptr(), 400).is_null());
            assert!(blaze_song_text(null).is_null() && blaze_song_rows(null).is_null());
            assert!(blaze_song_cover(null).is_null() && blaze_song_length(null) == 0.0);
            assert_eq!(blaze_song_read_on(null, true), 0);
            assert_eq!(blaze_song_waveform(null, [0.0; 4].as_mut_ptr(), 2), 0);
            assert!(blaze_song_sound(null).is_null());
            let sound = std::ptr::null_mut();
            assert_eq!(blaze_sound_read(sound, [0.0; 4].as_mut_ptr(), 2), -1);
            assert_eq!(
                (blaze_sound_seek(sound, 1.0), blaze_sound_rate(sound)),
                (-1.0, 0)
            );
            blaze_sound_free(sound);
            blaze_song_free(null);
        }
    }
}
