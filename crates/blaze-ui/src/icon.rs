//! The chrome **icon system**.
//!
//! Font Awesome SVGs, rasterized once into a **white sprite** and **tinted at draw
//! time** — so a single texture serves every tone and both themes (no re-rasterizing
//! per color). Each glyph is rendered **centered into a square**, so a narrow icon
//! (lock is 384×512) and a square one (circles are 512×512) occupy the same box and
//! align identically — egui's own `fa-fw`. That, plus the placement helpers
//! ([`lead_row`], [`inline`]) which bake the gutter + vertical centering, is what makes
//! icons sit consistently with text with no clipping or per-call nudging.
//!
//! Icons are vendored in `icons/solid/<name>.svg`: Font Awesome **Free** solid, plus a few
//! drawn for Blaze. The repo is public and `include_str!` ships the SVG text, so never add
//! a Font Awesome Pro file (a test checks). Semantic [`Icon`] names (what it *means*, not
//! which glyph) keep a swap to one place. Rasterization runs once per (icon, size) and is
//! cached in the egui context — off the photo hot path, RAM-only.

use egui::Color32;
use resvg::{tiny_skia, usvg};

use crate::Palette;

/// Default size (logical px) of a dialog/notice **lead** icon.
pub const LEAD_SIZE: f32 = 20.0;
/// Default size of an **inline**-with-text icon.
pub const INLINE_SIZE: f32 = 16.0;

/// A **semantic** icon — named for meaning, not glyph, so changing the glyph is a
/// one-line edit here, never at the call sites.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Lock,
    Warning,
    Error,
    Info,
    Success,
    Help,
    Trash,
    Folder,
    FolderOpen,
    /// Recognized-text / OCR (the Inspector Text tab — matches SF `text.viewfinder`).
    Text,
    /// AI description (the Inspector Describe tab — matches SF `sparkles`).
    Sparkles,
    /// Ask-a-question (the Describe tab's Ask button — matches SF `questionmark.bubble`).
    MessageQuestion,
    /// Thumbnails strip (the left pane's second tab — matches SF `photo.on.rectangle`).
    Images,
    /// Live Photo mark (info readout — the concentric-ring glyph, matches SF `livephoto`).
    LivePhoto,
    /// Animated-image mark (GIF/APNG/… in the info readout) — a film strip.
    Film,
    /// The main movie in a disc folder.
    MainFeature,
    /// An archive: the glyph on the **door card**'s Open button (task #105) and, on macOS,
    /// SF `doc.zipper`. Names the *meaning*, not the format — one glyph covers every archive
    /// kind, since the card names the format in text.
    Archive,
    /// Settings ▸ General tab (matches SF `slider.horizontal.3`).
    Sliders,
    /// Settings ▸ Appearance tab (matches SF `paintbrush`).
    Brush,
    /// Settings ▸ Shortcuts tab (matches SF `keyboard`).
    Keyboard,
    /// Subtitle tracks in the playback controls.
    Captions,
    /// Settings ▸ Quick Sort tab (task #136) — a folder taking a file in.
    ///
    /// Deliberately **not** the macOS pane's SF `tray.full`: `blaze-hud` already uses
    /// this same glyph on the toast that flashes when a photo is filed, so the tab
    /// you configure it in wears the icon you see it work with. Within-app
    /// continuity beats matching a different platform's symbol set, which each
    /// shell draws from natively anyway.
    FolderArrowDown,
    /// Copy: two sheets, one behind the other (Browse's bar for checked files, as the Mac's `doc.on.doc`). Drawn for
    /// Blaze; Font Awesome Free's isn't in the set.
    Copy,
    /// Clear / unset a value — the `xmark` glyph on an [`crate::icon_button`]. Names the
    /// meaning: *remove this setting*, distinct from [`Icon::Trash`], which is reserved for
    /// destroying a **file**. A settings row that borrowed the trash can would read as
    /// deleting the folder it points at.
    Xmark,
    /// In the round mark of a selected photo ([`crate::mark`]).
    Check,
    /// Open-file action (the welcome screen's Open File button — matches SF `doc`).
    File,
    /// Settings ▸ Text tab (matches SF `doc.plaintext`).
    FileLines,
    /// The picture that's developed from a RAW photo (SF has `camera.aperture`, and Free has no such one).
    Camera,
    Cloud,
    /// A file's source (matches SF `chevron.left.forwardslash.chevron.right`).
    Code,
    /// A text in tidy, indented lines (matches SF `list.bullet.indent`).
    Indented,
    /// Play action (the play hint on an animated item — matches SF `play.fill`).
    Play,
    /// Pause action (the playback bar's play/pause button while a video plays —
    /// matches SF `pause.fill`).
    Pause,
    MoviePrevious,
    MovieNext,
    ChapterPrevious,
    ChapterNext,
    /// Play slower and faster (task #201), drawn for Blaze.
    Slower,
    Faster,
    Volume,
    Muted,
    AudioTracks,
    /// An audio file (task #179): five bars, drawn for Blaze (the Font Awesome one is Pro).
    Waveform,
    /// Spin a 3D model on its turntable (the play hint on a model, task #153): a cube over a
    /// curved arrow. The macOS pill uses SF `rotate.3d`; each shell draws from its own set.
    Spin,
    /// Toolbar: previous photo (matches SF `chevron.left`).
    ChevronLeft,
    /// Toolbar: next photo (matches SF `chevron.right`).
    ChevronRight,
    /// The previous place found in a transcript (SF `chevron.up`): chevron-left, turned.
    ChevronUp,
    /// The next place found (SF `chevron.down`).
    ChevronDown,
    /// Toolbar: previous folder (matches SF `chevron.left.2`).
    AnglesLeft,
    /// Toolbar: next folder (matches SF `chevron.right.2`).
    AnglesRight,
    /// Toolbar: random photo (matches SF `shuffle`; the random-prev button paints it
    /// mirrored — see [`paint_tinted_flipped`]).
    Shuffle,
    /// Toolbar: rotate counter-clockwise (matches SF `rotate.left`).
    RotateLeft,
    /// Toolbar: rotate clockwise (matches SF `rotate.right`).
    RotateRight,
    /// Toolbar: Details / all-EXIF panel toggle (matches SF `info.circle`, but a table
    /// glyph so it reads distinct from the basic info line's [`Info`](Self::Info)).
    TableList,
    /// Toolbar: the basic bottom **info line** toggle — a plain, uncircled `i` (FA `info`),
    /// deliberately distinct from the circled [`Info`](Self::Info) that toggles the info panel.
    InfoLine,
    /// Toolbar: folder-tree panel toggle (matches SF `folder.circle`).
    FolderTree,
    /// Toolbar: enter fullscreen (matches SF `arrow.up.left.and.arrow.down.right`).
    Expand,
    /// Browse's sidebar (task #260): the home folder (matches SF `house`).
    Home,
    /// Browse's sidebar: a drive (matches SF `internaldrive`).
    Drive,
    /// Connecting to a folder on another computer (task #432), drawn for Blaze.
    Network,
    /// Browse's sidebar: a pinned folder (matches SF `pin`).
    Pin,
    /// Browse: the photo that's in the viewer (matches SF `eye`).
    Eye,
    EyeSlash,
    /// A picture that isn't shown, in a page of text.
    Image,
    /// Something to do, in a page of text, and when it's done. Drawn for Blaze: a font's own are in two sizes, and one is in colour.
    BoxEmpty,
    BoxChecked,
    /// Browse itself, on the toolbar and the welcome screen (matches SF `list.bullet.rectangle`).
    Browse,
}

/// A **theme-aware** icon color. `Neutral` is the quiet default (a gray that varies
/// light/dark); the rest are semantic and reserved for when they mean something.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Warning,
    Danger,
    Success,
}

/// Resolve a [`Tone`] to a concrete color for the current theme.
pub fn tone_color(tone: Tone, p: &Palette) -> Color32 {
    match tone {
        Tone::Neutral => p.text_secondary,
        Tone::Accent => p.accent,
        // Vivid bright yellow on dark; a saturated amber on light (a deeper amber reads
        // brown, a pure yellow has no contrast on white — this stays clearly amber).
        Tone::Warning if p.dark => Color32::from_rgb(0xff, 0xd2, 0x3f),
        Tone::Warning => Color32::from_rgb(0xf0, 0xa5, 0x00),
        // The destructive tone tracks the palette's themed `danger` (single source of truth
        // shared with `danger_button`).
        Tone::Danger => p.danger,
        Tone::Success if p.dark => Color32::from_rgb(0x4e, 0xc7, 0x7a),
        Tone::Success => Color32::from_rgb(0x2f, 0x9e, 0x54),
    }
}

/// The vendored SVG source for `icon` (compiled in via `include_str!` — no
/// runtime file I/O, no viewing trace).
fn svg(icon: Icon) -> &'static str {
    macro_rules! glyph {
        ($name:literal) => {
            include_str!(concat!("../icons/solid/", $name, ".svg"))
        };
    }
    match icon {
        Icon::Lock => glyph!("lock"),
        Icon::Warning => glyph!("triangle-exclamation"),
        Icon::Error => glyph!("circle-exclamation"),
        Icon::Info => glyph!("circle-info"),
        Icon::Success => glyph!("circle-check"),
        Icon::Help => glyph!("circle-question"),
        Icon::Trash => glyph!("trash-can"),
        Icon::Folder => glyph!("folder"),
        Icon::FolderOpen => glyph!("folder-open"),
        Icon::Text => glyph!("text"),
        Icon::Sparkles => glyph!("sparkles"),
        Icon::MessageQuestion => glyph!("message-question"),
        Icon::Images => glyph!("images"),
        Icon::LivePhoto => glyph!("livephoto"),
        Icon::Film => glyph!("film"),
        Icon::MainFeature => glyph!("compact-disc"),
        Icon::Archive => glyph!("file-zipper"),
        Icon::Sliders => glyph!("sliders"),
        Icon::Brush => glyph!("brush"),
        Icon::Keyboard => glyph!("keyboard"),
        Icon::Captions => glyph!("message-captions"),
        Icon::FolderArrowDown => glyph!("folder-arrow-down"),
        Icon::Copy => glyph!("copy-sheets"),
        Icon::Xmark => glyph!("xmark"),
        Icon::Check => glyph!("check"),
        Icon::File => glyph!("file"),
        Icon::FileLines => glyph!("file-lines"),
        Icon::Camera => glyph!("camera"),
        Icon::Cloud => glyph!("cloud"),
        Icon::Code => glyph!("code"),
        Icon::Indented => glyph!("bars-staggered"),
        Icon::Play => glyph!("play"),
        Icon::Pause => glyph!("pause"),
        Icon::MoviePrevious => glyph!("backward-fast"),
        Icon::MovieNext => glyph!("forward-fast"),
        Icon::ChapterPrevious => glyph!("backward-step"),
        Icon::ChapterNext => glyph!("forward-step"),
        Icon::Slower => glyph!("slower"),
        Icon::Faster => glyph!("faster"),
        Icon::Volume => glyph!("volume"),
        Icon::Muted => glyph!("volume-slash"),
        Icon::AudioTracks => glyph!("waveform-lines"),
        Icon::Waveform => glyph!("waveform"),
        Icon::Spin => glyph!("cube-turntable"),
        Icon::ChevronLeft => glyph!("chevron-left"),
        Icon::ChevronRight => glyph!("chevron-right"),
        Icon::ChevronUp => glyph!("chevron-up"),
        Icon::ChevronDown => glyph!("chevron-down"),
        Icon::AnglesLeft => glyph!("angles-left"),
        Icon::AnglesRight => glyph!("angles-right"),
        Icon::Shuffle => glyph!("shuffle"),
        Icon::RotateLeft => glyph!("rotate-left"),
        Icon::RotateRight => glyph!("rotate-right"),
        Icon::TableList => glyph!("table-list"),
        Icon::InfoLine => glyph!("info"),
        Icon::FolderTree => glyph!("folder-tree"),
        Icon::Expand => glyph!("up-right-and-down-left-from-center"),
        Icon::Home => glyph!("house"),
        Icon::Drive => glyph!("hard-drive"),
        Icon::Network => glyph!("network"),
        Icon::Pin => glyph!("thumbtack"),
        Icon::Eye => glyph!("eye"),
        Icon::EyeSlash => glyph!("eye-slash"),
        Icon::Image => glyph!("image"),
        Icon::BoxEmpty => glyph!("box-empty"),
        Icon::BoxChecked => glyph!("box-checked"),
        Icon::Browse => glyph!("rectangle-list"),
    }
}

/// Rasterize an SVG to a **white**, straight-alpha `px`×`px` sprite, the glyph scaled to
/// fit and **centered** (so any source aspect ratio yields the same square box).
///
/// We fit the **union of the viewBox and the ink bounding box**, not just the viewBox:
/// FA glyphs can spill past their viewBox (the lock's shackle reaches `y=-32` above its
/// `0..512` box), and a viewBox-only fit clips that overflow at the top. The union keeps
/// normal icons sized exactly as FA intends (their ink stays inside the viewBox, so the
/// union *is* the viewBox) and shrinks an overflowing glyph just enough to show whole.
fn rasterize_white(svg_src: &str, px: u32) -> Option<egui::ColorImage> {
    let fit = Fit::new(svg_src, px)?;
    let px = fit.px;
    let mut pixmap = tiny_skia::Pixmap::new(px, px)?;
    let transform =
        tiny_skia::Transform::from_scale(fit.scale, fit.scale).post_translate(fit.dx, fit.dy);
    resvg::render(&fit.tree, transform, &mut pixmap.as_mut());
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [px as usize, px as usize],
        &pixmap.take_demultiplied(),
    ))
}

/// An icon as a **white** `px`×`px` sprite, straight-alpha RGBA, for drawing outside egui: the
/// native Browse pane on Windows paints it with GDI, tinted, where it has no egui texture.
pub fn white_rgba(icon: Icon, px: u32) -> Option<Vec<u8>> {
    let fit = Fit::new(svg(icon), px)?;
    let mut pixmap = tiny_skia::Pixmap::new(fit.px, fit.px)?;
    let transform =
        tiny_skia::Transform::from_scale(fit.scale, fit.scale).post_translate(fit.dx, fit.dy);
    resvg::render(&fit.tree, transform, &mut pixmap.as_mut());
    Some(pixmap.take_demultiplied())
}

/// An SVG parsed and fitted into a `px`-pixel square the way [`rasterize_white`] draws it.
struct Fit {
    tree: usvg::Tree,
    px: u32,
    scale: f32,
    dx: f32,
    dy: f32,
    /// The ink's exact vertical extent in the square, in pixels.
    ink: (f32, f32),
}

impl Fit {
    fn new(svg_src: &str, px: u32) -> Option<Self> {
        let px = px.max(1);
        // White fill so the texture can be tinted to any tone at draw time.
        let src = svg_src.replace("currentColor", "#ffffff");
        let tree = usvg::Tree::from_data(src.as_bytes(), &usvg::Options::default()).ok()?;
        let size = tree.size();
        let (vw, vh) = (size.width(), size.height());
        // With strokes: some of our own glyphs are stroked lines, not filled outlines.
        let bbox = tree.root().abs_stroke_bounding_box();
        let min_x = bbox.left().min(0.0);
        let min_y = bbox.top().min(0.0);
        let max_x = bbox.right().max(vw);
        let max_y = bbox.bottom().max(vh);
        let (rw, rh) = (max_x - min_x, max_y - min_y);
        if rw <= 0.0 || rh <= 0.0 {
            return None;
        }
        let scale = px as f32 / rw.max(rh);
        let (tw, th) = (rw * scale, rh * scale);
        // Center the region in the square, offset so its top-left maps to the centered box.
        let dx = (px as f32 - tw) / 2.0 - min_x * scale;
        let dy = (px as f32 - th) / 2.0 - min_y * scale;
        let ink = (bbox.top() * scale + dy, bbox.bottom() * scale + dy);
        Some(Self {
            tree,
            px,
            scale,
            dx,
            dy,
            ink,
        })
    }
}

/// Get (or build + cache) the white sprite texture for `(icon, px)`. Cached in
/// the egui context's temp data, so it's rasterized once and reused every frame; the
/// handle is dropped with the context (RAM-only).
fn texture(ctx: &egui::Context, icon: Icon, px: u32) -> egui::TextureHandle {
    let id = egui::Id::new(("blaze_ui::icon", icon, px));
    if let Some(handle) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return handle;
    }
    let image = rasterize_white(svg(icon), px)
        .unwrap_or_else(|| egui::ColorImage::new([px as usize, px as usize], Color32::TRANSPARENT));
    let handle = ctx.load_texture("blaze_ui_icon", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, handle.clone()));
    handle
}

/// Draw `icon` as a `size`×`size` square sprite, tinted for `tone`. Rasterized crisp at
/// the current DPI and centered, so it places predictably anywhere. The atom the
/// placement helpers build on; use it directly for a free-standing icon.
pub fn image(ui: &mut egui::Ui, icon: Icon, size: f32, tone: Tone, p: &Palette) -> egui::Response {
    let px = (size * ui.ctx().pixels_per_point()).round().max(1.0) as u32;
    let tex = texture(ui.ctx(), icon, px);
    let src = egui::load::SizedTexture::new(tex.id(), egui::vec2(size, size));
    ui.add(egui::Image::new(src).tint(tone_color(tone, p)))
}

/// Paint `icon` tinted for `tone` **into `rect`** — for manual/computed layouts (e.g. a
/// fixed-width icon column) that place icons at exact positions instead of flowing them.
/// The sprite is square and centered, so pass a square `rect` (the glyph fits inside).
/// Complements [`image`], which adds a flowing widget. Draws nothing new to the layout —
/// pure painting — so the caller owns the geometry (and thus vertical centering).
pub fn paint(ui: &egui::Ui, rect: egui::Rect, icon: Icon, tone: Tone, p: &Palette) {
    paint_tinted(ui, rect, icon, tone_color(tone, p));
}

/// Like [`paint`], but with an **explicit** tint color — for callers whose color isn't one
/// of the semantic [`Tone`]s (e.g. an inspector tab's icon that goes white when selected and
/// panel-secondary otherwise).
pub fn paint_tinted(ui: &egui::Ui, rect: egui::Rect, icon: Icon, tint: Color32) {
    paint_sprite(ui, rect, icon, tint, false);
}

/// Like [`paint_tinted`], but **mirrored horizontally** — the sprite is drawn flipped
/// left-to-right by swapping the U texture coordinates. The toolbar's random-*previous*
/// button uses it so the `shuffle` glyph points the other way (the macOS
/// `shuffleImage(flipped:)` trick), giving a symmetric back/forward pair from one asset.
pub fn paint_tinted_flipped(ui: &egui::Ui, rect: egui::Rect, icon: Icon, tint: Color32) {
    paint_sprite(ui, rect, icon, tint, true);
}

/// Shared painter for [`paint_tinted`] / [`paint_tinted_flipped`]: rasterize the sprite at the
/// **exact physical-pixel size** of the destination and draw it into a **pixel-snapped** square,
/// so the texture maps 1:1 to pixels. Without this, a 17 pt icon at 150% DPI wants 25.5 physical
/// px but the sprite rounds to 26 and lands in a fractionally-placed box — the GPU then minifies
/// 26→25.5 with linear filtering (blur) and clamps the edge texel row (flattening the bottom of
/// round glyphs). Snapping makes both go away; at 100% it was already ~1:1 (why it looked fine
/// locally but got compounded by Remote Desktop's own frame compression).
fn paint_sprite(ui: &egui::Ui, rect: egui::Rect, icon: Icon, tint: Color32, mirror: bool) {
    let ppp = ui.ctx().pixels_per_point();
    // Whole-pixel sprite size, and a destination sized to exactly that many physical pixels.
    let px = (rect.width().max(rect.height()) * ppp).round().max(1.0);
    // Snap the top-left onto the physical grid so texel centers land on pixel centers.
    let min = egui::pos2(
        (rect.min.x * ppp).round() / ppp,
        (rect.min.y * ppp).round() / ppp,
    );
    let dst = egui::Rect::from_min_size(min, egui::Vec2::splat(px / ppp));
    let tex = texture(ui.ctx(), icon, px as u32);
    // U runs 1→0 across the rect for the mirror, 0→1 otherwise.
    let uv = if mirror {
        egui::Rect::from_min_max(egui::pos2(1.0, 0.0), egui::pos2(0.0, 1.0))
    } else {
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))
    };
    ui.painter().image(tex.id(), dst, uv, tint);
}

/// Where a `px`-pixel sprite of `icon` has its ink centered, down from its top, in pixels:
/// half its height for a glyph that fills its square, less for one Font Awesome draws high
/// (the folder). Exact, from the glyph's outline rather than its antialiased pixels; worked out
/// once per icon and size and cached in the context like the sprite.
pub(crate) fn ink_middle(ctx: &egui::Context, icon: Icon, px: u32) -> f32 {
    let id = egui::Id::new(("blaze_ui::icon_ink", icon, px));
    if let Some(middle) = ctx.data(|d| d.get_temp::<f32>(id)) {
        return middle;
    }
    let middle =
        Fit::new(svg(icon), px).map_or(px as f32 / 2.0, |fit| (fit.ink.0 + fit.ink.1) / 2.0);
    ctx.data_mut(|d| d.insert_temp(id, middle));
    middle
}

/// Paint `icon` as a `size` square centered across on `center_x`, with its **ink** centered
/// down on `line`: for an icon beside text, pass the line [`crate::paint_vtext`] or
/// [`crate::text_line`] gives, and the icon and the text's capitals share a center whatever the
/// glyph's shape in its square.
pub fn paint_on_line(
    ui: &egui::Ui,
    center_x: f32,
    line: f32,
    size: f32,
    icon: Icon,
    tint: Color32,
) {
    let ppp = ui.ctx().pixels_per_point();
    let px = (size * ppp).round().max(1.0) as u32;
    let middle = ink_middle(ui.ctx(), icon, px) / ppp;
    let rect = egui::Rect::from_min_size(
        egui::pos2(center_x - size / 2.0, line - middle),
        egui::Vec2::splat(size),
    );
    paint_sprite(ui, rect, icon, tint, false);
}

/// The usual pair: `icon` in a `size` square from `x`, then the one-line `label` `gap` after
/// it, both centered on the row `cy` the way [`paint_on_line`] describes.
#[allow(clippy::too_many_arguments)]
pub fn paint_with_label(
    ui: &egui::Ui,
    x: f32,
    cy: f32,
    icon: Icon,
    size: f32,
    tint: Color32,
    gap: f32,
    label: &std::sync::Arc<egui::Galley>,
) {
    let line = crate::paint_vtext(ui, x + size + gap, cy, label);
    paint_on_line(ui, x + size / 2.0, line, size, icon, tint);
}

/// An icon **inline** with a single line of text — sized to the body text. Add it before
/// a label in a horizontal row (egui centers it against the line).
pub fn inline(ui: &mut egui::Ui, icon: Icon, tone: Tone, p: &Palette) -> egui::Response {
    image(ui, icon, INLINE_SIZE, tone, p)
}

/// A **lead-icon body**: a status `icon` in a left gutter, vertically centered against
/// the first line of `content`. This is the dialog/notice shape — the gutter gap and the
/// centering nudge live here, so callers never hand-tune the icon's position.
pub fn lead_row<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    tone: Tone,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let mut out = None;
    ui.horizontal_top(|ui| {
        // Center the icon on the first text line (top-aligning it reads too high).
        let line = ui.text_style_height(&egui::TextStyle::Body);
        let nudge = ((line - LEAD_SIZE) / 2.0).max(0.0);
        ui.vertical(|ui| {
            ui.add_space(nudge);
            image(ui, icon, LEAD_SIZE, tone, p);
        });
        ui.add_space(crate::SPACE_3);
        ui.vertical(|ui| {
            out = Some(content(ui));
        });
    });
    out.expect("lead_row content always runs")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_rasterizes_square_and_white() {
        for icon in [
            Icon::Lock,
            Icon::Warning,
            Icon::Error,
            Icon::Info,
            Icon::Success,
            Icon::Help,
            Icon::Trash,
            Icon::Copy,
            Icon::Folder,
            Icon::FolderOpen,
            Icon::Text,
            Icon::Sparkles,
            Icon::MessageQuestion,
            Icon::LivePhoto,
            Icon::Film,
            Icon::MainFeature,
            Icon::Sliders,
            Icon::Brush,
            Icon::Keyboard,
            Icon::File,
            Icon::FileLines,
            Icon::Camera,
            Icon::Cloud,
            Icon::Code,
            Icon::Indented,
            Icon::Play,
            Icon::Pause,
            Icon::MoviePrevious,
            Icon::MovieNext,
            Icon::ChapterPrevious,
            Icon::ChapterNext,
            Icon::Slower,
            Icon::Faster,
            Icon::Volume,
            Icon::Muted,
            Icon::AudioTracks,
            Icon::Waveform,
            Icon::Spin,
            Icon::ChevronLeft,
            Icon::ChevronRight,
            Icon::ChevronUp,
            Icon::ChevronDown,
            Icon::AnglesLeft,
            Icon::AnglesRight,
            Icon::Shuffle,
            Icon::RotateLeft,
            Icon::RotateRight,
            Icon::TableList,
            Icon::InfoLine,
            Icon::FolderTree,
            Icon::Expand,
            Icon::Home,
            Icon::Drive,
            Icon::Network,
            Icon::Pin,
            Icon::Eye,
            Icon::EyeSlash,
            Icon::Image,
            Icon::BoxEmpty,
            Icon::BoxChecked,
            Icon::Browse,
        ] {
            let img = rasterize_white(svg(icon), 32).expect("icon should rasterize");
            assert_eq!(img.size, [32, 32], "sprite is square");
            // The glyph paints some opaque white pixels (tinted later at draw).
            let opaque_white = img
                .pixels
                .iter()
                .filter(|p| p.a() == 255)
                .all(|p| p.r() == 255 && p.g() == 255 && p.b() == 255);
            let any_opaque = img.pixels.iter().any(|p| p.a() == 255);
            assert!(any_opaque, "glyph produced opaque pixels");
            assert!(opaque_white, "sprite is white (tint happens at draw)");
        }
    }

    /// The repo is public and the SVG text ships in the binary, so every icon must be
    /// redistributable: Font Awesome Free, or drawn here.
    #[test]
    fn vendored_icons_are_redistributable() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/icons");
        let mut dirs = vec![std::path::PathBuf::from(dir)];
        let mut seen = 0;
        while let Some(d) = dirs.pop() {
            for entry in std::fs::read_dir(d).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "svg") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    let ok = text.contains("Font Awesome Free") || text.contains("Drawn for Blaze");
                    assert!(ok && !text.contains("Font Awesome Pro"), "{path:?}");
                    seen += 1;
                }
            }
        }
        assert!(seen > 0);
    }

    #[test]
    fn lock_shackle_top_not_clipped() {
        // The lock glyph overflows its viewBox at the top (shackle tip at y=-32). With
        // the union fit, that tip lands in the very top rows of the sprite — so if it's
        // present, the overflow rendered and nothing was cropped. (A viewBox-only fit, or
        // resvg clipping to the viewBox, would leave the top rows empty.)
        let px = 64usize;
        let img = rasterize_white(svg(Icon::Lock), px as u32).unwrap();
        let row_has_ink = |y: usize| (0..px).any(|x| img.pixels[y * px + x].a() > 0);
        assert!(
            row_has_ink(0) || row_has_ink(1),
            "lock shackle tip should reach the top rows (not clipped)"
        );
    }

    #[test]
    fn tone_varies_with_theme() {
        let dark = Palette::new(true);
        let light = Palette::new(false);
        // Neutral follows the palette's secondary text (theme-aware).
        assert_eq!(tone_color(Tone::Neutral, &dark), dark.text_secondary);
        assert_ne!(
            tone_color(Tone::Warning, &dark),
            tone_color(Tone::Warning, &light)
        );
    }
}
