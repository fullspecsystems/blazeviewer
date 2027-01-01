//! Dragging rows and folders out of Browse (task #260): as files, the way Explorer drags them, so the picture takes them
//! like a drop from Explorer, and Explorer or any other app takes them too.
//!
//! The shell does the work: its own data object holds the list of files (`CF_HDROP`), its drag helper shows a picture of
//! the rows at the pointer and the words for what a drop does ("Move to Trip"), and `SHDoDragDrop` supplies the drop
//! source. Nothing here asks the disk about the files: the paths are the ones the core listed.
//!
//! Whoever takes files from the list decides what becomes of them, as with File Explorer's own: on the same drive it moves
//! them, and to another one it copies. Ctrl asks for a copy and Shift for a move (the owner, 2026-12-31). **Blaze never
//! deletes the originals**, whatever the drop answers: File Explorer moves them by itself, and a program that says Move
//! without doing it leaves them where they were. A folder from the sidebar can only be copied or linked, and so can
//! whatever is in a photo library (`may_move`).

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use windows::core::{implement, Ref, Result, BOOL, HRESULT};
use windows::Win32::Foundation::GlobalFree;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, IntersectRect,
    PtInRect, ReleaseDC, SelectObject, UnionRect, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
    HGDIOBJ, SRCCOPY,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IAdviseSink, IBindCtx, IDataObject, IDataObject_Impl, IEnumFORMATETC,
    IEnumSTATDATA, CLSCTX_INPROC_SERVER, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0,
    TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
use windows::Win32::UI::Controls::LVHITTESTINFO;
use windows::Win32::UI::Shell::{
    CLSID_DragDropHelper, IDataObjectAsyncCapability, IDataObjectAsyncCapability_Impl,
    IDragSourceHelper2, SHCreateDataObject, SHDoDragDrop, DROPFILES, DSH_ALLOWDROPDESCRIPTIONTEXT,
    SHDRAGIMAGE,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use super::win::*;
use super::{send, SHARED};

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

/// Whether whoever takes these may move them. Never a folder of the sidebar, and nothing out of a photo library: its app
/// would lose track of a photo that File Explorer moves away, and Blaze's own commands move nothing out of one either
/// (task #256). The core decides that for the Mac as well, by the paths alone.
pub(super) fn may_move(from_tree: bool, paths: &[PathBuf]) -> bool {
    !from_tree && blaze_app_core::AppCore::may_be_moved_away(paths)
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

/// The shell's data object, and one thing more: whoever takes the files may work on after the drop.
///
/// File Explorer asks for that. Told no, it copies the files and asks its questions ("Replace or Skip Files") before the
/// drag call returns, and the app stands still until the last one is answered. The shell's own object always says no:
/// `SetAsyncMode(true)` succeeds and changes nothing (Armin, Windows 11 26300).
///
/// Explorer has read the list of files when the drag call returns, so it finishes without Blaze, too, even when that is
/// closed right after the drop. It belongs to the thread it was made on, as the shell's does.
#[implement(IDataObject, IDataObjectAsyncCapability, Agile = false)]
struct WorksOn {
    data: IDataObject,
    working: std::cell::Cell<bool>,
}

// Every question about the data goes to the shell's object as it came.
// SAFETY: for all of these, the pointers are the caller's, valid for the call, and passed on as they are.
#[allow(non_snake_case)]
impl IDataObject_Impl for WorksOn_Impl {
    fn GetData(&self, format: *const FORMATETC) -> Result<STGMEDIUM> {
        unsafe { self.data.GetData(format) }
    }
    fn GetDataHere(&self, format: *const FORMATETC, medium: *mut STGMEDIUM) -> Result<()> {
        unsafe { self.data.GetDataHere(format, medium) }
    }
    fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
        unsafe { self.data.QueryGetData(format) }
    }
    fn GetCanonicalFormatEtc(&self, from: *const FORMATETC, to: *mut FORMATETC) -> HRESULT {
        unsafe { self.data.GetCanonicalFormatEtc(from, to) }
    }
    fn SetData(&self, f: *const FORMATETC, m: *const STGMEDIUM, release: BOOL) -> Result<()> {
        unsafe { self.data.SetData(f, m, release.as_bool()) }
    }
    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        unsafe { self.data.EnumFormatEtc(direction) }
    }
    fn DAdvise(&self, f: *const FORMATETC, flags: u32, sink: Ref<IAdviseSink>) -> Result<u32> {
        unsafe { self.data.DAdvise(f, flags, sink.as_ref()) }
    }
    fn DUnadvise(&self, connection: u32) -> Result<()> {
        unsafe { self.data.DUnadvise(connection) }
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        unsafe { self.data.EnumDAdvise() }
    }
}

#[allow(non_snake_case)]
impl IDataObjectAsyncCapability_Impl for WorksOn_Impl {
    fn SetAsyncMode(&self, _on: BOOL) -> Result<()> {
        Ok(())
    }
    fn GetAsyncMode(&self) -> Result<BOOL> {
        Ok(true.into())
    }
    fn StartOperation(&self, _reserved: Ref<IBindCtx>) -> Result<()> {
        self.working.set(true);
        Ok(())
    }
    fn InOperation(&self) -> Result<BOOL> {
        Ok(self.working.get().into())
    }
    /// What became of the files changes nothing here: Blaze never deletes an original.
    fn EndOperation(&self, _done: HRESULT, _reserved: Ref<IBindCtx>, _effects: u32) -> Result<()> {
        self.working.set(false);
        Ok(())
    }
}

/// What's dragged: the list of these files, for whoever takes them, who may work on after the drop.
fn data_for(paths: &[PathBuf]) -> Option<IDataObject> {
    let blob = drop_files(paths);
    // SAFETY: COM calls on the app's thread, which winit initialized for OLE; the memory handed to SetData is the data
    // object's from then on (fRelease).
    unsafe {
        let data = SHCreateDataObject::<_, IDataObject>(None, None, None::<&IDataObject>).ok()?;
        let memory = GlobalAlloc(GMEM_MOVEABLE, blob.len()).ok()?;
        let to = GlobalLock(memory) as *mut u8;
        if to.is_null() {
            let _ = GlobalFree(Some(memory));
            return None;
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
            return None;
        }
        let working = false.into();
        Some(WorksOn { data, working }.into())
    }
}

/// Where the dragged rows are in the list or the grid: the one the button went down on and, when `several` are dragged,
/// the other selected ones, as far as they're `near`. The rows are in order from top to bottom in both.
pub(super) fn rows_near(list: HWND, at: POINT, several: bool) -> Vec<RECT> {
    let near = near(list, at);
    let mut hit = LVHITTESTINFO {
        pt: at,
        ..Default::default()
    };
    let pressed = send(list, LVM_HITTEST, 0, &mut hit as *mut _ as isize);
    if pressed < 0 {
        return Vec::new();
    }
    let (grid, scale) = SHARED.with(|s| (s.borrow().grid, s.borrow().scale));
    let bounds = |row: isize| {
        let part = |part: i32| {
            let mut r = RECT {
                left: part,
                ..Default::default()
            };
            send(
                list,
                LVM_GETITEMRECT,
                row as usize,
                &mut r as *mut _ as isize,
            );
            r
        };
        if grid {
            return part(LVIR_SELECTBOUNDS);
        }
        // In the list the name's part is as wide as its column: no further than the name itself.
        let (icon, name) = (part(LVIR_ICON), part(LVIR_LABEL));
        let text = SHARED.with(|s| s.borrow().rows.get(row as usize).map(|r| r.name.clone()));
        let width = text.map_or(0, |text| {
            send(list, LVM_GETSTRINGWIDTHW, 0, text.as_ptr() as isize)
        });
        RECT {
            right: name
                .right
                .min(name.left + width as i32 + (12.0 * scale) as i32),
            ..icon
        }
    };
    let mut rows = vec![bounds(pressed)];
    if several {
        let selected =
            |row: isize| send(list, LVM_GETITEMSTATE, row as usize, LVIS_SELECTED as isize) != 0;
        let count = send(list, LVM_GETITEMCOUNT, 0, 0);
        let above = (0..pressed).rev().map(|row| (row, bounds(row)));
        let below = (pressed + 1..count).map(|row| (row, bounds(row)));
        let above = above.take_while(|(_, r)| r.bottom > near.top);
        let below = below.take_while(|(_, r)| r.top < near.bottom);
        rows.extend(
            above
                .chain(below)
                .filter(|(row, _)| selected(*row))
                .map(|(_, r)| r),
        );
    }
    rows
}

/// What of a control can be in the picture: what's in sight of it, not far from the pointer.
fn near(from: HWND, at: POINT) -> RECT {
    let mut client = RECT::default();
    // SAFETY: a question about a window of this thread.
    let _ = unsafe { GetClientRect(from, &mut client) };
    let scale = SHARED.with(|s| s.borrow().scale);
    let (x, y) = ((240.0 * scale) as i32, (120.0 * scale) as i32);
    let around = RECT {
        left: at.x - x,
        top: at.y - y,
        right: at.x + x,
        bottom: at.y + y,
    };
    both(around, client)
}

/// What two rectangles have in common: nothing, in the end, for two that don't touch.
fn both(a: RECT, b: RECT) -> RECT {
    let mut out = RECT::default();
    // SAFETY: plain arithmetic on rectangles that live through the call.
    let _ = unsafe { IntersectRect(&mut out, &a, &b) };
    out
}

/// The part of the control that the picture shows, and the rows' parts in it. `None` when no row is near.
fn framed(rows: &[RECT], near: RECT) -> Option<(RECT, Vec<RECT>)> {
    let rows = rows.iter().map(|r| both(*r, near));
    let rows: Vec<RECT> = rows.filter(|r| r.right > r.left).collect();
    let mut frame = RECT::default();
    for r in &rows {
        let so_far = frame;
        // SAFETY: as in `both`.
        let _ = unsafe { UnionRect(&mut frame, &so_far, r) };
    }
    (!rows.is_empty()).then_some((frame, rows))
}

/// The dragged rows as they look in the control, clear around them, held where the button went down.
///
/// The control's own drag image can't be used: the list believes that nothing was pressed in it, as Blaze handles the
/// button itself, and places the picture as if the drag had begun in its corner.
fn picture(from: HWND, at: POINT, rows: &[RECT]) -> Option<SHDRAGIMAGE> {
    let (frame, rows) = framed(rows, near(from, at))?;
    let (w, h) = (frame.right - frame.left, frame.bottom - frame.top);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: the DCs are given back here. The bitmap has `w * h` pixels of 32 bits, which GDI has finished with after
    // the flush that selecting it out implies.
    unsafe {
        let screen = GetDC(Some(from));
        let bitmap = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let Ok(bitmap) = bitmap else {
            ReleaseDC(Some(from), screen);
            return None;
        };
        let memory = CreateCompatibleDC(Some(screen));
        let old = SelectObject(memory, HGDIOBJ(bitmap.0));
        let copied = BitBlt(
            memory,
            0,
            0,
            w,
            h,
            Some(screen),
            frame.left,
            frame.top,
            SRCCOPY,
        );
        SelectObject(memory, old);
        let _ = DeleteDC(memory);
        ReleaseDC(Some(from), screen);
        if copied.is_err() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            return None;
        }
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let p = POINT {
                x: frame.left + i as i32 % w,
                y: frame.top + i as i32 / w,
            };
            *pixel = match rows.iter().any(|r| PtInRect(r, p).as_bool()) {
                true => *pixel | 0xFF00_0000,
                false => 0,
            };
        }
        Some(SHDRAGIMAGE {
            sizeDragImage: SIZE { cx: w, cy: h },
            ptOffset: POINT {
                x: at.x - frame.left,
                y: at.y - frame.top,
            },
            hbmpDragImage: bitmap,
            crColorKey: COLORREF(u32::MAX),
        })
    }
}

/// Drag these files from the control `from`, in which the button went down `at` this point and `rows` are the places of
/// what's dragged. Returns once they've been dropped somewhere or the drag was given up.
pub(super) fn files(from: HWND, at: POINT, rows: &[RECT], paths: &[PathBuf], may_move: bool) {
    if paths.is_empty() {
        return;
    }
    let Some(data) = data_for(paths) else {
        return;
    };
    // SAFETY: COM calls on the app's thread, as above. The helper owns the picture once it has taken it.
    unsafe {
        if let Ok(helper) = CoCreateInstance::<_, IDragSourceHelper2>(
            &CLSID_DragDropHelper,
            None,
            CLSCTX_INPROC_SERVER,
        ) {
            // For "Move to Trip" under the picture. It has to come before the picture.
            let _ = helper.SetFlags(DSH_ALLOWDROPDESCRIPTIONTEXT.0 as u32);
            if let Some(picture) = picture(from, at, rows) {
                if helper.InitializeFromBitmap(&picture, &data).is_err() {
                    let _ = DeleteObject(HGDIOBJ(picture.hbmpDragImage.0));
                }
            }
        }
        super::free_to_call("SHDoDragDrop");
        // Given the control, it would ask that for a picture. What it answers changes nothing here (see above).
        let _ = SHDoDragDrop(None, &data, None, offers(may_move));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Interface;

    #[test]
    fn files_may_be_moved_and_folders_of_the_sidebar_only_copied() {
        let moves = |may_move| offers(may_move).0 & DROPEFFECT_MOVE.0 != 0;
        assert!(moves(true) && !moves(false));
        for may_move in [true, false] {
            let both = DROPEFFECT_COPY | DROPEFFECT_LINK;
            assert_eq!(offers(may_move).0 & both.0, both.0);
        }
    }

    /// File Explorer moves what it may on the same drive. Out of a photo library that would be a photo its app can't find any more.
    #[test]
    fn nothing_is_moved_out_of_a_photo_library() {
        let (plain, photo) = (
            r"C:\made up\Trip\a.jpg",
            r"C:\made up\Old.photoslibrary\originals\p.jpg",
        );
        let offered = |from_tree, paths: &[&str]| {
            let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            offers(may_move(from_tree, &paths))
        };
        let moves =
            |from_tree, paths: &[&str]| offered(from_tree, paths).0 & DROPEFFECT_MOVE.0 != 0;
        assert!(moves(false, &[plain]));
        assert!(!moves(true, &[plain]), "a folder of the sidebar");
        assert!(!moves(false, &[photo]));
        assert!(!moves(false, &[plain, photo]), "one of them is enough");
        let copies = offered(false, &[r"D:\Aperture.aplibrary\Masters"]);
        assert_eq!(copies, DROPEFFECT_COPY | DROPEFFECT_LINK, "still copied");
    }

    #[test]
    fn the_picture_holds_the_rows_that_are_near_and_no_more() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let near = rect(0, 100, 300, 200);
        let rows = [
            rect(20, 120, 90, 138),
            rect(20, 190, 400, 208),
            rect(20, 900, 90, 918),
        ];
        let (frame, parts) = framed(&rows, near).expect("two are near");
        assert_eq!(parts, [rows[0], rect(20, 190, 300, 200)]);
        assert_eq!(frame, rect(20, 120, 300, 200));
        assert!(framed(&rows[2..], near).is_none());
        assert!(framed(&[], near).is_none());
    }

    /// As File Explorer asks before it works on after the drop. The shell's own object says no.
    #[test]
    fn whoever_takes_the_files_may_work_on_after_the_drop() {
        let paths = [PathBuf::from(r"C:\made up\a.jpg"), PathBuf::from(r"C:\b")];
        let data = data_for(&paths).expect("a data object");
        let later: IDataObjectAsyncCapability = data.cast().expect("it can be asked");
        // SAFETY: COM calls on an object of this thread.
        unsafe {
            assert!(later.GetAsyncMode().unwrap().as_bool());
            later.StartOperation(None).unwrap();
            assert!(later.InOperation().unwrap().as_bool());
            let moved = DROPEFFECT_MOVE.0;
            later.EndOperation(HRESULT(0), None, moved).unwrap();
            assert!(!later.InOperation().unwrap().as_bool());
            assert_eq!(super::super::drop::dropped_files(&data), paths);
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
