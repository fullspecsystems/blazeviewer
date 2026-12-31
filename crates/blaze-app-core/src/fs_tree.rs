//! A **resident, lazily-populated folder tree** for the Finder-style folder browser
//! (task #54, owner design 2026-07-05) — the successor to the auto-derived path view in
//! [`folder_tree`](crate::folder_tree).
//!
//! ## Why this exists
//! The old tree re-derived the whole path from the current photo's folder every time the
//! folder changed, folded deep ancestors into a dead "…" row, and coupled *browsing* to
//! *loading photos* (a click re-rooted the deck). This model fixes all three:
//!
//! - **Browsing ≠ loading.** Expanding/collapsing a folder (the chevron) reads its
//!   subfolders and shows them — it never touches the photo deck. Opening a folder (a
//!   name click) is a separate command the shell routes to `open_dir`. So you can walk
//!   through photo-less folders to *find* the one you want.
//! - **Persistent + incremental.** The tree is kept resident and updated as the user
//!   navigates — a folder read once stays read; changing the current photo only re-marks
//!   the current row (and reveals its path), it doesn't re-walk the disk.
//! - **No jail.** The root can be extended upward ([`extend_root_up`](FsTree::extend_root_up))
//!   and any branch expanded, so navigation isn't boxed into the opened subtree.
//!
//! ## Purity / I-O split
//! This type is **pure state** — it never touches the filesystem itself. The shell does
//! the `read_dir` (off the event loop, so a slow share can't freeze a chevron) and hands
//! the result back via [`set_children`](FsTree::set_children); the model tracks expansion,
//! the current marker, and per-folder counts, and flattens to display [`Row`]s. That keeps
//! it unit-testable with no disk, and RAM-only (privacy #2 — folder paths + counts live in
//! memory like `meta_cache`, dropped on exit, never serialized).
//!
//! ## An unchanged tree costs nothing (task #311)
//! Whoever changes the tree calls [`changed`](FsTree::changed). That gives it another
//! [`version`](FsTree::version), and lets go of the rows. They're made once, when somebody looks, and shared from then on.
//! So the core and both hosts compare a number instead of thousands of rows. While a folder is being searched its number
//! goes up several times a second. That's put into the rows that are there already ([`set_count`](FsTree::set_count)).

use crate::folder_tree::DiskTarget;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

/// Per-folder resident state. Absent from the map ⇒ never touched (an unread, collapsed
/// leaf); `Node::default()` models that.
#[derive(Default, Clone)]
struct Node {
    /// The folder's navigable children — subfolders and (task #108, when Show Archives is on)
    /// archive files — sorted for display, `None` until `read_dir` lands. A `Directory` child
    /// gets its own `Node` and can expand; an `Archive` child is a leaf (never expanded, no
    /// chevron, no children read).
    children: Option<Vec<DiskTarget>>,
    /// Whether it's expanded right now (independent of whether children are loaded yet).
    expanded: bool,
    /// The user **pinned** it open via the chevron (vs. it being auto-revealed to show the
    /// current folder). Auto-reveal collapses branches it opened once you leave them, but
    /// never a pinned one — so a folder you deliberately opened stays open as you navigate.
    user_expanded: bool,
    /// A photo count for the badge (may be stale; refreshed lazily by the shell).
    count: Option<u64>,
}

/// One flattened, visible tree row (depth-first over the expanded structure).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Row {
    pub path: Arc<Path>,
    pub name: Arc<str>,
    /// Indent level (0 = the tree root).
    pub depth: u32,
    /// Expanded right now (its children, if any, follow).
    pub expanded: bool,
    /// Expanded but its children haven't been read yet (show a spinner).
    pub loading: bool,
    /// Worth a disclosure chevron: known to have subfolders, or unread (optimistic —
    /// expanding an empty folder then clears it). Always `false` for an archive leaf.
    pub has_children: bool,
    /// The current photo's folder ("you are here"). Never an archive.
    pub is_current: bool,
    pub count: Option<u64>,
    /// This row is an **archive** file, not a folder (task #108): draw a zipper icon, and a
    /// click opens the archive as its own deck (not a re-root). A leaf — never expandable.
    pub is_archive: bool,
}

/// The resident folder tree: a `root` path, the per-folder [`Node`] map, and the current
/// photo's folder. Pure — all `read_dir` results arrive via [`set_children`](Self::set_children).
pub struct FsTree {
    root: PathBuf,
    nodes: HashMap<PathBuf, Node>,
    current: Option<PathBuf>,
    /// Whether this tree's reads include archive files (task #108). The shell rebuilds the tree
    /// when the Show Archives setting no longer matches this, so a live toggle refreshes rows.
    show_archives: bool,
    version: u64,
    shape: u64,
    rows: OnceLock<Made>,
    counted: Option<Counted>,
    /// Folders whose decks had everything below them, too. One in there without a count had no photos.
    searched: HashSet<PathBuf>,
}

/// The rows, and which one is whose, for whoever wants to change one.
struct Made {
    rows: Arc<Vec<Row>>,
    places: OnceLock<HashMap<Arc<Path>, usize>>,
}

/// Where the counts are from.
struct Counted {
    /// See [`FsTree::counted`].
    deck: (u64, usize, bool),
    /// The count of the folder it was opened on, before that.
    before: Option<u64>,
}

/// No two trees ever have the same version, so a new one is never taken for the last.
fn next_version() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// The display name of a folder path: its file name, or the whole path for a root like `/`.
pub fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// What a step of the Thumbnails path bar names (task #185): a folder, the archive a PDF was
/// opened from, or the document whose pages are showing (always the last step).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrumbKind {
    Folder,
    Archive,
    Document,
}

/// One step of the Thumbnails path bar: its name, the path a click opens, and whether one click
/// may open it ([`crumb_opens`]; never the last step, which is where you are).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub name: String,
    pub path: PathBuf,
    pub kind: CrumbKind,
    pub opens: bool,
}

/// The most steps a path bar keeps: the root and the nearest folders. A path deeper than this
/// (an archive's entries can nest without limit) loses the ones between from the overflow list;
/// building them all would cost the event loop the square of the depth.
pub const MAX_CRUMBS: usize = 64;

/// The ancestry of `path` for the path bar, root first and `path` last, every step a
/// [`CrumbKind::Folder`]. **Lexical**: each step's path is a slice of `path` itself
/// ([`Path::ancestors`]), never re-joined or re-parsed, so it compares equal to the deck's own
/// paths and their parents (the core's `strip_prefix`/`starts_with` containment, and
/// `open_breadcrumb`'s `parent() ==`), whatever spelling, prefix or `..` the path carries. A `..`
/// takes the step before it off the bar and lends its spelling to the step it lands on. A
/// Windows drive root is named `C:`, a network share `\\server\share` (in any of its spellings),
/// the Unix root `/`. A path with no root (relative, or drive-relative like `C:photos`) has none.
pub fn crumbs(path: &Path) -> Vec<Crumb> {
    use std::path::Component;
    let mut components = path.components();
    let prefix = match components.clone().next() {
        Some(Component::Prefix(p)) => {
            components.next();
            Some(p)
        }
        _ => None,
    };
    let rooted = matches!(components.clone().next(), Some(Component::RootDir))
        || prefix.is_some_and(|p| p.kind().is_verbatim() || unc(p.kind()));
    if !rooted {
        return Vec::new();
    }
    // Resolved over borrowed slices first, nothing copied: (name, path) per surviving step.
    let mut ancestors: Vec<&Path> = path.ancestors().collect();
    ancestors.reverse();
    let share = prefix.map_or(0, |p| share_names(p.kind()));
    let mut root_name = root_name(prefix.map(|p| p.kind()));
    let mut root_path = ancestors[0];
    let mut steps: Vec<(&std::ffi::OsStr, &Path)> = Vec::new();
    for (n, at) in ancestors.into_iter().enumerate().skip(1) {
        match at.components().next_back() {
            // A share spelled through a device or verbatim prefix: its server and share fold into
            // the root step, which ends at the share.
            Some(Component::Normal(name)) if n <= share => {
                root_path = at;
                root_name = if n == share {
                    format!("{root_name}\\{}", name.to_string_lossy())
                } else {
                    format!("\\\\{}", name.to_string_lossy())
                };
            }
            Some(Component::Normal(name)) => steps.push((name, at)),
            // `a/b/..` is `a`: `b` leaves, and `a` takes this spelling of itself.
            Some(Component::ParentDir) => {
                steps.pop();
                match steps.last_mut() {
                    Some(last) => last.1 = at,
                    None => root_path = at,
                }
            }
            // A `.` a verbatim path keeps: the same folder, spelled with it.
            Some(Component::CurDir) => match steps.last_mut() {
                Some(last) => last.1 = at,
                None => root_path = at,
            },
            _ => {}
        }
    }
    // The root and the nearest steps that survived; only these are copied.
    let keep = steps.len().saturating_sub(MAX_CRUMBS - 1);
    let mut out = Vec::with_capacity(1 + steps.len() - keep);
    out.push(Crumb {
        name: root_name,
        path: root_path.to_path_buf(),
        kind: CrumbKind::Folder,
        opens: false,
    });
    for (name, at) in &steps[keep..] {
        out.push(Crumb {
            name: name.to_string_lossy().into_owned(),
            path: at.to_path_buf(),
            kind: CrumbKind::Folder,
            opens: crumb_opens(at),
        });
    }
    if let Some(last) = out.last_mut() {
        last.opens = false;
    }
    out
}

/// Whether a path prefix names a network share: `\\server\share`, `\\?\UNC\server\share`, or the
/// spellings Rust doesn't parse as one (`\\.\UNC\…`, a lower-case `\\?\unc\…`).
fn unc(kind: std::path::Prefix) -> bool {
    use std::path::Prefix;
    match kind {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
        Prefix::Verbatim(n) | Prefix::DeviceNS(n) => n.eq_ignore_ascii_case("UNC"),
        _ => false,
    }
}

/// How many of the names after a prefix are its share's server and share: two for a share Rust
/// parsed only as a device or verbatim prefix, none otherwise.
fn share_names(kind: std::path::Prefix) -> usize {
    use std::path::Prefix;
    match kind {
        Prefix::Verbatim(n) | Prefix::DeviceNS(n) if n.eq_ignore_ascii_case("UNC") => 2,
        _ => 0,
    }
}

/// The root step's name: `C:` for a drive, `\\server\share` for a share, `/` for the Unix root,
/// the prefix itself for anything else. A device or verbatim share is named once its server and
/// share are read ([`crumbs`]).
fn root_name(kind: Option<std::path::Prefix>) -> String {
    use std::path::Prefix;
    match kind {
        None => "/".into(),
        Some(Prefix::Disk(d) | Prefix::VerbatimDisk(d)) => format!("{}:", d as char),
        Some(Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share)) => format!(
            "\\\\{}\\{}",
            server.to_string_lossy(),
            share.to_string_lossy()
        ),
        Some(Prefix::Verbatim(n) | Prefix::DeviceNS(n)) if n.eq_ignore_ascii_case("UNC") => {
            String::new()
        }
        Some(Prefix::Verbatim(n)) => format!("\\\\?\\{}", n.to_string_lossy()),
        Some(Prefix::DeviceNS(n)) => format!("\\\\.\\{}", n.to_string_lossy()),
    }
}

/// Whether the path bar may open `path` with one click, which scans it and everything under it.
/// Not a root (a drive, a network share in any spelling, `/`), and not the broad folders that hold
/// whole volumes or every user: `/Users`, `/home` and the like, a `/Volumes`, `/mnt`, `/media` or
/// `/run/media` mount. Those show as context; the Folders tab still opens them on purpose.
/// Everything deeper may open, as the Mac's path bar allows (`FolderBreadcrumbModel`).
pub fn crumb_opens(path: &Path) -> bool {
    use std::path::Component;
    let mut prefix = None;
    let mut names: Vec<&std::ffi::OsStr> = Vec::new();
    for c in path.components() {
        match c {
            Component::Prefix(p) => prefix = Some(p.kind()),
            Component::Normal(n) => names.push(n),
            Component::ParentDir => {
                names.pop();
            }
            _ => {}
        }
    }
    if let Some(kind) = prefix {
        // Past the root, and past a device-spelled share's server and share.
        return names.len() > share_names(kind);
    }
    if names.is_empty() {
        return false;
    }
    let first = names[0].to_str().unwrap_or("");
    let depth = names.len();
    match first {
        _ if depth < 2 => false,
        "Volumes" | "mnt" => depth > 2,
        "media" => depth > 3,
        "run" if names.get(1).and_then(|n| n.to_str()) == Some("media") => depth > 4,
        _ => true,
    }
}

impl FsTree {
    /// A fresh tree rooted at `root`, expanded (so its children show once loaded).
    pub fn new(root: PathBuf) -> Self {
        let mut nodes = HashMap::new();
        nodes.insert(
            root.clone(),
            Node {
                expanded: true,
                ..Node::default()
            },
        );
        FsTree {
            root,
            nodes,
            current: None,
            show_archives: false,
            version: next_version(),
            shape: next_version(),
            rows: OnceLock::new(),
            counted: None,
            searched: HashSet::new(),
        }
    }

    /// Another number with every change of what [`rows`](Self::rows) says. Never 0.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Another number whenever there are other rows, or others are open. Only a count leaves it as it is.
    pub fn shape(&self) -> u64 {
        self.shape
    }

    /// Whether somebody has had the rows of this version made.
    #[cfg(test)]
    pub(crate) fn rows_are_made(&self) -> bool {
        self.rows.get().is_some()
    }

    fn changed(&mut self) {
        self.version = next_version();
        self.shape = self.version;
        self.rows = OnceLock::new();
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Whether this tree was built to include archive rows (task #108).
    pub fn show_archives(&self) -> bool {
        self.show_archives
    }

    /// Record whether this tree includes archive rows — the shell sets it at construction so a
    /// live Show Archives toggle triggers a rebuild (`ensure_fs_tree`).
    pub fn set_show_archives(&mut self, v: bool) {
        self.show_archives = v;
    }

    /// The display name of the root's parent, or `None` at the filesystem root — the label
    /// for the "up to parent" row (clicking it [`extend_root_up`](Self::extend_root_up)s).
    pub fn parent_name(&self) -> Option<String> {
        self.root
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(display_name)
    }

    /// Whether `path`'s subfolders still need reading (expanded and unread) — the shell
    /// polls this to decide when to kick an off-thread `read_dir`.
    pub fn needs_children(&self, path: &Path) -> bool {
        self.nodes
            .get(path)
            .is_some_and(|n| n.expanded && n.children.is_none())
    }

    /// Whether `path` is an **archive** row (a leaf) in the resident tree (task #108) — the shell
    /// consults this to open a clicked row as an archive vs. re-rooting as a folder. Uses the
    /// typed child, so a directory named `foo.zip` (a `Directory` child) is never mistaken for an
    /// archive.
    pub fn is_archive_row(&self, path: &Path) -> bool {
        self.nodes.values().any(|n| {
            n.children.as_ref().is_some_and(|cs| {
                cs.iter()
                    .any(|c| matches!(c, DiskTarget::Archive(p) if p == path))
            })
        })
    }

    /// Install a folder's navigable children (an off-thread `read_dir` result — subfolders,
    /// plus archives when Show Archives is on). Sorted like the deck, folders and archives
    /// interleaved by name; idempotent (a re-read just refreshes).
    pub fn set_children(&mut self, path: &Path, mut children: Vec<DiskTarget>) {
        children.sort_by(|a, b| {
            let (an, bn) = (display_name(a.path()), display_name(b.path()));
            blaze_source::order::name_cmp(&an, &bn).then_with(|| a.path().cmp(b.path()))
        });
        self.set_sorted_children(path, children);
    }

    /// The same, for children that are in that order already: whoever read them sorted them, away from the UI's thread.
    pub fn set_sorted_children(&mut self, path: &Path, children: Vec<DiskTarget>) {
        self.nodes.entry(path.to_path_buf()).or_default().children = Some(children);
        self.changed();
    }

    /// An archive in a folder that has been read, for a tree that otherwise has folders only. `there`: it is, or it's not any
    /// more. Whether that changed anything.
    pub fn put_archive(&mut self, archive: &Path, there: bool) -> bool {
        self.put(DiskTarget::Archive(archive.to_path_buf()), there)
    }

    /// Somebody is in this folder, so it's there, and so are those above it: one that was made after the folder it's in had been
    /// read has no row yet.
    pub fn put_folder(&mut self, folder: &Path) {
        let root = self.root.clone();
        for folder in folder
            .ancestors()
            .take_while(|f| *f != root && f.starts_with(&root))
        {
            self.put(DiskTarget::Directory(folder.to_path_buf()), true);
        }
    }

    /// A folder has another name. It stays open, and so does what's open in it.
    pub(crate) fn follow(&mut self, m: &crate::folder_work::Moved) {
        let mut at_all = m.follow(&mut self.root);
        self.current.iter_mut().for_each(|c| at_all |= m.follow(c));
        for (mut path, mut node) in std::mem::take(&mut self.nodes) {
            at_all |= m.follow(&mut path);
            for child in node.children.iter_mut().flatten() {
                let (DiskTarget::Directory(p) | DiskTarget::Archive(p)) = child;
                at_all |= m.follow(p);
            }
            self.nodes.insert(path, node);
        }
        self.searched = std::mem::take(&mut self.searched)
            .into_iter()
            .map(|f| m.path(&f).unwrap_or(f))
            .collect();
        // Among the others it may belong to another place now.
        let parents = m.pairs().filter_map(|(_, to)| to.parent());
        let parents: std::collections::BTreeSet<PathBuf> = parents.map(Path::to_path_buf).collect();
        let mut sorted = false;
        for parent in parents {
            let children = self.nodes.get(&parent).and_then(|n| n.children.clone());
            if let Some(children) = children {
                self.set_children(&parent, children);
                sorted = true;
            }
        }
        if at_all && !sorted {
            self.changed();
        }
    }

    /// What's listed isn't one of these folders.
    pub(crate) fn nobody_is_here(&mut self) {
        if self.current.take().is_some() {
            self.changed();
        }
    }

    /// A folder is gone, with everything in it.
    pub(crate) fn lose(&mut self, folder: &Path) {
        self.nodes.retain(|path, _| !path.starts_with(folder));
        if self.root.starts_with(folder) {
            // The next one is made where somebody is then. Until that, nothing is known of what's in this one.
            let root = self.nodes.entry(self.root.clone()).or_default();
            root.expanded = true;
            return self.changed();
        }
        self.nodes.entry(self.root.clone()).or_default();
        self.put(DiskTarget::Directory(folder.to_path_buf()), false);
        self.changed();
    }

    fn put(&mut self, target: DiskTarget, there: bool) -> bool {
        let Some(folder) = target.path().parent() else {
            return false;
        };
        let children = self.nodes.get(folder).and_then(|n| n.children.as_ref());
        let Some(children) = children else {
            return false;
        };
        let is = |c: &DiskTarget| *c == target;
        if children.iter().any(is) == there {
            return false;
        }
        let mut children: Vec<_> = children.iter().filter(|c| !is(c)).cloned().collect();
        let folder = folder.to_path_buf();
        if there {
            children.push(target);
        }
        self.set_children(&folder, children);
        true
    }

    /// Set (or clear) a folder's photo-count badge.
    pub fn set_count(&mut self, path: &Path, count: Option<u64>) {
        if self.nodes.get(path).and_then(|n| n.count) != count {
            self.nodes.entry(path.to_path_buf()).or_default().count = count;
            self.version = next_version();
            let Some(made) = self.rows.get_mut() else {
                return;
            };
            let _ = made.places.get_or_init(|| {
                let rows = made.rows.iter().enumerate();
                rows.map(|(i, r)| (Arc::clone(&r.path), i)).collect()
            });
            if let Some(&i) = made.places.get().and_then(|p| p.get(path)) {
                // The hosts have the last ones, so this copies the list, but no name or path.
                Arc::make_mut(&mut made.rows)[i].count = count;
            }
        }
    }

    /// Which deck the counts are from: its generation, how many items it had, and whether that was all of them.
    pub fn counted(&self) -> Option<(u64, usize, bool)> {
        self.counted.as_ref().map(|c| c.deck)
    }

    /// Take in the counts of these folders alone: the only ones that got any more, in a deck that's still being searched.
    pub fn add_counts<'a>(
        &mut self,
        deck: (u64, usize, bool),
        folders: impl Iterator<Item = &'a PathBuf>,
        counts: &HashMap<PathBuf, u64>,
    ) {
        if let Some(counted) = &mut self.counted {
            counted.deck = deck;
        }
        for path in folders {
            self.set_count(path, counts.get(path).copied());
        }
    }

    /// Take in how many photos `deck` has in each folder. It was opened on `at`, and has what's in the folders below it,
    /// too, when it's `deep`. Once all of it is known, a folder in there without a count has no photos left. Those
    /// anywhere else keep the count that a deck of their own gave them, except above `at` when that isn't what it was:
    /// they had counted it in.
    pub fn set_counts(
        &mut self,
        deck: (u64, usize, bool),
        (at, deep): (&Path, bool),
        counts: &HashMap<PathBuf, u64>,
    ) {
        let (gen, _, whole) = deck;
        let before = match self.counted.take() {
            Some(c) if c.deck.0 == gen => c.before,
            _ => {
                let none = || {
                    let had_none = at.ancestors().any(|a| self.searched.contains(a));
                    had_none.then_some(0)
                };
                self.nodes.get(at).and_then(|n| n.count).or_else(none)
            }
        };
        self.counted = Some(Counted { deck, before });
        let other = before.is_some_and(|n| n != counts.get(at).copied().unwrap_or(0));
        if whole && deep {
            self.searched.insert(at.to_path_buf());
        }
        let gone = |path: &Path| {
            path == at || (deep && path.starts_with(at)) || (other && at.starts_with(path))
        };
        let mut changed = false;
        for (path, node) in &mut self.nodes {
            let now = counts.get(path).copied();
            if node.count != now && (now.is_some() || (whole && gone(path))) {
                node.count = now;
                changed = true;
            }
        }
        for (path, &photos) in counts {
            if !self.nodes.contains_key(path) {
                self.nodes.entry(path.clone()).or_default().count = Some(photos);
                changed = true;
            }
        }
        if changed {
            self.changed();
        }
    }

    /// Expand a folder (idempotent). Its children load lazily — [`needs_children`](Self::needs_children)
    /// then reports it until [`set_children`](Self::set_children) lands.
    pub fn expand(&mut self, path: &Path) {
        self.nodes.entry(path.to_path_buf()).or_default().expanded = true;
        self.changed();
    }

    /// Leave this folder open when somebody goes somewhere else, as if they had opened it with the chevron.
    pub fn keep_open(&mut self, path: &Path) {
        let node = self.nodes.entry(path.to_path_buf()).or_default();
        (node.expanded, node.user_expanded) = (true, true);
        self.changed();
    }

    /// Collapse a folder (keeps its already-read children cached for a cheap re-expand).
    pub fn collapse(&mut self, path: &Path) {
        if let Some(n) = self.nodes.get_mut(path) {
            n.expanded = false;
        }
        self.changed();
    }

    /// Toggle a folder's expansion — the **chevron action**, so it pins/unpins the folder:
    /// opening marks it user-expanded (auto-reveal won't later collapse it), closing clears
    /// that. This is the user's explicit intent, distinct from an auto-reveal.
    pub fn toggle(&mut self, path: &Path) {
        let n = self.nodes.entry(path.to_path_buf()).or_default();
        n.expanded = !n.expanded;
        n.user_expanded = n.expanded;
        self.changed();
    }

    /// Mark `folder` as the current photo's folder and reveal it, tidily: expand the root →
    /// `folder` chain so the highlight is visible, and **auto-collapse any branch that was
    /// only auto-revealed for a *previous* current folder** and is no longer on the path
    /// (so scrolling through folders doesn't leave a trail of open ones). Folders the user
    /// pinned open via the chevron are left alone. A folder outside the root is recorded but
    /// not revealed — the shell re-roots (or extends up) first.
    pub fn set_current(&mut self, folder: PathBuf) {
        self.current = Some(folder.clone());
        self.changed();
        let Ok(rel) = folder.strip_prefix(&self.root) else {
            return;
        };
        // The reveal path: the root and every ancestor down to (and including) `folder`.
        let mut on_path: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
        let mut p = self.root.clone();
        on_path.insert(p.clone());
        for comp in rel.components() {
            p = p.join(comp);
            on_path.insert(p.clone());
        }
        // Collapse branches auto-revealed for an earlier current folder that we've now left
        // (expanded, not user-pinned, off the current path). Never the root — it's the anchor.
        for (path, node) in self.nodes.iter_mut() {
            if *path != self.root && node.expanded && !node.user_expanded && !on_path.contains(path)
            {
                node.expanded = false;
            }
        }
        // Reveal the current path (auto-expand — doesn't pin, so it collapses again on leave).
        for path in on_path {
            self.nodes.entry(path).or_default().expanded = true;
        }
    }

    /// The same for an archive: its folder is revealed, and the archive itself is marked. There's nothing below it here.
    pub fn set_current_archive(&mut self, archive: PathBuf) {
        if let Some(folder) = archive.parent() {
            self.set_current(folder.to_path_buf());
        }
        self.current = Some(archive);
        self.changed();
    }

    pub fn current(&self) -> Option<&Path> {
        self.current.as_deref()
    }

    /// Re-root one level up (the "up to parent" affordance): the parent becomes the new
    /// root, expanded, with the old root still expanded beneath it. No-op at the
    /// filesystem root. Returns whether it moved.
    pub fn extend_root_up(&mut self) -> bool {
        let Some(parent) = self.root.parent().map(Path::to_path_buf) else {
            return false;
        };
        if parent.as_os_str().is_empty() {
            return false;
        }
        self.nodes.entry(parent.clone()).or_default().expanded = true;
        self.root = parent;
        self.changed();
        true
    }

    /// The expanded structure as display rows (depth-first, root first). The root is always a directory. Made once for
    /// each [`shape`](Self::shape).
    pub fn rows(&self) -> Arc<Vec<Row>> {
        let made = self.rows.get_or_init(|| {
            let mut out = Vec::new();
            self.push_dir_rows(&self.root, 0, &mut out);
            Made {
                rows: Arc::new(out),
                places: OnceLock::new(),
            }
        });
        Arc::clone(&made.rows)
    }

    /// The folders whose rows are `loading`: open, in sight, and unread. Only looks at folders that somebody has opened
    /// or counted, not at every row.
    pub fn unread(&self) -> Vec<PathBuf> {
        let waits = |(path, node): (&PathBuf, &Node)| {
            (node.expanded && node.children.is_none() && self.is_in_sight(path))
                .then(|| path.clone())
        };
        self.nodes.iter().filter_map(waits).collect()
    }

    /// Every folder above it is open, up to the root, and each is one that its parent has.
    fn is_in_sight(&self, path: &Path) -> bool {
        let mut at = path;
        while at != self.root {
            let Some(parent) = at.parent() else {
                return false;
            };
            let Some(node) = self.nodes.get(parent).filter(|n| n.expanded) else {
                return false;
            };
            let its = |c: &DiskTarget| matches!(c, DiskTarget::Directory(p) if p == at);
            if !node.children.as_ref().is_some_and(|c| c.iter().any(its)) {
                return false;
            }
            at = parent;
        }
        true
    }

    /// Emit the row for a directory `path` (and, if expanded, its children — folders recursing,
    /// archives as leaves).
    fn push_dir_rows(&self, path: &Path, depth: u32, out: &mut Vec<Row>) {
        let node = self.nodes.get(path);
        let children = node.and_then(|n| n.children.as_ref());
        let expanded = node.is_some_and(|n| n.expanded);
        out.push(Row {
            path: path.into(),
            name: display_name(path).into(),
            depth,
            expanded,
            loading: expanded && children.is_none(),
            // Optimistic: unread folders show a chevron; an expanded-empty one clears it.
            has_children: children.is_none_or(|c| !c.is_empty()),
            is_current: self.current.as_deref() == Some(path),
            count: node.and_then(|n| n.count),
            is_archive: false,
        });
        if expanded {
            if let Some(children) = children {
                for child in children {
                    match child {
                        // A subfolder recurses (its own Node holds expansion + children).
                        DiskTarget::Directory(p) => self.push_dir_rows(p, depth + 1, out),
                        // An archive is a leaf (task #108): no Node, no chevron, no children read.
                        DiskTarget::Archive(p) => out.push(Row {
                            path: p.as_path().into(),
                            name: display_name(p).into(),
                            depth: depth + 1,
                            expanded: false,
                            loading: false,
                            has_children: false,
                            is_current: self.current.as_deref() == Some(p),
                            count: None,
                            is_archive: true,
                        }),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    /// A directory child, for `set_children` (task #108 typed children).
    fn d(s: &str) -> DiskTarget {
        DiskTarget::Directory(PathBuf::from(s))
    }

    /// Whatever happens to a tree, its shared rows are what a fresh look would give, another version means they may be
    /// others, the same one means they aren't, and `unread` names just the rows that are loading.
    #[test]
    fn rows_and_unread_folders_keep_up_with_every_change() {
        let mut seed = 7u64;
        let mut roll = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % n
        };
        // Three levels of three folders each, `x` of which no parent ever knows, and one archive.
        let folder = |a: usize, b: usize, depth: usize| {
            let mut path = p("/r");
            for (n, name) in [a, b].into_iter().enumerate().take(depth) {
                path.push(["a", "b", "c", "x"][name].to_string() + &n.to_string());
            }
            path
        };
        for _ in 0..60 {
            let mut t = FsTree::new(folder(0, 0, roll(2)));
            let (mut version, mut before) = (0, Arc::new(Vec::new()));
            for step in 0..120 {
                let path = folder(roll(4), roll(4), roll(3));
                match roll(8) {
                    0 | 1 => {
                        let depth = path.components().count() - 1;
                        let end = format!("{}", depth - 1);
                        let of = |n: &str| DiskTarget::Directory(path.join(n.to_string() + &end));
                        let mut its: Vec<_> = ["c", "a", "b"].into_iter().map(of).collect();
                        its.truncate(roll(4));
                        its.push(DiskTarget::Archive(path.join("z.zip")));
                        t.set_children(&path, its);
                    }
                    2 => t.expand(&path),
                    3 => t.collapse(&path),
                    4 => t.toggle(&path),
                    5 => t.set_current(path),
                    6 => t.set_count(&path, Some(roll(2) as u64)),
                    _ => drop(t.extend_root_up()),
                }
                let mut fresh = Vec::new();
                t.push_dir_rows(&t.root, 0, &mut fresh);
                let rows = t.rows();
                assert_eq!(*rows, fresh, "step {step}");
                assert!(Arc::ptr_eq(&rows, &t.rows()), "made once");
                if t.version() == version {
                    assert_eq!(rows, before, "step {step}: it said nothing had changed");
                }
                let loading = rows.iter().filter(|r| r.loading);
                let mut loading: Vec<_> = loading.map(|r| r.path.to_path_buf()).collect();
                let mut unread = t.unread();
                loading.sort();
                unread.sort();
                assert_eq!(unread, loading, "step {step}");
                (version, before) = (t.version(), rows);
            }
        }
        assert_ne!(
            FsTree::new(p("/r")).version(),
            FsTree::new(p("/r")).version()
        );
    }

    /// A folder's number is what the deck says, for the folders the deck is about. The others keep theirs (task #314).
    #[test]
    fn counts_of_folders_that_the_deck_isnt_about() {
        let mut t = FsTree::new(p("/r"));
        t.set_children(&p("/r"), vec![d("/r/a"), d("/r/b")]);
        let counts = |all: &[(&str, u64)]| all.iter().map(|(f, n)| (p(f), *n)).collect();
        let seen = |t: &FsTree| t.rows().iter().map(|r| r.count).collect::<Vec<_>>();
        t.set_counts(
            (1, 7, true),
            (&p("/r"), true),
            &counts(&[("/r", 7), ("/r/a", 5), ("/r/b", 2)]),
        );
        assert_eq!(seen(&t), [Some(7), Some(5), Some(2)]);
        // One of them alone, as it was.
        let version = t.version();
        t.set_counts((2, 5, true), (&p("/r/a"), false), &counts(&[("/r/a", 5)]));
        assert_eq!(
            (seen(&t), t.version()),
            (vec![Some(7), Some(5), Some(2)], version)
        );
        // While it's searched again there's less to see at first, and nothing is taken back before the end.
        t.set_counts((3, 1, false), (&p("/r/a"), false), &counts(&[("/r/a", 1)]));
        assert_eq!(seen(&t), [Some(7), Some(1), Some(2)]);
        t.set_counts((3, 5, true), (&p("/r/a"), false), &counts(&[("/r/a", 5)]));
        assert_eq!(seen(&t), [Some(7), Some(5), Some(2)]);
        // It has fewer now, so nobody knows how many there are above it.
        t.set_counts((4, 4, true), (&p("/r/a"), false), &counts(&[("/r/a", 4)]));
        assert_eq!(seen(&t), [None, Some(4), Some(2)]);
        // And none at all.
        t.set_counts((5, 0, true), (&p("/r/a"), false), &counts(&[]));
        assert_eq!(seen(&t), [None, None, Some(2)]);
    }

    /// Codex's finding: a folder that had no photos has some now, so the number above it isn't right any more. One that was
    /// never counted says nothing about that.
    #[test]
    fn photos_in_a_folder_that_had_none() {
        let counts = |all: &[(&str, u64)]| all.iter().map(|(f, n)| (p(f), *n)).collect();
        let seen = |t: &FsTree| t.rows().iter().map(|r| r.count).collect::<Vec<_>>();
        for (deep, above) in [(true, None), (false, Some(5))] {
            let mut t = FsTree::new(p("/r"));
            t.set_children(&p("/r"), vec![d("/r/a"), d("/r/b")]);
            t.set_counts((1, 5, true), (&p("/r"), deep), &counts(&[("/r", 5)]));
            // Another empty one in between changes nothing.
            t.set_counts((2, 0, true), (&p("/r/b"), true), &counts(&[]));
            assert_eq!(seen(&t), [Some(5), None, None]);
            t.set_counts((3, 2, true), (&p("/r/a"), true), &counts(&[("/r/a", 2)]));
            assert_eq!(seen(&t), [above, Some(2), None], "deep: {deep}");
        }
    }

    /// A number that goes up is put into the rows that are there: with fifty thousand of them, making them all anew
    /// several times a second takes too long.
    #[test]
    fn a_new_number_leaves_the_other_rows_alone() {
        let mut t = FsTree::new(p("/r"));
        t.set_children(&p("/r"), vec![d("/r/a"), d("/r/b")]);
        let (rows, shape, version) = (t.rows(), t.shape(), t.version());
        t.set_count(&p("/r/b"), Some(3));
        t.set_count(&p("/r/unseen/deep"), Some(1));
        let now = t.rows();
        let numbers = |rows: &[Row]| rows.iter().map(|r| r.count).collect::<Vec<_>>();
        assert_eq!(numbers(&now), [None, None, Some(3)]);
        assert_eq!(
            numbers(&rows),
            [None; 3],
            "whoever has the last ones keeps them"
        );
        assert!(rows
            .iter()
            .zip(now.iter())
            .all(|(a, b)| Arc::ptr_eq(&a.path, &b.path)));
        assert_eq!(t.shape(), shape);
        assert_ne!(t.version(), version, "the hosts look again");
        // As if they had been made anew.
        t.toggle(&p("/r/a"));
        t.toggle(&p("/r/a"));
        assert_ne!(t.shape(), shape);
        assert_eq!(numbers(&t.rows()), numbers(&now));
    }

    #[test]
    fn new_root_is_the_only_row_until_children_load() {
        let t = FsTree::new(p("/photos"));
        let rows = t.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(&*rows[0].name, "photos");
        assert_eq!(rows[0].depth, 0);
        assert!(rows[0].expanded, "root starts expanded");
        assert!(rows[0].loading, "…but its children aren't read yet");
    }

    #[test]
    fn children_show_sorted_and_indented_once_loaded() {
        let mut t = FsTree::new(p("/photos"));
        assert!(t.needs_children(&p("/photos")));
        t.set_children(&p("/photos"), vec![d("/photos/Zoo"), d("/photos/alps")]);
        assert!(!t.needs_children(&p("/photos")));
        let rows = t.rows();
        assert_eq!(rows.len(), 3);
        // Case-insensitive sort: "alps" before "Zoo".
        assert_eq!(&*rows[1].name, "alps");
        assert_eq!(rows[1].depth, 1);
        assert_eq!(&*rows[2].name, "Zoo");
        assert!(!rows[0].loading, "root is read now");
    }

    #[test]
    fn collapse_hides_children_expand_reveals_without_reread() {
        let mut t = FsTree::new(p("/a"));
        t.set_children(&p("/a"), vec![d("/a/b")]);
        t.collapse(&p("/a"));
        assert_eq!(t.rows().len(), 1, "collapsed root hides its child");
        assert!(
            !t.needs_children(&p("/a")),
            "children stay cached while collapsed"
        );
        t.expand(&p("/a"));
        assert_eq!(t.rows().len(), 2, "re-expand needs no re-read");
    }

    #[test]
    fn nested_expand_and_empty_folder_clears_its_chevron() {
        let mut t = FsTree::new(p("/a"));
        t.set_children(&p("/a"), vec![d("/a/b")]);
        // /a/b is unread → optimistic chevron.
        assert!(t.rows()[1].has_children);
        t.expand(&p("/a/b"));
        t.set_children(&p("/a/b"), vec![]); // empty
        let rows = t.rows();
        assert_eq!(rows.len(), 2, "empty child adds no rows");
        assert!(
            !rows[1].has_children,
            "expanded-empty folder drops its chevron"
        );
    }

    #[test]
    fn set_current_reveals_the_path_and_marks_it() {
        let mut t = FsTree::new(p("/a"));
        // Nothing read yet; set_current expands the ancestor chain.
        t.set_current(p("/a/b/c"));
        // Load the chain so the rows materialize.
        t.set_children(&p("/a"), vec![d("/a/b")]);
        t.set_children(&p("/a/b"), vec![d("/a/b/c")]);
        t.set_children(&p("/a/b/c"), vec![]);
        let rows = t.rows();
        let names: Vec<&str> = rows.iter().map(|r| &*r.name).collect();
        assert_eq!(names, ["a", "b", "c"]);
        assert!(rows[2].is_current, "the current folder is marked");
        assert!(!rows[0].is_current);
    }

    #[test]
    fn set_current_auto_collapses_left_branches_but_keeps_pinned_ones() {
        let mut t = FsTree::new(p("/a"));
        t.set_children(&p("/a"), vec![d("/a/b"), d("/a/c")]);
        t.set_children(&p("/a/b"), vec![d("/a/b/x")]);
        t.set_children(&p("/a/c"), vec![d("/a/c/y")]);
        let names = |t: &FsTree| {
            t.rows()
                .iter()
                .map(|r| r.name.to_string())
                .collect::<Vec<_>>()
        };

        // Into /a/b/x → reveals a→b→x; c stays collapsed.
        t.set_current(p("/a/b/x"));
        assert_eq!(names(&t), ["a", "b", "x", "c"]);

        // Over to /a/c/y → b's auto-revealed branch is now off-path, so it collapses; c reveals.
        t.set_current(p("/a/c/y"));
        assert_eq!(names(&t), ["a", "b", "c", "y"]);

        // The user *pins* /a/b open (chevron); navigating away no longer collapses it.
        t.toggle(&p("/a/b"));
        t.set_current(p("/a/c/y"));
        assert_eq!(names(&t), ["a", "b", "x", "c", "y"]);
    }

    #[test]
    fn extend_root_up_hoists_the_root_keeping_the_old_subtree() {
        let mut t = FsTree::new(p("/a/b"));
        t.set_children(&p("/a/b"), vec![d("/a/b/c")]);
        assert!(t.extend_root_up());
        assert_eq!(t.root(), p("/a"));
        // /a is expanded; its children unread until the shell reads them.
        assert!(t.needs_children(&p("/a")));
        t.set_children(&p("/a"), vec![d("/a/b"), d("/a/x")]);
        let rows = t.rows();
        let names: Vec<&str> = rows.iter().map(|r| &*r.name).collect();
        // a → (b expanded → c), x
        assert_eq!(names, ["a", "b", "c", "x"]);
    }

    /// Archive children (task #108) show as **leaf** zipper rows — marked `is_archive`, no
    /// chevron, never expandable — interleaved with folders by name; `is_archive_row` recognises
    /// them for activation and never mistakes a folder.
    #[test]
    fn archive_children_are_leaf_rows() {
        let mut t = FsTree::new(p("/a"));
        t.set_children(
            &p("/a"),
            vec![
                DiskTarget::Directory(p("/a/sub")),
                DiskTarget::Archive(p("/a/pack.zip")),
            ],
        );
        let rows = t.rows();
        // Interleaved by name: "pack.zip" < "sub", so root, pack.zip, sub.
        assert_eq!(
            rows.iter().map(|r| &*r.name).collect::<Vec<_>>(),
            ["a", "pack.zip", "sub"]
        );
        let arch = rows.iter().find(|r| &*r.name == "pack.zip").unwrap();
        assert!(arch.is_archive, "archive row is marked");
        assert!(!arch.has_children, "an archive is a leaf — no chevron");
        assert!(!arch.expanded && !arch.loading);
        assert!(!rows.iter().find(|r| &*r.name == "sub").unwrap().is_archive);
        assert!(t.is_archive_row(&p("/a/pack.zip")));
        assert!(!t.is_archive_row(&p("/a/sub")));
    }

    // --- The Thumbnails path bar (task #185) -------------------------------------------------

    fn names(path: &str) -> Vec<String> {
        crumbs(Path::new(path))
            .into_iter()
            .map(|c| c.name)
            .collect()
    }

    #[test]
    fn a_unix_path_runs_from_the_root_to_the_folder() {
        let c = crumbs(Path::new("/Users/jd/Pictures/2024"));
        assert_eq!(
            names("/Users/jd/Pictures/2024"),
            ["/", "Users", "jd", "Pictures", "2024"]
        );
        assert_eq!(c[0].path, Path::new("/"));
        assert_eq!(c[3].path, Path::new("/Users/jd/Pictures"));
        assert_eq!(c[4].path, Path::new("/Users/jd/Pictures/2024"));
        assert!(c.iter().all(|c| c.kind == CrumbKind::Folder));
    }

    #[test]
    fn the_last_step_never_opens_and_broad_roots_dont_either() {
        let c = crumbs(Path::new("/Users/jd/Pictures/2024"));
        let opens: Vec<bool> = c.iter().map(|c| c.opens).collect();
        // `/` and `/Users` are context; `/Users/jd` and `Pictures` open; the current doesn't.
        assert_eq!(opens, [false, false, true, true, false]);
        assert!(!crumb_opens(Path::new("/Volumes/Share")));
        assert!(crumb_opens(Path::new("/Volumes/Share/Photos")));
        assert!(!crumb_opens(Path::new("/media/jd/usb")));
        assert!(crumb_opens(Path::new("/media/jd/usb/DCIM")));
        assert!(!crumb_opens(Path::new("/run/media/jd/usb")));
        assert!(!crumb_opens(Path::new("/mnt/nas")));
        assert!(!crumb_opens(Path::new("/home")));
        assert!(crumb_opens(Path::new("/home/jd")));
    }

    #[test]
    fn a_trailing_separator_or_doubled_ones_change_nothing() {
        assert_eq!(names("/a/b/"), names("/a/b"));
        assert_eq!(names("/a//b"), ["/", "a", "b"]);
    }

    #[test]
    fn a_parent_step_leaves_the_bar_but_stays_in_the_paths() {
        let c = crumbs(Path::new("/a/b/../c/d"));
        let got: Vec<&str> = c.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(got, ["/", "a", "c", "d"]);
        // The paths are the deck's own prefixes, so `d`'s parent is still `c`'s path.
        assert_eq!(c[2].path, Path::new("/a/b/../c"));
        assert_eq!(Path::new("/a/b/../c/d").parent(), Some(c[2].path.as_path()));
        assert_eq!(names("/../a"), ["/", "a"]);
        assert!(!crumb_opens(Path::new("/Users/jd/..")));
    }

    #[test]
    fn a_path_with_no_root_has_no_steps() {
        assert!(crumbs(Path::new("")).is_empty());
        assert!(crumbs(Path::new("photos/2024")).is_empty());
    }

    #[test]
    fn a_root_alone_is_one_step_that_doesnt_open() {
        let c = crumbs(Path::new("/"));
        assert_eq!(c.len(), 1);
        assert!(!c[0].opens);
    }

    #[test]
    fn names_keep_their_case_and_form() {
        // Lexical: what the deck's paths say, never cleaned up.
        assert_eq!(names("/Photos/ÉTÉ 2024"), ["/", "Photos", "ÉTÉ 2024"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_path_starts_at_the_drive() {
        let c = crumbs(Path::new(r"D:\Media\Pictures\2019-2020"));
        let got: Vec<(&str, &str, bool)> = c
            .iter()
            .map(|c| (c.name.as_str(), c.path.to_str().unwrap(), c.opens))
            .collect();
        assert_eq!(
            got,
            [
                ("D:", r"D:\", false),
                ("Media", r"D:\Media", true),
                ("Pictures", r"D:\Media\Pictures", true),
                ("2019-2020", r"D:\Media\Pictures\2019-2020", false),
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_network_path_starts_at_its_share() {
        let c = crumbs(Path::new(r"\\server\Media\Movies\2001"));
        let got: Vec<(&str, &str, bool)> = c
            .iter()
            .map(|c| (c.name.as_str(), c.path.to_str().unwrap(), c.opens))
            .collect();
        assert_eq!(
            got,
            [
                (r"\\server\Media", r"\\server\Media\", false),
                ("Movies", r"\\server\Media\Movies", true),
                ("2001", r"\\server\Media\Movies\2001", false),
            ]
        );
        // The share alone, with or without its separator.
        assert_eq!(crumbs(Path::new(r"\\server\Media")).len(), 1);
        assert_eq!(names(r"\\server\Media\"), [r"\\server\Media"]);
    }

    /// Every step's path is the deck's own path cut short, so it is an ancestor of it by the
    /// core's own test, and opening it lands where the deck's paths say.
    fn assert_lexical(path: &str) {
        let full = Path::new(path);
        for c in crumbs(full) {
            assert!(
                full.starts_with(&c.path),
                "{path}: {:?} is not a prefix",
                c.path
            );
        }
    }

    #[test]
    fn a_parent_step_before_the_last_lends_it_the_documents_parent() {
        // The PDF's folder must be its parent as spelled, for open_breadcrumb's return.
        let doc = Path::new("/Photos/Temp/../report.pdf");
        let c = crumbs(doc);
        let got: Vec<&str> = c.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(got, ["/", "Photos", "report.pdf"]);
        assert_eq!(doc.parent(), Some(c[1].path.as_path()));
        assert_lexical("/Photos/Temp/../report.pdf");
        assert_lexical("/a/b/../c/./d");
    }

    #[test]
    fn a_very_deep_path_keeps_the_root_and_the_nearest_steps() {
        let deep = format!("/{}", vec!["d"; 5_000].join("/"));
        let c = crumbs(Path::new(&deep));
        assert_eq!(c.len(), MAX_CRUMBS);
        assert_eq!(c[0].name, "/");
        assert_eq!(c[MAX_CRUMBS - 1].path, Path::new(&deep));
        assert_lexical(&deep);
    }

    #[cfg(windows)]
    #[test]
    fn a_share_in_any_spelling_is_one_root_that_doesnt_open() {
        for path in [
            r"\\server\Media\Movies",
            r"\\?\UNC\server\Media\Movies",
            r"\\?\unc\server\Media\Movies",
            r"\\.\UNC\server\Media\Movies",
        ] {
            let c = crumbs(Path::new(path));
            let got: Vec<(&str, bool)> = c.iter().map(|c| (c.name.as_str(), c.opens)).collect();
            assert_eq!(got.len(), 2, "{path}: {got:?}");
            assert!(got[0].0.ends_with(r"server\Media"), "{path}: {got:?}");
            assert!(!got[0].1, "{path}: the share doesn't open");
            assert_eq!(got[1].0, "Movies");
            assert!(!crumb_opens(&c[0].path), "{path}");
            assert!(crumb_opens(Path::new(&format!(r"{path}\2001"))), "{path}");
            assert_lexical(path);
        }
    }

    /// The cap counts the steps that survive `..`, so a document's folder stays reachable however
    /// the path wandered on its way.
    #[test]
    fn the_cap_counts_steps_after_parents_are_resolved() {
        let wander = vec!["x"; 40].join("/");
        let back = vec![".."; 40].join("/");
        let doc = format!("/home/jd/Photos/{wander}/{back}/report.pdf");
        let c = crumbs(Path::new(&doc));
        let got: Vec<&str> = c.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(got, ["/", "home", "jd", "Photos", "report.pdf"]);
        assert_eq!(Path::new(&doc).parent(), Some(c[3].path.as_path()));
        assert!(c[3].opens);
    }

    #[cfg(windows)]
    #[test]
    fn a_deep_share_keeps_its_root_past_the_cap() {
        let deep = format!(r"\\.\UNC\server\Media\{}", vec!["f"; 100].join(r"\"));
        let c = crumbs(Path::new(&deep));
        assert_eq!(c.len(), MAX_CRUMBS);
        assert_eq!(c[0].name, r"\\server\Media");
        assert!(!c[0].opens);
        assert_lexical(&deep);
    }

    #[cfg(windows)]
    #[test]
    fn a_verbatim_dot_lends_its_spelling_to_the_folder() {
        let doc = Path::new(r"\\?\D:\Photos\.\report.pdf");
        let c = crumbs(doc);
        let got: Vec<&str> = c.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(got, ["D:", "Photos", "report.pdf"]);
        assert_eq!(doc.parent(), Some(c[1].path.as_path()));
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_like_name_inside_an_archive_stays_a_name() {
        // An entry `docs/C:evil/report.pdf` makes this virtual path; nothing re-parses it.
        let path = r"D:\Scans\set.zip\docs\C:evil\report.pdf";
        let c = crumbs(Path::new(path));
        let got: Vec<&str> = c.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            got,
            ["D:", "Scans", "set.zip", "docs", "C:evil", "report.pdf"]
        );
        assert_lexical(path);
    }

    #[cfg(windows)]
    #[test]
    fn a_long_path_prefix_reads_as_its_drive_and_a_drive_relative_path_has_none() {
        assert_eq!(names(r"\\?\C:\Photos"), ["C:", "Photos"]);
        assert!(crumbs(Path::new(r"C:Photos")).is_empty());
        assert!(!crumb_opens(Path::new(r"C:\")));
        assert!(crumb_opens(Path::new(r"C:\Photos")));
    }

    /// The drive that the tree begins on has gone. What was on it isn't shown any more, and it's read again when it's back.
    #[test]
    fn a_tree_whose_beginning_is_lost_has_nothing_in_it() {
        let mut tree = FsTree::new(p("/stick/trips"));
        tree.set_children(
            &p("/stick/trips"),
            vec![d("/stick/trips/a"), d("/stick/trips/b")],
        );
        assert_eq!(tree.rows().len(), 3);
        let before = tree.version();
        tree.lose(&p("/stick"));
        assert_ne!(tree.version(), before, "a host hears of it");
        assert_eq!(tree.rows().len(), 1);
        assert_eq!(tree.unread(), [p("/stick/trips")]);
    }

    /// A folder that's gone has no row, and nothing in it has: also where nobody is, so that nothing reads it again.
    #[test]
    fn a_lost_folder_has_no_row() {
        let dir = |p: &str| DiskTarget::Directory(PathBuf::from(p));
        let mut t = FsTree::new(PathBuf::from("/r"));
        t.set_children(Path::new("/r"), vec![dir("/r/a"), dir("/r/ab")]);
        t.toggle(Path::new("/r/a"));
        t.set_children(Path::new("/r/a"), vec![dir("/r/a/in")]);
        let names = |t: &FsTree| {
            t.rows()
                .iter()
                .map(|r| r.name.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&t), ["r", "a", "in", "ab"]);
        t.lose(Path::new("/r/a"));
        assert_eq!(names(&t), ["r", "ab"]);
        // One of that name that comes later is closed, and is read anew.
        t.put_folder(Path::new("/r/a"));
        assert_eq!(names(&t), ["r", "a", "ab"]);
    }
}
