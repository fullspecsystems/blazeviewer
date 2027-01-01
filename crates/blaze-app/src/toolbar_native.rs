//! The toolbar as a window of Windows' own (JD, 2026-12-31: "build the native win32 toolbar as an alternate design so we can
//! see what it looks like"; he went with it). It's Windows' toolbar; Linux keeps the egui strip ([`crate::toolbar`]).
//!
//! **The egui strip on Windows, for comparing:** `BLAZE_TOOLBAR=egui` brings it back. Take the switch out (the
//! `native_toolbar_wanted` branches in `main.rs`, and this note) once a release has shipped with the native toolbar and
//! nothing has come back about it: by 0.13. The egui strip itself stays, as Linux's.
//!
//! The same buttons, the same order, the same actions and the same plan for a narrow window as the egui strip: only the
//! drawing differs. It's drawn the way Windows 11 draws a command bar (Explorer's, WinUI's): its glyphs from Segoe Fluent
//! Icons, the system's own icon font (Segoe MDL2 Assets on Windows 10), Segoe UI Variable for the words, a subtle fill
//! under the pointer and a quieter one while pressed, 4-pixel corners, thin lines between the groups, the accent for a
//! button that's on, and the system's tooltips. Nothing of it is bundled: the fonts are Windows'.
//!
//! Like Browse's pane it's a child of the main window, in the strip the egui toolbar reserves at the top, so the picture
//! is fitted below it as before. It never takes the keyboard.

use blaze_app_core::{Action, Keymap};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect, SelectObject, SetBkMode,
    SetGraphicsMode, SetTextColor, SetWorldTransform, ANTIALIASED_QUALITY, CLEARTYPE_QUALITY,
    DEFAULT_CHARSET, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FW_NORMAL, GM_ADVANCED, HDC, HGDIOBJ, PAINTSTRUCT,
    SRCCOPY, TRANSPARENT, XFORM,
};
use windows::Win32::UI::Controls::{TOOLTIP_FLAGS, TTTOOLINFOW};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, KillTimer, LoadCursorW,
    RegisterClassW, SendMessageW, SetTimer, SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW,
    HMENU, IDC_ARROW, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CAPTURECHANGED, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NOTIFY, WM_PAINT, WM_TIMER, WNDCLASSW,
    WS_CHILD, WS_CLIPSIBLINGS, WS_EX_TOPMOST, WS_POPUP,
};

use crate::browse_native::{rgb, smooth_round_rect, wide};
use crate::panels_ui::PanelAction;
use crate::toolbar::{self, ToolbarState};

/// Whether the native toolbar is shown: always, unless `BLAZE_TOOLBAR=egui` asks for the egui strip to compare. Read once.
pub fn wanted() -> bool {
    static WANTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WANTED.get_or_init(|| {
        !std::env::var("BLAZE_TOOLBAR").is_ok_and(|v| v.eq_ignore_ascii_case("egui"))
    })
}

/// Whether the two-tone icons have their part in the accent. Off: JD found the light shade on white outlines didn't look
/// good, and thought the dark one might; `BLAZE_TOOLBAR_DETAILS=on` shows that, to compare.
fn details() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("BLAZE_TOOLBAR_DETAILS").is_ok_and(|v| v.eq_ignore_ascii_case("on"))
    })
}

/// Points, as the egui strip has them.
/// A button: as high as the egui strip's, and as wide as Explorer's command bar has them, 48 points from one to the next.
const BTN: f64 = 32.0;
const BTN_W: f64 = 40.0;
const ITEM_GAP: f64 = 8.0;
const GROUP_GAP: f64 = 17.0;
/// The room kept for the counter, "12,345 / 67,890" at its widest.
const COUNTER_W: f64 = 100.0;
const EDGE_PAD: f64 = 8.0;
const ICON: f64 = 16.0;
const LABEL_W: f64 = 6.0 + 5.0 * 7.0;
const RADIUS: f64 = 4.0;
/// The line between two groups: as high as a glyph and a bit, as WinUI's AppBarSeparator.
const SEPARATOR_H: f64 = 20.0;

/// Windows 11's command bar, light and dark: the layer behind it, the subtle fills under the pointer and while pressed, the
/// text, the quieter text, text that can't be used, the lines between groups and below the strip, and the text on a fill
/// under the pointer. A button that's on has the accent, and white on it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    back: u32,
    hover: u32,
    pressed: u32,
    text: u32,
    quiet: u32,
    off: u32,
    line: u32,
    hover_ink: u32,
    on: u32,
    on_ink: u32,
    /// The two-tone icons' part in the accent, and the slideshow's darker rest: colours of our own.
    ours: bool,
}

const DARK: Look = Look {
    back: 0x202020,
    hover: 0x2D2D2D,
    pressed: 0x292929,
    text: 0xFFFFFF,
    quiet: 0xC5C5C5,
    off: 0x6E6E6E,
    line: 0x333333,
    hover_ink: 0xFFFFFF,
    on: 0,
    on_ink: 0xFFFFFF,
    ours: true,
};
const LIGHT: Look = Look {
    back: 0xF3F3F3,
    hover: 0xEAEAEA,
    pressed: 0xEDEDED,
    text: 0x1A1A1A,
    quiet: 0x5D5D5D,
    off: 0x9D9D9D,
    line: 0xE0E0E0,
    hover_ink: 0x1A1A1A,
    on: 0,
    on_ink: 0xFFFFFF,
    ours: true,
};

/// A high-contrast theme's colours, as `0xRRGGBB`: the window, its text, the highlight and its text, and text that can't
/// be used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Contrast {
    pub window: u32,
    pub text: u32,
    pub highlight: u32,
    pub highlight_text: u32,
    pub gray: u32,
}

/// What the strip is drawn with. In a high-contrast theme every colour is Windows' own, so that none of ours wins (Rowan):
/// the highlight under the pointer and for a button that's on, and neither the accent nor the two-tone parts.
fn look(dark: bool, contrast: Option<Contrast>, accent: u32) -> Look {
    match contrast {
        Some(c) => Look {
            back: c.window,
            hover: c.highlight,
            pressed: c.highlight,
            text: c.text,
            quiet: c.highlight_text,
            off: c.gray,
            line: c.text,
            hover_ink: c.highlight_text,
            on: c.highlight,
            on_ink: c.highlight_text,
            ours: false,
        },
        None => Look {
            on: accent,
            ..if dark { DARK } else { LIGHT }
        },
    }
}

/// The high-contrast theme's colours while one is on.
pub(crate) fn high_contrast() -> Option<Contrast> {
    use windows::Win32::Graphics::Gdi::{
        GetSysColor, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW,
        COLOR_WINDOWTEXT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    // HIGHCONTRASTW, without the crate's accessibility feature for one struct.
    #[repr(C)]
    struct HighContrast {
        size: u32,
        flags: u32,
        scheme: *mut u16,
    }
    const HCF_HIGHCONTRASTON: u32 = 0x1;
    let mut hc = HighContrast {
        size: std::mem::size_of::<HighContrast>() as u32,
        flags: 0,
        scheme: std::ptr::null_mut(),
    };
    // SAFETY: a plain query into a struct of ours, sized as it says.
    let on = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.size,
            Some(&mut hc as *mut _ as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok()
        && hc.flags & HCF_HIGHCONTRASTON != 0;
    // SAFETY: plain queries of the system's colours, which GDI gives as 0x00BBGGRR.
    let sys = |i| {
        let c = unsafe { GetSysColor(i) };
        ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
    };
    on.then(|| Contrast {
        window: sys(COLOR_WINDOW),
        text: sys(COLOR_WINDOWTEXT),
        highlight: sys(COLOR_HIGHLIGHT),
        highlight_text: sys(COLOR_HIGHLIGHTTEXT),
        gray: sys(COLOR_GRAYTEXT),
    })
}

/// What a button does when it's used.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Does {
    /// Once, on the click.
    Click(Action),
    /// Held, it goes on (hold-to-blaze), as the egui strip's Previous, Next and the random ones.
    Hold(Action),
    Browse,
}

#[derive(Clone, Debug)]
struct Button {
    glyph: char,
    mirror: bool,
    does: Does,
    on: bool,
    enabled: bool,
    tip: String,
    /// The slideshow's interval beside its glyph, and how much of it is filled with the accent.
    label: Option<(String, Option<f32>)>,
    /// A second glyph under the first, in Windows' accent, as Windows 11's two-tone icons have a part in it (JD): Play's
    /// triangle, the info disc, the folder.
    fill: Option<char>,
    /// In the window's pixels, once laid out.
    rect: RECT,
}

#[derive(Default)]
struct Shared {
    hwnd: isize,
    tip: isize,
    dark: bool,
    /// The two-tone icons' accent, as `0xRRGGBB`.
    detail: u32,
    scale: f64,
    buttons: Vec<Button>,
    /// Where the lines between groups go, and the counter's words and place.
    lines: Vec<i32>,
    counter: Option<(String, RECT)>,
    hover: Option<usize>,
    pressed: Option<usize>,
    /// For the app's next turn.
    actions: Vec<PanelAction>,
    /// The button a screen reader has just pressed, and when: its new state is said when it comes ([`announce`]).
    pressed_by_reader: Option<(usize, std::time::Instant)>,
    /// The live region a screen reader's press is said through, once made, and its words ([`announce`]).
    live: isize,
    live_words: String,
    /// Narrator's stand-in for each button ([`sync_proxies`]), whether it's one that's on or off, and what it last said:
    /// where it was, its words, whether it was on and could be used.
    proxies: Vec<Proxy>,
    icons: isize,
    words: isize,
    small: isize,
    /// The slide on screen, as the core last said it: how far it was, how long it had to go, and when that was. The fill is
    /// worked out from it each time the button is drawn, so it moves smoothly (JD: as it does on the Mac).
    glide: Option<(f32, Option<f32>, std::time::Instant)>,
}

thread_local! {
    static SHARED: RefCell<Shared> = RefCell::new(Shared::default());
}

/// The strip's state, read from a window procedure if nobody is changing it, else `None`. Windows can call a window
/// procedure while the strip is being changed (a screen reader's hook asking a stand-in for its words, a message passed on),
/// and a panic there ended Blaze (Armin).
fn read<R>(f: impl FnOnce(&Shared) -> R) -> Option<R> {
    SHARED.with(|s| s.try_borrow().ok().map(|s| f(&s)))
}

/// The same, to change it.
fn write<R>(f: impl FnOnce(&mut Shared) -> R) -> Option<R> {
    SHARED.with(|s| s.try_borrow_mut().ok().map(|mut s| f(&mut s)))
}

/// The toolbar window, while there is one.
pub struct NativeToolbar {
    hwnd: HWND,
    /// What it shows now, and the keymap's words for its tooltips, compared each turn.
    state: Option<ToolbarState>,
    placed: Option<(i32, i32, i32, i32)>,
    timer: bool,
}

const TIMER: usize = 0x7B;

impl NativeToolbar {
    /// A child of the main window, hidden until it's placed.
    pub fn new(parent: isize) -> Option<Self> {
        // SAFETY: a window class and a child window of our own, on the app's thread.
        unsafe {
            let class = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(proc),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: w!("BlazeToolbar"),
                ..Default::default()
            };
            let _ = RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BlazeToolbar"),
                PCWSTR::null(),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                0,
                0,
                Some(HWND(parent as *mut _)),
                Some(HMENU(std::ptr::null_mut())),
                None,
                None,
            )
            .ok()?;
            SHARED.with(|s| s.borrow_mut().hwnd = hwnd.0 as isize);
            make_tip(hwnd);
            Some(Self {
                hwnd,
                state: None,
                placed: None,
                timer: false,
            })
        }
    }

    /// In the strip at the top of the main window's client area, `(x, y, w, h)` in its pixels; `None` hides it.
    pub fn place(&mut self, at: Option<(i32, i32, i32, i32)>) {
        if self.placed == at {
            return;
        }
        self.placed = at;
        // SAFETY: our own child window.
        unsafe {
            match at {
                Some((x, y, w, h)) => {
                    let _ =
                        SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                }
                None => {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
            }
        }
        self.state = None; // laid out again for the new width
    }

    /// What it shows, as the egui strip's state says, at the display's `scale`. Drawn again only when that changed.
    pub fn show(&mut self, st: ToolbarState, keymap: &Keymap, scale: f64) {
        if self.state == Some(st) {
            return;
        }
        self.state = Some(st);
        let hwnd = self.hwnd;
        // SAFETY: our own window, asked its size.
        let width = unsafe {
            let mut r = RECT::default();
            let _ = GetClientRect(hwnd, &mut r);
            r.right
        };
        let scale = scale.max(0.5);
        let (buttons, lines, counter) = lay_out(&st, keymap, width, scale);
        let tools = SHARED.with(|s| {
            let mut s = s.borrow_mut();
            if s.scale != scale || s.icons == 0 {
                fonts(&mut s, scale);
            }
            if s.dark != st.dark || s.detail == 0 {
                s.detail = detail_colour(st.dark);
            }
            s.dark = st.dark;
            s.scale = scale;
            // A tool for each button, so that each says its own words where it is.
            let tools_changed = s.buttons.len() != buttons.len()
                || s.buttons
                    .iter()
                    .zip(&buttons)
                    .any(|(a, b)| a.rect != b.rect);
            let rects: Vec<RECT> = buttons.iter().map(|b| b.rect).collect();
            s.buttons = buttons;
            s.lines = lines;
            s.counter = counter;
            tools_changed.then(|| (s.tip, s.hwnd, s.dark, rects))
        });
        // Windows is told only now, with the strip no longer being changed: its calls can come back into it (Armin).
        if let Some((tip, hwnd, dark, rects)) = tools {
            retool(tip, hwnd, dark, &rects);
        }
        sync_proxies();
        // SAFETY: our own window's repaint.
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }

    /// The slide on screen, from the core each turn. While it runs the slideshow's button is drawn again about 60 times a
    /// second, by itself, and only that button: a few dozen pixels.
    pub fn slide(&mut self, progress: Option<blaze_app_core::slide_motion::Progress>) {
        let glide = progress.map(|p| (p.part, p.left, std::time::Instant::now()));
        let moving = glide.is_some_and(|(_, left, _)| left.is_some());
        SHARED.with(|s| s.borrow_mut().glide = glide);
        // SAFETY: our own window's timer.
        unsafe {
            if moving && !self.timer {
                let _ = SetTimer(Some(self.hwnd), TIMER, 15, None);
                self.timer = true;
            } else if !moving && self.timer {
                let _ = KillTimer(Some(self.hwnd), TIMER);
                self.timer = false;
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    /// The keys or the keyboard changed: its words are written again at the next turn.
    pub fn forget(&mut self) {
        self.state = None;
    }

    /// What was used since the last turn, for the app to do as it does the egui strip's.
    pub fn take_actions(&self) -> Vec<PanelAction> {
        SHARED.with(|s| std::mem::take(&mut s.borrow_mut().actions))
    }
}

impl Drop for NativeToolbar {
    fn drop(&mut self) {
        // SAFETY: our own window, and its tooltip with it.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn fonts(s: &mut Shared, scale: f64) {
    // Masks made with the old fonts, whose handles Windows may hand out again.
    MASKS.with(|m| m.borrow_mut().clear());
    // SAFETY: fonts of our own, the old ones deleted.
    unsafe {
        for f in [s.icons, s.words, s.small] {
            if f != 0 {
                let _ = DeleteObject(HGDIOBJ(f as *mut _));
            }
        }
        // Icons in grey smoothing, as Explorer draws them: ClearType's coloured edges on their thin strokes made them look
        // purple on the light theme. Words in ClearType, as Windows' own text.
        let font = |name: PCWSTR, points: f64, quality| {
            CreateFontW(
                -((points * scale).round() as i32),
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                quality,
                0,
                name,
            )
            .0 as isize
        };
        // Windows 11's icons, or Windows 10's, which have the same code points for these.
        s.icons = if has_font("Segoe Fluent Icons") {
            font(w!("Segoe Fluent Icons"), ICON, ANTIALIASED_QUALITY)
        } else {
            font(w!("Segoe MDL2 Assets"), ICON, ANTIALIASED_QUALITY)
        };
        let text = if has_font("Segoe UI Variable Text") {
            w!("Segoe UI Variable Text")
        } else {
            w!("Segoe UI")
        };
        s.words = font(text, 13.0, CLEARTYPE_QUALITY);
        s.small = font(text, 12.0, CLEARTYPE_QUALITY);
    }
}

/// Whether a font of that name is installed: Segoe Fluent Icons and Segoe UI Variable came with Windows 11.
pub(crate) fn has_font(name: &str) -> bool {
    use windows::Win32::Graphics::Gdi::{
        EnumFontFamiliesExW, GetDC, ReleaseDC, LOGFONTW, TEXTMETRICW,
    };
    unsafe extern "system" fn found(
        _: *const LOGFONTW,
        _: *const TEXTMETRICW,
        _: u32,
        seen: LPARAM,
    ) -> i32 {
        *(seen.0 as *mut bool) = true;
        0
    }
    let mut seen = false;
    let mut want = LOGFONTW {
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    for (i, c) in name.encode_utf16().take(31).enumerate() {
        want.lfFaceName[i] = c;
    }
    // SAFETY: the screen's DC, asked for one family and let go.
    unsafe {
        let dc = GetDC(None);
        EnumFontFamiliesExW(
            dc,
            &want,
            Some(found),
            LPARAM(&mut seen as *mut bool as isize),
            0,
        );
        ReleaseDC(None, dc);
    }
    seen
}

/// The buttons as the egui strip has them, laid out in `width` pixels: the groups from the left with a line between two, and
/// the counter and Full Screen at the right. The same plan drops the folder buttons first, then rotate, then random.
///
/// What fits is measured, not guessed: all groups and the counter first, then without the folder buttons, without rotate,
/// without random (the egui strip's order), then without the counter. Armin: at 367 points Full Screen lay on half of
/// Delete, and a click there would have deleted. In a window too narrow even for that, the buttons that would reach Full
/// Screen are left out: none lies on another.
fn lay_out(st: &ToolbarState, keymap: &Keymap, width: i32, scale: f64) -> Laid {
    let plan = |folder_nav, rotate, random| toolbar::LayoutPlan {
        random,
        rotate,
        folder_nav,
    };
    let plans = [
        plan(true, true, true),
        plan(false, true, true),
        plan(false, false, true),
        plan(false, false, false),
    ];
    for counter in [true, false] {
        for p in plans {
            let (laid, fits) = place(st, keymap, width, scale, p, counter);
            if fits {
                return laid;
            }
        }
    }
    let ((mut buttons, mut lines, _), _) = place(st, keymap, width, scale, plans[3], false);
    let limit =
        buttons.last().map_or(0, |full| full.rect.left) - (GROUP_GAP * scale).round() as i32;
    let last = buttons.len() - 1;
    let mut i = 0;
    buttons.retain(|b| {
        i += 1;
        i - 1 == last || b.rect.right <= limit
    });
    lines.retain(|&x| x < limit);
    (buttons, lines, None)
}

/// The buttons, Full Screen last; where the lines between groups go; and the counter's words and place.
type Laid = (Vec<Button>, Vec<i32>, Option<(String, RECT)>);

/// The buttons for `plan`, with the counter if `counter`, laid out in `width` pixels; and whether the groups end before the
/// counter (or Full Screen) begins.
fn place(
    st: &ToolbarState,
    keymap: &Keymap,
    width: i32,
    scale: f64,
    plan: toolbar::LayoutPlan,
    counter: bool,
) -> (Laid, bool) {
    let px = |points: f64| (points * scale).round() as i32;
    let tip = |name: &str, action| toolbar::tip(keymap, name, action);
    let button = |glyph: u32, does, tip: String| Button {
        glyph: char::from_u32(glyph).unwrap_or(' '),
        mirror: false,
        does,
        on: false,
        enabled: true,
        tip,
        label: None,
        fill: None,
        rect: RECT::default(),
    };
    let mut groups: Vec<Vec<Button>> = Vec::new();
    if let Some(open) = st.browse {
        groups.push(vec![Button {
            on: open,
            ..button(0xE8A0, Does::Browse, tip("Browse", Action::Browse))
        }]);
    }
    groups.push(vec![
        button(
            0xE76B,
            Does::Hold(Action::Prev),
            toolbar::hold_tip(keymap, "Previous", Action::Prev),
        ),
        button(
            0xE76C,
            Does::Hold(Action::Next),
            toolbar::hold_tip(keymap, "Next", Action::Next),
        ),
    ]);
    if plan.random {
        groups.push(vec![
            Button {
                mirror: true,
                ..button(
                    0xE8B1,
                    Does::Hold(Action::RandomPrev),
                    tip("Previous random", Action::RandomPrev),
                )
            },
            button(
                0xE8B1,
                Does::Hold(Action::Random),
                tip("Random", Action::Random),
            ),
        ]);
    }
    if plan.folder_nav {
        groups.push(vec![
            button(
                0xE892,
                Does::Click(Action::PrevFolder),
                tip("Previous folder", Action::PrevFolder),
            ),
            button(
                0xE893,
                Does::Click(Action::NextFolder),
                tip("Next folder", Action::NextFolder),
            ),
        ]);
    }
    let (play, play_name) = if st.playing {
        (0xE769, "Pause")
    } else {
        (0xE768, "Play")
    };
    groups.push(vec![
        Button {
            on: st.playing,
            enabled: st.has_motion,
            fill: (!st.playing).then_some('\u{F5B0}'),
            ..button(
                play,
                Does::Click(Action::PlayPause),
                tip(play_name, Action::PlayPause),
            )
        },
        Button {
            on: st.slideshow,
            label: Some((
                toolbar::interval(st.slideshow_interval),
                st.slide.map(|s| s.part()),
            )),
            ..button(
                0xE786,
                Does::Click(Action::SlideshowToggle),
                tip("Slideshow", Action::SlideshowToggle),
            )
        },
    ]);
    if plan.rotate {
        groups.push(vec![
            Button {
                mirror: true,
                enabled: st.can_rotate,
                ..button(
                    0xE7AD,
                    Does::Click(Action::RotateCcw),
                    tip("Rotate left", Action::RotateCcw),
                )
            },
            Button {
                enabled: st.can_rotate,
                ..button(
                    0xE7AD,
                    Does::Click(Action::RotateCw),
                    tip("Rotate right", Action::RotateCw),
                )
            },
        ]);
    }
    groups.push(vec![Button {
        enabled: st.can_delete,
        ..button(
            0xE74D,
            Does::Click(Action::Delete),
            tip("Delete", Action::Delete),
        )
    }]);
    groups.push(vec![
        Button {
            on: st.tree_visible,
            fill: Some('\u{E8D5}'),
            ..button(
                0xE8B7,
                Does::Click(Action::FolderTree),
                tip("Folder tree", Action::FolderTree),
            )
        },
        Button {
            on: st.info_basic,
            ..button(
                0xE90E,
                Does::Click(Action::Info),
                tip("Info line", Action::Info),
            )
        },
        Button {
            on: st.info_full,
            fill: Some('\u{F167}'),
            ..button(
                0xE946,
                Does::Click(Action::FullExif),
                tip("Info panel", Action::FullExif),
            )
        },
    ]);
    let (height, side, wide) = (px(toolbar::TOOLBAR_H as f64), px(BTN), px(BTN_W));
    let top = (height - side) / 2;
    let mut x = px(EDGE_PAD);
    let mut lines = Vec::new();
    let mut buttons = Vec::new();
    for (g, group) in groups.into_iter().enumerate() {
        if g > 0 {
            // The line in the middle of the gap between two groups.
            lines.push(x + px(GROUP_GAP) / 2 - px(ITEM_GAP));
            x += px(GROUP_GAP) - px(ITEM_GAP);
        }
        for mut b in group {
            let w = wide + if b.label.is_some() { px(LABEL_W) } else { 0 };
            b.rect = RECT {
                left: x,
                top,
                right: x + w,
                bottom: top + side,
            };
            x += w + px(ITEM_GAP);
            buttons.push(b);
        }
    }
    // At the right: Full Screen, and the counter before it.
    let right = width - px(EDGE_PAD);
    let mut full = button(
        0xE740,
        Does::Click(Action::Fullscreen),
        tip("Fullscreen", Action::Fullscreen),
    );
    full.rect = RECT {
        left: right - wide,
        top,
        right,
        bottom: top + side,
    };
    let counter = st.counter.filter(|_| counter).map(|(i, n)| {
        let words = format!(
            "{} / {}",
            blaze_hud::hud::format_thousands(i as u64),
            blaze_hud::hud::format_thousands(n as u64)
        );
        let end = full.rect.left - px(GROUP_GAP);
        (
            words,
            RECT {
                left: end - px(COUNTER_W),
                top: 0,
                right: end,
                bottom: height,
            },
        )
    });
    let groups_end = x - px(ITEM_GAP);
    let room_end = counter.as_ref().map_or(full.rect.left, |(_, r)| r.left) - px(GROUP_GAP);
    buttons.push(full);
    ((buttons, lines, counter), groups_end <= room_end)
}

/// Whether a button is on or off rather than done once: Browse, Play, the slideshow and the panels.
fn toggles(b: &Button) -> bool {
    matches!(
        b.does,
        Does::Browse
            | Does::Click(
                Action::PlayPause
                    | Action::SlideshowToggle
                    | Action::FolderTree
                    | Action::Info
                    | Action::FullExif
            )
    )
}

/// What using a button asks of the app: a held one goes once when it's used without a mouse.
fn used(does: Does, actions: &mut Vec<PanelAction>) {
    match does {
        Does::Browse => actions.push(PanelAction::ToggleBrowse),
        Does::Click(action) => actions.push(PanelAction::ToolbarAction(action)),
        Does::Hold(action) => {
            actions.push(PanelAction::ToolbarNavPress(action));
            actions.push(PanelAction::ToolbarNavRelease);
        }
    }
}

/// A stand-in, and what it said last.
struct Proxy {
    hwnd: isize,
    toggle: bool,
    said: Option<(RECT, String, bool, bool)>,
}

/// The system told that a stand-in's name or state changed, so that Narrator says it anew.
fn changed(h: HWND, event: u32) {
    #[link(name = "user32")]
    extern "system" {
        fn NotifyWinEvent(event: u32, hwnd: HWND, id_object: i32, id_child: i32);
    }
    const OBJID_CLIENT: i32 = -4;
    // SAFETY: a plain notification about a window of ours.
    unsafe { NotifyWinEvent(event, h, OBJID_CLIENT, 0) };
}

/// Narrator's view of the strip (Rowan: it mustn't lose that against the egui one, which Narrator can't read at all): on
/// each button lies a real button control, which draws nothing and lets the mouse through to the strip, so the strip
/// still draws and handles everything itself. It has the button's words with its key, says whether it can be used, and a
/// button that's on or off is a push-like check box that says which. Narrator's "press" clicks it ([`proxy_proc`]).
fn sync_proxies() {
    use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
    use windows::Win32::UI::Shell::SetWindowSubclass;
    use windows::Win32::UI::WindowsAndMessaging::{WS_EX_TRANSPARENT, WS_VISIBLE};
    const BS_PUSHBUTTON: u32 = 0x0;
    const BS_AUTOCHECKBOX: u32 = 0x3;
    const BS_PUSHLIKE: u32 = 0x1000;
    const EVENT_OBJECT_STATECHANGE: u32 = 0x800A;
    const EVENT_OBJECT_NAMECHANGE: u32 = 0x800C;
    // What each button is now, and the stand-ins as they were, taken while the strip is borrowed; everything that tells
    // Windows something comes after, with the strip let go. Windows calls back on this thread at once: a screen reader's hook
    // asked a stand-in for its words, the stand-in borrowed the strip, and Blaze ended (Armin).
    let taken = write(|s| {
        let wants: Vec<(bool, (RECT, String, bool, bool))> = s
            .buttons
            .iter()
            .map(|b| (toggles(b), (b.rect, b.tip.clone(), b.on, b.enabled)))
            .collect();
        // A press by a screen reader is said for two seconds: the app turns it on or off at its next turn.
        let reader = s
            .pressed_by_reader
            .filter(|(_, at)| at.elapsed() < std::time::Duration::from_secs(2));
        (
            s.hwnd,
            wants,
            std::mem::take(&mut s.proxies),
            reader.map(|(i, _)| i),
        )
    });
    let Some((parent, wants, mut proxies, reader)) = taken else {
        return;
    };
    let mut said = None;
    let parent = HWND(parent as *mut _);
    // SAFETY: child windows of our own toolbar, made, changed and destroyed on its thread.
    unsafe {
        if proxies
            .iter()
            .map(|p| p.toggle)
            .ne(wants.iter().map(|w| w.0))
        {
            for p in proxies.drain(..) {
                let _ = DestroyWindow(HWND(p.hwnd as *mut _));
            }
            for (i, &(toggle, _)) in wants.iter().enumerate() {
                let style = if toggle {
                    BS_AUTOCHECKBOX | BS_PUSHLIKE
                } else {
                    BS_PUSHBUTTON
                };
                let Ok(h) = CreateWindowExW(
                    WS_EX_TRANSPARENT,
                    w!("BUTTON"),
                    PCWSTR::null(),
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                    0,
                    0,
                    0,
                    0,
                    Some(parent),
                    Some(HMENU((0x100 + i) as *mut _)),
                    None,
                    None,
                ) else {
                    continue;
                };
                let _ = SetWindowSubclass(h, Some(proxy_proc), 0x5450, i);
                proxies.push(Proxy {
                    hwnd: h.0 as isize,
                    toggle,
                    said: None,
                });
            }
        }
        // Nothing is set on a stand-in: a button control draws itself whenever its words or its check are set, and the
        // slideshow's showed "Slideshow (S)" in large black letters on white for a moment at each step (JD). It answers
        // from the strip instead ([`proxy_proc`]); here it's only moved, enabled, and the system told what changed.
        for (i, (p, (_, now))) in proxies.iter_mut().zip(wants).enumerate() {
            let h = HWND(p.hwnd as *mut _);
            let before = p.said.replace(now.clone());
            let r = now.0;
            if before.as_ref().map(|w| w.0) != Some(r) {
                let _ = SetWindowPos(
                    h,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            if before.as_ref().map(|w| w.3) != Some(now.3) {
                let _ = EnableWindow(h, now.3);
            }
            if let Some(before) = before {
                if before.1 != now.1 {
                    changed(h, EVENT_OBJECT_NAMECHANGE);
                }
                if (before.2, before.3) != (now.2, now.3) {
                    changed(h, EVENT_OBJECT_STATECHANGE);
                }
                // The button a screen reader pressed: its new state said aloud, as Narrator says it for a check box that
                // has the keyboard. This one gives the keyboard back to the photo (Armin), so Narrator said nothing.
                if reader == Some(i) && p.toggle && before.2 != now.2 {
                    let name = now.1.split("  ").next().unwrap_or(&now.1);
                    announce(
                        parent,
                        &format!("{name} {}", if now.2 { "on" } else { "off" }),
                    );
                    said = Some(i);
                }
            }
        }
    }
    write(|s| {
        s.proxies = proxies;
        if said.is_some() {
            s.pressed_by_reader = None;
        }
    });
}

/// A sentence for screen readers to say whatever has the keyboard: a live region, a text of one pixel that draws nothing,
/// given the words and the system told they changed. Narrator reads it at once (assertive). Made at the first press by a
/// screen reader, so nobody else has it. UI Automation's notification from the stand-in's window returned S_OK and was
/// never heard (Armin, 0 of 6), as such a host provider isn't one of ours; a live region was, 2 of 2.
fn announce(parent: HWND, words: &str) {
    use windows::Win32::UI::Shell::SetWindowSubclass;
    use windows::Win32::UI::WindowsAndMessaging::{WS_EX_TRANSPARENT, WS_VISIBLE};
    const EVENT_OBJECT_NAMECHANGE: u32 = 0x800C;
    const EVENT_OBJECT_LIVEREGIONCHANGED: u32 = 0x8019;
    let Some(live) = write(|s| {
        s.live_words = words.to_string();
        s.live
    }) else {
        return;
    };
    let mut h = HWND(live as *mut _);
    if live == 0 {
        // SAFETY: a child window of our own toolbar, on its thread; destroyed with it.
        unsafe {
            let Ok(made) = CreateWindowExW(
                WS_EX_TRANSPARENT,
                w!("STATIC"),
                PCWSTR::null(),
                WS_CHILD | WS_VISIBLE,
                0,
                0,
                1,
                1,
                Some(parent),
                None,
                None,
                None,
            ) else {
                return;
            };
            let _ = SetWindowSubclass(made, Some(live_proc), 0x5451, 0);
            assertive(made);
            h = made;
        }
        write(|s| s.live = h.0 as isize);
    }
    changed(h, EVENT_OBJECT_NAMECHANGE);
    changed(h, EVENT_OBJECT_LIVEREGIONCHANGED);
}

/// A window made a live region that's said at once (UIA's LiveSetting, Assertive), and that's neither a control nor content,
/// so that Narrator doesn't stop at its words when somebody walks the toolbar (Armin: it stopped there 3 of 3, and 0 of 5
/// marked so, the words still said 6 of 6). Through Active Accessibility's property service (IAccPropServices::SetHwndProp),
/// called by hand, without the crate's accessibility feature.
unsafe fn assertive(h: HWND) {
    use windows::core::{IUnknown, Interface, GUID, HRESULT};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    const CACC_PROP_SERVICES: GUID = GUID::from_u128(0xb5f8350b_0548_48b1_a6ee_88bd00b4a5e7);
    const IID_IACC_PROP_SERVICES: GUID = GUID::from_u128(0x6e26e776_04f0_495d_80e4_3330352e3169);
    const LIVE_SETTING: GUID = GUID::from_u128(0xc12bcd8e_2a8e_4950_8ae7_3625111d58eb);
    const IS_CONTROL_ELEMENT: GUID = GUID::from_u128(0x95f35085_abcc_4afd_a5f4_dbb46c230fdb);
    const IS_CONTENT_ELEMENT: GUID = GUID::from_u128(0x4bda64a8_f5d8_480b_8155_ef2e89adb672);
    const VT_BOOL: u16 = 11;
    const VARIANT_FALSE: u64 = 0;
    const OBJID_CLIENT: u32 = 0xFFFF_FFFC;
    const CHILDID_SELF: u32 = 0;
    const VT_I4: u16 = 3;
    const ASSERTIVE: u64 = 2;
    /// A VARIANT as it lies in memory on 64-bit Windows: its type, three reserved words, and 16 bytes of value.
    #[repr(C)]
    struct Variant {
        vt: u16,
        reserved: [u16; 3],
        value: [u64; 2],
    }
    type SetHwndProp =
        unsafe extern "system" fn(*mut core::ffi::c_void, HWND, u32, u32, GUID, Variant) -> HRESULT;
    let Ok(unknown) =
        CoCreateInstance::<_, IUnknown>(&CACC_PROP_SERVICES, None, CLSCTX_INPROC_SERVER)
    else {
        return;
    };
    let mut raw = std::ptr::null_mut();
    if unknown.query(&IID_IACC_PROP_SERVICES, &mut raw).is_err() || raw.is_null() {
        return;
    }
    let services = IUnknown::from_raw(raw);
    // IUnknown's three, then SetPropValue, SetPropServer, ClearProps, and SetHwndProp.
    let vtable = *(services.as_raw() as *const *const usize);
    let set: SetHwndProp = std::mem::transmute(*vtable.add(6));
    for (property, vt, value) in [
        (LIVE_SETTING, VT_I4, ASSERTIVE),
        (IS_CONTROL_ELEMENT, VT_BOOL, VARIANT_FALSE),
        (IS_CONTENT_ELEMENT, VT_BOOL, VARIANT_FALSE),
    ] {
        let v = Variant {
            vt,
            reserved: [0; 3],
            value: [value, 0],
        };
        let _ = set(
            services.as_raw(),
            h,
            OBJID_CLIENT,
            CHILDID_SELF,
            property,
            v,
        );
    }
}

/// The live region: draws nothing, lets the mouse through, and its words are the last thing said ([`announce`]).
unsafe extern "system" fn live_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::WM_NCHITTEST;
    const HTTRANSPARENT: isize = -1;
    const WM_SETTEXT: u32 = 0x000C;
    const WM_GETTEXT: u32 = 0x000D;
    const WM_GETTEXTLENGTH: u32 = 0x000E;
    let words =
        || -> Vec<u16> { read(|s| s.live_words.encode_utf16().collect()).unwrap_or_default() };
    match msg {
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT),
        WM_ERASEBKGND => return LRESULT(1),
        WM_SETTEXT => return LRESULT(1),
        WM_GETTEXTLENGTH => return LRESULT(words().len() as isize),
        WM_GETTEXT => {
            let room = wp.0;
            let out = lp.0 as *mut u16;
            if room == 0 || out.is_null() {
                return LRESULT(0);
            }
            let words = words();
            let n = words.len().min(room - 1);
            std::ptr::copy_nonoverlapping(words.as_ptr(), out, n);
            *out.add(n) = 0;
            return LRESULT(n as isize);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            return LRESULT(0);
        }
        _ => {}
    }
    windows::Win32::UI::Shell::DefSubclassProc(h, msg, wp, lp)
}

/// A stand-in draws nothing, lets the mouse through to the strip, and Narrator's click on it uses its button.
unsafe extern "system" fn proxy_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    index: usize,
) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::WM_NCHITTEST;
    const HTTRANSPARENT: isize = -1;
    const BM_CLICK: u32 = 0x00F5;
    const WM_SETTEXT: u32 = 0x000C;
    const WM_GETTEXT: u32 = 0x000D;
    const WM_GETTEXTLENGTH: u32 = 0x000E;
    const WM_ENABLE: u32 = 0x000A;
    const WM_KILLFOCUS: u32 = 0x0008;
    const WM_UPDATEUISTATE: u32 = 0x0128;
    const BM_GETCHECK: u32 = 0x00F0;
    const BM_SETCHECK: u32 = 0x00F1;
    const BM_GETSTATE: u32 = 0x00F2;
    const BM_SETSTATE: u32 = 0x00F3;
    let button =
        |f: &dyn Fn(&Button) -> isize| read(|s| s.buttons.get(index).map_or(0, f)).unwrap_or(0);
    match msg {
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT),
        WM_ERASEBKGND => return LRESULT(1),
        // Its words and whether it's on are the strip's, asked for when wanted: nothing is ever set on it, so it never
        // draws itself.
        WM_GETTEXTLENGTH => return LRESULT(button(&|b| b.tip.encode_utf16().count() as isize)),
        WM_GETTEXT => {
            let room = wp.0;
            let out = lp.0 as *mut u16;
            if room == 0 || out.is_null() {
                return LRESULT(0);
            }
            let words: Vec<u16> = read(|s| {
                s.buttons
                    .get(index)
                    .map(|b| b.tip.encode_utf16().collect())
                    .unwrap_or_default()
            })
            .unwrap_or_default();
            let n = words.len().min(room - 1);
            std::ptr::copy_nonoverlapping(words.as_ptr(), out, n);
            *out.add(n) = 0;
            return LRESULT(n as isize);
        }
        BM_GETCHECK | BM_GETSTATE => return LRESULT(button(&|b| isize::from(b.on))),
        WM_SETTEXT => return LRESULT(1),
        BM_SETCHECK | BM_SETSTATE | WM_ENABLE | WM_KILLFOCUS | WM_UPDATEUISTATE => {
            return LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            return LRESULT(0);
        }
        // UI Automation's press gives a button the keyboard first (Armin): it goes straight back to the window that had it,
        // or to the main window, so that Space and the arrows still turn the photos.
        windows::Win32::UI::WindowsAndMessaging::WM_SETFOCUS => {
            use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
            use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, IsWindow, GA_ROOT};
            let before = HWND(wp.0 as *mut _);
            let back = if !before.is_invalid() && IsWindow(Some(before)).as_bool() {
                before
            } else {
                GetAncestor(h, GA_ROOT)
            };
            let _ = SetFocus(Some(back));
            return LRESULT(0);
        }
        BM_CLICK => {
            // Behind a question the viewer is switched off (crate::waits), and a click on the strip goes nowhere; a screen
            // reader's press on a stand-in goes nowhere either. Switching the viewer off leaves the stand-ins' own flag on,
            // so Narrator's Invoke on the Trash still deleted behind the question (Armin's fault, another way).
            if viewer_waits(h) {
                return LRESULT(0);
            }
            write(|s| {
                if let Some(does) = s.buttons.get(index).filter(|b| b.enabled).map(|b| b.does) {
                    used(does, &mut s.actions);
                    s.pressed_by_reader = Some((index, std::time::Instant::now()));
                }
            });
            return LRESULT(0);
        }
        _ => {}
    }
    windows::Win32::UI::Shell::DefSubclassProc(h, msg, wp, lp)
}

/// Whether the window `h` is in is switched off, behind a question. No window, as in a test: no.
fn viewer_waits(h: HWND) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};
    // SAFETY: questions about a window; a handle that's gone gives no root.
    unsafe {
        let root = GetAncestor(h, GA_ROOT);
        !root.is_invalid() && !IsWindowEnabled(root).as_bool()
    }
}

/// A tooltip window for the toolbar, its words asked for when they're shown. Dark in the dark theme.
fn make_tip(owner: HWND) {
    const TTS_ALWAYSTIP: u32 = 0x01;
    const TTS_NOPREFIX: u32 = 0x02;
    const TTM_SETMAXTIPWIDTH: u32 = 0x0400 + 24;
    // SAFETY: a tooltip window of our own, owned by the toolbar.
    unsafe {
        let Ok(tip) = CreateWindowExW(
            WS_EX_TOPMOST,
            w!("tooltips_class32"),
            PCWSTR::null(),
            WINDOW_STYLE(WS_POPUP.0 | TTS_ALWAYSTIP | TTS_NOPREFIX),
            0,
            0,
            0,
            0,
            Some(owner),
            None,
            None,
            None,
        ) else {
            return;
        };
        SendMessageW(tip, TTM_SETMAXTIPWIDTH, Some(WPARAM(0)), Some(LPARAM(480)));
        SHARED.with(|s| s.borrow_mut().tip = tip.0 as isize);
    }
}

/// One tool for each button, where it is, its words asked for when shown (`TTN_GETDISPINFOW`).
fn retool(tip: isize, hwnd: isize, dark: bool, rects: &[RECT]) {
    const TTM_ADDTOOLW: u32 = 0x0400 + 50;
    const TTM_DELTOOLW: u32 = 0x0400 + 51;
    const TTF_SUBCLASS: u32 = 0x10;
    if tip == 0 {
        return;
    }
    let tip = HWND(tip as *mut _);
    let hwnd = HWND(hwnd as *mut _);
    // SAFETY: our own tooltip, told of rectangles of our own window.
    unsafe {
        let theme = if dark {
            w!("DarkMode_Explorer")
        } else {
            w!("Explorer")
        };
        let _ = windows::Win32::UI::Controls::SetWindowTheme(tip, theme, PCWSTR::null());
        for id in 0..32usize {
            let info = TTTOOLINFOW {
                cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                hwnd,
                uId: id,
                ..Default::default()
            };
            SendMessageW(
                tip,
                TTM_DELTOOLW,
                Some(WPARAM(0)),
                Some(LPARAM(&info as *const _ as isize)),
            );
        }
        for (id, &rect) in rects.iter().enumerate() {
            let info = TTTOOLINFOW {
                cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                uFlags: TOOLTIP_FLAGS(TTF_SUBCLASS),
                hwnd,
                uId: id,
                rect,
                lpszText: windows::core::PWSTR(-1isize as *mut u16), // LPSTR_TEXTCALLBACKW
                ..Default::default()
            };
            SendMessageW(
                tip,
                TTM_ADDTOOLW,
                Some(WPARAM(0)),
                Some(LPARAM(&info as *const _ as isize)),
            );
        }
    }
}

fn hit(x: i32, y: i32) -> Option<usize> {
    read(|s| {
        s.buttons.iter().position(|b| {
            b.enabled
                && x >= b.rect.left
                && x < b.rect.right
                && y >= b.rect.top
                && y < b.rect.bottom
        })
    })
    .flatten()
}

fn point(lp: LPARAM) -> (i32, i32) {
    (
        (lp.0 & 0xFFFF) as i16 as i32,
        ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
    )
}

fn redraw(h: HWND) {
    // SAFETY: our own window.
    unsafe {
        let _ = InvalidateRect(Some(h), None, false);
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // Clicked, it never takes the keyboard from the photo or from Browse.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(h, &mut ps);
            paint(h, hdc);
            let _ = EndPaint(h, &ps);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let (x, y) = point(lp);
            let at = hit(x, y);
            let changed = write(|s| std::mem::replace(&mut s.hover, at) != at).unwrap_or(false);
            if changed {
                redraw(h);
            }
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut track);
        }
        // WM_MOUSELEAVE
        0x02A3 => {
            write(|s| s.hover = None);
            redraw(h);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point(lp);
            if let Some(i) = hit(x, y) {
                SetCapture(h);
                write(|s| {
                    s.pressed = Some(i);
                    // Held, Previous and Next go on until it's let go, as their keys do.
                    if let Does::Hold(action) = s.buttons[i].does {
                        s.actions.push(PanelAction::ToolbarNavPress(action));
                    }
                });
                redraw(h);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (x, y) = point(lp);
            let over = hit(x, y);
            let pressed = write(|s| s.pressed.take()).flatten();
            if let Some(i) = pressed {
                write(|s| {
                    match s.buttons[i].does {
                        Does::Hold(_) => s.actions.push(PanelAction::ToolbarNavRelease),
                        // A click is a press and a release on the same button.
                        Does::Click(action) if over == Some(i) => {
                            s.actions.push(PanelAction::ToolbarAction(action))
                        }
                        Does::Browse if over == Some(i) => {
                            s.actions.push(PanelAction::ToggleBrowse)
                        }
                        _ => {}
                    }
                });
                let _ = ReleaseCapture();
                redraw(h);
            }
            return LRESULT(0);
        }
        // Another window took the mouse in the middle of a press: a held button lets go.
        WM_CAPTURECHANGED => {
            let pressed = write(|s| s.pressed.take()).flatten();
            if let Some(i) = pressed {
                write(|s| {
                    if matches!(s.buttons[i].does, Does::Hold(_)) {
                        s.actions.push(PanelAction::ToolbarNavRelease);
                    }
                });
                redraw(h);
            }
        }
        WM_TIMER if wp.0 == TIMER => {
            // Only the slideshow's button.
            let at =
                read(|s| s.buttons.iter().find(|b| b.label.is_some()).map(|b| b.rect)).flatten();
            if let Some(r) = at {
                let _ = InvalidateRect(Some(h), Some(&r), false);
            }
            return LRESULT(0);
        }
        WM_NOTIFY => {
            const TTN_GETDISPINFOW: u32 = (-530i32) as u32;
            let head = &*(lp.0 as *const windows::Win32::UI::Controls::NMHDR);
            if head.code == TTN_GETDISPINFOW {
                let info = &mut *(lp.0 as *mut windows::Win32::UI::Controls::NMTTDISPINFOW);
                let id = info.hdr.idFrom;
                // Into the tooltip's own buffer, which it keeps. The words were in a buffer of ours made anew at each
                // question, and the tooltip asks more than once as it opens: for a moment it showed something else (JD).
                let words = read(|s| s.buttons.get(id).map(|b| b.tip.clone())).flatten();
                if let Some(words) = words {
                    let units: Vec<u16> =
                        words.encode_utf16().take(info.szText.len() - 1).collect();
                    info.szText[..units.len()].copy_from_slice(&units);
                    info.szText[units.len()] = 0;
                    info.lpszText = windows::core::PWSTR(info.szText.as_mut_ptr());
                }
                return LRESULT(0);
            }
        }
        WM_DESTROY => {
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                for f in [s.icons, s.words, s.small] {
                    if f != 0 {
                        let _ = DeleteObject(HGDIOBJ(f as *mut _));
                    }
                }
                *s = Shared::default();
            });
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

/// The strip, drawn whole into a bitmap first and then put on the screen at once, so nothing flickers.
unsafe fn paint(h: HWND, screen: HDC) {
    let mut r = RECT::default();
    let _ = GetClientRect(h, &mut r);
    let (w, hh) = (r.right, r.bottom);
    if w <= 0 || hh <= 0 {
        return;
    }
    let dc = CreateCompatibleDC(Some(screen));
    let bitmap = CreateCompatibleBitmap(screen, w, hh);
    let old_bitmap = SelectObject(dc, HGDIOBJ(bitmap.0));
    // Not while the strip is being changed: drawn again when it has been.
    if read(|s| draw(dc, r, s)).is_none() {
        fill(dc, r, 0x202020);
    }
    let _ = BitBlt(screen, 0, 0, w, hh, Some(dc), 0, 0, SRCCOPY);
    SelectObject(dc, old_bitmap);
    let _ = DeleteObject(HGDIOBJ(bitmap.0));
    let _ = DeleteDC(dc);
}

unsafe fn fill(dc: HDC, r: RECT, color: u32) {
    let brush = CreateSolidBrush(rgb(color));
    FillRect(dc, &r, brush);
    let _ = DeleteObject(HGDIOBJ(brush.0));
}

unsafe fn draw(dc: HDC, all: RECT, s: &Shared) {
    draw_with(dc, all, s, look(s.dark, high_contrast(), accent()));
}

/// The strip in `look`'s colours.
unsafe fn draw_with(dc: HDC, all: RECT, s: &Shared, look: Look) {
    let px = |points: f64| (points * s.scale).round() as i32;
    fill(dc, all, look.back);
    // The line below the strip, between it and what's under it, as below Explorer's command bar.
    fill(
        dc,
        RECT {
            top: all.bottom - 1,
            ..all
        },
        look.line,
    );
    // The lines between the groups.
    let line_h = px(SEPARATOR_H);
    for &x in &s.lines {
        let top = (all.bottom - line_h) / 2;
        fill(
            dc,
            RECT {
                left: x,
                top,
                right: x + 1,
                bottom: top + line_h,
            },
            look.line,
        );
    }
    let accent = look.on;
    let sharpen = icons_need_contrast(s.scale);
    SetBkMode(dc, TRANSPARENT);
    for (i, b) in s.buttons.iter().enumerate() {
        let hovered = s.hover == Some(i) && b.enabled;
        let pressed = s.pressed == Some(i) && s.hover == Some(i);
        let back = match (b.on, pressed, hovered) {
            // On: the accent, a shade lighter under the pointer and darker pressed, as WinUI's toggle buttons.
            (true, true, _) if look.ours => Some(shade(accent, 0x000000, 0.14)),
            (true, false, true) if look.ours => Some(shade(accent, 0xFFFFFF, 0.10)),
            (true, _, _) => Some(accent),
            (false, true, _) => Some(look.pressed),
            (false, false, true) => Some(look.hover),
            _ => None,
        };
        if let Some(back) = back {
            let fill_part = b
                .label
                .as_ref()
                .and_then(|_| glide_part(s))
                .filter(|_| b.on);
            // The slideshow's button: the part that's gone by in the full accent, the rest a shade darker.
            // In high contrast the rest is the window's colour inside a line of the highlight.
            match (fill_part.is_some(), look.ours) {
                (true, true) => {
                    smooth_round_rect(dc, b.rect, px(RADIUS), shade(back, 0x000000, 0.24), None)
                }
                (true, false) => smooth_round_rect(dc, b.rect, px(RADIUS), look.back, Some(back)),
                _ => smooth_round_rect(dc, b.rect, px(RADIUS), back, None),
            }
            if let Some(part) = fill_part {
                let done = ((b.rect.right - b.rect.left) as f32 * part).round() as i32;
                if done > 0 {
                    let clip = RECT {
                        right: b.rect.left + done,
                        ..b.rect
                    };
                    let region = windows::Win32::Graphics::Gdi::CreateRectRgnIndirect(&clip);
                    let _ = windows::Win32::Graphics::Gdi::SelectClipRgn(dc, Some(region));
                    smooth_round_rect(dc, b.rect, px(RADIUS), back, None);
                    let _ = windows::Win32::Graphics::Gdi::SelectClipRgn(dc, None);
                    let _ = DeleteObject(HGDIOBJ(region.0));
                }
            }
        }
        let ink = match (b.enabled, b.on) {
            (false, _) => look.off,
            (true, true) => look.on_ink,
            (true, false) if pressed => look.quiet,
            (true, false) if hovered => look.hover_ink,
            _ => look.text,
        };
        SetTextColor(dc, rgb(ink));
        let glyph_box = RECT {
            right: b.rect.left + px(BTN_W),
            ..b.rect
        };
        // Its part in the accent first, under the outline: not while it's on (it would vanish in the fill) or can't be used.
        if let (Some(part), true, false, true) = (b.fill, b.enabled, b.on, details() && look.ours) {
            SetTextColor(dc, rgb(s.detail));
            glyph(dc, s.icons, glyph_box, part, b.mirror, s.detail, sharpen);
        }
        let face = |ink: u32| {
            SetTextColor(dc, rgb(ink));
            glyph(dc, s.icons, glyph_box, b.glyph, b.mirror, ink, sharpen);
            if let Some((words, _)) = &b.label {
                let old = SelectObject(dc, HGDIOBJ(s.small as *mut _));
                let mut at = RECT {
                    left: glyph_box.right,
                    ..b.rect
                };
                let mut text = wide(words);
                let n = text.len() - 1;
                DrawTextW(
                    dc,
                    &mut text[..n],
                    &mut at,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(dc, old);
            }
        };
        // In high contrast the slideshow's button is the highlight as far as the slide has gone and the window's colour
        // after: its icon and words are the highlight's text over the one and the window's text over the other. In one
        // colour they had 1.4 to 1.9 to 1 against what was behind them (Armin).
        let split = (!look.ours && b.on && b.label.is_some())
            .then(|| glide_part(s))
            .flatten();
        match split {
            Some(part) => {
                use windows::Win32::Graphics::Gdi::{CreateRectRgnIndirect, SelectClipRgn};
                let done =
                    b.rect.left + ((b.rect.right - b.rect.left) as f32 * part).round() as i32;
                for (clip, ink) in [
                    (
                        RECT {
                            left: done,
                            ..b.rect
                        },
                        look.text,
                    ),
                    (
                        RECT {
                            right: done,
                            ..b.rect
                        },
                        look.on_ink,
                    ),
                ] {
                    let region = CreateRectRgnIndirect(&clip);
                    let _ = SelectClipRgn(dc, Some(region));
                    face(ink);
                    let _ = SelectClipRgn(dc, None);
                    let _ = DeleteObject(HGDIOBJ(region.0));
                }
            }
            None => face(ink),
        }
    }
    if let Some((words, mut at)) = s.counter.clone() {
        let old = SelectObject(dc, HGDIOBJ(s.words as *mut _));
        SetTextColor(dc, rgb(if look.ours { look.quiet } else { look.text }));
        let mut text = wide(&words);
        let n = text.len() - 1;
        DrawTextW(
            dc,
            &mut text[..n],
            &mut at,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, old);
    }
}

/// How far the slide on screen is now: where the core last said it was, moved on by the time since then.
fn glide_part(s: &Shared) -> Option<f32> {
    let (part, left, at) = s.glide?;
    let part = match left {
        Some(left) if left > 0.0 => {
            part + (1.0 - part) * (at.elapsed().as_secs_f32() / left).min(1.0)
        }
        _ => part,
    };
    Some(part.clamp(0.0, 1.0))
}

/// Whether the icons at `scale` are drawn with more contrast ([`contrast_mask`]): when their size isn't a multiple of the
/// 16 pixels Windows' icon fonts are drawn for, as at 125%, 150% and 175%. At 100% and 200% they're crisp as they are.
fn icons_need_contrast(scale: f64) -> bool {
    (ICON * scale).round() as i32 % 16 != 0
}

/// [`contrast_mask`]'s curve, 1 - (1 - a)^n: the one JD chose for dark ink on light, and a milder one for light ink on dark,
/// which Windows already smooths with more weight. With 2.2 for both the dark theme's icons came out bolder than the
/// light theme's; with 1.5 they carry about the same weight (compared at 125, 150 and 175%).
const DARK_INK_CURVE: f64 = 2.2;
const LIGHT_INK_CURVE: f64 = 1.5;

/// What a [`contrast_mask`] was made for: the font, the glyph, mirrored or not, the box's width and height, and light ink.
type MaskKey = (isize, char, bool, i32, i32, bool);

thread_local! {
    /// [`contrast_mask`]'s masks. Emptied with the fonts ([`fonts`]).
    static MASKS: RefCell<HashMap<MaskKey, Rc<Vec<u8>>>> = RefCell::default();
}

/// How much of each pixel of a `w` by `h` box the glyph covers, centred as [`glyph`] draws it, with more contrast. At 125%
/// Windows' icon fonts have lines 1.25 pixels wide, which grey smoothing can't put on a pixel: half of them came out 50%
/// grey (JD, Windows 10 at 125%: the trash's middle line black and the two beside it grey). Drawn with the font's own
/// smoothing, then each pixel's part darkened along a curve, as DirectWrite's enhanced contrast does: the lines stay
/// thin and even, only darker (JD chose it over no smoothing, ClearType made grey and a darker ClearType). `light` ink is
/// drawn white on black for it, dark ink black on white: Windows smooths light text on dark with more weight, and a mask
/// made black on white left the dark theme's icons thinner than before.
unsafe fn contrast_mask(
    font: isize,
    c: char,
    mirror: bool,
    w: i32,
    h: i32,
    light: bool,
) -> Option<Rc<Vec<u8>>> {
    use windows::Win32::Graphics::Gdi::{
        CreateDIBSection, GdiFlush, PatBlt, BITMAPINFO, BITMAPINFOHEADER, BLACKNESS,
        DIB_RGB_COLORS, WHITENESS,
    };
    let key = (font, c, mirror, w, h, light);
    if let Some(mask) = MASKS.with(|m| m.borrow().get(&key).cloned()) {
        return Some(mask);
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // from the top down
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = CreateCompatibleDC(None);
    let mut bits = std::ptr::null_mut();
    let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
        let _ = DeleteDC(dc);
        return None;
    };
    let old = SelectObject(dc, HGDIOBJ(bitmap.0));
    let _ = PatBlt(dc, 0, 0, w, h, if light { BLACKNESS } else { WHITENESS });
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, rgb(if light { 0xFFFFFF } else { 0x000000 }));
    glyph_text(
        dc,
        font,
        RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        },
        c,
        mirror,
    );
    let _ = GdiFlush();
    let pixels = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
    let curve = if light {
        LIGHT_INK_CURVE
    } else {
        DARK_INK_CURVE
    };
    let mask: Vec<u8> = pixels
        .iter()
        .map(|&p| {
            let white =
                f64::from(((p >> 16) & 0xFF) + ((p >> 8) & 0xFF) + (p & 0xFF)) / (3.0 * 255.0);
            let part = if light { white } else { 1.0 - white };
            ((1.0 - (1.0 - part).powf(curve)) * 255.0).round() as u8
        })
        .collect();
    SelectObject(dc, old);
    let _ = DeleteObject(HGDIOBJ(bitmap.0));
    let _ = DeleteDC(dc);
    let mask = Rc::new(mask);
    MASKS.with(|m| m.borrow_mut().insert(key, mask.clone()));
    Some(mask)
}

/// One glyph of the icon font in the middle of `r` in `ink`, mirrored left to right for the other way round, with more
/// contrast when `sharpen` ([`icons_need_contrast`]). Otherwise in the DC's text colour, which the caller set to `ink`.
unsafe fn glyph(dc: HDC, font: isize, r: RECT, c: char, mirror: bool, ink: u32, sharpen: bool) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if sharpen && w > 0 && h > 0 {
        let [r8, g8, b8] = [(ink >> 16) & 0xFF, (ink >> 8) & 0xFF, ink & 0xFF];
        let light = r8 * 299 + g8 * 587 + b8 * 114 > 128 * 1000;
        if let Some(mask) = contrast_mask(font, c, mirror, w, h, light) {
            crate::browse_native::blend_area(dc, r.left, r.top, w, h, ink, &mask);
            return;
        }
    }
    glyph_text(dc, font, r, c, mirror);
}

/// The glyph drawn as text, in the DC's text colour.
unsafe fn glyph_text(dc: HDC, font: isize, r: RECT, c: char, mirror: bool) {
    let old = SelectObject(dc, HGDIOBJ(font as *mut _));
    let mut text = [0u16; 2];
    let text = c.encode_utf16(&mut text);
    let mut at = r;
    if mirror {
        let mode = SetGraphicsMode(dc, GM_ADVANCED);
        let flip = XFORM {
            eM11: -1.0,
            eM22: 1.0,
            eDx: (r.left + r.right) as f32,
            ..Default::default()
        };
        let _ = SetWorldTransform(dc, &flip);
        DrawTextW(
            dc,
            text,
            &mut at,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        let _ = SetWorldTransform(
            dc,
            &XFORM {
                eM11: 1.0,
                eM22: 1.0,
                ..Default::default()
            },
        );
        SetGraphicsMode(dc, windows::Win32::Graphics::Gdi::GRAPHICS_MODE(mode));
    } else {
        DrawTextW(
            dc,
            text,
            &mut at,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
    SelectObject(dc, old);
}

/// Windows' accent in the shade its own apps use for a glyph on this theme: a lighter one on dark, a darker one on light, so
/// that any accent stays readable. Blaze's own accent if Windows doesn't say.
fn detail_colour(_dark: bool) -> u32 {
    // The dark shade on both themes (JD: the light one on white outlines didn't look good).
    crate::accent::system_accent_shade(false)
        .map(|[r, g, b]| (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b))
        .unwrap_or_else(accent)
}

fn accent() -> u32 {
    let c = blaze_ui::accent();
    (u32::from(c.r()) << 16) | (u32::from(c.g()) << 8) | u32::from(c.b())
}

/// `a` mixed toward `b` by `t`.
fn shade(a: u32, b: u32, t: f32) -> u32 {
    let ch = |c: u32, s: u32| ((c >> s) & 0xFF) as f32;
    let mix = |s: u32| ((ch(a, s) + (ch(b, s) - ch(a, s)) * t).round() as u32) << s;
    mix(16) | mix(8) | mix(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn state() -> ToolbarState {
        ToolbarState {
            dark: true,
            alpha: 255,
            counter: Some((12, 1340)),
            has_motion: false,
            playing: false,
            slideshow: true,
            slideshow_interval: Duration::from_millis(2500),
            slide: None,
            info_basic: false,
            info_full: true,
            tree_visible: false,
            browse: Some(true),
            can_delete: true,
            can_rotate: true,
        }
    }

    /// A text can't be rotated, and its buttons say so.
    #[test]
    fn rotate_is_dimmed_for_a_text() {
        let keymap = Keymap::defaults();
        let dimmed = |can_rotate| {
            let now = ToolbarState {
                can_rotate,
                ..state()
            };
            let (buttons, ..) = lay_out(&now, &keymap, 1400, 1.0);
            let rotate = [Action::RotateCcw, Action::RotateCw].map(Does::Click);
            let dimmed = buttons
                .iter()
                .filter(|b| rotate.contains(&b.does) && !b.enabled);
            dimmed.count()
        };
        assert_eq!((dimmed(true), dimmed(false)), (0, 2));
    }

    /// In a high-contrast theme every colour is the theme's: the highlight for a button that's on and under the pointer,
    /// and nothing of ours, neither the accent nor the two-tone parts (Rowan). Otherwise the command bar's, with the accent.
    #[test]
    fn high_contrast_takes_the_themes_colours() {
        let c = Contrast {
            window: 0x000000,
            text: 0xFFFFFF,
            highlight: 0x1AEBFF,
            highlight_text: 0x000000,
            gray: 0x3FF23F,
        };
        let hc = look(true, Some(c), 0xFF7A1A);
        assert!(!hc.ours);
        assert_eq!((hc.back, hc.text, hc.off), (c.window, c.text, c.gray));
        assert_eq!((hc.on, hc.on_ink), (c.highlight, c.highlight_text));
        assert_eq!((hc.hover, hc.hover_ink), (c.highlight, c.highlight_text));
        let used = [
            hc.back,
            hc.hover,
            hc.pressed,
            hc.text,
            hc.quiet,
            hc.off,
            hc.line,
            hc.hover_ink,
            hc.on,
            hc.on_ink,
        ];
        assert!(!used.contains(&0xFF7A1A), "the accent is nowhere");
        let plain = look(false, None, 0xFF7A1A);
        assert!(plain.ours);
        assert_eq!((plain.on, plain.back), (0xFF7A1A, LIGHT.back));
    }

    /// A window procedure called while the strip is being changed answers emptily and never panics (Armin: a screen
    /// reader's in-context hook asked a stand-in for its words while `show` held the strip, and Blaze ended with
    /// "RefCell already mutably borrowed"). Once the strip is free again, the same questions get the button's answers.
    #[test]
    fn a_window_procedure_called_mid_change_never_panics() {
        const WM_GETTEXT: u32 = 0x000D;
        const WM_GETTEXTLENGTH: u32 = 0x000E;
        const BM_GETCHECK: u32 = 0x00F0;
        const BM_CLICK: u32 = 0x00F5;
        let keymap = Keymap::defaults();
        let (buttons, _, _) = lay_out(&state(), &keymap, 1400, 1.0);
        let info = buttons
            .iter()
            .position(|b| b.does == Does::Click(Action::FullExif))
            .unwrap();
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.buttons = buttons;
            s.actions.clear();
        });
        let none = HWND(std::ptr::null_mut());
        let ask = |msg: u32, wp: usize, lp: isize| unsafe {
            proxy_proc(none, msg, WPARAM(wp), LPARAM(lp), 0, info).0
        };
        let mut buf = [0xFFFFu16; 64];
        let busy = SHARED.with(|s| {
            let _held = s.borrow_mut();
            (
                ask(WM_GETTEXT, buf.len(), buf.as_mut_ptr() as isize),
                ask(WM_GETTEXTLENGTH, 0, 0),
                ask(BM_GETCHECK, 0, 0),
                ask(BM_CLICK, 0, 0),
            )
        });
        assert_eq!(
            busy,
            (0, 0, 0, 0),
            "empty answers while the strip is borrowed"
        );
        assert_eq!(buf[0], 0);
        assert!(
            SHARED.with(|s| s.borrow().actions.is_empty()),
            "nothing done mid-change"
        );
        // Free again: the button's own answers.
        let n = ask(WM_GETTEXT, buf.len(), buf.as_mut_ptr() as isize) as usize;
        assert!(String::from_utf16_lossy(&buf[..n]).starts_with("Info panel"));
        assert_eq!(
            ask(BM_GETCHECK, 0, 0),
            1,
            "the info panel is on in the sample"
        );
    }

    /// In high contrast, a slideshow's button half gone by: its icon, over the highlight, is drawn in the highlight's text,
    /// and its words, over the window's colour, in the window's text (Armin: in one colour they had 1.4 to 1.9 to 1).
    #[test]
    fn a_slideshow_in_high_contrast_keeps_its_icon_readable() {
        use windows::Win32::Graphics::Gdi::{
            CreateDIBSection, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
        };
        let c = Contrast {
            window: 0x000000,
            text: 0xFFFFFF,
            highlight: 0x1AEBFF,
            highlight_text: 0x000000,
            gray: 0x3FF23F,
        };
        let keymap = Keymap::defaults();
        let (w, h) = (1400, 44);
        let (buttons, lines, counter) = lay_out(&state(), &keymap, w, 1.0);
        let show = buttons.iter().find(|b| b.label.is_some()).unwrap().rect;
        let mut s = Shared {
            buttons,
            lines,
            counter,
            scale: 1.0,
            dark: true,
            glide: Some((0.5, None, std::time::Instant::now())),
            ..Default::default()
        };
        fonts(&mut s, 1.0);
        let pixels = unsafe {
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
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bitmap =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(dc, HGDIOBJ(bitmap.0));
            draw_with(
                dc,
                RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                },
                &s,
                look(true, Some(c), 0xFF7A1A),
            );
            let pixels = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize).to_vec();
            SelectObject(dc, old);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(dc);
            pixels
        };
        let at = |x: i32, y: i32| pixels[(y * w + x) as usize] & 0xFFFFFF;
        let light = |p: u32| ((p >> 16) & 0xFF) + ((p >> 8) & 0xFF) + (p & 0xFF) > 600;
        let done = show.left + (show.right - show.left) / 2;
        // The icon sits in the filled half: nothing light on the highlight, and some dark ink.
        let icon: Vec<u32> = (show.left + 8..done - 2)
            .flat_map(|x| (show.top + 4..show.bottom - 4).map(move |y| (x, y)))
            .map(|(x, y)| at(x, y))
            .collect();
        assert!(!icon.contains(&0xFFFFFF), "white ink on the highlight");
        assert!(
            icon.contains(&0x000000),
            "the icon is drawn dark on the highlight"
        );
        // The words sit in the rest, on the window's colour: light ink there.
        let words: Vec<u32> = (done + 2..show.right - 2)
            .flat_map(|x| (show.top + 4..show.bottom - 4).map(move |y| (x, y)))
            .map(|(x, y)| at(x, y))
            .collect();
        assert!(
            words.iter().any(|&p| light(p)),
            "the words are drawn light on the window's colour"
        );
    }

    /// Behind a question the viewer is switched off: a screen reader's press on a stand-in does nothing, and once the
    /// question has gone it does what it did.
    #[test]
    fn a_stand_in_does_nothing_while_the_viewer_waits() {
        use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
        const BM_CLICK: u32 = 0x00F5;
        let keymap = Keymap::defaults();
        let (buttons, _, _) = lay_out(&state(), &keymap, 1400, 1.0);
        let trash = buttons
            .iter()
            .position(|b| b.does == Does::Click(Action::Delete))
            .unwrap();
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.buttons = buttons;
            s.actions.clear();
        });
        // SAFETY: two windows of the test's own, destroyed at the end.
        unsafe {
            let viewer = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("viewer"),
                WINDOW_STYLE(0),
                0,
                0,
                100,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let stand_in = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                PCWSTR::null(),
                WS_CHILD,
                0,
                0,
                10,
                10,
                Some(viewer),
                None,
                None,
                None,
            )
            .unwrap();
            let press = || proxy_proc(stand_in, BM_CLICK, WPARAM(0), LPARAM(0), 0, trash);
            let _ = EnableWindow(viewer, false);
            press();
            assert!(
                SHARED.with(|s| s.borrow().actions.is_empty()),
                "nothing deleted behind the question"
            );
            let _ = EnableWindow(viewer, true);
            press();
            assert!(SHARED.with(|s| matches!(
                &s.borrow().actions[..],
                [PanelAction::ToolbarAction(Action::Delete)]
            )));
            let _ = DestroyWindow(stand_in);
            let _ = DestroyWindow(viewer);
        }
    }

    /// Narrator's press: a held button goes once, the others as their click; the panels and Play are on or off.
    #[test]
    fn a_press_without_the_mouse_does_what_a_click_does() {
        let mut actions = Vec::new();
        used(Does::Hold(Action::Next), &mut actions);
        used(Does::Click(Action::Delete), &mut actions);
        used(Does::Browse, &mut actions);
        assert!(matches!(
            &actions[..],
            [
                PanelAction::ToolbarNavPress(Action::Next),
                PanelAction::ToolbarNavRelease,
                PanelAction::ToolbarAction(Action::Delete),
                PanelAction::ToggleBrowse
            ]
        ));
        let keymap = Keymap::defaults();
        let (buttons, _, _) = lay_out(&state(), &keymap, 1400, 1.0);
        let on_off: Vec<bool> = buttons.iter().map(toggles).collect();
        assert_eq!(
            on_off.iter().filter(|t| **t).count(),
            6,
            "Browse, Play, Slideshow and the three panels"
        );
    }

    /// The same buttons as the egui strip, side by side without touching, the counter before Full Screen at the right, and
    /// in a narrow window the same groups go first: the folder buttons, then rotate, then random.
    #[test]
    fn the_buttons_lie_side_by_side_as_the_egui_strips_do() {
        let keymap = Keymap::defaults();
        for scale in [1.0, 1.5, 2.0] {
            let (buttons, lines, counter) =
                lay_out(&state(), &keymap, (1400.0 * scale) as i32, scale);
            assert_eq!(
                buttons.len(),
                16,
                "Browse, 2 nav, 2 random, 2 folder, 2 playback, 2 rotate, delete, 3 panels, full screen"
            );
            for pair in buttons.windows(2).take(buttons.len() - 2) {
                assert!(
                    pair[0].rect.right <= pair[1].rect.left,
                    "{scale}: {:?}",
                    pair.iter().map(|b| b.rect).collect::<Vec<_>>()
                );
            }
            assert_eq!(lines.len(), 7, "a line between each two of the 8 groups");
            let full = buttons.last().unwrap();
            assert_eq!(full.does, Does::Click(Action::Fullscreen));
            let (words, at) = counter.unwrap();
            assert_eq!(words, "12 / 1,340");
            assert!(at.right <= full.rect.left);
            assert!(
                buttons[buttons.len() - 2].rect.right <= at.left,
                "the counter clears the last group"
            );
            assert!(buttons
                .iter()
                .any(|b| b.label.as_ref().is_some_and(|(l, _)| l == "2.5s")));
            assert!(
                buttons
                    .iter()
                    .any(|b| b.tip.starts_with("Previous") && b.tip.contains('\u{b7}')),
                "says what holding does"
            );
        }
    }

    /// In any width, no button lies on another or outside the window, and the counter lies on none (Armin: at 367 points
    /// Full Screen lay on half of Delete). As the window narrows, the folder buttons go first, then rotate, then random,
    /// then the counter; Full Screen and Delete stay as long as there's any room.
    #[test]
    fn no_button_lies_on_another_in_any_width() {
        let keymap = Keymap::defaults();
        let has = |b: &[Button], a| {
            b.iter()
                .any(|b| b.does == Does::Click(a) || b.does == Does::Hold(a))
        };
        for scale in [1.0, 1.5, 2.0] {
            let mut gone = Vec::new();
            for points in (200..=1600).rev().step_by(7) {
                let width = (f64::from(points) * scale) as i32;
                let (buttons, _, counter) = lay_out(&state(), &keymap, width, scale);
                for (i, a) in buttons.iter().enumerate() {
                    assert!(
                        a.rect.left >= 0 && a.rect.right <= width,
                        "{points} pt at {scale}: {:?} outside",
                        a.does
                    );
                    for c in &buttons[i + 1..] {
                        let apart = a.rect.right <= c.rect.left || c.rect.right <= a.rect.left;
                        assert!(
                            apart,
                            "{points} pt at {scale}: {:?} on {:?}",
                            a.does, c.does
                        );
                    }
                    if let Some((_, r)) = &counter {
                        assert!(
                            a.rect.right <= r.left || r.right <= a.rect.left,
                            "{points} pt: counter on {:?}",
                            a.does
                        );
                    }
                }
                assert!(has(&buttons, Action::Fullscreen), "{points} pt");
                for (what, there) in [
                    ("folder", has(&buttons, Action::PrevFolder)),
                    ("rotate", has(&buttons, Action::RotateCw)),
                    ("random", has(&buttons, Action::Random)),
                    ("counter", counter.is_some()),
                ] {
                    if !there && !gone.contains(&what) {
                        gone.push(what);
                    }
                }
            }
            assert_eq!(
                gone,
                ["folder", "rotate", "random", "counter"],
                "at {scale}"
            );
        }
        // Wide enough for all of it at 100 %.
        let (all, _, counter) = lay_out(&state(), &keymap, 1400, 1.0);
        assert_eq!(all.len(), 16);
        assert!(counter.is_some());
        // At Armin's 367 points the rightmost buttons give way, and none lies on another.
        let few = lay_out(&state(), &keymap, 367, 1.0).0;
        assert!(
            has(&few, Action::Next) && has(&few, Action::Prev) && has(&few, Action::Fullscreen)
        );
    }

    /// `w` by `h` white pixels with `paint` drawn on them, as 0xRRGGBB.
    fn rendered(w: i32, h: i32, paint: impl FnOnce(HDC)) -> Vec<u32> {
        use windows::Win32::Graphics::Gdi::{
            CreateDIBSection, GdiFlush, PatBlt, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
            WHITENESS,
        };
        // SAFETY: a bitmap and DC of our own, freed before returning.
        unsafe {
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
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bitmap =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(dc, HGDIOBJ(bitmap.0));
            let _ = PatBlt(dc, 0, 0, w, h, WHITENESS);
            paint(dc);
            let _ = GdiFlush();
            let pixels = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize)
                .iter()
                .map(|p| p & 0xFF_FFFF)
                .collect();
            SelectObject(dc, old);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(dc);
            pixels
        }
    }

    /// At 125% Windows 10's icon font has lines 1.25 pixels wide, and grey smoothing left some of them 50% grey (JD: the
    /// trash's outer lines). With the contrast curve every line of Pause's two has a dark middle, and no pixel is lighter
    /// than before. At 100% and 200%, where the font is crisp, the icons are drawn as they were.
    #[test]
    fn icons_at_125_percent_have_dark_lines() {
        assert!(!icons_need_contrast(1.0) && !icons_need_contrast(2.0));
        assert!(icons_need_contrast(1.25) && icons_need_contrast(1.5) && icons_need_contrast(1.75));
        MASKS.with(|m| m.borrow_mut().clear());
        // SAFETY: a font of our own, deleted at the end.
        let font = unsafe {
            CreateFontW(
                -20,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                ANTIALIASED_QUALITY,
                0,
                w!("Segoe MDL2 Assets"),
            )
            .0 as isize
        };
        let (w, h) = (40, 40);
        let r = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let draw = |sharpen: bool| {
            rendered(w, h, |dc| unsafe {
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, rgb(0x000000));
                glyph(dc, font, r, '\u{E769}', false, 0x000000, sharpen);
            })
        };
        let (plain, sharp) = (draw(false), draw(true));
        let lightness = |p: u32| ((p >> 16) & 0xFF).max((p >> 8) & 0xFF).max(p & 0xFF);
        assert!(
            plain
                .iter()
                .zip(&sharp)
                .all(|(&a, &b)| lightness(b) <= lightness(a)),
            "lighter somewhere"
        );
        // Each column's darkest pixel; the lines are the runs of columns with ink, and each run's darkest is its middle.
        let cores = |px: &[u32]| {
            let column: Vec<u32> = (0..w)
                .map(|x| {
                    (0..h)
                        .map(|y| lightness(px[(y * w + x) as usize]))
                        .min()
                        .unwrap()
                })
                .collect();
            let mut cores = Vec::new();
            let mut run: Option<u32> = None;
            for &c in column.iter().chain([255].iter()) {
                match (c < 200, run) {
                    (true, r) => run = Some(r.map_or(c, |r| r.min(c))),
                    (false, Some(r)) => {
                        cores.push(r);
                        run = None;
                    }
                    (false, None) => {}
                }
            }
            cores
        };
        let (before, after) = (cores(&plain), cores(&sharp));
        println!("Pause's line middles at 20 px: {before:?} before, {after:?} with the curve");
        assert_eq!(after.len(), 2, "Pause has two lines: {after:?}");
        assert!(
            after.iter().all(|&c| c <= 80),
            "a line still grey: {after:?} (before {before:?})"
        );
        // SAFETY: our font.
        unsafe {
            let _ = DeleteObject(HGDIOBJ(font as *mut _));
        }
    }
}
