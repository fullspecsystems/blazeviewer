//! **Directory scan orchestration** — the `AppCore` half of [`crate::dir_scan`]
//! (task #125; the two-halves rule in `docs/where-code-goes.md`).
//!
//! `dir_scan.rs` holds the scan *logic*; this file holds the `impl AppCore` methods that
//! arm, poll and cancel a scan against core state. Before the split those methods lived in
//! `app_core_impl.rs` — right next to their own module, because an `AppCore` method had
//! nowhere else to go. That is the growth this pairing exists to stop.
//!
//! Both flows were moved off the two shells by #126, which each carried a byte-similar copy;
//! the shells keep only dialog realisation. Everything here is shell-neutral and unit-tested.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;

impl AppCore {
    pub fn disc_notice(&self) -> Option<(u64, &'static str)> {
        self.disc_fallback
            .as_ref()
            .map(|(id, reason, _)| (*id, *reason))
    }

    /// A click from an outgoing overlay must never open a different disc.
    pub fn answer_disc_notice(&mut self, id: u64, browse: bool) {
        if self.disc_notice().is_some_and(|(current, _)| current == id) {
            if let Some((_, _, clips)) = self.disc_fallback.take() {
                if browse {
                    self.open_dir(clips);
                }
            }
        }
    }

    /// Start a folder walk on a worker thread — **the production entry point** both shells
    /// call in place of their own `begin_dir_scan` copies.
    ///
    /// Walking a large or deeply nested tree (the worst case: someone opens `~/Library`) takes
    /// many seconds, and doing it synchronously froze the run loop and could get the app killed
    /// as unresponsive. So the walk streams over a channel and the current view stays up until
    /// its first batch lands.
    ///
    /// Returns the operation this **superseded**, if any. Today the caller must still stop a
    /// displaced *archive open* itself, because that worker is the shell's until step 2 moves
    /// it; a displaced walk is already stopped here.
    ///
    /// Non-`Source::Scan` input is rejected **before** any state is touched. The shell copies
    /// bumped the generation and cleared tombstones first and returned late, which was harmless
    /// with one caller but is a latent bug in a generally callable core transition (plan §5a).
    pub fn begin_dir_scan(
        &mut self,
        source: blaze_core::open::Source,
        cursor: blaze_core::open::Cursor,
        remember_folder: bool,
    ) -> Option<(crate::background::OpId, crate::background::OpKind)> {
        let blaze_core::open::Source::Scan { roots, recursive } = source else {
            return None; // explicit lists and archives are routed elsewhere by `open_plan`
        };
        let name = crate::dir_scan::scan_display_name(&roots);
        let (root, scan_root) = crate::scan::root_of(&roots);
        let begins_in = scan_root.clone();
        let together = if roots.len() > 1 {
            roots.clone()
        } else {
            Vec::new()
        };
        // Whether archives and songs are shown, read at spawn time.
        let shown = self.settings.shown();
        let progress = crate::scan::ScanProgress::new();
        let worker_progress = progress.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        // The wire generation is the worker's own tag on each update. It stays distinct from
        // the `OpId` because `stream_scan` stamps it, and only `arm_dir_scan` knows the id.
        let wire_gen = self.scan_wire_gen.wrapping_add(1);
        self.scan_wire_gen = wire_gen;
        std::thread::spawn(move || {
            crate::scan::stream_scan(
                roots,
                recursive,
                shown,
                cursor,
                root,
                scan_root,
                wire_gen,
                worker_progress,
                tx,
            );
        });
        let superseded = self.arm_dir_scan(wire_gen, rx, progress, name);
        if let Some(scan) = &mut self.dir_scan {
            scan.remember_folder = remember_folder && self.settings.picker_dir.is_none();
            (scan.root, scan.recursive) = (begins_in, recursive);
            scan.together = together;
        }
        superseded
    }

    /// The cursor that keeps the current photo in view across a re-walk: the displayed item's
    /// path (`Cursor::At`), falling back to the first image (`Cursor::First`) when there is no
    /// displayed item or it has no on-disk path (an archive entry, or nothing shown yet). This
    /// snippet was duplicated verbatim in both shells' `toggle_recursive` / `rescan_current_folder`
    /// (#131 A.1).
    fn current_photo_cursor(&self) -> blaze_core::open::Cursor {
        self.displayed_item
            .and_then(|i| self.source.path(i))
            .map(std::path::Path::to_path_buf)
            .map(blaze_core::open::Cursor::At)
            .unwrap_or(blaze_core::open::Cursor::First)
    }

    /// Re-arm a walk of the current scan root with `recursive`, keeping the current photo in
    /// view. **Enqueues the `BeginDirScan` effect** rather than calling [`Self::begin_dir_scan`]
    /// directly — the latter is a real thread spawn, and going through the effect preserves the
    /// worker-start ordering relative to other queued effects and keeps the toggle unit tests
    /// thread-free (they assert the effect was pushed). A no-op with no scan root (an
    /// archive/explicit deck has nothing to re-walk). (#131 A.1)
    fn emit_rescan(&mut self, recursive: bool) {
        self.emit_rescan_at(recursive, self.current_photo_cursor());
    }

    /// The folder that's open, or the folders and files that somebody has opened together. Empty for a list of files, an archive or an album.
    fn can_read_again(&self) -> Vec<PathBuf> {
        match &self.scan_root {
            Some(root) => vec![root.clone()],
            None => self.browse.together.clone(),
        }
    }

    fn emit_rescan_at(&mut self, recursive: bool, cursor: blaze_core::open::Cursor) {
        let roots = self.can_read_again();
        if roots.is_empty() {
            return;
        }
        self.effects.push(contract::CoreEffect::BeginDirScan {
            source: blaze_core::open::Source::Scan { roots, recursive },
            cursor,
            remember_folder: false,
        });
    }

    /// Re-scan the current folder with the live settings (recursive + Show Archives), keeping
    /// the current photo in view — the streaming re-open [`Self::toggle_recursive`] does, minus
    /// the flag flip. Called when a preference that changes *what the walk admits* (Show
    /// Archives, task #104) changes, from both the View ▸ Show Archives toggle and the live
    /// Settings edit / empty-archive opt-out. A no-op for an archive/explicit deck (no scan root
    /// to re-walk). (#131 A.1 — was duplicated in each shell.)
    pub fn rescan_current_folder(&mut self) {
        self.emit_rescan(self.recursive);
    }

    /// View > Refresh: what has come, gone or changed since the folder or album was read. Nothing
    /// watches a folder, and a library only says what has left. The photo on screen stays. An archive
    /// is opened again if another program has replaced it.
    pub(super) fn refresh_cmd(&mut self) {
        if !self.can_read_again().is_empty() {
            self.rescan_current_folder();
        } else if self.archive_on_disk().is_some() {
            if !self.open_changed_archive() {
                self.still_there.archive.refresh_and_tell();
            }
        } else if !self.refresh_library() && !self.source.is_empty() {
            // Only the Mac opens a photo library.
            self.show_toast(match cfg!(target_os = "macos") {
                true => "Only folders, archives and photo libraries can be refreshed",
                false => "Only folders and archives can be refreshed",
            });
        }
    }

    /// Toggle recursive folder scanning (`Ctrl+R`). Turning it **on** streams the whole subtree
    /// in beneath the current photo; turning it **off** mid-scan supersedes the recursive walk
    /// and re-scans just the flat root ("stop, I only wanted this folder"). The current photo is
    /// preserved by path, falling back to the first image if it isn't in the new listing.
    /// A no-op for an archive/explicit deck (no scan root). `recursive` itself updates when the
    /// first batch bootstraps, so this only re-arms the walk + acknowledges with a toast.
    /// (#131 A.1 — inverted off `ShellFlowAction`; was duplicated in both shells.)
    pub fn toggle_recursive(&mut self) {
        if self.can_read_again().is_empty() {
            return; // nothing to re-walk
        }
        let recursive = !self.recursive;
        self.emit_rescan(recursive);
        self.show_toast(if recursive {
            "Recursive folders: on"
        } else {
            "Recursive folders: off"
        });
    }

    /// Toggle View ▸ Show Archives (task #104): flip whether archives show as browsable "doors"
    /// while scanning a folder, persist the preference (gated on `persist_prefs` so a unit test
    /// never writes the real settings file), and re-scan the current folder so the doors
    /// appear/disappear at once (`begin_dir_scan` reads the new value). Unlike Recursive, the
    /// preference flip happens even for an archive/explicit deck (the rescan then no-ops).
    /// (#131 A.1 — inverted off `ShellFlowAction`; was duplicated in both shells.)
    pub fn toggle_show_archives(&mut self) {
        let on = !self.settings.show_archives;
        self.settings.show_archives = on;
        if self.persist_prefs {
            self.settings.save();
        }
        self.rescan_current_folder();
        self.show_toast(if on {
            "Show archives: on"
        } else {
            "Show archives: off"
        });
    }

    /// Toggle View ▸ Show Audio Files (#179), like archives. Hidden while a song is on screen, the
    /// nearest photo or video takes its place. In a folder of nothing but songs they stay.
    pub fn toggle_show_audio(&mut self) {
        let on = !self.settings.show_audio;
        self.settings.show_audio = on;
        if self.persist_prefs {
            self.settings.save();
        }
        let mut message = match on {
            true => "Show audio files: on",
            false => "Show audio files: off",
        };
        let mut cursor = self.current_photo_cursor();
        if let Some(here) = self
            .displayed_item
            .filter(|&i| !on && self.item_is_audio(i))
        {
            let other = (here + 1..self.source.len())
                .chain((0..here).rev())
                .find(|&i| !self.item_is_audio(i));
            match other.and_then(|i| self.source.path(i)) {
                Some(path) => cursor = blaze_core::open::Cursor::At(path.to_path_buf()),
                None => message = "Show audio files: off. This folder has nothing else.",
            }
        }
        self.emit_rescan_at(self.recursive, cursor);
        self.show_toast(message);
    }

    /// A live view of the walk in flight, for whatever scan chrome a shell draws. `None` when
    /// no walk is running. Cheap and non-mutating, so it is safe to call every frame.
    pub fn scan_status(&self) -> Option<crate::dir_scan::ScanStatus> {
        if let Some(opening) = &self.opening {
            let waited = self.now.saturating_duration_since(opening.asked);
            return Some(crate::dir_scan::ScanStatus {
                opening: true,
                name: opening.name.clone(),
                found: 0,
                current_dir: String::new(),
                slow: waited >= crate::dir_scan::SCAN_DIALOG_DELAY,
                bootstrapped: false,
            });
        }
        let scan = self.dir_scan.as_ref()?;
        let current = scan.progress.current();
        Some(crate::dir_scan::ScanStatus {
            opening: false,
            found: scan.progress.found(),
            current_dir: if current == scan.name {
                String::new()
            } else {
                current
            },
            slow: self
                .bg
                .is_slow(self.now, crate::dir_scan::SCAN_DIALOG_DELAY),
            bootstrapped: self.scan_bootstrapped,
            name: scan.name.clone(),
        })
    }

    /// Install an already-spawned walk. Returns the operation it **superseded**, if any, so
    /// the caller can stop that worker.
    ///
    /// The supersession *policy* lives in [`BackgroundOps`](crate::background::BackgroundOps)
    /// — one generation space across both operation kinds — while the *mechanism* for an
    /// archive open stays with the shell until step 2 moves that worker too. That split is
    /// deliberate: the invariant has a single owner even though the two workers do not yet.
    ///
    /// Separated from [`begin_dir_scan`](Self::begin_dir_scan) so tests can arm a scan with
    /// their own channel and drive it deterministically, with no thread and no sleeps.
    pub fn arm_dir_scan(
        &mut self,
        wire_gen: u64,
        rx: std::sync::mpsc::Receiver<(u64, crate::scan::ScanUpdate)>,
        progress: crate::scan::ScanProgress,
        name: String,
    ) -> Option<(crate::background::OpId, crate::background::OpKind)> {
        // A fresh scan is a fresh universe: no stale tombstones from the previous deck.
        self.disc_fallback = None;
        self.deleted.clear();
        // The files that are still being moved are there until their turn comes.
        let leaving = self.quick_sort_queue.iter().flat_map(|q| q.leaving());
        self.deleted.extend(leaving.cloned());
        let (id, superseded) = self.bg.begin(crate::background::OpKind::DirScan, self.now);
        // Stop whatever was displaced *here*, inside the transition, rather than trusting each
        // call site to remember. The winit shell's `cancel_dir_scan` relied on callers clearing
        // the handle afterwards and its own comment overstated that they all do (two of five do
        // not); the macOS copy cleared it internally. This adopts the macOS shape, which is
        // correct by construction (task #126 §11.2).
        //
        // Since step 2 this also stops a displaced ARCHIVE OPEN, because the core owns that
        // worker too. Handling only the walk here was the exact §12.6 asymmetry — it type-checks
        // and reads fine, and silently drops the cross-type cancel in one direction.
        self.supersede(superseded);
        self.scanning = true; // sequential-only prefetch while streaming
        self.scan_bootstrapped = false; // the first non-empty batch bootstraps the view
        self.dir_scan = Some(crate::dir_scan::DirScanState::armed(
            id, wire_gen, rx, progress, name,
        ));
        superseded
    }

    /// **User-initiated** stop of a folder scan (the pill's Cancel, File ▸ Stop Scanning, or a
    /// bound key), keeping whatever streamed in so far — the partial playlist is already live.
    ///
    /// Distinct from the bare [`cancel_dir_scan`](Self::cancel_dir_scan), which is the
    /// *mechanism* and is also used for teardown and for cross-type supersession where a new
    /// deck is about to arrive. Only the user-initiated path restores the welcome hint,
    /// because only it leaves the user looking at nothing on purpose.
    ///
    /// ⚠ The hint restore is the fix for a real gap (task #126 ledger item 3, found 2026-07-20):
    /// [`finish_scan`](Self::finish_scan) restores the "Press O to open" hint when a walk ends
    /// naturally with an empty deck, but **no cancel path did**. `show_open_hint` early-returns
    /// while `scanning` is true, and cancelling never called it afterwards — so a cold launch
    /// into a slow folder, cancelled before the first photo, left an empty canvas with the hint
    /// still suppressed. Both shells had the same hole; fixing it here fixes both.
    ///
    /// While another drive is asked what there is to open, that's what the pill shows, so it's what ends (task #322).
    ///
    /// Returns whether a scan was actually running, so the shell can skip its toast.
    pub fn cancel_scan_command(&mut self) -> bool {
        if self.stop_opening() {
            return false;
        }
        if self.dir_scan.is_none() {
            return false;
        }
        let nothing_shown = !self.scan_bootstrapped && self.source.is_empty();
        self.cancel_dir_scan();
        // `cancel_dir_scan` cleared `scanning`, so `show_open_hint` will no longer suppress
        // itself. Symmetric with `finish_scan`'s restore, and gated the same way: never blank
        // an existing photo.
        if nothing_shown {
            self.show_open_hint();
        }
        self.request_prefetch();
        true
    }

    /// Cancel any in-flight walk. Idempotent, and — unlike the winit shell's version — it
    /// clears the handle itself, so no call site has to remember (task #126 §11.2).
    pub fn cancel_dir_scan(&mut self) {
        if let Some(scan) = self.dir_scan.take() {
            scan.request_cancel();
        }
        self.bg.cancel();
        self.scanning = false;
    }

    /// Pump the walk's channel, applying every snapshot queued this tick. Returns what the
    /// shell should do with its Scanning dialog.
    ///
    /// Mirrors the shipped shell logic: the first non-empty batch bootstraps the view and the
    /// rest extend it; a `Done` for the current generation ends the walk (toasting when it
    /// found nothing); a slow walk with nothing on screen asks for the progress dialog; a
    /// dead worker never strands its dialog.
    pub fn poll_dir_scan(&mut self) -> crate::dir_scan::ScanPoll {
        use crate::dir_scan::{ScanDialogRequest, ScanPoll};
        use crate::scan::ScanUpdate;
        use std::sync::mpsc::TryRecvError;
        loop {
            let (wire_gen, id, recv) = match self.dir_scan.as_ref() {
                Some(s) => (s.wire_gen, s.id, s.rx.try_recv()),
                None => return ScanPoll::idle(),
            };
            // One staleness gate for both flows: a walk superseded by a newer scan *or* by an
            // archive open fails this, so its late batches can never touch the deck.
            if !self.bg.is_current(id) {
                self.dir_scan = None;
                self.scanning = false;
                return ScanPoll::dialog(ScanDialogRequest::Close);
            }
            match recv {
                Ok((g, ScanUpdate::Batch(resolved))) => {
                    if g != wire_gen {
                        continue; // superseded (defensive; the channel is per-scan)
                    }
                    self.handle(contract::CoreEvent::ScanBatch(resolved));
                    // A photo is on screen, so a revealed dialog has served its purpose —
                    // browsing should start at the first image, not the end of the walk.
                    if self.scan_bootstrapped {
                        return ScanPoll::dialog(ScanDialogRequest::Close);
                    }
                }
                Ok((
                    g,
                    update @ (ScanUpdate::Done
                    | ScanUpdate::DiscWarning(_)
                    | ScanUpdate::DiscFallback { .. }),
                )) => {
                    if g != wire_gen {
                        continue;
                    }
                    let scanned = self
                        .dir_scan
                        .as_ref()
                        .map(|s| s.name.clone())
                        .unwrap_or_default();
                    self.dir_scan = None;
                    self.bg.finish(id);
                    let never_bootstrapped = !self.scan_bootstrapped;
                    self.handle(contract::CoreEvent::ScanDone);
                    if let ScanUpdate::DiscWarning(reason) = update {
                        self.show_toast(reason);
                        return ScanPoll::dialog(ScanDialogRequest::Close);
                    }
                    if let ScanUpdate::DiscFallback { reason, clips } = update {
                        self.disc_fallback = Some((wire_gen, reason, clips));
                        return ScanPoll::dialog(ScanDialogRequest::Close);
                    }
                    return ScanPoll {
                        dialog: ScanDialogRequest::Close,
                        found_no_photos: never_bootstrapped.then_some(scanned),
                    };
                }
                Err(TryRecvError::Empty) => {
                    // Reveal only once the walk is slow enough to notice, and never over a
                    // photo that is already up. `should_reveal` latches, so this fires once.
                    if self.scan_bootstrapped {
                        return ScanPoll::idle();
                    }
                    let due = self
                        .bg
                        .should_reveal(self.now, crate::dir_scan::SCAN_DIALOG_DELAY)
                        .is_some();
                    if !due {
                        return ScanPoll::idle();
                    }
                    return match self.dir_scan.as_ref() {
                        Some(s) => ScanPoll::dialog(ScanDialogRequest::Reveal {
                            name: s.name.clone(),
                            progress: s.progress.clone(),
                        }),
                        None => ScanPoll::idle(),
                    };
                }
                Err(TryRecvError::Disconnected) => {
                    // The worker died (panic, or dropped its sender without a terminal Done).
                    // Never strand its dialog.
                    self.dir_scan = None;
                    self.bg.finish(id);
                    self.scanning = false;
                    return ScanPoll::dialog(ScanDialogRequest::Close);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;
    use crate::dir_scan::ScanDialogRequest;

    /// Arm a scan on a core with a channel the TEST drives - no thread, no sleeps. This is
    /// the deterministic completion point Codex asked an injectable runtime for; the mpsc
    /// channel already was one.
    fn armed_scan_core() -> (
        AppCore,
        std::sync::mpsc::Sender<(u64, crate::scan::ScanUpdate)>,
    ) {
        let mut core = test_core();
        let (tx, rx) = std::sync::mpsc::channel();
        core.arm_dir_scan(1, rx, crate::scan::ScanProgress::new(), "Photos".into());
        (core, tx)
    }

    /// #131 A.1 — `toggle_recursive` re-arms the current folder's walk with the flag flipped,
    /// preserves the current photo, and toasts — all in the core, off `ShellFlowAction`. It
    /// **enqueues the `BeginDirScan` effect** rather than calling `begin_dir_scan` synchronously,
    /// so no worker thread spins in the test and the walk-start ordering is preserved.
    #[test]
    fn toggle_recursive_rearms_the_walk_off_the_flow_seam() {
        let mut core = test_core();
        core.native_toast = true; // capture the toast as data (no CPU raster in a test)
        core.scan_root = Some(std::path::PathBuf::from("/photos"));
        core.recursive = false;

        core.toggle_recursive();

        let recursive = core.effects.iter().find_map(|e| match e {
            contract::CoreEffect::BeginDirScan {
                source: blaze_core::open::Source::Scan { recursive, roots },
                ..
            } => {
                assert_eq!(roots, &vec![std::path::PathBuf::from("/photos")]);
                Some(*recursive)
            }
            _ => None,
        });
        assert_eq!(recursive, Some(true), "re-arms recursive = on");
        assert!(
            core.dir_scan.is_none(),
            "the effect is enqueued, not a synchronous walk spawn"
        );
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShellFlowAction(_))),
            "the whole point of the inversion: no flow round-trip"
        );
        assert_eq!(
            core.toast_native.as_ref().map(|t| t.message.as_str()),
            Some("Recursive folders: on")
        );
    }

    /// A no-op with no scan root — an archive/explicit deck has nothing to re-walk, and (matching
    /// the old winit body's early return) it doesn't even toast.
    #[test]
    fn toggle_recursive_is_a_noop_without_a_scan_root() {
        let mut core = test_core();
        core.native_toast = true;
        core.scan_root = None;

        core.toggle_recursive();

        assert!(core.effects.is_empty(), "no scan root: nothing re-armed");
        assert!(core.toast_native.is_none(), "and no toast");
    }

    /// It reads the same folder the same way, from the photo on screen.
    #[test]
    fn a_refresh_reads_the_folder_again_and_nothing_else() {
        let mut core = test_core();
        core.native_toast = true;
        let refresh = |core: &mut AppCore| {
            core.effects.clear();
            core.dispatch_action(Action::Refresh);
            let scans = core.effects.iter().filter_map(|e| match e {
                contract::CoreEffect::BeginDirScan { source, .. } => Some(source.clone()),
                _ => None,
            });
            scans.collect::<Vec<_>>()
        };
        assert!(
            refresh(&mut core).is_empty() && core.toast_native.is_none(),
            "a blank window"
        );
        core.source = crate::app_core_impl::test_support::five_photos();
        assert!(
            refresh(&mut core).is_empty(),
            "an archive, or files picked by hand"
        );
        assert!(core.toast_native.is_some());
        core.scan_root = Some(PathBuf::from("/photos"));
        for recursive in [false, true] {
            core.recursive = recursive;
            let [blaze_core::open::Source::Scan {
                roots,
                recursive: r,
            }] = &refresh(&mut core)[..]
            else {
                panic!("one scan");
            };
            assert!(roots[..] == [PathBuf::from("/photos")] && *r == recursive);
        }
    }

    /// #131 A.1 — `toggle_show_archives` flips the pref, re-scans, and toasts. Unlike the old
    /// winit body's unconditional `save()`, the persist is **gated on `persist_prefs`**, so a
    /// unit test (gate false) never writes the real settings file.
    #[test]
    fn toggle_show_archives_flips_pref_rescans_and_stays_headless() {
        let mut core = test_core();
        core.native_toast = true;
        core.scan_root = Some(std::path::PathBuf::from("/photos"));
        assert!(!core.persist_prefs, "a test core never persists");
        let before = core.settings.show_archives;

        core.toggle_show_archives();

        assert_eq!(core.settings.show_archives, !before, "pref flipped");
        assert!(
            core.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::BeginDirScan { .. })),
            "re-scanned the current folder so the doors appear/disappear"
        );
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShellFlowAction(_))),
            "inverted off the flow seam"
        );
        let expect = if !before {
            "Show archives: on"
        } else {
            "Show archives: off"
        };
        assert_eq!(
            core.toast_native.as_ref().map(|t| t.message.as_str()),
            Some(expect)
        );
    }

    /// Songs that go away take the one on screen with them, so the nearest photo is next.
    #[test]
    fn hiding_songs_goes_to_the_nearest_photo() {
        use blaze_core::open::Cursor;
        let _on = crate::audio::force(true);
        let run = |names: &[&str], here: usize| {
            let mut core = test_core();
            core.native_toast = true;
            core.scan_root = Some("/m".into());
            let paths = names.iter().map(|n| Path::new("/m").join(n)).collect();
            core.source = Arc::new(blaze_source::FsSource::new(paths));
            core.displayed_item = Some(here);
            core.handle(contract::CoreEvent::MenuAction(
                crate::action::Action::ShowAudio,
            ));
            assert!(!core.settings.show_audio);
            let to = core.effects.iter().find_map(|e| match e {
                contract::CoreEffect::BeginDirScan { cursor, .. } => Some(match cursor {
                    Cursor::At(p) => p.file_name().unwrap().to_string_lossy().into_owned(),
                    Cursor::First => "the first".into(),
                }),
                _ => None,
            });
            (to.unwrap(), core.toast_native.unwrap().message)
        };
        let deck = ["1.jpg", "2.mp3", "3.mp3", "4.jpg"];
        let off = "Show audio files: off".to_string();
        assert_eq!(run(&deck, 1), ("4.jpg".into(), off.clone()));
        assert_eq!(run(&deck[..3], 2), ("1.jpg".into(), off.clone()));
        assert_eq!(run(&deck, 0), ("1.jpg".into(), off));
        let (to, said) = run(&["2.mp3", "3.mp3"], 1);
        assert_eq!(to, "3.mp3");
        assert!(said.ends_with("This folder has nothing else."), "{said}");
    }

    /// #131 A.2 — `Action::CancelScan` is inverted off `ShellFlowAction`: the core runs
    /// cancel-keeps-partial + the "Scan stopped" toast directly, and — critically — emits **no
    /// dialog effect**. An unconditional `CloseDialog` (the rev-1 bug) would close whatever
    /// unrelated dialog happened to be up; winit has no Scanning dialog now (the pill replaced
    /// it) and the macOS Scanning-sheet Cancel closes itself via `DialogResult::ScanningCancelled`.
    #[test]
    fn cancel_scan_action_cancels_and_toasts_without_touching_dialogs() {
        let (mut core, _tx) = armed_scan_core();
        core.native_toast = true;
        assert!(core.dir_scan.is_some(), "a walk is armed");

        core.handle(contract::CoreEvent::MenuAction(
            crate::action::Action::CancelScan,
        ));

        assert!(core.dir_scan.is_none(), "the walk was cancelled");
        assert_eq!(
            core.toast_native.as_ref().map(|t| t.message.as_str()),
            Some("Scan stopped")
        );
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShellFlowAction(_))),
            "inverted off the flow seam"
        );
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::CloseDialog)),
            "must NOT close an unrelated dialog (the A.2 unscoped-CloseDialog guard)"
        );
    }

    /// No scan running → a silent no-op: no toast, and still no dialog effect.
    #[test]
    fn cancel_scan_action_is_a_silent_noop_when_no_walk_runs() {
        let mut core = test_core();
        core.native_toast = true;

        core.handle(contract::CoreEvent::MenuAction(
            crate::action::Action::CancelScan,
        ));

        assert!(core.toast_native.is_none(), "nothing to cancel: no toast");
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::CloseDialog)),
            "no dialog effect on the no-op path either"
        );
    }

    /// `begin_dir_scan` must reject a non-scan source **before touching any state**. The shell
    /// copies bumped the generation and cleared tombstones first and returned late — harmless
    /// with exactly one caller, a latent bug in a generally callable core transition (§5a).
    #[test]
    fn begin_dir_scan_validates_before_it_mutates() {
        let mut core = test_core();
        core.deleted.insert(std::path::PathBuf::from("/gone.jpg"));

        let superseded = core.begin_dir_scan(
            blaze_core::open::Source::Archive(std::path::PathBuf::from("/a.zip")),
            blaze_core::open::Cursor::First,
            true,
        );

        assert_eq!(superseded, None);
        assert!(core.dir_scan.is_none(), "no walk was armed");
        assert_eq!(core.bg.active(), None, "no generation was claimed");
        assert!(!core.scanning);
        assert!(
            core.deleted.contains(std::path::Path::new("/gone.jpg")),
            "tombstones survive a rejected open - the shells cleared them first"
        );
    }

    /// The status query is what lets one core drive two different scan chromes: it reports
    /// `slow` and `bootstrapped` as SEPARATE facts, so a shell can show ambient chrome for the
    /// whole walk (macOS, and winit's pill) while blocking chrome hides once a photo is up.
    #[test]
    fn scan_status_reports_slow_and_bootstrapped_independently() {
        let (mut core, _tx) = armed_scan_core();
        let start = core.now;

        let s = core.scan_status().expect("a walk is in flight");
        assert_eq!(s.name, "Photos");
        assert!(!s.slow, "a fresh walk is not yet worth any chrome");
        assert!(!s.bootstrapped);

        core.now = start + crate::dir_scan::SCAN_DIALOG_DELAY;
        assert!(core.scan_status().unwrap().slow, "past the delay");

        // A photo lands. `slow` must NOT be cleared by it - they answer different questions.
        core.scan_bootstrapped = true;
        let s = core.scan_status().unwrap();
        assert!(s.slow && s.bootstrapped);

        // Unlike `should_reveal`'s latch, the query keeps answering for the whole walk.
        core.now = start + Duration::from_secs(30);
        assert!(core.scan_status().unwrap().slow);
    }

    /// No walk, no status - so chrome driven by it disappears the moment the walk ends.
    #[test]
    fn scan_status_is_none_once_the_walk_ends() {
        let (mut core, tx) = armed_scan_core();
        assert!(core.scan_status().is_some());
        tx.send((1, crate::scan::ScanUpdate::Done)).unwrap();
        core.poll_dir_scan();
        assert!(core.scan_status().is_none());
    }

    /// The sub-folder line is blanked while the walk is still in the root, so chrome does not
    /// print the headline twice. Both shells did this independently; the core does it once.
    #[test]
    fn scan_status_blanks_the_subfolder_while_it_repeats_the_headline() {
        let mut core = test_core();
        let (_tx, rx) = std::sync::mpsc::channel();
        let progress = crate::scan::ScanProgress::new();
        core.arm_dir_scan(1, rx, progress.clone(), "Photos".into());

        progress.set_current("Photos".into());
        assert_eq!(core.scan_status().unwrap().current_dir, "");

        progress.set_current("Photos/2019".into());
        assert_eq!(core.scan_status().unwrap().current_dir, "Photos/2019");
    }

    /// The invariant phase 0 exists for, now end-to-end: an archive open supersedes an
    /// in-flight walk, so the walk's late batches can never reach the deck. In the shells
    /// this needed a hand-written `cancel_dir_scan()` at the right call site, and missing it
    /// was the "door card over a photo" corruption.
    #[test]
    fn an_archive_open_supersedes_an_in_flight_scan() {
        let (mut core, tx) = armed_scan_core();
        // The archive open claims the shared generation space.
        let (_open, superseded) = core
            .bg
            .begin(crate::background::OpKind::ArchiveOpen, core.now);
        assert!(
            matches!(superseded, Some((_, crate::background::OpKind::DirScan))),
            "the displaced scan must be handed back so its worker is stopped"
        );

        // A batch the walk already sent now arrives. It must be dropped, not applied.
        tx.send((1, crate::scan::ScanUpdate::Done)).unwrap();
        let poll = core.poll_dir_scan();
        assert_eq!(poll.dialog, crate::dir_scan::ScanDialogRequest::Close);
        assert!(core.dir_scan.is_none(), "the stale walk is dropped");
        assert!(!core.scanning);
    }

    /// Arming a second walk supersedes the first through the same one gate.
    #[test]
    fn a_second_scan_supersedes_the_first() {
        let (mut core, _tx) = armed_scan_core();
        let first = core.dir_scan.as_ref().map(|s| s.id).unwrap();
        let (_tx2, rx2) = std::sync::mpsc::channel();
        core.arm_dir_scan(2, rx2, crate::scan::ScanProgress::new(), "Other".into());
        assert!(
            !core.bg.is_current(first),
            "the first walk is stale at once"
        );
        assert!(core.bg.is_current(core.dir_scan.as_ref().unwrap().id));
    }

    /// Cancel clears the handle ITSELF - the macOS shape (task #126 section 11.2). The winit
    /// copy relied on every call site clearing afterwards, and its comment overstated that
    /// they all do.
    #[test]
    fn cancel_clears_the_handle_without_help_from_the_call_site() {
        let (mut core, _tx) = armed_scan_core();
        core.cancel_dir_scan();
        assert!(core.dir_scan.is_none(), "no call-site convention required");
        assert!(!core.scanning);
        assert_eq!(core.bg.active(), None);
        core.cancel_dir_scan(); // idempotent
        assert!(core.dir_scan.is_none());
    }

    /// A slow walk with nothing on screen asks for the dialog - but only after the delay, and
    /// only once. Deterministic: `now` is moved by hand, never slept on.
    #[test]
    fn a_slow_walk_asks_for_the_dialog_once_and_only_after_the_delay() {
        let (mut core, _tx) = armed_scan_core();
        let start = core.now;

        assert_eq!(
            core.poll_dir_scan().dialog,
            ScanDialogRequest::None,
            "too soon"
        );

        core.now = start + crate::dir_scan::SCAN_DIALOG_DELAY - Duration::from_millis(1);
        assert_eq!(
            core.poll_dir_scan().dialog,
            ScanDialogRequest::None,
            "still under"
        );

        core.now = start + crate::dir_scan::SCAN_DIALOG_DELAY;
        assert_eq!(
            core.poll_dir_scan().dialog,
            ScanDialogRequest::Reveal {
                name: "Photos".into(),
                progress: crate::scan::ScanProgress::new(),
            },
            "reveals at the deadline"
        );

        core.now = start + Duration::from_secs(30);
        assert_eq!(
            core.poll_dir_scan().dialog,
            ScanDialogRequest::None,
            "and never again - the latch is what stops a per-tick re-reveal"
        );
    }

    /// The dialog must never pop over a photo that is already up: once a batch has
    /// bootstrapped the view, the walk goes quiet however slow it is.
    #[test]
    fn the_dialog_never_pops_over_an_already_bootstrapped_photo() {
        let (mut core, _tx) = armed_scan_core();
        core.scan_bootstrapped = true;
        core.now += Duration::from_secs(30);
        assert_eq!(
            core.poll_dir_scan().dialog,
            ScanDialogRequest::None,
            "a photo is on screen; a progress dialog would be an interruption"
        );
    }

    fn fallback(reason: &'static str) -> crate::scan::ScanUpdate {
        crate::scan::ScanUpdate::DiscFallback {
            reason,
            clips: "Movie/BDMV/STREAM".into(),
        }
    }

    #[test]
    fn bluray_fallback_can_open_the_right_stream_directory_only_once() {
        let (mut core, tx) = armed_scan_core();
        tx.send((99, fallback("stale"))).unwrap();
        tx.send((1, fallback("Split feature"))).unwrap();
        let poll = core.poll_dir_scan();
        assert_eq!(poll.dialog, ScanDialogRequest::Close);
        assert_eq!(poll.found_no_photos, None);
        assert_eq!(core.disc_notice(), Some((1, "Split feature")));
        core.answer_disc_notice(99, true);
        assert_eq!(core.disc_notice(), Some((1, "Split feature")));
        core.answer_disc_notice(1, true);
        core.answer_disc_notice(1, true);
        assert!(core.disc_notice().is_none());
        let scans: Vec<_> = core
            .effects
            .iter()
            .filter_map(|e| match e {
                contract::CoreEffect::BeginDirScan {
                    source: blaze_core::open::Source::Scan { roots, .. },
                    cursor: blaze_core::open::Cursor::First,
                    ..
                } => Some(roots),
                _ => None,
            })
            .collect();
        assert_eq!(scans.len(), 1);
        assert_eq!(scans[0], &[std::path::PathBuf::from("Movie/BDMV/STREAM")]);
    }

    #[test]
    fn bluray_fallback_dismissal_and_new_scans_retire_the_offer() {
        for dismiss in [true, false] {
            let (mut core, tx) = armed_scan_core();
            tx.send((1, fallback("Competing cuts"))).unwrap();
            core.poll_dir_scan();
            if dismiss {
                core.answer_disc_notice(1, false);
            } else {
                let (_tx, rx) = std::sync::mpsc::channel();
                core.arm_dir_scan(2, rx, crate::scan::ScanProgress::new(), "Elsewhere".into());
            }
            assert!(core.disc_notice().is_none());
            core.answer_disc_notice(1, true);
            assert!(!core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::BeginDirScan { .. })));
        }
    }

    /// A finished walk that found nothing hands the folder name back so the shell can toast
    /// it, and closes the dialog. A walk that DID find photos toasts nothing.
    #[test]
    fn an_empty_walk_reports_its_folder_name_and_a_productive_one_does_not() {
        let (mut core, tx) = armed_scan_core();
        tx.send((1, crate::scan::ScanUpdate::Done)).unwrap();
        let poll = core.poll_dir_scan();
        assert_eq!(poll.dialog, ScanDialogRequest::Close);
        assert_eq!(
            poll.found_no_photos.as_deref(),
            Some("Photos"),
            "an empty folder is reported by name"
        );
        assert!(core.dir_scan.is_none(), "a terminal path clears the walk");
        assert_eq!(core.bg.active(), None, "and retires the operation");

        let (mut core, tx) = armed_scan_core();
        core.scan_bootstrapped = true; // photos were found
        tx.send((1, crate::scan::ScanUpdate::Done)).unwrap();
        let poll = core.poll_dir_scan();
        assert_eq!(poll.found_no_photos, None, "nothing to apologise for");
    }

    /// A worker that dies without sending `Done` (panic, or a dropped sender) must not strand
    /// its dialog on screen forever.
    #[test]
    fn a_dead_worker_never_strands_its_dialog() {
        let (mut core, tx) = armed_scan_core();
        drop(tx); // the worker vanished
        let poll = core.poll_dir_scan();
        assert_eq!(poll.dialog, ScanDialogRequest::Close);
        assert!(core.dir_scan.is_none());
        assert!(!core.scanning);
        assert_eq!(core.bg.active(), None);
    }

    /// Polling with no walk in flight is a no-op, not a panic - the tick calls it every frame.
    #[test]
    fn polling_with_no_walk_is_inert() {
        let mut core = test_core();
        assert_eq!(core.poll_dir_scan(), crate::dir_scan::ScanPoll::idle());
    }

    /// A batch tagged with a stale WIRE generation is skipped even while the operation id is
    /// current (belt-and-braces: the channel is per-scan, so this is defensive).
    #[test]
    fn a_batch_from_a_stale_wire_generation_is_skipped() {
        let (mut core, tx) = armed_scan_core();
        tx.send((99, crate::scan::ScanUpdate::Done)).unwrap(); // wrong generation
        drop(tx);
        let poll = core.poll_dir_scan();
        // The stale Done was skipped; the loop then saw the disconnect.
        assert_eq!(
            poll.found_no_photos, None,
            "a stale Done must not report a result"
        );
        assert!(core.dir_scan.is_none());
    }

    /// A fresh scan is a fresh universe: stale delete tombstones from the previous deck must
    /// not survive into it.
    #[test]
    fn arming_a_scan_clears_stale_delete_tombstones() {
        let mut core = test_core();
        core.deleted.insert(std::path::PathBuf::from("gone.jpg"));
        let (_tx, rx) = std::sync::mpsc::channel();
        core.arm_dir_scan(1, rx, crate::scan::ScanProgress::new(), "Photos".into());
        assert!(core.deleted.is_empty(), "fresh scan, fresh universe");
    }

    /// #126 ledger item 3, and the bug it turned out to be hiding. A scan that ends NATURALLY
    /// with an empty deck restores the "Press O to open" hint (`finish_scan`), but no cancel
    /// path did — `show_open_hint` suppresses itself while `scanning` is true, and cancelling
    /// never called it again. A cold launch into a slow folder, cancelled before the first
    /// photo, left an empty canvas with the hint still suppressed.
    #[test]
    fn cancelling_a_scan_with_an_empty_deck_restores_the_welcome_hint() {
        let (mut core, _tx) = armed_scan_core();
        assert!(core.source.is_empty() && !core.scan_bootstrapped);
        core.effects.clear();

        assert!(core.cancel_scan_command(), "a scan was running");

        assert!(
            core.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::PanelsChanged)),
            "the welcome hint must be re-shown, or the user is left on a blank canvas"
        );
        assert!(core.dir_scan.is_none());
        assert!(!core.scanning);
    }

    /// ...but a cancel that leaves a photo up must NOT blank it with a welcome hint. Same gate
    /// `finish_scan` uses.
    #[test]
    fn cancelling_a_scan_that_found_photos_leaves_the_deck_alone() {
        let (mut core, _tx) = armed_scan_core();
        core.scan_bootstrapped = true; // photos streamed in
        core.effects.clear();

        assert!(core.cancel_scan_command());

        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::PanelsChanged)),
            "a partial deck stays on screen - never replaced by the open hint"
        );
    }

    /// The command is a no-op when nothing is running, so the menu item / key is safe to spam.
    #[test]
    fn cancelling_with_no_scan_running_is_inert() {
        let mut core = test_core();
        core.effects.clear();
        assert!(!core.cancel_scan_command(), "nothing to cancel");
        assert!(core.effects.is_empty());
    }
}
