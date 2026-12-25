use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::null_mut;
use std::time::Duration;

use crate::ffi;

/// What a module is performed at: the rate most devices run at, so nothing converts it again.
pub const RATE: u32 = 48_000;
/// Larger ones exist, but not among those people keep: a file claims memory as it's opened.
const LARGEST: usize = 64 << 20;

/// libopenmpt can't read it, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotAModule(pub String);

impl std::fmt::Display for NotAModule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotAModule {}

/// What the file says about itself. Empty when it doesn't.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub title: String,
    pub artist: String,
    /// "Impulse Tracker", and "it".
    pub format: String,
    pub short_format: String,
    /// The program that seems to have saved it.
    pub tracker: String,
    /// ISO 8601.
    pub date: String,
    /// The author's, where the format has a place for one.
    pub message: String,
    /// With empty ones between them, since many authors wrote their greetings here, a line in each.
    pub instruments: Vec<String>,
    pub samples: Vec<String>,
    pub channels: usize,
    pub patterns: usize,
    /// How many patterns are played one after the other.
    pub orders: usize,
    pub songs: usize,
    pub duration: Duration,
    /// Beats a minute at the beginning, as far as can be told.
    pub tempo: f64,
}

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

impl Module {
    /// The bytes aren't needed afterwards.
    pub fn open(bytes: &[u8]) -> Result<Module, NotAModule> {
        if bytes.len() > LARGEST {
            return Err(NotAModule("it's too large for a module".into()));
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

    /// Go to a time. libopenmpt goes to the beginning of a row near it, so the rest is played unheard.
    pub fn seek(&mut self, to: Duration) {
        self.ended = to >= self.duration();
        if self.ended {
            return;
        }
        // Rows take a tenth of a second, and in a very slow song some seconds.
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
        let mut left = (to.saturating_sub(at).as_secs_f64() * f64::from(RATE)).round() as usize;
        while left > 0 && !self.ended {
            let some = left.min(RATE as usize / 4);
            self.read(some);
            left -= some;
        }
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
            // SAFETY: libopenmpt checks all three, and gives an empty text or 0 for what isn't there.
            unsafe {
                let command = ffi::openmpt_module_get_pattern_row_channel_command;
                let nothing = (0..6).all(|what| command(self.module, p, r, c, what) == 0);
                if nothing {
                    return Cell::new();
                }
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

    /// A ProTracker module: one pattern, one square-wave sample that plays a note in every 16th row of
    /// the first channel, and greetings where the other samples' names go.
    fn greetings() -> Vec<u8> {
        let mut file = Vec::new();
        let text = |of: &str, len: usize| {
            let mut bytes = of.as_bytes().to_vec();
            bytes.resize(len, 0);
            bytes
        };
        file.extend(text("city lights", 20));
        let names = [
            "square wave",
            "",
            "greetings to",
            "  everybody",
            "at the party",
        ];
        for i in 0..31 {
            file.extend(text(names.get(i).unwrap_or(&""), 22));
            // The length in words, no fine tuning, full volume, and a loop over all of it.
            let words: u16 = if i == 0 { 16 } else { 0 };
            file.extend(words.to_be_bytes());
            file.extend([0, if i == 0 { 64 } else { 0 }, 0, 0]);
            file.extend(words.max(1).to_be_bytes());
        }
        file.extend([1, 127]);
        file.extend([0; 128]);
        file.extend(b"M.K.");
        for row in 0..64 {
            for channel in 0..4 {
                // Period 214 is C-3 on an Amiga, and the sample's number is in two halves.
                let note = channel == 0 && row % 16 == 0;
                file.extend(if note { [0, 214, 0x10, 0] } else { [0; 4] });
            }
        }
        file.extend((0..32).map(|i| if i < 16 { 100_u8 } else { 156 }));
        file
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

        module.seek(Duration::from_secs(4));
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
    /// -- --ignored theirs --nocapture`, and with `BLAZE_MODULES=<folder>` other files.
    #[test]
    #[ignore = "prints what's in modules"]
    fn theirs() {
        let theirs = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../third_party/libopenmpt/test"
        );
        let folder = std::env::var("BLAZE_MODULES").unwrap_or(theirs.into());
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
}
