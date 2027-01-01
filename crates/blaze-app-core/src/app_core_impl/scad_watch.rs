//! **OpenSCAD refresh** (task #171) — the `AppCore` half: which design to watch, and the
//! refresh when its watcher reports a rebuild. The subsystem is `scad_watch.rs`.

use std::sync::Arc;
use std::time::Instant;

use super::AppCore;
use crate::scad_watch::{Watch, Watcher, CORE_POLL};

impl AppCore {
    /// The design to watch: the item on screen, when it is an OpenSCAD design on disk.
    fn scad_watch_wanted(&self) -> Option<Watch> {
        let item = self.displayed_item?;
        if !matches!(
            crate::video::item_kind(self.source.as_ref(), item),
            crate::video::LibraryItemKind::Image
        ) {
            return None;
        }
        self.source.beside(item)?;
        let name = crate::engine::item_decode_name(self.source.as_ref(), item);
        let scad = std::path::Path::new(name.as_ref())
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("scad"));
        scad.then(|| Watch {
            item,
            content_gen: self.content_gen,
            name: name.into_owned(),
            source: Arc::clone(&self.source),
        })
    }

    /// Per-tick upkeep: point the watcher at the design on screen (or at nothing), and refresh
    /// the design when its rebuild is ready.
    pub(crate) fn pump_scad_watch(&mut self) {
        let wanted = self.scad_watch_wanted();
        let key = wanted.as_ref().map(|w| (w.item, w.content_gen));
        let st = &mut self.scad_watch;
        if key != st.watching {
            // No thread is started just to watch nothing.
            if wanted.is_some() || st.worker.is_some() {
                let alive = st.worker.get_or_insert_with(Watcher::new).watch(wanted);
                if !alive {
                    st.worker = None;
                }
            }
            st.watching = key;
        }
        let Some(worker) = st.worker.as_ref() else {
            return;
        };
        for done in worker.drain() {
            let current = Some((done.item, done.content_gen)) == self.scad_watch.watching
                && self.playlist.current() == Some(done.item);
            if current {
                self.refresh_scad_design(done.item, done.built);
            }
        }
    }

    /// Swap the rebuilt design in, as a saved rotation swaps in the rewritten photo: the pixels
    /// behind this index changed. The rebuild is already kept, so the decode here is a parse
    /// and a draw. Its file is read again for that, so one from another drive is left to the pool,
    /// and the picture before stays up meanwhile (task #322). A live view on it stays up, camera
    /// and all, until the new model lands; one whose rebuild (`built` false) or still failed gives
    /// way to the error.
    pub(crate) fn refresh_scad_design(&mut self, item: usize, built: bool) {
        self.meta_cache.remove(&item);
        self.exif_cache.remove(&item);
        self.failed.remove(&item);
        self.failed_reason.remove(&item);
        self.preview_resident.remove(&item);
        self.upgrade_done.remove(&item);
        let live = self
            .live_model
            .ready
            .as_ref()
            .is_some_and(|r| r.item == item);
        if live && !built {
            self.leave_live_model(); // the error replaces the model
        }
        self.invalidate_content();
        // Carried into the new generation BEFORE the new still is presented: every photo present
        // hides the mesh, and only a draw that finds the live view ready for what's on screen
        // puts it back. (Carried after, the still covered the turned model until the next nudge.)
        if live && built {
            if let Some(ready) = self.live_model.ready.as_mut() {
                ready.content_gen = self.content_gen;
                self.live_model.reload = true;
            }
        }
        if !self.is_elsewhere(item) {
            self.load_current_sync();
        }
        // Read before the prefetch: it lifts the failure to retry it off the event loop.
        let broke = self.failed.contains(&item);
        self.target_item = self.playlist.current();
        self.request_prefetch();
        let still_up = self
            .live_model
            .ready
            .as_ref()
            .is_some_and(|r| r.item == item);
        if broke && still_up {
            // The file changed again between the rebuild and this read, and broke.
            self.leave_live_model();
            self.draw();
        }
    }

    /// While a design is watched, a short poll so a finished rebuild is swapped in promptly.
    pub(crate) fn scad_watch_wake(&self, now: Instant) -> Option<Instant> {
        self.scad_watch.watching.map(|_| now + CORE_POLL)
    }
}

#[cfg(test)]
mod tests {
    use crate::app_core_impl::test_support::test_core;

    #[test]
    fn only_a_design_on_disk_is_watched() {
        // Without OpenSCAD a design is a text, and nothing builds it anew.
        crate::text_file::drawing::tests::OPENSCAD.set(Some(true));
        let dir = std::env::temp_dir().join(format!("blaze-scad-wanted-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (design, photo) = (dir.join("box.scad"), dir.join("a.jpg"));
        std::fs::write(&design, "cube(1);").unwrap();
        std::fs::write(&photo, [0xFF, 0xD8]).unwrap();
        let mut core = test_core();
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(vec![design.clone(), photo]));
        core.displayed_item = Some(0);
        let w = core.scad_watch_wanted().expect("a design on disk");
        assert_eq!(w.name, design.to_string_lossy(), "watched under its path");
        core.displayed_item = Some(1);
        assert!(core.scad_watch_wanted().is_none(), "a photo");
        core.displayed_item = None;
        core.pump_scad_watch();
        assert!(
            core.scad_watch.worker.is_none(),
            "no thread to watch nothing"
        );
        assert!(core.scad_watch_wake(core.now).is_none());
        core.displayed_item = Some(0);
        core.pump_scad_watch();
        assert_eq!(core.scad_watch.watching, Some((0, core.content_gen)));
        assert!(
            core.scad_watch_wake(core.now).is_some(),
            "polls while watching"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A design from another drive is read again by a worker (task #322). When it's gone by then, that replaces the model
    /// as well.
    #[test]
    fn a_refresh_from_another_drive_reads_on_a_worker() {
        let mut core = test_core();
        let design = crate::readers::elsewhere("box.scad");
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(vec![design]));
        core.playlist = blaze_core::Playlist::new(1, 0);
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        let corner = "facet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 9 0 0\nvertex 0 9 0\nendloop\nendfacet";
        let stl = format!("solid a\n{corner}\nendsolid a\n");
        let limits = blaze_mesh::Limits::default();
        let model = blaze_decode::load_model("a.stl", stl.as_bytes(), &limits).unwrap();
        core.live_model.ready = Some(crate::live_model::Ready {
            item: 0,
            content_gen: core.content_gen,
            view: blaze_mesh::LiveView::new(&model).unwrap(),
        });
        core.refresh_scad_design(0, true);
        assert!(core.failed.is_empty(), "nobody has read it yet");
        assert!(core.live_model.ready.is_some());
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while core.failed.is_empty() {
            assert!(std::time::Instant::now() < end);
            std::thread::sleep(std::time::Duration::from_millis(1));
            core.drain_results();
        }
        assert!(core.live_model.ready.is_none(), "the error replaces it");
    }

    /// The refresh swaps the rebuilt design in, and a broken edit shows its error, where
    /// OpenSCAD is installed (skipped elsewhere, as on CI).
    #[test]
    fn a_refresh_shows_the_new_build_or_its_error() {
        if blaze_decode::openscad().is_none() {
            eprintln!("OpenSCAD not installed: skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("blaze-scad-refresh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let design = dir.join("box.scad");
        std::fs::write(&design, "cube(10);").unwrap();
        let mut core = test_core();
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(vec![design.clone()]));
        core.playlist = blaze_core::Playlist::new(1, 0);
        core.fit = Some(blaze_decode::FitBox {
            max_width: 200,
            max_height: 200,
        });
        core.load_current_sync();
        assert_eq!(core.displayed_item, Some(0));
        assert!(core.current.is_some(), "built and shown");
        let gen = core.content_gen;
        // A live view up on it, as after a turn.
        let bytes = std::fs::read(&design).unwrap();
        let model = blaze_decode::load_model(
            &design.to_string_lossy(),
            &bytes,
            &blaze_mesh::Limits::default(),
        )
        .unwrap();
        core.live_model.ready = Some(crate::live_model::Ready {
            item: 0,
            content_gen: gen,
            view: blaze_mesh::LiveView::new(&model).unwrap(),
        });

        // A broken edit: the error replaces the picture and the live view.
        std::fs::write(&design, "assert(false, \"too tall\"); cube(10);").unwrap();
        core.refresh_scad_design(0, true);
        assert_ne!(core.content_gen, gen, "a content change");
        assert!(core.current.is_none(), "the old picture is gone");
        assert!(core.live_model.ready.is_none(), "and so is the live view");

        // Fixed: shown again, and a live view on it would be carried, not dropped.
        core.live_model.ready = Some(crate::live_model::Ready {
            item: 0,
            content_gen: core.content_gen,
            view: blaze_mesh::LiveView::new(&model).unwrap(),
        });
        std::fs::write(&design, "cube(12);").unwrap();
        core.refresh_scad_design(0, true);
        assert!(
            !core.failed.contains(&0) && core.current.is_some(),
            "fixed: shown again"
        );
        let ready = core.live_model.ready.as_ref().expect("carried");
        assert_eq!(ready.content_gen, core.content_gen);
        assert!(core.live_model.reload, "and prepared again");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
