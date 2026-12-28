use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::null_mut;
use std::time::Duration;

use crate::{ffi, Facts, LARGEST};

/// What a module is performed at: the rate most devices run at, so nothing converts it again.
pub const RATE: u32 = 48_000;

/// Playing this much takes some hundredths of a second.
const LONGEST_RUN_UP: Duration = Duration::from_secs(60);

/// libopenmpt can't read it, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotAModule(pub String);

impl std::fmt::Display for NotAModule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotAModule {}

/// Where in the song something is: which of its orders, and the row in that one's pattern.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Place {
    pub order: usize,
    pub row: usize,
}

/// What one channel does in one row, as trackers write it: "C-5 01v64 A04". Empty for nothing.
pub type Cell = String;

/// A module that's being performed.
pub struct Module {
    module: *mut ffi::Mod,
    ended: bool,
}

// SAFETY: libopenmpt has no ties to a thread, and a module is only used by its one owner.
unsafe impl Send for Module {}

/// By itself libopenmpt writes to the log, with names out of the file in it.
unsafe extern "C" fn quiet(_: *const c_char, _: *mut c_void) {}

/// Keep the error for whoever asks, and don't log it either.
unsafe extern "C" fn keep(_: c_int, _: *mut c_void) -> c_int {
    2
}

fn own(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: libopenmpt gives zero-terminated UTF-8 that's ours until it's freed here.
    unsafe {
        let copy = CStr::from_ptr(text).to_string_lossy().into_owned();
        ffi::openmpt_free_string(text);
        copy
    }
}

/// libopenmpt's version.
pub fn version() -> String {
    // SAFETY: the key is a constant that ends in a zero.
    own(unsafe { ffi::openmpt_get_string(c"library_version".as_ptr()) })
}

/// Whether the start of a file, `len` bytes long in all, looks like a module. 2 KB are enough.
pub fn is_module(start: &[u8], len: u64) -> bool {
    // SAFETY: the pointer and the size are the slice's. Null is fine for the rest.
    let found = unsafe {
        ffi::openmpt_probe_file_header(
            3, // modules, and the files they're packed in
            start.as_ptr().cast::<c_void>(),
            start.len(),
            len,
            Some(quiet),
            null_mut(),
            Some(keep),
            null_mut(),
            null_mut(),
            null_mut(),
        )
    };
    found == 1
}

/// What the samples of a module may take in memory, all together.
const MOST_SOUND: u64 = 512 << 20;

/// What an Impulse Tracker file's samples take once they're unpacked. Thousands of them can be the same few bytes, and
/// libopenmpt makes room for each. Other kinds can't do that, or have few samples: 0.
fn unpacked(file: &[u8]) -> u64 {
    const HEADER: usize = 0xc0;
    let number = |at: usize, len: usize| {
        let bytes = file.get(at..at.checked_add(len)?)?;
        Some(bytes.iter().rev().fold(0u64, |n, &b| n << 8 | u64::from(b)))
    };
    let sum = || {
        let kind = file.get(..4)?;
        if kind != b"IMPM" && kind != b"tpm." {
            return None;
        }
        let (orders, instruments) = (number(0x20, 2)?, number(0x22, 2)?);
        let table = HEADER + (orders + 4 * instruments) as usize;
        let sample = |i: u64| {
            let at = number(table + 4 * i as usize, 4)? as usize;
            let (flags, frames) = (number(at.checked_add(0x12)?, 1)?, number(at + 0x30, 4)?);
            // 16 bits, and two channels.
            Some(frames << (flags >> 1 & 1) << (flags >> 2 & 1))
        };
        Some((0..number(0x24, 2)?).filter_map(sample).sum())
    };
    sum().unwrap_or(0)
}

impl Module {
    /// The bytes aren't needed afterwards.
    pub fn open(bytes: &[u8]) -> Result<Module, NotAModule> {
        if bytes.len() > LARGEST {
            return Err(NotAModule("it's too large for a module".into()));
        }
        if unpacked(bytes) > MOST_SOUND {
            return Err(NotAModule("its samples are too large".into()));
        }
        let mut why = std::ptr::null();
        // SAFETY: the pointer and the size are the slice's, and libopenmpt copies what it needs. No
        // settings.
        let module = unsafe {
            ffi::openmpt_module_create_from_memory2(
                bytes.as_ptr().cast::<c_void>(),
                bytes.len(),
                Some(quiet),
                null_mut(),
                Some(keep),
                null_mut(),
                null_mut(),
                &mut why,
                std::ptr::null(),
            )
        };
        let why = own(why);
        if module.is_null() {
            let why = if why.is_empty() {
                "it isn't a module".into()
            } else {
                why
            };
            return Err(NotAModule(why));
        }
        let ended = false;
        Ok(Module { module, ended })
    }

    /// The next `frames` of it, left and right in turn, at [`RATE`]. Fewer at the end, and then none.
    pub fn read(&mut self, frames: usize) -> Vec<f32> {
        if self.ended {
            return Vec::new();
        }
        let mut out = vec![0.0_f32; frames * 2];
        // SAFETY: there's room for `frames` pairs.
        let n = unsafe {
            let (rate, to) = (RATE as i32, out.as_mut_ptr());
            ffi::openmpt_module_read_interleaved_float_stereo(self.module, rate, frames, to)
        };
        self.ended = n == 0 && frames > 0;
        out.truncate(n.min(frames) * 2);
        out
    }

    pub fn ended(&self) -> bool {
        self.ended
    }

    /// Go to a time, and say where that is. libopenmpt goes to the beginning of a row near it, so the
    /// rest is played unheard. Rows take a tenth of a second, but in a damaged file one can last days:
    /// then it's the row's beginning.
    pub fn seek(&mut self, to: Duration) -> Duration {
        self.seek_within(to, LONGEST_RUN_UP)
    }

    fn seek_within(&mut self, to: Duration, run_up: Duration) -> Duration {
        self.ended = to >= self.duration();
        if self.ended {
            return to;
        }
        let mut at = Duration::MAX;
        for early in [0, 250, 3000, u64::MAX] {
            let start = to
                .saturating_sub(Duration::from_millis(early))
                .as_secs_f64();
            // SAFETY: the module is open, here and below.
            at = seconds(unsafe { ffi::openmpt_module_set_position_seconds(self.module, start) });
            if at <= to {
                break;
            }
        }
        let rest = to.saturating_sub(at);
        if rest > run_up {
            return at;
        }
        let mut left = (rest.as_secs_f64() * f64::from(RATE)).round() as usize;
        while left > 0 && !self.ended {
            let some = left.min(RATE as usize / 4);
            self.read(some);
            left -= some;
        }
        to
    }

    pub fn position(&self) -> Duration {
        seconds(unsafe { ffi::openmpt_module_get_position_seconds(self.module) })
    }

    pub fn duration(&self) -> Duration {
        seconds(unsafe { ffi::openmpt_module_get_duration_seconds(self.module) })
    }

    /// What will be heard next.
    pub fn place(&self) -> Place {
        let (order, row) = unsafe {
            (
                ffi::openmpt_module_get_current_order(self.module),
                ffi::openmpt_module_get_current_row(self.module),
            )
        };
        Place {
            order: order.max(0) as usize,
            row: row.max(0) as usize,
        }
    }

    fn said(&self, key: &str) -> String {
        let key = CString::new(key).unwrap_or_default();
        own(unsafe { ffi::openmpt_module_get_metadata(self.module, key.as_ptr()) })
    }

    fn channels(&self) -> usize {
        unsafe { ffi::openmpt_module_get_num_channels(self.module) }.max(0) as usize
    }

    /// From where it is now, so before it has been performed.
    fn opening(&self) -> crate::Opening {
        const ROWS: usize = 21;
        let used = self.used_channels();
        let Place { order, row: first } = self.place();
        let (pattern, count) = self.pattern(order).unwrap_or_default();
        let row = |r| {
            let mut all = self.row(pattern, r, 13);
            let used = used.iter();
            used.map(|&c| all.get_mut(c).map(std::mem::take).unwrap_or_default())
                .collect()
        };
        let rows = (first..count).take(ROWS).map(row).collect();
        crate::Opening { used, first, rows }
    }

    pub fn facts(&self) -> Facts {
        let m = self.module;
        let line = |text: String| text.trim_end().to_string();
        let names =
            |count: i32, name: unsafe extern "C" fn(*mut ffi::Mod, i32) -> *const c_char| {
                // SAFETY: the index is below the count.
                let all = (0..count.max(0)).map(|i| line(own(unsafe { name(m, i) })));
                let mut all: Vec<String> = all.collect();
                while all.last().is_some_and(String::is_empty) {
                    all.pop();
                }
                all
            };
        unsafe {
            Facts {
                opening: self.opening().into(),
                title: line(self.said("title")),
                artist: line(self.said("artist")),
                format: self.said("type_long"),
                short_format: self.said("type"),
                tracker: self.said("tracker"),
                date: self.said("date"),
                message: line(self.said("message_raw"))
                    .replace("\r\n", "\n")
                    .replace('\r', "\n"),
                instruments: names(
                    ffi::openmpt_module_get_num_instruments(m),
                    ffi::openmpt_module_get_instrument_name,
                ),
                samples: names(
                    ffi::openmpt_module_get_num_samples(m),
                    ffi::openmpt_module_get_sample_name,
                ),
                channels: self.channels(),
                patterns: ffi::openmpt_module_get_num_patterns(m).max(0) as usize,
                orders: ffi::openmpt_module_get_num_orders(m).max(0) as usize,
                songs: ffi::openmpt_module_get_num_subsongs(m).max(0) as usize,
                duration: self.duration(),
                tempo: ffi::openmpt_module_get_current_estimated_bpm(m),
            }
        }
    }

    /// Come to a time that somebody else is playing: a step further unheard, or a jump.
    pub fn follow(&mut self, to: Duration) {
        /// Further than this, a jump is less work.
        const STEP: Duration = Duration::from_secs(1);
        let at = self.position();
        if at > to + Duration::from_millis(30) || to > at + STEP || self.ended {
            self.seek(to);
            return;
        }
        let mut left = (to.saturating_sub(at).as_secs_f64() * f64::from(RATE)) as usize;
        while left > 0 && !self.ended {
            let some = left.min(1024);
            self.read(some);
            left -= some;
        }
    }

    /// How loud each channel is right now, from 0 to 1.
    pub fn levels(&self) -> Vec<f32> {
        let one = |c: usize| {
            // SAFETY: the channel is below the count.
            let level =
                unsafe { ffi::openmpt_module_get_current_channel_vu_mono(self.module, c as i32) };
            if level.is_finite() {
                level.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        (0..self.channels()).map(one).collect()
    }

    /// The channels with something in them, anywhere in the song. Many files have a lot of empty ones.
    pub fn used_channels(&self) -> Vec<usize> {
        let mut left: Vec<usize> = (0..self.channels()).collect();
        let mut used = Vec::new();
        // SAFETY: libopenmpt answers 0 for what isn't there.
        let orders = unsafe { ffi::openmpt_module_get_num_orders(self.module) }.max(0) as usize;
        let mut patterns: Vec<_> = (0..orders).filter_map(|o| self.pattern(o)).collect();
        patterns.sort_unstable();
        patterns.dedup();
        for (pattern, rows) in patterns {
            left.retain(|&channel| {
                let found = (0..rows).any(|row| !self.is_empty(pattern, row, channel));
                if found {
                    used.push(channel);
                }
                !found
            });
        }
        used.sort_unstable();
        used
    }

    fn is_empty(&self, pattern: usize, row: usize, channel: usize) -> bool {
        let command = ffi::openmpt_module_get_pattern_row_channel_command;
        let (p, r, c) = (pattern as i32, row as i32, channel as i32);
        // SAFETY: libopenmpt checks all three, and answers 0 for what isn't there.
        (0..6).all(|what| unsafe { command(self.module, p, r, c, what) } == 0)
    }

    /// The pattern an order plays, and how many rows it has. `None` where it only separates songs.
    pub fn pattern(&self, order: usize) -> Option<(usize, usize)> {
        let order = i32::try_from(order).ok()?;
        // SAFETY: libopenmpt answers -1 or 0 for what isn't there.
        let (pattern, rows) = unsafe {
            let pattern = ffi::openmpt_module_get_order_pattern(self.module, order);
            (
                pattern,
                ffi::openmpt_module_get_pattern_num_rows(self.module, pattern),
            )
        };
        (pattern >= 0 && rows > 0).then_some((pattern as usize, rows as usize))
    }

    /// What every channel does in a row of a pattern, `width` characters each.
    pub fn row(&self, pattern: usize, row: usize, width: usize) -> Vec<Cell> {
        let (Ok(p), Ok(r)) = (i32::try_from(pattern), i32::try_from(row)) else {
            return Vec::new();
        };
        let cell = |channel: usize| {
            let c = channel as i32;
            if self.is_empty(pattern, row, channel) {
                return Cell::new();
            }
            // SAFETY: libopenmpt checks all three, and gives an empty text for what isn't there.
            unsafe {
                let write = ffi::openmpt_module_format_pattern_row_channel;
                own(write(self.module, p, r, c, width, 0))
            }
        };
        (0..self.channels()).map(cell).collect()
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        // SAFETY: made in `open`, freed once.
        unsafe { ffi::openmpt_module_destroy(self.module) }
    }
}

fn seconds(n: f64) -> Duration {
    Duration::try_from_secs_f64(n.max(0.0)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::greetings;

    /// Four thousand samples of 1 MB that are all the same place in a file of 17 KB.
    #[test]
    fn a_small_file_cant_unpack_to_gigabytes() {
        let file = |samples: u16| {
            let mut it = vec![0u8; 0xc0];
            it[..4].copy_from_slice(b"IMPM");
            it[0x20..0x22].copy_from_slice(&2u16.to_le_bytes());
            it[0x24..0x26].copy_from_slice(&samples.to_le_bytes());
            it[0x28..0x2c].copy_from_slice(&[0x14, 0x02, 0x14, 0x02]);
            it.extend([255, 255]);
            let header = it.len() as u32 + 4 * u32::from(samples);
            it.extend((0..samples).flat_map(|_| header.to_le_bytes()));
            let mut sample = [0u8; 0x50];
            sample[..4].copy_from_slice(b"IMPS");
            sample[0x12] = 0b0111;
            sample[0x30..0x34].copy_from_slice(&262_144u32.to_le_bytes());
            it.extend(sample);
            it
        };
        assert_eq!(unpacked(&file(3)), 3 << 20);
        let said = Module::open(&file(3999)).err().unwrap();
        assert!(said.to_string().contains("too large"), "{said}");
        for damaged in [&file(9)[..0xc4], &file(9)[..0x21], b"IMPM"] {
            let _ = (unpacked(damaged), Module::open(damaged));
        }
    }

    #[test]
    fn what_its_author_left_in_it() {
        assert!(version().starts_with("0.8."), "{}", version());
        let file = greetings();
        assert!(is_module(&file[..file.len().min(2048)], file.len() as u64));
        let module = Module::open(&file).unwrap();
        let facts = module.facts();
        assert_eq!(facts.title, "city lights");
        let names = [
            "square wave",
            "",
            "greetings to",
            "  everybody",
            "at the party",
        ];
        assert_eq!(facts.samples, names);
        assert_eq!((facts.channels, facts.orders, facts.patterns), (4, 1, 1));
        assert_eq!(facts.short_format, "mod");
        assert_eq!(facts.message, "", "the names aren't a message");
        // 64 rows of 6 ticks at 50 a second.
        assert!(
            (facts.duration.as_secs_f64() - 7.68).abs() < 0.02,
            "{facts:?}"
        );
        assert!((facts.tempo - 125.0).abs() < 1.0, "{}", facts.tempo);
    }

    #[test]
    fn its_sound() {
        let mut module = Module::open(&greetings()).unwrap();
        let (mut all, mut places) = (vec![], vec![]);
        while !module.ended() {
            places.push(module.place());
            all.extend(module.read(4800));
        }
        let length = all.len() as f64 / 2.0 / f64::from(RATE);
        // The last note may ring on for a moment.
        assert!((7.6..=7.8).contains(&length), "{length}");
        let loudest = all.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!((0.05..=1.0).contains(&loudest), "{loudest}");
        assert!(places
            .windows(2)
            .all(|w| w[0].row <= w[1].row || w[1].row == 0));
        assert!(places.iter().any(|p| p.row > 60));
        assert!(module.read(100).is_empty());

        assert_eq!(module.seek(Duration::from_secs(4)), Duration::from_secs(4));
        let at = module.position().as_secs_f64();
        assert!((at - 4.0).abs() < 0.001, "{at}");
        assert!(!module.ended() && module.read(100).len() == 200);
        module.seek(Duration::from_secs(60));
        assert!(module.ended() && module.read(100).is_empty());
        module.seek(Duration::ZERO);
        assert_eq!(module.read(480), all[..960]);
    }

    #[test]
    fn its_notes() {
        let module = Module::open(&greetings()).unwrap();
        assert_eq!(module.pattern(0), Some((0, 64)));
        assert_eq!(module.pattern(1), None);
        let row = module.row(0, 16, 13);
        assert_eq!(row.len(), 4);
        assert!(
            row[0].contains("01") && row[1..].iter().all(String::is_empty),
            "{row:?}"
        );
        assert!(module.row(0, 17, 13).iter().all(String::is_empty));
        assert!(module.row(9, 900, 13).iter().all(String::is_empty));
    }

    #[test]
    fn following_what_somebody_else_plays() {
        let ms = Duration::from_millis;
        let mut module = Module::open(&greetings()).unwrap();
        assert_eq!(module.used_channels(), [0]);
        // A row takes 120 ms, and the note comes in every 16th.
        for (at, row) in [
            (0, 0),
            (130, 1),
            (1900, 15),
            (1930, 16),
            (400, 3),
            (7000, 58),
        ] {
            module.follow(ms(at));
            assert_eq!(module.place().row, row, "at {at} ms");
            assert!(module.position().abs_diff(ms(at)) < ms(1), "at {at} ms");
        }
        module.follow(ms(1930));
        module.follow(ms(1960));
        let levels = module.levels();
        assert_eq!(levels.len(), 4);
        assert!(levels[0] > 0.05 && levels[1..] == [0.0; 3], "{levels:?}");
        module.follow(ms(60_000));
        assert!(module.ended());
        module.follow(ms(130));
        assert_eq!(module.place().row, 1);
    }

    #[test]
    fn what_isnt_one() {
        let file = greetings();
        assert!(Module::open(b"").is_err() && !is_module(b"", 0));
        assert!(Module::open(&[7; 5000]).is_err() && !is_module(&[7; 2048], 5000));
        for end in (0..file.len()).step_by(97) {
            if let Ok(mut module) = Module::open(&file[..end]) {
                module.facts();
                module.read(4800);
            }
        }
    }

    /// libopenmpt's own, from trackers of four kinds: `cargo test -p blaze-modules --features openmpt
    /// -- --ignored theirs --nocapture`, and with `BLAZE_MODULE_FOLDER=<folder>` other files.
    #[test]
    #[ignore = "prints what's in modules"]
    fn theirs() {
        let theirs = concat!(env!("CARGO_MANIFEST_DIR"), "/vendor/libopenmpt/test");
        let folder = std::env::var("BLAZE_MODULE_FOLDER").unwrap_or(theirs.into());
        for file in std::fs::read_dir(folder).unwrap().flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            if !crate::is_module_name(&name) {
                continue;
            }
            let bytes = std::fs::read(file.path()).unwrap();
            let began = std::time::Instant::now();
            let mut module = match Module::open(&bytes) {
                Ok(module) => module,
                Err(why) => {
                    println!("{name}: {why}");
                    continue;
                }
            };
            let opened = began.elapsed();
            println!("{name}: {:#?}", module.facts());
            for row in 0..4 {
                println!("  {row:02} {}", module.row(0, row, 13).join(" | "));
            }
            let began = std::time::Instant::now();
            let mut frames = 0;
            while !module.ended() && frames < 600 * RATE as usize {
                frames += module.read(4800).len() / 2;
            }
            let played = frames as f64 / f64::from(RATE);
            let times = played / began.elapsed().as_secs_f64();
            println!("  opened in {opened:?}, {played:.1} s at {times:.0} times the speed\n");
        }
    }
    /// The longest first row ProTracker can write, 38 seconds: tempo 32, speed 31, delayed 15 times.
    #[test]
    fn a_row_that_lasts() {
        let mut file = greetings();
        let notes = 20 + 31 * 30 + 134;
        let effects = [[0x0F, 0x20], [0x0F, 0x1F], [0x0E, 0xEF]];
        for (channel, effect) in effects.iter().enumerate() {
            file[notes + channel * 4 + 2..][..2].copy_from_slice(effect);
        }
        let mut module = Module::open(&file).unwrap();
        let to = Duration::from_secs(30);
        assert_eq!(module.seek(to), to);
        assert!(module.position().abs_diff(to) < Duration::from_millis(1));
        // Further into a row than it may play unheard, it stays at the beginning.
        assert_eq!(module.seek_within(to, to / 2), Duration::ZERO);
        assert_eq!(
            (module.position(), module.read(480).len()),
            (Duration::ZERO, 960)
        );
    }

    /// Damaged ones, for a minute: nothing may crash or take long.
    /// `cargo test --release -p blaze-modules --features openmpt -- --ignored damaged --nocapture`
    #[test]
    #[ignore = "takes a minute"]
    fn damaged() {
        let theirs = concat!(env!("CARGO_MANIFEST_DIR"), "/vendor/libopenmpt/test");
        let files = std::fs::read_dir(theirs).unwrap().flatten();
        let files = files.filter(|f| crate::is_module_name(&f.file_name().to_string_lossy()));
        let mut files: Vec<Vec<u8>> = files.map(|f| std::fs::read(f.path()).unwrap()).collect();
        files.push(greetings());
        let one = |worker: u64| {
            let mut seed = worker * 7919 + 1;
            let mut random = |below: usize| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 11) as usize % below.max(1)
            };
            let (mut tried, mut opened, mut slowest) = (0, 0, Duration::ZERO);
            let began = std::time::Instant::now();
            while began.elapsed() < Duration::from_secs(50) {
                let mut file = files[random(files.len())].clone();
                for _ in 0..=random(12) {
                    // Most of what matters is near the beginning.
                    let near = if random(3) > 0 {
                        file.len().min(1200)
                    } else {
                        file.len()
                    };
                    let at = random(near);
                    file[at] = [0, 1, 0x7F, 0x80, 0xFF, random(256) as u8][random(6)];
                }
                if random(8) == 0 {
                    file.truncate(random(file.len()));
                }
                let start = std::time::Instant::now();
                if let Ok(mut module) = Module::open(&file) {
                    opened += 1;
                    let facts = module.facts();
                    module.read(4800);
                    module.seek(facts.duration / 2);
                    module.read(4800);
                    for order in 0..facts.orders.min(4) {
                        if let Some((pattern, rows)) = module.pattern(order) {
                            module.row(pattern, rows - 1, 13);
                        }
                    }
                }
                tried += 1;
                if start.elapsed() > slowest {
                    slowest = start.elapsed();
                    if slowest > Duration::from_secs(1) {
                        let to = std::env::temp_dir().join(format!("slow-{worker}-{tried}.mod"));
                        std::fs::write(&to, &file).unwrap();
                        println!("{slowest:?}: {}", to.display());
                    }
                }
            }
            (tried, opened, slowest)
        };
        std::thread::scope(|s| {
            let one = &one;
            let workers: Vec<_> = (0..4).map(|w| s.spawn(move || one(w))).collect();
            for (tried, opened, slowest) in workers.into_iter().map(|w| w.join().unwrap()) {
                println!("{tried} files, {opened} opened, the slowest took {slowest:?}");
            }
        });
    }
}
