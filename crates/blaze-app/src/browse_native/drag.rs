//! Dragging rows and folders out of Browse (task #260): as files, the way Explorer drags them, so the picture takes them
//! like a drop from Explorer, and Explorer or any other app takes them too.
//!
//! The shell does the work: its own data object holds the list of files (`CF_HDROP`), its drag helper makes the picture
//! under the pointer from the control's own drag image, and `SHDoDragDrop` supplies the drop source. Nothing here asks
//! the disk about the files: the paths are the ones the core listed.
//!
//! Whoever takes files from the list decides what becomes of them, as with File Explorer's own: on the same drive it moves
//! them, and to another one it copies. Ctrl asks for a copy and Shift for a move (the owner, 2026-12-31). **Blaze never
//! deletes the originals**, whatever the drop answers: File Explorer moves them by itself, and a program that says Move
//! without doing it leaves them where they were. A folder from the sidebar can only be copied or linked.

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use windows::Win32::Foundation::GlobalFree;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::{
    CoCreateInstance, IDataObject, CLSCTX_INPROC_SERVER, DVASPECT_CONTENT, FORMATETC, STGMEDIUM,
    STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
use windows::Win32::UI::Shell::{
    CLSID_DragDropHelper, IDragSourceHelper, SHCreateDataObject, SHDoDragDrop, DROPFILES,
};

const CF_HDROP: u16 = 15;

/// `DROPFILES` and the paths after it, each ended by a nul and the list by another.
pub(crate) fn drop_files(paths: &[PathBuf]) -> Vec<u8> {
    let header = DROPFILES {
        pFiles: std::mem::size_of::<DROPFILES>() as u32,
        pt: POINT::default(),
        fNC: false.into(),
        fWide: true.into(),
    };
    // SAFETY: DROPFILES is plain data; its bytes go first.
    let mut out = unsafe {
        std::slice::from_raw_parts(
            std::ptr::addr_of!(header) as *const u8,
            std::mem::size_of::<DROPFILES>(),
        )
        .to_vec()
    };
    for path in paths {
        for unit in path.as_os_str().encode_wide().chain([0]) {
            out.extend_from_slice(&unit.to_le_bytes());
        }
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// What whoever takes the files may do with them.
fn offers(may_move: bool) -> DROPEFFECT {
    let move_too = if may_move {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT(0)
    };
    DROPEFFECT_COPY | DROPEFFECT_LINK | move_too
}

/// Drag these files from the control `from`, which provides the picture of what's dragged. Returns once they've been
/// dropped somewhere or the drag was given up.
pub fn files(from: HWND, at: POINT, paths: &[PathBuf], may_move: bool) {
    if paths.is_empty() {
        return;
    }
    let blob = drop_files(paths);
    // SAFETY: COM calls on the app's thread, which winit initialized for OLE; the memory handed to SetData is the data
    // object's from then on (fRelease).
    unsafe {
        let Ok(data) = SHCreateDataObject::<_, IDataObject>(None, None, None::<&IDataObject>)
        else {
            return;
        };
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, blob.len()) else {
            return;
        };
        let to = GlobalLock(memory) as *mut u8;
        if to.is_null() {
            let _ = GlobalFree(Some(memory));
            return;
        }
        std::ptr::copy_nonoverlapping(blob.as_ptr(), to, blob.len());
        let _ = GlobalUnlock(memory);
        let format = FORMATETC {
            cfFormat: CF_HDROP,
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
        if data.SetData(&format, &medium, true).is_err() {
            // It's the data object's only once SetData has taken it.
            let _ = GlobalFree(Some(memory));
            return;
        }
        if let Ok(helper) = CoCreateInstance::<_, IDragSourceHelper>(
            &CLSID_DragDropHelper,
            None,
            CLSCTX_INPROC_SERVER,
        ) {
            let _ = helper.InitializeFromWindow(Some(from), Some(&at), &data);
        }
        super::free_to_call("SHDoDragDrop");
        // What it answers changes nothing here (see above).
        let _ = SHDoDragDrop(Some(from), &data, None, offers(may_move));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_may_be_moved_and_folders_of_the_sidebar_only_copied() {
        let moves = |may_move| offers(may_move).0 & DROPEFFECT_MOVE.0 != 0;
        assert!(moves(true) && !moves(false));
        for may_move in [true, false] {
            let both = DROPEFFECT_COPY | DROPEFFECT_LINK;
            assert_eq!(offers(may_move).0 & both.0, both.0);
        }
    }

    #[test]
    fn a_list_of_files_ends_with_two_nuls() {
        let blob = drop_files(&[PathBuf::from(r"C:\a.jpg"), PathBuf::from(r"D:\b")]);
        let head = std::mem::size_of::<DROPFILES>();
        let units: Vec<u16> = blob[head..]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let text = String::from_utf16_lossy(&units);
        assert_eq!(text, "C:\\a.jpg\0D:\\b\0\0");
    }
}
