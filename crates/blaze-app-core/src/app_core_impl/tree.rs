//! **Folder tree** — the `AppCore` half of [`crate::folder_tree`] and [`crate::fs_tree`]
//! (task #125; the two-halves rule in `docs/where-code-goes.md`).
//!
//! Two trees behind one panel: the *deck* tree (folders present in the open playlist) and
//! the *filesystem* tree (browse anywhere), switched by mode. This file holds the `AppCore`
//! methods that show/hide the panel, build and push its rows, drive the async fs walk, and
//! handle hit-testing, hover and clicks.
//!
//! `drive_fs_tree`, `push_folder_tree`, `show_folder_tree_mode` and `folder_sig` are
//! `pub(super)` because `tick` drives them every frame and stays in the parent.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;

/// A folder and what's in it.
type FolderRead = (PathBuf, Vec<crate::folder_tree::DiskTarget>);

/// Always answers, even when whoever reads the folder trips over it: then there's nothing in it. The tree would show it as
/// loading for ever.
struct FolderAnswer(FolderRead, std::sync::mpsc::Sender<FolderRead>);

impl FolderAnswer {
    fn to(tx: std::sync::mpsc::Sender<FolderRead>, folder: PathBuf) -> Self {
        FolderAnswer((folder, Vec::new()), tx)
    }
}

impl Drop for FolderAnswer {
    fn drop(&mut self) {
        let _ = self.1.send(std::mem::take(&mut self.0));
    }
}

/// Have the open folders read that haven't been, a few at a time (task #313): each takes a thread, and on a share that
/// doesn't answer it's gone for as long as that takes. The others wait for their turn.
pub(super) fn read_open_folders(
    tree: &crate::fs_tree::FsTree,
    io: &mut crate::app_core::FsTreeIo,
    readers: &crate::readers::Readers,
    now: Instant,
    show_archives: bool,
) {
    if std::mem::replace(&mut io.looked_at, tree.shape()) != tree.shape() {
        io.waiting = tree.unread();
        io.waiting.retain(|path| !io.pending.contains(path));
        // The way to the folder on screen comes first.
        let on_the_way = |path: &Path| tree.current().is_some_and(|c| c.starts_with(path));
        let order = |path: &PathBuf| (!on_the_way(path), path.clone());
        io.waiting.sort_by_cached_key(order);
    }
    let mut full: Vec<crate::readers::Place> = Vec::new();
    for path in std::mem::take(&mut io.waiting) {
        let place = crate::readers::Place::to_list(&path);
        if full.contains(&place) {
            io.waiting.push(path);
            continue;
        }
        let (tx, folder) = (io.tx.clone(), path.clone());
        // Read subfolders always, and archive files too when Show Archives is on
        // (task #108) — an archive shows as a leaf zipper row inside the folder.
        let begun = readers.run_now(place.clone(), move || {
            let mut answer = FolderAnswer::to(tx, folder);
            answer.0 .1 = crate::folder_tree::dir_children(&answer.0 .0, show_archives);
        });
        if begun {
            io.asked = Some(now);
            io.pending.insert(path);
        } else {
            full.push(place);
            io.waiting.push(path);
        }
    }
}

impl AppCore {
    /// Apply the tree's visibility after a hide/reveal: clear the bitmap when hidden,
    /// force a rebuild against fresh state when revealed (the signature gate re-runs
    /// the derivation next tick).
    pub(super) fn refresh_tree_visibility(&mut self) {
        if self.panels.tree_visible(self.folder_tree_open) {
            self.folder_tree_sig = None; // rebuild + re-upload next tick
        } else {
            self.hide_folder_tree();
        }
    }

    /// Toggle the folder-tree overlay (`Shift+F`): the current photo's folder in its
    /// hierarchy — up affordance, root, ancestor chain, siblings, children — in the
    /// top-left corner. Rows are clickable (full Open Folder semantics) and the
    /// "… n more" windowing markers page the list. See
    /// `.taskmaster/docs/folder-tree-plan.md`.
    pub fn toggle_folder_tree(&mut self) {
        self.pdf_pane_restore = None; // An explicit choice inside a PDF wins on exit.
        if self.panels.reveal() {
            // ⇧F while Tab-hidden reveals first and only ever *shows* (the reveal
            // rule): the tree opens/re-draws and any hidden Inspector/Help panel
            // comes back with it — `hidden` is one master flag, the Photoshop idiom.
            self.folder_tree_open = true;
            self.left_tab = crate::overlay::LeftTab::Folders;
            self.show_folder_tree();
            self.refresh_slot();
            return;
        }
        if self.folder_tree_open && self.left_tab == crate::overlay::LeftTab::Thumbnails {
            // ⇧F while the Thumbnails tab is showing: switch tabs, don't close —
            // the Inspector's per-tab semantics for the left pane (task #83).
            self.left_tab = crate::overlay::LeftTab::Folders;
            self.show_folder_tree();
            self.emit_panels_changed();
            return;
        }
        self.folder_tree_open = !self.folder_tree_open;
        self.left_tab = crate::overlay::LeftTab::Folders;
        if self.folder_tree_open {
            self.show_folder_tree();
        } else {
            self.hide_folder_tree();
        }
        self.emit_panels_changed();
    }

    /// The displayed photo's containing folder as a forward-slashed path — the
    /// tree's cheap identity, no I/O. Root-relative (`""` = the root level) for
    /// photos under the root; the **absolute** parent for out-of-root photos
    /// (explicit multi-folder decks), so two different folders never collapse to
    /// the same rebuild signature.
    fn current_folder_rel(&self, item: usize) -> String {
        match self.source.path(item) {
            Some(p) => crate::folder_tree::folder_identity(p, &self.root),
            None => crate::folder_tree::folder_of(self.source.name(item)).to_string(),
        }
    }

    /// The drawn tree's rebuild signature: deck root + current folder (`@root` for
    /// an empty deck, which browses from the root itself). Compared per tick while
    /// the overlay is open (string ops only — the `read_dir`s in
    /// [`show_folder_tree`](Self::show_folder_tree) run only when this changes).
    pub(super) fn folder_sig(&self) -> String {
        match self.displayed_item {
            Some(item) => format!("{}|{}", self.root.display(), self.current_folder_rel(item)),
            None => format!("{}|@root", self.root.display()),
        }
    }

    /// The per-deck folder-counts map (`disk_counts` over the playlist), cached so the
    /// badges and the flight fast path never re-walk an unchanged deck. One O(n) pass for
    /// another deck. While it's still being searched, only what's new is counted.
    fn folder_counts(&mut self) -> Arc<std::collections::HashMap<PathBuf, u64>> {
        // A photo that's turned and saved has another content, and is where it was.
        let (deck, len) = (self.details_gen, self.source.len());
        let known = self.folder_tree_counts.take();
        let mut known = known
            .filter(|c| c.root == self.root && c.deck == deck && c.items <= len)
            .unwrap_or_else(|| crate::app_core::FolderCounts {
                root: self.root.clone(),
                deck,
                items: 0,
                map: Default::default(),
            });
        if known.items < len {
            let new = (known.items..len).filter_map(|i| self.source.path(i));
            crate::folder_tree::count_more(Arc::make_mut(&mut known.map), new, &self.root);
            known.items = len;
        }
        let map = Arc::clone(&known.map);
        self.folder_tree_counts = Some(known);
        map
    }

    /// Bring the tree's numbers up to date, if the deck has changed since (task #314).
    fn count_for_tree(&mut self) {
        let deck = (self.details_gen, self.source.len(), !self.scanning);
        let Some(last) = self.fs_tree.as_ref().map(|t| t.counted()) else {
            return;
        };
        if last == Some(deck) {
            return;
        }
        let counts = self.folder_counts();
        // It has only grown: a few folders have more, and it's not the time to go through all of them.
        let grown = last.filter(|&(gen, items, whole)| gen == deck.0 && items < deck.1 && !whole);
        let more = grown.filter(|_| self.scanning).map(|(_, items, _)| {
            let new = (items..deck.1).filter_map(|i| self.source.path(i));
            crate::folder_tree::disk_counts(new, &self.root)
        });
        let Some(tree) = self.fs_tree.as_mut() else {
            return;
        };
        match more {
            Some(more) => tree.add_counts(deck, more.keys(), &counts),
            None => tree.set_counts(deck, (&self.root, self.recursive), &counts),
        }
    }

    /// Derive + rasterize + draw the folder tree for the current deck state, and
    /// stamp [`folder_tree_sig`](crate::AppCore::folder_tree_sig). Hover and page
    /// state reset — this is the fresh-content path; transitions re-render through
    /// [`push_folder_tree`](Self::push_folder_tree) from the cached rows instead.
    pub fn show_folder_tree(&mut self) {
        self.show_folder_tree_mode(false);
    }

    /// [`show_folder_tree`](Self::show_folder_tree) with the derivation choice:
    /// `lite` = the no-I/O flight variant (its signature is stamped `|lite`, so
    /// settling upgrades to the full `read_dir` view).
    ///
    /// Archive decks group their in-RAM entry names — no I/O, drawn right here.
    /// Disk decks (and the empty deck, which browses from the root so a photo-less
    /// folder never strands you) paint the **lite** view immediately — sibling and
    /// child folders from the cached counts map, pure in-RAM — and, for the full
    /// view, hand the `read_dir` derivation to an off-thread worker that `tick`
    /// installs when it lands. The disk I/O never runs on this thread: a
    /// spun-down drive or a dead network share must not stall the event loop.
    pub(super) fn show_folder_tree_mode(&mut self, lite: bool) {
        // Check the cheap gates before deriving rows, so a font-less host doesn't
        // pay the derivation on every retry tick. A Tab-hidden tree derives nothing
        // either — reveal forces the rebuild via the cleared signature. A disk deck on
        // the native host uses the resident Finder tree (`drive_fs_tree`), not this.
        if self.hud.is_none()
            || !self.panels.tree_visible(self.folder_tree_open)
            || self.tree_is_fs()
            || self.library_open()
        {
            return;
        }
        let sig = self.folder_sig();
        let lite_stamp = format!("{sig}|lite");

        // An archive deck: entry names carry the internal folder paths; the
        // archive file labels the root, and the up row opens the folder on disk
        // containing it. The derivation reads the **full** (unscoped) source, so
        // a deck scoped to one internal folder still shows the whole archive
        // around it — the archive analog of the disk tree anchoring above the
        // opened root; clicking a row re-scopes to its prefix (the root row =
        // back to everything).
        if let Some(item) = self.displayed_item {
            if self.source.media_path(item).is_none() {
                let full = self
                    .archive_scope
                    .as_ref()
                    .map(|s| Arc::clone(&s.full))
                    .unwrap_or_else(|| Arc::clone(&self.source));
                let container = self.source.container().unwrap_or(&self.root);
                let label = crate::folder_tree::name_of(container);
                let current = self.current_folder_rel(item);
                let names = (0..full.len()).map(|i| full.name(i));
                let mut m = crate::folder_tree::rows_from_names(names, &current, &label);
                if let Some(par) = container.parent().filter(|p| !p.as_os_str().is_empty()) {
                    let par = par.to_path_buf();
                    m.push_up(&crate::folder_tree::name_of(&par), par.clone());
                }
                self.push_folder_tree(m.rows, m.targets, 0, None);
                self.folder_tree_sig = Some(sig);
                return;
            }
        }

        // A disk deck, anchored at the opened root (never above it — the up row is
        // the one deliberate exit); an empty deck browses from the root itself.
        let disk_dir: Option<PathBuf> = match self.displayed_item {
            Some(_) => self.current_folder_abs(),
            None => {
                // Another drive isn't asked on this thread (task #322). If the folder is gone, it lists as empty.
                let there = |root: &Path| {
                    crate::readers::Place::of(root) != crate::readers::Place::Here || root.is_dir()
                };
                (!self.root.as_os_str().is_empty() && there(&self.root)).then(|| self.root.clone())
            }
        };
        let Some(dir) = disk_dir else {
            // Nothing to show (bare launch): drop any stale quad, remember why.
            if self.folder_tree_panel.is_some() {
                self.hide_folder_tree();
            }
            self.folder_tree_sig = Some(if lite { lite_stamp } else { sig });
            return;
        };
        // Paint the lite view now — unless this folder's lite view is already up
        // (the settle-upgrade path), so upgrading doesn't reset hover/page.
        if self.folder_tree_sig.as_deref() != Some(lite_stamp.as_str()) {
            let counts = self.folder_counts();
            let model = crate::folder_tree::rows_from_paths(&self.root, &dir, &counts);
            self.push_folder_tree(model.rows, model.targets, 0, None);
        }
        self.folder_tree_sig = Some(lite_stamp);
        if !lite {
            // The settled read_dir view (it adds photo-less folders) derives
            // off-thread; the `|lite` stamp doubles as its "pending" marker.
            let counts = self.recursive.then(|| self.folder_counts());
            self.tree_io = Some(crate::folder_tree::spawn_full_tree(
                self.root.clone(),
                dir,
                counts,
                sig,
            ));
        }
    }

    /// Rasterize + upload the tree from prepared rows — the shared path for fresh
    /// derivations, hover transitions, and paging (the latter two reuse the cached
    /// rows, so they never re-derive and never touch the disk).
    pub(super) fn push_folder_tree(
        &mut self,
        rows: Vec<hud::TreeRow>,
        targets: Vec<Option<crate::folder_tree::TreeTarget>>,
        page: i32,
        hovered: Option<hud::TreeHit>,
    ) {
        // Native host (task #54): don't rasterize — store the full rows/targets for the
        // SwiftUI list (which scrolls, so no HUD windowing / paging markers or hit rects)
        // and signal the shell to re-pull. Reached only on a real derivation change
        // (hover/paging are HUD-only and never fire on this path), so we always emit.
        if self.native_tree {
            self.folder_tree_panel = Some(crate::overlay::TreePanel {
                w: 0,
                h: 0,
                margin: 0,
                hits: Vec::new(),
                targets,
                rows,
                hovered: None,
                page: 0,
                built: self.now,
            });
            self.emit_panels_changed();
            return;
        }
        let px = (15.0 * self.viewport.scale_factor).max(8.0);
        let pad = (7.0 * self.viewport.scale_factor).round().max(2.0) as u32;
        let margin = self.overlay_margin();
        let full_max_h = (self.viewport.height as i32 - 2 * margin as i32).max(1);
        let render = |hud: &blaze_hud::hud::Hud, max_h: i32| {
            hud.render_tree(
                &rows,
                px,
                pad,
                hud.theme().bg,
                max_h,
                page,
                hovered,
                hud::TreeCounts::Capsule,
            )
        };
        let Some(hud) = self.hud.as_ref() else {
            return;
        };
        let Some((mut bitmap, mut w, mut h, mut hits)) = render(hud, full_max_h) else {
            return;
        };
        // The tree is top-left-anchored and a full-height one reaches the bottom strip;
        // if the info line overlaps the tree's column `[margin, margin + w]`, cap the
        // height by the line strip and re-render so a tall tree pages one row shorter
        // and leaves the line room (task #54). Only left/center/wide lines trigger this
        // — the default right line clears a normal tree column, so no re-render.
        let reserve = self.info_line_reserve_for(margin as f32, margin as f32 + w as f32);
        if reserve > 0 {
            let capped = (full_max_h - reserve as i32).max(1);
            if let Some(hud) = self.hud.as_ref() {
                if let Some(re) = render(hud, capped) {
                    (bitmap, w, h, hits) = re;
                }
            }
        }
        if let Some(a) = self.renderer.as_mut() {
            a.set_tree(Some((&bitmap, w, h)), margin);
        }
        self.folder_tree_panel = Some(crate::overlay::TreePanel {
            w,
            h,
            margin,
            hits,
            targets,
            rows,
            hovered,
            page,
            built: self.now,
        });
        self.draw();
    }

    /// Whether the **native** folder tree should be visible — the signal the mac host
    /// reads to show/hide its SwiftUI list: the tree is open, not `Tab`-hidden, and the
    /// host presents it natively.
    pub fn tree_panel_visible(&self) -> bool {
        self.native_tree
            && self.panels.tree_visible(self.folder_tree_open)
            && self.left_tab == crate::overlay::LeftTab::Folders
    }

    /// Activate a native tree row by index (a SwiftUI list click): navigate its target —
    /// open the folder, or re-scope the archive — exactly like the HUD tree's row click.
    /// Rows without a target (the current folder, a bare label) are inert.
    pub fn tree_activate(&mut self, index: usize) {
        let target = self
            .folder_tree_panel
            .as_ref()
            .and_then(|p| p.targets.get(index).cloned().flatten());
        match target {
            Some(crate::folder_tree::TreeTarget::Dir(dir)) => self.open_folder_row(dir),
            Some(crate::folder_tree::TreeTarget::Scope(prefix)) => self.rescope_archive(prefix),
            None => {}
        }
    }

    /// A Folders-pane row naming a folder on disk. In a PDF's pages, the up row names the folder
    /// the PDF came from, so it goes back the way `Alt+Up` does: onto the PDF in its folder, or
    /// to the archive deck for a PDF from an archive, whose "folder" doesn't exist on disk.
    pub fn open_folder_row(&mut self, dir: PathBuf) {
        let up = self.source.page(0).is_some()
            && self.source.container().and_then(Path::parent) == Some(dir.as_path());
        if up {
            self.open_parent_cmd();
        } else {
            self.open_dir(dir);
        }
    }

    /// The current photo's containing folder (absolute), or `None` on an archive/empty
    /// deck (`source.path` is `None` for an archive entry). Gates the Finder tree.
    pub fn current_folder_abs(&self) -> Option<PathBuf> {
        let item = self.displayed_item?;
        self.item_folder(item).map(Path::to_path_buf)
    }

    pub(super) fn item_folder(&self, item: usize) -> Option<&Path> {
        if let Some(title) = self.source.feature(item) {
            // Side by side, each disc is a folder of its own to step between.
            let own = title.disc_root().filter(|_| self.source.is_disc_library());
            return Some(own.unwrap_or(&self.root));
        }
        self.source.path(item)?.parent()
    }

    /// An archive member is a display path only. Append plain components
    /// as text so a rooted entry, `..` or a Windows drive cannot escape
    /// the container. Never send this virtual path to the disk scanner.
    pub(super) fn archive_member_path(archive: &Path, entry: &str) -> PathBuf {
        let mut path = archive.as_os_str().to_owned();
        for component in Path::new(entry).components() {
            if let std::path::Component::Normal(part) = component {
                path.push(std::path::MAIN_SEPARATOR_STR);
                path.push(part);
            }
        }
        path.into()
    }

    /// The archive step, including while viewing the pages of a member PDF.
    pub fn breadcrumb_archive(&self) -> Option<&Path> {
        if self.source.page(0).is_some() {
            return self.archive_pdf_entry().map(|(archive, _)| archive);
        }
        self.source.container()
    }

    /// Follow the displayed entry even when the Folders pane is closed.
    /// The separate folder tree retains its container row and its own scope.
    pub fn breadcrumb_path(&self) -> Option<PathBuf> {
        if !self.native_tree {
            return None;
        }
        if self.source.page(0).is_some() {
            return self.source.container().map(Path::to_path_buf);
        }
        if let Some(archive) = self.source.container() {
            let folder = crate::folder_tree::folder_of(self.source.name(self.displayed_item?));
            return Some(Self::archive_member_path(archive, folder));
        }
        self.current_folder_abs()
    }

    /// The Thumbnails path bar, root first. The archive and document
    /// are marked by their actual paths, never by a suffix guess.
    pub fn breadcrumb_crumbs(&self) -> Vec<crate::fs_tree::Crumb> {
        use crate::fs_tree::CrumbKind;
        let Some(path) = self.breadcrumb_path() else {
            return Vec::new();
        };
        let mut steps = crate::fs_tree::crumbs(&path);
        if self.source.page(0).is_some() {
            if let Some(last) = steps.last_mut() {
                last.kind = CrumbKind::Document;
            }
        }
        if let Some(archive) = self.breadcrumb_archive() {
            if let Some(step) = steps.iter_mut().find(|s| s.path == archive) {
                step.kind = CrumbKind::Archive;
                // Even a top-level archive is safe to open: no disk scan.
                step.opens = path != archive;
            }
        }
        steps
    }

    /// Reuse the open archive for internal steps. When leaving a PDF,
    /// keep it selected. A disk step can reselect the archive in its folder.
    fn open_archive_crumb(&mut self, crumb: &Path) -> bool {
        let Some(archive) = self.breadcrumb_archive() else {
            return false;
        };
        if let Ok(inner) = crumb.strip_prefix(archive) {
            let prefix = inner
                .components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(part) => Some(part.to_string_lossy()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/");
            if let Some((_, entry)) = self.archive_pdf_entry() {
                let entry = entry.to_owned();
                self.return_to_archive();
                if self
                    .archive_scope
                    .as_ref()
                    .is_some_and(|s| s.prefix != prefix)
                {
                    self.rescope_archive_on(prefix, Some(&entry));
                }
            } else {
                self.rescope_archive(prefix);
            }
        } else if archive.starts_with(crumb) {
            let door = (self.settings.show_archives && archive.parent() == Some(crumb))
                .then(|| archive.to_owned());
            self.open_dir_at(crumb.to_owned(), door);
        }
        true
    }

    pub fn open_breadcrumb(&mut self, path: PathBuf) {
        if self.tree_is_fs() {
            self.fs_tree_open(path);
            return;
        }
        // Handle the archive boundary before considering real disk folders.
        if self.open_archive_crumb(&path) {
            return;
        }
        if let Some(pdf) = self
            .source
            .container()
            .filter(|_| self.source.page(0).is_some())
        {
            if pdf.parent() == Some(&path) {
                self.open_parent_cmd();
            } else if pdf != path && pdf.starts_with(&path) {
                self.open_dir(path);
            }
        }
    }

    /// Whether the native **Finder** tree (the resident [`FsTree`]) applies right now:
    /// the host presents the tree natively and the deck is a disk deck with a current
    /// folder. Archive/empty decks fall back to the v1 `folder_tree_panel`.
    pub fn tree_is_fs(&self) -> bool {
        self.native_tree && self.current_folder_abs().is_some()
    }

    /// The Finder tree's visible rows (empty when not built). Shared, and the same ones until the tree changes.
    pub fn fs_tree_rows(&self) -> Arc<Vec<crate::fs_tree::Row>> {
        self.fs_tree.as_ref().map(|t| t.rows()).unwrap_or_default()
    }

    /// Another number with every change of [`fs_tree_rows`](Self::fs_tree_rows) and
    /// [`fs_tree_parent_name`](Self::fs_tree_parent_name). 0: there's no tree.
    pub fn fs_tree_version(&self) -> u64 {
        self.fs_tree.as_ref().map_or(0, |t| t.version())
    }

    /// The name of the Finder tree root's parent — the label for the "up to parent" row
    /// (clicking it climbs a level). `None` at the filesystem root or when not built.
    pub fn fs_tree_parent_name(&self) -> Option<String> {
        self.fs_tree.as_ref().and_then(|t| t.parent_name())
    }

    /// Build (or re-root) the resident tree for the current disk deck and mark the current
    /// folder. Kept persistent while the current folder stays under the tree root (so
    /// browsing/expansion survives photo navigation); re-rooted only when the deck opens
    /// somewhere outside it. Fresh trees root one level above the deck root (so the deck
    /// root shows among its siblings).
    fn ensure_fs_tree(&mut self) {
        let Some(current) = self.current_folder_abs() else {
            self.fs_tree = None;
            self.fs_tree_io = None;
            return;
        };
        // Rebuild when there's no tree, the current folder left its root, OR the Show Archives
        // setting no longer matches what the tree was read with (task #108) — a live toggle then
        // refreshes the rows (its already-loaded children were read under the old setting).
        let show_archives = self.settings.show_archives;
        // The photo on screen can be somewhere else altogether, when files from several folders were opened together. No
        // tree has both then, and it's about the photo.
        let in_deck = current.starts_with(&self.root);
        let rebuild = self.fs_tree.as_ref().is_none_or(|t| {
            // Rebuild when the current image folder left the tree root, when the Show Archives
            // setting no longer matches (task #108), OR when the *deck root* itself moved outside
            // the tree root (task #129). That last case is subtle: the breadcrumb can open an
            // ANCESTOR of the current deck (e.g. deck `/A/B/C`, tree rooted `/A/B`, open `/A`)
            // while the recursive scan's first/current image still sits under the old root — so
            // the current-folder check alone stays satisfied and Folders would keep a tree that
            // can't browse the newly-opened deck's siblings. `FsTree::set_current` refuses to
            // reveal an out-of-root folder, so the invariant "deck root ⊆ tree root" must hold.
            current.strip_prefix(t.root()).is_err()
                || (in_deck && self.root.strip_prefix(t.root()).is_err())
                || t.show_archives() != show_archives
        });
        if rebuild {
            let above = |path: &Path| {
                let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
                parent.map(Path::to_path_buf)
            };
            let root = above(&self.root)
                .filter(|p| current.starts_with(p))
                .or_else(|| in_deck.then(|| self.root.clone()))
                .or_else(|| above(&current))
                .unwrap_or(current);
            let mut tree = crate::fs_tree::FsTree::new(root);
            tree.set_show_archives(show_archives);
            self.fs_tree = Some(tree);
            self.fs_tree_io = Some(Default::default());
        }
    }

    /// Drive the resident tree each tick while it's shown: install finished off-thread
    /// `read_dir` results, reveal + mark the current folder, kick reads for any expanded-
    /// but-unread folder, and refresh count badges — signalling the host on change.
    pub(super) fn drive_fs_tree(&mut self) {
        self.ensure_fs_tree();
        if self.fs_tree.is_none() {
            return;
        }
        let mut changed = false;
        // 1. Install finished reads.
        let done: Vec<(PathBuf, Vec<crate::folder_tree::DiskTarget>)> = self
            .fs_tree_io
            .as_ref()
            .map(|io| io.rx.try_iter().collect())
            .unwrap_or_default();
        for (path, subdirs) in done {
            if let Some(io) = self.fs_tree_io.as_mut() {
                io.pending.remove(&path);
            }
            if let Some(t) = self.fs_tree.as_mut() {
                t.set_sorted_children(&path, subdirs);
            }
            changed = true;
        }
        // 2. Reveal + mark the current folder (only when it moved).
        if let Some(folder) = self.current_folder_abs() {
            let moved = self
                .fs_tree
                .as_ref()
                .and_then(|t| t.current().map(Path::to_path_buf))
                != Some(folder.clone());
            if moved {
                if let Some(t) = self.fs_tree.as_mut() {
                    t.set_current(folder);
                }
                changed = true;
            }
        }
        // 3. Kick an off-thread read for each expanded-but-unread visible folder. Only another tree has others.
        self.read_open_folders();
        // 4. The numbers beside them.
        let before = self.fs_tree_version();
        self.count_for_tree();
        if changed || self.fs_tree_version() != before {
            self.emit_panels_changed();
        }
    }

    fn read_open_folders(&mut self) {
        let (Some(tree), Some(io)) = (self.fs_tree.as_ref(), self.fs_tree_io.as_mut()) else {
            return;
        };
        let show_archives = self.settings.show_archives;
        read_open_folders(tree, io, &self.tree_readers, self.now, show_archives);
    }

    /// When to look for folders that are being read, while somebody sees the tree: with the next frame, and less often
    /// when it takes long. **A hidden tree asks for nothing** (task #310). What comes meanwhile waits in the channel,
    /// one answer for each folder asked for, and is taken in when the tree is shown again.
    pub(super) fn fs_tree_wake(&self) -> Option<Instant> {
        const SOON: Duration = Duration::from_millis(250);
        const LATER: Duration = Duration::from_millis(100);
        let io = self.fs_tree_io.as_ref();
        let reads =
            |io: &&crate::app_core::FsTreeIo| !io.pending.is_empty() || !io.waiting.is_empty();
        let io = io.filter(reads).filter(|_| self.tree_panel_visible())?;
        let new = io.asked.is_some_and(|at| self.now < at + SOON);
        Some(self.now + if new { self.frame_interval } else { LATER })
    }

    /// Toggle a folder's expansion (the chevron) — browsing only, never loads photos.
    pub fn fs_tree_toggle(&mut self, path: &Path) {
        if let Some(t) = self.fs_tree.as_mut() {
            t.toggle(path);
            self.emit_panels_changed();
        }
    }

    /// Open a row from the tree (a name click): a folder re-roots the deck; an **archive** row
    /// (task #108) opens the archive as its own deck (the door / File-open path). The row's
    /// kind is taken from the resident tree — never re-classified from the extension, so a real
    /// folder that happens to be named `foo.zip` still opens as a folder.
    pub fn fs_tree_open(&mut self, path: PathBuf) {
        let is_archive = self
            .fs_tree
            .as_ref()
            .is_some_and(|t| t.is_archive_row(&path));
        if is_archive {
            self.open_disk_target(crate::folder_tree::DiskTarget::Archive(path));
        } else {
            self.open_dir(path);
        }
    }

    /// The up-affordance: re-root the tree one level higher (kicks its read next tick).
    pub fn fs_tree_extend_up(&mut self) {
        if self.fs_tree.as_mut().is_some_and(|t| t.extend_root_up()) {
            self.emit_panels_changed();
        }
    }

    /// Hide the folder tree (clears its quad + interactive state). The open/closed
    /// *state* stays with the caller — [`toggle_folder_tree`](Self::toggle_folder_tree)
    /// flips it.
    pub fn hide_folder_tree(&mut self) {
        if let Some(a) = self.renderer.as_mut() {
            a.set_tree(None, 0);
        }
        self.folder_tree_sig = None;
        self.folder_tree_panel = None;
        self.draw();
    }

    /// The interactive tree hit under a physical-px cursor point: a clickable folder
    /// row (one with a target) or a paging marker. The panel sits `margin` px in
    /// from the top-left, so screen rects derive from the live geometry — resize-
    /// and DPI-proof, like the other interactive overlays.
    pub fn folder_tree_hit(&self, x: f32, y: f32) -> Option<hud::TreeHit> {
        if !self.folder_tree_open {
            return None;
        }
        let p = self.folder_tree_panel.as_ref()?;
        let (x0, y0) = (p.margin as f32, p.margin as f32);
        for (hit, r) in &p.hits {
            let rect = [
                x0 + r[0] as f32,
                y0 + r[1] as f32,
                x0 + (r[0] + r[2]) as f32,
                y0 + (r[1] + r[3]) as f32,
            ];
            if point_in_rect(rect, x, y) {
                return match hit {
                    hud::TreeHit::Row(i) => p.targets.get(*i)?.is_some().then_some(*hit),
                    _ => Some(*hit),
                };
            }
        }
        None
    }

    /// Track the pointer over the tree: on a hover **transition** (enter/leave/move
    /// between hits), re-render the panel from its cached rows so the hovered row's
    /// band lights up — the chip-hover pattern; nothing runs per-move or per-frame.
    pub fn update_tree_hover(&mut self) {
        let hovered = self
            .last_cursor
            .and_then(|[x, y]| self.folder_tree_hit(x, y));
        let Some(panel) = self.folder_tree_panel.as_ref() else {
            return;
        };
        if panel.hovered == hovered {
            return;
        }
        let Some(panel) = self.folder_tree_panel.take() else {
            return;
        };
        self.push_folder_tree(panel.rows, panel.targets, panel.page, hovered);
    }

    /// A left-press over the folder tree: a "… n more" marker pages the window; a
    /// folder row opens that folder — full Open Folder semantics, the same plan the
    /// picker/drop path builds. Returns whether the press was consumed (the shells'
    /// click ladders fall through to drag-to-pan otherwise).
    pub fn folder_tree_click(&mut self) -> bool {
        let Some(hit) = self
            .last_cursor
            .and_then(|[x, y]| self.folder_tree_hit(x, y))
        else {
            return false;
        };
        match hit {
            hud::TreeHit::PageUp | hud::TreeHit::PageDown => {
                let delta = if hit == hud::TreeHit::PageUp { -1 } else { 1 };
                let Some(panel) = self.folder_tree_panel.take() else {
                    return true;
                };
                // Render the new page without hover; the immediate re-check lights
                // whatever now sits under the still cursor.
                self.push_folder_tree(panel.rows, panel.targets, panel.page + delta, None);
                self.update_tree_hover();
                true
            }
            hud::TreeHit::Row(i) => {
                let target = self
                    .folder_tree_panel
                    .as_ref()
                    .and_then(|p| p.targets.get(i).cloned().flatten());
                match target {
                    Some(crate::folder_tree::TreeTarget::Dir(dir)) => self.open_folder_row(dir),
                    Some(crate::folder_tree::TreeTarget::Scope(prefix)) => {
                        self.rescope_archive(prefix)
                    }
                    None => {}
                }
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;
    use crate::contract::CoreEvent;

    /// All archive readers expose the same container + forward-slashed
    /// entry interface. Crumbs must never try to read those paths on disk.
    #[test]
    fn archive_path_bar_tracks_entries_and_scopes_in_memory() {
        use crate::fs_tree::CrumbKind::{Archive, Folder};
        struct Entries(PathBuf);
        impl ItemSource for Entries {
            fn container(&self) -> Option<&Path> {
                Some(&self.0)
            }
            fn len(&self) -> usize {
                4
            }
            fn name(&self, i: usize) -> &str {
                [
                    "cover.jpg",
                    "photos/day/a.jpg",
                    "photos/c.jpg",
                    "../outside/x.jpg",
                ]
                .get(i)
                .copied()
                .unwrap_or("")
            }
            fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
                Err(std::io::ErrorKind::NotFound.into())
            }
        }
        for ext in [
            "zip", "cbz", "7z", "rar", "tar", "tar.gz", "tar.bz2", "tar.xz", "tar.zst",
        ] {
            let mut core = test_core();
            core.native_tree = true;
            core.settings.show_archives = true;
            let parent = std::env::temp_dir().join("Trip");
            let archive = parent.join(format!("Summer.{ext}"));
            let full: Arc<dyn ItemSource> = Arc::new(Entries(archive.clone()));
            core.apply_archive(crate::scan::archive_resolved(&archive, Arc::clone(&full)));
            core.displayed_item = Some(0);
            assert!(!core.tree_is_fs());
            let bar = core.breadcrumb_crumbs();
            let last = bar.last().expect("archive root in path bar");
            assert_eq!(
                (&last.path, last.kind, last.opens),
                (&archive, Archive, false)
            );
            core.displayed_item = Some(1);
            let bar = core.breadcrumb_crumbs();
            let steps = &bar[bar.len() - 3..];
            assert_eq!(steps[0].kind, Archive);
            assert!(steps[0].opens && steps[1].opens && !steps[2].opens);
            assert_eq!(steps[1].kind, Folder);
            assert_eq!(steps[1].path, archive.join("photos"));
            assert_eq!(steps[2].path, archive.join("photos/day"));
            assert_eq!(steps[2].kind, Folder);
            core.displayed_item = Some(3);
            assert_eq!(core.breadcrumb_path(), Some(archive.join("outside")));
            core.displayed_item = Some(1);
            core.open_breadcrumb(steps[1].path.clone());
            assert_eq!(core.archive_scope.as_ref().unwrap().prefix, "photos");
            assert_eq!(core.source.len(), 2);
            core.displayed_item = Some(0);
            assert_eq!(core.breadcrumb_path(), Some(archive.join("photos/day")));
            core.open_breadcrumb(archive.clone());
            assert!(Arc::ptr_eq(&core.source, &full));
            core.displayed_item = Some(0);
            core.effects.clear();
            core.open_breadcrumb(parent.clone());
            assert!(core.effects.iter().any(|e|matches!(e,contract::CoreEffect::BeginDirScan{cursor:blaze_core::open::Cursor::At(p),..} if p==&archive)));
        }
    }

    #[test]
    fn native_tree_visibility_and_safe_activate() {
        let mut core = test_core();
        assert!(!core.tree_panel_visible(), "off by default");
        core.native_tree = true;
        assert!(!core.tree_panel_visible(), "closed → not visible");
        core.folder_tree_open = true;
        assert!(core.tree_panel_visible(), "open + native → visible");
        core.panels.hidden = true;
        assert!(!core.tree_panel_visible(), "Tab-hidden → not visible");
        core.panels.hidden = false;
        // A tick signals the host on the visibility transition (no hud needed for the diff).
        core.effects.clear();
        core.handle(CoreEvent::Tick(std::time::Instant::now()));
        assert!(
            core.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::PanelsChanged)),
            "the tree's visibility change signals the host"
        );
        // Activate with nothing derived is a safe no-op (no target).
        core.tree_activate(0);
        // Winit (native_tree off) is never native-visible.
        core.native_tree = false;
        assert!(!core.tree_panel_visible());
    }

    /// A core with a photo in `/A/B`, Folders open, and one read of `/A` on its way that this answers when it's told to.
    fn reading() -> (AppCore, impl Fn(&str, &[&str])) {
        let mut core = test_core();
        core.native_tree = true;
        core.native_thumbs = true;
        core.folder_tree_open = true;
        core.source = Arc::new(FsSource::new(vec![PathBuf::from("/A/B/one.jpg")]));
        core.playlist = Playlist::new(1, 0).with_cursor(0);
        (core.displayed_item, core.root) = (Some(0), PathBuf::from("/A/B"));
        // No thread looks at the disk: everything that would be read counts as asked for.
        core.ensure_fs_tree();
        let io = core.fs_tree_io.as_mut().unwrap();
        io.pending = ["/A", "/A/B"].map(PathBuf::from).into();
        io.asked = Some(core.now);
        let tx = io.tx.clone();
        let answer = move |path: &str, folders: &[&str]| {
            let folders = folders.iter().map(|f| Path::new(path).join(f));
            let folders = folders.map(crate::folder_tree::DiskTarget::Directory);
            let _ = tx.send((path.into(), folders.collect()));
        };
        (core, answer)
    }

    /// Tick for a second at 120 Hz, and count how often the core wants to be back for the very next frame.
    fn frames(core: &mut AppCore) -> usize {
        let mut soon = 0;
        for _ in 0..120 {
            core.effects.clear();
            core.now += core.frame_interval;
            core.tick();
            let next = core.now + core.frame_interval;
            let wants = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::SetWake(Some(at)) if *at <= next);
            soon += usize::from(core.effects.iter().any(wants) || core.work_pending());
        }
        soon
    }

    fn names(core: &AppCore) -> Vec<String> {
        let rows = core.fs_tree_rows();
        rows.iter()
            .map(|r| format!("{}{}", r.name, if r.loading { "…" } else { "" }))
            .collect()
    }

    type Command = fn(&mut AppCore);
    const WAYS_TO_HIDE: [(&str, Command, Command); 3] = [
        ("Tab", AppCore::toggle_panels, AppCore::toggle_panels),
        (
            "close",
            AppCore::toggle_folder_tree,
            AppCore::toggle_folder_tree,
        ),
        (
            "Thumbnails",
            AppCore::toggle_thumbnails,
            AppCore::toggle_folder_tree,
        ),
    ];

    /// Rafael's finding (task #310): an answer that came for a hidden tree was never taken in, and the app never slept
    /// again.
    #[test]
    fn a_hidden_tree_lets_the_app_sleep() {
        for (how, hide, show) in WAYS_TO_HIDE {
            for answered in [true, false] {
                let (mut core, answer) = reading();
                hide(&mut core);
                assert!(!core.tree_panel_visible(), "{how}");
                // The strip has its own work at first, on a thread that this clock doesn't move.
                let end = std::time::Instant::now() + Duration::from_secs(5);
                while frames(&mut core) > 0 && std::time::Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(1));
                }
                if answered {
                    answer("/A", &["B", "C"]);
                    answer("/A/B", &[]);
                }
                assert_eq!(frames(&mut core), 0, "{how}, answered: {answered}");
                assert_eq!(core.fs_tree_wake(), None, "{how}: nor later on");
                assert!(!core.work_pending());
                // Shown again, what has come is there, once.
                show(&mut core);
                assert!(core.tree_panel_visible(), "{how}");
                core.tick();
                let there: &[_] = match answered {
                    true => &["A", "B", "C"],
                    false => &["A…"],
                };
                assert_eq!(names(&core), there, "{how}");
            }
        }
    }

    /// Somebody looks at a tree that's being read: it's there at once, without touching anything. But a share that never
    /// answers doesn't keep the computer busy.
    #[test]
    fn a_tree_on_screen_waits_for_its_folders() {
        let (mut core, answer) = reading();
        core.tick();
        assert_eq!(names(&core), ["A…"]);
        core.effects.clear();
        core.now += core.frame_interval;
        core.tick();
        let wake = |core: &AppCore| {
            let wakes = core.effects.iter().filter_map(|e| match e {
                contract::CoreEffect::SetWake(at) => *at,
                _ => None,
            });
            wakes.max().map(|at| at - core.now)
        };
        assert!(wake(&core).unwrap() <= core.frame_interval, "at once");
        // It takes long, and is looked at less often.
        frames(&mut core);
        assert_eq!(frames(&mut core), 0);
        let pause = wake(&core).expect("it's still looked at");
        assert!(pause <= Duration::from_millis(100), "{pause:?}");
        answer("/A", &["B"]);
        core.effects.clear();
        core.now += pause;
        core.tick();
        assert_eq!(names(&core), ["A", "B…"]);
        let told = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        assert!(core.effects.iter().any(told));
        answer("/A/B", &[]);
        core.now += pause;
        core.tick();
        assert_eq!(names(&core), ["A", "B"]);
        // Something else can still wait for a worker, such as the look at the photo's own file, and under load that takes a moment (Ember, on x64).
        let end = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            core.effects.clear();
            core.now += pause;
            core.tick();
            if wake(&core).is_none() {
                break;
            }
            assert!(std::time::Instant::now() < end, "nothing to wait for");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// While the tree is hidden another folder is opened. An answer for the old tree doesn't get into the new one, and
    /// neither does it keep anything awake.
    #[test]
    fn an_old_trees_answer_goes_nowhere() {
        let (mut core, answer) = reading();
        core.toggle_panels();
        core.source = Arc::new(FsSource::new(vec![PathBuf::from("/X/Y/two.jpg")]));
        core.root = PathBuf::from("/X/Y");
        answer("/A", &["B", "C"]);
        assert_eq!(frames(&mut core), 0);
        core.toggle_panels();
        core.ensure_fs_tree();
        let io = core.fs_tree_io.as_mut().unwrap();
        assert!(io.pending.is_empty(), "the old reads aren't waited for");
        io.pending = ["/X", "/X/Y"].map(PathBuf::from).into();
        answer("/A", &["B", "C"]);
        core.tick();
        assert_eq!(names(&core), ["X…"]);
    }

    /// Rafael's second finding (task #311): with 50,000 folders in sight each tick took 3.5 ms, for nothing.
    #[test]
    fn a_tick_without_a_change_makes_no_rows() {
        let (mut core, answer) = reading();
        answer("/A", &["B", "C"]);
        answer("/A/B", &[]);
        frames(&mut core);
        let made = |core: &AppCore| core.fs_tree.as_ref().unwrap().rows_are_made();
        assert!(!made(&core), "nobody has looked");
        let version = core.fs_tree_version();
        let rows = core.fs_tree_rows();
        core.effects.clear();
        for _ in 0..50 {
            core.now += core.frame_interval;
            core.tick();
        }
        assert_eq!(core.fs_tree_version(), version);
        assert!(Arc::ptr_eq(&rows, &core.fs_tree_rows()));
        let told = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        assert!(!core.effects.iter().any(told));
        // Another one is another version, and it's read by itself.
        core.fs_tree_toggle(Path::new("/A/C"));
        assert_ne!(core.fs_tree_version(), version);
        core.tick();
        let pending = &core.fs_tree_io.as_ref().unwrap().pending;
        assert!(pending.contains(Path::new("/A/C")), "{pending:?}");
    }

    /// There was a thread for every open folder (task #313). On a dead share that was as many stuck threads.
    #[test]
    fn only_a_few_folders_are_read_at_once() {
        use crate::readers::{Place, Readers};
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap().join("top");
        for name in ["a", "b", "c", "d/deep"] {
            std::fs::create_dir_all(root.join(name).join("in")).unwrap();
        }
        let mut core = test_core();
        core.native_tree = true;
        core.folder_tree_open = true;
        core.source = Arc::new(FsSource::new(vec![root.join("d/deep/one.jpg")]));
        core.playlist = Playlist::new(1, 0).with_cursor(0);
        (core.displayed_item, core.root) = (Some(0), root.join("d"));
        core.tick();
        let until = |core: &mut AppCore, so: &dyn Fn(&AppCore) -> bool| {
            let end = std::time::Instant::now() + Duration::from_secs(5);
            while !so(core) && std::time::Instant::now() < end {
                core.now = core.now.max(std::time::Instant::now());
                core.tick();
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(so(core), "{:?}", names(core));
        };
        until(&mut core, &|c| c.fs_tree_wake().is_none());
        let shown = ["a", "b", "c", "d", "deep", "in"];
        assert_eq!(
            names(&core)[1..],
            shown,
            "the way to the photo, read by itself"
        );
        // The threads that an earlier tree left behind in a share that doesn't answer. They still count.
        let place = Place::of(&root);
        let (gate, wait) = std::sync::mpsc::channel::<()>();
        let wait = Arc::new(std::sync::Mutex::new(wait));
        for _ in 0..Readers::IN_ONE_PLACE {
            let wait = Arc::clone(&wait);
            assert!(core.tree_readers.run_now(place.clone(), move || {
                let _ = wait.lock().unwrap().recv();
            }));
        }
        for name in ["a", "b", "c"] {
            core.fs_tree_toggle(&root.join(name));
        }
        core.fs_tree_extend_up(); // and one more above them
        core.tick();
        let io = core.fs_tree_io.as_ref().unwrap();
        assert!(io.pending.is_empty() && !io.waiting.is_empty());
        assert_eq!(core.tree_readers.threads(), Readers::IN_ONE_PLACE);
        // It's looked at again every now and then, not in every frame, and not at all while it's hidden.
        core.now += Duration::from_secs(1);
        core.tick();
        assert!(!core.work_pending());
        let next = core.fs_tree_wake().unwrap() - core.now;
        assert!(next >= Duration::from_millis(100), "{next:?}");
        core.toggle_panels();
        assert_eq!(core.fs_tree_wake(), None);
        core.toggle_panels();
        // They're back, and everybody gets their turn.
        drop(gate);
        until(&mut core, &|c| c.fs_tree_wake().is_none());
        let all = names(&core);
        assert!(!all.iter().any(|n| n.ends_with('…')), "{all:?}");
        assert_eq!(all.iter().filter(|n| *n == "in").count(), 4, "{all:?}");
    }

    /// What somebody opened with a chevron stays open, whether its folders come before or after it's hidden.
    #[test]
    fn whats_open_stays_open_while_its_hidden() {
        for (how, hide, show) in WAYS_TO_HIDE {
            let (mut core, answer) = reading();
            answer("/A", &["B", "C"]);
            answer("/A/B", &[]);
            core.tick();
            core.fs_tree_io.as_mut().unwrap().pending = [PathBuf::from("/A/C")].into();
            core.fs_tree_toggle(Path::new("/A/C"));
            hide(&mut core);
            answer("/A/C", &["D"]);
            frames(&mut core);
            show(&mut core);
            core.tick();
            assert_eq!(names(&core), ["A", "B", "C", "D"], "{how}");
        }
    }

    /// Codex's finding: whoever trips over a folder never answered, and it said that it was loading until Blaze was closed.
    #[test]
    fn a_folder_that_somebody_trips_over_is_an_empty_one() {
        let (tx, rx) = std::sync::mpsc::channel();
        let tripped = std::thread::spawn(move || {
            let _answer = FolderAnswer::to(tx, "/A/B".into());
            panic!("a name that nobody expected");
        });
        assert!(tripped.join().is_err());
        assert_eq!(rx.recv().unwrap(), (PathBuf::from("/A/B"), vec![]));
        // One that isn't begun hasn't been read, and is asked for again.
        let (mut core, _) = reading();
        let place = crate::readers::Place::of(Path::new("/A"));
        let (gate, wait) = std::sync::mpsc::channel::<()>();
        let wait = Arc::new(std::sync::Mutex::new(wait));
        for _ in 0..crate::readers::Readers::IN_ONE_PLACE {
            let wait = Arc::clone(&wait);
            assert!(core.tree_readers.run_now(place.clone(), move || {
                let _ = wait.lock().unwrap().recv();
            }));
        }
        core.fs_tree_io = Some(Default::default());
        core.tick();
        let io = core.fs_tree_io.as_ref().unwrap();
        assert!(io.rx.try_recv().is_err() && !io.waiting.is_empty());
        drop(gate);
    }

    /// Codex's finding: photos from two folders that have nothing in common were opened together. The tree was made anew
    /// on every tick, for a folder that it never got to.
    #[test]
    fn photos_from_folders_that_have_nothing_in_common() {
        let files = ["/A/x/1.jpg", "/B/y/2.jpg", "/A/x/deep/3.jpg", "/4.jpg"];
        let (mut core, _) = reading();
        core.source = Arc::new(FsSource::new(files.map(PathBuf::from).to_vec()));
        core.playlist = Playlist::new(files.len(), 0);
        core.root = "/A/x".into();
        let roots = ["/A", "/B", "/A", "/"];
        for (item, root) in roots.into_iter().enumerate() {
            core.displayed_item = Some(item);
            core.ensure_fs_tree();
            let tree = core.fs_tree.as_ref().unwrap();
            assert_eq!(tree.root(), Path::new(root), "{item}");
            let version = tree.version();
            core.ensure_fs_tree();
            assert_eq!(core.fs_tree_version(), version, "{item}: and it stays");
        }
    }

    /// Rafael's finding (task #314): the numbers beside the folders were counted anew only when another folder came up or
    /// one had been read. A folder that was still being searched kept the first number.
    #[test]
    fn the_numbers_keep_up_with_the_deck() {
        let photos = |names: &[&str]| -> Arc<dyn ItemSource> {
            let paths = names.iter().map(|n| Path::new("/A/B").join(n));
            Arc::new(FsSource::new(paths.collect()))
        };
        let badges = |core: &AppCore| -> Vec<(String, Option<u64>)> {
            let rows = core.fs_tree_rows();
            rows.iter().map(|r| (r.name.to_string(), r.count)).collect()
        };
        let is = |all: &[(&str, Option<u64>)]| -> Vec<(String, Option<u64>)> {
            all.iter().map(|(n, c)| (n.to_string(), *c)).collect()
        };
        let told = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        let (mut core, answer) = reading();
        core.recursive = true;
        answer("/A", &["B"]);
        answer("/A/B", &["C", "D"]);
        core.fs_tree_io.as_mut().unwrap().pending =
            ["/A", "/A/B", "/A/B/C", "/A/B/D"].map(PathBuf::from).into();
        core.tick();
        core.tick();
        let start = is(&[("A", None), ("B", Some(1)), ("C", None), ("D", None)]);
        assert_eq!(badges(&core), start);
        // The search finds more, some of it further down. Nobody goes anywhere meanwhile.
        core.scanning = true;
        core.effects.clear();
        core.extend_playlist(photos(&["one.jpg", "two.jpg"]));
        core.tick();
        assert_eq!(badges(&core)[1].1, Some(2));
        assert!(core.effects.iter().any(told), "and it's drawn");
        // A photo is turned and saved meanwhile. The deck is the same one, and nothing is counted anew.
        let counted = core.fs_tree.as_ref().unwrap().counted();
        core.invalidate_content();
        core.tick();
        assert_eq!(core.fs_tree.as_ref().unwrap().counted(), counted);
        core.extend_playlist(photos(&["one.jpg", "two.jpg", "C/x.jpg", "C/y.jpg"]));
        core.tick();
        core.scanning = false;
        core.tick();
        let found = is(&[("A", None), ("B", Some(4)), ("C", Some(2)), ("D", None)]);
        assert_eq!(badges(&core), found);
        // Nothing new: no work, and nothing to draw.
        let (version, rows) = (core.fs_tree_version(), core.fs_tree_rows());
        core.effects.clear();
        for _ in 0..50 {
            core.now += core.frame_interval;
            core.tick();
        }
        assert_eq!(core.fs_tree_version(), version);
        assert!(Arc::ptr_eq(&rows, &core.fs_tree_rows()) && !core.effects.iter().any(told));
        // As many as before, but one of them somewhere else.
        let replace = |core: &mut AppCore, names: &[&str]| {
            core.rebuild_playlist(photos(names), "/A/B".into(), None, true, 0);
            core.fs_tree_io.as_mut().unwrap().pending =
                ["/A", "/A/B", "/A/B/C", "/A/B/D"].map(PathBuf::from).into();
            core.displayed_item = Some(0);
            core.tick();
        };
        replace(&mut core, &["one.jpg", "two.jpg", "C/x.jpg", "D/y.jpg"]);
        let moved = is(&[("A", None), ("B", Some(4)), ("C", Some(1)), ("D", Some(1))]);
        assert_eq!(badges(&core), moved);
        // And folders that have none left say so.
        replace(&mut core, &["one.jpg"]);
        assert_eq!(badges(&core), start);
    }

    /// Regression (task #129): opening an ancestor ABOVE the resident tree root must re-root the
    /// tree even when the current image still sits under the old root — otherwise Folders shows a
    /// tree that can't browse the newly-opened deck. The breadcrumb path bar makes this reachable.
    #[test]
    fn opening_an_ancestor_above_the_tree_root_rebuilds_the_tree() {
        let mut core = test_core();
        core.native_tree = true;
        // Deck at `/A/B/C`, current image `/A/B/C/one.jpg`.
        core.source = Arc::new(FsSource::new(vec![PathBuf::from("/A/B/C/one.jpg")]));
        core.playlist = Playlist::new(1, 0).with_cursor(0);
        core.displayed_item = Some(0);
        core.root = PathBuf::from("/A/B/C");

        core.ensure_fs_tree();
        let tree_root = core.fs_tree.as_ref().unwrap().root().to_path_buf();
        // A fresh tree roots one level above the deck root so the deck shows among its siblings.
        assert_eq!(tree_root, PathBuf::from("/A/B"));
        assert!(
            core.root.starts_with(&tree_root),
            "deck root under tree root"
        );

        // The breadcrumb opens ancestor `/A`: the recursive scan makes `/A` the deck root, but
        // the first/current image is still under the old tree root `/A/B`. The current-folder-only
        // check would keep the stale tree; the deck-root check forces a rebuild.
        core.root = PathBuf::from("/A");
        core.ensure_fs_tree();
        let tree_root = core.fs_tree.as_ref().unwrap().root().to_path_buf();
        assert!(
            core.root.starts_with(&tree_root),
            "tree re-rooted so the new deck root {:?} is browsable under {:?}",
            core.root,
            tree_root
        );
    }

    /// Regression (task #129): the breadcrumb path bar must track the displayed photo's folder
    /// even with only the Thumbnails tab open (Folders hidden) — including the async cache-miss
    /// path where `displayed_item` moves with no `advance`/`drive_fs_tree` marker. The per-tick
    /// snapshot diff re-signals the host on a folder change.
    #[test]
    fn the_breadcrumb_re_signals_on_a_folder_change_with_only_thumbnails_open() {
        let mut core = test_core();
        core.native_tree = true;
        // Two photos in DIFFERENT folders.
        core.source = Arc::new(FsSource::new(vec![
            PathBuf::from("/A/one.jpg"),
            PathBuf::from("/B/two.jpg"),
        ]));
        core.playlist = Playlist::new(2, 0).with_cursor(0);
        core.displayed_item = Some(0);
        core.root = PathBuf::from("/A");
        // The Thumbnails tab is open; Folders is NOT the visible tab, so `drive_fs_tree` is idle.
        core.folder_tree_open = true;
        core.left_tab = crate::overlay::LeftTab::Thumbnails;
        assert!(core.thumbs_visible());
        assert!(!core.tree_panel_visible(), "Folders is not the visible tab");

        // First tick establishes the snapshot at folder `/A`.
        core.handle(CoreEvent::Tick(std::time::Instant::now()));
        assert_eq!(core.last_breadcrumb_snap, Some(PathBuf::from("/A")));

        // Move the displayed item to a photo in `/B` WITHOUT any nav marker — the async
        // present path. The tick's snapshot diff must catch the folder cross and re-signal.
        core.displayed_item = Some(1);
        core.effects.clear();
        core.handle(CoreEvent::Tick(std::time::Instant::now()));
        assert_eq!(core.last_breadcrumb_snap, Some(PathBuf::from("/B")));
        assert!(
            core.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::PanelsChanged)),
            "a folder change re-signals the host even with only Thumbnails open"
        );

        // Closing the strip forgets the snapshot so re-showing re-signals a fresh pull.
        core.folder_tree_open = false;
        core.handle(CoreEvent::Tick(std::time::Instant::now()));
        assert_eq!(core.last_breadcrumb_snap, None);
    }

    /// The Windows path bar's steps (task #185) follow the displayed photo's folder: every
    /// step a folder, the current one inert, and nothing on a deck with no folder.
    #[test]
    fn the_path_bar_steps_run_to_the_displayed_photos_folder() {
        let mut core = test_core();
        core.native_tree = true;
        core.source = Arc::new(FsSource::new(vec![PathBuf::from("/A/B/C/one.jpg")]));
        core.playlist = Playlist::new(1, 0).with_cursor(0);
        core.displayed_item = Some(0);
        let steps = core.breadcrumb_crumbs();
        let names: Vec<&str> = steps.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["/", "A", "B", "C"]);
        assert_eq!(steps[2].path, PathBuf::from("/A/B"));
        let opens: Vec<bool> = steps.iter().map(|s| s.opens).collect();
        assert_eq!(opens, [false, false, true, false]);
        assert!(steps
            .iter()
            .all(|s| s.kind == crate::fs_tree::CrumbKind::Folder));
        core.displayed_item = None;
        assert!(core.breadcrumb_crumbs().is_empty());
    }
}
