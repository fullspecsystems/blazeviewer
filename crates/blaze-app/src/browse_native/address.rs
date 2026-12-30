//! Browse's address bar on Windows (task #380, the owner, 2026-12-29): in place of the folder's name, the folders of the
//! path with chevrons between them, the current one in semibold, each lighting up under the pointer. What doesn't fit is a
//! "…" at the beginning, whose menu has the rest, nearest first. A click beside the names, or on the current one, makes it
//! a field: a real EDIT control, for input methods and Narrator, with the folders that fit offered below it.
//!
//! The core decides everything ([`AppCore::browse_crumbs`], [`AppCore::browse_address`]); this draws it and says what was
//! clicked or typed.

use std::path::PathBuf;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    GetTextExtentPoint32W, InvalidateRect, RoundRect, SelectObject, SetBkMode, SetTextColor,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HBRUSH,
    HDC, HGDIOBJ, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::UI::Shell::DefSubclassProc;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, WM_CHAR, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN,
    WM_MOUSEWHEEL, WM_PAINT, WM_SYSKEYDOWN,
};

use super::{colors, hwnd, push, rgb, wide, SHARED};
use crate::browse_pane::Event;

/// What a point of the bar is on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Hit {
    /// A folder of the path, by its place in [`Crumbs::steps`].
    Step(usize),
    /// The "…" before them, with the folders that didn't fit.
    More,
    /// The room after the names: a click there opens the field.
    Beside,
}

/// The path as the bar shows it.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Crumbs {
    /// Each folder's name, where it leads, and whether a click goes there (the current one doesn't).
    pub steps: Vec<(String, PathBuf, bool)>,
    /// For what has no path (an album, Viewing, the checked files): the title in their place.
    pub title: String,
}

/// The field's offers, as the core has them.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Offers {
    pub names: Vec<String>,
    pub chosen: Option<usize>,
    pub trouble: String,
    /// Return has been pressed a while ago and the drive hasn't answered: "Looking for this folder…".
    pub looking: bool,
    /// The first row in sight, when there are more than fit.
    pub top: usize,
}

/// The most offers in sight; then the list scrolls.
pub(super) const MOST_OFFERS: usize = 8;

/// The width a name takes, in pixels, with the font that's selected.
unsafe fn width_of(hdc: HDC, text: &str) -> i32 {
    let t = wide(text);
    let mut size = windows::Win32::Foundation::SIZE::default();
    let _ = GetTextExtentPoint32W(hdc, &t[..t.len() - 1], &mut size);
    size.cx
}

unsafe fn draw(hdc: HDC, text: &str, r: &mut RECT, flags: u32) {
    let mut t = wide(text);
    let n = t.len() - 1;
    if n == 0 {
        return; // never an empty slice: DrawTextW reads its dangling pointer
    }
    DrawTextW(
        hdc,
        &mut t[..n],
        r,
        windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT(
            flags | (DT_SINGLELINE | DT_NOPREFIX | DT_VCENTER).0,
        ),
    );
}

unsafe fn round_rect(hdc: HDC, r: RECT, fill: u32, edge: u32, round: i32) {
    let brush = CreateSolidBrush(rgb(fill));
    let pen = CreatePen(PS_SOLID, 1, rgb(edge));
    let (ob, op) = (
        SelectObject(hdc, HGDIOBJ(brush.0)),
        SelectObject(hdc, HGDIOBJ(pen.0)),
    );
    let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, round, round);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    let _ = DeleteObject(HGDIOBJ(brush.0));
    let _ = DeleteObject(HGDIOBJ(pen.0));
}

/// The bar into `bar`: a light rounded field, a small folder, and the names, or only the field while it's being typed in.
/// What each part is on is kept for the clicks ([`hit`]).
pub(super) unsafe fn paint(hdc: HDC, bar: RECT) {
    let (dark, scale, crumbs, hover, open, font, bold, icons) = SHARED.with(|s| {
        let s = s.borrow();
        (
            s.dark,
            s.scale,
            s.crumbs.clone(),
            s.crumb_hover,
            s.address_open,
            s.font,
            s.title_font,
            s.icon_font,
        )
    });
    let c = colors(dark);
    let px = |points: f64| (points * scale).round() as i32;
    let height = bar.bottom - bar.top;
    round_rect(hdc, bar, c.field, c.edge, height / 2);
    let mut hits = Vec::new();
    if open {
        SHARED.with(|s| s.borrow_mut().crumb_hits = hits);
        return;
    }
    SetBkMode(hdc, TRANSPARENT);
    // The small folder.
    let old = SelectObject(hdc, HGDIOBJ(icons as *mut core::ffi::c_void));
    SetTextColor(hdc, rgb(c.dim));
    let mut folder = RECT {
        left: bar.left + px(10.0),
        right: bar.left + px(26.0),
        ..bar
    };
    draw(hdc, "\u{E8B7}", &mut folder, DT_CENTER.0); // Segoe Fluent Icons: Folder
    let (x0, x1) = (folder.right + px(4.0), bar.right - px(10.0));
    let normal = HGDIOBJ(font as *mut core::ffi::c_void);
    let semibold = HGDIOBJ(bold as *mut core::ffi::c_void);
    if crumbs.steps.is_empty() {
        SelectObject(hdc, semibold);
        SetTextColor(hdc, rgb(c.text));
        let mut r = RECT {
            left: x0 + px(5.0),
            right: x1,
            ..bar
        };
        draw(hdc, &crumbs.title, &mut r, (DT_LEFT | DT_END_ELLIPSIS).0);
        hits.push((bar, Hit::Beside));
        SelectObject(hdc, old);
        SHARED.with(|s| s.borrow_mut().crumb_hits = hits);
        return;
    }
    // Each name's natural width in points, as blaze-ui's bar lays its steps out: from the end, the current one always.
    let last = crumbs.steps.len() - 1;
    let pad = 5.0;
    let widths: Vec<f32> = crumbs
        .steps
        .iter()
        .enumerate()
        .map(|(i, (name, ..))| {
            SelectObject(hdc, if i == last { semibold } else { normal });
            (f64::from(width_of(hdc, name)) / scale + 2.0 * pad) as f32
        })
        .collect();
    let room = (f64::from(x1 - x0) / scale) as f32;
    let (first, cells) = blaze_ui::breadcrumb::layout(&widths, room, false);
    let inner = |r: RECT| RECT {
        top: r.top + px(4.0),
        bottom: r.bottom - px(4.0),
        ..r
    };
    let mut x = x0;
    let chevron = |hdc: HDC, x: &mut i32| {
        let mut r = RECT {
            left: *x,
            right: *x + px(14.0),
            ..bar
        };
        SelectObject(hdc, HGDIOBJ(icons as *mut core::ffi::c_void));
        SetTextColor(hdc, rgb(c.dim));
        draw(hdc, "\u{E76C}", &mut r, DT_CENTER.0); // ChevronRight
        *x = r.right;
    };
    if first > 0 {
        let r = RECT {
            left: x,
            right: x + px(24.0),
            ..bar
        };
        if hover == Some(Hit::More) {
            round_rect(hdc, inner(r), c.hover, c.hover, px(6.0));
        }
        SelectObject(hdc, normal);
        SetTextColor(hdc, rgb(c.text));
        let mut t = r;
        draw(hdc, "\u{2026}", &mut t, DT_CENTER.0);
        hits.push((r, Hit::More));
        x = r.right;
        chevron(hdc, &mut x);
    }
    for (k, w) in cells.iter().enumerate() {
        let i = first + k;
        let (name, _, opens) = &crumbs.steps[i];
        let r = RECT {
            left: x,
            right: x + (f64::from(*w) * scale).round() as i32,
            ..bar
        };
        if hover == Some(Hit::Step(i)) && (*opens || i == last) {
            round_rect(hdc, inner(r), c.hover, c.hover, px(6.0));
        }
        SelectObject(hdc, if i == last { semibold } else { normal });
        SetTextColor(hdc, rgb(c.text));
        let mut t = RECT {
            left: r.left + px(pad),
            right: r.right - px(pad),
            ..r
        };
        let room = (t.right - t.left) as f32;
        let shown = crate::rename_dialog::fit_middle(name, room, |s| width_of(hdc, s) as f32);
        draw(hdc, &shown, &mut t, DT_LEFT.0);
        hits.push((r, Hit::Step(i)));
        x = r.right;
        if i < last {
            chevron(hdc, &mut x);
        }
    }
    hits.push((RECT { left: x, ..bar }, Hit::Beside));
    SelectObject(hdc, old);
    SHARED.with(|s| s.borrow_mut().crumb_hits = hits);
}

/// What a point of the bar is on, as it was drawn last.
pub(super) fn hit(x: i32, y: i32) -> Option<Hit> {
    SHARED.with(|s| {
        let s = s.borrow();
        let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        s.crumb_hits
            .iter()
            .find(|(r, _)| inside(r))
            .map(|(_, h)| *h)
    })
}

/// A click on the bar: a folder goes there, the current one or the room after the names opens the field, and the "…" has
/// the folders that didn't fit, nearest first.
pub(super) fn click(pane: HWND, x: i32, y: i32) -> bool {
    let Some(at) = hit(x, y) else {
        return false;
    };
    let steps = SHARED.with(|s| s.borrow().crumbs.steps.clone());
    match at {
        Hit::Step(i) if steps.get(i).is_some_and(|s| s.2) => {
            push(Event::ToAbove(steps[i].1.clone()))
        }
        Hit::Step(_) | Hit::Beside => push(Event::OpenAddress),
        Hit::More => {
            let first = SHARED.with(|s| {
                let s = s.borrow();
                s.crumb_hits.iter().find_map(|(_, h)| match h {
                    Hit::Step(i) => Some(*i),
                    _ => None,
                })
            });
            let hidden: Vec<usize> = (0..first.unwrap_or(0)).rev().collect();
            let items: Vec<(usize, &str, u32)> = hidden
                .iter()
                .map(|&i| (i + 1, steps[i].0.as_str(), 0))
                .collect();
            let r = SHARED.with(|s| {
                s.borrow()
                    .crumb_hits
                    .iter()
                    .find(|(_, h)| *h == Hit::More)
                    .map(|(r, _)| *r)
            });
            let (mx, my) = r.map_or((x, y), |r| (r.left, r.bottom));
            let chosen = super::popup(pane, mx, my, &items);
            if let Some((_, path, _)) = chosen.checked_sub(1).and_then(|i| steps.get(i)) {
                push(Event::ToAbove(path.clone()));
            }
        }
    }
    true
}

/// [`field_proc_body`], with a panic in it caught ([`super::guarded`]).
pub(super) unsafe extern "system" fn field_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    super::guarded(
        "field_proc",
        || unsafe { DefSubclassProc(h, msg, wp, lp) },
        || unsafe { field_proc_body(h, msg, wp, lp, id, data) },
    )
}

/// The field's keys: Up and Down go through the offers, Tab takes the chosen one, Return goes, Esc closes it. Ctrl+Return
/// is Return here, never Export; Browse's own key still puts it away.
unsafe fn field_proc_body(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let root = || hwnd(SHARED.with(|s| s.borrow().root));
    if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
        SHARED.with(|s| s.borrow_mut().ate_char = false);
        if let Some(chord) = super::chord_of(wp.0) {
            if SHARED.with(|s| s.borrow().browse_chords.contains(&chord)) {
                if lp.0 & (1 << 30) == 0 {
                    super::set_focus(root());
                    push(Event::ToggleBrowse);
                }
                SHARED.with(|s| s.borrow_mut().ate_char = true);
                return LRESULT(0);
            }
        }
    }
    if msg == WM_CHAR && SHARED.with(|s| std::mem::take(&mut s.borrow_mut().ate_char)) {
        return LRESULT(0);
    }
    const VK_TAB: usize = 0x09;
    const VK_RETURN: usize = 0x0D;
    const VK_ESCAPE: usize = 0x1B;
    const VK_UP: usize = 0x26;
    const VK_DOWN: usize = 0x28;
    match (msg, wp.0) {
        (WM_KEYDOWN, VK_RETURN) => {
            push(Event::AddressGo);
            return LRESULT(0);
        }
        (WM_KEYDOWN, VK_UP | VK_DOWN) => {
            push(Event::AddressMove(wp.0 == VK_UP));
            return LRESULT(0);
        }
        (WM_KEYDOWN, VK_TAB) => {
            push(Event::AddressComplete);
            return LRESULT(0);
        }
        (WM_KEYDOWN, VK_ESCAPE) => {
            push(Event::CloseAddress);
            super::set_focus(root());
            return LRESULT(0);
        }
        // Without a beep.
        (WM_CHAR, 0x0D | 0x1B | 0x09 | 0x0A) => return LRESULT(0),
        // A click somewhere else: the names are back. Not while the pane itself hides the field.
        (WM_KILLFOCUS, _) if !SHARED.with(|s| s.borrow().quiet) => push(Event::CloseAddress),
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

/// [`offers_proc_body`], with a panic in it caught ([`super::guarded`]).
pub(super) unsafe extern "system" fn offers_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    super::guarded(
        "offers_proc",
        || unsafe { DefWindowProcW(h, msg, wp, lp) },
        || unsafe { offers_proc_body(h, msg, wp, lp) },
    )
}

/// The offers' window: below the field, over the list, never with the keyboard.
unsafe fn offers_proc_body(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_offers(h);
            return LRESULT(0);
        }
        // So that clicking an offer leaves the field the keyboard.
        0x0021 /* WM_MOUSEACTIVATE */ => return LRESULT(3 /* MA_NOACTIVATE */),
        WM_LBUTTONDOWN => {
            let y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
            let (row_h, top, n, trouble) = SHARED.with(|s| {
                let s = s.borrow();
                (
                    row_height(s.scale),
                    s.offers.top,
                    s.offers.names.len(),
                    !s.offers.trouble.is_empty(),
                )
            });
            let row = top + (y.max(0) / row_h.max(1)) as usize;
            let looking = SHARED.with(|s| s.borrow().offers.looking);
            if !trouble && !looking && row < n {
                push(Event::AddressPick(row));
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let by = -(((wp.0 >> 16) & 0xFFFF) as i16 as i32).signum();
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                let most = s.offers.names.len().saturating_sub(MOST_OFFERS);
                s.offers.top = (s.offers.top as i32 + by).clamp(0, most as i32) as usize;
            });
            let _ = InvalidateRect(Some(h), None, false);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

pub(super) fn row_height(scale: f64) -> i32 {
    (26.0 * scale).round() as i32
}

/// The rows in sight: the offers, the chosen one marked with what takes it, or why Return led nowhere.
unsafe fn paint_offers(h: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(h, &mut ps);
    let (dark, scale, offers, font, icons) = SHARED.with(|s| {
        let s = s.borrow();
        (s.dark, s.scale, s.offers.clone(), s.font, s.icon_font)
    });
    let c = colors(dark);
    let px = |points: f64| (points * scale).round() as i32;
    let mut client = RECT::default();
    let _ = GetClientRect(h, &mut client);
    // The corners outside the rounding in the pane's background: the window class has no brush, so they'd be black.
    let back = CreateSolidBrush(rgb(c.back));
    FillRect(hdc, &client, HBRUSH(back.0));
    let _ = DeleteObject(HGDIOBJ(back.0));
    round_rect(hdc, client, c.field, c.edge, px(6.0));
    SetBkMode(hdc, TRANSPARENT);
    let old = SelectObject(hdc, HGDIOBJ(font as *mut core::ffi::c_void));
    let row_h = row_height(scale);
    let pad = px(10.0);
    if offers.looking {
        SetTextColor(hdc, rgb(c.text));
        let mut r = RECT {
            left: pad,
            right: client.right - pad,
            top: 0,
            bottom: row_h,
        };
        let looking = blaze_app_core::app_core_impl::browse_address::LOOKING;
        draw(hdc, looking, &mut r, (DT_LEFT | DT_END_ELLIPSIS).0);
    } else if !offers.trouble.is_empty() {
        let mut sign = RECT {
            left: pad,
            right: pad + px(16.0),
            top: 0,
            bottom: row_h,
        };
        SelectObject(hdc, HGDIOBJ(icons as *mut core::ffi::c_void));
        SetTextColor(hdc, rgb(0xE8963C)); // the warning's orange
        draw(hdc, "\u{E7BA}", &mut sign, DT_CENTER.0); // Warning
        SelectObject(hdc, HGDIOBJ(font as *mut core::ffi::c_void));
        SetTextColor(hdc, rgb(c.text));
        let mut r = RECT {
            left: sign.right + px(6.0),
            right: client.right - pad,
            top: 0,
            bottom: row_h,
        };
        draw(hdc, &offers.trouble, &mut r, (DT_LEFT | DT_END_ELLIPSIS).0);
    } else {
        let scrolls = offers.names.len() > MOST_OFFERS;
        let right = client.right - pad - if scrolls { px(6.0) } else { 0 };
        let hint = "Tab or Enter";
        let hint_w = width_of(hdc, hint);
        for (k, name) in offers
            .names
            .iter()
            .enumerate()
            .skip(offers.top)
            .take(MOST_OFFERS)
        {
            let y = (k - offers.top) as i32 * row_h;
            let row = RECT {
                left: px(3.0),
                right: client.right - px(3.0),
                top: y + px(1.0),
                bottom: y + row_h - px(1.0),
            };
            let chosen = offers.chosen == Some(k);
            if chosen {
                round_rect(hdc, row, c.pressed, c.pressed, px(4.0));
            }
            let mut r = RECT {
                left: pad,
                right: if chosen { right - hint_w - pad } else { right },
                top: y,
                bottom: y + row_h,
            };
            SetTextColor(hdc, rgb(c.text));
            draw(hdc, name, &mut r, (DT_LEFT | DT_END_ELLIPSIS).0);
            if chosen {
                let mut r = RECT {
                    left: right - hint_w,
                    right,
                    top: y,
                    bottom: y + row_h,
                };
                SetTextColor(hdc, rgb(c.dim));
                draw(hdc, hint, &mut r, DT_RIGHT.0);
            }
        }
        if scrolls {
            // A thin scroll bar: where the rows in sight are among all of them.
            let n = offers.names.len() as i32;
            let track = client.bottom - px(8.0);
            let thumb_h = (track * MOST_OFFERS as i32 / n).max(px(16.0));
            let thumb_y =
                px(4.0) + (track - thumb_h) * offers.top as i32 / (n - MOST_OFFERS as i32).max(1);
            let thumb = RECT {
                left: client.right - px(7.0),
                right: client.right - px(4.0),
                top: thumb_y,
                bottom: thumb_y + thumb_h,
            };
            let brush = CreateSolidBrush(rgb(c.dim));
            FillRect(hdc, &thumb, HBRUSH(brush.0));
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
    }
    SelectObject(hdc, old);
    let _ = EndPaint(h, &ps);
}

/// The field's text, without its saying so.
pub(super) fn set_text(field: HWND, text: &str) {
    SHARED.with(|s| s.borrow_mut().quiet = true);
    // SAFETY: text for our own control.
    unsafe {
        let _ = super::set_window_text(field, windows::core::PCWSTR(wide(text).as_ptr()));
    }
    SHARED.with(|s| s.borrow_mut().quiet = false);
}

/// The window class of the offers.
pub(super) const OFFERS_CLASS: windows::core::PCWSTR = w!("BlazeBrowseOffers");

/// Its height for these offers: a row for each in sight, or one for why Return led nowhere.
pub(super) fn offers_height(offers: &Offers, scale: f64) -> i32 {
    let rows = if offers.trouble.is_empty() && !offers.looking {
        offers.names.len().min(MOST_OFFERS)
    } else {
        1
    };
    rows as i32 * row_height(scale) + (2.0 * scale).round() as i32
}

/// The first row in sight so that the chosen one is.
pub(super) fn keep_in_sight(top: usize, chosen: Option<usize>, n: usize) -> usize {
    let most = n.saturating_sub(MOST_OFFERS);
    let top = top.min(most);
    match chosen {
        Some(c) if c < top => c,
        Some(c) if c >= top + MOST_OFFERS => c + 1 - MOST_OFFERS,
        _ => top,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Up and Down keep the chosen offer in sight, eight at a time.
    #[test]
    fn the_chosen_offer_stays_in_sight() {
        assert_eq!(keep_in_sight(0, Some(3), 20), 0);
        assert_eq!(keep_in_sight(0, Some(8), 20), 1);
        assert_eq!(keep_in_sight(5, Some(2), 20), 2);
        assert_eq!(
            keep_in_sight(0, Some(19), 20),
            12,
            "around the end, to the last"
        );
        assert_eq!(keep_in_sight(15, None, 10), 2, "fewer offers than before");
        let o = Offers {
            names: vec!["a".into(); 20],
            ..Default::default()
        };
        assert_eq!(offers_height(&o, 1.0), 8 * 26 + 2);
    }
}
