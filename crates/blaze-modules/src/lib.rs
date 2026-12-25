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
pub use module::{is_module, version, Cell, Facts, Module, NotAModule, Place, RATE};

/// The usual names. libopenmpt reads more kinds, but nobody would look for them by name.
pub const EXTENSIONS: &[&str] = &[
    "mod", "xm", "it", "s3m", "mptm", "mtm", "669", "med", "okt", "ult", "stm", "far", "amf",
    "ams", "dbm", "digi", "dmf", "dsm", "gdm", "imf", "j2b", "mdl", "mt2", "psm", "ptm", "umx",
    "mo3",
];

/// Whether a file's name says it's a module. On the Amiga the kind came first: `mod.space debris`.
pub fn is_module_name(name: &str) -> bool {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let is = |part: &str| EXTENSIONS.iter().any(|e| part.eq_ignore_ascii_case(e));
    let ends = name.rsplit_once('.').is_some_and(|(_, last)| is(last));
    ends || name
        .split_once('.')
        .is_some_and(|(first, _)| first.eq_ignore_ascii_case("mod"))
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
            "xm.zip",
            "dir.xm/readme",
        ] {
            assert!(!is_module_name(name), "{name}");
        }
    }
}
