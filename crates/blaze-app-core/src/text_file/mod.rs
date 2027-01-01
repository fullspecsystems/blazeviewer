//! Text files as an item (task #173): read in pieces, whatever their size. The plan is `.taskmaster/docs/text-files-plan.md`.
//!
//! Nothing in here asks for a whole file, and nothing maps one into memory: if a mapped file is cut short or its drive goes
//! away, touching it ends the process.

pub mod encoding;
pub mod lines;
pub mod names;
pub mod rows;
pub mod session;
pub mod shown;
pub mod view;
pub mod wrap;

/// Whether text files are part of the library. Until the text view is finished, only with `BLAZE_TEXT=1`. Read once per process. Tests
/// set it per thread with [`force`].
pub fn enabled() -> bool {
    #[cfg(test)]
    if let Some(on) = FORCED.with(|f| f.get()) {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("BLAZE_TEXT").is_ok_and(|v| v == "1"))
}

#[cfg(test)]
thread_local! {
    static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Text files on or off, for the thread of this test.
#[cfg(test)]
pub(crate) fn force(on: bool) {
    FORCED.with(|f| f.set(Some(on)));
}

/// What a file called `name` holds, if text files are [`enabled`] and that's one.
pub fn kind_of(name: &str) -> Option<names::TextKind> {
    if enabled() {
        names::kind_of(name)
    } else {
        None
    }
}
