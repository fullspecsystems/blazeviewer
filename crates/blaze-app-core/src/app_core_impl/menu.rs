//! **Menu state** — the `AppCore` methods that project core state onto the shells' menus
//! and the context menu (task #125).
//!
//! A *topic*. `menu_state_from` is a pure projection: every checkbox and enabled/disabled
//! flag a shell draws is derived here, so muda (Windows/Linux) and the native macOS menus
//! cannot drift apart on what the app thinks is true.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;

impl AppCore {
    /// Build the [`contract::MenuState`] for the given live state — the pure mapping from
    /// the app's view/edit state to the shell-neutral menu model. Takes no `self` and
    /// touches no muda, so it's unit-tested directly (`menu_state_*` tests). The
    /// mappings it owns are the only non-trivial logic: `blaze_render::ScaleMode` → the
    /// View scale group, and the panel state → the info checkmarks (the basic line and
    /// the Inspector's Details tab check independently — they decoupled in task #54)
    /// plus the Hide Panels toggle (checked while hidden, enabled only with a panel
    /// open — matching the `Tab` no-op).
    #[allow(clippy::too_many_arguments)]
    pub fn menu_state_from(
        scale: ScaleMode,
        info_line: bool,
        panels: Panels,
        tree_open: bool,
        recursive: bool,
        fullscreen: bool,
        slideshow: bool,
        mute_live_audio: bool,
        subtitles: bool,
        save_rotation_enabled: bool,
        reveal_enabled: bool,
        file_actions_enabled: bool,
        cancel_scan_enabled: bool,
        undo: Option<String>,
        native_fullscreen_engaged: bool,
        displayed_item: Option<usize>,
        compare_pin: Option<usize>,
    ) -> contract::MenuState {
        contract::MenuState {
            trashed: None, // the host sets it
            scale: match scale {
                ScaleMode::Fit => contract::ScaleMode::Fit,
                ScaleMode::Fill => contract::ScaleMode::Fill,
                ScaleMode::Original => contract::ScaleMode::Original,
            },
            info_basic: info_line,
            // The Details tab checks whether visible or Tab-hidden — hidden ≠ closed,
            // and the Hide Panels checkmark explains the invisibility.
            info_full: panels.inspector == Some(InspectorTab::Details),
            panels_hidden: panels.hidden,
            hide_panels_enabled: panels.any_open(tree_open, info_line),
            recursive,
            fullscreen,
            slideshow,
            // The docked toolbar (#61) is a shell-honored setting, not derived from view state,
            // so the choke point defaults it off and the shell overrides it from `settings`.
            show_toolbar: false,
            // Show Archives (task #104) is likewise a setting, not derived view state: default
            // it off here and let each shell override it from `settings.show_archives`.
            show_archives: false,
            show_audio: false,
            viewed: Default::default(),
            code_by_folder: false,
            play_folder: false,
            mute_live_audio,
            subtitles,
            // Compare (task #43): both raw states cross so the derivation lives HERE,
            // the one choke point, instead of drifting per shell.
            compare_pin_enabled: displayed_item.is_some(),
            compare_pinned_here: displayed_item.is_some() && displayed_item == compare_pin,
            compare_toggle_enabled: compare_pin.is_some() && displayed_item.is_some(),
            save_rotation_enabled,
            export_enabled: false, // the shells set it from `can_export()`
            reveal_last_export_enabled: false, // the shells set it from `last_export`
            reveal_enabled,
            go_to_page_enabled: false,
            file_actions_enabled,
            cancel_scan_enabled,
            selection: Default::default(), // the shells set it from `selection_state()`
            undo,
            native_fullscreen_engaged,
            space_toggles_video: false, // the shells override (see the field's doc)
            export_mode: false,         // the shells set it, with `step_keys` (`export_menu`)
            step_keys: contract::StepKeys::Slideshow,
        }
    }

    /// View ▸ Export Mode's check and what `[` / `]` mean (task #89), for the shells to put on
    /// their `MenuState` (like `export_enabled`).
    pub fn export_menu(&self) -> (bool, contract::StepKeys) {
        use crate::export_panel::FormatChoice;
        if !self.panels.export {
            return (false, contract::StepKeys::Slideshow);
        }
        let s = self.export.draft;
        let keys = if s.format == FormatChoice::Png {
            contract::StepKeys::Compression
        } else if s.quality().is_some() {
            contract::StepKeys::Quality
        } else {
            contract::StepKeys::Inert
        };
        (true, keys)
    }

    /// Right-click over the photo (task #41): ask the shell to pop up the **photo context
    /// menu** at the cursor. Fills a shell-neutral [`contract::ContextMenuState`] from live
    /// state and pushes [`contract::CoreEffect::ShowContextMenu`]. Over the empty
    /// deck there's nothing per-photo to offer, so no menu is shown.
    pub fn show_context_menu(&mut self) {
        let Some(item) = self.displayed_item else {
            return;
        };
        let state = contract::ContextMenuState {
            has_image: true,
            has_motion: self.current_has_motion(),
            selected: self.is_selected(item),
            can_reveal: self.can_reveal(),
            can_modify_file: self.can_modify_file(),
            fullscreen: !self.windowed,
            compare_pinned: self.compare_pin.is_some(),
            compare_pinned_here: self.compare_pin == Some(item),
            can_export: self.can_export(),
            pdf_page: self.source.page(item).is_some()
                || self.current.as_ref().is_some_and(|m| m.pages.is_some()),
            has_text_selection: self.has_pdf_text_selection(),
        };
        self.effects
            .push(contract::CoreEffect::ShowContextMenu(state));
    }
}
