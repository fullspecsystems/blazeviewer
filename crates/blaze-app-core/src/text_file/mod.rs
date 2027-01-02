//! Text files as an item (task #173): read in pieces, whatever their size. The plan is `.taskmaster/docs/text-files-plan.md`.
//!
//! Nothing in here asks for a whole file, and nothing maps one into memory: if a mapped file is cut short or its drive goes
//! away, touching it ends the process.

pub mod aloud;
pub mod beside;
pub mod drawing;
pub mod encoding;
pub mod find;
pub mod grammar;
pub mod json;
pub mod lines;
pub mod markdown;
pub mod names;
pub mod paint;
pub mod pattern;
pub mod pretty;
pub mod proven;
pub mod rows;
pub mod rtf;
pub mod session;
pub mod shown;
pub mod theme;
pub mod view;

/// The font of a DOS screen, as a TrueType font that's made once. Lines have to be exactly as high as it is, or its blocks don't join.
pub fn dos_font() -> &'static [u8] {
    use blaze_decode::blaze_ansi::{outline, Font};
    static MADE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    MADE.get_or_init(|| outline::truetype(&Font::vga16()))
}

pub mod wrap;

use std::sync::atomic::{AtomicU8, Ordering};

/// A text's size at first, in points, and how small and large it can be.
pub const SIZE: f32 = 13.0;
const SIZES: std::ops::RangeInclusive<f32> = 8.0..=40.0;

/// The nearest size there is: whole points.
pub fn size_near(size: f32) -> f32 {
    if size.is_finite() {
        size.round().clamp(*SIZES.start(), *SIZES.end())
    } else {
        SIZE
    }
}

/// Whether text files and scene art are part of the library (task #173). `BLAZE_TEXT=0` takes them out again, should somebody need that before a
/// release has shown that nobody does. Then it can go.
pub fn enabled() -> bool {
    // Every test runs with text files, as people will.
    #[cfg(test)]
    return FORCED.with(|f| f.get()).unwrap_or(true);
    #[cfg(not(test))]
    match SWITCHED.load(Ordering::Relaxed) {
        0 => {
            let on = std::env::var("BLAZE_TEXT").as_deref() != Ok("0");
            switch(on);
            on
        }
        n => n == 2,
    }
}

/// Not known yet, off, or on.
static SWITCHED: AtomicU8 = AtomicU8::new(0);

/// For the tests of a host.
pub fn switch(on: bool) {
    SWITCHED.store(if on { 2 } else { 1 }, Ordering::Relaxed);
}

#[cfg(test)]
thread_local! {
    static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Text files on or off for the thread of this test, until the guard drops.
#[cfg(test)]
pub(crate) fn force(on: bool) -> Forced {
    Forced(FORCED.with(|f| f.replace(Some(on))))
}

#[cfg(test)]
pub(crate) struct Forced(Option<bool>);

#[cfg(test)]
impl Drop for Forced {
    fn drop(&mut self) {
        FORCED.with(|f| f.set(self.0));
    }
}

/// What a file called `name` holds, if text files are [`enabled`] and that's one.
pub fn kind_of(name: &str) -> Option<names::TextKind> {
    if !enabled() {
        return None;
    }
    let design = || drawing::is_only_text(name).then_some(names::TextKind::Code);
    names::kind_of(name).or_else(design)
}
