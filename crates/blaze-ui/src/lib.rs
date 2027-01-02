//! `blaze_ui` — the **design-system** crate for Blaze Viewer's egui chrome.
//!
//! The web-world instinct, applied to egui: one place for **tokens** (a 4px spacing
//! scale, corner radii, a uniform 32px control height, a light/dark palette, the
//! system font) and a handful of composable **components** (section labels, a
//! settings *card*, a card *row*, a toggle switch, primary/secondary buttons) so
//! every dialog reads as one family instead of each form inventing its own spacing.
//!
//! The visual target is the **Windows 11 settings-card** look (think the new Notepad
//! settings page): rounded cards holding `title + dim subtitle` on the left and a
//! right-aligned control, grouped under section labels, tracking the OS light/dark
//! theme. We can't use the actual WinUI `SettingsCard` control from Rust, but the
//! look is a layout pattern, not native magic — so we reproduce it here.
//!
//! This crate has no app dependencies (just `egui`) so it stays a reusable, testable
//! unit and powers the standalone gallery (`cargo run -p blaze-ui --example gallery`).
//! It runs only while a dialog is open — **off the photo hot path** — so the per-frame
//! [`apply_style`] (cheap) and the one-time [`install_fonts`] (a font-file read) cost
//! nothing the viewer cares about.

use egui::{Color32, FontFamily, FontId, Margin, Rounding, Stroke, TextStyle};

pub mod access;
pub mod breadcrumb;
pub mod icon;
pub mod mark;

// ── Accent color (brand-first, with an OS/custom override) ───────────────────
/// The Blaze Viewer brand accent — the logo orange. The default, and the always-safe fallback
/// when no override is set or a chosen accent would be illegible.
pub const BRAND_ACCENT: Color32 = Color32::from_rgb(0xff, 0x49, 0x15);

/// Packed `0x00RR_GGBB` accent override; [`NO_OVERRIDE`] means "use the brand". Process-wide
/// (the accent is one brand-wide value), set by the shell after resolving the chosen source +
/// theme. Every [`Palette::new`] reads it, so all chrome — the overlay panels and the dialogs —
/// tracks it live with no threading.
static ACCENT_OVERRIDE: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(NO_OVERRIDE);
const NO_OVERRIDE: u32 = 0xFFFF_FFFF;

/// Set the process-wide accent. `None` restores the brand. Pass the **already-guarded** color
/// (see [`legible_accent_or_brand`]); this only stores it. Cheap + lock-free — safe to call on a
/// settings/theme change.
pub fn set_accent(color: Option<Color32>) {
    let packed = match color {
        Some(c) => ((c.r() as u32) << 16) | ((c.g() as u32) << 8) | c.b() as u32,
        None => NO_OVERRIDE,
    };
    ACCENT_OVERRIDE.store(packed, std::sync::atomic::Ordering::Relaxed);
}

/// The effective accent: the stored override, else [`BRAND_ACCENT`].
pub fn accent() -> Color32 {
    let v = ACCENT_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed);
    if v == NO_OVERRIDE {
        BRAND_ACCENT
    } else {
        Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
}

/// sRGB channel (0–255) → linear (0–1), for relative-luminance math.
fn srgb_to_linear(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance (0–1) of an sRGB color.
fn relative_luminance(c: Color32) -> f32 {
    0.2126 * srgb_to_linear(c.r()) + 0.7152 * srgb_to_linear(c.g()) + 0.0722 * srgb_to_linear(c.b())
}

/// WCAG contrast ratio between two colors (1.0 = identical … 21.0 = black-on-white).
fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// The legible text/knob color to paint **on** an accent-filled surface: white unless the
/// accent is light enough that white would wash out, then near-black. Tuned so the brand orange
/// (and typical saturated accents) keep white text, and only genuinely pale accents flip to dark.
pub fn text_on_accent(accent: Color32) -> Color32 {
    if relative_luminance(accent) > 0.6 {
        Color32::from_gray(0x1a)
    } else {
        Color32::WHITE
    }
}

/// The minimum accent-vs-page contrast [`ensure_legible`] guarantees. Low (an accent can read as
/// a subtle tint), but enough that a thin indicator — a tab underline, the slider fill, selection
/// — never fully disappears into the panel.
const MIN_ACCENT_CONTRAST: f32 = 1.5;

/// Return a chosen accent **honored** — its hue kept — but nudged only as far as needed to stay
/// visible on the given theme's page background. A color with enough contrast is returned
/// unchanged; a too-faint one is blended toward the readable end (lighter on a dark theme, darker
/// on a light one) just until it clears [`MIN_ACCENT_CONTRAST`]. This respects the user's pick
/// (never silently swaps it for the brand — that surprised the owner) while keeping the chrome
/// legible. The shell calls it before [`set_accent`], for the current OS theme.
pub fn ensure_legible(candidate: Color32, dark: bool) -> Color32 {
    let page = Palette::new(dark).page;
    if contrast_ratio(candidate, page) >= MIN_ACCENT_CONTRAST {
        return candidate;
    }
    // Blend toward the readable extreme for this theme; binary-search the smallest blend that
    // clears the floor, so we change the color as little as possible (converges — the extreme
    // itself has maximal contrast against the page).
    let target = if dark {
        Color32::WHITE
    } else {
        Color32::from_gray(0x14)
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..14 {
        let mid = 0.5 * (lo + hi);
        if contrast_ratio(lerp_color(candidate, target, mid), page) >= MIN_ACCENT_CONTRAST {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    lerp_color(candidate, target, hi)
}

// ── Spacing scale (4px grid, named like a type/space scale) ──────────────────
pub const SPACE_1: f32 = 4.0;
pub const SPACE_2: f32 = 8.0;
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
pub const SPACE_6: f32 = 24.0;

// ── Corner radii ─────────────────────────────────────────────────────────────
/// Controls (buttons, fields, combos) — the Fluent control radius.
pub const RADIUS_CONTROL: f32 = 4.0;
/// Cards / surfaces — the Fluent card radius.
pub const RADIUS_CARD: f32 = 8.0;

// ── Sizing ───────────────────────────────────────────────────────────────────
/// Uniform interactive control height (Fluent's default). Setting this once is the
/// single biggest fix for "every control is a different size".
pub const CONTROL_H: f32 = 32.0;
/// Left/right inset of a settings page's content column.
pub const PAGE_MARGIN: f32 = 28.0;
/// Standard dialog action-button width.
pub const BUTTON_W: f32 = 96.0;
/// The narrowest a Shortcuts editor [`key_field`] gets. With Segoe UI it is also the width: the
/// [`KEY_FIELD_FITS`] chords fit, so their column stays straight.
pub const KEY_FIELD_W: f32 = 104.0;
/// The longer default chords a [`key_field`] must hold without growing. Another platform's font
/// can be wider (DejaVu Sans on Linux), so the field is measured against these, not fixed.
pub const KEY_FIELD_FITS: [&str; 6] = [
    "Shift+Space",
    "Shift+Right",
    "Backspace",
    "Shift+Delete",
    "Ctrl+Shift+A",
    "Ctrl+Shift+C",
];
/// Gap between [`tab_bar`] labels, where there's room. Deliberately roomy (a full [`SPACE_6`]) so a pivot
/// reads as section navigation rather than a packed button group.
pub const TAB_GAP: f32 = SPACE_6;
/// The selected/hovered [`tab_bar`] underline thickness — a thin accent indicator, never
/// a filled pill, so it can't be mistaken for a [`primary_button`].
pub const TAB_INDICATOR_H: f32 = 2.0;
/// How far the [`tab_bar`] underline extends past each edge of its label, so the indicator
/// reads as a deliberate marker rather than a too-tight rule clipped to the glyphs.
pub const TAB_INDICATOR_OVERHANG: f32 = SPACE_1;
/// A [`tab_bar`] tab's icon size. The icon sits **above** its label and leads the cell, so
/// it is comfortably larger than the text rather than a peer of it.
const TAB_ICON_SIZE: f32 = 22.0;
/// A [`tab_bar`] label's text size — the quiet description tier, deliberately smaller than
/// the icon above it. Stacking is what lets seven tabs fit a 560px Settings window: a cell is
/// `max(icon, label)` wide instead of `icon + gap + label`, and the shorter label shrinks it
/// further. See [`tab_label`].
const TAB_LABEL_SIZE: f32 = 12.5;
/// Gap between a [`tab_bar`] icon and the label beneath it.
const TAB_ICON_GAP: f32 = 4.0;
/// Stable minimum width for a slider's value box. egui sizes the box to the formatted
/// number, so it jitters as the digit count changes (3.0 → 11.7 → 400); pinning a
/// minimum wide enough for the widest value keeps it a fixed width. See [`slider`].
pub const SLIDER_VALUE_W: f32 = 76.0;
/// Section-header text size — a clear tier above the 14.5px card title, in the semibold
/// face. See [`section_label`].
pub const SECTION_SIZE: f32 = 17.0;
/// The custom font family for semibold headers, registered by [`install_fonts`] (falls
/// back to the regular face if Segoe UI Semibold is absent, so it always resolves).
pub const SEMIBOLD: &str = "semibold";
/// Interior padding of a text field — balanced on all four sides so it reads like the
/// other 32px controls instead of a cramped single line.
pub const FIELD_MARGIN: egui::Margin = egui::Margin {
    left: 8.0,
    right: 8.0,
    top: 8.0,
    bottom: 8.0,
};

/// Below this content width a [`card_row`] **stacks** (title, description, then the
/// control on its own line) instead of placing the control on the right — the WinUI
/// `SettingsCard` adaptive-wrap idiom, so cards don't fall apart at narrow widths.
pub const CARD_WRAP_WIDTH: f32 = 430.0;
/// Width reserved for a card row's right-hand control in the wide (side-by-side) layout,
/// so a long description wraps in the header rather than colliding with the control.
const CONTROL_RESERVE: f32 = 290.0;
/// Minimum width the header block keeps in the wide layout before the row would stack.
const HEADER_MIN: f32 = 140.0;
/// **The standard gap** between sibling blocks: between rows inside a [`group_card`],
/// between cards on a page, and (via the dialog button bar) between buttons. One value so
/// spacing reads consistent everywhere — the card's fill + border do the grouping, so no
/// gap contrast or dividers are needed. The one knob to tune density.
pub const GAP: f32 = 14.0;

/// The larger gap **above a section heading** that follows a card — bigger than [`GAP`] so a
/// [`group_card`] heading reads as belonging to the card *below* it, not floating equidistant
/// between two cards. (The first heading on a page uses the page's top inset instead, and the
/// heading→card gap stays a tight [`SPACE_2`], so grouping reads clearly.)
pub const SECTION_GAP: f32 = 22.0;

/// The resolved color roles for one theme. Built from a single `dark` flag so the
/// whole palette stays internally consistent and tracks the OS setting.
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    /// Page / window background (the Mica-equivalent base).
    pub page: Color32,
    /// A settings card's fill (sits subtly above `page`).
    pub card: Color32,
    /// A card's hairline border.
    pub card_stroke: Color32,
    /// A resting control (button/combo/field) fill.
    pub control: Color32,
    /// A hovered/active control fill.
    pub control_hover: Color32,
    /// Primary body text.
    pub text: Color32,
    /// Secondary text (a card subtitle, a hint).
    pub text_secondary: Color32,
    /// The accent (primary buttons, selection, slider fill, a toggle's "on" track). Defaults to
    /// the Blaze Viewer brand orange (`#FF4915`), but follows the OS/custom override set via
    /// [`set_accent`] — one process-wide value, read fresh here each build.
    pub accent: Color32,
    /// The legible text/knob color to paint **on** an [`accent`](Palette::accent) fill — white
    /// for the brand and saturated accents, near-black for pale ones ([`text_on_accent`]).
    pub on_accent: Color32,
    /// The destructive action color (Delete fills, danger-tone icons) — a darker, redder
    /// sibling of [`accent`](Palette::accent), kept distinct so a destructive action never
    /// reads as the primary one.
    pub danger: Color32,
    /// A toggle switch's "off" track.
    pub toggle_off: Color32,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        // The live accent (brand default, or the OS/custom override) + its legible on-color.
        // Read once here so the whole palette is internally consistent.
        let acc = accent();
        let on_acc = text_on_accent(acc);
        if dark {
            Palette {
                dark,
                page: Color32::from_gray(0x20),
                card: Color32::from_gray(0x2b),
                card_stroke: Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                control: Color32::from_gray(0x35),
                control_hover: Color32::from_gray(0x3f),
                text: Color32::from_gray(0xe8),
                text_secondary: Color32::from_gray(0x9e),
                // The live accent (brand `#FF4915` by default) — identical across themes; the
                // OS/custom override, when set, is resolved once by the shell per theme.
                accent: acc,
                on_accent: on_acc,
                // The darker-red destructive sibling. Same deep red as light mode (white
                // text reads on it either way) — a lighter dark-mode red looked too close
                // to the orange accent.
                danger: Color32::from_rgb(0xc4, 0x24, 0x12),
                toggle_off: Color32::from_gray(0x5a),
            }
        } else {
            Palette {
                dark,
                page: Color32::from_gray(0xf3),
                card: Color32::from_gray(0xfb),
                card_stroke: Color32::from_rgba_unmultiplied(0, 0, 0, 18),
                control: Color32::from_gray(0xff),
                control_hover: Color32::from_gray(0xf0),
                text: Color32::from_gray(0x1a),
                text_secondary: Color32::from_gray(0x5e),
                // The live accent (brand orange, the logo color, by default).
                accent: acc,
                on_accent: on_acc,
                // A darker, redder version of the brand for destructive actions — deep
                // enough that white text clears WCAG AA.
                danger: Color32::from_rgb(0xc4, 0x24, 0x12),
                toggle_off: Color32::from_gray(0x8a),
            }
        }
    }
}

/// The app's type scale, mapped onto egui's named text styles.
fn text_styles() -> std::collections::BTreeMap<TextStyle, FontId> {
    [
        (
            TextStyle::Heading,
            FontId::new(26.0, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(14.5, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(14.5, FontFamily::Proportional),
        ),
        (
            TextStyle::Small,
            FontId::new(12.5, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(13.0, FontFamily::Monospace),
        ),
    ]
    .into()
}

/// Build the egui [`Visuals`](egui::Visuals) for a palette: card/page fills, control
/// fills, accent-driven selection + slider fill, and a single control corner radius.
fn visuals(p: &Palette) -> egui::Visuals {
    let mut v = if p.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = p.page;
    v.window_fill = p.page;
    v.window_rounding = Rounding::same(RADIUS_CARD);
    v.window_stroke = Stroke::new(1.0_f32, p.card_stroke);
    // Text-input / "extreme" backgrounds sit at control fill.
    v.extreme_bg_color = p.control;
    v.faint_bg_color = if p.dark {
        Color32::from_gray(0x28)
    } else {
        Color32::from_gray(0xee)
    };

    let radius = Rounding::same(RADIUS_CONTROL);
    // Resting label text.
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.card_stroke);
    // Resting interactive control (button/combo/field).
    v.widgets.inactive.bg_fill = p.control;
    v.widgets.inactive.weak_bg_fill = p.control;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.card_stroke);
    v.widgets.inactive.rounding = radius;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    // Hovered.
    v.widgets.hovered.bg_fill = p.control_hover;
    v.widgets.hovered.weak_bg_fill = p.control_hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent);
    v.widgets.hovered.rounding = radius;
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    // Active (pressed).
    v.widgets.active.bg_fill = p.control_hover;
    v.widgets.active.weak_bg_fill = p.control_hover;
    v.widgets.active.rounding = radius;
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text);
    // Open (e.g. an expanded combo).
    v.widgets.open.bg_fill = p.control;
    v.widgets.open.weak_bg_fill = p.control;
    v.widgets.open.rounding = radius;

    // Accent: text selection, the slider's trailing fill, links.
    v.selection.bg_fill = p.accent.linear_multiply(0.55);
    v.selection.stroke = Stroke::new(1.0_f32, p.text);
    v.slider_trailing_fill = true;
    v.hyperlink_color = p.accent;
    v
}

/// Build the full design-system [`Style`](egui::Style) for a theme: the type scale,
/// the spacing tokens, and the palette-driven visuals. Used to set the style on a
/// whole context ([`apply_style`]) or scope it to a single [`Ui`](egui::Ui)
/// ([`apply_to_ui`] — e.g. a light and a dark gallery column side by side).
pub fn style(dark: bool) -> egui::Style {
    let p = Palette::new(dark);
    let spacing = egui::style::Spacing {
        item_spacing: egui::vec2(SPACE_2, SPACE_2),
        // Vertical padding is deliberately **small**, and that is what makes [`CONTROL_H`]
        // real. egui sizes a button or combo to `text + 2 * button_padding`, then raises it
        // to at least `interact_size` — a *minimum*, never a cap. At the old SPACE_2 (8px)
        // the natural height was ~35 at the 14.5px body face, so the minimum never bound
        // and every control in the app quietly sat 3px past the token that documents
        // itself as "the single biggest fix for every control being a different size".
        // Nothing revealed it until a field stood beside a combo. Keep this low enough that
        // the natural height stays under CONTROL_H and the minimum does the sizing.
        button_padding: egui::vec2(SPACE_3, 5.0),
        interact_size: egui::vec2(40.0, CONTROL_H),
        indent: SPACE_6,
        // Track width; the value box is a separate, fixed-width box (see `slider`).
        slider_width: 200.0,
        combo_width: 160.0,
        // An Area's first frame (its sizing pass) lays its content out inside this, and every
        // later frame reuses the size it measured as the cap: so a popup can never grow past
        // it, whatever `ComboBox::height` says. egui's 400 pt suits its own 18 pt rows; ours
        // are CONTROL_H + a gap (40 pt), so ten rows and a separator (Export's Size list)
        // overflowed and Custom… hid behind a scroll bar (Windows, 2026-11-26). Areas are
        // still constrained to the screen, and each shrinks to its content after that frame.
        default_area_size: egui::vec2(600.0, 800.0),
        ..Default::default()
    };
    egui::Style {
        text_styles: text_styles(),
        spacing,
        visuals: visuals(&p),
        ..Default::default()
    }
}

/// Apply the design system to an entire [`Context`](egui::Context). Cheap (builds a
/// `Style`); call at the top of every dialog frame so the look is stable regardless of
/// egui's own light/dark resolution. Fonts are installed separately ([`install_fonts`]).
pub fn apply_style(ctx: &egui::Context, dark: bool) {
    ctx.set_style(style(dark));
}

/// Scope the design system to a single [`Ui`](egui::Ui) — so two differently-themed
/// regions (e.g. the gallery's light and dark columns) can render in one window.
pub fn apply_to_ui(ui: &mut egui::Ui, dark: bool) {
    *ui.style_mut() = style(dark);
}

/// Load the OS UI font (Segoe UI on Windows, SF Pro on macOS, DejaVu Sans on Linux) as the
/// proportional family, once, so the chrome reads as a native app rather than egui's default face.
/// Falls back to egui's bundled font silently if no file can be read. This is a read of
/// a system font file — never a photo, never a write — so it's outside the no-trace
/// view path. The lists carry both platforms' paths (the absent one is just skipped),
/// keeping this crate free of platform `cfg`s.
/// Vertical-centering correction for the loaded system UI fonts. egui positions a font's
/// glyphs from its ascent/descent metrics, and both Segoe UI and SF Pro report enough top
/// leading that text drifts a hair *low* inside any vertically-centered region — buttons,
/// toggles, fields (the same quirk the card padding used to fight by hand). A small
/// negative `y_offset_factor` lifts every glyph by this fraction of its font size, fixing
/// the centering at the source. It's proportional, so it holds across the whole type ramp,
/// and it doesn't change row height (so control auto-sizing is untouched). Tune by eye in
/// the gallery.
pub const TEXT_Y_NUDGE: f32 = -0.10;

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let tweak = egui::FontTweak {
        y_offset_factor: TEXT_Y_NUDGE,
        ..Default::default()
    };

    // Regular native UI face → front of the proportional family (preferred over egui's
    // bundled default; the default's fallbacks, e.g. emoji, stay behind it).
    //
    // Prefer the *static* "SF Pro Text" optical cut over the variable `SFNS.ttf`. epaint's
    // layout (ab_glyph) applies neither kerning pairs nor SF's size-dependent `trak`
    // tracking, and the variable face's default optical size is tuned for large/display
    // sizes — so at 14.5px its spacing reads loose and uneven. The "Text" cut is metrically
    // spaced for body sizes (≤19pt) *without* needing kerning, which is exactly what we get.
    // Pairs with the SF Pro Text semibold below for one consistent family. Falls back to the
    // always-present variable face, then Segoe, then egui's bundled font.
    if let Some(bytes) = read_first(&[
        "/Library/Fonts/SF-Pro-Text-Regular.otf", // macOS: static SF Pro Text (best small-size spacing)
        "/System/Library/Fonts/SFNS.ttf", // macOS fallback: SF Pro (variable; default = Regular)
        r"C:\Windows\Fonts\segoeui.ttf",  // Windows: Segoe UI
        // Linux: DejaVu Sans (the blaze-hud overlay font too) — good metrics + glyph coverage (arrows,
        // symbols); without a real face egui falls back to its bundled font, which drifts the layout
        // and shows tofu for glyphs it lacks. Liberation/Noto cover distros without DejaVu.
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", // Debian/Ubuntu
        "/usr/share/fonts/TTF/DejaVuSans.ttf",             // Arch/Fedora layout
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    ]) {
        fonts.font_data.insert(
            "system-ui".to_owned(),
            egui::FontData::from_owned(bytes).tweak(tweak),
        );
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "system-ui".to_owned());
    }

    // Last in line, for letters no other font has: Korean, Japanese, Chinese, Thai and more.
    for (i, face) in blaze_fonts::fallbacks().iter().enumerate() {
        let name = format!("fallback-{i}");
        let mut data = egui::FontData::from_static(face.data).tweak(tweak);
        data.index = face.index;
        fonts.font_data.insert(name.clone(), data);
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.clone());
        }
    }

    // Semibold face for headers (see `section_label`). Register the `SEMIBOLD` family
    // pointing at it, with the proportional stack behind as fallback — so if the file is
    // missing, headers still render (in the regular face) rather than failing to resolve.
    // macOS ships no static SF semibold, so unless Apple's SF Pro family is installed the
    // headers fall back to SF Pro Regular (one native typeface, just no extra weight).
    let proportional = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let semibold_stack = if let Some(bytes) = read_first(&[
        "/Library/Fonts/SF-Pro-Text-Semibold.otf", // macOS: real SF semibold if installed
        r"C:\Windows\Fonts\seguisb.ttf",           // Windows: Segoe UI Semibold
        "/System/Library/Fonts/SFNS.ttf",          // macOS fallback: SF Pro (Regular)
        // Linux: DejaVu Sans Bold stands in for the semibold weight (as blaze-hud does).
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", // Debian/Ubuntu
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",             // Arch/Fedora layout
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    ]) {
        fonts.font_data.insert(
            "system-ui-semibold".to_owned(),
            egui::FontData::from_owned(bytes).tweak(tweak),
        );
        let mut stack = vec!["system-ui-semibold".to_owned()];
        stack.extend(proportional);
        stack
    } else {
        proportional
    };
    fonts
        .families
        .insert(FontFamily::Name(SEMIBOLD.into()), semibold_stack);

    ctx.set_fonts(fonts);
}

// ── Text beside an icon (the vertical alignment that kept coming back) ──────────────────────
// Text and an icon on one row meet when the text's capitals and the icon's ink share a center
// line. Centering both *boxes* on the row doesn't do it, twice over. The galley box carries the
// font's leading and the `TEXT_Y_NUDGE` lift, so its capitals land 1.5 to 2.4 pt above the
// row's middle; and Font Awesome draws some glyphs off-center in their square (the folder sits
// half a point high). A proportional fudge can't fix either everywhere: pixel rounding moves the
// ink by a different amount at each size and scale. So the rule is measured, in two halves:
// [`paint_vtext`] centers the capitals on the row, measured from the loaded font, and returns
// the line they actually landed on after rounding; [`icon::paint_on_line`] centers an icon's
// ink on that line. The icon still snaps to whole pixels to stay crisp, so a pair can sit up to
// half a physical pixel apart. Renders on Windows at 100, 150 and 200% measured 0.0 to 0.6 px,
// the measuring's own noise included, where the box rules were up to 1.7 px apart. [`icon::paint_with_label`] does both for the
// usual icon-then-label pair.

/// How far below the top of a one-line galley in `font` the middle of its capital letters
/// sits, at the current scale. Measured from an "H" in the loaded font, to a fraction of a
/// pixel: egui pads each glyph's bitmap out to whole pixels (an "H" 8.4 px tall gets 9), so the
/// coverage of the bitmap's first and last rows says where the outline really starts and ends.
/// Worked out once per font and scale and cached in the context. Falls back to the middle of
/// the line for a font without an "H".
pub fn cap_center(ui: &egui::Ui, font: &FontId) -> f32 {
    let ppp = ui.ctx().pixels_per_point();
    let id = egui::Id::new(("blaze_ui::cap_center", font, ppp.to_bits()));
    if let Some(middle) = ui.data(|d| d.get_temp::<f32>(id)) {
        return middle;
    }
    let h = ui.fonts(|f| f.layout_no_wrap("H".to_owned(), font.clone(), Color32::PLACEHOLDER));
    let measured = h
        .rows
        .first()
        .and_then(|row| row.glyphs.first())
        .and_then(|glyph| {
            let uv = glyph.uv_rect;
            if uv.is_nothing() || uv.max[1] <= uv.min[1] {
                return None;
            }
            let atlas = ui.fonts(|f| f.image());
            let width = atlas.size[0];
            let coverage = |y: u16| {
                (uv.min[0]..uv.max[0])
                    .map(|x| atlas.pixels[y as usize * width + x as usize])
                    .fold(0.0f32, f32::max)
            };
            // The H's top and bottom are flat, so a row's coverage is the share of it inked.
            let top = 1.0 - coverage(uv.min[1]);
            let bottom = f32::from(uv.max[1] - uv.min[1]) - (1.0 - coverage(uv.max[1] - 1));
            Some(h.mesh_bounds.top() + (top + bottom) / 2.0 / ppp)
        });
    let middle = measured
        .filter(|m| m.is_finite())
        .unwrap_or(h.size().y / 2.0);
    ui.data_mut(|d| d.insert_temp(id, middle));
    middle
}

/// `v` on the physical pixel grid, as egui places text.
fn on_pixel(ui: &egui::Ui, v: f32) -> f32 {
    let ppp = ui.ctx().pixels_per_point();
    (v * ppp).round() / ppp
}

/// The line the capitals of `font` text land on when [`paint_vtext`] centers it on `cy`: the
/// line to center an icon beside it on ([`icon::paint_on_line`]).
pub fn text_line(ui: &egui::Ui, font: &FontId, cy: f32) -> f32 {
    let middle = cap_center(ui, font);
    on_pixel(ui, cy - middle) + middle
}

/// Paint the one-line galley `g` with its left edge at `x` and its capitals centered on `cy`,
/// in the galley's own color. Returns the line the capitals landed on, for the icon beside it.
pub fn paint_vtext(ui: &egui::Ui, x: f32, cy: f32, g: &std::sync::Arc<egui::Galley>) -> f32 {
    let middle = match g.job.sections.first() {
        Some(section) => cap_center(ui, &section.format.font_id),
        None => g.size().y / 2.0,
    };
    let top = on_pixel(ui, cy - middle);
    ui.painter()
        .galley(egui::pos2(x, top), g.clone(), Color32::PLACEHOLDER);
    top + middle
}

/// Read the first readable file from `paths` (a system font), if any.
fn read_first(paths: &[&str]) -> Option<Vec<u8>> {
    paths.iter().find_map(|p| std::fs::read(p).ok())
}

// ── Components ───────────────────────────────────────────────────────────────

/// The page title (H1) — the largest tier, in the semibold face.
pub fn page_title(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .font(FontId::new(30.0, FontFamily::Name(SEMIBOLD.into())))
            .color(p.text),
    );
}

/// A standalone section label above a group of cards. The grouped-settings pattern puts
/// the heading *inside* a [`group_card`] instead; this stays for catalog-style sections
/// (e.g. the gallery's component groups).
pub fn section_label(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add_space(SPACE_4);
    ui.label(
        egui::RichText::new(text)
            .font(FontId::new(SECTION_SIZE, FontFamily::Name(SEMIBOLD.into())))
            .color(p.text),
    );
    ui.add_space(SPACE_2);
}

/// A rounded settings **card** surface (the WinUI `SettingsCard` look): card fill, a
/// hairline border, the card radius, and comfortable interior padding. Holds one or
/// more [`card_row`]s.
pub fn card<R>(ui: &mut egui::Ui, p: &Palette, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    card_frame(p)
        // Symmetric padding: the line-box-too-low quirk that used to force an asymmetric
        // top/bottom split is now corrected at the source by `TEXT_Y_NUDGE` (see
        // `install_fonts`), so equal padding optically centers the title/description block.
        .inner_margin(Margin {
            left: SPACE_4,
            right: SPACE_4,
            top: SPACE_3,
            bottom: SPACE_3,
        })
        .show(ui, |ui| {
            // Fill the parent's width so every card is the same width, rather than
            // egui's default shrink-to-content (which makes each card a different size).
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A **grouped settings card**: an optional semibold `header` **above** the card, then a
/// `body` of [`card_row`]s that auto-space by [`GAP`]. The macOS/Windows grouped-settings
/// pattern (SwiftUI `Form` `Section("…")`) — related settings share one card under a section
/// heading placed over the card, so a page is a few cards instead of one-per-setting (far
/// less scrolling). The caller's inter-card [`GAP`] becomes the gap above each header, so a
/// header reads as belonging to the card *below* it, not the one above.
pub fn group_card(
    ui: &mut egui::Ui,
    p: &Palette,
    header: Option<&str>,
    body: impl FnOnce(&mut egui::Ui),
) {
    if let Some(h) = header {
        ui.label(
            egui::RichText::new(h)
                .font(FontId::new(SECTION_SIZE, FontFamily::Name(SEMIBOLD.into())))
                .color(p.text),
        );
        ui.add_space(SPACE_2);
    }
    card_frame(p)
        // Symmetric padding (like `card`) now the header lives outside the card — the first
        // row gets the same top breathing room as the last row's bottom.
        .inner_margin(Margin {
            left: SPACE_4,
            right: SPACE_4,
            top: SPACE_3,
            bottom: SPACE_3,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            // One standard GAP between every row — no dividers needed; the caller just lists
            // `card_row`s and they auto-space.
            ui.spacing_mut().item_spacing.y = GAP;
            body(ui);
        });
}

/// The shared card surface — fill + hairline border + radius. `card` and `group_card`
/// add their own inner margins on top.
fn card_frame(p: &Palette) -> egui::Frame {
    egui::Frame::none()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.card_stroke))
        .rounding(Rounding::same(RADIUS_CARD))
}

/// One row inside a [`card`]: an optional lead icon, a `title` with an optional dim
/// `desc` subtitle, and a `control`. **Responsive** (a "size class"): when the card is
/// wide enough the control sits on the right and a long description wraps in the header;
/// when narrower than [`CARD_WRAP_WIDTH`] the row stacks (title, description, then the
/// control on its own line) so nothing collides. Returns whatever the control closure
/// returns (e.g. a [`Response`](egui::Response)).
pub fn card_row<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Option<&egui::TextureHandle>,
    title: &str,
    desc: Option<&str>,
    control: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let mut out = None;
    // For screen readers (task #416): the row is a group named by its title, with its description, and its control is in
    // it, so that a slider, a list or a switch is heard with what it's for ("Start speed, group, slider, 5").
    let row = ui.id().with(("card_row", title));
    let ctx = ui.ctx().clone();
    ctx.accesskit_node_builder(row, |b| {
        b.set_role(egui::accesskit::Role::Group);
        b.set_name(title);
        if let Some(d) = desc {
            b.set_description(d);
        }
    });
    // Its number has the title in it. egui counts, and by its count alone the control in a row is the one in the same row of another page: see `access`.
    let control =
        |ui: &mut egui::Ui| ctx.with_accessibility_parent(row, || ui.push_id(title, control).inner);
    if ui.available_width() < CARD_WRAP_WIDTH {
        // Narrow: stack the control beneath the header, full width, left-aligned. The
        // header gets its own vertical so its tighter line spacing doesn't leak; the
        // outer vertical zeroes item spacing so a group's GAP doesn't widen the internals.
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.vertical(|ui| row_header(ui, p, icon, title, desc));
            ui.add_space(SPACE_2);
            out = Some(control(ui));
        });
    } else {
        // Wide: a width-capped header column (its description wraps within the cap) with
        // the control pinned right. Capping the header's width — rather than the earlier
        // `allocate_ui_with_layout(y=0)`, which centered a zero-height region in the
        // row's full available height and left a tall empty band — keeps the row only as
        // tall as its content while still leaving the control room not to collide.
        ui.horizontal(|ui| {
            ui.set_min_height(CONTROL_H);
            let header_w = (ui.available_width() - CONTROL_RESERVE).max(HEADER_MIN);
            ui.vertical(|ui| {
                ui.set_max_width(header_w);
                row_header(ui, p, icon, title, desc);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                out = Some(control(ui));
            });
        });
    }
    out.expect("card_row control closure always runs")
}

/// The left side of a card row: an optional lead icon beside the `title`, with an
/// optional dim `desc` beneath it (the description wraps to the available width). Sets
/// tight title↔description spacing on its own `Ui` (callers scope it in a vertical).
fn row_header(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Option<&egui::TextureHandle>,
    title: &str,
    desc: Option<&str>,
) {
    // Pull the description tight under the title so they read as one unit. Negative
    // because each label's line box already reserves descent + leading between them.
    ui.spacing_mut().item_spacing.y = -2.0;
    ui.horizontal(|ui| {
        if let Some(t) = icon {
            icon_sized(ui, t, 20.0);
            ui.add_space(SPACE_4);
        }
        ui.label(egui::RichText::new(title).color(p.text));
    });
    if let Some(d) = desc {
        ui.label(egui::RichText::new(d).size(12.5).color(p.text_secondary));
    }
}

/// A Windows/iOS-style **toggle switch** (egui has no built-in one). Animates the knob
/// and fills the track with the accent when on. Returns a click [`Response`](egui::Response).
pub fn toggle(ui: &mut egui::Ui, p: &Palette, on: &mut bool) -> egui::Response {
    let desired = egui::vec2(40.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    // For screen readers (task #416): a switch that's on or off. Its name is the row's, which holds it (`card_row`).
    let state = *on;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, state, ""));
    if ui.is_rect_visible(rect) {
        let how = ui.ctx().animate_bool(resp.id, *on);
        let radius = rect.height() * 0.5;
        let track = lerp_color(p.toggle_off, p.accent, how);
        let painter = ui.painter();
        painter.rect(rect, Rounding::same(radius), track, Stroke::NONE);
        let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how);
        painter.circle(
            egui::pos2(knob_x, rect.center().y),
            radius * 0.72,
            Color32::WHITE,
            Stroke::NONE,
        );
    }
    resp
}

/// A toggle plus its trailing "On"/"Off" text (the Notepad row look), as one
/// self-contained `[switch] On` unit — so it reads correctly whether a [`card_row`]
/// places it on the right (wide) or beneath the header (stacked).
pub fn toggle_with_label(ui: &mut egui::Ui, p: &Palette, on: &mut bool) -> egui::Response {
    ui.horizontal(|ui| {
        let resp = toggle(ui, p, on);
        ui.add_space(SPACE_2);
        let label = if *on { "On" } else { "Off" };
        ui.label(egui::RichText::new(label).color(p.text_secondary));
        resp
    })
    .inner
}

/// The accent-filled **primary** action button (e.g. Save). Lightens on hover, darkens
/// when pressed — see [`filled_button`].
pub fn primary_button(ui: &mut egui::Ui, p: &Palette, text: &str) -> egui::Response {
    filled_button(ui, p.accent, text)
}

/// A neutral **secondary** action button (e.g. Cancel) — inherits the themed control fill,
/// which already provides the hover/press states.
pub fn secondary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(text).min_size(egui::vec2(BUTTON_W, CONTROL_H)))
}

/// A **square icon-only button**, [`CONTROL_H`] on a side, for a control whose meaning a
/// glyph carries better than a word — clearing a field, removing a row.
///
/// Same fill and hover/press feedback as [`secondary_button`], so it reads as a peer sitting
/// beside one; it is only narrower. The icon is tinted with the button's own foreground so
/// it tracks the theme, and `tooltip` is required — an icon-only control that cannot be
/// hovered for its name is a guess, and a settings pane is exactly where a wrong guess
/// costs the user their configuration.
pub fn icon_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: crate::icon::Icon,
    tooltip: &str,
) -> egui::Response {
    let side = CONTROL_H;
    let resp = ui
        .add(egui::Button::new("").min_size(egui::vec2(side, side)))
        .on_hover_text(tooltip);
    if ui.is_rect_visible(resp.rect) {
        // A touch under the button so the glyph sits inside the fill rather than filling it.
        let glyph =
            egui::Rect::from_center_size(resp.rect.center(), egui::Vec2::splat(side * 0.44));
        let color = if resp.hovered() {
            p.text
        } else {
            p.text_secondary
        };
        crate::icon::paint_tinted(ui, glyph, icon, color);
    }
    resp
}

/// One **key field** of the Shortcuts editor: a [`secondary_button`] [`key_field_width`] wide
/// showing a bound chord, or, with `placeholder`, a dimmed "Set" / "Add" that reads as
/// "nothing here yet". Every field shares the width so the column lines up; a chord longer
/// than that grows its own field rather than being cut off.
pub fn key_field(ui: &mut egui::Ui, p: &Palette, text: &str, placeholder: bool) -> egui::Response {
    let text = if placeholder {
        egui::RichText::new(text).color(p.text_secondary)
    } else {
        egui::RichText::new(text)
    };
    let w = key_field_width(ui);
    ui.add(egui::Button::new(text).min_size(egui::vec2(w, CONTROL_H)))
}

/// How wide every [`key_field`] is in this font: wide enough for each of [`KEY_FIELD_FITS`]
/// with the button's padding, and never under [`KEY_FIELD_W`] (which Segoe UI never exceeds).
pub fn key_field_width(ui: &egui::Ui) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let pad = 2.0 * ui.spacing().button_padding.x;
    let widest = ui.fonts(|f| {
        KEY_FIELD_FITS
            .iter()
            .map(|t| {
                f.layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE)
                    .size()
                    .x
            })
            .fold(0.0, f32::max)
    });
    (widest + pad).ceil().max(KEY_FIELD_W)
}

/// A **destructive** action button (e.g. Delete) — the themed [`danger`](Palette::danger)
/// fill (a darker red than the brand accent) with white text.
pub fn danger_button(ui: &mut egui::Ui, p: &Palette, text: &str) -> egui::Response {
    filled_button(ui, p.danger, text)
}

/// A solid-`base`-filled, white-text button with proper **hover/press feedback**.
/// egui's `Button::fill()` would override the on-hover effect, so instead we set the fill
/// *per interaction state* (lighter on hover, darker pressed — matching how the neutral
/// buttons respond) via scoped widget visuals, then add a plain themed button.
fn filled_button(ui: &mut egui::Ui, base: Color32, text: &str) -> egui::Response {
    let hover = lerp_color(base, Color32::WHITE, 0.10);
    let active = lerp_color(base, Color32::BLACK, 0.12);
    // Legible text on this fill — white for the brand/danger and saturated accents, near-black
    // for a pale accent (so a light custom/OS accent doesn't wash the label out).
    let fg = text_on_accent(base);
    let ring = Stroke::new(1.5_f32, ui.visuals().selection.stroke.color);
    let button = ui.scope(|ui| {
        let v = ui.visuals_mut();
        v.widgets.inactive.weak_bg_fill = base;
        v.widgets.hovered.weak_bg_fill = hover;
        v.widgets.active.weak_bg_fill = active;
        // No border; the on-fill text color in every state (a filled button).
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
        ] {
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1.0_f32, fg);
        }
        ui.add(
            egui::Button::new(egui::RichText::new(text).color(fg))
                .min_size(egui::vec2(BUTTON_W, CONTROL_H)),
        )
    });
    let button = button.inner;
    // The neutral ones get a light border from egui. On a fill it takes a ring around it: the red Delete was only a little darker with the keyboard on it (2026-12-31).
    let by_key = goes_by_key(ui.ctx()); // asked in every frame, as the key comes in the one before this has the keyboard
    if by_key && button.has_focus() {
        ui.painter().rect_stroke(
            button.rect.expand(2.5),
            Rounding::same(RADIUS_CONTROL + 2.5),
            ring,
        );
    }
    button
}

/// Whether somebody has gone from control to control by key in this window. A question's default button has the keyboard from the start, and nobody has to be told that.
fn goes_by_key(ctx: &egui::Context) -> bool {
    use egui::Key;
    let id = egui::Id::new("blaze_ui_goes_by_key");
    let now = ctx.input(|i| {
        let keys = [
            Key::Tab,
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::ArrowUp,
            Key::ArrowDown,
        ];
        keys.into_iter().any(|key| i.key_pressed(key))
    });
    if now {
        ctx.data_mut(|d| d.insert_temp(id, true));
    }
    now || ctx.data(|d| d.get_temp(id)).unwrap_or(false)
}

/// A standard single-line **text field** at exactly [`CONTROL_H`], so it sits flush with a
/// button or combo beside it. Chain `.desired_width(..)`, `.password(true)`, etc.
///
/// The vertical padding is **derived from the measured row height** rather than taken from
/// [`FIELD_MARGIN`]'s 8px. A `TextEdit`'s height is `row_height + margin.y`, and at the 14.5px
/// body face that came to ~35px — three past the token it was documented as matching. Nothing
/// looked wrong until a field stood next to a combo (the Quick Sort slot rows) and the pair
/// were visibly misaligned. Deriving it keeps them equal if the body size ever changes.
pub fn text_field<'t>(ui: &egui::Ui, text: &'t mut String, hint: &str) -> egui::TextEdit<'t> {
    field_height(ui, egui::TextEdit::singleline(text)).hint_text(hint.to_owned())
}

/// Makes a field with one line exactly [`CONTROL_H`] tall, for one that isn't made by [`text_field`]. The margin leaves the text two points more than it needs and the field's least
/// height does the rest: a line of text is as tall as the screen's pixels let it be, and at 200 % the field came out a point taller than the button (Armin, 2026-12-31).
pub fn field_height<'t>(ui: &egui::Ui, edit: egui::TextEdit<'t>) -> egui::TextEdit<'t> {
    let row = ui.text_style_height(&TextStyle::Body);
    let pad = ((CONTROL_H - row) * 0.5 - 1.0).max(0.0);
    edit.margin(Margin {
        left: FIELD_MARGIN.left,
        right: FIELD_MARGIN.right,
        top: pad,
        bottom: pad,
    })
    .min_size(egui::vec2(0.0, CONTROL_H))
    .vertical_align(egui::Align::Center)
}

/// Compact percentage slider for a playback overlay. Keep the hit target
/// taller than the rail, with a hover readout instead of an inline number.
pub fn level_slider(ui: &mut egui::Ui, value: &mut u8, width: f32) -> egui::Response {
    let p = Palette::new(ui.visuals().dark_mode);
    ui.scope(|ui| {
        ui.spacing_mut().slider_width = width;
        ui.spacing_mut().interact_size.y = 20.;
        ui.visuals_mut().selection.bg_fill = p.accent;
        // egui paints the unfilled rail in the resting control fill, which on the dark movie
        // bar is nearly the bar itself. Use a toggle's "off" track instead, so the empty part
        // reads like the timeline beside it. The knob shares this fill while at rest.
        ui.visuals_mut().widgets.inactive.bg_fill = p.toggle_off;
        let response = ui.add(egui::Slider::new(value, 0..=100).show_value(false));
        response.on_hover_ui(|ui| {
            ui.label(format!("{value}%"));
        })
    })
    .inner
}

/// A slider with a **stable-width value box**: egui sizes the box to the formatted
/// number (so it jitters as the digit count changes); we pin its minimum to
/// [`SLIDER_VALUE_W`] — wide enough for the widest value — so it stays put. `suffix` is
/// appended to the value, e.g. `"/s"` or `" ms"`.
pub fn slider<Num: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    value: &mut Num,
    range: std::ops::RangeInclusive<Num>,
    suffix: &str,
) -> egui::Response {
    let accent = Palette::new(ui.visuals().dark_mode).accent;
    // Both overrides are scoped to this slider (a cloned style), so other controls keep
    // the normal interact size and the global translucent text-selection color.
    ui.scope(|ui| {
        // The value box's min width is `interact_size.x`; widen it so it doesn't jitter.
        ui.spacing_mut().interact_size.x = SLIDER_VALUE_W;
        // The slider's trailing (filled) portion uses `selection.bg_fill`. Pin it to the
        // *solid* theme accent so the fill is the right shade per theme — the global
        // selection stays translucent (good for text), which otherwise made the light-mode
        // fill read washed-out / like the dark-mode blue.
        ui.visuals_mut().selection.bg_fill = accent;
        ui.add(egui::Slider::new(value, range).suffix(suffix.to_owned()))
    })
    .inner
}

/// Like [`slider`] but with an explicit `step` (the value snaps to multiples of it)
/// and a fixed number of `decimals` in the value box — for settings that should land
/// on clean increments and read consistently, e.g. a 0.5s-step interval shown as
/// `"2.0s"`. The value box stays type-in editable (egui's slider behavior).
pub fn slider_stepped<Num: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    value: &mut Num,
    range: std::ops::RangeInclusive<Num>,
    step: f64,
    decimals: usize,
    suffix: &str,
) -> egui::Response {
    let accent = Palette::new(ui.visuals().dark_mode).accent;
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.x = SLIDER_VALUE_W;
        ui.visuals_mut().selection.bg_fill = accent;
        ui.add(
            egui::Slider::new(value, range)
                .step_by(step)
                .fixed_decimals(decimals)
                .suffix(suffix.to_owned()),
        )
    })
    .inner
}

/// A determinate **progress bar**: a rounded inset groove filled with the accent up to
/// `fraction` (clamped to `0.0..=1.0`), spanning the available width at a slim fixed
/// height. Purely visual — no interaction; the caller draws any caption (a percentage,
/// byte counts) around it. Mirrors the slider's accent fill so it reads as one family.
/// Used by the archive-loading dialog.
/// A small **segmented control**: two or three choices side by side in one rounded frame, for a choice inside a row of
/// other controls (the rename dialog's Fields / Pattern). The chosen one has the neutral hover fill and full-strength
/// text, never the accent, so that the window's [`primary_button`] stays the one thing that stands out; the others are
/// quiet [`text_secondary`](Palette::text_secondary) labels. Returns `true` if the choice changed this frame.
pub fn segmented<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    p: &Palette,
    current: &mut T,
    choices: &[(T, &str)],
) -> bool {
    let parts: Vec<_> = choices
        .iter()
        .map(|&(value, label)| Segment {
            value,
            label,
            icon: None,
            tip: "",
        })
        .collect();
    let under = ui.painter().add(egui::Shape::Noop);
    let (rect, chosen) = segments(ui, p, *current, &parts, CONTROL_H, p.control_hover);
    let frame = egui::epaint::RectShape::filled(rect, SEGMENT_ROUND, p.control);
    ui.painter().set(under, frame);
    ui.painter()
        .rect_stroke(rect, SEGMENT_ROUND, Stroke::new(1.0_f32, p.card_stroke));
    *current = chosen.unwrap_or(*current);
    chosen.is_some()
}

/// One choice of [`segments`].
pub struct Segment<'a, T> {
    pub value: T,
    pub label: &'a str,
    pub icon: Option<crate::icon::Icon>,
    /// Said when the pointer rests on it. Empty: nothing is.
    pub tip: &'a str,
}

const SEGMENT_ROUND: f32 = 6.0;
const SEGMENT_PAD: f32 = 12.0;
const SEGMENT_ICON: f32 = 13.0;
const SEGMENT_GAP: f32 = 6.0;

/// What's under the chosen one of [`segments`] in a panel over a picture, where it has to be clearer than in a dialog. It lets
/// nothing through: pale colours that do come out fainter on a dark panel than on a light one.
pub fn chosen_in_panel(p: &Palette) -> Color32 {
    Color32::from_gray(if p.dark { 0x50 } else { 0xde })
}

/// How wide each of them gets, for a panel that's placed before there's anything in it.
pub fn segment_widths<T>(ctx: &egui::Context, choices: &[Segment<T>]) -> Vec<f32> {
    let font = TextStyle::Body.resolve(&ctx.style());
    let wide = |s: &Segment<T>| {
        let (label, font) = (s.label.to_string(), font.clone());
        let text = ctx.fonts(|f| f.layout_no_wrap(label, font, Color32::WHITE));
        let icon = s.icon.map_or(0.0, |_| SEGMENT_ICON + SEGMENT_GAP);
        (text.size().x + icon + 2.0 * SEGMENT_PAD).ceil()
    };
    choices.iter().map(wide).collect()
}

/// The choices of a [`segmented`] control without its frame, for a panel that is one. `fill` is under the chosen one, and half
/// of it under the one with the pointer. Returns where they are, and the one that was clicked, if it isn't `current`.
pub fn segments<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    p: &Palette,
    current: T,
    choices: &[Segment<T>],
    height: f32,
    fill: Color32,
) -> (egui::Rect, Option<T>) {
    let font = TextStyle::Body.resolve(ui.style());
    let widths = segment_widths(ui.ctx(), choices);
    let size = egui::vec2(widths.iter().sum(), height);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let mut chosen = None;
    let mut x = rect.left();
    for (n, (it, wide)) in choices.iter().zip(widths).enumerate() {
        let cell = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(wide, height));
        x += wide;
        let id = ui.id().with(("segmented", n));
        let mut resp = ui.interact(cell, id, egui::Sense::click());
        let selected = current == it.value;
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, it.label)
        });
        let fill = match (selected, resp.hovered()) {
            (true, _) => fill,
            (false, true) => fill.gamma_multiply(0.5),
            (false, false) => Color32::TRANSPARENT,
        };
        ui.painter()
            .rect_filled(cell.shrink(2.0), SEGMENT_ROUND - 2.0, fill);
        let ink = if selected { p.text } else { p.text_secondary };
        let mut left = cell.left() + SEGMENT_PAD;
        if let Some(icon) = it.icon {
            let middle = egui::pos2(left + SEGMENT_ICON / 2.0, cell.center().y);
            let at = egui::Rect::from_center_size(middle, egui::Vec2::splat(SEGMENT_ICON));
            crate::icon::paint_tinted(ui, at, icon, ink);
            left += SEGMENT_ICON + SEGMENT_GAP;
        }
        ui.painter().text(
            egui::pos2(left, cell.center().y),
            egui::Align2::LEFT_CENTER,
            it.label,
            font.clone(),
            ink,
        );
        if !it.tip.is_empty() {
            resp = resp.on_hover_text(it.tip);
        }
        if resp.clicked() && !selected {
            chosen = Some(it.value);
        }
    }
    (rect, chosen)
}

/// A **pivot-style tab strip** for top-level section navigation (the Settings pages).
/// Unlike a button group it draws **no background fills**: the selected tab is the
/// semibold, full-strength label carrying a 2px accent underline that rides on a
/// full-width hairline; the rest are quiet [`text_secondary`](Palette::text_secondary)
/// labels that brighten on hover. Holding the accent to a thin indicator (never a filled
/// pill) is the whole point — it stops the active tab reading as a second
/// [`primary_button`]. The strip is **centered** in the available width, and its tabs
/// move together before it gets nearer to the edges than `min_inset`, the page's margin; the
/// hairline always spans the full width, so the active tab connects to the content below
/// it. Returns `true` if the selection changed this frame.
pub fn tab_bar<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    p: &Palette,
    current: &mut T,
    min_inset: f32,
    tabs: &[(T, &str, Option<crate::icon::Icon>)],
) -> bool {
    let mut changed = false;
    // Center the strip in the available width: a left-hugging one under so much space reads as an accident rather than a decision.
    // When there's less room, as with seven tabs in Linux's wide font, the tabs move together first and `min_inset` stays. Only then does
    // the strip take from the margins as well, so that the last tab isn't cut off.
    let room = ui.available_width();
    let widths: f32 = tabs.iter().map(|(_, l, _)| tab_width(ui, l)).sum();
    let gaps = tabs.len().saturating_sub(1).max(1) as f32;
    let gap = ((room - 2.0 * min_inset - widths) / gaps).clamp(SPACE_2, TAB_GAP);
    let lead = ((room - widths - gap * gaps) * 0.5).max(SPACE_2);

    // Lay the labels out first, remembering each one's rect + state, so the indicators can
    // be painted *after* the hairline — they need to sit on top of it (connecting the tab
    // to its content), and egui paints in call order.
    let mut marks: Vec<(egui::Rect, bool, bool)> = Vec::with_capacity(tabs.len());
    let row = ui
        .horizontal(|ui| {
            ui.add_space(lead);
            ui.spacing_mut().item_spacing.x = gap;
            for &(value, label, icon) in tabs {
                let selected = *current == value;
                let resp = tab_label(ui, p, selected, label, icon);
                marks.push((resp.rect, selected, resp.hovered()));
                if resp.clicked() && !selected {
                    *current = value;
                    changed = true;
                }
            }
        })
        .response
        .rect;

    // Full-width hairline along the strip's baseline, then the indicators on top of it.
    let baseline = row.bottom();
    let painter = ui.painter();
    painter.hline(
        ui.max_rect().x_range(),
        baseline - 0.5,
        Stroke::new(1.0_f32, p.card_stroke),
    );
    for (rect, selected, hovered) in marks {
        let color = if selected {
            p.accent
        } else if hovered {
            p.text_secondary
        } else {
            continue;
        };
        // Extend the bar a touch past each text edge so it reads as a deliberate marker.
        let bar = egui::Rect::from_min_max(
            egui::pos2(
                rect.left() - TAB_INDICATOR_OVERHANG,
                baseline - TAB_INDICATOR_H,
            ),
            egui::pos2(rect.right() + TAB_INDICATOR_OVERHANG, baseline),
        );
        painter.rect(bar, Rounding::same(1.0), color, Stroke::NONE);
    }
    changed
}

/// The [`tab_bar`] label font — one definition, so the width [`tab_bar`] measures for
/// centering and the width [`tab_label`] lays out can never disagree.
fn tab_font() -> FontId {
    FontId::new(TAB_LABEL_SIZE, FontFamily::Name(SEMIBOLD.into()))
}

/// One tab cell's width: as wide as its widest element — usually the label, but the icon
/// sets a floor so a very short name ("AI") still gets a square-ish, tappable cell.
fn tab_width(ui: &egui::Ui, label: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(label.to_owned(), tab_font(), Color32::PLACEHOLDER)
        .size()
        .x
        .max(TAB_ICON_SIZE)
}

/// One [`tab_bar`] tab: a click-sensing cell with **no fill**, its icon centered above a
/// smaller label, reserving room beneath for the underline the strip paints.
///
/// **Stacked, not side-by-side, because of arithmetic.** A cell is `max(icon, label)` wide
/// this way instead of `icon + gap + label`, and the label drops from [`SECTION_SIZE`] to
/// the quieter [`TAB_LABEL_SIZE`]. Measured on the 560px Settings window: the five
/// side-by-side tabs already ran to within ~24px of the right edge, so a sixth ("Quick
/// Sort", task #136) overflowed by ~110px. Stacked, six fit with ~100px to spare. The cost
/// is ~20px of strip height, paid once.
///
/// The face is **always semibold** and the icon size never changes; only the *color*
/// distinguishes states (selected or hovered → full text color, otherwise the quiet
/// secondary tone) — so switching tabs never reflows the strip. The selected tab is still
/// marked by the strip's thin accent underline, never a filled pill, so it cannot be
/// mistaken for a [`primary_button`].
fn tab_label(
    ui: &mut egui::Ui,
    p: &Palette,
    selected: bool,
    label: &str,
    icon: Option<crate::icon::Icon>,
) -> egui::Response {
    let font = tab_font();
    // Lay out with a placeholder color so the real tint can be chosen after we know the
    // hover state (which needs the response, which needs the size — hence layout first).
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let text_size = galley.size();
    let icon_h = if icon.is_some() { TAB_ICON_SIZE } else { 0.0 };
    let icon_gap = if icon.is_some() { TAB_ICON_GAP } else { 0.0 };
    let pad_top = SPACE_2;
    let gap_below = 3.0; // the label sits close to its underline (a pivot, not a tab box)
    let height = pad_top + icon_h + icon_gap + text_size.y + gap_below + TAB_INDICATOR_H;
    let width = tab_width(ui, label);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    // For screen readers (task #416): a tab, with its name, and whether it's the one shown.
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
    ui.ctx().accesskit_node_builder(resp.id, |b| {
        b.set_role(egui::accesskit::Role::Tab);
        b.set_selected(selected);
    });
    if ui.is_rect_visible(rect) {
        let color = if selected || resp.hovered() {
            p.text
        } else {
            p.text_secondary
        };
        if let Some(ic) = icon {
            let irect = egui::Rect::from_center_size(
                egui::pos2(rect.center().x, rect.top() + pad_top + icon_h / 2.0),
                egui::Vec2::splat(icon_h),
            );
            crate::icon::paint_tinted(ui, irect, ic, color);
        }
        // Label centered under the icon.
        ui.painter().galley(
            egui::pos2(
                rect.center().x - text_size.x / 2.0,
                rect.top() + pad_top + icon_h + icon_gap,
            ),
            galley,
            color,
        );
    }
    resp
}

pub fn progress_bar(ui: &mut egui::Ui, p: &Palette, fraction: f32) -> egui::Response {
    let frac = fraction.clamp(0.0, 1.0);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 12.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let radius = Rounding::same(rect.height() * 0.5);
        let painter = ui.painter();
        // Track: control fill + the card hairline, so it reads like an inset groove.
        painter.rect(rect, radius, p.control, Stroke::new(1.0_f32, p.card_stroke));
        if frac > 0.0 {
            // Clamp the fill to at least its own height so even tiny progress shows as a
            // visible rounded nub rather than nothing.
            let w = (rect.width() * frac).clamp(rect.height(), rect.width());
            let fill = egui::Rect::from_min_size(rect.min, egui::vec2(w, rect.height()));
            painter.rect(fill, radius, p.accent, Stroke::NONE);
        }
    }
    resp
}

/// Draw an icon texture at a fixed `height`, preserving aspect ratio.
pub fn icon_sized(ui: &mut egui::Ui, tex: &egui::TextureHandle, height: f32) {
    let size = tex.size_vec2();
    let w = if size.y > 0.0 {
        height * size.x / size.y
    } else {
        height
    };
    ui.image(egui::load::SizedTexture::new(
        tex.id(),
        egui::vec2(w, height),
    ));
}

/// Linear blend of two colors in sRGB space, `t` in `0.0..=1.0`.
fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        l(a.r(), b.r()),
        l(a.g(), b.g()),
        l(a.b(), b.b()),
        l(a.a(), b.a()),
    )
}

#[cfg(test)]
mod tests {

    /// Every tab can be read and clicked in a window as narrow as Settings', also with a font as wide as Linux's DejaVu Sans. (The one
    /// that egui brings, made larger, is as wide.) With room, they stand as far apart as ever.
    #[test]
    fn tabs_share_the_room_there_is() {
        let labels = [
            "General",
            "Appearance",
            "Text",
            "Playback",
            "AI",
            "Quick Sort",
            "Shortcuts",
        ];
        // How far the last tab reaches, and how far it is between the first two.
        let strip = |window: f32, count: usize, larger: f32| {
            let ctx = egui::Context::default();
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.get_mut("Hack").unwrap().tweak.scale = larger;
            let family = FontFamily::Name(SEMIBOLD.into());
            fonts.families.insert(family, vec!["Hack".into()]);
            ctx.set_fonts(fonts);
            let icon = crate::icon::Icon::Film;
            let tabs: Vec<_> = (0..count).map(|n| (n, labels[n], Some(icon))).collect();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(window, 300.0));
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let seen = std::cell::Cell::new((0.0, 0.0));
            let frame = egui::Frame::none();
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                    let widths: f32 = tabs.iter().map(|t| tab_width(ui, t.1)).sum();
                    let p = Palette::new(true);
                    let row = ui.scope(|ui| tab_bar(ui, &p, &mut 0, PAGE_MARGIN, &tabs));
                    let wide = row.response.rect.width();
                    let lead = (window - wide).max(0.0);
                    let gap = (wide - lead - widths) / (count - 1) as f32;
                    seen.set((wide, gap));
                });
            });
            seen.get()
        };
        assert!((strip(900.0, 7, 1.0).1 - TAB_GAP).abs() < 0.5);
        for larger in [1.0, 1.15, 1.25] {
            let (wide, gap) = strip(560.0, 7, larger);
            assert!(wide <= 560.0 - SPACE_2, "{larger}: {wide}");
            assert!(gap >= SPACE_2 - 0.5, "{larger}: {gap}");
        }
    }

    /// A field and a button beside each other are equally tall, whatever the screen's scale and however tall the font's lines are.
    #[test]
    fn a_field_is_as_tall_as_a_button_at_every_scale() {
        let scales = [100, 125, 150, 175, 200, 225, 250, 300];
        let sizes = [13.0, 14.5, 15.3, 16.1];
        for (percent, size) in scales.iter().flat_map(|p| sizes.map(|s| (*p, s))) {
            let ctx = egui::Context::default();
            install_fonts(&ctx);
            apply_style(&ctx, true);
            ctx.set_pixels_per_point(percent as f32 / 100.0);
            ctx.style_mut(|s| {
                let body = s.text_styles.get_mut(&TextStyle::Body);
                body.expect("a body font").size = size;
            });
            let tall = std::cell::Cell::new((0.0, 0.0));
            for _ in 0..3 {
                let _ = ctx.run(egui::RawInput::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let mut text = String::from("IMG_4021");
                        // A field's own response leaves its margin out.
                        let field = ui.scope(|ui| text_field(ui, &mut text, "").show(ui));
                        let button = secondary_button(ui, "Add");
                        tall.set((field.response.rect.height(), button.rect.height()));
                    });
                });
            }
            assert_eq!(tall.get(), (CONTROL_H, CONTROL_H), "{percent} %, {size}");
        }
    }

    /// The red button gets a ring when somebody comes to it by key, and not when a question opens with it.
    #[test]
    fn a_filled_button_shows_that_it_has_the_keyboard() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let p = Palette::new(true);
        let first = std::cell::Cell::new(true);
        // How many rings are drawn, and whether Delete has the keyboard.
        let frame = |tab: bool| {
            let on_delete = std::cell::Cell::new(false);
            let key = egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let raw = egui::RawInput {
                events: if tab { vec![key] } else { vec![] },
                ..Default::default()
            };
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let delete = danger_button(ui, &p, "Delete");
                    if first.take() {
                        delete.request_focus();
                    }
                    let _ = secondary_button(ui, "Cancel");
                    on_delete.set(delete.has_focus());
                });
            });
            let ring = |s: &egui::epaint::ClippedShape| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.width == 1.5);
            (
                out.shapes.iter().filter(|s| ring(s)).count(),
                on_delete.get(),
            )
        };
        frame(false);
        assert_eq!(frame(false), (0, true), "as the question opens");
        frame(true);
        assert_eq!(frame(false), (0, false), "on Cancel");
        frame(true);
        assert_eq!(frame(false), (1, true), "back on Delete, by key");
    }

    /// Settings' pages one after another, given to the library that Windows and Linux keep the tree in. A control had the same number as the one in the same row of
    /// the page before, under another row. The old row went and took it along, and the library ended Blaze: a click on Shortcuts was enough, with any program
    /// listening (Dowd, 2026-12-31).
    #[test]
    fn another_page_of_rows_doesnt_end_the_program() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        ctx.enable_accesskit();
        let p = Palette::new(true);
        let mut on = true;
        let mut tree: Option<accesskit_consumer::Tree> = None;
        for width in [300.0, 900.0] {
            for page in [0, 1, 2, 1, 0] {
                for _ in 0..3 {
                    let raw = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 600.0),
                        )),
                        ..Default::default()
                    };
                    let out = ctx.run(raw, |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            for row in 0..=page + 1 {
                                let title = format!("Page {page}, row {row}");
                                card_row(ui, &p, None, &title, None, |ui| {
                                    if (page + row) % 2 == 0 {
                                        toggle(ui, &p, &mut on);
                                    } else {
                                        let _ = ui.button(&title);
                                    }
                                });
                            }
                        });
                    });
                    let update = out.platform_output.accesskit_update.expect("a tree");
                    match tree.as_mut() {
                        Some(tree) => tree
                            .update_and_process_changes(update, &mut crate::access::tests::Nobody),
                        None => tree = Some(accesskit_consumer::Tree::new(update, true)),
                    }
                }
            }
        }
    }

    /// What a screen reader finds in a settings row, a tab bar and a switch (task #416): the row is a group named by its
    /// title with the control in it, a tab says its name and whether it's shown, a switch is a check box that's on or off.
    #[test]
    fn screen_readers_hear_what_each_control_is_for() {
        use egui::accesskit::{Role, Toggled};
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        ctx.enable_accesskit();
        let p = Palette::new(true);
        let (mut on, mut tab) = (true, 1u8);
        let mut update = None;
        for _ in 0..2 {
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    tab_bar(
                        ui,
                        &p,
                        &mut tab,
                        0.0,
                        &[(0, "General", None), (1, "Appearance", None)],
                    );
                    card_row(
                        ui,
                        &p,
                        None,
                        "Show archives",
                        Some("List archives as files"),
                        |ui| {
                            toggle(ui, &p, &mut on);
                        },
                    );
                });
            });
            update = out.platform_output.accesskit_update.or(update);
        }
        let nodes = update.expect("a tree").nodes;
        let find = |role: Role, name: &str| {
            nodes
                .iter()
                .find(|(_, n)| n.role() == role && n.name() == Some(name))
        };
        let (row, group) =
            find(Role::Group, "Show archives").expect("the row is a group named by its title");
        assert_eq!(group.description(), Some("List archives as files"));
        let switch = nodes
            .iter()
            .find(|(_, n)| n.role() == Role::CheckBox)
            .expect("the switch is a check box");
        assert!(
            group.children().contains(&switch.0),
            "the switch is in the row's group"
        );
        assert_eq!(switch.1.toggled(), Some(Toggled::True));
        let (_, general) = find(Role::Tab, "General").expect("a tab with its name");
        let (_, appearance) = find(Role::Tab, "Appearance").expect("a tab with its name");
        assert_eq!(
            (general.is_selected(), appearance.is_selected()),
            (Some(false), Some(true))
        );
        let _ = row;
    }
    use super::*;

    #[test]
    fn palette_tracks_theme() {
        let dark = Palette::new(true);
        let light = Palette::new(false);
        assert!(dark.dark && !light.dark);
        // The page always sits "below" the card: darker than the card on dark, lighter
        // than the card on light.
        assert!(dark.page.r() < dark.card.r());
        assert!(light.page.r() < light.card.r());
    }

    /// The longer default chords fit a key field, so the Shortcuts editor's column of fields
    /// lines up (the owner saw Shift+Space widen its field and push the row's Add button left).
    /// Measured in whatever font this platform installs; Windows keeps its 104 px.
    #[test]
    fn the_longer_default_chords_fit_a_key_field() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        apply_style(&ctx, true);
        let widths = key_field_widths(&ctx);
        let (_, shared) = widths[0];
        assert!(shared >= KEY_FIELD_W);
        for (label, w) in widths {
            assert_eq!(w, shared, "{label} is {w} wide, the others {shared}");
        }
        #[cfg(windows)]
        assert_eq!(shared, KEY_FIELD_W, "Segoe UI keeps the field at 104 px");
    }

    /// Each of the longer chords, and a short one and a placeholder, drawn as key fields.
    fn key_field_widths(ctx: &egui::Context) -> Vec<(&'static str, f32)> {
        let p = Palette::new(true);
        let mut widths = Vec::new();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for label in KEY_FIELD_FITS.into_iter().chain(["Num -", "Add"]) {
                    let r = key_field(ui, &p, label, label == "Add");
                    widths.push((label, r.rect.width()));
                }
            });
        });
        widths
    }

    #[test]
    fn lerp_color_endpoints() {
        let a = Color32::from_rgb(0, 0, 0);
        let b = Color32::from_rgb(100, 200, 50);
        assert_eq!(lerp_color(a, b, 0.0), a);
        assert_eq!(lerp_color(a, b, 1.0), b);
        // Midpoint is the average.
        assert_eq!(lerp_color(a, b, 0.5), Color32::from_rgb(50, 100, 25));
    }

    #[test]
    fn on_accent_is_white_for_saturated_dark_for_pale() {
        // The brand orange (and a typical saturated OS accent) keep white text.
        assert_eq!(text_on_accent(BRAND_ACCENT), Color32::WHITE);
        assert_eq!(
            text_on_accent(Color32::from_rgb(0x00, 0x78, 0xd4)), // Windows default blue
            Color32::WHITE
        );
        // A pale accent flips to dark text so the label stays legible.
        assert_eq!(
            text_on_accent(Color32::from_rgb(0xf0, 0xe0, 0x40)), // pale yellow
            Color32::from_gray(0x1a)
        );
    }

    #[test]
    fn ensure_legible_keeps_good_colors_and_lifts_faint_ones() {
        // A clearly legible accent is returned unchanged in both themes.
        let blue = Color32::from_rgb(0x00, 0x78, 0xd4);
        assert_eq!(ensure_legible(blue, false), blue);
        assert_eq!(ensure_legible(blue, true), blue);
        // A too-faint pick is honored (never swapped for the brand) but nudged until it clears
        // the contrast floor.
        let faint_on_dark = Color32::from_rgb(0x28, 0x28, 0x2c); // ~the dark page tone
        let out = ensure_legible(faint_on_dark, true);
        assert_ne!(out, BRAND_ACCENT);
        assert!(contrast_ratio(out, Palette::new(true).page) >= MIN_ACCENT_CONTRAST);
        let faint_on_light = Color32::from_rgb(0xf0, 0xf0, 0xf0); // ~the light page tone
        let out = ensure_legible(faint_on_light, false);
        assert_ne!(out, BRAND_ACCENT);
        assert!(contrast_ratio(out, Palette::new(false).page) >= MIN_ACCENT_CONTRAST);
    }

    #[test]
    fn accent_override_packs_round_trips_and_clears() {
        // Exercises the RGB pack/unpack (a shift bug would corrupt the color) and the
        // brand fallback; resets to the default so no other test observes the override.
        let c = Color32::from_rgb(1, 2, 3);
        set_accent(Some(c));
        assert_eq!(accent(), c);
        set_accent(None);
        assert_eq!(accent(), BRAND_ACCENT);
    }

    #[test]
    fn style_sets_control_height() {
        let s = style(true);
        assert_eq!(s.spacing.interact_size.y, CONTROL_H);
        assert!(s.visuals.dark_mode);
    }

    /// A popup can never grow past the height its first (sizing) frame measured, and that
    /// frame is capped at `default_area_size.y`. Pin room for a ten-row list of our
    /// CONTROL_H rows plus a separator and the popup frame: Export's Size menu (Full size,
    /// eight presets, Custom…), which egui's default 400 pt clipped.
    #[test]
    fn popups_have_room_for_a_ten_row_list() {
        let s = style(false);
        let row = CONTROL_H + s.spacing.item_spacing.y;
        let ten_rows_and_a_separator = 10.0 * row + 6.0 + s.spacing.item_spacing.y + 2.0 * SPACE_3;
        assert!(
            s.spacing.default_area_size.y >= ten_rows_and_a_separator,
            "default_area_size.y {} < {ten_rows_and_a_separator}",
            s.spacing.default_area_size.y
        );
    }

    /// `interact_size.y` is a **minimum**, not a cap: egui sizes a button or combo to
    /// `text + 2 * button_padding` and only then raises it to at least `interact_size`. So
    /// [`CONTROL_H`] governs the app's controls *only while* that natural height stays
    /// under it — and when it doesn't, nothing fails, every control just quietly grows and
    /// the token silently stops meaning anything. That is exactly what had happened: at
    /// the old 8px padding controls sat ~35px, three past the token, unnoticed until a
    /// field was placed beside a combo.
    ///
    /// This pins the invariant with a generous row-height allowance, so raising the
    /// padding (or the body face) far enough to break it fails here instead of in
    /// someone's eye months later.
    #[test]
    fn control_padding_leaves_control_h_in_charge() {
        let s = style(true);
        // A comfortable upper bound on the body face's row height (14.5px proportional
        // measures ~19; 22 leaves room for a larger face or a fallback font).
        const GENEROUS_ROW_H: f32 = 22.0;
        assert!(
            GENEROUS_ROW_H + 2.0 * s.spacing.button_padding.y <= CONTROL_H,
            "button_padding.y = {} lets a control exceed CONTROL_H ({CONTROL_H}), so the \
             interact_size minimum stops binding and control heights drift apart",
            s.spacing.button_padding.y
        );
    }
}
