//! **OpenSCAD refresh** (task #171) — the subsystem: a design on screen rebuilds when it, or a
//! file it includes, uses or imports, changes on disk, the edit-in-your-editor, look-here loop
//! OpenSCAD's own "Automatic Reload and Preview" gives. The `AppCore` half is
//! `app_core_impl/scad_watch.rs` (two-halves rule).
//!
//! A thread compares the files' stamps (`blaze_decode::ScadDeps`) about once a [`POLL`] while a
//! design is displayed: off the event loop, because a stat on a sleeping network share can take
//! seconds. On a change it drops the builds that read the changed files and rebuilds the design
//! itself, so the core's refresh finds the new build kept and swaps it in at once. Only the
//! design on screen is watched, only while it is, and nothing is written.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use blaze_source::ItemSource;

/// How often the watched files are checked.
pub const POLL: Duration = Duration::from_millis(1000);

/// How often the core looks for a finished rebuild while a design is watched.
pub const CORE_POLL: Duration = Duration::from_millis(250);

/// The design to watch: an item of `source`, decoded under `name` (its path).
#[derive(Clone)]
pub struct Watch {
    pub item: usize,
    pub content_gen: u64,
    pub name: String,
    pub source: Arc<dyn ItemSource>,
}

/// A watched design changed and was rebuilt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rebuilt {
    pub item: usize,
    pub content_gen: u64,
    /// The rebuild made a model: false when the change broke the design.
    pub built: bool,
}

/// Handle to the watching thread. Dropping it ends the thread.
pub struct Watcher {
    tx: Sender<Option<Watch>>,
    rx: Receiver<Rebuilt>,
}

impl Watcher {
    pub fn new() -> Watcher {
        Watcher::with_poll(POLL)
    }

    pub(crate) fn with_poll(poll: Duration) -> Watcher {
        let (tx, watch_rx) = std::sync::mpsc::channel();
        let (done_tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("blaze-scad-watch".into())
            .spawn(move || watch_loop(&watch_rx, &done_tx, poll))
            .expect("spawn the OpenSCAD watcher");
        Watcher { tx, rx }
    }

    /// Watch this design instead, or nothing. `false` if the thread is gone.
    pub fn watch(&self, w: Option<Watch>) -> bool {
        self.tx.send(w).is_ok()
    }

    /// Rebuilds since the last drain.
    pub fn drain(&self) -> Vec<Rebuilt> {
        self.rx.try_iter().collect()
    }
}

impl Default for Watcher {
    fn default() -> Self {
        Self::new()
    }
}

fn watch_loop(rx: &Receiver<Option<Watch>>, tx: &Sender<Rebuilt>, poll: Duration) {
    // The design watched, and its files as its build found them (once it has been built).
    let mut current: Option<(Watch, Option<blaze_decode::ScadDeps>)> = None;
    loop {
        let msg = if current.is_some() {
            rx.recv_timeout(poll)
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match msg {
            Ok(w) => current = w.map(|w| (w, None)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let Some((w, deps)) = current.as_mut() else {
            continue;
        };
        let Some(files) = deps.as_ref() else {
            // Not built yet, or just switched to: its build's stamps are the baseline.
            *deps = blaze_decode::openscad_deps(&w.name);
            continue;
        };
        let changed = files.changed();
        if changed.is_empty() {
            continue;
        }
        blaze_decode::openscad_forget_builds_reading(&changed);
        // Rebuild here, off the event loop, so the core's refresh finds it kept. Hostile input
        // like any decode, hence the unwind guard.
        let built = w.source.bytes(w.item).is_ok_and(|bytes| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                blaze_decode::load_model(&w.name, &bytes, &blaze_mesh::Limits::default())
            }))
            .is_ok_and(|m| m.is_ok_and(|m| !m.is_empty()))
        });
        *deps = blaze_decode::openscad_deps(&w.name);
        let done = Rebuilt {
            item: w.item,
            content_gen: w.content_gen,
            built,
        };
        if tx.send(done).is_err() {
            return; // the core is gone
        }
    }
}

/// The core's refresh state.
#[derive(Default)]
pub struct WatchState {
    pub worker: Option<Watcher>,
    /// The design being watched: `(item, content_gen)`.
    pub watching: Option<(usize, u64)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn wait_for(w: &Watcher, secs: u64) -> Vec<Rebuilt> {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            let got = w.drain();
            if !got.is_empty() || Instant::now() > deadline {
                return got;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Editing a file the design includes rebuilds it, where OpenSCAD is installed (skipped
    /// elsewhere, as on CI).
    #[test]
    fn an_edited_include_rebuilds_the_design() {
        if blaze_decode::openscad().is_none() {
            eprintln!("OpenSCAD not installed: skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("blaze-scad-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("size.scad"), "size = 10;\n").unwrap();
        let design = dir.join("box.scad");
        std::fs::write(&design, "include <size.scad>\ncube(size);\n").unwrap();
        let source: Arc<dyn ItemSource> =
            Arc::new(blaze_source::FsSource::new(vec![design.clone()]));
        let name = design.to_string_lossy().into_owned();
        let width = |source: &Arc<dyn ItemSource>| {
            let bytes = source.bytes(0).unwrap();
            let m =
                blaze_decode::load_model(&name, &bytes, &blaze_mesh::Limits::default()).unwrap();
            m.bounds().unwrap().size()[0]
        };
        assert_eq!(width(&source), 10.0, "built once, as the display would");

        let w = Watcher::with_poll(Duration::from_millis(50));
        w.watch(Some(Watch {
            item: 0,
            content_gen: 7,
            name: name.clone(),
            source: Arc::clone(&source),
        }));
        std::thread::sleep(Duration::from_millis(200));
        assert!(w.drain().is_empty(), "nothing changed");

        // A stamp needs a visible change: another length is enough, whatever the clock.
        std::fs::write(dir.join("size.scad"), "size = 25;  \n").unwrap();
        let got = wait_for(&w, 10);
        assert_eq!(
            got,
            [Rebuilt {
                item: 0,
                content_gen: 7,
                built: true
            }]
        );
        assert_eq!(width(&source), 25.0, "the rebuild is what decodes now");

        // Watching nothing: further edits go unnoticed.
        w.watch(None);
        std::fs::write(dir.join("size.scad"), "size = 5;\n").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(w.drain().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
