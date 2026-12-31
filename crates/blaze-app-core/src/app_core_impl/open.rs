//! **Opening things** — the `AppCore` methods behind Open, the folder/archive climb, and
//! deck rescoping (task #125).
//!
//! `open_plan` is the one routing point: a `Source` becomes a directory scan
//! ([`super::dir_scan`]) or an archive open ([`super::archive_open`]). Both of those moved
//! out first, so the routing follows them rather than sitting in the parent alone.
//!
//! `Alt+Up` climbs out of an archive via `open_parent_cmd`, which anchors on
//! `source.container()` — that is how you reach the next door in a folder.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;

impl AppCore {
    /// Route an opened source (NS0 5.6 Step 3c) — the entry point the picker / drag-drop / a
    /// deferred launch funnel through. An **archive** or a **folder scan** starts its off-thread
    /// worker via an effect (`BeginArchiveOpen` / `BeginDirScan`; the host owns the thread +
    /// progress dialog + generation, and feeds results back as `ArchiveResolved` / `ScanBatch`).
    /// A finite **explicit list** has no directory walk, so it resolves inline and installs now. One from another drive
    /// comes resolved from a worker ([`open_paths`](Self::open_paths)).
    pub fn open_plan(
        &mut self,
        source: blaze_core::open::Source,
        cursor: blaze_core::open::Cursor,
    ) {
        self.open_and(source, cursor, true);
    }

    /// `remember`: whether the Open dialog may begin in this folder the next time.
    pub(super) fn open_and(
        &mut self,
        source: blaze_core::open::Source,
        cursor: blaze_core::open::Cursor,
        remember: bool,
    ) {
        use blaze_core::open::Source;
        // Someone who opens something isn't leaving after all.
        self.stay_open();
        // This one takes the place of whatever another drive has been asked about.
        self.opening = None;
        // Perf (PB_PERF): start the open→first-photo clock now, *before* the archive/scan
        // worker — that wait (central-directory read, a networked ZIP, a big scan) is part of
        // what the user feels, so metric 1 has to include it.
        self.perf.open_begin(self.now);
        // Any explicit open breaks an Open-Parent climb — the next ⌘↑ restarts from the
        // current folder. `open_parent_cmd` re-sets the anchor *after* it calls through here.
        self.climb_anchor = None;
        match source {
            Source::Archive(path) => {
                self.effects.push(contract::CoreEffect::BeginArchiveOpen {
                    path,
                    password: None,
                });
            }
            src @ Source::Scan { .. } => {
                self.effects.push(contract::CoreEffect::BeginDirScan {
                    source: src,
                    cursor,
                    remember_folder: remember && self.settings.picker_dir.is_none(),
                });
            }
            src @ Source::Explicit(_) => {
                let shown = self.settings.shown();
                self.open_list(crate::scan::resolve_playlist(&src, &cursor, shown));
            }
        }
    }

    /// Open `dir` exactly like choosing it in the Open Folder picker or dropping it
    /// on the window — the shared plan, recursive per "Open new folders recursively"
    /// (task #230), so tree clicks, breadcrumbs, Alt+Up and the Go commands can't drift
    /// from the canonical open path.
    pub fn open_dir(&mut self, dir: PathBuf) {
        self.open_dir_at(dir, None);
    }

    /// Like [`open_dir`](Self::open_dir), but land the deck cursor on `at` (a file in the
    /// folder) instead of the first item — Open Parent uses it to land on the archive **door**
    /// you climbed out of (task #108). `at` must be a file the scan will actually surface (an
    /// archive is only surfaced when `show_archives` is on), or the streaming scanner would gate
    /// its first batch on an unreachable target and show nothing — the caller gates that.
    pub fn open_dir_at(&mut self, dir: PathBuf, at: Option<PathBuf>) {
        use blaze_core::open::LaunchInput;
        let input = if blaze_source::is_photo_library(&dir) {
            LaunchInput::Files(vec![dir])
        } else {
            LaunchInput::Directory(dir)
        };
        let plan = blaze_core::open::plan_with(input, self.settings.recursive);
        let cursor = match at {
            Some(p) => blaze_core::open::Cursor::At(p),
            None => plan.cursor,
        };
        self.open_plan(plan.source, cursor);
    }

    /// Open a typed [`DiskTarget`](crate::folder_tree::DiskTarget) (task #108): a folder as a
    /// folder deck, or an archive as its own deck (the full door / File-open path — password
    /// prompt, RAM pre-flight, progress). The shared activation for the Go-sibling walk and the
    /// tree rows, so neither can drift on how an archive opens.
    pub fn open_disk_target(&mut self, target: crate::folder_tree::DiskTarget) {
        match target {
            crate::folder_tree::DiskTarget::Directory(p) => self.open_dir(p),
            crate::folder_tree::DiskTarget::Archive(p) => self.open_plan(
                blaze_core::open::Source::Archive(p),
                blaze_core::open::Cursor::First,
            ),
        }
    }

    /// Re-scope the archive deck to the entries under the internal folder
    /// `prefix` (`""` = back to the whole archive) — the archive analog of
    /// [`open_dir`](Self::open_dir), sharing its rebuild semantics (cursor to
    /// the first item, caches dropped). Pure in-RAM: the full source is wrapped
    /// in a `ScopedSource` (one pass over the resident name list), never
    /// re-opened — a solid 7z's eager decode is paid once, and an unlocked
    /// encrypted archive stays unlocked. Silent no-op on a disk deck.
    pub fn rescope_archive(&mut self, prefix: String) {
        self.rescope_archive_on(prefix, None);
    }

    /// [`rescope_archive`](Self::rescope_archive), with the cursor on entry `on` when the new
    /// scope holds it.
    pub(super) fn rescope_archive_on(&mut self, prefix: String, on: Option<&str>) {
        let Some(scope) = self.archive_scope.clone() else {
            return;
        };
        self.opening = None; // this folder is what somebody wants now
        let source: Arc<dyn ItemSource> = if prefix.is_empty() {
            Arc::clone(&scope.full)
        } else {
            Arc::new(blaze_source::ScopedSource::new(
                Arc::clone(&scope.full),
                &prefix,
            ))
        };
        // A scope only ever comes from a tree row / sibling step, which derive
        // from the entry names — so it can't be empty; the guard is belt and
        // braces (rebuild_playlist refuses an empty deck anyway, un-stamped).
        if source.is_empty() {
            return;
        }
        let start = on
            .and_then(|name| (0..source.len()).find(|&i| source.name(i) == name))
            .unwrap_or(0);
        self.rebuild_playlist(source, self.root.clone(), None, false, start);
        self.archive_scope = Some(crate::ArchiveScope {
            full: scope.full,
            prefix,
        });
    }

    /// Go ▸ parent folder (⌘↑ / Alt+↑ — Finder's Enclosing Folder idiom): open the
    /// deck anchor's parent. A disk deck's anchor is the opened root. An archive
    /// deck scoped to an internal folder steps the scope up one level first
    /// (`a/b` → `a` → the whole archive); from the archive root, "up" opens the
    /// folder on disk containing the archive file. Silent no-op with nothing
    /// open or at a filesystem root.
    pub fn open_parent_cmd(&mut self) {
        if self.return_to_archive() || self.climb_collection() {
            return;
        }
        if let Some(scope) = &self.archive_scope {
            if !scope.prefix.is_empty() {
                let parent = crate::folder_tree::folder_of(&scope.prefix).to_string();
                self.rescope_archive(parent);
                return;
            }
        }
        // An archive deck at its root goes up to the disk folder *containing* the archive.
        // A normal disk deck **climbs one level per press**: the first ⌘↑ goes up from the
        // current photo's folder; each subsequent ⌘↑ continues up from the folder the last
        // one opened (`climb_anchor`) — not the current photo's folder, which stays at the
        // deepest level (a parent with no direct photos re-lands it there), so anchoring on
        // it would get stuck oscillating. The climb resets the moment any other open happens.
        let anchor = self
            .source
            .container()
            .map(Path::to_path_buf)
            .or_else(|| self.climb_anchor.clone())
            .or_else(|| self.current_folder_abs())
            .unwrap_or_else(|| self.root.clone());
        if anchor.as_os_str().is_empty() {
            return;
        }
        if let Some(par) = anchor.parent().filter(|p| !p.as_os_str().is_empty()) {
            let par = par.to_path_buf();
            // Climbing out of an archive **root**, land on that archive's door (task #108), so
            // `space` continues past it instead of restarting at the folder's first item — the
            // owner's "more consistent" fix. `self.root` is the archive file for an archive deck.
            // Gate on `show_archives`: with archives hidden the door isn't in the scan, and the
            // streaming scanner would wait for that unreachable target before showing anything
            // (Codex review) — so fall back to the first item there.
            let at = (self.source.page(0).is_some()
                || (self.archive_scope.is_some() && self.settings.show_archives))
                .then(|| self.root.clone());
            self.open_dir_at(par.clone(), at); // clears climb_anchor (via open_plan)…
            self.climb_anchor = Some(par); // …then remembers this rung for the next ⌘↑.
        }
    }

    /// Go ▸ previous / next folder (`dir` = ∓1; ⌘←/⌘→ / Alt+←/→): open the nearest
    /// sibling directory **with photos** in that direction — photo-less siblings
    /// are skipped (#49: name-adjacency dead-ended behind a "No supported images"
    /// modal, and since a failed open never moves the root, re-pressing retried
    /// the same empty folder forever). The search runs on the tree-io worker
    /// (per-candidate probes can walk entire subtrees, and even the `is_dir`
    /// stat can stall on a dead share); `tick` opens the target when it lands,
    /// or toasts when nothing that way has photos. A rapid re-press supersedes
    /// AND cancels the in-flight search. On an archive deck scoped to an
    /// internal folder, step to the adjacent sibling *prefix* in the same
    /// sorted row the tree shows — pure in-RAM, no worker, and never photo-less
    /// by construction (archive folders derive from image entry names); the
    /// row's ends toast the same way. Silent no-op with nothing open.
    pub fn open_sibling_cmd(&mut self, dir: i32) {
        // A PDF has no internal folders. Back returns to the file in its containing folder.
        if dir < 0 && self.source.page(0).is_some() {
            self.open_parent_cmd();
            return;
        }
        // Stepping to a sibling folder ends an Open-Parent (⌘↑) climb — the next ⌘↑ restarts
        // from the folder you land on, not the stale climb rung.
        self.climb_anchor = None;
        if self.step_collection(dir) {
            return;
        }
        if let Some(scope) = &self.archive_scope {
            // Scoped into an internal folder: step the archive's internal sibling folders
            // (in-RAM over the entry names), exactly as before.
            if !scope.prefix.is_empty() {
                let full = Arc::clone(&scope.full);
                let names = (0..full.len()).map(|i| full.name(i));
                match crate::folder_tree::sibling_scope(names, &scope.prefix, dir) {
                    Some(sib) => self.rescope_archive(sib),
                    None => self.show_toast("No more folders with viewable files"),
                }
                return;
            }
            // At the archive **root** (the whole-archive deck): step through the archive's own
            // internal folders first — jump the cursor to the next internal-folder boundary, like
            // Go Next Folder on a disk deck (task #108). Only when there is **no more internal
            // folder** that way do we step to the adjacent archive on disk.
            if let Some(idx) = self.archive_adjacent_folder_item(dir) {
                self.stop_playback();
                self.playlist.jump_to(idx);
                self.target_item = self.playlist.current();
                self.try_present_target();
                self.request_prefetch();
                return;
            }
            // No more internal folders in that direction → the adjacent archive on disk (anchor on
            // the archive file, archives-only, off-thread — the containing folder's `read_dir` can
            // stall on a share). Only when Show Archives is on; otherwise nothing to step to.
            if self.settings.show_archives {
                self.tree_io = Some(crate::folder_tree::spawn_sibling(
                    self.root.clone(),
                    dir,
                    self.settings.recursive, // unused: archives only
                    crate::scan::Shown::ALL,
                    true, // archives_only — flick archive → archive
                ));
            } else {
                self.show_toast("No more folders with viewable files");
            }
            return;
        }
        if self.source.container().is_some() {
            return;
        }
        // "Next/previous photo, but by folder": jump within the deck to the next/previous
        // folder *boundary* in the deck's (tree-order) sequence — entering subfolders,
        // stepping siblings, or climbing back up, exactly as the traversal runs. Instant,
        // and it can never hit "No photos" (every jump lands on a real deck item).
        if let Some(idx) = self.adjacent_folder_item(dir) {
            self.stop_playback();
            self.playlist.jump_to(idx);
            self.target_item = self.playlist.current();
            self.try_present_target();
            self.request_prefetch();
            return;
        }
        // No adjacent folder in the deck. A multi-folder deck means you're at its first /
        // last folder — toast (HUD-gated, so the host shows it). A single-folder deck opens
        // the next folder *on disk* (the disk sibling of the current folder, skipping
        // photo-less ones), so ⌘←/→ still browses when the deck is just one folder.
        if self.deck_spans_multiple_folders() {
            self.show_toast("No more folders");
            return;
        }
        let anchor = self.sibling_anchor();
        if anchor.as_os_str().is_empty() {
            return;
        }
        self.tree_io = Some(crate::folder_tree::spawn_sibling(
            anchor,
            dir,
            self.settings.recursive, // probe as deep as the sibling's open will scan
            self.settings.shown(),
            false, // archives_only=false — a folder deck steps to folder-or-archive siblings
        ));
    }

    /// The folder whose neighbours Next Folder and Previous Folder open.
    pub(super) fn sibling_anchor(&self) -> PathBuf {
        // From a folder with one disc in it, the next folder is that folder's neighbour.
        self.current_folder_abs()
            .filter(|_| !self.source.is_disc_library())
            .unwrap_or_else(|| self.root.clone())
    }

    /// The source index at the next (`dir > 0`) / previous folder **boundary** in the deck
    /// sequence: forward → the first item after the current whose folder differs (the start
    /// of the next folder-run); backward → the start of the previous folder-run. `None` at
    /// the deck's last / first folder. Pure, RAM-only — the deck is already tree-ordered.
    fn adjacent_folder_item(&self, dir: i32) -> Option<usize> {
        let n = self.source.len();
        let c = self.displayed_item.filter(|&c| c < n)?;
        let folder = |i: usize| self.item_folder(i);
        let cur = folder(c)?.to_path_buf();
        if dir > 0 {
            (c + 1..n).find(|&i| folder(i) != Some(cur.as_path()))
        } else {
            // Walk back to the start of the current run, then to the start of the one before.
            let mut s = c;
            while s > 0 && folder(s - 1) == Some(cur.as_path()) {
                s -= 1;
            }
            if s == 0 {
                return None; // already in the deck's first folder-run
            }
            let prev = folder(s - 1)?.to_path_buf();
            let mut p = s - 1;
            while p > 0 && folder(p - 1) == Some(prev.as_path()) {
                p -= 1;
            }
            Some(p)
        }
    }

    /// The deck index at the next (`dir > 0`) / previous internal-folder boundary of an
    /// **archive** deck — the archive analog of [`adjacent_folder_item`](Self::adjacent_folder_item),
    /// grouping by the entry name's internal folder ([`folder_of`](crate::folder_tree::folder_of))
    /// since archive entries have no filesystem path (task #108). `None` at the deck's first /
    /// last internal folder — the caller then steps to an adjacent archive on disk.
    fn archive_adjacent_folder_item(&self, dir: i32) -> Option<usize> {
        let n = self.source.len();
        let c = self.displayed_item.filter(|&c| c < n)?;
        let folder = |i: usize| crate::folder_tree::folder_of(self.source.name(i)).to_string();
        let cur = folder(c);
        if dir > 0 {
            (c + 1..n).find(|&i| folder(i) != cur)
        } else {
            let mut s = c;
            while s > 0 && folder(s - 1) == cur {
                s -= 1;
            }
            if s == 0 {
                return None; // already in the archive's first internal folder
            }
            let prev = folder(s - 1);
            let mut p = s - 1;
            while p > 0 && folder(p - 1) == prev {
                p -= 1;
            }
            Some(p)
        }
    }

    /// Whether the deck's photos span more than one folder (early-exits on the second).
    pub(super) fn deck_spans_multiple_folders(&self) -> bool {
        let mut first: Option<&Path> = None;
        for i in 0..self.source.len() {
            if let Some(f) = self.item_folder(i) {
                match first {
                    None => first = Some(f),
                    Some(f0) if f0 != f => return true,
                    _ => {}
                }
            }
        }
        false
    }

    /// Request the native picker (`O` = file(s), `Shift+O` = folder). Computes the start
    /// directory from live state (core), then emits an [`CoreEffect::OpenFilePanel`] /
    /// [`OpenFolderPanel`](CoreEffect::OpenFolderPanel); the shell runs the modal panel in
    /// the drain and re-enters via [`App::finish_picker`]. Modal — it blocks the event loop
    /// while open, which is fine: the app isn't blazing through photos with a dialog up.
    pub fn open_picker(&mut self, folder: bool) {
        let start_dir = self.where_opening_starts();
        self.effects.push(if folder {
            contract::CoreEffect::OpenFolderPanel { start_dir }
        } else {
            contract::CoreEffect::OpenFilePanel { start_dir }
        });
    }

    /// Where somebody looks for something to open, if it's there.
    fn wanted_start(&self) -> PathBuf {
        // With nothing open it's "." (`Resolved::empty`), which would be the folder this program happens to run in. Every folder that
        // somebody opens is written out in full.
        let root = Some(&*self.root).filter(|root| root.is_absolute());
        picker_start_dir(
            self.settings.picker_dir.as_deref(),
            self.disk_container(),
            self.scan_root.as_deref(),
            root.unwrap_or(Path::new("")),
            self.settings.last_folder.as_deref(),
            Path::new(""),
        )
    }

    /// The same folder for Browse, and those to begin in when it isn't there. Nobody is asked whether they are.
    pub(super) fn where_browse_begins(&self) -> Vec<PathBuf> {
        let start = Some(self.wanted_start()).filter(|p| !p.as_os_str().is_empty());
        let mut folders: Vec<PathBuf> = start
            .into_iter()
            .chain(crate::engine::usual_folders())
            .collect();
        folders.dedup();
        folders
    }

    /// The folder to look for something to open in.
    pub(super) fn where_opening_starts(&self) -> PathBuf {
        let start_dir = self.wanted_start();
        // If the chosen folder no longer exists (e.g. a pinned folder was deleted or
        // unmounted), use the safe default rather than letting the OS dialog surface its
        // own remembered last folder.
        if start_dir.as_os_str().is_empty() || !self.is_there(&start_dir) {
            return default_picker_dir(|dir| self.is_there(dir));
        }
        start_dir
    }

    /// Whether a folder can be opened. Somebody who wants to get away from a drive that has stopped answering waits for
    /// the dialog, so such a drive counts as gone (task #317).
    pub(super) fn is_there(&self, dir: &Path) -> bool {
        self.ask_within(dir, Path::is_dir).unwrap_or(false)
    }

    /// Ask the drive of `path` something small. This computer's own answers at once. Another one has a second, on a thread, and `None` is all that's known then. **For
    /// what somebody has just asked for, once**: whatever comes with every photo or frame, or takes a drive longer, belongs on a thread altogether.
    pub(super) fn ask_within<T: Send + 'static>(
        &self,
        path: &Path,
        ask: impl FnOnce(&Path) -> T + Send + 'static,
    ) -> Option<T> {
        const LONG_ENOUGH: Duration = Duration::from_secs(1);
        let place = crate::readers::Place::of(path);
        if place == crate::readers::Place::Here {
            return Some(ask(path));
        }
        let (readers, path) = (self.details_desk.readers(), path.to_path_buf());
        readers.answer_within(place, LONG_ENOUGH, move || ask(&path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;

    /// With nothing open the root is only a placeholder, and not the folder that this program happens to run in (Ember, 2026-12-29:
    /// Browse listed "."). The folder somebody was in last comes first, for Browse and for the dialogs.
    #[test]
    fn nothing_open_is_no_place_to_start() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = test_core();
        core.root = crate::scan::Resolved::empty().root;
        core.scan_root = None;
        core.settings.picker_dir = None;
        core.settings.last_folder = Some(dir.path().to_path_buf());
        assert_eq!(core.where_browse_begins()[0], dir.path());
        assert_eq!(core.where_opening_starts(), dir.path());
        core.settings.last_folder = None;
        assert_eq!(core.where_browse_begins(), crate::engine::usual_folders());
        assert!(core.where_opening_starts().is_absolute());
    }

    /// Task #230: a folder opened while Blaze runs (tree, breadcrumbs, Alt+Up, Go) follows
    /// "Open new folders recursively", like a launch.
    #[test]
    fn opening_a_folder_follows_the_subfolder_setting() {
        for setting in [true, false] {
            let mut core = test_core();
            core.settings.recursive = setting;
            core.effects.clear();
            core.open_dir(PathBuf::from("/p/trip"));
            let scanned = core.effects.iter().find_map(|e| match e {
                contract::CoreEffect::BeginDirScan {
                    source: blaze_core::open::Source::Scan { recursive, .. },
                    ..
                } => Some(*recursive),
                _ => None,
            });
            assert_eq!(scanned, Some(setting), "setting {setting}");
        }
    }

    /// `open_disk_target` (task #108): a `Directory` re-roots as a folder scan; an `Archive`
    /// opens as its own deck (the door / File-open path), never a folder scan.
    #[test]
    fn open_disk_target_routes_folders_and_archives_apart() {
        let mut core = test_core();
        core.effects.clear();
        core.open_disk_target(crate::folder_tree::DiskTarget::Archive(PathBuf::from(
            "/p/a.zip",
        )));
        assert!(
            core.effects.iter().any(|e| matches!(
                e,
                contract::CoreEffect::BeginArchiveOpen { path, .. } if path.as_path() == Path::new("/p/a.zip")
            )),
            "an archive target opens the archive"
        );
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::BeginDirScan { .. })),
            "an archive target is never a folder scan"
        );

        core.effects.clear();
        core.open_disk_target(crate::folder_tree::DiskTarget::Directory(PathBuf::from(
            "/p/dir",
        )));
        assert!(
            core.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::BeginDirScan { .. })),
            "a directory target re-roots as a folder scan"
        );
    }
    #[test]
    fn cmd_folder_jumps_within_the_deck_between_sibling_folders() {
        let mut core = test_core();
        let base = std::env::temp_dir().join("blaze_sibling_jump");
        let paths = vec![
            base.join("alpha/1.png"),
            base.join("alpha/2.png"),
            base.join("bravo/3.png"),
            base.join("charlie/4.png"),
        ];
        let source: Arc<dyn ItemSource> = Arc::new(FsSource::new(paths));
        core.rebuild_playlist(source, base.clone(), Some(base.clone()), true, 0);
        assert_eq!(core.current_folder_abs(), Some(base.join("alpha")));
        // ⌘→ jumps within the deck to bravo's first photo — no disk worker, no re-scan.
        core.effects.clear();
        core.open_sibling_cmd(1);
        assert_eq!(core.target_item, Some(2), "jumped to bravo/3.png");
        assert!(core.tree_io.is_none(), "in-deck jump uses no disk worker");
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::BeginDirScan { .. })),
            "an in-deck jump never re-roots the deck"
        );
        // The photo lands; ⌘→ again steps to charlie, and ⌘← steps back to bravo.
        core.displayed_item = Some(2);
        core.open_sibling_cmd(1);
        assert_eq!(core.target_item, Some(3), "→ charlie/4.png");
        core.displayed_item = Some(3);
        core.open_sibling_cmd(-1);
        assert_eq!(core.target_item, Some(2), "⌘← back to bravo");
        assert!(core.tree_io.is_none());
    }

    #[test]
    fn cmd_folder_traverses_by_boundaries_entering_subfolders() {
        let mut core = test_core();
        let base = std::env::temp_dir().join("blaze_folder_traverse");
        // Deck order (case-insensitive path sort): a/1, a/2, a/sub/3, b/4.
        let paths = vec![
            base.join("a/1.png"),
            base.join("a/2.png"),
            base.join("a/sub/3.png"),
            base.join("b/4.png"),
        ];
        let source: Arc<dyn ItemSource> = Arc::new(FsSource::new(paths));
        core.rebuild_playlist(source, base.clone(), Some(base.clone()), true, 0);
        // From a (index 0), ⌘→ enters the subfolder a/sub — the next different folder.
        core.open_sibling_cmd(1);
        assert_eq!(core.target_item, Some(2), "⌘→ enters a/sub");
        // From a/sub, ⌘→ climbs to b.
        core.displayed_item = Some(2);
        core.open_sibling_cmd(1);
        assert_eq!(core.target_item, Some(3), "⌘→ → b");
        // ⌘← from b returns to a/sub.
        core.displayed_item = Some(3);
        core.open_sibling_cmd(-1);
        assert_eq!(core.target_item, Some(2), "⌘← → a/sub");
        // ⌘← from a/sub returns to the *start* of the a run (index 0, not 1).
        core.displayed_item = Some(2);
        core.open_sibling_cmd(-1);
        assert_eq!(core.target_item, Some(0), "⌘← → start of the a run");
        assert!(core.tree_io.is_none(), "all in-deck — no disk worker");
    }

    #[test]
    fn open_parent_climbs_one_level_per_press_without_sticking() {
        let mut core = test_core();
        // Photos live deep (/base/a/b/c/*), and a, b, c have no direct photos — so every
        // re-root re-lands the current photo in c. A current-folder anchor would stick.
        let base = std::env::temp_dir().join("blaze_climb_test");
        let deep = base.join("a/b/c");
        let deck = |root: PathBuf| -> (Arc<dyn ItemSource>, PathBuf) {
            (Arc::new(FsSource::new(vec![deep.join("1.png")])), root)
        };
        let (src, root) = deck(deep.clone());
        core.rebuild_playlist(src, root.clone(), Some(root), true, 0);
        assert_eq!(core.current_folder_abs(), Some(deep.clone()));

        // The folder the most recent BeginDirScan targets.
        let scanned = |core: &AppCore| -> Option<PathBuf> {
            core.effects.iter().rev().find_map(|e| match e {
                contract::CoreEffect::BeginDirScan {
                    source: blaze_core::open::Source::Scan { roots, .. },
                    ..
                } => roots.first().cloned(),
                _ => None,
            })
        };

        // ⌘↑ #1: up from the current folder /base/a/b/c → /base/a/b.
        core.effects.clear();
        core.open_parent_cmd();
        assert_eq!(scanned(&core), Some(base.join("a/b")));
        assert_eq!(core.climb_anchor, Some(base.join("a/b")));

        // The scan lands: the new deck (rooted at a/b) still lands the photo deep in c.
        let (src2, root2) = deck(base.join("a/b"));
        core.rebuild_playlist(src2, root2.clone(), Some(root2), true, 0);
        assert_eq!(
            core.current_folder_abs(),
            Some(deep.clone()),
            "photo still deep in c"
        );
        assert_eq!(
            core.climb_anchor,
            Some(base.join("a/b")),
            "the scan doesn't reset the climb"
        );

        // ⌘↑ #2: continues up from the climb anchor (a/b) → /base/a — NOT back down to c's parent.
        core.effects.clear();
        core.open_parent_cmd();
        assert_eq!(
            scanned(&core),
            Some(base.join("a")),
            "climbs, never oscillates"
        );
        assert_eq!(core.climb_anchor, Some(base.join("a")));

        // In-deck navigation ends the climb too (not just an explicit open): a stale rung
        // would surprise-jump ⌘↑ to a near-root folder after the user browsed elsewhere.
        assert_eq!(core.climb_anchor, Some(base.join("a")));
        core.advance(Nav::Forward);
        assert_eq!(core.climb_anchor, None, "a photo advance ends the climb");

        // And an explicit open resets it as well — the next ⌘↑ starts from the current folder.
        core.climb_anchor = Some(base.join("a"));
        core.open_plan(
            blaze_core::open::Source::Explicit(vec![deep.join("1.png")]),
            blaze_core::open::Cursor::First,
        );
        assert_eq!(core.climb_anchor, None, "an explicit open breaks the climb");
    }
}
