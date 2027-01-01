//! The docked windowed **toolbar** (task #61) — the winit shell's mouse-driven quick-access
//! strip, the sibling of the macOS `NSToolbar` (#55, `mac/…/ToolbarController.swift`).
//!
//! A full-width [`egui::TopBottomPanel`] docked under the menu bar in windowed mode, drawn in
//! the shared egui overlay ([`crate::egui_overlay`]) and composited by `blaze-render` — so it costs
//! nothing on the fullscreen speed path (which never shows it). Every button dispatches an
//! existing [`Action`] through the same `CoreEvent::MenuAction`/pointer-nav path a keypress uses:
//! it's a discoverability layer, not new behavior. Left-aligned groups (Windows idiom), with the
//! photo counter + Fullscreen pinned right.
//!
//! Styling comes from [`blaze_ui`] tokens + [`Palette`]: flat icon buttons, subtle hover fill, a
//! sunken pressed fill, and an **accent** fill for an active toggle (Info / Details / Tree on,
//! Slideshow running) or a **playing** Play button — parity with the macOS toolbar's on-state.
//!
//! Candidate to promote [`icon_button`] into `blaze_ui` once the look settles; kept here for now so
//! the visual can be iterated without churning the design-system crate.

use std::time::Duration;

use blaze_app_core::{Action, Keymap};
use blaze_ui::icon::{self, Icon};
use blaze_ui::Palette;
use egui::{Align, Color32, Layout, Rect, Sense, Vec2};

use crate::panels_ui::PanelAction;

/// Logical height of the docked toolbar strip: [`blaze_ui::CONTROL_H`] (32) plus breathing room.
pub const TOOLBAR_H: f32 = 44.0;

/// Square edge of an icon button.
const BTN: f32 = 32.0;
/// Glyph size inside a button (a touch under the button so it has air).
const ICON: f32 = 17.0;
/// Fixed width reserved for a button's trailing text label — only the slideshow's interval
/// uses one. Sized for the widest value (`"59.5s"`, 5 glyphs; the range is 0.1–60s in 0.5s
/// steps) so changing the speed never reflows the rest of the strip. Padding short values to
/// `"4.0s"` would keep the width stable too, but looks cluttered — this reserves the room
/// instead and left-aligns the label in it.
const LABEL_W: f32 = 6.0 + 5.0 * 7.0;
/// Gap between buttons *within* a group.
const ITEM_GAP: f32 = 2.0;
/// Gap *between* groups — the one standard [`blaze_ui::GAP`].
const GROUP_GAP: f32 = blaze_ui::GAP;
/// Left/right inset of the strip content.
const EDGE_PAD: f32 = 8.0;

/// The toolbar's live state — a `Copy + Eq` snapshot the shell diffs each turn to decide
/// whether to re-render the retained overlay (the counter + play state change on nav, so the
/// strip is genuinely dirty every photo — see the plan's perf note). Not `MenuState`: that is
/// the native-menu sync channel and would re-push the OS menu on every transition.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ToolbarState {
    pub dark: bool,
    /// Surface alpha (0–255), from the shared *Panel opacity* slider so the toolbar and the
    /// panels stay in visual lockstep (#61).
    pub alpha: u8,
    /// `(idx+1, count)` of the *displayed* photo, or `None` before the first present.
    pub counter: Option<(usize, usize)>,
    /// The current item has a playable motion component (enables Play).
    pub has_motion: bool,
    /// A video/animation/Live-Photo is actively playing (lights Play accent).
    pub playing: bool,
    /// The slideshow is running (lights its accent).
    pub slideshow: bool,
    /// The slideshow interval, formatted compactly at draw ("4s", "2.5s"). A `Duration` is
    /// `Copy + Eq`, so the snapshot still diffs cleanly and never jitters (it changes only on an
    /// explicit adjust), while carrying the decisecond precision the old whole-`u32` dropped.
    pub slideshow_interval: Duration,
    /// How far the slide on screen is, while that's worth showing (task #292).
    pub slide: Option<SlideFill>,
    /// Info line (`i`) shown.
    pub info_basic: bool,
    /// Inspector open on its Details/EXIF tab.
    pub info_full: bool,
    /// Folder-tree panel visible.
    pub tree_visible: bool,
    /// Browse is part of the app (`Some`), and whether it's open (task #260).
    pub browse: Option<bool>,
    /// The current item is an individual file that can be deleted.
    pub can_delete: bool,
    /// A text can't be rotated (task #173).
    pub can_rotate: bool,
}

/// How far the accent color has filled the slideshow's button, in its own steps: the state is compared each
/// turn, and only a step that can be seen is worth drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlideFill {
    steps: u8,
    /// Until the next one, while it moves.
    next: Option<Duration>,
}

impl SlideFill {
    const STEPS: f32 = (BTN + LABEL_W) / 2.0;

    pub fn new(slide: blaze_app_core::slide_motion::Progress) -> Self {
        let next = slide.left.map(|left| {
            let whole = left / (1.0 - slide.part).max(0.001);
            // Rounded, or it would differ from one look to the next.
            let ms = (whole * 100.0 / Self::STEPS).ceil() as u64 * 10;
            Duration::from_millis(ms.max(60))
        });
        Self {
            steps: (slide.part.clamp(0.0, 1.0) * Self::STEPS).round() as u8,
            next,
        }
    }

    pub fn part(self) -> f32 {
        (f32::from(self.steps) / Self::STEPS).min(1.0)
    }
}

/// A tooltip: a short name and the action's first key from the keymap, read live so that a key given to something else is
/// never named. Unbound actions show the name alone.
pub fn tip(keymap: &Keymap, name: &str, action: Action) -> String {
    match keymap.bindings_for(action).first() {
        Some(c) => format!("{name}  ({})", c.shortcut_label()),
        None => name.to_string(),
    }
}

/// Previous and Next also say what holding them does (task #242).
pub fn hold_tip(keymap: &Keymap, name: &str, action: Action) -> String {
    let hint = blaze_app_core::nav_tip::HOLD_HINT;
    format!("{} \u{b7} {hint}", tip(keymap, name, action))
}

/// The slideshow's interval, short: whole seconds as "4s", otherwise one decimal, "2.5s" (`[` and `]` step it by tenths and
/// half seconds).
pub fn interval(every: Duration) -> String {
    let deci = (every.as_secs_f64() * 10.0).round() as u64;
    if deci.is_multiple_of(10) {
        format!("{}s", deci / 10)
    } else {
        format!("{}.{}s", deci / 10, deci % 10)
    }
}

/// What stands beside the glyph, and how much of the button is in the full accent color.
struct Label<'a> {
    text: &'a str,
    fill: Option<f32>,
}

/// Which optional groups the width plan keeps. The always-on groups (nav, playback, panels,
/// counter, fullscreen, delete) are never dropped; these three collapse under width pressure in
/// the order **folder-nav → rotate → random** (folder-nav first).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LayoutPlan {
    pub random: bool,
    pub rotate: bool,
    pub folder_nav: bool,
}

/// Approx logical width a group occupies (n buttons + inner gaps).
fn group_w(buttons: usize) -> f32 {
    buttons as f32 * BTN + (buttons.saturating_sub(1)) as f32 * ITEM_GAP
}

/// The always-present left width (nav + playback + rotate-excluded + delete + panels), the
/// right cluster (counter + fullscreen), the group gaps between them, and the edge pads —
/// everything the plan must fit *before* it considers the optional groups.
fn base_width() -> f32 {
    let slideshow_w = BTN + LABEL_W; // Images icon + the fixed-width interval label
    let left_always = BTN + GROUP_GAP   // Browse, a group of its own at the left
        + group_w(2)                    // nav
        + BTN + slideshow_w             // playback (play + slideshow)
        + BTN                           // delete
        + group_w(3); // panels (info / details / tree)
    let right = 56.0 /* counter */ + BTN /* fullscreen */;
    // Groups on the left-always side: nav, playback, delete, panels = 4 → 3 internal gaps;
    // plus the gap before the right cluster. Be generous so left/right never collide.
    left_always + right + GROUP_GAP * 5.0 + EDGE_PAD * 2.0
}

/// Decide which optional groups fit in `avail` logical px. Pure + deterministic so it's unit
/// tested; the draw calls it once per frame. Adds optional groups back in priority order
/// (random highest, folder-nav lowest) while they still fit — i.e. drops folder-nav first.
pub fn plan(avail: f32) -> LayoutPlan {
    let mut used = base_width();
    let fits = |w: f32, used: &mut f32| {
        if *used + w + GROUP_GAP <= avail {
            *used += w + GROUP_GAP;
            true
        } else {
            false
        }
    };
    // Priority: keep random longest, then rotate, then folder-nav.
    let random = fits(group_w(2), &mut used);
    let rotate = fits(group_w(2), &mut used);
    let folder_nav = fits(group_w(2), &mut used);
    LayoutPlan {
        random,
        rotate,
        folder_nav,
    }
}

/// A blended-toward-`t` color (t=0 → `a`, t=1 → `b`). Small local mixer for the press/hover
/// tints (blaze_ui keeps its own private one).
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), 255)
}

/// Draw a hold-to-blaze **nav** button and fold its held-state into `pressed` (the single nav
/// slot the core tracks). A free fn — not a closure — so it borrows `pressed` only for the
/// call, leaving `pressed` free to read at the end of the frame.
#[allow(clippy::too_many_arguments)]
fn nav_btn(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    action: Action,
    mirror: bool,
    tip: &str,
    pressed: &mut Pressed,
) {
    let r = icon_button(ui, p, icon, false, true, mirror, None, tip);
    if r.is_pointer_button_down_on() {
        pressed.held = Some(action);
    } else if r.clicked() {
        pressed.let_go = Some(action);
    }
}

/// Which of the press-and-hold buttons the pointer is on.
#[derive(Default)]
struct Pressed {
    held: Option<Action>,
    /// In this frame. If it wasn't held in the one before, it went down in this one, too: a tap on a touchpad can be that short, and did nothing.
    let_go: Option<Action>,
}

impl Pressed {
    /// What that means after `before`, the button that was held in the last frame.
    fn since(&self, before: Option<Action>) -> Vec<PanelAction> {
        let mut all = Vec::new();
        let tap = self.let_go.filter(|_| self.let_go != before);
        if before.is_some() && self.held != before {
            all.push(PanelAction::ToolbarNavRelease);
        }
        if let Some(tap) = tap {
            all.push(PanelAction::ToolbarNavPress(tap));
            all.push(PanelAction::ToolbarNavRelease);
        }
        if let Some(now) = self.held.filter(|_| self.held != before) {
            all.push(PanelAction::ToolbarNavPress(now));
        }
        all
    }
}

/// Draw one icon button and return its response. `active` fills it with the accent (a toggle
/// that's on, or Play while playing); `enabled=false` dims it and ignores input; `mirror` flips
/// the glyph (random-prev). Optional trailing `label` (the slideshow interval) widens it.
#[allow(clippy::too_many_arguments)]
fn icon_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    active: bool,
    enabled: bool,
    mirror: bool,
    label: Option<Label>,
    tip: &str,
) -> egui::Response {
    // A fixed reserved width (not one scaled to the string) so the slideshow interval label
    // can change digits without reflowing the strip — see [`LABEL_W`].
    let label_w = if label.is_some() { LABEL_W } else { 0.0 };
    let size = Vec2::new(BTN + label_w, BTN);
    // **Drag** sense, not plain click: a hold-to-blaze nav button is held far longer than egui's
    // `max_click_duration` (0.8 s) and the hand drifts past `max_click_dist` (6 px), both of which
    // drop a click-only widget's `is_pointer_button_down_on` to false mid-hold — the bug where the
    // blaze "stopped after about a second." A drag-sensed widget keeps `potential_drag_id` (and thus
    // `is_pointer_button_down_on`) alive until the real mouse-up. One-shot buttons still read
    // `clicked()`, which fires on a normal quick click regardless.
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);

    let pressed = enabled && resp.is_pointer_button_down_on();
    let hovered = enabled && resp.hovered();
    // Background: accent when active (a shade darker/lighter on press/hover), else a subtle
    // raised fill on hover and a sunken one on press; nothing at rest.
    let bg = if active {
        Some(if pressed {
            mix(p.accent, Color32::BLACK, 0.14)
        } else if hovered {
            mix(p.accent, Color32::WHITE, 0.10)
        } else {
            p.accent
        })
    } else if pressed {
        Some(mix(
            p.control_hover,
            Color32::BLACK,
            if p.dark { 0.12 } else { 0.10 },
        ))
    } else if hovered {
        Some(p.control_hover)
    } else {
        None
    };
    if let Some(c) = bg {
        let fill = label.as_ref().and_then(|l| l.fill).filter(|_| active);
        // The rest stays close to it, so that the button never looks switched off. Darker, because the
        // label is white, and a paler color takes its contrast in the light theme.
        let rest = match fill {
            Some(_) => mix(c, Color32::BLACK, 0.24),
            None => c,
        };
        ui.painter()
            .rect_filled(rect, blaze_ui::RADIUS_CONTROL, rest);
        if let Some(part) = fill {
            let mut done = rect;
            done.set_width(rect.width() * part);
            ui.painter()
                .with_clip_rect(done.intersect(ui.clip_rect()))
                .rect_filled(rect, blaze_ui::RADIUS_CONTROL, c);
        }
    }

    let tint = if !enabled {
        p.text_secondary.gamma_multiply(0.4)
    } else if active {
        p.on_accent
    } else {
        p.text
    };
    // Center the glyph in the left BTN×BTN square (label sits to its right).
    let glyph_box = Rect::from_center_size(
        egui::pos2(rect.left() + BTN / 2.0, rect.center().y),
        Vec2::splat(ICON),
    );
    if mirror {
        icon::paint_tinted_flipped(ui, glyph_box, icon, tint);
    } else {
        icon::paint_tinted(ui, glyph_box, icon, tint);
    }
    if let Some(Label { text, .. }) = label {
        let text_pos = egui::pos2(rect.left() + BTN, rect.center().y);
        ui.painter().text(
            text_pos,
            egui::Align2::LEFT_CENTER,
            text,
            egui::FontId::proportional(12.5),
            tint,
        );
    }

    if enabled && !tip.is_empty() {
        resp.clone().on_hover_text(tip)
    } else {
        resp
    }
}

/// Draw the toolbar strip. Non-nav buttons push [`PanelAction::ToolbarAction`]; nav/random
/// buttons are press-and-hold (hold-to-blaze), reconciled against `nav_held` and pushing
/// [`PanelAction::ToolbarNavPress`]/[`ToolbarNavRelease`](PanelAction::ToolbarNavRelease).
pub fn toolbar(
    ctx: &egui::Context,
    st: &ToolbarState,
    keymap: &Keymap,
    nav_held: &mut Option<Action>,
    actions: &mut Vec<PanelAction>,
) {
    let p = crate::panels_ui::panel_palette(st.dark);
    let base = p.page;
    let bg = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), st.alpha);
    let plan = plan(ctx.screen_rect().width());

    // A tooltip = a short name + the action's **live** first binding, read from the keymap so a
    // remap is always reflected (never a hand-typed shortcut that silently lies after the user
    // rebinds a key). Unbound actions show the name alone.
    let tip = |name: &str, action: Action| tip(keymap, name, action);
    let hold_tip = |name: &str, action: Action| hold_tip(keymap, name, action);

    // Accumulated across both nav groups, reconciled after the panel closes.
    let pressed_now = egui::TopBottomPanel::top("blaze_toolbar")
        .exact_height(TOOLBAR_H)
        .show_separator_line(false)
        .frame(
            egui::Frame::none()
                .fill(bg)
                .inner_margin(egui::Margin::symmetric(EDGE_PAD, 0.0)),
        )
        .show(ctx, |ui| {
            blaze_ui::apply_to_ui(ui, st.dark);
            let mut pressed = Pressed::default();
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(ITEM_GAP, 0.0);

                // ── Browse — at the very left, where it opens, as on the Mac (the owner, 2026-12-30) ──
                if let Some(open) = st.browse {
                    if icon_button(
                        ui,
                        &p,
                        Icon::Browse,
                        open,
                        true,
                        false,
                        None,
                        &tip("Browse", Action::Browse),
                    )
                    .clicked()
                    {
                        actions.push(PanelAction::ToggleBrowse);
                    }
                    ui.add_space(GROUP_GAP - ITEM_GAP);
                }

                // ── Nav (prev / next) — hold to blaze ──
                nav_btn(
                    ui,
                    &p,
                    Icon::ChevronLeft,
                    Action::Prev,
                    false,
                    &hold_tip("Previous", Action::Prev),
                    &mut pressed,
                );
                nav_btn(
                    ui,
                    &p,
                    Icon::ChevronRight,
                    Action::Next,
                    false,
                    &hold_tip("Next", Action::Next),
                    &mut pressed,
                );

                // ── Random (prev / next) — hold to blaze ──
                if plan.random {
                    ui.add_space(GROUP_GAP - ITEM_GAP);
                    nav_btn(
                        ui,
                        &p,
                        Icon::Shuffle,
                        Action::RandomPrev,
                        true,
                        &tip("Previous random", Action::RandomPrev),
                        &mut pressed,
                    );
                    nav_btn(
                        ui,
                        &p,
                        Icon::Shuffle,
                        Action::Random,
                        false,
                        &tip("Random", Action::Random),
                        &mut pressed,
                    );
                }

                // ── Folder nav ──
                if plan.folder_nav {
                    ui.add_space(GROUP_GAP - ITEM_GAP);
                    if icon_button(
                        ui,
                        &p,
                        Icon::AnglesLeft,
                        false,
                        true,
                        false,
                        None,
                        &tip("Previous folder", Action::PrevFolder),
                    )
                    .clicked()
                    {
                        actions.push(PanelAction::ToolbarAction(Action::PrevFolder));
                    }
                    if icon_button(
                        ui,
                        &p,
                        Icon::AnglesRight,
                        false,
                        true,
                        false,
                        None,
                        &tip("Next folder", Action::NextFolder),
                    )
                    .clicked()
                    {
                        actions.push(PanelAction::ToolbarAction(Action::NextFolder));
                    }
                }

                // ── Playback (play/pause + slideshow) ──
                ui.add_space(GROUP_GAP - ITEM_GAP);
                let (play_icon, play_name) = if st.playing {
                    (Icon::Pause, "Pause")
                } else {
                    (Icon::Play, "Play")
                };
                if icon_button(
                    ui,
                    &p,
                    play_icon,
                    st.playing,
                    st.has_motion,
                    false,
                    None,
                    &tip(play_name, Action::PlayPause),
                )
                .clicked()
                {
                    actions.push(PanelAction::ToolbarAction(Action::PlayPause));
                }
                // Compact decisecond label: whole seconds → "4s", otherwise one decimal → "2.5s"
                // (`[` / `]` step the slideshow interval by tenths and half seconds, so it
                // can be non-integer).
                let interval = interval(st.slideshow_interval);
                if let Some(next) = st.slide.and_then(|s| s.next) {
                    ui.ctx().request_repaint_after(next);
                }
                if icon_button(
                    ui,
                    &p,
                    Icon::Images,
                    st.slideshow,
                    true,
                    false,
                    Some(Label {
                        text: &interval,
                        fill: st.slide.map(SlideFill::part),
                    }),
                    &tip("Slideshow", Action::SlideshowToggle),
                )
                .clicked()
                {
                    actions.push(PanelAction::ToolbarAction(Action::SlideshowToggle));
                }

                // ── Image ops (rotate + delete) ──
                if plan.rotate {
                    ui.add_space(GROUP_GAP - ITEM_GAP);
                    if icon_button(
                        ui,
                        &p,
                        Icon::RotateLeft,
                        false,
                        st.can_rotate,
                        false,
                        None,
                        &tip("Rotate left", Action::RotateCcw),
                    )
                    .clicked()
                    {
                        actions.push(PanelAction::ToolbarAction(Action::RotateCcw));
                    }
                    if icon_button(
                        ui,
                        &p,
                        Icon::RotateRight,
                        false,
                        st.can_rotate,
                        false,
                        None,
                        &tip("Rotate right", Action::RotateCw),
                    )
                    .clicked()
                    {
                        actions.push(PanelAction::ToolbarAction(Action::RotateCw));
                    }
                }
                ui.add_space(GROUP_GAP - ITEM_GAP);
                if icon_button(
                    ui,
                    &p,
                    Icon::Trash,
                    false,
                    st.can_delete,
                    false,
                    None,
                    &tip("Delete", Action::Delete),
                )
                .clicked()
                {
                    actions.push(PanelAction::ToolbarAction(Action::Delete));
                }

                // ── Panels (folder tree / info line / info panel) ──
                // Folders dock on the LEFT of the viewer, so the folder-tree toggle leads the
                // group; the plain-`i` bottom info line sits in the middle; the circled-`i` info
                // panel (Details/EXIF) closes the group on the right. (Owner icon spec 2026-07-13.)
                ui.add_space(GROUP_GAP - ITEM_GAP);
                if icon_button(
                    ui,
                    &p,
                    Icon::FolderTree,
                    st.tree_visible,
                    true,
                    false,
                    None,
                    &tip("Folder tree", Action::FolderTree),
                )
                .clicked()
                {
                    actions.push(PanelAction::ToolbarAction(Action::FolderTree));
                }
                if icon_button(
                    ui,
                    &p,
                    Icon::InfoLine,
                    st.info_basic,
                    true,
                    false,
                    None,
                    &tip("Info line", Action::Info),
                )
                .clicked()
                {
                    actions.push(PanelAction::ToolbarAction(Action::Info));
                }
                if icon_button(
                    ui,
                    &p,
                    Icon::Info,
                    st.info_full,
                    true,
                    false,
                    None,
                    &tip("Info panel", Action::FullExif),
                )
                .clicked()
                {
                    actions.push(PanelAction::ToolbarAction(Action::FullExif));
                }

                // ── Right cluster: counter + fullscreen ──
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(ITEM_GAP, 0.0);
                    if icon_button(
                        ui,
                        &p,
                        Icon::Expand,
                        false,
                        true,
                        false,
                        None,
                        &tip("Fullscreen", Action::Fullscreen),
                    )
                    .clicked()
                    {
                        actions.push(PanelAction::ToolbarAction(Action::Fullscreen));
                    }
                    if let Some((idx, count)) = st.counter {
                        ui.add_space(GROUP_GAP - ITEM_GAP);
                        ui.label(
                            egui::RichText::new(format!("{idx} / {count}"))
                                .color(p.text_secondary)
                                .size(13.0),
                        );
                    }
                });
            });
            pressed
        })
        .inner;

    // Reconcile the single held-nav slot: a change means release the old and/or press the new.
    actions.extend(pressed_now.since(*nav_held));
    *nav_held = pressed_now.held;
}

/// The strip as it looks with a slideshow at its start, halfway and paused near its end, for a picture.
pub fn toolbar_shot(ctx: &egui::Context, dark: bool, part: f32) {
    let keymap = Keymap::defaults();
    let st = sample(dark, part);
    toolbar(ctx, &st, &keymap, &mut None, &mut Vec::new());
}

fn sample(dark: bool, part: f32) -> ToolbarState {
    let slide = blaze_app_core::slide_motion::Progress { part, left: None };
    ToolbarState {
        dark,
        alpha: 255,
        counter: Some((12, 340)),
        has_motion: false,
        playing: false,
        slideshow: part >= 0.0,
        slideshow_interval: Duration::from_secs(4),
        slide: (part >= 0.0).then(|| SlideFill::new(slide)),
        info_basic: false,
        info_full: true,
        tree_visible: false,
        browse: None,
        can_delete: true,
        can_rotate: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tap on a touchpad can go down and up within one frame. Next and Previous did nothing then, and the other buttons did (Rowan, 2026-12-31, on Linux).
    #[test]
    fn the_shortest_tap_goes_to_the_next_photo() {
        /// What comes of these clicks, in one frame or with the button held over some.
        fn does(x: f32, frames: &[&[bool]]) -> String {
            let ctx = egui::Context::default();
            blaze_ui::install_fonts(&ctx);
            let (keymap, st) = (Keymap::defaults(), sample(true, -1.0));
            let (mut held, mut actions) = (None, Vec::new());
            let at = egui::pos2(x, TOOLBAR_H / 2.0);
            let still: &[bool] = &[];
            for presses in [still, still].iter().chain(frames).chain([&still]) {
                let mut events = vec![egui::Event::PointerMoved(at)];
                events.extend(presses.iter().map(|down| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: *down,
                    modifiers: Default::default(),
                }));
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1400.0, 860.0),
                    )),
                    events,
                    ..Default::default()
                };
                let _ = ctx.run(raw, |ctx| {
                    toolbar(ctx, &st, &keymap, &mut held, &mut actions)
                });
            }
            let said = |a: &PanelAction| match a {
                PanelAction::ToolbarNavPress(a) => format!("{a:?} "),
                PanelAction::ToolbarNavRelease => "up ".into(),
                _ => "other ".into(),
            };
            actions.iter().map(said).collect()
        }
        let find = |what: &str| {
            let mut all = (0..60).map(|n| 4.0 + 6.0 * n as f32);
            all.find(|x| does(*x, &[&[true], &[], &[false]]) == format!("{what} up "))
        };
        for what in ["Prev", "Next", "Random"] {
            let x = find(what).expect(what);
            let once = format!("{what} up ");
            assert_eq!(does(x, &[&[true, false]]), once, "down and up in one frame");
            assert_eq!(does(x, &[&[true], &[false]]), once);
            assert_eq!(
                does(x, &[&[true, false], &[], &[true, false]]),
                once.repeat(2)
            );
        }
    }

    #[test]
    fn the_slideshow_button_fills_in_steps_that_can_be_seen() {
        let at = |part, left| SlideFill::new(blaze_app_core::slide_motion::Progress { part, left });
        assert_eq!(at(0.0, Some(4.0)).part(), 0.0);
        assert_eq!(at(1.0, None).part(), 1.0);
        // A moment later it's still the same picture.
        assert_eq!(at(0.5, Some(2.0)), at(0.504, Some(1.984)));
        assert_ne!(at(0.5, Some(2.0)), at(0.54, Some(1.84)));
        // Drawn 9 times a second for a photo of 4 s, once in 1.7 s for one of a minute, not at all when it's
        // paused.
        assert_eq!(at(0.5, Some(2.0)).next, Some(Duration::from_millis(110)));
        assert_eq!(at(0.5, Some(30.0)).next, Some(Duration::from_millis(1650)));
        assert_eq!(at(0.5, None).next, None);
    }

    #[test]
    fn plan_collapses_folder_nav_first_then_rotate_then_random() {
        // Very wide: everything shows.
        let wide = plan(4000.0);
        assert_eq!(
            wide,
            LayoutPlan {
                random: true,
                rotate: true,
                folder_nav: true
            }
        );
        // Very narrow: all optional groups drop, base still "fits" (clamped).
        let narrow = plan(0.0);
        assert_eq!(
            narrow,
            LayoutPlan {
                random: false,
                rotate: false,
                folder_nav: false
            }
        );
    }

    #[test]
    fn plan_is_monotonic_in_width() {
        // As width grows, a group never disappears once it has appeared (collapse is ordered).
        let mut prev = plan(0.0);
        let mut w = 0.0;
        while w < 4000.0 {
            let cur = plan(w);
            // folder-nav is lowest priority: it's only on if rotate is on; rotate only if random.
            assert!(!cur.rotate || cur.random, "rotate implies random at w={w}");
            assert!(
                !cur.folder_nav || cur.rotate,
                "folder_nav implies rotate at w={w}"
            );
            // Monotonic: growing width never removes a group.
            assert!(cur.random || !prev.random, "random regressed at w={w}");
            prev = cur;
            w += 25.0;
        }
    }
}
