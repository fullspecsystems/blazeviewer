//! Files dropped on Browse (task #360): onto a folder's row in the list or the grid, a folder of the tree (Pinned and
//! Favorites too), or beside the rows for the folder listed. From Explorer, or from Browse itself.
//!
//! What a drop would do is the core's to say (`AppCore::browse_put_does`), and these callbacks can't reach the core: the
//! pane notes each question, its next turn asks the core, and the pointer shows the answer from then on. Windows asks
//! again every few tens of milliseconds while somebody holds still, so the lag is a turn. A drag that began in Browse is
//! the exception: Windows runs its own loop while it lasts, the app's turns wait, and the sign is decided here, from the
//! paths alone.
//!
//! The core moves or copies the files itself, so the source is only ever told they were copied: one told "moved"
//! would delete them itself, before the core has done anything.

use std::path::{Path, PathBuf};

use blaze_app_core::app_core_impl::browse_put::Put;
use blaze_app_core::quick_sort::SortMode;
use windows::core::{implement, Ref};
use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, RevokeDragDrop, DROPEFFECT, DROPEFFECT_COPY,
    DROPEFFECT_MOVE, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{MODIFIERKEYS_FLAGS, SFGAO_FOLDER, SFGAO_STREAM};
use windows::Win32::UI::Shell::{
    IShellItemArray, SHCreateShellItemArrayFromDataObject, SIGDN_FILESYSPATH,
};

use super::win::*;
use super::{hwnd, push, send, SHARED};
use crate::browse_pane::Event;

/// A drag over the pane: what's dragged, and where it would go.
#[derive(Clone, Default)]
pub(super) struct Dropping {
    /// The files and folders, a folder's path ending in a separator so that the core needn't ask a drive which it is.
    pub files: Vec<PathBuf>,
    /// It began in Browse.
    pub ours: bool,
    /// The folder it would go into, and how.
    pub folder: Option<PathBuf>,
    pub how: Option<Put>,
    /// The row or tree item lit up as the place it goes.
    lit: Option<(bool, isize)>,
}

/// The core's answer for one question, from the pane's turn: what dropping the files there would do.
#[derive(Clone)]
pub(super) struct Answer {
    pub folder: PathBuf,
    pub how: Put,
    pub does: Option<SortMode>,
}

#[implement(IDropTarget)]
pub(super) struct Target {
    window: isize,
    tree: bool,
}

/// Make the list and the tree places to drop files on. Undone by [`revoke`].
pub(super) fn register(list: HWND, tree: HWND) {
    for (window, is_tree) in [(list, false), (tree, true)] {
        let target: IDropTarget = Target {
            window: window.0 as isize,
            tree: is_tree,
        }
        .into();
        // SAFETY: OLE was initialized on this thread by winit; the window is ours and outlives the registration.
        unsafe {
            let _ = RegisterDragDrop(window, &target);
        }
    }
}

pub(super) fn revoke(list: HWND, tree: HWND) {
    for window in [list, tree] {
        // SAFETY: windows registered in `register`.
        unsafe {
            let _ = RevokeDragDrop(window);
        }
    }
}

/// How a drop is asked for by the keys held: Ctrl copies, Shift moves, as in Explorer.
fn how(keys: MODIFIERKEYS_FLAGS) -> Put {
    const MK_SHIFT: u32 = 0x4;
    const MK_CONTROL: u32 = 0x8;
    match keys.0 {
        k if k & MK_CONTROL != 0 => Put::Copy,
        k if k & MK_SHIFT != 0 => Put::Move,
        _ => Put::Usual,
    }
}

/// The files and folders in what's dragged from another program, a folder's path ending in a separator. A ZIP is a
/// file, though the shell calls it a folder too: it's a stream as well.
unsafe fn files_of(data: &IDataObject) -> Vec<PathBuf> {
    let Ok(items) = SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data) else {
        return Vec::new();
    };
    let count = items.GetCount().unwrap_or(0);
    (0..count)
        .filter_map(|i| {
            let item = items.GetItemAt(i).ok()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = name.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(name.0 as *const _));
            let path = path?;
            let attrs = item
                .GetAttributes(SFGAO_FOLDER | SFGAO_STREAM)
                .unwrap_or_default();
            let folder = attrs.0 & SFGAO_FOLDER.0 != 0 && attrs.0 & SFGAO_STREAM.0 == 0;
            Some(match folder {
                true if !path.ends_with('\\') => PathBuf::from(format!("{path}\\")),
                _ => PathBuf::from(path),
            })
        })
        .collect()
}

/// A path as the core compares it: without the separator that marks a folder.
fn plain(p: &Path) -> &Path {
    let s = p.as_os_str().to_str().unwrap_or_default();
    match s.strip_suffix(['\\', '/']) {
        Some(rest) if !rest.ends_with(':') => Path::new(rest),
        _ => p,
    }
}

impl Target {
    /// Where a point of the screen would put the files: a folder's row, or beside the rows the folder listed; in the
    /// tree, the folder under it. And the row or item to light up.
    unsafe fn place_at(&self, pt: &POINTL) -> (Option<PathBuf>, Option<(bool, isize)>) {
        let h = hwnd(self.window);
        let mut p = POINT { x: pt.x, y: pt.y };
        let _ = ScreenToClient(h, &mut p);
        if self.tree {
            return match super::tree::hit_at(h, p.x, p.y) {
                Some((path, item)) => (Some(path), Some((true, item))),
                None => (None, None),
            };
        }
        let row = super::list_hit(h, p.x, p.y).map(|(row, _)| row);
        SHARED.with(|s| {
            let s = s.borrow();
            match row.and_then(|row| s.rows.get(row).map(|r| (row, r))) {
                Some((row, r)) if r.folder => (r.path.clone(), Some((false, row as isize))),
                _ => (s.listed_folder.clone(), None),
            }
        })
    }

    /// The sign at the pointer, and what's noted for the core to answer.
    unsafe fn over(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) {
        let (folder, lit) = self.place_at(pt);
        let how = how(keys);
        light(lit);
        let shown = SHARED.with(|s| {
            let mut s = s.borrow_mut();
            let Some(d) = s.dropping.as_mut() else {
                return DROPEFFECT_NONE;
            };
            d.folder = folder.clone();
            d.how = Some(how);
            let Some(folder) = folder else {
                return DROPEFFECT_NONE;
            };
            if d.ours {
                // The app's turns wait while its own drag lasts: decided from the paths, as the core would.
                let moves = |f: &PathBuf| {
                    let f = plain(f);
                    f.parent() != Some(folder.as_path()) && !folder.starts_with(f)
                };
                return match d.files.iter().any(moves) {
                    true => DROPEFFECT_COPY,
                    false => DROPEFFECT_NONE,
                };
            }
            match &s.put_answer {
                Some(a) if a.folder == folder && a.how == how => match a.does {
                    Some(SortMode::Move) => DROPEFFECT_MOVE,
                    Some(_) => DROPEFFECT_COPY,
                    None => DROPEFFECT_NONE,
                },
                _ => DROPEFFECT_NONE, // the core hasn't been asked yet: next turn
            }
        });
        if !effect.is_null() {
            let allowed = *effect;
            *effect = DROPEFFECT(shown.0 & allowed.0);
            // A source that can't move still gets a copy, which is what's done for it anyway.
            if effect.read() == DROPEFFECT_NONE
                && shown == DROPEFFECT_MOVE
                && allowed.0 & DROPEFFECT_COPY.0 != 0
            {
                *effect = DROPEFFECT_COPY;
            }
        }
    }
}

/// Light up the row or tree item a drop would go into, and put out the one before.
unsafe fn light(now: Option<(bool, isize)>) {
    let (was, list, tree) = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        let was = s
            .dropping
            .as_mut()
            .and_then(|d| std::mem::replace(&mut d.lit, now));
        (was, s.list, s.tree)
    });
    if was == now {
        return;
    }
    const LVIS_DROPHILITED: u32 = 0x0008;
    const TVGN_DROPHILITE: usize = 0x0008;
    let state = |row: isize, on: bool| {
        let item = windows::Win32::UI::Controls::LVITEMW {
            mask: windows::Win32::UI::Controls::LIST_VIEW_ITEM_FLAGS(LVIF_STATE),
            state: windows::Win32::UI::Controls::LIST_VIEW_ITEM_STATE_FLAGS(if on {
                LVIS_DROPHILITED
            } else {
                0
            }),
            stateMask: windows::Win32::UI::Controls::LIST_VIEW_ITEM_STATE_FLAGS(LVIS_DROPHILITED),
            ..Default::default()
        };
        send(
            hwnd(list),
            LVM_SETITEMSTATE,
            row as usize,
            &item as *const _ as isize,
        );
    };
    if let Some((false, row)) = was {
        state(row, false);
    }
    if let Some((true, _)) = was {
        send(hwnd(tree), TVM_SELECTITEM, TVGN_DROPHILITE, 0);
    }
    match now {
        Some((false, row)) => state(row, true),
        Some((true, item)) => {
            send(hwnd(tree), TVM_SELECTITEM, TVGN_DROPHILITE, item);
        }
        None => {}
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let own = SHARED.with(|s| s.borrow().own_drag.clone());
        let files = match (own, data.as_ref()) {
            (Some(files), _) => files,
            // SAFETY: the data object Windows hands us for the length of this call.
            (None, Some(data)) => unsafe { files_of(data) },
            (None, None) => Vec::new(),
        };
        let ours = SHARED.with(|s| s.borrow().own_drag.is_some());
        SHARED.with(|s| {
            s.borrow_mut().dropping = Some(Dropping {
                files,
                ours,
                ..Default::default()
            })
        });
        // SAFETY: a point and an effect Windows gives us for this call.
        unsafe { self.over(keys, pt, effect) };
        Ok(())
    }

    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // SAFETY: as above.
        unsafe { self.over(keys, pt, effect) };
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        // SAFETY: our own controls.
        unsafe { light(None) };
        SHARED.with(|s| s.borrow_mut().dropping = None);
        Ok(())
    }

    fn Drop(
        &self,
        _data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // SAFETY: as above.
        unsafe { self.over(keys, pt, effect) };
        let dropped = SHARED.with(|s| s.borrow_mut().dropping.take());
        // SAFETY: our own controls.
        unsafe { light(None) };
        let went = !effect.is_null() && unsafe { effect.read() } != DROPEFFECT_NONE;
        if let Some(Dropping {
            files,
            folder: Some(folder),
            how: Some(how),
            ..
        }) = dropped.filter(|_| went)
        {
            push(Event::Put { files, folder, how });
        }
        // The core does it: the source only ever hears that the files were copied, so that it deletes nothing.
        if !effect.is_null() && went {
            // SAFETY: the effect Windows gave us for this call.
            unsafe { *effect = DROPEFFECT_COPY };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_ask_for_a_copy_or_a_move_as_in_explorer() {
        assert_eq!(how(MODIFIERKEYS_FLAGS(0)), Put::Usual);
        assert_eq!(how(MODIFIERKEYS_FLAGS(0x8)), Put::Copy, "Ctrl");
        assert_eq!(how(MODIFIERKEYS_FLAGS(0x4)), Put::Move, "Shift");
        assert_eq!(
            how(MODIFIERKEYS_FLAGS(0xC)),
            Put::Copy,
            "Ctrl and Shift: Ctrl wins, as for a copy"
        );
    }

    #[test]
    fn a_folder_is_compared_without_its_separator_but_a_drive_keeps_it() {
        assert_eq!(
            plain(Path::new(r"C:\photos\trip\")),
            Path::new(r"C:\photos\trip")
        );
        assert_eq!(
            plain(Path::new(r"C:\photos\a.jpg")),
            Path::new(r"C:\photos\a.jpg")
        );
        assert_eq!(plain(Path::new(r"C:\")), Path::new(r"C:\"));
    }
}
