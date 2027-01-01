//! What Windows tells about the menu bar, and muda doesn't pass on.
//!
//! **A click by its place.** Windows sends the number of the chosen item with 16 bits, and muda numbers each item it ever
//! makes, those of a right-click included. After some 65,000 of them a new item didn't answer any more, and an old one with the same low
//! bits could answer in its place. So the bar says where the click was, which menu and how far down, and here it's looked up.
//!
//! **That it's about to open.** Filling a flyout takes some milliseconds, and nobody sees it while the arrow is held through a folder.
//! So what depends on the file waits for this.

use std::cell::RefCell;
use std::collections::VecDeque;

use muda::{Menu, MenuId, MenuItemKind};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMenu, GetSubMenu, SetMenuInfo, HMENU, MENUINFO, MIM_STYLE, MNS_NOTIFYBYPOS, WM_INITMENU,
    WM_MENUCOMMAND,
};

thread_local! {
    static BAR: RefCell<Option<Menu>> = const { RefCell::new(None) };
    static CLICKS: RefCell<VecDeque<MenuId>> = const { RefCell::new(VecDeque::new()) };
    static FILL: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

/// The bar that's in this window. It stays right when the bar is hidden and shown again.
pub fn watch(hwnd: isize, bar: &Menu) {
    BAR.with(|b| *b.borrow_mut() = Some(bar.clone()));
    let info = MENUINFO {
        cbSize: size_of::<MENUINFO>() as u32,
        fMask: MIM_STYLE,
        dwStyle: MNS_NOTIFYBYPOS,
        ..Default::default()
    };
    let window = HWND(hwnd as *mut _);
    // SAFETY: the app's own main window and its bar. Both outlive the subclass.
    unsafe {
        let _ = SetMenuInfo(GetMenu(window), &info);
        let _ = SetWindowSubclass(window, Some(proc), 0x4D43, 0);
    }
}

/// Do this when a menu opens the next time. It takes the place of what was to be done before.
pub fn before_opening(fill: impl FnOnce() + 'static) {
    FILL.with(|f| *f.borrow_mut() = Some(Box::new(fill)));
}

/// The next click that nobody has seen to.
pub fn next() -> Option<MenuId> {
    CLICKS.with(|c| c.borrow_mut().pop_front())
}

/// The item that's `at` from the top in the menu `wanted`. `menu` has `items`, in the same order.
fn find(menu: HMENU, items: &[MenuItemKind], wanted: HMENU, at: usize) -> Option<MenuId> {
    if menu == wanted {
        return items.get(at).map(|i| i.id().clone());
    }
    items.iter().enumerate().find_map(|(n, item)| {
        let items = item.as_submenu()?.items();
        // SAFETY: a menu of the window's, asked by position.
        let below = unsafe { GetSubMenu(menu, n as i32) };
        find(below, &items, wanted, at)
    })
}

unsafe extern "system" fn proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_INITMENU {
        if let Some(fill) = FILL.with(|f| f.borrow_mut().take()) {
            fill();
        }
    }
    if msg == WM_MENUCOMMAND {
        let bar = BAR.with(|b| b.borrow().clone());
        // SAFETY: the app's own main window.
        let top = unsafe { GetMenu(h) };
        let id = bar.and_then(|bar| find(top, &bar.items(), HMENU(lp.0 as *mut _), wp.0));
        if let Some(id) = id {
            CLICKS.with(|c| c.borrow_mut().push_back(id));
            return LRESULT(0);
        }
    }
    // SAFETY: the message, passed on as it came.
    unsafe { DefSubclassProc(h, msg, wp, lp) }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use muda::{MenuItem, PredefinedMenuItem, Submenu};
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetMenuInfo, GetMenuItemID, SendMessageW, WINDOW_EX_STYLE,
        WS_OVERLAPPED,
    };

    use super::*;

    #[test]
    fn a_menu_is_filled_once_and_only_when_it_opens() {
        let filled = Rc::new(RefCell::new(Vec::new()));
        let fill = |with: &'static str| {
            let filled = filled.clone();
            before_opening(move || filled.borrow_mut().push(with));
        };
        // SAFETY: a window of this thread's that's never shown.
        unsafe {
            let window = window();
            watch(window.0 as isize, &Menu::new());
            let opens = || SendMessageW(window, WM_INITMENU, None, None);
            opens();
            fill("a photo");
            fill("a text");
            assert!(filled.borrow().is_empty(), "nobody has opened it");
            opens();
            opens();
            assert_eq!(*filled.borrow(), ["a text"]);
            let _ = DestroyWindow(window);
        }
    }

    unsafe fn window() -> HWND {
        let (class, name) = (w!("STATIC"), w!("a test"));
        let (plain, style) = (WINDOW_EX_STYLE(0), WS_OVERLAPPED);
        // SAFETY: a class of Windows' own.
        unsafe {
            CreateWindowExW(
                plain, class, name, style, 0, 0, 9, 9, None, None, None, None,
            )
            .unwrap()
        }
    }

    /// As after some thousand texts and right-clicks.
    #[test]
    fn a_click_is_found_however_many_items_there_have_been() {
        let item = |id: &str| MenuItem::with_id(id, id, true, None);
        let (bar, view, text) = (
            Menu::new(),
            Submenu::new("View", true),
            Submenu::new("Text", true),
        );
        let old = item("old");
        view.append_items(&[&old, &PredefinedMenuItem::separator(), &text])
            .unwrap();
        bar.append_items(&[&Submenu::new("File", true), &view])
            .unwrap();
        // SAFETY: a window of this thread's that's never shown, and its menu.
        unsafe {
            let window = window();
            bar.init_for_hwnd(window.0 as isize).unwrap();
            watch(window.0 as isize, &bar);
            let view_menu = GetSubMenu(GetMenu(window), 1);
            let text_menu = GetSubMenu(view_menu, 2);
            for _ in 0..0x10000 {
                item("another");
            }
            text.append_items(&[&item("first"), &item("new")]).unwrap();
            assert!(GetMenuItemID(text_menu, 1) > 0xFFFF);

            // That's what makes Windows say the place.
            let mut info = MENUINFO {
                cbSize: size_of::<MENUINFO>() as u32,
                fMask: MIM_STYLE,
                ..Default::default()
            };
            GetMenuInfo(GetMenu(window), &mut info).unwrap();
            assert!(info.dwStyle.contains(MNS_NOTIFYBYPOS));

            let click = |menu: HMENU, at: usize| {
                SendMessageW(
                    window,
                    WM_MENUCOMMAND,
                    Some(WPARAM(at)),
                    Some(LPARAM(menu.0 as isize)),
                );
                next().map(|id| id.0)
            };
            assert_eq!(click(text_menu, 1).as_deref(), Some("new"));
            assert_eq!(click(text_menu, 0).as_deref(), Some("first"));
            assert_eq!(click(view_menu, 0).as_deref(), Some("old"));
            assert_eq!(click(text_menu, 7), None, "there's no such place");
            assert_eq!(next(), None);
            let _ = DestroyWindow(window);
        }
    }
}
