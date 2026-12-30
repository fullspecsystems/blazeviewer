//! **Opening what somebody handed over** (task #322) — the `AppCore` half of [`crate::opening`].

use std::sync::mpsc::TryRecvError;

use super::*;
use crate::opening::{all_here, find, Answer, Found, Opening};
use crate::words::number;

impl AppCore {
    /// Open paths from the launch, a drop, the Open dialog or another program. `typed` is a launch's `--recursive` or
    /// `--no-recursive`. Nothing happens for no path at all.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>, typed: Option<bool>) {
        self.open_these(paths, typed, true);
    }

    /// The same for somebody who's only looking around in Browse. A click there isn't an explicit open, so its folder isn't
    /// remembered (ADR-022).
    pub(super) fn open_to_look(&mut self, paths: Vec<PathBuf>) {
        self.open_these(paths, None, false);
    }

    fn open_these(&mut self, paths: Vec<PathBuf>, typed: Option<bool>, remember: bool) {
        let paths = crate::opening::absolute(paths);
        let (recursive, shown) = (self.settings.recursive, self.settings.shown());
        if paths.is_empty() {
            return;
        }
        crate::readers::look_for_new_shares();
        if all_here(&paths) {
            let plan = crate::opening::plan(paths, recursive, typed);
            return self.open_asked_for(plan, remember);
        }
        let name = crate::dir_scan::scan_display_name(&paths);
        self.ask_what_is_there(name, move || find(paths, recursive, typed, shown));
        if let Some(opening) = &mut self.opening {
            opening.remember = remember;
        }
    }

    /// Browse comes back with a folder that somebody has opened, however that came about: with the Open dialog, a drop, Finder or Explorer, or in a
    /// terminal. For a photo that was double-clicked, that photo is all somebody wants to see. Going on to the next folder with a key opens
    /// one, too, but nobody has asked for anything else then.
    pub(super) fn open_asked_for(&mut self, plan: blaze_core::open::OpenPlan, remember: bool) {
        use blaze_core::open::{Cursor, Source};
        let is_folder = matches!(plan.source, Source::Scan { .. }) && plan.cursor == Cursor::First;
        if remember && is_folder {
            self.bring_browse_back();
        }
        self.open_and(plan.source, plan.cursor, remember);
    }

    /// Have a worker look, and go on in [`poll_opening`](Self::poll_opening). A thread of its own, like a scan's: what
    /// somebody opens shouldn't wait in line behind the details of photos.
    pub(super) fn ask_what_is_there(
        &mut self,
        name: String,
        look: impl FnOnce() -> Found + Send + 'static,
    ) {
        self.stay_open();
        // Next Folder is still looking for one, and it would take the place of what's opened now.
        self.tree_io.take_if(|io| io.full_sig.is_none());
        let (tell, answer) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            crate::readers::look_for_shares();
            let _ = tell.send(look());
        });
        let asked = self.now;
        self.opening = Some(Opening {
            name,
            asked,
            answer,
            remember: true,
        });
        self.emit_panels_changed(); // the Open buttons go
    }

    /// Open it, as soon as the drive has answered. Whatever has been opened since then wins.
    pub(super) fn poll_opening(&mut self) {
        let Some(opening) = &self.opening else {
            return;
        };
        let (asked, answer) = (opening.asked, opening.answer.try_recv());
        if matches!(answer, Err(TryRecvError::Empty)) {
            return;
        }
        let (name, remember) = (opening.name.clone(), opening.remember);
        self.stop_opening();
        let Ok(found) = answer else {
            return;
        };
        match found.answer {
            Answer::Plan(plan) => {
                self.open_asked_for(plan, remember);
                self.perf.open_begin(asked); // whoever opened it has been waiting since then
            }
            Answer::List(list) => {
                self.perf.open_begin(asked);
                self.open_list(list);
            }
            Answer::Nothing => {}
        }
        // Whoever has waited that long wants to know, even with nothing open.
        match (found.missing, found.of) {
            (0, _) => {}
            (_, 1) => self.show_toast(&format!("Couldn't find \u{201c}{name}\u{201d}")),
            (n, of) if n == of => {
                self.show_toast(&format!("Couldn't find any of the {} files", number(of)));
            }
            (n, of) => self.show_toast(&format!(
                "Couldn't find {} of the {} files",
                number(n),
                number(of)
            )),
        }
    }

    /// Never mind what was being opened. `false`: nothing was.
    pub(super) fn stop_opening(&mut self) -> bool {
        let was = self.opening.take().is_some();
        if was {
            self.emit_panels_changed(); // the Open buttons come back
        }
        was
    }

    /// Show exactly these files.
    pub(super) fn open_list(&mut self, list: crate::scan::Resolved) {
        if list.source.is_empty() {
            eprintln!("{}: no supported images in that selection", crate::APP_NAME);
            return;
        }
        // `--start-at`, `--shuffle` and `--reverse` are about what comes up first.
        let first = self.source.is_empty();
        let start = first.then(|| self.launch_start_index(&*list.source));
        let start = start.flatten().unwrap_or(list.start);
        self.climb_anchor = None;
        // A slow folder or archive that was opened before it mustn't take its place.
        let slow = self.bg.cancel();
        self.supersede(slow);
        self.rebuild_playlist(
            list.source,
            list.root,
            list.scan_root,
            list.recursive,
            start,
        );
    }

    /// Whether an item may be read on the window's own thread, so that it's there at once. Nothing from another drive
    /// may, and no design that OpenSCAD has to build first. A film in an archive isn't either: all of it is unpacked for
    /// its picture. And a song asks what kind of disk its archive is on.
    pub(super) fn shows_at_once(&self, item: usize) -> bool {
        !self.source.remote()
            && !blaze_decode::pdf::is_pdf(self.source.name(item))
            && !crate::engine::is_scad(self.source.name(item))
            && !(self.source.container().is_some()
                && (self.item_is_video(item) || self.item_is_audio(item)))
            && !self.is_elsewhere(item)
    }

    /// Whether an item has to be read from another drive.
    pub(super) fn is_elsewhere(&self, item: usize) -> bool {
        use crate::readers::Place;
        matches!(Place::of_item(&self.source, item), Place::Drive(_))
    }
}
