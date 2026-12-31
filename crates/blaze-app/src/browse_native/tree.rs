//! Browse's folder tree on Windows (task #260): the system's tree control, as in Explorer's navigation pane, with the
//! folders the core's tree has (`AppCore::browse_tree_rows`), and above them the pinned ones, the user's own folders and
//! the drives ([`crate::browse_places`]).
//!
//! Like the list, it never has the keyboard: a click is answered from a hit test, so the folder that's listed is marked
//! in grey, as in a pane the arrows aren't in. A click lists a folder, a double-click views it, the arrow beside it opens
//! it, and a folder can be dragged out.

use std::path::{Path, PathBuf};

use blaze_app_core::AppCore;
use windows::core::PWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, DrawTextW, SelectObject, SetBkMode, SetTextColor, DT_NOPREFIX,
    DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HGDIOBJ, TRANSPARENT,
};
use windows::Win32::UI::Controls::{
    HTREEITEM, NMCUSTOMDRAW, NMHDR, NMTVCUSTOMDRAW, TVHITTESTINFO, TVINSERTSTRUCTW,
    TVINSERTSTRUCTW_0, TVITEMEXW_CHILDREN, TVITEMW, TVITEM_MASK,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::Shell::DefSubclassProc;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::win::*;
use super::{
    field_changed, field_closed, field_opened, hwnd, push, send, shell_kind, wide, Renaming, SHARED,
};
use crate::browse_pane::Event;

/// What a row of the tree is.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Node {
    /// "Pinned", over the pinned folders.
    Pinned,
    Pin(PathBuf),
    /// "Favorites", "Drives" or "Viewing", over those. A click on it or its arrow folds it.
    Heading(&'static str),
    /// "Checked": all checked files, the last row of Favorites (the owner, 2026-12-30).
    Checked,
    /// One of the user's own folders, or a drive: it can be gone to, but not dragged out.
    Place(PathBuf),
    /// The folder above the tree, to begin it there.
    Up,
    Folder {
        path: PathBuf,
        here: bool,
    },
}

impl Node {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Node::Pin(path) | Node::Folder { path, .. } | Node::Place(path) => Some(path),
            Node::Pinned | Node::Heading(_) | Node::Up | Node::Checked => None,
        }
    }

    /// What can be dragged out: a folder or a pin, never a whole drive or a user folder.
    pub fn dragged(&self) -> Option<&Path> {
        match self {
            // A drive isn't dragged out as a folder is: dropped somewhere, it would be copied whole.
            Node::Pin(path) | Node::Folder { path, .. } => path.parent().map(|_| path.as_path()),
            _ => None,
        }
    }
}

pub(super) struct Tree {
    pub hwnd: HWND,
    /// Each node's item in the control, by the node's place in `Shared::tree_nodes`.
    items: Vec<isize>,
    version: Option<u64>,
    pins: Vec<PathBuf>,
    folder: Option<PathBuf>,
    /// What "Viewing" said when the tree was last drawn, and whether Browse was in it.
    viewing: Option<(String, bool)>,
    /// Whether Browse was in the Checked list when the tree was last drawn.
    checked_here: bool,
    /// What was known of the drives then.
    drives: u64,
    /// The rows the control has, as they were put in, by place ([`Tree::put_in`]).
    specs: Vec<Spec>,
}

impl Tree {
    pub fn new(hwnd: HWND) -> Self {
        Tree {
            hwnd,
            items: Vec::new(),
            viewing: None,
            checked_here: false,
            drives: 0,
            specs: Vec::new(),
            version: None,
            pins: Vec::new(),
            folder: None,
        }
    }

    /// Draw it anew when its folders or the pins have changed.
    pub fn sync(&mut self, core: &AppCore, folder: &Option<PathBuf>) {
        // Where the viewer is: its row has the eye, and the tree is drawn again when that's another one.
        let eye = core.browse_eye_in_tree().map(|p| p.to_path_buf());
        let viewing_eye = core.browse_viewing().is_some();
        let moved_eye = SHARED.with(|s| {
            let mut s = s.borrow_mut();
            let moved = s.tree_eye != eye || s.viewing_eye != viewing_eye;
            s.tree_eye = eye;
            s.viewing_eye = viewing_eye;
            moved
        });
        // The Checked entry's number is drawn over its row: that's drawn again when it's another.
        let checked = core.browse_checked();
        let recount = SHARED.with(|s| {
            let mut s = s.borrow_mut();
            std::mem::replace(&mut s.checked_files, checked.count) != checked.count
        });
        if moved_eye || recount {
            // SAFETY: repaint our own control.
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.hwnd), None, false);
            }
        }
        // Not while one of its folders is being renamed: filling it again would take the field away, as the folder renamed
        // just before comes back under its new name (Armin). It's filled when the field has ended.
        let editing =
            SHARED.with(|s| matches!(s.borrow().renaming, Some(super::Renaming::Tree { .. })));
        if editing {
            return;
        }
        let version = core.browse_tree_version();
        let pins = core.browse_pins();
        let viewing = core.browse_viewing().map(|v| (v.name, v.here));
        // Drawn again, too, when what's in the drives is known or changed (`browse_places::drives_version`).
        let drives = crate::browse_places::drives_version();
        if self.version == Some(version)
            && self.pins == pins
            && &self.folder == folder
            && self.viewing == viewing
            && self.checked_here == checked.here
            && self.drives == drives
        {
            return;
        }
        self.drives = drives;
        self.viewing = viewing.clone();
        self.checked_here = checked.here;
        let moved = &self.folder != folder;
        self.version = Some(version);
        self.pins = pins.to_vec();
        self.folder = folder.clone();
        let rows = core.browse_tree_rows();
        let above = core.browse_tree_above();
        let h = self.hwnd;
        // The row at the top stays at the top, unless another folder is listed now. It's known by what it is, not by
        // where it was: a pin or a folder's children can have come above it.
        let top = Self::node_at(h, send(h, TVM_GETNEXTITEM, TVGN_FIRSTVISIBLE, 0))
            .and_then(|i| SHARED.with(|s| s.borrow().tree_nodes.get(i).cloned()));
        // The rows it's to have, first; then only those that are others are put in (task #394: with 7,000 folders, putting
        // in every row each time another folder was read took up to a second, and typed letters were late).
        let mut specs: Vec<Spec> = Vec::new();
        let folder_icon = shell_kind("\\", true).0;
        let mut add = |parent: Option<usize>, name: &str, icon: i32, children: bool, node: Node| {
            specs.push(Spec {
                parent,
                name: name.to_string(),
                icon,
                children,
                node,
                expanded: false,
            });
            specs.len() - 1
        };
        let mut expand = Vec::new();
        // A heading somebody folded stays folded while Blaze runs.
        let folded = |title: &str| SHARED.with(|s| s.borrow().tree_folded.contains(title));
        // The files viewed together aren't in the tree: they're the Viewing row above it (`paint_viewing`), always in
        // sight while they're there.
        let viewing_row: Option<usize> = None;
        if !pins.is_empty() {
            let header = add(None, "Pinned", NO_ICON, true, Node::Pinned);
            for pin in pins {
                let name = pin
                    .file_name()
                    .map_or_else(|| pin.display().to_string(), |n| n.to_string_lossy().into());
                add(
                    Some(header),
                    &name,
                    folder_icon,
                    false,
                    Node::Pin(pin.clone()),
                );
            }
            if !folded("Pinned") {
                expand.push(header);
            }
        }
        // The user's own folders and the drives, as Explorer's navigation pane has them, with the system's own icons for
        // their kinds; nothing about them is asked of a drive.
        let mut checked_row = None;
        let mut nested_root = None;
        let mut here = None;
        for (title, places) in [
            ("Favorites", crate::browse_places::favorites()),
            // As File Explorer has them: under This PC, with its icon, folded and unfolded like its other rows (JD).
            ("This PC", crate::browse_places::drives()),
        ] {
            // Favorites is there also without any: the Checked entry is its last row.
            let with_checked = title == "Favorites";
            if places.is_empty() && !with_checked {
                continue;
            }
            let icon = match title {
                "This PC" => this_pc_icon().unwrap_or(NO_ICON),
                _ => NO_ICON,
            };
            let header = add(None, title, icon, true, Node::Heading(title));
            for place in places {
                let icon = stock_icon(place.kind).unwrap_or(folder_icon);
                // The tree's drive: its folders hang under it, as in File Explorer (JD), its row the tree's first.
                let tree_root = rows.first().filter(|r| {
                    r.depth == 0
                        && title == "This PC"
                        && same_root(&r.path, &place.path)
                        && nested_root.is_none()
                });
                if let Some(r) = tree_root {
                    let node = Node::Folder {
                        path: r.path.to_path_buf(),
                        here: r.is_current,
                    };
                    let item = add(Some(header), &place.name, icon, r.has_children, node);
                    if r.expanded {
                        expand.push(item);
                    }
                    if r.is_current {
                        here = Some(item);
                    }
                    nested_root = Some(item);
                    continue;
                }
                // A drive has its arrow from the start, as in Explorer: there's practically always something on it, and
                // no drive is asked whether there is (JD: none until it was clicked).
                let drive = matches!(
                    place.kind,
                    crate::browse_places::Kind::Drive
                        | crate::browse_places::Kind::Removable
                        | crate::browse_places::Kind::Network
                );
                add(
                    Some(header),
                    &place.name,
                    icon,
                    drive,
                    Node::Place(place.path),
                );
            }
            if with_checked {
                // An icon the list doesn't have: the tree keeps the room for it and draws nothing there, and the
                // check in its circle is painted in that room (`custom_draw`).
                let row = add(Some(header), "Checked", NO_ICON, false, Node::Checked);
                if checked.here {
                    checked_row = Some(row);
                }
            }
            if !folded(title) {
                expand.push(header);
            }
        }
        if let (Some(name), None) = (&above, nested_root) {
            add(
                None,
                &format!("\u{2191}  {name}"),
                folder_icon,
                false,
                Node::Up,
            );
        }
        let zip = shell_kind("zip", false).0;
        let mut parents: Vec<usize> = Vec::new();
        for r in rows.iter() {
            let depth = r.depth as usize;
            parents.truncate(depth);
            // Under its drive in This PC: that row is the tree's first.
            if let (0, Some(root)) = (depth, nested_root) {
                parents.push(root);
                continue;
            }
            let parent = parents.last().copied();
            // A drive shows the drive's icon, not a folder's.
            let icon = match (r.is_archive, r.path.parent()) {
                (true, _) => zip,
                (false, None) => {
                    stock_icon(crate::browse_places::Kind::Drive).unwrap_or(folder_icon)
                }
                (false, Some(_)) => folder_icon,
            };
            let node = Node::Folder {
                path: r.path.to_path_buf(),
                here: r.is_current,
            };
            let item = add(parent, &r.name, icon, r.has_children, node);
            if r.expanded {
                expand.push(item);
            }
            if r.is_current {
                here = Some(item);
            }
            parents.push(item);
        }
        for i in expand {
            specs[i].expanded = true;
        }
        SHARED.with(|s| s.borrow_mut().tree_quiet = true);
        send(h, WM_SETREDRAW, 0, 0);
        let items = self.put_in(&specs);
        let nodes: Vec<Node> = specs.iter().map(|s| s.node.clone()).collect();
        self.specs = specs;
        let at = |i: Option<usize>| i.and_then(|i| items.get(i).copied());
        let (here, checked_row, viewing_row) = (at(here), at(checked_row), at(viewing_row));
        let viewing_row = viewing_row.or(checked_row);
        send(
            h,
            TVM_SELECTITEM,
            TVGN_CARET,
            viewing_row.or(here).unwrap_or(0),
        );
        let same = |a: &Node, b: &Node| {
            std::mem::discriminant(a) == std::mem::discriminant(b) && a.path() == b.path()
        };
        let same_top = top
            .and_then(|top| nodes.iter().position(|n| same(n, &top)))
            .map(|i| items[i]);
        let place = || {
            if let (Some(item), false) = (same_top, moved) {
                send(h, TVM_SELECTITEM, TVGN_FIRSTVISIBLE, item);
            }
            if let (Some(item), true) = (
                viewing_row.or(here),
                moved || same_top.is_none() || viewing_row.is_some(),
            ) {
                send(h, TVM_ENSUREVISIBLE, 0, item);
            }
        };
        place();
        send(h, WM_SETREDRAW, 1, 0);
        // Once more, now that it draws again: with drawing off the control kept its scroll bar where it was, and drawing
        // again it went back to the row as many rows down, so that folders deleted far above moved what's in sight
        // (#397, Armin).
        place();
        self.items = items;
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.tree_nodes = nodes;
            s.tree_quiet = false;
        });
        // SAFETY: repaint our own control.
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(h), None, true);
        }
    }

    /// The control to have these rows: those that are in both stay ([`align`]), those that went go, and only the new ones
    /// are put in; the rows that stay are told their new places and what changed about them. The rows' items, by place.
    fn put_in(&mut self, specs: &[Spec]) -> Vec<isize> {
        let h = self.hwnd;
        let (old, old_items) = (&self.specs, &self.items);
        let (ol, nl) = (old.len(), specs.len());
        let keeps: Vec<Option<usize>> = match old_items.len() == ol {
            true => align(old, specs),
            false => vec![None; nl],
        };
        let mut kept_old = vec![false; ol];
        for i in keeps.iter().flatten() {
            kept_old[*i] = true;
        }
        const TVE_COLLAPSE: usize = 0x0001;
        // A row that stays and is to be folded is folded first, while it still has its rows: told after they went, the
        // control left its arrow open (Armin).
        for (n, o) in keeps.iter().enumerate() {
            if let Some(o) = *o {
                if old[o].expanded && !specs[n].expanded {
                    send(h, TVM_EXPAND, TVE_COLLAPSE, old_items[o]);
                }
            }
        }
        if keeps.iter().all(Option::is_none) {
            send(h, TVM_DELETEITEM, 0, TVI_ROOT);
        } else {
            // The rows that went, by the rows that held them: each takes its own rows along.
            for o in 0..ol {
                if !kept_old[o] && old[o].parent.is_none_or(|q| kept_old[q]) {
                    send(h, TVM_DELETEITEM, 0, old_items[o]);
                }
            }
        }
        // Rows put into an open branch are laid out one by one, which took 1.1 s for 7,000: the branches that stay and
        // get new rows are closed meanwhile, and opened again below.
        let mut closed = std::collections::HashSet::new();
        for (n, spec) in specs.iter().enumerate() {
            if keeps[n].is_some() {
                continue;
            }
            if let Some(q) = spec.parent.filter(|&q| specs[q].expanded) {
                if let Some(o) = keeps[q] {
                    if closed.insert(q) {
                        send(h, TVM_EXPAND, TVE_COLLAPSE, old_items[o]);
                    }
                }
            }
        }
        // Each parent's last child so far, by place: a row goes in after it. Told TVI_LAST, the control walked all of a
        // parent's children to find the end, for every row.
        let mut last_child: std::collections::HashMap<Option<usize>, usize> =
            std::collections::HashMap::new();
        let mut items: Vec<isize> = Vec::with_capacity(nl);
        for (n, spec) in specs.iter().enumerate() {
            match keeps[n] {
                Some(o) => {
                    let item = old_items[o];
                    touch_up(h, &old[o], spec, item);
                    if o != n {
                        let it = TVITEMW {
                            mask: TVITEM_MASK(TVIF_PARAM),
                            hItem: HTREEITEM(item),
                            lParam: LPARAM(n as isize),
                            ..Default::default()
                        };
                        send(h, TVM_SETITEMW, 0, &it as *const _ as isize);
                    }
                    items.push(item);
                }
                None => {
                    let parent = spec.parent.map_or(TVI_ROOT, |q| items[q]);
                    let after = last_child
                        .get(&spec.parent)
                        .map_or(TVI_FIRST, |&j| items[j]);
                    let mut text = wide(&spec.name);
                    let insert = TVINSERTSTRUCTW {
                        hParent: HTREEITEM(parent),
                        hInsertAfter: HTREEITEM(after),
                        Anonymous: TVINSERTSTRUCTW_0 {
                            item: TVITEMW {
                                mask: TVITEM_MASK(
                                    TVIF_TEXT
                                        | TVIF_IMAGE
                                        | TVIF_SELECTEDIMAGE
                                        | TVIF_PARAM
                                        | TVIF_CHILDREN,
                                ),
                                pszText: PWSTR(text.as_mut_ptr()),
                                iImage: spec.icon,
                                iSelectedImage: spec.icon,
                                cChildren: TVITEMEXW_CHILDREN(i32::from(spec.children)),
                                lParam: LPARAM(n as isize),
                                ..Default::default()
                            },
                        },
                    };
                    items.push(send(h, TVM_INSERTITEMW, 0, &insert as *const _ as isize));
                }
            }
            last_child.insert(spec.parent, n);
        }
        // Open what's to be open among the new rows, and the rows they're in, which may have closed as theirs went: each
        // once.
        let mut open: Vec<usize> = (0..nl)
            .filter(|&n| keeps[n].is_none() && specs[n].expanded)
            .collect();
        open.extend(
            (0..nl)
                .filter(|&n| keeps[n].is_none())
                .filter_map(|n| specs[n].parent)
                .filter(|&q| specs[q].expanded),
        );
        open.sort_unstable();
        open.dedup();
        for n in open {
            send(h, TVM_EXPAND, TVE_EXPAND, items[n]);
        }
        items
    }

    /// Open the field for a folder of the tree, if it's there. Whether it opened.
    pub fn edit(&self, path: &Path) -> bool {
        let at = SHARED.with(|s| {
            let s = s.borrow();
            s.tree_nodes.iter().position(|n| {
                matches!(n, Node::Folder { .. } | Node::Pin(_)) && n.path() == Some(path)
            })
        });
        let Some(&item) = at.and_then(|i| self.items.get(i)) else {
            return false;
        };
        send(self.hwnd, TVM_ENSUREVISIBLE, 0, item);
        send(self.hwnd, TVM_EDITLABELW, 0, item) != 0
    }

    /// Which node an item of the tree is.
    fn node_at(h: HWND, item: isize) -> Option<usize> {
        if item == 0 {
            return None;
        }
        let mut it = TVITEMW {
            mask: TVITEM_MASK(TVIF_PARAM),
            hItem: HTREEITEM(item),
            ..Default::default()
        };
        (send(h, TVM_GETITEMW, 0, &mut it as *mut _ as isize) != 0).then_some(it.lParam.0 as usize)
    }
}

/// The folder under a point of the tree, and its item, for a drop: a folder, a pin, a user folder or a drive.
pub(super) fn hit_at(h: HWND, x: i32, y: i32) -> Option<(PathBuf, isize)> {
    let mut info = TVHITTESTINFO {
        pt: POINT { x, y },
        ..Default::default()
    };
    let item = send(h, TVM_HITTEST, 0, &mut info as *mut _ as isize);
    if item == 0 {
        return None;
    }
    let index = Tree::node_at(h, item)?;
    let node = SHARED.with(|s| s.borrow().tree_nodes.get(index).cloned())?;
    node.path().map(|p| (p.to_path_buf(), item))
}

/// A row of the tree as it's to be: under which row (by place), and what it shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Spec {
    pub parent: Option<usize>,
    pub name: String,
    pub icon: i32,
    pub children: bool,
    pub node: Node,
    pub expanded: bool,
}

impl Spec {
    /// The same row, wherever it is, though it may have become the current folder or stopped being it, or have children
    /// or be open now: that's changed in place ([`Tree::put_in`]). Taken out and put back for that, every row between
    /// the old current folder and the new one went, which kept the window busy for half a second (Armin, 7,000 folders).
    fn shows_as(&self, other: &Spec) -> bool {
        let place = |n: &Node| match n {
            Node::Folder { path, .. } => Node::Folder {
                path: path.clone(),
                here: false,
            },
            other => other.clone(),
        };
        (&self.name, self.icon, place(&self.node)) == (&other.name, other.icon, place(&other.node))
    }
}

/// What a row is, whatever its place: its folder or its title. No two rows of the tree are the same thing.
fn key(spec: &Spec) -> (u8, String) {
    match &spec.node {
        Node::Folder { path, .. } => (0, path.to_string_lossy().into_owned()),
        Node::Pin(path) => (1, path.to_string_lossy().into_owned()),
        Node::Place(path) => (2, path.to_string_lossy().into_owned()),
        Node::Heading(title) => (3, title.to_string()),
        Node::Pinned => (4, String::new()),
        Node::Checked => (5, String::new()),
        Node::Up => (6, spec.name.clone()),
    }
}

/// For each new row, the old one it is, if that's kept: the same thing in both, in the same order, under a kept row
/// (task #394). Only the others go and come, wherever they are: one folder losing its rows and another, far below,
/// getting some, put every row between them out and in again (Armin, 345 ms with 7,000 folders).
pub(super) fn align(old: &[Spec], new: &[Spec]) -> Vec<Option<usize>> {
    let old_at: std::collections::HashMap<(u8, String), usize> =
        old.iter().enumerate().map(|(i, s)| (key(s), i)).collect();
    let new_at: std::collections::HashMap<(u8, String), usize> =
        new.iter().enumerate().map(|(i, s)| (key(s), i)).collect();
    let mut keeps = vec![None; new.len()];
    let mut kept_old: Vec<Option<usize>> = vec![None; old.len()];
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < new.len() {
        let parents = match (old[i].parent, new[j].parent) {
            (None, None) => true,
            (Some(a), Some(b)) => kept_old[a] == Some(b),
            _ => false,
        };
        if parents && old[i].shows_as(&new[j]) {
            keeps[j] = Some(i);
            kept_old[i] = Some(j);
            i += 1;
            j += 1;
            continue;
        }
        // The new row is further on among the old ones: those before it went.
        if let Some(&o) = old_at.get(&key(&new[j])).filter(|&&o| o > i) {
            i = o;
            continue;
        }
        // The old row is further on among the new ones: those before it came.
        if let Some(&n) = new_at.get(&key(&old[i])).filter(|&&n| n > j) {
            j = n;
            continue;
        }
        // Neither: this one went and that one came.
        i += 1;
        j += 1;
    }
    keeps
}

/// A row kept where it is, told what changed: whether it has children (its arrow), and whether it's open. Whether it's
/// the current folder is drawn from `Shared::tree_nodes`, which has the new node.
fn touch_up(h: HWND, was: &Spec, now: &Spec, item: isize) {
    if was.children != now.children {
        let it = TVITEMW {
            mask: TVITEM_MASK(TVIF_CHILDREN),
            hItem: HTREEITEM(item),
            cChildren: TVITEMEXW_CHILDREN(i32::from(now.children)),
            ..Default::default()
        };
        send(h, TVM_SETITEMW, 0, &it as *const _ as isize);
    }
    if now.expanded && !was.expanded {
        send(h, TVM_EXPAND, TVE_EXPAND, item);
    }
    // Folded, its state says so too, also if the control wouldn't fold a row that had no rows any more.
    if was.expanded && !now.expanded {
        const TVIS_EXPANDED: u32 = 0x0020;
        let it = TVITEMW {
            mask: TVITEM_MASK(TVIF_STATE),
            hItem: HTREEITEM(item),
            state: windows::Win32::UI::Controls::TREE_VIEW_ITEM_STATE_FLAGS(0),
            stateMask: windows::Win32::UI::Controls::TREE_VIEW_ITEM_STATE_FLAGS(TVIS_EXPANDED),
            ..Default::default()
        };
        send(h, TVM_SETITEMW, 0, &it as *const _ as isize);
    }
}

/// The same drive: `C:\` and `c:\` alike.
fn same_root(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

/// The heading under this point folded, or unfolded, and remembered so for the next time the tree is drawn (JD: the
/// arrow before Drives didn't fold it).
fn fold(h: HWND, x: i32, y: i32, title: &str) {
    let mut info = TVHITTESTINFO {
        pt: POINT { x, y },
        ..Default::default()
    };
    let item = send(h, TVM_HITTEST, 0, &mut info as *mut _ as isize);
    if item == 0 {
        return;
    }
    SHARED.with(|s| {
        let folded = &mut s.borrow_mut().tree_folded;
        if !folded.remove(title) {
            folded.insert(title.to_string());
        }
    });
    send(h, TVM_EXPAND, TVE_TOGGLE, item);
}

/// The node under a point of the tree, and whether it was its arrow.
fn hit(h: HWND, x: i32, y: i32) -> Option<(Node, bool)> {
    let mut info = TVHITTESTINFO {
        pt: POINT { x, y },
        ..Default::default()
    };
    let item = send(h, TVM_HITTEST, 0, &mut info as *mut _ as isize);
    let on = info.flags.0
        & (TVHT_ONITEM | TVHT_ONITEMBUTTON | TVHT_ONITEMRIGHT | TVHT_ONITEMINDENT)
        != 0;
    if item == 0 || !on {
        return None;
    }
    let index = Tree::node_at(h, item)?;
    let node = SHARED.with(|s| s.borrow().tree_nodes.get(index).cloned())?;
    let button = info.flags.0 & TVHT_ONITEMBUTTON != 0 || on_button_slot(h, item, x);
    Some((node, button))
}

/// Whether `x` is in the room of a row's arrow, the whole slot just left of its icon and the row's full height: the
/// arrow itself is a few pixels, and a click a pixel beside it missed (JD). Only for a row that has its arrow.
fn on_button_slot(h: HWND, item: isize, x: i32) -> bool {
    let mut it = TVITEMW {
        mask: TVITEM_MASK(TVIF_CHILDREN),
        hItem: HTREEITEM(item),
        ..Default::default()
    };
    if send(h, TVM_GETITEMW, 0, &mut it as *mut _ as isize) == 0 || it.cChildren.0 == 0 {
        return false;
    }
    let mut text = RECT::default();
    // TVM_GETITEMRECT takes the item in the rectangle's place and, told so, gives the text's bounds.
    // SAFETY: a rectangle that lives through the call.
    unsafe { std::ptr::write(&mut text as *mut RECT as *mut isize, item) };
    if send(h, TVM_GETITEMRECT, 1, &mut text as *mut _ as isize) == 0 {
        return false;
    }
    let images = send(h, TVM_GETIMAGELIST, TVSIL_NORMAL, 0);
    let mut icon = 16;
    if images != 0 {
        let (mut w, mut hh) = (16, 16);
        // SAFETY: the tree's own image list.
        unsafe {
            let _ = windows::Win32::UI::Controls::ImageList_GetIconSize(
                windows::Win32::UI::Controls::HIMAGELIST(images),
                Some(&mut w),
                Some(&mut hh),
            );
        }
        icon = w;
    }
    const TVM_GETINDENT: u32 = 0x1106;
    let indent = send(h, TVM_GETINDENT, 0, 0) as i32;
    let icon_left = text.left - icon - 3;
    x >= icon_left - indent.max(icon) && x < icon_left
}

/// [`tree_proc_body`], with a panic in it caught ([`super::guarded`]).
pub(super) unsafe extern "system" fn tree_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    let _pressing = super::Pressing::on(msg);
    super::guarded(
        "tree_proc",
        || unsafe { DefSubclassProc(h, msg, wp, lp) },
        || unsafe { tree_proc_body(h, msg, wp, lp, id, data) },
    )
}

unsafe fn tree_proc_body(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let (x, y) = (
        (lp.0 & 0xFFFF) as i16 as i32,
        ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
    );
    match msg {
        WM_LBUTTONDOWN => {
            match hit(h, x, y) {
                Some((Node::Folder { path, .. }, true)) => push(Event::TreeToggle(path)),
                // A drive's arrow goes into it, as a click on it does: its folders hang under it then.
                Some((Node::Place(path), true)) => {
                    push(Event::TakeKeys(true));
                    push(Event::TreeClick {
                        path: Some(path),
                        here: false,
                    });
                }
                // A heading folds and unfolds, by its arrow or anywhere on it, as Explorer's top rows do.
                Some((Node::Heading(title), _)) => fold(h, x, y, title),
                Some((Node::Pinned, _)) => fold(h, x, y, "Pinned"),
                Some((node, false)) => {
                    let click = match &node {
                        Node::Pinned | Node::Heading(_) => None,
                        // Its x, at the end where the number is, unchecks them all.
                        Node::Checked if on_checked_x(h, x) => Some(Event::UncheckAll),
                        Node::Checked => Some(Event::ToChecked),
                        Node::Place(path) => Some(Event::TreeClick {
                            path: Some(path.clone()),
                            here: false,
                        }),
                        Node::Up => Some(Event::TreeClick {
                            path: None,
                            here: false,
                        }),
                        Node::Pin(path) => Some(Event::TreeClick {
                            path: Some(path.clone()),
                            here: false,
                        }),
                        Node::Folder { path, here } => Some(Event::TreeClick {
                            path: Some(path.clone()),
                            here: *here,
                        }),
                    };
                    SHARED
                        .with(|s| s.borrow_mut().tree_pressed = node.path().map(Path::to_path_buf));
                    match node.dragged() {
                        // A folder that can be dragged is gone into when the button comes up, if it wasn't a drag.
                        Some(path) => {
                            push(Event::TakeKeys(true));
                            super::press(h, x, y, vec![path.to_path_buf()], click, None);
                            let _ = SetCapture(h);
                        }
                        None => click.into_iter().for_each(push),
                    }
                }
                _ => push(Event::TakeKeys(true)),
            }
            super::give_back_keyboard();
            return LRESULT(0);
        }
        WM_LBUTTONDBLCLK => {
            // The first click can have changed the tree (a branch closed); the second opens only what the first was on.
            let pressed = SHARED.with(|s| s.borrow_mut().tree_pressed.take());
            let same = |p: &Path| pressed.as_deref() == Some(p);
            match hit(h, x, y) {
                Some((Node::Folder { path, .. }, true)) => push(Event::TreeToggle(path)),
                Some((Node::Folder { path, here }, false)) if same(&path) => {
                    push(Event::TreeOpen { path, here })
                }
                Some((Node::Pin(path) | Node::Place(path), false)) if same(&path) => {
                    push(Event::TreeOpen { path, here: false })
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => super::maybe_drag(h, x, y, wp.0),
        WM_LBUTTONUP => {
            super::release();
            let _ = ReleaseCapture();
        }
        WM_CAPTURECHANGED => SHARED.with(|s| s.borrow_mut().press = None),
        WM_RBUTTONDOWN => {
            super::give_back_keyboard();
            if let Some((Node::Checked, _)) = hit(h, x, y) {
                super::checked_menu(h, x, y);
                return LRESULT(0);
            }
            if let Some((node, false)) = hit(h, x, y) {
                if let Some(path) = node.path() {
                    let pinned = SHARED.with(|s| s.borrow().pins.iter().any(|p| p == path));
                    super::folder_menu(h, x, y, path, pinned, None, None, None, None);
                }
            }
            return LRESULT(0);
        }
        WM_COMMAND if ((wp.0 >> 16) & 0xFFFF) as u32 == EN_CHANGE => {
            field_changed(HWND(lp.0 as *mut core::ffi::c_void));
        }
        WM_CTLCOLOREDIT => {
            return LRESULT(super::field_colors(windows::Win32::Graphics::Gdi::HDC(
                wp.0 as *mut core::ffi::c_void,
            )))
        }
        WM_SETFOCUS if SHARED.with(|s| s.borrow().renaming.is_none()) => {
            let pane = SHARED.with(|s| s.borrow().pane);
            let _ = PostMessageW(Some(hwnd(pane)), WM_APP_BOUNCE, WPARAM(0), LPARAM(0));
        }
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

/// The tree's own drawing: the way up and "Pinned" in grey.
pub(super) unsafe fn custom_draw(lp: LPARAM) -> isize {
    let cd = &mut *(lp.0 as *mut NMTVCUSTOMDRAW);
    match cd.nmcd.dwDrawStage.0 {
        CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW,
        CDDS_ITEMPREPAINT => {
            let node = SHARED.with(|s| {
                s.borrow()
                    .tree_nodes
                    .get(cd.nmcd.lItemlParam.0 as usize)
                    .cloned()
            });
            // Headings are dim; This PC is a row of its own, as in Explorer.
            let heading = matches!(&node, Some(Node::Heading(title)) if *title != "This PC");
            if heading || matches!(node, Some(Node::Up | Node::Pinned)) {
                let dark = SHARED.with(|s| s.borrow().dark);
                cd.clrText = super::rgb(if dark {
                    super::DARK.dim
                } else {
                    super::LIGHT.dim
                });
            }
            if node.as_ref().is_some_and(has_eye) || node == Some(Node::Checked) || heading {
                return CDRF_NOTIFYPOSTPAINT;
            }
            CDRF_DODEFAULT
        }
        CDDS_ITEMPOSTPAINT => {
            let item = cd.nmcd.dwItemSpec as isize;
            let node = SHARED.with(|s| {
                s.borrow()
                    .tree_nodes
                    .get(cd.nmcd.lItemlParam.0 as usize)
                    .cloned()
            });
            if node == Some(Node::Checked) {
                let tree = (*(lp.0 as *const NMHDR)).hwndFrom;
                // The sheet the tree draws for an icon it doesn't have goes first (Armin: white corners round the check).
                blank_icon(cd, tree, item);
                paint_checked(cd, tree, item);
                return CDRF_DODEFAULT;
            }
            if matches!(&node, Some(Node::Heading(title)) if *title != "This PC")
                || node == Some(Node::Pinned)
            {
                let tree = (*(lp.0 as *const NMHDR)).hwndFrom;
                blank_icon(cd, tree, item);
                return CDRF_DODEFAULT;
            }
            // The eye after the name of where the viewer is, as the list marks the photo on screen.
            let mut r = RECT::default();
            // TVM_GETITEMRECT takes the item in the rectangle's place and, told so, gives the text's bounds.
            std::ptr::write(&mut r as *mut RECT as *mut isize, item);
            let tree = (*(lp.0 as *const NMHDR)).hwndFrom;
            if send(tree, TVM_GETITEMRECT, 1, &mut r as *mut _ as isize) != 0 {
                let (dark, scale) = SHARED.with(|s| (s.borrow().dark, s.borrow().scale));
                let w = (18.0 * scale) as i32;
                let at = RECT {
                    left: r.right + (4.0 * scale) as i32,
                    right: r.right + (4.0 * scale) as i32 + w,
                    ..r
                };
                let color = if dark {
                    super::DARK.text
                } else {
                    super::LIGHT.text
                };
                super::draw_eye(cd.nmcd.hdc, at, (13.0 * scale).round() as i32, color);
            }
            CDRF_DODEFAULT
        }
        _ => CDRF_DODEFAULT,
    }
}

/// An index of no icon in the system's list: the tree leaves the room for it, and draws nothing.
const NO_ICON: i32 = 0x3FFF_FFFF;

/// Whether a click at `x` is on the Checked entry's x, at the end of its row where the number is.
fn on_checked_x(tree: HWND, x: i32) -> bool {
    let (count, scale) = SHARED.with(|s| (s.borrow().checked_files, s.borrow().scale));
    let mut client = RECT::default();
    // SAFETY: our own control's size.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(tree, &mut client);
    }
    count > 0 && x >= client.right - (26.0 * scale) as i32
}

/// The Checked entry over what the tree drew: a check in a circle of the accent in the icon's room, and at the end of the
/// row how many, or the x while it's under the pointer. Nothing at the end for none.
/// A heading's icon room left empty: the tree draws something there for an icon it doesn't have, so it's painted over in
/// the colour the row has just been given beside its name (hovered or not).
unsafe fn blank_icon(cd: &NMTVCUSTOMDRAW, tree: HWND, item: isize) {
    let mut text = RECT::default();
    std::ptr::write(&mut text as *mut RECT as *mut isize, item);
    if send(tree, TVM_GETITEMRECT, 1, &mut text as *mut _ as isize) == 0 {
        return;
    }
    let images = send(tree, TVM_GETIMAGELIST, TVSIL_NORMAL, 0);
    let (mut w, mut h) = (16, 16);
    if images != 0 {
        let list = windows::Win32::UI::Controls::HIMAGELIST(images);
        let _ =
            windows::Win32::UI::Controls::ImageList_GetIconSize(list, Some(&mut w), Some(&mut h));
    }
    let hdc = cd.nmcd.hdc;
    let mid = (text.top + text.bottom) / 2;
    let back = windows::Win32::Graphics::Gdi::GetPixel(hdc, text.right + 2, mid);
    if back.0 == u32::MAX {
        return; // CLR_INVALID: off the drawing
    }
    let room = RECT {
        left: text.left - w - 4,
        top: text.top,
        right: text.left,
        bottom: text.bottom,
    };
    let brush = CreateSolidBrush(back);
    let _ = windows::Win32::Graphics::Gdi::FillRect(hdc, &room, brush);
    let _ = DeleteObject(HGDIOBJ(brush.0));
}

unsafe fn paint_checked(cd: &NMTVCUSTOMDRAW, tree: HWND, item: isize) {
    let mut text = RECT::default();
    // TVM_GETITEMRECT takes the item in the rectangle's place and, told so, gives the text's bounds.
    std::ptr::write(&mut text as *mut RECT as *mut isize, item);
    if send(tree, TVM_GETITEMRECT, 1, &mut text as *mut _ as isize) == 0 {
        return;
    }
    let (dark, scale, count, font) = SHARED.with(|s| {
        let s = s.borrow();
        (s.dark, s.scale, s.checked_files, s.icon_font)
    });
    let hdc = cd.nmcd.hdc;
    // The icon's room: the size of the list's small icons, just before the name.
    let images = send(tree, TVM_GETIMAGELIST, TVSIL_NORMAL, 0);
    let (mut w, mut h) = (16, 16);
    if images != 0 {
        let list = windows::Win32::UI::Controls::HIMAGELIST(images);
        let _ =
            windows::Win32::UI::Controls::ImageList_GetIconSize(list, Some(&mut w), Some(&mut h));
    }
    let side = (w.min(h) as f64 * 0.9) as i32;
    let right = text.left - (3.0 * scale) as i32;
    let left = right - w + (w - side) / 2;
    let top = (text.top + text.bottom - side) / 2;
    // A check in a disc of the accent, as the rows' checks are, both smooth.
    let at = RECT {
        left,
        top,
        right: left + side,
        bottom: top + side,
    };
    super::draw_disc(hdc, at, side, super::accent());
    let check = ((side as f64) * 0.56).round() as i32;
    super::draw_icon(hdc, at, check, 0xFFFFFF, blaze_ui::icon::Icon::Check);
    SetBkMode(hdc, TRANSPARENT);
    if count == 0 {
        return;
    }
    // At the end of the row: how many, or the x under the pointer.
    let mut client = RECT::default();
    let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(tree, &mut client);
    let pad = (8.0 * scale) as i32;
    let mut end = RECT {
        left: text.right,
        right: client.right - pad,
        ..text
    };
    let dim = if dark {
        super::DARK.dim
    } else {
        super::LIGHT.dim
    };
    SetTextColor(hdc, super::rgb(dim));
    if cd.nmcd.uItemState.0 & CDIS_HOT != 0 {
        let old = SelectObject(hdc, HGDIOBJ(font as *mut core::ffi::c_void));
        let x = wide("\u{E711}"); // Segoe Fluent Icons: Cancel
        DrawTextW(
            hdc,
            &mut x.clone()[..x.len() - 1],
            &mut end,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
    } else {
        let words = wide(&crate::browse_pane::group(count));
        DrawTextW(
            hdc,
            &mut words.clone()[..words.len() - 1],
            &mut end,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

/// Whether a row of the tree is where the viewer is: its folder (`AppCore::browse_eye_in_tree`), or "Viewing" while the
/// viewer has those files.
fn has_eye(node: &Node) -> bool {
    SHARED.with(|s| {
        let s = s.borrow();
        match node {
            Node::Folder { path, .. } => s.tree_eye.as_deref() == Some(path.as_path()),
            _ => false,
        }
    })
}

#[allow(dead_code)]
fn _types(_: &NMHDR, _: &NMCUSTOMDRAW) {}

/// The system's small icon for a kind of place, from its stock icons: by kind, never by looking at the drive.
fn stock_icon(kind: crate::browse_places::Kind) -> Option<i32> {
    use crate::browse_places::Kind;
    use windows::Win32::UI::Shell::{
        SHGetStockIconInfo, SHGSI_SMALLICON, SHGSI_SYSICONINDEX, SHSTOCKICONID, SHSTOCKICONINFO,
        SIID_DRIVECD, SIID_DRIVEFIXED, SIID_DRIVENET, SIID_DRIVEREMOVE, SIID_FOLDER, SIID_USERS,
    };
    let id: SHSTOCKICONID = match kind {
        Kind::Home => SIID_USERS,
        Kind::Folder => SIID_FOLDER,
        Kind::Drive => SIID_DRIVEFIXED,
        Kind::Removable => SIID_DRIVEREMOVE,
        Kind::Network => SIID_DRIVENET,
        Kind::Disc => SIID_DRIVECD,
    };
    let mut info = SHSTOCKICONINFO {
        cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a structure the call fills in; only the index into the system's image list is taken from it.
    unsafe { SHGetStockIconInfo(id, SHGSI_SYSICONINDEX | SHGSI_SMALLICON, &mut info).ok()? };
    Some(info.iSysImageIndex)
}

/// This PC's own icon, as File Explorer shows it: the shell's, for its place in the namespace. Nothing is asked of a
/// drive for it.
fn this_pc_icon() -> Option<i32> {
    use windows::Win32::UI::Shell::{
        SHGetFileInfoW, SHGetSpecialFolderLocation, CSIDL_DRIVES, SHFILEINFOW, SHGFI_PIDL,
        SHGFI_SMALLICON, SHGFI_SYSICONINDEX,
    };
    // SAFETY: the shell gives an item list for This PC, which is given back once its icon's index is read.
    unsafe {
        let pidl = SHGetSpecialFolderLocation(None, CSIDL_DRIVES as i32).ok()?;
        let mut info = SHFILEINFOW::default();
        let found = SHGetFileInfoW(
            windows::core::PCWSTR(pidl as *const u16),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
        );
        windows::Win32::System::Com::CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
        (found != 0).then_some(info.iIcon)
    }
}

/// The tree's field for a folder's name (task #360): only one the pane opened, and what's typed goes to the core.
pub(super) unsafe fn label_edit(code: u32, lp: LPARAM) -> isize {
    use windows::Win32::UI::Controls::NMTVDISPINFOW;
    let renaming = SHARED.with(|s| s.borrow().renaming.clone());
    if code == TVN_BEGINLABELEDITW {
        let Some(Renaming::Tree { text, why, .. }) = renaming else {
            return 1;
        };
        let tree = (*(lp.0 as *const NMHDR)).hwndFrom;
        let edit = HWND(send(tree, TVM_GETEDITCONTROL, 0, 0) as *mut core::ffi::c_void);
        field_opened(edit, &text, true, why.as_deref());
        return 0;
    }
    let info = &*(lp.0 as *const NMTVDISPINFOW);
    let typed =
        (!info.item.pszText.is_null()).then(|| info.item.pszText.to_string().unwrap_or_default());
    let (confirmed, escaped, seen) = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        s.renaming = None;
        (
            std::mem::take(&mut s.field_confirmed),
            std::mem::take(&mut s.field_escaped),
            s.field_seen.take(),
        )
    });
    // A name goes to the core only if somebody gave it, as in the list (`Shared::field_confirmed`); a field the tree ended by
    // itself comes back with what was typed.
    match renaming {
        Some(Renaming::Tree {
            path, what, text, ..
        }) if confirmed => {
            let name = seen.map(|(t, _)| t).or(typed);
            if let Some(name) = name.filter(|n| *n != text) {
                push(Event::RenameFolder { path, what, name });
            }
        }
        Some(Renaming::Tree {
            path,
            what: named,
            text,
            why,
        }) if !escaped => {
            let typed = seen.map(|(t, _)| t).or(typed).unwrap_or(text);
            let what = Renaming::Tree {
                path,
                what: named,
                text: typed.clone(),
                why,
            };
            SHARED.with(|s| {
                s.borrow_mut().reopen = Some(super::Kept {
                    what,
                    typed,
                    sel: 0,
                    tries: 0,
                })
            });
        }
        _ => {}
    }
    field_closed();
    0
}

#[cfg(test)]
mod diff_tests {
    use super::*;

    fn row(parent: Option<usize>, name: &str) -> Spec {
        Spec {
            parent,
            name: name.into(),
            icon: 0,
            children: false,
            node: Node::Folder {
                path: PathBuf::from(name),
                here: false,
            },
            expanded: false,
        }
    }

    fn kept(keeps: &[Option<usize>]) -> usize {
        keeps.iter().flatten().count()
    }

    /// A folder's children read: only they come; what's before and after stays.
    #[test]
    fn only_what_changed_is_put_in() {
        let old = vec![
            row(None, "a"),
            row(None, "b"),
            row(Some(1), "b1"),
            row(None, "c"),
        ];
        let mut new = old.clone();
        new.insert(3, row(Some(1), "b2"));
        assert_eq!(
            align(&old, &new),
            vec![Some(0), Some(1), Some(2), None, Some(3)]
        );
        assert_eq!(kept(&align(&old, &old)), 4);
    }

    /// The current folder far away from the one before: only which one it is changed, in place, and no row goes.
    #[test]
    fn another_current_folder_changes_nothing_in_between() {
        let mut old: Vec<Spec> = (0..1000).map(|i| row(None, &format!("f{i}"))).collect();
        old[10].node = Node::Folder {
            path: PathBuf::from("f10"),
            here: true,
        };
        let mut new = old.clone();
        new[10].node = Node::Folder {
            path: PathBuf::from("f10"),
            here: false,
        };
        new[990].node = Node::Folder {
            path: PathBuf::from("f990"),
            here: true,
        };
        new[990].expanded = true;
        new[990].children = true;
        assert_eq!(kept(&align(&old, &new)), 1000);
    }

    /// One folder loses its rows and another, far below, gets some: every row between them stays (Armin: 345 ms).
    #[test]
    fn two_changes_far_apart_keep_what_is_between() {
        let mut old = vec![row(None, "a"), row(Some(0), "a1"), row(Some(0), "a2")];
        old.extend((0..500).map(|i| row(None, &format!("m{i}"))));
        old.push(row(None, "z"));
        let mut new = vec![row(None, "a")];
        new.extend((0..500).map(|i| row(None, &format!("m{i}"))));
        new.push(row(None, "z"));
        new.push(row(Some(501), "z1"));
        let keeps = align(&old, &new);
        assert_eq!(kept(&keeps), 502, "a, the 500 between and z");
        assert_eq!(keeps[501], Some(503), "z is z");
        assert_eq!(keeps[502], None, "z1 is new");
    }

    /// A row whose parent changed isn't kept: its parent would take it along.
    #[test]
    fn a_row_kept_has_its_parent_kept() {
        // x was under a; now under the new b.
        let old = vec![row(None, "a"), row(Some(0), "x")];
        let new = vec![row(None, "a"), row(None, "b"), row(Some(1), "x")];
        assert_eq!(align(&old, &new), vec![Some(0), None, None]);
    }

    /// Everything else: all of it again.
    #[test]
    fn nothing_in_common_is_all_new() {
        let old = vec![row(None, "a")];
        let new = vec![row(None, "b")];
        assert_eq!(align(&old, &new), vec![None]);
        assert_eq!(align(&[], &new), vec![None]);
    }
}
