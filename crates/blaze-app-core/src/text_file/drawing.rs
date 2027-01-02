//! Pictures that people write by hand, an `.svg` or a `.scad`: whether the viewer shows them, or their source (task #173).
//!
//! It's one choice for all of them, so that whoever goes through a folder in Source stays in Source. Only the viewer knows about it
//! ([`crate::video::item_kind`]). For the file browser, the filters and the small pictures such a file is the drawing it always was
//! ([`crate::video::file_kind`]). It isn't kept: Blaze starts with the pictures.

use super::names::TextKind;

/// A drawing whose file is a text that people read and write. An `.svgz` is compressed, and a `.dxf` is a text for programs.
pub fn is_drawing(name: &str) -> bool {
    super::enabled() && (ends_with(name, "svg") || ends_with(name, "scad") && openscad_is_there())
}

/// An OpenSCAD design where there's no OpenSCAD to draw it: then it's a text like any other, and has only its source.
pub(super) fn is_only_text(name: &str) -> bool {
    ends_with(name, "scad") && !openscad_is_there()
}

fn ends_with(name: &str, ending: &str) -> bool {
    let mine = name.rsplit_once('.').map(|(_, mine)| mine);
    mine.is_some_and(|mine| mine.eq_ignore_ascii_case(ending))
}

fn openscad_is_there() -> bool {
    #[cfg(test)]
    if let Some(there) = tests::OPENSCAD.get() {
        return there;
    }
    blaze_decode::is_supported_extension("scad")
}

/// What the viewer shows instead of the picture, if it shows the source.
pub(crate) fn source_of(name: &str) -> Option<TextKind> {
    // A design's picture is another program's work, and nobody who reads its source has asked for that.
    let picture = AS_FILES.get() && !ends_with(name, "scad");
    (as_source() && !picture && is_drawing(name)).then_some(TextKind::Code)
}

/// Whoever asks wants to know about the file, and not about what the viewer shows of it ([`AsFiles`]).
pub(crate) fn as_files() -> bool {
    AS_FILES.get()
}

/// Whether a program has squeezed this `.svg` into a few endless lines. Asks the disk, so only on a worker. Nothing is downloaded for it.
pub(crate) fn is_squeezed(path: &std::path::Path) -> bool {
    use super::pretty::{self, Kind, BEGINNING};
    use std::io::Read;
    let read = || -> std::io::Result<Vec<u8>> {
        let about = std::fs::metadata(path)?;
        if !about.is_file() || crate::browse_counts::in_the_cloud(&about) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let mut bytes = Vec::new();
        let file = std::fs::File::open(path)?;
        file.take(BEGINNING as u64).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    read().is_ok_and(|bytes| pretty::is_squeezed(Kind::Markup, &String::from_utf8_lossy(&bytes)))
}

#[cfg(not(test))]
mod choice {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SOURCE: AtomicBool = AtomicBool::new(false);

    pub fn as_source() -> bool {
        SOURCE.load(Ordering::Relaxed)
    }

    pub fn show_source(on: bool) {
        SOURCE.store(on, Ordering::Relaxed);
    }
}

/// A test's choice is only its own.
#[cfg(test)]
mod choice {
    thread_local! {
        static SOURCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    pub fn as_source() -> bool {
        SOURCE.get()
    }

    pub fn show_source(on: bool) {
        SOURCE.set(on);
    }
}

pub use choice::as_source;
pub(crate) use choice::show_source;

thread_local! {
    static AS_FILES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Until it's dropped, an `.svg` is a picture for this thread whatever the viewer shows: it makes the small ones.
pub(crate) struct AsFiles(bool);

impl AsFiles {
    pub fn now() -> Self {
        AsFiles(AS_FILES.replace(true))
    }
}

impl Drop for AsFiles {
    fn drop(&mut self) {
        AS_FILES.set(self.0);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    thread_local! {
        /// Whether a test's computer has OpenSCAD. `None`: as this one is.
        pub(crate) static OPENSCAD: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }

    #[test]
    fn a_design_without_openscad_is_a_text() {
        OPENSCAD.set(Some(true));
        assert!(is_drawing("box.scad") && is_drawing("A.SVG"));
        assert_eq!(crate::text_file::kind_of("box.scad"), None);
        OPENSCAD.set(Some(false));
        assert!(!is_drawing("box.SCAD") && is_drawing("a.svg"));
        assert_eq!(crate::text_file::kind_of("box.SCAD"), Some(TextKind::Code));
        assert_eq!(crate::text_file::kind_of("a.svg"), None);
        for other in ["a.svgz", "b.dxf", "scad", "c.txt"] {
            assert!(!is_drawing(other), "{other}");
        }
    }
}
