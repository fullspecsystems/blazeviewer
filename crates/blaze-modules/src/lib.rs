//! Tracker modules: the music of the Amiga, of demos and of old games (task #294). A module holds
//! short samples and the notes that play them, so libopenmpt performs it rather than decode it.
//!
//! Everything about a file comes from here: its sound, the message and the names its author left in
//! it, and its patterns. The crate knows nothing of Blaze.

#[cfg(feature = "openmpt")]
mod ffi;
#[cfg(feature = "openmpt")]
mod module;
#[cfg(feature = "openmpt")]
pub use module::{is_module, version, Cell, Module, NotAModule, Place, RATE};

use std::time::Duration;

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
    pub opening: std::sync::Arc<Opening>,
}

/// The beginning of a module's notes, to be shown before it plays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opening {
    /// The channels with something in them anywhere in the song, from 0.
    pub used: Vec<usize>,
    /// The number of its first row.
    pub first: usize,
    /// That row and up to 20 more, with what each of those channels plays in it.
    pub rows: Vec<Vec<String>>,
}

/// In bytes. Larger ones exist, but not among those people keep: a file claims memory as it's opened.
pub const LARGEST: usize = 64 << 20;

/// The usual names. libopenmpt reads more kinds, but nobody would look for them by name.
pub const EXTENSIONS: &[&str] = &[
    "mod", "xm", "it", "s3m", "mptm", "mtm", "669", "med", "okt", "ult", "stm", "far", "amf",
    "ams", "dbm", "digi", "dmf", "dsm", "gdm", "imf", "j2b", "mdl", "mt2", "psm", "ptm", "umx",
    "mo3",
];

/// MOV001.MOD, MOV00A.MOD: the MPEG films of JVC's, Panasonic's and Canon's camcorders.
fn is_camcorder_film(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let number = name
        .strip_prefix("mov")
        .and_then(|n| n.strip_suffix(".mod"));
    number.is_some_and(|n| n.len() == 3 && n.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Whether a file's name says it's a module. On the Amiga the kind came first: `mod.space debris`.
pub fn is_module_name(name: &str) -> bool {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let is = |part: &str| EXTENSIONS.iter().any(|e| part.eq_ignore_ascii_case(e));
    if name.eq_ignore_ascii_case("go.mod") {
        return false; // what a program in Go is made of
    }
    if is_camcorder_film(name) {
        return false;
    }
    let ends = name.rsplit_once('.').is_some_and(|(_, last)| is(last));
    ends || name
        .split_once('.')
        .is_some_and(|(first, _)| first.eq_ignore_ascii_case("mod"))
}

/// A ProTracker module: one pattern, one square-wave sample that plays a note in every 16th row of
/// the first channel, and greetings where the other samples' names go. For tests, here and in Blaze.
#[doc(hidden)]
pub fn greetings() -> Vec<u8> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for name in [
            "a.MOD",
            "song.xm",
            "dir.x/mod.space debris",
            "MOD.Axel F",
            "a.b.it",
        ] {
            assert!(is_module_name(name), "{name}");
        }
        for name in [
            "mod",
            "it",
            "a.mp3",
            "modern.txt",
            "src/go.mod",
            "MOV001.MOD",
            "dcim/mov0af.mod",
            "xm.zip",
            "dir.xm/readme",
        ] {
            assert!(!is_module_name(name), "{name}");
        }
    }
}
