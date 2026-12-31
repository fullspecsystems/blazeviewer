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
//!
//! What's shown is what's done: the shell's drag image says "Move to …" or "Copy to …" from a drop description on the
//! data object, set here by what the core will do, also where the effect that Windows allows is only Copy (a drag
//! that began in Browse offers other programs no more than that).

use std::path::{Path, PathBuf};

use blaze_app_core::app_core_impl::browse_put::Put;
use blaze_app_core::quick_sort::SortMode;
use windows::core::{implement, Ref};
use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, RevokeDragDrop, DROPEFFECT, DROPEFFECT_COPY,
    DROPEFFECT_MOVE, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{MODIFIERKEYS_FLAGS, SFGAO_FOLDER, SFGAO_STREAM};
use windows::Win32::UI::Shell::{
    CLSID_DragDropHelper, IDropTargetHelper, IShellItemArray, SHCreateShellItemArrayFromDataObject,
    DROPDESCRIPTION, DROPIMAGETYPE, DROPIMAGE_COPY, DROPIMAGE_INVALID, DROPIMAGE_MOVE,
    DROPIMAGE_NONE, SIGDN_FILESYSPATH,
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
    /// What's dragged, for its drop description, while it's over this window.
    data: std::cell::RefCell<Option<IDataObject>>,
    /// The shell's helper that draws the drag image over this window.
    helper: Option<IDropTargetHelper>,
}

/// Make the list and the tree places to drop files on. Undone by [`revoke`].
pub(super) fn register(list: HWND, tree: HWND) {
    for (window, is_tree) in [(list, false), (tree, true)] {
        // SAFETY: the shell's drag-image helper, a plain COM object on this thread.
        let helper = unsafe {
            CoCreateInstance::<_, IDropTargetHelper>(
                &CLSID_DragDropHelper,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .ok()
        };
        let target: IDropTarget = Target {
            window: window.0 as isize,
            tree: is_tree,
            data: std::cell::RefCell::new(None),
            helper,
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
pub(crate) unsafe fn files_of(data: &IDataObject) -> Vec<PathBuf> {
    // Only a plain list of files (CF_HDROP), as Blaze itself puts on the clipboard, isn't a shell item array on every
    // Windows: the call failed, and Blaze couldn't paste what it had copied (Armin). Then the list itself is read. And
    // the shell is only asked for the items the data has itself (Explorer's): the items of a plain list would come from
    // its paths, each asked of its drive while the window waits, and a share that's gone takes half a minute (#403).
    if !offers_shell_items(data) {
        return marked_folders(dropped_files(data), LONG_ENOUGH);
    }
    let Ok(items) = SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data) else {
        return dropped_files(data);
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

/// How long a plain list's folders may take to say that they are folders, as the core waits for any "is it there".
const LONG_ENOUGH: std::time::Duration = std::time::Duration::from_secs(1);

/// A plain list doesn't say which are folders, and the core takes an unmarked path for a file: a folder copied from a
/// program that gives only the list (.NET programs do) wasn't pasted at all (Armin). So each gets its mark from a look:
/// on the disk this computer started from at once, elsewhere on a thread for each drive or computer, all of them waited
/// for no longer than `most` together. One that doesn't answer leaves only its own paths unmarked, and their copy says it
/// couldn't be done; a folder on another drive in the same list still gets its mark (Armin, 2026-12-31).
fn marked_folders(paths: Vec<PathBuf>, most: std::time::Duration) -> Vec<PathBuf> {
    use blaze_app_core::readers::Place;
    let is_folder = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_dir());
    let mut folder = vec![false; paths.len()];
    let mut places: Vec<(Place, Vec<usize>)> = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        match Place::of(path) {
            Place::Here => folder[i] = is_folder(path),
            place => match places.iter_mut().find(|(p, _)| *p == place) {
                Some((_, all)) => all.push(i),
                None => places.push((place, vec![i])),
            },
        }
    }
    let (tell, answers) = std::sync::mpsc::channel::<(usize, bool)>();
    let mut asked = 0;
    for (_, all) in places {
        let (tell, wanted): (_, Vec<(usize, PathBuf)>) = (
            tell.clone(),
            all.into_iter().map(|i| (i, paths[i].clone())).collect(),
        );
        asked += wanted.len();
        let _ = std::thread::Builder::new()
            .name("plain-list".into())
            .spawn(move || {
                for (i, path) in wanted {
                    if tell.send((i, is_folder(&path))).is_err() {
                        return; // nobody waits any more
                    }
                }
            });
    }
    drop(tell);
    let until = std::time::Instant::now() + most;
    for _ in 0..asked {
        let left = until.saturating_duration_since(std::time::Instant::now());
        match answers.recv_timeout(left) {
            Ok((i, is)) => folder[i] = is,
            Err(_) => break,
        }
    }
    let mark = |(path, folder): (PathBuf, bool)| {
        let s = path.as_os_str().to_string_lossy();
        match folder && !s.ends_with('\\') {
            true => PathBuf::from(format!("{s}\\")),
            false => path,
        }
    };
    paths.into_iter().zip(folder).map(mark).collect()
}

/// Whether the data holds the shell's own items for what's dragged ("Shell IDList Array"), as Explorer gives them.
unsafe fn offers_shell_items(data: &IDataObject) -> bool {
    use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    let format = FORMATETC {
        cfFormat: RegisterClipboardFormatW(windows::core::w!("Shell IDList Array")) as u16,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    data.QueryGetData(&format) == windows::Win32::Foundation::S_OK
}

/// The files of a plain list (CF_HDROP), as they're written there. Which are folders isn't known without asking the
/// drive; the clipboard's own list (`file_clipboard::recognised`) and Browse's rows mark those it knows.
unsafe fn dropped_files(data: &IDataObject) -> Vec<PathBuf> {
    use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    use windows::Win32::System::Ole::{ReleaseStgMedium, CF_HDROP};
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    let Ok(mut medium) = data.GetData(&format) else {
        return Vec::new();
    };
    let drop = HDROP(medium.u.hGlobal.0);
    let count = DragQueryFileW(drop, u32::MAX, None);
    let files = (0..count)
        .filter_map(|i| {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut name = vec![0u16; len + 1];
            let got = DragQueryFileW(drop, i, Some(&mut name)) as usize;
            (got > 0).then(|| PathBuf::from(String::from_utf16_lossy(&name[..got])))
        })
        .collect();
    ReleaseStgMedium(&mut medium);
    files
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
        #[cfg(test)]
        if self.window == -42 {
            return (Some(PathBuf::from(r"C:\target")), None);
        }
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
    unsafe fn over(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Option<Put> {
        let (folder, lit) = self.place_at(pt);
        let how = how(keys);
        light(lit);
        let name = folder
            .as_deref()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned());
        let does = SHARED.with(|s| {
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
                // The app's turns wait while its own drag lasts: decided from the paths, as the core decides.
                return own_does(&d.files, &folder, how);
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
        // The external source must allow Copy, the only completion we can safely report
        // before the worker runs. Only a drag within this pane may move on our own authority.
        let allowed = effect.as_mut()?;
        let ours = SHARED.with(|s| s.borrow().dropping.as_ref().is_some_and(|d| d.ours));
        let may_move = allowed.0 & DROPEFFECT_MOVE.0 != 0;
        let may_copy = allowed.0 & DROPEFFECT_COPY.0 != 0;
        let does = match does {
            _ if !may_copy => DROPEFFECT_NONE,
            DROPEFFECT_MOVE if !ours && !may_move => DROPEFFECT_COPY,
            other => other,
        };
        *allowed = match does {
            DROPEFFECT_MOVE if !may_move => DROPEFFECT_COPY,
            other => other,
        };
        let (kind, words) = match does {
            DROPEFFECT_MOVE => (DROPIMAGE_MOVE, "Move to %1"),
            DROPEFFECT_COPY => (DROPIMAGE_COPY, "Copy to %1"),
            _ if name.is_some() => (DROPIMAGE_NONE, ""),
            _ => (DROPIMAGE_INVALID, ""),
        };
        if let Some(data) = self.data.borrow().as_ref() {
            describe(data, kind, words, name.as_deref().unwrap_or_default());
        }
        match does {
            DROPEFFECT_MOVE => Some(Put::Move),
            DROPEFFECT_COPY => Some(Put::Copy),
            _ => None,
        }
    }
}

/// What a drop from Browse's own drag would do, decided as the core decides, from the paths alone: nothing into where the
/// files are already or a folder into itself; Ctrl copies and Shift moves; otherwise moved on the same drive.
fn own_does(files: &[PathBuf], folder: &Path, how: Put) -> DROPEFFECT {
    let moves = |f: &PathBuf| {
        let f = plain(f);
        f.parent() != Some(folder) && !folder.starts_with(f)
    };
    if !files.iter().any(moves) {
        return DROPEFFECT_NONE;
    }
    use blaze_app_core::readers::Place;
    let there = Place::of(folder);
    match how {
        Put::Copy => DROPEFFECT_COPY,
        Put::Move => DROPEFFECT_MOVE,
        Put::Usual if files.iter().all(|f| Place::of(f) == there) => DROPEFFECT_MOVE,
        Put::Usual => DROPEFFECT_COPY,
    }
}

/// The words on the drag image, as Explorer has them ("Move to %1" with the folder's name), as a drop description on
/// the data object. `DROPIMAGE_INVALID` takes them away.
unsafe fn describe(data: &IDataObject, kind: DROPIMAGETYPE, words: &str, insert: &str) {
    use windows::Win32::System::Com::{
        DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
    };
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    let format = RegisterClipboardFormatW(windows::core::w!("DropDescription"));
    if format == 0 {
        return;
    }
    // The structure is packed: its arrays are filled here and moved in whole.
    let text = |s: &str| {
        let mut out = [0u16; 260];
        for (dst, src) in out.iter_mut().take(259).zip(s.encode_utf16()) {
            *dst = src;
        }
        out
    };
    let d = DROPDESCRIPTION {
        r#type: kind,
        szMessage: text(words),
        szInsert: text(insert),
    };
    let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of::<DROPDESCRIPTION>()) else {
        return;
    };
    let to = GlobalLock(memory) as *mut DROPDESCRIPTION;
    if to.is_null() {
        let _ = windows::Win32::Foundation::GlobalFree(Some(memory));
        return;
    }
    to.write(d);
    let _ = GlobalUnlock(memory);
    let fmt = FORMATETC {
        cfFormat: format as u16,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    let medium = STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 { hGlobal: memory },
        pUnkForRelease: std::mem::ManuallyDrop::new(None),
    };
    if data.SetData(&fmt, &medium, true).is_err() {
        let _ = windows::Win32::Foundation::GlobalFree(Some(memory));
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
            let mut s = s.borrow_mut();
            // An answer is valid only for the source list from this drag.
            s.put_answer = None;
            s.dropping = Some(Dropping {
                files,
                ours,
                ..Default::default()
            })
        });
        *self.data.borrow_mut() = data.as_ref().cloned();
        // SAFETY: a point and an effect Windows gives us for this call; the helper draws the drag image here.
        unsafe {
            let _ = self.over(keys, pt, effect);
            if let (Some(helper), Some(data)) = (&self.helper, data.as_ref()) {
                let p = POINT { x: pt.x, y: pt.y };
                let _ = helper.DragEnter(hwnd(self.window), data, &p, effect.read());
            }
        }
        Ok(())
    }

    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // SAFETY: as above.
        unsafe {
            let _ = self.over(keys, pt, effect);
            if let Some(helper) = &self.helper {
                let p = POINT { x: pt.x, y: pt.y };
                let _ = helper.DragOver(&p, effect.read());
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        // SAFETY: our own controls, and the words taken off the drag image again for wherever it goes next.
        unsafe {
            light(None);
            if let Some(data) = self.data.borrow_mut().take() {
                describe(&data, DROPIMAGE_INVALID, "", "");
            }
            if let Some(helper) = &self.helper {
                let _ = helper.DragLeave();
            }
        }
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
        let operation = unsafe {
            let operation = self.over(keys, pt, effect);
            if let (Some(helper), Some(data)) = (&self.helper, _data.as_ref()) {
                let p = POINT { x: pt.x, y: pt.y };
                let _ = helper.Drop(data, &p, effect.read());
            }
            light(None);
            operation
        };
        *self.data.borrow_mut() = None;
        let dropped = SHARED.with(|s| s.borrow_mut().dropping.take());
        if let (
            Some(Dropping {
                files,
                folder: Some(folder),
                ours,
                ..
            }),
            Some(how),
        ) = (dropped, operation)
        {
            push(Event::Put {
                files,
                folder,
                how,
                ours,
            });
            // The worker owns any move. The source must never remove the originals itself.
            unsafe { *effect = DROPEFFECT_COPY };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    /// A data object with only a plain list of files (CF_HDROP), as Blaze itself puts on the clipboard.
    unsafe fn plain_list(paths: &[PathBuf]) -> IDataObject {
        use windows::Win32::System::Com::{
            DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
        };
        use windows::Win32::System::Memory::{
            GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
        };
        use windows::Win32::System::Ole::CF_HDROP;
        use windows::Win32::UI::Shell::SHCreateDataObject;
        let blob = super::super::drag::drop_files(paths);
        let data: IDataObject = SHCreateDataObject(None, None, None::<&IDataObject>).unwrap();
        let memory = GlobalAlloc(GMEM_MOVEABLE, blob.len()).unwrap();
        let to = GlobalLock(memory) as *mut u8;
        std::ptr::copy_nonoverlapping(blob.as_ptr(), to, blob.len());
        let _ = GlobalUnlock(memory);
        let format = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        };
        data.SetData(&format, &medium, true).unwrap();
        data
    }

    /// Only a plain list of files is read too: on some Windows the shell makes no items of it, and Blaze couldn't paste
    /// what it had copied (Armin). Both ways give the same files.
    #[test]
    fn a_plain_list_of_files_is_read() {
        let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<PathBuf> = ["a.jpg", "b c.png"]
            .iter()
            .map(|n| dir.path().join(n))
            .collect();
        for f in &files {
            std::fs::write(f, b"x").unwrap();
        }
        let data = unsafe { plain_list(&files) };
        assert_eq!(unsafe { dropped_files(&data) }, files, "the list itself");
        assert_eq!(
            unsafe { files_of(&data) },
            files,
            "by way of the shell, or the list"
        );
    }

    /// A plain list waits for no drive longer than a second, even with a share in it that doesn't answer (#403): an
    /// address nobody has. What didn't answer stays as it was written.
    #[test]
    fn a_plain_list_waits_for_no_drive() {
        let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
        let files = vec![PathBuf::from(r"\\192.0.2.1\nobody\a.jpg")];
        let data = unsafe { plain_list(&files) };
        let asked = std::time::Instant::now();
        assert_eq!(unsafe { files_of(&data) }, files);
        assert!(asked.elapsed() < LONG_ENOUGH * 2, "{:?}", asked.elapsed());
    }

    /// A drive that doesn't answer leaves only its own paths unmarked: a folder elsewhere in the same list, in front of it or
    /// behind it, still gets its mark (Armin, 2026-12-31).
    #[test]
    fn a_silent_computer_keeps_no_other_folder_from_its_mark() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("trip");
        std::fs::create_dir(&folder).unwrap();
        let gone = PathBuf::from(r"\\192.0.2.1\nobody\box");
        // The temp folder is on the system drive, which is asked at once; this stands for another drive that answers.
        let elsewhere = PathBuf::from(format!(
            r"\\localhost\{}",
            folder.to_string_lossy().replacen(':', "$", 1)
        ));
        for list in [
            vec![gone.clone(), elsewhere.clone()],
            vec![elsewhere.clone(), gone.clone()],
        ] {
            let marked = marked_folders(list.clone(), LONG_ENOUGH);
            let at = list.iter().position(|p| *p == elsewhere).unwrap();
            if elsewhere.is_dir() {
                assert!(marked[at].to_string_lossy().ends_with('\\'), "{marked:?}");
            }
            assert_eq!(marked[1 - at], gone, "the silent one stays as it was");
        }
    }

    /// A folder in a plain list gets its mark, and the files beside it stay files (Armin, #404).
    #[test]
    fn a_folder_in_a_plain_list_is_a_folder() {
        let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
        let dir = tempfile::tempdir().unwrap();
        let (folder, file) = (dir.path().join("trip"), dir.path().join("a.jpg"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&file, b"x").unwrap();
        let data = unsafe { plain_list(&[folder.clone(), file.clone()]) };
        let marked = PathBuf::from(format!("{}\\", folder.display()));
        assert_eq!(unsafe { files_of(&data) }, [marked, file]);
    }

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
    fn a_drag_from_browse_moves_on_one_drive_and_copies_to_another() {
        let files = [
            PathBuf::from(r"C:\photos\a.jpg"),
            PathBuf::from(r"C:\photos\trip\"),
        ];
        assert_eq!(
            own_does(&files, Path::new(r"C:\other"), Put::Usual),
            DROPEFFECT_MOVE
        );
        assert_eq!(
            own_does(&files, Path::new(r"D:\backup"), Put::Usual),
            DROPEFFECT_COPY
        );
        assert_eq!(
            own_does(&files, Path::new(r"C:\other"), Put::Copy),
            DROPEFFECT_COPY,
            "Ctrl"
        );
        assert_eq!(
            own_does(&files, Path::new(r"D:\backup"), Put::Move),
            DROPEFFECT_MOVE,
            "Shift"
        );
    }

    #[test]
    fn nothing_goes_where_it_is_already_or_into_itself() {
        let one = [PathBuf::from(r"C:\photos\a.jpg")];
        assert_eq!(
            own_does(&one, Path::new(r"C:\photos"), Put::Usual),
            DROPEFFECT_NONE,
            "where it is"
        );
        let folder = [PathBuf::from(r"C:\photos\trip\")];
        assert_eq!(
            own_does(&folder, Path::new(r"C:\photos\trip\day 1"), Put::Usual),
            DROPEFFECT_NONE,
            "into itself"
        );
        assert_eq!(
            own_does(&folder, Path::new(r"C:\photos\trip"), Put::Usual),
            DROPEFFECT_NONE,
            "onto itself"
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

#[cfg(test)]
mod drags {
    use super::*;
    use windows::core::Interface;
    fn core() -> blaze_app_core::AppCore {
        blaze_app_core::AppCore::headless(blaze_app_core::Viewport {
            width: 1,
            height: 1,
            scale_factor: 1.0,
        })
    }
    fn simulate(
        previous: Option<&str>,
        source: &str,
        ours: bool,
        flags: u32,
        mut effect: DROPEFFECT,
    ) -> (DROPEFFECT, Option<SortMode>) {
        let core = core();
        let folder = PathBuf::from(r"C:\target");
        let files = vec![PathBuf::from(source)];
        let asked = vec![PathBuf::from(previous.unwrap_or(source))];
        let how = how(MODIFIERKEYS_FLAGS(flags));
        let does = core.browse_put_does(&asked, &folder, how);
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.events.clear();
            s.put_answer = Some(Answer { folder, how, does });
            s.dropping = Some(Dropping {
                files,
                ours,
                ..Default::default()
            });
        });
        let target: IDropTarget = Target {
            window: -42,
            tree: false,
            data: Default::default(),
            helper: None,
        }
        .into();
        let target_impl = target.cast_object_ref::<Target>().unwrap();
        let _ = crate::browse_native::take_events();
        if previous.is_some() {
            let mut entered = effect;
            IDropTarget_Impl::DragEnter(
                target_impl,
                Ref::default(),
                MODIFIERKEYS_FLAGS(0),
                &POINTL { x: 0, y: 0 },
                &mut entered,
            )
            .unwrap();
            // Stand in for files_of without asking Explorer for any data.
            SHARED.with(|s| {
                s.borrow_mut().dropping.as_mut().unwrap().files = vec![PathBuf::from(source)];
            });
        }
        IDropTarget_Impl::Drop(
            target_impl,
            Ref::default(),
            MODIFIERKEYS_FLAGS(flags),
            &POINTL { x: 0, y: 0 },
            &mut effect,
        )
        .unwrap();
        let actual =
            crate::browse_native::take_events()
                .into_iter()
                .find_map(|event| match event {
                    Event::Put {
                        files, folder, how, ..
                    } => core.browse_put_does(&files, &folder, how),
                    _ => None,
                });
        (effect, actual)
    }

    fn drop_with(previous: Option<&str>, source: &str) -> (DROPEFFECT, Option<SortMode>) {
        let allowed = match previous {
            None => DROPEFFECT_COPY,
            Some(_) => DROPEFFECT_COPY | DROPEFFECT_MOVE,
        };
        simulate(previous, source, false, 0, allowed)
    }

    #[test]
    fn ordinary_drags_keep_their_modes() {
        let both = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        let near = r"C:\source\file.jpg";
        let far = r"D:\source\file.jpg";
        let copy = Some(SortMode::Copy);
        let moving = Some(SortMode::Move);
        for (source, ours, flags, allowed, expected) in [
            (near, false, 0, both, moving),
            (far, false, 0, both, copy),
            (near, false, 8, both, copy),
            (far, false, 4, both, moving),
            (near, true, 0, DROPEFFECT_COPY, moving),
            (near, true, 8, DROPEFFECT_COPY, copy),
            (far, true, 0, DROPEFFECT_COPY, copy),
            (far, true, 4, DROPEFFECT_COPY, moving),
        ] {
            let (reported, queued) = simulate(None, source, ours, flags, allowed);
            assert_eq!(reported, DROPEFFECT_COPY);
            assert_eq!(queued, expected, "{source} internal {ours} flags {flags}");
        }
    }

    #[test]
    fn an_outside_source_that_only_copies_is_never_moved() {
        let (effect, actual) = drop_with(None, r"C:\source\first.jpg");
        assert_eq!(effect, DROPEFFECT_COPY);
        assert_eq!(actual, Some(SortMode::Copy), "copy-only source");
    }

    #[test]
    fn a_new_drag_has_its_own_answer() {
        let (_, actual) = drop_with(Some(r"D:\source\first.jpg"), r"C:\source\second.jpg");
        assert_ne!(
            actual,
            Some(SortMode::Move),
            "stale Copy preview accepted another source as Move"
        );
    }

    #[test]
    fn both_spellings_of_a_drive_show_what_is_done() {
        let files = [PathBuf::from(r"\\?\C:\source\first.jpg")];
        let folder = Path::new(r"C:\target");
        let preview = own_does(&files, folder, Put::Usual);
        let actual = core().browse_put_does(&files, folder, Put::Usual);
        assert_eq!(
            preview == DROPEFFECT_MOVE,
            actual == Some(SortMode::Move),
            "preview {preview:?}, actual {actual:?}"
        );
    }
}
