//! **Image export** — the `AppCore` half (task #89, rung 1; plan of record:
//! `.taskmaster/docs/export-plan.md`). The subsystem is [`crate::export`]; the worker
//! [`crate::export_worker`]. Paired in one commit per the two-halves rule.
//!
//! Flow: `Action::Export` → freeze an [`ExportRequest`] → suggest a name off the event loop
//! → `CoreEffect::ShowSavePanel` → the shell's native dialog → [`AppCore::save_panel_resolved`]
//! → the write worker → [`AppCore::poll_export`] lands the result (toast, remembered
//! folder). The loop polls export work at a low rate ([`EXPORT_POLL`]) — never via
//! `work_pending`, which would hold the frame pump hot for seconds (review F8).

use std::sync::mpsc::TryRecvError;

use super::*;
use crate::export::{self, ExportRequest, InFlight, Suggesting};
use crate::export_worker::{ExportDone, ExportJob, ExportWorker};
use crate::file_stamp::FileStamp;

/// How often the loop wakes while export work is outstanding.
pub(crate) const EXPORT_POLL: Duration = Duration::from_millis(50);

impl AppCore {
    /// Whether the item on screen can be exported: a still or a video frame (task #81, when
    /// this build can decode one) — not an archive door, not the empty deck.
    pub fn can_export(&self) -> bool {
        self.displayed_item.is_some_and(|item| {
            // A library's photo comes as soon as the panel is open.
            let waits = self.file_not_here(item) && !self.library_video(item);
            waits || self.export_blocked(item).is_none()
        })
    }

    /// Export the item on screen with `settings`: freeze the request and ask the shell for a
    /// destination once a name suggestion is ready. Export mode's commit
    /// ([`AppCore::export_commit`]) is the user-facing route.
    pub fn export_cmd(&mut self, settings: crate::export_panel::ExportSettings) {
        self.export_cmd_with(settings, None);
    }

    /// What an export (or its preview) of `item` takes, frozen now (task #81): the frame —
    /// a video's playback frame (or its poster), an animation's current frame, a turned
    /// model's view; `None` re-decodes the photo's file — and the rotation to bake in.
    pub(super) fn export_frame(
        &mut self,
        item: usize,
    ) -> (Option<crate::frame_capture::FrameSource>, Rotation) {
        let is_video = matches!(
            crate::video::item_kind(self.source.as_ref(), item),
            crate::video::LibraryItemKind::Video(_)
        );
        let frame = self.frame_target(item);
        let rotation = self.capture_rotation(item, &frame);
        (
            (is_video || !frame.is_still() || blaze_decode::pdf::is_pdf(self.source.name(item)))
                .then_some(frame),
            rotation,
        )
    }

    /// [`export_cmd`](Self::export_cmd), writing `encoded` — the preview's file for exactly
    /// these settings — instead of encoding again when there is one (rung 3).
    pub(super) fn export_cmd_with(
        &mut self,
        settings: crate::export_panel::ExportSettings,
        encoded: Option<export::PreEncoded>,
    ) {
        let Some(item) = self.displayed_item else {
            return; // empty deck
        };
        if let Some(why) = self.export_blocked(item) {
            self.show_toast(&why);
            return;
        }
        let (frame, rotation) = self.export_frame(item);
        let suffix = frame.as_ref().map(|f| f.name_suffix()).unwrap_or_default();
        let id = self.export.next_id();
        let source_path = self.source.path(item).map(Path::to_path_buf);
        let container = self.disk_container().map(Path::to_path_buf);
        // A library's file leaves the deck as soon as someone moves on.
        let (source, at) = self.deck_to_read(item);
        let request = ExportRequest {
            id,
            source,
            item: at,
            name: self.export_name(item),
            source_path: source_path.clone(),
            container: container.clone(),
            rotation_cw: export::quarter_turns(rotation),
            frame,
            drawn_at: self.export_drawn_at(item),
            settings,
            encoded,
        };
        let remembered = export::source_folder(source_path.as_deref(), container.as_deref())
            .and_then(|key| self.export.folder_memory.get(&key).cloned());
        let start_dir = export::start_dir(
            remembered.as_deref(),
            self.settings.picker_dir.as_deref(),
            source_path.as_deref(),
            container.as_deref(),
            &crate::engine::default_picker_dir(|dir| self.is_there(dir)),
        );
        // The existence check runs off the event loop: a sleeping network share can block a
        // `stat` for seconds (review F27). Pending destinations are avoided too.
        let (tx, rx) = std::sync::mpsc::channel();
        let pending = self.export.pending_destinations();
        let dir = start_dir.clone();
        // A frame's name carries its time or index: `clip-0h01m23s.png`, `anim-frame12.png`.
        let ext = settings.extension();
        let name = if suffix.is_empty() {
            request.name.clone()
        } else {
            let file = crate::engine::file_name_of(&request.name);
            let stem = Path::new(&file)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or(file);
            format!("{stem}{suffix}.{ext}")
        };
        let _ = std::thread::Builder::new()
            .name("blaze-export-name".into())
            .spawn(move || {
                let suggestion = export::suggested_name(&name, ext, |candidate| {
                    let p = dir.join(candidate);
                    pending.contains(&p) || p.exists()
                });
                let _ = tx.send(suggestion);
            });
        // A failed spawn drops `tx`; `poll_export` then falls back to the plain stem.
        self.export.suggesting.push(Suggesting {
            request,
            start_dir,
            rx,
        });
    }

    /// The shell's save dialog closed. `path` is `None` (or empty) when cancelled. Stale or
    /// unknown request ids are ignored.
    pub fn save_panel_resolved(&mut self, request_id: u64, path: Option<PathBuf>) {
        let Some(request) = self.export.awaiting_dialog.remove(&request_id) else {
            return;
        };
        let Some(path) = path.filter(|p| !p.as_os_str().is_empty()) else {
            return; // cancelled
        };
        let dest = export::ensure_extension(path.clone(), request.settings.extension());
        // The dialog approved replacing the file that was at `path` as it closed, and no other. An
        // appended extension makes a new path. A folder that doesn't answer has none to replace, and then nothing is.
        let replaces = (dest == path)
            .then(|| self.ask_within(&dest, FileStamp::of))
            .flatten()
            .flatten();
        if self.export.pending_destinations().contains(&dest) {
            self.show_toast("Another export is already writing that file");
            return;
        }
        let file_name = dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let source_folder =
            export::source_folder(request.source_path.as_deref(), request.container.as_deref());
        let job = ExportJob {
            id: request.id,
            source: request.source,
            item: request.item,
            name: request.name,
            source_path: request.source_path,
            rotation_cw: request.rotation_cw,
            frame: request.frame,
            drawn_at: request.drawn_at,
            settings: request.settings,
            encoded: request.encoded,
            dest: dest.clone(),
            replaces,
            queued_at: std::time::Instant::now(),
        };
        let worker = self.export.worker.get_or_insert_with(ExportWorker::new);
        if !worker.submit(job) {
            self.show_toast("Export failed");
            return;
        }
        self.export.in_flight.insert(
            request_id,
            InFlight {
                dest,
                file_name: file_name.clone(),
                source_folder,
            },
        );
        self.show_toast(&format!("Exporting {file_name}…"));
    }

    /// Land ready name suggestions (→ the save dialog) and finished writes (→ a toast and
    /// the remembered folder). Called every tick; cheap when idle.
    pub fn poll_export(&mut self) {
        let mut i = 0;
        while i < self.export.suggesting.len() {
            let ready = match self.export.suggesting[i].rx.try_recv() {
                Ok(name) => Some(name),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    let r = &self.export.suggesting[i].request;
                    Some(export::suggested_name(
                        &r.name,
                        r.settings.extension(),
                        |_| false,
                    ))
                }
            };
            match ready {
                Some(suggested_name) => {
                    let s = self.export.suggesting.remove(i);
                    let request_id = s.request.id;
                    let extension = s.request.settings.extension();
                    self.export.awaiting_dialog.insert(request_id, s.request);
                    self.effects.push(contract::CoreEffect::ShowSavePanel {
                        request_id,
                        start_dir: s.start_dir,
                        suggested_name,
                        extension,
                    });
                }
                None => i += 1,
            }
        }
        let done: Vec<ExportDone> = self
            .export
            .worker
            .as_ref()
            .map(ExportWorker::drain)
            .unwrap_or_default();
        for d in done {
            self.finish_export(d);
        }
        self.poll_quit();
    }

    fn finish_export(&mut self, done: ExportDone) {
        let Some(flight) = self.export.in_flight.remove(&done.id) else {
            return;
        };
        if self.perf.enabled() {
            // Durations only — never a path (privacy #2).
            let t = done.timings;
            eprintln!(
                "[perf] export->file: queue {:.1}ms read {:.1}ms decode {:.1}ms prepare {:.1}ms encode {:.1}ms write {:.1}ms",
                t.queue.as_secs_f64() * 1e3,
                t.read.as_secs_f64() * 1e3,
                t.decode.as_secs_f64() * 1e3,
                t.prepare.as_secs_f64() * 1e3,
                t.encode.as_secs_f64() * 1e3,
                t.write.as_secs_f64() * 1e3,
            );
        }
        match done.result {
            Ok(outcome) => {
                let msg = if outcome
                    .notes
                    .contains(&blaze_encode::ExportNote::HdrToneMapped)
                {
                    format!("Exported {} (HDR as SDR)", flight.file_name)
                } else {
                    format!("Exported {}", flight.file_name)
                };
                // The native shell draws a clickable notice (Show in Finder); the HUD shows
                // the same words as a toast — File ▸ Show Last Export reveals it there.
                if self.native_toast {
                    let now = self.now;
                    let item = self.displayed_item;
                    self.export.show_notice(msg, false, item, now);
                } else {
                    self.show_toast(&msg);
                }
                self.export.last_export = Some(done.dest.clone());
                self.remember_export_folder(flight.source_folder, done.dest.parent());
            }
            Err(why) => {
                eprintln!("export failed: {why}");
                self.file_failed(&format!("Export failed: {why}"));
            }
        }
    }

    /// Remember where an export from `source` (its folder key) went, for this session —
    /// RAM only, so nothing about where you export outlives the process (§ 3.6, 2026-11-14).
    fn remember_export_folder(&mut self, source: Option<PathBuf>, dir: Option<&Path>) {
        let (Some(source), Some(dir)) = (source, dir.filter(|d| !d.as_os_str().is_empty())) else {
            return;
        };
        self.export.folder_memory.insert(source, dir.to_path_buf());
    }

    /// File ▸ Show Last Export in Finder/Explorer — and the export notice's click: reveal
    /// this session's most recent export in the file manager, and dismiss the notice.
    pub fn reveal_last_export(&mut self) {
        self.export.notice = None;
        match self.export.last_export.clone() {
            Some(path) => self.effects.push(contract::CoreEffect::RevealPath(path)),
            None => self.show_toast("Nothing exported yet"),
        }
    }

    /// The notice was clicked.
    pub fn notice_clicked(&mut self) {
        match self.export.notice.take() {
            Some(n) if n.undo => self.undo_deselect(),
            _ => self.reveal_last_export(),
        }
    }

    /// The pointer entered/left the export notice (macOS): hovering holds it open.
    pub fn export_notice_hover(&mut self, hovering: bool) {
        let now = self.now;
        self.export.hover_notice(hovering, now);
    }

    /// Expire the export notice (called each tick).
    pub fn tick_export_notice(&mut self) {
        let (now, displayed) = (self.now, self.displayed_item);
        self.export.tick_notice(now, displayed);
    }

    /// At quit: give a confirmed export, and the file Quick Sort is on, up to `timeout` to land
    /// rather than silently dropping them (review F11). The window is already on its way down;
    /// nothing new is queued. Pending dialogs and suggestions are simply abandoned.
    pub fn finish_file_work_for_exit(&mut self, timeout: Duration) {
        self.save_waiting_settings();
        self.end_renaming(timeout);
        if let Some(queue) = self.quick_sort_queue.take() {
            queue.stop(timeout);
        }
        // The panel's settings, if they changed and the mode is still open.
        self.save_export_prefs();
        self.export.suggesting.clear();
        self.export.awaiting_dialog.clear();
        let deadline = std::time::Instant::now() + timeout;
        while !self.export.in_flight.is_empty() && std::time::Instant::now() < deadline {
            let done: Vec<ExportDone> = self
                .export
                .worker
                .as_ref()
                .map(ExportWorker::drain)
                .unwrap_or_default();
            for d in done {
                // Quitting: nothing to remember (the folder memory dies with the process).
                self.export.in_flight.remove(&d.id);
            }
            if !self.export.in_flight.is_empty() {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;

    /// Drive the core until the export settles (suggestion → dialog effect, or a finished
    /// write), with a real-time budget — the worker is a real thread.
    fn pump_until(core: &mut AppCore, mut done: impl FnMut(&AppCore) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while !done(core) {
            assert!(std::time::Instant::now() < deadline, "export never settled");
            core.poll_export();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn take_save_panel(core: &mut AppCore) -> Option<(u64, PathBuf, String)> {
        let i = core
            .effects
            .iter()
            .position(|e| matches!(e, contract::CoreEffect::ShowSavePanel { .. }))?;
        match core.effects.remove(i) {
            contract::CoreEffect::ShowSavePanel {
                request_id,
                start_dir,
                suggested_name,
                ..
            } => Some((request_id, start_dir, suggested_name)),
            _ => unreachable!(),
        }
    }

    /// Rung 1's export: PNG at full size, Strip on.
    fn png() -> crate::export_panel::ExportSettings {
        crate::export_panel::ExportSettings::default()
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn export_an_unlocked_pdf_page_at_full_size_after_navigation() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/aes256-locked.pdf");
        let password = crate::SecretString::from("blaze");
        let (deck, _) = crate::pdf::open(
            &path,
            Some(&password),
            &[],
            &blaze_source::OpenProgress::new(),
        );
        let mut core = test_core();
        core.persist_prefs = false;
        core.remember_archive_password(&password);
        core.install_pdf(deck.unwrap());
        core.displayed_item = Some(1);
        core.export_cmd(png());
        core.displayed_item = Some(2);
        pump_until(&mut core, |c| {
            c.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShowSavePanel { .. }))
        });
        let (id, _, name) = take_save_panel(&mut core).unwrap();
        assert_eq!(name, "aes256-locked-page2.png");
        let out = sandbox("pdf");
        let file = out.join(name);
        core.save_panel_resolved(id, Some(file.clone()));
        pump_until(&mut core, |c| !c.export.busy());
        let bytes = std::fs::read(file).unwrap();
        std::fs::remove_dir_all(out).unwrap();
        let image = blaze_decode::decode_named_bytes("page.png", &bytes, None, false).unwrap();
        assert_eq!((image.width, image.height), (1275, 1650));
        // Page two is green. The cover and the page we moved to are not.
        let mid = (image.height / 2 * image.width + image.width / 2) as usize * 4;
        assert!(image.pixels[mid + 1] > 200 && image.pixels[mid] < 150);
    }

    use crate::app_core::QuitWait;
    use crate::export_worker::commit_file;

    fn sandbox(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("blaze-export-core-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write_jpeg(path: &Path, w: u32, h: u32) {
        let rgba = vec![180u8; (w * h * 4) as usize];
        std::fs::write(
            path,
            blaze_encode::encode_jpeg_rgba8(&rgba, w, h, 90).unwrap(),
        )
        .unwrap();
    }

    fn snapshot(dir: &Path) -> Vec<(String, u64)> {
        let mut v: Vec<(String, u64)> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    e.metadata().unwrap().len(),
                )
            })
            .collect();
        v.sort();
        v
    }

    /// The right-click menu offers "Export as PNG…" exactly when the File menu would: a
    /// still, a video when this build can capture its frame (#81), never an archive door.
    #[test]
    fn the_context_menu_offers_export_only_for_exportable_items() {
        let lib = sandbox("ctx");
        write_jpeg(&lib.join("a.jpg"), 4, 4);
        std::fs::write(lib.join("b.mp4"), b"").unwrap();
        std::fs::write(lib.join("c.zip"), b"").unwrap();
        let mut core = test_core();
        core.source = Arc::new(blaze_source::FsSource::new(vec![
            lib.join("a.jpg"),
            lib.join("b.mp4"),
            lib.join("c.zip"),
        ]));
        let offered = |core: &mut AppCore, item: usize| {
            core.displayed_item = Some(item);
            core.effects.clear();
            core.show_context_menu();
            match core.effects.pop() {
                Some(contract::CoreEffect::ShowContextMenu(s)) => {
                    assert_eq!(s.can_export, core.can_export(), "menu bar parity");
                    s.can_export
                }
                _ => panic!("no context menu"),
            }
        };
        assert!(offered(&mut core, 0), "a still");
        assert_eq!(
            offered(&mut core, 1),
            crate::frame_capture::CAN_CAPTURE_VIDEO,
            "a video"
        );
        assert!(!offered(&mut core, 2), "an archive door");
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn nothing_to_export_on_an_empty_deck() {
        let mut core = test_core();
        assert!(!core.can_export());
        core.export_cmd(png());
        assert!(!core.export.busy());
        assert!(take_save_panel(&mut core).is_none());
    }

    /// The core-level no-trace + export test that runs on every platform (export-plan.md
    /// rung 0c; the blaze-app no-trace test is Windows/Linux-only): viewing writes nothing,
    /// one export writes exactly one file at the chosen path, no temp is left, and the
    /// rotation is baked in.
    #[test]
    fn viewing_writes_nothing_and_one_export_writes_exactly_one_file() {
        let lib = sandbox("lib");
        let out = sandbox("out");
        write_jpeg(&lib.join("a.jpg"), 8, 4);
        write_jpeg(&lib.join("b.jpg"), 8, 4);
        let mut core = test_core();
        core.persist_prefs = false;
        core.source = Arc::new(blaze_source::FsSource::new(vec![
            lib.join("a.jpg"),
            lib.join("b.jpg"),
        ]));
        core.displayed_item = Some(0);
        let lib_before = snapshot(&lib);

        // Rotate 90° in RAM, then export.
        core.rotations.insert(0, blaze_render::Rotation::R90);
        assert!(core.can_export());
        core.export_cmd(png());
        // Navigating / rotating after the command must not change the frozen request.
        core.rotations.insert(0, blaze_render::Rotation::R0);
        core.displayed_item = Some(1);
        pump_until(&mut core, |c| {
            c.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShowSavePanel { .. }))
        });
        let (id, start_dir, name) = take_save_panel(&mut core).unwrap();
        assert_eq!(start_dir, lib, "nothing remembered → beside the photo");
        assert_eq!(name, "a.png");
        assert_eq!(
            snapshot(&lib),
            lib_before,
            "the command itself wrote nothing"
        );

        core.save_panel_resolved(id, Some(out.join("a.png")));
        assert!(core.export.busy());
        pump_until(&mut core, |c| !c.export.busy());

        assert_eq!(snapshot(&lib), lib_before, "the library is untouched");
        let files = snapshot(&out);
        assert_eq!(files.len(), 1, "exactly one file, no temp left: {files:?}");
        assert_eq!(files[0].0, "a.png");
        let png = blaze_decode::decode_named_bytes(
            "a.png",
            &std::fs::read(out.join("a.png")).unwrap(),
            None,
            false,
        )
        .unwrap();
        assert_eq!(
            (png.width, png.height),
            (4, 8),
            "the frozen 90° rotation is baked in"
        );
        // Where it went is remembered for this folder, in RAM only, and it is the last export.
        assert_eq!(core.export.folder_memory.get(&lib), Some(&out));
        assert_eq!(core.export.last_export, Some(out.join("a.png")));
        let _ = std::fs::remove_dir_all(&lib);
        let _ = std::fs::remove_dir_all(&out);
    }

    /// Rung 2 end to end: Export mode set to JPEG at a 2048 px long edge → the dialog offers
    /// `.jpg`, and the file on disk is a JPEG of the rotated, downscaled image. Settings
    /// changed after the command don't reach it.
    #[test]
    fn export_mode_writes_a_resized_jpeg() {
        use crate::export_panel::{FormatChoice, SizeChoice};
        let lib = sandbox("jpeg-lib");
        let out = sandbox("jpeg-out");
        write_jpeg(&lib.join("a.jpg"), 4000, 3000);
        let mut core = test_core();
        core.persist_prefs = false;
        core.source = Arc::new(blaze_source::FsSource::new(vec![lib.join("a.jpg")]));
        core.mark_resolved(0);
        core.rotations.insert(0, blaze_render::Rotation::R90);

        core.dispatch_action(Action::ExportMode);
        core.export_set_format(FormatChoice::Jpeg);
        core.export_set_quality(80);
        core.export_set_size(SizeChoice::LongEdge(2048));
        core.dispatch_action(Action::Export); // in the mode: export
        core.export_set_format(FormatChoice::Png); // too late for that request
        pump_until(&mut core, |c| {
            c.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShowSavePanel { .. }))
        });
        let ext = core.effects.iter().find_map(|e| match e {
            contract::CoreEffect::ShowSavePanel { extension, .. } => Some(*extension),
            _ => None,
        });
        assert_eq!(ext, Some("jpg"), "the dialog offers the chosen format");
        let (id, _, name) = take_save_panel(&mut core).unwrap();
        assert_eq!(
            name, "a-1.jpg",
            "a.jpg exists beside it, so the name steps aside"
        );
        // The dialog returns a name without the extension: it's added.
        core.save_panel_resolved(id, Some(out.join("small")));
        pump_until(&mut core, |c| !c.export.busy());

        let path = out.join("small.jpg");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..2], &[0xFF, 0xD8], "a JPEG");
        let img = blaze_decode::decode_named_bytes("small.jpg", &bytes, None, false).unwrap();
        assert_eq!(
            (img.width, img.height),
            (1536, 2048),
            "rotated, then fitted to 2048 on the long edge"
        );
        let _ = std::fs::remove_dir_all(&lib);
        let _ = std::fs::remove_dir_all(&out);
    }

    /// An SVG has no pixels of its own: the file is the size the panel promised, whatever size
    /// the SVG says it is.
    #[test]
    fn an_svg_exports_at_the_size_the_panel_shows() {
        // The second and third don't divide evenly: fitting the rounded size again loses a pixel.
        svg_exports_as_shown((100, 50), 900, (900, 450));
        svg_exports_as_shown((300, 100), 1000, (1000, 333));
        svg_exports_as_shown((100, 300), 1000, (333, 1000));
    }

    fn svg_exports_as_shown((sw, sh): (u32, u32), edge: u32, expected: (u32, u32)) {
        let lib = sandbox(&format!("svg-lib-{sw}"));
        let out = sandbox(&format!("svg-out-{sw}"));
        let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='{sw}' height='{sh}'><rect width='{sw}' height='{sh}'/></svg>");
        std::fs::write(lib.join("a.svg"), svg).unwrap();
        let mut core = test_core();
        core.persist_prefs = false;
        core.source = Arc::new(blaze_source::FsSource::new(vec![lib.join("a.svg")]));
        core.displayed_item = Some(0);
        let shown = blaze_decode::FitBox {
            max_width: edge,
            max_height: edge,
        };
        let shown = blaze_decode::decode_image_file(&lib.join("a.svg"), Some(shown), false);
        let meta = crate::engine::meta_for(core.source.as_ref(), 0, &lib, &shown.unwrap());
        core.meta_cache.insert(0, meta);
        assert_eq!(core.export_source_dims(0), Some(expected));
        core.export_cmd(png());
        pump_until(&mut core, |c| {
            c.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShowSavePanel { .. }))
        });
        let (id, _, name) = take_save_panel(&mut core).unwrap();
        core.save_panel_resolved(id, Some(out.join(&name)));
        pump_until(&mut core, |c| !c.export.busy());
        let img = blaze_decode::decode_image_file(&out.join(name), None, false).unwrap();
        assert_eq!((img.width, img.height), expected);
        let _ = std::fs::remove_dir_all(&lib);
        let _ = std::fs::remove_dir_all(&out);
    }

    /// A piece of scene art is exported as large as on the screen or a little larger, and every one of its dots has the same width. Their heights differ by a pixel, as
    /// those of a DOS screen are taller than wide. (The
    /// owner, 2027-01-01: "so far it ain't happening".)
    #[test]
    fn scene_art_exports_with_even_dots() {
        let lib = sandbox("art-lib");
        let out = sandbox("art-out");
        // Thirty rows of half tones in two colours.
        let row = [&b"\x1b[1;36m"[..], &[0xB0; 40], b"\x1b[0;31m", &[0xB1; 40]].concat();
        std::fs::write(lib.join("a.ans"), row.repeat(30)).unwrap();
        let mut core = test_core();
        core.persist_prefs = false;
        core.source = Arc::new(blaze_source::FsSource::new(vec![lib.join("a.ans")]));
        core.displayed_item = Some(0);
        let screen = blaze_decode::FitBox {
            max_width: 1779,
            max_height: 4000,
        };
        let shown = blaze_decode::decode_image_file(&lib.join("a.ans"), Some(screen), false);
        let meta = crate::engine::meta_for(core.source.as_ref(), 0, &lib, &shown.unwrap());
        assert_eq!((meta.w, meta.h), (1779, 1601));
        core.meta_cache.insert(0, meta);
        assert_eq!(core.export_blocked(0), None);
        assert_eq!(core.export_source_dims(0), Some((2160, 1944)));
        core.export_cmd(png());
        pump_until(&mut core, |c| {
            c.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShowSavePanel { .. }))
        });
        let (id, _, name) = take_save_panel(&mut core).unwrap();
        assert_eq!(name, "a.png");
        core.save_panel_resolved(id, Some(out.join(&name)));
        pump_until(&mut core, |c| !c.export.busy());
        let img = blaze_decode::decode_image_file(&out.join(name), None, false).unwrap();
        assert_eq!((img.width, img.height), (2160, 1944));
        let wide = img.pixels.len() / (2160 * 1944);
        let dot = |x: usize, y: usize| &img.pixels[(y * 2160 + x) * wide..][..wide];
        let uneven = (0..1944).flat_map(|y| (0..2160).map(move |x| (x, y)));
        let uneven = uneven.filter(|&(x, y)| dot(x, y) != dot(x / 3 * 3, y));
        assert_eq!(uneven.count(), 0);
        let marks = (0..80).filter(|x| dot(x * 3, 0) != dot(0, 0)).count();
        assert!((10..70).contains(&marks), "half tones: {marks}");
        let _ = std::fs::remove_dir_all(&lib);
        let _ = std::fs::remove_dir_all(&out);
    }

    /// A 3D model nobody has turned exports its still (the turned view is a frame capture;
    /// see `frame_capture`). It used to fail with "couldn't decode the image (unsupported
    /// format)": export decodes through its own entry point, which had no route for models.
    #[test]
    fn an_unturned_model_exports_its_still() {
        const TRIANGLE: &[u8] = b"solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 1\nendloop\nendfacet\nendsolid t\n";
        let lib = sandbox("model-lib");
        let out = sandbox("model-out");
        std::fs::write(lib.join("part.stl"), TRIANGLE).unwrap();
        let mut core = test_core();
        core.persist_prefs = false;
        core.source = Arc::new(blaze_source::FsSource::new(vec![lib.join("part.stl")]));
        core.displayed_item = Some(0);
        assert!(core.live_view_capture(0).is_none(), "not turned: the still");

        core.export_cmd(png());
        pump_until(&mut core, |c| {
            c.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShowSavePanel { .. }))
        });
        let (id, _, name) = take_save_panel(&mut core).unwrap();
        assert_eq!(name, "part.png");
        core.save_panel_resolved(id, Some(out.join("part.png")));
        pump_until(&mut core, |c| !c.export.busy());

        let bytes = std::fs::read(out.join("part.png")).expect("the export was written");
        let png = blaze_decode::decode_named_bytes("part.png", &bytes, None, false).unwrap();
        let still = blaze_decode::decode_named_bytes("part.stl", TRIANGLE, None, false).unwrap();
        assert_eq!((png.width, png.height), (still.width, still.height));
        let _ = std::fs::remove_dir_all(&lib);
        let _ = std::fs::remove_dir_all(&out);
    }

    /// The dialog starts beside the photo; a second export from the **same** folder goes
    /// back where the first went; another folder starts beside its own photo (or the pin).
    #[test]
    fn the_start_folder_is_remembered_per_source_folder_for_the_session() {
        let lib1 = sandbox("mem-lib1");
        let lib2 = sandbox("mem-lib2");
        let out = sandbox("mem-out");
        write_jpeg(&lib1.join("a.jpg"), 4, 4);
        write_jpeg(&lib1.join("b.jpg"), 4, 4);
        write_jpeg(&lib2.join("c.jpg"), 4, 4);
        let mut core = test_core();
        core.persist_prefs = false;
        core.source = Arc::new(blaze_source::FsSource::new(vec![
            lib1.join("a.jpg"),
            lib1.join("b.jpg"),
            lib2.join("c.jpg"),
        ]));
        let dialog_for = |core: &mut AppCore, item: usize| {
            core.displayed_item = Some(item);
            core.export_cmd(png());
            pump_until(core, |c| {
                c.effects
                    .iter()
                    .any(|e| matches!(e, contract::CoreEffect::ShowSavePanel { .. }))
            });
            take_save_panel(core).unwrap()
        };
        let (id, start, _) = dialog_for(&mut core, 0);
        assert_eq!(start, lib1, "beside the photo");
        core.save_panel_resolved(id, Some(out.join("a.png")));
        pump_until(&mut core, |c| !c.export.busy());
        let (id, start, _) = dialog_for(&mut core, 1);
        assert_eq!(start, out, "same folder → where its last export went");
        core.save_panel_resolved(id, None); // cancel
        let (id, start, _) = dialog_for(&mut core, 2);
        assert_eq!(start, lib2, "another folder starts beside its own photo");
        core.save_panel_resolved(id, None);
        // A pinned "Open files in" folder beats beside-the-photo, not this folder's memory.
        core.settings.picker_dir = Some(out.join("pin"));
        let (id, start, _) = dialog_for(&mut core, 2);
        assert_eq!(start, out.join("pin"));
        core.save_panel_resolved(id, None);
        let (_, start, _) = dialog_for(&mut core, 0);
        assert_eq!(start, out);
        for d in [&lib1, &lib2, &out] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// File ▸ Show Last Export reveals this session's last export (and clears the notice).
    #[test]
    fn show_last_export_reveals_it() {
        let mut core = test_core();
        core.reveal_last_export();
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::RevealPath(_))),
            "nothing exported yet"
        );
        let p = PathBuf::from("/out/a.png");
        core.export.last_export = Some(p.clone());
        let now = core.now;
        core.export
            .show_notice("Exported a.png".into(), false, None, now);
        core.notice_clicked();
        assert!(core
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::RevealPath(x) if *x == p)));
        assert!(core.export.notice.is_none());
        // Any other command dismisses a notice; Show Last Export itself is the exception.
        core.export
            .show_notice("Exported a.png".into(), false, None, now);
        core.dispatch_action(crate::action::Action::ScaleFit);
        assert!(core.export.notice.is_none());
    }

    /// Quitting waits for exports, as it does for Quick Sort, and a second quit stops waiting.
    #[test]
    fn quitting_waits_for_an_export_being_written() {
        let flying = || {
            let mut core = test_core();
            core.native_toast = true;
            core.export.in_flight.insert(
                1,
                InFlight {
                    dest: "/out/a.png".into(),
                    file_name: "a.png".into(),
                    source_folder: None,
                },
            );
            core
        };
        let quits = |core: &AppCore| {
            core.effects.iter().any(|e| {
                matches!(
                    e,
                    contract::CoreEffect::ShellFlowAction(crate::Action::Quit)
                )
            })
        };
        let done = |result| ExportDone {
            id: 1,
            dest: "/out/a.png".into(),
            result,
            timings: Default::default(),
        };
        let mut core = flying();
        assert!(!core.may_quit());
        let toast = core.toast_native.as_ref().unwrap().message.clone();
        assert_eq!(
            toast,
            "Finishing 1 file, then quitting. Quit again to stop."
        );
        core.poll_export();
        assert!(!quits(&core));
        core.export.in_flight.clear();
        core.poll_export();
        assert!(quits(&core));
        // Asked twice, it goes.
        let mut core = flying();
        assert!(!core.may_quit() && core.may_quit());
        // One that failed keeps it open, so the message can be read, and a host that is closing
        // by itself is told so.
        let mut core = flying();
        assert!(!core.may_quit());
        assert_eq!(core.poll_exit(), QuitWait::Yes);
        core.finish_export(done(Err("disk full".into())));
        core.poll_export();
        assert!(!quits(&core));
        assert_eq!(core.poll_exit(), QuitWait::CalledOff);
        // With others still being written, closing has to wait for those too.
        let mut core = flying();
        assert!(!core.may_quit());
        for name in ["a", "b"] {
            core.file_failed(name); // both at once
        }
        assert_eq!(core.poll_exit(), QuitWait::CalledOff);
        assert_eq!(std::mem::take(&mut core.quit_failures), ["a", "b"]);
        assert!(!core.may_quit());
        assert_eq!(core.poll_exit(), QuitWait::Yes);
        // One that worked lets it go.
        let mut core = flying();
        assert!(!core.may_quit());
        core.export.in_flight.clear();
        assert_eq!(core.poll_exit(), QuitWait::No);
    }

    /// The dialog asks before replacing a file that's there. One that arrives after it closes,
    /// while the export is still being made, was never asked about.
    #[test]
    fn a_file_that_arrives_after_the_dialog_is_not_replaced() {
        let lib = sandbox("arrives");
        write_jpeg(&lib.join("c.jpg"), 4, 4);
        for there_when_asked in [true, false] {
            let dest = lib.join(format!("{there_when_asked}.png"));
            let mut core = test_core();
            core.persist_prefs = false;
            core.native_toast = true;
            core.source = Arc::new(blaze_source::FsSource::new(vec![lib.join("c.jpg")]));
            core.displayed_item = Some(0);
            core.export_cmd(png());
            pump_until(&mut core, |c| {
                c.effects
                    .iter()
                    .any(|e| matches!(e, contract::CoreEffect::ShowSavePanel { .. }))
            });
            let (id, ..) = take_save_panel(&mut core).unwrap();
            let (worker, jobs) = ExportWorker::idle();
            core.export.worker = Some(worker);
            if there_when_asked {
                std::fs::write(&dest, b"old").unwrap();
            }
            core.save_panel_resolved(id, Some(dest.clone()));
            let job = jobs.try_recv().expect("queued");
            assert_eq!(job.replaces.is_some(), there_when_asked);
            // Neither a new file nor one put in place of the old one was asked about.
            std::fs::write(&dest, b"new arrival").unwrap();
            assert!(commit_file(&job.dest, b"export", None, job.replaces).is_err());
            assert_eq!(std::fs::read(&dest).unwrap(), b"new arrival");
        }
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn cancel_and_stale_ids_do_nothing_and_existing_names_are_avoided() {
        let lib = sandbox("cancel");
        write_jpeg(&lib.join("c.jpg"), 4, 4);
        std::fs::write(lib.join("c.png"), b"already here").unwrap();
        let mut core = test_core();
        core.persist_prefs = false;
        core.source = Arc::new(blaze_source::FsSource::new(vec![lib.join("c.jpg")]));
        core.displayed_item = Some(0);
        core.export_cmd(png());
        pump_until(&mut core, |c| {
            c.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShowSavePanel { .. }))
        });
        let (id, _, name) = take_save_panel(&mut core).unwrap();
        assert_eq!(name, "c-1.png", "an existing c.png is not offered");
        core.save_panel_resolved(id + 99, Some(lib.join("x.png"))); // stale id
        core.save_panel_resolved(id, None); // cancelled
        assert!(!core.export.busy());
        assert!(!lib.join("x.png").exists());
        let _ = std::fs::remove_dir_all(&lib);
    }
}
