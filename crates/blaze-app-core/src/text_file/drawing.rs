//! Pictures that people write by hand, an `.svg` or a `.scad`: whether the viewer shows them, or their source (task #173).
//!
//! It's one choice for all of them, so that whoever goes through a folder in Source stays in Source. Only the viewer knows about it
//! ([`crate::video::item_kind`]). For the file browser, the filters and the small pictures such a file is the drawing it always was
//! ([`crate::video::file_kind`]). It isn't kept: Blaze starts with the pictures.

use super::names::TextKind;

/// A drawing whose file is a text that people read and write. An `.svgz` is compressed, and a `.dxf` is a text for programs.
pub fn is_drawing(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    super::enabled()
        && ["svg", "scad"]
            .iter()
            .any(|e| e.eq_ignore_ascii_case(ending))
}

/// What the viewer shows instead of the picture, if it shows the source.
pub(crate) fn source_of(name: &str) -> Option<TextKind> {
    (as_source() && !AS_FILES.get() && is_drawing(name)).then_some(TextKind::Code)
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

/// Until it's dropped, drawings are pictures for this thread whatever the viewer shows: it makes their small pictures.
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
